// Commands and files in a session. Needs dvm.run: DVM_API_KEY.

import { Sandbox } from "dvm-run";

const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
const bytes = (text: string) => new TextEncoder().encode(text);

await using sandbox = await Sandbox.create("python:3.12");

// docs:start run
const result = await sandbox.run('echo "$GREETING from $(pwd) as $(whoami)"; cat', {
  env: { GREETING: "hello" },
  cwd: "/tmp",
  user: "nobody",
  stdin: bytes("and this came in on stdin\n"),
});
console.log(result.exitCode);
console.log(text(result.stdout));
// docs:end run

// docs:start start
const cat = await sandbox.start(["cat"]);
await cat.writeStdin(bytes("one "));
await cat.writeStdin(bytes("two\n"));
await cat.closeStdin();
console.log(text((await cat.wait()).stdout));

const sleeper = await sandbox.start(["sleep", "600"]);
await sleeper.signal(15);
console.log((await sleeper.wait()).exitCode);
// docs:end start

// docs:start files
await sandbox.writeFile("/tmp/hello.sh", bytes("#!/bin/sh\necho hello from a file\n"), { mode: 0o755 });
console.log(text((await sandbox.run(["/tmp/hello.sh"])).stdout));
console.log(text(await sandbox.readFile("/etc/os-release")).split("\n")[0]);
// docs:end files

// docs:start stop
await sandbox.stop();
console.log((await sandbox.state()).kind);
console.log(text(await (await sandbox.seek()).readFile("/tmp/hello.sh")));
// docs:end stop
