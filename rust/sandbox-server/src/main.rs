mod command_user;
mod commands;
mod files;
mod request_loop;
mod services;
mod shutdown;
mod transport;

use std::time::Duration;

use request_loop::Lifetime;

/// How long a rebootable server's commands get to exit after SIGTERM.
const STOP_GRACE: Duration = Duration::from_secs(10);

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut args = std::env::args().skip(1);
    let invalid = || std::io::Error::other("invalid sandbox-server arguments");
    let result = match args.next().as_deref() {
        Some("--services") => services::serve(args.collect()),
        Some("--channel") if args.len() <= 1 => {
            request_loop::serve(true, args.next(), Lifetime::Host)
        }
        Some("--rebootable") => match grace(args.collect()) {
            Some(grace) => request_loop::serve(false, None, Lifetime::UntilEof { grace }),
            None => Err(invalid()),
        },
        None => request_loop::serve(false, None, Lifetime::Host),
        Some(_) => Err(invalid()),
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

/// `--rebootable`'s own arguments: nothing, or `--grace-ms MS` in place of
/// the default grace.
fn grace(args: Vec<String>) -> Option<Duration> {
    match args.as_slice() {
        [] => Some(STOP_GRACE),
        [flag, ms] if flag == "--grace-ms" => ms.parse().ok().map(Duration::from_millis),
        _ => None,
    }
}
