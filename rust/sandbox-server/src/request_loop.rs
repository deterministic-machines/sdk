use std::io;
use std::time::Duration;

use dvm_api::{SandboxAnswerKind, SandboxRequest, SandboxRequestAction};

use crate::commands::Commands;
use crate::files::Files;
use crate::shutdown::Shutdown;
use crate::transport::{Answers, Event, Poller};

/// What ends a single-image server besides its host: nothing, or, for one
/// started `--rebootable`, the end of its input, after which its commands
/// get `grace` to exit.
pub enum Lifetime {
    Host,
    UntilEof { grace: Duration },
}

/// Whom a request that names no user acts as.
pub enum DefaultUser {
    /// The server's own user.
    Server,
    /// A Compose service's user, for its commands: its file transfers are
    /// the server's.
    Service(String),
    /// The person's account in the image, for commands and file transfers.
    Account(String),
}

struct Requests {
    last_id: Option<u64>,
    files: Files,
}

pub fn serve(channel: bool, user: DefaultUser, lifetime: Lifetime) -> io::Result<()> {
    let (commands_user, files_owner) = match user {
        DefaultUser::Server => (None, None),
        DefaultUser::Service(user) => (Some(user), None),
        DefaultUser::Account(user) => (Some(user.clone()), Some(user)),
    };
    let mut poller = Poller::new()?;
    let mut commands = Commands::new(commands_user)?;
    let mut answers = Answers::default();
    let mut requests = Requests {
        last_id: None,
        files: Files::new(files_owner),
    };
    let result = (|| {
        let mut reading_file = false;
        let mut shutdown: Option<Shutdown> = None;
        loop {
            match poller.next(!reading_file)? {
                Event::Request(Ok(frame)) => requests.dispatch(
                    frame.header,
                    &frame.payload,
                    &mut commands,
                    &poller,
                    &mut answers,
                ),
                Event::Request(Err(error)) => requests.error(None, error, &mut answers),
                Event::Ready(fd) => {
                    let expired = match &mut shutdown {
                        Some(shutdown) => shutdown.expired(fd, &commands, &poller)?,
                        None => false,
                    };
                    if !expired {
                        commands.ready(fd, &poller, &mut answers)?;
                    }
                }
                Event::Idle => {}
                Event::Shutdown => return Ok(()),
            }
            if let Lifetime::UntilEof { grace } = lifetime
                && shutdown.is_none()
                && poller.at_eof()
            {
                requests
                    .files
                    .abort_writes(&mut answers, "write aborted at the end of input");
                shutdown = Some(Shutdown::begin(grace, &commands, &poller)?);
            }
            reading_file = requests.files.advance_reads(&mut answers);
            commands.reap(&mut answers, channel)?;
            if !answers.flush()? {
                return Ok(());
            }
            if !reading_file && shutdown.as_ref().is_some_and(|s| s.is_done(&commands)) {
                return Ok(());
            }
        }
    })();
    commands.signal_all(libc::SIGKILL);
    result
}

impl Requests {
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
        if request.service.is_some() {
            answers.error(Some(id), "a named service requires a Compose sandbox");
            return;
        }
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
            SandboxRequestAction::Stop {} => {
                Err("stopping a service requires a Compose sandbox".into())
            }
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
            self.files
                .abort_writes(answers, "write aborted after an error without an id");
        }
    }
}
