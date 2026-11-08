//! Word: writing a draft as a `.docx` with citation anchors, reading the anchors back, and updating a
//! file as tracked changes.

mod markup;
pub(crate) mod package;
pub(crate) mod read;
mod structure;
mod template;
mod update;
pub(crate) mod write;
pub(crate) mod xml;

pub use markup::{
    Markup, MarkupItem, MarkupKind, ParagraphSpan, docx_text, office_date, read_markup,
};
pub use read::{AnchoredClaim, read_anchored_claims, read_anchors};
pub use update::{Explanation, ParagraphTarget, Revision, replace_paragraph_tracked};
pub use write::{Written, write_docx, write_docx_reporting};
