import assert from "node:assert/strict";
import { test } from "node:test";
import { CommandOutput, encodeFrame } from "../src/index.ts";

const first = encodeFrame({ id: 5, stdout: true }, Uint8Array.of(0, 255, 1));
const other = encodeFrame({ id: 7, stdout: true }, Uint8Array.of(23));
const last = encodeFrame({ id: 5, stderr: true }, Uint8Array.of(12));

test("only this command's bytes are read, once, across split pages and overlapping notifications", async () => {
  const bytes = Buffer.concat([first, other, last]);
  const from = 19;
  const offsets: number[] = [];
  const client = {
    async sandboxOutputAfter(id: number, at: number, stderr: number) {
      assert.equal(id, 8);
      assert.equal(stderr, offsets.length);
      offsets.push(at);
      return { stdout: bytes.subarray(at - from, at - from + 11), stderr: Uint8Array.of(7) };
    },
  };
  const seen: unknown[] = [];
  const output = new CommandOutput(client, 8, 5, (data, stream) => {
    seen.push([stream, ...data]);
  });
  const reading = output.through({ from, to: from + first.length });
  assert.equal(reading, output.through({ from, to: from + bytes.length }));
  await reading;
  assert.deepEqual(seen, [
    ["stdout", 0, 255, 1],
    ["stderr", 12],
  ]);
  assert.deepEqual(
    offsets,
    Array.from({ length: Math.ceil(bytes.length / 11) }, (_, i) => from + 11 * i),
  );
  await output.through({ from, to: from + first.length });
  assert.equal(seen.length, 2);
});

test("the advertised end limits read-ahead and a new answer resumes at that end", async () => {
  const bytes = Buffer.concat([first, last]);
  const calls: number[] = [];
  const client = {
    async sandboxOutputAfter(_id: number, at: number) {
      calls.push(at);
      return { stdout: bytes.subarray(at), stderr: new Uint8Array() };
    },
  };
  const seen: string[] = [];
  const output = new CommandOutput(client, 8, 5, (_, stream) => {
    seen.push(stream);
  });
  await output.through({ from: 0, to: first.length });
  assert.deepEqual(seen, ["stdout"]);
  await output.through({ from: 0, to: bytes.length });
  assert.deepEqual(seen, ["stdout", "stderr"]);
  assert.deepEqual(calls, [0, first.length]);
});

test("cancellation stops a page between writes and partial or missing frames fail closed", async () => {
  const cancel = new AbortController();
  const bytes = Buffer.concat([first, last]);
  const page = (stdout: Uint8Array) => ({
    async sandboxOutputAfter() {
      return { stdout, stderr: new Uint8Array() };
    },
  });
  let written = 0;
  const output = new CommandOutput(
    page(bytes),
    8,
    5,
    () => {
      written++;
      cancel.abort();
    },
    cancel.signal,
  );
  await assert.rejects(output.through({ from: 0, to: bytes.length }), { name: "AbortError" });
  assert.equal(written, 1);
  const cut = new CommandOutput(page(first), 8, 5, () => assert.fail());
  await assert.rejects(cut.through({ from: 0, to: first.length - 1 }), /Incomplete/);
  const missing = new CommandOutput(page(new Uint8Array()), 8, 5, () => assert.fail());
  await assert.rejects(missing.through({ from: 0, to: 20 }), /Missing/);
});
