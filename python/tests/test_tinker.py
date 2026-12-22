import asyncio
import signal
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import IsolatedAsyncioTestCase
from unittest.mock import AsyncMock, patch

import pytest

pytest.importorskip("tinker_cookbook")

from tinker_cookbook.exceptions import SandboxError
from tinker_cookbook.sandbox import SandboxInterface, SandboxTerminatedError

from dvm import AsyncSandbox, CommandResult, NetworkError, RunState, SandboxEndedError
from dvm.tinker import DvmSandbox, create_dvm_sandbox


class SandboxTests(IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.vm = AsyncMock(spec=AsyncSandbox, id=42)
        self.command = self.vm.start.return_value
        self.command.wait.return_value = CommandResult(7, b"out\xff", b"err")
        self.vm.state.return_value = RunState("running")
        self.sandbox = DvmSandbox(self.vm, timeout=600)
        self.addAsyncCleanup(self.sandbox.cleanup)

    async def test_protocol_and_output(self):
        self.assertIsInstance(self.sandbox, SandboxInterface)
        self.assertEqual(self.sandbox.sandbox_id, "42")
        await self.sandbox.send_heartbeat()
        result = await self.sandbox.run_command("echo 'hello'", workdir="/tmp")
        self.vm.start.assert_awaited_once_with(
            ["bash", "-lc", "echo 'hello'"], cwd="/tmp", stdin=b""
        )
        self.assertEqual(
            (result.exit_code, result.stdout, result.stderr), (7, "out�", "err")
        )
        for cap in (0, 2):
            result = await self.sandbox.run_command("anything", max_output_bytes=cap)
            self.assertEqual((result.stdout, result.stderr), ("out"[:cap], "err"[:cap]))

    async def test_invalid_inputs_never_dispatch(self):
        with self.assertRaises(ValueError):
            await self.sandbox.run_command("anything", timeout=0)
        with self.assertRaises(ValueError):
            await self.sandbox.read_file("file", max_bytes=-1)
        self.vm.start.assert_not_called()

    async def test_terminated_sandbox_is_not_a_bad_agent_command(self):
        state = RunState("stopped")
        self.vm.state.return_value = state
        self.vm.start.side_effect = SandboxEndedError(42, state)
        with self.assertRaises(SandboxTerminatedError):
            await self.sandbox.send_heartbeat()
        with self.assertRaises(SandboxTerminatedError):
            await self.sandbox.run_command("true")

    async def test_platform_failures_surface_as_cookbook_errors(self):
        self.vm.state.side_effect = NetworkError("lost connection")
        self.vm.start.side_effect = NetworkError("lost connection")
        with self.assertRaisesRegex(SandboxError, "lost connection"):
            await self.sandbox.send_heartbeat()
        with self.assertRaisesRegex(SandboxError, "lost connection"):
            await self.sandbox.run_command("true")

    async def test_cancel_during_dispatch_still_kills_the_command(self):
        dispatched, release = asyncio.Event(), asyncio.Event()

        async def dispatch(*args, **kwargs):
            dispatched.set()
            await release.wait()
            return self.command

        self.vm.start.side_effect = dispatch
        request = asyncio.create_task(self.sandbox.run_command("work"))
        await dispatched.wait()
        request.cancel()
        release.set()
        with self.assertRaises(asyncio.CancelledError):
            await request
        self.command.signal.assert_awaited_once_with(signal.SIGKILL)
        self.command.wait.assert_awaited_once()
        self.vm.stop.assert_not_called()

    async def test_timeout_reaps_command_and_allows_next_turn(self):
        deadline = asyncio.timeout(None)
        recovery = asyncio.timeout(None)

        async def wait():
            if not deadline.expired():
                deadline.reschedule(0)
                await asyncio.Future()
            return CommandResult(137, b"", b"")

        self.command.wait.side_effect = wait
        with patch("asyncio.timeout", side_effect=[deadline, recovery]):
            result = await self.sandbox.run_command("work")
        self.assertEqual(result.exit_code, 124)
        self.command.signal.assert_awaited_once_with(signal.SIGKILL)
        self.assertEqual(self.command.wait.await_count, 2)
        self.command.wait.side_effect = None
        self.assertEqual((await self.sandbox.run_command("next")).exit_code, 7)

    async def test_failed_kill_ends_the_sandbox(self):
        waiting = asyncio.Event()

        async def wait():
            waiting.set()
            await asyncio.Future()

        self.command.wait.side_effect = wait
        self.command.signal.side_effect = NetworkError("lost connection")
        request = asyncio.create_task(self.sandbox.run_command("work"))
        await waiting.wait()
        request.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await request
        self.vm.stop.assert_awaited_once()
        self.vm.close.assert_awaited_once()

    async def test_idle_expiry_and_cleanup_share_one_stop(self):
        vm = AsyncMock(spec=AsyncSandbox, id=51)
        loop = asyncio.get_running_loop()
        with patch.object(loop, "call_later") as schedule:
            sandbox = DvmSandbox(vm, timeout=31)
        seconds, expire = schedule.call_args.args
        self.assertEqual(seconds, 31)
        expire()
        await asyncio.gather(sandbox.cleanup(), sandbox.cleanup())
        vm.stop.assert_awaited_once()
        vm.close.assert_awaited_once()
        self.assertEqual(sandbox.sandbox_id, "51")
        with self.assertRaises(SandboxTerminatedError):
            await sandbox.read_file("/tmp/file")
        vm.start.assert_not_called()


class FactoryTests(IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.env_dir = Path(directory.name) / "environment"
        self.manifest = self.env_dir.parent / "task.toml"

    async def test_prebuilt_task(self):
        self.manifest.write_text(
            '[environment]\ndocker_image="example:v1"\ncpus=2\nmemory_mb=2048\nworkdir="/repo"'
        )
        vm = AsyncMock(spec=AsyncSandbox, id=12)
        with patch.object(AsyncSandbox, "create", return_value=vm) as create:
            sandbox = await create_dvm_sandbox(self.env_dir, 600)
        self.addAsyncCleanup(sandbox.cleanup)
        create.assert_awaited_once_with(
            "example:v1",
            api_url=None,
            api_key=None,
            cpus=2,
            memory_mib=2048,
            network="none",
        )
        vm.start.return_value.wait.return_value = CommandResult(0, b"", b"")
        await sandbox.run_command("pwd")
        self.assertEqual(vm.start.call_args.kwargs["cwd"], "/repo")

    async def test_unsupported_tasks_fail_before_startup(self):
        with patch.object(AsyncSandbox, "create") as create:
            with self.assertRaisesRegex(ValueError, "docker_image"):
                await create_dvm_sandbox(self.env_dir, 600)
            self.manifest.write_text(
                '[environment]\ndocker_image="example:v1"\n[verifier]\nenvironment_mode="separate"'
            )
            with self.assertRaisesRegex(ValueError, "verifier"):
                await create_dvm_sandbox(self.env_dir, 600)
            create.assert_not_called()
