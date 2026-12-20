import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";

test("exec preserves argv, stdout, stderr and the guest exit code", {
  skip: !process.env.DVM_API_KEY,
}, async () => {
  const { Sandbox } = await import("../src/index.ts");
  const vm = await Sandbox.create("alpine:3.20", { network: "none" });
  try {
    const result = spawnSync("dvm", [
      "exec", String(vm.id), "--", "sh", "-c",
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
