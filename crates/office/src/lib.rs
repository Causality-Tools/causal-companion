//! Word and PowerPoint: read, create, update, tracked changes and citation anchors; charts as SVG.
//!
//! These are the types the writer and the anchor reader work over. A [`DocumentDraft`] is what the
//! agent writes: sections of paragraphs, each paragraph a run of [`Span`]s, plain text or a claim with
//! the [`Anchor`] that ties it to its evidence. In Word each claim is wrapped in a hidden bookmark, and a
//! custom XML part maps each anchor to its evidence spans, with the run and the harness's hash. When
//! the file comes back, each anchor is found [`AnchorState::Standing`], [`AnchorState::Edited`] or
//! [`AnchorState::Gone`]. [`DocumentDraft::from_answer`] builds a draft from a checked answer. A
//! [`ChartSpec`] is a chart the agent writes, drawn as SVG by [`render_chart_svg`], each number under
//! its anchor.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Experience/Outputs.md
//! ("Citation anchors", "PDF and charts"), ADR 0058.

use std::collections::BTreeSet;

use cc_catalogue::{Catalogued, Entry};
use serde::{Deserialize, Serialize};

mod answer;
mod chart;
mod deck;
mod docx;
mod pptx;

pub use answer::{ClaimInput, SectionInput};
pub use chart::{
    CHART_WIDTH, ChartDrawn, ChartKind, ChartPoint, ChartSeries, ChartSpec, render_chart_svg,
};
pub use deck::{DeckDraft, SlideDraft};
pub use docx::{
    AnchoredClaim, AnchorsMapped, Block, Explanation, Filled, Formatted, Formatting, InsertPlan,
    Markup, MarkupItem, MarkupKind, NewAnchor, ParagraphSpan, ParagraphTarget, Reading, Revision,
    Slot, SlotAnswer, SlotKind, Slots, Written, asks_by_rules, body_style, docx_text, fill_slots,
    find_slots, find_slots_with, format_paragraph_tracked, is_placeholder, map_new_anchors,
    office_date, plan_insert, read_anchored_claims, read_anchors, read_blocks_of, read_markup,
    replace_paragraph_tracked, stated_limit, write_docx, write_docx_reporting,
};
pub use pptx::{
    DeckSlide, DeckUpdate, DeckUpdated, ShapeChange, ShapeTarget, SlideAdd, SlideClaim,
    SlidePicture, SlideText, deck_text, deck_view, read_deck_anchors, update_pptx, write_pptx,
    write_pptx_reporting,
};

/// A document the agent writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentDraft {
    pub title: String,
    pub sections: Vec<Section>,
    /// The run that wrote it, recorded in the citation map.
    #[serde(default)]
    pub run: Option<String>,
    /// The harness's hash when it was written, recorded in the citation map.
    #[serde(default)]
    pub harness: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub heading: String,
    pub paragraphs: Vec<Paragraph>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paragraph {
    pub spans: Vec<Span>,
}

/// A piece of a paragraph: plain text, or a claim with its own anchor (and so its own bookmark).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Span {
    Plain(String),
    Claim {
        text: String,
        anchor: Anchor,
    },
    /// Text with a look of its own, bold or italic, in a document that carries no claim (S264).
    Styled {
        text: String,
        bold: bool,
        italic: bool,
    },
}

impl Paragraph {
    /// A paragraph of plain text, with no claim in it.
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            spans: vec![Span::Plain(text.into())],
        }
    }

    /// A paragraph that is one claim.
    pub fn claim(text: impl Into<String>, anchor: Anchor) -> Self {
        Self {
            spans: vec![Span::Claim {
                text: text.into(),
                anchor,
            }],
        }
    }

    /// The paragraph's text, its spans joined.
    pub fn text(&self) -> String {
        self.spans
            .iter()
            .map(|s| match s {
                Span::Plain(t) | Span::Claim { text: t, .. } | Span::Styled { text: t, .. } => {
                    t.as_str()
                }
            })
            .collect()
    }

    /// The anchors of the paragraph's claims, in order.
    pub fn anchors(&self) -> impl Iterator<Item = &Anchor> {
        self.spans.iter().filter_map(|s| match s {
            Span::Claim { anchor, .. } => Some(anchor),
            Span::Plain(_) | Span::Styled { .. } => None,
        })
    }
}

