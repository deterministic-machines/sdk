# dvm-run

dvm.run's Rust SDK, on tokio. The guides and the API are documented at
[docs.dvm.run](https://docs.dvm.run/), and every call on
[docs.rs](https://docs.rs/dvm-run).

```sh
cargo add dvm-run --no-default-features
```

## The dvm CLI

```sh
cargo install dvm-run --locked
dvm login
dvm ls
dvm shell 123
```

Replace `123` with a running computer's ID. For a single command, run
`dvm exec 123 -- ls -la /tmp`. Terminal input is recorded, including
hidden input. `dvm reboot 123` reboots a running session on the same
release and prints the new recording's ID. `dvm boots 123` lists the
machine's boots and any newer release dvm.run offers.
`dvm upgrade 123 --to <release>` reboots onto that release.

`dvm build .#default` builds a flake's package on dvm.run, with its inputs
fetched first and no network from then on, and links `./result` to it.
See [Nix builds](https://docs.dvm.run/guides/build/).

Cargo targets the host by default. For a static Linux build, install
the musl C toolchain (`musl-tools` on Ubuntu) and select the musl target.
On Arm64, substitute `aarch64` for `x86_64`.

```sh
rustup target add x86_64-unknown-linux-musl
cargo install dvm-run --locked --target x86_64-unknown-linux-musl
```

`dvm login` opens dvm.run in your browser, where you approve an API key
for this machine; it saves the key in `~/.config/dvm/credentials.json`, where
the SDK finds it (the Python and JS SDKs too). Over SSH, open the link it
prints wherever you like. Where no one is there to approve one, such as CI,
make a key on [dvm.run's API keys page](https://dashboard.dvm.run/keys) and
set `DVM_API_KEY`.

A sandbox captures its execution from start to end so you can seek back
and inspect its state later. With no command or entrypoint it runs the
sandbox server and takes commands; the image's own command does not run.
Commands run as root, or as the account the image makes for the
sandbox's owner if it makes one, in the image's environment and working
directory, with any environment you supply; a command's `user` runs it as
another of the image's users. With a command or entrypoint it is one run of that
program, and the new command and file methods fail locally without sending
a request.

```rust
let client = dvm_run::Client::from_env()?;
let sandbox = client.create_sandbox("python:3.12").await?;
sandbox.scope(async |sandbox| {
    let result = sandbox.run(["python", "-c", "print(2)"]).await?;
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stdout, b"2\n");
    sandbox.write_file("/tmp/a.txt", b"hi").await?;
    assert_eq!(sandbox.read_file("/tmp/a.txt").await?, b"hi");
    let server = sandbox.start("python -m http.server 8000").await?;
    server.signal(15).await?;
    server.wait().await?;
    Ok(())
}).await?;
let point = sandbox.seek_end().await?;
assert_eq!(point.read_file("/tmp/a.txt").await?, b"hi");
```

`run(command)` takes argv (an array or vector of strings), or a shell
script (`&str` or `String`). Before awaiting, its builder accepts
`.env(name, value)`, `.cwd(path)`, `.user(user)`, and `.stdin(bytes)`. It
sends stdin and closes it, then returns `CommandResult` with `exit_code`,
`stdout: Vec<u8>`, and `stderr: Vec<u8>`. Omitted stdin is empty and closed.

`user` is named as `docker exec --user` names one: a name or uid, optionally
`:group` or `:gid`, looked up in the image's `/etc/passwd` and `/etc/group`.
`HOME` and `USER` are that user's unless you supply them. An unknown user
exits 126 with the reason on stderr.

A sandbox reaches the internet unless made otherwise:
`.network(SandboxNetwork::None)` reaches nothing, not even a resolver, and
`SandboxNetwork::Allowlist { allow }` (names, `*.<domain>`, IPv4 addresses
and networks) the resolver, the internet addresses it gives those names,
and those addresses. It never reaches its runner, the runner's LAN, or
link-local addresses. `set_network(&network)` changes it while the sandbox
runs; open connections stay. A refused connection fails with "Network
unreachable".

A sandbox is paused while none of its commands runs, and costs nothing
then. `.keep_running(true)` keeps it running, for a server or other work in
the background. `set_keep_running(on)` changes it.

`start` takes the same command and builder options and returns `Command`
once started. Its `wait()` gives the result; `signal(number)` signals the
process group. With omitted stdin the handle keeps stdin open:
`write_stdin(&bytes)` sends pieces and `close_stdin()` closes it. Supplied
stdin is sent and closed before `start` returns. Stdin and signal success
means the request was sent; the server sends no acknowledgment. Descendants
may write after the command exits; the result contains output through the
command's exit.

`write_file(path, data).mode(0o600).await?` and `read_file(path).await?`
move whole files as bytes, in pieces of any total size within the sandbox's
limits. Mode is optional and defaults to `0o644`, subject to umask; an
existing file keeps its mode. Parent directories must exist. Writes are
not atomic. A write that fails part-way leaves the file partly written;
the protocol has no way to take it back.

A nonzero command code is a result, not an error. A killing signal is
reported as `128 + signal`; the protocol cannot distinguish it from an
explicit exit with that code. Server refusals return
`Error::SandboxRequest { reason }` with their message. Input flow control
can wait up to 30 seconds, then refuse if the program is not reading;
the SDK passes that refusal on without retrying.

Use only one writer per sandbox. Two separately connected handles writing
at once can corrupt its input. `connect_sandbox(id)` learns the length but
does not lock out another writer. Cloning a `Sandbox` shares its session
and serialized writer.

`stop().await?` is the one way to end a sandbox: it ends it, as `docker
kill` does, killing commands still running, and waits until it has ended.
Its recording stays whole, so a stopped sandbox can be sought and
inspected like an exited one. At scope end, including cancellation, a
sandbox that hasn't ended is stopped. Dropping a sandbox without a scope
leaves it running. Cancelled scopes clean up in
a task on the active tokio runtime; the runtime must remain alive for that
cleanup to finish.

- Making a sandbox returns once its process started; one already exited
  is fine. `wait()` gives that process's exit code. A stopped sandbox
  returns `Error::SandboxEnded`; a failed one `Error::SandboxFailed`.
  Pending operations return the same errors if the sandbox ends before
  answering.
- `output()` is raw process output: a command sandbox's stdout is the
  server's answer frames. For a supplied program, dvm merges its
  stdout/stderr in `stdout`; `stderr` is dvm's own diagnostics.
- `seek(target)` (`seek_end()`, `seek_at_ns(ns)`, `seek_event(thread, event)`)
  seeks to about a recording time in nanoseconds, exactly to a thread's event
  (`DvmStop::seek_target` seeks back to a stop), or to the end, and returns a
  `SandboxPoint` with metadata (`ns()`, `thread()`,
  `process()`, `operations()`, `event()`, `at()` — syscall, page fault, or
  interrupt arrival — and `stats()`), `step()` (returning `None` at exit),
  `stat(path)`, `list_dir(path)`, `read_file(path)`, and
  `file_changes(path)`: every change to that file over the whole run, as a
  Parquet file, a row a change (`seq`, `recording_ns`, `thread`, `event`,
  `process`, `kind` — `"write"`, `"resize"` or `"map_shared"` — `offset`,
  `size`, and a write's `data`). Idle backend
  resources are released automatically and restored transparently on the
  next query. API types are in `dvm_run::api`.
- `branch(thread, event)` on a sandbox, or `branch()` on a point,
  makes a new sandbox with its spec that replays it to the first quiet
  moment at or after that point, then runs live, recorded. The parent may
  have ended, or on a release that records live it may still be running.
  Its run's `branchable` says whether it can be branched now. It returns
  once the branch runs live, which can take as long as the parent took
  to get there. Its
  `branched_from()` says where the switch landed. A refusal returns the
  status's error with dvm.run's reason.
- `branch_many(thread, event, count)` on a sandbox, or
  `branch_many(count)` on a point, makes `count` such sandboxes in one
  request, all or none. A batch holds at most `BranchMany::MAX_COUNT`
  (64), and no more than the account's plan and credit admit at once. It
  returns at once a `Branch` each, in the order dvm.run admitted them.
  Each runs live as soon as a runner has room for it, so there can be
  fewer runners than branches. `branch.ready().await` returns its
  `Sandbox` once it runs live, whether or not its siblings started, or
  why it never will. Dropping a `Branch`, or its `ready()` before it returns, sends a
  stop from a task on the runtime, which is only a best effort.
  `branch.stop().await` waits until the sandbox has ended, so call it to
  be certain. The request isn't retried once it may have reached dvm.run.
  When it fails without an answer, the parent's `history()` shows whether
  it made the batch.
- `history()` returns the tree of branches a sandbox is in: its `root`,
  and its `nodes`, each with its `id`, its `run` (none for an ancestor
  that can't be selected), `branched_from`, the point `requested`, and
  `length_us`, each `None` when unknown.
- `boots()` returns the machine a sandbox belongs to: the chain of boots
  from its first recording, `machine`, to its latest, `current`, with
  the `boots` still available, oldest first, each with the dvm `release`
  that recorded it (`None` when unknown), whether this one `can_reboot`,
  and `upgrade_to`, the newer release it can upgrade to, when dvm.run
  offers one. A branch starts a machine of its own.
- `reboot()` shuts down a running session and starts a new recording
  on the same DVM release. Save your work first. Files persist, but
  processes, connections and unsaved changes are lost. The call returns
  a new handle once the new boot is live. The old handle stays on its
  original recording and can no longer send commands.
- `upgrade(release)` reboots onto the release that `boots()` offers as
  `upgrade_to`. Pass that exact value. If the offer has changed, the
  request fails before shutdown. Later reboots stay on the new release.
  Earlier recordings still replay and branch on their original releases.

  Once dvm.run accepts either request, cancelling the call won't undo it.
  After a lost response, repeat the same request on the original ID to get
  the same boot, or check `boots()` for the current ID. Changing the release
  or switching operations returns a conflict.

  Use `client.sandbox_boots(id)` to check boot history by ID.
  `client.reboot_sandbox(id)` and
  `client.upgrade_sandbox(id, release)` return when dvm.run accepts
  the request. The runner may need to fetch the release first. The next
  boot may still be queued when these calls return.

- `set_evaluation(&Evaluation { label, passed, detail })` records the
  owner's verdict on an ended sandbox's task and returns its `Run`, with
  the verdict as `evaluation`. A new verdict replaces the one before. The
  label is one visible line of at most 64 characters, and the optional
  detail at most 512 characters, tabs and line breaks allowed. The verdict
  stands apart from how the sandbox ended, so a run that exited 1 may pass
  and a stopped one may too. dvm.run never gives one itself, and a branch
  starts without its parent's. Whatever reads the owner's runs sees it,
  `history()` and `client.events(…)` included.
- The address is `DVM_API_URL`, the key is `DVM_API_KEY`, else the key
  `dvm login` saved for that address; both can be given in code.

```rust
let point = sandbox.seek_at_ns(2_000_000_000).await?;
let branch = point.branch().await?;
branch.scope(async |branch| {
    println!("{:?} {:?}", branch.branched_from(), branch.run("ls /tmp").await?.stdout);
    Ok(())
}).await?;

let rollouts = point.branch_many(8).await?.into_iter().map(|branch| async move {
    let rollout = branch.ready().await?;
    rollout.scope(async |rollout| rollout.run("python act.py").await).await
});
for result in futures::future::join_all(rollouts).await {
    println!("{}", result?.exit_code);
}
```

An evaluated retry branches again from the same point until the tests pass.

```rust
use dvm_run::api::Evaluation;

for attempt in 1..=3 {
    let rollout = point.branch().await?;
    let passed = rollout
        .scope(async |rollout| {
            rollout.run("python act.py").await?;
            Ok(rollout.run("pytest -q").await?.exit_code == 0)
        })
        .await?;
    let label = format!("attempt {attempt}");
    rollout.set_evaluation(&Evaluation { label, passed, detail: None }).await?;
    if passed {
        break;
    }
}
```

## Wire format

Input bodies are raw bytes; output bodies and sandbox protocol messages
use JSON headers followed by counted raw bytes. Stdin and file writes
use payload pieces of at most 1 MiB. The SDK splits input across 64 KiB
HTTP posts and follows output pages, advancing stdout and stderr offsets
until `more` is false. See the [shared wire format](../../README.md#bytes-on-the-wire).

The client also exposes the [controller operations](https://docs.rs/dvm-run/latest/dvm_run/struct.Controller.html).
Use `client.events(Following::default())` and await `events.next()` before taking a snapshot
with `client.sandboxes(None, None).await`. On a disconnect the next read reconnects.
Refresh the snapshot on every `ControllerEvent::Ready`. Set
`Following::output` to a run for its output and calls, and `ci` for the runs
of your GitHub Actions workflows. API keys cannot manage keys, approve
CLI logins, start checkout, or open the billing portal.
