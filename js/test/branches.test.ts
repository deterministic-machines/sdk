import assert from "node:assert/strict";
import { EventEmitter, once } from "node:events";
import { createServer, type IncomingMessage } from "node:http";
import { test } from "node:test";
import { Client, ConflictError, Sandbox, SandboxFailedError, type api } from "../src/index.ts";

function run(id: number, state: api.RunState, version: number): api.Run {
  return {
    id, state, runner: "runner", created_at: 0, started_at: 0, ended_at: null, cost: 0,
    has_timeline: true, inspectable: true, branchable: true, outdated: false, version, spec_version: 0,
  };
}

function sandbox(id: number, state: api.RunState, version: number, recordingNs?: number | null): api.Sandbox {
  return {
    id,
    owner: null,
    spec: {
      product: "rle",
      name: "alpine", image: "alpine:3.20", entrypoint: null, command: recordingNs === undefined ? ["true"] : [],
      environment: [], cpus: 1, memory_mib: 1024, seed: 0, network: { mode: "public" },
      keep_running: false,
    },
    run: run(id, state, version),
    branched_from: recordingNs === undefined
      ? null
      : { sandbox: 1, thread: 7, event: 10, recording_ns: recordingNs, switched_at: recordingNs && 0 },
  };
}

const history: api.SandboxHistory = {
  root: 1,
  nodes: [
    { id: 1, run: null, branched_from: null, requested: null, length_us: null },
    {
      id: 5,
      run: run(5, { kind: "running" }, 2),
      branched_from: { sandbox: 1, thread: 7, event: 10, recording_ns: 900, switched_at: 0 },
      requested: { thread: 7, event: 10 },
      length_us: 1500,
    },
  ],
};

async function body(request: IncomingMessage): Promise<string> {
  let text = "";
  for await (const chunk of request) text += chunk;
  return text;
}

test("many branches are one request, each runs live on its own, and one given up on is stopped", async (t) => {
  const asked: unknown[] = [];
  const stops: number[] = [];
  const stopped = new EventEmitter();
  let sixWaits!: () => void;
  const sixWaiting = new Promise<void>((resolve) => (sixWaits = resolve));
  const batches = [[5, 6, 7], [5, 6, 7], [8, 9]];
  const server = createServer(async (request, response) => {
    const url = new URL(request.url ?? "", "http://controller");
    const json = (value: unknown, status = 200) => {
      response.writeHead(status, { "content-type": "application/json" });
      response.end(JSON.stringify(value));
    };
    const polled = url.searchParams.has("newer_than");
    const path = `${request.method} ${url.pathname}`;
    const stop = path.match(/^POST \/api\/sandboxes\/(\d+)\/stop$/);
    if (stop) {
      stops.push(Number(stop[1]));
      stopped.emit("stop");
      return json(run(Number(stop[1]), { kind: "stopped" }, 3));
    }
    switch (path) {
      case "GET /api/sandboxes/1":
        return json(sandbox(1, { kind: "exited", code: 0 }, 1));
      case "POST /api/sandboxes/1/points/seek":
        return json({
          thread: 7, process: 1, operations: 10, event: 10, recording_ns: 500,
          at: { arrival: { rip: "0x1" } }, stats: {},
        });
      case "POST /api/sandboxes/1/branches":
        asked.push(JSON.parse(await body(request)));
        return json({ sandboxes: batches.shift() }, 201);
      case "GET /api/sandboxes/1/history":
        return json(history);
      case "GET /api/sandboxes/5":
        return json(sandbox(5, { kind: "running" }, 2, 900));
      case "GET /api/sandboxes/6":
        if (!polled) return json(sandbox(6, { kind: "queued" }, 1, null));
        sixWaits();
        return;
      case "GET /api/sandboxes/7":
        return polled
          ? json(sandbox(7, { kind: "failed", reason: "the replay diverged" }, 2, null))
          : json(sandbox(7, { kind: "running" }, 1, null));
      default:
        assert.fail(path);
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
  const stopsReach = async (count: number) => {
    while (stops.length < count) await once(stopped, "stop");
  };

  const client = await Client.open(options);
  assert.deepEqual(await client.branchMany(1, { at: { thread: 7, event: 10 }, count: 3 }), {
    sandboxes: [5, 6, 7],
  });
  assert.deepEqual(await client.sandboxHistory(1), history);

  const parent = await Sandbox.connect(1, options);
  assert.deepEqual(await parent.history(), history);
  const branches = await parent.branchMany(7, 10, 3);
  assert.deepEqual(branches.map((branch) => branch.id), [5, 6, 7]);
  const [five, six, seven] = branches as [typeof branches[0], typeof branches[0], typeof branches[0]];

  const giveUp = new AbortController();
  const sixReady = six.ready({ signal: giveUp.signal });
  await sixWaiting;
  const live = await five.ready();
  assert.deepEqual(live.branchedFrom, { sandbox: 1, thread: 7, event: 10, recordingNs: 900 });
  await assert.rejects(
    seven.ready(),
    (e) => e instanceof SandboxFailedError && e.sandboxId === 7 && e.reason === "the replay diverged",
  );
  await assert.rejects(seven.ready(), ConflictError);
  giveUp.abort(new Error("enough"));
  await assert.rejects(sixReady, /enough/);
  await stopsReach(2);
  await six.stop();
  assert.deepEqual(stops.toSorted(), [6, 7]);

  const point = await parent.seek({ thread: 7, event: 10 });
  const more = await point.branchMany(2);
  await Promise.all(more.map((branch) => branch.stop()));
  assert.deepEqual(stops.toSorted(), [6, 7, 8, 9]);
  assert.deepEqual(asked, [
    { at: { thread: 7, event: 10 }, count: 3 },
    { at: { thread: 7, event: 10 }, count: 3 },
    { at: { thread: 7, event: 10 }, count: 2 },
  ]);
});
