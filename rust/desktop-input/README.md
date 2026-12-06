# desktop-input

`desktop-input` gives an X display made-up input: a mouse and a keyboard
that a sandbox's desktop takes as a person's. dvm.run mounts it beside
`sandbox-server` at `/.dvm`, and the dashboard runs it as a command whose
stdin is the person's input. Recording the session's stdin records it, as
lines anyone can read.

It is an ordinary, single-threaded, static Linux program. It connects to
`$DISPLAY`, with `$XAUTHORITY`'s cookie if there is one, and gives each
line of stdin to the display by its XTEST extension, as `xdotool` does.
Xvfb serves XTEST; no input device is needed.

## Lines

    move <x> <y>        the pointer, to screen pixels from the top left
    press <button>      a button, 1 to 7: 1 left, 2 middle, 3 right,
    release <button>      4/5 wheel up/down, 6/7 wheel left/right
    key-down <code>     a key, named as a browser's KeyboardEvent.code
    key-up <code>         names it: KeyA, Digit1, ShiftLeft, Enter, F5, ...

A key is a physical key: `<code>` is its Linux input code plus 8, the
keycode of an X server with evdev keycodes (Xvfb's default). The
display's layout decides what it types. A wheel's turn is a press and a
release.

A line it cannot read gets one line on stderr, and the next line reads.
Lines are at most 1024 bytes. The input of one read of stdin is sent
together. At stdin's end it waits till the display has taken every input,
then exits 0. A display it cannot reach, or one that goes away, ends it
with the reason on stderr and exit 1.

## Build and tests

```sh
nix build .#desktop-input
nix develop -c cargo test --manifest-path rust/Cargo.toml -p desktop-input
```

The tests start Xvfb (in the dev shell) on a free display, with a window
over the whole screen, and check what the window is sent for each line,
and that each key code is the key a US layout gives it.
