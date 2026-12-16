from dataclasses import dataclass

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
