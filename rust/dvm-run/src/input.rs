use std::collections::VecDeque;

use dvm_api::{
    MAX_HEADER, SandboxId, SandboxInput, SandboxInputState, SandboxRequest, SandboxRequestAction,
    SandboxRun, SandboxStdin, encode_frame,
};
use tokio::sync::Mutex;

use crate::client::{MAY_BE_DONE, Patience, is_outage, outlasting};
use crate::{Client, Error, Result, calls::SandboxCalls};

/// A single writer for a sandbox whose answers are followed on the event stream.
pub struct Input {
    calls: SandboxCalls,
    queue: Mutex<Queue>,
}

#[derive(Default)]
struct Queue {
    writer: Writer,
    waiting: VecDeque<Request>,
}

struct Request {
    frame: SandboxRequest,
    payload: Vec<u8>,
    id: Id,
}

enum Id {
    Given,
    /// A new command's: where it goes, past `newest`.
    After(Option<u64>),
    /// Only if it goes first.
    First,
}

impl Request {
    fn run(run: SandboxRun, id: Id) -> Self {
        Self {
            frame: SandboxRequest {
                id: 0,
                service: None,
                action: SandboxRequestAction::Run(run),
            },
            payload: Vec::new(),
            id,
        }
    }

    fn stdin(id: u64, bytes: Option<Vec<u8>>) -> Self {
        let action = SandboxRequestAction::Stdin(SandboxStdin {
            close: bytes.is_none(),
        });
        Self {
            frame: SandboxRequest {
                id,
                service: None,
                action,
            },
            payload: bytes.unwrap_or_default(),
            id: Id::Given,
        }
    }

    /// Sends it where the input is `at`.
    async fn post(mut self, writer: &mut Writer, calls: &SandboxCalls, at: u64) -> Result<Posted> {
        let id = match self.id {
            Id::Given => self.frame.id,
            Id::First if at != 0 => return Ok(Posted::Skipped),
            Id::First => 0,
            Id::After(newest) => at.max(newest.map_or(0, |n| n.saturating_add(1))),
        };
        self.frame.id = id;
        Ok(match writer.post(calls, self.frame, &self.payload).await? {
            None => Posted::Sent(id),
            Some(frame) => Posted::Moved(Self { frame, ..self }),
        })
    }
}

enum Posted {
    Sent(u64),
    Skipped,
    Moved(Request),
}

impl Client {
    pub fn command_input(&self, id: SandboxId) -> Input {
        Input {
            calls: SandboxCalls::new(self.controller(), id),
            queue: Mutex::default(),
        }
    }
}

impl Input {
    pub async fn run(&self, run: SandboxRun, newest: Option<u64>) -> Result<u64> {
        self.send(Request::run(run, Id::After(newest)))
            .await
            .map(Option::unwrap)
    }

    pub async fn run_first(&self, run: SandboxRun) -> Result<Option<u64>> {
        self.send(Request::run(run, Id::First)).await
    }

    pub async fn stdin(&self, id: u64, bytes: Vec<u8>) -> Result<()> {
        self.send(Request::stdin(id, Some(bytes))).await.map(drop)
    }

    /// Writes what's typed at a command's terminal, which goes on through an
    /// outage. If others wrote meanwhile, it may be lost in one, where
    /// [`stdin`](Self::stdin) would fail.
    pub async fn keys(&self, id: u64, bytes: Vec<u8>) -> Result<()> {
        match self.stdin(id, bytes).await {
            // Others wrote after an answer was lost.
            Err(error) if is_outage(&error) && self.queue.lock().await.is_empty() => Ok(()),
            answer => answer,
        }
    }

    pub async fn close_stdin(&self, id: u64) -> Result<()> {
        self.send(Request::stdin(id, None)).await.map(drop)
    }

    async fn send(&self, request: Request) -> Result<Option<u64>> {
        self.queue
            .lock()
            .await
            .drain(&self.calls, Some(request))
            .await
    }

    pub async fn flush(&self) -> Result<()> {
        self.queue
            .lock()
            .await
            .drain(&self.calls, None)
            .await
            .map(drop)
    }
}

impl Queue {
    fn is_empty(&self) -> bool {
        self.waiting.is_empty() && self.writer.frame.is_empty()
    }

    async fn drain(
        &mut self,
        calls: &SandboxCalls,
        request: Option<Request>,
    ) -> Result<Option<u64>> {
        self.waiting.extend(request);
        let mut last = None;
        loop {
            let at = self.writer.ready(calls).await?;
            let Some(request) = self.waiting.pop_front() else {
                return Ok(last);
            };
            match request.post(&mut self.writer, calls, at).await? {
                Posted::Sent(id) => last = Some(id),
                Posted::Skipped => last = None,
                Posted::Moved(request) => self.waiting.push_front(request),
            }
        }
    }
}

