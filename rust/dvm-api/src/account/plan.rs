//! The plan an account is on, and what it may do on it.

use serde::{Deserialize, Serialize};

/// An account's plan, as `GET /api/me` says it: its name, and what it
/// allows, each limit absent where the plan has none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct Plan {
    pub name: PlanName,
    /// Sandboxes it may have going (queued, running or paused) at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub active_runs: Option<u32>,
    /// vCPUs a sandbox may have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub cpus: Option<u32>,
    /// Memory a sandbox may have, in MiB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub memory_mib: Option<u32>,
    /// The longest a sandbox goes, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub time_limit: Option<u32>,
}

/// Free, what every account is on; Pro, while a paid invoice of its
/// subscription covers the present; Business, as an operator makes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum PlanName {
    Free,
    Pro,
    Business,
}
