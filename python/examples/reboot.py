"""A machine's files across a reboot. Needs dvm.run: DVM_API_KEY."""

from dvm import Sandbox

with Sandbox.create("alpine:3.20") as first:
    # docs:start reboot
    first.run("mkdir -p /srv && echo kept > /srv/notes")
    with first.reboot() as rebooted:
        print(rebooted.read_file("/srv/notes").decode(), end="")
        print(first.state().kind)

        machine = rebooted.boots()
        print(machine["machine"] == first.id, machine["current"] == rebooted.id, len(machine["boots"]))
    # docs:end reboot
