#!/usr/bin/env node
// The look line's command end (S236): runs a step in the development window and saves what it shows,
// without the person bringing the window forward. Start the window with `npm run dev:look`, which turns the
// line on (`npm run dev:scratch`, a person's own window, does not); it writes its token into the scratch data folder.
//
//   node scripts/look.mjs run '<js>' [timeout ms]   runs the body of an async function in the window; prints its value
//   node scripts/look.mjs shot <file.png>           saves the window as it is now (works while it is covered)
//   node scripts/look.mjs answer '<json>'           queues answers for the system's dialogs, in order, e.g.
//                                                   [{"dialog":"folder","answer":"/path"},{"dialog":"ask","answer":true}]
//
// Dialogs: folder and word_file take a path (null is Cancel); backup takes "make", "have" or "cancel"; ask and
// delete take true or false; unsaved takes "save", "dont_save" or "cancel". The confirmation of a call that
// cannot be taken back is never scripted: it is always "Don't allow". After each step, the dialogs shown are
// printed; one with no answer waiting was cancelled, and the step fails.
//
// In the built look (`npm run dev:look -- --built`, S290) the window is the bundle under the app's content
// security policy. A step there cannot be evaluated from a string, so it reaches the window as a module; its
// answer carries `refused`, each refusal by the policy since the step before (the first step's holds those made
// as the window loaded), each naming the directive and what was refused. They are printed after the answer,
// and a bundle older than the window's source is said.
//
// The data folder is the one CC_DATA_DIR names, or `.dev-data/`, as for scratch.mjs.

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { bundleState } from "./look-bundle.mjs";

const root = resolve(import.meta.dirname, "..");
const data = resolve(root, process.env.CC_DATA_DIR || ".dev-data");
const lookDir = resolve(data, "look");
const tokenFile = resolve(lookDir, "token");
const [what, ...rest] = process.argv.slice(2);

function token() {
  try {
    return readFileSync(tokenFile, "utf8").trim();
  } catch {
    fail(`No look token at ${tokenFile}: start the window with npm run dev:look (CC_DATA_DIR the same).`);
  }
}

function fail(words) {
  console.error(words);
  process.exit(1);
}

async function run(js, timeout = 10_000) {
  let r;
  try {
    // By name, not 127.0.0.1: the dev server listens on whichever loopback address `localhost` names first.
    r = await fetch("http://localhost:5173/__look", {
      method: "POST",
      headers: { "content-type": "application/json", "x-look-token": token() },
      body: JSON.stringify({ js, timeout }),
      signal: AbortSignal.timeout(timeout + 2_000),
    });
  } catch (e) {
    fail(`The dev server did not answer on localhost:5173: ${e.cause?.message ?? e.message}`);
  }
  const answer = await r.json();
  console.log(JSON.stringify(answer, null, 2));
  if (answer.built) builtSays(answer);
  const unexpected = dialogsSince();
  if (!answer.ok) process.exit(2);
  if (unexpected > 0) fail(`${unexpected} dialog(s) had no answer waiting and were cancelled: queue them with answer.`);
}

// What a step in the built look adds: each refusal by the content security policy, and a bundle gone stale.
function builtSays(answer) {
  for (const r of answer.refused ?? []) {
    console.log(`refused by the policy: ${r.directive}: ${r.refused}${r.sample ? ` ${JSON.stringify(r.sample)}` : ""}${r.at ? ` at ${r.at}` : ""}`);
  }
  const bundle = bundleState(resolve(root, "apps/ui"));
  if (bundle.state === "older") {
    console.log(`The window's bundle is older than apps/ui/${bundle.newer}: this look is of the older bundle. Start the built window again to build it.`);
  }
}

// The dialogs shown since the last step, printed; how many had no answer waiting.
function dialogsSince() {
  const log = resolve(lookDir, "dialogs.jsonl");
  const seenFile = resolve(lookDir, "dialogs.seen");
  if (!existsSync(log)) return 0;
  const lines = readFileSync(log, "utf8").split("\n").filter(Boolean);
  const seen = existsSync(seenFile) ? Number(readFileSync(seenFile, "utf8")) || 0 : 0;
  const fresh = lines.slice(seen).map((l) => JSON.parse(l));
  writeFileSync(seenFile, String(lines.length));
  for (const d of fresh) console.log(`dialog ${d.dialog} "${d.title}": ${d.unexpected ? "UNEXPECTED, cancelled" : JSON.stringify(d.answer)}`);
  return fresh.filter((d) => d.unexpected).length;
}

function answer(json) {
  let more;
  try {
    more = JSON.parse(json);
  } catch {
    fail("The answers are not JSON.");
  }
  if (!Array.isArray(more) || more.some((a) => typeof a.dialog !== "string" || !("answer" in a))) fail("Give a list of {dialog, answer}.");
  const file = resolve(lookDir, "answers.json");
  const waiting = existsSync(file) ? JSON.parse(readFileSync(file, "utf8") || "[]") : [];
  writeFileSync(file, JSON.stringify([...waiting, ...more]));
  console.log(`${waiting.length + more.length} answer(s) waiting.`);
}

// The window's id from the window server: the app's largest on-screen window, by its owner's name.
const WINDOWS = `
import CoreGraphics
let all = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
for w in all where (w["kCGWindowOwnerName"] as? String) == "causal-companion" {
  let b = w["kCGWindowBounds"] as! [String: Any]
  let layer = w["kCGWindowLayer"] as! Int
  if layer == 0 { print("\\(w["kCGWindowNumber"]!) \\(b["Width"]!) \\(b["Height"]!)") }
}`;

function shot(file) {
  if (!file) fail("Name the PNG to save.");
  const listed = spawnSync("swift", ["-e", WINDOWS], { encoding: "utf8" });
  if (listed.status !== 0) fail(`Could not list windows: ${listed.stderr}`);
  const windows = listed.stdout
    .trim()
    .split("\n")
    .filter(Boolean)
    .map((l) => l.split(" ").map(Number))
    .sort((a, b) => b[1] * b[2] - a[1] * a[2]);
  if (windows.length === 0) fail("No causal-companion window is open.");
  const out = resolve(process.cwd(), file);
  const r = spawnSync("screencapture", ["-x", "-o", "-l", String(windows[0][0]), out], { stdio: "inherit" });
  if (r.status !== 0) fail("screencapture failed.");
  console.log(out);
}

switch (what) {
  case "run":
    await run(rest[0] ?? fail("Give the step's js."), rest[1] ? Number(rest[1]) : undefined);
    break;
  case "shot":
    shot(rest[0]);
    break;
  case "answer":
    answer(rest[0] ?? fail("Give the answers as JSON."));
    break;
  default:
    fail("Usage: node scripts/look.mjs run '<js>' [timeout ms] | shot <file.png> | answer '<json>'");
}
