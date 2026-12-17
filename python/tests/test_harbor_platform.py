"""Harbor's oracle, artifact handoff, grading, and inspectable history."""

import asyncio
import os
from pathlib import Path

import pytest

pytest.importorskip("harbor")

from harbor.models.trial.config import TrialConfig
from harbor.trial.trial import Trial

from dvm import AsyncSandbox
from dvm.harbor import DvmEnvironment


@pytest.mark.platform
@pytest.mark.skipif(
    not (os.environ.get("DVM_API_URL") and os.environ.get("DVM_API_KEY")),
    reason="needs DVM_API_URL and DVM_API_KEY",
)
def test_oracle_reward_and_both_recordings_are_inspectable(tmp_path, monkeypatch):
    environments = []
    original_start = DvmEnvironment.start

    async def remember_start(environment, force_build=False):
        await original_start(environment, force_build=force_build)
        environments.append(environment)

    monkeypatch.setattr(DvmEnvironment, "start", remember_start)

    async def run():
        config = TrialConfig(
            task={"path": Path(__file__).parent / "harbor-task"},
            agent={"name": "oracle"},
            environment={"import_path": "dvm.harbor:DvmEnvironment"},
            trials_dir=tmp_path,
        )
        trial = await Trial.create(config)
        result = await trial.run()
        assert result.exception_info is None, result.exception_info
        assert result.verifier_result.rewards == {"reward": 1.0}
        assert len(environments) == 2
        names = set()
        for environment in environments:
            sandbox = await AsyncSandbox.connect(environment.sandbox_id)
            try:
                names.add(sandbox.name)
                assert (await sandbox.state()).kind == "stopped"
                point = await sandbox.seek()
                assert (await point.stat("/")).type == "directory"
            finally:
                await sandbox.close()
        assert names == {"harbor-replay-agent", "harbor-replay-grading"}

    asyncio.run(run())


@pytest.mark.platform
@pytest.mark.skipif(not os.environ.get("DVM_TEST_IN_DVM"), reason="needs the DVM runner")
def test_compose_peer_evidence_survives_stopping_main(tmp_path):
    from harbor.models.task.config import EnvironmentConfig
    from harbor.models.trial.paths import TrialPaths

    workspace = tmp_path / "environment"
    workspace.mkdir()
    (workspace / "docker-compose.yaml").write_text("""
services:
  main:
    environment:
      LITERAL: "$$$$HOME"
    depends_on:
      peer:
        condition: service_healthy
  peer:
    image: python:3.12-slim
    command: [sh, -c, "mkdir /tmp/proof && echo ready >/tmp/proof/state && exec python -m http.server 8787 --directory /tmp/proof"]
    healthcheck:
      test: [CMD, python, -c, "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8787/state')"]
      interval: 100ms
      retries: 20
""")
    environment = DvmEnvironment(
        environment_dir=workspace,
        environment_name="compose-peer",
        session_id="compose-peer__trial__env",
        trial_paths=TrialPaths(tmp_path / "trial"),
        task_env_config=EnvironmentConfig(
            docker_image="alpine:3.20", memory_mb=1024, cpus=1, network_mode="no-network",
        ),
    )

    async def run():
        await environment.start()
        try:
            literal = await environment.exec('printf %s "$LITERAL"')
            assert literal.stdout == "$$HOME"
            client = await environment.exec("wget -qO- http://peer:8787/state")
            assert client.return_code == 0 and client.stdout.strip() == "ready", client
            await environment.stop_service("main")
            peer = await environment.service_exec("echo collected > /tmp/proof/after", service="peer")
            assert peer.return_code == 0, peer
            await environment.service_download_dir("/tmp/proof", tmp_path / "proof", service="peer")
            assert (tmp_path / "proof/state").read_text().strip() == "ready"
            assert (tmp_path / "proof/after").read_text().strip() == "collected"
            await environment.stop_service("main")
        finally:
            await environment.stop(delete=False)
        sandbox = await AsyncSandbox.connect(environment.sandbox_id)
        try:
            assert sandbox.spec["compose"]["services"]["peer"]["image"] == "python:3.12-slim"
            assert (await sandbox.state()).kind == "stopped"
        finally:
            await sandbox.close()

    asyncio.run(run())
