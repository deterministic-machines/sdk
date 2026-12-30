import assert from "node:assert/strict";
import { test } from "node:test";
import { Client, AuthenticationError, InvalidRequestError, Sandbox, SandboxEndedError } from "../src/index.ts";
const IMAGE = "alpine:3.20";
const platform = process.env.DVM_API_KEY ? {} : { skip: "needs DVM_API_URL and DVM_API_KEY" };

/** As `await using` does at the scope's end; Node 22 can't parse it. */
async function withSandbox(making: Promise<Sandbox>, use: (sandbox: Sandbox) => Promise<void>): Promise<void> {
  const sandbox = await making;
  try {
    await use(sandbox);
  } finally {
    await sandbox[Symbol.asyncDispose]();
  }
}

test("the dashboard client reads the account, watches events and validates a form", platform, async () => {
  const client = await Client.open();
  assert.ok((await client.me()).login);
  const stream = client.events();
  try {
    assert.equal((await stream.next()).value?.kind, "ready");
    assert.ok(Array.isArray((await client.sandboxes()).sandboxes));
    const result = await client.checkForm({
      name: "", image: IMAGE, entrypoint: "", command: "echo hello",
      environment: [], cpus: 1, memory_mib: 1024, seed: "7",
    });
    assert.equal(result.kind, "valid");
    if (result.kind === "valid") assert.deepEqual(result.draft.command, ["echo", "hello"]);
    await assert.rejects(client.apiKeys(), { status: 403 });
    await assert.rejects(client.sshAccess(), { status: 403 });
    await assert.rejects(client.githubSshKeys(), { status: 403 });
    await assert.rejects(client.importGithubSshKeys([]), { status: 403 });
  } finally {
    await stream.return(undefined);
  }
});

test("command output streams through EOF without mixing in another command", platform, async () => {
  await withSandbox(Sandbox.create(IMAGE), async (sandbox) => {
    const client = await Client.open();
    const input = client.commandInput(sandbox.id);
    const id = await input.run({ argv: ["cat"], stdin: true });
    const seen: Uint8Array[] = [];
    const output = client.commandOutput(sandbox.id, id, (bytes) => { seen.push(bytes); });
    const a = Uint8Array.of(0, 255, 1);
    const b = Uint8Array.of(2, 10);
    await input.stdin(id, a);
    let received = false;
    for await (const event of client.events({ output: sandbox.id })) {
      if (event.kind !== "call" || event.call.id !== id) continue;
      if (event.call.answers) await output.through(event.call.answers);
      if (!received && Buffer.concat(seen).length === a.length) {
        received = true;
        await input.run({ argv: ["echo", "another command"] });
        await input.stdin(id, b);
        await input.closeStdin(id);
      }
      if (event.call.outcome) {
        assert.deepEqual(event.call.outcome, { kind: "exited", code: 0 });
        break;
      }
    }
    assert.deepEqual(Buffer.concat(seen), Buffer.concat([a, b]));
  });
});

test("a program returns its output and exit code and can seek", platform, async () => {
  const command = ["sh", "-c", "printf 'out\\377'; echo err >&2; exit 3"];
  await withSandbox(Sandbox.create(IMAGE, { command, seed: 7 }), async (sandbox) => {
    assert.equal(await sandbox.wait(), 3);
    const output = await sandbox.output();
    assert.deepEqual(output, { stdout: new Uint8Array(Buffer.from("out\xfferr\n", "latin1")), stderr: new Uint8Array() });
    assert.deepEqual([(await sandbox.state()).kind, sandbox.spec.seed, sandbox.spec.name], ["exited", 7, "alpine"]);
    const p1 = await sandbox.seek({ atNs: 0, watch: ["processes"] });
    const p2 = await p1.step();
    assert.ok(p2 !== null);
    assert.notDeepEqual([p2.thread, p2.event], [p1.thread, p1.event]);
    const end = await sandbox.seek();
    assert.ok(end.operations > 0);
    assert.equal((await end.stat("/")).type, "directory");
    assert.ok((await p1.listDir("/")).length > 0);
  });
});

test("entrypoint and environment", platform, async () => {
  const options = { entrypoint: "sh", command: ["-c", 'printf "%s" "$A"'], env: { A: "a  b" } };
  await withSandbox(Sandbox.create(IMAGE, options), async (sandbox) => {
    assert.equal(await sandbox.wait(), 0);
    assert.equal(new TextDecoder().decode((await sandbox.output()).stdout), "a  b");
  });
});

test("pause resume connect and stop", platform, async () => {
  const command = ["sh", "-c", "while :; do :; done"];
  await withSandbox(Sandbox.create(IMAGE, { command, name: "stopped" }), async (sandbox) => {
    const connected = await Sandbox.connect(sandbox.id);
    await connected.pause();
    assert.equal((await sandbox.state()).kind, "paused");
    await connected.resume();
    assert.equal((await sandbox.state()).kind, "running");
    await connected.stop();
    await connected.stop();
    await assert.rejects(sandbox.wait(), SandboxEndedError);
    assert.ok((await sandbox.seek()).operations > 0);
  });
});

