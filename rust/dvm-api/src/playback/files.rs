use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{ByteChunk, FileName, FileType};

pub type FileNumber = u64;

pub const ROOT_FILE: FileNumber = 1;
pub const UNLINKED_FILES: FileNumber = 0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct DirectoryEntry {
    pub name: FileName,
    pub file: FileNumber,
    #[serde(rename = "type")]
    pub kind: FileType,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct DirectoryPage {
    pub entries: Vec<DirectoryEntry>,
    pub next: Option<u64>,
}

impl DirectoryPage {
    /// Bounded so the widest 64-entry page fits within a single frame header.
    pub const MAX_ENTRIES: usize = 64;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct FileBytes {
    pub bytes: ByteChunk,
    pub end: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub enum FileError {
    NoSuchFile,
    NotADirectory,
    NotARegularFile,
    NotServed,
    BadRequest,
    BytesUnavailable,
    IoError,
    OutOfRange,
    /// A file followed by its pages is past the most dvm keeps a copy of.
    TooLarge,
    /// A running recording's VM hasn't started.
    NotStarted,
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoSuchFile => "no file has that number",
            Self::NotADirectory => "the file isn't a directory",
            Self::NotARegularFile => "the file isn't a regular file",
            Self::NotServed => "dvm doesn't serve this mount's files yet",
            Self::BadRequest => "dvm couldn't read the request",
            Self::BytesUnavailable => "the sandbox never read the bytes from there",
            Self::IoError => "dvm couldn't read the file",
            Self::OutOfRange => "the answer would hold a number at or past 2^53",
            Self::TooLarge => "the file is too large to follow",
            Self::NotStarted => "the sandbox hasn't started yet",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct FileRefusal {
    pub message: String,
    pub file_error: FileError,
}

impl From<FileError> for FileRefusal {
    fn from(file_error: FileError) -> Self {
        Self {
            message: file_error.to_string(),
            file_error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_read_as_the_contract_writes_them() {
        let page: DirectoryPage = serde_json::from_str(
            r#"{"entries":[{"name":"62696e","file":2,"type":"directory"}],"next":null}"#,
        )
        .unwrap();
        assert_eq!(
            page.entries,
            [DirectoryEntry {
                name: FileName::from("bin"),
                file: 2,
                kind: FileType::Directory,
            }]
        );
        let bytes: FileBytes = serde_json::from_str(r#"{"bytes":"aGk=","end":true}"#).unwrap();
        assert_eq!(bytes.bytes.bytes(), b"hi");
        assert_eq!(
            serde_json::to_string(&FileRefusal::from(FileError::NotADirectory)).unwrap(),
            r#"{"message":"the file isn't a directory","file_error":"not_a_directory"}"#
        );
    }
}
