//! MCP servers, the skills loader, the progressive catalogue and pinned sources.
//!
//! Built so far (S074, S075): an add-on from a pinned source ([`Source`]), read without running it
//! ([`inspect`]) so everything it holds is shown first, and installed by copy ([`install`]). An MCP
//! server's tools at least class (b), raised and never lowered by its hints ([`class_of`]), and what a
//! call returns validated and capped before the core triages it ([`validate_result`]); a server is
//! installed but off until it can run in the add-on sandbox ([`McpServer::start`], S075). Each tool's
//! definition pinned by its hash at install, a server's list compared with the pins so a changed tool
//! is off with its diff ([`McpServer::listed`]), and a change approved by its hash ([`approve_change`],
//! S076). A skill read with the fields the loader honours, recorded with a description of at most 60
//! characters for the catalogue, its body loaded only on use, its scripts tools at class (b) off until
//! they can run, and checked as `harness check-skill` checks it, every problem at once ([`Skill`],
//! [`check_skill`], S077). The progressive catalogue of the add-on tools and skills switched on for a
//! project, reached through three fixed meta-tools, its definitions listed below its switch and found
//! by BM25 past it, a call through `call` asking by its tool's class ([`Catalogue`], S078).
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Tools/Extensions.md.

mod archive;
mod catalogue;
mod error;
mod frontmatter;
mod inspect;
mod install;
mod mcp;
mod pins;
mod skill;
mod source;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_catalogue;
#[cfg(test)]
mod tests_mcp;
#[cfg(test)]
mod tests_pins;
#[cfg(test)]
mod tests_skill;
mod tree;

pub use archive::{MAX_ARCHIVE, sha256};
pub use catalogue::{CHARS_A_TOKEN, Catalogue, CatalogueOffer, DISCOVERY_PERCENT, Found};
pub use error::ExtensionError;
pub use inspect::{Inspection, Kind, MCP_MANIFEST, SKILL_FILE, ToolView, inspect};
pub use install::{
    Approval, Record, Staged, install, installed, installed_one, stage, stage_local,
};
pub use mcp::{Annotations, McpServer, McpTool, Running, class_of, listed_tools, validate_result};
pub use pins::{
    Listing, ToolReview, ToolState, approve_change, approve_listed, compare, definition_hash, diff,
};
pub use skill::{
    CATALOGUE_CHARS, HONOURED, NOT_HONOURED, Skill, SkillCheck, SkillFields, SkillRecord,
    SkillView, check_skill, short_offer,
};
pub use source::{ArchiveAt, Source};
pub use tree::{MAX_BYTES, MAX_FILES};
