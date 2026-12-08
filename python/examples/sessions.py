"""Commands and files in a session. Needs dvm.run: DVM_API_KEY."""

from dvm import Sandbox

with Sandbox.create("python:3.12") as sandbox:
    # docs:start run
    result = sandbox.run(
        'echo "$GREETING from $(pwd) as $(whoami)"; cat',
        env={"GREETING": "hello"},
        cwd="/tmp",
        user="nobody",
        stdin=b"and this came in on stdin\n",
    )
    print(result.exit_code)
    print(result.stdout.decode(), end="")
    # docs:end run

    # docs:start start
    cat = sandbox.start(["cat"])
    cat.write_stdin(b"one ")
    cat.write_stdin(b"two\n")
    cat.close_stdin()
    print(cat.wait().stdout)

    sleeper = sandbox.start(["sleep", "600"])
    sleeper.signal(15)
    print(sleeper.wait().exit_code)
    # docs:end start

    # docs:start files
    sandbox.write_file("/tmp/hello.sh", b"#!/bin/sh\necho hello from a file\n", mode=0o755)
    print(sandbox.run(["/tmp/hello.sh"]).stdout)
    print(sandbox.read_file("/etc/os-release").decode().splitlines()[0])
    # docs:end files

    # docs:start stop
    sandbox.stop()
    print(sandbox.state().kind)
    print(sandbox.seek().read_file("/tmp/hello.sh").decode(), end="")
    # docs:end stop
