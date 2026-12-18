"""Provider contracts against an SDK fake; no platform or Docker required."""

import asyncio
import io
import os
import re
import signal
import subprocess
import tarfile
from pathlib import Path

import pytest

pytest.importorskip("harbor")

from harbor.environments.factory import EnvironmentFactory
from harbor.models.task.config import EnvironmentConfig, NetworkPolicy
from harbor.models.trial.paths import TrialPaths

from dvm import CommandResult
from dvm.harbor import DvmEnvironment, sandbox_name


class FakeCommand:
    def __init__(self, result):
        self.result = result
        self.signals = []
        self.killed = asyncio.Event()
        self.waiting = asyncio.Event()

    async def wait(self):
        self.waiting.set()
        if self.result is None:
            await self.killed.wait()
            return CommandResult(137, b"", b"")
        return self.result

    async def signal(self, number):
        self.signals.append(number)
        self.killed.set()


class FakeSandbox:
    def __init__(self, root):
        self.id = 42
        self.root = root
        self.calls = []
        self.result = CommandResult(7, b"out\xff", b"err")
        self.handle = None
        self.started = asyncio.Event()

    def local(self, path):
        return self.root / path.lstrip("/")

    async def run(self, command, **kwargs):
        self.calls.append(("run", command, kwargs))
        if isinstance(command, list):
            args = [str(self.local(arg)) if arg.startswith("/") else arg for arg in command]
            result = subprocess.run(args, cwd=self.root, capture_output=True)
            return CommandResult(result.returncode, result.stdout, result.stderr)
        return self.result

    async def start(self, command, **kwargs):
        self.calls.append(("start", command, kwargs))
        self.handle = FakeCommand(self.result)
        self.started.set()
        return self.handle

    async def write_file(self, path, data, *, mode=None):
        self.calls.append(("write_file", path))
        target = self.local(path)
        target.write_bytes(data)
        if mode is not None:
            target.chmod(mode)

    async def read_file(self, path):
        self.calls.append(("read_file", path))
        return self.local(path).read_bytes()

    async def set_network(self, **kwargs):
        self.calls.append(("set_network", kwargs))

    async def stop(self):
        self.calls.append(("stop",))

    async def close(self):
        self.calls.append(("close",))


@pytest.fixture
def provider(tmp_path, monkeypatch):
    root = tmp_path / "sandbox"
    (root / "tmp").mkdir(parents=True)
    sandbox = FakeSandbox(root)
    created = []

    async def create(image, **kwargs):
        created.append((image, kwargs))
        return sandbox

    monkeypatch.setattr("dvm.harbor.AsyncSandbox.create", create)
    environment_dir = tmp_path / "environment"
    environment_dir.mkdir()

    def make(config=None, **kwargs):
        return DvmEnvironment(
            environment_dir=environment_dir,
            environment_name="tiny-task",
            session_id=kwargs.pop("session_id", "tiny-task__trial__env"),
            trial_paths=TrialPaths(tmp_path / "trial"),
            task_env_config=EnvironmentConfig(**({"docker_image": "python:3.12-slim"} | (config or {}))),
            **kwargs,
        )

    return make, sandbox, created


def test_harbor_loads_the_provider_by_import_path():
    assert EnvironmentFactory.get_environment_class(import_path="dvm.harbor:DvmEnvironment") is DvmEnvironment
    assert not DvmEnvironment.__abstractmethods__


@pytest.mark.parametrize("session,role", [
    ("tiny-task__trial__env", "agent"),
    ("tiny-task__trial__verifier__grade", "grading"),
])
def test_start_uses_the_image_resources_network_and_role(provider, session, role):
    make, sandbox, created = provider
    environment = make(
        {"cpus": 2, "memory_mb": 4096, "network_mode": "no-network", "env": {"TASK": "yes"}},
        session_id=session,
    )
    asyncio.run(environment.start())
    assert created == [("python:3.12-slim", {
        "cpus": 2, "memory_mib": 4096, "env": {"TASK": "yes"},
        "name": f"tiny-task-{role}", "network": "none",
    })]
    assert environment.sandbox_id == sandbox.id


@pytest.mark.parametrize("task, role, name", [
    ("layout-config-recreation2", "agent", "layout-config-recreation2-agent"),
    ("terminal-bench/Layout_Config", "grading", "terminal-bench-layout-config-grading"),
    ("-" * 3, "agent", "task-agent"),
    ("a" * 80, "grading", "a" * 55 + "-grading"),
])
def test_sandbox_names_follow_the_platform_rule(task, role, name):
    assert sandbox_name(task, role) == name
    assert re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", name)


