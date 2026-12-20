#![cfg(feature = "cli")]

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dvm"))
        .args(args)
        .env_remove("DVM_API_KEY")
        .output()
        .unwrap()
}

#[test]
fn one_command_describes_its_interface() {
    let version = run(&["--version"]);
    assert_eq!(
        version.stdout,
        concat!("dvm ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
    let output = run(&["--help"]);
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    for command in ["login", "ls", "exec", "shell", "boots", "reboot"] {
        assert!(help.contains(command));
    }
}

#[test]
fn invalid_requests_are_rejected_before_login() {
    for args in [
        &["shell", "0"][..],
        &["shell", "1e2"],
        &["shell", "7;uname"],
        &["shell", "9007199254740992"],
        &["ssh", "7"],
        &["shell", "3", "--no-browser"],
        &["ls", "--user", "guest"],
        &["exec", "7", "--"],
        &["reboot"],
        &["reboot", "0"],
        &["boots", "7", "8"],
    ] {
        let result = run(args);
        assert_eq!(result.status.code(), Some(2), "{args:?}");
    }
    let result = run(&["shell", "7"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("needs a terminal"));
}
