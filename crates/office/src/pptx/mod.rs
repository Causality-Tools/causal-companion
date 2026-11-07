//! PowerPoint: writing a deck in its own template with citation anchors, reading the anchors back, and
//! reading a deck's slides as text, as a source.

mod parts;
mod read;
mod template;
mod text;
mod write;

pub use read::read_deck_anchors;
pub use text::{SlideText, deck_text};
pub use write::{write_pptx, write_pptx_reporting};
