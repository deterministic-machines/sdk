mod routes;

use std::collections::VecDeque;
use std::io;
use std::os::fd::RawFd;

use dvm_api::{Frame, FrameDecoder, SandboxAnswer, SandboxRequest, append_frame_header};
use routes::{Destination, Routes};

use crate::transport::{Answers, Event, Poller, nonblocking, receive};

struct Service {
    slot: usize,
    input: Option<RawFd>,
    pending: VecDeque<Vec<u8>>,
    sent: usize,
    output: RawFd,
    pidfd: RawFd,
    decoder: Option<FrameDecoder>,
    stopped: bool,
}

struct Session {
    services: Vec<Service>,
    routes: Routes,
    answers: Answers,
}

pub fn serve(names: Vec<String>) -> io::Result<()> {
    let mut poller = Poller::new()?;
    let mut session = Session {
        services: (0..names.len())
            .map(|slot| Service::open(slot, &poller))
            .collect::<io::Result<_>>()?,
        routes: Routes::new(names)?,
        answers: Answers::default(),
    };
    loop {
        match poller.next(true)? {
            Event::Request(Ok(frame)) => session.request(frame, &poller)?,
            Event::Request(Err(error)) => session.answers.error(None, error),
            Event::Ready(fd) => session.ready(fd, &poller)?,
            Event::Idle => {}
            Event::Shutdown => return Ok(()),
        }
        if !session.answers.flush()? {
            return Ok(());
        }
    }
}

impl Service {
    const FIRST_FD: usize = 3;
    const DESCRIPTORS: usize = 3;

    fn slot_of(fd: RawFd) -> usize {
        (fd as usize - Self::FIRST_FD) / Self::DESCRIPTORS
    }

    fn open(slot: usize, poller: &Poller) -> io::Result<Self> {
        let input = (Self::FIRST_FD + Self::DESCRIPTORS * slot) as RawFd;
        let (output, pidfd) = (input + 1, input + 2);
        nonblocking(input)?;
        nonblocking(output)?;
        if !poller.watch(output, libc::EPOLLIN)? || !poller.watch(pidfd, libc::EPOLLIN)? {
            return Err(io::Error::other(
                "expected a command channel and service pidfd",
            ));
        }
        Ok(Self {
            slot,
            input: Some(input),
            pending: VecDeque::new(),
            sent: 0,
            output,
            pidfd,
            decoder: Some(FrameDecoder::default()),
            stopped: false,
        })
    }

    fn enqueue(
        &mut self,
        request: &SandboxRequest,
        payload: Vec<u8>,
    ) -> Result<bool, &'static str> {
        if self.input.is_none() {
            return Err("service is unavailable");
        }
        let mut header = Vec::new();
        append_frame_header(&mut header, request, payload.len());
        if header.len() - 1 > dvm_api::MAX_HEADER {
            return Err("command header too long");
        }
        let idle = self.pending.is_empty();
        self.pending.push_back(header);
        if !payload.is_empty() {
            self.pending.push_back(payload);
        }
        Ok(idle)
    }

    fn write(&mut self, poller: &Poller) -> io::Result<()> {
        let Some(fd) = self.input else { return Ok(()) };
        while let Some(piece) = self.pending.front() {
            let bytes = &piece[self.sent..];
            let count = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
            if count < 0 {
                return match io::Error::last_os_error().kind() {
                    io::ErrorKind::Interrupted => continue,
                    io::ErrorKind::WouldBlock => {
                        poller.watch(fd, libc::EPOLLOUT)?;
                        Ok(())
                    }
                    _ => self.stop_writing(poller),
                };
            }
            if count == 0 {
                return self.stop_writing(poller);
            }
            self.sent += count as usize;
            if self.sent == piece.len() {
                self.pending.pop_front();
                self.sent = 0;
            }
        }
        poller.forget(fd)
    }

    fn stop_writing(&mut self, poller: &Poller) -> io::Result<()> {
        if let Some(fd) = self.input.take() {
            poller.forget(fd)?;
            self.pending.clear();
        }
        Ok(())
    }

    fn finished(&self) -> bool {
        self.stopped && self.decoder.is_none()
    }

    fn stop(&self) -> io::Result<()> {
        if self.stopped {
            return Ok(());
        }
        let result =
            unsafe { libc::syscall(libc::SYS_pidfd_send_signal, self.pidfd, libc::SIGKILL, 0, 0) };
        if result < 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Session {
    fn request(&mut self, frame: Frame<serde_json::Value>, poller: &Poller) -> io::Result<()> {
        let id = frame.header.get("id").and_then(serde_json::Value::as_u64);
        let mut request = match serde_json::from_value::<SandboxRequest>(frame.header) {
            Ok(request) => request,
            Err(error) => {
                self.answers.error(id, error);
                return Ok(());
            }
        };
        match self.routes.request(&mut request) {
            Err(error) => self.answers.error(id, error),
            Ok(Destination::Ignore) => {}
            Ok(Destination::Stop(slot)) => {
                let service = &self.services[slot];
                if service.finished() {
                    self.routes.closed(slot, true, &mut self.answers);
                } else if let Err(error) = service.stop() {
                    self.routes.refused(&request, error, &mut self.answers);
                }
            }
            Ok(Destination::Server(slot)) => {
                let service = &mut self.services[slot];
                match service.enqueue(&request, frame.payload) {
                    Err(error) => self.routes.refused(&request, error, &mut self.answers),
                    Ok(true) => service.write(poller)?,
                    Ok(false) => {}
                }
            }
        }
        Ok(())
    }

    fn ready(&mut self, fd: RawFd, poller: &Poller) -> io::Result<()> {
        let slot = Service::slot_of(fd);
        self.services[slot].ready(fd, poller, &mut self.routes, &mut self.answers)
    }
}

impl Service {
    fn ready(
        &mut self,
        fd: RawFd,
        poller: &Poller,
        routes: &mut Routes,
        answers: &mut Answers,
    ) -> io::Result<()> {
        let slot = self.slot;
        if fd == self.pidfd {
            poller.forget(fd)?;
            self.stopped = true;
            self.stop_writing(poller)?;
            // PID 1 has drained, but the reply pipe can still contain complete frames.
            if self.decoder.is_none() {
                routes.closed(slot, true, answers);
            }
            return Ok(());
        }
        if self.input == Some(fd) {
            return self.write(poller);
        }
        let Some(decoder) = &mut self.decoder else {
            return Ok(());
        };
        if !receive(fd, decoder)? {
            return self.close(poller, routes, answers);
        }
        while let Some(frame) = decoder.next_frame::<SandboxAnswer>() {
            let Ok(frame) = frame else {
                return self.close(poller, routes, answers);
            };
            if frame.header.id.is_none() {
                return self.close(poller, routes, answers);
            }
            if routes.forward(slot, &frame.header) {
                answers.bytes(frame.header.id, frame.header.answer, &frame.payload);
            }
        }
        Ok(())
    }

    fn close(
        &mut self,
        poller: &Poller,
        routes: &mut Routes,
        answers: &mut Answers,
    ) -> io::Result<()> {
        self.stop_writing(poller)?;
        if self.decoder.take().is_some() {
            poller.forget(self.output)?;
        }
        routes.closed(self.slot, self.stopped, answers);
        Ok(())
    }
}
