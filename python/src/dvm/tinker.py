"""Recorded command sandboxes for Tinker Cookbook's direct Harbor runner.

Pass create_dvm_sandbox as the sandbox_factory for run_eval or cli_main.
Only this module needs tinker-cookbook.
"""

import asyncio
import logging
import tomllib
from collections.abc import Iterator
from contextlib import contextmanager
from pathlib import Path, PurePosixPath

from tinker_cookbook.exceptions import SandboxError
from tinker_cookbook.sandbox import SandboxResult, SandboxTerminatedError

from dvm import AsyncSandbox, DvmError, NotFoundError, SandboxEndedError
from dvm.sandbox_session import _run_cancellable

__all__ = ["DvmSandbox", "create_dvm_sandbox"]


def _limit(cap: int | None) -> int:
    if cap is None:
        return 128 * 1024
    if cap < 0:
        raise ValueError("byte limit must be nonnegative")
    return cap


def _seconds(timeout: int) -> int:
    if timeout <= 0:
        raise ValueError("timeout must be positive")
    return timeout


class DvmSandbox:
    """Take ownership of a live dvm command sandbox until cleanup or expiry."""

    def __init__(self, vm: AsyncSandbox, *, timeout: int, workdir: str | None = None):
        self._vm = vm
        self._workdir = workdir
        self._closing: asyncio.Task[None] | None = None
        self._expiry = asyncio.get_running_loop().call_later(
            _seconds(timeout), self._stop
        )

    @property
    def sandbox_id(self) -> str:
        return str(self._vm.id)

    def _check_open(self) -> None:
        if self._closing is not None:
            raise SandboxTerminatedError(f"Sandbox {self.sandbox_id} has ended")

    def _stop(self) -> asyncio.Task[None]:
        if self._closing is None:
            self._expiry.cancel()
            self._closing = asyncio.create_task(self._shutdown())
        return self._closing

    async def _shutdown(self) -> None:
        try:
            await self._vm.stop()
        except (SandboxEndedError, NotFoundError):
            pass
        except DvmError:
            logging.getLogger(__name__).exception(
                "Could not stop sandbox %s", self.sandbox_id
            )
            raise
        finally:
            await self._vm.close()

    async def cleanup(self) -> None:
        await asyncio.shield(self._stop())

    @contextmanager
    def _operation(self) -> Iterator[None]:
        self._check_open()
        try:
            yield
        except (SandboxEndedError, NotFoundError) as exc:
            raise SandboxTerminatedError(str(exc)) from exc
        except (DvmError, TimeoutError) as exc:
            self._check_open()
            raise SandboxError(str(exc)) from exc
        self._check_open()

    async def send_heartbeat(self, timeout: int = 30) -> None:
        with self._operation():
            async with asyncio.timeout(_seconds(timeout)):
                state = await self._vm.state()
        if not state.is_active:
            raise SandboxTerminatedError(f"Sandbox {self.sandbox_id} is {state.kind}")

    async def _execute(
        self,
        argv: list[str],
        *,
        timeout: int,
        limit: int | None = None,
        workdir: str | None = None,
        stdin: bytes = b"",
    ) -> SandboxResult:
        cwd = self._workdir if workdir is None else workdir
        cap = _limit(limit)
        with self._operation():
            deadline = asyncio.timeout(_seconds(timeout))
            try:
                result = await _run_cancellable(
                    self._vm.start(argv, cwd=cwd, stdin=stdin), deadline, self.cleanup
                )
            except TimeoutError:
                if not deadline.expired():
                    raise
                return SandboxResult(
                    exit_code=124, stdout="", stderr=f"Timed out after {timeout}s"
                )
        return SandboxResult(
            exit_code=result.exit_code,
            stdout=result.stdout[:cap].decode(errors="replace"),
            stderr=result.stderr[:cap].decode(errors="replace"),
        )

    async def run_command(
        self,
        command: str,
        workdir: str | None = None,
        timeout: int = 60,
        max_output_bytes: int | None = None,
    ) -> SandboxResult:
        logger = logging.getLogger(__name__)
        logger.debug("[%s] $ %r", self.sandbox_id, command)
        result = await self._execute(
            ["bash", "-lc", command],
            workdir=workdir,
            timeout=timeout,
            limit=max_output_bytes,
        )
        logger.debug(
            "[%s] exit %s %r",
            self.sandbox_id,
            result.exit_code,
            (result.stdout[:400] + result.stderr[:400])[:400],
        )
        return result

    async def read_file(
        self,
        path: str,
        max_bytes: int | None = None,
        timeout: int = 60,
    ) -> SandboxResult:
        limit = _limit(max_bytes)
        return await self._execute(
            ["head", "-c", str(limit), "--", "./-" if path == "-" else path],
            timeout=timeout,
            limit=limit,
        )

    async def write_file(
        self,
        path: str,
        content: str | bytes,
        executable: bool = False,
        timeout: int = 60,
    ) -> SandboxResult:
        parent = str(PurePosixPath(path).parent)
        script = 'mkdir -p -- "$1" && cat > "$2"'
        if executable:
            script += ' && chmod +x -- "$2"'
        return await self._execute(
            ["bash", "-c", script, "write", parent, path],
            stdin=content.encode() if isinstance(content, str) else content,
            timeout=timeout,
        )


async def create_dvm_sandbox(
    env_dir: Path,
    timeout: int,
    *,
    api_url: str | None = None,
    api_key: str | None = None,
) -> DvmSandbox:
    """Create one network-isolated sandbox from a Harbor task's prebuilt image."""
    _seconds(timeout)
    manifest = env_dir.parent / "task.toml"
    config = tomllib.loads(manifest.read_text()) if manifest.is_file() else {}
    env = config.get("environment", {})
    image = env.get("docker_image")
    if not image:
        raise ValueError(
            f"Set [environment].docker_image in {manifest} to a public prebuilt image. "
            "dvm cannot build a Dockerfile."
        )
    if config.get("verifier", {}).get("environment_mode") == "separate":
        raise ValueError(
            "Tinker's direct Harbor recipe runs the verifier in the agent sandbox"
        )
    vm = await AsyncSandbox.create(
        image,
        api_key=api_key,
        api_url=api_url,
        network="none",
        cpus=env.get("cpus"),
        memory_mib=env.get("memory_mb"),
    )
    return DvmSandbox(vm, timeout=timeout, workdir=env.get("workdir"))
