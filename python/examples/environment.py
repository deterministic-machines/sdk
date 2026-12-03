"""Variables for every process, for one command, and a secret. Needs
dvm.run: DVM_API_KEY."""

import os

from dvm import Sandbox

# docs:start environment
with Sandbox.create("alpine:3.20", env={"STAGE": "test", "LOG_LEVEL": "debug"}) as sandbox:
    print(sandbox.run('echo "$STAGE $LOG_LEVEL"').stdout)
    print(sandbox.run('echo "$STAGE"', env={"STAGE": "override"}).stdout)
    print(sandbox.spec["environment"])
# docs:end environment

# docs:start secret
token = os.environ.get("EXAMPLE_TOKEN", "not-a-real-token")
with Sandbox.create("alpine:3.20") as sandbox:
    result = sandbox.run('test -n "$TOKEN" && echo has a token', env={"TOKEN": token})
    print(result.stdout)
# docs:end secret
