use crate::{
    Error, Result,
    api::{DESKTOP_SCRIPT, SandboxProgram, SandboxRun},
};
use serde::Deserialize;
use std::io::Write;

/// Run with [crate::Input::run] on an image providing dvm-desktop.
pub fn desktop_request() -> SandboxRun {
    SandboxRun {
        program: SandboxProgram::Script(DESKTOP_SCRIPT.to_owned()),
        stdin: true,
        env: Default::default(),
        cwd: None,
        user: None,
        cpus: None,
    }
}

/// An input to a running desktop. Use screen pixels, browser button numbers
/// (0 left, 1 middle, 2 right), physical key codes and whole wheel notches.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DesktopInput {
    Move {
        x: i16,
        y: i16,
    },
    Button {
        button: u8,
        down: bool,
    },
    Key {
        code: String,
        down: bool,
    },
    /// Positive x scrolls right. Positive y scrolls down.
    Wheel {
        x: i8,
        y: i8,
    },
}

impl DesktopInput {
    /// Bytes to write to the desktop command's stdin, including line endings.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        match self {
            Self::Move { x, y } => writeln!(bytes, "move {x} {y}").unwrap(),
            Self::Button { button, down } => {
                if *button > 2 {
                    return Err(Error::InvalidRequest {
                        reason: "expected desktop button 0, 1 or 2".into(),
                    });
                }
                let action = if *down { "press" } else { "release" };
                writeln!(bytes, "{action} {}", button + 1).unwrap();
            }
            Self::Key { code, down } => {
                if code.is_empty()
                    || code.len() > 1024 - "key-down \n".len()
                    || !code.bytes().all(|c| c.is_ascii_alphanumeric())
                {
                    return Err(Error::InvalidRequest {
                        reason: "expected a physical key code such as KeyA".into(),
                    });
                }
                let action = if *down { "down" } else { "up" };
                writeln!(bytes, "key-{action} {code}").unwrap();
            }
            Self::Wheel { x, y } => {
                for (notches, back) in [(*y, 4), (*x, 6)] {
                    let button = if notches < 0 { back } else { back + 1 };
                    for _ in 0..notches.unsigned_abs() {
                        writeln!(bytes, "press {button}\nrelease {button}").unwrap();
                    }
                }
            }
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::DesktopInput::*;

    #[test]
    fn physical_inputs() {
        assert_eq!(Move { x: 12, y: 3 }.encode().unwrap(), b"move 12 3\n");
        for (button, number) in [(0, 1), (1, 2), (2, 3)] {
            for (down, action) in [(true, "press"), (false, "release")] {
                assert_eq!(
                    Button { button, down }.encode().unwrap(),
                    format!("{action} {number}\n").as_bytes()
                );
            }
        }
        assert!(
            Button {
                button: 3,
                down: true
            }
            .encode()
            .is_err()
        );
        assert_eq!(
            Wheel { x: 1, y: -2 }.encode().unwrap(),
            b"press 4\nrelease 4\npress 4\nrelease 4\npress 7\nrelease 7\n"
        );
        assert_eq!(
            Wheel { x: -1, y: 1 }.encode().unwrap(),
            b"press 5\nrelease 5\npress 6\nrelease 6\n"
        );
        for code in ["", "KeyA\npress 2", "Key A", "☃", &"a".repeat(1024)] {
            assert!(
                Key {
                    code: code.into(),
                    down: true
                }
                .encode()
                .is_err()
            );
        }
    }
}
