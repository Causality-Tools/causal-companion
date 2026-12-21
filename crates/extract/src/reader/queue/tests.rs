//! The queue (S363): the priority as the weighted sum, a reading ended at each of its caps, the floors
//! and the repeatable sample read whatever their scores, what is not read kept with its reason and
//! taken up by a later reading, and no work twice. Every file is made up, and the decision model and
//! the chat model are scripted: nothing here says how a real model reads.

use super::*;
use crate::reader::{SkimAsk, SkimBy, SkimSaid, skim};
use cc_catalogue::Entry as Problem;
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use serde_json::Value;
use std::cell::{Cell, RefCell};

/// An entry nothing is known of: one part of `doc`, a hundred tokens long.
fn entry(doc: &str, seq: usize) -> Entry {
    Entry {
        doc_id: doc.into(),
        path: format!("{doc}.md"),
        start: seq * 1_000,
        end: seq * 1_000 + 900,
        item: format!("{doc}-{seq}"),
        seq,
        tokens: 100,
        signs: Signs::default(),
        low: None,
        skimmed: true,
        wants_neighbours: false,
        floor: false,
        put_off_before: None,
        date: None,
        done: false,
    }
}

fn low(mut e: Entry) -> Entry {
    e.low = Some("the skim scored it low".into());
    e.signs.relevance = Some(100);
    e.signs.support = Some(100);
    e
}

/// A low entry of `doc` at `seq` that is, or is not, one of the repeatable sample.
fn low_sampled(doc: &str, seq: usize, in_sample: bool) -> Entry {
    let mut e = low(entry(doc, seq));
    e.item = (0..)
        .map(|n| format!("{doc}-{seq}-{n}"))
        .find(|item| sampled(doc, item) == in_sample)
        .expect("one of them");
    e
}

fn names(read: &[Planned]) -> Vec<&str> {
    read.iter().map(|p| p.entry.item.as_str()).collect()
}

fn reasons(plan: &Plan) -> Vec<(&str, &'static str)> {
    plan.deferred
        .iter()
        .map(|d| (d.entry.item.as_str(), d.reason.key()))
        .collect()
}

/// S363, criterion 1: the priority is the weighted sum of the signs, less the cost of reading, with
/// the spread of sources and recency; unknown counts half; and the weights are the one place a sign's
/// worth is set.
#[test]
fn the_priority_is_the_weighted_sum_and_orders_the_reading() {
    let caps = Caps::default();
    let mut causal = entry("a", 0);
    causal.signs.support = Some(900);
    causal.signs.relevance = Some(800);
    let mut contradicting = entry("b", 0);
    contradicting.signs.contradiction = Known::Scored(1000);
    let unknown = entry("c", 0);
    let mut dull = entry("d", 0);
    dull.signs.support = Some(100);
    dull.signs.relevance = Some(100);
    let all = vec![
        dull.clone(),
        unknown.clone(),
        contradicting.clone(),
        causal.clone(),
    ];
    let plan = plan(all.clone(), &caps, &WEIGHTS, false);
    assert_eq!(names(&plan.read), ["a-0", "b-0", "c-0", "d-0"]);
    // The sum itself, for the first: every sign at its weight, unknown at a half, the cost of a
    // hundred tokens against it, a document's best part whole, and no date to tell recency by.
    let w = WEIGHTS;
    let sum =
        w.relevance * 0.8 + w.gap * 0.5 + w.contradiction * 0.5 + w.novelty * 0.5 + w.support * 0.9
            - w.cost * (100.0 / 3_000.0)
            + w.spread
            + w.recency * 0.5;
    assert_eq!(plan.read[0].priority, (sum * 1000.0).round() as i64);
    assert!(plan.deferred.is_empty(), "nothing is put off by its order");

    // A weight is what a sign is worth: with contradiction counting for much more, it goes first.
    let heavier = Weights {
        contradiction: 3.0,
        ..WEIGHTS
    };
    let plan = super::plan(all, &caps, &heavier, false);
    assert_eq!(names(&plan.read)[0], "b-0");

    // A spread of sources: a document's second part counts for less than another's first, all else
    // equal; and a newer document goes ahead of an older one.
    let mut newer = entry("y", 0);
    newer.date = Some("2026-03-01".into());
    let mut older = entry("x", 0);
    older.date = Some("2025-03-01".into());
    let mut second = entry("y", 1);
    second.date = newer.date.clone();
    let plan = super::plan(vec![second, older, newer], &caps, &WEIGHTS, false);
    assert_eq!(names(&plan.read), ["y-0", "x-0", "y-1"]);
}

