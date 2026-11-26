# eigenpal-base: Causal Companion's fork of eigenpal's docx-editor open core

This folder of Causal Companion's repository holds the Word editor that the window uses: the Apache-2.0 open-core
packages of [eigenpal's docx-editor](https://github.com/eigenpal/docx-editor), built from source with Node and npm
alone, and what the app needs that the open core lacks. Decided in Causal Companion's ADR 0087; held here, not as a
submodule, since ADR 0118.

- **What is here**: `packages/core`, `packages/react`, `packages/fonts` and `packages/i18n`, with upstream's root
  `scripts/`, configs and `LICENSE`. Nothing under the EigenPal Pro Evaluation License is held: not its packages
  (`packages/pro`, `packages/editor-api`, `packages/docx-to-pdf`, `packages/telemetry`), and not the one script of
  upstream's root that is under it, `scripts/compare-corpus/scorecard.ts`, which is deleted. The gate fails on any
  file here whose header names that licence.
- **History**: imported from upstream's tree as released, `v2.36.0` (upstream commit
  `86869eedede5b793c910be804db6280b036b0b50`). Comparing this folder with that tag shows all we changed; the table
  below lists it. A story that changes the editor is one commit of Causal Companion's, like any other.
- **Testing our changes**: `npm test` bundles each `packages/*/causal-tests/*.test.ts` (or `.test.tsx`) with esbuild and
  runs it with Node's test runner in happy-dom, as upstream's bun tests run the editor. Upstream's own tests stay as
  they are, under `src`.
- **Reviewing tracked changes**: upstream's open core holds the review engine and switches it on only for a review
  module, which it ships in its Pro package. Ours are `createCausalReviewModule` (core) and `ReviewRail` (react), under
  each package's `src/causal/`, written from the open core's contracts alone (S178). The rail tells its host whose
  changes are pending and how many cannot be decided here (one with no author, one a content control kept when asked).
- **Building**: `npm ci && npm run build`. It builds the four packages in upstream's order with tsup, writes their
  third-party notices with upstream's own script, and packs them into `packs/`, the tarballs the app installs. The
  build is deterministic: the same source gives the same tarballs, byte for byte, so the app's lockfile pins them.
- **Taking a new upstream release**: save our changes as a patch, against upstream's `v2.36.0` tree with
  `scripts/compare-corpus/scorecard.ts` taken out. Replace the folder with the new release's open-core tree, at the
  same paths, with nothing from the Pro packages and no file whose header names the Pro licence, and apply the patch,
  resolving what no longer fits. Update the release and commit named above, build, take the build into the
  window (`npm run editor:take`), and run Causal Companion's editor spikes (S4 and S173) before the app uses it.

## Licence

