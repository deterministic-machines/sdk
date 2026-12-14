use serde::{Deserialize, Serialize};

use crate::RunId;

/// What asking for a file's changes by its number takes: the file, as
/// `fs/list` and `file-stat` number it, and the path to name it by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct FileChangesRequest {
    pub file: u64,
    pub path: String,
}

/// Every change to one file of an ended sandbox's recording, exported by a
/// replay of its own (`id`) as a Parquet file, a row a change: `length`
/// bytes of it so far. A recording has one export of each file: asked for
/// again, it's the same one, unless it failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct FileChangesExport {
    pub id: RunId,
    pub file: u64,
    pub path: String,
    pub state: FileChangesState,
    pub length: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub enum FileChangesState {
    /// None of it made yet: it waits for a runner with room.
    Waiting,
    Making,
    /// Whole: it can be downloaded.
    Complete,
    Failed {
        reason: String,
    },
}

impl FileChangesState {
    pub fn grows(&self) -> bool {
        matches!(self, Self::Waiting | Self::Making)
    }
}