/// S363: no work twice. An entry is one source, revision, range and context: given twice it is
/// planned once, and one already read is asked nothing.
#[test]
fn an_entry_is_planned_once_and_one_already_read_not_at_all() {
    let mut read_before = entry("a", 1);
    read_before.done = true;
    let plan = plan(
        vec![entry("a", 0), entry("a", 0), read_before],
        &Caps::default(),
        &WEIGHTS,
        true,
    );
    assert_eq!(names(&plan.read), ["a-0"]);
    assert_eq!((plan.already, plan.deferred.len()), (1, 0));
}

/// S363, criterion 2: the cap on candidates ends a reading. The floors are kept first, then the
/// cap's share for what was put off before, then the rest by priority; what is past the cap is put
/// off with that reason.
#[test]
fn a_reading_ends_at_its_cap_on_parts() {
    let caps = Caps {
        candidates: 3,
        ..Caps::default()
    };
    let mut best = entry("a", 0);
    best.signs.support = Some(1000);
    let mut next = entry("b", 0);
    next.signs.support = Some(800);
    let mut floor = low(entry("c", 0));
    floor.floor = true;
    let mut waited = low(entry("d", 0));
    waited.put_off_before = Some(1_700_000_000);
    let mut also = entry("e", 0);
    also.signs.support = Some(700);
    let plan = plan(
        vec![also, waited, floor, next, best],
        &caps,
        &WEIGHTS,
        false,
    );
    assert_eq!(plan.read.len(), 3, "the cap");
    // The low floor and the one part put off before are kept though both score lowest; one place
    // is left, and the highest priority takes it.
    assert_eq!(names(&plan.read), ["a-0", "c-0", "d-0"]);
    assert_eq!(
        reasons(&plan),
        [("b-0", "candidates"), ("e-0", "candidates")]
    );
}

/// S363, criterion 2: the cap on tokens ends a reading.
#[test]
fn a_reading_ends_at_its_cap_on_tokens() {
    let caps = Caps {
        tokens: 250,
        ..Caps::default()
    };
    let mut a = entry("a", 0);
    a.signs.support = Some(900);
    let mut b = entry("b", 0);
    b.signs.support = Some(800);
    let mut c = entry("c", 0);
    c.signs.support = Some(700);
    let plan = plan(vec![c, b, a], &caps, &WEIGHTS, false);
    assert_eq!(names(&plan.read), ["a-0", "b-0"], "200 of 250 tokens");
    assert_eq!(reasons(&plan), [("c-0", "tokens")]);
}

/// A document of five parts: the first needs the parts beside it, the rest are low, need theirs in
/// turn, and are none of the sample.
fn chain() -> Vec<Entry> {
    let mut first = entry("a", 0);
    first.signs.support = Some(900);
    first.wants_neighbours = true;
    let mut out = vec![first];
    for seq in 1..5 {
        let mut e = low_sampled("a", seq, false);
        e.wants_neighbours = true;
        out.push(e);
    }
    out
}

fn why_of(plan: &Plan, seq: usize) -> Option<&Why> {
    plan.read
        .iter()
        .find(|p| p.entry.seq == seq)
        .map(|p| &p.why)
}

/// S363, criterion 2: the cap on depth ends the following of neighbours. A part fetched for the part
/// beside it may ask for its own neighbour, and no further than the cap.
#[test]
fn a_reading_ends_at_its_cap_on_depth() {
    let caps = Caps {
        depth: 2,
        ..Caps::default()
    };
    let plan = plan(chain(), &caps, &WEIGHTS, true);
    assert_eq!(why_of(&plan, 1), Some(&Why::Neighbour), "depth 1");
    assert_eq!(why_of(&plan, 2), Some(&Why::Neighbour), "depth 2");
    assert_ne!(why_of(&plan, 3), Some(&Why::Neighbour), "past the cap");
    assert_eq!(plan.neighbours_refused, 1);
    let shallow = Caps {
        depth: 1,
        ..Caps::default()
    };
    let plan = super::plan(chain(), &shallow, &WEIGHTS, true);
    assert_eq!(why_of(&plan, 1), Some(&Why::Neighbour));
    assert_ne!(why_of(&plan, 2), Some(&Why::Neighbour));
}

