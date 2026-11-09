// Causal Companion's declaration step for the fork (ADR 0087, S179); this file is ours.
//
// Upstream bundles TypeScript 7's per-file declarations into one file per entry with rollup-plugin-dts, which is
// LGPL-3.0-only. This ships TypeScript's own declarations as it emits them instead, one file per source under
// `dist/types`, with a small file per published entry that re-exports from the tree, so no copyleft tool is in the
// build. Each source keeps exactly one declaration, so a class is the same type whichever entry names it.
//
// What the bundler did on the way is done here: a relative import that names a `.ts` source names its emitted
// declaration instead (`.js`, which TypeScript resolves to the `.d.ts` beside it); a JSON module the declarations
// import gets a declaration of its type; and an import a consumer could not resolve stops the build, naming it.
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { isBuiltin } from 'node:module';
import { dirname, join, relative, resolve, sep } from 'node:path';

const DECLARATION = /\.d\.[cm]?ts$/;
// An import or export statement's specifier (its brace list may run over lines), or an `import("…")` type.
const SPECIFIER = /((?:^|\n)[ \t]*(?:import|export)\b[^;'"]*?\bfrom\s*|\bimport\(\s*)(['"])([^'"\n]+)\2/g;

function walk(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    return entry.isDirectory() ? walk(path) : DECLARATION.test(entry.name) ? [path] : [];
  });
}

const posix = (path) => path.split(sep).join('/');
const asSpecifier = (path) => (path.startsWith('.') ? path : `./${path}`);
const packageOf = (specifier) =>
  specifier.startsWith('@') ? specifier.split('/').slice(0, 2).join('/') : specifier.split('/')[0];

/**
 * Writes the declaration tree and the entries' declaration files into `dist`.
 *
 * @param {{
 *   emitRoot: string,          // where TypeScript emitted the declarations
 *   sourceRoot: string,        // the source directory the emit mirrors
 *   dist: string,
 *   entries: { name: string, emitted: string }[],
 *   extensions: string[],      // `.d.ts` first, then `.d.cts` or `.d.mts` where the package ships one
 *   manifest: Record<string, any>,
 *   jsonType?: (value: unknown) => string,
 * }} options
 */
export function writeDeclarationTree({ emitRoot, sourceRoot, dist, entries, extensions, manifest, jsonType }) {
  const types = join(dist, 'types');
  rmSync(types, { recursive: true, force: true });
  // A consumer resolves a bare import only to the package itself, a dependency, a peer dependency, a sibling
  // package of the editor's (installed beside it), or a built-in.
  const reachable = new Set([
    manifest.name,
    ...Object.keys(manifest.dependencies ?? {}),
    ...Object.keys(manifest.peerDependencies ?? {}),
    ...Object.keys(manifest.devDependencies ?? {}).filter((name) => name.startsWith('@docx-editor.dev/')),
  ]);
  const problems = [];
  for (const file of walk(emitRoot)) {
    const rel = relative(emitRoot, file);
    const out = join(types, rel);
    let text = readFileSync(file, 'utf8').replace(SPECIFIER, (whole, lead, quote, specifier) => {
      if (!specifier.startsWith('.')) {
        const name = packageOf(specifier);
        if (!reachable.has(name) && !isBuiltin(specifier) && !specifier.startsWith('node:'))
          problems.push(`${posix(rel)} imports ${specifier}, which a consumer of ${manifest.name} cannot resolve`);
        return whole;
      }
      if (specifier.endsWith('.json')) {
        const json = resolve(sourceRoot, dirname(rel), specifier);
        if (!jsonType || !existsSync(json) || relative(sourceRoot, json).startsWith('..')) {
          problems.push(`${posix(rel)} imports ${specifier}, which has no declaration in the package`);
          return whole;
        }
        const declared = resolve(dirname(out), `${specifier}.d.ts`);
        mkdirSync(dirname(declared), { recursive: true });
        writeFileSync(
          declared,
          `declare const value: ${jsonType(JSON.parse(readFileSync(json, 'utf8')))};\nexport default value;\n`
        );
        return `${lead}${quote}${specifier}.js${quote}`;
      }
      const js = specifier.replace(/\.tsx?$/, '.js').replace(/\.mts$/, '.mjs').replace(/\.cts$/, '.cjs');
      return `${lead}${quote}${js}${quote}`;
    });
    if (!text.endsWith('\n')) text += '\n';
    mkdirSync(dirname(out), { recursive: true });
    writeFileSync(out, text);
  }
  if (problems.length > 0) throw new Error(`Declarations of ${manifest.name}:\n  ${problems.join('\n  ')}`);

  for (const { name, emitted } of entries) {
    if (!existsSync(emitted)) throw new Error(`No declarations written for ${name} in ${manifest.name}.`);
    const target = join(types, relative(emitRoot, emitted)).replace(/\.d\.([cm]?)ts$/, '.$1js');
    const own = readFileSync(emitted, 'utf8');
    const hasDefault = /\bexport\s+default\b|\bas\s+default\b/.test(own);
    for (const extension of extensions) {
      const file = join(dist, `${name}${extension}`);
      const from = asSpecifier(posix(relative(dirname(file), target)));
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(
        file,
        `export * from '${from}';\n${hasDefault ? `export { default } from '${from}';\n` : ''}`
      );
    }
  }
}
