//! Locate with a scripted decision model (S364): a span kept only where it is the source's text
//! inside the passage asked about, the passage's own text as the request's state, and the
//! extraction's spans standing in, through the same check, where Locate is not served or fails.
//! Every file is made up, and nothing here says how a real model answers.

use super::*;
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use serde_json::Value;
use std::cell::RefCell;

const DECISION: &str = "Zoë Okafor decided on 24 February to postpone the opening, because the glass furnace had failed. 👍 The café stays open. Zoë Okafor told the lenders the same day.";

/// A folder of one made-up report of several passages: a long list with accents, an emoji and
/// Japanese in it, then the decision. Gives the store and the passage that holds the decision.
fn report() -> (TempDir, TempDir, ProjectStore, cc_ingest::Chunk) {
    let folder = TempDir::new("locate-folder").unwrap();
    let mut text = String::new();
    for n in 0..40 {
        text.push_str(&format!(
            "Stock line {n}: the café's brackets 👍 in bay {n}, 議事録 kept by José.\n\n"
        ));
    }
    text.push_str(DECISION);
    std::fs::write(folder.path().join("report.md"), text).unwrap();
    let (data, store) = temp_project("locate").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    let doc = cc_ingest::documents(&store).unwrap().remove(0).id;
    let chunks = cc_ingest::chunks(&store, &doc).unwrap();
    assert!(chunks.len() >= 2, "several passages");
    let passage = chunks
        .into_iter()
        .find(|c| c.text.contains("decided"))
        .expect("the decision's passage");
    assert!(passage.start > 0, "not the document's first passage");
    (folder, data, store, passage)
}

/// Where `words` occurrence number `nth` sits in `state`, in characters.
fn at(state: &str, words: &str, nth: usize) -> (usize, usize) {
    let (byte, _) = state.match_indices(words).nth(nth).expect("there");
    let start = state[..byte].chars().count();
    (start, start + words.chars().count())
}

fn span(state: &str, words: &str, nth: usize, score: f64) -> StateSpan {
    let (start, end) = at(state, words, nth);
    StateSpan {
        start,
        end,
        text: words.to_string(),
        score,
    }
}

type Ask = Option<fn(&str, &str) -> std::future::Ready<Result<LocateSaid, Entry>>>;
const NO_LOCATE: Ask = None;

/// S364, criteria 1, 3 and 5: the request's state is the passage's own text; a span is kept only
/// where the source's text at its place, inside the passage, is the words given; a span whose words
/// are elsewhere is refused and never looked for; a repeat stays where it was put; overlapping spans
/// are each kept; and the same span twice is kept once.
#[tokio::test(flavor = "current_thread")]
async fn a_span_from_locate_is_kept_only_where_it_is_the_sources_text_inside_the_passage() {
    let (_f, _d, store, passage) = report();
    let source = cc_ingest::parsed(&store, &passage.doc_id)
        .unwrap()
        .unwrap()
        .text;
    let sent = RefCell::new(Vec::new());
    let locate = async |state: &str, what: &str| -> Result<LocateSaid, Entry> {
        sent.borrow_mut()
            .push((state.to_string(), what.to_string()));
        let whole = "decided on 24 February to postpone the opening";
        let inner = "postpone the opening, because the glass furnace had failed";
        let second = span(state, "Zoë Okafor", 1, 0.9);
        let (start, end) = at(state, "glass furnace", 0);
        Ok(LocateSaid::Spans(vec![
            span(state, whole, 0, 0.95),
            // It overlaps the first: both are kept.
            span(state, inner, 0, 0.9),
            // The second of two occurrences: kept where it was put.
            second.clone(),
            // The same span again: kept once.
            second,
            // Below the line.
            span(state, "The café stays open", 0, 0.2),
            // The words are in the passage, at another place than it says: refused, not looked for.
            StateSpan {
                start: start + 3,
                end: end + 3,
                text: "glass furnace".into(),
                score: 0.99,
            },
            // Words that are not the source's.
            StateSpan {
                start,
                end,
                text: "glass kiln".into(),
                score: 0.99,
            },
            // Past the end of the passage.
            StateSpan {
                start: state.chars().count() - 3,
                end: state.chars().count() + 4,
                text: "day.Sto".into(),
                score: 0.99,
            },
        ]))
    };
    let r = evidence_in(
        &store,
        &Ontology::base(),
        &passage.id,
        "Who decided, and what?",
        Some(&locate),
    )
    .await
    .unwrap();
    // Locate read the source's own text for the passage, whole and with nothing before it.
    assert_eq!(
        *sent.borrow(),
        [(passage.text.clone(), "Who decided, and what?".to_string())]
    );
    assert_eq!(
        cc_ingest::slice_chars(&source, passage.start, passage.end),
        Some(passage.text.as_str())
    );
    assert_eq!(r.by, FoundBy::Locate);
    assert_eq!((r.found.len(), r.refused, r.below), (3, 3, 1));
    let words: Vec<&str> = r.found.iter().map(|f| f.text.as_str()).collect();
    assert_eq!(
        words,
        [
            "decided on 24 February to postpone the opening",
            "postpone the opening, because the glass furnace had failed",
            "Zoë Okafor"
        ]
    );
    for f in &r.found {
        // In the document's own characters, inside the passage, the source's own words.
        assert!(passage.start <= f.start && f.end <= passage.end);
        assert_eq!(
            cc_ingest::slice_chars(&source, f.start, f.end),
            Some(f.text.as_str())
        );
        assert_eq!(f.by, FoundBy::Locate);
    }
    assert!(r.found[1].start < r.found[0].end, "the two overlap");
    // The repeat is the second "Zoë Okafor", not the first.
    let (second, _) = at(&passage.text, "Zoë Okafor", 1);
    assert_eq!(r.found[2].start, passage.start + second);
    assert_eq!(r.found[2].score, Some(900));
    assert_eq!(
        r.words(),
        "Locate found 3 spans of the source's own words in the passage. 3 spans were not the source's text where it said, and refused."
    );
}

