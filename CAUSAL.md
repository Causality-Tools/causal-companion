# eigenpal-base: Causal Companion's fork of eigenpal's docx-editor open core

This repository holds the Word editor that Causal Companion's window uses: the Apache-2.0 open-core packages of
[eigenpal's docx-editor](https://github.com/eigenpal/docx-editor), built from source with Node and npm alone, and
what the app needs that the open core lacks. Decided in Causal Companion's ADR 0087.

- **What is here**: `packages/core`, `packages/react`, `packages/fonts` and `packages/i18n`, with upstream's root
  `scripts/`, configs and `LICENSE`. Nothing under the EigenPal Pro Evaluation License (`packages/pro`,
  `packages/editor-api`, `packages/docx-to-pdf`, `packages/telemetry`) is held, in any commit.
- **Branches**: `vendor` holds upstream's tree as released, one commit per release imported (now `v2.36.0`, upstream
  commit `86869eedede5b793c910be804db6280b036b0b50`). `causal` is ours: it starts from `vendor`, and every change
  of ours is a commit on it.
- **Building**: `npm ci && npm run build`. It builds the four packages in upstream's order with tsup, writes their
  third-party notices with upstream's own script, and packs them into `packs/`, the tarballs the app installs. The
  build is deterministic: the same source gives the same tarballs, byte for byte, so the app's lockfile pins them.
- **Taking a new upstream release**: import its tree onto `vendor` (the same paths, nothing from the Pro packages),
  merge `vendor` into `causal`, build, and run Causal Companion's editor spikes (S4 and S173) before the app uses it.

## Licence

Apache-2.0, as upstream (`LICENSE`, and each package's `LICENSE`, `licenses/` and `THIRD_PARTY_NOTICES.md`). The
fonts keep their own licences in `packages/fonts/licenses/`.

## What we changed (Apache-2.0, section 4)

Files of upstream's that `causal` changes, each change also marked in the file where the format allows a comment:

| File | Change | Why |
|---|---|---|
| `packages/react/package.json`, `packages/fonts/package.json` | The dev dependency on `@docx-editor.dev/core` is `2.36.0`, not `workspace:*` | npm has no `workspace:` protocol; npm workspaces link the local package by version |
| `packages/core/tsconfig.json`, `packages/react/tsconfig.json`, `packages/fonts/tsconfig.json`, `packages/i18n/tsconfig.json` | `"types": ["node"]`, not `["bun"]` | The declarations are built with Node; no shipped source uses bun |

Files that are ours alone: `CAUSAL.md`, `package.json`, `package-lock.json`, `.npmrc`, `.gitignore` and
`scripts/causal-build.mjs`.
