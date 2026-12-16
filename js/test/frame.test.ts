import assert from "node:assert/strict";
import { test } from "node:test";
import { FrameReader, encodeFrame, readFrame } from "../src/index.ts";

test("the frame reader owns its chunks and returns exact binary payloads across every split", () => {
  const payload = Uint8Array.of(0, 10, 255);
  const bytes = encodeFrame({ id: 7 }, payload);
  const expected = { header: { id: 7 }, payload };
  for (let cut = 0; cut < bytes.length; cut++) {
    const reader = new FrameReader();
    const first = bytes.slice(0, cut);
    reader.push(first);
    first.fill(42);
    assert.equal(reader.next(), undefined);
    reader.push(bytes.subarray(cut));
    assert.deepEqual(reader.next(), expected);
    assert.equal(reader.buffered, 0);
    reader.free();
  }
  assert.deepEqual(readFrame(bytes), expected);
  assert.throws(() => readFrame(bytes.slice(0, -1)));
  assert.throws(() => readFrame(Uint8Array.of(...bytes, ...bytes)));
});
