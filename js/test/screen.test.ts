import assert from "node:assert/strict";
import { test } from "node:test";
import { zstdCompressSync } from "node:zlib";
import { decodeScreenFile, LiveScreen, encodeFrame } from "../src/index.ts";

type Shape = {
  width: number;
  height: number;
  byteOrder?: number;
  bytesPerLine?: number;
  headerSize?: number;
  colors?: number;
  version?: number;
  depth?: number;
  bitsPerPixel?: number;
};

/** A pixel's colour, different at every place. */
function colour(x: number, y: number): [number, number, number] {
  return [(x * 7 + y) & 0xff, (y * 13 + 1) & 0xff, (x + y * 3 + 2) & 0xff];
}

/** An XWD file as Xvfb writes one: a big-endian header with a window name,
 * a colormap, then rows of 4-byte pixels in the image's byte order. */
function xwdFile(shape: Shape): Uint8Array {
  const {
    width,
    height,
    byteOrder = 0,
    headerSize = 160,
    colors = 256,
    version = 7,
    depth = 24,
    bitsPerPixel = 32,
  } = shape;
  const bytesPerLine = shape.bytesPerLine ?? width * 4;
  const pixels = headerSize + colors * 12;
  const bytes = new Uint8Array(pixels + height * bytesPerLine);
  const view = new DataView(bytes.buffer);
  const fields = [
    headerSize,
    version,
    2,
    depth,
    width,
    height,
    0,
    byteOrder,
    32,
    byteOrder,
    32,
    bitsPerPixel,
    bytesPerLine,
    4,
    0xff0000,
    0x00ff00,
    0x0000ff,
    8,
    colors,
    colors,
    width,
    height,
    0,
    0,
    0,
  ];
  fields.forEach((value, index) => view.setUint32(index * 4, value));
  bytes.set(new TextEncoder().encode("Xvfb main window"), 100);
  for (let index = 0; index < colors; index++) {
    view.setUint32(headerSize + index * 12, index);
  }
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const [r, g, b] = colour(x, y);
      const at = pixels + y * bytesPerLine + x * 4;
      bytes.set(byteOrder === 0 ? [b, g, r, 0] : [0, r, g, b], at);
    }
    bytes.fill(0xee, pixels + y * bytesPerLine + width * 4, pixels + (y + 1) * bytesPerLine);
  }
  return bytes;
}

test("Xvfb screens with a colormap, either byte order, and padded rows", () => {
  for (const shape of [
    { width: 5, height: 3 },
    { width: 4, height: 2, byteOrder: 1, colors: 0 },
    { width: 3, height: 4, bytesPerLine: 16 },
  ]) {
    const p = decodeScreenFile(xwdFile(shape));
    assert.equal(p.kind, "shown");
    for (let y = 0; y < p.height; y++)
      for (let x = 0; x < p.width; x++) {
        const at: number = (y * p.width + x) * 4;
        assert.deepEqual([...p.rgba.subarray(at, at + 4)], [...colour(x, y), 255]);
      }
  }
});

test("a page update repaints only the affected rows and preserves the rest", () => {
  const data = xwdFile({ width: 1024, height: 4, headerSize: 4096, colors: 0 });
  const live = new LiveScreen();
  const update = (pages: number[]) =>
    live.apply(
      encodeFrame(
        { size: data.length, reset: false, pages, more: false },
        zstdCompressSync(Buffer.concat(pages.map((i) => data.subarray(i * 4096, (i + 1) * 4096)))),
      ),
    ).picture;
  const first = update([0, 1, 2, 3, 4]);
  assert.equal(first.kind, "shown");
  assert.deepEqual(first.rows, { from: 0, to: 4 });
  data.fill(17, 8192, 12288);
  const second = update([2]);
  assert.equal(second.kind, "shown");
  assert.equal(first.rgba, second.rgba);
  assert.deepEqual(second.rows, { from: 1, to: 2 });
  assert.deepEqual([...second.rgba.subarray(4096, 4100)], [17, 17, 17, 255]);
  assert.deepEqual([...second.rgba.subarray(0, 4)], [...colour(0, 0), 255]);
  const empty = update([]);
  assert.equal(empty.kind, "shown");
  assert.deepEqual(empty.rows, { from: 0, to: 0 });
  const header = update([0]);
  assert.equal(header.kind, "shown");
  assert.deepEqual(header.rows, { from: 0, to: 4 });
});

test("a short file, unsupported visual or oversized dimensions are refused", () => {
  const data = xwdFile({ width: 5, height: 3 });
  for (const file of [
    data.subarray(0, 40),
    data.subarray(0, -1),
    xwdFile({ width: 1, height: 1, version: 6 }),
    xwdFile({ width: 1, height: 1, depth: 16, bitsPerPixel: 16 }),
  ]) {
    assert.equal(decodeScreenFile(file).kind, "refused");
  }
  for (const i of [0, 4, 5, 7, 12, 13, 14, 19]) {
    const bad = data.slice();
    new DataView(bad.buffer).setUint32(i * 4, 0xffffffff);
    assert.equal(decodeScreenFile(bad).kind, "refused");
  }
});
