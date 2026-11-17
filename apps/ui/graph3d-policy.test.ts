// The 3D view draws under the app's content security policy (S291, ADR 0115): the libraries' clears and style
// injections are replaced in the bundle and in what the dev server serves, their rules are in the window's own
// stylesheet, they load with Object.prototype frozen as the app freezes it, and the policy itself is as it was.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { build, optimizeDeps, resolveConfig, type Rolldown } from "vite";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { EDITS, FILES, leftForThePolicy, underPolicy } from "./graph3d-policy";

const here = import.meta.dirname;
const config = join(here, "vite.config.ts");
const require = createRequire(join(here, "package.json"));

/** The library files the edits are made in, as the window resolves them: path and text. */
const libraries = [...new Set(EDITS.map((e) => e.lib))].map((lib) => {
  const file = require.resolve(lib);
  return { lib, file, code: readFileSync(file, "utf8") };
});

const made: string[] = [];
afterAll(() => {
  for (const dir of made) rmSync(dir, { recursive: true, force: true });
});

const count = (text: string, part: string) => text.split(part).length - 1;

describe("the libraries as the window is built from them", () => {
  it("finds every file an edit names, and the line the policy refuses in each as it is published", () => {
    for (const { file, code } of libraries) expect(FILES.some((f) => f.test(file)), file).toBe(true);
    const published = (lib: string) => leftForThePolicy(libraries.find((l) => l.lib === lib)!.code);
    expect(published("3d-force-graph")).toEqual(["an empty string assigned as HTML", "a 3D library's style rules, to be added to the page at run time"]);
    expect(published("three-render-objects")).toEqual(["an empty string assigned as HTML", "a 3D library's style rules, to be added to the page at run time"]);
    expect(published("d3-selection")).toEqual(["an empty string assigned as HTML"]);
    expect(published("float-tooltip")).toEqual(["a 3D library's style rules, to be added to the page at run time"]);
  });

  it("replaces each clear with a call that takes no string, and takes each injection out", () => {
    for (const { lib, file, code } of libraries) {
      const out = underPolicy(code, file);
      expect(out, lib).not.toBeNull();
      expect(out, lib).not.toMatch(/\.innerHTML\s*=\s*(""|''|``)/);
      expect(out, lib).not.toMatch(/^styleInject\(/m);
      const clears = EDITS.filter((e) => e.lib === lib && e.to.includes("replaceChildren")).length;
      expect(count(out!, ".replaceChildren();") - count(code, ".replaceChildren();"), lib).toBe(clears);
    }
    // With a query, as the dev server names a file it serves by itself.
    const one = libraries[0];
    expect(underPolicy(one.code, `${one.file}?v=1a2b3c`)).toBe(underPolicy(one.code, one.file));
  });

  it("leaves every other file alone", () => {
    expect(underPolicy("el.innerHTML = '';", "/somewhere/node_modules/three/build/three.module.js")).toBeNull();
    expect(underPolicy("el.innerHTML = '';", join(here, "src/views/Graph3D.tsx"))).toBeNull();
  });

  it("stops, naming the library, when a file no longer holds its line exactly once", () => {
    const { file, code } = libraries.find((l) => l.lib === "three-render-objects")!;
    expect(() => underPolicy(code.replace("domNode.innerHTML = '';", "domNode.textContent = '';"), file)).toThrow(
      /three-render-objects: expected `domNode\.innerHTML = '';` once in .*found it 0 times\. The library has changed/,
    );
    expect(() => underPolicy(`${code}\nstyleInject(css_248z);`, file)).toThrow(/found it 2 times/);
  });
});

describe("the window's bundle", () => {
  let chunks: Rolldown.OutputChunk[] = [];
  beforeAll(async () => {
    // The window itself, bundled by its own configuration, kept in memory.
    const out = await build({ root: here, configFile: config, logLevel: "silent", build: { write: false } });
    const outputs = (Array.isArray(out) ? out : [out]) as Rolldown.RolldownOutput[];
    chunks = outputs.flatMap((o) => o.output).filter((c): c is Rolldown.OutputChunk => c.type === "chunk");
  }, 120_000);

  it("assigns no empty string as HTML anywhere, and clears the 3D view's two containers without one", () => {
    expect(chunks.length).toBeGreaterThan(1);
    for (const c of chunks) expect(leftForThePolicy(c.code), c.fileName).toEqual([]);
    // The libraries' chunk is the one that makes the scene's container.
    const three = chunks.filter((c) => c.code.includes("scene-container"));
    expect(three.map((c) => c.fileName)).toHaveLength(1);
    expect(count(three[0].code, ".replaceChildren()")).toBe(EDITS.filter((e) => e.to.includes("replaceChildren")).length);
    // d3-color's prototypes are made by definition, which the app's frozen Object.prototype allows.
    expect(three[0].code).toMatch(/Object\.defineProperty\(\w+,[`"']constructor[`"'],\{value:/);
  });

  it("carries the libraries' rules as a stylesheet of its own, not in its script, and makes no Trusted Types policy for them", () => {
    const three = chunks.find((c) => c.code.includes("scene-container"))!;
    expect(three.code).not.toMatch(/createPolicy\s*\(/);
    expect(three.code).not.toMatch(/\.(scene-nav-info|graph-info-msg|float-tooltip-kap)\s*\{/);
    const sheets = [...(three.viteMetadata?.importedCss ?? [])];
    expect(sheets).toHaveLength(1);
  });
});

describe("the window as it is served in development", () => {
  it("bundles the 3D libraries ahead with the same replacements", async () => {
    const cacheDir = mkdtempSync(join(tmpdir(), "graph3d-deps-"));
    made.push(cacheDir);
    // Vite's own step, by the window's own configuration, for the one dependency, into a folder of its own.
    const resolved = await resolveConfig(
      { root: here, configFile: config, logLevel: "silent", cacheDir, optimizeDeps: { noDiscovery: true, include: ["react-force-graph-3d"] } },
      "serve",
    );
    await optimizeDeps(resolved, true);
    const deps = join(cacheDir, "deps");
    const scripts = readdirSync(deps).filter((f) => f.endsWith(".js"));
    expect(scripts).toContain("react-force-graph-3d.js");
    const code = scripts.map((f) => readFileSync(join(deps, f), "utf8")).join("\n");
    expect(code).toContain("scene-container");
    expect(leftForThePolicy(code)).toEqual([]);
    expect(code).not.toMatch(/^\s*styleInject\(/m);
    expect(count(code, "domNode.replaceChildren();")).toBe(2);
    expect(count(code, 'Object.defineProperty(prototype, "constructor", {')).toBe(1);
    expect(code).not.toContain("prototype.constructor = constructor;");
  }, 120_000);
});

describe("the libraries under the app's frozen Object.prototype", () => {
  // In a process of its own: freezing the prototype here would stop the tests themselves.
  const load = (...args: string[]) => spawnSync(process.execPath, [join(here, "scripts/frozen-load.mjs"), ...args], { encoding: "utf8" });

  it("load, with the edits made", () => {
    const done = load("react-force-graph-3d");
    expect(done.stderr).toBe("");
    expect(done.stdout.trim()).toBe("loaded");
    expect(done.status).toBe(0);
  });

  it("throw as published, which is what the edits are for", () => {
    const done = load("--unedited", "react-force-graph-3d");
    expect(done.status).toBe(1);
    expect(done.stderr).toMatch(/Cannot assign to read only property 'constructor'[\s\S]*d3-color/);
  });
});

/** A stylesheet as selector to the properties it sets; enough for flat rules, which is all these are. */
function rules(css: string): Map<string, Set<string>> {
  const out = new Map<string, Set<string>>();
  for (const m of css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const selector = m[1].trim().replace(/\s+/g, " ");
    const properties = m[2].split(";").map((d) => d.split(":")[0].trim()).filter(Boolean);
    out.set(selector, new Set([...(out.get(selector) ?? []), ...properties]));
  }
  return out;
}

describe("the libraries' style rules", () => {
  const ours = rules(readFileSync(join(here, "src/graph3d.css"), "utf8"));

  it("are in the window's own stylesheet: every selector and property a library would add at run time", () => {
    let seen = 0;
    for (const { lib, code } of libraries) {
      const text = code.match(/^var css_248z = (".*");$/m);
      if (!text) continue;
      for (const [selector, properties] of rules(JSON.parse(text[1]) as string)) {
        expect(ours.has(selector), `${lib}: ${selector}`).toBe(true);
        for (const p of properties) expect(ours.get(selector)!.has(p), `${lib}: ${selector} { ${p} }`).toBe(true);
        seen += 1;
      }
    }
    // Three libraries add rules: two, four and one.
    expect(seen).toBe(7);
  });

  it("are imported by whatever imports the 3D library", () => {
    const sources = (dir: string): string[] =>
      readdirSync(dir).flatMap((n) => {
        const p = join(dir, n);
        return statSync(p).isDirectory() ? sources(p) : /\.tsx?$/.test(n) && !/\.test\.tsx?$/.test(n) ? [p] : [];
      });
    const users = sources(join(here, "src")).filter((f) => /from\s+["']react-force-graph-3d["']/.test(readFileSync(f, "utf8")));
    expect(users.length).toBeGreaterThan(0);
    for (const f of users) expect(readFileSync(f, "utf8"), f).toMatch(/^import\s+["'](\.\.?\/)+graph3d\.css["'];$/m);
  });
});

describe("the content security policy", () => {
  it("is as it was: no unsafe source, and no Trusted Types policy named for the 3D view", () => {
    const conf = JSON.parse(readFileSync(resolve(here, "../desktop/tauri.conf.json"), "utf8")) as {
      app: { security: { csp: Record<string, string>; freezePrototype: boolean } };
    };
    const csp = conf.app.security.csp;
    expect(csp).toEqual({
      "default-src": "'self'",
      "script-src": "'self'",
      "style-src": "'self'",
      "img-src": "'self' data:",
      "font-src": "'self'",
      "connect-src": "ipc: http://ipc.localhost",
      "object-src": "'none'",
      "base-uri": "'none'",
      "frame-ancestors": "'none'",
      "form-action": "'none'",
      "require-trusted-types-for": "'script'",
    });
    expect(JSON.stringify(csp)).not.toContain("unsafe-");
    expect(Object.keys(csp)).not.toContain("trusted-types");
    expect(conf.app.security.freezePrototype).toBe(true);
  });
});
