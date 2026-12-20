use std::collections::VecDeque;

use dvm_api::{
    MAX_HEADER, SandboxId, SandboxInput, SandboxRequest, SandboxRequestAction, SandboxRun,
    SandboxStdin, encode_frame,
};
use tokio::sync::Mutex;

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

enum Request {
    Run {
        run: SandboxRun,
        newest: Option<u64>,
        first: bool,
    },
    Stdin(u64, Option<Vec<u8>>),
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
        self.send(Request::Run {
            run,
            newest,
            first: false,
        })
        .await
        .map(Option::unwrap)
    }

    pub async fn run_first(&self, run: SandboxRun) -> Result<Option<u64>> {
        self.send(Request::Run {
            run,
            newest: None,
            first: true,
        })
        .await
    }

    pub async fn stdin(&self, id: u64, bytes: Vec<u8>) -> Result<()> {
        self.send(Request::Stdin(id, Some(bytes))).await.map(drop)
    }

    pub async fn close_stdin(&self, id: u64) -> Result<()> {
        self.send(Request::Stdin(id, None)).await.map(drop)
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
    async fn drain(
        &mut self,
        calls: &SandboxCalls,
        request: Option<Request>,
    ) -> Result<Option<u64>> {
        self.waiting.extend(request);
        let mut last = None;
        self.writer.flush(calls).await?;
        while !self.waiting.is_empty() {
            let at = self.writer.ready(calls).await?;
            let (id, action, bytes) = match self.waiting.pop_front().unwrap() {
                Request::Run { first: true, .. } if at != 0 => {
                    last = None;
                    continue;
                }
                Request::Run { run, newest, .. } => (
                    at.max(newest.map_or(0, |n| n.saturating_add(1))),
                    SandboxRequestAction::Run(run),
                    Vec::new(),
                ),
                Request::Stdin(id, bytes) => (
                    id,
                    SandboxRequestAction::Stdin(SandboxStdin {
                        close: bytes.is_none(),
                    }),
                    bytes.unwrap_or_default(),
                ),
            };
            last = Some(id);
            self.writer
                .post(
                    calls,
                    SandboxRequest {
                        id,
                        service: None,
                        action,
                    },
                    &bytes,
                )
                .await?;
        }
        Ok(last)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Writer {
    offset: Option<u64>,
    pending: Vec<u8>,
    sent: usize,
}

impl Writer {
    pub(crate) fn new(offset: Option<u64>) -> Self {
        Self {
            offset,
            ..Self::default()
        }
    }

    pub(crate) async fn ready(&mut self, calls: &SandboxCalls) -> Result<u64> {
        if self.offset.is_none() {
            self.offset = Some(calls.append(0, &[]).await?);
        }
        self.flush(calls).await?;
        Ok(self.offset.unwrap())
    }

    pub(crate) async fn post(
        &mut self,
        calls: &SandboxCalls,
        request: SandboxRequest,
        payload: &[u8],
    ) -> Result<()> {
        let frame = encode_frame(&request, payload);
        if frame.len() - payload.len() - 1 > MAX_HEADER
            || payload.len() as u64 > dvm_api::MAX_PAYLOAD
        {
            return Err(Error::SandboxRequest {
                reason: "request exceeds the sandbox frame limit".into(),
            });
        }
        self.pending = frame;
        self.flush(calls).await
    }

    // Keep the exact chunk until acknowledged, even if the future is cancelled.
    async fn flush(&mut self, calls: &SandboxCalls) -> Result<()> {
        while self.sent < self.pending.len() {
            let end = self
                .pending
                .len()
                .min(self.sent + SandboxInput::MAX_CHUNK_BYTES);
            self.offset = Some(
                calls
                    .append(self.offset.unwrap(), &self.pending[self.sent..end])
                    .await?,
            );
            self.sent = end;
        }
        self.sent = 0;
        self.pending = Vec::new();
        Ok(())
    }
}

impl SandboxCalls {
    async fn append(&self, offset: u64, bytes: &[u8]) -> Result<u64> {
        let state = self
            .while_live(self.client.input(
                &format!("{}/input", self.path),
                &SandboxInput { offset },
                bytes,
            ))
            .await?;
        Ok(state.length)
    }
}
