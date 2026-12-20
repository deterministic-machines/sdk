use std::io;
use std::os::windows::io::{AsRawHandle, RawHandle};

use tokio::io::AsyncReadExt;
use windows_sys::Win32::System::Console::{
    CONSOLE_SCREEN_BUFFER_INFO, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
    GetConsoleScreenBufferInfo, SetConsoleMode,
};

use super::{Result, Size};

pub fn size() -> Result<Size> {
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    if unsafe { GetConsoleScreenBufferInfo(io::stdout().as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let rect = info.srWindow;
    Ok(Size {
        cols: (rect.Right - rect.Left + 1) as u16,
        rows: (rect.Bottom - rect.Top + 1) as u16,
    })
}

struct Mode {
    handle: RawHandle,
    saved: u32,
}

impl Mode {
    fn set(handle: RawHandle, enable: u32, disable: u32) -> io::Result<Self> {
        let mut saved = 0;
        unsafe {
            if GetConsoleMode(handle, &mut saved) == 0
                || SetConsoleMode(handle, (saved | enable) & !disable) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Self { handle, saved })
    }
}

impl Drop for Mode {
    fn drop(&mut self) {
        unsafe {
            SetConsoleMode(self.handle, self.saved);
        }
    }
}

pub struct Input {
    _input: Mode,
    _output: Mode,
    tty: tokio::io::Stdin,
}

impl Input {
    pub fn open() -> Result<Self> {
        Ok(Self {
            _input: Mode::set(
                io::stdin().as_raw_handle(),
                ENABLE_VIRTUAL_TERMINAL_INPUT,
                ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT,
            )?,
            _output: Mode::set(
                io::stdout().as_raw_handle(),
                ENABLE_VIRTUAL_TERMINAL_PROCESSING,
                0,
            )?,
            tty: tokio::io::stdin(),
        })
    }

    pub async fn read(&mut self, bytes: &mut [u8]) -> Result<Option<usize>> {
        Ok(Some(self.tty.read(bytes).await?))
    }
}
