// The window holds no logic (ADR 0044): it draws what the core hands it and sends intents back.
// This lint refuses what would let it decide or reach anything itself.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { graphRankings } from "./graph-ranking.mjs";

const SRC = new URL("../src", import.meta.url).pathname;
const ROOT = new URL("..", import.meta.url).pathname;
const FORBIDDEN = [
  [/\bfetch\s*\(/, "calls fetch: only the core reaches the network"],
  [/\bXMLHttpRequest\b|\bWebSocket\b|\bEventSource\b/, "opens a connection: only the core reaches the network"],
  [/\blocalStorage\b|\bsessionStorage\b|\bindexedDB\b|\bdocument\.cookie\b/, "stores data: only view state lives in the window"],
  [/\beval\s*\(|\bnew Function\b/, "evaluates code"],
  [/dangerouslySetInnerHTML|\.innerHTML\b|\.outerHTML\b/, "writes raw HTML"],
  // Folders and files are chosen in the system's own dialog or dragged in, never typed (S161, ADR 0084).
  [/placeholder=["'{`]+\s*(\/|~\/|[A-Za-z]:\\)/, "takes a typed path: folders and files are chosen in the system's dialog"],
  [/<input[^>]*\b(name|id|aria-label|placeholder)=["'][^"']*\b(path|folder|file)\b/i, "takes a typed path: folders and files are chosen in the system's dialog"],
];
const ALLOWED_IMPORTS = [/^\.\.?\//, /^react$/, /^react\/jsx-runtime$/, /^react-dom(\/client)?$/];
// Named exceptions (ADR 0027), each vetted and named here one by one: packages that only compute what a view
// draws, with no network and no storage of their own.
const VETTED_IMPORTS = [
  /^d3-force$/, // the 2D graph's layout (ADR 0051, Graph Bloom); ISC, with d3-dispatch, d3-quadtree, d3-timer
  /^react-force-graph-3d$/, // the 3D graph (ADR 0051 names it, ADR 0115 opens in it); MIT; its HTML tooltips stay off
  // The 3D graph's own balls, paint and passes (ADR 0115, S294): three.js, MIT, the one copy the graph library
  // draws with; of its add-ons only the pass base, the bloom of the dark stage and the pass that ends a chain.
  /^three$/,
  /^three\/addons\/postprocessing\/(Pass|UnrealBloomPass|OutputPass)\.js$/,
  /^three-spritetext$/, // names and links' words as canvas text, never HTML (ADR 0115); MIT, no dependency but three
  // The Word editor (ADR 0079, ADR 0087, spike S4): our own fork of eigenpal's open core, Apache-2.0, built from
  // source in third_party/eigenpal-base, with ProseMirror and HarfBuzz; its fonts are handed over by the core, never
  // fetched. Its Pro packages are refused below.
  /^@docx-editor\.dev\/(core|react|fonts)(\/(styles\/editor\.css|styles\.css|layout|editor))?$/,
];
// Never in the window, wherever it is imported (the spike's page included): eigenpal's Pro packages, under an
// evaluation-only licence (ADR 0079), and the font loader that reaches Google.
const REFUSED_PACKAGES = [
  [/^@docx-editor\.dev\/(pro|editor-api|docx-to-pdf|telemetry)(\/|$)/, "is eigenpal's Pro package, never used (ADR 0079)"],
  [/^@docx-editor\.dev\/fonts\/google$/, "fetches fonts from Google: the window's fonts are bundled"],
];
// The editor's packages come only from our fork's build (ADR 0087, S175), never from npm's registry: each is a
// tarball packed in third_party/eigenpal-base, which the lockfile pins by its integrity.
const OURS = /^@docx-editor\.dev\//;
const FORK_PACKS = "file:../../third_party/eigenpal-base/packs/";

function files(dir) {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? files(p) : /\.(ts|tsx)$/.test(n) ? [p] : [];
  });
}

const importOf = (line) =>
  line.match(/^\s*import\s.*?from\s+["']([^"']+)["']/) ?? line.match(/^\s*import\s+["']([^"']+)["']/);

const problems = [];
for (const dir of ["src", "spike"]) {
  const base = join(ROOT, dir);
  for (const f of statSync(base, { throwIfNoEntry: false }) ? files(base) : []) {
    readFileSync(f, "utf8").split("\n").forEach((line, i) => {
      const m = importOf(line);
      for (const [re, why] of REFUSED_PACKAGES)
        if (m && re.test(m[1])) problems.push(`${relative(ROOT, f)}:${i + 1}: ${m[1]} ${why}`);
    });
  }
}
const pkg = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8"));
for (const [name, version] of Object.entries({ ...pkg.dependencies, ...pkg.devDependencies })) {
  if (REFUSED_PACKAGES.some(([re]) => re.test(name))) problems.push(`package.json: ${name} is refused`);
  if (OURS.test(name) && !(version.startsWith(FORK_PACKS) && version.endsWith(".tgz")))
    problems.push(`package.json: ${name} is "${version}"; it comes only from our fork's build (${FORK_PACKS})`);
}
const lock = JSON.parse(readFileSync(join(ROOT, "package-lock.json"), "utf8"));
for (const path of Object.keys(lock.packages ?? {})) {
  const name = path.replace(/^.*node_modules\//, "");
  if (REFUSED_PACKAGES.some(([re]) => re.test(name))) problems.push(`package-lock.json: ${name} is refused`);
  const entry = lock.packages[path];
  if (OURS.test(name) && !entry.link && !(entry.resolved ?? "").startsWith(FORK_PACKS))
    problems.push(`package-lock.json: ${name} resolves to ${entry.resolved ?? "nothing"}, not our fork's build`);
}

for (const f of files(SRC)) {
  const rel = relative(SRC, f);
  const isBindings = rel === "bindings.ts";
  const isTest = /\.test\.tsx?$/.test(rel);
  readFileSync(f, "utf8").split("\n").forEach((line, i) => {
    if (!isBindings) {
      for (const [re, why] of FORBIDDEN) if (re.test(line)) problems.push(`${rel}:${i + 1}: ${why}`);
    }
    const m = importOf(line);
    if (m && !isBindings && !isTest && ![...ALLOWED_IMPORTS, ...VETTED_IMPORTS].some((re) => re.test(m[1]))) {
      problems.push(`${rel}:${i + 1}: imports ${m[1]}; the window imports only React and its own files, and reaches the core only through ./bindings`);
    }
  });
}
// The views rank and cap none of the graph's things: the core chooses what is drawn (S301).
for (const f of files(join(SRC, "views"))) {
  const rel = relative(SRC, f);
  if (/\.test\.tsx?$/.test(rel)) continue;
  for (const line of graphRankings(rel, readFileSync(f, "utf8")))
    problems.push(`${rel}:${line}: sorts or slices the graph's things: the core chooses what is drawn`);
}
if (problems.length) {
  console.error("no-logic: FAIL\n  " + problems.join("\n  "));
  process.exit(1);
}
console.log("no-logic: pass");
