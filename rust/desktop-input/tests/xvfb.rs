//! `desktop-input` against a real Xvfb (on PATH): what a window there is
//! sent for each line.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Output, Stdio};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    ConnectionExt, CreateWindowAux, EventMask, InputFocus, Keycode, Keysym, WindowClass,
};
use x11rb::rust_connection::RustConnection;

#[test]
fn pointer_and_keys_reach_the_window_under_them_in_order() {
    let xvfb = Xvfb::start();
    let window = Window::fill(&xvfb);
    let given = xvfb.give(
        "move 10 20\npress 1\nrelease 1\nclick 1\npress 4\nrelease 4\n\
         key-down ShiftLeft\nkey-down KeyA\nkey-up KeyA\nkey-up ShiftLeft\nmove 30 40",
    );
    assert!(given.status.success());
    assert_eq!(
        String::from_utf8_lossy(&given.stderr),
        "desktop-input: unknown input: \"click 1\"\n"
    );
    let shift = 50;
    let a = 38;
    assert_eq!(
        window.take(10),
        [
            Seen::Moved(10, 20),
            Seen::Button(1, true),
            Seen::Button(1, false),
            Seen::Button(4, true),
            Seen::Button(4, false),
            Seen::Key(shift, true),
            Seen::Key(a, true),
            Seen::Key(a, false),
            Seen::Key(shift, false),
            Seen::Moved(30, 40),
        ]
    );
}

/// IntlRo and IntlYen are left out: a US layout gives their keys nothing.
const US_KEYSYMS: &[(&str, Keysym)] = &[
    ("Escape", 0xff1b),
    ("Digit1", 0x31),
    ("Digit2", 0x32),
    ("Digit3", 0x33),
    ("Digit4", 0x34),
    ("Digit5", 0x35),
    ("Digit6", 0x36),
    ("Digit7", 0x37),
    ("Digit8", 0x38),
    ("Digit9", 0x39),
    ("Digit0", 0x30),
    ("Minus", 0x2d),
    ("Equal", 0x3d),
    ("Backspace", 0xff08),
    ("Tab", 0xff09),
    ("KeyQ", 0x71),
    ("KeyW", 0x77),
    ("KeyE", 0x65),
    ("KeyR", 0x72),
    ("KeyT", 0x74),
    ("KeyY", 0x79),
    ("KeyU", 0x75),
    ("KeyI", 0x69),
    ("KeyO", 0x6f),
    ("KeyP", 0x70),
    ("BracketLeft", 0x5b),
    ("BracketRight", 0x5d),
    ("Enter", 0xff0d),
    ("ControlLeft", 0xffe3),
    ("KeyA", 0x61),
    ("KeyS", 0x73),
    ("KeyD", 0x64),
    ("KeyF", 0x66),
    ("KeyG", 0x67),
    ("KeyH", 0x68),
    ("KeyJ", 0x6a),
    ("KeyK", 0x6b),
    ("KeyL", 0x6c),
    ("Semicolon", 0x3b),
    ("Quote", 0x27),
    ("Backquote", 0x60),
    ("ShiftLeft", 0xffe1),
    ("Backslash", 0x5c),
    ("KeyZ", 0x7a),
    ("KeyX", 0x78),
    ("KeyC", 0x63),
    ("KeyV", 0x76),
    ("KeyB", 0x62),
    ("KeyN", 0x6e),
    ("KeyM", 0x6d),
    ("Comma", 0x2c),
    ("Period", 0x2e),
    ("Slash", 0x2f),
    ("ShiftRight", 0xffe2),
    ("NumpadMultiply", 0xffaa),
    ("AltLeft", 0xffe9),
    ("Space", 0x20),
    ("CapsLock", 0xffe5),
    ("F1", 0xffbe),
    ("F2", 0xffbf),
    ("F3", 0xffc0),
    ("F4", 0xffc1),
    ("F5", 0xffc2),
    ("F6", 0xffc3),
    ("F7", 0xffc4),
    ("F8", 0xffc5),
    ("F9", 0xffc6),
    ("F10", 0xffc7),
    ("NumLock", 0xff7f),
    ("ScrollLock", 0xff14),
    ("Numpad7", 0xff95),
    ("Numpad8", 0xff97),
    ("Numpad9", 0xff9a),
    ("NumpadSubtract", 0xffad),
    ("Numpad4", 0xff96),
    ("Numpad5", 0xff9d),
    ("Numpad6", 0xff98),
    ("NumpadAdd", 0xffab),
    ("Numpad1", 0xff9c),
    ("Numpad2", 0xff99),
    ("Numpad3", 0xff9b),
    ("Numpad0", 0xff9e),
    ("NumpadDecimal", 0xff9f),
    ("IntlBackslash", 0x3c),
    ("F11", 0xffc8),
    ("F12", 0xffc9),
    ("NumpadEnter", 0xff8d),
    ("ControlRight", 0xffe4),
    ("NumpadDivide", 0xffaf),
    ("PrintScreen", 0xff61),
    ("AltRight", 0xffea),
    ("Home", 0xff50),
    ("ArrowUp", 0xff52),
    ("PageUp", 0xff55),
    ("ArrowLeft", 0xff51),
    ("ArrowRight", 0xff53),
    ("End", 0xff57),
    ("ArrowDown", 0xff54),
    ("PageDown", 0xff56),
    ("Insert", 0xff63),
    ("Delete", 0xffff),
    ("NumpadEqual", 0xffbd),
    ("Pause", 0xff13),
    ("MetaLeft", 0xffeb),
    ("MetaRight", 0xffec),
    ("ContextMenu", 0xff67),
];

