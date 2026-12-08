// A first sandbox: run a command, write a file, stop, and read the file back
// at the end of the recording. Needs dvm.run: DVM_API_KEY.

// docs:start first
import { Sandbox } from "dvm-run";

await using sandbox = await Sandbox.create("python:3.12");
const result = await sandbox.run(["python", "-c", "print('hello from a sandbox')"]);
console.log(result.exitCode, new TextDecoder().decode(result.stdout));

await sandbox.writeFile("/tmp/notes.txt", new TextEncoder().encode("written before the end\n"));
await sandbox.stop();

const point = await sandbox.seek();
console.log(new TextDecoder().decode(await point.readFile("/tmp/notes.txt")));
// docs:end first
