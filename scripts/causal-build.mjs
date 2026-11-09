#!/usr/bin/env node
// Causal Companion's build of the fork (ADR 0087): eigenpal's open-core packages built from source with Node and
// npm alone, in the order upstream's `build:packages` runs them, then packed into `packs/` as the tarballs the app
// installs. A package that will not build stops here, naming it.
//
//   npm ci && npm run build
//
// This file is ours; upstream builds with bun (`bun run build:packages`).
import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const order = ['@docx-editor.dev/i18n', '@docx-editor.dev/core', '@docx-editor.dev/fonts', '@docx-editor.dev/react'];
const npm = process.platform === 'win32' ? 'npm.cmd' : 'npm';

function run(args, what) {
  const started = Date.now();
  const r = spawnSync(npm, args, { cwd: root, stdio: 'inherit' });
  if (r.status !== 0) {
    console.error(`causal-build: ${what} failed (exit ${r.status ?? r.signal})`);
    process.exit(1);
  }
  console.log(`causal-build: ${what} in ${((Date.now() - started) / 1000).toFixed(1)} s`);
}

// No copyleft package in the build, even a build tool (S179): the lockfile's licences, checked before building.
const lock = JSON.parse(readFileSync(join(root, 'package-lock.json'), 'utf8'));
const copyleft = Object.entries(lock.packages ?? {})
  .filter(([path, p]) => path.includes('node_modules/') && /\b(A|L)?GPL\b|\bEUPL\b|\bMPL\b|\bCDDL\b/i.test(p.license ?? ''))
  .map(([path, p]) => `${path.replace(/^.*node_modules\//, '')} (${p.license})`);
if (copyleft.length > 0) {
  console.error(`causal-build: copyleft packages in the build: ${copyleft.join(', ')}`);
  process.exit(1);
}

for (const name of order) run(['run', 'build', '-w', name], `${name} build`);

// The notices for third-party code a bundle carries, as upstream writes them at release (its script runs on Node).
const notices = spawnSync(process.execPath, [join(root, 'scripts/generate-third-party-notices.mjs')], { cwd: root, stdio: 'inherit' });
if (notices.status !== 0) {
  console.error('causal-build: the third-party notices failed');
  process.exit(1);
}

const packs = join(root, 'packs');
rmSync(packs, { recursive: true, force: true });
mkdirSync(packs);
for (const name of order) run(['pack', '-w', name, '--pack-destination', packs, '--silent'], `${name} pack`);
console.log(`causal-build: packed ${readdirSync(packs).join(', ')}`);
