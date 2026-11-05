//! The deck the agent writes: a title slide, then slides of a title and bullets, each bullet a
//! [`Paragraph`] of spans, so a claim carries its [`Anchor`] as it does in Word.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{Anchor, OfficeError, Paragraph};

/// A PowerPoint deck the agent writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckDraft {
    pub title: String,
    pub slides: Vec<SlideDraft>,
    /// The run that wrote it, recorded in the citation map.
    #[serde(default)]
    pub run: Option<String>,
    /// The harness's hash when it was written, recorded in the citation map.
    #[serde(default)]
    pub harness: Option<String>,
}

/// One slide: its title, its bullets, and the presenter's notes (the sources are added after them).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlideDraft {
    pub title: String,
    pub bullets: Vec<Paragraph>,
    #[serde(default)]
    pub notes: Option<String>,
}

impl DeckDraft {
    /// Every anchor in reading order.
    pub fn anchors(&self) -> impl Iterator<Item = &Anchor> {
        self.slides
            .iter()
            .flat_map(|s| s.bullets.iter())
            .flat_map(Paragraph::anchors)
    }

    /// Checks the deck can be written: anchor ids are non-empty and unique, and every anchor cites at
    /// least one span whose end is not before its start.
    pub fn validate(&self) -> Result<(), OfficeError> {
        let mut seen = BTreeSet::new();
        for a in self.anchors() {
            if a.id.trim().is_empty()
                || !seen.insert(a.id.as_str())
                || a.evidence.is_empty()
                || a.evidence.iter().any(|e| e.end < e.start)
            {
                return Err(OfficeError::BadAnchor { id: a.id.clone() });
            }
        }
        Ok(())
    }
}
