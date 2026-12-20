import { join } from "node:path";

export const executable = join(
  import.meta.dirname,
  "..",
  "native",
  `${process.platform}-${process.arch}`,
  process.platform === "win32" ? "dvm.exe" : "dvm",
);
