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
//! The person's own angles and document types are entries of their libraries, each with its own file,
//! schema and validator in the same pattern ([`validate_angle`], [`validate_document_type`], S121).
//!
//! Specified on the Causal Companion wiki: Product/Tools/Modules-and-Manifest.md and
//! Product/Extending/README.md.

mod code;
mod entries;
mod manifest;
mod validate;

pub use code::{BuiltIn, Finding, Link, Thing, TierB, View, accept, fits, run_checks, testkit};
pub use entries::{
    ANGLE_FILE, ANGLE_SCHEMA_FILE, ANGLE_TEXT_CAP, AngleEntry, CORE_FIELDS, DOCUMENT_TYPE_FILE,
    DOCUMENT_TYPE_SCHEMA_FILE, DocumentTypeEntry, Marking, TypeLevel, VOICE_CAP, angle_schema_text,
    check_document_type_dir, document_type_schema_text, validate_angle, validate_document_type,
};
pub use manifest::{
    Angle, Attribute, Capability, Check, CheckTemplate, Code, DocumentType, EdgeExample, Ends,
    Extraction, Field, FieldKind, MANIFEST_FILE, Manifest, Overlay, Reference, Section, Server,
    Source, SourcesShowAs, Tier, Tool, is_file,
};
pub use validate::{
    Base, EndsMeet, Folder, PROMPT_CAP, Problem, REFERENCE_CAP, SCHEMA_FILE, check_dir, schema,
    schema_text, validate,
};

#[cfg(test)]
mod entries_tests;
#[cfg(test)]
mod tests;
