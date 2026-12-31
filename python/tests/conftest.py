import os
import threading
from contextlib import contextmanager

import pytest


IMAGE = "alpine:3.20"


@contextmanager
def serving(server):
    """``server`` answering beside the test, until its end."""
    # Stopping it waits for its next poll, by default half a second.
    serve = threading.Thread(target=server.serve_forever, args=[0.01], daemon=True)
    serve.start()
    try:
        yield server
    finally:
        server.shutdown()
        server.server_close()


def pytest_configure(config):
    config.addinivalue_line("markers", "platform: needs DVM_API_URL and DVM_API_KEY")


def pytest_collection_modifyitems(config, items):
    if os.environ.get("DVM_API_KEY"):
        return
    skip = pytest.mark.skip(
        reason="needs dvm.run, or a controller and a runner: DVM_API_URL and DVM_API_KEY"
    )
    for item in items:
        if "platform" in item.keywords:
            item.add_marker(skip)
