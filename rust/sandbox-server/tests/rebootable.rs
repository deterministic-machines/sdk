//! A server started `--rebootable` ends at its input's end, after its
//! commands, so that dvm can save the files they leave.

mod support;

use std::process::Command;

use serde_json::{Value, json};
use support::{Session, output};

fn rebootable(args: &[&str]) -> Session {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sandbox-server"));
    command.arg("--rebootable").args(args);
    Session::host_command(command, std::process::Stdio::piped())
}

fn of(answers: &[Value], id: u64) -> Vec<Value> {
    answers
        .iter()
        .filter(|answer| answer["id"] == id)
        .cloned()
        .collect()
}

fn exit_of(answers: &[Value], id: u64) -> Option<Value> {
    of(answers, id)
        .iter()
        .find_map(|answer| answer.get("exited").map(|exited| exited["code"].clone()))
}

fn exit_code(answers: &[Value], id: u64) -> Value {
    exit_of(answers, id).unwrap_or_else(|| panic!("{id} never exited: {answers:?}"))
}

fn ready(server: &mut Session, id: u64) {
    let mut answers = Vec::new();
    while !output(&answers, "stdout").ends_with(b"ready\n") {
        let answer = server.next();
        assert_eq!(answer["id"], id, "{answer}");
        answers.push(answer);
    }
}

#[test]
fn its_own_arguments_are_checked() {
    for args in [
        &["--rebootable", "--grace-ms"][..],
        &["--rebootable", "--grace-ms", "soon"],
        &["--rebootable", "--grace-ms", "1", "extra"],
        &["--rebootable", "--channel"],
        &["--account"],
        &["--account", "octocat", "--rebootable"],
        &["--rebootable", "--grace-ms", "1", "--account"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_sandbox-server"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("invalid sandbox-server arguments")
        );
    }
}

#[test]
fn with_nothing_running_it_exits_0_at_eof() {
    let mut server = rebootable(&[]);
    let (status, answers) = server.finish_answers();
    assert!(status.success(), "{}", server.diagnostics());
    assert_eq!(answers, Vec::<Value>::new());
}

#[test]
fn at_eof_its_commands_get_sigterm_and_their_last_output_is_answered() {
    let mut server = rebootable(&[]);
    server.send(json!({"id":1,"run":{"stdin":true,"script":"trap 'echo bye; exit 3' TERM; echo ready; read -r unused"}}));
    ready(&mut server, 1);
    server.send(json!({"id":2,"run":{"argv":["cat"],"stdin":true}}));
    assert!(server.next().get("started").is_some());
    server.send(json!({"id":3,"run":{"argv":["true"]}}));
    let mut answers = Vec::new();
    while exit_of(&answers, 3).is_none() {
        answers.push(server.next());
    }

    let (status, rest) = server.finish_answers();
    answers.extend(rest);
    assert!(status.success(), "{}", server.diagnostics());
    assert_eq!(output(&of(&answers, 1), "stdout"), b"bye\n");
    assert_eq!(exit_code(&answers, 1), 3);
    assert_eq!(exit_code(&answers, 2), 128 + libc::SIGTERM);
    assert_eq!(exit_code(&answers, 3), 0);
}

#[test]
fn after_the_grace_it_kills_and_leaves_pipes_held_outside_the_group() {
    struct Daemon(i32);
    impl Drop for Daemon {
        fn drop(&mut self) {
            unsafe { libc::kill(self.0, libc::SIGKILL) };
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let gate = directory.path().join("daemon");
    let mut server = rebootable(&["--grace-ms", "0"]);
    server.send(json!({"id":1,"run":{"stdin":true,"script":"trap '' TERM; echo ready; exec cat"}}));
    ready(&mut server, 1);
    server.send(json!({"id":2,"run":{
        "argv":["/bin/sh","-c","setsid /bin/sh -c 'printf \"%s\\n\" \"$$\" > \"$GATE\"; exec sleep infinity' & while [ ! -s \"$GATE\" ]; do :; done; exit 0"],
        "env":{"GATE":gate}
    }}));
    let mut answers = Vec::new();
    while answers
        .iter()
        .all(|answer: &Value| answer.get("exited").is_none())
    {
        answers.push(server.next());
    }
    let daemon = Daemon(
        std::fs::read_to_string(&gate)
            .unwrap()
            .trim()
            .parse()
            .unwrap(),
    );

    let (status, rest) = server.finish_answers();
    answers.extend(rest);
    assert!(status.success(), "{}", server.diagnostics());
    assert_eq!(exit_code(&answers, 1), 128 + libc::SIGKILL);
    assert_eq!(exit_code(&answers, 2), 0);
    assert_eq!(unsafe { libc::kill(daemon.0, 0) }, 0);
}

#[test]
fn eof_aborts_an_unfinished_write_and_finishes_a_read() {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    let contents = (0..3 * 256 * 1024).map(|i| i as u8).collect::<Vec<_>>();
    std::fs::write(&source, &contents).unwrap();
    let mut server = rebootable(&[]);
    server.send_bytes(
        json!({"id":1,"write":{"path":directory.path().join("partial")}}),
        b"half",
    );
    server.send(json!({"id":2,"read":{"path":source}}));

    let (status, answers) = server.finish_answers();
    assert!(status.success(), "{}", server.diagnostics());
    assert_eq!(
        of(&answers, 1),
        [json!({"id":1,"error":"write aborted at the end of input"})]
    );
    let read = of(&answers, 2);
    assert_eq!(output(&read, "data"), contents);
    assert_eq!(read.last().unwrap()["end"], true);
}

#[test]
fn a_frame_cut_by_eof_is_reported_before_the_writes_it_may_have_continued_abort() {
    let directory = tempfile::tempdir().unwrap();
    let mut server = rebootable(&[]);
    server.send_bytes(
        json!({"id":1,"write":{"path":directory.path().join("partial")}}),
        b"half",
    );
    server.raw(br#"{"id":1,"write":{"path":"#);

    let (status, answers) = server.finish_answers();
    assert!(status.success(), "{}", server.diagnostics());
    assert_eq!(answers.len(), 2, "{answers:?}");
    assert!(answers[0].get("id").is_none() && answers[0].get("error").is_some());
    assert_eq!(
        answers[1],
        json!({"id":1,"error":"write aborted after an error without an id"})
    );
}

#[test]
fn stop_requests_are_answered_as_without_the_flag() {
    let mut server = rebootable(&[]);
    server.send(json!({"id":1,"stop":{}}));
    assert_eq!(
        server.next(),
        json!({"id":1,"error":"stopping a service requires a Compose sandbox"})
    );
    server.send(json!({"id":2,"service":"main","stop":{}}));
    assert_eq!(
        server.next(),
        json!({"id":2,"error":"a named service requires a Compose sandbox"})
    );
    server.send(json!({"id":3,"run":{"argv":["true"]}}));
    assert_eq!(server.through_exit(3).last().unwrap()["exited"]["code"], 0);
    let (status, answers) = server.finish_answers();
    assert!(status.success(), "{}", server.diagnostics());
    assert_eq!(answers, Vec::<Value>::new());
}
