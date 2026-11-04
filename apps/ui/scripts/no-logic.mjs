// The window holds no logic (ADR 0044): it draws what the core hands it and sends intents back.
// This lint refuses what would let it decide or reach anything itself.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const SRC = new URL("../src", import.meta.url).pathname;
const FORBIDDEN = [
  [/\bfetch\s*\(/, "calls fetch: only the core reaches the network"],
  [/\bXMLHttpRequest\b|\bWebSocket\b|\bEventSource\b/, "opens a connection: only the core reaches the network"],
  [/\blocalStorage\b|\bsessionStorage\b|\bindexedDB\b|\bdocument\.cookie\b/, "stores data: only view state lives in the window"],
  [/\beval\s*\(|\bnew Function\b/, "evaluates code"],
  [/dangerouslySetInnerHTML|\.innerHTML\b|\.outerHTML\b/, "writes raw HTML"],
];
const ALLOWED_IMPORTS = [/^\.\.?\//, /^react$/, /^react\/jsx-runtime$/, /^react-dom(\/client)?$/];
// Named exceptions (ADR 0027), each vetted and named here one by one: packages that only compute what a view
// draws, with no network and no storage of their own.
const VETTED_IMPORTS = [
  /^d3-force$/, // the 2D graph's layout (ADR 0051, Graph Bloom); ISC, with d3-dispatch, d3-quadtree, d3-timer
  /^react-force-graph-3d$/, // the 3D toggle (ADR 0051 names it); MIT, bringing three.js; its HTML tooltips stay off
];

function files(dir) {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? files(p) : /\.(ts|tsx)$/.test(n) ? [p] : [];
  });
}

const problems = [];
for (const f of files(SRC)) {
  const rel = relative(SRC, f);
  const isBindings = rel === "bindings.ts";
  const isTest = /\.test\.tsx?$/.test(rel);
  readFileSync(f, "utf8").split("\n").forEach((line, i) => {
    if (!isBindings) {
      for (const [re, why] of FORBIDDEN) if (re.test(line)) problems.push(`${rel}:${i + 1}: ${why}`);
    }
    const m = line.match(/^\s*import\s.*?from\s+["']([^"']+)["']/) ?? line.match(/^\s*import\s+["']([^"']+)["']/);
    if (m && !isBindings && !isTest && ![...ALLOWED_IMPORTS, ...VETTED_IMPORTS].some((re) => re.test(m[1]))) {
      problems.push(`${rel}:${i + 1}: imports ${m[1]}; the window imports only React and its own files, and reaches the core only through ./bindings`);
    }
  });
}
if (problems.length) {
  console.error("no-logic: FAIL\n  " + problems.join("\n  "));
  process.exit(1);
}
console.log("no-logic: pass");
