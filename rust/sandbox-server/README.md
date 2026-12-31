# sandbox-server

`sandbox-server` is an ordinary, single-threaded Linux program, used to run
commands, move their bytes, signal their process groups, and read and
write files. One epoll loop watches stdin, command pipes and a signalfd.
DVM records the session through the server's standard input.

## Compose sessions

In a single-image sandbox the server is PID 1. For a Compose project
DVM starts a private supervisor with `--services MAIN [PEER ...]` and a
root command server with `--channel [USER]` inside each service. The
application's entrypoint keeps PID 1 there. USER is the service's user as
`docker exec` takes it: its Compose `user`, else its image's `USER`. A
command without `user` runs as USER, resolved at each run as `user` is, or
as root when DVM gives none. File transfers run as root.

Add `service` to select a target. New requests default to main. Request ids
increase across the whole session. Stdin, signals and later write chunks
stay with the original service, even if they omit the field.

```jsonl
{"id":1,"service":"db","run":{"argv":["cat","/tmp/result"]}}
{"id":2,"service":"web","stop":{}}
```

A stop sends SIGKILL to the target's PID 1. The supervisor drains replies,
reports `aborted` for commands that started and lost their channel, then
answers the stop with `end` after the namespace has shut down. An `error`
on a running command's stdin or signal leaves the command active. Repeating
a stop succeeds. When any service exits, including main, that service
becomes unavailable and its peers remain usable.

Each service has its own pipes. A root application can access its own
channel's descriptors via `/proc`. The supervisor accepts answers only for
the sending service's active requests and handles stops itself. Treat
command results and file contents as data from that service.

## Frames

Each request and answer is a frame: one JSON object followed by LF, then
exactly the number of raw bytes named by its top-level `bytes` field.
`bytes` is omitted for an empty payload. The JSON header, excluding LF,
is at most 64 KiB, and a payload is at most 16 MiB. Only frames are written
to stdout; stderr stays empty. There is no terminal.

A malformed header gets one error and decoding continues after that
frame, including any counted payload. A header or payload over its limit
gets an error and ends the requests, like EOF. An incomplete frame at EOF
gets an error.

Stdout stays blocking. Answers from one pass of the loop are buffered
together and written at the end of that pass. A slow reader slows the
server. A client must read answers while it writes requests; otherwise
both sides can stop waiting for each other.

The types are exported from `dvm-api`: `SandboxRequest`,
`SandboxRequestAction`, `SandboxRun`, `SandboxProgram`, `SandboxStdin`,
`SandboxWrite`, `SandboxRead`, `SandboxAnswer`, `SandboxAnswerKind`,
`SandboxStarted`, and `SandboxExited`. Their TypeScript is included by
`dvm_api::export_typescript`, like the controller types. `encode_frame`
and `FrameDecoder` in `dvm-api` encode and split their frames.

Every request has an unsigned 64-bit integer `id`. JavaScript callers
should choose safe integers. A run, read, or first write piece must have
an id greater than every previously started operation's id. The first
id may be zero and gaps are allowed. An accepted start consumes its id
even if the operation fails. A lower or equal id gets an error naming
the last started id. The server keeps only that last id. Pieces of an
open write share its id; stdin and signals refer to a command's id.
Unknown fields, multiple operations in a frame, and multiple program
choices are errors. A bad request gets an `error` and
the server continues. The error includes its id when it can be recovered
from a valid JSON object, otherwise it has no id.
An error without an id also aborts every open write, each with an error
under its own id: the lost frame may have contained a piece of any write.
A later piece cannot complete an aborted write. Command stdin has the
same risk: after an error without an id, a client cannot tell which
request was lost or whether it contained stdin bytes.

## Requests

`run` starts either a nonempty `argv` (with a nonempty program name) or
a `script`, exactly one. Optional `env` adds or replaces environment
variables in the server's own environment. Optional `cwd` selects the
command's directory; a relative directory starts from the server's
directory. `stdin` defaults to false. Environment names must be nonempty
and contain neither `=` nor NUL; arguments, values and paths cannot
contain NUL.

```json
{"id":1,"run":{"argv":["ls","-l"],"env":{"A":"1"},"cwd":"/repo","stdin":true}}
```

At startup the server selects `/bin/bash -lc` if `/bin/bash` exists,
otherwise `/bin/sh -c` if `/bin/sh` exists, and keeps that choice. With
neither shell a script gets an error; argv commands can still run.

```json
{"id":2,"run":{"script":"ls -l | wc -l"}}
```

