use serde::{Deserialize, Serialize};

use crate::{
    BuildId, ByteChunk, CiRun, ExecEvent, OutputStream, Run, RunId, SandboxCall, SandboxId,
    SandboxInspection, StatsSample, ThreadOrigin,
};

/// Why a queued run without a runner is waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(rename_all = "snake_case")]
pub enum QueueReason {
    NoRunners,
    Busy,
    TooBig,
    Refused,
}

/// Where a run is before or as it runs, streamed on `GET /api/events?output=<run>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum RunStage {
    Queued {
        ahead: u32,
        reason: QueueReason,
    },
    Starting {
        runner: String,
    },
    WaitingForImageLock,
    PullingImage {
        layers_done: u32,
        layers_total: u32,
        bytes_done: u64,
        bytes_total: u64,
    },
    UnpackingImage {
        layers_done: u32,
        layers_total: u32,
        bytes_done: u64,
        bytes_total: u64,
    },
    IndexingImage,
    StartingVm,
    /// A branch replays its parent, `ns` into the parent's recording, on
    /// its way to `to_ns`, where it switches to live.
    Replaying {
        ns: u64,
        to_ns: u64,
    },
    Running,
}

/// What the controller's event stream, `GET /api/events`, sends: one
/// Server-Sent Event per change, its data this, as JSON. A page fetches
/// what it shows once the stream says [`ControllerEvent::Ready`], then
/// follows the changes, and fetches nothing more while it does. Its query is a
/// [`Following`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ControllerEvent {
    /// From here on, every change reaches this stream; what was fetched
    /// before may be stale, so fetch it again. First on each connection,
    /// and again whenever the stream fell behind and missed changes.
    Ready,
    /// A run the user may see, as it is now: queued, sent to a runner,
    /// started, paused or resumed, ended.
    Run { run: Run },
    /// A sandbox of the user's, and its recording, were deleted.
    Deleted { sandbox: SandboxId },
    /// A build of the user's was deleted. Its sandboxes are told of by
    /// themselves, before.
    BuildDeleted { build: BuildId },
    /// A run of a workflow as it is now: made, given its title, or one of its
    /// jobs waits, started or ended. Only told if [`Following::ci`].
    CiRun { run: CiRun },
    /// Point-in-time inspection state of a sandbox.
    Inspection { inspection: SandboxInspection },
    /// Where the followed active run is in its queue, preparation, or execution.
    Stage { run: RunId, stage: RunStage },
    /// What the followed run's program wrote, at `offset` in its stream.
    /// Chunks may overlap what came before; none leaves a gap.
    Output {
        run: RunId,
        stream: OutputStream,
        offset: u64,
        chunk: ByteChunk,
    },
    /// A call of the followed run's sandbox, as it is now: each one so far
    /// once the stream starts, then each as it changes. A call may come
    /// again unchanged, or older than one before: its revision says.
    Call { run: RunId, call: SandboxCall },
    /// An `execve` observed live during the followed recording.
    Exec { run: RunId, exec: ExecEvent },
    /// A thread that started a process during the followed recording; and
    /// another before the process that it makes, or its own `execve`.
    Thread { run: RunId, origin: ThreadOrigin },
    /// The machine's counters in the followed run: all there are so far once the
    /// stream starts, which takes the place of any told of before; then, as
    /// more are sampled, what changed of them. Only told if
    /// [`Following::stats`].
    Stats {
        run: RunId,
        /// Whether `samples` are all there are.
        whole: bool,
        /// When the samples were taken that were told of before and are no
        /// longer kept: of a long run, only some are.
        gone: Vec<u64>,
        /// Each takes the place of the one before of the same time, if any.
        samples: Vec<StatsSample>,
    },
    /// A runner connected or went, or took or gave back room for a run.
    Runners,
    /// A kind added since this was built.
    #[cfg_attr(feature = "typescript", ts(skip))]
    #[serde(other, skip_serializing)]
    Unknown,
}

/// What a stream of events tells of besides the changes of the user's runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
#[serde(default)]
pub struct Following {
    /// A run's output: all of it so far, then each chunk as its runner sends
    /// it; and, for a sandbox that takes commands, its calls likewise.
    #[cfg_attr(feature = "typescript", ts(optional))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<RunId>,
    /// The runs of the user's GitHub Actions workflows.
    #[cfg_attr(feature = "typescript", ts(as = "Option<bool>", optional))]
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ci: bool,
    /// The machine's counters in the run that `output` names.
    #[cfg_attr(feature = "typescript", ts(as = "Option<bool>", optional))]
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stats: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_tagged_with_output_in_base64() {
        let ready = serde_json::to_string(&ControllerEvent::Ready).unwrap();
        assert_eq!(ready, r#"{"kind":"ready"}"#);
        let output = ControllerEvent::Output {
            run: RunId::new(7),
            stream: OutputStream::Stdout,
            offset: 3,
            chunk: ByteChunk::new(vec![b'h', b'i', 0xff]),
        };
        let encoded = serde_json::to_string(&output).unwrap();
        assert_eq!(
            encoded,
            r#"{"kind":"output","run":7,"stream":"stdout","offset":3,"chunk":"aGn/"}"#
        );
        assert_eq!(
            serde_json::from_str::<ControllerEvent>(&encoded).unwrap(),
            output
        );
        let stage = ControllerEvent::Stage {
            run: RunId::new(7),
            stage: RunStage::PullingImage {
                layers_done: 1,
                layers_total: 4,
                bytes_done: 1024,
                bytes_total: 4096,
            },
        };
        let encoded = serde_json::to_string(&stage).unwrap();
        assert_eq!(
            serde_json::from_str::<ControllerEvent>(&encoded).unwrap(),
            stage
        );
    }
}
