mod account;
mod command_user;
mod commands;
mod files;
mod request_loop;
mod services;
mod shutdown;
mod transport;

use std::time::Duration;

use request_loop::{DefaultUser, Lifetime};

/// How long a rebootable server's commands get to exit after SIGTERM.
const STOP_GRACE: Duration = Duration::from_secs(10);

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.as_slice() {
        [flag, services @ ..] if flag == "--services" => services::serve(services.to_vec()),
        [flag, user @ ..] if flag == "--channel" && user.len() <= 1 => {
            let user = user.first().cloned();
            let user = user.map_or(DefaultUser::Server, DefaultUser::Service);
            request_loop::serve(true, user, Lifetime::Host)
        }
        args => match single_image(args) {
            Some((lifetime, login)) => {
                account_of(login).and_then(|user| request_loop::serve(false, user, lifetime))
            }
            None => Err(std::io::Error::other("invalid sandbox-server arguments")),
        },
    };
    if let Err(error) = result {
        let answer = dvm_api::SandboxAnswer {
            id: None,
            answer: dvm_api::SandboxAnswerKind::Error(error.to_string()),
        };
        let frame = dvm_api::encode_frame(&answer, &[]);
        unsafe { libc::write(1, frame.as_ptr().cast(), frame.len()) };
        std::process::exit(1);
    }
}

/// A single-image server's own arguments: `--rebootable`, optionally
/// with `--grace-ms MS` in place of the default grace, then `--account
/// LOGIN`, each if given.
fn single_image(args: &[String]) -> Option<(Lifetime, Option<&str>)> {
    let (rest, login) = match args {
        [rest @ .., flag, login] if flag == "--account" => (rest, Some(login.as_str())),
        rest => (rest, None),
    };
    let grace = match rest {
        [] => return Some((Lifetime::Host, login)),
        [flag] if flag == "--rebootable" => STOP_GRACE,
        [flag, option, ms] if flag == "--rebootable" && option == "--grace-ms" => {
            Duration::from_millis(ms.parse().ok()?)
        }
        _ => return None,
    };
    Some((Lifetime::UntilEof { grace }, login))
}

/// Whom a request that names no user acts as: `login`'s account, if the
/// image makes one.
fn account_of(login: Option<&str>) -> std::io::Result<DefaultUser> {
    let account = login.map(account::of_login).transpose()?.flatten();
    Ok(account.map_or(DefaultUser::Server, DefaultUser::Account))
}
