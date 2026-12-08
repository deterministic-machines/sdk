"""A first sandbox: run a command, write a file, stop, and read the file
back at the end of the recording. Needs dvm.run: DVM_API_KEY."""

# docs:start first
from dvm import Sandbox

with Sandbox.create("python:3.12") as sandbox:
    result = sandbox.run(["python", "-c", "print('hello from a sandbox')"])
    print(result.exit_code, result.stdout.decode(), end="")

    sandbox.write_file("/tmp/notes.txt", b"written before the end\n")
    sandbox.stop()

    point = sandbox.seek()
    print(point.read_file("/tmp/notes.txt").decode(), end="")
# docs:end first
