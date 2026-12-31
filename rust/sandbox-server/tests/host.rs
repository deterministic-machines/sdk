mod support;

use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;

use serde_json::json;
use support::{Session, ordered, output};

#[test]
fn unexpected_server_arguments_fail_instead_of_opening_a_sandbox() {
    for args in [vec!["--channels"], vec!["--channel", "user", "extra"]] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_sandbox-server"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("invalid sandbox-server arguments")
        );
    }
}

#[test]
fn argv_and_script_keep_streams_and_exit_codes() {
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{"argv":["/bin/sh","-c","printf argv; exit 0"]}}));
    let answers = server.through_exit(1);
    ordered(&answers, 0);
    assert_eq!(output(&answers, "stdout"), b"argv");
    assert!(output(&answers, "stderr").is_empty());
    server.send(json!({"id":2,"run":{"script":"printf script; printf error >&2; exit 23"}}));
    let answers = server.through_exit(2);
    ordered(&answers, 23);
    assert_eq!(
        answers[0]["started"]["argv"][0],
        if std::path::Path::new("/bin/bash").exists() {
            "/bin/bash"
        } else {
            "/bin/sh"
        }
    );
    assert_eq!(output(&answers, "stdout"), b"script");
    assert_eq!(output(&answers, "stderr"), b"error");
    assert!(server.terminate().success());
    assert!(server.stderr.is_empty());
}

#[test]
fn binary_output_and_piecewise_stdin() {
    let mut server = Session::host();
    server.send(
        json!({"id":1,"run":{"argv":["/bin/sh","-c","printf '\\377\\000'; cat"],"stdin":true}}),
    );
    server.send_bytes(json!({"id":1,"stdin":{}}), &[0, 255, 128]);
    server.send_bytes(json!({"id":1,"stdin":{"close":true}}), b"tail");
    let answers = server.through_exit(1);
    ordered(&answers, 0);
    assert_eq!(
        output(&answers, "stdout"),
        [b"\xff\0\0\xff\x80".as_slice(), b"tail"].concat()
    );
}

#[test]
fn exec_failures_are_child_stderr_and_shell_codes() {
    let directory = tempfile::tempdir().unwrap();
    let denied = directory.path().join("denied");
    std::fs::write(&denied, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&denied, std::fs::Permissions::from_mode(0o644)).unwrap();
    let mut server = Session::host();
    for (id, argv, code) in [
        (1, vec!["/no/such/program".to_owned()], 127),
        (2, vec![denied.display().to_string()], 126),
    ] {
        server.send(json!({"id":id,"run":{"argv":argv}}));
        let answers = server.through_exit(id);
        ordered(&answers, code);
        assert!(!output(&answers, "stderr").is_empty());
        assert!(output(&answers, "stdout").is_empty());
    }
}

#[test]
fn environment_directory_and_path_are_the_commands() {
    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join("show");
    std::fs::write(&program, "#!/bin/sh\nprintf '%s:%s' \"$VALUE\" \"$PWD\"\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cwd = std::env::current_dir().unwrap();
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{"argv":["show"],"env":{"PATH":directory.path(),"VALUE":"passed"},"cwd":directory.path()}}));
    let answers = server.through_exit(1);
    ordered(&answers, 0);
    assert_eq!(
        output(&answers, "stdout"),
        format!("passed:{}", directory.path().display()).as_bytes()
    );
    server.send(json!({"id":2,"run":{"argv":["/bin/sh","-c","printf %s \"$PWD\""],"cwd":".."}}));
    let answers = server.through_exit(2);
    ordered(&answers, 0);
    assert_eq!(
        output(&answers, "stdout"),
        cwd.parent().unwrap().as_os_str().as_encoded_bytes()
    );
}

#[test]
fn a_command_sees_as_many_cpus_as_it_may_use() {
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{"argv":["nproc"],"cpus":1}}));
    let answers = server.through_exit(1);
    ordered(&answers, 0);
    assert_eq!(output(&answers, "stdout"), b"1\n");
}

/// The test's own name, uid, gid and home: a server that isn't root can switch only to itself.
fn own_user() -> [String; 4] {
    let uid = unsafe { libc::getuid() };
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap();
    let [name, _, uid, gid, _, home, ..] = passwd
        .lines()
        .map(|line| line.split(':').collect::<Vec<_>>())
        .find(|fields| fields.get(2) == Some(&uid.to_string().as_str()))
        .expect("the test's user is in /etc/passwd")[..]
    else {
        panic!("a passwd line has its fields")
    };
    [name, uid, gid, home].map(str::to_owned)
}

