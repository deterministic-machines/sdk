//! The screen of a sandbox and the records used by the SDK to draw it.

use serde::{Deserialize, Serialize};

use crate::{ExecEvent, RunId, ThreadOrigin};

/// A sandbox's screen: the framebuffer file of the first Xvfb it ran with
/// `-fbdir <dir>`, `<dir>/Xvfb_screen0`, an XWD image; Xvfb's thread,
/// which alone draws it; and when it started, in ns since the run's start.
/// The path is in the root of a `service`, as a [`ThreadOrigin`] says it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxScreen {
    pub path: String,
    #[serde(default, skip_serializing_if = "is_main")]
    pub service: u32,
    pub thread: u64,
    pub starts_ns: u64,
}

fn is_main(service: &u32) -> bool {
    *service == 0
}

impl SandboxScreen {
    /// The first, as it is the display the sandbox started with; a later
    /// Xvfb is another display, or the same one started again in the same
    /// file. It's taken to be in the main service if no origin says.
    pub fn of<'a>(
        execs: impl IntoIterator<Item = &'a ExecEvent>,
        origins: impl IntoIterator<Item = &'a ThreadOrigin>,
    ) -> Option<Self> {
        let (screen, event) = execs
            .into_iter()
            .filter_map(|exec| Some((Self::of_exec(exec)?, exec.event)))
            .min_by_key(|(screen, _)| screen.starts_ns)?;
        let origin = ThreadOrigin::of_event(origins, screen.thread, event);
        let service = origin.map_or(0, |origin| origin.service);
        Some(Self { service, ..screen })
    }

    fn of_exec(exec: &ExecEvent) -> Option<Self> {
        let (program, arguments) = exec.argv.split_first()?;
        if program.rsplit('/').next() != Some("Xvfb") {
            return None;
        }
        let flag = arguments.iter().position(|argument| argument == "-fbdir")?;
        let directory = arguments.get(flag + 1)?.strip_prefix('/')?;
        let names: Vec<&str> = directory
            .split('/')
            .filter(|name| !name.is_empty())
            .chain(["Xvfb_screen0"])
            .collect();
        Some(Self {
            path: format!("/{}", names.join("/")),
            service: 0,
            thread: exec.thread,
            starts_ns: exec.since_start_ns,
        })
    }
}

/// A sandbox's film, made once by replaying its recording while following
/// its screen's file, and kept: where it is, in its `format`, and how long
/// it is so far. `run` names its bytes and need not be a run's id. The film
/// may go on under another name, as a branch's may start with its parent's:
/// its `prefix` says up to where it's the one of that name. Without one, it
/// starts anew.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxFilm {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub replayed_ns: Option<u64>,
    pub run: Option<RunId>,
    pub screen: Option<SandboxScreen>,
    pub state: FilmState,
    pub format: u32,
    pub length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub prefix: Option<FilmPrefix>,
}

/// A film's first `length` bytes, which are the first of the film `run`
/// names too: what a reader has of that film it need not read again. The
/// bytes of a name are never others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct FilmPrefix {
    pub run: RunId,
    pub length: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub enum FilmState {
    /// None was asked for, or the one there was can't be read here.
    None,
    /// Asked for, none of it made yet, it waits for a runner with room.
    Waiting,
    /// Being made: it grows.
    Making,
    Complete,
    /// It failed, and why; what it kept is served still.
    Failed {
        reason: String,
    },
}

impl FilmState {
    /// Whether more of the film is to come.
    pub fn grows(&self) -> bool {
        matches!(self, Self::Waiting | Self::Making)
    }
}

/// The header of the film's route's answer, a frame: the film, and where
/// in it the bytes that follow start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct FilmPart {
    pub film: SandboxFilm,
    pub offset: u64,
}

/// A film's record (`FILM_FORMAT`), its header; its bytes are its pages',
/// one zstd frame, as dvm gave them. The screen's file at the point `event`
/// of its thread, at `recording_ns`, is `size` bytes long (none: no file
/// there); `reset`, it is rebuilt from none; `more`, the point's next record
/// follows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct FilmRecord {
    pub event: u64,
    pub recording_ns: u64,
    pub size: Option<u64>,
    pub reset: bool,
    pub pages: Vec<u64>,
    pub more: bool,
}

