//! A sandbox's screen, and its film: what the film's route says of it with
//! the film's bytes, which only the runner that wrote them and the panel
//! that reads them know the meaning of.

use serde::{Deserialize, Serialize};

use crate::{ExecEvent, FrameDecoder, FrameError, RunId};

/// A sandbox's screen: the framebuffer file of the first Xvfb it ran with
/// `-fbdir <dir>`, `<dir>/Xvfb_screen0`, an XWD image; Xvfb's thread,
/// which alone draws it; and when it started, in ns since the run's start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxScreen {
    pub path: String,
    pub thread: u64,
    pub starts_ns: u64,
}

impl SandboxScreen {
    /// The first, as it is the display the sandbox started with; a later
    /// Xvfb is another display, or the same one started again in the same
    /// file.
    pub fn of(execs: &[ExecEvent]) -> Option<Self> {
        execs
            .iter()
            .filter_map(Self::of_exec)
            .min_by_key(|screen| screen.starts_ns)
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
            thread: exec.thread,
            starts_ns: exec.since_start_ns,
        })
    }
}

/// A sandbox's film, made once by replaying its recording while following
/// its screen's file, and kept: where it is, in its `format`, and how long
/// it is so far. A branch's starts with its parent's up to its cut. Made
/// again, it's another `run`'s, and starts anew.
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

#[derive(Debug)]
pub struct FilmCutScan {
    frames: FrameDecoder,
    through: u64,
    last: Option<FilmCut>,
}

impl FilmCutScan {
    pub fn new(through: u64) -> Self {
        Self {
            frames: FrameDecoder::default(),
            through,
            last: None,
        }
    }

    /// Returns true once no later record can belong to the prefix.
    pub fn push(&mut self, bytes: &[u8]) -> Result<bool, FrameError> {
        self.frames.push(bytes);
        while let Some(frame) = self.frames.next_frame::<FilmRecord>() {
            let frame = frame?;
            if frame.header.event > self.through {
                return Ok(true);
            }
            if let Some(cut) = frame.header.cut(frame.span.end) {
                self.last = Some(cut);
                if cut.event == self.through {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn last_complete(self) -> Option<FilmCut> {
        self.last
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
            SandboxScreen::of(&execs),
            Some(SandboxScreen {
                path: "/var/fb/Xvfb_screen0".to_owned(),
                thread: 16,
                starts_ns: 20,
            })
        );
        assert_eq!(SandboxScreen::of(&execs[..2]), None);
    }

    fn record(event: u64, recording_ns: u64, more: bool) -> Vec<u8> {
        let header = FilmRecord {
            event,
            recording_ns,
            size: Some(4096),
            reset: event == 3,
            pages: vec![0],
            more,
        };
        crate::encode_frame(&header, &[event as u8; 5])
    }

    fn film(records: &[Vec<u8>]) -> Vec<u8> {
        records.concat()
    }

    fn cut_of(film: &[u8], event: u64, piece: usize) -> Option<FilmCut> {
        let mut scan = FilmCutScan::new(event);
        for bytes in film.chunks(piece) {
            if scan.push(bytes).unwrap() {
                break;
            }
        }
        scan.last_complete()
    }

    #[test]
    fn a_film_is_cut_before_its_first_record_past_the_point_however_its_bytes_come() {
        let records = [
            record(3, 100, false),
            record(9, 200, true),
            record(9, 200, false),
            record(14, 300, false),
        ];
        let film = film(&records);
        let through_9 = (records[0].len() + records[1].len() + records[2].len()) as u64;
        for piece in [1, 7, film.len()] {
            for event in [9, 10, 13] {
                assert_eq!(
                    cut_of(&film, event, piece),
                    Some(FilmCut {
                        event: 9,
                        length: through_9,
                        recording_ns: 200,
                    })
                );
            }
            assert_eq!(
                cut_of(&film, 3, piece),
                Some(FilmCut {
                    event: 3,
                    length: records[0].len() as u64,
                    recording_ns: 100,
                })
            );
            assert_eq!(cut_of(&film, 2, piece), None);
            assert_eq!(cut_of(&film, 14, piece).unwrap().length, film.len() as u64);
        }
    }

    #[test]
    fn a_growing_film_can_only_resume_after_a_complete_frame() {
        let first = record(3, 100, false);
        let film = film(&[first.clone(), record(9, 200, true), record(9, 200, false)]);
        for len in 0..film.len() {
            let expected = (len >= first.len()).then_some(FilmCut {
                event: 3,
                length: first.len() as u64,
                recording_ns: 100,
            });
            assert_eq!(cut_of(&film[..len], 20, 7), expected);
        }
        assert_eq!(
            cut_of(&film, 20, 7),
            Some(FilmCut {
                event: 9,
                length: film.len() as u64,
                recording_ns: 200,
            })
        );
    }

    #[test]
    fn a_film_of_another_shape_has_no_cut() {
        let mut scan = FilmCutScan::new(20);
        assert!(scan.push(b"{\"event\":\"one\"}\n").is_err());
    }
}