#[test]
fn a_user_runs_the_command_with_its_ids_and_home() {
    let [name, uid, gid, home] = own_user();
    let show = "printf '%s %s %s %s' \"$(id -u)\" \"$(id -g)\" \"$HOME\" \"$USER\"";
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{"argv":["/bin/sh","-c",show],"user":name}}));
    let answers = server.through_exit(1);
    ordered(&answers, 0);
    assert_eq!(
        output(&answers, "stdout"),
        format!("{uid} {gid} {home} {name}").as_bytes()
    );
    server.send(json!({"id":2,"run":{"argv":["/bin/sh","-c",show],"user":format!("{uid}:{gid}"),"env":{"HOME":"/given"}}}));
    let answers = server.through_exit(2);
    ordered(&answers, 0);
    assert_eq!(
        output(&answers, "stdout"),
        format!("{uid} {gid} /given {name}").as_bytes()
    );
}

/// A channel's user is its service's configured user, the default of a run that names none.
#[test]
fn a_channel_user_is_the_default_and_a_run_user_overrides_it() {
    let [name, uid, _, home] = own_user();
    let show = "printf '%s %s %s' \"$(id -u)\" \"$HOME\" \"${USER-}\"";
    let channel = |user: Option<&str>| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_sandbox-server"));
        command.arg("--channel").args(user);
        command.env("HOME", "/server").env_remove("USER");
        Session::host_command(command, std::process::Stdio::piped())
    };
    let run = |server: &mut Session, id: u64, request: serde_json::Value, code: i32| {
        server.send(json!({"id":id,"run":request}));
        let answers = server.through_exit(id);
        ordered(&answers, code);
        assert_eq!(server.next(), json!({"id":id,"end":true}));
        answers
    };

    let mut server = channel(Some(&name));
    let answers = run(&mut server, 1, json!({"argv":["/bin/sh","-c",show]}), 0);
    assert_eq!(
        output(&answers, "stdout"),
        format!("{uid} {home} {name}").as_bytes()
    );

    let mut server = channel(None);
    let answers = run(&mut server, 1, json!({"argv":["/bin/sh","-c",show]}), 0);
    assert_eq!(
        output(&answers, "stdout"),
        format!("{uid} /server ").as_bytes()
    );

    let mut server = channel(Some("no-such-dvm-user"));
    let answers = run(&mut server, 1, json!({"argv":["/bin/true"]}), 126);
    let stderr = String::from_utf8(output(&answers, "stderr")).unwrap();
    assert!(
        stderr.contains("unknown user \"no-such-dvm-user\""),
        "{stderr}"
    );
    let request = json!({"argv":["/bin/sh","-c",show],"user":name});
    let answers = run(&mut server, 2, request, 0);
    assert_eq!(
        output(&answers, "stdout"),
        format!("{uid} {home} {name}").as_bytes()
    );
}

/// An image without the account hook, as the host is, makes no account:
/// requests act as the server's own user.
#[test]
fn a_login_without_the_images_hook_leaves_the_servers_user() {
    let [_, uid, _, _] = own_user();
    for args in [
        &["--account", "octocat"][..],
        &["--rebootable", "--account", "octocat"],
    ] {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_sandbox-server"));
        command.args(args).env("HOME", "/server");
        let mut server = Session::host_command(command, std::process::Stdio::piped());
        let show = "printf '%s %s' \"$(id -u)\" \"$HOME\"";
        server.send(json!({"id":1,"run":{"argv":["/bin/sh","-c",show]}}));
        let answers = server.through_exit(1);
        ordered(&answers, 0);
        assert_eq!(
            output(&answers, "stdout"),
            format!("{uid} /server").as_bytes()
        );
        assert!(server.terminate().success(), "{}", server.diagnostics());
    }
}

#[test]
fn an_unknown_user_exits_126_with_the_reason() {
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{"argv":["/bin/true"],"user":"no-such-dvm-user"}}));
    let answers = server.through_exit(1);
    ordered(&answers, 126);
    let stderr = String::from_utf8(output(&answers, "stderr")).unwrap();
    assert!(
        stderr.contains("unknown user \"no-such-dvm-user\""),
        "{stderr}"
    );
    assert!(output(&answers, "stdout").is_empty());
}

