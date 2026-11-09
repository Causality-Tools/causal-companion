//! Story S046 (validation part): quotes found in the text become evidence; every drop is counted.

use super::*;

const TEXT: &str = "On 1 March 2026 Ada Byron decided to delay the launch.\nThe parts  arrived late, which caused the delay.";

fn passage() -> Passage<'static> {
    Passage {
        doc_id: "doc_1",
        start: 1000,
        text: TEXT,
    }
}

#[test]
fn a_good_answer_becomes_nodes_and_edges_with_evidence_spans() {
    let raw = r#"{
      "entities": [
        {"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"},
        {"type": "EVENT", "name": "the delay", "occurred_at": "2026-03-01", "quote": "decided to delay the launch"},
        {"type": "EVENT", "name": "late parts", "quote": "The parts arrived late"}
      ],
      "relations": [
        {"from": "Ada Byron", "type": "DECIDED", "to": "The Delay", "reason": "she made the call", "quote": "Ada Byron decided to delay"},
        {"from": "late parts", "type": "CAUSED", "to": "the delay", "reason": "the text says so", "quote": "which caused the delay"}
      ]
    }"#;
    let (nodes, edges, drops) = validate(raw, &passage(), &Ontology::base());
    assert!(drops.is_empty(), "{drops:?}");
    assert_eq!(nodes.len(), 3);
    assert_eq!(edges.len(), 2);
    let ada = &nodes[0].evidence[0];
    assert_eq!(
        (ada.doc_id.as_str(), ada.start, ada.end),
        ("doc_1", 1016, 1025)
    );
    assert_eq!(&TEXT[16..25], "Ada Byron");
    assert_eq!(nodes[1].occurred_at.as_deref(), Some("2026-03-01"));
    // The quote with doubled spaces in the text is found tolerantly, and the snippet is the text's own.
    assert_eq!(nodes[2].evidence[0].snippet, "The parts  arrived late");
    assert_eq!(edges[0].to, NodeId::of("EVENT", "the delay"));
    assert_eq!(edges[0].reason.as_str(), "she made the call");
    assert!(!edges[0].deterministic);
}

#[test]
fn everything_that_does_not_hold_is_dropped_with_its_reason() {
    let raw = r#"{
      "entities": [
        {"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"},
        {"type": "PERSON", "name": "ada  byron", "quote": "Ada"},
        {"type": "WIDGET", "name": "a widget", "quote": "launch"},
        {"type": "EVENT", "name": "an invented event", "quote": "the board resigned"},
        {"type": "EVENT", "name": "  ", "quote": "launch"},
        {"type": "EVENT", "quote": "launch"}
      ],
      "relations": [
        {"from": "Ada Byron", "type": "DECIDED", "to": "nobody", "reason": "r", "quote": "Ada"},
        {"from": "Ada Byron", "type": "DECIDED", "to": "Ada Byron", "reason": "r", "quote": "Ada"},
        {"from": "Ada Byron", "type": "LIKES", "to": "Ada Byron", "reason": "r", "quote": "Ada"},
        {"from": "Ada Byron", "type": "DECIDED", "to": "Ada Byron", "reason": "   ", "quote": "Ada"}
      ]
    }"#;
    let (nodes, edges, drops) = validate(raw, &passage(), &Ontology::base());
    assert_eq!(nodes.len(), 1);
    assert!(edges.is_empty());
    let counts = count_drops(&drops);
    let want: BTreeMap<&str, usize> = [
        ("duplicate", 1),
        ("type-not-allowed", 2),
        ("quote-not-found", 1),
        ("empty-name", 1),
        ("not-the-schema", 1),
        ("dangling-end", 1),
        ("self-loop", 1),
        ("empty-reason", 1),
    ]
    .into_iter()
    .collect();
    assert_eq!(counts, want);
    assert_eq!(drops.len(), 9, "every item is either kept or dropped");
}

#[test]
fn an_answer_that_is_not_json_is_one_counted_drop() {
    for raw in ["not json", "[]", r#"{"entities": []}"#] {
        let (n, e, d) = validate(raw, &passage(), &Ontology::base());
        assert!(n.is_empty() && e.is_empty());
        assert_eq!(
            d,
            [Drop {
                item: "the whole answer".into(),
                reason: DropReason::NotTheSchema
            }]
        );
    }
}

