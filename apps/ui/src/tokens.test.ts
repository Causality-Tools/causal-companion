// S293: the stage's tokens, a palette by kind and the three fonts, held to their acceptance criteria.
// The test runner hands a test no stylesheet, so the files are read from the disc and tokens.css is read here
// as the cascade would read it: dark laid over light, reduced motion over both.
import { readFileSync } from "node:fs";
import {
  BASE_KINDS,
  SPARE_KINDS,
  kindColour,
  kindToken,
  motionMs,
  prefersReducedMotion,
  readKind,
  readNumber,
  readToken,
  readTokens,
  themeOf,
  watchTheme,
  type Theme,
} from "./tokens";

const here = import.meta.url;
const file = (path: string) => readFileSync(new URL(path, here), "utf8");
const sheet = file("./tokens.css");
const FONT_FILES = Object.keys(import.meta.glob("./fonts/*"));
const SHEETS = Object.keys(import.meta.glob("./**/*.css"));
const SOURCES = Object.keys(import.meta.glob(["./**/*.ts", "./**/*.tsx"])).filter((p) => !/\.test\.tsx?$/.test(p));
const THEMES: Theme[] = ["light", "dark"];

// ---- Reading a stylesheet ----

type Rule = { selectors: string[]; media: string; body: string };
const uncommented = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");

/** A stylesheet's rules, flat: each with its selectors and the media query it sits under, if any. */
function rulesOf(css: string, media = ""): Rule[] {
  const text = uncommented(css);
  const rules: Rule[] = [];
  let at = 0;
  while (at < text.length) {
    const open = text.indexOf("{", at);
    if (open < 0) break;
    let depth = 1;
    let close = open + 1;
    for (; close < text.length && depth > 0; close++) {
      if (text[close] === "{") depth++;
      else if (text[close] === "}") depth--;
    }
    const head = text.slice(at, open).trim();
    const body = text.slice(open + 1, close - 1);
    if (head.startsWith("@media")) rules.push(...rulesOf(body, head.slice(6).trim()));
    else rules.push({ selectors: head.split(",").map((s) => s.trim()), media, body });
    at = close;
  }
  return rules;
}

/** Declarations in order, `[property, value]`. */
function declarationsOf(body: string): [string, string][] {
  return body
    .split(";")
    .map((d) => d.trim())
    .filter((d) => d.includes(":"))
    .map((d) => [d.slice(0, d.indexOf(":")).trim(), d.slice(d.indexOf(":") + 1).trim().replace(/\s+/g, " ")]);
}

const RULES = rulesOf(sheet);
const LIGHT = ".window";
const DARK = '.window[data-theme="dark"]';
const STILL = "prefers-reduced-motion: reduce";
const declared = (selector: string, media: (m: string) => boolean) =>
  Object.fromEntries(RULES.filter((r) => r.selectors.includes(selector) && media(r.media)).flatMap((r) => declarationsOf(r.body)));

/** Every token of a theme by name, each `var()` followed to its value. */
function tokens(theme: Theme, reduced = false): Record<string, string> {
  const set: Record<string, string> = {
    ...declared(LIGHT, (m) => m === ""),
    ...(theme === "dark" ? declared(DARK, (m) => m === "") : {}),
    ...(reduced ? declared(LIGHT, (m) => m.includes(STILL)) : {}),
    ...(reduced && theme === "dark" ? declared(DARK, (m) => m.includes(STILL)) : {}),
  };
  const follow = (value: string, depth = 0): string =>
    depth > 8 ? value : value.replace(/var\((--[a-z0-9-]+)\)/g, (_, name: string) => follow(set[name] ?? "", depth + 1));
  return Object.fromEntries(Object.entries(set).map(([name, value]) => [name, follow(value)]));
}
function token(theme: Theme, name: string, reduced = false): string {
  const value = tokens(theme, reduced)[name];
  if (value === undefined) throw new Error(`tokens.css holds no ${name}`);
  return value;
}

// ---- Colour arithmetic, for the contrast and the palette's spread ----

type Rgba = [number, number, number, number];

