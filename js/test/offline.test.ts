import { encodeFrame } from "../src/frame.ts";
import assert from "node:assert/strict";
import { test } from "node:test";
import { Connection, NetworkError } from "../src/connection.ts";
import { ApiError, ConflictError, DvmError, SandboxEndedError, SandboxFailedError } from "../src/errors.ts";
import { Sandbox } from "../src/sandbox.ts";
import { withEnvironment } from "./environment.ts";

type Answer = (request: Request) => Response | Promise<Response>;
function sandboxAnswering(answer: Answer): Sandbox {
  const fetcher: typeof fetch = async (input, init) => answer(new Request(input, init));
  return new Sandbox(new Connection("http://dvm.test", "test", fetcher), { id: 5, spec: { name: "test" } });
}

test("wait uses versions and returns a nonzero exit", async () => {
  let asked = 0;
  const sandbox = sandboxAnswering((request) => {
    if (asked > 0) assert.equal(new URL(request.url).searchParams.get("newer_than"), "1");
    const state = asked++ === 0 ? { kind: "running" } : { kind: "exited", code: 3 };
    return Response.json({ run: { state, version: 1 } });
  });
  assert.equal(await sandbox.wait(), 3);
});

for (const [state, error] of [
  [{ kind: "stopped" }, SandboxEndedError],
  [{ kind: "failed", reason: "unserved syscall" }, SandboxFailedError],
] as const) {
  test(`wait reports ${state.kind}`, async () => {
    const sandbox = sandboxAnswering(() => Response.json({ run: { state } }));
    await assert.rejects(sandbox.wait(), error);
  });
}

test("output keeps every byte", async () => {
  const bytes = Uint8Array.from({ length: 256 }, (_, byte) => byte);
  const sandbox = sandboxAnswering((request) => {
    assert.equal(new URL(request.url).pathname, "/api/sandboxes/5/output");
    return new Response(encodeFrame({ stdout: bytes.length, stderr: 1, more: false, cut: false }, new Uint8Array([...bytes, 0])));
  });
  assert.deepEqual(await sandbox.output(), { stdout: bytes, stderr: new Uint8Array([0]) });
});

test("create accepts an already exited program", async () => {
  const original = globalThis.fetch;
  globalThis.fetch = async () => Response.json({ id: 5, spec: { name: "test" }, run: { state: { kind: "exited", code: 0 } } });
  try {
    assert.equal((await Sandbox.create("alpine", { command: ["true"], apiKey: "test" })).id, 5);
  } finally {
    globalThis.fetch = original;
  }
});

test("a key is needed", async () => {
  await withEnvironment({ DVM_API_KEY: undefined, XDG_CONFIG_HOME: "/nonexistent/dvm-test" }, async () => {
    await assert.rejects(Connection.open({ apiUrl: "http://dvm.test" }), DvmError);
  });
});

test("setNetwork puts the mode and an allowlist's entries", async () => {
  const bodies: unknown[] = [];
  const sandbox = sandboxAnswering(async (request) => {
    assert.equal(request.method, "PUT");
    assert.equal(new URL(request.url).pathname, "/api/sandboxes/5/network");
    bodies.push(await request.json());
    return Response.json({ id: 5, spec: { name: "test" } });
  });
  await sandbox.setNetwork("none");
  await sandbox.setNetwork("allowlist", ["pypi.org", "8.8.8.0/24"]);
  assert.deepEqual(bodies, [{ mode: "none" }, { mode: "allowlist", allow: ["pypi.org", "8.8.8.0/24"] }]);
  await assert.rejects(sandbox.setNetwork("public", ["pypi.org"]), DvmError);
});

