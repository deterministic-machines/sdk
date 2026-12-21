//! Decode live updates, held screens and recorded films into RGBA pixels.
mod film;
mod xwd;

use crate::api::{FilePages, FrameDecoder, FrameError};
pub use film::{FILM_FORMAT, Film, FilmFrame, FilmHistory};
use ruzstd::decoding::StreamingDecoder;
use std::{io::Read, ops::Range};

const PAGE: usize = 4096;
// Matches the VMM limit on a followed file.
const LIMIT: usize = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ScreenError {
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error("invalid screen record: {0}")]
    Record(&'static str),
    #[error("invalid compressed screen data: {0}")]
    Compression(String),
    #[error("{0}")]
    Image(String),
}

type Result<T> = std::result::Result<T, ScreenError>;
use ScreenError::Record;

fn decompress(compressed: &[u8], expected: usize) -> Result<Vec<u8>> {
    if expected > LIMIT {
        return Err(Record("screen exceeds 256 MiB"));
    }
    if expected == 0 && compressed.is_empty() {
        return Ok(Vec::new());
    }
    let mut decoder = StreamingDecoder::new_with_max_window_size(compressed, LIMIT as u64)
        .map_err(|e| ScreenError::Compression(e.to_string()))?;
    let mut bytes = Vec::with_capacity(expected);
    decoder
        .by_ref()
        .take(expected as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ScreenError::Compression(e.to_string()))?;
    if bytes.len() != expected || !decoder.into_inner().is_empty() {
        return Err(Record("compressed bytes do not match the declared size"));
    }
    Ok(bytes)
}

/// RGBA8 pixels in row order. Only the indicated rows are included.
#[derive(Debug)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rows: Range<usize>,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
struct Update {
    size: Option<usize>,
    reset: bool,
    parts: Vec<Part>,
}

struct Part {
    ranges: Vec<Range<usize>>,
    compressed: Vec<u8>,
}

impl Update {
    fn add(&mut self, line: FilePages, compressed: Vec<u8>) -> Result<()> {
        if line.size.is_some_and(|n| n > LIMIT as u64) {
            return Err(Record("screen exceeds 256 MiB"));
        }
        let size = line.size.map(|n| n as usize);
        if self.parts.is_empty() {
            self.size = size;
            self.reset = line.reset;
        } else if self.size != size {
            return Err(Record("size changed within an update"));
        }
        let mut ranges = Vec::with_capacity(line.pages.len());
        for page in line.pages {
            let size = size.unwrap_or_default();
            if page >= size.div_ceil(PAGE) as u64 {
                return Err(Record("page outside the screen"));
            }
            let start = page as usize * PAGE;
            ranges.push(start..size.min(start + PAGE));
        }
        self.parts.push(Part { ranges, compressed });
        Ok(())
    }

    fn apply(&self, screen: &mut Screen) -> Result<()> {
        if self.reset || self.size.is_none() {
            screen.file = None;
            screen.changed = None;
        }
        let Some(size) = self.size else { return Ok(()) };
        if screen.file.as_ref().map(Vec::len) != Some(size) {
            screen.changed = None;
        }
        let file = screen.file.get_or_insert_default();
        file.resize(size, 0);
        for part in &self.parts {
            let length = part.ranges.iter().map(Range::len).sum();
            let bytes = decompress(&part.compressed, length)?;
            let mut remaining = &bytes[..];
            for range in &part.ranges {
                let (page, rest) = remaining.split_at(range.len());
                remaining = rest;
                file[range.clone()].copy_from_slice(page);
                if let Some(dirty) = &mut screen.changed {
                    dirty.start = dirty.start.min(range.start);
                    dirty.end = dirty.end.max(range.end);
                }
            }
        }
        Ok(())
    }
}

/// One viewer's framebuffer. Keep it across calls to the live screen route.
#[derive(Default)]
pub struct Screen {
    file: Option<Vec<u8>>,
    changed: Option<Range<usize>>,
}

impl Screen {
    /// Decode the compressed payload and uncompressed size from a held stop.
    pub fn from_stop(compressed: &[u8], size: u32) -> Result<Self> {
        Ok(Self::from_file(decompress(compressed, size as usize)?))
    }

    pub fn from_file(bytes: Vec<u8>) -> Self {
        Self {
            file: Some(bytes),
            changed: None,
        }
    }

    pub fn file(&self) -> Option<&[u8]> {
        self.file.as_deref()
    }

    /// Apply one complete live response. On error request the next full screen
    /// without an 'after' cursor.
    pub fn apply_live(&mut self, records: &[u8]) -> Result<()> {
        self.begin();
        if let Err(e) = self.apply_records(records) {
            *self = Self::default();
            return Err(e);
        }
        Ok(())
    }

    fn apply_records(&mut self, records: &[u8]) -> Result<()> {
        let mut reader = FrameDecoder::default();
        reader.push(records);
        let mut group = Update::default();
        while let Some(frame) = reader.next_frame::<FilePages>() {
            let frame = frame?;
            let more = frame.header.more;
            group.add(frame.header, frame.payload)?;
            if !more {
                group.apply(self)?;
                group = Update::default();
            }
        }
        if !group.parts.is_empty() || reader.buffered() != 0 {
            return Err(FrameError::Cut.into());
        }
        Ok(())
    }

    fn begin(&mut self) {
        self.changed = Some(self.file.as_ref().map_or(0, Vec::len)..0);
    }

    /// The file range touched since the preceding update, or None for a reset.
    pub fn changed(&self) -> Option<Range<usize>> {
        self.changed
            .as_ref()
            .map(|r| if r.is_empty() { 0..0 } else { r.clone() })
    }

    /// The complete picture, or None while the desktop has no framebuffer.
    pub fn picture(&self) -> Result<Option<Picture>> {
        self.draw(None)
    }

    /// Only the rows needed to bring the previous picture up to date.
    pub fn changed_rows(&self) -> Result<Option<Picture>> {
        self.draw(self.changed())
    }

    fn draw(&self, changed: Option<Range<usize>>) -> Result<Option<Picture>> {
        self.file()
            .map(|bytes| xwd::draw(bytes, changed).map_err(ScreenError::Image))
            .transpose()
    }
}
