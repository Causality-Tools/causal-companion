# ts_runtime: Causal Companion's patched copy of tailscale-rs's runtime

This folder holds `ts_runtime` 0.6.1, the runtime crate of [tailscale-rs](https://github.com/tailscale/tailscale-rs),
as published to crates.io, with one fix. The workspace builds it in place of the published crate through
`[patch.crates-io]` in the root `Cargo.toml`; it is under `tailscale` 0.6.1, which the app's own tailnet connection
uses (cc-egress, S130). Patched for S347. Upstream's licence, BSD-3-Clause, is kept in `LICENSE`.

- **The fault**: a derp runner whose region actor had stopped spun a whole core for as long as the app ran. Each
  region's actor (`Uniderp`) holds a `watch::Sender` for whether it is the home derp, and links a task (`Task`) that
  runs the region's `Runner`. When the actor stopped normally (its region dropped from the derp map, say), kameo's
  default kept the linked task running, so the runner went on with the sender gone. Its wait then looped on
  `changed()`, which fails at once on a closed channel, and never yielded. Seen in the development app on
  3 December 2026, after a wake from sleep, on the tailnet thread.
- **Upstream**: the same code is in 0.7.1 and on `main` as of 4 December 2026. To be reported upstream.
- **What changed**, each marked `Causal Companion (S347)` in the code:

| File | Change |
| --- | --- |
| `src/task.rs` | `Task` overrides `on_link_died`: it stops when the actor it is linked to stops, for any reason |
| `src/multiderp/uniderp.rs` | The runner's wait (`home_or_next`) ends with `Woken::Gone` when the home derp sender has gone, `run_transport` ends on the same, and `run` then stops the runner, logging it at debug |
| `Cargo.toml` | A comment header, and the dev-dependencies the crate's own tests use (`chrono`, `proptest`, `ts_capabilityversion`), which the published manifest leaves out |

- **Testing**: `cargo test --lib` in this folder. It builds on its own, with the `Cargo.lock` it was published with,
  into `target/` here (ignored), since the workspace leaves `third_party` out and so does not resolve its
  dev-dependencies. The gate runs it. Our tests are `task::test::graceful_parent_stop_stops_linked_task` and
  `multiderp::uniderp::s347`.
- **Taking a new upstream release**: if the release fixes the fault, drop this folder and the `[patch.crates-io]`
  entry. Otherwise replace `src/` and the manifest with the new release's, apply the changes above again, and run
  the tests here and the egress crate's.
