// Where a sandbox may connect, and changing it as it runs. Needs dvm.run:
// DVM_API_KEY.

import { Sandbox } from "dvm-run";

{
  // docs:start allowlist
  await using sandbox = await Sandbox.create("python:3.12", {
    allow: ["pypi.org", "*.pythonhosted.org"],
  });
  const installed = await sandbox.run(["pip", "install", "--quiet", "six"]);
  console.log(installed.exitCode);

  await sandbox.setNetwork("none");
  const refused = await sandbox.run(["pip", "download", "--quiet", "--no-deps", "--dest", "/tmp", "idna"]);
  console.log(refused.exitCode);
  console.log(sandbox.spec.network);
  // docs:end allowlist
}

{
  // docs:start none
  await using sandbox = await Sandbox.create("alpine:3.20", { network: "none" });
  console.log((await sandbox.run("wget -q -T 5 -O /dev/null http://example.com")).exitCode);
  // docs:end none
}
