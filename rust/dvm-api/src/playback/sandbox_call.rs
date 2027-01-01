use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::{ByteChunk, SandboxId, SandboxProgram, Timestamp};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxCall {
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional = nullable))]
    pub service: Option<String>,
    pub request: CallRequest,
    pub input_offset: u64,
    pub requested_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    pub outcome: Option<CallOutcome>,
    pub sent_bytes: u64,
    pub stdout_bytes: u64,
    pub stderr_bytes: u64,
    pub answers: Option<OutputSpan>,
    /// Frame boundary within `answers` from which a terminal can resume
    /// without fetching the entire command. Absent on older recordings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub recent_from: Option<u64>,
    /// Grows as the call changes. No call of its sandbox that changed before has
    /// a higher one.
    pub revision: u64,
}

/// Asks for the calls of `sandbox` that changed since the one of revision
/// `after`: 0 for all.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CallsSeen {
    pub sandbox: SandboxId,
    pub after: u64,
}

/// The calls of `sandbox` that changed, as they are now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct ChangedCalls {
    pub sandbox: SandboxId,
    pub calls: Vec<SandboxCall>,
}

impl CallsSeen {
    /// The most sandboxes one request may ask of.
    pub const MOST: usize = 256;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CallRequest {
    Run {
        program: SandboxProgram,
        cwd: Option<String>,
        user: Option<String>,
        env: Vec<String>,
        stdin: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "typescript", ts(optional = nullable))]
        cpus: Option<NonZeroU32>,
    },
    Write {
        path: String,
        mode: Option<u32>,
    },
    Read {
        path: String,
    },
    StopService,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CallOutcome {
    Exited { code: i32 },
    Written,
    Read,
    Stopped,
    Failed { message: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct OutputSpan {
    pub from: u64,
    pub to: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CallOutput {
    pub stdout: ByteChunk,
    pub stderr: ByteChunk,
    pub truncated: bool,
}

impl CallOutput {
    pub const MAX_BYTES: usize = 1024 * 1024;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_round_trips_tagged() {
        let call = SandboxCall {
            id: 3,
            service: None,
            request: CallRequest::Run {
                program: SandboxProgram::Script("ls -l".into()),
                cwd: Some("/app".into()),
                user: None,
                env: vec!["PATH".into()],
                stdin: false,
                cpus: None,
            },
            input_offset: 120,
            requested_at: Timestamp::from_unix_millis(1_000),
            started_at: Some(Timestamp::from_unix_millis(1_002)),
            ended_at: Some(Timestamp::from_unix_millis(1_040)),
            outcome: Some(CallOutcome::Exited { code: 2 }),
            sent_bytes: 0,
            stdout_bytes: 17,
            stderr_bytes: 4,
            answers: Some(OutputSpan { from: 10, to: 300 }),
            recent_from: Some(250),
            revision: 4,
        };
        let encoded = serde_json::to_string(&call).unwrap();
        assert!(encoded.contains(r#""request":{"kind":"run","program":{"script":"ls -l"}"#));
        assert!(encoded.contains(r#""outcome":{"kind":"exited","code":2}"#));
        assert_eq!(serde_json::from_str::<SandboxCall>(&encoded).unwrap(), call);
        let mut older = serde_json::to_value(call).unwrap();
        older.as_object_mut().unwrap().remove("recent_from");
        let decoded: SandboxCall = serde_json::from_value(older.clone()).unwrap();
        assert_eq!(decoded.recent_from, None);
        assert_eq!(serde_json::to_value(decoded).unwrap(), older);
    }
}
