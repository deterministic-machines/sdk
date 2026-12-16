import type { FileError, StopError } from "./controller-api.ts";
/** What the SDK throws. A program's exit code is never one of these. */

import type { RunState } from "./run-state.ts";

/** Anything the SDK throws. */
export class DvmError extends Error {
  constructor(message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = new.target.name;
  }
}

export type RefusalBody = { message: string; file_error?: FileError; stop_error?: StopError };

export class CallError extends DvmError {
  readonly status: number | undefined;
  readonly fileError: FileError | undefined;
  readonly stopError: StopError | undefined;

  constructor(body: string | RefusalBody, status?: number) {
    super(typeof body === "string" ? body : body.message);
    this.status = status;
    if (typeof body !== "string") {
      this.fileError = body.file_error;
      this.stopError = body.stop_error;
    }
  }

  get signedOut() {
    return this.status === 401;
  }
  get creditUsedUp() {
    return this.status === 402;
  }
}

export class NetworkError extends CallError {}

/** dvm.run refused a request: its status, and its reason. */
export class ApiError extends CallError {
  declare readonly status: number;
  readonly reason: string;

  constructor(status: number, reason: string, details?: RefusalBody) {
    super(details ?? reason, status);
    this.status = status;
    this.reason = reason;
  }
}

/** 400: the request isn't one dvm.run takes, such as an image that isn't one. */
export class InvalidRequestError extends ApiError {}

/** 401: the API key was revoked, or isn't one. */
export class AuthenticationError extends ApiError {}

/** 404: no such sandbox, or not the key's user's. */
export class NotFoundError extends ApiError {}

/** 409: what was asked can't be done in the state it's in. */
export class ConflictError extends ApiError {}

/** The sandbox ended before the call could act on it. */
export class SandboxEndedError extends DvmError {
  readonly sandboxId: number;
  readonly state: RunState;

  constructor(sandboxId: number, state: RunState, message = `sandbox ${sandboxId} is ${state.kind}`) {
    super(message);
    this.sandboxId = sandboxId;
    this.state = state;
  }
}

/** dvm or the platform ended the sandbox, and why: a syscall dvm can't
 * serve, a limit, its runner going away. */
export class SandboxFailedError extends SandboxEndedError {
  readonly reason: string;

  constructor(sandboxId: number, state: RunState) {
    super(sandboxId, state, `sandbox ${sandboxId} failed: ${state.reason}`);
    this.reason = state.reason ?? "";
  }
}
