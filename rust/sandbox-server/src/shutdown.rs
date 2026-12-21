use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::time::Duration;

use crate::commands::Commands;
use crate::transport::{Poller, descriptor};

/// A rebootable server's way out once its input ended: SIGTERM to every
/// command, then SIGKILL once `grace` has passed on the monotonic clock,
/// which under dvm is the guest's own, recorded time.
pub struct Shutdown {
    timer: OwnedFd,
    killed: bool,
}

impl Shutdown {
    pub fn begin(grace: Duration, commands: &Commands, poller: &Poller) -> io::Result<Self> {
        let timer = descriptor(unsafe {
            libc::timerfd_create(
                libc::CLOCK_MONOTONIC,
                libc::TFD_NONBLOCK | libc::TFD_CLOEXEC,
            )
        })?;
        // A zero expiry would disarm the timer instead of firing it at once.
        let grace = grace.max(Duration::from_nanos(1));
        let expiry = libc::itimerspec {
            it_interval: libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: libc::timespec {
                tv_sec: grace.as_secs() as libc::time_t,
                tv_nsec: grace.subsec_nanos() as libc::c_long,
            },
        };
        if unsafe { libc::timerfd_settime(timer.as_raw_fd(), 0, &expiry, std::ptr::null_mut()) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        poller.watch(timer.as_raw_fd(), libc::EPOLLIN)?;
        commands.signal_all(libc::SIGTERM);
        Ok(Self {
            timer,
            killed: false,
        })
    }

    /// Takes `fd` if it is the grace timer's, killing what is left.
    pub fn expired(&mut self, fd: RawFd, commands: &Commands, poller: &Poller) -> io::Result<bool> {
        if fd != self.timer.as_raw_fd() {
            return Ok(false);
        }
        poller.forget(fd)?;
        self.killed = true;
        commands.signal_all(libc::SIGKILL);
        Ok(true)
    }

    /// Within the grace, commands may still write until their pipes end;
    /// after it, a descendant that left its command's process group could
    /// hold them open for good, so their reaping is enough.
    pub fn is_done(&self, commands: &Commands) -> bool {
        if self.killed {
            commands.all_exited()
        } else {
            commands.is_empty()
        }
    }
}
