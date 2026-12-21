mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use serde_json::json;
use support::{Session, ordered, output};

fn exercise(server: &mut Session) {
    for id in [1, 2] {
        server.send(json!({"id":id,"run":{"argv":["/bin/sh","-c","printf sequential"]}}));
        let answers = server.through_exit(id);
        ordered(&answers, 0);
        assert_eq!(output(&answers, "stdout"), b"sequential");
    }
    for id in [3, 4] {
        server.send(json!({"id":id,"run":{"argv":["/bin/cat"],"stdin":true}}));
    }
    let mut commands = [Vec::new(), Vec::new()];
    for _ in 0..2 {
        let answer = server.next();
        assert!(answer.get("started").is_some(), "{answer}");
        commands[answer["id"].as_u64().unwrap() as usize - 3].push(answer);
    }
    for id in [4, 3] {
        server.send_bytes(json!({"id":id,"stdin":{"close":true}}), &[0, 255, id as u8]);
    }
    let mut exited = 0;
    while exited < 2 {
        let answer = server.next();
        exited += usize::from(answer.get("exited").is_some());
        commands[answer["id"].as_u64().unwrap() as usize - 3].push(answer);
    }
    for (index, answers) in commands.iter().enumerate() {
        ordered(answers, 0);
        assert_eq!(output(answers, "stdout"), [0, 255, index as u8 + 3]);
    }
    server.send(json!({"id":5,"run":{"argv":["/bin/cat"],"stdin":true}}));
    let started = server.next();
    assert!(started.get("started").is_some(), "{started}");
    server.send(json!({"id":5,"signal":15}));
    let mut answers = vec![started];
    answers.extend(server.through_exit(5));
    ordered(&answers, 143);
    server.send_bytes(json!({"id":6,"write":{"path":"/tmp/session"}}), b"first");
    server.send_bytes(
        json!({"id":6,"write":{"path":"/tmp/session","last":true}}),
        &[0, 255],
    );
    assert_eq!(server.next(), json!({"id":6,"written":true}));
    server.send(json!({"id":7,"read":{"path":"/tmp/session"}}));
    let mut answers = Vec::new();
    loop {
        let answer = server.next();
        assert_eq!(answer["id"], 7);
        if answer.get("end").is_some() {
            break;
        }
        assert!(answer.get("data").is_some(), "{answer}");
        answers.push(answer);
    }
    assert_eq!(output(&answers, "data"), b"first\0\xff");
    server.send(json!({"id":8,"run":{"script":"/bin/sh -c 'trap \"printf caught; exit 0\" TERM; printf ready; sleep infinity & wait' & wait"}}));
    let mut answers = Vec::new();
    while output(&answers, "stdout") != b"ready" {
        let answer = server.next();
        assert_eq!(answer["id"], 8);
        answers.push(answer);
    }
    assert!(answers[0].get("started").is_some());
    server.send(json!({"id":8,"signal":15}));
    let mut exited = false;
    while !exited || output(&answers, "stdout") != b"readycaught" {
        let answer = server.next();
        assert_eq!(answer["id"], 8);
        if let Some(exit) = answer.get("exited") {
            assert_eq!(exit["code"], 143);
            exited = true;
        }
        answers.push(answer);
    }
    server.send(json!({"id":9,"run":{
        "argv":["/bin/sh","-c","setsid /bin/sh -c 'printf \"%s\\n\" \"$$\" > \"$GATE\"; exec sleep infinity' </dev/null >/dev/null 2>&1 & while [ ! -s \"$GATE\" ]; do :; done; exit 0"],
        "env":{"GATE":"/tmp/daemon"}
    }}));
    ordered(&server.through_exit(9), 0);
    server.send(json!({"id":10,"run":{
        "argv":["/bin/sh","-c","printf '%s %s %s %s' \"$(id -u)\" \"$(id -g)\" \"$(id -G)\" \"$HOME\""],
        "user":"nobody"
    }}));
    let answers = server.through_exit(10);
    ordered(&answers, 0);
    assert_eq!(output(&answers, "stdout"), b"65534 65534 65534 /");
}

