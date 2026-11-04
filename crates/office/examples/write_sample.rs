//! Writes a sample `.docx` to the path given, for checking by hand that Word and other readers open it:
//! `cargo run -p cc-office --example write_sample -- /tmp/sample.docx`, then open it, or
//! `textutil -convert txt -stdout /tmp/sample.docx` on a Mac.

use cc_office::{Anchor, DocumentDraft, EvidenceRef, Paragraph, Section, read_anchors, write_docx};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args()
        .nth(1)
        .ok_or("give the path to write, for example /tmp/sample.docx")?;
    let cite = |id: &str| Anchor {
        id: id.into(),
        evidence: vec![EvidenceRef {
            doc: "doc-1".into(),
            start: 0,
            end: 42,
            snippet_hash: "0f3a".into(),
        }],
    };
    let draft = DocumentDraft {
        title: "What led to the delay".into(),
        sections: vec![
            Section {
                heading: "Cause".into(),
                paragraphs: vec![
                    Paragraph {
                        text: "The supplier missed the March delivery.".into(),
                        anchors: vec![cite("a1")],
                    },
                    Paragraph {
                        text: "Costs < budget & \"quoted\" 'single' \u{2014} the café's line."
                            .into(),
                        anchors: vec![cite("a2")],
                    },
                ],
            },
            Section {
                heading: "Decision".into(),
                paragraphs: vec![Paragraph {
                    text: "The board decided to wait.\tThen it said so.\nIn writing.".into(),
                    anchors: vec![cite("a3")],
                }],
            },
        ],
    };
    let bytes = write_docx(&draft, None)?;
    std::fs::write(&out, &bytes)?;
    println!("wrote {} bytes to {out}", bytes.len());
    for state in read_anchors(&bytes)? {
        println!("  {state:?}");
    }
    Ok(())
}
