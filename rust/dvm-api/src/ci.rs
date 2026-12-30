use serde::{Deserialize, Serialize};

use crate::{SandboxId, Timestamp};

/// A page of `GET /api/ci/runs`: the runs of the user's GitHub Actions
/// workflows that had a job in a sandbox, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CiRunsPage {
    pub runs: Vec<CiRun>,
    pub more: bool,
}

/// A run of a GitHub Actions workflow. Each time it is run again, all of it or
/// what failed, is another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CiRun {
    /// dvm.run's own, greater for a later run.
    pub id: u64,
    /// `owner/name`.
    pub repository: String,
    pub workflow: String,
    /// Its page on GitHub.
    pub url: String,
    /// 1 for the first time it ran.
    pub attempt: u32,
    pub commit: String,
    pub branch: Option<String>,
    /// Its pull request's title, or else its commit's. None until GitHub told.
    pub title: Option<String>,
    /// The login of who started it. None until GitHub told.
    pub started_by: Option<String>,
    /// Those that asked for a sandbox, in the order GitHub told of them.
    pub jobs: Vec<CiJob>,
}

/// A job of a [`CiRun`], as GitHub tells of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CiJob {
    /// GitHub's.
    pub id: u64,
    pub name: String,
    /// Its page on GitHub.
    pub url: String,
    /// How many it asked for.
    pub cpus: u32,
    pub queued_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    /// How it ended, in GitHub's words, such as `failure`, once it has.
    pub conclusion: Option<String>,
    /// Empty until it ended.
    pub steps: Vec<CiStep>,
    /// The one that ran it, while its recording is kept.
    pub sandbox: Option<SandboxId>,
}

/// A step of a [`CiJob`], timed by GitHub to the second.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CiStep {
    pub number: u32,
    pub name: String,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    pub conclusion: Option<String>,
}

/// `GET /api/ci/jobs/{sandbox}`: the job that a sandbox ran, or for a branch,
/// the sandbox it comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CiJobRun {
    /// The [`CiJob::id`] of one of the run's.
    pub job: u64,
    pub run: CiRun,
}
