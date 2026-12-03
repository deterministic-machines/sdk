// A sandbox that is one run of a program. Needs dvm.run: DVM_API_KEY.

import { Sandbox } from "dvm-run";

const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

{
  // docs:start program
  await using sandbox = await Sandbox.create("alpine:3.20", {
    command: ["sh", "-c", "echo out; echo err >&2; exit 3"],
    name: "exits-three",
    cpus: 2,
    memoryMib: 2048,
    seed: 7,
  });
  console.log(await sandbox.wait());
  const output = await sandbox.output();
  console.log(text(output.stdout));
  console.log(text(output.stderr));
  console.log((await sandbox.state()).kind);
  // docs:end program
}

{
  // docs:start entrypoint
  await using sandbox = await Sandbox.create("alpine:3.20", {
    entrypoint: "sh",
    command: ["-c", "uname -a"],
  });
  await sandbox.wait();
  console.log(text((await sandbox.output()).stdout));
  // docs:end entrypoint
}

{
  // docs:start lifecycle
  await using sandbox = await Sandbox.create("alpine:3.20", {
    command: ["sh", "-c", "while :; do :; done"],
  });
  await sandbox.pause();
  console.log((await sandbox.state()).kind);
  await sandbox.resume();

  const elsewhere = await Sandbox.connect(sandbox.id);
  await elsewhere.stop();
  console.log((await sandbox.state()).kind);
  // docs:end lifecycle
}
