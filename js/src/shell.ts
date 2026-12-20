import type { CommandInput } from "./client.ts";
import { ConflictError } from "./errors.ts";
import type { SandboxCall, SandboxRun } from "./controller-api.ts";

type Size = { cols: number; rows: number };
const PROGRAM = "/.dvm/guest-terminal";

export function shellRequest({ cols, rows }: Size): SandboxRun {
  return { argv: [PROGRAM, String(cols), String(rows)], stdin: true };
}

export function isShell({ request, service }: SandboxCall) {
  return (
    !service &&
    request.kind === "run" &&
    request.stdin &&
    "argv" in request.program &&
    request.program.argv[0] === PROGRAM
  );
}

function resize({ cols, rows }: Size) {
  const bytes = new Uint8Array(6);
  const view = new DataView(bytes.buffer);
  view.setUint16(2, cols);
  view.setUint16(4, rows);
  return bytes;
}

// Each packet and its SDK frame fit in one 64 KiB append. A conflicting
// writer can refuse the append, but can't leave half a packet in the shell.
const CHUNK = 32 * 1024;

function join(packets: Uint8Array[], length: number) {
  if (packets.length === 1 && packets[0]) return packets[0];
  const bytes = new Uint8Array(length);
  let at = 0;
  for (const packet of packets) {
    bytes.set(packet, at);
    at += packet.length;
  }
  return bytes;
}

type Writer = Pick<CommandInput, "stdin">;

export class ShellInput {
  private writer: Writer;
  private pending: Uint8Array[] = [];
  private writing = false;
  private closed = false;

  private readonly id: number;
  private readonly connect: () => Writer;
  private readonly failed: (e: unknown) => void;

  constructor(id: number, connect: () => Writer, failed: (e: unknown) => void) {
    this.id = id;
    this.connect = connect;
    this.failed = failed;
    this.writer = connect();
  }

  keys(bytes: Uint8Array) {
    if (this.closed) return;
    for (let offset = 0; offset < bytes.length; offset += CHUNK) {
      const data = bytes.subarray(offset, offset + CHUNK);
      const packet = new Uint8Array(data.length + 2);
      new DataView(packet.buffer).setUint16(0, data.length);
      packet.set(data, 2);
      this.pending.push(packet);
    }
    void this.drain();
  }

  resize(size: Size) {
    if (this.closed) return;
    const last = this.pending.at(-1);
    if (last && last[0] === 0 && last[1] === 0) this.pending.pop();
    this.pending.push(resize(size));
    void this.drain();
  }

  close() {
    this.closed = true;
    this.pending = [];
  }

  private async drain() {
    if (this.writing) return;
    this.writing = true;
    try {
      while (this.pending.length) {
        let count = 0;
        let length = 0;
        for (const packet of this.pending) {
          if (length + packet.length > CHUNK + 2) break;
          length += packet.length;
          count++;
        }
        const bytes = join(this.pending.splice(0, count), length);
        try {
          await this.writer.stdin(this.id, bytes);
        } catch (e) {
          if (!(e instanceof ConflictError) || this.closed) throw e;
          this.writer = this.connect();
          await this.writer.stdin(this.id, bytes);
        }
      }
    } catch (e) {
      if (!this.closed) this.failed(e);
      this.close();
    } finally {
      this.writing = false;
    }
  }
}
