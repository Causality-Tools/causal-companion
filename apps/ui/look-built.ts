import { createHash, randomBytes } from "node:crypto";
import { readFileSync, statSync } from "node:fs";
import type { IncomingMessage, ServerResponse } from "node:http";
import { extname, resolve, sep } from "node:path";

/**
 * The built look (S290): the window as it is bundled for a person, served under the app's content security
 * policy, so that a look never passes what the built app refuses. The dev server's own pages run under no
 * policy at all; this serves `dist/` in their place and sends the policy as a header on every answer.
 *
 * The policy is read from `apps/desktop/tauri.conf.json` and written nowhere else. Three things are added to
 * it, each named in `added`:
 *  - `blob:` on `img-src`, which the app adds at run time while pictures in documents are on, the default
 *    (`editor_csp` in `apps/desktop/src/lib.rs`);
 *  - a hash for each inline script, and each inline style, of the bundle's page, as a build of the app hashes
 *    them, except in a directive the configuration's `dangerousDisableAssetCspModification` keeps from Tauri
 *    (`style-src`, so that its `'unsafe-inline'` holds: ADR 0117);
 *  - the look line's own path on `connect-src`: the one difference from the policy a person's window runs under.
 *
 * Under the policy a step cannot be evaluated from a string, so the look line hands each step to the window as
 * a module of this origin, which `script-src 'self'` allows, and the window answers with what it gave and with
 * every refusal by the policy since the step before.
 */

/** The path the look line lives under; the window's source and the bundle hold none of it. */
export const LOOK_PATH = "/__look";

export type TauriConf = {
  build?: { devUrl?: string };
  app?: {
    security?: { csp?: string | Record<string, string | string[]> | null; dangerousDisableAssetCspModification?: boolean | string[] };
  };
};

/** One thing the built look adds to the app's policy, and why. */
export type Added = { directive: string; source: string; why: string };

/** A refusal by the policy, as the window reports it with a step. */
export type Refusal = { directive: string; refused: string; sample?: string; at?: string };

/** The policy of the app's configuration, directive by directive, in its own order. */
export function directives(conf: TauriConf): [string, string[]][] {
  const csp = conf.app?.security?.csp;
  if (!csp) throw new Error("apps/desktop/tauri.conf.json holds no content security policy: the built look has nothing to serve under.");
  const words = (s: string) => s.split(/\s+/).filter(Boolean);
  if (typeof csp === "string") {
    return csp
      .split(";")
      .map(words)
      .filter((d) => d.length > 0)
      .map((d) => [d[0], d.slice(1)]);
  }
  return Object.entries(csp).map(([name, sources]) => [name, Array.isArray(sources) ? sources.flatMap(words) : words(sources)]);
}

/** The source the look line's own connection needs: its path on the dev server's origin, and nothing else there. */
export function lookSource(conf: TauriConf): string {
  const dev = conf.build?.devUrl;
  if (!dev) throw new Error("apps/desktop/tauri.conf.json names no devUrl: the built look does not know its own origin.");
  return `${new URL(dev).origin}${LOOK_PATH}/`;
}

/** A hash source for each inline script of a page, as Tauri adds them to `script-src` when it builds the app. */
export function inlineScriptHashes(html: string): string[] {
  const hashes: string[] = [];
  for (const m of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script\s*>/gi)) {
    if (/\bsrc\s*=/.test(m[1]) || m[2].trim() === "") continue;
    hashes.push(`'sha256-${createHash("sha256").update(m[2]).digest("base64")}'`);
  }
  return hashes;
}

/** A hash source for each inline `<style>` of a page, as Tauri adds them to `style-src` when it builds the app. */
export function inlineStyleHashes(html: string): string[] {
  const hashes: string[] = [];
  for (const m of html.matchAll(/<style\b[^>]*>([\s\S]*?)<\/style\s*>/gi)) {
    if (m[1].trim() === "") continue;
    hashes.push(`'sha256-${createHash("sha256").update(m[1]).digest("base64")}'`);
  }
  return hashes;
}

/** Whether a build of the app adds hashes and nonces to `directive`, as Tauri's `can_modify` decides. */
export function tauriModifies(conf: TauriConf, directive: string): boolean {
  const off = conf.app?.security?.dangerousDisableAssetCspModification ?? false;
  return Array.isArray(off) ? !off.includes(directive) : !off;
}