/// S363, criterion 2: the cap on neighbours ends the fetching of them.
#[test]
fn a_reading_ends_at_its_cap_on_neighbours() {
    let caps = Caps {
        depth: 9,
        neighbours: 1,
        ..Caps::default()
    };
    let plan = plan(chain(), &caps, &WEIGHTS, true);
    let fetched = plan.read.iter().filter(|p| p.why == Why::Neighbour).count();
    assert_eq!((fetched, plan.neighbours_refused), (1, 1));
}

/// S363, criterion 2: the cap on time ends a reading. Every document still has its turn, so its
/// records are kept right, and a part planned for a turn past the cap is put off with that reason.
#[test]
fn a_reading_ends_at_its_cap_on_time() {
    let caps = Caps {
        time: Duration::from_secs(60),
        ..Caps::default()
    };
    let mut a = entry("a", 0);
    a.signs.support = Some(900);
    let b = entry("b", 0);
    let docs = ["b".to_string(), "a".to_string(), "c".to_string()];
    let plan = plan(vec![b, a], &caps, &WEIGHTS, false);
    let mut walk = Walk::new(Some(plan), false, &docs, &caps);
    // The document with the highest-priority part goes first, whatever the folder's order.
    let first = walk.next(Duration::from_secs(1)).unwrap();
    walk.read(&first, &[]);
    assert_eq!(first.doc_id, "a");
    assert_eq!(first.parts.order, [(0, 900)]);
    assert!(first.parts.not_now.is_empty());
    // Past the cap: the turn still comes, with its part left for later.
    let second = walk.next(Duration::from_secs(61)).unwrap();
    assert_eq!(second.doc_id, "b");
    assert!(second.parts.order.is_empty());
    assert!(second.parts.not_now.contains(&(0, 900)));
    assert_eq!(walk.left(), 1);
    assert_eq!(walk.next(Duration::from_secs(62)).unwrap().doc_id, "c");
    assert!(walk.next(Duration::from_secs(63)).is_none());
    let (report, left) = walk.finish().unwrap();
    assert_eq!(report.taken, 1);
    assert_eq!(report.deferred.get("time"), Some(&1));
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].reason, PutOff::Time);
    assert!(
        report
            .words()
            .contains("1 part is put off and kept for a later reading: 1 left when the reading's time ran out."),
        "{}",
        report.words()
    );
}

/// With no plan a reading takes every document whole, in the folder's order, and nothing ends it.
#[test]
fn a_reading_with_no_plan_reads_every_document_as_before() {
    let docs = ["b".to_string(), "a".to_string()];
    let mut walk = Walk::new(None, false, &docs, &Caps::default());
    for d in ["b", "a"] {
        let turn = walk.next(Duration::from_secs(1_000_000)).unwrap();
        assert_eq!(turn.doc_id, d);
        assert_eq!(turn.parts, PartPlan::default());
    }
    assert!(walk.finish().is_none());
}

