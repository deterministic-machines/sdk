use std::io::{self, IsTerminal};

use super::Result;

#[cfg(unix)]
#[path = "unix.rs"]
mod native;
#[cfg(windows)]
#[path = "windows.rs"]
mod native;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

pub fn size() -> Result<Size> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("A shell needs a terminal. For scripts use dvm exec.".into());
    }
    let size = native::size()?;
    if size.cols == 0 || size.rows == 0 {
        return Ok(Size { cols: 80, rows: 24 });
    }
    Ok(size)
}

pub struct Terminal {
    input: native::Input,
    resized: bool,
}

impl Terminal {
    pub fn open() -> Result<Self> {
        Ok(Self {
            input: native::Input::open()?,
            resized: true,
        })
    }

    pub async fn next<'a>(&mut self, packet: &'a mut [u8]) -> Result<&'a [u8]> {
        if !self.resized {
            match self.input.read(&mut packet[2..]).await? {
                Some(0) => return Err("Terminal input closed".into()),
                Some(n) => {
                    packet[..2].copy_from_slice(&u16::try_from(n)?.to_be_bytes());
                    return Ok(&packet[..2 + n]);
                }
                None => (),
            }
        }
        self.resized = false;
        let Size { cols, rows } = size()?;
        packet[..2].fill(0);
        packet[2..4].copy_from_slice(&cols.to_be_bytes());
        packet[4..6].copy_from_slice(&rows.to_be_bytes());
        Ok(&packet[..6])
    }
}