test("output follows pages and advances both offsets", async () => {
  const data = new Uint8Array(4 * 1024 * 1024).fill(255);
  const pages: [Uint8Array, Uint8Array, boolean][] = [
    [data, data, true], [new Uint8Array([0, 255]), new Uint8Array([128]), false],
  ];
  let offset = 0, stderrOffset = 0;
  const sandbox = sandboxAnswering((request) => {
    // A sandbox still going: `more` stays true, and its output so far ends
    // where a page isn't cut.
    const query = new URL(request.url).searchParams;
    if (offset === 0) assert.equal(query.size, 0);
    else assert.deepEqual([Number(query.get("offset")), Number(query.get("stderr_offset"))], [offset, stderrOffset]);
    const [stdout, stderr, cut] = pages.shift()!;
    offset += stdout.length;
    stderrOffset += stderr.length;
    const payload = new Uint8Array(stdout.length + stderr.length);
    payload.set(stdout);
    payload.set(stderr, stdout.length);
    return new Response(encodeFrame({ stdout: stdout.length, stderr: stderr.length, more: true, cut }, payload));
  });
  const output = await sandbox.output();
  assert.equal(output.stdout.length, data.length + 2);
  assert.equal(output.stderr.length, data.length + 1);
  assert.deepEqual(output.stdout.slice(0, data.length), data);
  assert.deepEqual(output.stderr.slice(0, data.length), data);
  assert.deepEqual(output.stdout.slice(-2), new Uint8Array([0, 255]));
  assert.deepEqual(output.stderr.slice(-1), new Uint8Array([128]));
  assert.equal(pages.length, 0);
});

test("seek, step, and files use stateless point routes", async () => {
  const seeks: unknown[] = [];
  let stepCalls = 0;

  const stop = (thread: number, event: number, ns: number, name: string) => ({
    thread,
    process: 1,
    operations: event,
    event,
    recording_ns: ns,
    at: {
      syscall: {
        number: 59,
        name,
        args: ["0x1", "0x2", "0x0", "0x0", "0x0", "0x0"],
        decoded: [{ arg: 0, path: "/bin/sh" }],
      },
    },
    stats: { syscalls: event },
  });

  const sandbox = sandboxAnswering(async (request) => {
    const url = new URL(request.url);
    if (url.pathname === "/api/sandboxes/5/points/seek") {
      const body = (await request.json()) as {
        target: { kind: string; ns?: number; thread?: number; event?: number };
      };
      seeks.push(body);
      const target = body.target;
      if (target.kind === "at_ns") return Response.json(stop(7, 10, target.ns!, "openat"));
      if (target.kind === "event") return Response.json(stop(target.thread!, target.event!, 500, "openat"));
      return Response.json({
        thread: 7,
        process: 1,
        operations: 99,
        event: 99,
        recording_ns: 999,
        at: { arrival: { rip: "0x401234" } },
        stats: { syscalls: 99 },
      });
    }
    if (url.pathname === "/api/sandboxes/5/points/step") {
      stepCalls += 1;
      const body = (await request.json()) as { thread: number; event: number };
      if (stepCalls === 1) {
        assert.deepEqual([body.thread, body.event], [7, 10]);
        return Response.json(stop(7, 20, 900, "read"));
      }
      assert.deepEqual([body.thread, body.event], [7, 20]);
      return Response.json(null);
    }
    if (url.pathname === "/api/sandboxes/5/fs/stat") {
      assert.equal(url.searchParams.get("thread"), "7");
      assert.equal(url.searchParams.get("event"), "10");
      assert.equal(url.searchParams.get("path"), "/etc/hosts");
      assert.equal(url.searchParams.get("follow_symlinks"), "false");
      return Response.json({ type: "regular", mode: 420, uid: 0, gid: 0, size: 5, links: 1, mtime: [0, 0], ctime: [0, 0] });
    }
    if (url.pathname === "/api/sandboxes/5/fs/list") {
      assert.equal(url.searchParams.get("thread"), "7");
      assert.equal(url.searchParams.get("event"), "10");
      assert.equal(url.searchParams.get("path"), "/etc");
      return Response.json([{ name: "hosts", raw_name: "686f737473", type: "regular" }]);
    }
    if (url.pathname === "/api/sandboxes/5/fs/read") {
      assert.equal(url.searchParams.get("thread"), "7");
      assert.equal(url.searchParams.get("event"), "10");
      assert.equal(url.searchParams.get("path"), "/etc/hosts");
      return new Response("hello");
    }
    throw new Error(`unexpected request ${url.pathname}`);
  });

  const p1 = await sandbox.seek({ atNs: 500, watch: ["file-syscalls", "syscall:openat"] });
  assert.deepEqual([p1.thread, p1.event, p1.ns, p1.at.name], [7, 10, 500, "openat"]);
  const p2 = await p1.step();
  assert.ok(p2 !== null);
  assert.equal(p2.event, 20);
  assert.equal(await p2.step(), null);
  assert.equal((await p1.stat("/etc/hosts", { followSymlinks: false })).size, 5);
  assert.deepEqual((await p1.listDir("/etc"))[0]?.rawName, new TextEncoder().encode("hosts"));
  assert.deepEqual(await p1.readFile("/etc/hosts"), new TextEncoder().encode("hello"));
  const back = await sandbox.seek({ thread: p2.thread, event: p2.event });
  assert.deepEqual([back.thread, back.event], [7, 20]);
  const end = await sandbox.seek();
  assert.deepEqual([end.at.kind, end.at.rip], ["arrival", "0x401234"]);
  await assert.rejects(() => sandbox.seek({ atNs: 1, thread: 1, event: 1 }), DvmError);
  await assert.rejects(() => sandbox.seek({ thread: 1 }), DvmError);
  assert.deepEqual(
    seeks.map((s) => (s as { target: unknown }).target),
    [{ kind: "at_ns", ns: 500 }, { kind: "event", thread: 7, event: 20 }, { kind: "end" }],
  );
});

