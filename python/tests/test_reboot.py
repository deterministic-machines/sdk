"""A machine's reboot, against a controller that serves only it."""

import asyncio
import json
import re
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

import pytest

from dvm import (
    AsyncClient,
    AsyncSandbox,
    ConflictError,
    NotFoundError,
    Sandbox,
    SandboxEndedError,
)

OFFERED = "dvm-2026-12-20-1"


def _session(sandbox, state, version):
    return {
        "id": sandbox,
        "owner": None,
        "spec": {
            "name": "alpine", "image": "alpine:3.20", "entrypoint": None,
            "command": [], "environment": [], "cpus": 1, "memory_mib": 1024,
            "seed": 0, "network": {"mode": "public"},
        },
        "run": {
            "id": sandbox, "state": state, "runner": "runner", "created_at": 0,
            "started_at": 0, "ended_at": None, "has_timeline": True,
            "inspectable": True, "branchable": False, "outdated": False,
            "version": version,
        },
        "branched_from": None,
    }


def _boots(can_reboot):
    return {
        "machine": 1,
        "current": 2,
        "boots": [{"sandbox": 1, "release": "0.9.1"}, {"sandbox": 2, "release": "0.9.1"}],
        "can_reboot": can_reboot,
    }


class Controller(ThreadingHTTPServer):
    """Machine 1: its first boot, 1, a running session until its reboot is
    accepted, then stopped; 2, the boot after it, queued when the reboot
    answers, then running; and any other, an earlier boot that can't
    reboot. Its first reboot of 1 is lost to a
    gateway. Each reboot asked for goes on ``reboots``, and the sandbox each
    input reaches on ``inputs``."""

    daemon_threads = True

    def __init__(self, handler):
        super().__init__(("127.0.0.1", 0), handler)
        self.url = f"http://127.0.0.1:{self.server_address[1]}"
        self.reboots = []
        self.upgrades = []
        self.inputs = []
        self.reached = threading.Condition()

    def input_reached(self, sandbox):
        with self.reached:
            self.inputs.append(sandbox)
            self.reached.notify_all()

    def inputs_reach(self, count):
        with self.reached:
            self.reached.wait_for(lambda: len(self.inputs) >= count)


class _Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def _json(self, value, status=200):
        body = json.dumps(value).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        url = urlsplit(self.path)
        polled = "newer_than" in parse_qs(url.query)
        sandbox, operation = re.fullmatch(r"/api/sandboxes/(\d+)/?(.*)", url.path).groups()
        sandbox = int(sandbox)
        if operation == "boots":
            return self._json(_boots(sandbox == 2))
        if operation == "output":
            return self.rfile.read(1)
        if sandbox == 1:
            if self.server.reboots.count(1) < 2:
                return self._json(_session(1, {"kind": "running"}, 1))
            return self._json(_session(1, {"kind": "stopped"}, 3))
        if sandbox == 2:
            state = {"kind": "running"} if polled else {"kind": "queued"}
            return self._json(_session(2, state, 2 if polled else 1))
        return self._json(_session(sandbox, {"kind": "stopped"}, 3))

    def do_POST(self):
        url = urlsplit(self.path)
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        sandbox, operation = re.fullmatch(r"/api/sandboxes/(\d+)/(.*)", url.path).groups()
        sandbox = int(sandbox)
        if operation == "reboot":
            assert body == b""
            self.server.reboots.append(sandbox)
            if sandbox != 1:
                return self._json(
                    {"message": f"sandbox {sandbox} is an earlier boot of its machine"}, 409
                )
            if len(self.server.reboots) == 1:
                return self._json({"message": "bad gateway"}, 502)
            return self._json(_session(2, {"kind": "queued"}, 1), 201)
        if operation == "input":
            self.server.input_reached(sandbox)
            if sandbox == 1:
                return self._json({"message": "sandbox 1 has ended"}, 409)
            offset = int(parse_qs(url.query)["offset"][0])
            return self._json({"length": offset + len(body)})
        raise AssertionError(self.path)


class _Upgrading(_Handler):
    """Machine 1 as for a reboot, its boot 1 offered ``OFFERED``. The first
    upgrade to it is lost to a gateway, and any other release is refused.
    Each release asked for goes on ``upgrades``."""

    def do_GET(self):
        if self.path == "/api/sandboxes/1/boots":
            return self._json({**_boots(False), "upgrade_to": OFFERED})
        super().do_GET()

    def do_POST(self):
        if self.path != "/api/sandboxes/1/upgrade":
            return super().do_POST()
        upgrade = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        upgrades = self.server.upgrades
        upgrades.append(upgrade["release"])
        if upgrade["release"] != OFFERED:
            return self._json({"message": f"{upgrade['release']} isn't offered to sandbox 1"}, 409)
        if upgrades.count(OFFERED) == 1:
            return self._json({"message": "bad gateway"}, 502)
        return self._json(_session(2, {"kind": "queued"}, 1), 201)


