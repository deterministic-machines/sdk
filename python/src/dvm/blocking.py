"""The blocking API: the async one, each call run to its end on an event
loop of the SDK's own, in a thread, so that it works from any code, an
event loop's too."""

from __future__ import annotations

import asyncio
import os
import threading
from collections.abc import Sequence
from typing import Any, Coroutine, Mapping, Optional, TypeVar

from dvm.point import (
    AsyncSandboxPoint,
    DirEntry,
    FileStat,
    Output,
    StopEvent,
)
from dvm.run_state import RunState
from dvm.sandbox import AsyncBranch, AsyncSandbox, AsyncService, BranchedFrom
from dvm.sandbox_session import AsyncCommand, CommandResult

T = TypeVar("T")


class _EventLoopThread:
    """An event loop running in a daemon thread, started at its first call."""

    def __init__(self) -> None:
        self._loop: Optional[asyncio.AbstractEventLoop] = None
        self._starting = threading.Lock()

    def run(self, coroutine: Coroutine[Any, Any, T]) -> T:
        future = asyncio.run_coroutine_threadsafe(coroutine, self._started())
        try:
            return future.result()
        except BaseException:
            # A KeyboardInterrupt here leaves the call running in the loop.
            future.cancel()
            raise

    def _started(self) -> asyncio.AbstractEventLoop:
        with self._starting:
            if self._loop is None:
                loop = asyncio.new_event_loop()
                threading.Thread(target=loop.run_forever, name="dvm", daemon=True).start()
                self._loop = loop
            return self._loop


# One loop for the process: every connection lives on the loop it was made
# on, and a thread each would outlive each sandbox not closed.
_thread = _EventLoopThread()
_run = _thread.run
if hasattr(os, "register_at_fork"):  # Windows can't fork.
    # The child has no such thread, and may find the lock held.
    os.register_at_fork(after_in_child=_thread.__init__)


class _Commands:
    _sandbox: AsyncSandbox | AsyncService

    def run(
        self, command: list[str] | str, *, env: Optional[Mapping[str, str]] = None,
        cwd: Optional[str] = None, stdin: Optional[bytes] = None,
        user: Optional[str] = None, cpus: Optional[int] = None,
    ) -> CommandResult:
        """Runs argv or a script to its end, with stdin sent then closed."""
        return _run(self._sandbox.run(
            command, env=env, cwd=cwd, stdin=stdin, user=user, cpus=cpus,
        ))

    def start(
        self, command: list[str] | str, *, env: Optional[Mapping[str, str]] = None,
        cwd: Optional[str] = None, stdin: Optional[bytes] = None,
        user: Optional[str] = None, cpus: Optional[int] = None,
    ) -> Command:
        """Starts a command; omitted stdin stays open for the handle."""
        return Command(_run(
            self._sandbox.start(
                command, env=env, cwd=cwd, stdin=stdin, user=user, cpus=cpus,
            )
        ))

    def write_file(self, path: str, data: bytes, *, mode: Optional[int] = None) -> None:
        _run(self._sandbox.write_file(path, data, mode=mode))

    def read_file(self, path: str) -> bytes:
        return _run(self._sandbox.read_file(path))


class Service(_Commands):
    """The commands and files of one service in a Compose sandbox."""

    def __init__(self, service: AsyncService) -> None:
        self._sandbox = service

    def stop(self) -> None:
        """Send SIGKILL to this service and wait for its processes to exit."""
        _run(self._sandbox.stop())


