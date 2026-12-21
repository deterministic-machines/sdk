import { zstdCompressSync } from "node:zlib";
import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { Film, FilmHistory, FrameReader } from "../src/index.ts";
import type { FilmRecord } from "../src/controller-api.ts";

const PAGE = 4096;
const encoder = new TextEncoder();

/** What a point of a film says: the file's size, or none; its pages, each
 * filled with one byte. */
type Point = {
  us: number;
  size: number | null;
  reset?: boolean;
  pages?: [number, number][];
};

/** The film's bytes as the runner writes them, a point's pages split in
 * records of at most two pages. */
function filmOf(points: readonly Point[]) {
  const parts: Uint8Array[] = [];
  points.forEach((point, index) => {
    const pages = point.pages ?? [];
    const records = [];
    for (let at = 0; at < Math.max(1, pages.length); at += 2) records.push(pages.slice(at, at + 2));
    records.forEach((record, i) => {
      const bytes = new Uint8Array(
        record.reduce((sum, [page]) => sum + Math.max(0, Math.min(PAGE, (point.size ?? 0) - page * PAGE)), 0),
      );
      let at = 0;
      for (const [page, fill] of record) {
        const length = Math.max(0, Math.min(PAGE, (point.size ?? 0) - page * PAGE));
        bytes.fill(fill, at, at + length);
        at += length;
      }
      const payload = zstdCompressSync(bytes);
      const header = JSON.stringify({
        event: 10 * index + 7,
        recording_ns: point.us * 1000,
        size: point.size,
        reset: point.reset ?? false,
        pages: record.map(([page]) => page),
        more: i < records.length - 1,
        ...(payload.length > 0 ? { bytes: payload.length } : {}),
      });
      parts.push(encoder.encode(`${header}\n`), payload);
    });
  });
  return new Uint8Array(Buffer.concat(parts));
}

/** The file after each of `points`, rebuilt from nothing. */
function filesOf(points: readonly Point[]): (Uint8Array | undefined)[] {
  let file: Uint8Array | undefined;
  return points.map((point) => {
    if (point.reset || point.size === null) file = undefined;
    if (point.size === null) return undefined;
    const resized = new Uint8Array(point.size);
    if (file) resized.set(file.subarray(0, Math.min(file.length, point.size)));
    file = resized;
    for (const [page, fill] of point.pages ?? [])
      file.fill(fill, page * PAGE, Math.min(point.size, (page + 1) * PAGE));
    return file.slice();
  });
}

function sameBytes(a: Uint8Array | undefined, b: Uint8Array | undefined): boolean {
  if (a === undefined || b === undefined) return a === b;
  return Buffer.compare(a, b) === 0;
}

const SCREEN: Point[] = [
  {
    us: 100,
    size: 3 * PAGE + 10,
    reset: true,
    pages: [
      [0, 1],
      [1, 2],
      [2, 3],
      [3, 4],
    ],
  },
  { us: 200, size: 3 * PAGE + 10, pages: [[1, 5]] },
  { us: 200, size: 3 * PAGE + 10, pages: [[2, 6]] },
  { us: 300, size: 2 * PAGE, pages: [[0, 7]] },
  { us: 400, size: null },
  { us: 500, size: PAGE + 1, pages: [[1, 8]] },
  {
    us: 600,
    size: 4 * PAGE,
    reset: true,
    pages: [
      [0, 9],
      [3, 9],
    ],
  },
  {
    us: 700,
    size: 4 * PAGE,
    pages: [
      [1, 10],
      [2, 11],
      [3, 12],
    ],
  },
];

describe("Film", () => {
  it("reads records cut anywhere, a point whole only with its last", () => {
    const bytes = filmOf(SCREEN);
    const files = filesOf(SCREEN);
    for (let cut = 0; cut <= bytes.length; cut += 61) {
      const film = new Film();
      film.push(bytes.subarray(0, cut));
      film.push(bytes.subarray(cut));
      assert.equal(film.length, SCREEN.length);
      for (const [index, point] of SCREEN.entries()) {
        if (SCREEN[index + 1]?.us === point.us) continue;
        assert.equal(sameBytes(film.frameAt(point.us)?.file, files[index]), true);
      }
    }
  });

  it("is made up to its newest whole point", () => {
    const bytes = filmOf(SCREEN.slice(0, 2));
    const film = new Film();
    assert.equal(film.madeUntilUs, undefined);
    assert.equal(film.frameAt(1_000), undefined);
    const cut = bytes.length - 3;
    film.push(bytes.subarray(0, cut));
    assert.equal(film.madeUntilUs, 100);
    assert.deepEqual(film.pointAt(150), { event: 7, atUs: 100 });
    film.push(bytes.subarray(cut));
    assert.equal(film.madeUntilUs, 200);
    const newest = film.frameAt(1_000_000);
    assert.deepEqual([newest?.event, newest?.atUs], [17, 200]);
  });

  it("starts again from no file at a reset, and at a file that comes back", () => {
    const film = new Film();
    film.push(filmOf(SCREEN));
    assert.equal(film.frameAt(99), undefined);
    assert.equal(film.frameAt(400)?.file, undefined);
    const back = film.frameAt(500);
    assert.deepEqual(back?.file, new Uint8Array([...new Array<number>(PAGE).fill(0), 8]));
    assert.equal(back?.changed, "all");
    const reset = film.frameAt(600)?.file;
    assert.equal(
      reset?.subarray(PAGE, 2 * PAGE).every((byte) => byte === 0),
      true,
    );
  });

  it("says which bytes changed since the frame before", () => {
    const film = new Film();
    film.push(filmOf(SCREEN));
    assert.equal(film.frameAt(100)?.changed, "all");
    assert.deepEqual(film.frameAt(200)?.changed, { from: PAGE, to: 3 * PAGE });
    assert.deepEqual(film.frameAt(200)?.changed, { from: 0, to: 0 });
    assert.equal(film.frameAt(300)?.changed, "all");
    film.frameAt(600);
    assert.deepEqual(film.frameAt(700)?.changed, { from: PAGE, to: 4 * PAGE });
    assert.equal(film.frameAt(100)?.changed, "all");
  });

  it("keeps a bounded count of whole files, and any jump equals a run from the start", () => {
    const points: Point[] = Array.from({ length: 300 }, (_, i) => ({
      us: i * 10,
      size: (2 + (i % 3)) * PAGE,
      reset: i % 97 === 0,
      pages: [[i % (2 + (i % 3)), i % 251]],
    }));
    const film = new Film(FilmHistory.empty(), 6);
    film.push(filmOf(points));
    film.frameAt(points.length * 10);
    assert.ok(film.keptFiles <= 6);
    const files = filesOf(points);
    let seed = 7;
    let shown: Uint8Array | undefined;
    for (let jump = 0; jump < 200; jump++) {
      seed = (seed * 1103515245 + 12345) % 2 ** 31;
      const index = seed % points.length;
      const frame = film.frameAt(index * 10 + (seed % 10));
      const expected = files[index];
      assert.equal(sameBytes(frame?.file, expected), true);
      if (frame?.changed !== "all" && shown && expected) {
        const { from, to } = frame?.changed ?? { from: 0, to: 0 };
        const outside = expected.findIndex((byte, at) => (at < from || at >= to) && byte !== shown?.[at]);
        assert.equal(outside, -1);
      }
      shown = frame?.file?.slice();
    }
    assert.ok(film.keptFiles <= 6);
  });
});