class _WithoutUpgrades(_Handler):
    """Machine 1 on a controller from before upgrades, which knows no such
    route."""

    def do_POST(self):
        if self.path.endswith("/upgrade"):
            return self.send_error(404)
        super().do_POST()


def _serve(handler):
    served = Controller(handler)
    threading.Thread(target=served.serve_forever, daemon=True).start()
    return served


@pytest.fixture
def controller():
    served = _serve(_Handler)
    yield served
    served.shutdown()
    served.server_close()


@pytest.fixture
def upgrading():
    served = _serve(_Upgrading)
    yield served
    served.shutdown()
    served.server_close()


def test_a_reboot_is_retried_answers_a_new_handle_and_leaves_the_old_one_on_its_recording(
    controller,
):
    keys = {"api_url": controller.url, "api_key": "dvm_test"}

    async def check():
        first = await AsyncSandbox.connect(1, **keys)
        assert (await first.state()).kind == "running"
        rebooted = await first.reboot()
        assert controller.reboots == [1, 1]
        assert (first.id, rebooted.id) == (1, 2)
        assert await first.boots() == _boots(False)
        assert await rebooted.boots() == _boots(True)
        client = AsyncClient(**keys)
        assert await client.sandbox_boots(2) == _boots(True)

        with pytest.raises(SandboxEndedError) as ended:
            await first.write_file("/notes", b"late")
        assert (ended.value.sandbox_id, ended.value.state.kind) == (1, "stopped")
        assert controller.inputs == [1]
        write = asyncio.ensure_future(rebooted.write_file("/notes", b"kept"))
        await asyncio.to_thread(controller.inputs_reach, 2)
        write.cancel()
        with pytest.raises(asyncio.CancelledError):
            await write
        assert controller.inputs == [1, 2]

        earlier = await AsyncSandbox.connect(9, **keys)
        with pytest.raises(ConflictError) as refused:
            await earlier.reboot()
        assert refused.value.message == "sandbox 9 is an earlier boot of its machine"
        with pytest.raises(ConflictError):
            await client.reboot_sandbox(9)
        assert controller.reboots == [1, 1, 9, 9]

    asyncio.run(check())


def test_a_blocking_reboot_answers_a_blocking_sandbox(controller):
    first = Sandbox.connect(1, api_url=controller.url, api_key="dvm_test")
    rebooted = first.reboot()
    assert isinstance(rebooted, Sandbox)
    assert rebooted.id == 2
    assert first.boots() == _boots(False)
    assert rebooted.boots()["current"] == 2


def test_an_upgrade_sends_only_the_release_named_is_retried_and_answers_its_boot(upgrading):
    keys = {"api_url": upgrading.url, "api_key": "dvm_test"}

    async def check():
        first = await AsyncSandbox.connect(1, **keys)
        offered = (await first.boots())["upgrade_to"]
        assert offered == OFFERED
        with pytest.raises(ConflictError) as refused:
            await first.upgrade("dvm-2026-12-05-1")
        assert refused.value.message == "dvm-2026-12-05-1 isn't offered to sandbox 1"
        upgraded = await first.upgrade(offered)
        assert (first.id, upgraded.id) == (1, 2)
        assert upgrading.upgrades == ["dvm-2026-12-05-1", OFFERED, OFFERED]
        assert "upgrade_to" not in await upgraded.boots()

        client = AsyncClient(**keys)
        assert (await client.upgrade_sandbox(1, OFFERED))["id"] == 2
        assert upgrading.reboots == []

    asyncio.run(check())


def test_a_blocking_upgrade_answers_a_blocking_sandbox(upgrading):
    first = Sandbox.connect(1, api_url=upgrading.url, api_key="dvm_test")
    upgraded = first.upgrade(OFFERED)
    assert isinstance(upgraded, Sandbox)
    assert upgraded.id == 2


def test_a_controller_without_upgrades_refuses_one_and_reboots_nothing():
    served = _serve(_WithoutUpgrades)
    try:
        first = Sandbox.connect(1, api_url=served.url, api_key="dvm_test")
        with pytest.raises(NotFoundError):
            first.upgrade(OFFERED)
        assert served.reboots == []
    finally:
        served.shutdown()
        served.server_close()