@pytest.mark.parametrize("timeout", [None, 17])
def test_exec_forwards_command_cwd_env_user_and_timeout(provider, monkeypatch, timeout):
    make, sandbox, _ = provider
    environment = make({"workdir": "/image", "env": {"BASE": "task"}})
    timeouts = []
    original = asyncio.timeout

    def record_timeout(delay):
        timeouts.append(delay)
        return original(delay)

    monkeypatch.setattr("dvm.harbor.asyncio.timeout", record_timeout)

    async def run():
        await environment.start()
        sandbox.calls.clear()
        with environment.scoped_exec_env({"SCOPE": "yes"}):
            return await environment.exec("echo hello", cwd="/app", env={"BASE": "command"}, user=123, timeout_sec=timeout)

    result = asyncio.run(run())
    assert (result.stdout, result.stderr, result.return_code) == ("out\ufffd", "err", 7)
    options = {"cwd": "/app", "env": {"BASE": "command", "SCOPE": "yes"}, "user": "123"}
    if timeout is None:
        assert sandbox.calls == [("run", "echo hello", options)]
        assert timeouts == []
    else:
        assert sandbox.calls == [("start", "echo hello", {"stdin": b"", **options})]
        assert timeouts == [timeout]


def test_exec_uses_harbors_default_user_and_workdir(provider):
    make, sandbox, _ = provider
    environment = make({"workdir": "/app"})

    async def run():
        await environment.start()
        with environment.with_default_user("nobody"):
            await environment.exec("id")

    asyncio.run(run())
    assert sandbox.calls[-1] == ("run", "id", {"cwd": "/app", "env": None, "user": "nobody"})


def test_timeout_kills_the_command_even_during_dispatch(provider, monkeypatch):
    make, sandbox, _ = provider
    environment = make()
    original = asyncio.timeout
    monkeypatch.setattr("dvm.harbor.asyncio.timeout", lambda delay: original(0 if delay == 17 else delay))

    async def run():
        await environment.start()
        sandbox.result = None
        with pytest.raises(TimeoutError):
            await environment.exec("never finishes", timeout_sec=17)
        assert sandbox.handle.signals == [signal.SIGKILL]
        assert ("stop",) not in sandbox.calls

    asyncio.run(run())


def test_cancelling_exec_kills_the_running_command(provider):
    make, sandbox, _ = provider
    environment = make()

    async def run():
        await environment.start()
        sandbox.result = None
        task = asyncio.create_task(environment.exec("never finishes", timeout_sec=17))
        await sandbox.started.wait()
        await sandbox.handle.waiting.wait()
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task
        assert sandbox.handle.signals == [signal.SIGKILL]

    asyncio.run(run())


def test_directories_round_trip_with_modes_links_empty_dirs_and_binary_files(provider, tmp_path):
    make, sandbox, _ = provider
    source = tmp_path / "source"
    (source / "empty").mkdir(parents=True)
    (source / "nested").mkdir()
    (source / "nested" / "binary").write_bytes(bytes(range(256)))
    (source / "solve.sh").write_text("#!/bin/sh\necho yes\n")
    (source / "solve.sh").chmod(0o755)
    (source / "link").symlink_to("nested/binary")
    target = tmp_path / "download"

    async def run():
        environment = make()
        await environment.start()
        await environment.upload_dir(source, "/a directory with 'quotes'")
        await environment.download_dir("/a directory with 'quotes'", target)

    asyncio.run(run())
    assert (target / "nested" / "binary").read_bytes() == bytes(range(256))
    assert (target / "link").readlink() == Path("nested/binary")
    assert (target / "empty").is_dir()
    assert (target / "solve.sh").stat().st_mode & 0o777 == 0o755
    assert not list((sandbox.root / "tmp").iterdir())


def test_files_round_trip_and_create_parents(provider, tmp_path):
    make, sandbox, _ = provider
    source = tmp_path / "solve.sh"
    source.write_bytes(b"hello\x00\xff")
    source.chmod(0o755)
    target = tmp_path / "nested" / "download"

    async def run():
        environment = make()
        await environment.start()
        await environment.upload_file(source, "/new/solve.sh")
        await environment.download_file("/new/solve.sh", target)

    asyncio.run(run())
    assert target.read_bytes() == source.read_bytes()
    assert sandbox.local("/new/solve.sh").stat().st_mode & 0o777 == 0o755