#[test]
fn each_key_is_the_key_a_us_layout_gives_its_code() {
    let xvfb = Xvfb::start();
    let window = Window::fill(&xvfb);
    let lines: String = US_KEYSYMS
        .iter()
        .map(|(code, _)| format!("key-down {code}\nkey-up {code}\n"))
        .collect();
    let given = xvfb.give(&lines);
    assert!(given.status.success());
    assert!(given.stderr.is_empty());
    let seen = window.take(2 * US_KEYSYMS.len());
    let keysyms = window.keysyms();
    for (pair, (code, keysym)) in seen.chunks(2).zip(US_KEYSYMS) {
        let [Seen::Key(down, true), Seen::Key(up, false)] = pair else {
            panic!("{code}: {pair:?}");
        };
        assert_eq!(down, up, "{code}");
        assert_eq!(keysyms(*down), *keysym, "{code}");
    }
}

struct Xvfb {
    server: Child,
    display: String,
}

impl Xvfb {
    /// Starts one on a free display, and returns once it takes clients:
    /// `-displayfd` writes the display's number then.
    fn start() -> Self {
        let mut server = Command::new("Xvfb")
            .args([
                "-displayfd",
                "1",
                "-nolisten",
                "tcp",
                "-screen",
                "0",
                "640x480x24",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb on PATH");
        let mut number = String::new();
        BufReader::new(server.stdout.take().unwrap())
            .read_line(&mut number)
            .unwrap();
        Self {
            server,
            display: format!(":{}", number.trim()),
        }
    }

    fn give(&self, lines: &str) -> Output {
        let mut input = Command::new(env!("CARGO_BIN_EXE_desktop-input"))
            .env("DISPLAY", &self.display)
            .env_remove("XAUTHORITY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        input
            .stdin
            .take()
            .unwrap()
            .write_all(lines.as_bytes())
            .unwrap();
        input.wait_with_output().unwrap()
    }
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Moved(i16, i16),
    Button(u8, bool),
    Key(Keycode, bool),
}

/// A window over the whole screen, with the keyboard's focus.
struct Window(RustConnection);

impl Window {
    fn fill(xvfb: &Xvfb) -> Self {
        let (connection, screen) = RustConnection::connect(Some(&xvfb.display)).unwrap();
        let screen = &connection.setup().roots[screen];
        let window = connection.generate_id().unwrap();
        let events = EventMask::KEY_PRESS
            | EventMask::KEY_RELEASE
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION;
        connection
            .create_window(
                0,
                window,
                screen.root,
                0,
                0,
                screen.width_in_pixels,
                screen.height_in_pixels,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .event_mask(events),
            )
            .unwrap();
        connection.map_window(window).unwrap();
        connection
            .set_input_focus(InputFocus::POINTER_ROOT, window, x11rb::CURRENT_TIME)
            .unwrap();
        connection.get_input_focus().unwrap().reply().unwrap();
        Self(connection)
    }

    /// The next `count` inputs. A keyboard mapping's news is not one: the
    /// server sends it as the made-up keyboard first types.
    fn take(&self, count: usize) -> Vec<Seen> {
        std::iter::from_fn(|| Some(self.0.wait_for_event().unwrap()))
            .filter_map(|event| match event {
                Event::MotionNotify(event) => Some(Seen::Moved(event.event_x, event.event_y)),
                Event::ButtonPress(event) => Some(Seen::Button(event.detail, true)),
                Event::ButtonRelease(event) => Some(Seen::Button(event.detail, false)),
                Event::KeyPress(event) => Some(Seen::Key(event.detail, true)),
                Event::KeyRelease(event) => Some(Seen::Key(event.detail, false)),
                Event::MappingNotify(_) => None,
                other => panic!("{other:?}"),
            })
            .take(count)
            .collect()
    }

    /// Each keycode's keysym with no modifier.
    fn keysyms(&self) -> impl Fn(Keycode) -> Keysym {
        let setup = self.0.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let mapping = self
            .0
            .get_keyboard_mapping(first, last - first + 1)
            .unwrap()
            .reply()
            .unwrap();
        let per = usize::from(mapping.keysyms_per_keycode);
        move |keycode| mapping.keysyms[usize::from(keycode - first) * per]
    }
}
