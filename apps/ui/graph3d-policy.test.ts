// The 3D view draws under the app's content security policy (S291, ADR 0115, ADR 0117): the libraries' clears,
// which Trusted Types refuse, are replaced in the bundle and in what the dev server serves; their own styles are
// left to them; and the policy itself is the proportionate one ADR 0117 decided.
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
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
    expect(published("3d-force-graph")).toEqual(["an empty string assigned as HTML"]);
    expect(published("three-render-objects")).toEqual(["an empty string assigned as HTML"]);
    expect(published("d3-selection")).toEqual(["an empty string assigned as HTML"]);
  });

  it("finds each edit's line exactly once in the library as it is published", () => {
    expect(EDITS).toHaveLength(3);
    for (const e of EDITS) {
      const { code } = libraries.find((l) => l.lib === e.lib)!;
      expect(count(code, e.from), `${e.lib}: ${e.from}`).toBe(1);
      expect(e.to, e.lib).toMatch(/\.replaceChildren\(\);$/);
    }
  });

  it("replaces each clear with a call that takes no string, and leaves the libraries' own styles to them", () => {
    for (const { lib, file, code } of libraries) {
      const out = underPolicy(code, file);
      expect(out, lib).not.toBeNull();
      expect(out, lib).not.toMatch(/\.innerHTML\s*=\s*(""|''|``)/);
      expect(count(out!, "styleInject(css_248z);"), lib).toBe(count(code, "styleInject(css_248z);"));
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
    expect(() => underPolicy(`${code}\ndomNode.innerHTML = '';`, file)).toThrow(/found it 2 times/);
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
    expect(count(three[0].code, ".replaceChildren()")).toBe(EDITS.length);
  });

  it("keeps the libraries' own style rules, which they add at run time, and makes no Trusted Types policy", () => {
    const three = chunks.find((c) => c.code.includes("scene-container"))!;
    expect(three.code).not.toMatch(/createPolicy\s*\(/);
    for (const rule of ["scene-nav-info", "graph-info-msg", "float-tooltip-kap"]) expect(three.code).toMatch(new RegExp(`\\.${rule}\\s*\\{`));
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
    expect(code).toMatch(/^\s*styleInject\(/m);
    expect(count(code, "domNode.replaceChildren();")).toBe(2);
    // d3-color as published: only the clears are edited.
    expect(code).toContain("prototype.constructor = constructor;");
  }, 120_000);
});

describe("the content security policy", () => {
  it("runs no text as script, lets the libraries add their own styles, and names no Trusted Types policy (ADR 0117)", () => {
    const conf = JSON.parse(readFileSync(resolve(here, "../desktop/tauri.conf.json"), "utf8")) as {
      app: { security: { csp: Record<string, string>; freezePrototype?: boolean; dangerousDisableAssetCspModification?: unknown } };
    };
    const security = conf.app.security;
    const csp = security.csp;
    expect(csp).toEqual({
      "default-src": "'self'",
      "script-src": "'self'",
      "style-src": "'self' 'unsafe-inline'",
      "img-src": "'self' data:",
      "font-src": "'self'",
      "connect-src": "ipc: http://ipc.localhost",
      "object-src": "'none'",
      "base-uri": "'none'",
      "frame-ancestors": "'none'",
      "form-action": "'none'",
      "require-trusted-types-for": "'script'",
    });
    // An unsafe source in style-src alone: nothing loosens what runs as script.
    expect(Object.entries(csp).filter(([, v]) => v.includes("unsafe-")).map(([k]) => k)).toEqual(["style-src"]);
    // Tauri would add a nonce to style-src at build, and a browser ignores 'unsafe-inline' beside one; it still
    // hashes and nonces the scripts.
    expect(security.dangerousDisableAssetCspModification).toEqual(["style-src"]);
    expect(security.freezePrototype).not.toBe(true);
    expect(Object.keys(csp)).not.toContain("trusted-types");
  });
});