/// A complete framebuffer update and the byte position following it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilmCut {
    pub event: u64,
    pub length: u64,
    pub recording_ns: u64,
}

impl FilmRecord {
    pub fn cut(&self, length: u64) -> Option<FilmCut> {
        (!self.more).then_some(FilmCut {
            event: self.event,
            length,
            recording_ns: self.recording_ns,
        })
    }
}

/// A line of a file's changed pages, as dvm says them (`file-pages`):
/// the file's size then, none while no regular file is at its path;
/// whether to start from no file (`reset`); the pages' numbers, of 4096
/// bytes, whose bytes follow it, one zstd frame, the file's last page cut
/// at its end; and whether another line of the same answer follows
/// (`more`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct FilePages {
    pub size: Option<u64>,
    pub reset: bool,
    pub pages: Vec<u64>,
    pub more: bool,
}

/// The header of the live screen's route's answer, a frame: the sandbox's
/// screen, if it has one yet, and the answer it read last (`seq`), to ask
/// after next. Its bytes are records, each a frame of a `FilePages` and
/// its pages' bytes, in order: applied to what was read up to `after`, or
/// from no file where the first says `reset`, they make the screen as of
/// `seq`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct LiveScreenPart {
    pub screen: Option<SandboxScreen>,
    pub seq: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exec(argv: &[&str], since_start_ns: u64, thread: u64) -> ExecEvent {
        ExecEvent {
            since_start_ns,
            thread,
            process: thread,
            operations: 0,
            event: 1,
            argv: argv.iter().map(|argument| (*argument).to_owned()).collect(),
            truncated: false,
        }
    }

    #[test]
    fn a_sandboxs_screen_is_its_first_xvfbs_with_an_absolute_fbdir() {
        let execs = [
            exec(&["/bin/sh", "-c", "Xvfb :1 -fbdir /var/fb"], 1, 2),
            exec(&["Xvfb", ":2", "-fbdir", "relative"], 2, 3),
            exec(&["/usr/bin/Xvfb", ":1", "-fbdir", "//var//fb/"], 20, 16),
            exec(&["/usr/bin/Xvfb", ":3", "-fbdir", "/tmp"], 30, 40),
            exec(&["/usr/bin/Xvfb", ":4"], 5, 41),
        ];
        assert_eq!(
            SandboxScreen::of(&execs, &[]),
            Some(SandboxScreen {
                path: "/var/fb/Xvfb_screen0".to_owned(),
                service: 0,
                thread: 16,
                starts_ns: 20,
            })
        );
        assert_eq!(SandboxScreen::of(&execs[..2], &[]), None);
    }

    #[test]
    fn a_screen_is_in_the_service_of_the_thread_that_had_its_number_then() {
        let origin = |begins, service| ThreadOrigin {
            since_start_ns: begins,
            thread: 16,
            begins,
            process: 16 + begins,
            service,
            pid: 1,
            maker: None,
        };
        let started = ExecEvent {
            event: 95,
            ..exec(&["Xvfb", ":1", "-fbdir", "/var/fb"], 20, 16)
        };
        let origins = [origin(0, 1), origin(91, 2), origin(200, 3)];
        let screen = SandboxScreen::of([&started], &origins).unwrap();
        assert_eq!(screen.service, 2);
    }

    #[test]
    fn a_film_without_a_prefix_reads_and_writes_as_before_prefixes() {
        let film = SandboxFilm {
            replayed_ns: None,
            run: Some(RunId::new(7)),
            screen: None,
            state: FilmState::Making,
            format: 1,
            length: 30,
            prefix: None,
        };
        let earlier = r#"{"run":7,"screen":null,"state":{"kind":"making"},"format":1,"length":30}"#;
        assert_eq!(serde_json::to_string(&film).unwrap(), earlier);
        assert_eq!(serde_json::from_str::<SandboxFilm>(earlier).unwrap(), film);
        let branchs = SandboxFilm {
            prefix: Some(FilmPrefix {
                run: RunId::new(5),
                length: 12,
            }),
            ..film
        };
        let written = serde_json::to_string(&branchs).unwrap();
        assert!(
            written.ends_with(r#","prefix":{"run":5,"length":12}}"#),
            "{written}"
        );
        assert_eq!(
            serde_json::from_str::<SandboxFilm>(&written).unwrap(),
            branchs
        );
    }
}
