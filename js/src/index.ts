/** dvm.run's SDK: command sessions or supplied programs, and point-in-time inspection. */
export { type CallOptions, type ClientOptions } from "./connection.ts";
export {
  CallError,
  NetworkError,
  type RefusalBody,
  ApiError,
  AuthenticationError,
  ConflictError,
  DvmError,
  InvalidRequestError,
  NotFoundError,
  SandboxEndedError,
  SandboxFailedError,
} from "./errors.ts";
export {
  type DecodedArgument,
  type DirEntry,
  type FileStat,
  type Output,
  SandboxPoint,
  type SeekOptions,
  type StatOptions,
  type StepOptions,
  type StopEvent,
  type WatchInput,
} from "./point.ts";
export { type RunKind, RunState } from "./run-state.ts";
export {
  Branch,
  type BranchedFrom,
  type NetworkMode,
  Sandbox,
  Service,
  type SandboxOptions,
  type SandboxSpec,
} from "./sandbox.ts";

export {
  Command,
  type CommandOptions,
  type CommandResult,
  type WriteFileOptions,
} from "./sandbox-session.ts";

export { Client, CommandInput, type GoOn, SIGN_IN_PATH, fileErrorOf, stopErrorOf } from "./client.ts";
export type * as api from "./controller-api.ts";
export { CommandOutput, type WriteOutput } from "./command-output.ts";
export { FrameReader, encodeFrame, readFrame, type Frame } from "./frame.ts";
export { ShellInput, shellRequest, isShell } from "./shell.ts";
export { desktopRequest, isDesktop, encodeDesktopInput, type DesktopInput } from "./desktop.ts";
export {
  FILM_FORMAT,
  Film,
  FilmHistory,
  LiveScreen,
  decodeScreenFile,
  decodeStopScreen,
  type FilmFrame,
  type FilmPoint,
  type ScreenFrame,
  type Picture,
} from "./screen.ts";
