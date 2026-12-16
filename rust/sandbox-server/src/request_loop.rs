use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};

use dvm_api::{FrameDecoder, FrameError, SandboxAnswerKind, SandboxRequest, SandboxRequestAction};

use crate::commands::Commands;
use crate::files::Files;

use crate::transport::{Answers, Poller, descriptor, nonblocking};

struct Requests {
    decoder: FrameDecoder,
    last_id: Option<u64>,
    files: Files,
    stdin: Stdin,
}

#[derive(PartialEq)]
enum Stdin {
    Watched,
    Polled,
    Ended,
}

pub fn serve() -> io::Result<()> {
    let signals = signal_fd()?;
    let poller = Poller::new()?;
    nonblocking(0)?;
    let stdin = if poller.watch(0, libc::EPOLLIN)? {
        Stdin::Watched
    } else {
        Stdin::Polled
    };
    poller.watch(signals.as_raw_fd(), libc::EPOLLIN)?;
    let mut commands = Commands::new()?;
    let mut answers = Answers::default();
    let mut requests = Requests {
        decoder: FrameDecoder::default(),
        last_id: None,
        files: Files::new(),
        stdin,
    };
    let result = (|| {
        let mut reading_file = false;
        loop {
            let block = !reading_file && requests.stdin != Stdin::Polled;
            let mut terminated = false;
            if let Some(fd) = poller.wait(block)? {
                if fd == 0 {
                    requests.read(&mut commands, &poller, &mut answers)?;
                } else if fd == signals.as_raw_fd() {
                    terminated = take_signals(fd)?;
                } else {
                    commands.ready(fd, &poller, &mut answers)?;
                }
            }
            if requests.stdin == Stdin::Polled {
                requests.read(&mut commands, &poller, &mut answers)?;
            }
            reading_file = requests.files.advance_reads(&mut answers);
            commands.reap(&mut answers)?;
            if !answers.flush()? || terminated {
                return Ok(());
            }
        }
    })();
    commands.shutdown();
    result
}

impl Requests {
    fn read(
        &mut self,
        commands: &mut Commands,
        poller: &Poller,
        answers: &mut Answers,
    ) -> io::Result<()> {
        let mut bytes = [0; 8192];
        let count = unsafe { libc::read(0, bytes.as_mut_ptr().cast(), bytes.len()) };
        if count < 0 {
            return match io::Error::last_os_error().kind() {
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(()),
                _ => Err(io::Error::last_os_error()),
            };
        }
        if count == 0 {
            if self.decoder.buffered() != 0 {
                self.error(None, FrameError::Cut, answers);
            }
            return self.end(poller);
        }
        self.decoder.push(&bytes[..count as usize]);
        while let Some(frame) = self.decoder.next_frame::<serde_json::Value>() {
            match frame {
                Ok(frame) => self.dispatch(frame.header, &frame.payload, commands, poller, answers),
                Err(error) => self.error(None, error, answers),
            }
        }
        if self.decoder.is_ended() {
            self.end(poller)?;
        }
        Ok(())
    }

    fn end(&mut self, poller: &Poller) -> io::Result<()> {
        if self.stdin == Stdin::Watched {
            poller.forget(0)?;
        }
        self.stdin = Stdin::Ended;
        Ok(())
    }

    fn dispatch(
        &mut self,
        value: serde_json::Value,
        payload: &[u8],
        commands: &mut Commands,
        poller: &Poller,
        answers: &mut Answers,
    ) {
        let request = match serde_json::from_value::<SandboxRequest>(value.clone()) {
            Ok(request) => request,
            Err(error) => {
                let id = value.get("id").and_then(serde_json::Value::as_u64);
                if let Some(id) = id
                    && value.get("write").is_some()
                {
                    self.files.abort_write(id);
                }
                self.error(id, error, answers);
                return;
            }
        };
        let id = request.id;
        match &request.action {
            SandboxRequestAction::Signal(signal) if !(1..=64).contains(signal) => {
                answers.error(Some(id), "signal must be between 1 and 64");
                return;
            }
            SandboxRequestAction::Stdin(_) | SandboxRequestAction::Signal(_) => {
                if self.last_id.is_none_or(|last_id| id > last_id) {
                    answers.error(Some(id), "id has never run");
                    return;
                }
            }
            SandboxRequestAction::Write(_) if self.files.is_writing(id) => {}
            _ => {
                if let Some(last_id) = self.last_id
                    && id <= last_id
                {
                    answers.error(Some(id), format!("id must be greater than {last_id}"));
                    return;
                }
                self.last_id = Some(id);
            }
        }
        let result = match request.action {
            SandboxRequestAction::Run(run) => commands.run(id, run, poller, answers),
            SandboxRequestAction::Stdin(input) => commands.stdin(id, input, payload, poller),
            SandboxRequestAction::Signal(signal) => commands.signal(id, signal),
            SandboxRequestAction::Write(piece) => self
                .files
                .write(id, piece, payload)
                .map(|last| {
                    if last {
                        answers.push(Some(id), SandboxAnswerKind::Written(true));
                    }
                })
                .map_err(|error| error.to_string()),
            SandboxRequestAction::Read(read) => self
                .files
                .read(id, &read.path)
                .map_err(|error| error.to_string()),
        };
        if let Err(error) = result {
            answers.error(Some(id), error);
        }
    }

    fn error(&mut self, id: Option<u64>, error: impl std::fmt::Display, answers: &mut Answers) {
        answers.error(id, error);
        if id.is_none() {
            self.files.abort_writes(answers);
        }
    }
}

extern "C" fn termination_handler(_: i32) {}

fn signal_fd() -> io::Result<OwnedFd> {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        libc::sigemptyset(&mut action.sa_mask);
        action.sa_sigaction = termination_handler as *const () as usize;
        for signal in [libc::SIGTERM, libc::SIGINT] {
            // PID 1 needs a handler for the host to forward these signals.
            if libc::sigaction(signal, &action, std::ptr::null_mut()) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        action.sa_sigaction = libc::SIG_DFL;
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut());
        let mut mask = std::mem::zeroed();
        libc::sigemptyset(&mut mask);
        for signal in [libc::SIGCHLD, libc::SIGTERM, libc::SIGINT, libc::SIGPIPE] {
            libc::sigaddset(&mut mask, signal);
        }
        if libc::sigprocmask(libc::SIG_BLOCK, &mask, std::ptr::null_mut()) < 0 {
            return Err(io::Error::last_os_error());
        }
        descriptor(libc::signalfd(
            -1,
            &mask,
            libc::SFD_CLOEXEC | libc::SFD_NONBLOCK,
        ))
    }
}

fn take_signals(fd: RawFd) -> io::Result<bool> {
    loop {
        let mut signal = std::mem::MaybeUninit::<libc::signalfd_siginfo>::uninit();
        let count = unsafe {
            libc::read(
                fd,
                signal.as_mut_ptr().cast(),
                size_of::<libc::signalfd_siginfo>(),
            )
        };
        if count < 0 {
            return match io::Error::last_os_error().kind() {
                io::ErrorKind::WouldBlock => Ok(false),
                io::ErrorKind::Interrupted => continue,
                _ => Err(io::Error::last_os_error()),
            };
        }
        if count as usize != size_of::<libc::signalfd_siginfo>() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "short signalfd read",
            ));
        }
        if matches!(
            unsafe { signal.assume_init() }.ssi_signo as i32,
            libc::SIGTERM | libc::SIGINT
        ) {
            return Ok(true);
        }
    }
}
