import type {
  ApiBranchedFrom,
  ApiRun,
  ApiSandbox,
  ApiSeekTarget,
  ApiSpec,
} from "./api-json.ts";
import { type CallOptions, type ClientOptions, Connection } from "./connection.ts";
import { ConflictError, DvmError } from "./errors.ts";
import { type Output, readOutput, SandboxPoint, type SeekOptions, seekPoint } from "./point.ts";
import { RunState } from "./run-state.ts";
import { endedErrorOf, SandboxCalls } from "./sandbox-calls.ts";
import { Command, type CommandOptions, type CommandResult, SandboxSession, type WriteFileOptions } from "./sandbox-session.ts";

/** What a sandbox is made of; left out: 1 vCPU, 1024 MiB, seed 0, no
 * variables beyond the image's, and named after the image. */
export interface SandboxOptions extends ClientOptions, CallOptions {
  command?: string[];
  entrypoint?: string;
  cpus?: number;
  memoryMib?: number;
  seed?: number;
  env?: Record<string, string>;
  name?: string;
  /** Where its connections out may go (`setNetwork`): `public` unless given. */
  network?: NetworkMode;
  /** An allowlist's entries; alone, they make one. */
  allow?: string[];
}

/** `public`: the internet, none of its runner's own or LAN addresses.
 * `none`: nothing, not even a resolver. `allowlist`: the resolver and each
 * allowed name (`pypi.org`), subdomains (`*.github.com`), IPv4 address or
 * network on the internet (`8.8.8.0/24`). */
export type NetworkMode = "public" | "none" | "allowlist";

function networkOf(network: NetworkMode | undefined, allow: string[] | undefined): Record<string, unknown> {
  const mode = network ?? "allowlist";
  if (mode === "allowlist") return { mode, allow: allow ?? [] };
  if (allow !== undefined) throw new DvmError(`allow is for an allowlist, not the network ${JSON.stringify(mode)}`);
  return { mode };
}

export type SandboxSpec = Pick<ApiSpec, "name"> & Partial<ApiSpec>;

/** The sandbox one was branched from, and the point of its recording the
 * branch replayed to: the one asked for until the switch to live lands,
 * then where it landed, at or after it, and when (`recordingNs`). */
export interface BranchedFrom {
  sandbox: number;
  thread: number;
  event: number;
  recordingNs: number | null;
}

function branchedFromOf(sandbox: { branched_from?: ApiBranchedFrom | null }): BranchedFrom | null {
  const from = sandbox.branched_from;
  return from
    ? { sandbox: from.sandbox, thread: from.thread, event: from.event, recordingNs: from.recording_ns }
    : null;
}

export class Sandbox implements AsyncDisposable {
  readonly id: number;
  readonly name: string;
  readonly #calls: SandboxCalls;
  readonly #takesCommands: boolean;
  readonly #inputOffset: number | undefined;
  #spec: SandboxSpec;
  #branchedFrom: BranchedFrom | null;
  #session?: SandboxSession;

  /** A handle, over `connection`, to the sandbox the API answered with:
   * `Sandbox.create` and `Sandbox.connect` make one. */
  constructor(
    connection: Connection,
    sandbox: { id: number; spec: SandboxSpec; branched_from?: ApiBranchedFrom | null },
    inputOffset?: number,
  ) {
    this.id = sandbox.id;
    this.name = sandbox.spec.name;
    this.#branchedFrom = branchedFromOf(sandbox);
    this.#spec = { ...sandbox.spec };
    this.#calls = new SandboxCalls(connection, sandbox.id);
    this.#takesCommands = !sandbox.spec.command?.length && sandbox.spec.entrypoint == null;
    this.#inputOffset = inputOffset;
  }

