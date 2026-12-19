use std::collections::HashMap;
use std::future::IntoFuture;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use dvm_run::api::{
    ApiError, ByteChunk, FrameDecoder, OutputAfter, Run, RunId, RunOutput, RunState, SandboxDraft,
    SandboxId, SandboxInput, SandboxInputState, SandboxRequest, SandboxRequestAction, SandboxSpec,
    Timestamp, encode_frame,
};
use dvm_run::{Client, Command, Error, Sandbox};
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, mpsc};

struct Input {
    length: u64,
    base: u64,
    decoder: FrameDecoder,
    probes: usize,
    posts: usize,
    stops: usize,
    output_offset: u64,
    state: RunState,
    program: bool,
    compose: bool,
    refuse: bool,
}
#[derive(Clone)]
struct Streams {
    input: Arc<Mutex<Input>>,
    requests: mpsc::UnboundedSender<(u64, SandboxRequest, Vec<u8>)>,
    output: Arc<AsyncMutex<mpsc::UnboundedReceiver<OutputAfter>>>,
    send_output: mpsc::UnboundedSender<OutputAfter>,
}
struct Fixture {
    sandbox: Sandbox,
    streams: Streams,
    requests: mpsc::UnboundedReceiver<(u64, SandboxRequest, Vec<u8>)>,
    server: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fixture {
    async fn new(length: u64, state: RunState, program: bool) -> Self {
        Self::with_project(length, state, program, false).await
    }

    async fn with_project(length: u64, state: RunState, program: bool, compose: bool) -> Self {
        let (requests, receive_requests) = mpsc::unbounded_channel();
        let (send_output, output) = mpsc::unbounded_channel();
        let streams = Streams {
            input: Arc::new(Mutex::new(Input {
                length,
                base: length,
                decoder: FrameDecoder::default(),
                state,
                program,
                compose,
                probes: 0,
                posts: 0,
                stops: 0,
                output_offset: 0,
                refuse: false,
            })),
            requests,
            output: Arc::new(AsyncMutex::new(output)),
            send_output,
        };
        let router = Router::new()
            .route("/api/sandboxes/1", get(sandbox))
            .route("/api/sandboxes/1/input", post(input))
            .route("/api/sandboxes/1/stop", post(stop))
            .route("/api/sandboxes/1/output", get(output_after))
            .with_state(streams.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = Client::new(format!("http://{}", listener.local_addr().unwrap()), "test");
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let sandbox = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
        Self {
            sandbox,
            streams,
            requests: receive_requests,
            server,
        }
    }
    fn emit(&self, answers: &[Value]) {
        self.bytes(lines(answers), true);
    }
    fn bytes(&self, bytes: Vec<u8>, more: bool) {
        self.streams.send_output.send(output(bytes, more)).unwrap();
    }
    async fn next(&mut self) -> (u64, SandboxRequest, Vec<u8>) {
        self.requests.recv().await.unwrap()
    }
    async fn start(&mut self, name: &str) -> (Command, u64) {
        let pending = tokio::spawn(self.sandbox.start(name).into_future());
        let (id, request, _) = self.next().await;
        assert_eq!(id, request.id);
        self.emit(&[json!({"id": id, "started": {"pid": 1, "argv": [name]}})]);
        (pending.await.unwrap().unwrap(), id)
    }
}

fn lines(answers: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for answer in answers {
        let mut header = answer.clone();
        let payload: Vec<u8> = header
            .as_object_mut()
            .unwrap()
            .remove("payload")
            .map(|v| serde_json::from_value(v).unwrap())
            .unwrap_or_default();
        bytes.extend(encode_frame(&header, &payload));
    }
    bytes
}
fn output(bytes: Vec<u8>, more: bool) -> OutputAfter {
    OutputAfter {
        output: RunOutput {
            stdout: ByteChunk::new(bytes),
            stderr: ByteChunk::default(),
        },
        more,
        cut: false,
    }
}
fn api_run(state: RunState) -> Run {
    Run {
        id: RunId::new(1),
        state,
        runner: Some("runner".into()),
        created_at: Timestamp::from_unix_millis(0),
        started_at: None,
        ended_at: None,
        has_timeline: false,
        inspectable: true,
        branchable: false,
        outdated: false,
        version: 1,
        evaluation: None,
    }
}
async fn sandbox(State(streams): State<Streams>) -> Json<dvm_run::api::Sandbox> {
    let input = streams.input.lock().unwrap();
    let draft = SandboxDraft {
        image: "alpine:3.20".into(),
        name: "test".into(),
        compose: input.compose.then(|| {
            serde_json::from_value(json!({
                "main":"main","services":{
                    "main":{"image":"alpine:3.20"},
                    "peer":{"image":"alpine:3.20", "user":"41"}
                }
            }))
            .unwrap()
        }),
        command: if input.program {
            vec!["cat".into()]
        } else {
            Vec::new()
        },
        ..SandboxDraft::default()
    };
    Json(dvm_run::api::Sandbox {
        id: SandboxId::new(1),
        owner: None,
        spec: SandboxSpec::try_from(draft).unwrap(),
        run: api_run(input.state.clone()),
        branched_from: None,
    })
}
async fn input(
    State(streams): State<Streams>,
    Query(chunk): Query<SandboxInput>,
    headers: HeaderMap,
    bytes: Bytes,
) -> Result<Json<SandboxInputState>, (StatusCode, Json<ApiError>)> {
    let mut input = streams.input.lock().unwrap();
    assert_eq!(headers["content-type"], "application/octet-stream");
    if !bytes.is_empty() {
        input.posts += 1;
        if input.refuse {
            return Err((
                StatusCode::CONFLICT,
                Json(ApiError {
                    message: "the program is not reading its input; input length 0".into(),
                }),
            ));
        }
        assert_eq!(chunk.offset, input.length);
        assert!(bytes.len() <= SandboxInput::MAX_CHUNK_BYTES);
        input.decoder.push(&bytes);
        input.length += bytes.len() as u64;
        while let Some(frame) = input.decoder.next_frame::<SandboxRequest>() {
            let frame = frame.unwrap();
            streams
                .requests
                .send((input.base + frame.span.start, frame.header, frame.payload))
                .unwrap();
        }
    } else {
        assert_eq!(chunk.offset, 0);
        input.probes += 1;
    }
    Ok(Json(SandboxInputState {
        length: input.length,
    }))
}
async fn stop(State(streams): State<Streams>) -> Json<Run> {
    let mut input = streams.input.lock().unwrap();
    input.stops += 1;
    let asked = api_run(input.state.clone());
    input.state = RunState::Stopped;
    streams.send_output.send(output(Vec::new(), false)).unwrap();
    Json(asked)
}
async fn output_after(
    State(streams): State<Streams>,
    Query(query): Query<HashMap<String, u64>>,
) -> ([(&'static str, &'static str); 1], Vec<u8>) {
    assert_eq!(query["offset"], streams.input.lock().unwrap().output_offset);
    let chunk = streams.output.lock().await.recv().await.unwrap();
    streams.input.lock().unwrap().output_offset += chunk.output.stdout.bytes().len() as u64;
    (
        [("content-type", "application/octet-stream")],
        chunk.to_frame(),
    )
}

#[tokio::test]
async fn split_lines_and_interleaved_commands_use_input_offsets() {
    let mut fixture = Fixture::new(123, RunState::Exited { code: 0 }, false).await;
    let first = tokio::spawn(fixture.sandbox.start(["first"]).into_future());
    let (aid, a, _) = fixture.next().await;
    assert_eq!((aid, a.id), (123, 123));
    assert!(matches!(a.action, SandboxRequestAction::Run(run) if run.user.is_none()));
    let second = tokio::spawn(fixture.sandbox.start("second").user("agent").into_future());
    let (bid, b, _) = fixture.next().await;
    assert!(bid > aid);
    assert_eq!(b.id, bid);
    assert!(
        matches!(b.action, SandboxRequestAction::Run(run) if run.program == dvm_run::api::SandboxProgram::Script("second".into()) && run.user.as_deref() == Some("agent"))
    );
    let answers = lines(&[
        json!({"id": aid, "started": {"pid": 1, "argv": ["first"]}}),
        json!({"id": bid, "started": {"pid": 2, "argv": ["sh", "-c", "second"]}}),
        json!({"id": aid, "stdout": true, "payload": b"a"}),
    ]);
    fixture.bytes(answers[..answers.len() - 4].to_vec(), true);
    fixture.bytes(answers[answers.len() - 4..].to_vec(), true);
    let a = Arc::new(first.await.unwrap().unwrap());
    let b = second.await.unwrap().unwrap();
    let data: Vec<u8> = (0..2304000).map(|i| (i % 256) as u8).collect();
    let write_a = a.clone();
    let write_data = data.clone();
    let writing = tokio::spawn(async move { write_a.write_stdin(&write_data).await });
    let mut received = Vec::new();
    while received.len() < data.len() {
        let (_, request, payload) = fixture.next().await;
        assert_eq!(request.id, aid);
        let SandboxRequestAction::Stdin(_) = request.action else {
            panic!("not stdin")
        };
        assert!(payload.len() <= 1024 * 1024);
        received.extend_from_slice(&payload);
    }
    writing.await.unwrap().unwrap();
    assert_eq!(received, data);
    a.close_stdin().await.unwrap();
    assert!(
        matches!(fixture.next().await.1.action, SandboxRequestAction::Stdin(piece) if piece.close)
    );
    fixture.emit(&[
        json!({"id": bid, "stdout": true, "payload": b"b"}),
        json!({"id": aid, "stderr": true, "payload": b"err"}),
        json!({"id": bid, "exited": {"code": 3}}),
        json!({"id": aid, "exited": {"code": 0}}),
    ]);
    let ra = a.wait().await.unwrap();
    let rb = b.wait().await.unwrap();
    assert_eq!(
        (ra.exit_code, ra.stdout, ra.stderr),
        (0, b"a".to_vec(), b"err".to_vec())
    );
    assert_eq!(
        (rb.exit_code, rb.stdout, rb.stderr),
        (3, b"b".to_vec(), Vec::new())
    );
    assert_eq!(fixture.streams.input.lock().unwrap().probes, 1);
}

#[tokio::test]
async fn errors_dispatch_to_one_or_all_operations() {
    for failure in ["id", "no-id", "exit", "failed"] {
        let state = if failure == "failed" {
            RunState::Failed {
                reason: "recording limit".into(),
            }
        } else {
            RunState::Exited { code: 7 }
        };
        let mut fixture = Fixture::new(0, state, false).await;
        let (a, aid) = fixture.start("first").await;
        let (b, bid) = fixture.start("second").await;
        if failure == "id" {
            fixture.emit(&[
                json!({"id": aid, "error": "refused command"}),
                json!({"id": bid, "exited": {"code": 0}}),
            ]);
            assert!(
                matches!(a.wait().await, Err(Error::SandboxRequest { reason }) if reason == "refused command")
            );
            assert_eq!(b.wait().await.unwrap().exit_code, 0);
        } else {
            if failure == "no-id" {
                fixture.emit(&[json!({"error": "bad line"})]);
            } else {
                fixture.bytes(Vec::new(), false);
            }
            for command in [&a, &b] {
                match (failure, command.wait().await) {
                    ("no-id", Err(Error::SandboxRequest { reason })) => {
                        assert_eq!(reason, "bad line")
                    }
                    ("failed", Err(Error::SandboxFailed { reason, .. })) => {
                        assert_eq!(reason, "recording limit")
                    }
                    (
                        "exit",
                        Err(Error::SandboxEnded {
                            state: RunState::Exited { code: 7 },
                            ..
                        }),
                    ) => {}
                    other => panic!("{other:?}"),
                }
            }
            if failure == "no-id" {
                let (following, id) = fixture.start("following").await;
                fixture.emit(&[json!({"id": id, "exited": {"code": 0}})]);
                assert_eq!(following.wait().await.unwrap().exit_code, 0);
            }
        }
    }
}

#[tokio::test]
async fn files_are_cut_into_bounded_pieces_and_read_back() {
    let mut fixture = Fixture::new(0, RunState::Exited { code: 0 }, false).await;
    let data: Vec<u8> = (0..2304000).map(|i| (i % 256) as u8).collect();
    let writing = tokio::spawn(
        fixture
            .sandbox
            .write_file("/tmp/a", &data)
            .mode(0o600)
            .into_future(),
    );
    let mut received = Vec::new();
    let mut write_id = None;
    loop {
        let (_, request, payload) = fixture.next().await;
        assert_eq!(*write_id.get_or_insert(request.id), request.id);
        let SandboxRequestAction::Write(piece) = request.action else {
            panic!("not write")
        };
        assert_eq!((piece.path.as_str(), piece.mode), ("/tmp/a", Some(0o600)));
        assert!(payload.len() <= 1024 * 1024);
        received.extend_from_slice(&payload);
        if piece.last {
            break;
        }
    }
    assert_eq!(received, data);
    fixture.emit(&[json!({"id": write_id, "written": true})]);
    writing.await.unwrap().unwrap();
    let sandbox = fixture.sandbox.clone();
    let reading = tokio::spawn(async move { sandbox.read_file("/tmp/a").await });
    let (rid, request, _) = fixture.next().await;
    assert!(rid > write_id.unwrap());
    assert!(matches!(request.action, SandboxRequestAction::Read(read) if read.path == "/tmp/a"));
    for piece in data.chunks(8000) {
        fixture.emit(&[json!({"id": rid, "data": true, "payload": piece})]);
    }
    fixture.emit(&[json!({"id": rid, "end": true})]);
    assert_eq!(reading.await.unwrap().unwrap(), data);
}

#[tokio::test]
async fn program_sandboxes_refuse_locally_and_backpressure_is_not_retried() {
    let fixture = Fixture::new(0, RunState::Running, true).await;
    assert!(matches!(
        fixture.sandbox.run("true").await,
        Err(Error::Conflict { .. })
    ));
    assert!(matches!(
        fixture.sandbox.start("true").await,
        Err(Error::Conflict { .. })
    ));
    assert!(matches!(
        fixture.sandbox.write_file("a", b"").await,
        Err(Error::Conflict { .. })
    ));
    assert!(matches!(
        fixture.sandbox.read_file("a").await,
        Err(Error::Conflict { .. })
    ));
    assert_eq!(fixture.streams.input.lock().unwrap().posts, 0);
    assert_eq!(fixture.streams.input.lock().unwrap().probes, 0);
    let fixture = Fixture::new(0, RunState::Running, false).await;
    fixture.streams.input.lock().unwrap().refuse = true;
    assert!(
        matches!(fixture.sandbox.run("true").await, Err(Error::Conflict { reason }) if reason.contains("not reading its input"))
    );
    assert_eq!(fixture.streams.input.lock().unwrap().posts, 1);
}

#[tokio::test]
async fn a_scope_or_stop_stops_it_once() {
    for kind in ["session", "paused", "program", "explicit"] {
        let state = if kind == "paused" {
            RunState::Paused
        } else {
            RunState::Running
        };
        let fixture = Fixture::new(0, state, kind == "program").await;
        fixture
            .sandbox
            .scope(async |sandbox| {
                if kind == "explicit" {
                    sandbox.stop().await?;
                    assert_eq!(sandbox.state().await?, RunState::Stopped);
                }
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(fixture.streams.input.lock().unwrap().stops, 1);
    }
}

#[tokio::test]
async fn services_use_one_ordered_input_and_keep_answer_ownership_after_a_stop() {
    let fixture = Fixture::new(0, RunState::Exited { code: 0 }, false).await;
    assert!(fixture.sandbox.service("main").is_err());
    let mut fixture = Fixture::with_project(0, RunState::Exited { code: 0 }, false, true).await;
    assert!(fixture.sandbox.service("no-such-service").is_err());
    let peer = fixture.sandbox.service("peer").unwrap();
    let reading = tokio::spawn(async move { peer.read_file("/tmp/peer").await });
    let (read_id, request, _) = fixture.next().await;
    assert_eq!(request.service.as_deref(), Some("peer"));
    let sandbox = fixture.sandbox.clone();
    let stopping = tokio::spawn(async move { sandbox.stop_service("main").await });
    let (stop_id, stop, _) = fixture.next().await;
    assert!(stop_id > read_id);
    assert_eq!(stop.service.as_deref(), Some("main"));
    assert_eq!(stop.action, SandboxRequestAction::Stop {});
    fixture.emit(&[
        json!({"id":stop_id,"end":true}),
        json!({"id":read_id,"data":true,"payload":b"after"}),
        json!({"id":read_id,"end":true}),
    ]);
    stopping.await.unwrap().unwrap();
    assert_eq!(reading.await.unwrap().unwrap(), b"after");
}