/// Ties a claim's text to its evidence. Its id is unique in the document; in Word the map ties it to the
/// hidden bookmark `_cc_<n>` that wraps the claim, so any id can be used, whatever Word allows in a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub id: String,
    pub evidence: Vec<EvidenceRef>,
}

/// One evidence span: the document, the span's character offsets and a hash of its snippet. The map
/// holds no document text beyond the hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRef {
    pub doc: String,
    pub start: u64,
    pub end: u64,
    pub snippet_hash: String,
}

/// What became of an anchor when the file came back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AnchorState {
    /// The anchored text is unchanged: the claim still stands on its evidence.
    Standing { id: String },
    /// The anchored text changed: "edited by you; check the source".
    Edited { id: String },
    /// The anchor was deleted: the claim is no longer tracked.
    Gone { id: String },
}

impl AnchorState {
    pub fn id(&self) -> &str {
        match self {
            AnchorState::Standing { id }
            | AnchorState::Edited { id }
            | AnchorState::Gone { id } => id,
        }
    }
}

impl DocumentDraft {
    /// Every anchor in reading order.
    pub fn anchors(&self) -> impl Iterator<Item = &Anchor> {
        self.sections
            .iter()
            .flat_map(|s| s.paragraphs.iter())
            .flat_map(Paragraph::anchors)
    }

