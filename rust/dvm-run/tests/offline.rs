use axum::body::Body;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use dvm_run::api::{
    ApiError, ApiKey, BranchSandbox, BranchedFrom, BuildId, ControllerEvent, CreatedApiKey,
    DvmStop, FileName, FileStatus, FileTime, FileType, Following, Me, PathDirectoryEntry, Product,
    Run, RunAction, RunId, RunState, Sandbox, SandboxDraft, SandboxId, SandboxSpec, SandboxesPage,
    SeekSandbox, SeekTarget, StartedCliLogin, StepPoint, StopEvent, Timestamp, WatchPoint,
};
use dvm_run::{Client, Error};
use futures_util::{StreamExt, stream};
use std::collections::{HashMap, HashSet};
use std::future::IntoFuture;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
/// Serves `router` as dvm.run: a client of it.
async fn controller(router: Router) -> Client {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(axum::serve(listener, router).into_future());
    Client::new(format!("http://{address}"), "dvm_test")
}

fn epoch() -> Timestamp {
    Timestamp::from_unix_millis(0)
}

fn run(state: RunState) -> Run {
    Run {
        id: RunId::new(1),
        state,
        runner: Some("runner".to_owned()),
        created_at: epoch(),
        started_at: Some(epoch()),
        ended_at: None,
        has_timeline: false,
        inspectable: true,
        branchable: false,
        idle: false,
        cost: 0,
        outdated: false,
        spec_version: 0,
        version: 1,
        evaluation: None,
    }
}

fn sandbox(state: RunState) -> Json<Sandbox> {
    let draft = SandboxDraft {
        name: "alpine".to_owned(),
        image: "alpine:3.20".to_owned(),
        command: vec!["true".to_owned()],
        ..SandboxDraft::default()
    };
    Json(Sandbox {
        id: SandboxId::new(1),
        owner: None,
        spec: SandboxSpec::try_from(draft).unwrap(),
        run: run(state),
        branched_from: None,
        build: None,
    })
}

#[tokio::test]
async fn an_already_exited_program_can_be_created_and_waited() {
    let client = controller(
        Router::new()
            .route(
                "/api/sandboxes",
                post(|| async { sandbox(RunState::Exited { code: 3 }) }),
            )
            .route(
                "/api/sandboxes/1",
                get(|| async { sandbox(RunState::Exited { code: 3 }) }),
            )
            .route(
                "/api/sandboxes/1/output",
                get(|| async {
                    dvm_run::api::encode_frame(
                        &serde_json::json!({ "stdout": 2, "stderr": 0, "more": false, "cut": false }),
                        &[255, 0],
                    )
                }),
            ),
    )
    .await;
    let sbx = client
        .create_sandbox("alpine")
        .command(["true"])
        .await
        .unwrap();
    assert_eq!(sbx.wait().await.unwrap(), 3);
    assert_eq!(sbx.output().await.unwrap().stdout.bytes(), [255, 0]);
}

#[tokio::test]
async fn a_sandbox_is_made_and_listed_in_its_product() {
    let page = |uri: axum::http::Uri| async move {
        assert_eq!(uri.query(), Some("before=9&product=computer"));
        let Json(mut computer) = sandbox(RunState::Running);
        let mut draft = SandboxDraft::from(computer.spec);
        draft.product = Product::Computer;
        computer.spec = SandboxSpec::try_from(draft).unwrap();
        Json(SandboxesPage {
            sandboxes: vec![computer],
            older: false,
        })
    };
    let made = |Json(draft): Json<SandboxDraft>| async move {
        assert_eq!(draft.product, Product::Computer);
        sandbox(RunState::Exited { code: 0 })
    };
    let client = controller(Router::new().route("/api/sandboxes", get(page).post(made))).await;
    client
        .create_sandbox("alpine")
        .product(Product::Computer)
        .await
        .unwrap();
    let computers = client
        .sandboxes(Some(SandboxId::new(9)), Some(Product::Computer))
        .await
        .unwrap();
    let products: Vec<Product> = computers.summaries().map(|listed| listed.4).collect();
    assert_eq!(products, [Product::Computer]);
}

