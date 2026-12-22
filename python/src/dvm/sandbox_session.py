import asyncio
import logging
import signal
from collections.abc import Awaitable, Callable, Coroutine
from dataclasses import dataclass
from typing import Any

from dvm.connection import call


@dataclass(frozen=True)
class CommandResult:
    """A command's bytes and exit code (128 + signal when killed).

    A nonzero code is a result. The protocol does not distinguish an
    explicit exit with that code from a signal.
    """

    exit_code: int
    stdout: bytes
    stderr: bytes


class AsyncCommand:
    def __init__(self, handle):
        self._handle = handle

    async def wait(self) -> CommandResult:
        return CommandResult(*await call(self._handle.wait))

    async def signal(self, number: int) -> None:
        await call(self._handle.signal, number)

    async def write_stdin(self, data: bytes) -> None:
        await call(self._handle.write_stdin, data=data)

    async def close_stdin(self) -> None:
        await call(self._handle.close_stdin)


async def _run_cancellable(
    start: Coroutine[Any, Any, AsyncCommand],
    deadline: asyncio.Timeout,
    stop_sandbox: Callable[[], Awaitable[None]],
) -> CommandResult:
    # A cancellation during dispatch must not lose the handle to a live process group.
    started = asyncio.create_task(start)
    try:
        async with deadline:
            handle = await asyncio.shield(started)
            return await handle.wait()
    except (TimeoutError, asyncio.CancelledError):
        try:
            async with asyncio.timeout(30):
                handle = await started
                await handle.signal(signal.SIGKILL)
                await handle.wait()
        except Exception:
            logging.getLogger(__name__).exception(
                "Could not confirm command termination, stopping the sandbox"
            )
            await stop_sandbox()
        raise
