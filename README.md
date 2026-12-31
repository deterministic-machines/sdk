# dvm.run SDKs

Clients for [dvm.run](https://dvm.run): sandboxes with point-in-time
inspection. With no command or entrypoint, a sandbox takes commands and
moves files through its SDK session. With either supplied, it is one run
of that program. Once it exits or is stopped, you can seek to any point in
its history, step through events, and inspect its filesystem while backend
resources are managed automatically.

| Language | Directory | Package |
| --- | --- | --- |
| Python 3.12+ | [`python/`](python) | [`dvm-run`](https://pypi.org/project/dvm-run/) |
| JavaScript, TypeScript | [`js/`](js) | [`dvm-run`](https://www.npmjs.com/package/dvm-run) |
| Rust | [`rust/`](rust) | [`dvm-run`](https://crates.io/crates/dvm-run), over [`dvm-api`](https://crates.io/crates/dvm-api) |

Install `dvm` once with your preferred package manager.

| Package manager | Command |
| --- | --- |
| Cargo | `cargo install dvm-run --locked` |
| pip | `pip install dvm-run` |
| npm | `npm install -g dvm-run` |

Run `dvm login` and `dvm ls`, then open a terminal with `dvm shell 123`.
Use your computer's ID in place of `123`. The CLI and all three SDKs share
the saved credentials.

`dvm build .#default` builds a flake's package on dvm.run and links
`./result` to it, from a checkout or CI:
[Nix builds](https://docs.dvm.run/guides/build/).

The [CLI](rust/dvm-run/src/bin/dvm) is written in Rust. The Python wheels
and npm package ship the same executable for each platform. Linux builds
use static musl on x86-64 and Arm64. macOS supports Intel and Apple
silicon, and Windows supports x64. Cargo builds from source for the host
by default. See [building for musl](rust/dvm-run/README.md#the-dvm-cli).

The documentation for all three, and for the API they call, is at
[docs.dvm.run](https://docs.dvm.run/); its source is [`docs/`](docs).

The Rust crate `dvm-run` implements controller requests, event streams,
retries, replay, sandbox sessions, and file transfers. The controller and
SDK share the wire types in `dvm-api`. Both bindings use the same list of
operations in [rust/bindings](rust/bindings/src/lib.rs). Python loads a
native extension built with PyO3. Node and the browser load the same
WebAssembly module. The dashboard calls the public JavaScript package.

```text
Dashboard ─┐
Node ──────┴─ dvm-run (JS) ── Wasm ─┐
Python ────── dvm-run (PyO3) ───────┼─ Rust SDK ── HTTP and SSE ── Controller
Rust ────────────────────────────────┤
dvm CLI ─────────────────────────────┘
```

Use `Client` in Rust or JavaScript and `AsyncClient` in Python for the
operations the dashboard uses. `Client.session(apiUrl)` in a browser uses the
session cookie there, at the page's own origin unless given. The controller
still requires a browser session to manage API keys, approve logins, or open
a billing checkout or portal.
Operator and runner operations are private.

The release tags are `python-v0.10.0`, `js-v0.10.0` and `rust-v0.10.0`.

## Bytes on the wire

Sandbox requests and answers use a JSON header ending in LF, followed by
raw bytes when the header contains `"bytes": N`. Empty payloads omit that
field. Headers are at most 64 KiB excluding LF; payloads are at most
16 MiB. [The sandbox protocol](rust/sandbox-server/README.md) describes
the operations. All three clients use [the Rust codec](rust/dvm-api/src/protocol/frame.rs).

A desktop sandbox also runs [`desktop-input`](rust/desktop-input/README.md),
which reads mouse and keyboard events from stdin. The Rust, Python and
JavaScript SDKs share the [input encoder](rust/dvm-run/src/desktop.rs)
and [screen decoder](rust/dvm-run/src/screen). They produce RGBA pixels
from live updates, replay stops and recorded films.

`POST /api/sandboxes/{id}/input?offset=N` appends a raw
`application/octet-stream` body of at most 64 KiB. Offsets count the
whole input stream, including frame headers. The SDKs split stdin and
file writes into payloads of at most 1 MiB, then split each frame across
HTTP input bodies as needed.

`GET /api/sandboxes/{id}/output?offset=N&stderr_offset=M` returns
`application/octet-stream`: one frame with a header containing stdout
and stderr lengths, `more` and `cut`, followed by stdout bytes then
stderr bytes. For example,
`{"stdout":2,"stderr":0,"more":false,"cut":false,"bytes":2}` followed by
LF and `hi`. Each response holds at most 4 MiB per stream, and `cut` says
it stopped there. The SDKs advance both offsets and keep asking until
`more` and `cut` are both false.
A session's stdout contains sandbox answer frames; a supplied program's
stdout contains its output directly. Bytes remain raw across the sandbox
protocol, runner–controller connection, and SDK HTTP API. `ByteChunk`
remains for the panel's JSON APIs.

## Developing

`nix develop` gives the tools. A directory's tests that need no platform
run anywhere (`nix develop -c bash -c "cd python && uv run --with pytest pytest"`,
`nix develop -c bash -c "cd js && npm ci && npm run wasm && npm test"`,
`nix develop -c bash -c "cd rust && cargo test"`). Those that need a
platform run against dvm.run, or a controller and runner of your own, given `DVM_API_URL` and
`DVM_API_KEY` (Rust's with `cargo test -- --ignored`); dvm-platform's
tests run them against its own.

The docs site builds with `nix develop -c bash -c "cd docs && npm ci && npm run build"`,
which fails on a broken internal link. Its code comes from
`python/examples`, `js/examples` and `rust/dvm-run/examples`, between
`docs:start NAME` and `docs:end NAME` lines, and each SDK's checks above
build them: Python's tests compile them, `npm run check` type-checks
them, and `cargo test` and clippy build them. With `DVM_API_URL` and
`DVM_API_KEY`, Python's and JS's tests also run them against dvm.run.

Regenerate the JS contract from the Rust types with
`cd rust && cargo run -p dvm-api --features typescript --example typescript`.
CI checks that the generated file is current.

## Releasing the CLI

The `native` workflow builds the CLI once per platform, puts it in the
Python wheel and packs those same files into npm. Wait for a successful
build on main before pushing the `python-v`, `js-v` and `rust-v` version
tags at that commit. The Python and JS publishers download the tested
artifacts for that commit. Cargo publishes the Rust source.

## License

Apache-2.0.
