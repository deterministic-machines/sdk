// Inspecting a finished run: seek, step, read files there. Needs dvm.run:
// DVM_API_KEY.

import { Sandbox, type SandboxPoint } from "dvm-run";

// docs:start run
await using sandbox = await Sandbox.create("alpine:3.20");
await sandbox.run("echo first > /tmp/state; echo second > /tmp/state");
await sandbox.stop();
// docs:end run

// docs:start seek
const end = await sandbox.seek();
console.log(end.thread, end.event, end.ns, end.at.kind);
console.log(new TextDecoder().decode(await end.readFile("/tmp/state")));
// docs:end seek

// docs:start files
for (const entry of await end.listDir("/tmp")) console.log(entry.name, entry.type);
const status = await end.stat("/tmp/state");
console.log(status.type, status.size, status.mode.toString(8), status.mtime);
// docs:end files

// docs:start step
let point: SandboxPoint | null = await sandbox.seek({ atNs: 0, watch: ["file-syscalls", "syscall:execve"] });
const marks: [number, number][] = [];
while (point !== null && marks.length < 20) {
  console.log(point.thread, point.event, point.at.kind, point.at.name);
  marks.push([point.thread, point.event]);
  point = await point.step();
}
// docs:end step

// docs:start back
const [thread, event] = marks.at(-1)!;
const again = await sandbox.seek({ thread, event });
console.log(again.at.name, again.at.decoded?.map((argument) => argument.value));
// docs:end back
