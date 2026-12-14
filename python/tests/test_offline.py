"""Lifecycle and byte output against fixed HTTP answers."""
import asyncio
import json

import httpx
import pytest

from dvm import (
    ApiError,
    AsyncSandbox,
    BranchedFrom,
    ConflictError,
    DvmError,
    NetworkError,
    SandboxEndedError,
    SandboxFailedError,
)
from dvm.connection import Connection
from dvm.frame import encode_frame
from dvm.login import login


def sandbox_answered_by(answer):
    connection = Connection("dvm_test", "http://dvm.test", transport=httpx.MockTransport(answer))
    return AsyncSandbox(connection, {"id": 5, "spec": {"name": "test"}})


def test_wait_uses_versions_and_returns_a_nonzero_exit():
    states = iter([{"kind": "running"}, {"kind": "exited", "code": 3}])
    def answer(request):
        if request.url.params:
            assert request.url.params["newer_than"] == "1"
        return httpx.Response(200, json={"run": {"state": next(states), "version": 1}})
    assert asyncio.run(sandbox_answered_by(answer).wait()) == 3


@pytest.mark.parametrize("state,error", [
    ({"kind": "stopped"}, SandboxEndedError),
    ({"kind": "failed", "reason": "unserved syscall"}, SandboxFailedError),
])
def test_wait_reports_stopped_and_failed(state, error):
    sandbox = sandbox_answered_by(lambda request: httpx.Response(200, json={"run": {"state": state}}))
    with pytest.raises(error):
        asyncio.run(sandbox.wait())


def test_output_keeps_every_byte():
    data = bytes(range(256))
    def answer(request):
        assert request.url.path == "/api/sandboxes/5/output"
        return httpx.Response(200, content=encode_frame({"stdout": len(data), "stderr": 1, "more": False, "cut": False}, data + b"\0"))
    output = asyncio.run(sandbox_answered_by(answer).output())
    assert (output.stdout, output.stderr) == (data, b"\0")


def test_create_accepts_an_already_exited_program(monkeypatch):
    def answer(request):
        return httpx.Response(200, json={"id": 5, "spec": {"name": "test"}, "run": {"state": {"kind": "exited", "code": 0}}})
    monkeypatch.setattr("dvm.sandbox.Connection", lambda *args: Connection("test", "http://dvm.test", transport=httpx.MockTransport(answer)))
    async def create():
        sandbox = await AsyncSandbox.create("alpine", command=["true"])
        await sandbox.close()
    asyncio.run(create())


def test_a_key_is_needed(monkeypatch):
    monkeypatch.delenv("DVM_API_KEY", raising=False)
    with pytest.raises(DvmError, match="DVM_API_KEY"):
        Connection(api_url="http://missing.test")


def test_set_network_puts_the_mode_and_an_allowlists_entries():
    bodies = []
    def answer(request):
        assert (request.method, request.url.path) == ("PUT", "/api/sandboxes/5/network")
        bodies.append(json.loads(request.content))
        return httpx.Response(200, json={"id": 5, "spec": {"name": "test"}})
    sandbox = sandbox_answered_by(answer)
    asyncio.run(sandbox.set_network("none"))
    asyncio.run(sandbox.set_network("allowlist", ["pypi.org", "8.8.8.0/24"]))
    assert bodies == [{"mode": "none"}, {"mode": "allowlist", "allow": ["pypi.org", "8.8.8.0/24"]}]
    with pytest.raises(ValueError):
        asyncio.run(sandbox.set_network("public", ["pypi.org"]))


