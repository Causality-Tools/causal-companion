#!/usr/bin/env node
// Times three asks, each made as the window makes it, and writes where the time went (S237): an Edit of a
// selection, a section drafted into the open document, and an Answer. One run each, one after another,
// on the scratch data folder (CC_DATA_DIR, or `.dev-data/`), with the `dev-keychain` build.
//
//   node scripts/time-kinds.mjs <project> <open.docx> <selection> <out folder> [label]
//
// The out folder gets `<label>.md`, a table of the three runs and each run's calls, and each run's JSON
// lines. Keep it outside every repository: a run's lines hold the project's words. Plan for about 15
// minutes on a busy host; a call answered from the response cache says so, and is no measure of the model.

import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const data = resolve(root, process.env.CC_DATA_DIR || ".dev-data");
const [project, open, selection, out, label = "timing"] = process.argv.slice(2);
if (!project || !open || !selection || !out) {
  console.error("Usage: node scripts/time-kinds.mjs <project> <open.docx> <selection> <out folder> [label]");
  process.exit(2);
}
const folder = resolve(process.cwd(), out);
mkdirSync(folder, { recursive: true });

const ASKS = [
  { name: "Edit a selection", kind: "edit", question: "Rewrite this more plainly", selected: true },
  { name: "Draft a section", kind: "draft", question: "Add a section on delivery risks", selected: false },
  { name: "Answer a question", kind: "answer", question: "What led to the delay, and who decided it?", selected: false, closed: true },
];

function run(ask) {
  const args = ["run", "-q", "-p", "cc-cli", "--features", "dev-keychain", "--", "--data-dir", data, "--json", "ask", project, ask.question, "--kind", ask.kind, "--timing"];
  if (!ask.closed) args.push("--open", resolve(process.cwd(), open));
  if (ask.selected) args.push("--selection", selection);
  const began = Date.now();
  const r = spawnSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 256 * 1024 * 1024 });
  const lines = r.stdout.split("\n").filter((l) => l.trim().startsWith("{"));
  writeFileSync(resolve(folder, `${label}-${ask.kind}.jsonl`), lines.join("\n") + "\n");
  const parsed = lines.map((l) => JSON.parse(l));
  const timing = parsed.find((l) => l.kind === "timing");
  return { ask, exit: r.status, wall: (Date.now() - began) / 1000, timing, error: parsed.find((l) => l.kind === "error")?.message ?? (r.status === 0 ? null : r.stderr.trim().split("\n").pop()) };
}

const secs = (n) => `${Math.round(n)} s`;
const sum = (xs) => xs.reduce((a, b) => a + b, 0);

let md = `# Timing by kind: ${label}\n\n_${new Date().toISOString().slice(0, 16).replace("T", " ")} UTC, project ${project}, one run each._\n\n`;
md += "| Ask | Run | Calls | In calls | Thinking calls | Largest prompt | Tokens in / out | From the cache |\n|---|---|---|---|---|---|---|---|\n";
const details = [];
for (const ask of ASKS) {
  console.error(`Asking: ${ask.name} (${ask.kind})…`);
  const r = run(ask);
  const calls = r.timing?.calls ?? [];
  const size = (c) => c.prompt_chars + c.system_chars + c.schema_chars;
  const counted = calls.filter((c) => c.tokens_in != null);
  const tokens = counted.length === calls.length && calls.length > 0 ? `${sum(calls.map((c) => c.tokens_in))} / ${sum(calls.map((c) => c.tokens_out))}` : counted.length === 0 ? "not counted" : `${sum(counted.map((c) => c.tokens_in))} / ${sum(counted.map((c) => c.tokens_out))} (${calls.length - counted.length} calls not counted)`;
  md += `| ${ask.name} | ${r.timing ? secs(r.timing.seconds) : `failed: ${r.error ?? `exit ${r.exit}`}`} | ${calls.length} | ${secs(sum(calls.map((c) => c.seconds)))} | ${calls.filter((c) => c.think).length} | ${calls.length ? Math.max(...calls.map(size)) : 0} chars | ${tokens} | ${calls.filter((c) => c.cached).length} |\n`;
  let d = `## ${ask.name}\n\n\`${ask.question}\`${r.error ? `\n\nEnded: ${r.error}` : ""}\n\n| # | At | Role | Seconds | Tokens in / out | Thinking | Prompt | Largest sections |\n|---|---|---|---|---|---|---|---|\n`;
  calls.forEach((c, i) => {
    const largest = [...c.sections, ["system", c.system_chars], ["schema", c.schema_chars]].sort((a, b) => b[1] - a[1]).slice(0, 4).map(([n, k]) => `${n} ${k}`).join(", ");
    d += `| ${i + 1} | ${secs(c.at)} | ${c.role} | ${c.seconds.toFixed(1)} | ${c.tokens_in != null ? `${c.tokens_in} / ${c.tokens_out}` : "not counted"}${c.cached ? " (cache)" : ""}${c.finished ? "" : " (did not finish)"} | ${c.think ? "yes" : "no"} | ${size(c)} | ${largest} |\n`;
  });
  details.push(d);
}
md += `\n${details.join("\n")}`;
const file = resolve(folder, `${label}.md`);
writeFileSync(file, md);
console.log(file);
