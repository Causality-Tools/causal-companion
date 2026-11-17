// The window's tokens, for code that cannot name them in a stylesheet rule (S293, ADR 0115). tokens.css is the
// one place a value is written. WebGL and canvas text cannot take a CSS variable, so a view on the stage reads
// the values from the page, where the theme and reduced motion have already been applied, and reads them again
// when the theme changes. Nothing here carries a colour, a shadow or a duration of its own.

export type Theme = "light" | "dark";

// ---- The palette by kind ----

/** The base kinds of the graph's ontology (crates/graph/src/ontology.rs), each with a colour of its own. */
export const BASE_KINDS = ["DOCUMENT", "PERSON", "ORGANISATION", "EVENT", "AMOUNT", "DATE", "CLAIM", "ISSUE", "TASK", "PLACE"] as const;
/** How many spare colours a module's kinds share. */
export const SPARE_KINDS = 7;

const BASE = new Set<string>(BASE_KINDS);

/** FNV-1a over the kind's name: the same name always gives the same number, whatever else has been seen. */
function hash(text: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/**
 * The token that holds a kind's colour. A base kind has its own by name; any other kind, such as a module's
 * `module.TYPE`, takes one of the spare set by its name alone, so it never changes when another kind arrives.
 * Two module kinds can share a spare colour: the kind is always shown in words beside it.
 */
export function kindToken(kind: string): string {
  const name = kind.trim().toUpperCase();
  return BASE.has(name) ? `--ds-kind-${name.toLowerCase()}` : `--ds-kind-spare-${(hash(name) % SPARE_KINDS) + 1}`;
}

/** A kind's colour for an SVG attribute or a React style: the variable, which follows the theme by itself. */
export function kindColour(kind: string): string {
  return `var(${kindToken(kind)})`;
}

// ---- Reading the page, for WebGL and canvas ----

/** A token's value where an element sits, as the page has it now; empty where there is no stylesheet (a test). */
export function readToken(el: Element, name: string): string {
  return getComputedStyle(el).getPropertyValue(name).trim();
}

/** Several tokens at once, by name. */
export function readTokens<N extends string>(el: Element, names: readonly N[]): Record<N, string> {
  const css = getComputedStyle(el);
  return Object.fromEntries(names.map((n) => [n, css.getPropertyValue(n).trim()])) as Record<N, string>;
}

/** A token that is a plain number, such as an opacity or the bloom's strength; `or` where the page has none. */
export function readNumber(el: Element, name: string, or = 0): number {
  const value = parseFloat(readToken(el, name));
  return Number.isFinite(value) ? value : or;
}

/** A kind's colour as a value, where an element sits. */
export function readKind(el: Element, kind: string): string {
  return readToken(el, kindToken(kind));
}

// ---- Motion ----

export type Motion = "control" | "card" | "entrance";

/** True when the person asked for reduced motion, or where that cannot be asked (a test's page). */
export function prefersReducedMotion(): boolean {
  return typeof window.matchMedia !== "function" || window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/**
 * A duration in milliseconds, for an animation code drives itself. The stylesheet sets every duration to
 * nothing under reduced motion, so this is nothing then; it is also nothing where the page has no value.
 */
export function motionMs(el: Element, motion: Motion): number {
  const value = readToken(el, `--ds-motion-${motion}`);
  const ms = value.endsWith("ms") ? parseFloat(value) : parseFloat(value) * 1000;
  return Number.isFinite(ms) && !prefersReducedMotion() ? ms : 0;
}

// ---- The theme of the page ----

/** The theme the window is in, read from the `.window` an element sits in; light where there is none. */
export function themeOf(el: Element | null): Theme {
  return el?.closest(".window")?.getAttribute("data-theme") === "dark" ? "dark" : "light";
}

/** Calls back with the theme now, and again whenever the window's toggle changes it. Returns how to stop. */
export function watchTheme(el: Element | null, onTheme: (theme: Theme) => void): () => void {
  onTheme(themeOf(el));
  const host = el?.closest(".window");
  if (!host || typeof MutationObserver !== "function") return () => {};
  const watch = new MutationObserver(() => onTheme(themeOf(el)));
  watch.observe(host, { attributes: true, attributeFilter: ["data-theme"] });
  return () => watch.disconnect();
}