test("refusals are typed", platform, async () => {
  await assert.rejects(Sandbox.create("Not An Image"), InvalidRequestError);
  await assert.rejects(Sandbox.create(IMAGE, { apiKey: "dvm_not-a-key" }), AuthenticationError);
});

test("a command session ends with a whole recording", platform, async () => {
  const path = `/tmp/dvm-js-${crypto.randomUUID()}`;
  let id = 0;
  let capturedSandbox!: Sandbox;
  await withSandbox(Sandbox.create(IMAGE, { env: { A: "inherited" } }), async (sandbox) => {
    capturedSandbox = sandbox;
    id = sandbox.id;
    const result = await sandbox.run(["sh", "-c", "printf '%s ' \"$A\"; pwd; printf err >&2"],
      { env: { A: "command" }, cwd: "/tmp" });
    assert.deepEqual(result, { exitCode: 0, stdout: new TextEncoder().encode("command /tmp\n"), stderr: new TextEncoder().encode("err") });
    assert.equal((await sandbox.run("exit 3")).exitCode, 3);
    assert.equal(new TextDecoder().decode((await sandbox.run('printf "%s" "$A"')).stdout), "inherited");
    const stdin = new Uint8Array([104, 105, 0, 255, 10]);
    assert.deepEqual((await sandbox.run(["cat"], { stdin })).stdout, stdin);
    const data = Uint8Array.from({ length: 102400 }, (_, i) => i % 256);
    await sandbox.writeFile(path, data, { mode: 0o600 });
    assert.deepEqual(await sandbox.readFile(path), data);
    const server = await sandbox.start(["sh", "-c", "while :; do :; done"]);
    assert.equal(new TextDecoder().decode((await sandbox.run("printf concurrent")).stdout), "concurrent");
    await server.signal(15); assert.equal((await server.wait()).exitCode, 143);
    const cat = await sandbox.start(["cat"]);
    await cat.writeStdin(new TextEncoder().encode("from the handle")); await cat.closeStdin();
    assert.equal(new TextDecoder().decode((await cat.wait()).stdout), "from the handle");
    await sandbox.run(["rm", path]);
    assert.match(new TextDecoder().decode((await sandbox.output()).stdout), /"started"/);
    const connected = await Sandbox.connect(id);
    assert.equal(new TextDecoder().decode((await connected.run("printf connected")).stdout), "connected");
  });
  assert.equal((await capturedSandbox.state()).kind, "stopped");
  if (process.env.DVM_TEST_SESSION_INSPECT === "1") {
    const start = await capturedSandbox.seek({ atNs: 1, watch: ["file-syscalls"] });
    const next = await start.step();
    assert.ok(next !== null);
    assert.notDeepEqual([next.thread, next.event], [start.thread, start.event]);
    assert.ok((await (await capturedSandbox.seek()).listDir("/")).length > 0);
  }
});

// The stand-in dvm runs a program on the host, and its tree has /blob.bin.
test("a file's changes come as a Parquet file", platform, async () => {
  const [command, path] = process.env.DVM_TEST_IN_DVM === "1"
    ? [["sh", "-c", "echo changed > /tmp/changed"], "/tmp/changed"]
    : [["true"], "/blob.bin"];
  await withSandbox(Sandbox.create(IMAGE, { command }), async (sandbox) => {
    assert.equal(await sandbox.wait(), 0);
    const point = await sandbox.seek();
    const parquet = await point.fileChanges(path);
    const magic = new TextEncoder().encode("PAR1");
    assert.ok(parquet.length > 2 * magic.length);
    assert.deepEqual([parquet.subarray(0, 4), parquet.subarray(-4)], [magic, magic]);
    assert.deepEqual(await point.fileChanges(path), parquet);
  });
});

test("new methods refuse a sandbox with a command", platform, async () => {
  await withSandbox(Sandbox.create(IMAGE, { command: ["true"] }), async (sandbox) => {
    for (const call of [() => sandbox.run("true"), () => sandbox.start("true"),
      () => sandbox.writeFile("/tmp/a", new Uint8Array([104, 105])), () => sandbox.readFile("/tmp/a")]) {
      await assert.rejects(call(), /supplied program/);
    }
  });
});

test("a Compose service can stop independently while a peer keeps its files", {
  ...platform, skip: platform.skip || process.env.DVM_TEST_IN_DVM !== "1",
}, async () => {
  const compose = {
    main: "main",
    services: {
      main: { image: IMAGE, command: ["sleep", "3600"] },
      peer: { image: "python:3.12-slim", command: ["sleep", "3600"], user: "65534" },
    },
  };
  await withSandbox(Sandbox.create(IMAGE, { compose }), async (sandbox) => {
    await assert.rejects(sandbox.service("typo"), /unknown service/);
    const peer = await sandbox.service("peer");
    assert.equal(new TextDecoder().decode((await peer.run("id -u")).stdout).trim(), "65534");
    const data = new Uint8Array([0, 2, 255]);
    await peer.writeFile("/tmp/proof", data);
    await assert.rejects(sandbox.readFile("/tmp/proof"));
    await sandbox.stopService("main");
    assert.deepEqual(await peer.readFile("/tmp/proof"), data);
    await peer.stop();
  });
});
