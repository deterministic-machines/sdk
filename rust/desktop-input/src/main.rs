mod input;
mod keys;
mod lines;

use std::error::Error;
use std::io::{self, Read};
use std::process::ExitCode;

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

use input::Input;
use lines::{BadLine, Lines};

fn main() -> ExitCode {
    match serve() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("desktop-input: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Gives the display each line of stdin, one read's lines at a time, till
/// stdin ends; then waits till the display has taken them all.
fn serve() -> Result<(), Box<dyn Error>> {
    let display = Display::connect()?;
    let mut give = |line: Result<&str, BadLine>| match line {
        Ok(text) => match Input::parse(text) {
            Ok(input) => display.give(input),
            Err(refusal) => {
                eprintln!("desktop-input: {refusal}: {text:?}");
                Ok(())
            }
        },
        Err(bad) => {
            eprintln!("desktop-input: {bad}");
            Ok(())
        }
    };
    let mut lines = Lines::default();
    let mut stdin = io::stdin().lock();
    let mut piece = vec![0; 1 << 16];
    loop {
        let read = match stdin.read(&mut piece) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        lines.push(&piece[..read], &mut give)?;
        display.flush()?;
    }
    lines.finish(&mut give)?;
    display.sync()
}

/// A display that takes made-up input, by its XTEST extension.
struct Display {
    connection: RustConnection,
    root: xproto::Window,
}

impl Display {
    fn connect() -> Result<Self, Box<dyn Error>> {
        let (connection, screen) = RustConnection::connect(None)?;
        connection.xtest_get_version(2, 2)?.reply()?;
        let root = connection.setup().roots[screen].root;
        Ok(Self { connection, root })
    }

    fn give(&self, input: Input) -> Result<(), x11rb::errors::ConnectionError> {
        let press = |down, press, release| if down { press } else { release };
        let (kind, detail, x, y) = match input {
            Input::Move { x, y } => (xproto::MOTION_NOTIFY_EVENT, 0, x, y),
            Input::Button { button, down } => (
                press(
                    down,
                    xproto::BUTTON_PRESS_EVENT,
                    xproto::BUTTON_RELEASE_EVENT,
                ),
                button,
                0,
                0,
            ),
            Input::Key { keycode, down } => (
                press(down, xproto::KEY_PRESS_EVENT, xproto::KEY_RELEASE_EVENT),
                keycode,
                0,
                0,
            ),
        };
        self.connection
            .xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, self.root, x, y, 0)?;
        Ok(())
    }

    fn flush(&self) -> Result<(), Box<dyn Error>> {
        self.connection.flush()?;
        self.tell_errors()
    }

    /// Returns once the display has handled every request sent before.
    fn sync(&self) -> Result<(), Box<dyn Error>> {
        self.connection.get_input_focus()?.reply()?;
        self.tell_errors()
    }

    /// The display answers a request it refused with an error, which comes
    /// in among events, as nothing waits on its reply.
    fn tell_errors(&self) -> Result<(), Box<dyn Error>> {
        while let Some(event) = self.connection.poll_for_event()? {
            if let Event::Error(error) = event {
                eprintln!("desktop-input: the display refused an input: {error:?}");
            }
        }
        Ok(())
    }
}
