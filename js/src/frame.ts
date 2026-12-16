import * as core from "./wasm/core.js";
import "./connection.ts";

export interface Frame {
  header: Record<string, unknown>;
  payload: Uint8Array<ArrayBuffer>;
}

export class FrameReader extends core.FrameReader {
  override next(): Frame | undefined {
    return super.next();
  }
}

export function encodeFrame(header: object, payload: Uint8Array = new Uint8Array()): Uint8Array<ArrayBuffer> {
  return core.encode(JSON.stringify(header), payload) as Uint8Array<ArrayBuffer>;
}

export function readFrame(bytes: Uint8Array): Frame {
  const reader = new FrameReader();
  try {
    reader.push(bytes);
    const frame = reader.next();
    if (!frame) throw new Error("the frame ends early");
    if (reader.buffered) throw new Error(`${reader.buffered} bytes follow the frame`);
    return frame;
  } finally {
    reader.free();
  }
}
