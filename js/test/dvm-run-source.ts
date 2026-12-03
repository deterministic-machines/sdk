/** Loaded before an example (`node --import`): "dvm-run" is this
 * package's source, as tsconfig.json's `paths` makes it for the check. */

import { registerHooks } from "node:module";

const source = new URL("../src/index.ts", import.meta.url).href;

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (specifier === "dvm-run") return { url: source, shortCircuit: true };
    return nextResolve(specifier, context);
  },
});