/** The header the built look serves: the app's policy, and each thing added to it with its reason. */
export function builtPolicy(conf: TauriConf, page: string, line: boolean): { header: string; added: Added[] } {
  const policy = directives(conf);
  const added: Added[] = [];
  const add = (directive: string, source: string, why: string) => {
    let sources = policy.find(([name]) => name === directive)?.[1];
    if (!sources) policy.push([directive, (sources = [])]);
    if (sources.includes(source)) return;
    sources.push(source);
    added.push({ directive, source, why });
  };
  add("img-src", "blob:", "the app adds it at run time while pictures in documents are on, the default");
  if (tauriModifies(conf, "script-src")) {
    for (const hash of inlineScriptHashes(page)) add("script-src", hash, "an inline script of the bundle's page, hashed as a build of the app hashes it");
  }
  if (tauriModifies(conf, "style-src")) {
    for (const hash of inlineStyleHashes(page)) add("style-src", hash, "an inline style of the bundle's page, hashed as a build of the app hashes it");
  }
  if (line) add("connect-src", lookSource(conf), "the look line's own connection: the one difference from a person's window");
  return { header: policy.map(([name, sources]) => [name, ...sources].join(" ")).join("; "), added };
}

/** The bundle's page with the look line's listener first in its head, so that it hears a refusal made as the bundle loads. */
export function withListener(page: string): string {
  const tag = `<script type="module" src="${LOOK_PATH}/client.js"></script>`;
  return /<head[^>]*>/i.test(page) ? page.replace(/<head[^>]*>/i, (head) => `${head}\n    ${tag}`) : tag + page;
}

/**
 * The window's end of the look line in the built look, a module only this server holds. It evaluates nothing:
 * a step arrives as a module of this origin. `KEY` is made at each start and lets only this page answer.
 */
const CLIENT = `
// The window's end of the look line under the app's content security policy (S290).
const key = "KEY";
const refused = [];
document.addEventListener("securitypolicyviolation", (e) => {
  if (refused.length >= 200) return;
  const r = { directive: e.effectiveDirective || e.violatedDirective, refused: e.blockedURI || "inline" };
  if (e.sample) r.sample = e.sample;
  if (e.sourceFile) r.at = e.sourceFile.split("?")[0] + ":" + e.lineNumber + ":" + e.columnNumber;
  refused.push(r);
});
const plain = (value) => {
  if (value === undefined) return null;
  if (value instanceof Element) return { element: value.tagName.toLowerCase(), text: (value.textContent || "").slice(0, 200) };
  try { return JSON.parse(JSON.stringify(value)); } catch { return String(value); }
};
// A refusal is reported a moment after the act it refuses: wait for it before answering.
const settled = () => new Promise((done) => setTimeout(done, 80));
const steps = new EventSource("LOOK/steps?k=" + key);
// The server started again and made a new key: load the page it serves now, as a dev server's page does.
steps.onerror = () => {
  if (steps.readyState === EventSource.CLOSED) setTimeout(() => location.reload(), 1000);
};
steps.onmessage = async (message) => {
  const { id } = JSON.parse(message.data);
  let answer;
  try {
    const step = await import("LOOK/step/" + id + ".js?k=" + key);
    answer = { id, ok: true, value: plain(await step.default()) };
  } catch (e) {
    answer = { id, ok: false, error: e instanceof Error ? e.name + ": " + e.message : String(e) };
  }
  await settled();
  answer.refused = refused.splice(0);
  await fetch("LOOK/result?k=" + key, { method: "POST", body: JSON.stringify(answer) });
};
`;

const TYPES: Record<string, string> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json",
  ".map": "application/json",
  ".txt": "text/plain; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".gif": "image/gif",
  ".webp": "image/webp",
  ".ico": "image/x-icon",
  ".woff2": "font/woff2",
  ".woff": "font/woff",
  ".ttf": "font/ttf",
  ".otf": "font/otf",
  ".wasm": "application/wasm",
};

const LOCAL = ["127.0.0.1", "::1", "::ffff:127.0.0.1"];

/**
 * Serves the bundle in `dist` under the app's policy, and the look line with it when `token` is given. It
 * answers every request itself: the dev server behind it, and the window's source, are never reached.
 */