function colour(value: string): Rgba {
  const hex = value.match(/^#([0-9a-f]{6})$/i);
  if (hex) return [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16)).concat(1) as Rgba;
  const fn = value.match(/^rgba?\(\s*([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?\s*\)$/);
  if (fn) return [Number(fn[1]), Number(fn[2]), Number(fn[3]), fn[4] === undefined ? 1 : Number(fn[4])];
  throw new Error(`not a colour this test reads: ${value}`);
}
/** A colour that may be see-through, laid over an opaque one. */
function over(top: Rgba, under: Rgba): Rgba {
  return [0, 1, 2].map((i) => top[i] * top[3] + under[i] * (1 - top[3])).concat(1) as Rgba;
}
const linear = (c: number) => (c / 255 <= 0.04045 ? c / 255 / 12.92 : ((c / 255 + 0.055) / 1.055) ** 2.4);
const luminance = ([r, g, b]: Rgba) => 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
/** The WCAG contrast ratio of two opaque colours. */
function contrast(a: Rgba, b: Rgba): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}
/** How far apart two colours look: their distance in OKLab. */
function apart(a: Rgba, b: Rgba): number {
  const lab = ([r, g, bl]: Rgba) => {
    const [R, G, B] = [linear(r), linear(g), linear(bl)];
    const l = Math.cbrt(0.4122214708 * R + 0.5363325363 * G + 0.0514459929 * B);
    const m = Math.cbrt(0.2119034982 * R + 0.6806995451 * G + 0.1073969566 * B);
    const s = Math.cbrt(0.0883024619 * R + 0.2817188376 * G + 0.6299787005 * B);
    return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
  };
  const [x, y] = [lab(a), lab(b)];
  return Math.hypot(x[0] - y[0], x[1] - y[1], x[2] - y[2]);
}

const GROUNDS = ["--ds-stage-ground", "--ds-stage-ground-centre", "--ds-stage-ground-edge"];
const KIND_TOKENS = [...BASE_KINDS.map((k) => kindToken(k)), ...Array.from({ length: SPARE_KINDS }, (_, i) => `--ds-kind-spare-${i + 1}`)];

describe("the tokens (criterion 1)", () => {
  it("holds the design system's values, light and dark, as variables", () => {
    expect(token("light", "--ds-accent")).toBe("#16d0be");
    expect(token("light", "--ds-accent-strong")).toBe("#0b7a6f");
    expect(token("dark", "--ds-accent-strong")).toBe("#4fdccd");
    expect(token("light", "--ds-text-primary")).toBe("#15181d");
    expect(token("dark", "--ds-text-primary")).toBe("#e9edf1");
    expect(token("light", "--ds-surface-base")).toBe("#eef0f4");
    expect(token("dark", "--ds-surface-base")).toBe("#11161c");
    expect(token("dark", "--ds-glass-bg")).toBe("rgba(27, 34, 42, 0.82)");
    expect(token("dark", "--ds-radius-lg")).toBe("12px");
    expect(token("light", "--ds-glow-ring")).toBe("0 0 0 1px #bfe6e0, 0 0 12px rgba(22, 208, 190, 0.25), 0 0 28px rgba(22, 208, 190, 0.1)");
    expect(token("dark", "--ds-focus-ring")).toBe("0 0 0 2px #1b222a, 0 0 0 4px #4fdccd");
    expect(token("light", "--ds-font-body")).toBe('"Inter", "Georgia", sans-serif');
  });

  it("adds what the stage needs: its ground, glass with its border, glow, link and label colours, and motion", () => {
    const needed = [
      ...GROUNDS, "--ds-stage-field", "--ds-stage-glass", "--ds-stage-glass-border", "--ds-stage-glass-blur", "--ds-stage-glass-shadow",
      "--ds-stage-glow", "--ds-stage-halo", "--ds-stage-link", "--ds-stage-link-lit", "--ds-stage-link-opacity", "--ds-stage-label",
      "--ds-stage-label-dim", "--ds-stage-label-on-link", "--ds-stage-label-ground", "--ds-stage-dim",
      "--ds-stage-bloom-strength", "--ds-stage-bloom-radius", "--ds-stage-bloom-threshold",
    ];
    for (const theme of THEMES) for (const name of needed) expect(token(theme, name), `${name} in ${theme}`).not.toBe("");
    expect(token("light", "--ds-motion-control")).toBe("160ms");
    expect(token("light", "--ds-motion-card")).toBe("320ms");
    expect(token("light", "--ds-motion-entrance")).toBe("620ms");
    expect(token("dark", "--ds-ease-out")).toBe("cubic-bezier(0.16, 1, 0.3, 1)");
    expect(token("dark", "--ds-ease-in-out")).toBe("cubic-bezier(0.65, 0, 0.35, 1)");
  });

  it("gives every colour of the stage and the palette a value in each theme, and follows a variable to its value", () => {
    const light = declared(LIGHT, (m) => m === "");
    const dark = declared(DARK, (m) => m === "");
    const shared = ["--ds-stage-field", "--ds-stage-glass-blur", "--ds-stage-glass-saturate"];
    const themed = Object.keys(light).filter((n) => (n.startsWith("--ds-stage-") || n.startsWith("--ds-kind-")) && !shared.includes(n));
    expect(themed.length).toBeGreaterThan(30);
    expect(themed.filter((n) => !(n in dark)), "stage and palette tokens with no dark value").toEqual([]);
    expect(Object.keys(dark).filter((n) => !(n in light)), "tokens the base theme does not hold").toEqual([]);
    for (const theme of THEMES) {
      expect(Object.values(tokens(theme)).filter((v) => v.includes("var(")), `unresolved in ${theme}`).toEqual([]);
      expect(token(theme, "--ds-stage-field")).toContain(token(theme, "--ds-stage-ground-edge"));
    }
  });

  it("the stage is dark with a soft bloom in the dark theme, and light with none in the light theme", () => {
    expect(luminance(colour(token("dark", "--ds-stage-ground")))).toBeLessThan(0.01);
    expect(luminance(colour(token("light", "--ds-stage-ground")))).toBeGreaterThan(0.8);
    expect(Number(token("light", "--ds-stage-bloom-strength"))).toBe(0);
    expect(Number(token("dark", "--ds-stage-bloom-strength"))).toBeGreaterThan(0);
    expect(Number(token("dark", "--ds-stage-bloom-strength"))).toBeLessThanOrEqual(0.6);
  });

  it("leaves the window's older variables alone: every name here starts --ds-", () => {
    const names = RULES.flatMap((r) => declarationsOf(r.body)).map(([n]) => n).filter((n) => n.startsWith("--"));
    expect(names.length).toBeGreaterThan(200);
    expect(names.filter((n) => !n.startsWith("--ds-"))).toEqual([]);
    expect(RULES.flatMap((r) => r.selectors).filter((s) => ![LIGHT, DARK, "@font-face"].includes(s)), "tokens.css styles nothing").toEqual([]);
  });

  it("is imported once, by the window's entry", () => {
    const importers = SOURCES.filter((p) => /import\s+["']\.{1,2}\/(.*\/)?tokens\.css["']/.test(file(p)));
    expect(importers).toEqual(["./main.tsx"]);
  });
});

// A stylesheet with "stage" in its name or its folder belongs to a view drawn on the stage: the graph views and
// the build view keep their rules in one. Code is held the same way when its file's name says "stage"; a file
// with another name is added to ALSO by the story that builds it.
const ALSO: string[] = ["./views/Graph3D.tsx"];
const onStage = (path: string) => /stage/i.test(path) || ALSO.includes(path);

/** What a stylesheet carries that is not a token, each as `property: value (what it is)`. */
function valuesOfTheirOwn(css: string): string[] {
  const found: string[] = [];
  // Every declaration, however deep it is nested: a block's braces end a declaration as a semicolon does.
  const flat = uncommented(css).replace(/[{}]/g, ";");
  for (const [property, value] of declarationsOf(flat).filter(([p]) => /^-{0,2}[a-z][a-z0-9-]*$/i.test(p))) {
    const bare = value.replace(/var\(--[a-z0-9-]+\)/g, "");
    const refuse = (what: string) => found.push(`${property}: ${value} (${what})`);
    if (/#[0-9a-f]{3,8}\b/i.test(bare) || /\b(rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(/i.test(bare)) refuse("a colour");
    else if (/(^|[\s,(])(white|black|gr[ae]y|silver|red|green|blue|yellow|orange|purple|pink|teal)(?=$|[\s,)])/i.test(bare)) refuse("a named colour");
    if (/(?<![\w.-])(?!0m?s\b)\d*\.?\d+m?s\b/.test(bare)) refuse("a duration");
    if (/\b(cubic-bezier|steps)\(|\bease(-in|-out|-in-out)?\b/.test(bare)) refuse("an easing");
    if (/radius/.test(property) && /\d/.test(bare.replace(/(^|\s)(0|50%|100%)(?=$|\s|\/)/g, ""))) refuse("a radius");
    if (/shadow/.test(property) && bare.replace(/\b(none|inset)\b|[\s,]/g, "") !== "") refuse("a shadow");
  }
  return found;
}

describe("a view on the stage takes every colour, shadow, radius and duration from a token (criterion 1)", () => {
  it("finds a value of its own, of each sort, however deep", () => {
    const bad = `.x { color: #fff; background: rgba(0, 0, 0, 0.5); border-color: white; transition: opacity 200ms ease-out;
      border-radius: 4px; box-shadow: 0 1px 2px var(--ds-accent); animation-timing-function: cubic-bezier(0, 0, 1, 1); }
      @media (min-width: 900px) { .y { @starting-style { outline-color: hsl(10 20% 30%); } } }`;
    const whats = valuesOfTheirOwn(bad).map((f) => f.slice(f.lastIndexOf("(") + 1, -1));
    expect(whats).toEqual(["a colour", "a colour", "a named colour", "a duration", "an easing", "a radius", "a shadow", "an easing", "a colour"]);
    const good = `.x { color: var(--ds-text-primary); border: 1px solid var(--ds-stage-glass-border); border-radius: var(--ds-radius-lg) 0 0 50%;
      box-shadow: inset var(--ds-stage-glow), var(--ds-glow-ring); transition: opacity var(--ds-motion-card) var(--ds-ease-out), color 0s;
      opacity: 0.5; padding: 2px var(--ds-space-2); white-space: nowrap; background: transparent; fill: currentColor; }
      .x:hover { transform: translateY(-2px); } @keyframes k { from { opacity: 0; } to { opacity: 1; } }`;
    expect(valuesOfTheirOwn(good)).toEqual([]);
  });

  it("holds every stage stylesheet to it, naming the file", () => {
    const held = SHEETS.filter(onStage);
    expect(held).toContain("./stage.css");
    for (const path of held) expect(valuesOfTheirOwn(file(path)), `${path} carries values of its own`).toEqual([]);
  });

  it("holds the stage's code to it: a colour is read from a token, never written in the view", () => {
    for (const path of SOURCES.filter(onStage)) {
      const lines = file(path).split("\n").filter((l) => /["'`]#[0-9a-f]{3,8}["'`]|\b(rgba?|hsla?)\(|\b0x[0-9a-f]{6}\b/i.test(l));
      expect(lines, `${path} writes a colour of its own`).toEqual([]);
    }
  });

  it("every token a stage stylesheet uses is one tokens.css holds", () => {
    const held = tokens("light");
    for (const path of SHEETS.filter(onStage)) {
      const used = [...new Set([...file(path).matchAll(/var\((--[a-z0-9-]+)/g)].map((m) => m[1]))];
      expect(used.filter((name) => !(name in held)), `${path} uses tokens that do not exist`).toEqual([]);
    }
  });
});

describe("the palette by kind (criterion 2)", () => {
  const value = (theme: Theme, kind: string) => token(theme, kindToken(kind));

  it("has a colour of its own for each base kind of the ontology, by name", () => {
    const ontology = file("../../../crates/graph/src/ontology.rs");
    const inCore = [...ontology.slice(ontology.indexOf("BASE_TYPES"), ontology.indexOf("];")).matchAll(/\("([A-Z_]+)",/g)].map((m) => m[1]);
    expect(inCore.length).toBeGreaterThan(0);
    expect([...BASE_KINDS].sort()).toEqual([...inCore].sort());
    for (const kind of BASE_KINDS) expect(kindToken(kind)).toBe(`--ds-kind-${kind.toLowerCase()}`);
    expect(new Set(BASE_KINDS.map((k) => kindToken(k))).size).toBe(BASE_KINDS.length);
  });

  it("keeps the base kinds apart in each theme, an organisation and an event among them", () => {
    for (const theme of THEMES) {
      expect(value(theme, "ORGANISATION")).not.toBe(value(theme, "EVENT"));
      for (const a of BASE_KINDS)
        for (const b of BASE_KINDS)
          if (a < b) expect(apart(colour(value(theme, a)), colour(value(theme, b))), `${a} and ${b} in ${theme}`).toBeGreaterThan(0.09);
      expect(new Set(KIND_TOKENS.map((t) => token(theme, t))).size, `every colour of the palette differs in ${theme}`).toBe(KIND_TOKENS.length);
    }
  });

  it("gives a module's kind one of the spare set, by its name alone", () => {
    for (const kind of ["contracts.CLAUSE", "contracts.PARTY", "bids.REQUIREMENT", "SOMETHING_NEW"]) {
      expect(kindToken(kind)).toMatch(/^--ds-kind-spare-[1-7]$/);
      for (const theme of THEMES) expect(colour(value(theme, kind))).toHaveLength(4);
    }
    const reached = new Set(Array.from({ length: 200 }, (_, i) => kindToken(`module.KIND_${i}`)));
    expect(reached.size, "every spare colour is reached").toBe(SPARE_KINDS);
    expect(kindToken(" person ")).toBe("--ds-kind-person");
    expect(kindColour("PLACE")).toBe("var(--ds-kind-place)");
    expect(kindColour("contracts.CLAUSE")).toBe(`var(${kindToken("contracts.CLAUSE")})`);
  });

  it("a kind keeps its colour when another kind arrives", () => {
    const palette = (kinds: string[]) => Object.fromEntries(kinds.map((k) => [k, [kindToken(k), value("light", k), value("dark", k)]]));
    const first = ["PERSON", "contracts.CLAUSE", "DOCUMENT", "legal.MATTER"];
    const before = palette(first);
    const later = palette(["AARDVARK", "EVENT", ...first, "bids.REQUIREMENT", "contracts.PARTY", "ORGANISATION", "aaa.FIRST", "zzz.LAST"].sort());
    for (const kind of first) expect(later[kind], kind).toEqual(before[kind]);
    expect(palette([...first].reverse())).toEqual(before);
  });

  it("each kind's colour stands out from the stage and from glass, 3:1 or better, in light and dark", () => {
    const short: string[] = [];
    for (const theme of THEMES)
      for (const ground of GROUNDS) {
        const stage = colour(token(theme, ground));
        const glass = over(colour(token(theme, "--ds-stage-glass")), stage);
        for (const name of KIND_TOKENS) {
          if (contrast(colour(token(theme, name)), stage) < 3) short.push(`${name} on ${ground} in ${theme}`);
          if (contrast(colour(token(theme, name)), glass) < 3) short.push(`${name} on glass over ${ground} in ${theme}`);
        }
      }
    expect(short, "kinds below 3:1").toEqual([]);
  });
});

describe("the three fonts (criteria 3 and 5)", () => {
  const faces = RULES.filter((r) => r.selectors.includes("@font-face")).map((r) => Object.fromEntries(declarationsOf(r.body)));
  const urls = [...uncommented(sheet).matchAll(/url\(\s*["']?([^"')]+)["']?\s*\)/g)].map((m) => m[1]);

  it("declares Space Grotesk, Inter and IBM Plex Mono, each from a file of the window's own", () => {
    expect([...new Set(faces.map((f) => f["font-family"]))].sort()).toEqual(['"IBM Plex Mono"', '"Inter"', '"Space Grotesk"']);
    expect(urls).toHaveLength(4);
    for (const url of urls) expect(url, "a font is never fetched").toMatch(/^\.\/fonts\/[a-z0-9-]+\.woff2$/);
    expect(uncommented(sheet)).not.toMatch(/https?:|\/\/|@import/);
    expect(token("light", "--ds-font-display")).toMatch(/^"Space Grotesk"/);
    expect(token("light", "--ds-font-body")).toMatch(/^"Inter"/);
    expect(token("light", "--ds-font-mono")).toMatch(/^"IBM Plex Mono"/);
  });

  it("stops the window's check when a bundled font is missing, naming it", () => {
    for (const url of urls) expect(FONT_FILES, `the bundled font ${url} is missing from apps/ui/src/fonts`).toContain(url);
    const unused = FONT_FILES.filter((f) => f.endsWith(".woff2") && !urls.includes(f));
    expect(unused, "a font file no @font-face uses").toEqual([]);
  });

  it("carries the fonts' licence beside them and credits them in NOTICE", () => {
    expect(FONT_FILES, "apps/ui/src/fonts/OFL.txt is missing").toContain("./fonts/OFL.txt");
    const licence = file("./fonts/OFL.txt");
    const notice = file("../../../NOTICE");
    expect(licence).toContain("SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007");
    expect(licence).toContain("PERMISSION & CONDITIONS");
    expect(licence).toContain("TERMINATION");
    for (const name of ["Inter", "Space Grotesk", "IBM Plex Mono"]) {
      expect(licence, `OFL.txt names ${name}`).toContain(name);
      expect(notice, `NOTICE credits ${name}`).toContain(name);
    }
    for (const holder of ["The Inter Project Authors", "The Space Grotesk Project Authors", "IBM Corp."]) {
      expect(licence).toContain(holder);
      expect(notice).toContain(holder);
    }
    expect(notice).toContain("apps/ui/src/fonts/OFL.txt");
    // The licence goes into the bundle beside the fonts: the entry names it, and a file under 4 KB would be
    // folded into the script instead of shipped.
    expect(file("./main.tsx")).toContain('import "./fonts/OFL.txt?url";');
    expect(licence.length).toBeGreaterThan(4096);
  });
});

describe("text on the stage and its panels meets 4.5:1, light and dark (criterion 4)", () => {
  const pairs: [string, Rgba, Rgba][] = [];
  for (const theme of THEMES) {
    const t = (name: string) => colour(token(theme, name));
    const words = ["--ds-color-ink", "--ds-text-primary", "--ds-text-secondary", "--ds-text-tertiary", "--ds-text-faint", "--ds-accent-strong"];
    for (const ground of GROUNDS) {
      const stage = t(ground);
      const where = `${ground} in ${theme}`;
      // A node's name, lit or not, straight on the stage.
      for (const name of ["--ds-stage-label", "--ds-stage-label-dim"]) pairs.push([`${name} on ${where}`, t(name), stage]);
      // A panel's words on glass over the stage.
      for (const name of words) pairs.push([`${name} on glass over ${where}`, t(name), over(t("--ds-stage-glass"), stage)]);
      // A link's relationship in words, on its own ground over the stage.
      pairs.push([`the words on a link over ${where}`, t("--ds-stage-label-on-link"), over(t("--ds-stage-label-ground"), stage)]);
    }
    // The worst that can lie behind: a node of any kind, or a link, right under the words.
    for (const behind of [...KIND_TOKENS, "--ds-stage-link", "--ds-stage-link-lit"]) {
      pairs.push([`the words on a link over ${behind} in ${theme}`, t("--ds-stage-label-on-link"), over(t("--ds-stage-label-ground"), t(behind))]);
      for (const name of ["--ds-color-ink", "--ds-text-primary", "--ds-text-secondary"])
        pairs.push([`${name} on glass over ${behind} in ${theme}`, t(name), over(t("--ds-stage-glass"), t(behind))]);
    }
    // The stage's controls: the filled button, and the choice made.
    pairs.push([`the filled button in ${theme}`, t("--ds-text-on-accent"), t("--ds-accent")]);
    pairs.push([`the pressed button in ${theme}`, t("--ds-accent-strong"), t("--ds-accent-tint")]);
  }

  it("over every pair of words and ground the stage has", () => {
    expect(pairs.length).toBeGreaterThan(150);
    const short = pairs.filter(([, text, ground]) => contrast(text, ground) < 4.5).map(([what, text, ground]) => `${what}: ${contrast(text, ground).toFixed(2)}`);
    expect(short, "pairs below 4.5:1").toEqual([]);
  });

  it("a name that is not lit is still quieter than one that is", () => {
    for (const theme of THEMES) {
      const ground = colour(token(theme, "--ds-stage-ground"));
      const lit = contrast(colour(token(theme, "--ds-stage-label")), ground);
      const dim = contrast(colour(token(theme, "--ds-stage-label-dim")), ground);
      expect(lit / dim, theme).toBeGreaterThan(2);
    }
  });
});

describe("under reduced motion every duration is nothing (criterion 4)", () => {
  it("in the stylesheet, for every motion token, in light and dark", () => {
    const motion = Object.keys(tokens("light")).filter((n) => n.startsWith("--ds-motion-"));
    expect(motion).toHaveLength(3);
    for (const theme of THEMES)
      for (const name of motion) {
        expect(parseFloat(token(theme, name)), `${name} in ${theme}`).toBeGreaterThan(0);
        expect(token(theme, name, true), `${name} in ${theme} under reduced motion`).toBe("0ms");
      }
    expect(RULES.filter((r) => r.media.includes(STILL)).flatMap((r) => r.selectors)).toEqual([LIGHT, DARK]);
  });

  it("in code that drives an animation itself", () => {
    const el = document.body.appendChild(document.createElement("div"));
    el.style.setProperty("--ds-motion-card", "320ms");
    el.style.setProperty("--ds-motion-entrance", "0.62s");
    // A page that cannot be asked, such as a test's, counts as reduced.
    expect(prefersReducedMotion()).toBe(true);
    expect(motionMs(el, "card")).toBe(0);
    const asked = (reduce: boolean) => ((q: string) => ({ matches: reduce && q.includes("reduce") })) as unknown as typeof window.matchMedia;
    window.matchMedia = asked(false);
    try {
      expect(prefersReducedMotion()).toBe(false);
      expect(motionMs(el, "card")).toBe(320);
      expect(motionMs(el, "entrance")).toBe(620);
      expect(motionMs(el, "control"), "a duration the page does not hold is nothing").toBe(0);
      window.matchMedia = asked(true);
      expect(motionMs(el, "card")).toBe(0);
    } finally {
      Reflect.deleteProperty(window, "matchMedia");
      el.remove();
    }
  });
});

describe("reading the page, for WebGL and canvas", () => {
  it("reads a token's value where an element sits, and a kind's colour through its token", () => {
    const host = document.body.appendChild(document.createElement("div"));
    host.style.setProperty("--ds-stage-ground", " #0a0d12 ");
    host.style.setProperty("--ds-stage-dim", "0.16");
    host.style.setProperty(kindToken("PERSON"), "#bb8cff");
    expect(readToken(host, "--ds-stage-ground")).toBe("#0a0d12");
    expect(readTokens(host, ["--ds-stage-ground", "--ds-stage-dim"] as const)).toEqual({ "--ds-stage-ground": "#0a0d12", "--ds-stage-dim": "0.16" });
    expect(readNumber(host, "--ds-stage-dim")).toBe(0.16);
    expect(readNumber(host, "--ds-stage-bloom-strength", 0)).toBe(0);
    expect(readKind(host, "person")).toBe("#bb8cff");
    expect(readToken(host, "--ds-not-there")).toBe("");
    host.remove();
  });

  it("knows the theme of the window an element sits in, and hears the toggle change it", async () => {
    const host = document.createElement("div");
    host.className = "window";
    host.setAttribute("data-theme", "light");
    const inner = host.appendChild(document.createElement("div"));
    document.body.appendChild(host);
    expect(themeOf(inner)).toBe("light");
    expect(themeOf(null)).toBe("light");
    const seen: Theme[] = [];
    const stop = watchTheme(inner, (theme) => seen.push(theme));
    host.setAttribute("data-theme", "dark");
    await new Promise((done) => setTimeout(done, 0));
    expect(seen).toEqual(["light", "dark"]);
    stop();
    host.setAttribute("data-theme", "light");
    await new Promise((done) => setTimeout(done, 0));
    expect(seen).toEqual(["light", "dark"]);
    host.remove();
  });
});
