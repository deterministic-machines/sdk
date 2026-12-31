use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::Timestamp;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(transparent)]
pub struct SandboxId(i64);

impl SandboxId {
    pub fn new(id: i64) -> Self {
        Self(id)
    }

    pub fn get(self) -> i64 {
        self.0
    }

    pub fn run(self) -> RunId {
        RunId::new(self.0)
    }
}

impl fmt::Display for SandboxId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(transparent)]
pub struct RunId(i64);

impl RunId {
    pub fn new(id: i64) -> Self {
        Self(id)
    }

    pub fn get(self) -> i64 {
        self.0
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct Run {
    pub id: RunId,
    pub state: RunState,
    /// Whether it's paused until its next command, as none runs.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "typescript", ts(optional, as = "Option<bool>"))]
    pub idle: bool,
    pub runner: Option<String>,
    pub created_at: Timestamp,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    /// What it cost so far, in micro-dollars, by the CPU time and the memory
    /// it used. A replay is free.
    #[serde(default)]
    pub cost: i64,
    pub has_timeline: bool,
    pub inspectable: bool,
    #[serde(default)]
    pub branchable: bool,
    pub outdated: bool,
    pub version: u64,
    /// How often its sandbox's settings changed, 0 if the controller doesn't say.
    #[serde(default)]
    pub spec_version: u64,
    /// Its owner's verdict on its task, if they gave one once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub evaluation: Option<Evaluation>,
}

impl Run {
    pub fn is_active(&self) -> bool {
        self.state.is_active()
    }

    /// The cursor for a long poll, or the final state if there is nothing left to wait for.
    pub fn active_version(self) -> Result<u64, RunState> {
        if self.is_active() {
            Ok(self.version)
        } else {
            Err(self.state)
        }
    }

    pub fn check_inspectable(&self) -> Result<(), String> {
        if self.inspectable {
            return Ok(());
        }
        if self.is_active() {
            return Err(format!("sandbox {} is still running", self.sandbox()));
        }
        if matches!(self.state, RunState::Stopped) {
            return Err(format!(
                "sandbox {} was stopped without a whole recording",
                self.sandbox()
            ));
        }
        if matches!(self.state, RunState::Failed { .. }) {
            return Err(format!("sandbox {} failed before exit", self.sandbox()));
        }
        if self.outdated {
            return Err(format!(
                "sandbox {} ran on an older dvm than its runner's now: run it again",
                self.sandbox()
            ));
        }
        Err(format!(
            "sandbox {} has no inspectable state",
            self.sandbox()
        ))
    }

    pub fn supersedes(&self, shown: &Run) -> bool {
        self.id == shown.id && self.version >= shown.version
    }

    pub fn sandbox(&self) -> SandboxId {
        SandboxId::new(self.id.get())
    }
}

/// `PUT /api/sandboxes/{id}/evaluation`: its owner's verdict on an ended
/// sandbox's task, by `label`, and why, if `detail` says. It's apart from
/// how the sandbox ended: one that exited 1 may pass, one that exited 0
/// may fail, and a stopped one may do either.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct Evaluation {
    pub label: String,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub detail: Option<String>,
}

impl Evaluation {
    pub const MOST_LABEL_CHARS: usize = 64;
    pub const MOST_DETAIL_CHARS: usize = 512;

    /// Its label is one line with something to see, of at most 64
    /// characters, none a control character. Its detail, if any, is at
    /// most 512 characters, whose only control characters are tabs and
    /// line breaks.
    pub fn check(&self) -> Result<(), String> {
        if self.label.trim().is_empty() {
            return Err("the label is blank".to_owned());
        }
        check_text("label", &self.label, Self::MOST_LABEL_CHARS, |c| {
            !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')
        })?;
        match &self.detail {
            Some(detail) => check_text("detail", detail, Self::MOST_DETAIL_CHARS, |c| {
                !c.is_control() || matches!(c, '\t' | '\n' | '\r')
            }),
            None => Ok(()),
        }
    }
}

fn check_text(
    field: &str,
    text: &str,
    most: usize,
    allowed: fn(char) -> bool,
) -> Result<(), String> {
    if text.chars().nth(most).is_some() {
        return Err(format!("the {field} is longer than {most} characters"));
    }
    match text.chars().find(|&c| !allowed(c)) {
        Some(refused) => Err(format!("the {field} can't contain {refused:?}")),
        None => Ok(()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum OutputStream {
    Stdout,
    Stderr,
}

impl OutputStream {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        }
    }
}

/// Raw bytes serialized as base64 in JSON payloads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(
    feature = "typescript",
    ts(export_to = "controller-api.ts", type = "string")
)]
pub struct ByteChunk(Vec<u8>);

