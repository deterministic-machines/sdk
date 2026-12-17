mod command_user;
mod commands;
mod files;
mod request_loop;
mod services;
mod transport;

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("--services") => services::serve(args.collect()),
        Some("--channel") if args.len() <= 1 => request_loop::serve(true, args.next()),
        None => request_loop::serve(false, None),
        Some(_) => Err(std::io::Error::other("invalid sandbox-server arguments")),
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
