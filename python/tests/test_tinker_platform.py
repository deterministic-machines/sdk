"""Exercise Tinker Cookbook's tools and verifier in a recorded sandbox."""

import os
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import IsolatedAsyncioTestCase

import pytest

pytest.importorskip("tinker_cookbook")

from tinker_cookbook.recipes.harbor_rl.harbor_tools import HarborBashTool, HarborReward
from tinker_cookbook.sandbox import SandboxInterface
from tinker_cookbook.tool_use import ToolInput

from dvm import AsyncSandbox
from dvm.tinker import create_dvm_sandbox


@pytest.mark.platform
@pytest.mark.skipif(
    not (os.environ.get("DVM_API_URL") and os.environ.get("DVM_API_KEY")),
    reason="needs DVM_API_URL and DVM_API_KEY",
)
class PlatformTests(IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        directory = TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.task = Path(directory.name)
        (self.task / "task.toml").write_text(
            '[environment]\ndocker_image="python:3.13-slim"'
        )
        self.sandbox = await create_dvm_sandbox(self.task / "environment", 600)
        self.addAsyncCleanup(self.sandbox.cleanup)
        self.assertIsInstance(self.sandbox, SandboxInterface)

    async def test_command_and_file_protocol(self):
        sandbox = self.sandbox
        await sandbox.send_heartbeat()
        result = await sandbox.run_command(
            'printf "%s" "$PWD"; printf "error" >&2; exit 7',
            workdir="/tmp",
            max_output_bytes=3,
        )
        self.assertEqual(
            (result.exit_code, result.stdout, result.stderr), (7, "/tm", "err")
        )
        path = "/tmp/space and 'quote/$(echo hello)"
        data = b"hello\x00world\xff"
        self.assertEqual((await sandbox.write_file(path, data)).exit_code, 0)
        self.assertEqual(
            (await sandbox.read_file(path, max_bytes=6)).stdout, "hello\x00"
        )
        self.assertEqual((await sandbox.read_file(path)).stdout, "hello\x00world�")
        self.assertNotEqual((await sandbox.read_file("/tmp/missing")).exit_code, 0)
        script = "#!/bin/sh\necho ready\n"
        self.assertEqual(
            (await sandbox.write_file(path, script, executable=True)).exit_code, 0
        )
        result = await sandbox.run_command(
            """cd "/tmp/space and 'quote" && './$(echo hello)'"""
        )
        self.assertEqual(result.stdout, "ready\n")

    async def test_cookbook_tool_and_verifier_share_the_guest(self):
        tests = self.task / "tests"
        tests.mkdir()
        (tests / "test.sh").write_text(
            "if cmp -s /tmp/answer /tests/expected; then echo 1; else echo 0; fi "
            "> /logs/verifier/reward.txt\n"
        )
        (tests / "expected").write_text("42\n")
        tool = HarborBashTool(self.sandbox).bash
        grade = HarborReward(tests, self.sandbox)
        for answer, expected in [(41, 0), (42, 1)]:
            await tool.run(
                ToolInput(arguments={"command": f"echo {answer} > /tmp/answer"})
            )
            reward, details = await grade([])
            self.assertNotIn("grading_error", details)
            self.assertEqual(reward, expected)

        await self.sandbox.cleanup()
        recording = await AsyncSandbox.connect(int(self.sandbox.sandbox_id))
        self.addAsyncCleanup(recording.close)
        self.assertEqual((await recording.state()).kind, "stopped")
        point = await recording.seek()
        self.assertEqual(await point.read_file("/tmp/answer"), b"42\n")
        self.assertEqual(await point.read_file("/logs/verifier/reward.txt"), b"1\n")
