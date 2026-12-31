"""The blocking API in a forked child, which has none of its parent's threads."""

import os
import signal
import sys

import pytest

from conftest import serving
from dvm import DvmError, Sandbox
from test_reboot import Controller, _Handler


@pytest.mark.skipif(sys.platform == "win32", reason="Windows can't fork")
@pytest.mark.filterwarnings("ignore:.*multi-threaded, use of fork:DeprecationWarning")
def test_a_forked_child_connects_anew():
    with serving(Controller(_Handler)) as controller:
        def connect(sandbox):
            return Sandbox.connect(sandbox, api_key="key", api_url=controller.url)

        parents = connect(1)
        child = os.fork()
        if child == 0:
            signal.alarm(10)  # A child that hangs ends too.
            try:
                with pytest.raises(DvmError, match="before this process forked"):
                    parents.state()
                del parents
                assert connect(1).state().kind == "running"
                os._exit(0)
            finally:
                os._exit(1)
        _, status = os.waitpid(child, 0)
        assert status == 0
        assert parents.state().kind == "running"
