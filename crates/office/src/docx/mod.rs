//! Word: writing a draft as a `.docx` with citation anchors, reading the anchors back, and updating a
//! file as tracked changes.

mod markup;
mod package;
mod read;
mod template;
mod update;
mod write;
mod xml;

pub use markup::{Markup, MarkupItem, MarkupKind, docx_text, read_markup};
pub use read::read_anchors;
pub use update::{Explanation, ParagraphTarget, Revision, replace_paragraph_tracked};
pub use write::{Written, write_docx, write_docx_reporting};
