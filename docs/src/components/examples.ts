import { readFileSync } from "node:fs";
import { resolve } from "node:path";

/** The repository's root: the site is built from docs/. */
const root = resolve(process.cwd(), "..");

const languages: Record<string, string> = { py: "python", ts: "ts", rs: "rust" };

/** The code a page shows from `file` (a path from the repository's root):
 * the lines between `docs:start <region>` and `docs:end <region>`, or the
 * whole file, without any such marker lines, dedented. A missing file or
 * region fails the build. */
export function example(file: string, region?: string): { code: string; lang: string } {
  const lines = readFileSync(resolve(root, file), "utf8").split("\n");
  const marker = /docs:(start|end) [\w-]+/;
  let chosen = lines;
  if (region !== undefined) {
    const start = lines.findIndex((line) => line.includes(`docs:start ${region}`));
    const end = lines.findIndex((line) => line.includes(`docs:end ${region}`));
    if (start < 0 || end < start) throw new Error(`${file} has no region ${region}`);
    chosen = lines.slice(start + 1, end);
  }
  chosen = chosen.filter((line) => !marker.test(line));
  while (chosen.length > 0 && chosen[chosen.length - 1]!.trim() === "") chosen.pop();
  const indent = Math.min(
    ...chosen.filter((line) => line.trim() !== "").map((line) => line.match(/^ */)![0].length),
  );
  const code = chosen.map((line) => line.slice(indent)).join("\n");
  const extension = file.split(".").pop()!;
  return { code, lang: languages[extension] ?? extension };
}