  get spec(): SandboxSpec {
    return { ...this.#spec };
  }

  get branchedFrom(): BranchedFrom | null {
    return this.#branchedFrom && { ...this.#branchedFrom };
  }

  /** A sandbox of `image` (as `docker run` takes it), once it's running.
   * Without command or entrypoint it takes commands, replacing the image's
   * own program. A `signal` that aborts while it starts stops it. */
  static async create(image: string, options: SandboxOptions = {}): Promise<Sandbox> {
    const draft: Record<string, unknown> = { image };
    if (options.command !== undefined) draft.command = options.command;
    if (options.entrypoint !== undefined) draft.entrypoint = options.entrypoint;
    if (options.cpus !== undefined) draft.cpus = options.cpus;
    if (options.memoryMib !== undefined) draft.memory_mib = options.memoryMib;
    if (options.seed !== undefined) draft.seed = options.seed;
    if (options.name !== undefined) draft.name = options.name;
    const env = Object.entries(options.env ?? {});
    if (env.length > 0) draft.environment = env.map(([name, value]) => ({ name, value }));
    if (options.network !== undefined || options.allow !== undefined) {
      draft.network = networkOf(options.network, options.allow);
    }
    return Sandbox.#started(await Connection.open(options), "/sandboxes", draft, 0, options.signal);
  }

  /** A new sandbox, once it runs live, that replays this ended one to the
   * first quiet moment at or after `thread`'s `event`, then runs live,
   * recorded, with the same spec. Its `branchedFrom` says where the switch
   * landed. A `signal` that aborts while it starts stops it. */
  branch(thread: number, event: number, options: CallOptions = {}): Promise<Sandbox> {
    const calls = this.#calls;
    return Sandbox.#started(calls.connection, `${calls.path}/branch`, { thread, event }, undefined, options.signal);
  }

  /** A handle to a sandbox made elsewhere. */
  static async connect(sandboxId: number, options: ClientOptions & CallOptions = {}): Promise<Sandbox> {
    const connection = await Connection.open(options);
    const sandbox = await connection.json<ApiSandbox>("GET", `/sandboxes/${sandboxId}`, options);
    return new Sandbox(connection, sandbox);
  }

  /** Where it is: `queued`, `running`, `paused`, `exited`, `stopped`, `failed`. */
  state(options: CallOptions = {}): Promise<RunState> {
    return this.#calls.state(options);
  }

  async pause(options: CallOptions = {}): Promise<void> {
    await this.#act("pause", options);
  }

  async resume(options: CallOptions = {}): Promise<void> {
    await this.#act("resume", options);
  }

  /** Where its connections out may go from now on; those open stay. */
  async setNetwork(network: NetworkMode, allow?: string[], options: CallOptions = {}): Promise<void> {
    const calls = this.#calls;
    const body = networkOf(network, allow);
    const updated = await calls.whileLive(() =>
      calls.connection.json<ApiSandbox>("PUT", `${calls.path}/network`, { ...options, body }),
    );
    if (updated?.spec) this.#spec = { ...updated.spec };
  }

  /** Ends it, as `docker kill` does, and waits until it has ended. Its
   * recording stays whole: it can be sought and inspected like an exited one. */
  async stop(options: CallOptions = {}): Promise<void> {
    const calls = this.#calls;
    let run: ApiRun;
    try {
      run = await calls.connection.json<ApiRun>("POST", `${calls.path}/stop`, { ...options, idempotent: true });
    } catch (refused) {
      if (!(refused instanceof ConflictError)) throw refused;
      run = (await calls.connection.json<ApiSandbox>("GET", calls.path, options)).run;
      if (new RunState(run.state).isActive) throw refused;
    }
  }

  /** The program's exit code; stopped and failed runs throw their error. */
  async wait(options: CallOptions = {}): Promise<number> {
    let run = (await this.#calls.connection.json<ApiSandbox>("GET", this.#calls.path, options)).run;
    for (;;) {
      const state = new RunState(run.state);
      if (run.state.kind === "exited") return run.state.code!;
      if (!state.isActive) throw endedErrorOf(this.id, state);
      run = (await this.#newerThan(run, options.signal)).run;
    }
  }

  async run(command: string[] | string, options: CommandOptions = {}): Promise<CommandResult> {
    const handle = await this.start(command, { ...options, stdin: options.stdin ?? new Uint8Array() });
    return handle.wait(options);
  }

  async start(command: string[] | string, options: CommandOptions = {}): Promise<Command> {
    return this.#commandSession().start(command, options);
  }

  async writeFile(path: string, data: Uint8Array, options: WriteFileOptions = {}): Promise<void> {
    await this.#commandSession().writeFile(path, data, options);
  }

  async readFile(path: string, options: CallOptions = {}): Promise<Uint8Array> {
    return this.#commandSession().readFile(path, options);
  }

  #commandSession(): SandboxSession {
    if (!this.#takesCommands) throw new DvmError("this sandbox runs a supplied program and does not take commands");
    return this.#session ??= new SandboxSession(this.#calls, (options) => this.wait(options), this.#inputOffset);
  }

  /** Raw process output; a command sandbox's stdout is server answer frames. */
  async output(options: CallOptions = {}): Promise<Output> {
    return readOutput(this.#calls.connection, `${this.#calls.path}/output`, options);
  }

  async seek(options: SeekOptions = {}): Promise<SandboxPoint> {
    const { atNs, thread, event, watch, signal } = options;
    if (atNs !== undefined && (thread !== undefined || event !== undefined)) {
      throw new DvmError("pass atNs or thread and event, not both");
    }
    if ((thread === undefined) !== (event === undefined)) {
      throw new DvmError("thread and event must be passed together");
    }
    let target: ApiSeekTarget;
    if (atNs !== undefined) target = { kind: "at_ns", ns: atNs };
    else if (thread !== undefined && event !== undefined) target = { kind: "event", thread, event };
    else target = { kind: "end" };
    return seekPoint(this.#calls.connection, this.id, target, watch, signal, (thread, event, options) =>
      this.branch(thread, event, options));
  }

  /** `await using` stops it if it hasn't ended. */
  async [Symbol.asyncDispose](): Promise<void> {
    try {
      if ((await this.state()).isActive) await this.stop();
    } finally { await this.#session?.close(); }
  }

  static async #started(
    connection: Connection,
    path: string,
    body: Record<string, unknown>,
    inputOffset: number | undefined,
    signal: AbortSignal | undefined,
  ): Promise<Sandbox> {
    const created = await connection.json<ApiSandbox>("POST", path, { body, signal });
    const sandbox = new Sandbox(connection, created, inputOffset);
    try {
      await sandbox.#waitUntilLive(created, signal);
    } catch (error) {
      if (signal?.aborted) {
        await connection.json("POST", `${sandbox.#calls.path}/stop`).catch(() => undefined);
      }
      throw error;
    }
    return sandbox;
  }

  async #act(action: "pause" | "resume", options: CallOptions): Promise<void> {
    const calls = this.#calls;
    await calls.whileLive(() => calls.connection.json("POST", `${calls.path}/${action}`, options));
  }

  /** Once its process runs, and a branch's past the switch to live, which
   * it refuses input until. */
  async #waitUntilLive(sandbox: ApiSandbox, signal?: AbortSignal): Promise<void> {
    for (;;) {
      const state = new RunState(sandbox.run.state);
      this.#branchedFrom = branchedFromOf(sandbox);
      const live = this.#branchedFrom === null || this.#branchedFrom.recordingNs !== null;
      if (live && ["running", "paused", "exited"].includes(state.kind)) return;
      if (!state.isActive) throw endedErrorOf(this.id, state);
      sandbox = await this.#newerThan(sandbox.run, signal);
    }
  }

  #newerThan(run: ApiRun, signal?: AbortSignal): Promise<ApiSandbox> {
    const calls = this.#calls;
    return calls.connection.json<ApiSandbox>("GET", calls.path, {
      query: { newer_than: run.version },
      signal,
    });
  }
}