@pytest.mark.parametrize("umask", [0o077, 0o022])
@pytest.mark.parametrize("mode", [0o644, 0o600, 0o755])
def test_a_file_moved_between_sandboxes_keeps_its_guest_mode_under_any_umask(provider, tmp_path, umask, mode):
    make, sandbox, _ = provider
    sandbox.local("/dump").mkdir()
    sandbox.local("/dump/db.sql").write_bytes(b"COPY t FROM stdin;\n")
    sandbox.local("/dump/db.sql").chmod(mode)
    staged = tmp_path / "staging" / "db.sql"

    async def run():
        environment = make()
        await environment.start()
        await environment.download_file("/dump/db.sql", staged)
        await environment.download_dir("/dump", tmp_path / "tree")
        await environment.upload_file(staged, "/grader/db.sql")

    previous = os.umask(umask)
    try:
        asyncio.run(run())
    finally:
        os.umask(previous)
    assert staged.read_bytes() == b"COPY t FROM stdin;\n"
    assert staged.stat().st_mode & 0o777 == (tmp_path / "tree" / "db.sql").stat().st_mode & 0o777 == mode
    assert sandbox.local("/grader/db.sql").stat().st_mode & 0o777 == mode
    assert not list(sandbox.local("/tmp").iterdir())


def download_under_umask(make, umask, source, target):
    async def run():
        environment = make()
        await environment.start()
        await environment.download_dir(source, target)

    previous = os.umask(umask)
    try:
        asyncio.run(run())
    finally:
        os.umask(previous)


def test_a_downloaded_directory_keeps_its_guest_modes_under_any_umask(provider, tmp_path):
    make, sandbox, _ = provider
    modes = {"tree": 0o755, "tree/shared": 0o755, "tree/private": 0o750, "tree/open": 0o3777}
    for path in modes:
        sandbox.local(path).mkdir()
        (sandbox.local(path) / "file").write_text(path)
    for path, mode in modes.items():
        sandbox.local(path).chmod(mode)

    download_under_umask(make, 0o077, "/tree", tmp_path / "tree")
    for path, mode in modes.items():
        assert (tmp_path / path).stat().st_mode & 0o7777 == mode & 0o755
        assert (tmp_path / path / "file").read_text() == path


def test_a_read_only_directory_downloads_with_its_children(provider, tmp_path):
    make, sandbox, _ = provider
    sandbox.local("/tree/read-only/nested").mkdir(parents=True)
    (sandbox.local("/tree/read-only") / "file").write_text("top")
    (sandbox.local("/tree/read-only/nested") / "file").write_text("nested")
    sandbox.local("/tree/read-only/nested").chmod(0o555)
    sandbox.local("/tree/read-only").chmod(0o555)

    download_under_umask(make, 0o077, "/tree", tmp_path / "tree")
    downloaded = tmp_path / "tree" / "read-only"
    assert (downloaded / "file").read_text() == "top"
    assert (downloaded / "nested" / "file").read_text() == "nested"
    assert downloaded.stat().st_mode & 0o7777 == (downloaded / "nested").stat().st_mode & 0o7777 == 0o555


def test_downloading_a_directory_as_a_file_is_refused(provider, tmp_path):
    make, sandbox, _ = provider
    sandbox.local("/dump").mkdir()

    async def run():
        environment = make()
        await environment.start()
        await environment.download_file("/dump", tmp_path / "dump")

    with pytest.raises(IsADirectoryError):
        asyncio.run(run())
    assert not (tmp_path / "dump").exists()


def test_download_skips_unsafe_paths_and_keeps_the_rest(provider, tmp_path, monkeypatch):
    make, sandbox, _ = provider
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as archive:
        member = tarfile.TarInfo("../escape")
        member.size = 1
        archive.addfile(member, io.BytesIO(b"x"))
        member = tarfile.TarInfo("safe")
        member.size = 1
        archive.addfile(member, io.BytesIO(b"y"))

    async def read_file(path):
        return buffer.getvalue()

    async def run():
        environment = make()
        await environment.start()
        sandbox.local("/source").mkdir()
        monkeypatch.setattr(sandbox, "read_file", read_file)
        await environment.download_dir("/source", tmp_path / "download")

    asyncio.run(run())
    assert not (tmp_path / "escape").exists()
    assert (tmp_path / "download" / "safe").read_bytes() == b"y"


