// Giving up on a call with an AbortSignal. Needs dvm.run: DVM_API_KEY.

import { Sandbox } from "dvm-run";

await using sandbox = await Sandbox.create("alpine:3.20");

// docs:start abort
const server = await sandbox.start(["sleep", "600"]);
try {
  await server.wait({ signal: AbortSignal.timeout(5_000) });
} catch (error) {
  if (!(error instanceof DOMException && error.name === "TimeoutError")) throw error;
  await server.signal(9);
  console.log((await server.wait()).exitCode);
}
// docs:end abort
