"""A sandbox: a session that takes commands, or one run of a supplied
program, with point-in-time inspection."""

from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Any, Mapping, Optional, Self

from dvm.connection import call, connect
from dvm.point import AsyncSandboxPoint, Output
from dvm.run_state import RunState
from dvm.sandbox_session import AsyncCommand, CommandResult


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


class _Commands:
    def __init__(self, handle) -> None:
        self._handle = handle

    async def run(
        self,
        command: list[str] | str,
        *,
        env: Optional[Mapping[str, str]] = None,
        cwd: Optional[str] = None,
        stdin: Optional[bytes] = None,
        user: Optional[str] = None,
        cpus: Optional[int] = None,
    ) -> CommandResult:
        """Runs argv, or a shell script, to its end. Stdin bytes are sent
        then closed; omitted stdin is empty. Nonzero codes are results.
        """
        handle = await self.start(
            command,
            env=env,
            cwd=cwd,
            stdin=b"" if stdin is None else stdin,
            user=user,
            cpus=cpus,
        )
        return await handle.wait()

    async def start(
        self,
        command: list[str] | str,
        *,
        env: Optional[Mapping[str, str]] = None,
        cwd: Optional[str] = None,
        stdin: Optional[bytes] = None,
        user: Optional[str] = None,
        cpus: Optional[int] = None,
    ) -> AsyncCommand:
        """Starts argv or a shell script and returns its handle. Supplied
        stdin bytes are sent then closed; otherwise the handle owns stdin.
        A user, as `docker exec --user` names one ("name", "uid", "name:group"),
        runs it as that user; omitted, it runs as a Compose service's user, as
        `docker exec` takes it, or as the account the image made for the
        sandbox's owner, and otherwise as root.
        ``cpus`` is the most cores that the sandbox uses while the command
        runs, and as many as the command sees; omitted, it has all of them.
        Commands that run at once share what they have together.
        """
        run = {"script": command} if isinstance(command, str) else {"argv": command}
        run.update(env=dict(env or {}), cwd=cwd, stdin=True, user=user, cpus=cpus)
        return AsyncCommand(await call(self._handle.start, run, data=stdin))

    async def write_file(
        self, path: str, data: bytes, *, mode: Optional[int] = None
    ) -> None:
        await call(self._handle.write_file, path, mode, data=data)

    async def read_file(self, path: str) -> bytes:
        return await call(self._handle.read_file, path)


class AsyncService(_Commands):
    """The commands and files of one service in a Compose sandbox."""

    async def stop(self) -> None:
        """Send SIGKILL to this service and wait for its processes to exit."""
        await call(self._handle.stop)


