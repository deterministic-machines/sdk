import type { Client } from "./client.ts";
import type { OutputSpan, SandboxCall } from "./controller-api.ts";
import { FrameReader } from "./frame.ts";
import { DvmError } from "./errors.ts";

/** `end` is where `data` ends in the sandbox's own stdout, which its timeline's
 * marks count. */
export type WriteOutput = (
  data: Uint8Array,
  stream: "stdout" | "stderr",
  end: number,
) => void | Promise<void>;

/** One command's output, in write order. Pass each call event's answers to through().
 * An update during a read extends it without starting a second request. */
export class CommandOutput {
  readonly #client: Pick<Client, "sandboxOutputAfter">;
  readonly #sandbox: number;
  readonly #id: number;
  readonly #write: WriteOutput;
  readonly #signal?: AbortSignal;
  #offset?: number;
  #stderr = 0;
  #end = 0;
  /** What came with a page past the end told so far. */
  #ahead: Uint8Array = new Uint8Array();
  #reading?: Promise<void>;

  constructor(
    client: Pick<Client, "sandboxOutputAfter">,
    sandbox: number,
    id: number,
    write: WriteOutput,
    signal?: AbortSignal,
  ) {
    this.#client = client;
    this.#sandbox = sandbox;
    this.#id = id;
    this.#write = write;
    this.#signal = signal;
  }

  /** Start at the most recent complete frames, then follow with through().
   * Older servers have no safe boundary inside a long span. */
  resume({ answers, recent_from }: Pick<SandboxCall, "answers" | "recent_from">): Promise<void> {
    if (!answers) return Promise.resolve();
    const { from, to } = answers;
    return this.through({ from: recent_from ?? (to - from > 16384 ? to : from), to });
  }

  through(span: OutputSpan): Promise<void> {
    this.#offset ??= span.from;
    this.#end = Math.max(this.#end, span.to);
    if (this.#reading) return this.#reading;
    if (this.#offset >= this.#end) return Promise.resolve();
    this.#reading = this.#drain(this.#offset);
    return this.#reading;
  }

  async #drain(offset: number) {
    const reader = new FrameReader();
    try {
      while (offset < this.#end) {
        if (!this.#ahead.length) {
          const { stdout, stderr } = await this.#client.sandboxOutputAfter(
            this.#sandbox,
            offset,
            this.#stderr,
            this.#signal,
          );
          this.#signal?.throwIfAborted();
          this.#stderr += stderr.length;
          if (!stdout.length) throw new DvmError("Missing command output");
          this.#ahead = stdout;
        }
        const page = this.#ahead.subarray(0, this.#end - offset);
        this.#ahead = this.#ahead.subarray(page.length);
        reader.push(page);
        offset += page.length;
        for (let frame = reader.next(); frame; frame = reader.next()) {
          this.#signal?.throwIfAborted();
          const { header, payload } = frame;
          if (header.id === this.#id && (header.stdout || header.stderr)) {
            await this.#write(payload, header.stdout ? "stdout" : "stderr", offset - reader.buffered);
          }
        }
      }
      if (reader.buffered) throw new DvmError("Incomplete command output");
      this.#offset = offset;
      this.#reading = undefined;
    } finally {
      reader.free();
    }
  }
}