test("a branch is answered once it switched to live, and a refusal keeps its reason", async () => {
  const branches: unknown[] = [];
  const branch = (id: number, state: unknown, version: number, event: number, ns: number | null) => ({
    id,
    spec: { name: "test" },
    branched_from: { sandbox: 5, thread: 7, event, recording_ns: ns },
    run: { state, version },
  });
  const parent = sandboxAnswering(async (request) => {
    const url = new URL(request.url);
    if (url.pathname === "/api/sandboxes/5/branch") {
      const body = await request.json() as { thread: number; event: number };
      branches.push(body);
      if (body.event === 0) return Response.json({ message: "the sandbox hasn't ended" }, { status: 409 });
      return Response.json(branch(body.event === 1 ? 7 : 6, { kind: "running" }, 1, body.event, null));
    }
    if (url.pathname === "/api/sandboxes/6") {
      assert.equal(url.searchParams.get("newer_than"), "1");
      return Response.json(branch(6, { kind: "running" }, 2, 12, 900));
    }
    if (url.pathname === "/api/sandboxes/7") {
      return Response.json(branch(7, { kind: "failed", reason: "the sandbox it branches from is gone" }, 2, 1, null));
    }
    if (url.pathname === "/api/sandboxes/5/points/seek") {
      return Response.json({
        thread: 7, process: 1, operations: 10, event: 10, recording_ns: 500,
        at: { arrival: { rip: "0x1" } }, stats: {},
      });
    }
    throw new Error(`unexpected ${url.pathname}`);
  });
  assert.equal(parent.branchedFrom, null);
  const branched = await parent.branch(7, 10);
  assert.equal(branched.id, 6);
  assert.deepEqual(branched.branchedFrom, { sandbox: 5, thread: 7, event: 12, recordingNs: 900 });
  const point = await parent.seek({ atNs: 500 });
  assert.equal((await point.branch()).id, 6);
  await assert.rejects(
    () => parent.branch(7, 1),
    (err: unknown) => err instanceof SandboxFailedError && /branches from is gone/.test(err.message),
  );
  await assert.rejects(
    () => parent.branch(7, 0),
    (err: unknown) => err instanceof ConflictError && /hasn't ended/.test(err.message),
  );
  assert.deepEqual(branches, [10, 10, 1, 0].map((event) => ({ thread: 7, event })));
});

