import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const cli = fileURLToPath(new URL("../src/cli.ts", import.meta.url));

function run(args: string[]) {
  const result = spawnSync(process.execPath, [cli, ...args], { encoding: "utf8", env: {} });
  assert.ifError(result.error);
  return result;
}

test("usage lists the CLI commands and rejects malformed or ambiguous requests locally", () => {
  const help = run(["--help"]);
  assert.equal(help.status, 0);
  for (const command of ["login", "ls", "exec", "shell"]) assert.ok(help.stdout.includes(command));
  for (const args of [
    ["shell", "0"], ["shell", "1e2"], ["shell", "7;uname"], ["shell", "9007199254740992"],
    ["ssh", "7"], ["ssh-proxy", "7", "worker"],
    ["shell", "3", "--no-browser"], ["ls", "--user", "guest"], ["exec", "7", "--"],
  ]) {
    const result = run(args);
    assert.equal(result.status, 2, result.stderr);
    assert.match(result.stderr, /Usage: dvm/);
  }
  assert.match(run(["shell", "7"]).stderr, /needs a terminal/);
});

test("exec preserves argv, stdout, stderr and the guest exit code", {
  skip: !process.env.DVM_API_KEY,
}, async () => {
  const { Sandbox } = await import("../src/index.ts");
  const vm = await Sandbox.create("alpine:3.20", { network: "none" });
  try {
    const result = spawnSync(process.execPath, [
      cli, "exec", String(vm.id), "--", "sh", "-c",
      'printf "%s" "$1"; printf "\\377" >&2; exit 7', "sh", "--user $HOME",
    ]);
    assert.ifError(result.error);
    assert.equal(result.status, 7, result.stderr.toString());
    assert.equal(result.stdout.toString(), "--user $HOME");
    assert.deepEqual(result.stderr, Buffer.from([255]));
  } finally {
    await vm.stop();
  }
});
