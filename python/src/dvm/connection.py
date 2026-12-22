"""Python values, exceptions and cancellation for the Rust SDK."""

import json
import os
from types import EllipsisType
from typing import Any

from dvm import _dvm
from dvm.credentials import saved_key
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
from dvm.run_state import RunState

DEFAULT_API_URL = _dvm.DEFAULT_API_URL


def connect(api_key=None, api_url=None):
    url = (api_url or os.environ.get("DVM_API_URL") or DEFAULT_API_URL).rstrip("/")
    key = api_key or os.environ.get("DVM_API_KEY") or saved_key(url)
    if not key:
        raise DvmError(f"no API key for {url}: run `dvm login`, or set DVM_API_KEY")
    return _dvm.open(url, key)


def _failure(details):
    if "sandbox" in details:
        state = RunState.from_api(details["state"])
        error = SandboxFailedError if state.kind == "failed" else SandboxEndedError
        return error(details["sandbox"], state)
    message = details["message"]
    if status := details.get("status"):
        kind = {
            400: InvalidRequestError,
            401: AuthenticationError,
            404: NotFoundError,
            409: ConflictError,
        }.get(status, ApiError)
        refusal = kind(status, message)
        refusal.file_error = details.get("file_error")
        refusal.stop_error = details.get("stop_error")
        return refusal
    return (NetworkError if details.get("network") else DvmError)(message)


async def call(method, *args, data: bytes | None | EllipsisType = ...) -> Any:
    encoded = json.dumps(args, allow_nan=False)
    try:
        return await (method(encoded) if data is ... else method(encoded, data))
    except RuntimeError as error:
        try:
            details = json.loads(str(error))
        except ValueError:
            raise error from None
        raise _failure(details) from None
