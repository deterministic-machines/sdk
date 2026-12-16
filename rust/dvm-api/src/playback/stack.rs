use std::fmt;

use serde::{Deserialize, Serialize};

use crate::FileNumber;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct StoppedStack {
    pub thread: u64,
    pub frames: Vec<StackFrame>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub enum StackFrame {
    Native(NativeFrame),
    Python(PythonFrame),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct NativeFrame {
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub module: Option<StackModule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub function: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct StackModule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub file: Option<FileNumber>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub path: Option<String>,
    pub offset: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct PythonFrame {
    pub function: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "typescript", ts(optional))]
    pub line: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub enum StopError {
    NotHeld,
    Returning,
}

impl fmt::Display for StopError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotHeld => "the sandbox isn't held at that point",
            Self::Returning => "the sandbox is returning to that point",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "typescript", derive(ts_rs::TS))]
#[cfg_attr(feature = "typescript", ts(export_to = "controller-api.ts"))]
pub struct StopRefusal {
    pub message: String,
    pub stop_error: StopError,
}

impl From<StopError> for StopRefusal {
    fn from(stop_error: StopError) -> Self {
        Self {
            message: stop_error.to_string(),
            stop_error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_refusal_serializes_as_contract_expects() {
        assert_eq!(
            serde_json::to_string(&StopRefusal::from(StopError::NotHeld)).unwrap(),
            r#"{"message":"the sandbox isn't held at that point","stop_error":"not_held"}"#
        );
        assert_eq!(
            serde_json::to_string(&StopRefusal::from(StopError::Returning)).unwrap(),
            r#"{"message":"the sandbox is returning to that point","stop_error":"returning"}"#
        );
    }

    #[test]
    fn stopped_stack_round_trips_dvms_json() {
        let json = r#"{"thread":7,"frames":[{"python":{"function":"Handler.send","file":"/app/server.py","line":42}},{"native":{"address":"0x7f3a1c2b4e10","module":{"file":812,"path":"/usr/lib/libc.so.6","offset":"0x11ee10"},"function":"__libc_write+0x10"}},{"native":{"address":"0x55d0c1a2b3c4","module":{"file":95,"path":"/app/a.out","offset":"0x13c4"}}},{"native":{"address":"0x7f0000200030"}}],"truncated":false}"#;
        let stack: StoppedStack = serde_json::from_str(json).unwrap();
        assert_eq!(
            stack,
            StoppedStack {
                thread: 7,
                frames: vec![
                    StackFrame::Python(PythonFrame {
                        function: "Handler.send".to_owned(),
                        file: "/app/server.py".to_owned(),
                        line: Some(42),
                    }),
                    StackFrame::Native(NativeFrame {
                        address: "0x7f3a1c2b4e10".to_owned(),
                        module: Some(StackModule {
                            file: Some(812),
                            path: Some("/usr/lib/libc.so.6".to_owned()),
                            offset: "0x11ee10".to_owned(),
                        }),
                        function: Some("__libc_write+0x10".to_owned()),
                    }),
                    StackFrame::Native(NativeFrame {
                        address: "0x55d0c1a2b3c4".to_owned(),
                        module: Some(StackModule {
                            file: Some(95),
                            path: Some("/app/a.out".to_owned()),
                            offset: "0x13c4".to_owned(),
                        }),
                        function: None,
                    }),
                    StackFrame::Native(NativeFrame {
                        address: "0x7f0000200030".to_owned(),
                        module: None,
                        function: None,
                    }),
                ],
                truncated: false,
            }
        );
        assert_eq!(serde_json::to_string(&stack).unwrap(), json);

        let optional = r#"{"thread":3,"frames":[{"python":{"function":"<module>","file":"/app/run.py"}},{"native":{"address":"0x7fff12340800","module":{"path":"[vdso]","offset":"0x800"}}},{"native":{"address":"0x7f1000001000","module":{"file":44,"offset":"0x1000"}}}],"truncated":true}"#;
        let parsed: StoppedStack = serde_json::from_str(optional).unwrap();
        assert!(parsed.truncated);
        assert_eq!(serde_json::to_string(&parsed).unwrap(), optional);
    }
}