/// One writer's place in a sandbox's input, which others append whole
/// requests to between its own. A request none of which went in moves on
/// past theirs; one that may have gone in is never sent anywhere else.
#[derive(Debug, Default)]
pub(crate) struct Writer {
    offset: Option<u64>,
    /// How much of the sandbox's stdout was whole answers, as last told.
    answered: u64,
    frame: Vec<u8>,
    sent: usize,
    /// An attempt at the chunk at `sent` may have gone in unanswered.
    unanswered: bool,
}

impl Writer {
    pub(crate) fn new(offset: Option<u64>) -> Self {
        Self {
            offset,
            ..Self::default()
        }
    }

    /// Where the next request goes, once the rest of an earlier one is in.
    pub(crate) async fn ready(&mut self, calls: &SandboxCalls) -> Result<u64> {
        loop {
            if self.offset.is_none() {
                let ask = async || calls.append(0, &[], &mut false).await;
                self.place(outlasting(ask).await?);
            }
            match self.flush(calls).await {
                Ok(()) => return Ok(self.offset.unwrap()),
                // Its caller had its error; the input went on without it, or past knowing.
                Err(Error::Conflict { .. }) if self.abandonable() => self.abandon(),
                Err(error) => return Err(error),
            }
        }
    }

    /// How much of the sandbox's stdout has no answer to what's sent next.
    pub(crate) fn answered(&self) -> u64 {
        self.answered
    }

    fn place(&mut self, state: SandboxInputState) {
        self.offset = Some(state.length);
        self.answered = state.answered;
    }

    /// Sends `request` at [`Self::ready`]'s offset. It's given back when other
    /// writers' requests went in first, and none of it did: it goes at
    /// `ready`'s offset now.
    pub(crate) async fn post(
        &mut self,
        calls: &SandboxCalls,
        request: SandboxRequest,
        payload: &[u8],
    ) -> Result<Option<SandboxRequest>> {
        let frame = encode_frame(&request, payload);
        if frame.len() - payload.len() - 1 > MAX_HEADER
            || payload.len() as u64 > dvm_api::MAX_PAYLOAD
        {
            return Err(Error::SandboxRequest {
                reason: "request exceeds the sandbox frame limit".into(),
            });
        }
        let start = self.offset.unwrap();
        self.frame = frame;
        match self.flush(calls).await {
            Ok(()) => Ok(None),
            Err(refused @ Error::Conflict { .. }) if self.abandonable() => {
                let unanswered = self.unanswered;
                self.abandon();
                if unanswered {
                    let lost = Error::Network {
                        context: "the sandbox's input went on after an answer was lost".into(),
                        source: None,
                    };
                    return Err(lost.meaning(MAY_BE_DONE));
                }
                if self.ready(calls).await? == start {
                    return Err(refused);
                }
                Ok(Some(request))
            }
            Err(error) if self.unanswered || self.sent > 0 => Err(error.meaning(MAY_BE_DONE)),
            Err(error) => Err(error),
        }
    }

    /// What's left of a request that failed, or whose caller didn't wait for it,
    /// isn't sent any more, unless only some of it may be in: then its rest goes
    /// before whatever's sent next.
    pub(crate) fn give_up(&mut self) {
        let long = self.frame.len() > SandboxInput::MAX_CHUNK_BYTES;
        let partly_in = self.sent > 0 || self.unanswered && long;
        if !self.frame.is_empty() && !partly_in {
            self.abandon();
        }
    }

    fn abandonable(&self) -> bool {
        self.sent == 0 || self.unanswered
    }

    fn abandon(&mut self) {
        *self = Self::default();
    }

    // Keep the exact chunk until answered, even if the future is cancelled. The
    // same chunk sent again goes in once.
    async fn flush(&mut self, calls: &SandboxCalls) -> Result<()> {
        let mut patience = Patience::default();
        while self.sent < self.frame.len() {
            let end = self
                .frame
                .len()
                .min(self.sent + SandboxInput::MAX_CHUNK_BYTES);
            let mut unanswered = std::mem::replace(&mut self.unanswered, true);
            let answer = calls
                .append(
                    self.offset.unwrap(),
                    &self.frame[self.sent..end],
                    &mut unanswered,
                )
                .await;
            self.unanswered = unanswered;
            match answer {
                Err(error) if is_outage(&error) => {
                    patience.after(error).await?;
                    continue;
                }
                answer => self.place(answer?),
            }
            patience = Patience::default();
            self.unanswered = false;
            self.sent = end;
        }
        self.sent = 0;
        self.frame = Vec::new();
        Ok(())
    }
}

impl SandboxCalls {
    async fn append(
        &self,
        offset: u64,
        bytes: &[u8],
        unanswered: &mut bool,
    ) -> Result<SandboxInputState> {
        self.while_live(self.client.input(
            &format!("{}/input", self.path),
            &SandboxInput { offset },
            bytes,
            unanswered,
        ))
        .await
    }
}