fn record_and_replay(prepare: fn(&mut Command, &Path), exercise: fn(&mut Session)) {
    let dvm = std::env::var_os("DVM").expect("set DVM to the dvm executable");
    let server = std::env::var_os("SANDBOX_SERVER")
        .expect("set SANDBOX_SERVER to the static sandbox-server");
    let directory = tempfile::tempdir().unwrap();
    let log = directory.path().join("session.dvm");
    let inputs = tempfile::tempdir_in(&directory).unwrap();
    let executable = inputs.path().join("sandbox-server");
    std::fs::copy(server, &executable).unwrap();

    let mut command = Command::new(&dvm);
    command
        .arg("run")
        .arg("--log")
        .arg(&log)
        .args(["--cpus", "2", "--no-pin"]);
    prepare(&mut command, &executable);
    let mut recorded = Session::start(command);
    exercise(&mut recorded);
    let status = recorded.terminate();
    assert_eq!(status.code(), Some(0), "{}", recorded.diagnostics());

    inputs.close().unwrap();
    let mut command = Command::new(dvm);
    command
        .arg("replay")
        .arg(log)
        .args(["--cpus", "1", "--no-pin"]);
    let mut replay = Session::start(command);
    assert_eq!(replay.finish(), status, "{}", replay.diagnostics());
    assert_eq!(replay.stdout, recorded.stdout, "{}", replay.diagnostics());
}

#[test]
#[ignore = "needs KVM, DVM and SANDBOX_SERVER"]
fn recorded_session_replays_identical_answers() {
    record_and_replay(
        |command, server| {
            command
                .arg("--volume")
                .arg(format!("{}:/.dvm:ro", server.parent().unwrap().display()))
                .args(["--entrypoint", "/.dvm/sandbox-server", "alpine:3.20"]);
        },
        exercise,
    );
}

fn compose(command: &mut Command, server: &Path) {
    let spec = json!({"main":"web", "services":{
        "web":{"image":"python:3.12-slim", "command":["sleep","infinity"]},
        "db":{
            "image":"alpine:3.20", "command":["sleep","infinity"],
            "environment":{"MARK":"$$HOME"},
            "healthcheck":{"test":["CMD-SHELL","test \"$MARK\" = '$$HOME'"], "interval":"1ms", "retries":1}
        }
    }});
    session_project(command, server, spec);
}

fn session_project(command: &mut Command, server: &Path, spec: serde_json::Value) {
    let project = server.with_file_name("session.json");
    std::fs::write(&project, serde_json::to_vec(&spec).unwrap()).unwrap();
    command.arg("--service-session").arg(server).arg(project);
}

#[test]
#[ignore = "needs KVM, DVM and SANDBOX_SERVER"]
fn a_compose_session_replays_after_main_stops() {
    record_and_replay(compose, |server| {
        server.send_bytes(
            json!({"id":1,"service":"db","write":{"path":"/tmp/proof","last":true}}),
            b"proof",
        );
        assert_eq!(server.next(), json!({"id":1,"written":true}));
        server.send(json!({"id":2,"run":{"argv":["sh","-c","test ! -e /tmp/proof"]}}));
        ordered(&server.through_exit(2), 0);

        server.send(json!({"id":3,"run":{"argv":["cat"],"stdin":true}}));
        let started = server.next();
        assert_eq!(started["id"], 3);
        assert!(started.get("started").is_some(), "{started}");
        server.send(json!({"id":4,"service":"web","stop":{}}));
        assert_eq!(
            server.next(),
            json!({"id":3,"aborted":"service command channel closed"})
        );
        assert_eq!(server.next(), json!({"id":4,"end":true}));

        server.send(json!({"id":5,"service":"db","run":{"argv":["sh","-c","cat /tmp/proof; printf %s \"$MARK\""]}}));
        let answers = server.through_exit(5);
        ordered(&answers, 0);
        assert_eq!(output(&answers, "stdout"), b"proof$$HOME");
        server.send(json!({"id":6,"run":{"argv":["true"]}}));
        assert_eq!(
            server.next(),
            json!({"id":6,"error":"service is unavailable"})
        );
        server.send(json!({"id":7,"service":"web","stop":{}}));
        assert_eq!(server.next(), json!({"id":7,"end":true}));
    });
}

fn users(command: &mut Command, server: &Path) {
    let kafka = "apache/kafka-native:4.3.1@sha256:2885898ba17065023f1bd605f3a81efcfa986014f062b73b91ef5462485f9060";
    let spec = json!({"main":"kafka", "services":{
        "kafka":{"image":kafka, "command":["sleep","infinity"]},
        "named":{"image":kafka, "command":["sleep","infinity"], "user":"nobody"},
        "plain":{"image":"alpine:3.20", "command":["sleep","infinity"]}
    }});
    session_project(command, server, spec);
}

/// As `docker exec`: the Compose `user`, else the image's `USER`, else root.
#[test]
#[ignore = "needs KVM, DVM and SANDBOX_SERVER"]
fn a_compose_command_runs_as_its_services_user() {
    record_and_replay(users, |server| {
        for (id, service, user, expected) in [
            (1, "kafka", None, "appuser"),
            (2, "named", None, "nobody"),
            (3, "plain", None, "root"),
            (4, "kafka", Some("root"), "root"),
            (5, "plain", Some("nobody"), "nobody"),
        ] {
            let mut run = json!({"argv":["id","-un"]});
            if let Some(user) = user {
                run["user"] = json!(user);
            }
            server.send(json!({"id":id,"service":service,"run":run}));
            let answers = server.through_exit(id);
            ordered(&answers, 0);
            assert_eq!(
                output(&answers, "stdout"),
                format!("{expected}\n").as_bytes()
            );
        }
    });
}