#[test]
fn queued_stdin_does_not_hold_up_other_requests() {
    let directory = tempfile::tempdir().unwrap();
    let gate = directory.path().join("gate");
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{"argv":["/bin/sh","-c","while [ ! -f \"$GATE\" ]; do :; done; cat"],"env":{"GATE":gate},"stdin":true}}));
    let bytes = (0..256 * 1024).map(|index| index as u8).collect::<Vec<_>>();
    for piece in bytes.chunks(24000) {
        server.send_bytes(json!({"id":1,"stdin":{}}), piece);
    }
    server.send(json!({"id":1,"stdin":{"close":true}}));
    server.send_bytes(json!({"id":2,"write":{"path":gate,"last":true}}), b"");
    let mut command = Vec::new();
    let mut written = false;
    let mut exited = false;
    while !written || !exited {
        let answer = server.next();
        if answer["id"] == 2 {
            assert_eq!(answer["written"], true);
            written = true;
        } else {
            exited |= answer.get("exited").is_some();
            command.push(answer);
        }
    }
    ordered(&command, 0);
    assert_eq!(output(&command, "stdout"), bytes);
}

#[test]
fn signal_targets_the_process_group() {
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{"script":"/bin/sh -c 'trap \"printf caught; exit 0\" TERM; printf ready; while :; do :; done' & wait"}}));
    let mut answers = Vec::new();
    while output(&answers, "stdout") != b"ready" {
        let answer = server.next();
        answers.push(answer);
    }
    server.send(json!({"id":1,"signal":15}));
    let mut exited = false;
    while !exited || output(&answers, "stdout") != b"readycaught" {
        let answer = server.next();
        if let Some(exit) = answer.get("exited") {
            assert_eq!(exit["code"], 143);
            exited = true;
        }
        answers.push(answer);
    }
}

#[test]
fn two_commands_make_progress_independently() {
    let mut server = Session::host();
    for id in [1, 2] {
        server.send(json!({"id":id,"run":{"argv":["/bin/sh","-c","cat"],"stdin":true}}));
    }
    let mut commands = [Vec::new(), Vec::new()];
    for _ in 0..2 {
        let answer = server.next();
        assert!(answer.get("started").is_some());
        commands[answer["id"].as_u64().unwrap() as usize - 1].push(answer);
    }
    for id in [2, 1] {
        server.send_bytes(json!({"id":id,"stdin":{"close":true}}), &[id as u8]);
    }
    let mut exited = 0;
    while exited < 2 {
        let answer = server.next();
        exited += usize::from(answer.get("exited").is_some());
        commands[answer["id"].as_u64().unwrap() as usize - 1].push(answer);
    }
    for (index, answers) in commands.iter().enumerate() {
        ordered(answers, 0);
        assert_eq!(output(answers, "stdout"), [index as u8 + 1]);
    }
}

#[test]
fn orphan_output_can_follow_the_commands_exit() {
    let directory = tempfile::tempdir().unwrap();
    let gate = directory.path().join("gate");
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{"argv":["/bin/sh","-c","(while [ ! -f \"$GATE\" ]; do :; done; printf late) & exit 7"],"env":{"GATE":gate}}}));
    let answers = server.through_exit(1);
    ordered(&answers, 7);
    assert!(output(&answers, "stdout").is_empty());
    std::fs::write(&gate, "").unwrap();
    let mut late = Vec::new();
    while late.len() < 4 {
        let answer = server.next();
        assert_eq!(answer["id"], 1);
        late.extend(output(&[answer], "stdout"));
    }
    assert_eq!(late, b"late");
}

