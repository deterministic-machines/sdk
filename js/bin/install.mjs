import { chmodSync, copyFileSync, existsSync, renameSync } from "node:fs";
import { join } from "node:path";
import { executable } from "./executable.mjs";

// npm links bin/dvm on Unix. Keep the checked-in launcher intact in source trees.
const source = existsSync(join(import.meta.dirname, "..", "tsconfig.json"));
if (process.platform !== "win32" && !source && existsSync(executable)) {
  const command = join(import.meta.dirname, "dvm");
  copyFileSync(executable, command + ".new");
  chmodSync(command + ".new", 0o755);
  renameSync(command + ".new", command);
}
