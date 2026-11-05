//! PowerPoint: writing a deck in its own template with citation anchors, and reading the anchors back.

mod parts;
mod read;
mod template;
mod write;

pub use read::read_deck_anchors;
pub use write::{write_pptx, write_pptx_reporting};
