"""Where a sandbox may connect, and changing it as it runs. Needs dvm.run:
DVM_API_KEY."""

from dvm import Sandbox

# docs:start allowlist
with Sandbox.create("python:3.12", allow=["pypi.org", "*.pythonhosted.org"]) as sandbox:
    installed = sandbox.run(["pip", "install", "--quiet", "six"])
    print(installed.exit_code)

    sandbox.set_network("none")
    refused = sandbox.run(["pip", "download", "--quiet", "--no-deps", "--dest", "/tmp", "idna"])
    print(refused.exit_code)
    print(sandbox.spec["network"])
# docs:end allowlist

# docs:start none
with Sandbox.create("alpine:3.20", network="none") as sandbox:
    print(sandbox.run("wget -q -T 5 -O /dev/null http://example.com").exit_code)
# docs:end none
