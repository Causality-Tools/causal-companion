//! Story S405: candidates by rule, typed by a scripted decision model, written with their words as
//! evidence, once a passage and version, and taken back when the passage's text changes. Every file
//! is made up, and a script's answer is never the model's behaviour.

use super::*;
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use std::cell::Cell;

const POSTPONED: &str = "The exhibition was postponed because the safety inspection failed.";

fn texts(text: &str) -> Vec<(String, Rule)> {
    candidates(text)
        .into_iter()
        .map(|c| (c.text, c.rule))
        .collect()
}

#[test]
fn a_stated_cause_gives_the_clause_either_side_of_its_word() {
    assert_eq!(
        texts(POSTPONED),
        vec![
            ("The exhibition was postponed".to_string(), Rule::Clause),
            ("the safety inspection failed".to_string(), Rule::Clause),
        ]
    );
}

#[test]
fn a_join_that_opens_the_sentence_gives_the_clause_after_it_and_the_next() {
    let found = texts(
        "After the grant came through, Maria Ostrova hired two conservators, which let the gallery reopen in May.",
    );
    assert!(
        found.contains(&("the grant came through".into(), Rule::Clause)),
        "{found:?}"
    );
    assert!(
        found.contains(&("Maria Ostrova hired two conservators".into(), Rule::Clause)),
        "{found:?}"
    );
    assert!(
        found.contains(&("the gallery reopen in May".into(), Rule::Clause)),
        "{found:?}"
    );
    assert!(
        found.contains(&("Maria Ostrova".into(), Rule::Name)),
        "{found:?}"
    );
    assert!(found.contains(&("May".into(), Rule::Date)), "{found:?}");
}

#[test]
fn names_dates_and_amounts_are_found_by_their_pattern() {
    let found = texts(
        "On 3 March 2026 the board of Tidewell Trust approved a grant of £40,000, a rise of 12% on the year.",
    );
    assert!(
        found.contains(&("3 March 2026".into(), Rule::Date)),
        "{found:?}"
    );
    assert!(
        found.contains(&("Tidewell Trust".into(), Rule::Name)),
        "{found:?}"
    );
    assert!(
        found.contains(&("£40,000".into(), Rule::Amount)),
        "{found:?}"
    );
    assert!(found.contains(&("12%".into(), Rule::Amount)), "{found:?}");
    // "On" opens the sentence and names nothing; "March" is the date's.
    assert!(
        !found
            .iter()
            .any(|(t, r)| *r == Rule::Name && t.contains("March")),
        "{found:?}"
    );
}

#[test]
fn a_sentences_first_word_alone_is_no_name_and_joiners_stay_inside_a_name() {
    let found = texts("Meanwhile the Bank of England held its rate. Rain fell.");
    assert!(
        found.contains(&("Bank of England".into(), Rule::Name)),
        "{found:?}"
    );
    assert!(
        !found.iter().any(|(t, _)| t == "Meanwhile" || t == "Rain"),
        "{found:?}"
    );
}

/// Found in the live smoke of arc I2: a heading's first word, after its `#`, was taken for a name, and
/// a link written to it. A mark that opens a line is no word: the word after it opens the sentence.
#[test]
fn a_headings_or_list_items_first_word_alone_is_no_name() {
    let found =
        texts("# Gallery log\n\n- Harbour Board met.\n> Ferry update\n\nThe east gallery opened.");
    assert!(
        !found
            .iter()
            .any(|(t, _)| t == "Gallery" || t == "Ferry" || t == "Harbour"),
        "{found:?}"
    );
    assert!(
        found.contains(&("Harbour Board".into(), Rule::Name)),
        "{found:?}"
    );
}

#[test]
fn a_month_alone_is_a_date_only_after_a_word_that_makes_it_one() {
    let found = texts("May Jones signed it in June.");
    assert!(found.contains(&("June".into(), Rule::Date)), "{found:?}");
    assert!(
        found.contains(&("May Jones".into(), Rule::Name)),
        "{found:?}"
    );
    assert!(!found.contains(&("May".into(), Rule::Date)), "{found:?}");
}