#[test]
fn files_are_chunked_keep_modes_and_report_errors() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("file");
    std::fs::write(&path, "old contents").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    let bytes = (0..768 * 1024).map(|index| index as u8).collect::<Vec<_>>();
    let mut server = Session::host();
    for (index, piece) in bytes.chunks(24000).enumerate() {
        server.send_bytes(json!({"id":1,"write":{"path":path,"mode":420,"last":(index + 1) * 24000 >= bytes.len()}}), piece);
    }
    assert_eq!(server.next(), json!({"id":1,"written":true}));
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    server.send(json!({"id":2,"read":{"path":path}}));
    let mut answers = Vec::new();
    loop {
        let answer = server.next();
        if answer.get("end").is_some() {
            assert_eq!(answer["end"], true);
            break;
        }
        assert_eq!(answer["data"], true);
        assert!(answer["payload"].as_array().unwrap().len() <= 256 * 1024);
        answers.push(answer);
    }
    assert!(answers.len() > 1);
    assert_eq!(output(&answers, "data"), bytes);
    let socket = directory.path().join("socket");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let link = directory.path().join("link");
    std::os::unix::fs::symlink(&socket, &link).unwrap();
    let fifo = directory.path().join("fifo");
    let fifo_name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo_name.as_ptr(), 0o600) }, 0);
    for (id, path, errno) in [
        (3, directory.path().to_path_buf(), libc::EISDIR),
        (4, directory.path().join("missing"), libc::ENOENT),
        (5, "/dev/null".into(), libc::EINVAL),
        (6, socket, libc::EINVAL),
        (7, link, libc::EINVAL),
        (8, fifo, libc::EINVAL),
    ] {
        server.send(json!({"id":id,"read":{"path":path}}));
        let answer = server.next();
        assert_eq!(answer["id"], id);
        assert!(
            answer["error"]
                .as_str()
                .unwrap()
                .contains(&format!("os error {errno}")),
            "{answer}"
        );
    }
    server.send_bytes(
        json!({"id":9,"write":{"path":directory.path().join("missing/child"),"last":true}}),
        b"",
    );
    assert!(server.next().get("error").is_some());
    let partial = directory.path().join("partial");
    server.send_bytes(json!({"id":10,"write":{"path":partial}}), b"kept");
    server.send(json!({"id":10,"write":{"path":partial,"mode":"bad mode","last":true}}));
    assert!(server.next().get("error").is_some());
    server.send_bytes(json!({"id":10,"write":{"path":partial,"last":true}}), b"");
    assert!(
        server.next()["error"]
            .as_str()
            .unwrap()
            .contains("id must be greater than 10")
    );
    assert_eq!(std::fs::read(&partial).unwrap(), b"kept");
}

#[test]
fn unidentified_errors_abort_every_open_write() {
    for bad_line in 0..2 {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first");
        let second = directory.path().join("second");
        let mut server = Session::host();
        for (id, path) in [(1, &first), (2, &second)] {
            server.send_bytes(json!({"id":id,"write":{"path":path}}), &[0; 3]);
        }
        match bad_line {
            0 => server.raw(b"not JSON\n"),
            _ => server.send_bytes(json!({"write":{"path":first}}), &[8; 3]),
        }
        let mut ids = Vec::new();
        for _ in 0..3 {
            let answer = server.next();
            assert!(answer.get("error").is_some(), "{answer}");
            ids.push(answer.get("id").and_then(serde_json::Value::as_u64));
        }
        ids.sort();
        assert_eq!(ids, [None, Some(1), Some(2)]);
        for (id, path) in [(1, &first), (2, &second)] {
            server.send_bytes(json!({"id":id,"write":{"path":path,"last":true}}), &[8; 3]);
            assert!(server.next().get("error").is_some());
            assert_eq!(std::fs::read(path).unwrap(), [0; 3]);
        }
        server.send_bytes(json!({"id":3,"write":{"path":first,"last":true}}), &[8; 3]);
        assert_eq!(server.next(), json!({"id":3,"written":true}));
    }
}

#[test]
fn regular_stdin_reports_unterminated_input_once_and_keeps_serving() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("partial");
    let input = directory.path().join("requests");
    let mut bytes = dvm_api::encode_frame(&json!({"id":1,"write":{"path":path}}), &[0; 3]);
    bytes.extend(dvm_api::encode_frame(
        &json!({"id":2,"run":{"argv":["/bin/sh","-c","printf after"]}}),
        &[],
    ));
    bytes.extend_from_slice(b"{");
    std::fs::write(&input, bytes).unwrap();
    let mut server = Session::host_with_stdin(std::fs::File::open(input).unwrap());
    let mut errors = Vec::new();
    let mut command = Vec::new();
    while errors.len() < 2
        || command
            .last()
            .is_none_or(|answer: &serde_json::Value| answer.get("exited").is_none())
    {
        let answer = server.next();
        if answer["id"] == 2 {
            command.push(answer);
        } else {
            errors.push(answer);
        }
    }
    assert_eq!(errors[0], json!({"error":"the frame ends early"}));
    assert_eq!(errors[1]["id"], 1);
    assert!(errors[1].get("error").is_some());
    ordered(&command, 0);
    assert_eq!(output(&command, "stdout"), b"after");
    assert_eq!(std::fs::read(path).unwrap(), [0; 3]);
}