Apache-2.0, as upstream (`LICENSE`, and each package's `LICENSE`, `licenses/` and `THIRD_PARTY_NOTICES.md`). The
fonts keep their own licences in `packages/fonts/licenses/`.

## What we changed (Apache-2.0, section 4)

Files of upstream's that `causal` changes, each change also marked in the file where the format allows a comment:

| File | Change | Why |
|---|---|---|
| `packages/react/package.json`, `packages/fonts/package.json` | The dev dependency on `@docx-editor.dev/core` is `2.36.0`, not `workspace:*` | npm has no `workspace:` protocol; npm workspaces link the local package by version |
| `packages/core/tsconfig.json`, `packages/react/tsconfig.json`, `packages/fonts/tsconfig.json`, `packages/i18n/tsconfig.json` | `"types": ["node"]`, not `["bun"]` | The declarations are built with Node; no shipped source uses bun |
| `packages/core/src/editor/editor-history-groups.ts` | A plain-text paste (`paste` without HTML, `pasteWithoutFormatting`) and `insertBookmark` join a history group | An answer put in at the cursor with its claims' anchors is one undo step and one redo (S176) |
| `packages/core/src/contracts/editor-bookmarks.ts`, `packages/core/src/editor/surface-bookmarks.ts`, `packages/core/src/editor/docx-editor-bookmarks.ts` | `insertBookmark` takes `hidden: true`, then requires a name starting with an underscore; without it the name starts with a letter, as before, and the Bookmark dialog still refuses an underscore | The app's anchors are hidden bookmarks (`_cc_<n>`), named by the app directly (S176) |
| `packages/core/src/store/store/text-match.ts` | The longest search is 4096 characters, not 256 | A claim the app anchored is found by its whole text, which can run to a paragraph (S176) |
| `packages/core/src/contracts/document.ts`, `packages/core/src/editor/docx-editor-derive.ts` | The paragraphs query gives each paragraph's `blockId` | A host maps the selection's paraId to the block ids the outline, a match and a selection use, to find the section under the cursor (S166) |
| `scripts/build-declarations.mjs`, `scripts/build-core-declarations.mjs` | The declarations are TypeScript's own, shipped as a tree under `dist/types` with a file per entry pointing into it (`scripts/causal-declarations.mjs`, ours), not bundled by `rollup-plugin-dts` (LGPL-3.0-only), which is no longer installed; the build refuses any copyleft package in the lockfile | No copyleft tool in the editor's supply chain (S179). A package's declarations may import a sibling `@docx-editor.dev` package it only has as a dev dependency (fonts imports core's types), which upstream inlined |
| `packages/core/src/contracts/editor-events.ts`, `packages/core/src/contracts/editor.ts`, `packages/core/src/editor/editor-events.ts`, `packages/core/src/editor/clipboard-paste-router.ts`, `packages/core/src/editor/surface-clipboard-ops.ts`, `packages/core/src/editor/paginated-surface.ts`, `packages/core/src/editor/surface-runtime-options.ts`, `packages/core/src/editor/docx-editor.ts` | A `pastedPlain` event, with why (`not-here`, `too-large`, `unreadable`, `refused`), when a paste that carried formatting comes in as plain text; never for one asked plain | The host says so to the person (S180) |
| `packages/core/src/editor/clipboard-html-read.ts`, `packages/core/src/editor/clipboard-html-equations.ts` | Pasted HTML is parsed through one named Trusted Types policy, `docx-editor-paste` (`src/editor/trusted-html.ts`, ours), passing it unchanged into the inert parse | A window that requires Trusted Types (Causal Companion's) refused the parse, so a person's formatted paste came in plain (S177) |
| `packages/core/src/store/package/ooxml-edit.ts`, `packages/core/src/store/store/content-lock-policy.ts`, `packages/core/src/store/store/tree-store.ts`, `packages/core/src/store/store/tree-op-rejection.ts`, `packages/core/src/automation/diagnostics.ts`, `packages/core/src/editor/command-protection.ts`, `packages/core/src/editor/diagnostic-codes.ts`, `packages/core/src/contracts/editor-events.ts`, `packages/core/src/editor/editor-events.ts`, `packages/core/src/editor/docx-editor.ts` | `contentLockPolicy.ownTrackedAuthors` names the person's own tracked authors; with it, a write that would change what anyone else's tracked insertion or deletion holds (its letters, a tab, a break, a picture, a note's mark, a field) is refused where the store commits (`their-tracked-text`, nothing written), `can` and a refused command say why, and a `theirTrackedText` event is sent once for each refused edit (`src/store/store/their-tracked-text.ts` and `src/editor/their-tracked-text.ts`, ours). Formatting inside their change, a comment or a bookmark on it and text at either edge of it pass; without the option, upstream's behaviour | An edit inside another party's tracked change was written into it, under their name; the host says it is theirs and offers Word (S090) |
| `packages/core/src/store/store/tree-store.ts`, `packages/core/src/store/package/ooxml-edit.ts`, `packages/core/src/editor/docx-editor-review-commands.ts` | Under `ownTrackedAuthors`, the person's own accept or reject of a change (one, or all) commits inside `decidingTrackedChanges`, which names whose changes it decides: those may go, whole or a piece (a change left in pieces is decided piece by piece), and nobody else's is changed, so the person's own strike of their words is not accepted while their change is pending, and a third author's change goes only whole, with the change around it; and a change of theirs may lie in pieces with only the person's own tracked changes between them, which is how suggesting mode writes an edit inside it (`src/store/store/their-tracked-text.ts` and `src/editor/their-tracked-text.ts`, ours, hold both rules; in suggesting mode the command's own early refusal stands aside for the store's) | S090 refused every write that touched their tracked change, a decision on it included; with our review module the person decides their changes here, and an edit inside one is the person's own change beside it (S178) |
| `packages/core/src/index.ts`, `packages/react/src/index.ts` | Export `createCausalReviewModule`, `CAUSAL_REVIEW_MODULE_ID` and `THEIR_TRACKED_TEXT_REASON`; `ReviewRail` with its words and types | The host registers our review module and mounts our rail (S178) |

Files that are ours alone: `CAUSAL.md`, `package.json`, `package-lock.json`, `.npmrc`, `.gitignore`,
`scripts/causal-build.mjs`, `scripts/causal-test.mjs`, `scripts/causal-declarations.mjs`, `packages/core/src/editor/trusted-html.ts`,
`packages/core/src/store/store/their-tracked-text.ts`, `packages/core/src/editor/their-tracked-text.ts`,
`packages/core/src/causal/review-module.ts`, `packages/react/src/causal/ReviewRail.tsx` and `packages/*/causal-tests/`.
