#!/usr/bin/env node
// Spike S4 (S084): eigenpal's open core in a window like the app's, under the app's own CSP.
//
//   node scripts/editor-spike.mjs <out folder> <file.docx>...
//
// Builds apps/ui/spike and the editor_spike example, then opens each file in the editor, saves it once
// unedited and once after one edit, and writes both saves and report.json to the out folder. With
// CC_SPIKE_MARKUP_FROM=<file.docx> it first writes <file>-marked.docx, a copy with an invented other side's
// tracked change and comment, and opens that too; CC_SPIKE_REPORT puts the report elsewhere. Real files stay
// out of the repo: name an out folder outside it (samples/README.md remakes the invented fixtures).

import { spawnSync } from "node:child_process";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const [out, ...files] = process.argv.slice(2);
if (!out || files.length === 0) {
  console.error("usage: node scripts/editor-spike.mjs <out folder> <file.docx>...");
  process.exit(2);
}

function run(cmd, args, opts = {}) {
  const r = spawnSync(cmd, args, { stdio: "inherit", ...opts });
  if (r.status !== 0) process.exit(r.status ?? 1);
}

run("npx", ["vite", "build", "--config", "vite.spike.config.ts", "--logLevel", "warn"], { cwd: resolve(root, "apps/ui") });
run("npx", ["vite", "build", "--logLevel", "warn"], { cwd: resolve(root, "apps/ui") });
run("cargo", ["build", "-q", "-p", "causal-companion", "--example", "editor_spike", "--features", "editor-spike"], { cwd: root });
const r = spawnSync(resolve(root, "target/debug/examples/editor_spike"), [], {
  stdio: "inherit",
  env: { ...process.env, CC_SPIKE_OUT: resolve(out), CC_SPIKE_FILES: files.map((f) => resolve(f)).join("\n") },
});
process.exit(r.status ?? 1);
