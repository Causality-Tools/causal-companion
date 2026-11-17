// Loads packages the way the app's window meets them: with `Object.prototype` frozen (the app's
// `freezePrototype`), and with the edits of ../graph3d-policy.ts made as each file is read (S291). A library
// that assigns over a name `Object.prototype` holds, such as `constructor` or `toString`, throws as it loads;
// this says which file and line, with no window to start.
//
//   node scripts/frozen-load.mjs [--unedited] <package> [<package> ...]
//
// Prints "loaded" and exits 0, or the error with its place and exits 1. `--unedited` leaves the edits out,
// which shows what a library does by itself. It proves loading only: what a library assigns later, as it
// draws, shows in the built look (`npm run dev:scratch -- --built`).
import { createRequire, registerHooks } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import { underPolicy } from "../graph3d-policy.ts";

const args = process.argv.slice(2);
const unedited = args.includes("--unedited");
const packages = args.filter((a) => !a.startsWith("--"));
if (packages.length === 0) {
  console.error("Name at least one package to load.");
  process.exit(2);
}
if (!unedited) {
  registerHooks({
    load(url, context, nextLoad) {
      const loaded = nextLoad(url, context);
      if (!url.startsWith("file:") || loaded.source == null) return loaded;
      const out = underPolicy(String(loaded.source), fileURLToPath(url));
      return out === null ? loaded : { ...loaded, source: out };
    },
  });
}
// The libraries read `window` as they load; nothing here draws.
globalThis.window = globalThis;
const require = createRequire(new URL("../package.json", import.meta.url));
const files = packages.map((p) => pathToFileURL(require.resolve(p)).href);
Object.freeze(Object.prototype);
try {
  for (const f of files) await import(f);
  console.log("loaded");
} catch (e) {
  console.error(String(e instanceof Error ? e.stack : e).split("\n").slice(0, 3).join("\n"));
  process.exit(1);
}
