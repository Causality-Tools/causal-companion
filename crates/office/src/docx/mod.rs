//! Word: writing a draft as a `.docx` with citation anchors, and reading the anchors back.

mod read;
mod write;
mod xml;

pub use read::read_anchors;
pub use write::write_docx;