#[tokio::test]
async fn wait_reports_stopped_and_failed() {
    for state in [
        RunState::Stopped,
        RunState::Failed {
            reason: "unserved syscall".into(),
        },
    ] {
        let expected = state.clone();
        let client = controller(Router::new().route(
            "/api/sandboxes/1",
            get(move || async move { sandbox(state) }),
        ))
        .await;
        let sbx = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
        match (sbx.wait().await, expected) {
            (
                Err(Error::SandboxEnded {
                    state: RunState::Stopped,
                    ..
                }),
                RunState::Stopped,
            ) => {}
            (Err(Error::SandboxFailed { reason, .. }), RunState::Failed { reason: expected }) => {
                assert_eq!(reason, expected)
            }
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn login_returns_the_key_approved_in_the_browser() {
    let asked = Arc::new(AtomicUsize::new(0));
    let secret = format!("dvm_{}", "a".repeat(64));
    let created = CreatedApiKey {
        key: ApiKey {
            id: 1,
            name: "Login on laptop".to_owned(),
            ending: secret[secret.len() - 4..].to_owned(),
            created_at: epoch(),
            last_used_at: None,
        },
        secret: secret.clone(),
    };
    let routes = Router::new()
        .route(
            "/api/cli-logins",
            post(|| async {
                let started = StartedCliLogin {
                    approve_url: "http://dvm.test/cli-login/page".to_owned(),
                    code: "BCDF-GHJK".to_owned(),
                    collect_token: "collect".to_owned(),
                    expires_at: epoch(),
                };
                (StatusCode::CREATED, Json(started))
            }),
        )
        .route(
            "/api/cli-logins/key",
            post(move || async move {
                let approved = asked.fetch_add(1, Ordering::SeqCst) >= 2;
                Json(approved.then_some(created))
            }),
        )
        .route(
            "/api/me",
            get(|| async {
                let me = Me {
                    login: "alice".to_owned(),
                    admin: false,
                    limits: None,
                };
                Json(dvm_run::api::Account {
                    me,
                    plan: dvm_run::api::Plan {
                        name: dvm_run::api::PlanName::Free,
                        active_runs: None,
                        cpus: None,
                        memory_mib: None,
                        time_limit: None,
                    },
                    credit: dvm_run::api::UserCredit {
                        balance: 0,
                        reserved: 0,
                        active_runs: 0,
                        vcpu_hour: 0,
                        gib_hour: 0,
                    },
                    waitlist: None,
                })
            }),
        );
    let client = controller(routes).await;
    let mut instructions = Vec::new();
    let approved = dvm_run::login(Some(client.api_url()), false, |line| {
        instructions.push(line.to_owned())
    })
    .await
    .unwrap();
    assert_eq!(
        instructions,
        [
            "Approve this login in your browser: http://dvm.test/cli-login/page",
            "The page shows the code BCDF-GHJK.",
        ]
    );
    assert_eq!(approved.api_url, client.api_url());
    assert_eq!(approved.login, "alice");
    assert_eq!(approved.key_name, "Login on laptop");
    assert_eq!(approved.key, secret);
}

#[tokio::test]
async fn a_scope_stops_its_sandbox_even_when_the_operation_fails() {
    let stops = Arc::new(AtomicUsize::new(0));
    let counted = stops.clone();
    let client = controller(
        Router::new()
            .route(
                "/api/sandboxes/1",
                get(|| async { sandbox(RunState::Running) }),
            )
            .route(
                "/api/sandboxes/1/stop",
                post(move || async move {
                    counted.fetch_add(1, Ordering::SeqCst);
                    Json(run(RunState::Stopped))
                }),
            ),
    )
    .await;
    let sbx = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    let result = sbx
        .scope(async |_| Err::<(), _>(Error::Unexpected("operation failed".into())))
        .await;
    assert!(matches!(result, Err(Error::Unexpected(reason)) if reason == "operation failed"));
    assert_eq!(stops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn output_follows_pages_and_advances_both_offsets() {
    use axum::extract::Query;
    use std::collections::HashMap;

    let data = vec![255; 4 * 1024 * 1024];
    let page = data.clone();
    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let client = controller(Router::new()
        .route("/api/sandboxes/1", get(|| async { sandbox(RunState::Exited { code: 0 }) }))
        .route("/api/sandboxes/1/output", get(move |Query(query): Query<HashMap<String, usize>>| {
            let data = page.clone();
            let page = counted.fetch_add(1, Ordering::SeqCst);
            async move {
                // A sandbox still going: `more` stays true, and its output
                // so far ends where a page isn't cut.
                let (stdout, stderr, cut) = match page {
                    0 => {
                        assert!(query.is_empty(), "{query:?}");
                        (data.clone(), data, true)
                    }
                    1 => {
                        assert_eq!((query["offset"], query["stderr_offset"]), (data.len(), data.len()));
                        (vec![0, 255], vec![128], false)
                    }
                    _ => panic!("unexpected output page"),
                };
                let header = serde_json::json!({"stdout": stdout.len(), "stderr": stderr.len(), "more": true, "cut": cut});
                ([("content-type", "application/octet-stream")], dvm_run::api::encode_frame(&header, &[stdout, stderr].concat()))
            }
        }))).await;
    let sandbox = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    let output = sandbox.output().await.unwrap();
    assert_eq!(output.stdout.bytes(), [data.as_slice(), &[0, 255]].concat());
    assert_eq!(output.stderr.bytes(), [data.as_slice(), &[128]].concat());
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn an_event_of_a_kind_made_since_is_passed_over() {
    let told = [
        r#"{"kind":"ready"}"#,
        r#"{"kind":"moved","run":7}"#,
        r#"{"kind":"runners"}"#,
    ];
    let told = told.map(|event| format!("data: {event}\n\n")).concat();
    let client = controller(Router::new().route("/api/events", get(|| async { told }))).await;
    let mut events = client.events(Following::default());
    assert_eq!(events.next().await.unwrap(), ControllerEvent::Ready);
    assert_eq!(events.next().await.unwrap(), ControllerEvent::Runners);
}

fn sample_stop(thread: u64, event: u64, ns: u64, name: &str) -> DvmStop {
    DvmStop {
        thread,
        process: 1,
        operations: event,
        event,
        recording_ns: Some(ns),
        at: StopEvent::Syscall {
            number: 59,
            name: name.to_owned(),
            args: Default::default(),
            decoded: Vec::new(),
        },
        stats: HashMap::from([("syscalls".to_owned(), event)]),
    }
}

#[tokio::test]
async fn seek_step_and_files_use_stateless_point_routes() {
    use axum::extract::Query;
    use std::sync::Mutex;

    let seeks = Arc::new(Mutex::new(Vec::<SeekSandbox>::new()));
    let recorded_seeks = seeks.clone();
    let step_calls = Arc::new(AtomicUsize::new(0));
    let step_count = step_calls.clone();

    let router = Router::new()
        .route(
            "/api/sandboxes/1",
            get(|| async { sandbox(RunState::Exited { code: 0 }) }),
        )
        .route(
            "/api/sandboxes/1/points/seek",
            post(move |Json(body): Json<SeekSandbox>| {
                let recorded_seeks = recorded_seeks.clone();
                async move {
                    let target = body.target;
                    recorded_seeks.lock().unwrap().push(body);
                    match target {
                        SeekTarget::AtNs { ns } => Json(sample_stop(7, 10, ns, "openat")),
                        SeekTarget::Event { thread, event } => {
                            Json(sample_stop(thread, event, 500, "openat"))
                        }
                        SeekTarget::End => Json(DvmStop {
                            thread: 7,
                            process: 1,
                            operations: 99,
                            event: 99,
                            recording_ns: Some(999),
                            at: StopEvent::Arrival {
                                rip: "0x401234".to_owned(),
                            },
                            stats: HashMap::from([("syscalls".to_owned(), 99)]),
                        }),
                    }
                }
            }),
        )
        .route(
            "/api/sandboxes/1/points/step",
            post(move |Json(body): Json<StepPoint>| {
                let n = step_count.fetch_add(1, Ordering::SeqCst);
                async move {
                    match n {
                        0 => {
                            assert_eq!((body.thread, body.event), (7, 10));
                            Json(Some(sample_stop(7, 20, 900, "read")))
                        }
                        _ => {
                            assert_eq!((body.thread, body.event), (7, 20));
                            Json(None::<DvmStop>)
                        }
                    }
                }
            }),
        )
        .route(
            "/api/sandboxes/1/fs/stat",
            get(|Query(query): Query<HashMap<String, String>>| async move {
                assert_eq!(query["thread"], "7");
                assert_eq!(query["event"], "10");
                assert_eq!(query["path"], "/etc/hosts");
                assert_eq!(query["follow_symlinks"], "false");
                Json(FileStatus {
                    kind: FileType::Regular,
                    mode: 0o644,
                    uid: 0,
                    gid: 0,
                    size: 5,
                    links: 1,
                    mtime: FileTime(0, 0),
                    ctime: FileTime(0, 0),
                    target: None,
                    mount: None,
                })
            }),
        )
        .route(
            "/api/sandboxes/1/fs/list",
            get(|Query(query): Query<HashMap<String, String>>| async move {
                assert_eq!(query["thread"], "7");
                assert_eq!(query["event"], "10");
                assert_eq!(query["path"], "/etc");
                Json(vec![PathDirectoryEntry {
                    name: "hosts".to_owned(),
                    raw_name: FileName::from("hosts"),
                    kind: FileType::Regular,
                }])
            }),
        )
        .route(
            "/api/sandboxes/1/fs/read",
            get(|Query(query): Query<HashMap<String, String>>| async move {
                assert_eq!(query["thread"], "7");
                assert_eq!(query["event"], "10");
                assert_eq!(query["path"], "/etc/hosts");
                b"hello".to_vec()
            }),
        );

    let client = controller(router).await;
    let sbx = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    assert_eq!(sbx.spec().name(), "alpine");

    let p1 = sbx
        .seek_at_ns(500)
        .watch(WatchPoint::FileSyscalls)
        .await
        .unwrap();
    assert_eq!((p1.thread(), p1.event(), p1.ns()), (7, 10, Some(500)));

    let p2 = p1.step().await.unwrap().expect("second stop");
    assert_eq!(p2.event(), 20);
    assert!(p2.step().await.unwrap().is_none());

    let stat = p1.stat("/etc/hosts").follow_symlinks(false).await.unwrap();
    assert_eq!(stat.size, 5);
    assert_eq!(p1.list_dir("/etc").await.unwrap()[0].name, "hosts");
    assert_eq!(p1.read_file("/etc/hosts").await.unwrap(), b"hello");

    let back = sbx.seek_event(p2.thread(), p2.event()).await.unwrap();
    assert_eq!((back.thread(), back.event()), (7, 20));

    let end = sbx.seek_end().await.unwrap();
    assert_eq!(
        end.at(),
        &StopEvent::Arrival {
            rip: "0x401234".to_owned(),
        }
    );
    let recorded = seeks.lock().unwrap();
    assert_eq!(
        recorded.iter().map(|s| s.target).collect::<Vec<_>>(),
        vec![
            SeekTarget::AtNs { ns: 500 },
            SeekTarget::Event {
                thread: 7,
                event: 20
            },
            SeekTarget::End
        ]
    );
    assert_eq!(
        dvm_run::api::WatchPoints::from(recorded[0].watches.clone()).as_slice(),
        &[WatchPoint::FileSyscalls]
    );
}

fn branch(id: i64, state: RunState, version: u64, from: BranchedFrom) -> Json<Sandbox> {
    let Json(mut branch) = sandbox(state);
    branch.id = SandboxId::new(id);
    branch.run.version = version;
    branch.branched_from = Some(from);
    Json(branch)
}

fn from(event: u64, recording_ns: Option<u64>) -> BranchedFrom {
    BranchedFrom {
        sandbox: SandboxId::new(1),
        thread: 7,
        event,
        recording_ns,
        switched_at: recording_ns.map(|_| Timestamp::from_unix_millis(0)),
    }
}

#[tokio::test]
async fn a_branch_is_answered_once_it_switched_to_live_and_a_refusal_keeps_its_reason() {
    use axum::extract::Query;
    use std::sync::Mutex;

    let branches = Arc::new(Mutex::new(Vec::<BranchSandbox>::new()));
    let recorded = branches.clone();
    let router = Router::new()
        .route(
            "/api/sandboxes/1",
            get(|| async { sandbox(RunState::Exited { code: 0 }) }),
        )
        .route(
            "/api/sandboxes/1/points/seek",
            post(|| async { Json(sample_stop(7, 10, 500, "openat")) }),
        )
        .route(
            "/api/sandboxes/1/branch",
            post(move |Json(body): Json<BranchSandbox>| {
                recorded.lock().unwrap().push(body);
                async move {
                    match body.event {
                        0 => Err((
                            StatusCode::CONFLICT,
                            Json(ApiError {
                                message: "the sandbox hasn't ended".to_owned(),
                            }),
                        )),
                        1 => Ok(branch(4, RunState::Running, 1, from(1, None))),
                        event => Ok(branch(3, RunState::Running, 1, from(event, None))),
                    }
                }
            }),
        )
        .route(
            "/api/sandboxes/3",
            get(|Query(query): Query<HashMap<String, String>>| async move {
                assert_eq!(query["newer_than"], "1");
                branch(3, RunState::Running, 2, from(12, Some(900)))
            }),
        )
        .route(
            "/api/sandboxes/4",
            get(|| async {
                let failed = RunState::Failed {
                    reason: "the sandbox it branches from is gone".to_owned(),
                };
                branch(4, failed, 2, from(1, None))
            }),
        );
    let client = controller(router).await;
    let parent = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    assert_eq!(parent.branched_from(), None);

    let branched = parent.branch(7, 10).await.unwrap();
    assert_eq!(branched.id(), SandboxId::new(3));
    assert_eq!(branched.branched_from(), Some(from(12, Some(900))));
    let point = parent.seek_at_ns(500).await.unwrap();
    assert_eq!(point.branch().await.unwrap().id(), SandboxId::new(3));
    assert!(matches!(
        parent.branch(7, 1).await,
        Err(Error::SandboxFailed { reason, .. }) if reason == "the sandbox it branches from is gone"
    ));
    assert!(matches!(
        parent.branch(7, 0).await,
        Err(Error::Conflict { reason }) if reason == "the sandbox hasn't ended"
    ));
    assert_eq!(
        *branches.lock().unwrap(),
        [(7, 10), (7, 10), (7, 1), (7, 0)].map(|(thread, event)| BranchSandbox { thread, event })
    );
}

#[tokio::test]
async fn many_branches_are_made_once_though_an_answer_is_lost_and_a_history_reads_as_sent() {
    use dvm_run::api::{BranchBatch, BranchMany};
    use serde_json::{Value, json};
    use std::sync::Mutex;

    let bodies = Arc::new(Mutex::new(Vec::<Value>::new()));
    let recorded = bodies.clone();
    let keys = Arc::new(Mutex::new(Vec::new()));
    let named = keys.clone();
    let history = json!({
        "root": 1,
        "nodes": [
            {"id": 1, "run": null, "branched_from": null, "requested": null, "length_us": null},
            {
                "id": 3,
                "run": run(RunState::Exited { code: 0 }),
                "branched_from": from(12, Some(900)),
                "requested": {"thread": 7, "event": 10},
                "length_us": 1500,
            },
        ],
    });
    let served = history.clone();
    let router = Router::new()
        .route(
            "/api/sandboxes/1",
            get(|| async { sandbox(RunState::Exited { code: 0 }) }),
        )
        .route(
            "/api/sandboxes/1/points/seek",
            post(|| async { Json(sample_stop(7, 11, 500, "openat")) }),
        )
        .route(
            "/api/sandboxes/1/branches",
            post(move |uri: axum::http::Uri, Json(body): Json<Value>| {
                named.lock().unwrap().push(uri.query().unwrap().to_owned());
                let mut bodies = recorded.lock().unwrap();
                bodies.push(body);
                let answer = match bodies.len() {
                    1 => Err(StatusCode::BAD_GATEWAY),
                    _ => Ok((StatusCode::CREATED, Json(json!({"sandboxes": [6, 5]})))),
                };
                async move { answer }
            }),
        )
        .route(
            "/api/sandboxes/1/history",
            get(move || {
                let served = served.clone();
                async move { Json(served) }
            }),
        )
        .route(
            "/api/sandboxes/{id}/stop",
            post(|| async { Json(run(RunState::Stopped)) }),
        );
    let client = controller(router).await;
    let parent = SandboxId::new(1);
    let at = BranchSandbox {
        thread: 7,
        event: 10,
    };
    assert_eq!(
        client
            .branch_many(parent, &BranchMany { at, count: 2 })
            .await
            .unwrap(),
        BranchBatch {
            sandboxes: vec![SandboxId::new(6), SandboxId::new(5)]
        }
    );

    let ids = |branches: Vec<dvm_run::Branch>| {
        branches
            .iter()
            .map(|branch| branch.id().get())
            .collect::<Vec<_>>()
    };
    let parent = client.connect_sandbox(parent).await.unwrap();
    assert_eq!(ids(parent.branch_many(7, 10, 2).await.unwrap()), [6, 5]);
    let point = parent.seek_event(7, 11).await.unwrap();
    assert_eq!(ids(point.branch_many(2).await.unwrap()), [6, 5]);
    let asked = |event: u64| json!({"at": {"thread": 7, "event": event}, "count": 2});
    assert_eq!(
        *bodies.lock().unwrap(),
        [asked(10), asked(10), asked(10), asked(11)]
    );
    let keys = std::mem::take(&mut *keys.lock().unwrap());
    assert!(keys[0].starts_with("key="));
    assert_eq!(keys[0], keys[1]);
    assert_eq!(keys.iter().collect::<HashSet<_>>().len(), 3);

    let read = parent.history().await.unwrap();
    assert_eq!(
        read,
        client.sandbox_history(SandboxId::new(1)).await.unwrap()
    );
    assert_eq!(read.root, SandboxId::new(1));
    assert!(read.nodes[0].run.is_none());
    assert_eq!(serde_json::to_value(&read).unwrap(), history);
}

/// A parent, 1, branched into 5, live and taking commands, its inherited
/// input 123 bytes long; 7, failing as it replays; 8, whose answer isn't a
/// sandbox; and any other, queued for good, each wait for it on `waiting`.
/// The id of each stop asked for goes on `stops`, and the offset and
/// request id of each command sent to 5 on `commands`.
fn branching(
    children: &'static [i64],
    stops: tokio::sync::mpsc::UnboundedSender<i64>,
    waiting: tokio::sync::mpsc::UnboundedSender<i64>,
    commands: tokio::sync::mpsc::UnboundedSender<(u64, u64)>,
) -> Router {
    use axum::body::Bytes;
    use axum::extract::{Path, Query};
    use axum::response::IntoResponse;
    use dvm_run::api::{FrameDecoder, SandboxInput, SandboxInputState, SandboxRequest};

    let child = |id: i64, state: RunState, version: u64, recording_ns: Option<u64>| {
        let mut child = branch(id, state, version, from(10, recording_ns));
        if id == 5 {
            let draft = SandboxDraft {
                image: "alpine:3.20".to_owned(),
                ..SandboxDraft::default()
            };
            child.0.spec = SandboxSpec::try_from(draft).unwrap();
        }
        child.into_response()
    };
    Router::new()
        .route(
            "/api/sandboxes/1/branches",
            post(move || async move {
                (
                    StatusCode::CREATED,
                    Json(serde_json::json!({ "sandboxes": children })),
                )
            }),
        )
        .route(
            "/api/sandboxes/{id}",
            get(
                move |Path(id): Path<i64>, Query(query): Query<HashMap<String, String>>| {
                    let waiting = waiting.clone();
                    async move {
                        let polled = query.contains_key("newer_than");
                        let failed = RunState::Failed {
                            reason: "the replay diverged".to_owned(),
                        };
                        match (id, polled) {
                            (1, _) => sandbox(RunState::Exited { code: 0 }).into_response(),
                            (5, _) => child(5, RunState::Running, 2, Some(900)),
                            (7, false) => child(7, RunState::Running, 1, None),
                            (7, true) => child(7, failed, 2, None),
                            (8, _) => "not a sandbox".into_response(),
                            (id, false) => child(id, RunState::Queued, 1, None),
                            (id, true) => {
                                waiting.send(id).unwrap();
                                std::future::pending().await
                            }
                        }
                    }
                },
            ),
        )
        .route(
            "/api/sandboxes/{id}/stop",
            post(move |Path(id): Path<i64>| {
                stops.send(id).unwrap();
                async { Json(run(RunState::Stopped)) }
            }),
        )
        .route(
            "/api/sandboxes/5/input",
            post(move |Query(input): Query<SandboxInput>, body: Bytes| {
                if !body.is_empty() {
                    let mut decoder = FrameDecoder::default();
                    decoder.push(&body);
                    let request = decoder.next_frame::<SandboxRequest>().unwrap().unwrap();
                    commands.send((input.offset, request.header.id)).unwrap();
                }
                let length = 123 + body.len() as u64;
                async move {
                    Json(SandboxInputState {
                        length,
                        answered: 0,
                    })
                }
            }),
        )
        .route(
            "/api/sandboxes/5/output",
            get(std::future::pending::<Vec<u8>>),
        )
}

#[tokio::test]
async fn each_of_many_branches_runs_live_on_its_own_or_says_why_not() {
    use tokio::sync::mpsc::unbounded_channel;

    let (stops, mut stopped) = unbounded_channel();
    let (waiting, mut waits) = unbounded_channel();
    let (commands, mut sent) = unbounded_channel();
    let client = controller(branching(&[5, 6, 7, 8], stops, waiting, commands)).await;
    let parent = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    let [five, six, seven, eight]: [dvm_run::Branch; 4] = parent
        .branch_many(7, 10, 4)
        .await
        .unwrap()
        .try_into()
        .unwrap();

    let six = tokio::spawn(six.ready());
    assert_eq!(waits.recv().await, Some(6));
    let five = five.ready().await.unwrap();
    assert_eq!(five.branched_from(), Some(from(10, Some(900))));
    let command = tokio::spawn(five.start("echo").into_future());
    assert_eq!(sent.recv().await, Some((123, 123)));
    command.abort();
    drop(five);

    assert!(matches!(
        seven.ready().await,
        Err(Error::SandboxFailed { sandbox, reason })
            if sandbox == SandboxId::new(7) && reason == "the replay diverged"
    ));
    assert!(matches!(eight.ready().await, Err(Error::Unexpected(_))));
    assert!(!six.is_finished());
    six.abort();

    let mut given_up = Vec::new();
    for _ in 0..3 {
        given_up.extend(stopped.recv().await);
    }
    given_up.sort();
    assert_eq!(given_up, [6, 7, 8]);
}

#[tokio::test]
async fn a_branch_stopped_or_dropped_before_its_ready_is_stopped_once() {
    use tokio::sync::mpsc::unbounded_channel;

    let (stops, mut stopped) = unbounded_channel();
    let (waiting, _waits) = unbounded_channel();
    let (commands, _sent) = unbounded_channel();
    let client = controller(branching(&[6, 9], stops, waiting, commands)).await;
    let parent = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    let [six, nine]: [dvm_run::Branch; 2] = parent
        .branch_many(7, 10, 2)
        .await
        .unwrap()
        .try_into()
        .unwrap();
    nine.stop().await.unwrap();
    assert_eq!(stopped.try_recv(), Ok(9));
    drop(six);
    assert_eq!(stopped.recv().await, Some(6));
}

#[tokio::test]
async fn a_sandbox_given_up_on_before_its_answer_came_is_stopped() {
    use std::future::IntoFuture;
    use tokio::sync::mpsc::unbounded_channel;

    let (asks, mut asked) = unbounded_channel();
    let (stops, mut stopped) = unbounded_channel();
    let answer = Arc::new(tokio::sync::Notify::new());
    let answered = answer.clone();
    let router = Router::new()
        .route(
            "/api/sandboxes",
            post(move || {
                asks.send(()).unwrap();
                async move {
                    answered.notified().await;
                    sandbox(RunState::Running)
                }
            }),
        )
        .route(
            "/api/sandboxes/1/stop",
            post(move || {
                stops.send(()).unwrap();
                async { Json(run(RunState::Stopped)) }
            }),
        );
    let client = controller(router).await;
    let creating = tokio::spawn(client.create_sandbox("alpine").into_future());
    asked.recv().await.unwrap();
    creating.abort();
    assert!(creating.await.unwrap_err().is_cancelled());
    answer.notify_one();
    let stop = tokio::time::timeout(std::time::Duration::from_secs(4), stopped.recv()).await;
    assert!(stop.is_ok(), "nothing stopped it");
}

/// Machine 1: its first boot, 1, a running session until its reboot is
/// accepted, then stopped; 2, the boot after it, queued when the reboot
/// answers, then running; and any other, an earlier boot, which can't
/// reboot. The first reboot of 1 is lost to a gateway. Each reboot asked
/// for goes on `reboots`, and the id each input reaches on `inputs`.
fn rebooting(reboots: Arc<AtomicUsize>, inputs: tokio::sync::mpsc::UnboundedSender<i64>) -> Router {
    use axum::body::Bytes;
    use axum::extract::{Path, Query};
    use axum::response::IntoResponse;
    use dvm_run::api::{SandboxInput, SandboxInputState};

    let session = |id: i64, state: RunState, version: u64| {
        let draft = SandboxDraft {
            image: "alpine:3.20".to_owned(),
            ..SandboxDraft::default()
        };
        let Json(mut session) = sandbox(state);
        session.id = SandboxId::new(id);
        session.run.id = RunId::new(id);
        session.run.version = version;
        session.spec = SandboxSpec::try_from(draft).unwrap();
        Json(session)
    };
    let accepted = reboots.clone();
    Router::new()
        .route(
            "/api/sandboxes/{id}",
            get(
                move |Path(id): Path<i64>, Query(query): Query<HashMap<String, String>>| async move {
                    match (id, query.contains_key("newer_than")) {
                        (1, _) if accepted.load(Ordering::SeqCst) < 2 => {
                            session(1, RunState::Running, 1)
                        }
                        (1, _) => session(1, RunState::Stopped, 3),
                        (2, false) => session(2, RunState::Queued, 1),
                        (2, true) => session(2, RunState::Running, 2),
                        (id, _) => session(id, RunState::Stopped, 3),
                    }
                },
            ),
        )
        .route(
            "/api/sandboxes/{id}/boots",
            get(|Path(id): Path<i64>| async move {
                Json(serde_json::json!({
                    "machine": 1,
                    "current": 2,
                    "boots": [
                        {"sandbox": 1, "release": "0.9.1"},
                        {"sandbox": 2, "release": "0.9.1"},
                    ],
                    "can_reboot": id == 2,
                }))
            }),
        )
        .route(
            "/api/sandboxes/{id}/reboot",
            post(move |Path(id): Path<i64>, body: Bytes| {
                assert!(body.is_empty());
                let attempt = reboots.fetch_add(1, Ordering::SeqCst);
                async move {
                    match (id, attempt) {
                        (1, 0) => StatusCode::BAD_GATEWAY.into_response(),
                        (1, _) => (StatusCode::CREATED, session(2, RunState::Queued, 1))
                            .into_response(),
                        _ => (
                            StatusCode::CONFLICT,
                            Json(ApiError {
                                message: "sandbox 9 is an earlier boot of its machine".to_owned(),
                            }),
                        )
                            .into_response(),
                    }
                }
            }),
        )
        .route(
            "/api/sandboxes/{id}/input",
            post(
                move |Path(id): Path<i64>, Query(input): Query<SandboxInput>, body: Bytes| {
                    inputs.send(id).unwrap();
                    async move {
                        if id == 1 {
                            return Err(StatusCode::CONFLICT);
                        }
                        Ok(Json(SandboxInputState {
                            answered: 0,
                            length: input.offset + body.len() as u64,
                        }))
                    }
                },
            ),
        )
        .route(
            "/api/sandboxes/{id}/output",
            get(std::future::pending::<Vec<u8>>),
        )
}

#[tokio::test(start_paused = true)]
async fn a_reboot_is_retried_answers_a_new_handle_and_leaves_the_old_one_on_its_recording() {
    use dvm_run::api::{SandboxBoot, SandboxBoots};
    use tokio::sync::mpsc::unbounded_channel;

    let reboots = Arc::new(AtomicUsize::new(0));
    let (inputs, mut reached) = unbounded_channel();
    let client = controller(rebooting(reboots.clone(), inputs)).await;
    let first = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    assert_eq!(first.state().await.unwrap(), RunState::Running);

    let next = first.reboot().await.unwrap();
    assert_eq!(reboots.load(Ordering::SeqCst), 2);
    assert_eq!(next.id(), SandboxId::new(2));
    assert_eq!(first.id(), SandboxId::new(1));

    let boots = |can_reboot| SandboxBoots {
        machine: SandboxId::new(1),
        current: SandboxId::new(2),
        boots: [1, 2]
            .map(|id| SandboxBoot {
                sandbox: SandboxId::new(id),
                release: Some("0.9.1".to_owned()),
            })
            .into(),
        can_reboot,
        upgrade_to: None,
    };
    assert_eq!(first.boots().await.unwrap(), boots(false));
    assert_eq!(next.boots().await.unwrap(), boots(true));
    assert_eq!(
        client.sandbox_boots(SandboxId::new(2)).await.unwrap(),
        boots(true)
    );

    assert!(matches!(
        first.write_file("/notes", b"late").await,
        Err(Error::SandboxEnded { sandbox, state: RunState::Stopped }) if sandbox == SandboxId::new(1)
    ));
    assert_eq!(reached.try_recv(), Ok(1));
    assert!(reached.try_recv().is_err());
    let write = tokio::spawn(next.write_file("/notes", b"kept").into_future());
    assert_eq!(reached.recv().await, Some(2));
    write.abort();

    let earlier = client.connect_sandbox(SandboxId::new(9)).await.unwrap();
    assert!(matches!(
        earlier.reboot().await,
        Err(Error::Conflict { reason }) if reason == "sandbox 9 is an earlier boot of its machine"
    ));
    assert!(matches!(
        client.reboot_sandbox(SandboxId::new(9)).await,
        Err(Error::Conflict { .. })
    ));
    assert_eq!(reboots.load(Ordering::SeqCst), 4);
}

const OFFERED: &str = "dvm-2026-12-20-1";

/// Machine 1, whose boot 1 is a running session on dvm-2026-12-05-1 that
/// is offered an upgrade, and whose boot 2 is queued when the upgrade
/// answers, then running. The first upgrade to the offered release is
/// lost to a gateway, and any other release is refused. Each release asked
/// for goes on `upgrades`.
fn upgrading(upgrades: tokio::sync::mpsc::UnboundedSender<String>) -> Router {
    use axum::extract::{Path, Query};
    use axum::response::IntoResponse;
    use dvm_run::api::SandboxUpgrade;

    let session = |id: i64, state: RunState, version: u64| {
        let Json(mut session) = sandbox(state);
        session.id = SandboxId::new(id);
        session.run.id = RunId::new(id);
        session.run.version = version;
        Json(session)
    };
    let accepted = Arc::new(AtomicUsize::new(0));
    Router::new()
        .route(
            "/api/sandboxes/{id}",
            get(
                move |Path(id): Path<i64>, Query(query): Query<HashMap<String, String>>| async move {
                    match (id, query.contains_key("newer_than")) {
                        (1, _) => session(1, RunState::Running, 1),
                        (_, false) => session(id, RunState::Queued, 1),
                        (_, true) => session(id, RunState::Running, 2),
                    }
                },
            ),
        )
        .route(
            "/api/sandboxes/{id}/boots",
            get(|Path(id): Path<i64>| async move {
                let mut boots = serde_json::json!({
                    "machine": 1,
                    "current": 2,
                    "boots": [
                        {"sandbox": 1, "release": "dvm-2026-12-05-1"},
                        {"sandbox": 2, "release": OFFERED},
                    ],
                    "can_reboot": id == 2,
                });
                if id == 1 {
                    boots["upgrade_to"] = OFFERED.into();
                }
                Json(boots)
            }),
        )
        .route(
            "/api/sandboxes/{id}/upgrade",
            post(move |Json(upgrade): Json<SandboxUpgrade>| {
                let offered = upgrade.release == OFFERED;
                upgrades.send(upgrade.release).unwrap();
                let attempt = offered.then(|| accepted.fetch_add(1, Ordering::SeqCst));
                async move {
                    match attempt {
                        Some(0) => StatusCode::BAD_GATEWAY.into_response(),
                        Some(_) => (StatusCode::CREATED, session(2, RunState::Queued, 1))
                            .into_response(),
                        None => (
                            StatusCode::CONFLICT,
                            Json(ApiError {
                                message: "dvm-2026-12-05-1 isn't offered to sandbox 1".to_owned(),
                            }),
                        )
                            .into_response(),
                    }
                }
            }),
        )
}

#[tokio::test(start_paused = true)]
async fn an_upgrade_sends_only_the_release_named_is_retried_and_answers_its_boot() {
    let (upgrades, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let client = controller(upgrading(upgrades)).await;
    let first = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    let offered = first.boots().await.unwrap().upgrade_to.unwrap();
    assert_eq!(offered, OFFERED);

    assert!(matches!(
        first.upgrade("dvm-2026-12-05-1").await,
        Err(Error::Conflict { reason }) if reason == "dvm-2026-12-05-1 isn't offered to sandbox 1"
    ));
    let next = first.upgrade(&offered).await.unwrap();
    assert_eq!(
        (first.id(), next.id()),
        (SandboxId::new(1), SandboxId::new(2))
    );
    for release in ["dvm-2026-12-05-1", OFFERED, OFFERED] {
        assert_eq!(asked.try_recv().unwrap(), release);
    }
    assert!(asked.try_recv().is_err());

    let boots = next.boots().await.unwrap();
    assert_eq!((boots.current, boots.upgrade_to), (next.id(), None));
    let again = client.upgrade_sandbox(first.id(), OFFERED).await.unwrap();
    assert_eq!(again.id, next.id());
    assert_eq!(asked.try_recv().unwrap(), OFFERED);
}

#[tokio::test]
async fn a_controller_without_upgrades_refuses_one_and_reboots_nothing() {
    let rebooted = Arc::new(AtomicUsize::new(0));
    let reboots = rebooted.clone();
    let client = controller(
        Router::new()
            .route(
                "/api/sandboxes/1",
                get(|| async { sandbox(RunState::Running) }),
            )
            .route(
                "/api/sandboxes/1/reboot",
                post(move || async move {
                    reboots.fetch_add(1, Ordering::SeqCst);
                    StatusCode::CREATED
                }),
            ),
    )
    .await;
    let first = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    assert!(matches!(
        first.upgrade(OFFERED).await,
        Err(Error::NotFound { .. })
    ));
    assert!(matches!(
        client.upgrade_sandbox(first.id(), OFFERED).await,
        Err(Error::NotFound { .. })
    ));
    assert_eq!(rebooted.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn idempotent_calls_retry_transient_transport_body_and_gateway_errors() {
    use axum::body::Body;
    use axum::extract::Query;
    use axum::response::IntoResponse;

    let gets = Arc::new(AtomicUsize::new(0));
    let get_count = gets.clone();
    let seeks = Arc::new(AtomicUsize::new(0));
    let seek_count = seeks.clone();
    let inputs = Arc::new(AtomicUsize::new(0));
    let input_count = inputs.clone();
    let posted = inputs.clone();

    let router = Router::new()
        .route(
            "/api/sandboxes/1",
            get(move || {
                let attempt = get_count.fetch_add(1, Ordering::SeqCst);
                async move {
                    match attempt {
                        0 => StatusCode::BAD_GATEWAY.into_response(),
                        1 => (
                            StatusCode::SERVICE_UNAVAILABLE,
                            [(axum::http::header::RETRY_AFTER, "2")],
                            "Service Unavailable",
                        )
                            .into_response(),
                        _ => sandbox(RunState::Exited { code: 0 }).into_response(),
                    }
                }
            }),
        )
        .route(
            "/api/sandboxes/1/points/seek",
            post(move || {
                let attempt = seek_count.fetch_add(1, Ordering::SeqCst);
                async move {
                    if attempt == 0 {
                        StatusCode::GATEWAY_TIMEOUT.into_response()
                    } else {
                        Json(sample_stop(7, 10, 0, "openat")).into_response()
                    }
                }
            }),
        )
        .route(
            "/api/sandboxes/2",
            get(|| async {
                let draft = SandboxDraft {
                    name: "session".to_owned(),
                    image: "alpine:3.20".to_owned(),
                    ..SandboxDraft::default()
                };
                Json(Sandbox {
                    id: SandboxId::new(2),
                    owner: None,
                    spec: SandboxSpec::try_from(draft).unwrap(),
                    run: run(RunState::Exited { code: 0 }),
                    branched_from: None,
                    build: None,
                })
            }),
        )
        .route(
            "/api/sandboxes/2/input",
            post(
                move |Query(query): Query<dvm_run::api::SandboxInput>, body: axum::body::Bytes| {
                    let attempt = input_count.fetch_add(1, Ordering::SeqCst);
                    async move {
                        if attempt == 0 {
                            return StatusCode::BAD_GATEWAY.into_response();
                        }
                        Json(dvm_run::api::SandboxInputState {
                            answered: 0,
                            length: query.offset + body.len() as u64,
                        })
                        .into_response()
                    }
                },
            ),
        )
        .route(
            "/api/sandboxes/2/output",
            get(move |Query(query): Query<HashMap<String, u64>>| {
                let inputs = posted.clone();
                async move {
                    if query["offset"] > 0 {
                        std::future::pending::<()>().await;
                    }
                    while inputs.load(Ordering::SeqCst) < 3 {
                        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                    }
                    let end =
                        dvm_run::api::encode_frame(&serde_json::json!({"id": 0, "end": true}), &[]);
                    let header = serde_json::json!({
                        "stdout": end.len(), "stderr": 0, "more": true, "cut": false
                    });
                    Body::from(dvm_run::api::encode_frame(&header, &end))
                }
            }),
        );

    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let start = tokio::time::Instant::now();
    let client = controller(router).await;
    let sbx = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    let _point = sbx.seek_end().await.unwrap();

    let session = client.connect_sandbox(SandboxId::new(2)).await.unwrap();
    assert!(session.read_file("/empty").await.unwrap().is_empty());

    let cut_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let cut_addr = cut_listener.local_addr().unwrap();
    let reads = Arc::new(AtomicUsize::new(0));
    let read_count = reads.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = cut_listener.accept().await {
            let mut buf = [0u8; 512];
            let n = socket.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]);
            if request.starts_with("GET /api/sandboxes/1 ") {
                let body = serde_json::to_vec(&sandbox(RunState::Exited { code: 0 }).0).unwrap();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                socket.write_all(&body).await.unwrap();
            } else if request.starts_with("POST /api/sandboxes/1/points/seek ") {
                let body = serde_json::to_vec(&sample_stop(7, 10, 0, "openat")).unwrap();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                );
                socket.write_all(head.as_bytes()).await.unwrap();
                socket.write_all(&body).await.unwrap();
            } else {
                let attempt = read_count.fetch_add(1, Ordering::SeqCst);
                let payload: &[u8] = if attempt == 0 { b"he" } else { b"hello" };
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 5\r\n\r\n")
                    .await
                    .unwrap();
                socket.write_all(payload).await.unwrap();
            }
            drop(socket);
        }
    });
    let cut_client = Client::new(format!("http://{cut_addr}"), "dvm_test");
    let cut_point = cut_client
        .connect_sandbox(SandboxId::new(1))
        .await
        .unwrap()
        .seek_end()
        .await
        .unwrap();
    assert_eq!(cut_point.read_file("/etc/hosts").await.unwrap(), b"hello");

    assert_eq!(gets.load(Ordering::SeqCst), 3);
    assert_eq!(seeks.load(Ordering::SeqCst), 2);
    assert_eq!(reads.load(Ordering::SeqCst), 2);
    assert_eq!(inputs.load(Ordering::SeqCst), 3);
    assert!(start.elapsed() >= std::time::Duration::from_millis(2_400));
}

#[tokio::test(start_paused = true)]
async fn a_deletion_whose_answer_was_lost_is_done_once_nothing_is_left() {
    use axum::extract::Path;
    use axum::response::IntoResponse;

    let asked = Arc::new(Mutex::new(HashSet::new()));
    let router = Router::new().route(
        "/api/keys/{id}",
        axum::routing::delete(move |Path(id): Path<i64>| {
            let is_first = asked.lock().unwrap().insert(id);
            async move {
                match id {
                    1 if is_first => {
                        let cut = stream::iter([Err::<Vec<u8>, _>(std::io::Error::other("cut"))]);
                        Body::from_stream(cut).into_response()
                    }
                    2 if is_first => StatusCode::TOO_MANY_REQUESTS.into_response(),
                    _ => StatusCode::NOT_FOUND.into_response(),
                }
            }
        }),
    );
    let client = controller(router).await;
    client.revoke_api_key(1).await.unwrap();
    for refused_or_never_there in [2, 3] {
        let answer = client.revoke_api_key(refused_or_never_there).await;
        assert!(matches!(answer, Err(Error::NotFound { .. })));
    }
}

/// Each answer is cut short once. Asked again with the same key, dvm.run gives
/// what it had made.
#[tokio::test]
async fn what_makes_a_machine_is_asked_for_again_with_its_key() {
    use axum::response::{IntoResponse, Response};

    let build = serde_json::json!({
        "id": 1, "installable": ".#tool", "source": null, "cpus": 1, "memory_mib": 1024,
        "state": {"kind": "preparing"}, "inputs": null, "recording": null, "started_from": null,
        "derivation": null, "reused": null, "outputs": [], "earlier": null, "artifact": null,
        "created_at": 0, "ended_at": null, "version": 1,
    });
    let build = serde_json::to_vec(&build).unwrap();
    let made = serde_json::to_vec(&sandbox(RunState::Exited { code: 0 }).0).unwrap();
    let asked: Arc<Mutex<Vec<(axum::http::Uri, axum::body::Bytes)>>> = Arc::default();
    let answering = |answer: Vec<u8>| {
        let asked = asked.clone();
        post(
            move |uri: axum::http::Uri, body: axum::body::Bytes| async move {
                let mut asked = asked.lock().unwrap();
                asked.push((uri, body));
                if asked.len().is_multiple_of(2) {
                    return answer.into_response();
                }
                let cut = [Ok(answer[..9].to_vec()), Err(std::io::Error::other("cut"))];
                Response::new(Body::from_stream(stream::iter(cut)))
            },
        )
    };
    let router = Router::new()
        .route("/api/builds", answering(build))
        .route("/api/sandboxes", answering(made));
    let client = controller(router).await;
    let build = serde_json::json!({"installable": ".#tool", "cpus": 1, "memory_mib": 1024});
    let build = serde_json::from_value(build).unwrap();
    client.create_build(&build, vec![7]).await.unwrap();
    client.create_sandbox("alpine").await.unwrap();
    client.create_sandbox("alpine").await.unwrap();

    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 6);
    assert_eq!(asked[0].1[..], [7]);
    let mut keys = HashSet::new();
    for twice in asked.chunks(2) {
        assert_eq!(twice[0], twice[1]);
        let (_, key) = twice[0].0.query().unwrap().split_once("key=").unwrap();
        assert!(keys.insert(key.to_owned()));
    }
}

/// A deploy comes as it's paused, and another before it's to go on.
#[tokio::test(start_paused = true)]
async fn a_sandbox_is_paused_and_resumed_through_a_deploy() {
    use axum::response::IntoResponse;

    let state = Arc::new(Mutex::new(RunState::Running));
    let shown = state.clone();
    let asked = Arc::new(AtomicUsize::new(0));
    let asks = asked.clone();
    let act = move |axum::extract::Path(action): axum::extract::Path<RunAction>| async move {
        let ask = asks.fetch_add(1, Ordering::SeqCst);
        // Each call's first six: one more than a single call to `Client` asks.
        let away = (1..7).contains(&ask) || (8..14).contains(&ask);
        if away {
            return StatusCode::BAD_GATEWAY.into_response();
        }
        let mut state = state.lock().unwrap();
        match state.after(action) {
            Ok(after) => *state = after,
            Err(refused) => {
                let message = serde_json::json!({"message": refused.to_string()});
                return (StatusCode::CONFLICT, Json(message)).into_response();
            }
        }
        match ask {
            0 => StatusCode::BAD_GATEWAY.into_response(),
            _ => Json(run(state.clone())).into_response(),
        }
    };
    let router = Router::new()
        .route(
            "/api/sandboxes/1",
            get(move || async move { sandbox(shown.lock().unwrap().clone()) }),
        )
        .route("/api/sandboxes/1/{action}", post(act));
    let client = controller(router).await;
    let paused = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    paused.pause().await.unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 8);
    paused.resume().await.unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 15);
    // No answer was lost: it wasn't this call that did it.
    assert!(matches!(paused.resume().await, Err(Error::Conflict { .. })));
}

/// dvm.run as it is between two deploys: a gateway answers for it, `outage`
/// times. Each request for a sandbox goes on `asked`.
fn deployed(outage: usize, asked: Arc<Mutex<Vec<String>>>) -> Router {
    use axum::response::IntoResponse;

    let create = move |uri: axum::http::Uri| async move {
        let mut asked = asked.lock().unwrap();
        asked.push(uri.query().unwrap().to_owned());
        match asked.len() > outage {
            true => sandbox(RunState::Running).into_response(),
            false => StatusCode::BAD_GATEWAY.into_response(),
        }
    };
    Router::new().route("/api/sandboxes", post(create))
}

#[tokio::test(start_paused = true)]
async fn a_sandbox_is_made_once_through_a_deploy() {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    // Two calls' worth, and a third's first.
    let client = controller(deployed(11, asked.clone())).await;
    client.create_sandbox("alpine").await.unwrap();
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 12);
    assert!(asked.iter().all(|query| *query == asked[0]));
}

