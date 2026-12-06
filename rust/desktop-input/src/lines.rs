//! Stdin's bytes, given as they come and cut anywhere, split into lines.

const LONGEST: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum BadLine {
    TooLong,
    NotText,
}

impl std::fmt::Display for BadLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::TooLong => "a line longer than 1024 bytes",
            Self::NotText => "a line that is not UTF-8",
        })
    }
}

#[derive(Default)]
pub struct Lines {
    pending: Vec<u8>,
    too_long: bool,
}

impl Lines {
    /// Gives `each` every line `bytes` ends, till `each` fails; the rest
    /// waits for more.
    pub fn push<E>(
        &mut self,
        mut bytes: &[u8],
        mut each: impl FnMut(Result<&str, BadLine>) -> Result<(), E>,
    ) -> Result<(), E> {
        while let Some(end) = bytes.iter().position(|&byte| byte == b'\n') {
            self.take(&bytes[..end]);
            self.give(&mut each)?;
            bytes = &bytes[end + 1..];
        }
        self.take(bytes);
        Ok(())
    }

    /// Gives `each` the last line, if the bytes ended without its newline.
    pub fn finish<E>(
        &mut self,
        mut each: impl FnMut(Result<&str, BadLine>) -> Result<(), E>,
    ) -> Result<(), E> {
        match !self.pending.is_empty() || self.too_long {
            true => self.give(&mut each),
            false => Ok(()),
        }
    }

    fn take(&mut self, bytes: &[u8]) {
        if self.too_long || self.pending.len() + bytes.len() > LONGEST {
            self.pending.clear();
            self.too_long = true;
        } else {
            self.pending.extend_from_slice(bytes);
        }
    }

    fn give<E>(
        &mut self,
        each: &mut impl FnMut(Result<&str, BadLine>) -> Result<(), E>,
    ) -> Result<(), E> {
        let given = each(match self.too_long {
            true => Err(BadLine::TooLong),
            false => std::str::from_utf8(&self.pending).map_err(|_| BadLine::NotText),
        });
        self.pending.clear();
        self.too_long = false;
        given
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(pieces: &[&[u8]]) -> Vec<Result<String, BadLine>> {
        let mut lines = Lines::default();
        let mut given = Vec::new();
        let mut each = |line: Result<&str, BadLine>| {
            given.push(line.map(str::to_owned));
            Ok::<_, ()>(())
        };
        for piece in pieces {
            lines.push(piece, &mut each).unwrap();
        }
        lines.finish(&mut each).unwrap();
        given
    }

    #[test]
    fn lines_cut_anywhere_come_out_whole_and_in_order() {
        assert_eq!(
            split(&[b"move 1", b" 2\npress 1\nrel", b"ease 1\n", b"\n"]),
            [
                Ok("move 1 2".to_owned()),
                Ok("press 1".to_owned()),
                Ok("release 1".to_owned()),
                Ok(String::new()),
            ]
        );
    }

    #[test]
    fn the_last_line_counts_without_its_newline() {
        assert_eq!(split(&[b"press 1\nrelease 1"]).len(), 2);
        assert_eq!(split(&[b"press 1\n"]).len(), 1);
    }

    #[test]
    fn a_line_too_long_or_not_text_is_one_bad_line_and_the_next_reads() {
        let long = vec![b'x'; LONGEST + 1];
        assert_eq!(
            split(&[&long[..10], &long[10..], b"\n\xff\npress 1\n"]),
            [
                Err(BadLine::TooLong),
                Err(BadLine::NotText),
                Ok("press 1".to_owned()),
            ]
        );
    }
}
