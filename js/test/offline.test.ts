import assert from "node:assert/strict";
import { createServer } from "node:http";
import { once } from "node:events";
import { test } from "node:test";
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
