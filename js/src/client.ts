import type * as api from "./controller-api.ts";
import { call, connect, type ClientOptions } from "./connection.ts";
import { CallError, DvmError } from "./errors.ts";
import { CommandOutput, type WriteOutput } from "./command-output.ts";
import type { Output } from "./point.ts";
import * as core from "./wasm/core.js";

export const SIGN_IN_PATH = "/api/auth/github";

export function fileErrorOf(error: unknown) {
  return error instanceof CallError ? error.fileError : undefined;
}

export function stopErrorOf(error: unknown) {
  return error instanceof CallError ? error.stopError : undefined;
}

export type GoOn =
  | { to: "next"; watchPoints?: readonly api.WatchPoint[] }
  | { to: "continue"; recordEvents?: boolean; watchPoints?: readonly api.WatchPoint[] };

type Bytes = Uint8Array<ArrayBuffer>;
type Stop = number | undefined;

export class Client {
  readonly #core: core.Client;
  private constructor(handle: core.Client) {
    this.#core = handle;
  }

  static async open(options: ClientOptions = {}) {
    return new Client(await connect(options));
  }

  /** Use the browser's session cookie at `apiUrl`, the page's own origin unless given. */
  static session(apiUrl = globalThis.location.origin) {
    return new Client(core.open(apiUrl));
  }

