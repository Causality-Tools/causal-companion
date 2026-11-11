//! MCP servers, the skills loader, the progressive catalogue and pinned sources.
//!
//! Built so far (S074, S075): an add-on from a pinned source ([`Source`]), read without running it
//! ([`inspect`]) so everything it holds is shown first, and installed by copy ([`install`]). An MCP
//! server's tools at least class (b), raised and never lowered by its hints ([`class_of`]), and what a
//! call returns validated and capped before the core triages it ([`validate_result`]); a server is
//! installed but off until it can run in the add-on sandbox ([`McpServer::start`], S075).
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Tools/Extensions.md.

mod archive;
mod error;
mod frontmatter;
mod inspect;
mod install;
mod mcp;
mod source;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_mcp;
mod tree;

pub use archive::{MAX_ARCHIVE, sha256};
pub use error::ExtensionError;
pub use inspect::{Inspection, Kind, MCP_MANIFEST, SKILL_FILE, ToolView, inspect};
pub use install::{Approval, Record, Staged, install, installed, stage, stage_local};
pub use mcp::{Annotations, McpServer, McpTool, Running, class_of, listed_tools, validate_result};
pub use source::{ArchiveAt, Source};
pub use tree::{MAX_BYTES, MAX_FILES};
