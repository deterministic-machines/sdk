use serde::{Deserialize, Serialize};

use crate::{DvmStop, InspectionWatches, RunState, SandboxId, SeekTarget, StopEvent, WatchPoint};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct StepSandbox {
    pub stop_number: u64,
    #[serde(flatten)]
    pub watches: InspectionWatches,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct ContinueSandbox {
    pub stop_number: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub collect_events: bool,
    #[serde(flatten)]
    pub watches: InspectionWatches,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct SandboxInspection {
    pub sandbox: SandboxId,
    pub state: RunState,
    pub version: u64,
    pub stop_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub latest_stop: Option<InspectionStop>,
    pub watch_points: Vec<WatchPoint>,
    #[serde(default)]
    pub collecting_events: bool,
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub returns: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub seeking_to: Option<SeekTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub snapshots: Option<Box<InspectionSnapshots>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct InspectionStop {
    pub number: u64,
    /// The inspection version returned when the seek that landed this stop
    /// was accepted. Stops reached by a step or watch, and responses from an
    /// older controller, omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub seek_id: Option<u64>,
    #[serde(flatten)]
    pub stop: DvmStop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct WatchedEvent {
    pub sequence: u64,
    pub thread: u64,
    pub process: u64,
    pub operations: u64,
    pub event: u64,
    pub recording_ns: Option<u64>,
    pub at: StopEvent,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct WatchedEvents {
    pub events: Vec<WatchedEvent>,
    pub truncated: bool,
    pub total: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct InspectionSnapshot {
    pub thread: u64,
    pub event: u64,
    pub operations: u64,
    pub recording_ns: Option<u64>,
    /// What the snapshot alone holds, so what dropping it frees.
    #[serde(alias = "private_bytes", alias = "pss_bytes")]
    pub memory_bytes: u64,
    /// Absent from a dvm older than the runner.
    #[serde(default)]
    pub disk_bytes: u64,
    #[serde(default)]
    pub took_ns: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct InspectionSnapshots {
    pub memory_bytes: u64,
    pub memory_limit_bytes: u64,
    #[serde(default)]
    pub extra_memory_bytes: Option<u64>,
    /// Absent from a runner older than the controller.
    #[serde(default)]
    pub disk_bytes: u64,
    #[serde(default)]
    pub disk_limit_bytes: u64,
    #[serde(default)]
    pub extra_disk_bytes: Option<u64>,
    #[serde(default)]
    pub scout_ended: Option<bool>,
    pub entries: Vec<InspectionSnapshot>,
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use super::*;

    fn round_trip<T: DeserializeOwned + Serialize>(wire: &Value) -> T {
        let decoded: T = serde_json::from_slice(&serde_json::to_vec(wire).unwrap()).unwrap();
        assert_eq!(&serde_json::to_value(&decoded).unwrap(), wire);
        decoded
    }

    #[test]
    fn a_seek_id_sits_beside_the_flattened_stop_only_when_a_seek_landed_it() {
        let stepped = json!({
            "number": 1, "thread": 1, "process": 1, "operations": 40, "event": 5,
            "recording_ns": null, "at": {"arrival": {"rip": "0x401000"}}, "stats": {},
        });
        let mut sought = stepped.clone();
        sought["seek_id"] = json!(7);
        for (stop, seek_id) in [(stepped, None), (sought, Some(7))] {
            let inspection = json!({
                "sandbox": 4, "state": {"kind": "paused"}, "version": 9, "stop_count": 1,
                "latest_stop": stop, "watch_points": [], "collecting_events": false,
                "stop_reason": null, "returns": 0,
            });
            let latest = round_trip::<SandboxInspection>(&inspection)
                .latest_stop
                .unwrap();
            assert_eq!((latest.seek_id, latest.stop.event), (seek_id, 5));
            round_trip::<Vec<InspectionStop>>(&json!([stop]));
        }
    }
}