impl ByteChunk {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

impl Serialize for ByteChunk {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&BASE64.encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for ByteChunk {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let encoded = String::deserialize(deserializer)?;
        BASE64
            .decode(encoded)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct RunOutput {
    pub stdout: ByteChunk,
    pub stderr: ByteChunk,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RunState {
    Queued,
    Running,
    Paused,
    Exited { code: i32 },
    Stopped,
    Failed { reason: String },
}

impl RunState {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Exited { .. } => "exited",
            Self::Stopped => "stopped",
            Self::Failed { .. } => "failed",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Paused)
    }

    pub fn after(&self, action: RunAction) -> Result<Self, InvalidRunAction> {
        match (self, action) {
            (Self::Running, RunAction::Pause) => Ok(Self::Paused),
            (Self::Paused, RunAction::Resume) => Ok(Self::Running),
            (Self::Queued | Self::Running | Self::Paused, RunAction::Stop) => Ok(Self::Stopped),
            _ => Err(InvalidRunAction {
                action,
                state: self.kind(),
            }),
        }
    }

    pub fn allows(&self, action: RunAction) -> bool {
        self.after(action).is_ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum RunAction {
    Pause,
    Resume,
    Stop,
}

impl fmt::Display for RunAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Stop => "stop",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("can't {action} a run that is {state}")]
pub struct InvalidRunAction {
    action: RunAction,
    state: &'static str,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn labelled(label: &str) -> Evaluation {
        Evaluation {
            label: label.to_owned(),
            passed: true,
            detail: None,
        }
    }

    fn detailed(detail: &str) -> Evaluation {
        Evaluation {
            detail: Some(detail.to_owned()),
            ..labelled("tests")
        }
    }

    #[test]
    fn a_label_is_one_visible_line_of_at_most_64_characters() {
        let longest = "é".repeat(Evaluation::MOST_LABEL_CHARS);
        for good in ["x", " tests passed ", "テスト 🎯", longest.as_str()] {
            assert_eq!(labelled(good).check(), Ok(()), "{good:?}");
        }
        let longer = "é".repeat(Evaluation::MOST_LABEL_CHARS + 1);
        for (bad, why) in [
            ("", "the label is blank"),
            (" \t\u{3000}", "the label is blank"),
            (longer.as_str(), "the label is longer than 64 characters"),
            ("two\nlines", r"the label can't contain '\n'"),
            ("a\ttab", r"the label can't contain '\t'"),
            ("nul\0", r"the label can't contain '\0'"),
            ("\u{1b}[31mred", r"the label can't contain '\u{1b}'"),
            ("del\u{7f}", r"the label can't contain '\u{7f}'"),
            ("next\u{85}line", r"the label can't contain '\u{85}'"),
            (
                "line\u{2028}separated",
                r"the label can't contain '\u{2028}'",
            ),
        ] {
            assert_eq!(labelled(bad).check(), Err(why.to_owned()), "{bad:?}");
        }
    }

    #[test]
    fn a_detail_is_at_most_512_characters_with_tabs_and_line_breaks() {
        let longest = "ß".repeat(Evaluation::MOST_DETAIL_CHARS);
        for good in ["", "1 failed:\r\n\ttest_io\n", "\u{2028}", longest.as_str()] {
            assert_eq!(detailed(good).check(), Ok(()), "{good:?}");
        }
        let longer = "ß".repeat(Evaluation::MOST_DETAIL_CHARS + 1);
        for (bad, why) in [
            (longer.as_str(), "the detail is longer than 512 characters"),
            ("nul\0", r"the detail can't contain '\0'"),
            ("bell\u{7}", r"the detail can't contain '\u{7}'"),
        ] {
            assert_eq!(detailed(bad).check(), Err(why.to_owned()), "{bad:?}");
        }
    }

