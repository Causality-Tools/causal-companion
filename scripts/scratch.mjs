#!/usr/bin/env node
// Runs Causal Companion against a scratch data folder, with the `dev-keychain` build: its keys sit in
// plain files in that folder instead of the system keychain, so nothing waits on a keychain prompt.
// Never use a scratch folder for real documents. The folder is `.dev-data/` here (ignored by git), or
// the one CC_DATA_DIR names.
//
//   node scripts/scratch.mjs window [tauri dev options]   the window on the scratch folder
//   node scripts/scratch.mjs harness <command> [...]      the harness command on the scratch folder
//   node scripts/scratch.mjs demo                         set up and map the demo project
//
// `demo` adds the host CC_CHAT_HOST names (trusted with Private projects), this computer's Ollama when
// it answers, and the project "Demo" over samples/demo-folder, each only if it is not there yet; then it
// maps the project. Run it again to map only what changed.

import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const data = resolve(root, process.env.CC_DATA_DIR || ".dev-data");
const [what, ...rest] = process.argv.slice(2);

const LOCAL = "http://localhost:11434";
const DEMO = "Demo";
const QUESTION = "What led to the delay, and who decided it?";

function cargoHarness(args, capture = false) {
  return spawnSync(
    "cargo",
    ["run", "-q", "-p", "cc-cli", "--features", "dev-keychain", "--", "--data-dir", data, ...args],
    { cwd: root, stdio: capture ? ["ignore", "pipe", "ignore"] : "inherit", encoding: "utf8" },
  );
}

function harness(...args) {
  console.log(`\n$ harness ${args.join(" ")}`);
  const r = cargoHarness(args);
  if (r.status !== 0) process.exit(r.status ?? 1);
}

// The JSON lines a read-only command prints, or none when the folder has no data yet.
function rows(...args) {
  if (!existsSync(resolve(data, "person.db"))) return [];
  const r = cargoHarness(["--json", ...args], true);
  if (r.status !== 0) return [];
  return r.stdout
    .split("\n")
    .filter((l) => l.trim().startsWith("{"))
    .map((l) => JSON.parse(l));
}

const same = (a, b) => a.replace(/\/+$/, "").toLowerCase() === b.replace(/\/+$/, "").toLowerCase();

async function answers(url) {
  try {
    const r = await fetch(new URL("/api/version", url), { signal: AbortSignal.timeout(1500) });
    return r.ok;
  } catch {
    return false;
  }
}

async function demo() {
  const chat = process.env.CC_CHAT_HOST;
  console.log(`The scratch data folder: ${data}`);
  console.log("(The first run builds the harness command, which takes a minute or two.)");

  const listed = rows("host", "list");
  const hosts = listed.filter((r) => r.kind === "host");
  const trusted = new Set(hosts.filter((h) => h.trusted_for_private).map((h) => h.id));
  const hasChat = listed.some((r) => r.kind === "model" && r.model_kind === "chat" && r.fits?.length > 0 && trusted.has(r.host));

  if (chat && !hosts.some((h) => same(h.address, chat))) {
    harness("host", "add", chat, "--trust-private");
  } else if (!chat && !hasChat) {
    console.error(
      "\nName the Ollama host that holds your chat model, for example:\n" +
        "  CC_CHAT_HOST=http://my-gpu-box:11434 npm run demo\n" +
        "It is added trusted with Private projects, so the demo's documents may be sent to it.",
    );
    process.exit(2);
  }
  if (!hosts.some((h) => same(h.address, LOCAL)) && !(chat && same(chat, LOCAL)) && (await answers(LOCAL))) {
    harness("host", "add", LOCAL);
  }
  if (!rows("projects").some((p) => p.kind === "project" && p.name.toLowerCase() === DEMO.toLowerCase())) {
    harness("project", "new", DEMO, "--folder", resolve(root, "samples/demo-folder"));
  }
  harness("map", DEMO);
  console.log(
    `\nThe demo is mapped. Open the window on it:\n  npm run dev:scratch\n` +
      `or ask from here:\n  npm run harness:scratch -- ask ${DEMO} "${QUESTION}"`,
  );
}

switch (what) {
  case "window": {
    const r = spawnSync("cargo", ["tauri", "dev", "--features", "dev-keychain", ...rest], {
      cwd: resolve(root, "apps/desktop"),
      stdio: "inherit",
      // The look line (S236): its token goes in the scratch folder, for scripts/look.mjs.
      env: { ...process.env, CC_DATA_DIR: data, LOOK_TOKEN_FILE: resolve(data, "look", "token") },
    });
    process.exit(r.status ?? 1);
  }
  case "harness": {
    const r = cargoHarness(rest);
    process.exit(r.status ?? 1);
  }
  case "demo":
    await demo();
    break;
  default:
    console.error("Usage: node scripts/scratch.mjs window | harness <command> [...] | demo");
    process.exit(2);
}