/// Its stdin's EOF ends a rebootable server after its commands, with the
/// grace measured in the guest's time, the same way on replay.
#[test]
#[ignore = "needs KVM, DVM and SANDBOX_SERVER"]
fn a_rebootable_session_ends_at_eof_and_replays_identical_answers() {
    record_and_replay(
        |command, server| {
            command
                .arg("--volume")
                .arg(format!("{}:/.dvm:ro", server.parent().unwrap().display()))
                .args(["--entrypoint", "/.dvm/sandbox-server", "alpine:3.20"])
                .args(["--rebootable", "--grace-ms", "100"]);
        },
        |server| {
            for (id, script) in [
                (
                    1,
                    "trap 'echo bye; exit 3' TERM; echo ready; read -r unused",
                ),
                (2, "trap '' TERM; echo ready; exec cat"),
            ] {
                server.send(json!({"id":id,"run":{"script":script,"stdin":true}}));
                let mut answers = Vec::new();
                while output(&answers, "stdout") != b"ready\n" {
                    let answer = server.next();
                    assert_eq!(answer["id"], id, "{answer}");
                    answers.push(answer);
                }
            }
            let (status, answers) = server.finish_answers();
            assert!(status.success(), "{}", server.diagnostics());
            let of = |id: u64| {
                answers
                    .iter()
                    .filter(|answer| answer["id"] == id)
                    .cloned()
                    .collect::<Vec<_>>()
            };
            assert_eq!(output(&of(1), "stdout"), b"bye\n");
            assert_eq!(of(1).last().unwrap()["exited"]["code"], 3);
            assert_eq!(of(2).last().unwrap()["exited"]["code"], 137);
        },
    );
}

/// The image's hook makes the login's account, which a request that names
/// no user acts as: its commands, and the files it reads and writes.
#[test]
#[ignore = "needs KVM, DVM and SANDBOX_SERVER"]
fn the_images_account_for_a_login_is_the_default_user() {
    record_and_replay(
        |command, server| {
            let hooks = server.with_file_name("sbin");
            std::fs::create_dir(&hooks).unwrap();
            let hook = hooks.join("dvm-account");
            std::fs::write(
                &hook,
                "#!/bin/sh\nadduser -D -u 1000 \"$1\" && echo \"$1\"\n",
            )
            .unwrap();
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
            command
                .arg("--volume")
                .arg(format!("{}:/.dvm:ro", server.parent().unwrap().display()))
                .arg("--volume")
                .arg(format!("{}:/usr/local/sbin:ro", hooks.display()))
                .args(["--entrypoint", "/.dvm/sandbox-server", "alpine:3.20"])
                .args(["--account", "octocat"]);
        },
        |server| {
            let show = "printf '%s %s %s %s' \"$(id -un)\" \"$(id -u)\" \"$HOME\" \"$PWD\"";
            for (id, user, expected) in [
                (1, None, "octocat 1000 /home/octocat /home/octocat"),
                (2, Some("root"), "root 0 /root /home/octocat"),
            ] {
                let mut run = json!({"argv":["/bin/sh","-c",show]});
                if let Some(user) = user {
                    run["user"] = json!(user);
                }
                server.send(json!({"id":id,"run":run}));
                let answers = server.through_exit(id);
                ordered(&answers, 0);
                assert_eq!(output(&answers, "stdout"), expected.as_bytes());
            }
            server.send_bytes(
                json!({"id":3,"write":{"path":"/home/octocat/note","last":true}}),
                b"mine",
            );
            assert_eq!(server.next(), json!({"id":3,"written":true}));
            server.send_bytes(
                json!({"id":4,"write":{"path":"/root/note","last":true}}),
                b"root's",
            );
            let refused = server.next();
            assert_eq!(refused["id"], 4);
            assert!(
                refused["error"].as_str().unwrap().contains("os error 13"),
                "{refused}"
            );
            let owner = "stat -c '%U:%G' /home/octocat/note; test ! -e /root/note";
            server.send(json!({"id":5,"run":{"argv":["/bin/sh","-c",owner],"user":"root"}}));
            let answers = server.through_exit(5);
            ordered(&answers, 0);
            assert_eq!(output(&answers, "stdout"), b"octocat:octocat\n");
        },
    );
}