test("idempotent calls retry transient transport, body, and gateway errors", async () => {
  const delays: number[] = [];
  const sleep = async (ms: number, signal?: AbortSignal) => {
    signal?.throwIfAborted();
    delays.push(ms);
  };
  const attempts = { get: 0, body: 0, input: 0, seek: 0 };

  const fetcher: typeof fetch = async (input, init) => {
    const request = new Request(input, init);
    const url = new URL(request.url);
    if (url.pathname === "/api/sandboxes/5" && request.method === "GET") {
      attempts.get += 1;
      if (attempts.get === 1) throw new TypeError("fetch failed");
      if (attempts.get === 2) return new Response("Bad Gateway", { status: 502 });
      if (attempts.get === 3) {
        return new Response("Service Unavailable", { status: 503, headers: { "retry-after": "2" } });
      }
      return Response.json({ run: { state: { kind: "exited", code: 0 } } });
    }
    if (url.pathname === "/api/sandboxes/5/fs/read") {
      attempts.body += 1;
      if (attempts.body === 1) {
        const broken = new ReadableStream<Uint8Array>({
          start(controller) {
            controller.enqueue(new Uint8Array([1, 2]));
            controller.error(new Error("socket reset mid-body"));
          },
        });
        return new Response(broken, { status: 200 });
      }
      return new Response("hello");
    }
    if (url.pathname === "/api/sandboxes/5/input") {
      attempts.input += 1;
      assert.equal(url.searchParams.get("offset"), "0");
      if (attempts.input === 1) throw new TypeError("fetch failed");
      const bytes = new Uint8Array(await request.arrayBuffer());
      return Response.json({ length: bytes.length });
    }
    if (url.pathname === "/api/sandboxes/5/points/seek") {
      attempts.seek += 1;
      if (attempts.seek === 1) return new Response("Gateway Timeout", { status: 504 });
      return Response.json({
        thread: 1, process: 1, operations: 1, event: 1, recording_ns: 0,
        at: { syscall: { number: 0, name: "read", args: [] } }, stats: {},
      });
    }
    throw new Error(`unexpected ${url.pathname}`);
  };

  const connection = new Connection("http://dvm.test", "test", fetcher, sleep);
  const sandbox = new Sandbox(connection, { id: 5, spec: { name: "test" } }, 0);
  assert.equal(await sandbox.wait(), 0);
  const state = await connection.input<{ length: number }>(
    "/sandboxes/5/input",
    new Uint8Array([1, 2, 3]),
    { query: { offset: 0 } },
  );
  assert.deepEqual(state, { length: 3 });
  const point = await sandbox.seek();
  assert.deepEqual(await point.readFile("/etc/hosts"), new TextEncoder().encode("hello"));
  assert.deepEqual(attempts, { get: 4, body: 2, input: 2, seek: 2 });
  assert.deepEqual(delays, [100, 250, 2000, 100, 100, 100]);
});

