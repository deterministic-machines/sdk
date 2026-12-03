// What a refusal is, as the SDK throws it. Needs dvm.run: DVM_API_KEY.

import { ApiError, InvalidRequestError, Sandbox, SandboxFailedError } from "dvm-run";

// docs:start errors
try {
  await using sandbox = await Sandbox.create("alpine:3.20", { command: ["true"], cpus: 64 });
  await sandbox.wait();
} catch (error) {
  if (error instanceof InvalidRequestError) console.log(error.status, error.reason);
  else if (error instanceof SandboxFailedError) console.log("dvm ended it:", error.reason);
  else if (error instanceof ApiError && error.status === 402) console.log("out of credit:", error.reason);
  else if (error instanceof ApiError && error.status === 403) console.log("not let in yet:", error.reason);
  else throw error;
}
// docs:end errors
