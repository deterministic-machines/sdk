"""A sandbox: a session that takes commands, or one run of a supplied
program, with point-in-time inspection."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Any, Awaitable, Mapping, Optional, TypeVar

from dvm.connection import Connection
from dvm.errors import ConflictError, DvmError, SandboxEndedError, SandboxFailedError
from dvm.point import AsyncSandboxPoint, Output, read_output, seek_point
from dvm.run_state import RunState
from dvm.sandbox_session import AsyncCommand, CommandResult, SandboxSession

T = TypeVar("T")


@dataclass(frozen=True)
class BranchedFrom:
    """The sandbox one was branched from, and the point of its recording the
    branch replayed to: the one asked for until the switch to live lands,
    then where it landed, at or after it, and when (``recording_ns``)."""

    sandbox: int
    thread: int
    event: int
    recording_ns: Optional[int]

    @classmethod
    def of(cls, sandbox: Mapping[str, Any]) -> Optional[BranchedFrom]:
        payload = sandbox.get("branched_from")
        if payload is None:
            return None
        recording_ns = payload.get("recording_ns")
        return cls(
            sandbox=int(payload["sandbox"]),
            thread=int(payload["thread"]),
            event=int(payload["event"]),
            recording_ns=int(recording_ns) if recording_ns is not None else None,
        )


class AsyncSandbox:
    """A sandbox, from ``await AsyncSandbox.create(image)``, or another
    process's, from ``await AsyncSandbox.connect(sandbox_id)``. With no
    command or entrypoint it takes commands. Its context stops it if it
    hasn't ended."""

    def __init__(
        self, connection: Connection, sandbox: Mapping[str, Any],
        *, input_offset: Optional[int] = None,
    ) -> None:
        self._connection = connection
        self.id: int = sandbox["id"]
        self._path = f"/sandboxes/{self.id}"
        self.spec: dict[str, Any] = dict(sandbox["spec"])
        self.name: str = self.spec["name"]
        self.branched_from = BranchedFrom.of(sandbox)
        self._takes_commands = (
            not self.spec.get("command") and self.spec.get("entrypoint") is None
        )
        self._session: Optional[SandboxSession] = None
        self._input_offset = input_offset

    @classmethod
    async def create(
        cls,
        image: str,
        *,
        command: Optional[list[str]] = None,
        entrypoint: Optional[str] = None,
        cpus: Optional[int] = None,
        memory_mib: Optional[int] = None,
        seed: Optional[int] = None,
        env: Optional[Mapping[str, str]] = None,
        name: Optional[str] = None,
        network: Optional[str] = None,
        allow: Optional[Sequence[str]] = None,
        api_key: Optional[str] = None,
        api_url: Optional[str] = None,
    ) -> AsyncSandbox:
        """A sandbox of ``image`` (as ``docker run`` takes it), once its
        process started. Without command or entrypoint it runs the sandbox
        server and takes commands; the image's own program does not run.
        Defaults: 1 vCPU, 1024 MiB, seed 0, the image's environment, user
        and directory, and a name from the image. ``network`` is where its
        connections out may go (:meth:`set_network`): ``public`` unless
        given."""
        draft: dict[str, Any] = {"image": image}
        given = {
            "command": command,
            "entrypoint": entrypoint,
            "cpus": cpus,
            "memory_mib": memory_mib,
            "seed": seed,
            "name": name,
        }
        draft.update({field: value for field, value in given.items() if value is not None})
        if env:
            draft["environment"] = [{"name": key, "value": value} for key, value in env.items()]
        if network is not None or allow is not None:
            draft["network"] = _network(network, allow)
        return await cls._started(Connection(api_key, api_url), "/sandboxes", draft, input_offset=0)

    @classmethod
    async def connect(
        cls,
        sandbox_id: int,
        *,
        api_key: Optional[str] = None,
        api_url: Optional[str] = None,
    ) -> AsyncSandbox:
        """A handle to a sandbox made elsewhere."""
        connection = Connection(api_key, api_url)
        try:
            return cls(connection, await connection.json("GET", f"/sandboxes/{sandbox_id}"))
        except BaseException:
            await connection.close()
            raise

    async def state(self) -> RunState:
        """Where it is: ``queued``, ``running``, ``paused``, ``exited``, ``stopped``, ``failed``."""
        sandbox = await self._connection.json("GET", self._path)
        return RunState.from_api(sandbox["run"]["state"])

    async def pause(self) -> None:
        await self._while_live(self._connection.json("POST", f"{self._path}/pause"))

    async def resume(self) -> None:
        await self._while_live(self._connection.json("POST", f"{self._path}/resume"))

    async def set_network(self, network: str, allow: Optional[Sequence[str]] = None) -> None:
        """Where its connections out may go from now on; those open stay.
        ``public``: the internet, none of its runner's own or LAN addresses.
        ``none``: nothing, not even a resolver. ``allowlist``: the resolver
        and each of ``allow``, a name (``pypi.org``), its subdomains
        (``*.github.com``), an IPv4 address or network (``8.8.8.0/24``) on the
        internet: never its runner, the runner's LAN, or link-local addresses."""
        body = _network(network, allow)
        updated = await self._while_live(
            self._connection.json("PUT", f"{self._path}/network", body=body)
        )
        if updated and "spec" in updated:
            self.spec = dict(updated["spec"])

    async def stop(self) -> None:
        """Ends it, as ``docker kill`` does, and waits until it has ended. Its
        recording stays whole: it can be sought and inspected like an exited
        one. One that already ended stays as it is."""
        try:
            await self._connection.json("POST", f"{self._path}/stop", idempotent=True)
        except ConflictError:
            if (await self.state()).is_active:
                raise

    async def wait(self) -> int:
        """The program's exit code; stopped and failed runs raise their error."""
        sandbox = await self._connection.json("GET", self._path)
        while True:
            run = sandbox["run"]
            state = RunState.from_api(run["state"])
            if state.kind == "exited":
                return state.exit_code
            if not state.is_active:
                raise _ended_error(self.id, state)
            sandbox = await self._connection.json(
                "GET", self._path, params={"newer_than": run["version"]}
            )

    async def run(
        self, command: list[str] | str, *, env: Optional[Mapping[str, str]] = None,
        cwd: Optional[str] = None, stdin: Optional[bytes] = None,
        user: Optional[str] = None,
    ) -> CommandResult:
        """Runs argv, or a shell script, to its end. Stdin bytes are sent
        then closed; omitted stdin is empty. Nonzero codes are results.
        """
        handle = await self.start(
            command, env=env, cwd=cwd, stdin=b"" if stdin is None else stdin, user=user,
        )
        return await handle.wait()

    async def start(
        self, command: list[str] | str, *, env: Optional[Mapping[str, str]] = None,
        cwd: Optional[str] = None, stdin: Optional[bytes] = None,
        user: Optional[str] = None,
    ) -> AsyncCommand:
        """Starts argv or a shell script and returns its handle. Supplied
        stdin bytes are sent then closed; otherwise the handle owns stdin.
        A user, as `docker exec --user` names one ("name", "uid", "name:group"),
        runs it as that user; omitted, it runs as the sandbox server's user.
        """
        return await self._command_session().start(
            command, env=env, cwd=cwd, stdin=stdin, user=user,
        )

    async def write_file(self, path: str, data: bytes, *, mode: Optional[int] = None) -> None:
        """Writes a whole file in pieces; mode defaults to 0o644, subject
        to umask. Parent directories must exist; writes are not atomic.
        """
        await self._command_session().write_file(path, data, mode)

    async def read_file(self, path: str) -> bytes:
        """Reads a whole regular file as bytes, in protocol pieces."""
        return await self._command_session().read_file(path)

    def _command_session(self) -> SandboxSession:
        if not self._takes_commands:
            raise DvmError("this sandbox runs a supplied program and does not take commands")
        if self._session is None:
            self._session = SandboxSession(
                self._connection, self.id, self.wait, self._input_offset, self._ended_error,
            )
        return self._session

    async def output(self) -> Output:
        """What process 1 wrote so far. For a sandbox that takes commands,
        stdout is the server's raw answer frames, not command output.
        """
        return await read_output(self._connection, f"{self._path}/output")

    async def seek(
        self,
        *,
        at_ns: Optional[int] = None,
        thread: Optional[int] = None,
        event: Optional[int] = None,
        watch: Optional[Sequence[Any]] = None,
    ) -> AsyncSandboxPoint:
        if at_ns is not None and (thread is not None or event is not None):
            raise ValueError("pass at_ns or thread and event, not both")
        if (thread is None) != (event is None):
            raise ValueError("thread and event must be passed together")
        if at_ns is not None:
            target: dict[str, Any] = {"kind": "at_ns", "ns": at_ns}
        elif thread is not None and event is not None:
            target = {"kind": "event", "thread": thread, "event": event}
        else:
            target = {"kind": "end"}
        return await seek_point(self._connection, self.id, target, watch, self.branch)

    async def branch(self, thread: int, event: int) -> AsyncSandbox:
        """A new sandbox, once it runs live, that replays this ended one to
        the first quiet moment at or after ``thread``'s ``event``, then runs
        live, recorded, with the same spec. Its :attr:`branched_from` says
        where the switch landed."""
        return await AsyncSandbox._started(
            self._connection.another(), f"{self._path}/branch",
            {"thread": thread, "event": event}, input_offset=None,
        )

    async def close(self) -> None:
        """Closes its connection; the sandbox goes on."""
        if self._session is not None:
            await self._session.close()
        await self._connection.close()

    async def __aenter__(self) -> AsyncSandbox:
        return self

    async def __aexit__(self, *_: object) -> None:
        try:
            if (await self.state()).is_active:
                await self.stop()
        finally:
            await self.close()

    @classmethod
    async def _started(
        cls, connection: Connection, path: str, body: Mapping[str, Any],
        *, input_offset: Optional[int],
    ) -> AsyncSandbox:
        try:
            created = await connection.json("POST", path, body=body)
            sandbox = cls(connection, created, input_offset=input_offset)
            await sandbox._wait_until_live()
        except BaseException:
            await connection.close()
            raise
        return sandbox

    async def _wait_until_live(self) -> None:
        """Once its process runs, and a branch's past the switch to live,
        which it refuses input until."""
        sandbox = await self._connection.json("GET", self._path)
        while True:
            run = sandbox["run"]
            state = RunState.from_api(run["state"])
            self.branched_from = BranchedFrom.of(sandbox)
            live = self.branched_from is None or self.branched_from.recording_ns is not None
            if live and state.kind in ("running", "paused", "exited"):
                return
            if not state.is_active:
                raise _ended_error(self.id, state)
            sandbox = await self._connection.json(
                "GET", self._path, params={"newer_than": run["version"]}
            )

    async def _while_live(self, call: Awaitable[T]) -> T:
        """The call's answer; if it's refused because the sandbox ended,
        that the sandbox ended, and how."""
        try:
            return await call
        except ConflictError as refused:
            ended = await self._ended_error()
            if ended is None:
                raise
            raise ended from refused

    async def _ended_error(self) -> Optional[SandboxEndedError]:
        """What a call to it raises if it has ended; None if it hasn't."""
        state = await self.state()
        return None if state.is_active else _ended_error(self.id, state)


def _ended_error(sandbox_id: int, state: RunState) -> SandboxEndedError:
    if state.kind == "failed":
        return SandboxFailedError(sandbox_id, state)
    return SandboxEndedError(sandbox_id, state)


def _network(network: Optional[str], allow: Optional[Sequence[str]]) -> dict[str, Any]:
    """The API's network: ``allow`` alone makes an allowlist."""
    mode = network if network is not None else "allowlist"
    if mode == "allowlist":
        return {"mode": mode, "allow": list(allow or [])}
    if allow is not None:
        raise ValueError(f"allow is for an allowlist, not the network {mode!r}")
    return {"mode": mode}
