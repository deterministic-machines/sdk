import type * as core from "./wasm/core.js";
import type {
  BranchedFrom as ApiBranchedFrom,
  Evaluation,
  Run,
  SandboxBoots,
  SandboxHistory,
  SeekTarget,
  SandboxSpec as ApiSpec,
} from "./controller-api.ts";
import { call, connect, type CallOptions, type ClientOptions } from "./connection.ts";
import { DvmError } from "./errors.ts";
import { SandboxPoint, type Output, type SeekOptions } from "./point.ts";
import { RunState } from "./run-state.ts";
import {
  Command,
  type CommandOptions,
  type CommandResult,
  type WriteFileOptions,
} from "./sandbox-session.ts";

/** What a sandbox is made of; left out: 1 vCPU, 1024 MiB, seed 0, no
 * variables beyond the image's, and named after the image. */
export interface SandboxOptions extends ClientOptions, CallOptions {
  command?: string[];
  compose?: ApiSpec["compose"];
  entrypoint?: string;
  cpus?: number;
  memoryMib?: number;
  seed?: number;
  env?: Record<string, string>;
  name?: string;
  /** The product it belongs to: `rle` unless given. */
  product?: "rle" | "computer";
  /** Where its connections out may go (`setNetwork`): `public` unless given. */
  network?: NetworkMode;
  /** An allowlist's entries; alone, they make one. */
  allow?: string[];
  /** Keep it running while none of its commands does (`setKeepRunning`): it's
   * paused until the next one unless given. */
  keepRunning?: boolean;
}

/** `public`: the internet, none of its runner's own or LAN addresses.
 * `none`: nothing, not even a resolver. `allowlist`: the resolver and each
 * allowed name (`pypi.org`), subdomains (`*.github.com`), IPv4 address or
 * network on the internet (`8.8.8.0/24`). */
export type NetworkMode = "public" | "none" | "allowlist";