def test_output_follows_pages_and_advances_both_offsets():
    data = bytes(range(256)) * (4 * 1024 * 1024 // 256)
    pages = iter([(data, data, True), (b"tail", b"\xfferr", False)])
    offsets = None
    def answer(request):
        # A sandbox still going: `more` stays true, and its output so far
        # ends where a page isn't cut.
        nonlocal offsets
        params = request.url.params
        assert (offsets is None and not params) or (
            (int(params["offset"]), int(params["stderr_offset"])) == offsets)
        stdout, stderr, cut = next(pages)
        offsets = ((offsets or (0, 0))[0] + len(stdout), (offsets or (0, 0))[1] + len(stderr))
        return httpx.Response(200, content=encode_frame(
            {"stdout": len(stdout), "stderr": len(stderr), "more": True, "cut": cut}, stdout + stderr,
        ))
    output = asyncio.run(sandbox_answered_by(answer).output())
    assert output.stdout == data + b"tail"
    assert output.stderr == data + b"\xfferr"


def test_seek_step_and_files():
    seeks = []
    step_calls = 0

    def stop(thread, event, ns, name):
        return {
            "thread": thread,
            "process": 1,
            "operations": event,
            "event": event,
            "recording_ns": ns,
            "at": {
                "syscall": {
                    "number": 59,
                    "name": name,
                    "args": ["0x1", "0x2", "0x0", "0x0", "0x0", "0x0"],
                    "decoded": [{"arg": 0, "path": "/bin/sh"}],
                }
            },
            "stats": {"syscalls": event},
        }

    def answer(request):
        nonlocal step_calls
        path = request.url.path
        if path == "/api/sandboxes/5/points/seek":
            body = json.loads(request.content)
            seeks.append(body)
            target = body["target"]
            if target["kind"] == "at_ns":
                return httpx.Response(200, json=stop(7, 10, target["ns"], "openat"))
            if target["kind"] == "event":
                return httpx.Response(
                    200, json=stop(target["thread"], target["event"], 500, "openat")
                )
            arrival = {
                "thread": 7,
                "process": 1,
                "operations": 99,
                "event": 99,
                "recording_ns": 999,
                "at": {"arrival": {"rip": "0x401234"}},
                "stats": {"syscalls": 99},
            }
            return httpx.Response(200, json=arrival)
        if path == "/api/sandboxes/5/points/step":
            step_calls += 1
            body = json.loads(request.content)
            if step_calls == 1:
                assert (body["thread"], body["event"]) == (7, 10)
                return httpx.Response(200, json=stop(7, 20, 900, "read"))
            assert (body["thread"], body["event"]) == (7, 20)
            return httpx.Response(200, json=None)
        if path == "/api/sandboxes/5/fs/stat":
            assert dict(request.url.params) == {
                "thread": "7",
                "event": "10",
                "path": "/etc/hosts",
                "follow_symlinks": "false",
            }
            return httpx.Response(200, json={"type": "regular", "mode": 420, "uid": 0, "gid": 0, "size": 5, "links": 1, "mtime": [0, 0], "ctime": [0, 0]})
        if path == "/api/sandboxes/5/fs/list":
            assert dict(request.url.params) == {"thread": "7", "event": "10", "path": "/etc"}
            return httpx.Response(200, json=[{"name": "hosts", "raw_name": "686f737473", "type": "regular"}])
        if path == "/api/sandboxes/5/fs/read":
            assert dict(request.url.params) == {"thread": "7", "event": "10", "path": "/etc/hosts"}
            return httpx.Response(200, content=b"hello")
        raise AssertionError(f"unexpected path {path}")

    async def run():
        sandbox = sandbox_answered_by(answer)
        p1 = await sandbox.seek(at_ns=500, watch=["file-syscalls", "syscall:openat"])
        assert (p1.thread, p1.event, p1.ns, p1.at.name) == (7, 10, 500, "openat")
        assert p1.at.decoded[0].value == "/bin/sh"
        p2 = await p1.step()
        assert p2 is not None and p2.event == 20
        assert await p2.step() is None
        stat = await p1.stat("/etc/hosts", follow_symlinks=False)
        assert stat.size == 5
        entries = await p1.list_dir("/etc")
        assert entries[0].raw_name == b"hosts"
        assert await p1.read_file("/etc/hosts") == b"hello"
        back = await sandbox.seek(thread=p2.thread, event=p2.event)
        assert (back.thread, back.event) == (7, 20)
        end = await sandbox.seek()
        assert (end.at.kind, end.at.rip) == ("arrival", "0x401234")
        with pytest.raises(ValueError):
            await sandbox.seek(at_ns=1, thread=1, event=1)
        with pytest.raises(ValueError):
            await sandbox.seek(thread=1)

    asyncio.run(run())
    assert [entry["target"] for entry in seeks] == [
        {"kind": "at_ns", "ns": 500},
        {"kind": "event", "thread": 7, "event": 20},
        {"kind": "end"},
    ]


def test_a_branch_is_answered_once_it_switched_to_live_and_a_refusal_keeps_its_reason():
    branches = []

    def branch(sandbox_id, state, version, event, recording_ns):
        return {
            "id": sandbox_id, "spec": {"name": "test"},
            "branched_from": {"sandbox": 5, "thread": 7, "event": event, "recording_ns": recording_ns},
            "run": {"state": state, "version": version},
        }

    def answer(request):
        path = request.url.path
        if path == "/api/sandboxes/5/branch":
            body = json.loads(request.content)
            branches.append(body)
            if body["event"] == 0:
                return httpx.Response(409, json={"message": "the sandbox hasn't ended"})
            sandbox_id = 7 if body["event"] == 1 else 6
            return httpx.Response(200, json=branch(sandbox_id, {"kind": "running"}, 1, body["event"], None))
        if path == "/api/sandboxes/6":
            if "newer_than" not in request.url.params:
                return httpx.Response(200, json=branch(6, {"kind": "running"}, 1, 10, None))
            assert request.url.params["newer_than"] == "1"
            return httpx.Response(200, json=branch(6, {"kind": "running"}, 2, 12, 900))
        if path == "/api/sandboxes/7":
            failed = {"kind": "failed", "reason": "the sandbox it branches from is gone"}
            return httpx.Response(200, json=branch(7, failed, 2, 1, None))
        if path == "/api/sandboxes/5/points/seek":
            return httpx.Response(200, json={
                "thread": 7, "process": 1, "operations": 10, "event": 10, "recording_ns": 500,
                "at": {"arrival": {"rip": "0x1"}}, "stats": {},
            })
        raise AssertionError(path)

    async def run():
        parent = sandbox_answered_by(answer)
        assert parent.branched_from is None
        branched = await parent.branch(7, 10)
        assert (branched.id, branched.branched_from) == (6, BranchedFrom(5, 7, 12, 900))
        await branched.close()
        point = await parent.seek(at_ns=500)
        from_point = await point.branch()
        assert from_point.id == 6
        await from_point.close()
        with pytest.raises(SandboxFailedError, match="branches from is gone"):
            await parent.branch(7, 1)
        with pytest.raises(ConflictError, match="hasn't ended"):
            await parent.branch(7, 0)

    asyncio.run(run())
    assert branches == [{"thread": 7, "event": event} for event in (10, 10, 1, 0)]


def test_idempotent_calls_retry_transient_failures_and_preserve_offsets():
    delays = []

    async def record_sleep(seconds):
        delays.append(seconds)

    attempts = {"get": 0, "input": 0, "seek": 0}

    def answer(request):
        path = request.url.path
        if path == "/api/sandboxes/5" and request.method == "GET":
            attempts["get"] += 1
            if attempts["get"] == 1:
                raise httpx.ConnectError("tls reset", request=request)
            if attempts["get"] == 2:
                return httpx.Response(502, text="Bad Gateway")
            if attempts["get"] == 3:
                return httpx.Response(503, text="Service Unavailable", headers={"Retry-After": "2"})
            return httpx.Response(200, json={"run": {"state": {"kind": "exited", "code": 0}}})
        if path == "/api/sandboxes/5/input":
            attempts["input"] += 1
            assert request.url.params["offset"] == "0"
            if attempts["input"] == 1:
                raise httpx.RemoteProtocolError("server disconnected", request=request)
            return httpx.Response(200, json={"length": len(request.content)})
        if path == "/api/sandboxes/5/points/seek":
            attempts["seek"] += 1
            if attempts["seek"] == 1:
                return httpx.Response(504, text="Gateway Timeout")
            stop = {
                "thread": 1, "process": 1, "operations": 1, "event": 1, "recording_ns": 0,
                "at": {"syscall": {"number": 0, "name": "read", "args": []}}, "stats": {},
            }
            return httpx.Response(200, json=stop)
        raise AssertionError(path)

    async def run():
        connection = Connection(
            "dvm_test", "http://dvm.test",
            transport=httpx.MockTransport(answer), sleep=record_sleep,
        )
        sandbox = AsyncSandbox(connection, {"id": 5, "spec": {"name": "test"}}, input_offset=0)
        assert await sandbox.wait() == 0
        state = await connection.input("/sandboxes/5/input", b"abc", offset=0)
        assert state == {"length": 3}
        point = await sandbox.seek()
        assert point.event == 1
        await sandbox.close()

    asyncio.run(run())
    assert attempts == {"get": 4, "input": 2, "seek": 2}
    assert delays == [0.1, 0.25, 2.0, 0.1, 0.1]


def test_non_idempotent_posts_retry_only_before_execution_and_a_503_is_asked_again(monkeypatch, tmp_path):
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path))
    delays = []

    async def record_sleep(seconds):
        delays.append(seconds)

    calls = {"pause_connect": 0, "pause_read": 0, "pause_502": 0, "returning": 0, "exhaust": 0}

    def answer(request):
        path = request.url.path
        if path == "/api/sandboxes/1/pause":
            calls["pause_connect"] += 1
            if calls["pause_connect"] == 1:
                raise httpx.ConnectError("handshake failed", request=request)
            if calls["pause_connect"] == 2:
                return httpx.Response(429, text="rate limited", headers={"Retry-After": "99"})
            return httpx.Response(200, json={"state": {"kind": "paused"}})
        if path == "/api/sandboxes/2/pause":
            calls["pause_read"] += 1
            raise httpx.ReadError("reset after send", request=request)
        if path == "/api/sandboxes/3/pause":
            calls["pause_502"] += 1
            return httpx.Response(502, text="Bad Gateway")
        if path == "/api/sandboxes/4/fs/stat":
            calls["returning"] += 1
            return httpx.Response(
                503, json={"message": "the sandbox is returning to that point", "stop_error": "returning"}
            )
        if path == "/api/sandboxes/5":
            calls["exhaust"] += 1
            raise httpx.ConnectTimeout("timed out", request=request)
        raise AssertionError(path)

    async def run():
        connection = Connection(
            "dvm_test", "http://dvm.test",
            transport=httpx.MockTransport(answer), sleep=record_sleep,
        )
        await AsyncSandbox(connection, {"id": 1, "spec": {"name": "a"}}).pause()
        with pytest.raises(NetworkError):
            await AsyncSandbox(connection, {"id": 2, "spec": {"name": "b"}}).pause()
        with pytest.raises(ApiError) as gateway:
            await AsyncSandbox(connection, {"id": 3, "spec": {"name": "c"}}).pause()
        assert gateway.value.status == 502
        with pytest.raises(ApiError, match="returning to that point") as returning:
            await connection.json("GET", "/sandboxes/4/fs/stat")
        assert returning.value.status == 503
        with pytest.raises(NetworkError):
            await AsyncSandbox(connection, {"id": 5, "spec": {"name": "e"}}).state()
        await connection.close()

    asyncio.run(run())
    assert calls == {"pause_connect": 3, "pause_read": 1, "pause_502": 1, "returning": 5, "exhaust": 5}
    assert delays == [0.1, 5.0, 0.1, 0.25, 0.5, 1.0, 0.1, 0.25, 0.5, 1.0]

    login_calls = 0

    def login_answer(request):
        nonlocal login_calls
        login_calls += 1
        if login_calls == 1:
            raise httpx.ConnectError("offline", request=request)
        if request.url.path == "/api/cli-logins":
            return httpx.Response(201, json={
                "approve_url": "http://dvm.test/cli-login/p", "code": "BCDF-GHJK",
                "collect_token": "tok", "expires_at": 0,
            })
        if request.url.path == "/api/cli-logins/key":
            return httpx.Response(200, json={"key": {"id": 1, "name": "k", "ending": "aaaa"}, "secret": "dvm_" + "a" * 64})
        return httpx.Response(200, json={"login": "alice", "admin": False, "limits": None})

    login("http://dvm.test", open_browser=False, say=lambda _: None,
          transport=httpx.MockTransport(login_answer), sleep=record_sleep)
    assert login_calls == 4


