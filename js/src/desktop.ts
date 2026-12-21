import { DESKTOP_SCRIPT, type SandboxCall, type SandboxRun } from "./controller-api.ts";
import * as core from "./wasm/core.js";
import "./connection.ts";

export type DesktopInput =
  | { kind: "move"; x: number; y: number }
  | { kind: "button"; button: 0 | 1 | 2; down: boolean }
  | { kind: "key"; code: string; down: boolean }
  | { kind: "wheel"; x: number; y: number };

/** Encode a desktop command's stdin. Use screen pixels, browser button numbers
 * and physical key codes. Wheel deltas are whole notches, positive right/down. */
export function encodeDesktopInput(event: DesktopInput): Uint8Array<ArrayBuffer> {
  return core.encode_desktop_input(JSON.stringify(event)) as Uint8Array<ArrayBuffer>;
}

export function desktopRequest(): SandboxRun {
  return { script: DESKTOP_SCRIPT, stdin: true };
}

export function isDesktop({ request }: SandboxCall): boolean {
  return (
    request.kind === "run" &&
    request.stdin &&
    "script" in request.program &&
    request.program.script === DESKTOP_SCRIPT
  );
}