#[test]
fn signal_numbers_are_checked_before_the_commands_state() {
    let mut server = Session::host();
    let reject = |server: &mut Session, id| {
        for signal in [0, 65] {
            server.send(json!({"id":id,"signal":signal}));
            assert_eq!(
                server.next(),
                json!({"id":id,"error":"signal must be between 1 and 64"})
            );
        }
    };
    reject(&mut server, 99);
    server.send(json!({"id":1,"run":{"argv":["/bin/sh","-c","exec cat"],"stdin":true}}));
    let started = server.next();
    assert!(started.get("started").is_some());
    reject(&mut server, 1);
    server.send(json!({"id":1,"signal":9}));
    let mut answers = vec![started];
    answers.extend(server.through_exit(1));
    ordered(&answers, 137);
    reject(&mut server, 1);
    reject(&mut server, 0);
}

#[test]
fn a_tracing_stop_keeps_the_command_live_for_signals() {
    let directory = tempfile::tempdir().unwrap();
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{"argv":["python3","-c",
        "import ctypes, os, signal; assert ctypes.CDLL(None).ptrace(0, 0, None, None) == 0; os.kill(os.getpid(), signal.SIGSTOP)"
    ]}}));
    let started = server.next();
    let pid = started["started"]["pid"].as_i64().unwrap();
    server.wait_until(|| {
        std::fs::read_to_string(format!("/proc/{pid}/status"))
            .expect("it stops instead of ending")
            .contains("State:\tt")
    });
    server.send_bytes(
        json!({"id":2,"write":{"path":directory.path().join("barrier"),"last":true}}),
        b"",
    );
    assert_eq!(server.next(), json!({"id":2,"written":true}));
    server.send(json!({"id":1,"signal":9}));
    let mut answers = vec![started];
    answers.extend(server.through_exit(1));
    ordered(&answers, 137);
}

#[test]
fn bad_requests_are_answered_and_the_server_continues() {
    let mut server = Session::host();
    for line in [
        b"not json\n".as_slice(),
        b"{}\n",
        b"{\"id\":8,\"signal\":0}\n",
        b"{\"id\":9,\"stdin\":{}}\n",
        b"{\"id\":10,\"run\":{\"argv\":[],\"script\":\"x\"}}\n",
    ] {
        server.raw(line);
        assert!(server.next().get("error").is_some());
    }
    server.send(json!({"id":1,"run":{"argv":["/bin/sh","-c","exit 0"]}}));
    ordered(&server.through_exit(1), 0);
    server.send(json!({"id":1,"run":{"argv":["/bin/sh","-c","exit 0"]}}));
    assert!(server.next().get("error").is_some());
    server.send_bytes(json!({"id":1,"stdin":{"close":true}}), b"ignored");
    server.send(json!({"id":1,"signal":15}));
    server.send(json!({"id":2,"run":{"argv":["/bin/sh","-c","printf alive"]}}));
    let answers = server.through_exit(2);
    ordered(&answers, 0);
    assert_eq!(output(&answers, "stdout"), b"alive");
}

#[test]
fn operation_ids_increase_and_old_input_is_ignored() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("file");
    let mut server = Session::host();
    server.send(json!({"id":0,"run":{"argv":["/bin/sh","-c","exit 0"]}}));
    ordered(&server.through_exit(0), 0);
    server.send_bytes(json!({"id":10,"write":{"path":path}}), b"first");
    server.send(json!({"id":20,"run":{"argv":["/bin/sh","-c","exit 0"]}}));
    ordered(&server.through_exit(20), 0);
    server.send_bytes(json!({"id":10,"write":{"path":path,"last":true}}), b"last");
    assert_eq!(server.next(), json!({"id":10,"written":true}));
    assert_eq!(std::fs::read(&path).unwrap(), b"firstlast");
    for request in [
        json!({"id":19,"run":{"argv":["/bin/sh","-c","exit 0"]}}),
        json!({"id":20,"read":{"path":path}}),
        json!({"id":10,"write":{"path":path,"last":true}}),
    ] {
        let id = request["id"].clone();
        server.send(request);
        assert_eq!(
            server.next(),
            json!({"id":id,"error":"id must be greater than 20"})
        );
    }
    for id in [0, 1, 10, 19, 20] {
        server.send_bytes(json!({"id":id,"stdin":{"close":true}}), b"ignored");
        server.send(json!({"id":id,"signal":15}));
    }
    for request in [json!({"id":21,"stdin":{}}), json!({"id":21,"signal":15})] {
        server.send(request);
        assert!(server.next().get("error").is_some());
    }
    server.send(json!({"id":21,"run":{"argv":["/bin/sh","-c","printf alive"]}}));
    let answers = server.through_exit(21);
    ordered(&answers, 0);
    assert_eq!(output(&answers, "stdout"), b"alive");
}