#[test]
fn quotes_are_found_exactly_or_tolerantly_and_never_invented() {
    assert_eq!(find_quote("abc déf ghi", "déf"), Some((4, 7, "déf".into())));
    assert_eq!(
        find_quote("He said \u{201C}no\u{201D} twice", "said \"NO\""),
        Some((3, 12, "said \u{201C}no\u{201D}".into()))
    );
    assert_eq!(find_quote("abc", "  "), None);
    // Markdown's marks are not words: the words alone are found, the span still in the original.
    let md = "We sell **clearly priced offers** built on `delivered` work, _first_ to buyers.";
    let (start, end, words) = find_quote(
        md,
        "clearly priced offers built on delivered work, first to buyers",
    )
    .expect("found");
    assert_eq!(
        words,
        "clearly priced offers** built on `delivered` work, _first_ to buyers"
    );
    assert_eq!(
        md.chars().skip(start).take(end - start).collect::<String>(),
        words
    );
    assert_eq!(find_quote(md, "**"), None);
    assert_eq!(find_quote("abc", "abd"), None);
}

#[test]
fn a_line_end_hyphen_and_the_spaces_by_a_dash_are_folded_and_nothing_is_invented() {
    // S150: what the PDF bench's sample lost.
    let text = "Data stays customer-\ncontrolled, under our manage-\nment, with no bubbles —re-keying the form.";
    let (s, e, words) = find_quote(text, "customer-controlled").expect("across the line's end");
    assert_eq!(words, "customer-\ncontrolled");
    assert_eq!(text.chars().skip(s).take(e - s).collect::<String>(), words);
    assert_eq!(
        find_quote(text, "under our management")
            .map(|x| x.2)
            .as_deref(),
        Some("under our manage-\nment")
    );
    assert_eq!(
        find_quote(text, "no bubbles — re-keying the form")
            .map(|x| x.2)
            .as_deref(),
        Some("no bubbles —re-keying the form")
    );
    // Words that differ are still not found.
    assert_eq!(find_quote(text, "customer-owned"), None);
    assert_eq!(find_quote(text, "under our managers"), None);
    // A minus before a figure is kept.
    assert_eq!(
        find_quote("Costs fell by -5% and rose 5%.", "by 5% and"),
        None
    );
    assert!(find_quote("Costs fell by -5% and rose 5%.", "by -5% and").is_some());
}

#[test]
fn the_schema_and_prompts_name_the_ontology() {
    let s = extraction_schema();
    assert_eq!(s["required"], json!(["entities", "relations"]));
    let closed = extraction_schema_for(&Ontology::base());
    let types = &closed["properties"]["entities"]["items"]["properties"]["type"]["enum"];
    assert_eq!(types.as_array().map(Vec::len), Some(10));
    let user = prompts::user(&passage(), &Ontology::base());
    assert!(
        user.contains("PERSON") && user.contains("CAUSED") && user.contains("Ada Byron decided")
    );
    assert!(prompts::SYSTEM.contains("quote"));
}

#[test]
fn a_drop_has_its_words() {
    let e = DropReason::QuoteNotFound.entry();
    assert_eq!(e.problem, "extract/quote-not-found");
    assert_eq!(
        e.words(),
        "The model quoted words that are not in the document. It was left out of the map and counted on the document's extraction page."
    );
}

#[test]
fn every_drop_reads_as_words_never_as_its_key() {
    assert_eq!(
        drop_words("dangling-end"),
        "a link to something the passage never named"
    );
    assert_eq!(
        drop_words("quote-not-found"),
        "a quote not found in the document"
    );
    assert_eq!(
        drop_words("alias-not-found"),
        "another name not found in the document"
    );
    assert_eq!(drop_words("duplicate"), "the same item given twice");
    assert_eq!(drop_words("self-loop"), "a link from something to itself");
    assert_eq!(drop_words("refused-by-graph"), "an item the map refused");
    assert_eq!(
        drop_words("no-such-key"),
        "an item left out for another reason"
    );
    for r in DropReason::every() {
        let w = r.words();
        assert_eq!(drop_words(r.key()), w);
        assert!(!w.contains('-') && !w.contains('_'), "{w} reads as a code");
    }
}

#[test]
fn aliases_found_in_the_passage_are_kept_and_others_dropped_and_counted() {
    let raw = r#"{"entities": [{"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron",
        "aliases": ["the Director", "Ms Byron", "ada byron"]}], "relations": []}"#;
    let text = "Ada Byron, the Director, decided.";
    let p = Passage {
        doc_id: "d",
        start: 0,
        text,
    };
    let (nodes, _, drops) = validate(raw, &p, &Ontology::base());
    assert_eq!(nodes[0].aliases, ["the Director"]);
    assert_eq!(count_drops(&drops).get("alias-not-found"), Some(&1));
}
