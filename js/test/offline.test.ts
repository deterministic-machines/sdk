import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createServer } from "node:http";
import { once } from "node:events";
import { test } from "node:test";
import { promisify } from "node:util";
import { Client, ConflictError, encodeFrame } from "../src/index.ts";

test("the Wasm client preserves bytes, refusal details and the live event stream", async (t) => {
  const server = createServer((request, response) => {
    assert.equal(request.headers.authorization, "Bearer dvm_test");
    switch (request.url) {
      case "/api/events?output=7":
        response.writeHead(200, { "content-type": "text/event-stream" });
        response.write(': heartbeat\r\n\r\ndata: {"ki');
        response.end('nd":"ready"}\r\n\r\n');
        break;
      case "/api/sandboxes/7/calls":
        response.end(JSON.stringify([{
          id: 5, request: { kind: "read", path: "/file" }, input_offset: 0, requested_at: 1,
          started_at: 2, ended_at: null, outcome: null, sent_bytes: 0, stdout_bytes: 15,
          stderr_bytes: 0, answers: { from: 23, to: 127 }, recent_from: 65, revision: 3,
        }]));
        break;
      case "/api/sandboxes/calls":
        assert.equal(request.method, "POST");
        response.end(JSON.stringify([{ sandbox: 7, calls: [] }]));
        break;
      case "/api/sandboxes/7/output?offset=123&stderr_offset=42":
        response.end(encodeFrame({ stdout: 2, stderr: 1, more: true, cut: true }, Uint8Array.of(255, 0, 10)));
        break;
      case "/api/sandboxes/7/files/1/download":
        response.end(Buffer.from([0, 255, 10]));
        break;
      case "/api/sandboxes/7/inspection/stops/2/files/1/download":
        response.writeHead(409);
        response.end(JSON.stringify({ message: "gone", stop_error: "not_held" }));
        break;
      default:
        assert.fail(request.url);
    }
  });
  server.listen(0, "127.0.0.1");
  t.after(() => {
    server.close();
    server.closeAllConnections();
  });
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address !== "string");
  const client = await Client.open({ apiUrl: `http://127.0.0.1:${address.port}`, apiKey: "dvm_test" });
  assert.equal((await client.sandboxCalls(7))[0]?.recent_from, 65);
  assert.deepEqual(await client.changedCalls([{ sandbox: 7, after: 3 }]), [{ sandbox: 7, calls: [] }]);
  assert.deepEqual(await client.sandboxOutputAfter(7, 123, 42), {
    stdout: Uint8Array.of(255, 0),
    stderr: Uint8Array.of(10),
  });
  assert.deepEqual(await client.fileContents(7, undefined, 1), Uint8Array.of(0, 255, 10));
  await assert.rejects(
    client.fileContents(7, 2, 1),
    (e) => e instanceof ConflictError && e.stopError === "not_held",
  );
  const events = client.events({ output: 7 });
  assert.deepEqual((await events.next()).value, { kind: "ready" });
  await events.return(undefined);
  const cancelled = AbortSignal.abort(new Error("closed"));
  assert.equal((await client.events({ output: 7 }, cancelled).next()).done, true);
  await assert.rejects(client.sandboxOutputAfter(7, 0, 0, cancelled), cancelled.reason);
  await assert.rejects(client.fileContents(7, undefined, 1, cancelled), cancelled.reason);
});

test("a film's header is asked alone and its frame kept as answered", async (t) => {
  const part = {
    film: { run: 9, screen: null, state: { kind: "complete" }, format: 1, length: 3 },
    offset: 0,
  };
  const asked: (string | undefined)[] = [];
  const server = createServer((request, response) => {
    asked.push(request.url);
    response.end(encodeFrame(part, Uint8Array.of(1, 2, 3)));
  });
  server.listen(0, "127.0.0.1");
  t.after(() => {
    server.close();
    server.closeAllConnections();
  });
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address !== "string");
  const client = await Client.open({ apiUrl: `http://127.0.0.1:${address.port}`, apiKey: "dvm_test" });
  assert.deepEqual(await client.filmHeader(7), { part, bytes: Uint8Array.of(1, 2, 3) });
  assert.deepEqual(asked, ["/api/sandboxes/7/film?header=true"]);
});

test("a script that still holds a sandbox ends once its commands did", async (t) => {
  const sandbox = {
    id: 7,
    owner: null,
    branched_from: null,
    spec: {
      name: "alpine", image: "alpine:3.20", entrypoint: null, command: [], environment: [],
      cpus: 1, memory_mib: 1024, seed: 0, network: { mode: "public" },
    },
    run: {
      id: 7, state: { kind: "running" }, runner: null, created_at: 0, started_at: 0, ended_at: null,
      has_timeline: false, inspectable: false, branchable: false, outdated: false, version: 1,
    },
  };
  const answers = Buffer.concat([
    encodeFrame({ id: 0, started: { pid: 1, argv: ["true"] } }, new Uint8Array()),
    encodeFrame({ id: 0, exited: { code: 0 } }, new Uint8Array()),
  ]);
  const server = createServer(async (request, response) => {
    const url = new URL(request.url ?? "", "http://dvm.test");
    if (url.pathname === "/api/sandboxes/7/input") {
      let length = Number(url.searchParams.get("offset"));
      for await (const bytes of request) length += bytes.length;
      response.end(JSON.stringify({ length }));
    } else if (url.pathname === "/api/sandboxes/7/output") {
      // Past the answers it waits for more, as dvm.run does.
      if (url.searchParams.get("offset") === "0")
        response.end(encodeFrame({ stdout: answers.length, stderr: 0, more: true, cut: false }, answers));
    } else response.end(JSON.stringify(sandbox));
  });
  server.listen(0, "127.0.0.1");
  t.after(() => {
    server.close();
    server.closeAllConnections();
  });
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address !== "string");
  const script = `
    import { Sandbox } from ${JSON.stringify(new URL("../src/index.ts", import.meta.url).href)};
    const options = { apiUrl: "http://127.0.0.1:${address.port}", apiKey: "dvm_test" };
    globalThis.held = await Sandbox.connect(7, options);
    console.log((await held.run(["true"])).exitCode);`;
  const ended = await promisify(execFile)(process.execPath, ["--input-type=module", "-e", script], {
    timeout: 4_000,
  });
  assert.equal(ended.stdout, "0\n");
});
