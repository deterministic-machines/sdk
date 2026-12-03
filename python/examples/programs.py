"""A sandbox that is one run of a program. Needs dvm.run: DVM_API_KEY."""

from dvm import Sandbox

# docs:start program
with Sandbox.create(
    "alpine:3.20",
    command=["sh", "-c", "echo out; echo err >&2; exit 3"],
    name="exits-three",
    cpus=2,
    memory_mib=2048,
    seed=7,
) as sandbox:
    print(sandbox.wait())
    output = sandbox.output()
    print(output.stdout)
    print(output.stderr)
    print(sandbox.state().kind)
# docs:end program

# docs:start entrypoint
with Sandbox.create("alpine:3.20", entrypoint="sh", command=["-c", "uname -a"]) as sandbox:
    sandbox.wait()
    print(sandbox.output().stdout.decode(), end="")
# docs:end entrypoint

# docs:start lifecycle
with Sandbox.create("alpine:3.20", command=["sh", "-c", "while :; do :; done"]) as sandbox:
    sandbox.pause()
    print(sandbox.state().kind)
    sandbox.resume()

    elsewhere = Sandbox.connect(sandbox.id)
    elsewhere.stop()
    elsewhere.close()
    print(sandbox.state().kind)
# docs:end lifecycle
