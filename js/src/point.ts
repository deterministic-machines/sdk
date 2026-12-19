import type {
  DecodedArgument as ApiDecodedArgument,
  DvmStop,
  StopEvent as ApiStopEvent,
  WatchPoint,
  PathDirectoryEntry,
  FileStatus,
} from "./controller-api.ts";
import type * as core from "./wasm/core.js";
import { call, type CallOptions } from "./connection.ts";
import { DvmError } from "./errors.ts";
import { Branch, Sandbox } from "./sandbox.ts";

/** What the process wrote: raw bytes on stdout and stderr. */
export interface Output {
  stdout: Uint8Array;
  stderr: Uint8Array;
}

export type WatchInput = WatchPoint | string;

export interface SeekOptions extends CallOptions {
  atNs?: number;
  thread?: number;
  event?: number;
  watch?: readonly WatchInput[];
}

export interface StepOptions extends CallOptions {
  watch?: readonly WatchInput[];
}

export interface StatOptions extends CallOptions {
  followSymlinks?: boolean;
}

export interface DecodedArgument {
  arg: number;
  kind: "path" | "strings" | "address" | "bytes";
  value: string | string[];
  truncated: boolean;
}

export interface StopEvent {
  kind: "syscall" | "page_fault" | "arrival";
  syscall?: number;
  name?: string;
  args?: string[];
  decoded?: DecodedArgument[];
  address?: string;
  write?: boolean;
  present?: boolean;
  rip?: string;
}

export interface DirEntry {
  name: string;
  rawName: Uint8Array;
  type: string;
}

export interface FileStat {
  type: string;
  mode: number;
  uid: number;
  gid: number;
  size: number;
  links: number;
  mtime: [number, number];
  ctime: [number, number];
  target: Uint8Array | null;
  mount: string | null;
}

export class SandboxPoint {
  readonly sandboxId: number;
  readonly thread: number;
  readonly process: number;
  readonly operations: number;
  readonly event: number;
  readonly ns: number | null;
  readonly at: StopEvent;
  readonly stats: Record<string, number>;
  readonly #handle: core.Point;

  /** @internal */
  static async wrap(handle: core.Point): Promise<SandboxPoint> {
    return new SandboxPoint(handle, await call(handle.info("[]")));
  }

  private constructor(handle: core.Point, [sandboxId, stop]: [number, DvmStop]) {
    this.#handle = handle;
    this.sandboxId = sandboxId;
    this.thread = stop.thread;
    this.process = stop.process;
    this.operations = stop.operations;
    this.event = stop.event;
    this.ns = stop.recording_ns;
    this.at = parseStopEvent(stop.at);
    this.stats = { ...stop.stats };
  }

  async step(options: StepOptions = {}): Promise<SandboxPoint | null> {
    const point = await call(
      this.#handle.step(JSON.stringify([options.watch ?? []]), options.signal),
      options.signal,
    );
    return point === null ? null : SandboxPoint.wrap(point);
  }

  async branch({ signal }: CallOptions = {}): Promise<Sandbox> {
    return Sandbox.wrap(await call(this.#handle.branch("[]", signal), signal));
  }

  /** `Sandbox.branchMany` at this point. */
  async branchMany(count: number, { signal }: CallOptions = {}): Promise<Branch[]> {
    return Branch.wrapAll(await call(this.#handle.branch_many(JSON.stringify([count]), signal), signal));
  }

  readFile(path: string, { signal }: CallOptions = {}): Promise<Uint8Array> {
    return call(this.#handle.read_file(JSON.stringify([path]), signal), signal);
  }

  fileChanges(path: string, { signal }: CallOptions = {}): Promise<Uint8Array> {
    return call(this.#handle.file_changes(JSON.stringify([path]), signal), signal);
  }

  async listDir(path: string, { signal }: CallOptions = {}): Promise<DirEntry[]> {
    const entries: PathDirectoryEntry[] = await call(
      this.#handle.list_dir(JSON.stringify([path]), signal),
      signal,
    );
    return entries.map((entry) => ({
      name: entry.name,
      rawName: decodeHex(entry.raw_name),
      type: entry.type,
    }));
  }

  async stat(path: string, { signal, followSymlinks = true }: StatOptions = {}): Promise<FileStat> {
    const status: FileStatus = await call(
      this.#handle.stat(JSON.stringify([path, followSymlinks]), signal),
      signal,
    );
    return {
      type: status.type,
      mode: status.mode,
      uid: status.uid,
      gid: status.gid,
      size: status.size,
      links: status.links,
      mtime: status.mtime,
      ctime: status.ctime,
      target: status.target !== undefined ? decodeHex(status.target) : null,
      mount: status.mount ?? null,
    };
  }
}

function parseStopEvent(at: ApiStopEvent): StopEvent {
  if ("syscall" in at) {
    return {
      kind: "syscall",
      syscall: at.syscall.number,
      name: at.syscall.name,
      args: at.syscall.args,
      decoded: (at.syscall.decoded ?? []).map(parseDecodedArgument),
    };
  }
  if ("page_fault" in at) {
    return {
      kind: "page_fault",
      address: at.page_fault.address,
      write: at.page_fault.write,
      present: at.page_fault.present,
    };
  }
  if ("arrival" in at) {
    return {
      kind: "arrival",
      rip: at.arrival.rip,
    };
  }
  throw new DvmError(`unexpected stop event shape: ${JSON.stringify(at)}`);
}

function parseDecodedArgument(item: ApiDecodedArgument): DecodedArgument {
  const truncated = item.truncated ?? false;
  if ("path" in item) return { arg: item.arg, kind: "path", value: item.path, truncated };
  if ("strings" in item) return { arg: item.arg, kind: "strings", value: item.strings, truncated };
  if ("address" in item) return { arg: item.arg, kind: "address", value: item.address, truncated };
  return { arg: item.arg, kind: "bytes", value: item.bytes, truncated };
}

function decodeHex(hex: string): Uint8Array {
  const bytes = new Uint8Array(hex.length / 2);
  for (let i = 0; i < hex.length; i += 2) {
    bytes[i / 2] = Number.parseInt(hex.slice(i, i + 2), 16);
  }
  return bytes;
}