#[test]
fn a_full_stop_inside_a_number_ends_no_sentence() {
    let chars: Vec<char> = "Costs rose 3.5 per cent. Then they fell.".chars().collect();
    assert_eq!(sentences(&chars).len(), 2);
}

fn folder(files: &[(&str, &str)]) -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("found-folder").unwrap();
    for (name, text) in files {
        std::fs::write(folder.path().join(name), text).unwrap();
    }
    let (data, store) = temp_project("found").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    (folder, data, store)
}

fn passages(store: &ProjectStore) -> Vec<Chunk> {
    cc_ingest::documents(store)
        .unwrap()
        .into_iter()
        .flat_map(|d| cc_ingest::chunks(store, &d.id).unwrap())
        .collect()
}

/// A scripted decision model that types each candidate by its words: an event unless `kind` says.
fn typing(
    asked: &Cell<usize>,
    kind: impl Fn(&str) -> (&'static str, f64),
) -> impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry> {
    async move |_state: &str, asks: &[FocusAsk]| {
        asked.set(asked.get() + 1);
        Ok(FocusSaid::Answers(
            asks.iter()
                .map(|a| {
                    let (key, p) = kind(&a.instructions);
                    (
                        a.name.clone(),
                        FocusAnswer::Picked {
                            key: key.to_string(),
                            p,
                            all: BTreeMap::new(),
                        },
                    )
                })
                .collect(),
        ))
    }
}

const BY: FoundBy<'static> = FoundBy {
    model: "decider:test",
    under: "v1",
    cause_clauses: true,
};

