import assert from "node:assert/strict";
import { EventEmitter, once } from "node:events";
import { createServer } from "node:http";
import { test, type TestContext } from "node:test";
import {
  Client,
  ConflictError,
  NotFoundError,
  Sandbox,
  SandboxEndedError,
  type api,
} from "../src/index.ts";

function session(id: number, state: api.RunState, version: number): api.Sandbox {
  return {
    id,
    owner: null,
    spec: {
      product: "rle",
      name: "alpine", image: "alpine:3.20", entrypoint: null, command: [], environment: [],
      cpus: 1, memory_mib: 1024, seed: 0, network: { mode: "public" },
      keep_running: false,
    },
    run: {
      id, state, runner: "runner", created_at: 0, started_at: 0, ended_at: null, cost: 0,
      has_timeline: true, inspectable: true, branchable: false, outdated: false, version, spec_version: 0,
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

/** A request for a sandbox, with its `operation` after
 * `/api/sandboxes/{sandbox}/` and its body. */
interface Asked {
  method: string;
  sandbox: number;
  operation: string;
  url: URL;
  body: Buffer;
  json(value: unknown, status?: number): void;
}

/** Serves `answer` as dvm.run for the test, and the options that reach it. */
async function serve(t: TestContext, answer: (asked: Asked) => void) {
  const server = createServer(async (request, response) => {
    const url = new URL(request.url ?? "", "http://controller");
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk);
    const [, id, operation] = url.pathname.match(/^\/api\/sandboxes\/(\d+)\/?(.*)$/) ?? [];
    answer({
      method: request.method ?? "",
      sandbox: Number(id),
      operation: operation ?? url.pathname,
      url,
      body: Buffer.concat(chunks),
      json(value, status = 200) {
        response.writeHead(status, { "content-type": "application/json" });
        response.end(JSON.stringify(value));
      },
    });
  });
  server.listen(0, "127.0.0.1");
  t.after(() => {
    server.close();
    server.closeAllConnections();
  });
  await once(server, "listening");
  const address = server.address();
  assert.ok(address && typeof address !== "string");
  return { apiUrl: `http://127.0.0.1:${address.port}`, apiKey: "dvm_test" };
}

/** Sandbox 2, the next boot, queued when it's asked for, then running. */
const nextBoot = (polled: boolean) =>
  session(2, polled ? { kind: "running" } : { kind: "queued" }, polled ? 2 : 1);

test("a reboot is retried, answers a new handle, and leaves the old one on its recording", async (t) => {
  const reboots: number[] = [];
  const inputs: number[] = [];
  const reached = new EventEmitter();
  const options = await serve(t, ({ method, sandbox, operation, url, body, json }) => {
    const polled = url.searchParams.has("newer_than");
    switch (`${method} ${operation}`) {
      case "GET ":
        if (sandbox === 1) {
          const accepted = reboots.filter((id) => id === 1).length >= 2;
          return json(accepted ? session(1, { kind: "stopped" }, 3) : session(1, { kind: "running" }, 1));
        }
        if (sandbox === 2) return json(nextBoot(polled));
        return json(session(sandbox, { kind: "stopped" }, 3));
      case "GET boots":
        return json(boots(sandbox === 2));
      case "POST reboot":
        assert.equal(body.length, 0);
        reboots.push(sandbox);
        if (sandbox !== 1) return json({ message: `sandbox ${sandbox} is an earlier boot of its machine` }, 409);
        if (reboots.length === 1) return json({ message: "bad gateway" }, 502);
        return json(session(2, { kind: "queued" }, 1), 201);
      case "POST input":
        inputs.push(sandbox);
        reached.emit("input");
        if (sandbox === 1) return json({ message: "sandbox 1 has ended" }, 409);
        return json({ length: Number(url.searchParams.get("offset")) + body.length });
      case "GET output":
        return;
      default:
        assert.fail(`${method} ${url.pathname}`);
    }
  });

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

const OFFERED = "dvm-2026-12-20-1";

test("an upgrade sends only the release named, is retried, and answers its boot", async (t) => {
  const upgrades: string[] = [];
  const options = await serve(t, ({ method, sandbox, operation, url, body, json }) => {
    switch (`${method} ${operation}`) {
      case "GET ":
        return json(sandbox === 1 ? session(1, { kind: "running" }, 1) : nextBoot(url.searchParams.has("newer_than")));
      case "GET boots":
        return json(sandbox === 1 ? { ...boots(false), upgrade_to: OFFERED } : boots(true));
      case "POST upgrade": {
        const { release } = JSON.parse(body.toString()) as api.SandboxUpgrade;
        upgrades.push(release);
        if (release !== OFFERED) return json({ message: `${release} isn't offered to sandbox 1` }, 409);
        if (upgrades.length === 2) return json({ message: "bad gateway" }, 502);
        return json(session(2, { kind: "queued" }, 1), 201);
      }
      default:
        assert.fail(`${method} ${url.pathname}`);
    }
  });

  const first = await Sandbox.connect(1, options);
  const { upgrade_to } = await first.boots();
  assert.equal(upgrade_to, OFFERED);
  await assert.rejects(
    first.upgrade("dvm-2026-12-05-1"),
    (e) => e instanceof ConflictError && e.reason === "dvm-2026-12-05-1 isn't offered to sandbox 1",
  );
  const next = await first.upgrade(OFFERED);
  assert.deepEqual([first.id, next.id], [1, 2]);
  assert.deepEqual(upgrades, ["dvm-2026-12-05-1", OFFERED, OFFERED]);
  assert.equal((await next.boots()).upgrade_to, undefined);

  const client = await Client.open(options);
  assert.equal((await client.upgradeSandbox(1, OFFERED)).id, 2);
  assert.deepEqual(upgrades, ["dvm-2026-12-05-1", OFFERED, OFFERED, OFFERED]);
});

test("a controller without upgrades refuses one and reboots nothing", async (t) => {
  const asked: string[] = [];
  const options = await serve(t, ({ method, operation, json }) => {
    asked.push(`${method} ${operation}`);
    if (`${method} ${operation}` === "GET ") return json(session(1, { kind: "running" }, 1));
    return json({ message: "Not Found" }, 404);
  });
  const first = await Sandbox.connect(1, options);
  await assert.rejects(first.upgrade(OFFERED), NotFoundError);
  assert.deepEqual(asked, ["GET ", "POST upgrade"]);
});