/// S363, criterion 2: the cap on retries ends the asking again of a request that fails. The skim's
/// requests take it from the reading's caps.
#[tokio::test(flavor = "current_thread")]
async fn a_request_that_fails_is_asked_again_only_as_often_as_the_cap() {
    let folder = TempDir::new("queue-retries").unwrap();
    std::fs::write(
        folder.path().join("cases.md"),
        "The display cases arrive on 27 March.",
    )
    .unwrap();
    let (_data, store) = temp_project("queue-retries").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    let caps = Caps {
        retries: 3,
        ..Caps::default()
    };
    let asked = Cell::new(0usize);
    let failing = async |_: &str, _: &[SkimAsk], _: &str| -> Result<SkimSaid, Problem> {
        asked.set(asked.get() + 1);
        Err(Problem::new(
            "models/bad-answer",
            "A reply failed its checks.",
            "Try again.",
        ))
    };
    let by = SkimBy {
        model: "decider:test",
        digest: "",
        host: "a mock, not the model",
        retries: caps.retries,
        at_once: 1,
        only: None,
        novelty: true,
    };
    let unread = BTreeSet::new();
    let r = skim(
        &store,
        &Ontology::base(),
        by,
        &unread,
        &failing,
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(asked.get(), 4, "once, and three times again");
    assert_eq!(r.failed, 1);
}

/// S363, criterion 3: a floor is read whatever the skim scored it, and so is a repeatable sample of
/// the low parts: the same parts every time, each reported.
#[test]
fn the_floors_and_a_repeatable_sample_are_read_whatever_their_scores() {
    let mut opening = low_sampled("a", 0, false);
    opening.floor = true;
    let mut all = vec![opening];
    for seq in 1..40 {
        all.push(low_sampled("a", seq, seq % 10 == 0));
    }
    let mut good = entry("b", 0);
    good.signs.support = Some(900);
    all.push(good);
    let caps = Caps::default();
    let plan = plan(all.clone(), &caps, &WEIGHTS, true);
    let of = |why: Why| -> Vec<usize> {
        let mut seqs: Vec<usize> = plan
            .read
            .iter()
            .filter(|p| p.why == why)
            .map(|p| p.entry.seq)
            .collect();
        seqs.sort();
        seqs
    };
    assert_eq!(of(Why::Floor), [0]);
    assert_eq!(of(Why::Sample), [10, 20, 30]);
    // The share kept for coverage: a tenth of the five read, so one more low part.
    assert_eq!(of(Why::Coverage).len(), 1);
    assert_eq!(plan.deferred.len(), 35);
    assert!(plan.deferred.iter().all(|d| d.reason.key() == "low"));
    assert_eq!(
        super::plan(all.clone(), &caps, &WEIGHTS, true),
        plan,
        "the same plan from the same queue"
    );
    // The report says each.
    let docs = ["a".to_string(), "b".to_string()];
    let mut walk = Walk::new(Some(plan), true, &docs, &caps);
    while let Some(turn) = walk.next(Duration::ZERO) {
        walk.read(&turn, &[]);
    }
    let (report, _) = walk.finish().unwrap();
    assert_eq!(
        (report.taken, report.floors, report.sampled, report.coverage),
        (6, 1, 3, 1)
    );
    assert_eq!(report.put_off(), 35);
    let words = report.words();
    for said in [
        "The reading took 6 parts in the order the skim gave them",
        "1 scored low and read as a document's opening, closing or section start",
        "3 scored low and read as the sample",
        "1 scored low and read for coverage",
        "35 parts are put off and kept for a later reading: 35 scored low by the skim.",
    ] {
        assert!(words.contains(said), "{words}");
    }
    // Where low parts are only read last, every one of them is read.
    let plan = super::plan(all, &caps, &WEIGHTS, false);
    assert_eq!((plan.read.len(), plan.deferred.len()), (41, 0));
    assert_eq!(plan.read[0].entry.doc_id, "b", "the low ones last");
}

const DECIDED: &str = "Helen Okafor decided on 24 February to postpone the opening, because the glass furnace had failed.";
const REOPENED: &str = "Helen Okafor decided to open the exhibition on 3 April instead.";

/// A folder of one long made-up report: a decision, some forty thousand characters of stock list,
/// and a second decision. Its opening and its closing are floors; the parts between hold neither.
fn long_report() -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("queue-folder").unwrap();
    let mut text = format!("{DECIDED}\n\n");
    for n in 0..600 {
        text.push_str(&format!(
            "Stock list line {n}: Helen Okafor counted the plain shelf brackets in bay {n}.\n\n"
        ));
    }
    text.push_str(REOPENED);
    std::fs::write(folder.path().join("report.md"), text).unwrap();
    let (data, store) = temp_project("queue").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    (folder, data, store)
}

