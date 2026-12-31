# dvm-run

dvm.run's JavaScript SDK, for Node 22.12 and later. The guides, the API and
every call are documented at [docs.dvm.run](https://docs.dvm.run/).

```sh
npm install dvm-run
```

## The dvm CLI

Install the package globally to put `dvm` on your PATH. The package
includes the same Rust executable as the Python wheel for your platform.
Installation needs no separate binary download.

```sh
npm install -g dvm-run
dvm login
dvm ls
```

`dvm login` opens dvm.run in your browser, where you approve an API key
for this machine; it saves the key in `~/.config/dvm/credentials.json`, where
the SDK finds it (the Python SDK too). Over SSH, open the link it prints
wherever you like. Where no one is there to approve one, such as CI, make a
key on [dvm.run's API keys page](https://dashboard.dvm.run/keys) and set
`DVM_API_KEY`.

Use the ID from the dashboard or `dvm ls`. For a running computer that
takes commands, start a new interactive shell or run a single program.

```sh
dvm shell 123
dvm shell 123 --user user
dvm exec 123 -- ls -la /tmp
dvm exec 123 --user user -- sh -c 'echo "$HOME"'
```

`shell` uses the same terminal as the dashboard. It needs Bash or sh in
the image and works without a desktop, SSH server or guest network.
`exec` passes the arguments after `--` directly to the program with stdin
closed, streams stdout and stderr separately and returns the exit code.
Both run as root by default in a single-image session, or as the account
its image makes for the sandbox's owner, if it makes one. Terminal input
is recorded even when the shell hides it. Keep secrets out of the recording.

## Running commands

A sandbox captures its execution from start to end so you can seek back
and inspect its state later. With no command or entrypoint it runs the
sandbox server and takes commands; the image's own command does not run.
Commands run as root, in the image's environment and working directory,
with any environment you supply; a command's `user` runs it as another of
the image's users. With a command or entrypoint it is one run of that
program, and the new command and file methods fail locally without sending
a request.

```ts
import { Sandbox } from "dvm-run";

await using sandbox = await Sandbox.create("python:3.12");
const result = await sandbox.run(["python", "-c", "print(2)"]);
console.assert(result.exitCode === 0);
console.assert(new TextDecoder().decode(result.stdout) === "2\n");
await sandbox.writeFile("/tmp/a.txt", new TextEncoder().encode("hi"));
console.assert(new TextDecoder().decode(await sandbox.readFile("/tmp/a.txt")) === "hi");
const server = await sandbox.start("python -m http.server 8000");
await server.signal(15);
await server.wait();
await sandbox.stop();
const point = await sandbox.seek();
console.assert(new TextDecoder().decode(await point.readFile("/tmp/a.txt")) === "hi");
```

`run(command, { env, cwd, stdin, user, cpus }?)` takes argv (a string array) or a
shell script (a string), optional environment, working directory and user,
and stdin as `Uint8Array`. It sends stdin and closes it, then returns
`CommandResult`: `exitCode`, `stdout`, and `stderr`, with both streams as
`Uint8Array`.

`user` is named as `docker exec --user` names one: a name or uid, optionally
`:group` or `:gid`, looked up in the image's `/etc/passwd` and `/etc/group`.
`HOME` and `USER` are that user's unless you supply them. An unknown user
exits 126 with the reason on stderr.

`cpus` is the most cores that the sandbox uses while the command runs, and
as many as the command sees. Omitted, it has all of the sandbox's.

A sandbox reaches the internet unless made otherwise: `{ network: "none" }`
reaches nothing, not even a resolver, and `{ allow: ["pypi.org",
"*.github.com", "8.8.8.0/24"] }` makes an allowlist: the resolver, the
internet addresses it gives those names, and those addresses. It never
reaches its runner, the runner's LAN, or link-local addresses.
`setNetwork(network, allow?)` changes it while the sandbox runs; open
connections stay. A refused connection fails with "Network unreachable".

A sandbox is paused while none of its commands runs, and costs nothing
then. `{ keepRunning: true }` keeps it running, for a server or other work
in the background. `setKeepRunning(on)` changes it.

`start` takes the same arguments and returns `Command` once started.
`wait()` gives its result; `signal(number)` signals its process group.
With omitted stdin the handle keeps stdin open: `writeStdin(bytes)` sends
pieces and `closeStdin()` closes it. Supplied stdin is sent and closed
before `start` returns. Successful stdin and signal calls mean the request
was sent; the server sends no acknowledgment. Descendants may write after
the command exits; the result contains output through the command's exit.

`writeFile(path, data, { mode }?)` and `readFile(path)` move whole files as
bytes, in pieces of any total size within the sandbox's limits. Mode
defaults to `0o644`, subject to umask; existing files keep their mode.
Parent directories must exist. Writes are not atomic. A write that fails
part-way leaves the file partly written; the protocol has no way to take
it back.

A nonzero command code is a result, not an error. A killing signal is
reported as `128 + signal`; the protocol cannot distinguish that from
an explicit exit with that code. Server refusals throw `DvmError` with
their message. Input flow control may wait up to 30 seconds, then refuse
if the program is not reading; the SDK passes the error on without retrying.

Use only one writer per sandbox. Two handles writing at once can corrupt
its input. `connect(id)` learns the length but does not lock out another
writer. JavaScript ids and offsets must stay within safe integers.

`stop()` is the one way to end a sandbox: it ends it, as `docker kill`
does, killing any commands still running, and waits until it has ended.
Its recording stays whole, so a stopped sandbox can be sought and
inspected like an exited one. Closing a connection stops nothing. At scope
end, `await using` stops a sandbox that hasn't ended. On Node 22, which
cannot parse `await using`,
use `try/finally` and `await sandbox[Symbol.asyncDispose]()` in the finally,
or compile the TypeScript example.

- Making a sandbox returns once its process started; one already exited
  is fine. `wait()` gives that process's exit code. Stopped and failed
  sandboxes throw `SandboxEndedError` and `SandboxFailedError`; pending
  operations throw the same errors if the sandbox ends before answering.
- `output()` is raw process output: a command sandbox's stdout is the
  server's answer frames. A supplied program's stdout and stderr are
  merged into `stdout` by dvm; `stderr` is dvm's own diagnostics.
- `seek({ atNs, thread, event, watch }?)` seeks to about a recording time in
  nanoseconds, exactly to a thread's event (pass a stop's `thread` and `event`
  to seek back to it), or to the end, and returns a `SandboxPoint` (`ns`, `thread`, `process`, `operations`, `event`, `at` —
  `"syscall"`, `"page_fault"`, or `"arrival"` with `rip` — and `stats`),
  `step(options?)` (returning `null` at exit), `stat(path)`,
  `listDir(path)`, `readFile(path)`, and `fileChanges(path)`: every
  change to that file over the whole run, as a Parquet file, a row a
  change (`seq`, `recording_ns`, `thread`, `event`, `process`, `kind` —
  `"write"`, `"resize"` or `"map_shared"` — `offset`, `size`, and a
  write's `data`). Idle backend resources are
  released automatically and restored transparently on the next query.
- `branch(thread, event)` on a sandbox, or `branch()` on a point,
  makes a new sandbox with its spec that replays it to the first quiet
  moment at or after that point, then runs live, recorded. The parent may
  have ended, or on a release that records live it may still be running.
  Its run's `branchable` says whether it can be branched now. It returns
  once the branch runs live, which can take as long as the parent took
  to get there. Its
  `branchedFrom` says where the switch landed. A refusal throws
  `ApiError` with dvm.run's reason.
- `branchMany(thread, event, count)` on a sandbox, or
  `branchMany(count)` on a point, makes `count` such sandboxes in one
  request, all or none. A batch holds at most 64, and no more than the
  account's plan and credit admit at once. It resolves at once to a
  `Branch` each, in the order dvm.run admitted them. Each runs live as
  soon as a runner has room for it, so there can be fewer runners than
  branches. `branch.ready()` resolves to its `Sandbox` once it runs live,
  whether or not its siblings started, or rejects with why it never will.
  Aborting `ready()`'s signal, or its failure, sends the branch a stop,
  which is only a best effort. `branch.stop()` stops one `ready()` never
  took and waits until it has ended, so call it to be certain. The
  request isn't retried once it may have reached dvm.run. When it fails
  without an answer, the parent's `history()` shows whether it made the
  batch.
- `history()` resolves to the tree of branches a sandbox is in
  (`api.SandboxHistory`): its `root`, and its `nodes`, each with its
  `id`, its `run` (`null` for an ancestor that can't be selected),
  `branched_from`, the point `requested`, and `length_us`, each `null`
  when unknown.
- `boots()` resolves to the machine (`api.SandboxBoots`) a sandbox
  belongs to: the chain of boots from its first recording, `machine`, to
  its latest, `current`, with the `boots` still available, oldest first,
  each with the dvm `release` that recorded it (`null` when unknown),
  whether this one `can_reboot`, and `upgrade_to`, the newer release it
  can upgrade to, when dvm.run offers one. A branch starts a machine of
  its own.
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

  Use `client.sandboxBoots(id)` to check boot history by ID.
  `client.rebootSandbox(id)` and
  `client.upgradeSandbox(id, release)` return when dvm.run accepts
  the request. The runner may need to fetch the release first. The next
  boot may still be queued when these calls return.

- `setEvaluation({ label, passed, detail? })` records the owner's verdict
  on an ended sandbox's task and resolves to its `api.Run`, with the
  verdict as `evaluation`. `client.setEvaluation(id, evaluation)` does the
  same by id. A new verdict replaces the one before. The label is one
  visible line of at most 64 characters, and the optional detail at most
  512 characters, tabs and line breaks allowed. The verdict stands apart
  from how the sandbox ended, so a run that exited 1 may pass and a
  stopped one may too. dvm.run never gives one itself, and a branch starts
  without its parent's. Whatever reads the owner's runs sees it,
  `history()` and `client.events()` included.
- Calls and command waits take `{ signal }` for an `AbortSignal`. Aborting
  a wait leaves the command running.
- The address is `DVM_API_URL`, the key is `DVM_API_KEY`, else the key
  `dvm login` saved for that address; both can be given in code.

```ts
const point = await sandbox.seek({ atNs: 2_000_000_000 });
await using branch = await point.branch();
console.log(branch.branchedFrom, (await branch.run("ls /tmp")).stdout);

const codes = await Promise.all(
  (await point.branchMany(8)).map(async (branch) => {
    await using rollout = await branch.ready();
    return (await rollout.run("python act.py")).exitCode;
  }),
);
```

An evaluated retry branches again from the same point until the tests pass.

```ts
for (let attempt = 1; attempt <= 3; attempt++) {
  await using rollout = await point.branch();
  await rollout.run("python act.py");
  const passed = (await rollout.run("pytest -q")).exitCode === 0;
  await rollout.stop();
  await rollout.setEvaluation({ label: `attempt ${attempt}`, passed });
  if (passed) break;
}
```

## Wire format

Input bodies are raw bytes; output bodies and sandbox protocol messages
use JSON headers followed by counted raw bytes. Stdin and file writes
use payload pieces of at most 1 MiB. The SDK splits input across 64 KiB
HTTP posts and follows output pages, advancing stdout and stderr offsets
until `more` is false. See the [shared wire format](../README.md#bytes-on-the-wire).

## Controller client

`await Client.open()` uses a saved key or the environment in Node. On a
dashboard page, use `Client.session()` for the signed-in browser session.
Import request and response types from `dvm-run/api`.

```ts
import { Client } from "dvm-run";

const client = await Client.open();
for await (const event of client.events()) {
  if (event.kind === "ready") {
    const { sandboxes } = await client.sandboxes();
    console.log(sandboxes.map(s => s.id));
    break;
  }
}
```

Use `seek`, `inspectionStops`, `advanceInspection`, and `stopStack` for
interactive replay. Pass the stop number to `fileContents`, or
`undefined` to read live files. Use `liveScreen`, `stopScreen` and `film`
for the recorded display. The browser session is required to manage API
keys, approve CLI logins, start checkout, or open the billing portal.
