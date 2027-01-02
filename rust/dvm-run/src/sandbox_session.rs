use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use crate::input::Writer;
use dvm_api::{
    FrameDecoder, RunState, SandboxAnswer, SandboxAnswerKind, SandboxRead, SandboxRequest,
    SandboxRequestAction, SandboxRun, SandboxStdin, SandboxWrite,
};
use futures_util::future::AbortHandle;
use tokio::sync::{Mutex as AsyncMutex, watch};

/// A command's bytes and exit code, or 128 + its killing signal.
/// Nonzero is a result; the protocol cannot distinguish a signal from
/// an explicit exit with that code.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandResult {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

use crate::calls::SandboxCalls;
use crate::client::{is_outage, outlasting};
use crate::{Error, Result};

#[derive(Debug, Default)]
pub(crate) struct OperationState {
    started: bool,
    done: bool,
    error: Option<Error>,
    pub(crate) output: CommandResult,
    data: Vec<u8>,
}

#[derive(Debug)]
pub(crate) struct Operation {
    id: u64,
    pub(crate) state: watch::Receiver<OperationState>,
}
impl Operation {
    fn check(&self) -> Result<()> {
        self.state.borrow().error.clone().map_or(Ok(()), Err)
    }

    pub(crate) async fn wait(&self, started: bool) -> Result<()> {
        let mut state = self.state.clone();
        loop {
            {
                let value = state.borrow_and_update();
                if let Some(error) = &value.error {
                    return Err(error.clone());
                }
                if if started { value.started } else { value.done } {
                    return Ok(());
                }
            }
            state
                .changed()
                .await
                .map_err(|_| Error::Unexpected("session operation lost its answer".into()))?;
        }
    }
}

#[derive(Debug, Default)]
struct Operations {
    pending: HashMap<u64, watch::Sender<OperationState>>,
    failure: Option<Error>,
    reader: Reader,
}

/// Reads only while an operation waits for its answers, as a request under
/// way keeps a Node.js process from ending.
#[derive(Debug)]
enum Reader {
    Resting(Answers),
    Reading(AbortHandle),
}

impl Default for Reader {
    fn default() -> Self {
        Self::Resting(Answers::default())
    }
}

/// The answers, and how far the stdout is read for them.
#[derive(Debug, Default)]
struct Answers {
    offset: u64,
    decoder: FrameDecoder,
}

impl Operations {
    /// Whether an answer is waited for. One no one holds any more isn't.
    fn awaited(&mut self) -> bool {
        self.pending.retain(|_, operation| !operation.is_closed());
        !self.pending.is_empty()
    }

