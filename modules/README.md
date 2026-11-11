# Modules

Domain packs as data: manifests, prompts, skills, walk recipes and Reference prose. Every domain word lives here,
never in `crates/`; the gate's domain-blindness scan enforces it. Specified on the wiki: Product/Tools/Modules-and-Manifest.md.

Each module is a folder holding its manifest, `module.json`, and the files it names. The manifest's types are in
`crates/sdk`; `module.schema.json` here is generated from them (`UPDATE_SCHEMA=1 cargo test -p cc-sdk`), so an
editor checks a manifest as it is typed. Check a module's folder with the validator the app loads it through:
`harness check-module modules/<folder>`. A module it refuses never loads, and Settings, under Add-ons, says why.
