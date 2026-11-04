//! Writes a sample `.docx` to the path given, for checking by hand that Word and other readers open it:
//! `cargo run -p cc-office --example write_sample -- /tmp/sample.docx`, then open it, or
//! `textutil -convert txt -stdout /tmp/sample.docx` on a Mac.

use cc_office::{ClaimInput, DocumentDraft, EvidenceRef, read_anchors, write_docx};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::env::args()
        .nth(1)
        .ok_or("give the path to write, for example /tmp/sample.docx")?;
    let claim = |text: &str, doc: &str| ClaimInput {
        text: text.into(),
        evidence: vec![EvidenceRef {
            doc: doc.into(),
            start: 0,
            end: 42,
            snippet_hash: "0f3a".into(),
        }],
    };
    let draft = DocumentDraft::from_answer(
        "What led to the delay, and who decided it?",
        &[
            claim("The supplier missed the March delivery.", "notes.docx"),
            claim(
                "Costs < budget & \"quoted\" 'single' \u{2014} the café's line.\n",
                "costs.xlsx",
            ),
            claim("The board decided to wait.", "minutes.pdf"),
        ],
        &["Nobody recorded who chose the new date.".into()],
        Some("run-1".into()),
        Some("harness-0".into()),
    );
    let bytes = write_docx(&draft, None)?;
    std::fs::write(&out, &bytes)?;
    println!("wrote {} bytes to {out}", bytes.len());
    for state in read_anchors(&bytes)? {
        println!("  {state:?}");
    }
    Ok(())
}
