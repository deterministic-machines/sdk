use std::io::{self, Write};

use dvm_run::api::{
    CallOutcome, ControllerEvent, FrameDecoder, RunState, SandboxAnswer, SandboxAnswerKind,
    SandboxId, SandboxProgram, SandboxRun,
};
use dvm_run::{Client, Error};

use super::{Computer, Result, terminal};

pub async fn exec(client: &Client, computer: Computer, argv: Vec<String>) -> Result<u8> {
    let id = computer.id;
    let call = start(client, computer, argv, false).await?;
    receive(client, id, call, false).await
}

pub async fn shell(client: &Client, computer: Computer, size: terminal::Size) -> Result<u8> {
    let id = computer.id;
    let argv = vec![
        "/.dvm/guest-terminal".into(),
        size.cols.to_string(),
        size.rows.to_string(),
    ];
    let call = start(client, computer, argv, true).await?;
    let result = tokio::select! {
        result = receive(client, id, call, true) => result,
        result = send(client, id, call) => result,
    };
    if result.is_err() {
        let _ = client.command_input(id).close_stdin(call).await;
    }
    result
}

async fn start(client: &Client, computer: Computer, argv: Vec<String>, stdin: bool) -> Result<u64> {
    let vm = client.sandbox(computer.id).await?;
    if vm.run.state != RunState::Running
        || vm.branched_from.is_some_and(|b| b.recording_ns.is_none())
        || !vm.spec.takes_commands()
    {
        return Err("Choose a running computer that accepts commands".into());
    }
    let request = SandboxRun {
        program: SandboxProgram::Argv(argv),
        user: computer.user,
        cwd: None,
        env: Default::default(),
        stdin,
    };
    Ok(client.command_input(computer.id).run(request, None).await?)
}

async fn send(client: &Client, id: SandboxId, call: u64) -> Result<u8> {
    let mut terminal = terminal::Terminal::open()?;
    let mut writer = client.command_input(id);
    let mut buffer = [0; 32 * 1024 + 2];
    loop {
        let packet = terminal.next(&mut buffer).await?;
        match writer.stdin(call, packet.to_vec()).await {
            Err(Error::Conflict { .. }) => {
                // Another command can advance the input offset between keystrokes.
                writer = client.command_input(id);
                writer.stdin(call, packet.to_vec()).await?;
            }
            other => other?,
        }
    }
}

async fn receive(client: &Client, id: SandboxId, call: u64, shell: bool) -> Result<u8> {
    let mut events = client.events(Some(id.run()));
    let mut output = Output::default();
    loop {
        let update = match events.next().await? {
            ControllerEvent::Run { run } if run.id == id.run() && !run.state.is_active() => {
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
                let page = client
                    .sandbox_output_after(id, offset, output.stderr)
                    .await?
                    .output;
                let bytes = page.stdout.bytes();
                if bytes.is_empty() {
                    return Err("Missing command output".into());
                }
                let count = bytes.len().min((span.to - offset) as usize);
                output.write(call, &bytes[..count])?;
                offset += count as u64;
                output.stderr += page.stderr.bytes().len() as u64;
                output.offset = Some(offset);
            }
            if output.frames.buffered() != 0 {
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
