import { createHash } from "node:crypto";
import type { Plugin } from "vite";

/**
 * The 3D graph's libraries under the app's content security policy and its frozen `Object.prototype` (S291,
 * ADR 0115).
 *
 * The policy (`apps/desktop/tauri.conf.json`) takes styles only from the window's own stylesheets and, with
 * Trusted Types on, refuses any string assigned as HTML, an empty one included; and the app freezes
 * `Object.prototype` (`freezePrototype`), so an assignment over a name it holds throws. The libraries under
 * `react-force-graph-3d` do all three as they load and mount: each clears its container by assigning an empty
 * string as HTML, each adds its style rules to the page in a `<style>` element, and two of d3's build their
 * prototypes by assigning `constructor` and `toString`. Nothing is loosened for them. Each line is replaced
 * here instead, as the library's file is read: a clear becomes `replaceChildren()`, which takes no string; an
 * injection is taken out, its rules being in `src/graph3d.css`, which the 3D view imports; an assignment over
 * such a name becomes, or follows, a definition of the same property.
 *
 * It applies where the window is made: when it is bundled (`transform`), and in development, where Vite bundles
 * dependencies ahead by itself and a plain `transform` never sees them, as a plugin of that step
 * (`optimizeDeps.rolldownOptions.plugins`). A library file that no longer holds its line exactly once stops the
 * build and says so, and a bundle that still assigns an empty string as HTML, or still carries a library's
 * rules in its script, is refused. `scripts/frozen-load.mjs` loads a package under a frozen `Object.prototype`
 * with these edits made, and says where one still throws.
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

const FROZEN = "the app freezes Object.prototype (freezePrototype), and an assignment over a name it holds, such as constructor or toString, then throws";
const CLEAR = "Trusted Types refuses a string assigned as HTML, an empty one included";
const INJECT = "style-src 'self' refuses a <style> element added at run time; the rules are in src/graph3d.css";

export const EDITS: readonly Edit[] = [
  { lib: "3d-force-graph", file: /\/3d-force-graph\/dist\/3d-force-graph\.mjs$/, from: "domNode.innerHTML = '';", to: "domNode.replaceChildren();", why: CLEAR },
  { lib: "three-render-objects", file: /\/three-render-objects\/dist\/three-render-objects\.mjs$/, from: "domNode.innerHTML = '';", to: "domNode.replaceChildren();", why: CLEAR },
  // Not one of the two clears a mount makes: d3-selection's `.html(null)`, which the tooltip never calls. It
  // is the same assignment, so it goes the same way and the bundle holds none at all.
  { lib: "d3-selection", file: /\/d3-selection\/dist\/d3-selection\.mjs$/, from: 'this.innerHTML = "";', to: "this.replaceChildren();", why: CLEAR },
  { lib: "3d-force-graph", file: /\/3d-force-graph\/dist\/3d-force-graph\.mjs$/, from: "styleInject(css_248z);", to: "", why: INJECT },
  { lib: "three-render-objects", file: /\/three-render-objects\/dist\/three-render-objects\.mjs$/, from: "styleInject(css_248z);", to: "", why: INJECT },
  { lib: "float-tooltip", file: /\/float-tooltip\/dist\/float-tooltip\.mjs$/, from: "styleInject(css_248z);", to: "", why: INJECT },
  // d3-color builds its colours' prototypes by assignment, `constructor` and `toString` among the names: each
  // becomes a definition of the same own, writable, listed property, which a frozen Object.prototype allows.
  {
    lib: "d3-color",
    file: /\/d3-color\/dist\/d3-color\.mjs$/,
    from: "prototype.constructor = constructor;",
    to: 'Object.defineProperty(prototype, "constructor", { value: constructor, writable: true, enumerable: true, configurable: true });',
    why: FROZEN,
  },
  {
    lib: "d3-color",
    file: /\/d3-color\/dist\/d3-color\.mjs$/,
    from: "for (var key in definition) prototype[key] = definition[key];",
    to: "for (var key in definition) Object.defineProperty(prototype, key, { value: definition[key], writable: true, enumerable: true, configurable: true });",
    why: FROZEN,
  },
  // d3-format gives its specifier a `toString` by assignment: the property is made first, and the assignment
  // that follows then lands on it.
  {
    lib: "d3-format",
    file: /\/d3-format\/dist\/d3-format\.mjs$/,
    from: "FormatSpecifier.prototype.toString = function() {",
    to: 'Object.defineProperty(FormatSpecifier.prototype, "toString", { value: undefined, writable: true, enumerable: true, configurable: true });\nFormatSpecifier.prototype.toString = function() {',
    why: FROZEN,
  },
];

/** The library files an edit is made in. */
export const FILES: readonly RegExp[] = [...new Map(EDITS.map((e) => [e.file.source, e.file])).values()];

const path = (id: string) => id.split("?")[0].replaceAll("\\", "/");

/**
 * A library file as the window is built from it: each of its lines the policy would refuse replaced. `null` for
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
/** A rule of one of the libraries' stylesheets, which only its injected text holds: the class with its brace. */
const INJECTED_RULE = /\.(?:scene-nav-info|graph-info-msg|float-tooltip-kap)\s*\{/;

/** What a script still holds that the policy would refuse, in words; empty when there is nothing. */
export function leftForThePolicy(code: string): string[] {
  const left: string[] = [];
  if (EMPTY_HTML.test(code)) left.push("an empty string assigned as HTML");
  if (INJECTED_RULE.test(code)) left.push("a 3D library's style rules, to be added to the page at run time");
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
          this.error(`${name} still holds ${left.join(" and ")}: the app's content security policy refuses it. See apps/ui/graph3d-policy.ts.`);
        }
      }
    },
  };
}
