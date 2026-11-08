//! The slot finder (S147) on invented files made part by part (`samples/docx.sources/make-forms.py`): a
//! buyer's form with one slot of each kind, and the person's own template.

use std::collections::BTreeMap;
use std::path::Path;

use cc_office::{
    Reading, SlotKind, asks_by_rules, find_slots, find_slots_with, is_placeholder, read_blocks_of,
    read_markup, stated_limit,
};

fn sample(name: &str) -> Vec<u8> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/docx")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

#[test]
fn a_buyers_form_gives_one_slot_of_each_kind_in_order() {
    let found = find_slots(&sample("form.docx")).expect("slots");
    assert_eq!(found.reading, Reading::Form);
    let got: Vec<(SlotKind, &str)> = found
        .slots
        .iter()
        .map(|s| (s.kind, s.label.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (
                SlotKind::SpaceAfterQuestion,
                "Q1. Describe how you will staff the contract (maximum 500 words)."
            ),
            (SlotKind::Placeholder, "Name your account manager."),
            (SlotKind::ContentControl, "Your registered company name:"),
            (SlotKind::EmptyCell, "VAT number"),
            (SlotKind::CellAfterQuestion, "What insurance do you hold?"),
            (SlotKind::CellAfterQuestion, "Summary of social value"),
            (SlotKind::EmptyCell, "Northfield Park: Visits a year"),
            (SlotKind::EmptyCell, "Northfield Park: Price"),
        ]
    );
    assert_eq!(found.slots[0].limit.as_deref(), Some("maximum 500 words"));
    assert_eq!(
        found.slots[0].answer_paragraphs.len(),
        2,
        "two empty paragraphs after it"
    );
    assert!(
        found.slots.iter().all(|s| s.existing.is_empty()),
        "a blank form: placeholders and empty spaces hold nothing"
    );
}

#[test]
fn guidance_a_filled_sentence_and_the_contents_are_not_slots() {
    let found = find_slots(&sample("form.docx")).expect("slots");
    for s in &found.slots {
        for not in ["Answer every question", "We have maintained", "Contents"] {
            assert!(!s.label.starts_with(not), "{not} is not a slot");
        }
    }
}

#[test]
fn a_template_gives_its_sections_without_its_title_or_contents() {
    let found = find_slots(&sample("template.docx")).expect("slots");
    assert_eq!(found.reading, Reading::Template);
    let labels: Vec<&str> = found.slots.iter().map(|s| s.label.as_str()).collect();
    // Numbered as Word draws them: the contents heading takes 1.
    assert_eq!(labels, ["2 Approach", "3 Team", "4 Price"]);
    assert_eq!(found.slots[0].existing, "How we will deliver the work.");
    assert!(found.slots[2].existing.is_empty());
    assert!(found.slots.iter().all(|s| s.kind == SlotKind::Section));
}

#[test]
fn a_slots_paragraphs_are_counted_as_the_reader_counts_them() {
    let bytes = sample("form.docx");
    let found = find_slots(&bytes).expect("slots");
    let markup = read_markup(&bytes).expect("markup");
    let spans: BTreeMap<u32, String> = markup
        .paragraphs
        .iter()
        .map(|p| {
            let text: String = markup
                .text
                .chars()
                .skip(p.start as usize)
                .take((p.end - p.start) as usize)
                .collect();
            (p.index, text)
        })
        .collect();
    let q = &found.slots[0];
    let at = q.label_paragraph.expect("its label's paragraph");
    assert!(
        spans[&at].contains("Describe how you will staff the contract"),
        "paragraph {at} is the question: {:?}",
        spans.get(&at)
    );
    let blocks = read_blocks_of(&bytes).expect("blocks");
    assert_eq!(
        blocks.len() as u32,
        blocks.last().map(|b| b.index + 1).unwrap(),
        "every paragraph counted once, in order"
    );
}

#[test]
fn a_call_made_elsewhere_adds_to_the_rules_but_never_makes_a_column_heading_a_question() {
    let bytes = sample("form.docx");
    let blocks = read_blocks_of(&bytes).expect("blocks");
    let visits = blocks
        .iter()
        .find(|b| b.text == "Visits a year")
        .expect("the heading");
    let calls: BTreeMap<u32, bool> = [(visits.index, true)].into_iter().collect();
    let found = find_slots_with(&bytes, &calls).expect("slots");
    assert_eq!(found.slots.len(), 8);
    assert!(!found.slots.iter().any(|s| s.label == "Visits a year"));
}

#[test]
fn a_paragraph_asks_by_the_rules_when_it_is_a_question_or_an_instruction() {
    assert!(asks_by_rules("What insurance do you hold?"));
    assert!(asks_by_rules("Q3. Describe your approach to safeguarding."));
    assert!(asks_by_rules("(b) Explain how you will handle complaints"));
    assert!(!asks_by_rules(
        "Evidence of the third layer, owned by the partner."
    ));
    assert!(!asks_by_rules(
        "We have maintained public grounds since 1998."
    ));
    assert!(!asks_by_rules("Why?"), "too short to be a slot's question");
}

#[test]
fn placeholders_and_limits_are_read_as_a_form_words_them() {
    assert!(is_placeholder("[Insert your response here]"));
    assert!(is_placeholder("<enter the figure>"));
    assert!(is_placeholder("Click or tap here to enter text."));
    assert!(!is_placeholder("[1] See the appendix"));
    assert_eq!(
        stated_limit("Describe it (max. 300 words)").as_deref(),
        Some("max. 300 words")
    );
    assert_eq!(
        stated_limit("Set out your plan in no more than two pages.").as_deref(),
        Some("no more than two pages")
    );
    assert_eq!(
        stated_limit("A 250-word summary of the bid").as_deref(),
        Some("250-word")
    );
    assert_eq!(stated_limit("List three references."), None);
}
