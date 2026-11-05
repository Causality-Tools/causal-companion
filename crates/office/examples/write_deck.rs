//! Writes a sample `.pptx` to the path given, in a template if a second path names one, for checking
//! by hand: `cargo run -p cc-office --example write_deck -- /tmp/deck.pptx [template.potx]`, then
//! `qlmanage -t /tmp/deck.pptx` on a Mac.

use cc_office::{Anchor, DeckDraft, EvidenceRef, Paragraph, SlideDraft, Span, write_pptx};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args()
        .nth(1)
        .ok_or("give the path to write, for example /tmp/deck.pptx")?;
    let template = std::env::args().nth(2).map(std::fs::read).transpose()?;
    let cite = |id: &str, doc: &str| Anchor {
        id: id.into(),
        evidence: vec![EvidenceRef {
            doc: doc.into(),
            start: 10,
            end: 40,
            snippet_hash: "ab".into(),
        }],
    };
    let deck = DeckDraft {
        title: "What led to the delay".into(),
        slides: vec![SlideDraft {
            title: "Cause".into(),
            bullets: vec![
                Paragraph::claim(
                    "The supplier missed the March delivery.",
                    cite("c1", "notes.docx"),
                ),
                Paragraph {
                    spans: vec![
                        Span::Claim {
                            text: "The board decided to wait".into(),
                            anchor: cite("c2", "minutes.pdf"),
                        },
                        Span::Plain(" \u{2014} costs < budget & the café's line.".into()),
                    ],
                },
            ],
            notes: Some("Say who was in the room.".into()),
        }],
        run: Some("run-1".into()),
        harness: None,
    };
    let bytes = write_pptx(&deck, template.as_deref())?;
    std::fs::write(&out, &bytes)?;
    println!("wrote {} bytes to {out}", bytes.len());
    Ok(())
}
