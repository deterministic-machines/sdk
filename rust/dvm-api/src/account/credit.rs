//! A user's credit, and what each sandbox costs.
//! Money is micro-dollars, whole.

use serde::{Deserialize, Serialize};

use crate::{Me, Plan, Waitlisted};

/// `GET /api/me`: who is signed in, their plan, and their credit. `limits`,
/// of [`Me`], is the plan's, and `null` where it has none; its `admin` is
/// `false`, as no one is, for the readers that still look for it.
/// `waitlist` is there only while the account waits to be let in, and every
/// other route refuses it until then; a reader of the shape before it sees
/// a waiting account as one with no credit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct Account {
    #[serde(flatten)]
    pub me: Me,
    pub plan: Plan,
    pub credit: UserCredit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub waitlist: Option<Waitlisted>,
}

/// A user's credit, and what a sandbox costs of it, billed from its start to
/// its end; a branch from its switch to live (`branched_from.recording_ns`
/// set), its replay to there free.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct UserCredit {
    /// What they were given or bought, less what their ended sandboxes cost.
    pub balance: i64,
    /// What their sandboxes still going hold of the balance: each its whole
    /// time limit.
    pub reserved: i64,
    /// How many of their sandboxes are still going, which their plan may limit.
    #[serde(default)]
    pub active_runs: u32,
    /// What a vCPU costs an hour.
    pub vcpu_hour: i64,
    /// What a GiB of memory costs an hour.
    pub gib_hour: i64,
}