function networkOf(network: NetworkMode | undefined, allow: string[] | undefined): Record<string, unknown> {
  const mode = network ?? "allowlist";
  if (mode === "allowlist") return { mode, allow: allow ?? [] };
  if (allow !== undefined)
    throw new DvmError(`allow is for an allowlist, not the network ${JSON.stringify(mode)}`);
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

class Commands<H extends core.SandboxHandle | core.ServiceHandle> {
  protected readonly handle: H;

  constructor(handle: H) {
    this.handle = handle;
  }

  async run(command: string[] | string, options: CommandOptions = {}): Promise<CommandResult> {
    const handle = await this.start(command, { ...options, stdin: options.stdin ?? new Uint8Array() });
    return handle.wait(options);
  }

  async start(command: string[] | string, options: CommandOptions = {}): Promise<Command> {
    const { signal, env, cwd, user, cpus, stdin } = options;
    const run = {
      ...(typeof command === "string" ? { script: command } : { argv: command }),
      env,
      cwd,
      user,
      cpus,
      stdin: true,
    };
    return new Command(await call(this.handle.start(JSON.stringify([run]), signal, stdin), signal));
  }

  writeFile(path: string, data: Uint8Array, { mode, signal }: WriteFileOptions = {}): Promise<void> {
    return call(this.handle.write_file(JSON.stringify([path, mode]), signal, data), signal);
  }

  readFile(path: string, { signal }: CallOptions = {}): Promise<Uint8Array> {
    return call(this.handle.read_file(JSON.stringify([path]), signal), signal);
  }
}

/** Commands and files in one Compose service. */
export class Service extends Commands<core.ServiceHandle> {
  /** Send SIGKILL to this service and wait for its processes to exit. */
  stop({ signal }: CallOptions = {}): Promise<void> {
    return call(this.handle.stop("[]", signal), signal);
  }
}

export class Sandbox extends Commands<core.SandboxHandle> implements AsyncDisposable {
  readonly id: number;
  readonly name: string;
  #spec: SandboxSpec;
  readonly branchedFrom: BranchedFrom | null;

  private constructor(
    handle: core.SandboxHandle,
    [id, spec, from]: [number, ApiSpec, ApiBranchedFrom | null],
  ) {
    super(handle);
    this.id = id;
    this.name = spec.name;
    this.#spec = spec;
    this.branchedFrom = branchedFromOf({ branched_from: from });
  }

  /** @internal */
  static async wrap(handle: core.SandboxHandle): Promise<Sandbox> {
    return new Sandbox(handle, await call(handle.info("[]")));
  }

  get spec(): SandboxSpec {
    return { ...this.#spec };
  }

  /** A sandbox of `image` (as `docker run` takes it), once it's running.
   * Without command or entrypoint it takes commands, replacing the image's
   * own program. A `signal` that aborts while it starts stops it. */
  static async create(image: string, options: SandboxOptions = {}): Promise<Sandbox> {
    const draft: Record<string, unknown> = { image };
    if (options.compose !== undefined) draft.compose = options.compose;
    if (options.command !== undefined) draft.command = options.command;
    if (options.entrypoint !== undefined) draft.entrypoint = options.entrypoint;
    if (options.cpus !== undefined) draft.cpus = options.cpus;
    if (options.memoryMib !== undefined) draft.memory_mib = options.memoryMib;
    if (options.seed !== undefined) draft.seed = options.seed;
    if (options.name !== undefined) draft.name = options.name;
    if (options.product !== undefined) draft.product = options.product;
    const env = Object.entries(options.env ?? {});
    if (env.length > 0) draft.environment = env.map(([name, value]) => ({ name, value }));
    if (options.network !== undefined || options.allow !== undefined) {
      draft.network = networkOf(options.network, options.allow);
    }
    if (options.keepRunning !== undefined) draft.keep_running = options.keepRunning;
    const client = await connect(options);
    return Sandbox.wrap(await call(client.create(JSON.stringify([draft]), options.signal), options.signal));
  }

  async branch(thread: number, event: number, { signal }: CallOptions = {}): Promise<Sandbox> {
    return Sandbox.wrap(await call(this.handle.branch(JSON.stringify([thread, event]), signal), signal));
  }

  /** `count` new sandboxes, each as `branch` makes one, made together or not
   * at all: a `Branch` each, in the order dvm.run admitted them, once it
   * has. Each runs live as soon as a runner has room for it, so one can be
   * used before the others start. */
  async branchMany(thread: number, event: number, count: number, { signal }: CallOptions = {}): Promise<Branch[]> {
    return Branch.wrapAll(
      await call(this.handle.branch_many(JSON.stringify([thread, event, count]), signal), signal),
    );
  }

  /** The tree of branches it is in. */
  history({ signal }: CallOptions = {}): Promise<SandboxHistory> {
    return call(this.handle.history("[]", signal), signal);
  }

  /** The boots of the machine this recording belongs to, and the newer
   * release it can upgrade to, `upgrade_to`, when one is offered. */
  boots({ signal }: CallOptions = {}): Promise<SandboxBoots> {
    return call(this.handle.boots("[]", signal), signal);
  }

  /** Reboot the running session from its saved files on the same release.
   * Return a new handle once the next boot is live. The previous handle
   * stays on its original recording and can no longer write to it.
   * Once accepted, a reboot continues even if the caller stops waiting. */
  async reboot({ signal }: CallOptions = {}): Promise<Sandbox> {
    return Sandbox.wrap(await call(this.handle.reboot("[]", signal), signal));
  }

  /** Reboot onto `release`, the newer release `boots` offers as
   * `upgrade_to`, as `reboot` does. dvm.run never picks one. */
  async upgrade(release: string, { signal }: CallOptions = {}): Promise<Sandbox> {
    return Sandbox.wrap(await call(this.handle.upgrade(JSON.stringify([release]), signal), signal));
  }

  /** Its run, with `evaluation` as its owner's verdict on its task in place
   * of any before. It must have ended. dvm.run never evaluates one itself,
   * and a branch starts without its parent's evaluation. */
  setEvaluation(evaluation: Evaluation, { signal }: CallOptions = {}): Promise<Run> {
    return call(this.handle.set_evaluation(JSON.stringify([evaluation]), signal), signal);
  }

  static async connect(id: number, options: ClientOptions & CallOptions = {}): Promise<Sandbox> {
    const client = await connect(options);
    return Sandbox.wrap(await call(client.connect(JSON.stringify([id]), options.signal), options.signal));
  }

  /** Route commands and file transfers to one service without owning the sandbox. */
  async service(name: string, { signal }: CallOptions = {}): Promise<Service> {
    return new Service(await call(this.handle.service(JSON.stringify([name]), signal), signal));
  }

  stopService(name: string, { signal }: CallOptions = {}): Promise<void> {
    return call(this.handle.stop_service(JSON.stringify([name]), signal), signal);
  }

  async state({ signal }: CallOptions = {}): Promise<RunState> {
    return new RunState(await call(this.handle.state("[]", signal), signal));
  }

  pause({ signal }: CallOptions = {}): Promise<void> {
    return call(this.handle.pause("[]", signal), signal);
  }
  resume({ signal }: CallOptions = {}): Promise<void> {
    return call(this.handle.resume("[]", signal), signal);
  }
  stop({ signal }: CallOptions = {}): Promise<void> {
    return call(this.handle.stop("[]", signal), signal);
  }
  wait({ signal }: CallOptions = {}): Promise<number> {
    return call(this.handle.wait("[]", signal), signal);
  }

  async setNetwork(network: NetworkMode, allow?: string[], { signal }: CallOptions = {}): Promise<void> {
    this.#spec = await call(
      this.handle.set_network(JSON.stringify([networkOf(network, allow)]), signal),
      signal,
    );
  }

  /** Whether it keeps running from now on while none of its commands does. */
  async setKeepRunning(keepRunning: boolean, { signal }: CallOptions = {}): Promise<void> {
    this.#spec = await call(this.handle.set_keep_running(JSON.stringify([keepRunning]), signal), signal);
  }

  async output({ signal }: CallOptions = {}): Promise<Output> {
    const [, stdout, stderr] = await call(this.handle.output("[]", signal), signal);
    return { stdout, stderr };
  }

  async seek(options: SeekOptions = {}): Promise<SandboxPoint> {
    const { atNs, thread, event, watch, signal } = options;
    if (atNs !== undefined && (thread !== undefined || event !== undefined)) {
      throw new DvmError("pass atNs or thread and event, not both");
    }
    if ((thread === undefined) !== (event === undefined)) {
      throw new DvmError("thread and event must be passed together");
    }
    let target: SeekTarget;
    if (atNs !== undefined) target = { kind: "at_ns", ns: atNs };
    else if (thread !== undefined && event !== undefined) target = { kind: "event", thread, event };
    else target = { kind: "end" };
    return SandboxPoint.wrap(
      await call(this.handle.seek(JSON.stringify([target, watch ?? []]), signal), signal),
    );
  }

  async [Symbol.asyncDispose](): Promise<void> {
    if ((await this.state()).isActive) await this.stop();
  }
}

/** One of `branchMany`'s sandboxes, until it runs live. */
export class Branch {
  readonly id: number;
  readonly #handle: core.BranchHandle;

  private constructor(handle: core.BranchHandle, id: number) {
    this.#handle = handle;
    this.id = id;
  }

  /** @internal */
  static async wrapAll(handles: core.BranchHandle[]): Promise<Branch[]> {
    return Promise.all(handles.map(async (handle) => new Branch(handle, await call(handle.info("[]")))));
  }

  /** The sandbox once it runs live, as `branch` resolves to one, or why it
   * never will. It takes the branch: aborting `signal`, or a failure, stops
   * it. */
  async ready({ signal }: CallOptions = {}): Promise<Sandbox> {
    return Sandbox.wrap(await call(this.#handle.ready("[]", signal), signal));
  }

  /** Stops it, unless `ready` took it, and waits until it has ended. */
  stop({ signal }: CallOptions = {}): Promise<void> {
    return call(this.#handle.stop("[]", signal), signal);
  }
}