/// The one check on its own: accents, an emoji, line endings, a repeat, a span on the passage's
/// edge, and each way a span can fail it.
#[test]
fn the_one_check_holds_a_span_to_the_sources_text_inside_the_passage() {
    let source = "Total\n£40 👍\nPaid by José. Paid by Ana.\n議事録";
    let n = source.chars().count();
    let place = |words: &str, nth: usize| at(source, words, nth);
    let (s, e) = place("José", 0);
    assert!(in_passage(source, (0, n), s, e, "José"));
    let (s, e) = place("Paid by", 1);
    assert!(in_passage(source, (0, n), s, e, "Paid by"), "the repeat");
    let (s, e) = place("£40 👍\nPaid", 0);
    assert!(in_passage(source, (0, n), s, e, "£40 👍\nPaid"));
    let (s, e) = place("議事録", 0);
    assert!(in_passage(source, (s, n), s, e, "議事録"), "on its edge");
    // Outside the passage asked about, though the source's text.
    assert!(!in_passage(source, (0, s), s, e, "議事録"));
    assert!(!in_passage(source, (s + 1, n), s, e, "議事録"));
    // Not the text there; empty; backwards; past the end.
    assert!(!in_passage(source, (0, n), s - 1, e - 1, "議事録"));
    assert!(!in_passage(source, (0, n), s, s, ""));
    assert!(!in_passage(source, (0, n), e, s, "議事録"));
    assert!(!in_passage(source, (0, n + 9), s, n + 3, "議事録"));
}

/// S364, criteria 4 and 5: with no Locate, or one that fails or reads no passage so long, the spans
/// are those the extraction wrote for the passage, each through the same check. The extraction's
/// offsets are code's, from where its quote is found: numbers a model writes beside a quote place
/// nothing.
#[tokio::test(flavor = "current_thread")]
async fn where_locate_is_not_there_the_extractions_spans_stand_in_checked_the_same_way() {
    let (_f, _d, store, passage) = report();
    let ontology = Ontology::base();
    let source = cc_ingest::parsed(&store, &passage.doc_id)
        .unwrap()
        .unwrap()
        .text;
    // Nothing extracted yet: no span, and no failure.
    let none = evidence_in(&store, &ontology, &passage.id, "Who decided?", NO_LOCATE)
        .await
        .unwrap();
    assert_eq!((none.by, none.found.len()), (FoundBy::Extraction, 0));

    // The extraction there is. Its reply names offsets of its own, which are wrong: they are read by
    // nobody.
    let call = async |_: &str, _: &str, _: &Value| {
        Ok::<_, Entry>(
            r#"{"entities":[{"type":"PERSON","name":"Zoë Okafor","quote":"Zoë Okafor decided","start":3,"end":9}],"relations":[]}"#
                .to_string(),
        )
    };
    let read = crate::extract_document(&store, &passage.doc_id, &ontology, &call, |_| {})
        .await
        .unwrap();
    assert!(read.parts_done >= 1 && read.nodes_added >= 1, "{read:?}");

    let r = evidence_in(&store, &ontology, &passage.id, "Who decided?", NO_LOCATE)
        .await
        .unwrap();
    assert_eq!(r.by, FoundBy::Extraction);
    assert_eq!(
        r.locate_not_used.as_deref(),
        Some("no host this project may use serves Locate")
    );
    assert_eq!((r.found.len(), r.refused), (1, 0));
    let f = &r.found[0];
    assert_eq!(
        (f.text.as_str(), f.score, f.by),
        ("Zoë Okafor decided", None, FoundBy::Extraction)
    );
    let (start, _) = at(&source, "Zoë Okafor decided", 0);
    assert_eq!(
        f.start, start,
        "where code found the quote, not where the reply said"
    );
    assert_eq!(
        cc_ingest::slice_chars(&source, f.start, f.end),
        Some("Zoë Okafor decided")
    );

    // Locate failing, or saying the passage is too long: the same spans, and why.
    let failing = async |_: &str, _: &str| -> Result<LocateSaid, Entry> {
        Err(Entry::new(
            "models/decision-not-served",
            "This host does not serve Locate.",
            "Use another host.",
        ))
    };
    let failed = evidence_in(
        &store,
        &ontology,
        &passage.id,
        "Who decided?",
        Some(&failing),
    )
    .await
    .unwrap();
    assert_eq!(failed.found, r.found);
    assert_eq!(
        failed.locate_not_used.as_deref(),
        Some("Locate did not answer: This host does not serve Locate.")
    );
    let long = async |_: &str, _: &str| -> Result<LocateSaid, Entry> { Ok(LocateSaid::TooLong) };
    let too_long = evidence_in(&store, &ontology, &passage.id, "Who decided?", Some(&long))
        .await
        .unwrap();
    assert_eq!(too_long.found, r.found);
    assert_eq!(
        too_long.words(),
        "1 span from the extraction there is, checked against the source (the passage is longer than Locate reads)."
    );

    // The same check: a span kept from before whose words are no longer the source's there is
    // refused.
    store
        .db()
        .exec("UPDATE evidence SET snippet = 'Zoë Okafor delayed'", &[])
        .unwrap();
    let stale = evidence_in(&store, &ontology, &passage.id, "Who decided?", NO_LOCATE)
        .await
        .unwrap();
    assert_eq!((stale.found.len(), stale.refused), (0, 1));
}
