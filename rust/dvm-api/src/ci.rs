use serde::{Deserialize, Serialize};

use crate::Sandbox;

/// `GET /api/ci/jobs/{sandbox}`: the GitHub Actions job that a sandbox ran, or
/// for a branch, the sandbox it comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CiJob {
    /// `owner/name`.
    pub repository: String,
    pub name: String,
    /// Its page on GitHub.
    pub url: String,
    /// How it ended, in GitHub's words, such as `failure`, once it has.
    pub conclusion: Option<String>,
    /// Where on the sandbox's recording its first step failed or was cut
    /// off, once the recording is whole. Only for the sandbox that ran it, and
    /// not in a list.
    pub failed_at_us: Option<u64>,
}

/// One of `GET /api/ci/machines`, newest first: the sandboxes made for GitHub
/// Actions jobs that are kept, and their branches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CiMachine {
    pub sandbox: Sandbox,
    /// None until GitHub says which job it took.
    pub job: Option<CiJob>,
}
