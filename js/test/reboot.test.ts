import assert from "node:assert/strict";
import { EventEmitter, once } from "node:events";
import { createServer } from "node:http";
import { test } from "node:test";
import { Client, ConflictError, Sandbox, SandboxEndedError, type api } from "../src/index.ts";

function session(id: number, state: api.RunState, version: number): api.Sandbox {
  return {
    id,
    owner: null,
    spec: {
      name: "alpine", image: "alpine:3.20", entrypoint: null, command: [], environment: [],
      cpus: 1, memory_mib: 1024, seed: 0, network: { mode: "public" },
    },
    run: {
      id, state, runner: "runner", created_at: 0, started_at: 0, ended_at: null,
      has_timeline: true, inspectable: true, branchable: false, outdated: false, version,
    },
    branched_from: null,
  };
}

const boots = (canReboot: boolean): api.SandboxBoots => ({
  machine: 1,
  current: 2,
  boots: [
    { sandbox: 1, release: "0.9.1" },
    { sandbox: 2, release: "0.9.1" },
  ],
  can_reboot: canReboot,
});

test("a reboot is retried, answers a new handle, and leaves the old one on its recording", async (t) => {
  const reboots: number[] = [];
  const inputs: number[] = [];
  const reached = new EventEmitter();
  const server = createServer(async (request, response) => {
    const url = new URL(request.url ?? "", "http://controller");
    const json = (value: unknown, status = 200) => {
      response.writeHead(status, { "content-type": "application/json" });
      response.end(JSON.stringify(value));
    };
    let length = 0;
    for await (const chunk of request) length += chunk.length;
    const polled = url.searchParams.has("newer_than");
    const [, id, operation] = url.pathname.match(/^\/api\/sandboxes\/(\d+)\/?(.*)$/) ?? [];
    const sandbox = Number(id);
    switch (`${request.method} ${operation}`) {
      case "GET ":
        if (sandbox === 1) {
          const accepted = reboots.filter((id) => id === 1).length >= 2;
          return json(accepted ? session(1, { kind: "stopped" }, 3) : session(1, { kind: "running" }, 1));
        }
        if (sandbox === 2) return json(session(2, polled ? { kind: "running" } : { kind: "queued" }, polled ? 2 : 1));
        return json(session(sandbox, { kind: "stopped" }, 3));
      case "GET boots":
        return json(boots(sandbox === 2));
      case "POST reboot":
        assert.equal(length, 0);
        reboots.push(sandbox);
        if (sandbox !== 1) return json({ message: `sandbox ${sandbox} is an earlier boot of its machine` }, 409);
        if (reboots.length === 1) return json({ message: "bad gateway" }, 502);
        return json(session(2, { kind: "queued" }, 1), 201);
      case "POST input":
        inputs.push(sandbox);
        reached.emit("input");
        if (sandbox === 1) return json({ message: "sandbox 1 has ended" }, 409);
        return json({ length: Number(url.searchParams.get("offset")) + length });
      case "GET output":
        return;
      default:
        assert.fail(`${request.method} ${url.pathname}`);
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
  const options = { apiUrl: `http://127.0.0.1:${address.port}`, apiKey: "dvm_test" };

  const first = await Sandbox.connect(1, options);
  assert.equal((await first.state()).kind, "running");
  const next = await first.reboot();
  assert.deepEqual(reboots, [1, 1]);
  assert.equal(next.id, 2);
  assert.equal(first.id, 1);
  assert.deepEqual(await first.boots(), boots(false));
  assert.deepEqual(await next.boots(), boots(true));

  const client = await Client.open(options);
  assert.deepEqual(await client.sandboxBoots(2), boots(true));

  await assert.rejects(
    first.writeFile("/notes", new TextEncoder().encode("late")),
    (e) => e instanceof SandboxEndedError && e.sandboxId === 1 && e.state.kind === "stopped",
  );
  assert.deepEqual(inputs, [1]);
  const giveUp = new AbortController();
  const write = next.writeFile("/notes", new TextEncoder().encode("kept"), { signal: giveUp.signal });
  while (inputs.length < 2) await once(reached, "input");
  giveUp.abort(new Error("enough"));
  await assert.rejects(write, /enough/);
  assert.deepEqual(inputs, [1, 2]);

  const earlier = await Sandbox.connect(9, options);
  await assert.rejects(
    earlier.reboot(),
    (e) => e instanceof ConflictError && e.reason === "sandbox 9 is an earlier boot of its machine",
  );
  await assert.rejects(client.rebootSandbox(9), ConflictError);
  assert.deepEqual(reboots, [1, 1, 9, 9]);
});