#[tokio::test(flavor = "current_thread")]
async fn a_stated_cause_is_written_as_two_events_with_their_words_as_evidence() {
    let (_f, _d, store) = folder(&[("notice.md", POSTPONED)]);
    let ontology = Ontology::base();
    let asked = Cell::new(0);
    let report = find(
        &store,
        &ontology,
        BY,
        &passages(&store),
        typing(&asked, |_| ("event", 0.9)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        (report.passages, report.asked, report.written),
        (1, 2, 2),
        "{report:?}"
    );
    assert_eq!(asked.get(), 1, "one request a passage");
    let graph = Graph::new(&store).unwrap();
    let doc = cc_ingest::documents(&store).unwrap().remove(0);
    let things: Vec<(String, String, usize, usize)> = graph
        .mentions_in(&doc.id, 0, POSTPONED.chars().count())
        .unwrap()
        .into_iter()
        .map(|(n, s, e)| (n.kind, n.name, s, e))
        .collect();
    assert_eq!(
        things,
        vec![
            ("EVENT".into(), "The exhibition was postponed".into(), 0, 28),
            (
                "EVENT".into(),
                "the safety inspection failed".into(),
                37,
                65
            ),
        ]
    );

    // Once a passage and version: a second look asks nothing.
    let again = find(
        &store,
        &ontology,
        BY,
        &passages(&store),
        typing(&asked, |_| ("event", 0.9)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((again.passages, asked.get()), (0, 1), "{again:?}");
}

#[tokio::test(flavor = "current_thread")]
async fn a_candidate_typed_as_no_thing_or_not_surely_enough_is_not_written() {
    let (_f, _d, store) = folder(&[("notice.md", POSTPONED)]);
    let asked = Cell::new(0);
    let report = find(
        &store,
        &Ontology::base(),
        BY,
        &passages(&store),
        typing(&asked, |q| {
            if q.contains("postponed") {
                ("none", 0.9)
            } else {
                ("event", 0.4)
            }
        }),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((report.written, report.not_kept), (0, 2), "{report:?}");
    assert_eq!(Graph::new(&store).unwrap().stats().unwrap().nodes, 0);
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_request_is_tried_again_up_to_its_limit_and_a_stop_is_no_try() {
    let (_f, _d, store) = folder(&[("notice.md", POSTPONED)]);
    let failing = async |_s: &str, _a: &[FocusAsk]| -> Result<FocusSaid, Entry> {
        Err(Entry::new("test/refused", "Refused.", "Try again."))
    };
    for _ in 0..TRIES_MOST {
        let r = find(
            &store,
            &Ontology::base(),
            BY,
            &passages(&store),
            failing,
            &|| false,
        )
        .await
        .unwrap();
        assert_eq!(r.failed, 1, "{r:?}");
    }
    let r = find(
        &store,
        &Ontology::base(),
        BY,
        &passages(&store),
        failing,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        (r.failed, r.passages),
        (0, 0),
        "left alone after its tries: {r:?}"
    );

    let (_f2, _d2, other) = folder(&[("notice.md", POSTPONED)]);
    let r = find(
        &other,
        &Ontology::base(),
        BY,
        &passages(&other),
        failing,
        &|| true,
    )
    .await
    .unwrap();
    assert_eq!((r.failed, r.left), (0, 1), "{r:?}");
    assert_eq!(r.ended.as_deref(), Some("the map was stopped"));
}

#[tokio::test(flavor = "current_thread")]
async fn a_changed_passage_takes_back_what_was_found_in_its_old_text() {
    let folder_dir = TempDir::new("found-folder").unwrap();
    let file = folder_dir.path().join("notice.md");
    std::fs::write(&file, POSTPONED).unwrap();
    let (_data, store) = temp_project("found").unwrap();
    map_folder(folder_dir.path(), &store, |_| {}).unwrap();
    let ontology = Ontology::base();
    let asked = Cell::new(0);
    find(
        &store,
        &ontology,
        BY,
        &passages(&store),
        typing(&asked, |_| ("event", 0.9)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(Graph::new(&store).unwrap().stats().unwrap().nodes, 2);

    std::fs::write(&file, "The opening went ahead after the repairs.").unwrap();
    map_folder(folder_dir.path(), &store, |_| {}).unwrap();
    find(
        &store,
        &ontology,
        BY,
        &passages(&store),
        typing(&asked, |_| ("event", 0.9)),
        &|| false,
    )
    .await
    .unwrap();
    let doc = cc_ingest::documents(&store).unwrap().remove(0);
    let graph = Graph::new(&store).unwrap();
    let standing = standing_parts(&store, &doc.id, &passages(&store)).unwrap();
    assert_eq!(standing.len(), 1, "only the new text's finding stands");
    graph.retract_stale(&doc.id, &standing).unwrap();
    let names: Vec<String> = graph
        .mentions_in(&doc.id, 0, 1000)
        .unwrap()
        .into_iter()
        .map(|(n, _, _)| n.name)
        .collect();
    assert_eq!(names, vec!["The opening went ahead", "the repairs"]);
}

/// Found in the review of arc I2: a join that opens a clause after a comma lost the clause before
/// it, and a comma after a year was read as one inside a number.
#[test]
fn a_join_after_a_comma_keeps_the_clause_before_it_and_a_years_comma_breaks() {
    let found = texts("The plan failed, because the funds ran out.");
    assert_eq!(
        found,
        vec![
            ("The plan failed".to_string(), Rule::Clause),
            ("the funds ran out".to_string(), Rule::Clause),
        ]
    );
    let found = texts("Acme lost the contract, which led to layoffs at the plant.");
    assert!(
        found.contains(&("Acme lost the contract".into(), Rule::Clause)),
        "{found:?}"
    );
    assert!(
        found.contains(&("layoffs at the plant".into(), Rule::Clause)),
        "{found:?}"
    );
    let found = texts("After the audit in March 2026, the board cut the budget.");
    assert!(
        found.contains(&("the audit in March 2026".into(), Rule::Clause)),
        "{found:?}"
    );
    assert!(
        found.contains(&("the board cut the budget".into(), Rule::Clause)),
        "{found:?}"
    );
    // A comma inside a number is still none.
    let found = texts("Costs of 40,000 pounds rose because the roof leaked.");
    assert!(
        found.contains(&("Costs of 40,000 pounds rose".into(), Rule::Clause)),
        "{found:?}"
    );
}

/// Found in the review of arc I2: a passage that left (its text changed, its document deleted or
/// left out) and came back was skipped as done, with nothing of it standing.
#[tokio::test(flavor = "current_thread")]
async fn a_passage_that_leaves_and_comes_back_is_looked_at_again() {
    let (_f, _d, store) = folder(&[("notice.md", POSTPONED)]);
    let ontology = Ontology::base();
    let asked = Cell::new(0);
    let all = passages(&store);
    find(
        &store,
        &ontology,
        BY,
        &all,
        typing(&asked, |_| ("event", 0.9)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(asked.get(), 1);
    // Gone from the folders' passages for one map: what was found in it is forgotten.
    assert_eq!(forget_gone(&store, &[]).unwrap(), 1);
    // Back: looked at again, not skipped as done.
    assert_eq!(forget_gone(&store, &all).unwrap(), 0);
    let r = find(
        &store,
        &ontology,
        BY,
        &all,
        typing(&asked, |_| ("event", 0.9)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((asked.get(), r.passages, r.written), (2, 1, 2), "{r:?}");
}

/// Found in the review of arc I2: under a new version (another model, ontology or rules) the
/// finding of the old one stood beside the new one's for good.
#[tokio::test(flavor = "current_thread")]
async fn a_new_versions_finding_takes_back_the_old_ones() {
    let (_f, _d, store) = folder(&[("notice.md", POSTPONED)]);
    let ontology = Ontology::base();
    let asked = Cell::new(0);
    find(
        &store,
        &ontology,
        BY,
        &passages(&store),
        typing(&asked, |_| ("event", 0.9)),
        &|| false,
    )
    .await
    .unwrap();
    let newer = FoundBy {
        model: "decider:newer",
        under: "v1",
        cause_clauses: true,
    };
    // The newer model finds only the inspection a thing of its own.
    find(
        &store,
        &ontology,
        newer,
        &passages(&store),
        typing(&asked, |i| match i.contains("inspection") {
            true => ("event", 0.9),
            false => ("none", 0.9),
        }),
        &|| false,
    )
    .await
    .unwrap();
    let doc = cc_ingest::documents(&store).unwrap().remove(0);
    let standing = standing_parts(&store, &doc.id, &passages(&store)).unwrap();
    assert_eq!(standing.len(), 1, "only the newer version's finding stands");
    let graph = Graph::new(&store).unwrap();
    graph.retract_stale(&doc.id, &standing).unwrap();
    let names: Vec<String> = graph
        .mentions_in(&doc.id, 0, 1000)
        .unwrap()
        .into_iter()
        .map(|(n, _, _)| n.name)
        .collect();
    assert_eq!(names, vec!["the safety inspection failed"]);
}

/// Found in the review of arc I2: the requests that failed as the decision model went away were
/// counted as the passages' own tries, and three outages left them failed for good.
#[tokio::test(flavor = "current_thread")]
async fn tries_failed_as_the_decision_model_went_away_are_given_back() {
    let (_f, _d, store) = folder(&[
        ("a.md", POSTPONED),
        (
            "b.md",
            "The ferry was cancelled because the harbour wall cracked.",
        ),
    ]);
    let calls = Cell::new(0);
    let going = async |_s: &str, _a: &[FocusAsk]| -> Result<FocusSaid, Entry> {
        calls.set(calls.get() + 1);
        match calls.get() {
            1 => Err(Entry::new("test/unreachable", "Unreachable.", "Try again.")),
            _ => Err(Entry::new(
                cc_catalogue::DECISION_AWAY,
                "Away.",
                "Try again.",
            )),
        }
    };
    let all = passages(&store);
    let r = find(&store, &Ontology::base(), BY, &all, going, &|| false)
        .await
        .unwrap();
    assert_eq!((r.failed, r.left), (0, 2), "{r:?}");
    let version = found_version(BY.under, BY.model);
    assert_eq!(
        waiting(&store, &all, &version, None).unwrap().len(),
        2,
        "both wait, neither tried"
    );
    let left: Vec<i64> = all
        .iter()
        .map(|c| {
            looked_at(&store, &c.doc_id, &passage_item(&c.text), &version)
                .unwrap()
                .1
        })
        .collect();
    assert_eq!(left, [0, 0]);
}

/// S419, from arc I2's look: words of consequence join two clauses straight after a comma or a
/// semicolon, and nowhere else.
#[test]
fn a_word_of_consequence_after_a_comma_joins_two_clauses_and_nowhere_else() {
    let found = texts("The supplier raised its prices, so Harbour Glass cut the autumn order.");
    assert!(
        found.contains(&("The supplier raised its prices".into(), Rule::Clause)),
        "{found:?}"
    );
    assert!(
        found.contains(&("Harbour Glass cut the autumn order".into(), Rule::Clause)),
        "{found:?}"
    );
    let found = texts("The crane broke down; therefore the ferry was cancelled.");
    assert!(
        found.contains(&("The crane broke down".into(), Rule::Clause)),
        "{found:?}"
    );
    assert!(
        found.contains(&("the ferry was cancelled".into(), Rule::Clause)),
        "{found:?}"
    );
    // "As a result of" is the join it always was, with its cause after it.
    let found = texts("The opening moved as a result of the strike at the port.");
    assert!(
        found.contains(&("the strike at the port".into(), Rule::Clause)),
        "{found:?}"
    );
    // A comma straight after the word of consequence ends no clause (the review of arc I3); after
    // any other join the next break still ends it, so an aside after "because" is no clause.
    let found = texts("The crane broke down; therefore, the ferry was cancelled.");
    assert!(
        found.contains(&("the ferry was cancelled".into(), Rule::Clause)),
        "{found:?}"
    );
    let found = texts("Prices rose, so many customers left.");
    assert!(
        found.contains(&("many customers left".into(), Rule::Clause)),
        "{found:?}"
    );
    // "So long" is a consequence unless "as" follows (the fourth review of arc I3).
    let found = texts("The bridge closed, so long queues formed at the ferry.");
    assert!(
        found.contains(&("long queues formed at the ferry".into(), Rule::Clause)),
        "{found:?}"
    );
    let found = texts("The ferry was cancelled because, in March, the crane broke.");
    assert!(
        !found.contains(&("in March".into(), Rule::Clause)),
        "{found:?}"
    );
    for text in [
        "So far the museum has opened twice this year.",
        "We packed glass, cups, and so on for the move.",
        "The museum is so busy in summer that it opens late.",
        "The museum opened, so far this year, on twelve Sundays.",
        "The museum was, so to speak, half open.",
        "Members may borrow cups, so long as they return them.",
    ] {
        let found = texts(text);
        assert!(
            !found.iter().any(|(_, r)| *r == Rule::Clause),
            "{text}: {found:?}"
        );
    }
}

/// S427: a log's short months are dates, and each is one thing with the date written out; a
/// possessive names its person; a pronoun names no one.
#[test]
fn a_short_month_a_possessive_and_a_pronoun_are_read_for_what_they_are() {
    let text = "On 6 Feb 2026 I'd met Helen's builder, and We told Tom Pryce on 6 February 2026.";
    let found = candidates(text);
    let dates: Vec<String> = found
        .iter()
        .filter(|c| c.rule == Rule::Date)
        .map(|c| spelled(&c.text))
        .collect();
    assert_eq!(dates, ["6 February 2026", "6 February 2026"]);
    for (short, full) in [
        ("16 Sept", "16 September"),
        ("Mar 3, 2026", "March 3, 2026"),
        ("7 May", "7 May"),
        ("2026-03-03", "2026-03-03"),
    ] {
        assert_eq!(spelled(short), full);
    }
    let names: Vec<&str> = found
        .iter()
        .filter(|c| c.rule == Rule::Name)
        .map(|c| c.text.as_str())
        .collect();
    assert!(
        names.contains(&"Helen") && names.contains(&"Tom Pryce"),
        "{names:?}"
    );
    assert!(
        !names.iter().any(|n| ["I'd", "We", "I"].contains(n)),
        "{names:?}"
    );
}

/// S446: where the passages stand counts each once, under the first of read, failed, put off and
/// waiting that holds, whatever build read it; a passage not read is none of the read ones: one
/// whose causes wait or failed is not read, and the causes step's record alone reads none.
#[test]
fn each_passage_stands_as_one_of_read_failed_put_off_or_waiting() {
    let (_folder, _data, store) = folder(&[
        ("a.md", "Ada Byron opened the gallery."),
        ("b.md", "The inspection failed twice."),
        ("c.md", "A list of shelf brackets."),
        ("d.md", "The board met in March."),
        ("e.md", "Nothing has looked at this one."),
        ("f.md", "Read, though its part was once put off."),
        (
            "g.md",
            "Its things were found and its causes never answered.",
        ),
        (
            "h.md",
            "Its things were found and its causes are yet to be read.",
        ),
    ]);
    store.migrate(FOUND_MIGRATIONS).unwrap();
    let passages = passages(&store);
    assert_eq!(passages.len(), 8);
    let of = |name: &str| {
        let doc = cc_ingest::documents(&store)
            .unwrap()
            .into_iter()
            .find(|d| d.path == name)
            .unwrap();
        passages.iter().find(|c| c.doc_id == doc.id).unwrap()
    };
    let (a, b, c, d) = (of("a.md"), of("b.md"), of("c.md"), of("d.md"));
    let (e, f, g, h) = (of("e.md"), of("f.md"), of("g.md"), of("h.md"));
    let item = |c: &Chunk| passage_item(&c.text);
    // The one stretch of a document's text the causes step reads.
    let stretch = |c: &Chunk| {
        let mut all = crate::causes::of_document(&store, &c.doc_id).unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0).item()
    };
    // Read, for things and for causes, under another build of the model than today's: what it
    // found still stands.
    let other = format!("{}|build #2", found_version("v", "decider"));
    let others_causes = format!("{}|build #2", crate::causes::causes_version("v", "decider"));
    assert!(other.starts_with(FOUND) && others_causes.starts_with(CAUSES));
    for read in [a, f] {
        record(&store, (&read.doc_id, &item(read), &other), true, 1, None).unwrap();
        let causes = (&*read.doc_id, &*stretch(read), &*others_causes);
        record(&store, causes, true, 0, None).unwrap();
    }
    let now = found_version("v", "decider");
    let causes_now = crate::causes::causes_version("v", "decider");
    for _ in 0..TRIES_MOST {
        record(&store, (&b.doc_id, &item(b), &now), false, 0, Some("no")).unwrap();
    }
    // One failed try leaves tries: the passage is put off with its part, not failed.
    record(&store, (&c.doc_id, &item(c), &now), false, 0, Some("no")).unwrap();
    // The causes step's record of a text is no reading of the passage for things.
    record(&store, (&e.doc_id, &stretch(e), &causes_now), true, 2, None).unwrap();
    // Things found, and the causes failed at every try, or not read yet.
    for found in [g, h] {
        record(&store, (&found.doc_id, &item(found), &now), true, 1, None).unwrap();
    }
    for _ in 0..TRIES_MOST {
        let causes = (&*g.doc_id, &*stretch(g), &*causes_now);
        record(&store, causes, false, 0, Some("no")).unwrap();
    }
    let kept = |c: &Chunk, reason: &str| crate::reader::queue::Kept {
        doc_id: c.doc_id.clone(),
        start: c.start,
        end: c.end,
        item: item(c),
        reason: reason.to_string(),
        why: String::new(),
        priority: 0,
        deferred_at: 0,
    };
    let put_off = [kept(c, "low"), kept(f, "low")];
    // A part the chat model read holds one passage nothing else looked at.
    let asked = std::cell::RefCell::new(Vec::new());
    let parts_read = |doc: &str| {
        asked.borrow_mut().push(doc.to_string());
        Ok(match doc == d.doc_id {
            true => vec![(d.start, d.end)],
            false => Vec::new(),
        })
    };
    let stands = standing(&store, &passages, true, &parts_read, &put_off).unwrap();
    // A document's parts are asked for only where the decision model's records do not show its
    // passage as read.
    let mut asked = asked.into_inner();
    asked.sort();
    let mut unsettled: Vec<String> = [b, c, d, e, g, h]
        .iter()
        .map(|c| c.doc_id.clone())
        .collect();
    unsettled.sort();
    assert_eq!(asked, unsettled);
    assert_eq!(
        stands,
        Standing {
            passages: 8,
            skimmed: 0,
            // a and f by the decision model, d by the chat model.
            read: 3,
            // b for its things, g for its causes.
            failed: 2,
            put_off: vec![("low".to_string(), 1)],
            // e and h.
            waiting: 2,
        }
    );
    let n: usize = stands.put_off.iter().map(|(_, n)| n).sum();
    assert_eq!(stands.read + stands.failed + n + stands.waiting, 8);
    // Where causes are not read apart, things found is read.
    let none = |_: &str| Ok(Vec::new());
    let apart = standing(&store, &passages, false, &none, &put_off).unwrap();
    assert_eq!((apart.read, apart.failed, apart.waiting), (4, 1, 2));
}

/// S446: with every record under the versions a map runs with, and no part read by the chat model,
/// where the passages stand is what the map's own report counts, bucket for bucket.
#[test]
fn where_the_passages_stand_agrees_with_the_maps_report_under_one_build() {
    let (_folder, _data, store) = folder(&[
        ("a.md", "Ada Byron opened the gallery."),
        ("b.md", "The inspection failed twice."),
        ("c.md", "A list of shelf brackets."),
        ("e.md", "Nothing has looked at this one."),
        (
            "g.md",
            "Its things were found and its causes never answered.",
        ),
        (
            "h.md",
            "Its things were found and its causes are yet to be read.",
        ),
        ("n.md", "Read, and nothing in it reports a cause."),
    ]);
    store.migrate(FOUND_MIGRATIONS).unwrap();
    let passages = passages(&store);
    let of = |name: &str| {
        let doc = cc_ingest::documents(&store)
            .unwrap()
            .into_iter()
            .find(|d| d.path == name)
            .unwrap();
        passages.iter().find(|c| c.doc_id == doc.id).unwrap()
    };
    let item = |c: &Chunk| passage_item(&c.text);
    let stretch = |c: &Chunk| {
        crate::causes::of_document(&store, &c.doc_id)
            .unwrap()
            .remove(0)
            .item()
    };
    let now = found_version("v", "decider");
    let causes_now = crate::causes::causes_version("v", "decider");
    let things =
        |c: &Chunk, done: bool| record(&store, (&c.doc_id, &item(c), &now), done, 1, None).unwrap();
    let causes = |c: &Chunk, done: bool, told: usize| {
        record(
            &store,
            (&c.doc_id, &stretch(c), &causes_now),
            done,
            told,
            None,
        )
        .unwrap()
    };
    let (a, b, c, g, h, n) = (
        of("a.md"),
        of("b.md"),
        of("c.md"),
        of("g.md"),
        of("h.md"),
        of("n.md"),
    );
    things(a, true);
    causes(a, true, 2);
    things(n, true);
    causes(n, true, 0);
    things(c, false);
    things(g, true);
    things(h, true);
    for _ in 0..TRIES_MOST {
        things(b, false);
        causes(g, false, 0);
    }
    let put_off = [crate::reader::queue::Kept {
        doc_id: c.doc_id.clone(),
        start: c.start,
        end: c.end,
        item: item(c),
        reason: "low".to_string(),
        why: String::new(),
        priority: 0,
        deferred_at: 0,
    }];
    let ranges = [(c.doc_id.clone(), c.start, c.end)];
    let none = |_: &str| Ok(Vec::new());
    let stands = standing(&store, &passages, true, &none, &put_off).unwrap();
    let report = backlog(&store, &passages, (Some(&now), Some(&causes_now)), &ranges).unwrap();
    assert_eq!(
        (
            stands.passages,
            stands.skimmed,
            stands.read,
            stands.failed,
            stands.put_off.iter().map(|(_, n)| n).sum::<usize>(),
            stands.waiting
        ),
        (
            report.indexed,
            report.skimmed,
            report.enriched,
            report.failed,
            report.put_off,
            report.waiting
        )
    );
    assert_eq!(
        (stands.read, stands.failed, stands.waiting),
        (2, 2, 2),
        "{stands:?}"
    );
}
