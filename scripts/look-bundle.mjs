// What the built look (S290) checks before it starts and at each step: whether the window's bundle is there
// and as new as the window's source, and who holds the dev server's port. Used by scratch.mjs and look.mjs.

import { spawnSync } from "node:child_process";
import { readdirSync, statSync } from "node:fs";
import { connect } from "node:net";
import { join, relative, resolve } from "node:path";

// What a bundle is built from, in apps/ui: its source, its page, how it is built and what it is built with.
const SOURCE = ["src", "public", "index.html", "vite.config.ts", "package.json", "package-lock.json"];

function newest(path, best = { at: 0, path: null }) {
  const s = statSync(path, { throwIfNoEntry: false });
  if (!s) return best;
  if (s.isDirectory()) {
    for (const name of readdirSync(path)) best = newest(join(path, name), best);
    return best;
  }
  return s.mtimeMs > best.at ? { at: s.mtimeMs, path } : best;
}

/**
 * The state of the window's bundle in `ui` (apps/ui): "none" when there is no bundle, "older" when a file it
 * is built from was changed after it, naming the newest (`newer`, from `ui`), or "current".
 */
export function bundleState(ui) {
  const built = statSync(resolve(ui, "dist", "index.html"), { throwIfNoEntry: false });
  if (!built) return { state: "none" };
  const source = SOURCE.reduce((best, name) => newest(resolve(ui, name), best), { at: 0, path: null });
  return source.at > built.mtimeMs ? { state: "older", newer: relative(ui, source.path) } : { state: "current" };
}

const answers = (host, port) =>
  new Promise((done) => {
    const socket = connect({ host, port });
    const end = (held) => {
      socket.destroy();
      done(held);
    };
    socket.setTimeout(500, () => end(false));
    socket.once("connect", () => end(true));
    socket.once("error", () => end(false));
  });

/**
 * Who holds `port` on this machine: null when nobody listens, or the listener's process id and command line
 * (never its environment), as far as the system will say.
 */
export async function portHolder(port) {
  const held = (await Promise.all([answers("127.0.0.1", port), answers("::1", port)])).some(Boolean);
  if (!held) return null;
  const listed = spawnSync("lsof", ["-nP", `-iTCP:${port}`, "-sTCP:LISTEN", "-Fp"], { encoding: "utf8" });
  const pid = Number((listed.stdout ?? "").match(/^p(\d+)$/m)?.[1]);
  if (!pid) return { pid: null, command: null };
  const named = spawnSync("ps", ["-p", String(pid), "-o", "command="], { encoding: "utf8" });
  return { pid, command: (named.stdout ?? "").trim() || null };
}

/** The holder of a port in words. */
export function holderInWords(port, holder) {
  const who = holder.pid ? `process ${holder.pid}${holder.command ? ` (${holder.command})` : ""}` : "another process";
  return `Port ${port} is held by ${who}: another window's server, most likely. Nothing was started. Stop that window, or wait for its look to end.`;
}