@pytest.mark.parametrize("delete", [True, False])
def test_stop_stops_the_sandbox_once_and_keeps_its_id(provider, delete):
    make, sandbox, _ = provider
    environment = make()

    async def run():
        await environment.start()
        sandbox.calls.clear()
        await environment.stop(delete=delete)
        await environment.stop(delete=delete)

    asyncio.run(run())
    assert sandbox.calls == [("stop",), ("close",)]
    assert environment.sandbox_id == 42


def test_network_capabilities_and_live_policy_changes(provider):
    make, sandbox, _ = provider
    environment = make()
    hosts = ["pypi.org", "*.github.com", "8.8.8.8", "8.8.8.0/24"]

    async def run():
        await environment.start()
        for mode in ("allowlist", "no-network", "public"):
            await environment.set_network_policy(NetworkPolicy(network_mode=mode, allowed_hosts=hosts if mode == "allowlist" else []))

    asyncio.run(run())
    assert [call for call in sandbox.calls if call[0] == "set_network"] == [
        ("set_network", {"network": "allowlist", "allow": hosts}),
        ("set_network", {"network": "none"}),
        ("set_network", {"network": "public"}),
    ]
    assert environment.capabilities.network_allowlist_ipv4_cidrs
    assert not environment.capabilities.network_allowlist_ipv6_addresses
    assert not environment.capabilities.network_allowlist_ipv6_cidrs


@pytest.mark.parametrize("config,message", [
    ({"docker_image": None}, "cannot build a Dockerfile"),
    ({"gpus": 1}, "GPU"),
    ({"tpu": {"type": "v5p", "topology": "2x2x1"}}, "TPU"),
    ({"os": "windows"}, "Windows"),
    ({"cpus": 0.5}, "whole CPU cores"),
    ({"network_mode": "allowlist", "allowed_hosts": ["2001:db8::1"]}, "IPv6"),
    ({"network_mode": "allowlist", "allowed_hosts": ["2001:db8::/32"]}, "IPv6"),
])
def test_unsupported_tasks_are_refused_before_create(provider, config, message):
    make, _, created = provider
    with pytest.raises((ValueError, RuntimeError), match=message):
        make(config)
    assert created == []


@pytest.mark.parametrize("filename", ["docker-compose.yaml", "docker-compose.yml", "compose.yaml", "compose.yml"])
def test_empty_compose_is_refused(provider, tmp_path, filename):
    make, _, created = provider
    (tmp_path / "environment" / filename).write_text("services: {}")
    with pytest.raises(ValueError, match="Compose needs at least one service"):
        make()
    assert created == []


def test_force_build_is_refused_before_create(provider):
    make, _, created = provider
    with pytest.raises(ValueError, match="cannot build"):
        asyncio.run(make().start(force_build=True))
    assert created == []


def test_dockerfiles_cannot_supply_a_missing_image(provider, tmp_path):
    make, _, created = provider
    (tmp_path / "environment" / "Dockerfile").write_text("FROM python:3.12-slim\n")
    with pytest.raises(ValueError, match="cannot build a Dockerfile"):
        make({"docker_image": None})
    assert created == []


def test_runtime_policy_and_resource_overrides_take_precedence(provider):
    make, _, created = provider
    environment = make(
        {"cpus": 1, "memory_mb": 512, "network_mode": "public"},
        override_cpus=2, override_memory_mb=2048,
        network_policy=NetworkPolicy(network_mode="allowlist", allowed_hosts=["pypi.org"]),
    )
    asyncio.run(environment.start())
    options = created[0][1]
    assert (options["cpus"], options["memory_mib"]) == (2, 2048)
    assert (options["network"], options["allow"]) == ("allowlist", ["pypi.org"])


def test_unsupported_phase_policy_is_refused_before_create(provider):
    make, _, created = provider
    with pytest.raises(ValueError, match="IPv6"):
        make(phase_network_policies=[NetworkPolicy(network_mode="allowlist", allowed_hosts=["::1"])])
    assert created == []


def test_setup_failure_stops_and_closes_the_sandbox(provider, monkeypatch):
    make, sandbox, _ = provider
    environment = make()

    async def fail():
        raise RuntimeError("could not upload environment")

    monkeypatch.setattr(environment, "_upload_environment_dir_after_start", fail)
    with pytest.raises(RuntimeError, match="could not upload"):
        asyncio.run(environment.start())
    assert sandbox.calls[-2:] == [("stop",), ("close",)]


