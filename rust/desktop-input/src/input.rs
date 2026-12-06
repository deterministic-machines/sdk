//! A line of `desktop-input`'s stdin, read as one input to the display.

use std::fmt;

use crate::keys;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Move { x: i16, y: i16 },
    Button { button: u8, down: bool },
    Key { keycode: u8, down: bool },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    UnknownWord,
    BadArguments,
    UnknownKey,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnknownWord => "unknown input",
            Self::BadArguments => "bad arguments",
            Self::UnknownKey => "unknown key",
        })
    }
}

const BUTTONS: std::ops::RangeInclusive<u8> = 1..=7;

impl Input {
    pub fn parse(line: &str) -> Result<Self, Refusal> {
        let mut words = line.split_ascii_whitespace();
        let input = match words.next().ok_or(Refusal::UnknownWord)? {
            "move" => Self::Move {
                x: number(words.next())?,
                y: number(words.next())?,
            },
            word @ ("press" | "release") => Self::Button {
                button: number(words.next())
                    .ok()
                    .filter(|button| BUTTONS.contains(button))
                    .ok_or(Refusal::BadArguments)?,
                down: word == "press",
            },
            word @ ("key-down" | "key-up") => Self::Key {
                keycode: keys::keycode(words.next().ok_or(Refusal::BadArguments)?)
                    .ok_or(Refusal::UnknownKey)?,
                down: word == "key-down",
            },
            _ => return Err(Refusal::UnknownWord),
        };
        match words.next() {
            None => Ok(input),
            Some(_) => Err(Refusal::BadArguments),
        }
    }
}

fn number<T: std::str::FromStr>(word: Option<&str>) -> Result<T, Refusal> {
    word.and_then(|word| word.parse().ok())
        .ok_or(Refusal::BadArguments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_word_reads_as_its_input() {
        assert_eq!(
            Input::parse("move 640 -3"),
            Ok(Input::Move { x: 640, y: -3 })
        );
        assert_eq!(
            Input::parse("press 4"),
            Ok(Input::Button {
                button: 4,
                down: true
            })
        );
        assert_eq!(
            Input::parse("release 1"),
            Ok(Input::Button {
                button: 1,
                down: false
            })
        );
        assert_eq!(
            Input::parse("key-down KeyA"),
            Ok(Input::Key {
                keycode: 38,
                down: true
            })
        );
        assert_eq!(
            Input::parse("  key-up   Enter "),
            Ok(Input::Key {
                keycode: 36,
                down: false
            })
        );
    }

    #[test]
    fn a_line_that_says_too_little_or_too_much_is_refused() {
        for (line, refusal) in [
            ("", Refusal::UnknownWord),
            ("click 1", Refusal::UnknownWord),
            ("move 1", Refusal::BadArguments),
            ("move 1 2 3", Refusal::BadArguments),
            ("move 40000 0", Refusal::BadArguments),
            ("press 0", Refusal::BadArguments),
            ("press 8", Refusal::BadArguments),
            ("key-down", Refusal::BadArguments),
            ("key-down KeyA KeyB", Refusal::BadArguments),
            ("key-up a", Refusal::UnknownKey),
        ] {
            assert_eq!(Input::parse(line), Err(refusal), "{line:?}");
        }
    }
}
