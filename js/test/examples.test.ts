import { execFile } from "node:child_process";
import { readdirSync } from "node:fs";
import { test } from "node:test";
import { promisify } from "node:util";

// The docs site's examples (examples/), which `npm run check` type-checks,
// each run against a platform with a real dvm. Node 22 can't parse
// `await using`.
const examples = new URL("../examples/", import.meta.url);
const hooks = new URL("./dvm-run-source.ts", import.meta.url).pathname;
const major = Number(process.versions.node.split(".")[0]);
const platform = !process.env.DVM_API_KEY
  ? { skip: "needs DVM_API_URL and DVM_API_KEY" }
  : process.env.DVM_TEST_IN_DVM !== "1"
    ? { skip: "reads its recording back, which only a real dvm keeps" }
    : major < 24
      ? { skip: "needs Node 24 for `await using`" }
      : {};

for (const name of readdirSync(examples).filter((name) => name.endsWith(".ts"))) {
  test(`the example ${name} runs`, platform, async () => {
    const run = promisify(execFile);
    const file = new URL(name, examples).pathname;
    await run(process.execPath, ["--import", hooks, file], { timeout: 30_000 });
  });
}
