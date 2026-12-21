import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { decodeStopScreen, encodeDesktopInput, Film, LiveScreen, readFrame } from "../src/index.ts";

test("desktop inputs include their own line endings", () => {
  const text = new TextDecoder();
  assert.equal(text.decode(encodeDesktopInput({ kind: "move", x: 3, y: 4 })), "move 3 4\n");
  assert.equal(text.decode(encodeDesktopInput({ kind: "button", button: 2, down: false })), "release 3\n");
  assert.equal(
    text.decode(encodeDesktopInput({ kind: "key", code: "ShiftLeft", down: true })),
    "key-down ShiftLeft\n",
  );
  assert.equal(
    text.decode(encodeDesktopInput({ kind: "wheel", x: 1, y: -1 })),
    "press 4\nrelease 4\npress 7\nrelease 7\n",
  );
  assert.throws(() => encodeDesktopInput({ kind: "key", code: "KeyA\npress 1", down: false }));
});

test("the recorded, held and live screen give identical RGBA8 bytes", () => {
  const bytes = readFileSync(new URL("./desktop.film", import.meta.url));
  const { header, payload } = readFrame(bytes);
  const held = decodeStopScreen({ compressed: payload, size: Number(header.size) });
  const live = new LiveScreen();
  const film = new Film();
  film.push(bytes.subarray(0, 3));
  film.push(bytes.subarray(3));
  assert.equal(film.frameAt(1234.5669), undefined);
  assert.deepEqual(film.pointAt(1234.567), { event: 42, atUs: 1234.567 });
  for (const p of [film.frameAt(1234.567)?.picture, live.apply(bytes).picture, held]) {
    assert.ok(p?.kind === "shown");
    assert.deepEqual([p.width, p.height], [2, 1]);
    assert.deepEqual([...p.rgba], [1, 2, 3, 255, 50, 100, 200, 255]);
  }
  assert.throws(() => live.apply(bytes.subarray(1)));
  assert.throws(() => decodeStopScreen({ compressed: payload, size: 107 }));
});
