import * as core from "./wasm/core.js";
import "./connection.ts";

export const FILM_FORMAT = core.film_format();
export { FilmHistory } from "./wasm/core.js";

type Span = { from: number; to: number };
export type Picture =
  | { kind: "none" }
  | { kind: "refused"; reason: string }
  | {
      kind: "shown";
      width: number;
      height: number;
      /** Row-major RGBA8. Copy to retain pixels across updates. */
      rgba: Uint8ClampedArray<ArrayBuffer>;
      /** Rows changed since the last call, exclusive of to. */
      rows: Span;
      bytes: number;
    };

type Patch = Picture & { changed: "all" | Span };

function paint(patch: Patch, previous?: Picture): Picture {
  if (patch.kind !== "shown") return patch;
  const { width, height, rows, bytes } = patch;
  const rgba =
    previous?.kind === "shown" && previous.width === width && previous.height === height
      ? previous.rgba
      : new Uint8ClampedArray(width * height * 4);
  rgba.set(patch.rgba, rows.from * width * 4);
  return { kind: "shown", width, height, rgba, rows, bytes };
}

/** Decode an answer from Client.stopScreen. */
export function decodeStopScreen({ compressed, size }: { compressed: Uint8Array; size: number }): Picture {
  if (!Number.isSafeInteger(size) || size < 0 || size > 0xffffffff)
    throw new RangeError("Invalid screen size");
  return paint(core.decode_stop_screen(compressed, size));
}

/** Decode an uncompressed framebuffer file. */
export function decodeScreenFile(data: Uint8Array): Picture {
  return paint(core.decode_screen_file(data));
}

export interface ScreenFrame {
  picture: Picture;
  changed: "all" | Span;
  /** Copies the decoder's current raw framebuffer on access. */
  readonly file: Uint8Array | undefined;
}

class Canvas {
  #previous?: Picture;

  update(source: core.Film | core.LiveScreen, patch: Patch): ScreenFrame {
    this.#previous = paint(patch, this.#previous);
    return {
      picture: this.#previous,
      changed: patch.changed,
      get file() {
        return source.file();
      },
    };
  }
}

/** Keep one per running screen, feeding it the records from Client.liveScreen. */
export class LiveScreen {
  readonly #screen = new core.LiveScreen();
  readonly #canvas = new Canvas();

  apply(records: Uint8Array): ScreenFrame {
    return this.#canvas.update(this.#screen, this.#screen.apply(records));
  }

  [Symbol.dispose]() {
    this.#screen.free();
  }
}

export type FilmPoint = { event: number; atUs: number };
export type FilmFrame = ScreenFrame & FilmPoint & { index: number };

/** A streaming reader for one recorded screen. Times are in microseconds.
 * Give each viewer its own reader, optionally starting from a shared history. */
export class Film {
  readonly #film: core.Film;
  readonly #canvas = new Canvas();

  constructor(history = core.FilmHistory.empty(), keep = 12) {
    if (!Number.isSafeInteger(keep) || keep < 0 || keep > 0xffffffff)
      throw new RangeError("Invalid cache size");
    this.#film = new core.Film(history, keep);
  }

  /** Feed a chunk from Client.film at its byte offset. Overlapping bytes are skipped. */
  push(bytes: Uint8Array, offset = this.read): void {
    if (!Number.isSafeInteger(offset) || offset < 0) throw new RangeError("Invalid film offset");
    this.#film.push(bytes, offset);
  }

  get read() {
    return this.#film.read;
  }
  get length() {
    return this.#film.length;
  }
  get history() {
    return this.#film.history;
  }
  get keptFiles() {
    return this.#film.kept_files;
  }
  get madeUntilUs() {
    return this.#film.made_until_us;
  }

  /** The point for a nonempty screen without drawing it. */
  pointAt(us: number): FilmPoint | undefined {
    return us >= 0 ? this.#film.point_at(us) : undefined;
  }

  /** The last whole frame at or before us. Its pixel buffer is reused. */
  frameAt(us: number): FilmFrame | undefined {
    if (!(us >= 0)) return undefined;
    const frame: (FilmPoint & { index: number; patch: Patch }) | undefined = this.#film.frame_at(us);
    if (!frame) return undefined;
    const { patch, ...point } = frame;
    return Object.assign(this.#canvas.update(this.#film, patch), point);
  }

  [Symbol.dispose]() {
    this.#film.free();
  }
}