    /// Checks the draft can be written: anchor ids are non-empty and unique, and every anchor cites at
    /// least one span whose end is not before its start.
    pub fn validate(&self) -> Result<(), OfficeError> {
        let mut seen = BTreeSet::new();
        for a in self.anchors() {
            if a.id.trim().is_empty() || !seen.insert(a.id.as_str()) {
                return Err(OfficeError::BadAnchor { id: a.id.clone() });
            }
            if a.evidence.is_empty() || a.evidence.iter().any(|e| e.end < e.start) {
                return Err(OfficeError::BadAnchor { id: a.id.clone() });
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OfficeError {
    #[error("not a Word file")]
    NotAWordFile,
    #[error("the file is damaged: {part}")]
    Damaged { part: String },
    #[error("the template could not be read")]
    TemplateUnreadable,
    #[error("anchor {id} is malformed")]
    BadAnchor { id: String },
    #[error("the file has no anchor map")]
    NoAnchorMap,
    #[error("the template holds macros")]
    TemplateHasMacros,
    #[error("the document could not be put together: {part}")]
    NotWritten { part: String },
    #[error("{target} was not found in the document")]
    ParagraphNotFound { target: String },
    #[error("not a PowerPoint file")]
    NotAPowerPointFile,
    #[error("the template holds embedded controls or programs")]
    TemplateHasActiveContent,
    #[error("the document has no paragraph style named {style}")]
    StyleNotFound {
        style: String,
        /// The document's own paragraph styles, by the names Word shows.
        styles: Vec<String>,
    },
    #[error("{target} already has that formatting")]
    FormattingUnchanged { target: String },
    #[error("the text of {target} is inside tracked changes by {author}")]
    FormattingHeld { target: String, author: String },
    #[error("the deck has no slide {slide}")]
    SlideNotFound {
        slide: usize,
        /// How many slides the deck has.
        slides: usize,
    },
    #[error("slide {slide} has no {target} holding text")]
    ShapeNotFound { slide: usize, target: String },
    #[error("slide {slide} has more than one {target}")]
    ShapeUnclear { slide: usize, target: String },
    #[error("the deck has no layout with a title and a body")]
    DeckHasNoLayout,
    #[error("the deck holds macros, embedded controls or programs")]
    DeckCanRunCode,
    #[error("the file is damaged: {part}")]
    DeckDamaged { part: String },
    #[error("the deck could not be put together: {part}")]
    DeckNotWritten { part: String },
    #[error("anchor {id} would be in the deck twice")]
    AnchorTaken { id: String },
    #[error("the chart's number for {point} in {series} has no anchor")]
    ChartNumberUnanchored { series: String, point: String },
    #[error("the chart cannot be drawn: {reason}")]
    BadChart { reason: String },
    #[error("the chart's number for {point} in {series} has a malformed anchor ({id})")]
    ChartAnchorMalformed {
        series: String,
        point: String,
        id: String,
    },
}

impl Catalogued for OfficeError {
    fn entry(&self) -> Entry {
        match self {
            OfficeError::NotAWordFile => Entry::new(
                "office/not-a-word-file",
                "This file is not a Word document.",
                "Choose a .docx file.",
            ),
            OfficeError::Damaged { part } => Entry::new(
                "office/damaged",
                format!("This Word document is damaged and could not be read ({part})."),
                "Open it in Word, save a copy, and try the copy.",
            ),
            OfficeError::TemplateUnreadable => Entry::new(
                "office/template-unreadable",
                "The template could not be read, so the document was not written.",
                "Choose another template, or write the document without one.",
            ),
            OfficeError::BadAnchor { id } => Entry::new(
                "office/bad-anchor",
                format!(
                    "A citation in the draft is malformed (anchor \"{id}\"), so the document was not written."
                ),
                "Ask again: the agent will write the draft afresh.",
            ),
            OfficeError::NoAnchorMap => Entry::new(
                "office/no-anchor-map",
                "This document has no citations the app can follow: it was not written here, or its citations were removed.",
                "Its claims cannot be checked against their sources. Ask the agent to draft it again to get them back.",
            ),
            OfficeError::TemplateHasMacros => Entry::new(
                "office/template-has-macros",
                "The template holds macros, so the document was not written: the app never writes a file that can run code.",
                "Save the template in Word as a Word Template (.dotx) or a Word Document (.docx), without macros, and choose that.",
            ),
            OfficeError::NotWritten { part } => Entry::new(
                "office/not-written",
                format!(
                    "The Word document could not be put together ({part}), so nothing was written."
                ),
                "Try again. If it happens again, ask the agent to write the draft afresh.",
            ),
            OfficeError::TemplateHasActiveContent => Entry::new(
                "office/template-has-active-content",
                "This template holds embedded controls or programs, or a link that brings them in from elsewhere, so it can't be used: the app never writes a file that can run code.",
                "Save a copy of the template without them, or use another template.",
            ),
            OfficeError::NotAPowerPointFile => Entry::new(
                "office/not-a-powerpoint-file",
                "This file is not a PowerPoint presentation.",
                "Choose a .pptx file.",
            ),
            OfficeError::ParagraphNotFound { target } => Entry::new(
                "office/paragraph-not-found",
                format!("The change was not made: {target} is not in the document any more."),
                "The file may have changed since it was read. Ask again and the agent will read it afresh.",
            ),
            OfficeError::StyleNotFound { style, styles } => Entry::new(
                "office/style-not-found",
                format!(
                    "The change was not made: this document has no paragraph style named \"{style}\". The agent uses only a document's own styles and never adds one."
                ),
                if styles.is_empty() {
                    "This document defines no paragraph styles. Ask for bold, italic or underline instead.".to_string()
                } else {
                    format!("Choose one of its styles: {}.", styles.join(", "))
                },
            ),
            OfficeError::FormattingUnchanged { target } => Entry::new(
                "office/formatting-unchanged",
                format!(
                    "The change was not made: {target} already has that formatting, so there was nothing to change."
                ),
                "If it does not look that way in Word, say what you see and ask again.",
            ),
            OfficeError::FormattingHeld { target, author } => Entry::new(
                "office/formatting-held",
                format!(
                    "The change was not made: what it would change in {target} is inside tracked changes by {author}, and the agent never alters anyone else's changes."
                ),
                "Accept or reject their changes in Word, then ask again.",
            ),
            OfficeError::SlideNotFound { slide, slides } => Entry::new(
                "office/slide-not-found",
                format!(
                    "The change was not made: the deck has no slide {slide}. It has {}.",
                    match slides {
                        0 => "no slides".to_string(),
                        1 => "one slide".to_string(),
                        n => format!("{n} slides"),
                    }
                ),
                "The deck may have changed since it was read. Ask again and the agent will read it afresh.",
            ),
            OfficeError::ShapeNotFound { slide, target } => Entry::new(
                "office/shape-not-found",
                format!(
                    "The change was not made: on slide {slide}, {target} was not found, or holds no text."
                ),
                "The deck may have changed since it was read. Ask again and the agent will read it afresh.",
            ),
            OfficeError::ShapeUnclear { slide, target } => Entry::new(
                "office/shape-unclear",
                format!(
                    "The change was not made: slide {slide} has more than one shape numbered as {target}, so the agent cannot tell which one to change."
                ),
                "Ask for the slide's title or its body instead, or open the deck in PowerPoint and save it, which numbers its shapes afresh.",
            ),
            OfficeError::DeckHasNoLayout => Entry::new(
                "office/deck-has-no-layout",
                "No slide was added: this deck has no layout with a title and a body that the app can read. The agent uses only a deck's own layouts and never adds one.",
                "Add the slide in PowerPoint, or ask for a change to a slide the deck already has.",
            ),
            OfficeError::DeckCanRunCode => Entry::new(
                "office/deck-can-run-code",
                "This deck holds macros, embedded controls or programs, so it was not changed: the app never writes a file that can run code.",
                "Save a copy in PowerPoint as a PowerPoint Presentation (.pptx) without them, and ask again.",
            ),
            OfficeError::DeckDamaged { part } => Entry::new(
                "office/deck-damaged",
                format!("This deck is damaged and could not be read ({part})."),
                "Open it in PowerPoint, save a copy, and try the copy.",
            ),
            OfficeError::DeckNotWritten { part } => Entry::new(
                "office/deck-not-written",
                format!("The deck could not be put together ({part}), so nothing was written."),
                "Try again. If it happens again, ask the agent to write it afresh.",
            ),
            OfficeError::AnchorTaken { id } => Entry::new(
                "office/anchor-taken",
                format!(
                    "The change was not made: it would put the citation \"{id}\" in the deck twice, and the two claims could not be told apart."
                ),
                "Ask again: the agent will write the change afresh.",
            ),
            OfficeError::ChartNumberUnanchored { series, point } => Entry::new(
                "office/chart-number-unanchored",
                format!(
                    "The chart was not drawn: its number for \"{point}\" in \"{series}\" has no source, and every number in a chart is shown with one."
                ),
                "Ask again: the agent will draw the chart afresh, each number from its source.",
            ),
            OfficeError::BadChart { reason } => Entry::new(
                "office/bad-chart",
                format!("The chart was not drawn: {reason}."),
                "Ask again: the agent will draw the chart afresh.",
            ),
            OfficeError::ChartAnchorMalformed { series, point, id } => Entry::new(
                "office/chart-anchor-malformed",
                format!(
                    "The chart was not drawn: the citation on its number for \"{point}\" in \"{series}\" is malformed or is another number's too (anchor \"{id}\"), so the number could not be traced to its source."
                ),
                "Ask again: the agent will draw the chart afresh, each number from its source.",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(anchors: Vec<Anchor>) -> DocumentDraft {
        DocumentDraft {
            title: "The delay".into(),
            sections: vec![Section {
                heading: "Cause".into(),
                paragraphs: vec![Paragraph {
                    spans: anchors
                        .into_iter()
                        .map(|anchor| Span::Claim {
                            text: "The delivery was missed.".into(),
                            anchor,
                        })
                        .collect(),
                }],
            }],
            run: None,
            harness: None,
        }
    }

    fn anchor(id: &str) -> Anchor {
        Anchor {
            id: id.into(),
            evidence: vec![EvidenceRef {
                doc: "doc-1".into(),
                start: 10,
                end: 40,
                snippet_hash: "ab12".into(),
            }],
        }
    }

    #[test]
    fn a_draft_with_unique_anchors_validates_and_a_repeated_one_does_not() {
        assert_eq!(draft(vec![anchor("a1"), anchor("a2")]).validate(), Ok(()));
        assert_eq!(
            draft(vec![anchor("a1"), anchor("a1")]).validate(),
            Err(OfficeError::BadAnchor { id: "a1".into() })
        );
        let mut empty = anchor("a3");
        empty.evidence.clear();
        assert!(draft(vec![empty]).validate().is_err());
    }

    #[test]
    fn anchor_states_round_trip_and_name_their_anchor() {
        let s = AnchorState::Edited { id: "a1".into() };
        let json = serde_json::to_string(&s).expect("serialises");
        assert_eq!(json, r#"{"state":"edited","id":"a1"}"#);
        assert_eq!(s.id(), "a1");
    }

    #[test]
    fn an_office_failure_reads_in_plain_words() {
        let e = OfficeError::NotAWordFile.entry();
        assert_eq!(e.problem, "office/not-a-word-file");
        assert_eq!(
            e.words(),
            "This file is not a Word document. Choose a .docx file."
        );
    }

    #[test]
    fn a_template_with_active_content_reads_in_plain_words() {
        let e = OfficeError::TemplateHasActiveContent.entry();
        assert_eq!(e.problem, "office/template-has-active-content");
        assert_eq!(
            e.words(),
            "This template holds embedded controls or programs, or a link that brings them in from \
             elsewhere, so it can't be used: the app never writes a file that can run code. Save a copy \
             of the template without them, or use another template."
        );
    }

    #[test]
    fn a_file_that_is_not_a_deck_reads_in_plain_words() {
        let e = OfficeError::NotAPowerPointFile.entry();
        assert_eq!(e.problem, "office/not-a-powerpoint-file");
        assert_eq!(
            e.words(),
            "This file is not a PowerPoint presentation. Choose a .pptx file."
        );
    }

    #[test]
    fn a_decks_failures_read_in_a_decks_words() {
        let d = OfficeError::DeckDamaged {
            part: "ppt/slides/slide3.xml".into(),
        }
        .entry();
        assert_eq!(d.problem, "office/deck-damaged");
        assert_eq!(
            d.words(),
            "This deck is damaged and could not be read (ppt/slides/slide3.xml). \
             Open it in PowerPoint, save a copy, and try the copy."
        );
        let w = OfficeError::DeckNotWritten {
            part: "ppt/slides/slide3.xml".into(),
        }
        .entry();
        assert_eq!(w.problem, "office/deck-not-written");
        assert_eq!(
            w.words(),
            "The deck could not be put together (ppt/slides/slide3.xml), so nothing was written. \
             Try again. If it happens again, ask the agent to write it afresh."
        );
        let t = OfficeError::AnchorTaken { id: "c1".into() }.entry();
        assert_eq!(t.problem, "office/anchor-taken");
        assert_eq!(
            t.words(),
            "The change was not made: it would put the citation \"c1\" in the deck twice, and the two \
             claims could not be told apart. Ask again: the agent will write the change afresh."
        );
    }

    #[test]
    fn a_refused_chart_reads_in_plain_words() {
        let t = OfficeError::ChartNumberUnanchored {
            series: "Units".into(),
            point: "North".into(),
        }
        .entry();
        assert_eq!(t.problem, "office/chart-number-unanchored");
        assert_eq!(
            t.words(),
            "The chart was not drawn: its number for \"North\" in \"Units\" has no source, and every \
             number in a chart is shown with one. Ask again: the agent will draw the chart afresh, each \
             number from its source."
        );
        let t = OfficeError::BadChart {
            reason: "a pie shows one series".into(),
        }
        .entry();
        assert_eq!(t.problem, "office/bad-chart");
        assert_eq!(
            t.words(),
            "The chart was not drawn: a pie shows one series. Ask again: the agent will draw the chart \
             afresh."
        );
        // A chart's own words, not a document's: no document was being written.
        let t = OfficeError::ChartAnchorMalformed {
            series: "Units".into(),
            point: "North".into(),
            id: "n1".into(),
        }
        .entry();
        assert_eq!(t.problem, "office/chart-anchor-malformed");
        assert_eq!(
            t.words(),
            "The chart was not drawn: the citation on its number for \"North\" in \"Units\" is \
             malformed or is another number's too (anchor \"n1\"), so the number could not be traced \
             to its source. Ask again: the agent will draw the chart afresh, each number from its source."
        );
    }

    #[test]
    fn a_refused_template_and_an_unwritten_document_read_in_plain_words() {
        let t = OfficeError::TemplateHasMacros.entry();
        assert_eq!(t.problem, "office/template-has-macros");
        assert_eq!(
            t.words(),
            "The template holds macros, so the document was not written: the app never writes a file \
             that can run code. Save the template in Word as a Word Template (.dotx) or a Word Document \
             (.docx), without macros, and choose that."
        );
        let u = OfficeError::TemplateUnreadable.entry();
        assert_eq!(
            u.words(),
            "The template could not be read, so the document was not written. \
             Choose another template, or write the document without one."
        );
        let w = OfficeError::NotWritten {
            part: "word/document.xml".into(),
        }
        .entry();
        assert_eq!(w.problem, "office/not-written");
        assert_eq!(
            w.words(),
            "The Word document could not be put together (word/document.xml), so nothing was written. \
             Try again. If it happens again, ask the agent to write the draft afresh."
        );
        let p = OfficeError::ParagraphNotFound {
            target: "the claim \"claim-2\"".into(),
        }
        .entry();
        assert_eq!(p.problem, "office/paragraph-not-found");
        assert_eq!(
            p.words(),
            "The change was not made: the claim \"claim-2\" is not in the document any more. \
             The file may have changed since it was read. Ask again and the agent will read it afresh."
        );
    }
}