export function builtLook(opts: { dist: string; conf: TauriConf; token?: string }) {
  const dist = resolve(opts.dist);
  const line = Boolean(opts.token);
  const key = randomBytes(18).toString("hex");
  const client = CLIENT.replaceAll("LOOK", LOOK_PATH).replace("KEY", key);

  let next = 0;
  const steps = new Map<number, { js: string; sent: boolean; done: (answer: Record<string, unknown>) => void }>();
  const windows = new Set<ServerResponse>();
  const hand = (id: number) => {
    const step = steps.get(id);
    if (!step || step.sent || windows.size === 0) return;
    step.sent = true;
    for (const w of windows) w.write(`data: ${JSON.stringify({ id })}\n\n`);
  };

  const page = () => {
    try {
      return readFileSync(resolve(dist, "index.html"), "utf8");
    } catch {
      return null;
    }
  };

  return (req: IncomingMessage, res: ServerResponse) => {
    const url = new URL(req.url ?? "/", "http://localhost");
    const html = page();
    const send = (status: number, type: string, body: string | Buffer) => {
      res.statusCode = status;
      res.setHeader("content-type", type);
      res.setHeader("cache-control", "no-store");
      if (html !== null) res.setHeader("content-security-policy", builtPolicy(opts.conf, html, line).header);
      res.end(body);
    };
    const json = (status: number, body: unknown) => send(status, "application/json", JSON.stringify(body));

    if (url.pathname === LOOK_PATH || url.pathname.startsWith(`${LOOK_PATH}/`)) {
      if (!line) return json(404, { ok: false, error: "The look line is off: start the window with npm run dev:scratch -- --built." });
      if (!LOCAL.includes(req.socket.remoteAddress ?? "")) return json(403, { ok: false, error: "Only this machine may use the look line." });
      const part = url.pathname.slice(LOOK_PATH.length);

      // The script's end: a step, with the token.
      if (part === "") {
        if (req.method !== "POST") return json(405, { ok: false, error: "POST a step." });
        if (req.headers["x-look-token"] !== opts.token) return json(403, { ok: false, error: "Wrong or missing token." });
        void body(req).then((text) => {
          let step: { js?: string; timeout?: number };
          try {
            step = JSON.parse(text);
          } catch {
            return json(400, { ok: false, error: "The step is not JSON." });
          }
          if (typeof step.js !== "string") return json(400, { ok: false, error: "The step has no js." });
          const id = ++next;
          const timer = setTimeout(() => {
            steps.delete(id);
            json(504, { ok: false, built: true, error: "No window answered in time: is it open on the built bundle?" });
          }, step.timeout ?? 10_000);
          steps.set(id, {
            js: step.js,
            sent: false,
            done: (answer) => {
              clearTimeout(timer);
              steps.delete(id);
              const said = { ...answer, refused: Array.isArray(answer.refused) ? answer.refused : [], built: true };
              delete said.id;
              json(200, said);
            },
          });
          hand(id);
        });
        return;
      }

      // The window's end: the listener, then what only a page holding its key may ask.
      if (part === "/client.js") return send(200, TYPES[".js"], client);
      if (url.searchParams.get("k") !== key) return json(403, { ok: false, error: "Only the window this server made may answer." });
      if (part === "/steps") {
        res.statusCode = 200;
        res.setHeader("content-type", "text/event-stream");
        res.setHeader("cache-control", "no-store");
        res.write(": the look line\n\n");
        windows.add(res);
        const alive = setInterval(() => res.write(": still here\n\n"), 15_000);
        req.on("close", () => {
          clearInterval(alive);
          windows.delete(res);
        });
        // A step sent while no window was listening, as during a reload, is handed over now.
        for (const id of steps.keys()) hand(id);
        return;
      }
      const stepFile = part.match(/^\/step\/(\d+)\.js$/);
      if (stepFile) {
        const step = steps.get(Number(stepFile[1]));
        if (!step) return send(404, TYPES[".js"], "throw new Error('This step is over.');");
        return send(200, TYPES[".js"], `export default async () => {\n${step.js}\n};\n`);
      }
      if (part === "/result" && req.method === "POST") {
        void body(req).then((text) => {
          try {
            const answer = JSON.parse(text) as Record<string, unknown>;
            steps.get(Number(answer.id))?.done(answer);
          } catch {
            return json(400, { ok: false, error: "The answer is not JSON." });
          }
          json(200, { ok: true });
        });
        return;
      }
      return json(404, { ok: false, error: "The look line has no such path." });
    }

    if (html === null) {
      return send(503, TYPES[".txt"], `No bundle of the window at ${dist}: build it first (npm run dev:scratch -- --built does).`);
    }
    if (url.pathname === "/" || url.pathname === "/index.html") return send(200, TYPES[".html"], line ? withListener(html) : html);
    let path: string;
    try {
      path = resolve(dist, `.${decodeURIComponent(url.pathname)}`);
    } catch {
      return send(404, TYPES[".txt"], "Not in the bundle.");
    }
    const type = TYPES[extname(path).toLowerCase()];
    if (!path.startsWith(dist + sep) || !type || !statSync(path, { throwIfNoEntry: false })?.isFile()) {
      return send(404, TYPES[".txt"], "Not in the bundle.");
    }
    send(200, type, readFileSync(path));
  };
}

/** A request's body, whole. */
export function body(req: IncomingMessage): Promise<string> {
  return new Promise((done) => {
    let text = "";
    req.on("data", (chunk) => (text += chunk));
    req.on("end", () => done(text));
  });
}
