// The built look (S290): the window's bundle under the app's content security policy, and the look line in it.
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { createServer, request, type IncomingMessage, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { builtLook, builtPolicy, directives, inlineScriptHashes, inlineStyleHashes, lookSource, tauriModifies, withListener, type TauriConf } from "./look-built";
import { look } from "./look-plugin";
// @ts-expect-error a plain script of the repo, with no types of its own
import { bundleState, holderInWords, portHolder } from "../../scripts/look-bundle.mjs";

const here = import.meta.dirname;
const conf = JSON.parse(readFileSync(resolve(here, "../desktop/tauri.conf.json"), "utf8")) as TauriConf;
const PAGE = `<!doctype html><html><head><meta charset="UTF-8" /><script type="module" crossorigin src="/assets/index.js"></script></head><body><div id="root"></div></body></html>`;

const made: string[] = [];
const servers: Server[] = [];
function folder(): string {
  const dir = mkdtempSync(join(tmpdir(), "built-look-"));
  made.push(dir);
  return dir;
}
afterEach(() => {
  for (const s of servers.splice(0)) {
    s.closeAllConnections();
    s.close();
  }
  for (const dir of made.splice(0)) rmSync(dir, { recursive: true, force: true });
});

/** A bundle in a folder of its own, and the built look serving it on a free port. */
async function serving(token?: string, page: string | null = PAGE) {
  const dist = join(folder(), "dist");
  if (page !== null) {
    mkdirSync(join(dist, "assets"), { recursive: true });
    writeFileSync(join(dist, "index.html"), page);
    writeFileSync(join(dist, "assets", "index.js"), "export {};");
    writeFileSync(join(dist, "assets", "app.css"), "body{}");
  }
  const server = createServer(builtLook({ dist, conf, token }));
  servers.push(server);
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  return { dist, port: (server.address() as AddressInfo).port };
}

type Answer = { status: number; headers: IncomingMessage["headers"]; text: string };
function ask(port: number, path: string, opts: { method?: string; headers?: Record<string, string>; body?: string } = {}): Promise<Answer> {
  return new Promise((done, failed) => {
    const req = request({ host: "127.0.0.1", port, path, method: opts.method ?? "GET", headers: opts.headers }, (res) => {
      let text = "";
      res.on("data", (chunk) => (text += chunk));
      res.on("end", () => done({ status: res.statusCode ?? 0, headers: res.headers, text }));
    });
    req.on("error", failed);
    req.end(opts.body);
  });
}

/** The window's end, stood in for: listens for steps as the listener does, and hands each id on. */
function listening(port: number, key: string): Promise<{ next: () => Promise<number> }> {
  return new Promise((done) => {
    const ids: number[] = [];
    const wanted: ((id: number) => void)[] = [];
    request({ host: "127.0.0.1", port, path: `/__look/steps?k=${key}` }, (res) => {
      res.on("data", (chunk) => {
        for (const m of String(chunk).matchAll(/^data: (.*)$/gm)) {
          const id = (JSON.parse(m[1]) as { id: number }).id;
          const want = wanted.shift();
          if (want) want(id);
          else ids.push(id);
        }
      });
      done({ next: () => new Promise((got) => (ids.length ? got(ids.shift()!) : wanted.push(got))) });
    }).end();
  });
}

const sources = (header: string) => new Map(header.split("; ").map((d) => [d.split(" ")[0], d.split(" ").slice(1)]));

describe("the policy the built look serves", () => {
  it("is the app's own, read from its configuration, with the look line's connection the one difference", () => {
    const { header, added } = builtPolicy(conf, PAGE, true);
    const served = sources(header);
    const own = directives(conf);
    expect(own.length).toBeGreaterThan(5);
    expect([...served.keys()]).toEqual(own.map(([name]) => name));
    // Directive by directive: what the configuration says, then only what is named as added.
    const more = own.flatMap(([name, said]) => {
      const now = served.get(name)!;
      expect(now.slice(0, said.length)).toEqual(said);
      return now.slice(said.length).map((source) => `${name} ${source}`);
    });
    expect(more).toEqual(["img-src blob:", "connect-src http://localhost:5173/__look/"]);
    expect(added.map((a) => `${a.directive} ${a.source}`)).toEqual(more);
    expect(added.every((a) => a.why.length > 0)).toBe(true);
    expect(lookSource(conf)).toBe("http://localhost:5173/__look/");
    // The look line's is the only one a person's window does not run under: the other is the app's own.
    expect(added.find((a) => a.directive === "connect-src")!.why).toMatch(/look line/);
    expect(header).not.toMatch(/report-sample|'self' 'self'/);
    expect(served.get("script-src")!.join(" ")).not.toMatch(/unsafe-/);
  });

  it("with the look line off is the policy a person's window runs under", () => {
    const { header, added } = builtPolicy(conf, PAGE, false);
    expect(added.map((a) => `${a.directive} ${a.source}`)).toEqual(["img-src blob:"]);
    expect(sources(header).get("connect-src")).toEqual(directives(conf).find(([n]) => n === "connect-src")![1]);
  });

  it("adds what the app adds at run time by default, and no more", () => {
    // `editor_csp` is the app's: this pins that its default still adds `blob:` to `img-src` alone.
    const rust = readFileSync(resolve(here, "../desktop/src/lib.rs"), "utf8");
    const fn = rust.slice(rust.indexOf("pub fn editor_csp("), rust.indexOf("pub fn is_own_origin("));
    expect(fn).toMatch(/if settings\.pictures \{\s*add\("img-src", "blob:"\);\s*\}/);
    expect(fn.match(/\badd\("/g)).toHaveLength(3);
    expect(rust).toMatch(/pictures: true,\s*harfbuzz: false,/);
  });

  it("hashes an inline script of the bundle's page, as a build of the app does, and never one with a source", () => {
    const inline = `console.log("hello");`;
    const page = PAGE.replace("</body>", `<script>${inline}</script><script type="module"></script></body>`);
    const hash = `'sha256-${createHash("sha256").update(inline).digest("base64")}'`;
    expect(inlineScriptHashes(page)).toEqual([hash]);
    expect(sources(builtPolicy(conf, page, false).header).get("script-src")).toEqual(["'self'", hash]);
    expect(inlineScriptHashes(PAGE)).toEqual([]);
    expect(sources(builtPolicy(conf, PAGE, false).header).get("script-src")).toEqual(["'self'"]);
  });

  it("leaves style-src as the configuration says, as a build of the app does with its modification turned off there (ADR 0117)", () => {
    const css = `.x{color:red}`;
    const page = PAGE.replace("</head>", `<style>${css}</style></head>`);
    const hash = `'sha256-${createHash("sha256").update(css).digest("base64")}'`;
    expect(inlineStyleHashes(page)).toEqual([hash]);
    expect(tauriModifies(conf, "style-src")).toBe(false);
    expect(tauriModifies(conf, "script-src")).toBe(true);
    // No hash or nonce beside 'unsafe-inline', which a browser would then ignore.
    expect(sources(builtPolicy(conf, page, false).header).get("style-src")).toEqual(["'self'", "'unsafe-inline'"]);
    // Where Tauri would add one, the built look adds it too.
    const modified = { ...conf, app: { security: { ...conf.app!.security, dangerousDisableAssetCspModification: false } } };
    expect(sources(builtPolicy(modified, page, false).header).get("style-src")).toEqual(["'self'", "'unsafe-inline'", hash]);
    const none = { ...conf, app: { security: { ...conf.app!.security, dangerousDisableAssetCspModification: true } } };
    const inline = PAGE.replace("</body>", `<script>console.log(1)</script></body>`);
    expect(sources(builtPolicy(none, inline, false).header).get("script-src")).toEqual(["'self'"]);
  });

  it("says when the configuration holds no policy", () => {
    expect(() => builtPolicy({ build: conf.build, app: { security: {} } }, PAGE, false)).toThrow(/no content security policy/);
  });

  it("reads a policy written as one line or as lists", () => {
    const line: TauriConf = { app: { security: { csp: "default-src 'self'; img-src 'self' data:" } } };
    expect(directives(line)).toEqual([["default-src", ["'self'"]], ["img-src", ["'self'", "data:"]]]);
    expect(directives({ app: { security: { csp: { "img-src": ["'self'", "data:"] } } } })).toEqual([["img-src", ["'self'", "data:"]]]);
  });
});

describe("the built look's server", () => {
  it("serves the bundle under the policy, the listener first in the page, the bundle itself unchanged", async () => {
    const { dist, port } = await serving("secret");
    const { header } = builtPolicy(conf, PAGE, true);
    const page = await ask(port, "/");
    expect(page.status).toBe(200);
    expect(page.headers["content-security-policy"]).toBe(header);
    expect(page.headers["content-type"]).toMatch(/^text\/html/);
    expect(page.text).toBe(withListener(PAGE));
    expect(page.text.indexOf("/__look/client.js")).toBeLessThan(page.text.indexOf("/assets/index.js"));
    expect(readFileSync(join(dist, "index.html"), "utf8")).toBe(PAGE);

    const script = await ask(port, "/assets/index.js");
    expect(script.status).toBe(200);
    expect(script.headers["content-type"]).toMatch(/^text\/javascript/);
    expect(script.headers["content-security-policy"]).toBe(header);
    expect((await ask(port, "/assets/app.css")).headers["content-type"]).toMatch(/^text\/css/);
  });

  it("serves nothing but the bundle: not the window's source, not a file outside it", async () => {
    const { dist, port } = await serving("secret");
    writeFileSync(join(dist, "..", "outside.js"), "export {};");
    for (const path of ["/src/main.tsx", "/@vite/client", "/assets/none.js", "/%2e%2e/outside.js", "/assets/%2e%2e/%2e%2e/outside.js"]) {
      expect((await ask(port, path)).status, path).toBe(404);
    }
  });

  it("with the look line off serves the page as it is bundled, and no look line", async () => {
    const { port } = await serving(undefined);
    const page = await ask(port, "/");
    expect(page.text).toBe(PAGE);
    expect(page.headers["content-security-policy"]).toBe(builtPolicy(conf, PAGE, false).header);
    expect((await ask(port, "/__look/client.js")).status).toBe(404);
    expect((await ask(port, "/__look", { method: "POST", body: "{}" })).status).toBe(404);
  });

  it("says there is no bundle rather than serving anything", async () => {
    const { port } = await serving("secret", null);
    const page = await ask(port, "/");
    expect(page.status).toBe(503);
    expect(page.text).toMatch(/No bundle of the window/);
  });
});

describe("the look line in the built look", () => {
  const step = (port: number, body: unknown, token = "secret") =>
    ask(port, "/__look", { method: "POST", headers: { "content-type": "application/json", "x-look-token": token }, body: JSON.stringify(body) });

  async function windowOf(port: number) {
    const client = await ask(port, "/__look/client.js");
    expect(client.status).toBe(200);
    const key = client.text.match(/const key = "([0-9a-f]+)"/)![1];
    return { key, client: client.text, steps: await listening(port, key) };
  }

  it("hands a step to the window as a module and returns its value with each refusal by the policy", async () => {
    const { port } = await serving("secret");
    const { key, client, steps } = await windowOf(port);
    // The listener evaluates nothing from a string and hears the policy's refusals.
    expect(client).not.toMatch(/new Function|eval\(/);
    expect(client).toMatch(/securitypolicyviolation/);

    const asked = step(port, { js: "return document.title;" });
    const id = await steps.next();
    const module = await ask(port, `/__look/step/${id}.js?k=${key}`);
    expect(module.headers["content-type"]).toMatch(/^text\/javascript/);
    expect(module.text).toBe("export default async () => {\nreturn document.title;\n};\n");

    const refused = [
      { directive: "require-trusted-types-for", refused: "trusted-types-sink", sample: "Element innerHTML|<b>x</b>" },
      { directive: "style-src-elem", refused: "inline", at: "http://localhost:5173/assets/index.js:1:20" },
    ];
    const told = await ask(port, `/__look/result?k=${key}`, { method: "POST", body: JSON.stringify({ id, ok: true, value: "Causal Companion", refused }) });
    expect(told.status).toBe(200);
    const answer = await asked;
    expect(answer.status).toBe(200);
    expect(JSON.parse(answer.text)).toEqual({ ok: true, value: "Causal Companion", refused, built: true });
    // The step is over: its module is gone.
    expect((await ask(port, `/__look/step/${id}.js?k=${key}`)).status).toBe(404);
  });

  it("returns a step's failure with its refusals too, and an empty list when the policy refused nothing", async () => {
    const { port } = await serving("secret");
    const { key, steps } = await windowOf(port);
    const failed = step(port, { js: "document.body.innerHTML = '<b>x</b>';" });
    let id = await steps.next();
    const refused = [{ directive: "require-trusted-types-for", refused: "trusted-types-sink" }];
    await ask(port, `/__look/result?k=${key}`, { method: "POST", body: JSON.stringify({ id, ok: false, error: "TypeError: refused", refused }) });
    expect(JSON.parse((await failed).text)).toEqual({ ok: false, error: "TypeError: refused", refused, built: true });

    const quiet = step(port, { js: "return 1;" });
    id = await steps.next();
    await ask(port, `/__look/result?k=${key}`, { method: "POST", body: JSON.stringify({ id, ok: true, value: 1 }) });
    expect(JSON.parse((await quiet).text)).toEqual({ ok: true, value: 1, refused: [], built: true });
  });

  it("keeps a step sent while no window listens, as during a reload, for the window that comes", async () => {
    const { port } = await serving("secret");
    const asked = step(port, { js: "return 2;" });
    await new Promise((later) => setTimeout(later, 30));
    const { key, steps } = await windowOf(port);
    const id = await steps.next();
    await ask(port, `/__look/result?k=${key}`, { method: "POST", body: JSON.stringify({ id, ok: true, value: 2 }) });
    expect(JSON.parse((await asked).text).value).toBe(2);
  });

  it("refuses a step without the token, a window's end without its key, and says when no window answers", async () => {
    const { port } = await serving("secret");
    expect((await step(port, { js: "return 1;" }, "wrong")).status).toBe(403);
    expect((await ask(port, "/__look", { headers: { "x-look-token": "secret" } })).status).toBe(405);
    expect((await step(port, { nothing: true })).status).toBe(400);
    for (const path of ["/__look/steps", "/__look/steps?k=wrong", "/__look/step/1.js", "/__look/result?k=wrong"]) {
      expect((await ask(port, path, { method: path.includes("result") ? "POST" : "GET", body: "{}" })).status, path).toBe(403);
    }
    const nobody = await step(port, { js: "return 1;", timeout: 40 });
    expect(nobody.status).toBe(504);
    expect(JSON.parse(nobody.text).error).toMatch(/No window answered in time/);
  });
});

describe("a release build", () => {
  it("has none of it: the plugin is the dev server's alone, and the window's source names no look line", () => {
    expect(look().apply).toBe("serve");
    const page = readFileSync(resolve(here, "index.html"), "utf8");
    const main = readFileSync(resolve(here, "src/main.tsx"), "utf8");
    for (const text of [page, main]) expect(text).not.toMatch(/__look|look-built|look-plugin|securitypolicyviolation/);
  });
});

describe("before a built window starts", () => {
  const at = (path: string, seconds: number) => utimesSync(path, seconds, seconds);

  it("knows a missing bundle, a current one, and one older than the window's source, naming the newer file", () => {
    const ui = folder();
    mkdirSync(join(ui, "src", "views"), { recursive: true });
    writeFileSync(join(ui, "src", "views", "Graph.tsx"), "");
    writeFileSync(join(ui, "index.html"), "");
    at(join(ui, "src", "views", "Graph.tsx"), 1_000);
    at(join(ui, "index.html"), 1_000);
    expect(bundleState(ui)).toEqual({ state: "none" });

    mkdirSync(join(ui, "dist"));
    writeFileSync(join(ui, "dist", "index.html"), "");
    at(join(ui, "dist", "index.html"), 2_000);
    expect(bundleState(ui)).toEqual({ state: "current" });

    at(join(ui, "src", "views", "Graph.tsx"), 3_000);
    expect(bundleState(ui)).toEqual({ state: "older", newer: join("src", "views", "Graph.tsx") });

    at(join(ui, "src", "views", "Graph.tsx"), 1_000);
    writeFileSync(join(ui, "package-lock.json"), "");
    at(join(ui, "package-lock.json"), 4_000);
    expect(bundleState(ui)).toEqual({ state: "older", newer: "package-lock.json" });
  });

  it("names who holds a port, and says nothing of a free one", async () => {
    const server = createServer(() => {});
    servers.push(server);
    await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
    const port = (server.address() as AddressInfo).port;
    const holder = await portHolder(port);
    expect(holder).not.toBeNull();
    // Where the system names the listener, it is this process.
    if (holder.pid !== null) expect(holder.pid).toBe(process.pid);
    expect(holderInWords(port, holder)).toMatch(new RegExp(`^Port ${port} is held by .*Nothing was started`));

    await new Promise((done) => server.close(done));
    expect(await portHolder(port)).toBeNull();
  });
});