#[test]
fn shutdown_does_not_wait_for_a_daemon_outside_the_group() {
    struct Daemon(i32);
    impl Drop for Daemon {
        fn drop(&mut self) {
            unsafe { libc::kill(self.0, libc::SIGKILL) };
        }
    }

    let directory = tempfile::tempdir().unwrap();
    let gate = directory.path().join("daemon");
    let mut server = Session::host();
    server.send(json!({"id":1,"run":{
        "argv":["/bin/sh","-c","setsid /bin/sh -c 'printf \"%s\\n\" \"$$\" > \"$GATE\"; exec sleep infinity' </dev/null >/dev/null 2>&1 & while [ ! -s \"$GATE\" ]; do :; done; exit 0"],
        "env":{"GATE":gate}
    }}));
    ordered(&server.through_exit(1), 0);
    let daemon = Daemon(
        std::fs::read_to_string(gate)
            .unwrap()
            .trim()
            .parse()
            .unwrap(),
    );
    assert!(server.terminate().success(), "{}", server.diagnostics());
    assert_eq!(unsafe { libc::kill(daemon.0, 0) }, 0);
}

#[test]
fn eof_leaves_commands_answering_until_termination_kills_them() {
    for signal in [libc::SIGTERM, libc::SIGINT] {
        let directory = tempfile::tempdir().unwrap();
        let fifo = directory.path().join("fifo");
        let fifo_path = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo_path.as_ptr(), 0o600) }, 0);
        let mut server = Session::host();
        server.send(json!({"id":1,"run":{"argv":["cat",fifo]}}));
        server.send(json!({"id":2,"run":{"argv":["/bin/sh","-c","exec cat"],"stdin":true}}));
        let mut answers = Vec::new();
        let mut waiting = None;
        while answers.is_empty() || waiting.is_none() {
            let answer = server.next();
            if answer["id"] == 1 {
                answers.push(answer);
            } else {
                waiting = answer["started"]["pid"].as_i64();
            }
        }
        server.close();
        let mut writer = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fifo)
            .unwrap();
        writer.write_all(b"after").unwrap();
        while output(&answers, "stdout") != b"after" {
            answers.push(server.next());
        }
        drop(writer);
        answers.extend(server.through_exit(1));
        ordered(&answers, 0);
        assert_eq!(unsafe { libc::kill(server.child.id() as i32, signal) }, 0);
        assert!(server.finish().success(), "{}", server.diagnostics());
        let pid = waiting.unwrap() as i32;
        server.wait_until(|| {
            (unsafe { libc::kill(pid, 0) }) == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        });
        assert!(server.stderr.is_empty());
    }
}

#[test]
fn oversized_frames_abort_writes_and_end_request_handling() {
    for bad in [
        vec![b' '; dvm_api::MAX_HEADER + 1],
        format!("{{\"bytes\":{}}}\n", dvm_api::MAX_PAYLOAD + 1).into_bytes(),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let partial = directory.path().join("partial");
        let later = directory.path().join("later");
        let input = directory.path().join("input");
        let mut stream = dvm_api::encode_frame(&json!({"id":1,"write":{"path":partial}}), b"kept");
        stream.extend(bad);
        stream.extend(dvm_api::encode_frame(
            &json!({"id":2,"write":{"path":later,"last":true}}),
            b"lost",
        ));
        std::fs::write(&input, stream).unwrap();
        let mut server = Session::host_with_stdin(std::fs::File::open(input).unwrap());
        assert!(server.next().get("error").is_some());
        assert_eq!(server.next()["id"], 1);
        assert_eq!(std::fs::read(partial).unwrap(), b"kept");
        assert!(!later.exists());
    }
}

#[test]
fn a_bad_typed_header_discards_its_binary_payload_and_continues() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("file");
    let mut server = Session::host();
    server.send_bytes(json!({"id":1,"write":{"path":path}}), b"kept");
    server.send_bytes(
        json!({"id":1,"write":{"path":path,"mode":"bad"}}),
        b"\n{not a header}\n\xff",
    );
    assert_eq!(server.next()["id"], 1);
    server.send_bytes(json!({"id":2,"write":{"path":path,"last":true}}), b"whole");
    assert_eq!(server.next(), json!({"id":2,"written":true}));
    assert_eq!(std::fs::read(path).unwrap(), b"whole");
}