#[tokio::test(start_paused = true)]
async fn a_creation_given_up_on_says_whether_it_may_have_been_done() {
    let client = controller(deployed(usize::MAX, Arc::default())).await;
    let lost = client.create_sandbox("alpine").await.unwrap_err();
    assert!(
        lost.to_string()
            .ends_with("tried for 60 s; it may have been done"),
        "{lost}"
    );

    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = closed.local_addr().unwrap();
    drop(closed);
    let client = Client::new(format!("http://{address}"), "dvm_test");
    let build = serde_json::json!({"installable": ".#tool", "cpus": 1, "memory_mib": 1024});
    let build = serde_json::from_value(build).unwrap();
    let unsent = client.create_build(&build, vec![7]).await.unwrap_err();
    assert!(unsent.to_string().ends_with("tried for 60 s"), "{unsent}");
}

#[tokio::test(start_paused = true)]
async fn non_idempotent_posts_retry_only_before_execution_and_a_503_is_asked_again() {
    use axum::response::IntoResponse;
    use tokio::io::AsyncReadExt;

    let dropped_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_addr = dropped_listener.local_addr().unwrap();
    drop(dropped_listener);
    let closed_start = tokio::time::Instant::now();
    let closed_client = Client::new(format!("http://{closed_addr}"), "dvm_test");
    assert!(matches!(
        closed_client.create_sandbox("alpine").await,
        Err(Error::Network { .. })
    ));
    assert!(closed_start.elapsed() >= std::time::Duration::from_millis(1_850));

    let reset_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let reset_addr = reset_listener.local_addr().unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let accepted_count = accepted.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = reset_listener.accept().await {
            accepted_count.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 256];
            let _ = socket.read(&mut buf).await;
            drop(socket);
        }
    });
    let reset_client = Client::new(format!("http://{reset_addr}"), "dvm_test");
    assert!(matches!(
        reset_client.act(SandboxId::new(1), RunAction::Pause).await,
        Err(Error::Network { .. })
    ));
    assert_eq!(accepted.load(Ordering::SeqCst), 1);

    let pause_502 = Arc::new(AtomicUsize::new(0));
    let pause_502_count = pause_502.clone();
    let pause_429 = Arc::new(AtomicUsize::new(0));
    let pause_429_count = pause_429.clone();
    let returning = Arc::new(AtomicUsize::new(0));
    let returning_count = returning.clone();

    let router = Router::new()
        .route(
            "/api/sandboxes/1",
            get(|| async { sandbox(RunState::Running) }),
        )
        .route(
            "/api/sandboxes/1/pause",
            post(move || {
                let attempt = pause_429_count.fetch_add(1, Ordering::SeqCst);
                async move {
                    if attempt == 0 {
                        (
                            StatusCode::TOO_MANY_REQUESTS,
                            [(axum::http::header::RETRY_AFTER, "99")],
                            "rate limited",
                        )
                            .into_response()
                    } else {
                        Json(run(RunState::Paused)).into_response()
                    }
                }
            }),
        )
        .route(
            "/api/sandboxes/2/pause",
            post(move || {
                pause_502_count.fetch_add(1, Ordering::SeqCst);
                async { StatusCode::BAD_GATEWAY }
            }),
        )
        .route(
            "/api/sandboxes/1/points/seek",
            post(|| async { Json(sample_stop(1, 1, 0, "read")) }),
        )
        .route(
            "/api/sandboxes/1/fs/stat",
            get(move || {
                returning_count.fetch_add(1, Ordering::SeqCst);
                async {
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        Json(serde_json::json!({
                            "message": "the sandbox is returning to that point",
                            "stop_error": "returning"
                        })),
                    )
                }
            }),
        );

    let client = controller(router).await;
    let s1 = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    s1.pause().await.unwrap();
    assert_eq!(pause_429.load(Ordering::SeqCst), 2);

    assert!(matches!(
        client.act(SandboxId::new(2), RunAction::Pause).await,
        Err(Error::Refused { status: 502, .. })
    ));
    assert_eq!(pause_502.load(Ordering::SeqCst), 1);

    let point = s1.seek_end().await.unwrap();
    assert!(matches!(
        point.stat("/etc/hosts").await,
        Err(Error::Stop { status: 503, refusal })
            if refusal.stop_error == dvm_run::api::StopError::Returning && refusal.message == "the sandbox is returning to that point"
    ));
    assert_eq!(returning.load(Ordering::SeqCst), 5);
}

