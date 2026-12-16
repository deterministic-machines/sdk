use dvm_api::{SandboxAnswer, SandboxAnswerKind, encode_frame};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

pub struct Poller(OwnedFd);

#[derive(Default)]
pub struct Answers {
    buffer: Vec<u8>,
}

impl Poller {
    pub fn new() -> io::Result<Self> {
        descriptor(unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) }).map(Self)
    }

    pub fn wait(&self, block: bool) -> io::Result<Option<RawFd>> {
        let mut event = libc::epoll_event { events: 0, u64: 0 };
        loop {
            match unsafe {
                libc::epoll_wait(
                    self.0.as_raw_fd(),
                    &mut event,
                    1,
                    if block { -1 } else { 0 },
                )
            } {
                0 => return Ok(None),
                1 => return Ok(Some(event.u64 as RawFd)),
                _ if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => continue,
                _ => return Err(io::Error::last_os_error()),
            }
        }
    }

    pub fn watch(&self, fd: RawFd, events: i32) -> io::Result<bool> {
        let mut event = libc::epoll_event {
            events: events as u32,
            u64: fd as u64,
        };
        if unsafe { libc::epoll_ctl(self.0.as_raw_fd(), libc::EPOLL_CTL_MOD, fd, &mut event) } == 0
        {
            return Ok(true);
        }
        if io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) {
            return Ok(false);
        }
        if io::Error::last_os_error().raw_os_error() != Some(libc::ENOENT) {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::epoll_ctl(self.0.as_raw_fd(), libc::EPOLL_CTL_ADD, fd, &mut event) } == 0
        {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::EPERM) {
            Ok(false)
        } else {
            Err(error)
        }
    }

    pub fn forget(&self, fd: RawFd) -> io::Result<()> {
        if unsafe {
            libc::epoll_ctl(
                self.0.as_raw_fd(),
                libc::EPOLL_CTL_DEL,
                fd,
                std::ptr::null_mut(),
            )
        } < 0
            && io::Error::last_os_error().raw_os_error() != Some(libc::ENOENT)
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Answers {
    pub fn push(&mut self, id: Option<u64>, answer: SandboxAnswerKind) {
        self.bytes(id, answer, &[]);
    }

    pub fn bytes(&mut self, id: Option<u64>, answer: SandboxAnswerKind, payload: &[u8]) {
        self.buffer
            .extend(encode_frame(&SandboxAnswer { id, answer }, payload));
    }

    pub fn error(&mut self, id: Option<u64>, error: impl std::fmt::Display) {
        self.push(id, SandboxAnswerKind::Error(error.to_string()));
    }

    pub fn flush(&mut self) -> io::Result<bool> {
        let mut remaining = self.buffer.as_slice();
        while !remaining.is_empty() {
            let count = unsafe { libc::write(1, remaining.as_ptr().cast(), remaining.len()) };
            if count < 0 {
                return match io::Error::last_os_error().kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::BrokenPipe => Ok(false),
                    _ => Err(io::Error::last_os_error()),
                };
            }
            if count == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            remaining = &remaining[count as usize..];
        }
        self.buffer.clear();
        Ok(true)
    }
}

pub fn descriptor(fd: RawFd) -> io::Result<OwnedFd> {
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

pub fn nonblocking(fd: RawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}
