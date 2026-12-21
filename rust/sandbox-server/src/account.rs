//! A person's account in the image, which the image's own hook makes and
//! names: `/usr/local/sbin/dvm-account LOGIN`, run as the server's user
//! before it serves, prints the account's user name.

use std::io;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::command_user::CommandUser;

const HOOK: &str = "/usr/local/sbin/dvm-account";

/// The user the image's hook makes `login`'s, whose home the server then
/// works in; none if the image has no hook.
pub fn of_login(login: &str) -> io::Result<Option<String>> {
    let account = run(Path::new(HOOK), login)?;
    if let Some(name) = &account {
        let user = CommandUser::of_image(name).map_err(io::Error::other)?;
        std::env::set_current_dir(user.home())
            .map_err(|error| io::Error::other(format!("{name}'s home {}: {error}", user.home())))?;
    }
    Ok(account)
}

fn run(hook: &Path, login: &str) -> io::Result<Option<String>> {
    if !hook.exists() {
        return Ok(None);
    }
    let failed = |reason: String| io::Error::other(format!("{}: {reason}", hook.display()));
    let output = Command::new(hook)
        .arg(login)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| failed(error.to_string()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(failed(format!("{}: {}", output.status, stderr.trim_end())));
    }
    let name = String::from_utf8(output.stdout)
        .ok()
        .and_then(|stdout| stdout.strip_suffix('\n').map(str::to_owned))
        .filter(|name| !name.is_empty() && !name.contains(['\n', ':']))
        .ok_or_else(|| failed("its output is not one user name and a newline".into()))?;
    CommandUser::of_image(&name).map_err(failed)?;
    Ok(Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A child writes the hook: a file this process held open for writing
    /// as another test forked could not be run (ETXTBSY).
    fn hook(script: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dvm-account");
        let write = r#"printf '#!/bin/sh\n%s\n' "$1" > "$0" && chmod 755 "$0""#;
        let status = Command::new("/bin/sh")
            .args(["-c", write])
            .arg(&path)
            .arg(script)
            .status()
            .unwrap();
        assert!(status.success());
        (directory, path)
    }

    #[test]
    fn no_hook_is_no_account() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(
            run(&directory.path().join("dvm-account"), "octocat").unwrap(),
            None
        );
    }

    #[test]
    fn the_hook_is_given_the_login_and_names_a_user() {
        let (_directory, path) = hook("test \"$1\" = octocat && test ! -t 0 && echo root");
        assert_eq!(run(&path, "octocat").unwrap().as_deref(), Some("root"));
    }

    #[test]
    fn a_failing_hook_says_why() {
        let (_directory, path) = hook("echo cannot rename >&2; exit 3");
        let error = run(&path, "octocat").unwrap_err().to_string();
        assert!(error.contains("exit status: 3: cannot rename"), "{error}");
    }

    #[test]
    fn a_name_that_is_not_one_known_user_is_refused() {
        for output in [
            "printf root",
            "echo",
            "printf 'root\\nroot\\n'",
            "echo ghost-of-octocat",
        ] {
            let (_directory, path) = hook(output);
            assert!(run(&path, "octocat").is_err(), "{output}");
        }
    }
}
