import assert from "node:assert/strict";
import { mkdtemp, rm, stat, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { Client } from "../src/index.ts";
import { saveKey, savedKey } from "../src/credentials.ts";
import { withEnvironment } from "./environment.ts";

test("keys are scoped to each service and the credentials file is private", async (t) => {
  const config = await mkdtemp(join(tmpdir(), "dvm-login-"));
  t.after(() => rm(config, { recursive: true, force: true }));
  await withEnvironment({ XDG_CONFIG_HOME: config, DVM_API_KEY: undefined }, async () => {
    const apiUrl = "http://dvm.test";
    await assert.rejects(Client.open({ apiUrl }), /no API key/);
    const file = await saveKey(apiUrl + "/", "dvm_a");
    await saveKey("http://other.test", "dvm_b");
    assert.equal((await stat(file)).mode & 0o777, 0o600);
    assert.equal(await savedKey(apiUrl), "dvm_a");
    assert.equal(await savedKey("http://other.test"), "dvm_b");
    await writeFile(file, "not json");
    await assert.rejects(Client.open({ apiUrl }), /delete it, and log in again/);
    await Client.open({ apiUrl, apiKey: "explicit" });
    await withEnvironment({ DVM_API_KEY: "env" }, async () => {
      await Client.open({ apiUrl });
    });
  });
});
