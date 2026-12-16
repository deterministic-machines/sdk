use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// The machine's counters, sampled `ns` into the run: a recording's guest
/// clock, or a replay's time running.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct StatsSample {
    pub ns: u64,
    pub stats: HashMap<String, u64>,
}
