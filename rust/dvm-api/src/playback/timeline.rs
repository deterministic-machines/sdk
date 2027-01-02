use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct LogPart {
    pub count: u64,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct LogParts {
    pub framing: u64,
    pub memory_order: LogPart,
    pub thread_order: LogPart,
    pub time_syncs: LogPart,
    pub other_inputs: LogPart,
    pub thread_ends: LogPart,
    pub received: LogPart,
    pub host_answers: LogPart,
    pub file_pages: LogPart,
    pub volumes: LogPart,
    pub progress: LogPart,
    pub events: LogPart,
}

impl LogParts {
    pub fn total_bytes(&self) -> u64 {
        self.framing
            + self.memory_order.bytes
            + self.thread_order.bytes
            + self.time_syncs.bytes
            + self.other_inputs.bytes
            + self.thread_ends.bytes
            + self.received.bytes
            + self.host_answers.bytes
            + self.file_pages.bytes
            + self.volumes.bytes
            + self.progress.bytes
            + self.events.bytes
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxTimeline {
    pub length_us: u64,
    pub bucket_us: u64,
    pub threads: Vec<ThreadLane>,
    #[serde(default)]
    pub left_out: LeftOutThreads,
    pub output: Vec<OutputMark>,
    #[serde(default)]
    pub input: Vec<InputMark>,
    #[serde(default)]
    pub execs: Vec<ExecEvent>,
    /// Of each thread; if they're too many, of those made first. None of a
    /// recording that doesn't tell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<ThreadOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub log_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub log_parts: Option<LogParts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub cores: Option<CoreTimeline>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub desktop_presses: Vec<DesktopPress>,
}

/// The script of a sandbox's desktop, run with stdin: the image's
/// `dvm-desktop` starts it and returns once it can be used, then
/// `desktop-input` takes its pointer and keys, lines on its stdin, for as
/// long as the sandbox goes.
pub const DESKTOP_SCRIPT: &str = "dvm-desktop </dev/null && exec /.dvm/desktop-input";

/// A press of a button of the sandbox's desktop, a `press` line of a
/// [`DESKTOP_SCRIPT`]'s stdin, at the first input mark by which the
/// sandbox was written it; at most one of each button a mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct DesktopPress {
    pub at_us: u64,
    pub button: DesktopButton,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum DesktopButton {
    Left,
    Middle,
    Right,
}

/// What each vCPU ran, from dvm's samples about every millisecond: a
/// recording's own placement, which a replay need not repeat. A core's
/// spans are in time order, an idle stretch a gap between them. Each span
/// starts and ends on a multiple of `step_us`: 1 while the spans are the
/// samples' own, more once a long run made them coarser, each stretch of
/// `step_us` then held by what ran there most, a gap if the core idled
/// most of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CoreTimeline {
    pub step_us: u64,
    pub cores: Vec<Vec<CoreSpan>>,
}

/// A stretch a thread of a process ran on a core: dvm's numbers, those its
/// `exec`s and its lanes carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct CoreSpan {
    pub from_us: u64,
    pub to_us: u64,
    pub thread: u64,
    pub process: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct ExecEvent {
    pub since_start_ns: u64,
    pub thread: u64,
    pub process: u64,
    pub operations: u64,
    pub event: u64,
    pub argv: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

/// Of which process a thread is, and who made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct ThreadOrigin {
    /// When dvm heard of it, which may be a little after it began but never
    /// after its first `execve`.
    pub since_start_ns: u64,
    /// Its number, which a thread made once it ended can have again.
    pub thread: u64,
    /// Its first event, past those of the threads that had its number before.
    /// 0 for the first.
    #[serde(default, skip_serializing_if = "is_first")]
    pub begins: u64,
    /// Names its process, as it does no other of the recording. It stays over
    /// an `execve`.
    pub process: u64,
    /// 0 for the main one of a Compose sandbox, whose others count on in the
    /// order of their names.
    pub service: u32,
    /// Its process's, as the service counts them. The `process` of an
    /// [`ExecEvent`] and of a [`CoreSpan`] is this one too.
    pub pid: u32,
    /// The thread that made it, unless the sandbox started with it: of those
    /// with this number, the last one made before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub maker: Option<u64>,
}

fn is_first(begins: &u64) -> bool {
    *begins == 0
}

impl ThreadOrigin {
    /// Of the thread that has an event, as an [`ExecEvent`] and a screen name
    /// it: of those with its number, the last that began by then.
    pub fn of_event<'a>(
        origins: impl IntoIterator<Item = &'a Self>,
        thread: u64,
        event: u64,
    ) -> Option<&'a Self> {
        origins
            .into_iter()
            .filter(|origin| origin.thread == thread && origin.begins <= event)
            .max_by_key(|origin| origin.begins)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct LeftOutThreads {
    pub threads: u64,
    pub timeouts: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct ThreadLane {
    pub thread: u64,
    /// As its [`ThreadOrigin`] says it.
    #[serde(default, skip_serializing_if = "is_first")]
    pub begins: u64,
    pub first_us: u64,
    pub last_us: u64,
    pub activity: Vec<LaneActivity>,
    pub events: Vec<ThreadEvent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct LaneActivity {
    pub bucket: u64,
    pub operations: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct ThreadEvent {
    pub kind: ThreadEventKind,
    pub operation: u64,
    pub at_us: u64,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum ThreadEventKind {
    Expired,
    Timeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct OutputMark {
    pub at_us: u64,
    pub stdout: u64,
    pub stderr: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct InputMark {
    pub at_us: u64,
    pub stdin: u64,
}

impl SandboxTimeline {
    pub const BUCKETS: u64 = 1_000;
    pub const SHORTEST_BUCKET_US: u64 = 1_000;

    pub fn bucket_length(length_us: u64) -> u64 {
        length_us
            .div_ceil(Self::BUCKETS)
            .max(Self::SHORTEST_BUCKET_US)
    }

    pub fn output_at(&self, at_us: u64) -> OutputMark {
        let written = self.output.partition_point(|mark| mark.at_us <= at_us);
        match written.checked_sub(1) {
            Some(last) => OutputMark {
                at_us,
                ..self.output[last]
            },
            None => OutputMark {
                at_us,
                stdout: 0,
                stderr: 0,
            },
        }
    }

    pub fn input_at(&self, at_us: u64) -> InputMark {
        let written = self.input.partition_point(|mark| mark.at_us <= at_us);
        match written.checked_sub(1) {
            Some(last) => InputMark {
                at_us,
                ..self.input[last]
            },
            None => InputMark { at_us, stdin: 0 },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(at_us: u64, stdout: u64) -> OutputMark {
        OutputMark {
            at_us,
            stdout,
            stderr: 0,
        }
    }

    #[test]
    fn the_output_at_a_moment_is_the_last_marks() {
        let timeline = SandboxTimeline {
            length_us: 3_000,
            bucket_us: SandboxTimeline::bucket_length(3_000),
            threads: Vec::new(),
            left_out: LeftOutThreads::default(),
            output: vec![mark(10, 6), mark(1_000, 13), mark(2_000, 20)],
            input: vec![
                InputMark {
                    at_us: 100,
                    stdin: 32,
                },
                InputMark {
                    at_us: 1_500,
                    stdin: 96,
                },
            ],
            execs: Vec::new(),
            origins: Vec::new(),
            log_bytes: Some(123),
            log_parts: Some(LogParts::default()),
            cores: None,
            desktop_presses: Vec::new(),
        };
        assert_eq!(timeline.bucket_us, 1_000);
        assert_eq!(SandboxTimeline::bucket_length(60_000_000), 60_000);
        assert_eq!(timeline.output_at(5).stdout, 0);
        assert_eq!(timeline.output_at(10).stdout, 6);
        assert_eq!(timeline.output_at(1_999).stdout, 13);
        assert_eq!(timeline.output_at(9_000).stdout, 20);
        assert_eq!(timeline.input_at(50).stdin, 0);
        assert_eq!(timeline.input_at(100).stdin, 32);
        assert_eq!(timeline.input_at(1_499).stdin, 32);
        assert_eq!(timeline.input_at(9_000).stdin, 96);
    }

    #[test]
    fn a_timeline_kept_without_input_or_execs_reads() {
        let kept = r#"{"length_us":5,"bucket_us":1000,"threads":[],"output":[]}"#;
        let timeline: SandboxTimeline = serde_json::from_str(kept).unwrap();
        assert!(timeline.input.is_empty());
        assert!(timeline.execs.is_empty());
        assert!(timeline.origins.is_empty());
        assert_eq!(timeline.log_bytes, None);
        assert_eq!(timeline.log_parts, None);
        assert_eq!(timeline.cores, None);
        assert!(timeline.desktop_presses.is_empty());
    }

    #[test]
    fn desktop_presses_are_on_the_wire_only_when_there_are_some() {
        let kept = r#"{"length_us":5,"bucket_us":1000,"threads":[],"output":[]}"#;
        let mut timeline: SandboxTimeline = serde_json::from_str(kept).unwrap();
        assert!(
            !serde_json::to_string(&timeline)
                .unwrap()
                .contains("desktop_presses")
        );
        timeline.desktop_presses = vec![
            DesktopPress {
                at_us: 3,
                button: DesktopButton::Left,
            },
            DesktopPress {
                at_us: 3,
                button: DesktopButton::Right,
            },
        ];
        let json = serde_json::to_value(&timeline).unwrap();
        assert_eq!(
            json["desktop_presses"],
            serde_json::json!([
                {"at_us": 3, "button": "left"},
                {"at_us": 3, "button": "right"},
            ])
        );
        let read: SandboxTimeline = serde_json::from_value(json).unwrap();
        assert_eq!(read, timeline);
    }

    #[test]
    fn an_old_timeline_with_log_breakdown_reads_without_log_parts() {
        let kept = r#"{
            "length_us": 5,
            "bucket_us": 1000,
            "threads": [],
            "output": [],
            "log_bytes": 4096,
            "log_breakdown": {
                "memory_order": { "count": 10, "bytes": 160 },
                "thread_order": { "count": 2, "bytes": 32 },
                "time_syncs": { "count": 0, "bytes": 0 },
                "other_inputs": { "count": 0, "bytes": 0 },
                "thread_ends": { "count": 1, "bytes": 16 },
                "host_answers": { "count": 3, "bytes": 128 },
                "file_pages": { "count": 0, "bytes": 0 },
                "volumes": { "count": 0, "bytes": 0 },
                "progress": { "count": 4, "bytes": 64 },
                "events": { "count": 1, "bytes": 0 }
            }
        }"#;
        let timeline: SandboxTimeline = serde_json::from_str(kept).unwrap();
        assert_eq!(timeline.log_bytes, Some(4096));
        assert_eq!(timeline.log_parts, None);
    }
}
