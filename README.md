# Causal Companion

An open-source desktop agent that runs only on local open-weights models, and gets its edge from a causal
knowledge graph and a Codex of living pages. All of its logic is Rust, in one Tauri app; the window is React
with no logic in it.

**Status:** early build. The specification (goals, ADRs, product pages and the backlog of stories S001 to S121)
lives in the Causal Companion wiki, the `docs/` folder of the `PROD_Causal_AI_Harness` repo.

## Layout

```text
apps/desktop   the Tauri app: the composition root, window, keychain, native dialogs, updater
apps/cli       the headless `harness` command, on the same crates
apps/ui        React and TypeScript: views only, bindings generated from crates/ipc
crates/*       the domain-blind core, one crate per concern; each boundary has one owner
modules/       domain packs as data
xtask/         the gate's own checks
```

## The gate

```sh
cargo xtask gate
```

Runs, in order, and stops at the first failure: format, Clippy with warnings denied, dependency owners and
licences, domain-blindness and the source rules, the tests, and the window's checks. The rules it enforces are
on the wiki's Code layout page: only `egress` opens a socket, only `sandbox` starts a process, only `store`
names SQLite, and `core` does no I/O.

## Licence

Apache-2.0. See [LICENSE](LICENSE).
