"""A machine's files on a newer dvm release, when dvm.run offers one.
Needs dvm.run: DVM_API_KEY."""

from dvm import Sandbox

with Sandbox.create("alpine:3.20") as machine:
    # docs:start upgrade
    machine.run("mkdir -p /srv && echo kept > /srv/notes")
    release = machine.boots().get("upgrade_to")
    if release is None:
        print("no newer release is offered")
    else:
        with machine.upgrade(release) as upgraded:
            print(upgraded.read_file("/srv/notes").decode(), end="")
    # docs:end upgrade
