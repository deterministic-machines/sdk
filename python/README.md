# dvm-run

dvm.run's Python SDK, for Python 3.12 and newer. The guides, the API and
every call are documented at [docs.dvm.run](https://docs.dvm.run/).

```sh
pip install dvm-run
dvm login
```

The wheel installs the Rust `dvm` CLI alongside Python. Activate your
environment before running `dvm ls` or `dvm shell 123`. If you build the
Python extension from source, install the CLI with `cargo install dvm-run --locked`.

`dvm login` opens dvm.run in your browser, where you approve an API key
for this machine; it saves the key in `~/.config/dvm/credentials.json`, where
the SDK finds it. Over SSH, open the link it prints wherever you like. Where
no one is there to approve one, such as CI, make a key on
[dvm.run's API keys page](https://dashboard.dvm.run/keys) and set
`DVM_API_KEY`.

A sandbox captures its execution from start to end so you can seek back
and inspect its state later. With no command, entrypoint or Compose project it runs the
sandbox server and takes commands; the image's own command does not run.
Commands run as root, in the image's environment and working directory,
with any environment you supply; a command's `user` runs it as another of
the image's users. With a command or entrypoint it is one run of that
program, and command and file methods raise `DvmError` without sending a
request.

```python
from dvm import Sandbox

with Sandbox.create("python:3.12") as sandbox:
    result = sandbox.run(["python", "-c", "print(2)"])
    assert result.exit_code == 0 and result.stdout == b"2\n"
    sandbox.write_file("/tmp/a.txt", b"hi")
    assert sandbox.read_file("/tmp/a.txt") == b"hi"
    server = sandbox.start("python -m http.server 8000")
    server.signal(15)
    server.wait()
    sandbox.stop()
    point = sandbox.seek()
    assert point.read_file("/tmp/a.txt") == b"hi"
```

`run(command, *, env=None, cwd=None, stdin=None, user=None, cpus=None)` runs
argv (a list) or a shell script (a string) to its end. It sends stdin bytes, then
closes stdin; without bytes, stdin is empty. Its `CommandResult` has
`exit_code`, `stdout` and `stderr`, the last two as bytes. A nonzero code is
a result, not an error. A killing signal is reported as `128 + signal`; the
protocol does not distinguish that from a program explicitly exiting with
that code.

`user` is named as `docker exec --user` names one: a name or uid, optionally
`:group` or `:gid`, looked up in the image's `/etc/passwd` and `/etc/group`.
`HOME` and `USER` are that user's unless you supply them. An unknown user
exits 126 with the reason on stderr.

`cpus` is the most cores that the sandbox uses while the command runs, and
as many as the command sees. Omitted, it has all of the sandbox's.

A sandbox reaches the internet unless made otherwise: `network="none"`
reaches nothing, not even a resolver, and `allow=["pypi.org",
"*.github.com", "8.8.8.0/24"]` makes an allowlist: the resolver, the
internet addresses it gives those names, and those addresses. It never
reaches its runner, the runner's LAN, or link-local addresses.
`set_network(network, allow=None)` changes it while the sandbox runs; open
connections stay. A refused connection fails with "Network unreachable".

A sandbox is paused while none of its commands runs, and costs nothing
then. `keep_running=True` keeps it running, for a server or other work in
the background. `set_keep_running(on)` changes it.

`start` takes the same arguments and returns a `Command` once started.
`wait()` gives its result; `signal(number)` signals its process group.
With omitted stdin, the handle keeps stdin open: `write_stdin(bytes)`
sends pieces and `close_stdin()` closes it. Supplied stdin is sent and
closed before `start` returns. Stdin and signal success means the request
was sent; the server sends no acknowledgment. Descendants may write after
the command exits; the result contains output through the command's exit.

`write_file(path, data, *, mode=None)` and `read_file(path)` move whole
files as bytes, in pieces of any total size within the sandbox's limits.
Write mode defaults to `0o644`, subject to umask; an existing file keeps
its mode. Parent directories must exist. Writes are not atomic. A write
that fails part-way leaves the file partly written; the protocol has no
way to take it back.

Use only one writer per sandbox. Two handles writing at once can corrupt
its input; `connect(id)` learns the input length but does not lock out
another writer. A server refusal raises `DvmError` with its message. Input
flow control can wait up to 30 seconds, then refuse if the program is not
reading; the SDK passes that error on without retrying.

`stop()` is the one way to end a sandbox: it ends it, as `docker kill`
does, killing any commands still running, and waits until it has ended.
Its recording stays whole, so a stopped sandbox can be sought and
inspected like an exited one. Closing a connection stops nothing. At
scope end a sandbox that hasn't ended is stopped.

- Making a sandbox returns once its process started; one already exited
  is fine. `wait()` gives that process's exit code, including nonzero.
  A stopped sandbox raises `SandboxEndedError`; a failed sandbox raises
  `SandboxFailedError` with dvm's reason. Pending operations raise these
  errors too if the sandbox ends before answering.
- `output()` returns raw process output. For command sandboxes, `stdout`
  is the server's answer frames. For a supplied program, dvm combines
  its stdout and stderr in `stdout`; `stderr` is dvm's own diagnostics.
- `pause` and `resume` act on an active sandbox.
- `seek(at_ns=None, thread=None, event=None, watch=None)` seeks to about a
  recording time in nanoseconds, exactly to a thread's event (pass a stop's
  `thread` and `event` to seek back to it), or to the end, and returns a
  `SandboxPoint` with metadata (`ns`, `thread`, `process`,
  `operations`, `event`, `at` — `"syscall"`, `"page_fault"`, or `"arrival"`
  with `rip` — and `stats`), `step(watch=None)` (returning `None` after the
  last event), `stat(path, follow_symlinks=True)`, `list_dir(path)`,
  `read_file(path)`, and `file_changes(path)`: every change to that file
  over the whole run, as a Parquet file, a row a change (`seq`,
  `recording_ns`, `thread`, `event`, `process`, `kind` — `"write"`,
  `"resize"` or `"map_shared"` — `offset`, `size`, and a write's `data`).
  Resources are released automatically when idle and
  restored transparently if queried again.
- `branch(thread, event)` on a sandbox, or `branch()` on a point,
  makes a new sandbox with its spec that replays it to the first quiet
  moment at or after that point, then runs live, recorded. The parent may
  have ended, or on a release that records live it may still be running.
  Its run's `branchable` says whether it can be branched now. It returns
  once the branch runs live, which can take as long as the parent took
  to get there. Its
  `branched_from` says where the switch landed. A refusal raises
  `ApiError` with dvm.run's reason.
- `branch_many(thread, event, count)` on a sandbox, or
  `branch_many(count)` on a point, makes `count` such sandboxes in one
  request, all or none. A batch holds at most 64, and no more than the
  account's plan and credit admit at once. It returns at once a `Branch`
  each (`AsyncBranch` for asyncio), in the order dvm.run admitted them.
  Each runs live as soon as a runner has room for it, so there can be
  fewer runners than branches. `branch.ready()` returns its `Sandbox`
  once it runs live, whether or not its siblings started, or raises why
  it never will. Cancelling `ready()`, or garbage collecting a branch
  `ready()` never took, sends that branch a stop, which is only a best
  effort. `branch.stop()` waits until it has ended, so call it to be
  certain. The request isn't retried once it may have reached dvm.run.
  When it fails without an answer, the parent's `history()` shows whether
  it made the batch.
- `history()` returns the tree of branches a sandbox is in, as dvm.run
  gives it: its `root`, and its `nodes`, each with its `id`, its `run`
  (`None` for an ancestor that can't be selected), `branched_from`, the
  point `requested`, and `length_us`, each `None` when unknown.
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

  Use `AsyncClient.sandbox_boots(id)` to check boot history by ID.
  `AsyncClient.reboot_sandbox(id)` and
  `AsyncClient.upgrade_sandbox(id, release)` return when dvm.run accepts
  the request. The runner may need to fetch the release first. The next
  boot may still be queued when these calls return.

- `set_evaluation(label, passed, *, detail=None)` records the owner's
  verdict on an ended sandbox's task and returns its run as dvm.run gives
  it, with the verdict as `evaluation`. `AsyncClient.set_evaluation(id,
  {"label": ..., "passed": ...})` does the same by id. A new verdict
  replaces the one before. The label is one visible line of at most 64
  characters, and the optional detail at most 512 characters, tabs and
  line breaks allowed. The verdict stands apart from how the sandbox
  ended, so a run that exited 1 may pass and a stopped one may too.
  dvm.run never gives one itself, and a branch starts without its
  parent's. Whatever reads the owner's runs sees it, `history()` and
  `AsyncClient.events()` included.
- `AsyncSandbox` and `AsyncSandboxPoint` have the same methods for
  asyncio; blocking classes use those implementations.
- The address is `DVM_API_URL`, the key is `DVM_API_KEY`, else the key
  `dvm login` saved for that address; both can be given in code.

```python
point = sandbox.seek(at_ns=2_000_000_000)
with point.branch() as branch:
    print(branch.branched_from, branch.run("ls /tmp").stdout)

for branch in point.branch_many(8):
    with branch.ready() as rollout:
        print(rollout.run("python act.py").exit_code)
```

With asyncio, the branches run side by side:

```python
async def act(branch):
    async with await branch.ready() as rollout:
        return (await rollout.run("python act.py")).exit_code

point = await sandbox.seek(at_ns=2_000_000_000)
codes = await asyncio.gather(*map(act, await point.branch_many(8)))
```

An evaluated retry branches again from the same point until the tests pass.

```python
for attempt in range(1, 4):
    with point.branch() as rollout:
        rollout.run("python act.py")
        passed = rollout.run("pytest -q").exit_code == 0
        rollout.stop()
        rollout.set_evaluation(f"attempt {attempt}", passed)
    if passed:
        break
```

## Compose sessions

```python
from dvm import Sandbox

project = {
    "main": "app",
    "services": {
        "app": {"image": "alpine:3.20", "command": ["sleep", "3600"]},
        "worker": {"image": "python:3.12-slim", "command": ["sleep", "3600"]},
    },
}
with Sandbox.create("alpine:3.20", compose=project) as sandbox:
    worker = sandbox.service("worker")
    worker.write_file("/tmp/result", b"ready")
    sandbox.stop_service("app")
    print(worker.read_file("/tmp/result"))
```

A Compose session boots all services in one recorded VM. Each keeps its own
startup program, files and processes. Untargeted commands and transfers use
the selected main service. Each service handle supports `run`, `start`,
`read_file`, `write_file` and `stop`. With `AsyncSandbox`, await `service`
as well as these operations. A command that names no `user` runs as its
service's user, as `docker exec` does: the Compose `user`, else the image's
`USER`, else root. File transfers use the root command server.

`worker.stop()` sends SIGKILL to that service and waits for its processes
to exit. It is safe to repeat. An interrupted command with no exit status
raises an error. `sandbox.stop()` ends the session and all services.

## Harbor and Terminal-Bench

Install the SDK in Harbor's own environment, then select the provider:

```sh
uv tool install harbor --with dvm-run
harbor run -p <task dir> --agent oracle --env dvm.harbor:DvmEnvironment
```

Harbor is not a dependency of `dvm-run`, and there is no Harbor extra.
Only `dvm.harbor` imports Harbor; Harbor loads that module from its own
installation. The provider is tested with Harbor 0.28.0. Credentials are
the SDK's usual `DVM_API_URL`, `DVM_API_KEY`, or a saved `dvm login`.

Each environment becomes a command sandbox from its `docker_image`, with
the task's whole CPU count, memory and network policy. A command honors
Harbor's working directory, environment and user. At a command deadline,
the provider kills its process group and raises `TimeoutError`. Files use
the SDK's file operations; directories travel as tar archives, preserving
executable bits, links within the directory and empty directories. Images
must include a POSIX shell and `tar`.

The provider supports no network, public internet, and allowlists of exact
hostnames, `*.domain` names, IPv4 addresses and IPv4 networks. Harbor can
change the policy between phases through `set_network`. IPv6 is not
supported. dvm.run always excludes the runner, its LAN and link-local
addresses; existing connections survive a policy change.

Harbor chooses shared or separate grading from the task configuration.
For separate grading it moves the declared artifacts between sandboxes.
The provider names them `<task>-agent` and `<task>-grading`, cut to
dvm.run's rule for names (63 lowercase letters, digits and `-`). Harbor has
no role parameter, so the provider identifies grading by `__verifier__`
in Harbor's `session_id`. Stop stops the sandbox and waits until it has
ended, keeping it inspectable. Both values of Harbor's `delete` argument
retain the sandbox history. `sandbox_id` gives its ID.

Harbor loads one Compose file from the environment directory plus any
`--extra-docker-compose` overlays. It uses the task image for `main` by
default. Give every other service a public prebuilt image. All services
share the sandbox CPU and memory budget. Harbor can execute commands,
stop individual services and fetch files and directories from surviving
services before starting the separate grader.

Use service names on the default network, or `network_mode: service:peer`
to share loopback. Startup supports `service_started`, `service_healthy`
and `service_completed_successfully`. Healthchecks run until startup
succeeds or fails. Use `$$` for a literal dollar. Host variable expansion,
host mounts, builds, port publishing, custom networks, per-service resource
limits and extra capabilities are unsupported. GPU, TPU and Windows tasks
are unsupported. Storage uses the sandbox default.

Download published tasks with prebuilt images using Harbor.

```sh
harbor download terminal-bench/terminal-bench@latest -o tasks
```

Source checkouts can omit these image fields. To use such a checkout,
name the already published images in `task.toml`: set
`[environment].docker_image` to the release manifest's environment
`pinned_ref`, and `[verifier.environment].docker_image` to its verifier
`pinned_ref`, with `[verifier].environment_mode = "separate"`. An explicit
verifier image must already contain its tests; Harbor treats them as
bundled.

## Tinker Cookbook

For the [Harbor RL recipe](https://tinker-docs.thinkingmachines.ai/cookbook/recipes/harbor-rl/#run-without-a-harbor-server)
in direct mode, install `dvm-run` in the Cookbook environment and pass the
SDK's factory to evaluation or training. Only `dvm.tinker` imports the
Cookbook. Tested with `tinker-cookbook==0.8.5`.

```python
from dvm.tinker import create_dvm_sandbox
from tinker_cookbook.recipes.harbor_rl.eval import run_eval

results = await run_eval(config, tasks, sandbox_factory=create_dvm_sandbox)
```

Each attempt gets a fresh, recorded VM from the task's prebuilt
`[environment].docker_image`. The agent and verifier share the VM, with
guest networking disabled. For custom setup and timeouts, see the
[Tinker guide](../docs/src/content/docs/guides/tinker.mdx).

## Tests

From the repository root, the Nix shell supplies Python, pytest and uv:

```sh
nix develop -c bash -c 'cd python && pytest -q'
nix develop -c bash -c 'cd python && uv run --no-project --with harbor --with pytest --with-editable . pytest -q'
```

The first command skips integrations whose dependencies are absent. The
second runs the Harbor tests. For Tinker on Linux with CPU PyTorch, run
these commands in the Nix shell.

```sh
cd python
uv venv --python 3.12 .venv
uv pip install --python .venv/bin/python --torch-backend cpu tinker-cookbook==0.8.5 pytest -e .
.venv/bin/python -m pytest -q tests/test_tinker*.py
```

With `DVM_API_URL` and `DVM_API_KEY` set, the Tinker tests also exercise
the Cookbook's Bash tool and verifier in real sandboxes and read the
recorded reward after cleanup. They need no model credentials. With the
same variables set, run the Harbor oracle and inspection test from the
repository root.

```sh
nix develop -c bash -c 'cd python && uv run --no-project --with harbor --with pytest --with-editable . pytest -q tests/test_harbor_platform.py'
```

That test uses `tests/harbor-task`, a tiny task on `python:3.12-slim`. It
checks the oracle reward, the artifact handoff to separate grading, and
that both completed sandboxes can be sought and inspected.

## Wire format

Input bodies are raw bytes; output bodies and sandbox protocol messages
use JSON headers followed by counted raw bytes. Stdin and file writes
use payload pieces of at most 1 MiB. The SDK splits input across 64 KiB
HTTP posts and follows output pages, advancing stdout and stderr offsets
until `more` is false. See the [shared wire format](../README.md#bytes-on-the-wire).

## Controller client

`AsyncClient` exposes the dashboard operations as coroutines. Records
use the HTTP API's field names. File downloads return `bytes`.

```python
import asyncio
from contextlib import aclosing
from dvm import AsyncClient

async def main():
    client = AsyncClient()
    async with aclosing(client.events()) as events:
        async for event in events:
            if event["kind"] == "ready":
                page = await client.sandboxes()
                print([s["id"] for s in page["sandboxes"]])
                break

asyncio.run(main())
```

Use `seek`, `inspection_stops`, `step_inspection`, and `stop_stack`
for interactive replay. Pass the stop number to `file_contents`, or
`None` to read live files. API keys cannot manage keys, approve CLI
logins, start checkout, or open the billing portal.
