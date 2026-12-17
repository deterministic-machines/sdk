import init, { open, type Client as NativeClient } from "./wasm/core.js";
import {
  ApiError,
  AuthenticationError,
  ConflictError,
  DvmError,
  InvalidRequestError,
  NetworkError,
  NotFoundError,
  SandboxEndedError,
  SandboxFailedError,
} from "./errors.ts";
import { RunState, type ApiRunState } from "./run-state.ts";
import type { FileError, StopError } from "./controller-api.ts";

const wasm = new URL("./wasm/core_bg.wasm", import.meta.url);
await init({
  module_or_path: wasm.protocol === "file:" ? await (await import("node:fs/promises")).readFile(wasm) : wasm,
});

export const DEFAULT_API_URL = "https://dashboard.dvm.run";
export interface ClientOptions {
  apiUrl?: string;
  apiKey?: string;
}
export interface CallOptions {
  signal?: AbortSignal;
}

export function apiUrlOf(given?: string): string {
  return (given || (typeof process !== "undefined" && process.env?.DVM_API_URL) || DEFAULT_API_URL).replace(
    /\/+$/,
    "",
  );
}

export async function connect({ apiKey, apiUrl }: ClientOptions): Promise<NativeClient> {
  if (typeof window !== "undefined" && !apiKey) {
    if (apiUrl && new URL(apiUrl).origin !== window.location.origin)
      throw new DvmError("a browser session requires a same-origin API");
    return open(window.location.origin);
  }
  const url = apiUrlOf(apiUrl);
  const key =
    apiKey ||
    (typeof process !== "undefined" && process.env?.DVM_API_KEY) ||
    (await (await import("./credentials.ts")).savedKey(url));
  if (!key) throw new DvmError(`no API key for ${url}: run \`dvm-run login\`, or set DVM_API_KEY`);
  return open(url, key);
}

type Failure = {
  message: string;
  sandbox?: number;
  state?: ApiRunState;
  status?: number;
  file_error?: FileError;
  stop_error?: StopError;
  network?: boolean;
};

export function failure(error: unknown): Error {
  if (error instanceof Error) return error;
  const body = error as Failure;
  if (body.sandbox !== undefined && body.state) {
    const state = new RunState(body.state);
    return state.kind === "failed"
      ? new SandboxFailedError(body.sandbox, state)
      : new SandboxEndedError(body.sandbox, state);
  }
  if (body.status !== undefined) {
    const kind =
      (
        {
          400: InvalidRequestError,
          401: AuthenticationError,
          404: NotFoundError,
          409: ConflictError,
        } as Record<number, typeof ApiError>
      )[body.status] ?? ApiError;
    return new kind(body.status, body.message, body);
  }
  return body.network ? new NetworkError(body.message) : new DvmError(body.message);
}

export async function call<T>(pending: Promise<T>, signal?: AbortSignal): Promise<T> {
  try {
    return await pending;
  } catch (error) {
    if (signal?.aborted) throw signal.reason;
    throw failure(error);
  }
}