class Sandbox(_Commands):
    """A sandbox, from ``Sandbox.create(image)``, or another process's,
    from ``Sandbox.connect(sandbox_id)``. With no command or entrypoint it
    takes commands. Its context stops it if it hasn't ended."""

    def __init__(self, sandbox: AsyncSandbox) -> None:
        self._sandbox = sandbox
        self.id = sandbox.id
        self.name = sandbox.name

    @property
    def spec(self) -> dict[str, Any]:
        return self._sandbox.spec

    @property
    def branched_from(self) -> Optional[BranchedFrom]:
        return self._sandbox.branched_from

    @classmethod
    def create(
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
    ) -> Sandbox:
        """A sandbox of ``image``, once it's running (:meth:`AsyncSandbox.create`)."""
        return cls(
            _run(
                AsyncSandbox.create(
                    image,
                    command=command,
                    compose=compose,
                    entrypoint=entrypoint,
                    cpus=cpus,
                    memory_mib=memory_mib,
                    seed=seed,
                    env=env,
                    name=name,
                    product=product,
                    network=network,
                    allow=allow,
                    keep_running=keep_running,
                    api_key=api_key,
                    api_url=api_url,
                )
            )
        )

    @classmethod
    def connect(
        cls,
        sandbox_id: int,
        *,
        api_key: Optional[str] = None,
        api_url: Optional[str] = None,
    ) -> Sandbox:
        return cls(_run(AsyncSandbox.connect(sandbox_id, api_key=api_key, api_url=api_url)))

    def service(self, name: str) -> Service:
        """Route commands and file transfers to a Compose service in this sandbox."""
        return Service(_run(self._sandbox.service(name)))

    def stop_service(self, name: str) -> None:
        """Stop one Compose service and wait for its processes to exit."""
        _run(self._sandbox.stop_service(name))

    def state(self) -> RunState:
        return _run(self._sandbox.state())

    def pause(self) -> None:
        _run(self._sandbox.pause())

    def set_network(self, network: str, allow: Optional[Sequence[str]] = None) -> None:
        """:meth:`AsyncSandbox.set_network`."""
        _run(self._sandbox.set_network(network, allow))

    def set_keep_running(self, keep_running: bool) -> None:
        """:meth:`AsyncSandbox.set_keep_running`."""
        _run(self._sandbox.set_keep_running(keep_running))

    def resume(self) -> None:
        _run(self._sandbox.resume())

    def stop(self) -> None:
        """:meth:`AsyncSandbox.stop`."""
        _run(self._sandbox.stop())

    def wait(self) -> int:
        return _run(self._sandbox.wait())

    def output(self) -> Output:
        """Raw process output: server answer frames for a command sandbox."""
        return _run(self._sandbox.output())

    def seek(
        self,
        *,
        at_ns: Optional[int] = None,
        thread: Optional[int] = None,
        event: Optional[int] = None,
        watch: Optional[Sequence[Any]] = None,
    ) -> SandboxPoint:
        return SandboxPoint(
            _run(
                self._sandbox.seek(
                    at_ns=at_ns, thread=thread, event=event, watch=watch
                )
            )
        )

    def branch(self, thread: int, event: int) -> Sandbox:
        """:meth:`AsyncSandbox.branch`."""
        return Sandbox(_run(self._sandbox.branch(thread, event)))

    def branch_many(self, thread: int, event: int, count: int) -> list[Branch]:
        """:meth:`AsyncSandbox.branch_many`."""
        return [Branch(branch) for branch in _run(self._sandbox.branch_many(thread, event, count))]

    def history(self) -> dict[str, Any]:
        """:meth:`AsyncSandbox.history`."""
        return _run(self._sandbox.history())

    def boots(self) -> dict[str, Any]:
        """:meth:`AsyncSandbox.boots`."""
        return _run(self._sandbox.boots())

    def reboot(self) -> Sandbox:
        """:meth:`AsyncSandbox.reboot`."""
        return Sandbox(_run(self._sandbox.reboot()))

    def upgrade(self, release: str) -> Sandbox:
        """:meth:`AsyncSandbox.upgrade`."""
        return Sandbox(_run(self._sandbox.upgrade(release)))

    def set_evaluation(
        self, label: str, passed: bool, *, detail: Optional[str] = None
    ) -> dict[str, Any]:
        """:meth:`AsyncSandbox.set_evaluation`."""
        return _run(self._sandbox.set_evaluation(label, passed, detail=detail))

    def close(self) -> None:
        _run(self._sandbox.close())

    def __enter__(self) -> Sandbox:
        return self

    def __exit__(self, *_: object) -> None:
        _run(self._sandbox.__aexit__())


class SandboxPoint:
    """One point in a sandbox's execution history (:class:`AsyncSandboxPoint`)."""

    def __init__(self, point: AsyncSandboxPoint) -> None:
        self._point = point
        self.sandbox_id = point.sandbox_id

    @property
    def thread(self) -> int:
        return self._point.thread

    @property
    def process(self) -> int:
        return self._point.process

    @property
    def operations(self) -> int:
        return self._point.operations

    @property
    def event(self) -> int:
        return self._point.event

    @property
    def ns(self) -> Optional[int]:
        return self._point.ns

    @property
    def at(self) -> StopEvent:
        return self._point.at

    @property
    def stats(self) -> dict[str, int]:
        return self._point.stats

    def step(self, *, watch: Optional[Sequence[Any]] = None) -> Optional[SandboxPoint]:
        next_point = _run(self._point.step(watch=watch))
        return SandboxPoint(next_point) if next_point is not None else None

    def branch(self) -> Sandbox:
        """:meth:`Sandbox.branch` at this point."""
        return Sandbox(_run(self._point.branch()))

    def branch_many(self, count: int) -> list[Branch]:
        """:meth:`Sandbox.branch_many` at this point."""
        return [Branch(branch) for branch in _run(self._point.branch_many(count))]

    def read_file(self, path: str) -> bytes:
        return _run(self._point.read_file(path))

    def file_changes(self, path: str) -> bytes:
        """:meth:`AsyncSandboxPoint.file_changes`."""
        return _run(self._point.file_changes(path))

    def list_dir(self, path: str) -> list[DirEntry]:
        return _run(self._point.list_dir(path))

    def stat(self, path: str, *, follow_symlinks: bool = True) -> FileStat:
        return _run(self._point.stat(path, follow_symlinks=follow_symlinks))


class Branch:
    """One of :meth:`Sandbox.branch_many`'s sandboxes, until it runs live
    (:class:`AsyncBranch`)."""

    def __init__(self, branch: AsyncBranch) -> None:
        self._branch = branch
        self.id = branch.id

    def ready(self) -> Sandbox:
        """:meth:`AsyncBranch.ready`."""
        return Sandbox(_run(self._branch.ready()))

    def stop(self) -> None:
        """:meth:`AsyncBranch.stop`."""
        _run(self._branch.stop())


class Command:
    """A started command, with the same methods as ``AsyncCommand``."""

    def __init__(self, command: AsyncCommand) -> None:
        self._command = command

    def wait(self) -> CommandResult:
        return _run(self._command.wait())

    def signal(self, number: int) -> None:
        _run(self._command.signal(number))

    def write_stdin(self, data: bytes) -> None:
        _run(self._command.write_stdin(data))

    def close_stdin(self) -> None:
        _run(self._command.close_stdin())