test("non-idempotent posts only retry connect errors and caller aborts never retry", async () => {
  const delays: number[] = [];
  const sleep = async (ms: number, signal?: AbortSignal) => {
    signal?.throwIfAborted();
    delays.push(ms);
  };
  const calls = { connect: 0, reset: 0, badGateway: 0, returning: 0, exhaust: 0, aborted: 0 };

  const fetcher: typeof fetch = async (input, init) => {
    const request = new Request(input, init);
    const url = new URL(request.url);
    if (url.pathname === "/api/sandboxes/1/pause") {
      calls.connect += 1;
      if (calls.connect === 1) {
        const cause = Object.assign(new Error("handshake reset"), { code: "ERR_SSL_SSLV3_ALERT_HANDSHAKE_FAILURE" });
        throw new TypeError("fetch failed", { cause });
      }
      if (calls.connect === 2) {
        return new Response("rate limited", { status: 429, headers: { "retry-after": "99" } });
      }
      return Response.json({ state: { kind: "paused" } });
    }
    if (url.pathname === "/api/sandboxes/2/pause") {
      calls.reset += 1;
      const cause = Object.assign(new Error("other side closed"), { code: "UND_ERR_SOCKET" });
      throw new TypeError("fetch failed", { cause });
    }
    if (url.pathname === "/api/sandboxes/3/pause") {
      calls.badGateway += 1;
      return new Response("Bad Gateway", { status: 502 });
    }
    if (url.pathname === "/api/sandboxes/4/fs/stat") {
      calls.returning += 1;
      return Response.json(
        { message: "the sandbox is returning to that point", stop_error: "returning" },
        { status: 503 },
      );
    }
    if (url.pathname === "/api/sandboxes/5") {
      calls.exhaust += 1;
      throw new TypeError("fetch failed");
    }
    if (url.pathname === "/api/sandboxes/6") {
      calls.aborted += 1;
      init?.signal?.throwIfAborted();
      throw new TypeError("fetch failed");
    }
    throw new Error(`unexpected ${url.pathname}`);
  };

  const connection = new Connection("http://dvm.test", "test", fetcher, sleep);
  await new Sandbox(connection, { id: 1, spec: { name: "a" } }).pause();
  await assert.rejects(() => new Sandbox(connection, { id: 2, spec: { name: "b" } }).pause(), NetworkError);
  await assert.rejects(
    () => new Sandbox(connection, { id: 3, spec: { name: "c" } }).pause(),
    (err: unknown) => err instanceof ApiError && err.status === 502,
  );
  await assert.rejects(
    () => connection.json("GET", "/sandboxes/4/fs/stat"),
    (err: unknown) => err instanceof ApiError && err.status === 503 && /returning to that point/.test(err.message),
  );
  await assert.rejects(() => new Sandbox(connection, { id: 5, spec: { name: "e" } }).state(), NetworkError);

  const controller = new AbortController();
  controller.abort(new Error("caller cancelled"));
  await assert.rejects(
    () => new Sandbox(connection, { id: 6, spec: { name: "f" } }).state({ signal: controller.signal }),
    /caller cancelled/,
  );

  assert.deepEqual(calls, { connect: 3, reset: 1, badGateway: 1, returning: 5, exhaust: 5, aborted: 0 });
  assert.deepEqual(delays, [100, 5000, 100, 250, 500, 1000, 100, 250, 500, 1000]);
});

test("a file's changes are asked for, followed as they're made, then downloaded", async () => {
  const asked: string[] = [];
  const sandbox = sandboxAnswering((request) => {
    const url = new URL(request.url);
    asked.push(`${request.method} ${url.pathname}${url.search}`);
    const made = (state: unknown, length: number, path = "/var/log/a.log") =>
      Response.json({ id: 9, file: 42, path, state, length });
    switch (url.pathname) {
      case "/api/sandboxes/5/points/seek":
        return Response.json({
          thread: 7, process: 1, operations: 10, event: 10, recording_ns: 500,
          at: { arrival: { rip: "0x1" } }, stats: {},
        });
      case "/api/sandboxes/5/fs/changes":
        if (url.searchParams.get("path") === "/gone") {
          return made({ kind: "failed", reason: "dvm died" }, 0, "/gone");
        }
        return made({ kind: "waiting" }, 0);
      case "/api/sandboxes/5/file-changes/9":
        return url.searchParams.get("length") === "0" ? made({ kind: "making" }, 4) : made({ kind: "complete" }, 8);
      case "/api/sandboxes/5/file-changes/9/download":
        return new Response("PAR1PAR1");
    }
    throw new Error(`unexpected ${url.pathname}`);
  });
  const point = await sandbox.seek();
  assert.deepEqual(await point.fileChanges("/var/log/a.log"), new TextEncoder().encode("PAR1PAR1"));
  assert.deepEqual(asked.slice(1), [
    "POST /api/sandboxes/5/fs/changes?thread=7&event=10&path=%2Fvar%2Flog%2Fa.log",
    "GET /api/sandboxes/5/file-changes/9?length=0",
    "GET /api/sandboxes/5/file-changes/9?length=4",
    "GET /api/sandboxes/5/file-changes/9/download",
  ]);
  await assert.rejects(
    () => point.fileChanges("/gone"),
    (err: unknown) => err instanceof DvmError && /changes of \/gone couldn't be exported: dvm died/.test(err.message),
  );
});
