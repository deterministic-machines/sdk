// Variables for every process, for one command, and a secret. Needs
// dvm.run: DVM_API_KEY.

import { Sandbox } from "dvm-run";

const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);

{
  // docs:start environment
  await using sandbox = await Sandbox.create("alpine:3.20", {
    env: { STAGE: "test", LOG_LEVEL: "debug" },
  });
  console.log(text((await sandbox.run('echo "$STAGE $LOG_LEVEL"')).stdout));
  console.log(text((await sandbox.run('echo "$STAGE"', { env: { STAGE: "override" } })).stdout));
  console.log(sandbox.spec.environment);
  // docs:end environment
}

{
  // docs:start secret
  const token = process.env.EXAMPLE_TOKEN ?? "not-a-real-token";
  await using sandbox = await Sandbox.create("alpine:3.20");
  const result = await sandbox.run('test -n "$TOKEN" && echo has a token', { env: { TOKEN: token } });
  console.log(text(result.stdout));
  // docs:end secret
}
