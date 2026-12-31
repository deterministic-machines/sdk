"""Many branches at one point, against a controller that serves only them."""

import asyncio
import gc
import json
import re
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

import pytest

from dvm import (
    AsyncClient,
    AsyncSandbox,
    BranchedFrom,
    ConflictError,
    Sandbox,
    SandboxFailedError,
)


def _run(sandbox, state, version):
    return {
        "id": sandbox, "state": state, "runner": "runner", "created_at": 0,
        "started_at": 0, "ended_at": None, "cost": 0, "has_timeline": True,
        "inspectable": True, "branchable": True, "outdated": False,
        "version": version,
    }


def _sandbox(sandbox, state, version, recording_ns=...):
    branched = recording_ns is not ...
    return {
        "id": sandbox,
        "owner": None,
        "spec": {
            "name": "alpine", "image": "alpine:3.20", "entrypoint": None,
            "command": [] if branched else ["true"], "environment": [],
            "cpus": 1, "memory_mib": 1024, "seed": 0, "network": {"mode": "public"},
        },
        "run": _run(sandbox, state, version),
        "branched_from": {
            "sandbox": 1, "thread": 7, "event": 10, "recording_ns": recording_ns,
            "switched_at": None if recording_ns is None else 0,
        } if branched else None,
    }


HISTORY = {
    "root": 1,
    "nodes": [
        {"id": 1, "run": None, "branched_from": None, "requested": None, "length_us": None},
        {
            "id": 5,
            "run": _run(5, {"kind": "running"}, 2),
            "branched_from": {
                "sandbox": 1, "thread": 7, "event": 10, "recording_ns": 900, "switched_at": 0,
            },
            "requested": {"thread": 7, "event": 10},
            "length_us": 1500,
        },
    ],
}


class Controller(ThreadingHTTPServer):
    """Parent 1, its branches 5 (live), 7 (failing as it replays), and any
    other, queued for good. Each batch it makes is the next of ``batches``."""

    daemon_threads = True

    def __init__(self, batches):
        super().__init__(("127.0.0.1", 0), _Handler)
        self.url = f"http://127.0.0.1:{self.server_address[1]}"
        self.batches = list(batches)
        self.asked = []
        self.stops = []
        self.waiting = threading.Event()
        self._stopped = threading.Condition()

    def stop_asked(self, sandbox):
        with self._stopped:
            self.stops.append(sandbox)
            self._stopped.notify_all()

    def stops_reach(self, count):
        with self._stopped:
            self._stopped.wait_for(lambda: len(self.stops) >= count)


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
        sandbox = int(url.path.split("/")[3])
        if url.path.endswith("/history"):
            return self._json(HISTORY)
        if sandbox == 1:
            return self._json(_sandbox(1, {"kind": "exited", "code": 0}, 1))
        if sandbox == 5:
            return self._json(_sandbox(5, {"kind": "running"}, 2, 900))
        if sandbox == 7:
            failed = {"kind": "failed", "reason": "the replay diverged"}
            return self._json(_sandbox(7, failed if polled else {"kind": "running"}, 2 if polled else 1, None))
        if not polled:
            return self._json(_sandbox(sandbox, {"kind": "queued"}, 1, None))
        self.server.waiting.set()
        self.rfile.read(1)

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if stop := re.fullmatch(r"/api/sandboxes/(\d+)/stop", self.path):
            self.server.stop_asked(int(stop[1]))
            return self._json(_run(int(stop[1]), {"kind": "stopped"}, 3))
        if self.path == "/api/sandboxes/1/branches":
            self.server.asked.append(json.loads(body))
            return self._json({"sandboxes": self.server.batches.pop(0)}, 201)
        if self.path == "/api/sandboxes/1/points/seek":
            return self._json({
                "thread": 7, "process": 1, "operations": 10, "event": 10,
                "recording_ns": 500, "at": {"arrival": {"rip": "0x1"}}, "stats": {},
            })
        raise AssertionError(self.path)


@pytest.fixture
def controller(request):
    served = Controller(request.param)
    threading.Thread(target=served.serve_forever, daemon=True).start()
    yield served
    served.shutdown()
    served.server_close()


@pytest.mark.parametrize("controller", [[[5, 6, 7], [5, 6, 7], [8, 9]]], indirect=True)
def test_each_of_many_branches_runs_live_on_its_own_and_one_given_up_on_is_stopped(controller):
    keys = {"api_url": controller.url, "api_key": "dvm_test"}

    async def check():
        client = AsyncClient(**keys)
        at = {"thread": 7, "event": 10}
        assert await client.branch_many(1, {"at": at, "count": 3}) == {"sandboxes": [5, 6, 7]}
        assert await client.sandbox_history(1) == HISTORY

        parent = await AsyncSandbox.connect(1, **keys)
        assert await parent.history() == HISTORY
        five, six, seven = await parent.branch_many(7, 10, 3)
        assert [five.id, six.id, seven.id] == [5, 6, 7]
        waiting = asyncio.ensure_future(six.ready())
        await asyncio.to_thread(controller.waiting.wait)
        live = await five.ready()
        assert live.branched_from == BranchedFrom(sandbox=1, thread=7, event=10, recording_ns=900)
        with pytest.raises(SandboxFailedError) as failed:
            await seven.ready()
        assert (failed.value.sandbox_id, failed.value.reason) == (7, "the replay diverged")
        with pytest.raises(ConflictError):
            await seven.ready()
        waiting.cancel()
        with pytest.raises(asyncio.CancelledError):
            await waiting
        await asyncio.to_thread(controller.stops_reach, 2)
        await six.stop()
        assert sorted(controller.stops) == [6, 7]

        point = await parent.seek(thread=7, event=10)
        more = await point.branch_many(2)
        await asyncio.gather(*(branch.stop() for branch in more))
        assert sorted(controller.stops) == [6, 7, 8, 9]
        assert controller.asked == [{"at": at, "count": 3}] * 2 + [{"at": at, "count": 2}]

    asyncio.run(check())


@pytest.mark.parametrize("controller", [[[5, 6], [8]]], indirect=True)
def test_a_blocking_branch_no_one_readies_is_stopped_once_its_freed(controller):
    parent = Sandbox.connect(1, api_url=controller.url, api_key="dvm_test")
    assert parent.history() == HISTORY
    branches = parent.branch_many(7, 10, 2)
    assert [branch.id for branch in branches] == [5, 6]
    live = branches[0].ready()
    assert live.branched_from.recording_ns == 900
    del branches
    gc.collect()
    controller.stops_reach(1)
    [eight] = parent.seek(thread=7, event=10).branch_many(1)
    eight.stop()
    assert controller.stops == [6, 8]
