// A machine's files across a reboot. Needs dvm.run: DVM_API_KEY.

import { Sandbox } from "dvm-run";

const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

await using first = await Sandbox.create("alpine:3.20");

// docs:start reboot
await first.run("mkdir -p /srv && echo kept > /srv/notes");
await using rebooted = await first.reboot();
console.log(text(await rebooted.readFile("/srv/notes")));
console.log((await first.state()).kind);

const { machine, current, boots } = await rebooted.boots();
console.log(machine === first.id, current === rebooted.id, boots.length);
// docs:end reboot
