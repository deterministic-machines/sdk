use super::{Record, Result, Screen, Update};
use crate::api::{FilePages, FilmCut, FilmRecord, FrameDecoder};
use std::sync::{Arc, RwLock};

pub const FILM_FORMAT: u32 = 1;

struct Point {
    cut: FilmCut,
    update: Update,
}

/// A snapshot of the complete points so far. Readers share compressed records
/// but never a mutable framebuffer.
#[derive(Default, Clone)]
pub struct FilmHistory {
    points: Arc<RwLock<Vec<Arc<Point>>>>,
    len: usize,
}

impl FilmHistory {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn bytes(&self) -> u64 {
        self.last().map_or(0, |cut| cut.length)
    }

    pub fn last(&self) -> Option<FilmCut> {
        self.points.read().unwrap()[..self.len]
            .last()
            .map(|p| p.cut)
    }

    /// The shared prefix of a branch, only at an exact point boundary.
    pub fn through(&self, bytes: u64) -> Option<Self> {
        let points = self.points.read().unwrap();
        let last = points[..self.len]
            .binary_search_by_key(&bytes, |p| p.cut.length)
            .ok()?;
        Some(Self::from_prefix(&points[..=last]))
    }

    fn from_prefix(points: &[Arc<Point>]) -> Self {
        Self {
            points: Arc::new(RwLock::new(points.to_vec())),
            len: points.len(),
        }
    }

    fn append(&mut self, point: Point) {
        let mut points = self.points.write().unwrap();
        if self.len < points.len() {
            let branch = Self::from_prefix(&points[..self.len]);
            drop(points);
            *self = branch;
            points = self.points.write().unwrap();
        }
        points.push(Arc::new(point));
        self.len += 1;
    }
}

pub struct FilmFrame<'a> {
    pub index: usize,
    pub point: FilmCut,
    pub screen: &'a Screen,
}

/// A streaming reader for one film. Seek in recording nanoseconds, including
/// while a film is still growing.
pub struct Film {
    history: FilmHistory,
    reader: FrameDecoder,
    read: u64,
    partial: Update,
    screen: Screen,
    shown: Option<usize>,
    kept: Vec<(usize, Option<Vec<u8>>)>,
    stride: usize,
    keep: usize,
}

impl Default for Film {
    fn default() -> Self {
        Self::new(FilmHistory::default(), 12)
    }
}

impl Film {
    pub fn new(history: FilmHistory, keep: usize) -> Self {
        Self {
            read: history.bytes(),
            history,
            reader: FrameDecoder::default(),
            partial: Update::default(),
            screen: Screen::default(),
            shown: None,
            kept: Vec::new(),
            stride: 1,
            keep,
        }
    }

    /// The next byte offset to request, including any unfinished point.
    pub fn read(&self) -> u64 {
        self.read
    }
    pub fn history(&self) -> FilmHistory {
        self.history.clone()
    }
    pub fn screen(&self) -> &Screen {
        &self.screen
    }
    pub fn kept_files(&self) -> usize {
        self.kept.len()
    }

    /// Feed a chunk at its byte offset. Repeated prefixes are skipped.
    pub fn push(&mut self, offset: u64, bytes: &[u8]) -> Result<()> {
        let skip = self
            .read
            .checked_sub(offset)
            .ok_or(Record("gap in the film"))?;
        if skip >= bytes.len() as u64 {
            return Ok(());
        }
        self.reader.push(&bytes[skip as usize..]);
        self.read += bytes.len() as u64 - skip;
        while let Some(frame) = self.reader.next_frame::<FilmRecord>() {
            let frame = frame?;
            let h = frame.header;
            let cut = h.cut(self.read - self.reader.buffered() as u64);
            self.partial.add(
                FilePages {
                    size: h.size,
                    reset: h.reset,
                    pages: h.pages,
                    more: h.more,
                },
                frame.payload,
            )?;
            if let Some(cut) = cut {
                if self
                    .history
                    .last()
                    .is_some_and(|last| cut.recording_ns < last.recording_ns)
                {
                    return Err(Record("out-of-order film point"));
                }
                self.history.append(Point {
                    cut,
                    update: std::mem::take(&mut self.partial),
                });
            }
        }
        Ok(())
    }

    /// The last point at or before the given time, if it had a nonempty screen.
    pub fn point_at(&self, ns: u64) -> Option<FilmCut> {
        let points = self.history.points.read().unwrap();
        let index = points[..self.history.len]
            .partition_point(|p| p.cut.recording_ns <= ns)
            .checked_sub(1)?;
        let point = &points[index];
        (point.update.size.unwrap_or_default() > 0).then_some(point.cut)
    }

    pub fn frame_at(&mut self, ns: u64) -> Result<Option<FilmFrame<'_>>> {
        let history = self.history.clone();
        let points = history.points.read().unwrap();
        let points = &points[..history.len];
        let Some(index) = points
            .partition_point(|p| p.cut.recording_ns <= ns)
            .checked_sub(1)
        else {
            return Ok(None);
        };
        self.screen.begin();
        if self.shown != Some(index) {
            let start = self.start(points, index);
            self.shown = None;
            for (i, point) in points.iter().enumerate().take(index + 1).skip(start) {
                point.update.apply(&mut self.screen)?;
                self.keep_at(i);
            }
            self.shown = Some(index);
        }
        Ok(Some(FilmFrame {
            index,
            point: points[index].cut,
            screen: &self.screen,
        }))
    }

    fn start(&mut self, points: &[Arc<Point>], index: usize) -> usize {
        let shown = self.shown.filter(|&i| i <= index);
        let kept = self
            .kept
            .iter()
            .filter(|(i, _)| *i <= index && Some(*i) > shown)
            .max_by_key(|(i, _)| *i);
        let first = kept.map(|(i, _)| *i).or(shown).map_or(0, |i| i + 1);
        if let Some(reset) = (first..=index).rev().find(|&i| points[i].update.reset) {
            self.screen = Screen::default();
            return reset;
        }
        if let Some((_, file)) = kept {
            self.screen = Screen {
                file: file.clone(),
                changed: None,
            };
        } else if shown.is_none() {
            self.screen = Screen::default();
        }
        first
    }

    fn keep_at(&mut self, index: usize) {
        // A large framebuffer must not multiply into gigabytes of seek checkpoints.
        const BUDGET: usize = 64 * 1024 * 1024;
        if let Some(file) = self.screen.file().filter(|f| !f.is_empty()) {
            self.keep = self.keep.min(BUDGET / file.len());
            if self.keep == 0 {
                self.kept.clear();
            }
        }
        if self.keep == 0
            || !index.is_multiple_of(self.stride)
            || self.kept.iter().any(|(i, _)| *i == index)
        {
            return;
        }
        self.kept.push((index, self.screen.file.clone()));
        while self.kept.len() > self.keep {
            self.stride *= 2;
            self.kept.retain(|(i, _)| i.is_multiple_of(self.stride));
        }
    }
}
