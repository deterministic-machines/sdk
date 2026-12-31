"""An owner's evaluation of a sandbox, against a controller that serves
only sandbox 1, which exited 1."""

import asyncio
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from dvm import AsyncClient, AsyncSandbox, InvalidRequestError, Sandbox


def _run(evaluation=None):
    run = {
        "id": 1, "state": {"kind": "exited", "code": 1}, "runner": "runner",
        "created_at": 0, "started_at": 0, "ended_at": 0, "cost": 0, "has_timeline": True,
        "inspectable": True, "branchable": True, "outdated": False, "version": 2,
    }
    if evaluation is not None:
        run["evaluation"] = evaluation
    return run


class Controller(ThreadingHTTPServer):
    daemon_threads = True

    def __init__(self):
        super().__init__(("127.0.0.1", 0), _Handler)
        self.url = f"http://127.0.0.1:{self.server_address[1]}"
        self.put = []


class _Handler(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def _json(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        assert self.path == "/api/sandboxes/1", self.path
        self._json({
            "id": 1,
            "owner": None,
            "spec": {
                "name": "alpine", "image": "alpine:3.20", "entrypoint": None,
                "command": ["true"], "environment": [], "cpus": 1,
                "memory_mib": 1024, "seed": 0, "network": {"mode": "public"},
            },
            "run": _run(),
            "branched_from": None,
        })

    def do_PUT(self):
        assert self.path == "/api/sandboxes/1/evaluation", self.path
        evaluation = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        self.server.put.append(evaluation)
        self._json(_run(evaluation))


@pytest.fixture
def controller():
    served = Controller()
    threading.Thread(target=served.serve_forever, daemon=True).start()
    yield served
    served.shutdown()
    served.server_close()


def test_an_evaluation_is_put_as_given_and_kept_apart_from_the_exit_code(controller):
    keys = {"api_url": controller.url, "api_key": "dvm_test"}
    passed = {"label": "tests", "passed": True}
    failed = {"label": "tests", "passed": False, "detail": "2 failed\n\ttest_io"}

    async def check():
        client = AsyncClient(**keys)
        assert "evaluation" not in (await client.sandbox(1))["run"]
        assert await client.set_evaluation(1, passed) == _run(passed)
        with pytest.raises(InvalidRequestError, match="passed"):
            await client.set_evaluation(1, {"label": "tests"})

        sandbox = await AsyncSandbox.connect(1, **keys)
        assert await sandbox.wait() == 1
        evaluated = await sandbox.set_evaluation("tests", False, detail=failed["detail"])
        assert (evaluated["state"], evaluated["evaluation"]) == (
            {"kind": "exited", "code": 1},
            failed,
        )

    asyncio.run(check())
    blocking = Sandbox.connect(1, **keys)
    assert blocking.set_evaluation("tests", True)["evaluation"] == passed
    assert controller.put == [passed, failed, passed]
