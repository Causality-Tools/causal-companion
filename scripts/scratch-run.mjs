// What scratch.mjs knows of a harness command it ran (S369): the command built once for a run of commands,
// and its reply read as one of five things, never a failure mistaken for an empty answer.

import { spawnSync } from "node:child_process";
import { chmodSync, copyFileSync, mkdirSync, renameSync } from "node:fs";
import { resolve } from "node:path";

/**
 * A `harness --json` command's reply, from how it ended and what it printed:
 * - "rows": it answered, with `rows`;
 * - "empty": it answered, and had nothing to list;
 * - "refused": the harness said no, with its `problem`, `message` and `next_step`;
 * - "bad-json": a line of its reply is not a JSON object, so nothing of it is trusted;
 * - "failed": it could not start, was ended, or ended with an error and no word of why.
 * `code` is the exit code where there is one: a run that needs approval answers with rows and code 3.
 */
export function reply({ error, status, signal, stdout }) {
  if (error) return { state: "failed", why: `it could not be started: ${error.message}` };
  if (signal) return { state: "failed", why: `it was ended by ${signal}` };
  const rows = [];
  for (const line of (stdout ?? "").split("\n")) {
    const text = line.trim();
    if (!text) continue;
    let row = null;
    try {
      row = JSON.parse(text);
    } catch {
      row = null;
    }
    if (row === null || typeof row !== "object" || Array.isArray(row)) {
      return { state: "bad-json", why: `a line of its reply is not a JSON object: ${text.slice(0, 80)}` };
    }
    rows.push(row);
  }
  const no = rows.find((r) => r.kind === "error");
  if (no) {
    return { state: "refused", code: status, problem: no.problem ?? "", message: no.message ?? "", next_step: no.next_step ?? "", rows };
  }
  if (status !== 0 && rows.length === 0) {
    return { state: "failed", code: status, why: `it ended with exit code ${status} and no word of why` };
  }
  return { state: rows.length ? "rows" : "empty", code: status, rows };
}

/** A reply that is no answer, in a sentence for the person; null for rows and for an empty answer. */
export function replyInWords(command, r) {
  switch (r.state) {
    case "refused":
      return `harness ${command} was refused (${r.problem}): ${r.message} ${r.next_step}`.trim();
    case "bad-json":
      return `harness ${command} answered with something that is not its JSON: ${r.why}.`;
    case "failed":
      return `harness ${command} failed: ${r.why}.`;
    default:
      return null;
  }
}

/** One line of a commands file as arguments: words split at spaces, a quoted stretch kept whole. */
export function words(line) {
  const out = [];
  let word = null;
  let quote = null;
  for (const c of line) {
    if (quote) {
      if (c === quote) quote = null;
      else word += c;
    } else if (c === '"' || c === "'") {
      quote = c;
      word ??= "";
    } else if (/\s/.test(c)) {
      if (word !== null) out.push(word);
      word = null;
    } else {
      word = (word ?? "") + c;
    }
  }
  if (quote) throw new Error(`a quote is not closed: ${line}`);
  if (word !== null) out.push(word);
  return out;
}

/** The commands a file holds, one a line; a blank line and one that starts with # are skipped. */
export function commandsIn(text) {
  return text
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith("#"))
    .map(words);
}

/**
 * How the window is started on a scratch folder, from the options given. Only `--look` turns the look line
 * on (S236): with it the system's file and folder dialogs are answered from a script and cancelled when none
 * is waiting, so a person's own window is never started with it. `--built` serves the window's bundle
 * (S290). The rest goes to `tauri dev`.
 */
export function windowStart(options, data, env = {}) {
  const look = options.includes("--look");
  const built = options.includes("--built");
  const { LOOK_TOKEN_FILE: _token, LOOK_BUILT: _built, ...rest } = env;
  return {
    look,
    built,
    token: resolve(data, "look", "token"),
    tauri: options.filter((o) => o !== "--look" && o !== "--built"),
    env: { ...rest, CC_DATA_DIR: data, ...(look ? { LOOK_TOKEN_FILE: resolve(data, "look", "token") } : {}), ...(built ? { LOOK_BUILT: "1" } : {}) },
  };
}

/** Where cargo put the `harness` program, from the JSON lines `cargo build --message-format=json` prints. */
export function builtProgram(cargoJson) {
  let found = null;
  for (const line of cargoJson.split("\n")) {
    if (!line.startsWith("{")) continue;
    let m;
    try {
      m = JSON.parse(line);
    } catch {
      continue;
    }
    if (m.reason === "compiler-artifact" && m.target?.name === "harness" && m.executable) found = m.executable;
  }
  return found;
}

let built = null;

/**
 * The harness command with the `dev-keychain` feature, built once for this process (S369) and copied under
 * `target/scratch/`: every later command runs that copy, so no command waits on cargo, and a build of
 * another kind made meanwhile cannot put a program that asks the system keychain in its place.
 */
export function scratchHarness(root) {
  if (built) return built;
  const r = spawnSync("cargo", ["build", "-q", "-p", "cc-cli", "--features", "dev-keychain", "--message-format=json"], {
    cwd: root,
    stdio: ["ignore", "pipe", "inherit"],
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024,
  });
  const program = r.status === 0 ? builtProgram(r.stdout ?? "") : null;
  if (!program) {
    console.error("The harness command could not be built, so nothing was run.");
    process.exit(r.status || 1);
  }
  const dir = resolve(root, "target", "scratch");
  mkdirSync(dir, { recursive: true });
  // A fresh file put in place by name, never written over the last one: macOS ends a program whose file
  // was changed under the signature it was first run with.
  const copy = resolve(dir, "harness");
  const fresh = resolve(dir, `harness.${process.pid}.new`);
  copyFileSync(program, fresh);
  chmodSync(fresh, 0o755);
  renameSync(fresh, copy);
  built = copy;
  return built;
}
