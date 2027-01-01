use std::cell::Cell;
use std::io::{self, Write};
use std::num::NonZeroU32;

use dvm_run::api::{
    CallOutcome, ControllerEvent, Following, FrameDecoder, SandboxAnswer, SandboxAnswerKind,
    SandboxId, SandboxProgram, SandboxRun,
};
use dvm_run::{Client, outlasting};
use tokio::sync::Mutex;

use super::{Computer, Result, terminal};

pub async fn exec(
    client: &Client,
    computer: Computer,
    cpus: Option<NonZeroU32>,
    argv: Vec<String>,
) -> Result<u8> {
    let id = computer.id;
    let request = SandboxRun {
        program: SandboxProgram::Argv(argv),
        user: computer.user,
        cwd: None,
        env: Default::default(),
        stdin: false,
        cpus,
    };
    let call = start(client, id, request).await?;
    receive(client, id, call, false).await
}

pub async fn shell(client: &Client, computer: Computer, size: terminal::Size) -> Result<u8> {
    let id = computer.id;
    let request = SandboxRun {
        program: SandboxProgram::Argv(vec![
            "/.dvm/guest-terminal".into(),
            size.cols.to_string(),
            size.rows.to_string(),
        ]),
        user: computer.user,
        cwd: None,
        env: Default::default(),
        stdin: true,
        cpus: None,
    };
    let call = start(client, id, request).await?;
    let result = tokio::select! {
        result = receive(client, id, call, true) => result,
        result = send(client, id, call) => result,
    };
    if result.is_err() {
        let _ = client.command_input(id).close_stdin(call).await;
    }
    result
}

async fn start(client: &Client, id: SandboxId, request: SandboxRun) -> Result<u64> {
    let vm = client.sandbox(id).await?;
    if !vm.accepts_shells() {
        return Err("Choose a running computer that accepts commands".into());
    }
    Ok(client.command_input(id).run(request, None).await?)
}

async fn send(client: &Client, id: SandboxId, call: u64) -> Result<u8> {
    let mut terminal = terminal::Terminal::open()?;
    let writer = client.command_input(id);
    let mut buffer = [0; 32 * 1024 + 2];
    loop {
        let packet = Cell::new(Some(terminal.next(&mut buffer).await?.to_vec()));
        outlasting(|| async {
            match packet.take() {
                Some(packet) => writer.stdin(call, packet).await,
                // The writer has it until it's in: again, it would go in twice.
                None => writer.flush().await,
            }
        })
        .await?;
    }
}

async fn receive(client: &Client, id: SandboxId, call: u64, shell: bool) -> Result<u8> {
    let events = Mutex::new(client.events(Following {
        output: Some(id.run()),
        ..Following::default()
    }));
    let mut output = Output::default();
    loop {
        let update = match outlasting(|| async { events.lock().await.next().await }).await? {
            ControllerEvent::Run { run } if run.id == id.run() && !run.is_active() => {
                return Err("The computer stopped".into());
            }
            ControllerEvent::Call { run, call: event } if run == id.run() && event.id == call => {
                event
            }
            _ => continue,
        };
        if let Some(span) = update.answers {
            let mut offset = output.offset.unwrap_or(span.from);
            while offset < span.to {
                let page = outlasting(|| client.sandbox_output_after(id, offset, output.stderr))
                    .await?
                    .output;
                let bytes = page.stdout.bytes();
                if bytes.is_empty() {
                    return Err("Missing command output".into());
                }
                // All of it, also what no event told of yet: it isn't read again.
                output.write(call, bytes)?;
                offset += bytes.len() as u64;
                output.stderr += page.stderr.bytes().len() as u64;
                output.offset = Some(offset);
            }
            if output.frames.buffered() as u64 > offset - span.to {
                return Err("Incomplete command output".into());
            }
        }
        match update.outcome {
            None => continue,
            Some(CallOutcome::Failed { message }) => return Err(message.into()),
            Some(CallOutcome::Exited { code }) => {
                if shell && !output.connected {
                    return Err("Could not start the terminal. Check the guest user and /bin/bash or /bin/sh.".into());
                }
                return Ok(code as u8);
            }
            _ => return Err("Command did not exit".into()),
        }
    }
}

#[derive(Default)]
struct Output {
    frames: FrameDecoder,
    offset: Option<u64>,
    stderr: u64,
    connected: bool,
}

impl Output {
    fn write(&mut self, call: u64, bytes: &[u8]) -> Result<()> {
        self.frames.push(bytes);
        while let Some(frame) = self.frames.next_frame::<SandboxAnswer>() {
            let frame = frame?;
            if frame.header.id != Some(call) {
                continue;
            }
            match frame.header.answer {
                SandboxAnswerKind::Stdout(true) => {
                    self.connected = true;
                    let mut out = io::stdout().lock();
                    out.write_all(&frame.payload)?;
                    out.flush()?;
                }
                SandboxAnswerKind::Stderr(true) => io::stderr().write_all(&frame.payload)?,
                _ => (),
            }
        }
        Ok(())
    }
}
