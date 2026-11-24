# Modules

Domain packs as data: manifests, prompts, skills, walk recipes and Reference prose. Every domain word lives here,
never in `crates/`; the gate's domain-blindness scan enforces it. Specified on the wiki: Product/Tools/Modules-and-Manifest.md.

Each module is a folder holding its manifest, `module.json`, and the files it names. The manifest's types are in
`crates/sdk`; `module.schema.json` here is generated from them (`UPDATE_SCHEMA=1 cargo test -p cc-sdk`), so an
editor checks a manifest as it is typed. Check a module's folder with the validator the app loads it through:
`harness check-module modules/<folder>`. A module it refuses never loads, and Settings, under Add-ons, says why.
A file a document type names, its summary or its template, that cannot be read when the module loads refuses the
module, and Add-ons names the file.
A kind of link may name the base link it refines, and is then held to that base's ends as well as its own (S310); an end
of its own that cannot meet its base's could join nothing, so the validator refuses it.

The three tiers (S117). A tier D module is data: one carried here is built into the app, and a person's own is a
folder in the data folder's `modules/`, read again at every call, so adding, changing or removing one needs no
restart. A tier B module adds a Rust crate in its own folder here (a `Cargo.toml` beside `module.json`, listed in
the workspace's members) that depends on `cc-sdk` only and implements its `TierB` trait over a typed view; its
tests run `cc_sdk::testkit::conformance`. Only the composition roots, `apps/desktop` and `apps/cli`, depend on it
and register it under the module's id (`tier_b()` in each); no crate in `crates/` names a module, and the crate
calls no model and touches no storage, socket or process (`cargo xtask scan` and `cargo xtask deps` hold all
three). A tier X module is installed but off, "Can't run on this computer yet", until its server can run in a
proven add-on sandbox.
