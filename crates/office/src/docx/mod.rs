//! Word: writing a draft as a `.docx` with citation anchors, reading the anchors back, and updating a
//! file as tracked changes, of its text or of its formatting.

mod anchor;
mod fill;
mod format;
mod markup;
pub(crate) mod package;
pub(crate) mod read;
mod slots;
mod structure;
mod template;
mod update;
pub(crate) mod write;
pub(crate) mod xml;

pub use anchor::{AnchorsMapped, InsertPlan, NewAnchor, body_style, map_new_anchors, plan_insert};
pub use fill::{Filled, SlotAnswer, fill_slots};
pub use format::{Formatted, Formatting, format_paragraph_tracked};
pub use markup::{
    Markup, MarkupItem, MarkupKind, ParagraphSpan, docx_text, office_date, read_markup,
};
pub use read::{AnchoredClaim, read_anchored_claims, read_anchors};
pub use slots::{
    Block, Reading, Slot, SlotKind, Slots, asks_by_rules, find_slots, find_slots_with,
    is_placeholder, read_blocks_of, stated_limit,
};
pub use update::{Explanation, ParagraphTarget, Revision, replace_paragraph_tracked};
pub use write::{Written, write_docx, write_docx_reporting};
