import { randomBytes } from "node:crypto";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import type { IncomingMessage } from "node:http";
import type { Plugin } from "vite";

/**
 * The look line (S236): while the dev server runs, a script on this machine can run a step in the window,
 * the real one in Tauri, and read back what it gave. Dev server only, `127.0.0.1` only, and only with the
 * token written to `LOOK_TOKEN_FILE` at start; with that variable unset the line does not exist.
 *
 * POST /__look  {"js": "...", "timeout": 10000}  with header `x-look-token`. The step is the body of an
 * async function in the window; its value comes back as JSON: {"ok": true, "value": ...} or
 * {"ok": false, "error": "..."}. No window connected, or none answering in time, says so.
 */
export function look(): Plugin {
  return {
    name: "causal-companion-look",
    apply: "serve",
    configureServer(server) {
      const file = process.env.LOOK_TOKEN_FILE;
      if (!file) return;
      const token = randomBytes(24).toString("hex");
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, token, { mode: 0o600 });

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

function body(req: IncomingMessage): Promise<string> {
  return new Promise((resolve) => {
    let text = "";
    req.on("data", (chunk) => (text += chunk));
    req.on("end", () => resolve(text));
  });
}