/// A scripted skim: a passage with a decision scores high, a stock list low.
async fn skimmed(store: &ProjectStore) {
    let ask = async |state: &str, asks: &[SkimAsk], _revision: &str| -> Result<SkimSaid, Problem> {
        let passage = state.split("Passage:\n").nth(1).unwrap_or_default();
        let high = passage.contains("decided");
        Ok(SkimSaid::Answers(
            asks.iter()
                .map(|q| {
                    let v = match q.name.as_str() {
                        "neighbours" | "unnamed" | "deep" | "contradicts" => 0.1,
                        _ if high => 0.9,
                        _ => 0.1,
                    };
                    (q.name.clone(), v)
                })
                .collect(),
        ))
    };
    let by = SkimBy {
        model: "decider:test",
        digest: "",
        host: "a mock, not the model",
        retries: 0,
        at_once: 4,
        only: None,
        novelty: true,
    };
    let unread: BTreeSet<String> = cc_ingest::documents(store)
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    let r = skim(
        store,
        &Ontology::base(),
        by,
        &unread,
        &ask,
        |_, _| {},
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(r.failed + r.too_long, 0);
}

/// One reading of the folder: planned, walked, each document read as planned by a scripted chat
/// model, and what it left kept. Gives the report and the parts the chat model was sent.
async fn read(
    store: &ProjectStore,
    caps: &Caps,
    put_off_low: bool,
    sent: &RefCell<Vec<String>>,
) -> (ReadingReport, crate::ExtractReport) {
    let ontology = Ontology::base();
    let plan = plan(
        entries(store, &ontology, Passes::One, MAP).unwrap(),
        caps,
        &WEIGHTS,
        put_off_low,
    );
    let docs: Vec<String> = cc_ingest::folder_documents(store)
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    let mut walk = Walk::new(Some(plan), put_off_low, &docs, caps);
    let call = async |_: &str, user: &str, _: &Value| {
        sent.borrow_mut().push(user.to_string());
        Ok::<_, Problem>(
            r#"{"entities":[{"type":"PERSON","name":"Helen Okafor","quote":"Helen Okafor"}],"relations":[]}"#
                .to_string(),
        )
    };
    let mut extracted = crate::ExtractReport::default();
    while let Some(turn) = walk.next(Duration::ZERO) {
        let r = crate::extract_document_planned(
            store,
            &turn.doc_id,
            &ontology,
            Passes::One,
            &turn.parts,
            &call,
            |_| {},
        )
        .await
        .unwrap();
        extracted.parts_done += r.parts_done;
        extracted.parts_skipped += r.parts_skipped;
        extracted.parts_deferred += r.parts_deferred;
        extracted.nodes_added += r.nodes_added;
        extracted.merged += r.merged;
        extracted.retracted.absorb(r.retracted);
        walk.read(&turn, &[]);
    }
    let (report, left) = walk.finish().unwrap();
    keep_deferred(store, &ontology, Passes::One, MAP, &left).unwrap();
    (report, extracted)
}

/// S363, criteria 3 and 4, end to end on a store: the parts holding the report's opening and its
/// closing are read; the low parts between are put off but for the sample and the share for
/// coverage, each kept with its reason; a part put off stays owed and its document's reading is not
/// replaced; and each later reading takes up what was put off, the longest waiting first, until none
/// is left, asking about no part twice.
#[tokio::test(flavor = "current_thread")]
async fn what_is_not_read_is_kept_with_its_reason_and_taken_up_by_a_later_reading() {
    let (_f, _d, store) = long_report();
    skimmed(&store).await;
    let ontology = Ontology::base();
    let doc = cc_ingest::documents(&store).unwrap().remove(0).id;
    let all = entries(&store, &ontology, Passes::One, MAP).unwrap();
    assert!(all.len() >= 5, "a report of several parts: {}", all.len());
    let floors: Vec<usize> = all.iter().filter(|e| e.floor).map(|e| e.seq).collect();
    assert_eq!(floors, [0, all.len() - 1], "its opening and its closing");
    assert!(all[0].low.is_none(), "the decision is in the first part");
    let between: Vec<&Entry> = all.iter().filter(|e| !e.floor).collect();
    assert!(between.iter().all(|e| e.low.is_some()));
    let in_sample = between
        .iter()
        .filter(|e| sampled(&e.doc_id, &e.item))
        .count();

    let caps = Caps::default();
    let sent = RefCell::new(Vec::new());
    let (report, extracted) = read(&store, &caps, true, &sent).await;
    // The two floors, the sample, and one part for coverage; the rest put off.
    let taken = 2 + in_sample + 1;
    let put_off = all.len() - taken;
    assert!(put_off >= 1, "something is put off");
    assert_eq!(report.taken, taken);
    assert_eq!((report.sampled, report.coverage), (in_sample, 1));
    assert_eq!(report.deferred.get("low"), Some(&put_off));
    assert_eq!(extracted.parts_done, taken);
    assert_eq!(extracted.parts_deferred, put_off);
    assert_eq!(sent.borrow().len(), taken, "one call a part read");
    // Kept, each with its reason in words.
    let kept = deferred(&store, MAP).unwrap();
    assert_eq!(kept.len(), put_off);
    assert!(kept.iter().all(|k| k.reason == "low" && k.doc_id == doc));
    assert!(
        kept[0].why.contains("the skim scored each of its"),
        "{}",
        kept[0].why
    );
    // Still owed: a part put off is no part read.
    assert_eq!(
        crate::parts_owed(&store, &doc, &ontology, Passes::One).unwrap(),
        crate::Owed::Untried
    );

    // Later readings: each takes up a share of what was put off, and asks about nothing twice.
    let mut left = put_off;
    let mut readings = 0;
    while left > 0 {
        readings += 1;
        assert!(readings <= put_off, "every reading takes one up");
        let before = sent.borrow().len();
        let (report, extracted) = read(&store, &caps, true, &sent).await;
        assert_eq!(report.taken, 1, "the share for coverage: one part");
        assert_eq!(report.taken_up, 1, "and it is one put off before");
        assert_eq!(extracted.parts_done, 1);
        assert_eq!(sent.borrow().len(), before + 1);
        // What the readings before wrote stands: a later reading of a part put off takes none of
        // it back, the last of them included, when the document is at last read whole.
        assert_eq!(extracted.retracted, cc_graph::Retracted::default());
        left -= 1;
        assert_eq!(deferred(&store, MAP).unwrap().len(), left);
    }
    assert_eq!(
        crate::parts_owed(&store, &doc, &ontology, Passes::One).unwrap(),
        crate::Owed::Nothing
    );
    // No part of the report was sent twice.
    let sent = sent.borrow();
    let once: BTreeSet<&String> = sent.iter().collect();
    assert_eq!(once.len(), sent.len());
    assert_eq!(sent.len(), all.len());
}

/// S363, criterion 4: where low parts are only read last, a reading under a cap puts off what is
/// past it, and the next reading takes it all up.
#[tokio::test(flavor = "current_thread")]
async fn a_reading_cut_by_a_cap_is_finished_by_the_next() {
    let (_f, _d, store) = long_report();
    skimmed(&store).await;
    let all = entries(&store, &Ontology::base(), Passes::One, MAP)
        .unwrap()
        .len();
    let sent = RefCell::new(Vec::new());
    let capped = Caps {
        candidates: 2,
        ..Caps::default()
    };
    let (report, _) = read(&store, &capped, false, &sent).await;
    assert_eq!(report.taken, 2);
    assert_eq!(report.deferred.get("candidates"), Some(&(all - 2)));
    assert_eq!(deferred(&store, MAP).unwrap().len(), all - 2);
    let (report, extracted) = read(&store, &Caps::default(), false, &sent).await;
    assert_eq!((report.taken, report.taken_up), (all - 2, all - 2));
    assert_eq!(report.already, 2);
    assert_eq!(report.put_off(), 0);
    assert_eq!(extracted.parts_skipped, 2, "read before: asked nothing");
    assert!(deferred(&store, MAP).unwrap().is_empty());
    assert!(report.words().ends_with("Nothing is put off."));
}

/// A turn the reading did not take up is not counted as taken: the month's budget held its document,
/// or its reading failed, and its parts stay owed.
#[test]
fn a_turn_that_is_not_read_is_not_counted_as_taken() {
    let caps = Caps::default();
    let mut waited = entry("b", 0);
    waited.put_off_before = Some(1_700_000_000);
    let docs = ["a".to_string(), "b".to_string()];
    let plan = plan(vec![entry("a", 0), waited], &caps, &WEIGHTS, false);
    let mut walk = Walk::new(Some(plan), false, &docs, &caps);
    let first = walk.next(Duration::ZERO).unwrap();
    walk.read(&first, &[]);
    // The second document has its turn, and is not read.
    let _held = walk.next(Duration::ZERO).unwrap();
    let (report, left) = walk.finish().unwrap();
    assert_eq!((report.taken, report.taken_up), (1, 0));
    assert!(left.is_empty(), "the queue put nothing off");

    // A part whose reading failed is not counted either: the rest of its document's turn is.
    let docs = ["a".to_string()];
    let both = super::plan(vec![entry("a", 0), entry("a", 1)], &caps, &WEIGHTS, false);
    let mut walk = Walk::new(Some(both), false, &docs, &caps);
    let turn = walk.next(Duration::ZERO).unwrap();
    walk.read(&turn, &[(1_000, 1_900)]);
    assert_eq!(walk.finish().unwrap().0.taken, 1);
}

/// S363, criterion 4: the record of deferred work stays true between readings. A reading stopped
/// before a put-off part's turn keeps its row, with the time it was first put off; and a reading
/// with no plan, which reads everything, leaves no row behind.
#[tokio::test(flavor = "current_thread")]
async fn deferred_work_outlives_a_stopped_reading_and_is_dropped_once_read() {
    let (_f, _d, store) = long_report();
    skimmed(&store).await;
    let ontology = Ontology::base();
    let sent = RefCell::new(Vec::new());
    let capped = Caps {
        candidates: 2,
        ..Caps::default()
    };
    read(&store, &capped, false, &sent).await;
    let before = deferred(&store, MAP).unwrap();
    assert!(before.len() >= 3);
    // Their first time is made old, so that it is told from a row written afresh.
    store
        .db()
        .exec("UPDATE reader_deferred SET deferred_at = 1700000000", &[])
        .unwrap();

    // A reading planned and stopped before any document's turn: nothing was read, nothing is lost.
    let plan = plan(
        entries(&store, &ontology, Passes::One, MAP).unwrap(),
        &Caps::default(),
        &WEIGHTS,
        false,
    );
    assert!(
        plan.deferred.is_empty(),
        "this one would have read them all"
    );
    let docs: Vec<String> = cc_ingest::folder_documents(&store)
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    let (_, left) = Walk::new(Some(plan), false, &docs, &Caps::default())
        .finish()
        .unwrap();
    keep_deferred(&store, &ontology, Passes::One, MAP, &left).unwrap();
    let after = deferred(&store, MAP).unwrap();
    assert_eq!(after.len(), before.len());
    assert!(after.iter().all(|k| k.deferred_at == 1_700_000_000));

    // A reading with no plan (no skim this time) reads the whole document: its rows go.
    let call = async |_: &str, _: &str, _: &Value| {
        Ok::<_, Problem>(
            r#"{"entities":[{"type":"PERSON","name":"Helen Okafor","quote":"Helen Okafor"}],"relations":[]}"#
                .to_string(),
        )
    };
    let mut walk = Walk::new(None, false, &docs, &Caps::default());
    while let Some(turn) = walk.next(Duration::ZERO) {
        crate::extract_document_planned(
            &store,
            &turn.doc_id,
            &ontology,
            Passes::One,
            &turn.parts,
            &call,
            |_| {},
        )
        .await
        .unwrap();
        walk.read(&turn, &[]);
    }
    assert!(walk.finish().is_none());
    keep_deferred(&store, &ontology, Passes::One, MAP, &[]).unwrap();
    assert!(deferred(&store, MAP).unwrap().is_empty());
}

/// S372, criterion 2: while the decision model does not answer, a part the skim holds no whole card
/// for is put off with that reason, a floor too, and nothing reads it in the skim's place. What was
/// skimmed is read as ever, and the reading's end says how many wait.
#[test]
fn with_the_decision_model_away_what_was_not_skimmed_is_put_off() {
    let caps = Caps::default();
    let mut floor = entry("a", 1);
    floor.skimmed = false;
    floor.floor = true;
    let mut other = entry("b", 0);
    other.skimmed = false;
    let mut read_before = entry("c", 0);
    read_before.skimmed = false;
    read_before.done = true;
    let plan = plan_unanswered(
        vec![entry("a", 0), floor, other, read_before],
        &caps,
        &WEIGHTS,
        false,
    );
    assert_eq!(
        plan.read
            .iter()
            .map(|p| p.entry.item.as_str())
            .collect::<Vec<_>>(),
        ["a-0"]
    );
    assert_eq!(plan.already, 1);
    assert_eq!(
        plan.deferred
            .iter()
            .map(|d| (d.entry.item.as_str(), d.reason.key()))
            .collect::<Vec<_>>(),
        [("a-1", "unanswered"), ("b-0", "unanswered")]
    );
    let docs = ["a".to_string(), "b".to_string(), "c".to_string()];
    let mut walk = Walk::new(Some(plan), false, &docs, &caps);
    let mut turns = Vec::new();
    while let Some(turn) = walk.next(Duration::ZERO) {
        walk.read(&turn, &[]);
        turns.push(turn);
    }
    // Each part put off is kept out of its document's reading.
    assert!(
        turns
            .iter()
            .any(|t| t.doc_id == "a" && t.parts.not_now.contains(&(1_000, 1_900)))
    );
    assert!(
        turns
            .iter()
            .any(|t| t.doc_id == "b" && t.parts.not_now.contains(&(0, 900)))
    );
    let (report, left) = walk.finish().unwrap();
    assert_eq!((report.taken, left.len()), (1, 2));
    assert!(
        report.words().contains(
            "2 parts are put off and kept for a later reading: 2 not skimmed, the decision model not answering."
        ),
        "{}",
        report.words()
    );
}

/// S390, criterion 2: a part needs its neighbours only where a passage at one of its edges does; a
/// passage inside it has them in the part already.
#[test]
fn neighbours_are_wanted_only_at_a_parts_edges() {
    let part = (100, 400);
    let sure = super::SURE_AT;
    assert!(super::wants_neighbours(
        part,
        &[(90, 200, sure), (200, 300, 0)]
    ));
    assert!(super::wants_neighbours(
        part,
        &[(200, 300, 0), (300, 400, sure)]
    ));
    assert!(!super::wants_neighbours(
        part,
        &[(100, 200, 0), (200, 300, 900), (300, 400, 0)]
    ));
    assert!(!super::wants_neighbours(part, &[(100, 200, sure - 1)]));
}

/// S390, criterion 2: a part put off never blocks taking back a changed document's reading. Once
/// the report's stock list is reworded, what its old wording alone wrote is taken back by the next
/// reading, though most of the new wording is put off; what the unchanged parts wrote stays.
#[tokio::test(flavor = "current_thread")]
async fn a_part_put_off_does_not_keep_a_changed_documents_old_reading() {
    let (folder, _d, store) = long_report();
    skimmed(&store).await;
    let sent = RefCell::new(Vec::new());
    let (_, first) = read(&store, &Caps::default(), false, &sent).await;
    assert_eq!(first.parts_deferred, 0, "read whole");
    let path = folder.path().join("report.md");
    let reworded = std::fs::read_to_string(&path)
        .unwrap()
        .replace("plain shelf brackets", "steel hooks");
    std::fs::write(&path, reworded).unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    skimmed(&store).await;
    let (_, second) = read(&store, &Caps::default(), true, &sent).await;
    assert!(second.parts_deferred > 0, "the new stock list is put off");
    assert!(
        second.retracted.evidence_links > 0,
        "the old wording's evidence is taken back: {:?}",
        second.retracted
    );
    let graph = cc_graph::Graph::new(&store).unwrap();
    let helen = cc_graph::NodeId::of("PERSON", "Helen Okafor");
    assert!(graph.node(&helen).unwrap().is_some(), "still in the map");
    assert!(
        !graph
            .evidence(&cc_graph::EvidenceOf::Node(helen))
            .unwrap()
            .is_empty(),
        "what the unchanged parts wrote stays"
    );
}

/// S390, criterion 1: with no skim card the caps still hold. The folder is read in its own order,
/// each document's parts in theirs, and what is past a cap is put off and said.
#[tokio::test(flavor = "current_thread")]
async fn with_no_card_the_caps_still_hold() {
    let (_f, _d, store) = long_report();
    let all = entries(&store, &Ontology::base(), Passes::One, MAP)
        .unwrap()
        .len();
    let sent = RefCell::new(Vec::new());
    let capped = Caps {
        candidates: 2,
        ..Caps::default()
    };
    let (report, extracted) = read(&store, &capped, false, &sent).await;
    assert!(!report.by_skim);
    assert_eq!(report.taken, 2);
    assert_eq!(report.deferred.get("candidates"), Some(&(all - 2)));
    assert_eq!(extracted.parts_deferred, all - 2);
    assert_eq!(sent.borrow().len(), 2, "one call a part read");
    assert!(
        report.words().starts_with(
            "The reading took 2 parts in the folders' order, with no skim to order them."
        ),
        "{}",
        report.words()
    );
}
