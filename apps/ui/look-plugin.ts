import { randomBytes } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import type { Plugin } from "vite";
import { body, builtLook, builtPolicy, type TauriConf } from "./look-built";

/**
 * The look line (S236): while the dev server runs, a script on this machine can run a step in the window,
 * the real one in Tauri, and read back what it gave. Dev server only, `127.0.0.1` only, and only with the
 * token written to `LOOK_TOKEN_FILE` at start; with that variable unset the line does not exist.
 *
 * The window's listener is a module this plugin serves and adds to the page; the window's source has none.
 *
 * POST /__look  {"js": "...", "timeout": 10000}  with header `x-look-token`. The step is the body of an
 * async function in the window; its value comes back as JSON: {"ok": true, "value": ...} or
 * {"ok": false, "error": "..."}. No window connected, or none answering in time, says so.
 *
 * With `LOOK_BUILT` set (S290, `npm run dev:scratch -- --built`) the server serves the bundle in `dist/` under
 * the app's content security policy in place of the source, and the look line works under that policy: see
 * `look-built.ts`.
 */
/** The window's end of the look line, as a module only the dev server holds: never part of the window's source. */
const CLIENT_ID = "virtual:look-client";
const CLIENT = `
// The window's end of the look line (S236): a step sent through the dev server runs here as the body of an
// async function, and what it gives goes back as JSON.
const hot = import.meta.hot;
const plain = (value) => {
  if (value === undefined) return null;
  if (value instanceof Element) return { element: value.tagName.toLowerCase(), text: (value.textContent || "").slice(0, 200) };
  try { return JSON.parse(JSON.stringify(value)); } catch { return String(value); }
};
if (hot) {
  hot.on("look:step", async ({ id, js }) => {
    try {
      const run = new Function("return (async () => {\\n" + js + "\\n})();");
      hot.send("look:result", { id, ok: true, value: plain(await run()) });
    } catch (e) {
      hot.send("look:result", { id, ok: false, error: e instanceof Error ? e.name + ": " + e.message : String(e) });
    }
  });
}
`;

export function look(): Plugin {
  const on = () => Boolean(process.env.LOOK_TOKEN_FILE);
  return {
    name: "causal-companion-look",
    apply: "serve",
    // The listener reaches the window only from the dev server, and only with the look line on: the window's
    // own source holds none of it, so a release build cannot.
    resolveId(id) {
      return id === CLIENT_ID ? `\0${CLIENT_ID}` : null;
    },
    load(id) {
      return id === `\0${CLIENT_ID}` ? CLIENT : null;
    },
    transformIndexHtml() {
      if (!on()) return [];
      return [{ tag: "script", attrs: { type: "module", src: `/@id/__x00__${CLIENT_ID}` }, injectTo: "body" }];
    },
    configureServer(server) {
      const file = process.env.LOOK_TOKEN_FILE;
      const token = file ? randomBytes(24).toString("hex") : undefined;
      if (file && token) {
        mkdirSync(dirname(file), { recursive: true });
        writeFileSync(file, token, { mode: 0o600 });
      }
      // The built look (S290): the bundle under the app's policy, in front of everything the dev server serves.
      if (process.env.LOOK_BUILT) {
        const root = server.config.root;
        const conf = JSON.parse(readFileSync(resolve(root, "../desktop/tauri.conf.json"), "utf8")) as TauriConf;
        const dist = resolve(root, "dist");
        server.middlewares.use(builtLook({ dist, conf, token }));
        let page = "";
        try {
          page = readFileSync(resolve(dist, "index.html"), "utf8");
        } catch {
          // No bundle yet: each request says so.
        }
        const { header, added } = builtPolicy(conf, page, Boolean(token));
        server.config.logger.info(`\n  The built look: the bundle in ${dist}, under the app's content security policy:\n  ${header}`);
        for (const a of added) server.config.logger.info(`  added: ${a.directive} ${a.source} (${a.why})`);
        return;
      }
      if (!token) return;

      let next = 0;
      const waiting = new Map<number, (answer: unknown) => void>();
      server.ws.on("look:result", (data: { id: number }) => {
        waiting.get(data.id)?.(data);
        waiting.delete(data.id);
      });

      server.middlewares.use("/__look", (req, res) => {
        const reply = (status: number, body: unknown) => {
          res.statusCode = status;
          res.setHeader("content-type", "application/json");
          res.end(JSON.stringify(body));
        };
        const from = req.socket.remoteAddress ?? "";
        if (!["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(from)) return reply(403, { ok: false, error: "Only this machine may use the look line." });
        if (req.method !== "POST") return reply(405, { ok: false, error: "POST a step." });
        if (req.headers["x-look-token"] !== token) return reply(403, { ok: false, error: "Wrong or missing token." });
        void body(req).then((text) => {
          let step: { js?: string; timeout?: number };
          try {
            step = JSON.parse(text);
          } catch {
            return reply(400, { ok: false, error: "The step is not JSON." });
          }
          if (typeof step.js !== "string") return reply(400, { ok: false, error: "The step has no js." });
          const id = ++next;
          const timer = setTimeout(() => {
            waiting.delete(id);
            reply(504, { ok: false, error: "No window answered in time: is it open and connected to the dev server?" });
          }, step.timeout ?? 10_000);
          waiting.set(id, (answer) => {
            clearTimeout(timer);
            reply(200, answer);
          });
          server.ws.send("look:step", { id, js: step.js });
        });
      });
    },
  };
}
