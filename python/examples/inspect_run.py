"""Inspecting a finished run: seek, step, read files there. Needs dvm.run:
DVM_API_KEY."""

from dvm import Sandbox

# docs:start run
with Sandbox.create("alpine:3.20") as sandbox:
    sandbox.run("echo first > /tmp/state; echo second > /tmp/state")
    sandbox.stop()
# docs:end run

    # docs:start seek
    end = sandbox.seek()
    print(end.thread, end.event, end.ns, end.at.kind)
    print(end.read_file("/tmp/state"))
    # docs:end seek

    # docs:start files
    for entry in end.list_dir("/tmp"):
        print(entry.name, entry.type)
    status = end.stat("/tmp/state")
    print(status.type, status.size, oct(status.mode), status.mtime)
    # docs:end files

    # docs:start step
    point = sandbox.seek(at_ns=0, watch=["file-syscalls", "syscall:execve"])
    marks = []
    while point is not None and len(marks) < 20:
        print(point.thread, point.event, point.at.kind, point.at.name)
        marks.append((point.thread, point.event))
        point = point.step()
    # docs:end step

    # docs:start back
    thread, event = marks[-1]
    again = sandbox.seek(thread=thread, event=event)
    print(again.at.name, [argument.value for argument in again.at.decoded])
    # docs:end back