    fn fail_pending(&mut self, error: Error) {
        for (_, operation) in self.pending.drain() {
            operation.send_modify(|state| state.error = Some(error.clone()));
        }
    }
    fn fail(&mut self, error: Error) {
        let error = self.failure.get_or_insert(error).clone();
        self.fail_pending(error);
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Session {
    channel: Arc<Channel>,
    service: Option<Arc<str>>,
}

/// Offsets, frame encoding, and dispatch live only here. Cloned sandbox
/// handles share this session, while a separately connected handle does not.
#[derive(Debug)]
struct Channel {
    calls: SandboxCalls,
    /// The input's length, as last told; its holder writes the input.
    writer: AsyncMutex<Writer>,
    operations: Mutex<Operations>,
}

impl Session {
    const PIECE_SIZE: usize = 1024 * 1024;

    pub(crate) fn new(calls: SandboxCalls, offset: Option<u64>) -> Self {
        Self {
            channel: Arc::new(Channel {
                calls,
                writer: AsyncMutex::new(Writer::new(offset)),
                operations: Mutex::new(Operations::default()),
            }),
            service: None,
        }
    }

    pub(crate) fn targeting(&self, name: &str) -> Self {
        Self {
            channel: self.channel.clone(),
            service: Some(name.into()),
        }
    }

    pub(crate) async fn stop_service(&self) -> Result<()> {
        self.begin(SandboxRequestAction::Stop {})
            .await?
            .wait(false)
            .await
    }

    pub(crate) async fn start(&self, run: SandboxRun) -> Result<Operation> {
        let operation = self.begin(SandboxRequestAction::Run(run)).await?;
        operation.wait(true).await?;
        Ok(operation)
    }

    pub(crate) async fn write_file(
        &self,
        path: String,
        bytes: &[u8],
        mode: Option<u32>,
    ) -> Result<()> {
        let size = Self::PIECE_SIZE;
        let count = bytes.len().max(1).div_ceil(size);
        let piece = |index: usize| {
            let at = index * size;
            let data = bytes
                .get(at..(at + size).min(bytes.len()))
                .unwrap_or_default();
            let action = SandboxRequestAction::Write(SandboxWrite {
                path: path.clone(),
                mode,
                last: index + 1 == count,
            });
            (action, data)
        };
        let operation = {
            let mut writer = self.channel.writer.lock().await;
            let (action, data) = piece(0);
            let operation = self.open(&mut writer, action, data).await?;
            let rest = async {
                for index in 1..count {
                    operation.check()?;
                    let (action, data) = piece(index);
                    self.post(&mut writer, operation.id, action, data).await?;
                }
                Ok(())
            }
            .await;
            if let Err(error) = rest {
                self.channel.forget(operation.id);
                return Err(error);
            }
            operation
        };
        operation.wait(false).await
    }

    pub(crate) async fn read_file(&self, path: String) -> Result<Vec<u8>> {
        let operation = self
            .begin(SandboxRequestAction::Read(SandboxRead { path }))
            .await?;
        operation.wait(false).await?;
        let bytes = operation.state.borrow().data.clone();
        Ok(bytes)
    }

    pub(crate) async fn signal(&self, operation: &Operation, number: i32) -> Result<()> {
        let mut writer = self.channel.writer.lock().await;
        operation.check()?;
        self.post(
            &mut writer,
            operation.id,
            SandboxRequestAction::Signal(number),
            &[],
        )
        .await
    }

    pub(crate) async fn stdin(
        &self,
        operation: &Operation,
        bytes: &[u8],
        close: bool,
    ) -> Result<()> {
        let mut writer = self.channel.writer.lock().await;
        operation.check()?;
        if close {
            return self
                .post(
                    &mut writer,
                    operation.id,
                    SandboxRequestAction::Stdin(SandboxStdin { close: true }),
                    &[],
                )
                .await;
        }
        let size = Self::PIECE_SIZE;
        for index in 0..bytes.len().max(1).div_ceil(size) {
            operation.check()?;
            let at = index * size;
            let data = bytes
                .get(at..(at + size).min(bytes.len()))
                .unwrap_or_default();
            self.post(
                &mut writer,
                operation.id,
                SandboxRequestAction::Stdin(SandboxStdin { close: false }),
                data,
            )
            .await?;
        }
        Ok(())
    }

    async fn begin(&self, action: SandboxRequestAction) -> Result<Operation> {
        let mut writer = self.channel.writer.lock().await;
        self.open(&mut writer, action, &[]).await
    }

    /// Sends a new operation's first request, its ID where it goes.
    async fn open(
        &self,
        writer: &mut Writer,
        mut action: SandboxRequestAction,
        data: &[u8],
    ) -> Result<Operation> {
        loop {
            let id = self.channel.ready(writer).await?;
            let operation = self.channel.register(id, writer.answered())?;
            match self.send(writer, operation.id, action, data).await {
                Ok(None) => return Ok(operation),
                Ok(Some(moved)) => action = moved,
                Err(error) => {
                    self.channel.forget(operation.id);
                    return Err(error);
                }
            }
            // Answers to the request another writer's took this ID for.
            self.channel.forget(operation.id);
        }
    }

    async fn post(
        &self,
        writer: &mut Writer,
        id: u64,
        mut action: SandboxRequestAction,
        data: &[u8],
    ) -> Result<()> {
        loop {
            self.channel.ready(writer).await?;
            match self.send(writer, id, action, data).await? {
                None => return Ok(()),
                Some(moved) => action = moved,
            }
        }
    }

    async fn send(
        &self,
        writer: &mut Writer,
        id: u64,
        action: SandboxRequestAction,
        data: &[u8],
    ) -> Result<Option<SandboxRequestAction>> {
        let service = self.service.as_deref().map(str::to_owned);
        let request = SandboxRequest {
            id,
            service,
            action,
        };
        let moved = writer.post(&self.channel.calls, request, data).await;
        // Or the next request would bring it along.
        let moved = moved.inspect_err(|_| writer.give_up())?;
        Ok(moved.map(|moved| moved.action))
    }
}

impl Channel {
    /// Before it's asked: it's answered after the `answered` of the stdout.
    fn register(self: &Arc<Self>, id: u64, answered: u64) -> Result<Operation> {
        let mut operations = self.operations.lock().unwrap();
        if let Some(error) = &operations.failure {
            return Err(error.clone());
        }
        let (send, state) = watch::channel(OperationState::default());
        operations.pending.insert(id, send);
        if let Reader::Resting(answers) = &mut operations.reader {
            if answers.offset < answered {
                *answers = Answers {
                    offset: answered,
                    ..Answers::default()
                };
            }
            let read = Self::read(
                self.calls.clone(),
                Arc::downgrade(self),
                std::mem::take(answers),
            );
            operations.reader = Reader::Reading(crate::runtime::spawn(Box::pin(read)));
        }
        Ok(Operation { id, state })
    }

    fn forget(&self, id: u64) {
        self.operations.lock().unwrap().pending.remove(&id);
    }

    async fn ready(&self, writer: &mut Writer) -> Result<u64> {
        if let Some(error) = &self.operations.lock().unwrap().failure {
            return Err(error.clone());
        }
        writer.ready(&self.calls).await
    }

    async fn read(calls: SandboxCalls, session: Weak<Self>, mut answers: Answers) {
        let result = async {
            let path = format!("{}/output", calls.path);
            loop {
                let ask = || calls.client.output_after(&path, answers.offset, u64::MAX);
                let output = outlasting(ask).await?;
                answers.offset += output.output.stdout.bytes().len() as u64;
                answers.decoder.push(output.output.stdout.bytes());
                {
                    let Some(session) = session.upgrade() else {
                        return Ok(());
                    };
                    while let Some(frame) = answers.decoder.next_frame::<SandboxAnswer>() {
                        let frame = frame.map_err(|error| {
                            Error::Unexpected(format!("sandbox answer: {error}"))
                        })?;
                        session.dispatch(frame.header, &frame.payload);
                    }
                    let mut operations = session.operations.lock().unwrap();
                    if !operations.awaited() {
                        operations.reader = Reader::Resting(std::mem::take(&mut answers));
                        return Ok(());
                    }
                }
                if !output.more && !output.cut {
                    let code = calls.wait().await?;
                    return Err(Error::ended(calls.id, RunState::Exited { code }));
                }
            }
        }
        .await;
        if let Err(error) = result
            && let Some(session) = session.upgrade()
        {
            let mut operations = session.operations.lock().unwrap();
            if is_outage(&error) {
                // The sandbox goes on: the next operation reads on from here.
                operations.fail_pending(error.meaning("the sandbox goes on with it"));
                operations.reader = Reader::Resting(answers);
            } else {
                operations.fail(error);
            }
        }
    }

    fn dispatch(&self, answer: SandboxAnswer, payload: &[u8]) {
        let mut operations = self.operations.lock().unwrap();
        if answer.id.is_none() {
            if let SandboxAnswerKind::Error(reason) = answer.answer {
                operations.fail_pending(Error::SandboxRequest { reason });
            }
            return;
        }
        let id = answer.id.unwrap();
        let Some(operation) = operations.pending.get(&id) else {
            return;
        };
        let mut finished = false;
        operation.send_modify(|state| {
            match answer.answer {
                SandboxAnswerKind::Started(_) => state.started = true,
                SandboxAnswerKind::Stdout(_) => state.output.stdout.extend_from_slice(payload),
                SandboxAnswerKind::Stderr(_) => state.output.stderr.extend_from_slice(payload),
                SandboxAnswerKind::Data(_) => state.data.extend_from_slice(payload),
                SandboxAnswerKind::Exited(exit) => {
                    state.output.exit_code = exit.code;
                    state.done = true;
                }
                SandboxAnswerKind::Written(_) | SandboxAnswerKind::End(_) => state.done = true,
                SandboxAnswerKind::Error(reason) | SandboxAnswerKind::Aborted(reason) => {
                    state.error = Some(Error::SandboxRequest { reason })
                }
            }
            finished = state.done || state.error.is_some();
        });
        if finished {
            operations.pending.remove(&id);
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        if let Reader::Reading(reader) = &self.operations.get_mut().unwrap().reader {
            reader.abort();
        }
    }
}
