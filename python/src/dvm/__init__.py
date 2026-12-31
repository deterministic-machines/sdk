"""dvm.run's Python SDK: sandboxes with point-in-time inspection.

    from dvm import Sandbox

    with Sandbox.create("python:3.12") as sbx:
        result = sbx.run(["python", "-c", "print(1 + 1)"])
        point = sbx.seek()

``AsyncSandbox`` and ``AsyncSandboxPoint`` are the same, for asyncio.
"""

from dvm._dvm import (
    FILM_FORMAT,
    Film,
    FilmFrame,
    LiveScreen,
    Picture,
    decode_screen_file,
    decode_stop_screen,
    desktop_request,
)
from dvm.desktop import encode_desktop_input
from dvm.client import AsyncClient
from dvm.blocking import Branch, Command, Sandbox, SandboxPoint, Service
from dvm.errors import (
    ApiError,
    AuthenticationError,
    ConflictError,
    DvmError,
    InvalidRequestError,
    NetworkError,
    NotFoundError,
    SandboxEndedError,
    SandboxFailedError,
)
from dvm.point import (
    AsyncSandboxPoint,
    DecodedArgument,
    DirEntry,
    FileStat,
    Output,
    StopEvent,
)
from dvm.run_state import RunState
from dvm.sandbox import AsyncBranch, AsyncSandbox, AsyncService, BranchedFrom
from dvm.sandbox_session import AsyncCommand, CommandResult

__version__ = "0.10.0"

__all__ = [
    "FILM_FORMAT",
    "Film",
    "FilmFrame",
    "LiveScreen",
    "Picture",
    "decode_screen_file",
    "decode_stop_screen",
    "desktop_request",
    "encode_desktop_input",
    "ApiError",
    "AsyncBranch",
    "AsyncClient",
    "AsyncCommand",
    "AsyncSandbox",
    "AsyncSandboxPoint",
    "AsyncService",
    "AuthenticationError",
    "Branch",
    "BranchedFrom",
    "Command",
    "CommandResult",
    "ConflictError",
    "DecodedArgument",
    "DirEntry",
    "DvmError",
    "FileStat",
    "InvalidRequestError",
    "NetworkError",
    "NotFoundError",
    "Output",
    "RunState",
    "Sandbox",
    "SandboxEndedError",
    "SandboxFailedError",
    "SandboxPoint",
    "Service",
    "StopEvent",
]