class AsyncSandbox(_Commands):
    """A sandbox, from ``await AsyncSandbox.create(image)``, or another
    process's, from ``await AsyncSandbox.connect(sandbox_id)``. With no
    command or entrypoint it takes commands. Its context stops it if it
    hasn't ended."""

    def __init__(self, handle, info) -> None:
        super().__init__(handle)
        self.id, self.spec, origin = info
        self.name: str = self.spec["name"]
        self.branched_from = BranchedFrom.of({"branched_from": origin})

    @classmethod
    async def _wrap(cls, handle):
        return cls(handle, await call(handle.info))

    @classmethod
    async def create(
        cls,
        image: str,
        *,
        command: Optional[list[str]] = None,
        compose: Optional[Mapping[str, Any]] = None,
        entrypoint: Optional[str] = None,
        cpus: Optional[int] = None,
        memory_mib: Optional[int] = None,
        seed: Optional[int] = None,
        env: Optional[Mapping[str, str]] = None,
        name: Optional[str] = None,
        product: Optional[str] = None,
        network: Optional[str] = None,
        allow: Optional[Sequence[str]] = None,
        keep_running: Optional[bool] = None,
        api_key: Optional[str] = None,
        api_url: Optional[str] = None,
    ) -> AsyncSandbox:
        """A sandbox of ``image`` (as ``docker run`` takes it), once its
        process started. Without command or entrypoint it runs the sandbox
        server and takes commands; the image's own program does not run.
        Defaults: 1 vCPU, 1024 MiB, seed 0, the image's environment, user
        and directory, and a name from the image. ``product`` is the one it
        belongs to, ``rle`` unless it's ``computer``. ``network`` is where its
        connections out may go (:meth:`set_network`): ``public`` unless
        given. With ``keep_running`` it keeps running while none of its
        commands does (:meth:`set_keep_running`), rather than being paused
        until the next one. For a prebuilt Compose project pass ``compose`` with ``main`` and
        ``services``. The main service must use ``image``. Commands default to main."""
        draft: dict[str, Any] = {"image": image}
        given = {
            "command": command,
            "compose": compose,
            "entrypoint": entrypoint,
            "cpus": cpus,
            "memory_mib": memory_mib,
            "seed": seed,
            "name": name,
            "product": product,
            "keep_running": keep_running,
        }
        draft.update(
            {field: value for field, value in given.items() if value is not None}
        )
        if env:
            draft["environment"] = [
                {"name": key, "value": value} for key, value in env.items()
            ]
        if network is not None or allow is not None:
            draft["network"] = _network(network, allow)
        return await cls._wrap(await call(connect(api_key, api_url).create, draft))

    @classmethod
    async def connect(
        cls,
        sandbox_id: int,
        *,
        api_key: Optional[str] = None,
        api_url: Optional[str] = None,
    ) -> AsyncSandbox:
        """A handle to a sandbox made elsewhere."""
        return await cls._wrap(
            await call(connect(api_key, api_url).connect, sandbox_id)
        )

    async def service(self, name: str) -> AsyncService:
        """Route commands and file transfers to one Compose service."""
        return AsyncService(await call(self._handle.service, name))

    async def stop_service(self, name: str) -> None:
        """Stop one Compose service and wait for its processes to exit."""
        await call(self._handle.stop_service, name)

    async def state(self) -> RunState:
        return RunState.from_api(await call(self._handle.state))

    async def pause(self) -> None:
        await call(self._handle.pause)

    async def resume(self) -> None:
        await call(self._handle.resume)

    async def set_network(
        self, network: str, allow: Optional[Sequence[str]] = None
    ) -> None:
        self.spec = await call(self._handle.set_network, _network(network, allow))

    async def set_keep_running(self, keep_running: bool) -> None:
        """Whether it keeps running from now on while none of its commands
        does."""
        self.spec = await call(self._handle.set_keep_running, keep_running)

    async def stop(self) -> None:
        await call(self._handle.stop)

    async def wait(self) -> int:
        return await call(self._handle.wait)

    async def output(self) -> Output:
        _, stdout, stderr = await call(self._handle.output)
        return Output(stdout, stderr)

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
        return await AsyncSandboxPoint._wrap(
            await call(self._handle.seek, target, watch or [])
        )

    async def branch(self, thread: int, event: int) -> AsyncSandbox:
        """A new sandbox, once it runs live, that replays this one to the
        first quiet moment at or after ``thread``'s ``event``, then runs
        live, recorded, with the same spec. Its :attr:`branched_from` says
        where the switch landed. This one may have ended, or, on a release
        that records live, still be running: its run says if it's
        ``branchable``."""
        return await self._wrap(await call(self._handle.branch, thread, event))

    async def branch_many(self, thread: int, event: int, count: int) -> list[AsyncBranch]:
        """``count`` new sandboxes, each as :meth:`branch` makes one, made
        together or not at all: an :class:`AsyncBranch` each, in the order
        dvm.run admitted them, once it has. Each runs live as soon as a
        runner has room for it, so one can be used before the others start."""
        return await AsyncBranch._wrap_all(
            await call(self._handle.branch_many, thread, event, count)
        )

    async def history(self) -> dict[str, Any]:
        """The tree of branches it is in, as dvm.run gives it: its ``root``
        and ``nodes``."""
        return await call(self._handle.history)

    async def boots(self) -> dict[str, Any]:
        """The boots of the machine this recording belongs to, as dvm.run
        gives them: its ``machine``, its ``current`` boot, its ``boots``
        oldest first, whether this one ``can_reboot``, and ``upgrade_to``,
        the newer release it can upgrade to, when one is offered."""
        return await call(self._handle.boots)

    async def reboot(self) -> AsyncSandbox:
        """Reboot the running session from its saved files on the same release.
        Return a new handle once the next boot is live. The previous handle
        stays on its original recording and can no longer write to it.
        Once accepted, a reboot continues even if the caller stops waiting."""
        return await self._wrap(await call(self._handle.reboot))

    async def upgrade(self, release: str) -> AsyncSandbox:
        """Reboot onto ``release``, the newer release :meth:`boots` offers as
        ``upgrade_to``, as :meth:`reboot` does. dvm.run never picks one."""
        return await self._wrap(await call(self._handle.upgrade, release))

    async def set_evaluation(
        self, label: str, passed: bool, *, detail: Optional[str] = None
    ) -> dict[str, Any]:
        """Its run, with its owner's verdict on its task in place of any
        before: whether it ``passed``, by ``label``, and why, if ``detail``
        says. It must have ended. dvm.run never evaluates one itself, and a
        branch starts without its parent's evaluation."""
        evaluation = {"label": label, "passed": passed, "detail": detail}
        return await call(self._handle.set_evaluation, evaluation)

    async def close(self) -> None:
        """Release the handle without stopping the sandbox."""
        self._handle = None

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(self, *_: object) -> None:
        try:
            if (await self.state()).is_active:
                await self.stop()
        finally:
            await self.close()


class AsyncBranch:
    """One of :meth:`AsyncSandbox.branch_many`'s sandboxes, until it runs
    live. One that :meth:`ready` never takes is stopped by :meth:`stop`, or
    once it's garbage collected."""

    def __init__(self, handle, sandbox_id: int) -> None:
        self._handle = handle
        self.id = sandbox_id

    @classmethod
    async def _wrap_all(cls, handles) -> list[AsyncBranch]:
        return [cls(handle, await call(handle.info)) for handle in handles]

    async def ready(self) -> AsyncSandbox:
        """The sandbox once it runs live, as :meth:`AsyncSandbox.branch`
        returns one, or why it never will. It takes the branch: cancelling
        it, or a failure, stops it."""
        return await AsyncSandbox._wrap(await call(self._handle.ready))

    async def stop(self) -> None:
        """Stops it, unless :meth:`ready` took it, and waits until it has
        ended."""
        await call(self._handle.stop)


def _network(network: Optional[str], allow: Optional[Sequence[str]]) -> dict[str, Any]:
    """The API's network: ``allow`` alone makes an allowlist."""
    mode = network if network is not None else "allowlist"
    if mode == "allowlist":
        return {"mode": mode, "allow": list(allow or [])}
    if allow is not None:
        raise ValueError(f"allow is for an allowlist, not the network {mode!r}")
    return {"mode": mode}
