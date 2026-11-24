#!/usr/bin/env node
// The Word editor built from our fork of eigenpal's open core (ADR 0087, S175), with Node and npm alone.
//
//   node scripts/editor-build.mjs           build third_party/eigenpal-base into its packs/ (npm run setup does this)
//   node scripts/editor-build.mjs --check   build it again and check each pack is the one the window's lockfile
//                                           installed, byte for byte (the gate does this)
//   node scripts/editor-build.mjs --take    build it and take the new packs into the window: its lockfile's four
//                                           entries and node_modules (npm run editor:take, after the fork changes)
//
// The fork's source is third_party/eigenpal-base, part of this repository (ADR 0118). Its build is deterministic, so
// the lockfile's integrity for each package pins our build, and a check that fails means the source, its lockfile
// or the build changed.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const fork = join(root, "third_party/eigenpal-base");
const check = process.argv.includes("--check");
const take = process.argv.includes("--take");
const npm = process.platform === "win32" ? "npm.cmd" : "npm";

function fail(why) {
  console.error(`editor-build: ${why}`);
  process.exit(1);
}

if (!existsSync(join(fork, "package.json")))
  fail("third_party/eigenpal-base/package.json is missing: the Word editor's source is part of this repository, so restore it with `git checkout -- third_party/eigenpal-base`");

function run(args, what, env = {}) {
  const r = spawnSync(npm, args, { cwd: fork, stdio: check ? "pipe" : "inherit", encoding: "utf8", env: { ...process.env, ...env } });
  if (r.status !== 0) {
    if (check) process.stderr.write(`${r.stdout ?? ""}${r.stderr ?? ""}`);
    fail(`${what} failed in third_party/eigenpal-base`);
  }
}
run(["ci", "--ignore-scripts", "--no-audit", "--no-fund"], "npm ci");
run(["run", "build"], "the build");
// Our own tests of what the fork changes (its causal-tests), with Node alone. Those that run on the app's
// samples are told where they are, and fail when a sample is missing (S090).
if (check) run(["test"], "the fork's tests", { CC_EDITOR_FIXTURES: join(root, "samples/docx/editor-spike") });

if (check) {
  const lock = JSON.parse(readFileSync(join(root, "apps/ui/package-lock.json"), "utf8"));
  const ours = Object.entries(lock.packages ?? {}).filter(([path]) => /node_modules\/@docx-editor\.dev\/[^/]+$/.test(path));
  if (ours.length === 0) fail("apps/ui/package-lock.json installs no @docx-editor.dev package");
  for (const [path, entry] of ours) {
    const file = (entry.resolved ?? "").replace(/^file:\.\.\/\.\.\//, "");
    const pack = join(root, file);
    if (!existsSync(pack)) fail(`${path.replace(/^.*node_modules\//, "")}: the build made no ${file}`);
    const integrity = `sha512-${createHash("sha512").update(readFileSync(pack)).digest("base64")}`;
    if (integrity !== entry.integrity)
      fail(
        `${path.replace(/^.*node_modules\//, "")}: our build of ${file} is not the one apps/ui installed ` +
          `(run \`npm run editor:take\` after changing the fork, so the window takes the new build)`,
      );
  }
  console.log(`editor-build: ${ours.length} packages built from the fork, each the one the window installed`);
}

if (take) {
  // npm keeps a file: tarball it has installed while its path is unchanged, so the four entries go first.
  const ui = join(root, "apps/ui");
  const lockPath = join(ui, "package-lock.json");
  const lock = JSON.parse(readFileSync(lockPath, "utf8"));
  for (const path of Object.keys(lock.packages ?? {}))
    if (/node_modules\/@docx-editor\.dev\/[^/]+$/.test(path)) delete lock.packages[path];
  writeFileSync(lockPath, `${JSON.stringify(lock, null, 2)}\n`);
  rmSync(join(ui, "node_modules/@docx-editor.dev"), { recursive: true, force: true });
  const r = spawnSync(npm, ["install", "--ignore-scripts", "--no-audit", "--no-fund"], { cwd: ui, stdio: "inherit" });
  if (r.status !== 0) fail("npm install in apps/ui failed");
  console.log("editor-build: the window took the new build; run the gate");
}
