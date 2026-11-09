#!/usr/bin/env node
// Causal Companion's own tests of the fork (ADR 0087), run with Node alone: each `packages/*/causal-tests/*.test.ts`
// is bundled from source by esbuild (TypeScript, the package's tsconfig paths, JSON imports) and run by Node's test
// runner in happy-dom, as upstream's bun tests run the editor. Upstream's own tests stay under `src/**/__tests__`.
//
//   npm test
//
// This file is ours.
import { spawnSync } from 'node:child_process';
import { existsSync, readdirSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { build } from 'esbuild';

const root = resolve(import.meta.dirname, '..');

const groups = readdirSync(join(root, 'packages'))
  .map((pkg) => ({ pkg, dir: join(root, 'packages', pkg, 'causal-tests') }))
  .filter(({ dir }) => existsSync(dir));
const built = [];
for (const { pkg, dir } of groups) {
  const tests = readdirSync(dir).filter((f) => f.endsWith('.test.ts'));
  if (tests.length === 0) continue;
  // Bundled beside the package, so Node finds the package's own dependencies first, as the package would.
  const out = join(root, 'packages', pkg, '.causal-test');
  rmSync(out, { recursive: true, force: true });
  await build({
    entryPoints: tests.map((f) => join(dir, f)),
    outdir: out,
    outExtension: { '.js': '.mjs' },
    bundle: true,
    platform: 'node',
    format: 'esm',
    target: 'node22',
    tsconfig: join(root, 'packages', pkg, 'tsconfig.json'),
    // npm packages stay external, loaded from node_modules; the editor's own `@docx-editor.dev/*` imports map to
    // source through the tsconfig paths, which esbuild applies first.
    packages: 'external',
    loader: { '.css': 'empty', '.wasm': 'empty', '.ttf': 'empty', '.woff': 'empty', '.woff2': 'empty' },
    logLevel: 'warning',
  });
  built.push(...tests.map((f) => join(out, f.replace(/\.ts$/, '.mjs'))));
}
if (built.length === 0) {
  console.log('causal-test: no tests');
  process.exit(0);
}
const r = spawnSync(process.execPath, ['--test', ...built], { cwd: root, stdio: 'inherit' });
process.exit(r.status ?? 1);
