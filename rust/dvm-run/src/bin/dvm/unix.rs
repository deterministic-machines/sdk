use std::io;

use rustix::termios::{self, OptionalActions, Termios};
use tokio::io::AsyncReadExt;
use tokio::signal::unix::{Signal, SignalKind, signal};

use super::{Result, Size};

pub fn size() -> Result<Size> {
    let window = termios::tcgetwinsize(io::stdout())?;
    Ok(Size {
        cols: window.ws_col,
        rows: window.ws_row,
    })
}

pub struct Input {
    tty: tokio::io::Stdin,
    original: Termios,
    resize: Signal,
    hangup: Signal,
    terminate: Signal,
    interrupt: Signal,
}

impl Input {
    pub fn open() -> Result<Self> {
        let tty = tokio::io::stdin();
        let original = termios::tcgetattr(io::stdin())?;
        let input = Self {
            tty,
            original,
            resize: signal(SignalKind::window_change())?,
            hangup: signal(SignalKind::hangup())?,
            terminate: signal(SignalKind::terminate())?,
            interrupt: signal(SignalKind::interrupt())?,
        };
        let mut raw = input.original.clone();
        raw.make_raw();
        termios::tcsetattr(io::stdin(), OptionalActions::Now, &raw)?;
        Ok(input)
    }

    pub async fn read(&mut self, bytes: &mut [u8]) -> Result<Option<usize>> {
        tokio::select! {
            _ = self.resize.recv() => Ok(None),
            _ = self.hangup.recv() => Err("Terminal disconnected".into()),
            _ = self.terminate.recv() => Err("Terminated".into()),
            _ = self.interrupt.recv() => Err("Interrupted".into()),
            count = self.tty.read(bytes) => Ok(Some(count?)),
        }
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(io::stdin(), OptionalActions::Now, &self.original);
    }
}