  me = (): Promise<api.Account> => call(this.#core.me("[]"));
  signOut = (): Promise<void> => call(this.#core.sign_out("[]"));
  leaveWaitlistDetails = (details: api.WaitlistDetails): Promise<api.Waitlisted> =>
    call(this.#core.leave_waitlist_details(JSON.stringify([details])));
  billing = (): Promise<api.Billing> => call(this.#core.billing("[]"));
  checkout = (): Promise<api.BillingRedirect> => call(this.#core.checkout("[]"));
  billingPortal = (): Promise<api.BillingRedirect> => call(this.#core.billing_portal("[]"));
  apiKeys = (): Promise<api.ApiKey[]> => call(this.#core.api_keys("[]"));
  createApiKey = (name: string): Promise<api.CreatedApiKey> =>
    call(this.#core.create_api_key(JSON.stringify([name])));
  revokeApiKey = (id: number): Promise<void> => call(this.#core.revoke_api_key(JSON.stringify([id])));
  sshAccess = (): Promise<api.SshAccess> => call(this.#core.ssh_access("[]"));
  githubSshKeys = (): Promise<api.GitHubSshKeys> => call(this.#core.github_ssh_keys("[]"));
  importGithubSshKeys = (fingerprints: readonly string[]): Promise<api.SshKey[]> =>
    call(this.#core.import_github_ssh_keys(JSON.stringify([fingerprints])));
  addSshKey = (label: string, publicKey: string): Promise<api.SshKey> =>
    call(this.#core.add_ssh_key(JSON.stringify([label, publicKey])));
  removeSshKey = (id: number): Promise<void> => call(this.#core.remove_ssh_key(JSON.stringify([id])));
  cliLogin = (token: string): Promise<api.CliLogin> => call(this.#core.cli_login(JSON.stringify([token])));
  approveCliLogin = (token: string): Promise<void> =>
    call(this.#core.approve_cli_login(JSON.stringify([token])));

  /** The newest sandboxes made before `before`, of every product or of one. */
  sandboxes = (before?: number, product?: api.Product): Promise<api.SandboxesPage> =>
    call(this.#core.sandboxes(JSON.stringify([before, product])));
  sandbox = (id: number): Promise<api.Sandbox> => call(this.#core.sandbox(JSON.stringify([id])));
  checkForm = (form: api.SandboxForm): Promise<api.FormCheck> =>
    call(this.#core.check_form(JSON.stringify([form])));
  createSandbox = (draft: api.SandboxDraft): Promise<api.Sandbox> =>
    call(this.#core.enqueue(JSON.stringify([draft])));
  branchSandbox = (id: number, at: api.BranchSandbox): Promise<api.Sandbox> =>
    call(this.#core.branch_sandbox(JSON.stringify([id, at])));
  /** Not retried once it may have reached dvm.run: a lost answer can hide a batch it made. */
  branchMany = (id: number, request: api.BranchMany): Promise<api.BranchBatch> =>
    call(this.#core.branch_many(JSON.stringify([id, request])));
  sandboxHistory = (id: number): Promise<api.SandboxHistory> =>
    call(this.#core.sandbox_history(JSON.stringify([id])));
  /** The boots of the machine the recording `id` belongs to, and the newer
   * release `id` can upgrade to, `upgrade_to`, when one is offered. */
  sandboxBoots = (id: number): Promise<api.SandboxBoots> =>
    call(this.#core.sandbox_boots(JSON.stringify([id])));
  /** Reboots the running session `id`: the machine's next boot, from the
   * files it saved, on the same release; it may still be queued. dvm.run takes one
   * reboot of a recording at most, so a retry answers with that boot or a
   * conflict, never a second one. */
  rebootSandbox = (id: number): Promise<api.Sandbox> =>
    call(this.#core.reboot_sandbox(JSON.stringify([id])));
  /** Reboots the running session `id` onto `release`, the newer release its
   * boots offer as `upgrade_to`. Answers once dvm.run accepts, which can
   * take a while as the runner fetches the release. The same request again
   * answers with the same boot. Another release, or a reboot, is a
   * conflict. */
  upgradeSandbox = (id: number, release: string): Promise<api.Sandbox> =>
    call(this.#core.upgrade_sandbox(JSON.stringify([id, release])));
  deleteSandbox = (id: number): Promise<void> => call(this.#core.delete_sandbox(JSON.stringify([id])));
  setNetwork = (id: number, network: api.SandboxNetwork): Promise<api.Sandbox> =>
    call(this.#core.set_network(JSON.stringify([id, network])));
  /** Whether the session `id` keeps running while none of its commands does. */
  setKeepRunning = (id: number, keepRunning: boolean): Promise<api.Sandbox> =>
    call(this.#core.set_keep_running(JSON.stringify([id, keepRunning])));
  /** Replaces its owner's evaluation of the ended sandbox `id`. */
  setEvaluation = (id: number, evaluation: api.Evaluation): Promise<api.Run> =>
    call(this.#core.set_evaluation(JSON.stringify([id, evaluation])));
  act = (id: number, action: api.RunAction): Promise<api.Run> =>
    call(this.#core.act(JSON.stringify([id, action])));
  stats = (id: number): Promise<api.StatsSample[]> => call(this.#core.stats(JSON.stringify([id])));
  timeline = (id: number): Promise<api.SandboxTimeline | null> =>
    call(this.#core.timeline(JSON.stringify([id])));
  /** One page of raw output at byte offsets. Command sessions frame all replies on stdout. */
  async sandboxOutputAfter(id: number, offset: number, stderrOffset: number, signal?: AbortSignal): Promise<Output> {
    const [, stdout, stderr] = await call(
      this.#core.sandbox_output_after(JSON.stringify([id, offset, stderrOffset]), signal),
      signal,
    );
    return { stdout, stderr };
  }
  /** All calls in input order, including those still running. */
  sandboxCalls = (id: number): Promise<api.SandboxCall[]> =>
    call(this.#core.sandbox_calls(JSON.stringify([id])));
  /** The calls that changed of up to 256 sandboxes, once any did; none if none
   * does for a while. What doesn't fit in an answer comes with the next. A
   * sandbox that can't be seen has none. */
  changedCalls = (seen: readonly api.CallsSeen[], signal?: AbortSignal): Promise<api.ChangedCalls[]> =>
    call(this.#core.changed_calls(JSON.stringify([seen]), signal), signal);
  callOutput = (id: number, callId: number): Promise<api.CallOutput> =>
    call(this.#core.call_output(JSON.stringify([id, callId])));

  /** Queues a build. `source` is the gzipped tar a local installable is of.
   * Asked again through an outage of up to a minute, it still makes one build. */
  createBuild = (build: api.NewBuild, source?: Uint8Array): Promise<api.Build> =>
    call(this.#core.create_build(JSON.stringify([build]), undefined, source));
  builds = (before?: number): Promise<api.BuildsPage> => call(this.#core.builds(JSON.stringify([before])));
  /** The build at once, or once it is newer than the version last seen. */
  build = (id: number, newerThan?: number, signal?: AbortSignal): Promise<api.Build> =>
    call(this.#core.build(JSON.stringify([id, newerThan]), signal), signal);
  /** Read from `offset`, waiting for new log bytes while the build runs. */
  buildLog = async (
    id: number,
    offset: number,
    signal?: AbortSignal,
  ): Promise<{ part: api.BuildLogPart; bytes: Bytes }> => {
    const [part, bytes] = await call(this.#core.build_log(JSON.stringify([id, offset]), signal), signal);
    return { part, bytes };
  };
  stopBuild = (id: number): Promise<api.Build> => call(this.#core.stop_build(JSON.stringify([id])));
  /** Deletes the build, its artifact and its recordings. */
  deleteBuild = (id: number): Promise<void> => call(this.#core.delete_build(JSON.stringify([id])));
  /** The runs of GitHub Actions workflows with a job in a sandbox, newest first. */
  ciRuns = (before?: number): Promise<api.CiRunsPage> => call(this.#core.ci_runs(JSON.stringify([before])));
  /** The GitHub Actions job that the sandbox `id` ran, or that it's a branch of. */
  ciJob = (id: number): Promise<api.CiJobRun> => call(this.#core.ci_job(JSON.stringify([id])));
  buildArtifactUrl = (id: number): string => this.#core.artifact_url(JSON.stringify([id]));

  seek = (
    id: number,
    target: api.SeekTarget,
    watchPoints?: readonly api.WatchPoint[],
    after?: number,
  ): Promise<api.SandboxInspection> =>
    call(
      this.#core.seek(
        JSON.stringify([id, { target, watch_points: watchPoints?.length ? watchPoints : undefined }, after]),
      ),
    );
  inspection = (id: number): Promise<api.SandboxInspection> =>
    call(this.#core.inspection(JSON.stringify([id])));
  prepareInspection = (id: number): Promise<void> =>
    call(this.#core.prepare_inspection(JSON.stringify([id])));
  inspectionStops = (id: number): Promise<api.InspectionStop[]> =>
    call(this.#core.inspection_stops(JSON.stringify([id])));
  inspectionStats = (id: number): Promise<api.StatsSample[]> =>
    call(this.#core.inspection_stats(JSON.stringify([id])));
  inspectionEvents = (id: number): Promise<api.WatchedEvents> =>
    call(this.#core.inspection_events(JSON.stringify([id])));
  pauseInspection = (id: number): Promise<api.SandboxInspection> =>
    call(this.#core.pause_inspection(JSON.stringify([id])));
  advanceInspection = (id: number, stop: number, how: GoOn): Promise<api.SandboxInspection> => {
    const step = { stop_number: stop, watch_points: how.watchPoints?.length ? how.watchPoints : undefined };
    return how.to === "next"
      ? call(this.#core.step_inspection(JSON.stringify([id, step])))
      : call(
          this.#core.continue_inspection(JSON.stringify([id, { ...step, collect_events: how.recordEvents }])),
        );
  };
  stopStack = (id: number, stop: number): Promise<api.StoppedStack> =>
    call(this.#core.stop_stack(JSON.stringify([id, stop])));

  fileStatus = (id: number, stop: Stop, file: number): Promise<api.FileStatus> =>
    call(this.#core.file_status(JSON.stringify([id, stop, file])));
  fileEntries = (id: number, stop: Stop, file: number, from: number): Promise<api.DirectoryPage> =>
    call(this.#core.file_entries(JSON.stringify([id, stop, file, from])));
  fileBytes = (
    id: number,
    stop: Stop,
    file: number,
    offset: number,
    length: number,
  ): Promise<api.FileBytes> => call(this.#core.file_bytes(JSON.stringify([id, stop, file, offset, length])));
  fileContents = (id: number, stop: Stop, file: number, signal?: AbortSignal): Promise<Bytes> =>
    call(this.#core.file_contents(JSON.stringify([id, stop, file]), signal), signal);
  fileDownloadUrl = (id: number, stop: Stop, file: number, name?: api.FileName): string =>
    this.#core.file_url(JSON.stringify([id, stop, file, name]));
  askFileChanges = (
    id: number,
    request: api.FileChangesRequest,
    signal?: AbortSignal,
  ): Promise<api.FileChangesExport> =>
    call(this.#core.ask_file_changes(JSON.stringify([id, request]), signal), signal);
  fileChangesAfter = (
    id: number,
    exported: api.FileChangesExport,
    signal?: AbortSignal,
  ): Promise<api.FileChangesExport> =>
    call(this.#core.file_changes_after(JSON.stringify([id, exported.id, exported.length]), signal), signal);
  fileChangesDownloadUrl = (id: number, exported: api.FileChangesExport): string =>
    this.#core.changes_url(JSON.stringify([id, exported.id]));
  downloadChanges = (id: number, exported: api.FileChangesExport, signal?: AbortSignal): Promise<Bytes> =>
    call(this.#core.download_changes(JSON.stringify([id, exported.id]), signal), signal);

  makeFilm = (id: number): Promise<api.SandboxFilm> => call(this.#core.make_film(JSON.stringify([id])));
  film = async (
    id: number,
    offset?: number,
    signal?: AbortSignal,
  ): Promise<{ part: api.FilmPart; bytes: Bytes }> => {
    const [part, bytes] = await call(this.#core.film(JSON.stringify([id, offset]), signal), signal);
    return { part, bytes };
  };
  /** What `film(id)` says of the film, without its bytes: a controller that
   * predates the ask answers as `film(id)` does. */
  filmHeader = async (id: number, signal?: AbortSignal): Promise<{ part: api.FilmPart; bytes: Bytes }> => {
    const [part, bytes] = await call(this.#core.film_header(JSON.stringify([id]), signal), signal);
    return { part, bytes };
  };
  stopScreen = async (
    id: number,
    stop: number,
    signal?: AbortSignal,
  ): Promise<{ size: number; compressed: Bytes } | null> => {
    const frame = await call(this.#core.stop_screen(JSON.stringify([id, stop]), signal), signal);
    return frame && { size: frame[0].size, compressed: frame[1] };
  };
  liveScreen = async (
    id: number,
    after?: number,
    signal?: AbortSignal,
  ): Promise<{ part: api.LiveScreenPart; records: Bytes }> => {
    const [part, records] = await call(this.#core.live_screen(JSON.stringify([id, after]), signal), signal);
    return { part, records };
  };

  commandOutput(sandbox: number, id: number, write: WriteOutput, signal?: AbortSignal): CommandOutput {
    return new CommandOutput(this, sandbox, id, write, signal);
  }

  commandInput(id: number) {
    return new CommandInput(call(this.#core.command_input(JSON.stringify([id]))));
  }

  /** A fresh ready event and snapshot follow each reconnection. Once it was
   * ready, only a refusal ends it: it goes on through an outage. Given
   * `disconnected`, it's told of every failure instead, and the stream goes
   * on past each until `signal` aborts. */
  async *events(
    following: api.Following = {},
    signal?: AbortSignal,
    disconnected?: (reason: Error) => void,
  ): AsyncGenerator<api.ControllerEvent> {
    const events: core.Events = await call(this.#core.events(JSON.stringify([following])));
    try {
      while (!signal?.aborted) {
        let event: api.ControllerEvent;
        try {
          event = await call(
            disconnected ? events.next("[]", signal) : events.next_through_outages("[]", signal),
            signal,
          );
        } catch (error) {
          if (signal?.aborted) return;
          if (!disconnected || !(error instanceof Error)) throw error;
          disconnected(error);
          continue;
        }
        yield event;
      }
    } finally {
      events.free();
    }
  }
}

export class CommandInput {
  readonly #input: Promise<core.Input>;
  constructor(input: Promise<core.Input>) {
    this.#input = input;
  }

  async run(run: api.SandboxRun, newest?: number): Promise<number> {
    return call((await this.#input).run(JSON.stringify([run, newest])));
  }
  async runFirst(run: api.SandboxRun): Promise<number | undefined> {
    return (await call((await this.#input).run_first(JSON.stringify([run])))) ?? undefined;
  }
  async stdin(id: number, bytes: Uint8Array): Promise<void> {
    return call((await this.#input).stdin(JSON.stringify([id]), undefined, bytes));
  }
  /** Writes what's typed at a command's terminal, which goes on through an
   * outage. If others wrote meanwhile, it may be lost in one, where `stdin`
   * would fail. */
  async keys(id: number, bytes: Uint8Array): Promise<void> {
    return call((await this.#input).keys(JSON.stringify([id]), undefined, bytes));
  }
  async closeStdin(id: number): Promise<void> {
    return call((await this.#input).close_stdin(JSON.stringify([id])));
  }
  async flush(): Promise<void> {
    return call((await this.#input).flush("[]"));
  }
}