    #[test]
    fn a_detail_left_out_is_absent_on_the_wire() {
        let plain = labelled("tests");
        assert_eq!(
            serde_json::to_value(&plain).unwrap(),
            json!({"label": "tests", "passed": true})
        );
        for wire in [
            json!({"label": "tests", "passed": true}),
            json!({"label": "tests", "passed": true, "detail": null}),
        ] {
            assert_eq!(serde_json::from_value::<Evaluation>(wire).unwrap(), plain);
        }
        let failed = Evaluation {
            passed: false,
            ..detailed("1 failed")
        };
        let wire = json!({"label": "tests", "passed": false, "detail": "1 failed"});
        assert_eq!(serde_json::to_value(&failed).unwrap(), wire);
        assert_eq!(serde_json::from_value::<Evaluation>(wire).unwrap(), failed);
    }

    #[test]
    fn actions_follow_the_state_machine() {
        use RunAction::*;
        let exited = RunState::Exited { code: 0 };
        let failed = RunState::Failed {
            reason: "unserved syscall".to_owned(),
        };
        let cases = [
            (RunState::Queued, Pause, None),
            (RunState::Queued, Resume, None),
            (RunState::Queued, Stop, Some(RunState::Stopped)),
            (RunState::Running, Pause, Some(RunState::Paused)),
            (RunState::Running, Resume, None),
            (RunState::Running, Stop, Some(RunState::Stopped)),
            (RunState::Paused, Pause, None),
            (RunState::Paused, Resume, Some(RunState::Running)),
            (RunState::Paused, Stop, Some(RunState::Stopped)),
            (exited.clone(), Stop, None),
            (RunState::Stopped, Stop, None),
            (failed.clone(), Resume, None),
        ];
        for (state, action, after) in cases {
            assert_eq!(state.after(action).ok(), after, "{action} from {state:?}");
        }
        assert!(!exited.is_active() && !failed.is_active());
    }

    #[test]
    fn a_refusal_says_why() {
        let error = RunState::Queued.after(RunAction::Pause).unwrap_err();
        assert_eq!(error.to_string(), "can't pause a run that is queued");
    }

    fn ended(state: RunState, evaluation: Option<Evaluation>) -> Run {
        Run {
            id: RunId::new(4),
            state,
            runner: Some("runner".to_owned()),
            created_at: Timestamp::from_unix_millis(1),
            started_at: Some(Timestamp::from_unix_millis(2)),
            ended_at: Some(Timestamp::from_unix_millis(3)),
            has_timeline: true,
            inspectable: true,
            branchable: true,
            idle: false,
            cost: 0,
            outdated: false,
            spec_version: 0,
            version: 5,
            evaluation,
        }
    }

    #[test]
    fn a_run_without_an_evaluation_reads_and_writes_as_before_evaluations() {
        let run = ended(RunState::Exited { code: 0 }, None);
        let before = r#"{"id":4,"state":{"kind":"exited","code":0},"runner":"runner","created_at":1,"started_at":2,"ended_at":3,"cost":0,"has_timeline":true,"inspectable":true,"branchable":true,"outdated":false,"version":5,"spec_version":0}"#;
        assert_eq!(serde_json::to_string(&run).unwrap(), before);
        assert_eq!(serde_json::from_str::<Run>(before).unwrap(), run);
    }

    #[test]
    fn an_evaluation_is_apart_from_how_the_run_ended() {
        let failed = Evaluation {
            passed: false,
            ..detailed("2 failed")
        };
        for run in [
            ended(RunState::Exited { code: 1 }, Some(labelled("tests"))),
            ended(RunState::Exited { code: 0 }, Some(failed)),
            ended(RunState::Stopped, Some(detailed("stopped once green"))),
        ] {
            let written = serde_json::to_value(&run).unwrap();
            assert_eq!(
                written["evaluation"],
                serde_json::to_value(&run.evaluation).unwrap()
            );
            assert_eq!(serde_json::from_value::<Run>(written).unwrap(), run);
            assert_eq!(run.clone().active_version(), Err(run.state.clone()));
        }
    }

    #[test]
    fn serializes_tagged() {
        let json = serde_json::to_string(&RunState::Exited { code: 3 }).unwrap();
        assert_eq!(json, r#"{"kind":"exited","code":3}"#);
        assert_eq!(
            serde_json::to_string(&RunAction::Resume).unwrap(),
            r#""resume""#
        );
    }
}
