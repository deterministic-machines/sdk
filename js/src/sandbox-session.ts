import type * as core from "./wasm/core.js";
import { call, type CallOptions } from "./connection.ts";

/** A command's exit code (128 + killing signal) and separate byte streams. */
export interface CommandResult {
  readonly exitCode: number;
  readonly stdout: Uint8Array;
  readonly stderr: Uint8Array;
}

export interface CommandOptions extends CallOptions {
  env?: Record<string, string>;
  cwd?: string;
  stdin?: Uint8Array;
  /** As `docker exec --user`: "name", "uid", "name:group". Omitted, a Compose service's user, as `docker exec` takes it, or the account the image made for the sandbox's owner; otherwise root. */
  user?: string;
  /** The most cores that the sandbox uses while the command runs, and as many as the command sees. Omitted, all of the sandbox's. Commands that run at once share what they have together. */
  cpus?: number;
}

export interface WriteFileOptions extends CallOptions {
  mode?: number;
}

export class Command {
  readonly #handle: core.Command;
  constructor(handle: core.Command) {
    this.#handle = handle;
  }

  async wait({ signal }: CallOptions = {}): Promise<CommandResult> {
    const [exitCode, stdout, stderr] = await call(this.#handle.wait("[]", signal), signal);
    return { exitCode, stdout, stderr };
  }
  signal(number: number, { signal }: CallOptions = {}): Promise<void> {
    return call(this.#handle.signal(JSON.stringify([number]), signal), signal);
  }
  writeStdin(data: Uint8Array, { signal }: CallOptions = {}): Promise<void> {
    return call(this.#handle.write_stdin("[]", signal, data), signal);
  }
  closeStdin({ signal }: CallOptions = {}): Promise<void> {
    return call(this.#handle.close_stdin("[]", signal), signal);
  }
}