/** Where each point of `points` ends in `filmOf(points)`. */
function endsOf(points: readonly Point[]): number[] {
  return points.map((_, index) => filmOf(points.slice(0, index + 1)).length);
}

/** Whether `film` shows the file after each of `points` whose time no
 * later point shares. */
function showsEach(film: Film, points: readonly Point[]): boolean {
  const files = filesOf(points);
  return points.every(
    (point, index) =>
      points[index + 1]?.us === point.us || sameBytes(film.frameAt(point.us)?.file, files[index]),
  );
}

describe("FilmHistory", () => {
  it("ends where each whole point ends, a point of many records with its last", () => {
    const bytes = filmOf(SCREEN);
    const reader = new FrameReader();
    reader.push(bytes);
    const frames: { end: number; whole: boolean }[] = [];
    for (let frame = reader.next(); frame; frame = reader.next())
      frames.push({
        end: bytes.length - reader.buffered,
        whole: !(frame.header as FilmRecord).more,
      });
    assert.ok(frames.some(({ whole }) => !whole));
    const ends = endsOf(SCREEN);
    assert.deepEqual(
      frames.filter(({ whole }) => whole).map(({ end }) => end),
      ends,
    );
    for (let cut = 0; cut <= bytes.length; cut += 61) {
      const film = new Film();
      film.push(bytes.subarray(0, cut));
      film.push(bytes.subarray(cut));
      const { history } = film;
      assert.equal(history.bytes, bytes.length);
      for (const { end } of frames) {
        for (const at of [end - 1, end, end + 1]) {
          assert.equal(history.through(at)?.length, ends.includes(at) ? ends.indexOf(at) + 1 : undefined);
        }
      }
    }
  });

  it("holds no point it hasn't whole", () => {
    const bytes = filmOf(SCREEN);
    const [first = 0, second = 0] = endsOf(SCREEN);
    const film = new Film();
    film.push(bytes.subarray(0, second - 1));
    assert.equal(film.read, second - 1);
    assert.equal(film.history.bytes, first);
    assert.equal(film.history.through(second), undefined);
  });
});

describe("A film started from a history", () => {
  it("reads on as if read from the start, its bytes cut anywhere", () => {
    const bytes = filmOf(SCREEN);
    const whole = new Film();
    whole.push(bytes);
    for (const end of endsOf(SCREEN)) {
      for (let cut = 0; cut <= bytes.length; cut += 241) {
        const film = new Film(whole.history.through(end));
        film.push(bytes.subarray(0, cut), 0);
        film.push(bytes.subarray(cut), cut);
        assert.equal(film.read, bytes.length);
        assert.equal(film.length, SCREEN.length);
        assert.equal(showsEach(film, SCREEN), true);
      }
    }
  });

  it("grows apart from another started from the same one", () => {
    const shared = SCREEN.slice(0, 4);
    const left = SCREEN;
    const right: Point[] = [
      ...shared,
      { us: 450, size: PAGE, reset: true, pages: [[0, 42]] },
      { us: 550, size: 2 * PAGE, pages: [[1, 43]] },
    ];
    const parent = new Film();
    parent.push(filmOf(shared));
    const start = parent.history;
    const at = start.bytes;
    const leftBytes = filmOf(left);
    const rightBytes = filmOf(right);
    for (const history of [start, start.through(at)]) {
      const one = new Film(history);
      const other = new Film(history);
      one.push(leftBytes.subarray(at, at + 50), at);
      other.push(rightBytes.subarray(at), at);
      one.push(leftBytes.subarray(at + 50), at + 50);
      assert.equal(start.length, shared.length);
      assert.deepEqual([one.length, other.length], [left.length, right.length]);
      assert.equal(showsEach(one, left), true);
      assert.equal(showsEach(other, right), true);
    }
  });
});