#[tokio::test]
async fn a_files_changes_are_asked_for_followed_as_theyre_made_then_downloaded() {
    use axum::extract::{Path, Query};
    use dvm_run::api::{FileChangesExport, FileChangesState};
    use std::sync::Mutex;

    fn made(state: FileChangesState, length: u64, path: &str) -> Json<FileChangesExport> {
        Json(FileChangesExport {
            id: RunId::new(9),
            file: 42,
            path: path.to_owned(),
            state,
            length,
        })
    }
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let (asked_for, followed) = (asked.clone(), asked.clone());
    let router = Router::new()
        .route(
            "/api/sandboxes/1",
            get(|| async { sandbox(RunState::Exited { code: 0 }) }),
        )
        .route(
            "/api/sandboxes/1/points/seek",
            post(|| async { Json(sample_stop(7, 10, 500, "openat")) }),
        )
        .route(
            "/api/sandboxes/1/fs/changes",
            post(move |Query(query): Query<HashMap<String, String>>| {
                let path = query["path"].clone();
                asked_for
                    .lock()
                    .unwrap()
                    .push(format!("{} {} {path}", query["thread"], query["event"]));
                async move {
                    match path.as_str() {
                        "/gone" => made(
                            FileChangesState::Failed {
                                reason: "dvm died".to_owned(),
                            },
                            0,
                            &path,
                        ),
                        _ => made(FileChangesState::Waiting, 0, &path),
                    }
                }
            }),
        )
        .route(
            "/api/sandboxes/1/file-changes/{export}",
            get(
                move |Path(export): Path<u64>, Query(query): Query<HashMap<String, String>>| {
                    let length = query["length"].clone();
                    followed.lock().unwrap().push(format!("{export} {length}"));
                    async move {
                        match length.as_str() {
                            "0" => made(FileChangesState::Making, 4, "/var/log/a.log"),
                            _ => made(FileChangesState::Complete, 8, "/var/log/a.log"),
                        }
                    }
                },
            ),
        )
        .route(
            "/api/sandboxes/1/file-changes/9/download",
            get(|| async { b"PAR1PAR1".to_vec() }),
        );
    let client = controller(router).await;
    let point = client
        .connect_sandbox(SandboxId::new(1))
        .await
        .unwrap()
        .seek_end()
        .await
        .unwrap();

    assert_eq!(
        point.file_changes("/var/log/a.log").await.unwrap(),
        b"PAR1PAR1"
    );
    assert_eq!(
        *asked.lock().unwrap(),
        ["7 10 /var/log/a.log", "9 0", "9 4"]
    );
    match point.file_changes("/gone").await {
        Err(Error::FileChangesFailed { path, reason }) => {
            assert_eq!((path.as_str(), reason.as_str()), ("/gone", "dvm died"));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test(start_paused = true)]
async fn an_evaluation_is_put_as_given_retried_and_kept_apart_from_the_exit_code() {
    use axum::routing::put;
    use dvm_run::api::Evaluation;
    use serde_json::{Value, json};
    use std::sync::Mutex;

    let passed = Evaluation {
        label: "tests".to_owned(),
        passed: true,
        detail: None,
    };
    let failed = Evaluation {
        passed: false,
        detail: Some("2 failed\n\ttest_io".to_owned()),
        ..passed.clone()
    };
    let exited = || RunState::Exited { code: 1 };
    let shown = passed.clone();
    let bodies = Arc::new(Mutex::new(Vec::<Value>::new()));
    let recorded = bodies.clone();
    let router = Router::new()
        .route(
            "/api/sandboxes/1",
            get(move || {
                let mut sandbox = sandbox(exited());
                sandbox.0.run.evaluation = Some(shown.clone());
                async move { sandbox }
            }),
        )
        .route(
            "/api/sandboxes/1/evaluation",
            put(move |Json(body): Json<Value>| {
                let mut bodies = recorded.lock().unwrap();
                bodies.push(body.clone());
                let answer = match bodies.len() {
                    1 => Err(StatusCode::BAD_GATEWAY),
                    _ => Ok(Json(Run {
                        evaluation: Some(serde_json::from_value(body).unwrap()),
                        ..run(exited())
                    })),
                };
                async move { answer }
            }),
        );
    let client = controller(router).await;

    let set = client
        .set_evaluation(SandboxId::new(1), &passed)
        .await
        .unwrap();
    assert_eq!((set.state, set.evaluation), (exited(), Some(passed)));

    let sandbox = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    assert_eq!(sandbox.wait().await.unwrap(), 1);
    let set = sandbox.set_evaluation(&failed).await.unwrap();
    assert_eq!((set.state, set.evaluation), (exited(), Some(failed)));

    let given = json!({"label": "tests", "passed": true});
    let detailed = json!({"label": "tests", "passed": false, "detail": "2 failed\n\ttest_io"});
    assert_eq!(*bodies.lock().unwrap(), [given.clone(), given, detailed]);
}

#[tokio::test]
async fn a_films_header_is_asked_alone_and_its_frame_kept_as_answered() {
    use axum::extract::Query;
    use dvm_run::api::{FilmPart, FilmState, SandboxFilm, encode_frame};
    use std::sync::Mutex;

    let part = FilmPart {
        film: SandboxFilm {
            replayed_ns: None,
            run: Some(RunId::new(9)),
            screen: None,
            state: FilmState::Complete,
            format: 1,
            length: 3,
            prefix: None,
        },
        offset: 0,
    };
    let frame = encode_frame(&part, b"old");
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    let router = Router::new().route(
        "/api/sandboxes/1/film",
        get(move |Query(query): Query<Vec<(String, String)>>| {
            seen.lock().unwrap().push(query);
            let frame = frame.clone();
            async move { frame }
        }),
    );
    let client = controller(router).await;

    let answer = client.film_header(SandboxId::new(1)).await.unwrap();
    assert_eq!((answer.header, answer.payload), (part, b"old".to_vec()));
    let header = vec![("header".to_owned(), "true".to_owned())];
    assert_eq!(*asked.lock().unwrap(), [header]);
}

/// A download may take longer than an answer may stay silent, and an event
/// stream that goes silent is broken.
#[tokio::test(start_paused = true)]
async fn only_silence_times_out() {
    type Piece = Result<&'static str, std::convert::Infallible>;
    async fn slow() -> Body {
        Body::from_stream(stream::iter(["a", "b", "c"]).then(async |bytes| {
            tokio::time::sleep(Duration::from_secs(40)).await;
            Piece::Ok(bytes)
        }))
    }
    async fn silent() -> Body {
        let ready = stream::iter([Piece::Ok("data: {\"kind\":\"ready\"}\n\n")]);
        Body::from_stream(ready.chain(stream::pending()))
    }
    let router = Router::new()
        .route("/api/sandboxes/1/file-changes/1/download", get(slow))
        .route("/api/events", get(silent));
    let client = controller(router).await;
    let changes = client.download_changes(SandboxId::new(1), RunId::new(1));
    assert_eq!(changes.await.unwrap(), b"abc");
    let mut events = client.events(Following::default());
    assert_eq!(events.next().await.unwrap(), ControllerEvent::Ready);
    let next = tokio::time::timeout(Duration::from_secs(90), events.next()).await;
    assert!(matches!(next, Ok(Err(Error::Network { .. }))));
}

#[tokio::test(start_paused = true)]
async fn what_goes_on_at_dvm_run_is_waited_for_through_an_outage() {
    use axum::body::Bytes;
    use axum::extract::Request;
    use axum::middleware::{Next, from_fn};
    use axum::response::IntoResponse;

    let created = serde_json::json!({
        "key": {"id": 1, "name": "cli", "ending": "aaaa", "created_at": 0, "last_used_at": null},
        "secret": "dvm_a",
    });
    let export = |state: &str| {
        let export = serde_json::json!({
            "id": 9, "file": 42, "path": "/a", "state": {"kind": state}, "length": 0,
        });
        async { Json(export) }
    };
    // One more each than a single call asks.
    let refusals = Arc::new(Mutex::new(HashMap::from([
        ("/api/cli-logins/key", 6),
        ("/api/sandboxes/2", 6),
        ("/api/sandboxes/1/file-changes/9", 6),
        ("/api/sandboxes/1/input", 6),
    ])));
    let typed = Arc::new(Mutex::new(Vec::<Bytes>::new()));
    let input = typed.clone();
    let router = Router::new()
        .route("/api/cli-logins/key", post(async || Json(created)))
        .route(
            "/api/sandboxes/{id}",
            get(|| async { sandbox(RunState::Running) }),
        )
        .route(
            "/api/sandboxes/1/branches",
            post(|| async { Json(serde_json::json!({"sandboxes": [2]})) }),
        )
        .route(
            "/api/sandboxes/1/points/seek",
            post(|| async { Json(sample_stop(7, 10, 500, "openat")) }),
        )
        .route(
            "/api/sandboxes/1/input",
            post(move |bytes: Bytes| async move {
                let mut input = input.lock().unwrap();
                if !bytes.is_empty() {
                    input.push(bytes);
                }
                let length: usize = input.iter().map(Bytes::len).sum();
                Json(serde_json::json!({"length": length}))
            }),
        )
        .route(
            "/api/sandboxes/1/fs/changes",
            post(move || export("waiting")),
        )
        .route(
            "/api/sandboxes/1/file-changes/9",
            get(move || export("complete")),
        )
        .route(
            "/api/sandboxes/1/file-changes/9/download",
            get(|| async { "PAR1" }),
        )
        .layer(from_fn(move |request: Request, next: Next| {
            let refused = refusals
                .lock()
                .unwrap()
                .get_mut(request.uri().path())
                .is_some_and(|left: &mut u32| {
                    let refused = *left > 0;
                    *left = left.saturating_sub(1);
                    refused
                });
            async move {
                if refused {
                    return StatusCode::BAD_GATEWAY.into_response();
                }
                next.run(request).await
            }
        }));
    let client = controller(router).await;
    let key = client.collect_login("collect".to_owned()).await.unwrap();
    assert_eq!(key.secret, "dvm_a");
    let sandbox = client.connect_sandbox(SandboxId::new(1)).await.unwrap();
    let branch = sandbox.branch_many(7, 10, 1).await.unwrap().remove(0);
    branch.ready().await.unwrap();
    let point = sandbox.seek_end().await.unwrap();
    assert_eq!(point.file_changes("/a").await.unwrap(), b"PAR1");
    let shell = client.command_input(SandboxId::new(1));
    shell.keys(3, b"x".to_vec()).await.unwrap();
    assert_eq!(typed.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn events_go_on_through_outages_and_end_at_a_refusal() {
    use axum::response::IntoResponse;

    let told = Arc::new(Mutex::new(
        [200, 429, 408, 502, 503, 504, 200, 401].into_iter(),
    ));
    let events = move || {
        let status = told.lock().unwrap().next().unwrap();
        let status = StatusCode::from_u16(status).unwrap();
        async move { (status, "data: {\"kind\":\"ready\"}\n\n").into_response() }
    };
    let client = controller(Router::new().route("/api/events", get(events))).await;
    let mut events = client.events(Following::default());
    for _ in 0..2 {
        let event = events.next_through_outages().await.unwrap();
        assert_eq!(event, ControllerEvent::Ready);
    }
    let refused = events.next_through_outages().await;
    assert!(matches!(refused, Err(Error::Authentication { .. })));
}

#[tokio::test]
async fn a_download_goes_on_past_where_its_connection_broke() {
    use axum::body::Bytes;

    let asked = Arc::new(AtomicUsize::new(0));
    let counted = asked.clone();
    let router = Router::new().route(
        "/api/builds/4/artifact",
        get(move || async move {
            if counted.fetch_add(1, Ordering::SeqCst) > 0 {
                return Body::from("the whole artifact");
            }
            let arrived = [Ok(Bytes::from("the whole"))];
            let broken = stream::once(async {
                // What came before has to be sent first.
                tokio::task::yield_now().await;
                Err(std::io::Error::other("the connection broke"))
            });
            Body::from_stream(stream::iter(arrived).chain(broken))
        }),
    );
    let client = controller(router).await;
    let mut download = client.download_build(BuildId::new(4));
    let mut artifact = Vec::new();
    while let Some(bytes) = download.chunk().await.unwrap() {
        artifact.extend(bytes);
    }
    assert_eq!(artifact, b"the whole artifact");
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}
