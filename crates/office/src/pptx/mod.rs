//! PowerPoint: writing a deck in its own template with citation anchors, updating an existing deck in
//! its own layouts, reading the anchors back, reading a deck's slides as text, as a source, and reading
//! them for the app to show: each slide's text, pictures, notes and sources.

mod parts;
mod read;
mod template;
mod text;
mod update;
mod view;
mod write;

pub use read::read_deck_anchors;
pub use text::{SlideText, deck_text};
pub use update::{DeckUpdate, DeckUpdated, ShapeChange, ShapeTarget, SlideAdd, update_pptx};
pub use view::{DeckSlide, SlideClaim, SlidePicture, deck_view};
pub use write::{write_pptx, write_pptx_reporting};

/// A deck's failure in a deck's words: the package's shared readers and writer name a Word document.
fn in_deck_words(e: crate::OfficeError) -> crate::OfficeError {
    use crate::OfficeError;
    match e {
        OfficeError::Damaged { part } => OfficeError::DeckDamaged { part },
        OfficeError::NotWritten { part } => OfficeError::DeckNotWritten { part },
        e => e,
    }
}
