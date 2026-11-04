//! Building a [`DocumentDraft`] from a checked answer or a drafted document's sections.
//!
//! The composition root maps the core's delivery to these inputs, so this crate never depends on the
//! core. Each claim becomes a span with its own anchor, followed by a visible marker `[n]`; a section's
//! claims run on as prose, a new paragraph starting after a claim that ends in a line break. The
//! caveats follow in a "Caveats" section, and a "Sources" section lists each marker's document and
//! span, so the sources are visible as well as in the map (Outputs.md, "Creating a document").

use serde::{Deserialize, Serialize};

use crate::{Anchor, DocumentDraft, EvidenceRef, Paragraph, Section, Span};

/// One checked claim: its text and the evidence spans it stands on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimInput {
    pub text: String,
    pub evidence: Vec<EvidenceRef>,
}

/// One section of a drafted document: a heading (blank for none) and its claims, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionInput {
    pub heading: String,
    pub claims: Vec<ClaimInput>,
}

impl DocumentDraft {
    /// A draft of a checked answer: its claims as prose under the title, then its caveats and sources.
    /// Anchor ids are `claim-1`, `claim-2`, … in reading order.
    pub fn from_answer(
        title: impl Into<String>,
        claims: &[ClaimInput],
        caveats: &[String],
        run: Option<String>,
        harness: Option<String>,
    ) -> Self {
        let section = SectionInput {
            heading: String::new(),
            claims: claims.to_vec(),
        };
        Self::from_sections(title, &[section], caveats, run, harness)
    }

    /// A draft of a document's sections, each claim anchored, then its caveats and sources.
    pub fn from_sections(
        title: impl Into<String>,
        sections: &[SectionInput],
        caveats: &[String],
        run: Option<String>,
        harness: Option<String>,
    ) -> Self {
        let mut n = 0usize;
        let mut sources = Vec::new();
        let mut out: Vec<Section> = sections
            .iter()
            .map(|s| Section {
                heading: s.heading.clone(),
                paragraphs: prose(&s.claims, &mut n, &mut sources),
            })
            .collect();
        let caveats: Vec<Paragraph> = caveats
            .iter()
            .filter(|c| !c.trim().is_empty())
            .map(|c| Paragraph::plain(c.trim()))
            .collect();
        if !caveats.is_empty() {
            out.push(Section {
                heading: "Caveats".into(),
                paragraphs: caveats,
            });
        }
        if !sources.is_empty() {
            out.push(Section {
                heading: "Sources".into(),
                paragraphs: sources,
            });
        }
        DocumentDraft {
            title: title.into(),
            sections: out,
            run,
            harness,
        }
    }
}

/// A section's claims as paragraphs of prose, each claim followed by its marker; each claim's sources
/// line is added to `sources`.
fn prose(claims: &[ClaimInput], n: &mut usize, sources: &mut Vec<Paragraph>) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    for c in claims {
        let text = c.text.trim();
        if text.is_empty() {
            continue;
        }
        *n += 1;
        if !spans.is_empty() {
            spans.push(Span::Plain(" ".into()));
        }
        spans.push(Span::Claim {
            text: text.to_string(),
            anchor: Anchor {
                id: format!("claim-{n}"),
                evidence: c.evidence.clone(),
            },
        });
        spans.push(Span::Plain(format!(" [{n}]")));
        sources.push(Paragraph::plain(sources_line(*n, &c.evidence)));
        if c.text.trim_end_matches([' ', '\t']).ends_with('\n') {
            paragraphs.push(Paragraph {
                spans: std::mem::take(&mut spans),
            });
        }
    }
    if !spans.is_empty() {
        paragraphs.push(Paragraph { spans });
    }
    paragraphs
}

/// `[1] doc-1, characters 10 to 40; doc-2, characters 5 to 9`.
fn sources_line(n: usize, evidence: &[EvidenceRef]) -> String {
    let spans: Vec<String> = evidence
        .iter()
        .map(|e| format!("{}, characters {} to {}", e.doc, e.start, e.end))
        .collect();
    if spans.is_empty() {
        format!("[{n}] no source recorded")
    } else {
        format!("[{n}] {}", spans.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(doc: &str, start: u64, end: u64) -> EvidenceRef {
        EvidenceRef {
            doc: doc.into(),
            start,
            end,
            snippet_hash: "ab".into(),
        }
    }

    fn claim(text: &str, evidence: Vec<EvidenceRef>) -> ClaimInput {
        ClaimInput {
            text: text.into(),
            evidence,
        }
    }

    #[test]
    fn an_answer_becomes_prose_with_markers_then_caveats_then_sources() {
        let d = DocumentDraft::from_answer(
            "What led to the delay?",
            &[
                claim(
                    "The supplier missed the March delivery.",
                    vec![ev("notes.docx", 10, 40)],
                ),
                claim(
                    "The board decided to wait.\n",
                    vec![ev("minutes.pdf", 5, 9), ev("email.eml", 0, 3)],
                ),
                claim("It said so in writing.", vec![ev("email.eml", 4, 20)]),
            ],
            &["Nobody recorded who chose the date.".into(), " ".into()],
            Some("run-7".into()),
            Some("h-1".into()),
        );
        assert_eq!(d.run.as_deref(), Some("run-7"));
        assert_eq!(d.harness.as_deref(), Some("h-1"));
        let headings: Vec<&str> = d.sections.iter().map(|s| s.heading.as_str()).collect();
        assert_eq!(headings, ["", "Caveats", "Sources"]);
        let answer: Vec<String> = d.sections[0]
            .paragraphs
            .iter()
            .map(Paragraph::text)
            .collect();
        assert_eq!(
            answer,
            [
                "The supplier missed the March delivery. [1] The board decided to wait. [2]",
                "It said so in writing. [3]",
            ]
        );
        let ids: Vec<&str> = d.anchors().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["claim-1", "claim-2", "claim-3"]);
        assert_eq!(
            d.sections[1].paragraphs,
            [Paragraph::plain("Nobody recorded who chose the date.")]
        );
        assert_eq!(
            d.sections[2].paragraphs[1].text(),
            "[2] minutes.pdf, characters 5 to 9; email.eml, characters 0 to 3"
        );
        assert_eq!(d.validate(), Ok(()));
    }

    #[test]
    fn an_answer_with_no_caveats_has_no_caveats_section() {
        let d = DocumentDraft::from_answer(
            "Q",
            &[claim("A claim.", vec![ev("a", 0, 1)])],
            &[],
            None,
            None,
        );
        let headings: Vec<&str> = d.sections.iter().map(|s| s.heading.as_str()).collect();
        assert_eq!(headings, ["", "Sources"]);
    }
}
