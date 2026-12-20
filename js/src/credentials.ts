/** The API keys `dvm login` saved, by the address of the dvm.run each is
 * for: `dvm/credentials.json` in `$XDG_CONFIG_HOME`, else in `~/.config`,
 * shared with the Python and Rust SDKs. */

import { readFile } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";

import { DvmError } from "./errors.ts";

export function credentialsPath(): string {
  const config = process.env.XDG_CONFIG_HOME || join(homedir(), ".config");
  return join(config, "dvm", "credentials.json");
}

/** The key saved for the dvm.run at `apiUrl`, if there's one. */
export async function savedKey(apiUrl: string): Promise<string | undefined> {
  const keys = await savedKeys(credentialsPath());
  const address = addressOf(apiUrl);
  return Object.hasOwn(keys, address) ? keys[address] : undefined;
}

async function savedKeys(path: string): Promise<Record<string, string>> {
  let text: string;
  try {
    text = await readFile(path, "utf8");
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return {};
    throw error;
  }
  try {
    const keys: unknown = JSON.parse(text).keys;
    if (
      keys !== null &&
      typeof keys === "object" &&
      !Array.isArray(keys) &&
      Object.values(keys).every((key) => typeof key === "string")
    ) {
      return keys as Record<string, string>;
    }
  } catch {
    // Not JSON: refused below, as a file of another shape is.
  }
  throw new DvmError(`${path} isn't what \`dvm login\` writes: delete it, and log in again`);
}

function addressOf(apiUrl: string): string {
  return apiUrl.replace(/\/+$/, "");
}
