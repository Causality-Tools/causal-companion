import { createHash } from "node:crypto";
import type { Plugin } from "vite";

/**
 * The 3D graph's libraries under the app's Trusted Types (S291, ADR 0115, ADR 0117).
 *
 * The app's policy (`apps/desktop/tauri.conf.json`) requires Trusted Types for script sinks, so a string
 * assigned as HTML is refused, an empty one included. The libraries under `react-force-graph-3d` clear their
 * containers that way as they mount, and d3-selection's `.html(null)` does the same. Trusted Types stay on and
 * no policy is named for them: each such line is replaced here instead, as the library's file is read, by
 * `replaceChildren()`, which takes no string. Nothing else in the libraries is changed: their own styles are
 * added at run time, which the app's `style-src` allows (ADR 0117).
 *
 * It applies where the window is made: when it is bundled (`transform`), and in development, where Vite bundles
 * dependencies ahead by itself and a plain `transform` never sees them, as a plugin of that step
 * (`optimizeDeps.rolldownOptions.plugins`). A library file that no longer holds its line exactly once stops the
 * build and says so, and a bundle that still assigns an empty string as HTML is refused.
 */
export type Edit = {
  /** The package the line is in. */
  lib: string;
  /** The file of it the window is built from. */
  file: RegExp;
  /** The line as the library has it, found exactly once. */
  from: string;
  /** What stands in its place. */
  to: string;
  /** Why the policy refuses the line. */
  why: string;
};

const CLEAR = "Trusted Types refuses a string assigned as HTML, an empty one included";

export const EDITS: readonly Edit[] = [
  { lib: "3d-force-graph", file: /\/3d-force-graph\/dist\/3d-force-graph\.mjs$/, from: "domNode.innerHTML = '';", to: "domNode.replaceChildren();", why: CLEAR },
  { lib: "three-render-objects", file: /\/three-render-objects\/dist\/three-render-objects\.mjs$/, from: "domNode.innerHTML = '';", to: "domNode.replaceChildren();", why: CLEAR },
  // Not one of the two clears a mount makes: d3-selection's `.html(null)`, which the tooltip never calls. It
  // is the same assignment, so it goes the same way and the bundle holds none at all.
  { lib: "d3-selection", file: /\/d3-selection\/dist\/d3-selection\.mjs$/, from: 'this.innerHTML = "";', to: "this.replaceChildren();", why: CLEAR },
];

/** The library files an edit is made in. */
export const FILES: readonly RegExp[] = [...new Map(EDITS.map((e) => [e.file.source, e.file])).values()];

const path = (id: string) => id.split("?")[0].replaceAll("\\", "/");

/**
 * A library file as the window is built from it: each of its lines Trusted Types would refuse replaced. `null` for
 * any other file. A file that does not hold a line exactly once has changed since this was written, and throws.
 */
export function underPolicy(code: string, id: string): string | null {
  const file = path(id);
  const edits = EDITS.filter((e) => e.file.test(file));
  if (edits.length === 0) return null;
  let out = code;
  for (const e of edits) {
    const found = out.split(e.from).length - 1;
    if (found !== 1) {
      throw new Error(
        `${e.lib}: expected \`${e.from}\` once in ${file}, found it ${found} times. The library has changed: read it again and mend apps/ui/graph3d-policy.ts (${e.why}).`,
      );
    }
    out = out.replace(e.from, () => e.to);
  }
  return out;
}

/** An empty string assigned as HTML, as written or as a bundler leaves it. */
const EMPTY_HTML = /\.innerHTML\s*=\s*(?:""|''|``)/;

/** What a script still holds that the policy would refuse, in words; empty when there is nothing. */
export function leftForThePolicy(code: string): string[] {
  const left: string[] = [];
  if (EMPTY_HTML.test(code)) left.push("an empty string assigned as HTML");
  return left;
}

// Vite keeps its bundle of dependencies until its configuration changes, and knows a plugin of that step only
// by name: the name carries the edits, so changing one bundles the dependencies again.
const stamp = createHash("sha256")
  .update(JSON.stringify(EDITS.map((e) => [e.file.source, e.from, e.to])))
  .digest("hex")
  .slice(0, 8);

export function graph3dPolicy(): Plugin {
  const transform = {
    filter: { id: [...FILES] },
    handler(code: string, id: string) {
      const out = underPolicy(code, id);
      return out === null ? null : { code: out, map: null };
    },
  };
  return {
    name: "causal-companion-graph3d-policy",
    config() {
      return { optimizeDeps: { rolldownOptions: { plugins: [{ name: `causal-companion-graph3d-policy-${stamp}`, transform }] } } };
    },
    transform,
    generateBundle(_options, bundle) {
      for (const [name, chunk] of Object.entries(bundle)) {
        if (chunk.type !== "chunk") continue;
        const left = leftForThePolicy(chunk.code);
        if (left.length > 0) {
          this.error(`${name} still holds ${left.join(" and ")}: the app's Trusted Types refuse it. See apps/ui/graph3d-policy.ts.`);
        }
      }
    },
  };
}
