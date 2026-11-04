//! Word: writing a draft as a `.docx` with citation anchors, reading the anchors back, and updating a
//! file as tracked changes.

mod read;
mod update;
mod write;
mod xml;

pub use read::read_anchors;
pub use update::{ParagraphTarget, Revision, replace_paragraph_tracked};
pub use write::write_docx;
