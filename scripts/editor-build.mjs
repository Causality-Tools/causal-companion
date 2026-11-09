#!/usr/bin/env node
// The Word editor built from our fork of eigenpal's open core (ADR 0087, S175), with Node and npm alone.
//
//   node scripts/editor-build.mjs           build third_party/eigenpal-base into its packs/ (npm run setup does this)
//   node scripts/editor-build.mjs --check   build it again and check each pack is the one the window's lockfile
//                                           installed, byte for byte (the gate does this)
//
// The fork is a git submodule; its build is deterministic, so the lockfile's integrity for each package pins our
// build, and a check that fails means the source, its lockfile or the build changed.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const fork = join(root, "third_party/eigenpal-base");
const check = process.argv.includes("--check");
const npm = process.platform === "win32" ? "npm.cmd" : "npm";

function fail(why) {
  console.error(`editor-build: ${why}`);
  process.exit(1);
}

if (!existsSync(join(fork, "package.json")))
  fail("third_party/eigenpal-base is not checked out: run `git submodule update --init third_party/eigenpal-base`");

function run(args, what) {
  const r = spawnSync(npm, args, { cwd: fork, stdio: check ? "pipe" : "inherit", encoding: "utf8" });
  if (r.status !== 0) {
    if (check) process.stderr.write(`${r.stdout ?? ""}${r.stderr ?? ""}`);
    fail(`${what} failed in third_party/eigenpal-base`);
  }
}
run(["ci", "--ignore-scripts", "--no-audit", "--no-fund"], "npm ci");
run(["run", "build"], "the build");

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
          `(run \`npm run setup\` after changing the fork, so the window's lockfile takes the new build)`,
      );
  }
  console.log(`editor-build: ${ours.length} packages built from the fork, each the one the window installed`);
}
