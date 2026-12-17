mod support;

use std::io::{self, PipeWriter, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};

use dvm_api::encode_frame;
use serde_json::json;
use support::{Session, output};

struct Channel(Child);

impl Drop for Channel {
    fn drop(&mut self) {
        let _ = self.0.kill();
        self.0.wait().unwrap();
    }
}

fn duplicate(fd: RawFd) -> OwnedFd {
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 9) };
    assert!(copy >= 0);
    // SAFETY: fcntl returned a fresh descriptor above the supervisor's six slots.
    unsafe { OwnedFd::from_raw_fd(copy) }
}

fn start() -> (Session, [Channel; 2], PipeWriter) {
    let mut descriptors = Vec::new();
    let mut channels = Vec::new();
    let mut held = None;
    for slot in 0..2 {
        let (reader, writer) = io::pipe().unwrap();
        if slot == 0 {
            held = Some(writer.try_clone().unwrap());
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_sandbox-server"))
            .arg("--channel")
            .stdin(Stdio::piped())
            .stdout(writer)
            .spawn()
            .unwrap();
        let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id(), 0) } as RawFd;
        assert!(pidfd >= 0);
        // SAFETY: pidfd_open returned a new descriptor for this child.
        let pidfd = unsafe { OwnedFd::from_raw_fd(pidfd) };
        descriptors.extend([
            duplicate(child.stdin.take().unwrap().as_raw_fd()),
            duplicate(reader.as_raw_fd()),
            duplicate(pidfd.as_raw_fd()),
        ]);
        channels.push(Channel(child));
    }
    let mut supervisor = Command::new(env!("CARGO_BIN_EXE_sandbox-server"));
    supervisor.args(["--services", "main", "peer"]);
    // SAFETY: the descriptors stay owned through fork and only dup2 runs before exec.
    unsafe {
        supervisor.pre_exec(move || {
            for (slot, source) in descriptors.iter().enumerate() {
                if libc::dup2(source.as_raw_fd(), 3 + slot as RawFd) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    (
        Session::start(supervisor),
        channels.try_into().ok().unwrap(),
        held.unwrap(),
    )
}

fn suspend(channel: &Channel) {
    let pid = channel.0.id() as i32;
    assert_eq!(unsafe { libc::kill(pid, libc::SIGSTOP) }, 0);
    let mut status = 0;
    assert_eq!(
        unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) },
        pid
    );
    assert!(libc::WIFSTOPPED(status));
}

#[test]
fn a_full_request_pipe_does_not_block_a_peer_or_a_stop() {
    let (mut server, [main, _peer], held) = start();
    drop(held);
    suspend(&main);
    server.send_bytes(
        json!({"id":1,"service":"main","write":{"path":"/dev/null","last":true}}),
        &vec![0; 1024 * 1024],
    );
    server.send(
        json!({"id":2,"service":"peer","run":{"argv":["/bin/sh","-c","head -c 131072 /dev/zero"]}}),
    );
    let answers = server.through_exit(2);
    assert_eq!(output(&answers, "stdout"), vec![0; 131072]);
    server.send(json!({"id":3,"service":"main","stop":{}}));
    let failed = server.next();
    assert_eq!(failed["id"], 1);
    assert!(failed["error"].is_string());
    assert_eq!(server.next(), json!({"id":3,"end":true}));
    server.send(json!({"id":4,"service":"peer","run":{"script":"echo alive"}}));
    assert_eq!(output(&server.through_exit(4), "stdout"), b"alive\n");
    assert!(server.terminate().success());
}

#[test]
fn a_ready_pidfd_still_drains_the_last_reply_before_acknowledging_stops() {
    let (mut server, [mut main, _peer], mut held) = start();
    suspend(&main);
    server.send(json!({"id":1,"service":"main","read":{"path":"/result"}}));
    server.send(json!({"id":2,"service":"main","stop":{}}));
    main.0.wait().unwrap();
    server.send(json!({"id":3,"service":"main","stop":{}}));
    let empty = tempfile::NamedTempFile::new().unwrap();
    server.send(json!({"id":4,"service":"peer","read":{"path":empty.path()}}));
    assert_eq!(server.next(), json!({"id":4,"end":true}));
    // Hold the pipe open to force exit notification before the final frames.
    held.write_all(&encode_frame(&json!({"id":1,"data":true}), b"last"))
        .unwrap();
    held.write_all(&encode_frame(&json!({"id":1,"end":true}), b""))
        .unwrap();
    drop(held);
    let answer = server.next();
    assert_eq!(answer["id"], 1);
    assert_eq!(answer["payload"], json!(b"last"));
    for id in [1, 2, 3] {
        assert_eq!(server.next(), json!({"id":id,"end":true}));
    }
    assert!(server.terminate().success());
}

#[test]
fn late_input_cannot_discard_an_exit_and_only_unfinished_commands_abort() {
    let (mut server, [mut main, _peer], mut held) = start();
    suspend(&main);
    for id in [1, 2] {
        server.send(json!({"id":id,"run":{"script":"cat"}}));
    }
    let empty = tempfile::NamedTempFile::new().unwrap();
    server.send(json!({"id":3,"service":"peer","read":{"path":empty.path()}}));
    assert_eq!(server.next(), json!({"id":3,"end":true}));
    for id in [1, 2] {
        let started = json!({"id":id,"started":{"pid":id+2,"argv":["cat"]}});
        held.write_all(&encode_frame(&started, b"")).unwrap();
        assert_eq!(server.next(), started);
    }
    server.send(json!({"id":4,"service":"main","stop":{}}));
    main.0.wait().unwrap();
    server.send(json!({"id":5,"service":"peer","read":{"path":empty.path()}}));
    assert_eq!(server.next(), json!({"id":5,"end":true}));
    server.send(json!({"id":1,"stdin":{"close":true}}));
    server.send(json!({"id":2,"signal":15}));
    let exited = json!({"id":1,"exited":{"code":0}});
    held.write_all(&encode_frame(&exited, b"")).unwrap();
    drop(held);
    assert_eq!(server.next(), exited);
    let aborted = server.next();
    assert_eq!(aborted["id"], 2);
    assert!(aborted["aborted"].is_string());
    assert_eq!(server.next(), json!({"id":4,"end":true}));
    assert!(server.terminate().success());
}