def test_a_files_changes_are_asked_for_followed_as_theyre_made_then_downloaded():
    asked = []

    def made(state, length, path="/var/log/a.log"):
        return httpx.Response(
            200, json={"id": 9, "file": 42, "path": path, "state": state, "length": length}
        )

    def answer(request):
        path = request.url.path
        asked.append((request.method, path, dict(request.url.params)))
        if path == "/api/sandboxes/5/points/seek":
            return httpx.Response(200, json={
                "thread": 7, "process": 1, "operations": 10, "event": 10,
                "recording_ns": 500, "at": {"arrival": {"rip": "0x1"}}, "stats": {},
            })
        if path == "/api/sandboxes/5/fs/changes":
            if request.url.params["path"] == "/gone":
                return made({"kind": "failed", "reason": "dvm died"}, 0, "/gone")
            return made({"kind": "waiting"}, 0)
        if path == "/api/sandboxes/5/file-changes/9":
            if request.url.params["length"] == "0":
                return made({"kind": "making"}, 4)
            return made({"kind": "complete"}, 8)
        if path == "/api/sandboxes/5/file-changes/9/download":
            return httpx.Response(200, content=b"PAR1PAR1")
        raise AssertionError(f"unexpected path {path}")

    async def run():
        point = await sandbox_answered_by(answer).seek()
        assert await point.file_changes("/var/log/a.log") == b"PAR1PAR1"
        with pytest.raises(DvmError, match="changes of /gone couldn't be exported: dvm died"):
            await point.file_changes("/gone")

    asyncio.run(run())
    assert asked[1:5] == [
        ("POST", "/api/sandboxes/5/fs/changes",
         {"thread": "7", "event": "10", "path": "/var/log/a.log"}),
        ("GET", "/api/sandboxes/5/file-changes/9", {"length": "0"}),
        ("GET", "/api/sandboxes/5/file-changes/9", {"length": "4"}),
        ("GET", "/api/sandboxes/5/file-changes/9/download", {}),
    ]