Optional `user` runs the command as another user, named as
`docker exec --user` names one: a name or uid, optionally `:group` or
`:gid`. Names are looked up in `/etc/passwd` and `/etc/group`, read as
files at each run, without NSS. A uid not in `/etc/passwd` gets group 0
and home `/`. The command's groups are its group and every group that
lists the user by name. `HOME`, and `USER` for a named user, are the
user's unless `env` sets them. Without `user` the command runs as the
channel's USER or the account (below), if there is one, otherwise as the
server's own user.
Switching needs the server to run as root (dvm.run starts it with
`--user 0:0`); otherwise only the server's own user works.
An unknown user or group, or a failed switch, still starts the command,
which writes the reason to stderr and exits 126.

```json
{"id":3,"run":{"argv":["id"],"user":"nobody"}}
```

Optional `cpus` is the most cores that the sandbox uses while the command
runs. dvm.run holds the machine to it; the server only has the command see
that many, at most those that the server sees itself.

```json
{"id":4,"run":{"argv":["nproc"],"cpus":2}}
```

## Accounts

`sandbox-server --account LOGIN`, which dvm.run gives each single-image
sandbox that takes commands its owner's GitHub login, lets the image give
the person an account of its own. Before it serves, the server runs the
image's `/usr/local/sbin/dvm-account LOGIN`, if it exists, as its own
user, with stdin `/dev/null`. The hook makes the account as the image
sees fit, and prints its user name and a newline. That user must be in
`/etc/passwd`. A hook that fails, or prints anything else, ends the
server with an error, its stderr in it. Without the hook nothing changes.

The server then works in the account's home, where a command without
`cwd` starts. A command without `user` runs as the account, and file
transfers act as it: the server takes its groups and file system ids
around each open, so a written file is the account's, and a path the
account can't reach gets EACCES. `--rebootable` and its options come before
`--account`. A Compose channel has no account; its file transfers run as
root.

The command inherits the server's environment with the additions and
uses that environment's `PATH` to find its program. With no `PATH` it
searches `/bin:/usr/bin`. Empty PATH components refer to the command's
directory. A name containing `/` is used directly. Executable loading
errors produce child stderr and exit 127 for a missing program or 126
for other errors. The server does not interpret an executable text file
that lacks a shebang: an `execve` format error exits 126.

The child has its own process group, an empty signal mask and default
signal dispositions. Its fd 0 is a blocking pipe reader if `stdin` was
true, otherwise `/dev/null`; fds 1 and 2 are separate blocking pipe
writers. Every other descriptor is closed before exec.

`stdin` supplies its bytes in the frame payload; `close` defaults to
false. Bytes are queued and sent without waiting for the command to read. A close takes effect after those bytes are sent.
Further input while a close is pending is refused. Input to an already
closed or absent stdin pipe is ignored. Reaping the command closes its
stdin and discards any unsent bytes. For an id up to the last started id
with no live command, input does nothing; a larger id is an error.

```text
{"id":1,"stdin":{"close":true},"bytes":2}
hi
```

Here and below, the payload `hi` has two bytes, with no trailing LF.

`signal` sends a number from 1 through 64 to the command's entire process
group. Other numbers always get an error, regardless of the id's state.
An exited command, or an id up to the last started id with no
live command, is ignored; a larger id is an error. Under dvm a handled
signal reaches a command computing without syscalls only at its next
syscall; a signal whose default ends the process lands at once.
Successful stdin and signal requests have no acknowledgment.

```json
{"id":1,"signal":15}
```

`write` supplies a piece of a file. The first piece opens with
`O_CREAT | O_TRUNC`; `mode` defaults to decimal 420 (octal 0644), subject
to the process's umask. An existing file keeps its mode. Later pieces
must use the same path; their mode is ignored. `last` defaults to false.
On last the file closes and `written` is sent. The first file error
closes the write and sends an error; its id stays consumed. No parent
directory is created. Writes are not atomic or rolled back on error.
A piece without an open write must start a new operation with a larger
id; a piece using an old id gets an error naming the last started id.

```text
{"id":3,"write":{"path":"/repo/a","mode":420,"last":true},"bytes":2}
hi
```

`read` opens a regular file and streams its bytes. A directory produces
EISDIR, a different nonregular file EINVAL, and a missing file ENOENT.
The server follows symlinks and checks the type before opening, then
checks the opened file again in case the path changed. File errors
include the OS error number; their prose is not a stable identifier.
Paths for reads and writes are relative to the server's directory
unless absolute.

```json
{"id":4,"read":{"path":"/repo/a"}}
```

## Answers and order

`started` is sent first for a command, with its process id and the argv
passed to exec (the shell and its arguments for a script).

```json
{"id":1,"started":{"pid":7,"argv":["ls","-l"]}}
```

`stdout` and `stderr` mark separate chunks of raw payload bytes. Chunk
boundaries have no meaning. There is no order promised between the two
streams or between different ids; each stream preserves byte order.

