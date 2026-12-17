use std::io;

use dvm_api::{SandboxAnswerKind, SandboxRequest, SandboxRequestAction};

use crate::commands::Commands;
use crate::files::Files;

use crate::transport::{Answers, Event, Poller};

struct Requests {
    last_id: Option<u64>,
    files: Files,
}

pub fn serve(channel: bool, user: Option<String>) -> io::Result<()> {
    let mut poller = Poller::new()?;
    let mut commands = Commands::new(user)?;
    let mut answers = Answers::default();
    let mut requests = Requests {
        last_id: None,
        files: Files::new(),
    };
    let result = (|| {
        let mut reading_file = false;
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
                Event::Ready(fd) => commands.ready(fd, &poller, &mut answers)?,
                Event::Idle => {}
                Event::Shutdown => return Ok(()),
            }
            reading_file = requests.files.advance_reads(&mut answers);
            commands.reap(&mut answers, channel)?;
            if !answers.flush()? {
                return Ok(());
            }
        }
    })();
    commands.shutdown();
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
            self.files.abort_writes(answers);
        }
    }
}
