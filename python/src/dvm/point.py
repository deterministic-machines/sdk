"""Output streams and point-in-time sandbox inspection."""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, Optional

from dvm.connection import call

if TYPE_CHECKING:
    from dvm.sandbox import AsyncBranch, AsyncSandbox


@dataclass(frozen=True)
class Output:
    """What the process wrote: raw bytes on stdout and stderr."""

    stdout: bytes
    stderr: bytes


@dataclass(frozen=True)
class DecodedArgument:
    arg: int
    kind: str
    value: Any
    truncated: bool = False

    @classmethod
    def from_api(cls, payload: Mapping[str, Any]) -> DecodedArgument:
        for key in ("path", "strings", "address", "bytes"):
            if key in payload:
                return cls(
                    arg=int(payload["arg"]),
                    kind=key,
                    value=payload[key],
                    truncated=bool(payload.get("truncated", False)),
                )
        raise ValueError(f"unexpected decoded argument shape: {payload!r}")


@dataclass(frozen=True)
class StopEvent:
    kind: str
    syscall: Optional[int] = None
    name: Optional[str] = None
    args: tuple[str, ...] = ()
    decoded: tuple[DecodedArgument, ...] = ()
    address: Optional[str] = None
    write: Optional[bool] = None
    present: Optional[bool] = None
    rip: Optional[str] = None

    @classmethod
    def from_api(cls, payload: Mapping[str, Any]) -> StopEvent:
        if "syscall" in payload:
            syscall = payload["syscall"]
            return cls(
                kind="syscall",
                syscall=int(syscall["number"]),
                name=str(syscall["name"]),
                args=tuple(syscall.get("args", ())),
                decoded=tuple(
                    DecodedArgument.from_api(item)
                    for item in syscall.get("decoded", ())
                ),
            )
        if "page_fault" in payload:
            fault = payload["page_fault"]
            return cls(
                kind="page_fault",
                address=str(fault["address"]),
                write=bool(fault["write"]),
                present=bool(fault["present"]),
            )
        if "arrival" in payload:
            arrival = payload["arrival"]
            return cls(kind="arrival", rip=str(arrival["rip"]))
        raise ValueError(f"unexpected stop event shape: {payload!r}")


@dataclass(frozen=True)
class DirEntry:
    name: str
    raw_name: bytes
    type: str

    @classmethod
    def from_api(cls, payload: Mapping[str, Any]) -> DirEntry:
        return cls(
            name=str(payload["name"]),
            raw_name=bytes.fromhex(str(payload["raw_name"])),
            type=str(payload["type"]),
        )


@dataclass(frozen=True)
class FileStat:
    type: str
    mode: int
    uid: int
    gid: int
    size: int
    links: int
    mtime: tuple[int, int]
    ctime: tuple[int, int]
    target: Optional[bytes] = None
    mount: Optional[str] = None

    @classmethod
    def from_api(cls, payload: Mapping[str, Any]) -> FileStat:
        raw_target = payload.get("target")
        mtime = payload["mtime"]
        ctime = payload["ctime"]
        return cls(
            type=str(payload["type"]),
            mode=int(payload["mode"]),
            uid=int(payload["uid"]),
            gid=int(payload["gid"]),
            size=int(payload["size"]),
            links=int(payload["links"]),
            mtime=(int(mtime[0]), int(mtime[1])),
            ctime=(int(ctime[0]), int(ctime[1])),
            target=bytes.fromhex(str(raw_target)) if raw_target is not None else None,
            mount=payload.get("mount"),
        )


class AsyncSandboxPoint:
    """One point in a sandbox's execution history, with file inspection and stepping."""

    @classmethod
    async def _wrap(cls, handle):
        sandbox_id, stop = await call(handle.info)
        return cls(handle, sandbox_id, stop)

    def __init__(self, handle, sandbox_id: int, stop: Mapping[str, Any]) -> None:
        self._handle = handle
        self.sandbox_id = sandbox_id
        self.thread = int(stop["thread"])
        self.process = int(stop["process"])
        self.operations = int(stop["operations"])
        self.event = int(stop["event"])
        raw_ns = stop.get("recording_ns")
        self.ns: Optional[int] = int(raw_ns) if raw_ns is not None else None
        self.at = StopEvent.from_api(stop["at"])
        self.stats: dict[str, int] = {
            str(key): int(value) for key, value in stop.get("stats", {}).items()
        }

    async def step(
        self, *, watch: Optional[Sequence[Any]] = None
    ) -> Optional[AsyncSandboxPoint]:
        handle = await call(self._handle.step, watch or [])
        return None if handle is None else await self._wrap(handle)

    async def branch(self) -> AsyncSandbox:
        from dvm.sandbox import AsyncSandbox

        return await AsyncSandbox._wrap(await call(self._handle.branch))

    async def branch_many(self, count: int) -> list[AsyncBranch]:
        """:meth:`AsyncSandbox.branch_many` at this point."""
        from dvm.sandbox import AsyncBranch

        return await AsyncBranch._wrap_all(await call(self._handle.branch_many, count))

    async def read_file(self, path: str) -> bytes:
        return await call(self._handle.read_file, path)

    async def file_changes(self, path: str) -> bytes:
        return await call(self._handle.file_changes, path)

    async def list_dir(self, path: str) -> list[DirEntry]:
        return [
            DirEntry.from_api(entry)
            for entry in await call(self._handle.list_dir, path)
        ]

    async def stat(self, path: str, *, follow_symlinks: bool = True) -> FileStat:
        return FileStat.from_api(await call(self._handle.stat, path, follow_symlinks))