def test_prebuilt_services_keep_their_users_files_and_commands_separate(provider, tmp_path, monkeypatch):
    make, main, created = provider
    (tmp_path / "environment" / "docker-compose.yaml").write_text("""
services:
  main:
    network_mode: service:peer
    depends_on: [peer]
    environment: [A=task, B=$$LOCAL]
  peer:
    command: [sh, -c, "echo $$$$ $$HOME"]
    image: alpine:3.20
    shm_size: 1gb
    user: 41
    expose: [80]
    healthcheck:
      test: test -f /tmp/ready
      retries: 3
""")
    extra = tmp_path / "extra.yaml"
    extra.write_text("services:\n  peer:\n    environment:\n      SIDE: value\n")
    peer = FakeSandbox(tmp_path / "peer")
    peer.local("/tmp/result").mkdir(parents=True)
    peer.local("/tmp/result/file").write_bytes(b"sidecar")
    stopped = []

    async def service(name):
        assert name == "peer"
        return peer

    async def stop_service(name):
        stopped.append(name)

    monkeypatch.setattr(main, "service", service, raising=False)
    monkeypatch.setattr(main, "stop_service", stop_service, raising=False)
    environment = make(
        {"workdir": "/app", "user": "worker", "env": {"A": "override"}},
        extra_docker_compose=[extra],
        persistent_env={"SITE": "$$example"},
    )
    assert environment.capabilities.docker_compose

    async def run():
        await environment.start()
        image, options = created[0]
        assert image == "python:3.12-slim"
        assert "env" not in options
        project = options["compose"]
        assert project["main"] == "main"
        primary, side = project["services"]["main"], project["services"]["peer"]
        assert primary["image"] == image
        assert primary["environment"] == {"A": "override", "B": "$LOCAL", "SITE": "$$example"}
        assert side["command"] == ["sh", "-c", "echo $$ $HOME"]
        assert primary["command"] == ["sh", "-c", "sleep infinity"]
        assert primary["depends_on"] == {"peer": {"condition": "service_started", "required": True}}
        assert side["environment"] == {"SIDE": "value"}
        assert side["user"] == "41"
        assert side["shm_size"] == str(1024**3)
        assert side["expose"] == ["80"]
        assert side["healthcheck"]["test"] == ["CMD-SHELL", "test -f /tmp/ready"]
        await environment.service_exec("main", service="main")
        await environment.stop_service("main")
        assert stopped == ["main"]
        await environment.service_exec("side", service="peer")
        assert peer.calls[-1] == ("run", "side", {"cwd": None, "env": None, "user": None})
        await environment.service_exec("timed", service="peer", timeout_sec=2, user="41")
        assert peer.calls[-1][0:2] == ("start", "timed")
        await environment.service_download_file("/tmp/result/file", tmp_path / "file", service="peer")
        await environment.service_download_dir("/tmp/result", tmp_path / "tree", service="peer")
        assert (tmp_path / "file").read_bytes() == (tmp_path / "tree/file").read_bytes() == b"sidecar"
        assert not list(peer.local("/tmp").glob("*.tar"))
        with pytest.raises(ValueError, match="unknown Compose service"):
            await environment.service_exec("false", service="typo")
        await environment.stop()

    asyncio.run(run())


@pytest.mark.parametrize("field", [
    "volumes: [/home:/home]", "build: .", "privileged: true",
    "cpus: 0.5", "cap_add: [SYS_PTRACE]", "env_file: .env",
    "environment: [PATH]", "environment: [A=$HOME]", "shm_size: -1",
    "depends_on: {db: {restart: true}}", "command: [foo, null]",
    "image: first\n    image: second", "environment: {KEY: one, KEY: two}",
])
def test_unsupported_compose_fields_are_refused_before_create(provider, tmp_path, field):
    make, _, created = provider
    (tmp_path / "environment" / "compose.yaml").write_text(f"services:\n  main:\n    {field}\n")
    with pytest.raises(ValueError, match="Compose"):
        make()
    assert created == []


def test_preflight_lists_unsupported_fields_across_services_in_the_overlay(provider, tmp_path):
    make, _, created = provider
    (tmp_path / "environment" / "compose.yaml").write_text("services:\n  loadgen:\n    image: alpine:3.20\n")
    extra = tmp_path / "limits.yaml"
    extra.write_text("""
services:
  main:
    cap_add: [SYS_PTRACE]
  loadgen:
    mem_limit: 1g
    cpus: 1.0
""")
    with pytest.raises(ValueError) as error:
        make(extra_docker_compose=[extra])
    assert str(error.value) == (
        "limits.yaml uses unsupported Compose fields loadgen.cpus, loadgen.mem_limit, main.cap_add"
    )
    assert created == []
