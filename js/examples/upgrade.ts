// A machine's files on a newer dvm release, when dvm.run offers one.
// Needs dvm.run: DVM_API_KEY.

import { Sandbox } from "dvm-run";

await using machine = await Sandbox.create("alpine:3.20");

// docs:start upgrade
await machine.run("mkdir -p /srv && echo kept > /srv/notes");
const { upgrade_to } = await machine.boots();
if (upgrade_to === undefined) {
  console.log("no newer release is offered");
} else {
  await using upgraded = await machine.upgrade(upgrade_to);
  console.log(new TextDecoder().decode(await upgraded.readFile("/srv/notes")));
}
// docs:end upgrade
