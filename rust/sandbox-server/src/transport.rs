use dvm_api::{SandboxAnswer, SandboxAnswerKind, append_frame_header};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

#[derive(Default)]
pub struct Answers {
    buffer: Vec<u8>,
}

pub struct Poller {
    epoll: OwnedFd,
    signals: OwnedFd,
    input: dvm_api::FrameDecoder,
    stdin: Stdin,
    eof: bool,
}

#[derive(PartialEq)]
enum Stdin {
    Watched,
    Polled,
    Ended,
}

impl Poller {
    fn wait(&self, block: bool) -> io::Result<Option<RawFd>> {
        let mut event = libc::epoll_event { events: 0, u64: 0 };
        loop {
            match unsafe {
                libc::epoll_wait(
                    self.epoll.as_raw_fd(),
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
        if unsafe { libc::epoll_ctl(self.epoll.as_raw_fd(), libc::EPOLL_CTL_MOD, fd, &mut event) }
            == 0
        {
            return Ok(true);
        }
        if io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) {
            return Ok(false);
        }
        if io::Error::last_os_error().raw_os_error() != Some(libc::ENOENT) {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::epoll_ctl(self.epoll.as_raw_fd(), libc::EPOLL_CTL_ADD, fd, &mut event) }
            == 0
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
                self.epoll.as_raw_fd(),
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
        append_frame_header(
            &mut self.buffer,
            &SandboxAnswer { id, answer },
            payload.len(),
        );
        self.buffer.extend_from_slice(payload);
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

pub enum Event {
    Request(Result<dvm_api::Frame<serde_json::Value>, dvm_api::FrameError>),
    Ready(RawFd),
    Idle,
    Shutdown,
}

impl Poller {
    pub fn new() -> io::Result<Self> {
        let mut poller = Self {
            epoll: descriptor(unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) })?,
            signals: signal_fd()?,
            input: Default::default(),
            stdin: Stdin::Polled,
            eof: false,
        };
        nonblocking(0)?;
        poller.watch(poller.signals.as_raw_fd(), libc::EPOLLIN)?;
        if poller.watch(0, libc::EPOLLIN)? {
            poller.stdin = Stdin::Watched;
        }
        Ok(poller)
    }

    fn stop_reading(&mut self) -> io::Result<()> {
        if self.stdin == Stdin::Watched {
            self.forget(0)?;
        }
        self.stdin = Stdin::Ended;
        Ok(())
    }

    /// Stdin reached EOF, as opposed to ending at an oversized frame.
    pub fn at_eof(&self) -> bool {
        self.eof
    }

    pub fn next(&mut self, block: bool) -> io::Result<Event> {
        if let Some(frame) = self.input.next_frame() {
            if self.input.is_ended() {
                self.stop_reading()?;
            }
            return Ok(Event::Request(frame));
        }
        let polled = self.stdin == Stdin::Polled;
        match self.wait(block && !polled)? {
            Some(fd) if fd == self.signals.as_raw_fd() => {
                return Ok(if take_signals(fd)? {
                    Event::Shutdown
                } else {
                    Event::Idle
                });
            }
            Some(0) => {}
            Some(fd) => return Ok(Event::Ready(fd)),
            None if !polled => return Ok(Event::Idle),
            None => {}
        }
        if !receive(0, &mut self.input)? {
            self.eof = true;
            self.stop_reading()?;
            if self.input.buffered() != 0 {
                return Ok(Event::Request(Err(dvm_api::FrameError::Cut)));
            }
        }
        Ok(Event::Idle)
    }
}

pub fn receive(fd: RawFd, decoder: &mut dvm_api::FrameDecoder) -> io::Result<bool> {
    let mut bytes = [0; 64 * 1024];
    let count = unsafe { libc::read(fd, bytes.as_mut_ptr().cast(), bytes.len()) };
    if count < 0 {
        return match io::Error::last_os_error().kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => Ok(true),
            _ => Err(io::Error::last_os_error()),
        };
    }
    decoder.push(&bytes[..count as usize]);
    Ok(count != 0)
}

extern "C" fn termination_handler(_: i32) {}

fn signal_fd() -> io::Result<OwnedFd> {
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        libc::sigemptyset(&mut action.sa_mask);
        action.sa_sigaction = termination_handler as *const () as usize;
        for signal in [libc::SIGTERM, libc::SIGINT] {
            // PID 1 needs a handler for the host to forward these signals.
            if libc::sigaction(signal, &action, std::ptr::null_mut()) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        action.sa_sigaction = libc::SIG_DFL;
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut());
        let mut mask = std::mem::zeroed();
        libc::sigemptyset(&mut mask);
        for signal in [libc::SIGCHLD, libc::SIGTERM, libc::SIGINT, libc::SIGPIPE] {
            libc::sigaddset(&mut mask, signal);
        }
        if libc::sigprocmask(libc::SIG_BLOCK, &mask, std::ptr::null_mut()) < 0 {
            return Err(io::Error::last_os_error());
        }
        descriptor(libc::signalfd(
            -1,
            &mask,
            libc::SFD_CLOEXEC | libc::SFD_NONBLOCK,
        ))
    }
}

fn take_signals(fd: RawFd) -> io::Result<bool> {
    loop {
        let mut signal = std::mem::MaybeUninit::<libc::signalfd_siginfo>::uninit();
        let count = unsafe {
            libc::read(
                fd,
                signal.as_mut_ptr().cast(),
                size_of::<libc::signalfd_siginfo>(),
            )
        };
        if count < 0 {
            return match io::Error::last_os_error().kind() {
                io::ErrorKind::WouldBlock => Ok(false),
                io::ErrorKind::Interrupted => continue,
                _ => Err(io::Error::last_os_error()),
            };
        }
        if count as usize != size_of::<libc::signalfd_siginfo>() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "short signalfd read",
            ));
        }
        if matches!(
            unsafe { signal.assume_init() }.ssi_signo as i32,
            libc::SIGTERM | libc::SIGINT
        ) {
            return Ok(true);
        }
    }
}