```text
{"id":1,"stdout":true,"bytes":2}
hi
```

```text
{"id":1,"stderr":true,"bytes":2}
hi
```

`exited` is sent when the command's process is reaped, after every byte
that process wrote. Its code is the exit code, or 128 plus the killing
signal. Descendants can keep the pipes open and write under the same id
after `exited`; the server continues reading until the pipes end. There
is no separate pipe-end answer. Multiple commands run concurrently.
The server forgets a command once it is reaped and both pipes end.

```json
{"id":1,"exited":{"code":0}}
```

`written` acknowledges the last piece of a successful write.

```json
{"id":3,"written":true}
```

`data` marks successive payloads of at most 256 KiB of file bytes; `end` closes a successful read,
including an empty file. A failed read gets an error instead of end.

```text
{"id":4,"data":true,"bytes":2}
hi
```

```json
{"id":4,"end":true}
```

`error` refuses a request or ends a failed file operation. Already
written bytes remain. It is not a command exit notification.

```json
{"id":3,"error":"No such file or directory (os error 2)"}
```

```json
{"error":"a frame's header is longer than 65536 bytes"}
```

## Lifetime

Without `--rebootable` (below), EOF on the server's stdin ends the
requests, not the server: it stops
reading stdin, and its commands keep running and answering, file reads
finish. Only the host ends it. SIGTERM or SIGINT sends SIGKILL to every
tracked command's process group and to each command process not yet
reaped, and exits 0 without waiting for any process. Closing stdout's
reader also stops the server. During the
session it reaps orphaned descendants as process 1, or as a child
subreaper on the host. Under dvm, exiting PID 1 ends its
namespace. The Compose supervisor's exit ends the whole run. On the host,
an orphan that left the tracked groups outlives the server, and whoever
inherits the killed processes reaps them.

### Rebootable sessions

Started as `sandbox-server --rebootable`, a single-image server also ends
at EOF on its stdin, so that DVM can save the files its commands leave.
dvm.run starts it so only for a session it can reboot, and gives it EOF
only when a reboot was asked for; no request stops it. At EOF a frame cut
short gets its usual error, and every unfinished write an error under its
own id. File reads in progress finish. Every command's process group, and
each command process not yet reaped, gets SIGTERM. Commands keep
answering until they are reaped and their pipes end. After a grace of
10 seconds on the monotonic clock, which under dvm is the guest's own,
recorded time, whatever is left gets SIGKILL, and the server stops waiting
for pipes that a process outside the commands' groups holds open. Once
every command is reaped it flushes its answers and exits 0. `--rebootable
--grace-ms MS` sets another grace. Top-level and named `stop` requests
are answered as without the option, and SIGTERM, SIGINT and a closed
stdout end it as before.

The server uses fork, execve, wait4, kill, pipes, epoll, signalfd, and
ordinary file syscalls. At reap it snapshots unread pipe bytes with
FIONREAD so a descendant continually writing cannot postpone `exited`.
It closes child descriptors up to the highest fd in `/proc/self/fd`,
falling back to the descriptor limit when proc is unavailable. It uses
no async runtime or worker threads.

## Build and tests

From the repository root, build a single static x86-64 musl executable:

```sh
nix build .#sandbox-server
file result/bin/sandbox-server
```

That executable needs no libc or dynamic loader in the image. A scratch
image can run argv programs it contains; scripts need one of the shells
above, and disabled command stdin needs `/dev/null`.

Build tests separately from running them:

```sh
nix develop -c cargo test --manifest-path rust/Cargo.toml --all-features --no-run
nix develop -c timeout -k 5 120 cargo test --manifest-path rust/Cargo.toml --locked --all-features
```

Host tests launch the built server through pipes and check protocol
ordering. The five ignored tests require KVM, `alpine:3.20`,
`python:3.12-slim`, `apache/kafka-native:4.3.1` and DVM interface 15 or
later, from a DVM that gives each channel its service's user.

```sh
DVM=/path/to/dvm SANDBOX_SERVER="$PWD/result/bin/sandbox-server" \
  nix develop -c timeout -k 5 120 cargo test --manifest-path rust/Cargo.toml \
  --locked -p sandbox-server --test dvm -- --ignored --test-threads=1
```

Each test records a session on two vCPUs, removes the server and project
inputs, then replays on one vCPU and compares protocol bytes and exit
status. The single-image case covers signals, detached descendants and
user selection. The Compose case checks isolation, literal environment
values, stopping main during a command, and continued access to a peer.
The users case checks each service's default user and a run's own. The
account case gives alpine a hook that adds the account, and checks its
commands and its written and refused files. The
rebootable case closes stdin with a command that handles SIGTERM and one
that ignores it, and checks the grace and exit replay too.
