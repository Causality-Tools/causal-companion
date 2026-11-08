//! The filler (S148) on the invented form (`samples/docx.sources/make-forms.py`): each slot's answer
//! written into its own space, each claim anchored; a slot with no answer left empty with a comment.

use std::path::Path;

use cc_office::{
    AnchorState, ClaimInput, EvidenceRef, MarkupKind, Revision, SlotAnswer, SlotKind, fill_slots,
    find_slots, read_anchored_claims, read_blocks_of, read_markup,
};

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/docx")
            .join(name),
    )
    .expect("the sample")
}

fn claim(text: &str) -> ClaimInput {
    ClaimInput {
        text: text.into(),
        evidence: vec![EvidenceRef {
            doc: "folder/notes.md".into(),
            start: 10,
            end: 40,
            snippet_hash: "a-hash".into(),
        }],
    }
}

/// Every slot of the form answered with one or two invented claims, except the account manager's.
fn answers(bytes: &[u8]) -> Vec<SlotAnswer> {
    find_slots(bytes)
        .expect("slots")
        .slots
        .into_iter()
        .enumerate()
        .map(|(i, slot)| {
            let claims = match slot.kind {
                SlotKind::Placeholder => vec![],
                SlotKind::SpaceAfterQuestion => vec![
                    claim("Four gardeners staff the contract all year."),
                    claim("A supervisor visits each site weekly."),
                    claim("Cover comes from our second depot."),
                    claim("Seasonal staff join from April."),
                ],
                _ => vec![claim(&format!("Answer {} in invented words.", i + 1))],
            };
            SlotAnswer {
                missing: claims.is_empty().then(|| {
                    "Missing: no document in the project names an account manager.".into()
                }),
                slot,
                claims,
            }
        })
        .collect()
}

fn fill() -> (Vec<u8>, cc_office::Filled) {
    let bytes = sample("form.docx");
    let filled = fill_slots(
        &bytes,
        &answers(&bytes),
        &Revision::agent("2026-11-08T12:00:00Z"),
        Some("run-1".into()),
        Some("harness test".into()),
    )
    .expect("filled");
    // Left in the temporary folder, to be opened in Word by hand or by script.
    let _ = std::fs::write(
        std::env::temp_dir().join("cc-office-filled-form.docx"),
        &filled.bytes,
    );
    (bytes, filled)
}

#[test]
fn each_answer_is_written_into_its_slot_and_each_claim_is_anchored() {
    let (_, filled) = fill();
    assert_eq!((filled.answered, filled.left_empty, filled.kept), (7, 1, 0));
    assert_eq!(filled.anchors, 10);
    let anchored = read_anchored_claims(&filled.bytes).expect("anchors");
    assert_eq!(anchored.len(), 10);
    assert!(
        anchored
            .iter()
            .all(|a| matches!(a.state, AnchorState::Standing { .. }))
    );
    assert_eq!(
        anchored[0].text.as_deref(),
        Some("Four gardeners staff the contract all year.")
    );
}

#[test]
fn the_answers_sit_where_the_slots_are_and_the_form_reads_as_answered() {
    let (bytes, filled) = fill();
    let before = find_slots(&bytes).expect("slots");
    let blocks = read_blocks_of(&filled.bytes).expect("blocks");
    let text_of = |i: u32| blocks.iter().find(|b| b.index == i).map(|b| b.text.clone());
    // The staffing answer is in the first of the empty paragraphs after its question, three claims to a
    // paragraph, the fourth in a paragraph after it.
    let staff = &before.slots[0];
    let first = staff.answer_paragraphs[0];
    assert_eq!(
        text_of(first).as_deref(),
        Some(
            "Four gardeners staff the contract all year. A supervisor visits each site weekly. Cover comes from our second depot."
        )
    );
    assert_eq!(
        text_of(first + 1).as_deref(),
        Some("Seasonal staff join from April.")
    );
    // Read again, every answered slot holds its answer; the account manager's is still empty.
    let after = find_slots(&filled.bytes).expect("slots again");
    for s in &after.slots {
        if s.label.starts_with("Name your account manager") {
            assert!(s.existing.is_empty());
        } else {
            assert!(!s.existing.is_empty(), "{} holds its answer", s.label);
        }
    }
}

#[test]
fn a_content_control_shows_its_answer_not_its_placeholder() {
    let (_, filled) = fill();
    let doc = String::from_utf8(
        zip::ZipArchive::new(std::io::Cursor::new(&filled.bytes))
            .unwrap()
            .by_name("word/document.xml")
            .map(|mut f| {
                let mut s = Vec::new();
                std::io::Read::read_to_end(&mut f, &mut s).unwrap();
                s
            })
            .unwrap(),
    )
    .unwrap();
    assert!(!doc.contains("showingPlcHdr"));
    assert!(!doc.contains("Click or tap here to enter text."));
    assert!(
        doc.contains("[Insert the account manager"),
        "a placeholder with no answer stays as the form has it, beside its comment"
    );
}

#[test]
fn a_slot_with_no_answer_is_left_empty_with_a_comment_saying_what_is_missing() {
    let (_, filled) = fill();
    let markup = read_markup(&filled.bytes).expect("markup");
    let comments: Vec<_> = markup
        .items
        .iter()
        .filter(|i| i.kind == MarkupKind::Comment)
        .collect();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].author.as_deref(), Some("Causal Companion"));
    assert!(
        comments[0]
            .text
            .contains("no document in the project names an account manager")
    );
}

#[test]
fn a_slot_that_holds_text_already_is_kept() {
    let (_, filled) = fill();
    let again = fill_slots(
        &filled.bytes,
        &answers(&filled.bytes),
        &Revision::agent("2026-11-08T12:05:00Z"),
        None,
        None,
    )
    .expect("filled again");
    // Filled, the form's questions with space and its empty cells are slots no more; the questions in
    // cells still are, and hold their answers, so they are kept.
    assert_eq!(again.kept, 2);
    assert_eq!(again.answered, 0, "nothing is written over");
}

/// A main part that opens with a byte-order mark (legal, and written by some tools though not by Word) is
/// filled where its slots are: the reader counts its places after the mark.
#[test]
fn a_part_with_a_byte_order_mark_is_filled_where_its_slots_are() {
    use std::io::{Read, Write};
    let plain = sample("form.docx");
    let mut zin = zip::ZipArchive::new(std::io::Cursor::new(&plain)).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..zin.len() {
        let mut f = zin.by_index(i).unwrap();
        let name = f.name().unwrap().to_string();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        if name == "word/document.xml" {
            bytes.splice(0..0, [0xEF, 0xBB, 0xBF]);
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&bytes).unwrap();
    }
    let marked = out.finish().unwrap().into_inner();
    let filled = fill_slots(
        &marked,
        &answers(&marked),
        &Revision::agent("2026-11-08T12:00:00Z"),
        None,
        None,
    )
    .expect("filled");
    assert_eq!(filled.answered, 7);
    assert!(
        read_markup(&filled.bytes).is_ok(),
        "the filled file reads as Word"
    );
    let anchored = read_anchored_claims(&filled.bytes).expect("anchors");
    assert!(
        anchored
            .iter()
            .all(|a| matches!(a.state, AnchorState::Standing { .. }))
    );
    // The tracked-change writer counts places the same way.
    let tracked = cc_office::replace_paragraph_tracked(
        &marked,
        &cc_office::ParagraphTarget::Index(2),
        "Answer in English.",
        &Revision::agent("2026-11-08T12:00:00Z"),
        None,
    )
    .expect("tracked");
    assert!(read_markup(&tracked).is_ok());
}
