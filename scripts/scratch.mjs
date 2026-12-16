#!/usr/bin/env node
// Runs Causal Companion against a scratch data folder, with the `dev-keychain` build: its keys sit in
// plain files in that folder instead of the system keychain, so nothing waits on a keychain prompt.
// Never use a scratch folder for real documents. The folder is `.dev-data/` here (ignored by git), or
// the one CC_DATA_DIR names.
//
//   node scripts/scratch.mjs window [tauri dev options]   the window on the scratch folder
//   node scripts/scratch.mjs window --built               the same window on the bundle, as it is built for a
//                                                         person, under the app's content security policy (S290)
//   node scripts/scratch.mjs window --look                the same window, driven by scripts/look.mjs: the system's
//                                                         file and folder dialogs are answered from a script (S236)
//   node scripts/scratch.mjs harness <command> [...]      the harness command on the scratch folder
//   node scripts/scratch.mjs commands <file>              each line of the file as a harness command, in turn;
//                                                         `-` reads them from standard input
//   node scripts/scratch.mjs demo                         set up and map the demo project
//
// The harness command is built once for a run of commands (S369), and a command the script reads the reply
// of is never taken for an empty answer when it failed, was refused or answered with something else.
//
// `demo` adds the host CC_CHAT_HOST names (trusted with Private projects), this computer's Ollama when
// it answers, and the project "Demo" over samples/demo-folder, each only if it is not there yet; then it
// maps the project. Run it again to map only what changed.

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, rmSync } from "node:fs";
import { resolve } from "node:path";
import { bundleState, holderInWords, portHolder } from "./look-bundle.mjs";
import { commandsIn, reply, replyInWords, scratchHarness, windowStart } from "./scratch-run.mjs";

const root = resolve(import.meta.dirname, "..");
const data = resolve(root, process.env.CC_DATA_DIR || ".dev-data");
const [what, ...rest] = process.argv.slice(2);

const LOCAL = "http://localhost:11434";
const DEMO = "Demo";
const QUESTION = "What led to the delay, and who decided it?";

function cargoHarness(args, capture = false) {
  return spawnSync(scratchHarness(root), ["--data-dir", data, ...args], {
    cwd: root,
    stdio: capture ? ["ignore", "pipe", "ignore"] : "inherit",
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024,
  });
}

function harness(...args) {
  console.log(`\n$ harness ${args.join(" ")}`);
  const r = cargoHarness(args);
  if (r.status !== 0) process.exit(r.status ?? 1);
}

// The JSON lines a read-only command prints: none when the folder has no data yet or the command has
// nothing to list. A command that failed, was refused or answered with something else stops the script,
// saying which: none of them is an empty answer.
function rows(...args) {
  if (!existsSync(resolve(data, "person.db"))) return [];
  const r = reply(cargoHarness(["--json", ...args], true));
  const problem = replyInWords(args.join(" "), r);
  if (problem) {
    console.error(`\n${problem}`);
    process.exit(r.code || 1);
  }
  return r.rows;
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
    // The dev server's port is one window's: a second window would be left looking at the first one's pages.
    const ui = resolve(root, "apps/ui");
    const conf = JSON.parse(readFileSync(resolve(root, "apps/desktop/tauri.conf.json"), "utf8"));
    const port = Number(new URL(conf.build.devUrl).port);
    const holder = await portHolder(port);
    if (holder) {
      console.error(holderInWords(port, holder));
      process.exit(3);
    }
    // The built look (S290): the bundle, built first when there is none or the window's source is newer.
    const start = windowStart(rest, data, process.env);
    if (start.built) {
      const bundle = bundleState(ui);
      if (bundle.state !== "current") {
        console.log(
          bundle.state === "none"
            ? "There is no bundle of the window yet: building it first."
            : `The window's bundle is older than apps/ui/${bundle.newer}: building it first.`,
        );
        const b = spawnSync(process.execPath, [resolve(ui, "node_modules/vite/bin/vite.js"), "build"], { cwd: ui, stdio: "inherit" });
        if (b.status !== 0) {
          console.error("The window's bundle could not be built, so nothing was started.");
          process.exit(b.status ?? 1);
        }
      }
      console.log("The built look: the window's bundle under the app's content security policy (apps/desktop/tauri.conf.json).");
    }
    if (start.look) {
      console.log("The look line is on: the system's file and folder dialogs are answered by a script, not shown. To use the window yourself, start it without --look.");
    } else {
      // An earlier look's token would have look.mjs knock at a window that does not listen.
      rmSync(start.token, { force: true });
    }
    const r = spawnSync("cargo", ["tauri", "dev", "--features", "dev-keychain", ...start.tauri], {
      cwd: resolve(root, "apps/desktop"),
      stdio: "inherit",
      env: start.env,
    });
    process.exit(r.status ?? 1);
  }
  case "harness": {
    const r = cargoHarness(rest);
    process.exit(r.status ?? 1);
  }
  case "commands": {
    // A run of commands on one build: each line in turn, stopping at the first that does not end well.
    const from = rest[0];
    if (!from) {
      console.error("Name the file that holds the commands, one a line, or - for standard input.");
      process.exit(2);
    }
    for (const args of commandsIn(readFileSync(from === "-" ? 0 : from, "utf8"))) harness(...args);
    break;
  }
  case "demo":
    await demo();
    break;
  default:
    console.error("Usage: node scripts/scratch.mjs window [--look] [--built] | harness <command> [...] | commands <file> | demo");
    process.exit(2);
}
