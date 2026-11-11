//! MCP servers, the skills loader, the progressive catalogue and pinned sources.
//!
//! Built so far (S074): an add-on from a pinned source ([`Source`]), read without running it
//! ([`inspect`]) so everything it holds is shown first, and installed by copy ([`install`]).
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Tools/Extensions.md.

mod archive;
mod error;
mod frontmatter;
mod inspect;
mod install;
mod source;
#[cfg(test)]
mod tests;
mod tree;

pub use archive::{MAX_ARCHIVE, sha256};
pub use error::ExtensionError;
pub use inspect::{Inspection, Kind, MCP_MANIFEST, SKILL_FILE, ToolView, inspect};
pub use install::{Approval, Record, Staged, install, installed, stage, stage_local};
pub use source::{ArchiveAt, Source};
pub use tree::{MAX_BYTES, MAX_FILES};
