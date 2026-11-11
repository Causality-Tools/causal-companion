//! The module manifest (serde and JSON Schema), its validator and test kit.
//!
//! A module ships one manifest, `module.json`, read by serde into [`Manifest`] with unknown fields
//! refused; the JSON Schema an author's editor checks against is generated from the same types
//! ([`schema_text`]). [`validate`] is the one check, run twice: by the app as it loads a module, and by
//! the author as `harness check-module <dir>`. It reports every problem at once, each naming its field.
//! A tier B module's code implements [`TierB`] over a typed [`View`], and its tests run
//! [`testkit::conformance`] (S117).
//! This crate names no module and no domain, calls no model and touches no storage; the base types an
//! overlay may refine are handed in ([`Base`]).
//!
//! Specified on the Causal Companion wiki: Product/Tools/Modules-and-Manifest.md.

mod code;
mod manifest;
mod validate;

pub use code::{BuiltIn, Finding, Link, Thing, TierB, View, accept, fits, run_checks, testkit};
pub use manifest::{
    Angle, Attribute, Capability, Check, CheckTemplate, Code, DocumentType, EdgeExample, Ends,
    Extraction, Field, FieldKind, Floor, MANIFEST_FILE, Manifest, Overlay, Reference, Section,
    Server, Source, SourcesShowAs, Tier, Tool, is_file,
};
pub use validate::{
    Base, Folder, PROMPT_CAP, Problem, REFERENCE_CAP, SCHEMA_FILE, check_dir, schema, schema_text,
    validate,
};

#[cfg(test)]
mod tests;
