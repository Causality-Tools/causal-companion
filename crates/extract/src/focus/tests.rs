//! Story S366 with a scripted reading, a scripted skim, scripted decisions and a scripted Locate:
//! candidates from one passage, the two requests, the unknown type that is not forced, the claims
//! that stay proposals, evidence only through the one check, and the bounds. Every file is made
//! up, and a script's answer is never the model's behaviour.

use super::*;
use crate::extract_all;
use crate::reader::locate::StateSpan;
use crate::reader::{SkimAsk, SkimBy, SkimSaid, skim};
use cc_graph::{EvidenceOf, NodeId, Why};
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};

const FLOOD: &str = "The March flood closed the east gallery. The Harbour Board approved the repair budget after the March flood.";
const BY: FocusBy<'static> = FocusBy {
    model: "decider:test",
    under: "v1",
    causes: true,
    only: None,
};
const SKIM: SkimBy<'static> = SkimBy {
    model: "decider:test",
    digest: "",
    host: "a script, not the model",
    retries: 1,
    at_once: 2,
    only: None,
    novelty: true,
};

fn folder(files: &[(&str, &str)]) -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("focus-folder").unwrap();
    for (name, text) in files {
        std::fs::write(folder.path().join(name), text).unwrap();
    }
    let (data, store) = temp_project("focus").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    (folder, data, store)
}

/// A scripted reading: the things each passage names, and no link between them unless `linked`.
fn reads(linked: bool) -> impl AsyncFn(&str, &str, &Value) -> Result<String, Entry> {
    async move |_system: &str, user: &str, _schema: &Value| {
        Ok(if user.contains("The March flood closed") {
            json!({
                "entities": [
                    {"type": "EVENT", "name": "The March flood", "quote": "The March flood"},
                    {"type": "EVENT", "name": "East gallery closure", "quote": "closed the east gallery"},
                    {"type": "ORGANISATION", "name": "Harbour Board", "quote": "The Harbour Board"},
                    {"type": "EVENT", "name": "Repair budget approval", "quote": "approved the repair budget"}
                ],
                "relations": if linked { json!([
                    {"from": "Harbour Board", "type": "CONCERNS", "to": "The March flood",
                     "reason": "it acted after it",
                     "quote": "The Harbour Board approved the repair budget after the March flood"}
                ]) } else { json!([]) }
            })
        } else if user.contains("was planned") {
            json!({
                "entities": [
                    {"type": "EVENT", "name": "The March flood", "quote": "the March flood"},
                    {"type": "EVENT", "name": "East gallery closure", "quote": "east gallery closure"}
                ],
                "relations": []
            })
        } else if user.contains("did not deal with") {
            json!({
                "entities": [
                    {"type": "ORGANISATION", "name": "Harbour Board", "quote": "the Harbour Board"},
                    {"type": "EVENT", "name": "The spring flood", "quote": "the spring flood"}
                ],
                "relations": []
            })
        } else if user.contains("never dealt with") {
            json!({
                "entities": [
                    {"type": "ORGANISATION", "name": "Harbour Board", "quote": "the Harbour Board"},
                    {"type": "EVENT", "name": "The spring flood", "quote": "the spring flood"},
                    {"type": "EVENT", "name": "Kiln relining", "quote": "The kiln relining"},
                    {"type": "EVENT", "name": "Glass sale", "quote": "the glass sale"},
                    {"type": "EVENT", "name": "Lamp repair", "quote": "the lamp repair"},
                    {"type": "EVENT", "name": "Pier closure", "quote": "the pier closure"},
                    {"type": "EVENT", "name": "Ferry strike", "quote": "the ferry strike"}
                ],
                "relations": []
            })
        } else if user.contains("lent piece") {
            json!({
                "entities": [
                    {"type": "ORGANISATION", "name": "Fenwick Collection", "quote": "the Fenwick Collection"},
                    {"type": "ORGANISATION", "name": "Harbour Glass Museum", "quote": "Harbour Glass Museum"}
                ],
                "relations": []
            })
        } else {
            json!({"entities": [], "relations": []})
        }
        .to_string())
    }
}

/// A map as far as the focus step: the documents read, then skimmed, every passage found causal.
async fn mapped(store: &ProjectStore, linked: bool) {
    let shared = Ontology::base();
    extract_all(store, &shared, reads(linked), |_| {})
        .await
        .unwrap();
    let unread: BTreeSet<String> = cc_ingest::documents(store)
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    let skims = async |_state: &str, asks: &[SkimAsk], _revision: &str| {
        Ok::<_, Entry>(SkimSaid::Answers(
            asks.iter()
                .map(|q| {
                    let v = match q.name.as_str() {
                        "causal" | "worth" => 0.9,
                        _ => 0.2,
                    };
                    (q.name.clone(), v)
                })
                .collect(),
        ))
    };
    skim(store, &shared, SKIM, &unread, skims, |_, _| {}, &|| false)
        .await
        .unwrap();
}

/// What a script says of a pair in the second request: the yes of each link by a word of its
/// question, then the way, the stance and the speaker.
#[derive(Clone)]
struct Of {
    links: Vec<(&'static str, f64)>,
    unnamed: f64,
    way: &'static str,
    stance: &'static str,
    speaker: &'static str,
}

fn asserted(links: &[(&'static str, f64)], way: &'static str) -> Of {
    Of {
        links: links.to_vec(),
        unnamed: 0.05,
        way,
        stance: "asserted",
        speaker: "source",
    }
}

/// A question's own name, without that of the pair it is asked of.
fn own(q: &FocusAsk) -> &str {
    q.name.split_once(OF).map_or(&q.name, |(_, own)| own)
}

/// Scripted decisions. A pair is known by the two names in its question; a pair the script does
/// not know has no relationship. Keeps every request's questions.
fn decides<'a>(
    known: &'a [((&'static str, &'static str), &'static str, Of)],
    asked: &'a RefCell<Vec<Vec<FocusAsk>>>,
) -> impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry> + 'a {
    async move |_state: &str, asks: &[FocusAsk]| {
        asked.borrow_mut().push(asks.to_vec());
        let of = |q: &FocusAsk| {
            known.iter().find(|((a, b), _, _)| {
                q.instructions.contains(&format!("A is \"{a}\""))
                    && q.instructions.contains(&format!("B is \"{b}\""))
            })
        };
        let picked = |key: &str| FocusAnswer::Picked {
            key: key.into(),
            p: 0.95,
            all: BTreeMap::new(),
        };
        let mut out = BTreeMap::new();
        for q in asks {
            let said = match (own(q), of(q)) {
                (n, Some((_, standing, _))) if n.starts_with("pair_") => picked(standing),
                (n, None) if n.starts_with("pair_") => picked("none"),
                // The one choice of a link (S376): the option whose words the script scores
                // highest, else another relationship, else none.
                ("link", Some((_, _, o))) => {
                    let FocusKind::Pick(options) = &q.kind else {
                        continue;
                    };
                    let all: BTreeMap<String, f64> = options
                        .iter()
                        .filter_map(|(k, text)| {
                            o.links
                                .iter()
                                .find(|(word, _)| text.contains(word))
                                .map(|(_, p)| (k.clone(), *p))
                        })
                        .collect();
                    let best = all
                        .iter()
                        .max_by(|x, y| x.1.total_cmp(y.1))
                        .map(|(k, p)| (k.clone(), *p));
                    match best {
                        Some((key, p)) if p >= 0.5 => FocusAnswer::Picked { key, p, all },
                        _ if o.unnamed >= 0.5 => FocusAnswer::Picked {
                            key: "other".into(),
                            p: o.unnamed,
                            all,
                        },
                        _ => FocusAnswer::Picked {
                            key: "none".into(),
                            p: 0.9,
                            all,
                        },
                    }
                }
                ("way", Some((_, _, o))) => picked(o.way),
                ("stance", Some((_, _, o))) => picked(o.stance),
                ("speaker", Some((_, _, o))) => picked(o.speaker),
                _ => continue,
            };
            out.insert(q.name.clone(), said);
        }
        Ok(FocusSaid::Answers(out))
    }
}

/// A scripted Locate: the sentence of the state that holds both names asked about.
fn locates(calls: &Cell<usize>) -> impl AsyncFn(&str, &str) -> Result<LocateSaid, Entry> + '_ {
    async move |state: &str, what: &str| {
        calls.set(calls.get() + 1);
        let names: Vec<&str> = what.split('"').skip(1).step_by(2).collect();
        let mut at = 0;
        let mut spans = Vec::new();
        for sentence in state.split_inclusive('.') {
            let text = sentence.trim().trim_end_matches('.');
            let lower = text.to_lowercase();
            let key = |n: &str| {
                let n = n.to_lowercase();
                n.strip_prefix("the ").unwrap_or(&n)[..5].to_string()
            };
            if names.iter().all(|n| lower.contains(&key(n))) && !text.is_empty() {
                let start = at + sentence.chars().count() - sentence.trim_start().chars().count();
                spans.push(StateSpan {
                    start,
                    end: start + text.chars().count(),
                    text: text.to_string(),
                    score: 0.9,
                });
            }
            at += sentence.chars().count();
        }
        Ok(LocateSaid::Spans(spans))
    }
}

type NoLocate = fn(&str, &str) -> std::future::Ready<Result<LocateSaid, Entry>>;
const NO_LOCATE: Option<NoLocate> = None;

fn edge(
    store: &ProjectStore,
    from: (&str, &str),
    kind: &str,
    to: (&str, &str),
) -> Option<cc_graph::Edge> {
    Graph::new(store)
        .unwrap()
        .edge(&NodeId::of(from.0, from.1), kind, &NodeId::of(to.0, to.1))
        .unwrap()
}

const FLOOD_E: (&str, &str) = ("EVENT", "The March flood");
const CLOSURE: (&str, &str) = ("EVENT", "East gallery closure");
const BOARD: (&str, &str) = ("ORGANISATION", "Harbour Board");
const APPROVAL: (&str, &str) = ("EVENT", "Repair budget approval");

/// Criteria 1, 3, 4 and 6: the things of a passage are paired by nearness, each pair is asked in
/// one request a passage and one a pair with something to say, a pair is given the one link the
/// model chooses (S376), and each link is written with its reason and the evidence Locate found.
#[tokio::test(flavor = "current_thread")]
async fn links_are_classified_from_a_passages_candidates_with_their_evidence() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, false).await;
    let shared = Ontology::base();
    let known = [
        (
            ("The March flood", "East gallery closure"),
            "stated",
            asserted(&[("caused", 0.95)], "a_to_b"),
        ),
        (
            ("Harbour Board", "Repair budget approval"),
            "stated",
            asserted(&[("made the decision", 0.9), ("took part", 0.8)], "a_to_b"),
        ),
    ];
    let (asked, located) = (RefCell::new(Vec::new()), Cell::new(0));
    let report = focus(
        &store,
        &shared,
        BY,
        decides(&known, &asked),
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        (
            report.passages,
            report.pairs,
            report.no_relation,
            report.written,
            report.held,
            report.left
        ),
        (1, 6, 4, 2, 0, 0),
        "{report:?}"
    );
    assert_eq!(
        report.words().as_deref(),
        Some(
            "Links by decision: 1 passage looked at, 6 pairs of things put to the decision model. 2 links written; 0 kept as proposals, not established."
        )
    );
    // Three requests, however many pairs (S427): what the passage says of each; then, of those it says
    // something of, which link; then, of each link chosen (S376), how it is put.
    let asked = asked.into_inner();
    assert_eq!(asked.len(), 3);
    // The third is asked of the link chosen, in its words: never of whatever relates the two.
    assert_eq!(
        asked[2].iter().map(own).collect::<Vec<_>>(),
        ["way", "stance", "speaker", "way", "stance", "speaker"]
    );
    assert!(
        asked[2][2]
            .instructions
            .contains("Who says that one of them caused, or brought about, the other?"),
        "{:?}",
        asked[2][2]
    );
    assert_eq!(asked[0].len(), 6);
    assert!(asked[0].iter().all(|q| q.name.starts_with("pair_")));
    assert!(asked.iter().all(|r| r.len() <= ASKS_A_REQUEST));
    assert!(
        !asked[1].iter().any(|q| q.instructions.contains("SAME_AS")
            || q.instructions.to_lowercase().contains("same as")),
        "a link of identity is never offered"
    );
    assert_eq!(located.get(), 2, "evidence is looked for once a link");

    let cause = edge(&store, FLOOD_E, "CAUSED", CLOSURE).expect("the cause");
    assert!(
        cause
            .reason
            .as_str()
            .contains("classified as CAUSED by decider:test")
    );
    let g = Graph::new(&store).unwrap();
    let quoted = g
        .evidence(&EvidenceOf::Ids(cause.evidence_ids.clone()))
        .unwrap();
    assert_eq!(quoted.len(), 1);
    // Locate's span widened to its sentence, full stop and all (S376).
    assert_eq!(
        quoted[0].snippet,
        "The March flood closed the east gallery."
    );
    assert_eq!((quoted[0].start, quoted[0].end), (0, 40));
    // One link a pair, the one the model chose, with its own evidence and reason (S376).
    let e = edge(&store, BOARD, "DECIDED", APPROVAL).expect("decided");
    assert!(!e.reason.as_str().is_empty() && !e.evidence_ids.is_empty());
    assert!(!e.deterministic);
    assert!(edge(&store, BOARD, "PARTICIPATED_IN", APPROVAL).is_none());
    assert!(edge(&store, CLOSURE, "CAUSED", FLOOD_E).is_none());

    // The next map of the unchanged folder asks nothing, and takes nothing back.
    let again = RefCell::new(Vec::new());
    let second = focus(
        &store,
        &shared,
        BY,
        decides(&known, &again),
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(again.borrow().len(), 0);
    assert_eq!(second.words(), None);
    let r = extract_all(&store, &shared, reads(false), |_| {})
        .await
        .unwrap();
    assert_eq!((r.parts_done, r.retracted.edges), (0, 0));
    assert!(edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_some());
}

/// A request holds its place on the host's queue until it is polled to its end, and one waiting is
/// given a place whether it is polled or not. Focus asks its passages side by side and writes them
/// in order, looking up each written link's words on the same host. On a queue one wide, the place
/// the first passage's last request gives back goes to the next passage's request: written while
/// that answer was left unread, the first passage's look-up waited for ever behind it (the loop
/// before this test was seen to). Every answer of a few is in before the first is written, so the
/// pass ends.
#[tokio::test(flavor = "current_thread")]
async fn passages_asked_side_by_side_never_hold_the_places_their_writing_needs() {
    let names: Vec<String> = (1..=5).map(|i| format!("flood-{i}.md")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), FLOOD)).collect();
    let (_f, _d, store) = folder(&files);
    mapped(&store, false).await;
    let shared = Ontology::base();
    let known = [(
        ("The March flood", "East gallery closure"),
        "stated",
        asserted(&[("caused", 0.95)], "a_to_b"),
    )];
    let (asked, located) = (RefCell::new(Vec::new()), Cell::new(0));
    let (decide, locate) = (decides(&known, &asked), locates(&located));
    let queue = cc_models::HostQueue::new(1);
    let jammed = |_| Entry::new("test/jammed", "no place came back", "");
    // Each request takes a place and is out a moment before it answers, as one sent to a host is.
    let queued_decide = async |state: &str, asks: &[FocusAsk]| {
        let _place = queue
            .enter(cc_models::Lane::Mapping)
            .await
            .map_err(jammed)?;
        tokio::task::yield_now().await;
        decide(state, asks).await
    };
    let queued_locate = async |state: &str, what: &str| {
        let _place = queue
            .enter(cc_models::Lane::Mapping)
            .await
            .map_err(jammed)?;
        tokio::task::yield_now().await;
        locate(state, what).await
    };
    let report = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        focus(
            &store,
            &shared,
            BY,
            queued_decide,
            Some(queued_locate),
            &|| false,
        ),
    )
    .await
    .expect("the pass ends: no look-up waits behind an answer left unread")
    .unwrap();
    assert_eq!(
        (report.ended.as_deref(), report.failed),
        (None, 0),
        "{report:?}"
    );
    assert!(located.get() >= 1, "a written link's words were looked up");
    assert!(edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_some());
}

/// Criterion 5: an unknown type is not forced. A pair related in a way no link names is given no
/// link and no proposal, and its passage goes to the categories' queue.
#[tokio::test(flavor = "current_thread")]
async fn an_unknown_type_is_not_forced_into_a_name() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, false).await;
    let before = Graph::new(&store).unwrap().fingerprint().unwrap();
    let known = [(
        ("The March flood", "East gallery closure"),
        "stated",
        Of {
            // The nearest name is fairly likely, and still below the line: it is not taken.
            links: vec![("concerns", 0.45)],
            unnamed: 0.9,
            way: "a_to_b",
            stance: "asserted",
            speaker: "source",
        },
    )];
    let asked = RefCell::new(Vec::new());
    let report = focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&known, &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((report.unknown, report.written, report.held), (1, 0, 0));
    assert!(
        report
            .words()
            .unwrap()
            .contains("1 pair is related in a way no link type names: kept for a new category, not forced into one.")
    );
    assert_eq!(Graph::new(&store).unwrap().fingerprint().unwrap(), before);
    assert!(Proposals::open(&store).unwrap().list().unwrap().is_empty());
    let waiting = Categories::open(&store).unwrap().unknowns(true).unwrap();
    assert_eq!(waiting.len(), 1);
    assert!(
        waiting[0]
            .reason
            .contains("\"The March flood\" and \"East gallery closure\"")
    );
}

/// Criterion 5: a denied cause is not written as a cause, a reported claim is kept as reported,
/// and no evidence is looked for where a claim could not be a link anyway.
#[tokio::test(flavor = "current_thread")]
async fn a_denied_cause_and_a_reported_claim_stay_proposals() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, false).await;
    let before = Graph::new(&store).unwrap().fingerprint().unwrap();
    let known = [
        (
            ("The March flood", "East gallery closure"),
            "denied",
            Of {
                stance: "denied",
                ..asserted(&[("caused", 0.99)], "a_to_b")
            },
        ),
        (
            ("Harbour Board", "Repair budget approval"),
            "stated",
            Of {
                speaker: "named",
                ..asserted(&[("made the decision", 0.95)], "a_to_b")
            },
        ),
    ];
    let (asked, located) = (RefCell::new(Vec::new()), Cell::new(0));
    let report = focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&known, &asked),
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((report.written, report.held), (0, 2), "{report:?}");
    assert_eq!(located.get(), 0);
    assert_eq!(Graph::new(&store).unwrap().fingerprint().unwrap(), before);
    let kept = Proposals::open(&store).unwrap().list().unwrap();
    let said: BTreeSet<(&str, &str, &str, bool)> = kept
        .iter()
        .map(|p| {
            (
                p.kind.as_str(),
                p.stance.as_str(),
                p.speaker.as_str(),
                p.written,
            )
        })
        .collect();
    assert_eq!(
        said,
        BTreeSet::from([
            ("CAUSED", "denied", "source", false),
            ("DECIDED", "asserted", "named", false)
        ])
    );
    let mut why: Vec<&str> = kept.iter().map(|p| p.why.as_str()).collect();
    why.sort_unstable();
    assert_eq!(why, [Why::Reported.words(), Why::Denied.words()]);
    assert!(
        report
            .words()
            .unwrap()
            .contains("0 links written; 2 kept as proposals, not established.")
    );
}

/// Criterion 4 and the one check: with no Locate, a reading's span stands in only when it names
/// both ends; a span that names one end is no evidence, and the claim stays a proposal.
#[tokio::test(flavor = "current_thread")]
async fn without_locate_a_readings_span_stands_in_only_when_it_names_both_ends() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, true).await;
    let known = [
        (
            ("The March flood", "East gallery closure"),
            "stated",
            asserted(&[("caused", 0.95)], "a_to_b"),
        ),
        (
            ("The March flood", "Harbour Board"),
            "stated",
            asserted(&[("made the decision", 0.9)], "b_to_a"),
        ),
    ];
    let asked = RefCell::new(Vec::new());
    let report = focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&known, &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((report.written, report.held), (1, 1), "{report:?}");
    assert_eq!(report.held_why, [(Why::NoEvidence.words().to_string(), 1)]);
    assert!(edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_none());
    let decided = edge(&store, BOARD, "DECIDED", FLOOD_E).expect("on the reading's span");
    let quoted = Graph::new(&store)
        .unwrap()
        .evidence(&EvidenceOf::Ids(decided.evidence_ids))
        .unwrap();
    assert_eq!(
        quoted[0].snippet,
        "The Harbour Board approved the repair budget after the March flood"
    );
    // The link the reading wrote between the two was not asked about again.
    let asked = asked.borrow();
    let second = asked
        .iter()
        .find(|r| {
            r.iter()
                .any(|q| own(q) == LINK && q.instructions.contains("Harbour Board"))
        })
        .expect("the board's pair chose its link");
    let offered: Vec<&str> = second
        .iter()
        .filter(|q| own(q) == LINK && q.instructions.contains("Harbour Board"))
        .flat_map(|q| match &q.kind {
            FocusKind::Pick(options) => options.values().map(String::as_str).collect(),
            _ => Vec::new(),
        })
        .collect();
    assert!(!offered.is_empty(), "{second:?}");
    assert!(
        offered
            .iter()
            .all(|says| !says.contains("is about, or concerns,")),
        "{offered:?}"
    );
}

/// The pass ends when the decision model stops answering, with nothing handed elsewhere; a Stop
/// is honoured before a request; a request that fails is tried again, a bounded number of times.
#[tokio::test(flavor = "current_thread")]
async fn a_model_that_goes_away_ends_the_pass_and_a_failure_is_tried_again() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, false).await;
    let shared = Ontology::base();
    let calls = Cell::new(0);
    let away = async |_: &str, _: &[FocusAsk]| -> Result<FocusSaid, Entry> {
        calls.set(calls.get() + 1);
        Err(Entry::new(
            cc_catalogue::DECISION_AWAY,
            "The decision model is not answering.",
            "Update the map later.",
        ))
    };
    let report = focus(&store, &shared, BY, away, NO_LOCATE, &|| false)
        .await
        .unwrap();
    assert_eq!(
        (calls.get(), report.passages, report.failed, report.left),
        (1, 0, 0, 1)
    );
    assert!(report.words().unwrap().contains(
        "The step ended early: the decision model stopped answering, and nothing is handed to the chat model in its place."
    ));
    let report = focus(&store, &shared, BY, away, NO_LOCATE, &|| true)
        .await
        .unwrap();
    assert_eq!(
        (calls.get(), report.left),
        (1, 1),
        "nothing is asked after a Stop"
    );
    assert_eq!(report.ended.as_deref(), Some("the map was stopped"));

    let failing = async |_: &str, _: &[FocusAsk]| -> Result<FocusSaid, Entry> {
        calls.set(calls.get() + 1);
        Err(Entry::new(
            "models/bad-reply",
            "The reply failed its checks.",
            "Try again.",
        ))
    };
    for tried in 1..=TRIES_MOST {
        let report = focus(&store, &shared, BY, failing, NO_LOCATE, &|| false)
            .await
            .unwrap();
        assert_eq!((report.failed, report.passages), (1, 0), "try {tried}");
    }
    let before = calls.get();
    let report = focus(&store, &shared, BY, failing, NO_LOCATE, &|| false)
        .await
        .unwrap();
    assert_eq!(calls.get(), before, "left alone after {TRIES_MOST} tries");
    assert_eq!(report.words(), None);
}

/// S445: a request that got no answer at all, in a map where the decision model answered nothing,
/// is an outage and no try of the passage's own. However many maps run meanwhile, the passage
/// waits and is asked about again; the step says why it ended.
#[tokio::test(flavor = "current_thread")]
async fn an_outage_spends_none_of_a_passages_tries() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, false).await;
    let shared = Ontology::base();
    let calls = Cell::new(0);
    let silent = async |_: &str, _: &[FocusAsk]| -> Result<FocusSaid, Entry> {
        calls.set(calls.get() + 1);
        Err(Entry::new(
            "models/timed-out",
            "The model host sent nothing for 60 seconds, so the call was stopped.",
            "Try again.",
        ))
    };
    for map in 1..=TRIES_MOST + 2 {
        let report = focus(&store, &shared, BY, silent, NO_LOCATE, &|| false)
            .await
            .unwrap();
        assert_eq!(
            (report.passages, report.failed, report.left),
            (0, 0, 1),
            "map {map}"
        );
        assert_eq!(i64::from(calls.get()), map, "asked again in map {map}");
        assert!(
            report.words().unwrap().contains(
                "The step ended early: the decision model did not answer, and nothing is handed to the chat model in its place."
            ),
            "{:?}",
            report.words()
        );
    }
}

/// A request given up because its host's queue was jammed ends the pass as a model that stopped
/// answering does: nothing more is asked, and the passages wait for the next map with none of their
/// tries spent, however many maps meet the jam.
#[tokio::test(flavor = "current_thread")]
async fn a_jammed_queue_ends_the_pass_and_spends_none_of_a_passages_tries() {
    let (_f, _d, store) = folder(&[("flood-1.md", FLOOD), ("flood-2.md", FLOOD)]);
    mapped(&store, false).await;
    let shared = Ontology::base();
    let calls = Cell::new(0);
    let jammed = async |_: &str, _: &[FocusAsk]| -> Result<FocusSaid, Entry> {
        calls.set(calls.get() + 1);
        Err(Entry::new(
            cc_catalogue::QUEUE_JAMMED,
            "No request to the host could be sent for 180 seconds.",
            "Try again.",
        ))
    };
    for map in 1..=TRIES_MOST + 1 {
        let report = focus(&store, &shared, BY, jammed, NO_LOCATE, &|| false)
            .await
            .unwrap();
        assert_eq!(
            (report.passages, report.failed, report.left),
            (0, 0, 2),
            "map {map}"
        );
        assert!(
            report
                .words()
                .unwrap()
                .contains("The step ended early: no request could be sent to the decision model"),
            "{:?}",
            report.words()
        );
        // Asked side by side, both passages' requests went out; none was asked again.
        assert_eq!(i64::from(calls.get()), 2 * map, "map {map}");
    }
}

/// Depth at question time (arc F1) looks only at the documents it reads: another document's
/// passage, likely as its card says it is, is neither asked about nor counted as waiting, so the
/// documents read are read through. A pass over the folder takes it up after.
#[tokio::test(flavor = "current_thread")]
async fn only_the_documents_named_are_looked_at() {
    let (_f, _d, store) = folder(&[
        ("flood.md", FLOOD),
        (
            "loan.md",
            "In year 1 the Fenwick Collection lent piece 1 to Harbour Glass Museum.",
        ),
    ]);
    mapped(&store, false).await;
    let flood: BTreeSet<String> = cc_ingest::documents(&store)
        .unwrap()
        .into_iter()
        .filter(|d| d.path.ends_with("flood.md"))
        .map(|d| d.id)
        .collect();
    assert_eq!(flood.len(), 1);
    let asked = RefCell::new(Vec::new());
    let by = FocusBy {
        only: Some(&flood),
        ..BY
    };
    let report = focus(
        &store,
        &Ontology::base(),
        by,
        decides(&[], &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((report.passages, report.left), (1, 0), "{report:?}");
    assert_eq!(
        asked.borrow().len(),
        1,
        "one request, of the flood's passage"
    );
    let rest = focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&[], &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((rest.passages, rest.left), (1, 0), "the loan's, after");
}

/// Criterion 1: bounded. One map looks at so many passages, and the rest wait for the next.
#[tokio::test(flavor = "current_thread")]
async fn a_map_looks_at_a_bounded_number_of_passages() {
    let files: Vec<(String, String)> = (1..=PASSAGES_A_MAP_MOST + 2)
        .map(|i| {
            (
                format!("loan-{i:02}.md"),
                format!(
                    "In year {i} the Fenwick Collection lent piece {i} to Harbour Glass Museum."
                ),
            )
        })
        .collect();
    let named: Vec<(&str, &str)> = files
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    let (_f, _d, store) = folder(&named);
    mapped(&store, false).await;
    let asked = RefCell::new(Vec::new());
    let first = focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&[], &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        (first.passages, first.pairs, first.no_relation, first.left),
        (
            PASSAGES_A_MAP_MOST,
            PASSAGES_A_MAP_MOST,
            PASSAGES_A_MAP_MOST,
            2
        )
    );
    assert!(
        first
            .words()
            .unwrap()
            .ends_with("2 more passages wait for the next map: one map looks at 24.")
    );
    assert_eq!(
        asked.borrow().len(),
        PASSAGES_A_MAP_MOST,
        "one request a passage"
    );
    let second = focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&[], &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((second.passages, second.left), (2, 0));
}

/// What a pass left, to compare two stores: every link with its reason, every quote, the parts
/// that hold links up, and every proposal. No document's id, which differs from folder to folder.
fn left(store: &ProjectStore) -> (Vec<String>, Vec<String>) {
    let mut links = Vec::new();
    for sql in [
        "SELECT from_id || ' ' || type || ' ' || to_id || ' | ' || reason || ' | '
             || json_array_length(evidence_ids) FROM graph_edge",
        "SELECT 'quote ' || start_char || '-' || end_char || ' ' || snippet FROM evidence",
        "SELECT 'part ' || kind || ' ' || item || ' ' || (substr(part, 1, 6) = 'focus:')
         FROM graph_link_part",
    ] {
        for r in &store.db().rows(sql, &[]).unwrap() {
            links.push(r.text(0).unwrap().to_string());
        }
    }
    links.sort();
    let mut kept: Vec<String> = Proposals::open(store)
        .unwrap()
        .list()
        .unwrap()
        .into_iter()
        .map(|p| {
            format!(
                "{} {} {} {} {} {}",
                p.from.as_str(),
                p.kind,
                p.to.as_str(),
                p.stance.as_str(),
                p.written,
                p.why
            )
        })
        .collect();
    kept.sort();
    (links, kept)
}

fn two_pairs() -> [((&'static str, &'static str), &'static str, Of); 2] {
    [
        (
            ("The March flood", "East gallery closure"),
            "stated",
            asserted(&[("caused", 0.95)], "a_to_b"),
        ),
        (
            ("Harbour Board", "Repair budget approval"),
            "stated",
            asserted(&[("made the decision", 0.9), ("took part", 0.8)], "a_to_b"),
        ),
    ]
}

/// S368, criteria 3 and 5: a request that fails part way through a passage, and a Stop part way,
/// each leave whole links and a passage to look at again; looked at again, the project holds what
/// one clean pass leaves, with no link, quote or proposal twice.
#[tokio::test(flavor = "current_thread")]
async fn a_failure_or_a_stop_part_way_is_retried_to_what_a_clean_pass_leaves() {
    let shared = Ontology::base();
    let known = two_pairs();
    let (_f, _d, clean) = folder(&[("flood.md", FLOOD)]);
    mapped(&clean, false).await;
    let (asked, located) = (RefCell::new(Vec::new()), Cell::new(0));
    focus(
        &clean,
        &shared,
        BY,
        decides(&known, &asked),
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    let want = left(&clean);
    assert_eq!(want.1.len(), 2, "one link a pair (S376)");

    for how in ["a failure", "a stop"] {
        let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
        mapped(&store, false).await;
        let (calls, stopped) = (Cell::new(0), Cell::new(false));
        let works = decides(&known, &asked);
        // The third request, how each link chosen is put, does not come back.
        let breaks = async |state: &str, asks: &[FocusAsk]| {
            calls.set(calls.get() + 1);
            if calls.get() == 3 {
                stopped.set(how == "a stop");
                return Err(Entry::new(
                    "models/bad-reply",
                    "The reply failed its checks.",
                    "Try again.",
                ));
            }
            works(state, asks).await
        };
        let report = focus(
            &store,
            &shared,
            BY,
            breaks,
            Some(locates(&located)),
            &|| stopped.get(),
        )
        .await
        .unwrap();
        assert_eq!(report.passages, 0, "{how}: {report:?}");
        let tries: i64 = store
            .db()
            .rows("SELECT COALESCE(SUM(attempts), 0) FROM focus_passage", &[])
            .unwrap()[0]
            .int(0)
            .unwrap();
        if how == "a stop" {
            assert_eq!(report.ended.as_deref(), Some("the map was stopped"));
            assert_eq!((report.failed, tries), (0, 0), "a Stop is no failed try");
        } else {
            assert_eq!((report.failed, report.ended.as_deref()), (1, None));
            assert_eq!(tries, 1, "a record of the failure");
        }
        // Nothing is written of a passage until all that is asked of it is answered (S427).
        let (links, kept) = left(&store);
        assert_eq!(kept.len(), 0, "{how}: {kept:?}");
        assert!(!links.iter().any(|l| l.contains("classified as")));
        assert!(edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_none());

        // Looked at again: the same as one clean pass.
        let again = focus(
            &store,
            &shared,
            BY,
            decides(&known, &asked),
            Some(locates(&located)),
            &|| false,
        )
        .await
        .unwrap();
        assert_eq!((again.passages, again.written), (1, 2), "{how}: {again:?}");
        assert_eq!(left(&store), want, "{how}");
    }
}

/// S443: a Stop that ends a request for a link's words leaves the passage to look at again, as a
/// Stop during a decision does: it is not kept as read with its links held for want of the words,
/// and looked at again the project holds what one clean pass leaves.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_that_ends_a_request_for_a_links_words_leaves_the_passage_waiting() {
    let shared = Ontology::base();
    let known = two_pairs();
    let (_f, _d, clean) = folder(&[("flood.md", FLOOD)]);
    mapped(&clean, false).await;
    let (asked, located) = (RefCell::new(Vec::new()), Cell::new(0));
    focus(
        &clean,
        &shared,
        BY,
        decides(&known, &asked),
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    let want = left(&clean);

    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, false).await;
    let stopped = Cell::new(false);
    // The first request for a link's words is ended by the Stop, and so is each after it.
    let ended = async |_: &str, _: &str| -> Result<LocateSaid, Entry> {
        stopped.set(true);
        Err(Entry::new("app/stopped", "Stopped.", "Start it again."))
    };
    let report = focus(
        &store,
        &shared,
        BY,
        decides(&known, &asked),
        Some(ended),
        &|| stopped.get(),
    )
    .await
    .unwrap();
    assert!(stopped.get(), "a link's words were asked for");
    assert_eq!(report.ended.as_deref(), Some("the map was stopped"));
    assert_eq!((report.passages, report.failed), (0, 0), "{report:?}");
    let (rows, tries): (i64, i64) = {
        let r = &store
            .db()
            .rows(
                "SELECT COUNT(*), COALESCE(SUM(attempts), 0) FROM focus_passage",
                &[],
            )
            .unwrap()[0];
        (r.int(0).unwrap(), r.int(1).unwrap())
    };
    assert_eq!(
        (rows, tries),
        (0, 0),
        "nothing kept of the passage, and no try spent"
    );

    let again = focus(
        &store,
        &shared,
        BY,
        decides(&known, &asked),
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((again.passages, again.written), (1, 2), "{again:?}");
    assert_eq!(left(&store), want);
}

/// S385, S427: the map holds nothing a read that never finished said, at any of its tries; after the last
/// it is left alone.
#[tokio::test(flavor = "current_thread")]
async fn a_passage_that_never_answers_whole_leaves_nothing_in_the_map() {
    let shared = Ontology::base();
    let known = two_pairs();
    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, false).await;
    let before = left(&store);
    let (asked, located, calls) = (RefCell::new(Vec::new()), Cell::new(0), Cell::new(0));
    let works = decides(&known, &asked);
    // Each try's third request, how each link chosen is put, does not come back.
    let breaks = async |state: &str, asks: &[FocusAsk]| {
        calls.set(calls.get() + 1);
        if calls.get() == 3 {
            return Err(Entry::new(
                "models/bad-reply",
                "The reply failed its checks.",
                "Try again.",
            ));
        }
        works(state, asks).await
    };
    for tried in 1..=TRIES_MOST {
        calls.set(0);
        let report = focus(
            &store,
            &shared,
            BY,
            &breaks,
            Some(locates(&located)),
            &|| false,
        )
        .await
        .unwrap();
        assert_eq!(report.failed, 1, "try {tried}");
        assert_eq!(left(&store), before, "try {tried} wrote nothing");
    }
    calls.set(0);
    focus(
        &store,
        &shared,
        BY,
        &breaks,
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(calls.get(), 0, "left alone");
}

const DENIAL: &str = "The east gallery closure was planned in January. The east gallery closure was not caused by the March flood.";

/// S368, criterion 1: a changed document takes back what rested on it and queues what depended on
/// it. One document asserts a cause and another denies it, so the cause is held; the denying
/// document is rewritten, and the next map asks the first passage again and writes the cause. A
/// removed document follows the rule there is: its links go with its text.
#[tokio::test(flavor = "current_thread")]
async fn a_changed_document_takes_back_what_rested_on_it_and_queues_what_depended_on_it() {
    let shared = Ontology::base();
    let (f, _d, store) = folder(&[("flood.md", FLOOD), ("minutes.md", DENIAL)]);
    mapped(&store, false).await;
    let asserts = two_pairs();
    // In the minutes the closure is named first, so there it is A, and the denied cause runs B to A.
    let denies = [(
        ("East gallery closure", "The March flood"),
        "denied",
        Of {
            stance: "denied",
            ..asserted(&[("caused", 0.99)], "b_to_a")
        },
    )];
    let (asked, located) = (RefCell::new(Vec::new()), Cell::new(0));
    let (a, d) = (decides(&asserts, &asked), decides(&denies, &asked));
    let by_passage = async |state: &str, asks: &[FocusAsk]| {
        if state.contains("was planned") {
            d(state, asks).await
        } else {
            a(state, asks).await
        }
    };
    let first = focus(
        &store,
        &shared,
        BY,
        &by_passage,
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(first.passages, 2, "{first:?}");
    assert!(
        edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_none(),
        "disputed"
    );
    let causes = |store: &ProjectStore| -> Vec<(String, bool)> {
        let mut c: Vec<(String, bool)> = Proposals::open(store)
            .unwrap()
            .list()
            .unwrap()
            .into_iter()
            .filter(|p| p.kind == "CAUSED")
            .map(|p| (p.stance.as_str().to_string(), p.written))
            .collect();
        c.sort();
        c
    };
    assert_eq!(
        causes(&store),
        [
            ("asserted".to_string(), false),
            ("denied".to_string(), false)
        ]
    );
    assert!(edge(&store, BOARD, "DECIDED", APPROVAL).is_some());

    // Nothing changed: nothing is asked again.
    let before = asked.borrow().len();
    focus(
        &store,
        &shared,
        BY,
        &by_passage,
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(asked.borrow().len(), before);

    // The denying document is rewritten without its denial.
    std::fs::write(
        f.path().join("minutes.md"),
        "The east gallery was repainted in April.",
    )
    .unwrap();
    map_folder(f.path(), &store, |_| {}).unwrap();
    mapped(&store, false).await;
    let second = focus(
        &store,
        &shared,
        BY,
        &by_passage,
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        second.passages, 1,
        "only the passage that depended: {second:?}"
    );
    assert!(edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_some());
    assert_eq!(causes(&store), [("asserted".to_string(), true)]);
    let decided = Proposals::open(&store)
        .unwrap()
        .list()
        .unwrap()
        .into_iter()
        .filter(|p| p.kind == "DECIDED")
        .count();
    assert_eq!(decided, 1, "what did not depend is kept once");

    // The denial comes back in other words: the cause is uncertain again, and taken back.
    std::fs::write(
        f.path().join("minutes.md"),
        "The east gallery closure was planned early. The east gallery closure was not caused by the March flood.",
    )
    .unwrap();
    map_folder(f.path(), &store, |_| {}).unwrap();
    mapped(&store, false).await;
    focus(
        &store,
        &shared,
        BY,
        &by_passage,
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert!(edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_none());
    assert_eq!(
        causes(&store),
        [
            ("asserted".to_string(), false),
            ("denied".to_string(), false)
        ]
    );

    // The denying document is removed. It follows the rule there is: a document gone from its
    // folder answers nothing, so its denial goes and the cause it held is asked again.
    std::fs::remove_file(f.path().join("minutes.md")).unwrap();
    map_folder(f.path(), &store, |_| {}).unwrap();
    crate::retract_missing(&store).unwrap();
    mapped(&store, false).await;
    let third = focus(
        &store,
        &shared,
        BY,
        &by_passage,
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(third.passages, 1, "{third:?}");
    assert!(edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_some());
    assert_eq!(causes(&store), [("asserted".to_string(), true)]);

    // The asserting document is removed: its links go with its text, and its proposals with them.
    std::fs::remove_file(f.path().join("flood.md")).unwrap();
    map_folder(f.path(), &store, |_| {}).unwrap();
    crate::retract_missing(&store).unwrap();
    mapped(&store, false).await;
    assert!(edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_none());
    assert!(edge(&store, BOARD, "DECIDED", APPROVAL).is_none());
    let before = asked.borrow().len();
    focus(
        &store,
        &shared,
        BY,
        &by_passage,
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert!(Proposals::open(&store).unwrap().list().unwrap().is_empty());
    assert_eq!(
        asked.borrow().len(),
        before,
        "nothing is asked of a document that is gone"
    );
}

fn thing(kind: &str, name: &str, at: Option<usize>) -> Thing {
    Thing {
        node: Node {
            id: NodeId::of(kind, name),
            kind: kind.into(),
            apex: kind.into(),
            name: name.into(),
            occurred_at: None,
            props: Value::Null,
            date_inferred: false,
        },
        at,
    }
}

/// Criterion 1: pairs come from nearness and signal words, within one passage, and are capped.
#[test]
fn pairs_are_near_each_other_a_signal_word_first_and_capped() {
    let text = format!(
        "Ada resigned because the audit failed. {} Much later Ben spoke.",
        "x".repeat(NEAR_CHARS)
    );
    let far = text.find("Ben").unwrap();
    let things = [
        thing("PERSON", "Ada", Some(0)),
        thing("EVENT", "The audit", Some(25)),
        thing("PERSON", "Ben", Some(far)),
        thing("PLACE", "Leeds", None),
    ];
    let (pairs, left) = pairs_of(&text, &things);
    assert_eq!(left, 0);
    assert_eq!(pairs.len(), 1, "too far apart, or not placed, is no pair");
    assert_eq!((pairs[0].a, pairs[0].b, pairs[0].signal), (0, 1, true));

    // Many things in one passage: the cap holds, and a signal word comes before nearness.
    let text = "a b c d e f g h i j because k";
    let many: Vec<Thing> = (0..8)
        .map(|i| thing("EVENT", &format!("e{i}"), Some(i * 2)))
        .chain([thing("EVENT", "last", Some(27))])
        .collect();
    let (pairs, left) = pairs_of(text, &many);
    assert_eq!(pairs.len(), PAIRS_A_PASSAGE_MOST);
    assert_eq!(left, 9 * 8 / 2 - PAIRS_A_PASSAGE_MOST);
    let signalled = pairs.iter().take_while(|p| p.signal).count();
    assert_eq!(
        signalled, 8,
        "every pair with a signal word between them comes first"
    );
    assert!(pairs[..signalled].iter().all(|p| p.b == 8));
    assert!(pairs[signalled..].iter().all(|p| !p.signal));

    // S376: with no signal word, two things that can be a cause and an effect come before a
    // nearer pair of a person and an event.
    let text = "Ann saw the fire and later heard of the closure of the hall.";
    let things = [
        thing("PERSON", "Ann", Some(0)),
        thing("EVENT", "The fire", Some(12)),
        thing("EVENT", "The closure", Some(40)),
    ];
    let (pairs, _) = pairs_of(text, &things);
    assert_eq!((pairs[0].a, pairs[0].b), (1, 2));

    // S376: a thing first named far from another is paired with it where its name is written again
    // beside it: the chair among those present, and her decision a page later.
    let text = format!(
        "Present: Helen Okafor, Tom Pryce. {} Helen Okafor decided to postpone the opening. Thanks to Ada, at the bottom of the page.",
        "x".repeat(NEAR_CHARS)
    );
    let later = text.find("Helen Okafor decided").unwrap();
    let things = [
        thing("PERSON", "Helen Okafor", Some(9)),
        thing("EVENT", "postponement of the opening", Some(later)),
        thing("PERSON", "Ada", Some(text.find("Ada").unwrap())),
        // A name inside another word is no place it is named.
        thing("PERSON", "Tom", Some(23)),
    ];
    let (pairs, _) = pairs_of(&text, &things);
    let first = pairs
        .iter()
        .find(|p| (p.a, p.b) == (0, 1))
        .expect("paired where named again");
    assert_eq!((first.apart, first.signal), (0, false));
    assert!(
        !pairs.iter().any(|p| (p.a, p.b) == (2, 3)),
        "Tom and Ada are not named near each other: {pairs:?}"
    );
}

/// Criterion 3: the links offered fit the two kinds, never a link of identity, and are capped;
/// several answers at once are several claims; a category stands in for the link it comes under.
#[test]
fn the_links_asked_fit_the_kinds_and_several_may_be_said_of_one_pair() {
    let (_d, store) = temp_project("focus-links").unwrap();
    let frozen = Categories::open(&store)
        .unwrap()
        .freeze(&Ontology::base())
        .unwrap();
    let none = BTreeMap::new();
    let offered = links_for(&frozen, &none, ("EVENT", "EVENT"), &BTreeSet::new(), None);
    assert!(offered.len() <= LINKS_A_PAIR_MOST);
    let names: Vec<&str> = offered.iter().map(|l| l.link.as_str()).collect();
    assert!(names.contains(&"CAUSED") && names.contains(&"PRECEDED"));
    for never in [
        "SAME_AS",
        "MENTIONED_IN",
        "WEBSITE_OF",
        "ON_DATE",
        "PARTICIPATED_IN",
    ] {
        assert!(!names.contains(&never), "{never} joins no two events");
    }
    let linked = BTreeSet::from(["CAUSED".to_string()]);
    assert!(
        !links_for(&frozen, &none, ("EVENT", "EVENT"), &linked, None)
            .iter()
            .any(|l| l.link == "CAUSED"),
        "a link there is already is not asked again"
    );

    let o = &frozen.ontology;
    let offer = |link: &str, says: &str| Offered {
        link: link.into(),
        says: says.into(),
    };
    let offered = vec![
        offer("CAUSED", "caused"),
        offer("CONTRIBUTED_TO", "contributed to"),
        offer("PRECEDED", "came before"),
        offer("CONCERNS", "concerns"),
    ];
    let picked = |key: &str| FocusAnswer::Picked {
        key: key.into(),
        p: 0.9,
        all: BTreeMap::new(),
    };
    let link = |key: &str, all: &[(&str, f64)]| {
        let all: BTreeMap<String, f64> = all.iter().map(|(k, p)| ((*k).into(), *p)).collect();
        FocusAnswer::Picked {
            key: key.into(),
            p: all.get(key).copied().unwrap_or(0.9),
            all,
        }
    };
    let mut answers = BTreeMap::from([
        (
            "link".to_string(),
            link(
                "link_0",
                &[
                    ("link_0", 0.45),
                    ("link_1", 0.4),
                    ("link_2", 0.1),
                    ("link_3", 0.05),
                ],
            ),
        ),
        ("way".to_string(), picked("a_to_b")),
        ("stance".to_string(), picked("asserted")),
        ("speaker".to_string(), picked("source")),
    ]);
    // One link a pair. S391: a cause needs its own 0.85; short of it, what cause and contribution
    // pass together is the weaker claim, a contribution.
    let Some(Sorted::Claims(claims)) = sort(o, &offered, &answers) else {
        panic!("claims");
    };
    assert_eq!(
        claims.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(),
        ["CONTRIBUTED_TO"]
    );
    assert!(
        (claims[0].1.fits - 0.85).abs() < 1e-9,
        "{}",
        claims[0].1.fits
    );
    let first = |answers: &BTreeMap<String, FocusAnswer>| match sort(o, &offered, answers) {
        Some(Sorted::Claims(c)) => (c[0].0.clone(), c[0].1.fits),
        other => panic!("{other:?}"),
    };
    // A cause sure enough on its own stays a cause, at its own probability.
    answers.insert(
        "link".into(),
        link("link_0", &[("link_0", 0.9), ("link_1", 0.05)]),
    );
    assert_eq!(first(&answers), ("CAUSED".to_string(), 0.9));
    // Short of the line even together, it stays the cause chosen, to be held as unsure.
    answers.insert(
        "link".into(),
        link("link_0", &[("link_0", 0.5), ("link_1", 0.2)]),
    );
    assert_eq!(first(&answers), ("CAUSED".to_string(), 0.5));
    // A contribution chosen counts a cause's probability towards it.
    answers.insert(
        "link".into(),
        link("link_1", &[("link_0", 0.4), ("link_1", 0.5)]),
    );
    assert_eq!(first(&answers), ("CONTRIBUTED_TO".to_string(), 0.9));
    // A link of another family counts alone.
    answers.insert(
        "link".into(),
        link(
            "link_2",
            &[("link_0", 0.3), ("link_2", 0.45), ("link_3", 0.25)],
        ),
    );
    assert_eq!(sort(o, &offered, &answers), Some(Sorted::NotEnough));
    // A missing answer is no answer: nothing is made up for it.
    answers.insert("link".into(), link("link_2", &[("link_2", 0.8)]));
    answers.remove("stance");
    assert_eq!(sort(o, &offered, &answers), None);
    answers.insert("stance".into(), picked("asserted"));
    let Some(Sorted::Claims(claims)) = sort(o, &offered, &answers) else {
        panic!("claims");
    };
    assert_eq!(claims[0].0, "PRECEDED");
    // None of them, or another relationship the model is not sure of, is not enough.
    answers.insert("link".into(), link("none", &[("none", 0.9)]));
    assert_eq!(sort(o, &offered, &answers), Some(Sorted::NotEnough));
    answers.insert("link".into(), link("other", &[("other", 0.6)]));
    assert_eq!(sort(o, &offered, &answers), Some(Sorted::NotEnough));
    // Another relationship it is sure of is an unknown type, never the nearest name.
    answers.insert("link".into(), link("other", &[("other", 0.9)]));
    assert_eq!(sort(o, &offered, &answers), Some(Sorted::Unknown));
    // An answer naming no link offered is no answer.
    answers.insert("link".into(), link("link_9", &[("link_9", 0.9)]));
    assert_eq!(sort(o, &offered, &answers), None);
}

/// What S365 left to this story: a link there is already is sorted into one of the project's own
/// categories by decision. The shared link is not asked again; the category is, with its
/// definition, and is kept beside the link.
#[tokio::test(flavor = "current_thread")]
async fn a_link_there_is_gains_one_of_the_projects_categories_by_decision() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, true).await;
    let shared = Ontology::base();
    let cats = Categories::open(&store).unwrap();
    let mut p = cc_graph::Proposal::from_json(&json!({
        "name": "RESPONDED_TO", "parent": "CONCERNS", "family": "semantic",
        "definition": "An organisation acts in answer to an event.",
        "from": ["ORGANISATION"], "to": ["EVENT"], "direction": "directed",
        "differs": "Concerns is any connection; this is acting in answer.",
        "examples": [{"passage": "P1", "from": "Harbour Board", "to": "The March flood",
                      "quote": "approved the repair budget after the March flood"}]
    }))
    .expect("shape");
    p.examples[0].found = true;
    cats.admit(&shared, &p, "chat:test", &mut cc_graph::Batch::default())
        .unwrap()
        .expect("admitted");
    let known = [(
        ("The March flood", "Harbour Board"),
        "stated",
        asserted(&[("RESPONDED_TO", 0.9)], "b_to_a"),
    )];
    let (asked, located) = (RefCell::new(Vec::new()), Cell::new(0));
    let report = focus(
        &store,
        &shared,
        BY,
        decides(&known, &asked),
        Some(locates(&located)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        (report.written, report.sorted, report.held),
        (1, 1, 0),
        "{report:?}"
    );
    assert!(
        report
            .words()
            .unwrap()
            .contains("1 link carries one of this project's categories.")
    );
    // The links offered are the answers of the one choice (S376).
    let second = asked
        .borrow()
        .iter()
        .find(|r| r.iter().any(|q| own(q) == "link"))
        .cloned()
        .expect("the link asked");
    let offered: Vec<String> = second
        .iter()
        .filter(|q| own(q) == "link")
        .flat_map(|q| match &q.kind {
            FocusKind::Pick(options) => options.values().cloned().collect(),
            FocusKind::YesNo => Vec::new(),
        })
        .collect();
    assert!(
        offered
            .iter()
            .any(|o| o.contains("An organisation acts in answer to an event."))
    );
    assert!(
        !offered.iter().any(|o| o.contains("is about, or concerns,")),
        "the shared link the two already have is not asked again"
    );
    assert_eq!(cats.links("RESPONDED_TO").unwrap(), 1);
    let on = cats
        .on_link(
            &NodeId::of(BOARD.0, BOARD.1),
            "CONCERNS",
            &NodeId::of(FLOOD_E.0, FLOOD_E.1),
        )
        .unwrap();
    assert_eq!(on.len(), 1);
    assert_eq!(
        (on[0].category.as_str(), on[0].model.as_str()),
        ("RESPONDED_TO", "decider:test")
    );
    assert!(edge(&store, BOARD, "CONCERNS", FLOOD_E).is_some());
}

/// S376, criterion 2: Locate's span counts as the sentence it lies in, never past the passage,
/// and only when that sentence holds words of both ends: one name, or a word both names share,
/// states nothing.
#[test]
fn evidence_is_a_sentence_holding_words_of_both_ends() {
    let helen = thing("PERSON", "Helen Okafor", None);
    let delay = thing("EVENT", "Postponement of the opening", None);
    let opening = thing("EVENT", "Opening of the exhibition", None);
    assert!(
        !holds_both("Helen Okafor", &helen, &delay),
        "one name alone"
    );
    assert!(!holds_both("24 February 2026", &helen, &delay));
    assert!(holds_both(
        "Helen Okafor decided to postpone the opening.",
        &helen,
        &delay
    ));
    assert!(
        !holds_both("the opening", &delay, &opening),
        "a word both names share is not both"
    );

    let source = "Intro line. Helen Okafor decided to postpone the opening. Next one.";
    let all = (0, source.chars().count());
    let at = source.find("Helen").unwrap();
    let (s, e) = sentence_around(source, all, at, at + "Helen Okafor".len()).unwrap();
    assert_eq!(
        cc_ingest::slice_chars(source, s, e),
        Some("Helen Okafor decided to postpone the opening.")
    );
    // Never past the passage: the passage here ends before the sentence does.
    let short = (at, at + "Helen Okafor decided".len());
    let (s, e) = sentence_around(source, short, at, at + 5).unwrap();
    assert_eq!(
        cc_ingest::slice_chars(source, s, e),
        Some("Helen Okafor decided")
    );
    assert_eq!(sentence_around(source, all, 5, 5), None, "an empty span");

    // S388: a full stop ends a sentence only before a word not in lower case.
    let source = "Sales rose 3.5 percent, e.g. in U.S. stores, says Helen Okafor. The board met.";
    let all = (0, source.chars().count());
    let at = source.find("Helen").unwrap();
    let (s, e) = sentence_around(source, all, at, at + 5).unwrap();
    assert_eq!(
        cc_ingest::slice_chars(source, s, e),
        Some("Sales rose 3.5 percent, e.g. in U.S. stores, says Helen Okafor.")
    );
    let at = source.find("board").unwrap();
    let (s, e) = sentence_around(source, all, at, at + 5).unwrap();
    assert_eq!(cc_ingest::slice_chars(source, s, e), Some("The board met."));
    let source = "前文です。東京電力が値上げを発表した。次の文。";
    let all = (0, source.chars().count());
    let at = source.chars().position(|c| c == '値').unwrap();
    let (s, e) = sentence_around(source, all, at, at + 3).unwrap();
    assert_eq!(
        cc_ingest::slice_chars(source, s, e),
        Some("東京電力が値上げを発表した。")
    );
}

/// S388: a name or figure of under four letters, and a name in a script without spaces, can be
/// stated; a short word in lower case, or one a longer word stands for, is not looked for.
#[test]
fn short_names_figures_and_names_without_spaces_can_be_stated() {
    let bp = thing("ORGANIZATION", "BP", None);
    let spill = thing("EVENT", "Oil spill", None);
    assert!(holds_both("BP caused the oil spill.", &bp, &spill));
    assert!(!holds_both("Bpx caused nothing.", &bp, &spill));
    let loss = thing("EVENT", "£5m loss", None);
    let fire = thing("EVENT", "Warehouse fire", None);
    assert!(holds_both(
        "The warehouse fire cost them £5m.",
        &fire,
        &loss
    ));
    // A decimal figure is one word, never its parts; a one-character figure is no key.
    let costly = thing("EVENT", "£2.5m loss", None);
    assert!(holds_both(
        "The warehouse fire cost them £2.5m.",
        &fire,
        &costly
    ));
    assert!(!holds_both(
        "The warehouse fire cost them £5m on 2 March.",
        &fire,
        &costly
    ));
    let un = thing("ORGANIZATION", "the UN", None);
    assert!(
        !holds_both("the spill was the worst", &un, &spill),
        "\"the\" in lower case is no word of the name"
    );
    let tepco = thing("ORGANIZATION", "東京電力", None);
    let rise = thing("EVENT", "値上げ", None);
    assert!(holds_both("東京電力が値上げを発表した。", &tepco, &rise));
    assert!(
        !holds_both("東京電力が発表した。", &tepco, &rise),
        "one name alone"
    );
}

/// S376, criterion 2: where Locate gives back one name, the claim stays a proposal, held for no
/// words that state it.
#[tokio::test(flavor = "current_thread")]
async fn a_span_of_one_name_leaves_the_claim_a_proposal() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD)]);
    mapped(&store, false).await;
    let known = [(
        ("The March flood", "East gallery closure"),
        "stated",
        asserted(&[("caused", 0.95)], "a_to_b"),
    )];
    // A Locate that finds only the first name asked about, where it is last named: in a sentence
    // about the budget, which says nothing of the closure.
    let one_name = async |state: &str, what: &str| {
        let name = what.split('"').nth(1).unwrap_or_default().to_lowercase();
        let lower = state.to_lowercase();
        let start = lower.rfind(&name).map(|b| lower[..b].chars().count());
        let name: String = state
            .chars()
            .skip(start.unwrap_or(0))
            .take(name.chars().count())
            .collect();
        Ok(LocateSaid::Spans(
            start
                .map(|start| StateSpan {
                    start,
                    end: start + name.chars().count(),
                    text: name.clone(),
                    score: 0.9,
                })
                .into_iter()
                .collect(),
        ))
    };
    let asked = RefCell::new(Vec::new());
    let report = focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&known, &asked),
        Some(one_name),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((report.written, report.held), (0, 1), "{report:?}");
    assert_eq!(report.held_why, [(Why::NoEvidence.words().to_string(), 1)]);
    assert!(edge(&store, FLOOD_E, "CAUSED", CLOSURE).is_none());
}

const BOARD_DENIAL: &str =
    "A correction: the Harbour Board did not deal with the spring flood at all.";

/// S382, criterion 1: a passage that denies a relationship where a reading wrote one, between
/// names joined as the same, is asked only how it puts that link; a sure denial holds the reading's
/// link as a proposal. A passage that states the pair is asked the same; the reading's own document
/// is not asked again.
#[tokio::test(flavor = "current_thread")]
async fn a_denied_link_a_reading_wrote_is_asked_how_it_is_put_and_held() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD), ("note.md", BOARD_DENIAL)]);
    mapped(&store, true).await;
    let spring = NodeId::of("EVENT", "The spring flood");
    let g = Graph::new(&store).unwrap();
    g.add_edge(cc_graph::NewEdge {
        from: NodeId::of(FLOOD_E.0, FLOOD_E.1),
        kind: "SAME_AS".into(),
        to: spring.clone(),
        reason: cc_graph::Reason::new("the same flood, named twice").unwrap(),
        deterministic: true,
        evidence: Vec::new(),
    })
    .unwrap();
    assert!(
        edge(&store, BOARD, "CONCERNS", FLOOD_E).is_some(),
        "the reading's link"
    );
    let denied = Of {
        stance: "denied",
        ..asserted(&[], "a_to_b")
    };
    let known = [
        (
            ("Harbour Board", "The spring flood"),
            "denied",
            denied.clone(),
        ),
        (("The spring flood", "Harbour Board"), "denied", denied),
        (
            ("Harbour Board", "The March flood"),
            "stated",
            asserted(&[], "a_to_b"),
        ),
        (
            ("The March flood", "Harbour Board"),
            "stated",
            asserted(&[], "a_to_b"),
        ),
    ];
    let asked = RefCell::new(Vec::new());
    let report = focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&known, &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(report.denied_read, 1, "{report:?}");
    assert!(edge(&store, BOARD, "CONCERNS", FLOOD_E).is_none(), "held");
    let held: Vec<_> = Proposals::open(&store)
        .unwrap()
        .list()
        .unwrap()
        .into_iter()
        .filter(|p| p.item.starts_with("read:"))
        .collect();
    assert_eq!(held.len(), 1);
    assert_eq!(
        (held[0].kind.as_str(), held[0].why.as_str()),
        ("CONCERNS", Why::DisputedElsewhere.words())
    );
    // How another document puts it was asked of the link the reading wrote, whatever it answered
    // first; the document the reading read it from is not asked.
    let stance_asks: Vec<String> = asked
        .borrow()
        .iter()
        .flatten()
        .filter(|q| own(q) == "stance")
        .map(|q| q.instructions.clone())
        .collect();
    assert!(
        stance_asks
            .iter()
            .any(|q| q.contains("The spring flood") && q.contains(gloss("CONCERNS").unwrap())),
        "{stance_asks:?}"
    );
    assert!(
        stance_asks
            .iter()
            .all(|q| !q.contains("\"The March flood\"")),
        "the reading's own document is never asked how it puts its link: {stance_asks:?}"
    );
    // A second pass asks nothing again, and the link stays held.
    asked.borrow_mut().clear();
    focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&known, &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert!(asked.borrow().is_empty());
    assert!(edge(&store, BOARD, "CONCERNS", FLOOD_E).is_none());
}

const BOARD_LONG_DENIAL: &str = "A correction: the Harbour Board never dealt with the spring flood at all. The kiln relining, the glass sale, the lamp repair, the pier closure and the ferry strike were all the Trust's.";

/// S382, at the epic's review: a correction naming many things, whose pair of a reading's link is
/// past the passage's cap of 10 (fifteen pairs of events rank first), is asked how it puts that link
/// and never what else it states of the two; its sure denial holds the reading's link.
#[tokio::test(flavor = "current_thread")]
async fn a_pair_past_the_cap_is_asked_only_how_it_puts_the_reading_s_link() {
    let (_f, _d, store) = folder(&[("flood.md", FLOOD), ("note.md", BOARD_LONG_DENIAL)]);
    mapped(&store, true).await;
    Graph::new(&store)
        .unwrap()
        .add_edge(cc_graph::NewEdge {
            from: NodeId::of(FLOOD_E.0, FLOOD_E.1),
            kind: "SAME_AS".into(),
            to: NodeId::of("EVENT", "The spring flood"),
            reason: cc_graph::Reason::new("the same flood, named twice").unwrap(),
            deterministic: true,
            evidence: Vec::new(),
        })
        .unwrap();
    assert!(edge(&store, BOARD, "CONCERNS", FLOOD_E).is_some());
    let denied = Of {
        stance: "denied",
        ..asserted(&[("concerns", 0.9)], "a_to_b")
    };
    let known = [
        (
            ("Harbour Board", "The spring flood"),
            "denied",
            denied.clone(),
        ),
        (("The spring flood", "Harbour Board"), "denied", denied),
    ];
    let asked = RefCell::new(Vec::new());
    let report = focus(
        &store,
        &Ontology::base(),
        BY,
        decides(&known, &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(report.denied_read, 1, "{report:?}");
    assert!(edge(&store, BOARD, "CONCERNS", FLOOD_E).is_none(), "held");
    let both = |q: &FocusAsk| {
        q.instructions.contains("\"Harbour Board\"")
            && q.instructions.contains("\"The spring flood\"")
    };
    let asks = asked.borrow();
    let of_the_pair: Vec<&FocusAsk> = asks.iter().flatten().filter(|q| both(q)).collect();
    assert!(
        of_the_pair.iter().any(|q| own(q) == "stance"),
        "asked how it puts the reading's link: {of_the_pair:?}"
    );
    assert!(
        of_the_pair.iter().all(|q| own(q) != "link"),
        "never what else it states of the two: {of_the_pair:?}"
    );
}

/// S382: past the cap, a pair a reading of another document linked is asked all the same, in its
/// order and up to its own cap, so a correction that names many things is asked about the claim it
/// corrects; such a pair is asked only how the passage puts that link.
#[test]
fn a_pair_a_reading_linked_elsewhere_is_asked_past_the_cap() {
    let ranked: Vec<Pair> = (0..40)
        .map(|i| Pair {
            timed: false,
            a: i,
            b: i + 1,
            apart: i,
            signal: false,
        })
        .collect();
    let read = |p: &Pair| Ok(p.a == 25 || p.a >= 30);
    let asked = super::past_the_cap(&ranked, read).unwrap();
    assert_eq!(asked.len(), PAIRS_A_PASSAGE_MOST + READ_PAIRS_MOST);
    let first: Vec<Pair> = asked[..PAIRS_A_PASSAGE_MOST]
        .iter()
        .map(|(p, _)| *p)
        .collect();
    assert_eq!(first, ranked[..PAIRS_A_PASSAGE_MOST]);
    assert!(asked[..PAIRS_A_PASSAGE_MOST].iter().all(|(_, only)| !only));
    assert!(
        asked[PAIRS_A_PASSAGE_MOST..].iter().all(|(_, only)| *only),
        "past the cap, only how the passage puts the reading's link"
    );
    assert_eq!(
        asked[PAIRS_A_PASSAGE_MOST].0.a, 25,
        "the first of those past the cap"
    );
    assert_eq!(asked.last().unwrap().0.a, 38, "its own cap");
    let none = super::past_the_cap(&ranked, |_| Ok(false)).unwrap();
    assert_eq!(none.len(), PAIRS_A_PASSAGE_MOST);
}

/// S391, criterion 2: a pair the passage was said to deny is asked which link it denies, with no
/// "none" among the answers; any other pair may answer none.
#[test]
fn a_denied_pairs_second_request_offers_no_none() {
    let a = thing("EVENT", "Furnace failure", None);
    let b = thing("EVENT", "Postponement", None);
    let offered = [Offered {
        link: "CAUSED".into(),
        says: "caused".into(),
    }];
    let keys = |denied: bool| match &link_asks(&a, &b, &offered, denied)[0].kind {
        FocusKind::Pick(options) => options.keys().cloned().collect::<Vec<_>>(),
        other => panic!("{other:?}"),
    };
    assert_eq!(keys(false), ["link_0", "none", "other"]);
    assert_eq!(keys(true), ["link_0", "other"]);
    assert!(
        link_asks(&a, &b, &offered, true)[0]
            .instructions
            .contains("does not hold or did not happen")
    );
}

/// S391, criterion 2: the things put first among a passage's pairs are chosen by apex, as the
/// ontology joins a cause's ends: two claims come before a nearer pair with a person in it.
#[test]
fn happenings_are_chosen_by_apex() {
    let text = "Helen Okafor said the glass was cracked. Later the furnace was reported failing.";
    let mut helen = thing("PERSON", "Helen Okafor", None);
    helen.node.apex = "AGENT".into();
    let mut cracked = thing("CLAIM", "glass was cracked", None);
    cracked.node.apex = "PROPOSITION".into();
    let mut failing = thing("project.FAULT", "furnace was reported failing", None);
    failing.node.apex = "PROPOSITION".into();
    let things = [helen, cracked, failing];
    let (pairs, _) = pairs_of(text, &things);
    assert_eq!(
        (pairs[0].a, pairs[0].b),
        (1, 2),
        "a claim and a category of claim first: {pairs:?}"
    );
}

/// S393, its wording: a "decided" link is asked as the decision itself, so its other end is what
/// was decided, never what the decision is about.
#[test]
fn decided_is_asked_as_what_was_decided() {
    let helen = thing("PERSON", "Helen Okafor", None);
    let delay = thing("EVENT", "Postponement of the opening", None);
    let says = gloss("DECIDED").unwrap();
    let offered = [Offered {
        link: "DECIDED".into(),
        says: says.into(),
    }];
    let FocusKind::Pick(options) = &link_asks(&helen, &delay, &offered, false)[0].kind else {
        panic!("a pick");
    };
    assert_eq!(
        options["link_0"],
        "One of them made the decision, or gave the approval or ruling, that is the other."
    );
    let way = &claim_asks(&helen, &delay, says)[0];
    let FocusKind::Pick(ways) = &way.kind else {
        panic!("a pick");
    };
    assert_eq!(
        ways["a_to_b"],
        "A made the decision, or gave the approval or ruling, that is B."
    );
}

/// S393, at the arc's end: the other folder's report still had "Helen Okafor decided the spring
/// exhibition" written at 0.78 under the new wording, beside the reading's "decided the
/// postponement". Where the map already says who made a decision the passage names, the thing it
/// is about is not asked "decided" of the same person; the other links still are, and without that
/// decision in the map it is asked as before.
#[test]
fn decided_is_not_asked_of_what_a_decision_in_the_map_is_about() {
    let (_f, _d, store) = folder(&[("report.md", "Made up.")]);
    let g = Graph::new(&store).unwrap();
    let helen = g
        .add_node(cc_graph::NewNode::new("PERSON", "Helen Okafor"))
        .unwrap();
    let delay = g
        .add_node(cc_graph::NewNode::new(
            "EVENT",
            "postponement of the opening of the spring exhibition",
        ))
        .unwrap();
    let show = g
        .add_node(cc_graph::NewNode::new("EVENT", "Spring Exhibition"))
        .unwrap();
    let things: Vec<Thing> = [&helen, &delay, &show]
        .into_iter()
        .map(|id| Thing {
            node: g.node(id).unwrap().unwrap(),
            at: None,
        })
        .collect();
    let (h, s) = (&things[0].node, &things[2].node);
    assert!(
        !decision_names_it(&g, &things, h, s).unwrap(),
        "no decision in the map yet"
    );
    g.add_edge(cc_graph::NewEdge {
        from: helen.clone(),
        kind: "DECIDED".into(),
        to: delay.clone(),
        reason: cc_graph::Reason::new("the report says she decided it").unwrap(),
        deterministic: true,
        evidence: Vec::new(),
    })
    .unwrap();
    assert!(decision_names_it(&g, &things, h, s).unwrap());
    assert!(
        decision_names_it(&g, &things, s, h).unwrap(),
        "either way round"
    );
    assert!(
        !decision_names_it(&g, &things, h, &things[1].node).unwrap(),
        "the decision itself is asked"
    );
    assert!(named_within(
        "Spring Exhibition",
        "the spring exhibition's opening"
    ));
    assert!(!named_within(
        "exhibition opening",
        "decision to open the exhibition"
    ));
    assert!(!named_within("spring", "springs of the harbour"));
    assert!(
        !named_within("the opening", "the opening"),
        "a name is not within itself"
    );
}

/// S405: things found by code and the decision model, with no reading and no Locate, give a stated
/// cause its link, the one sentence that names both ends as its evidence, found by code.
#[tokio::test(flavor = "current_thread")]
async fn things_found_by_code_give_a_stated_cause_its_link_with_no_reading_and_no_locate() {
    const POSTPONED: &str = "The exhibition was postponed because the safety inspection failed.";
    let (_f, _d, store) = folder(&[("notice.md", POSTPONED)]);
    let shared = Ontology::base();
    let unread: BTreeSet<String> = cc_ingest::documents(&store)
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    let skims = async |_state: &str, asks: &[SkimAsk], _revision: &str| {
        Ok::<_, Entry>(SkimSaid::Answers(
            asks.iter()
                .map(|q| {
                    (
                        q.name.clone(),
                        if q.name == "causal" || q.name == "worth" {
                            0.9
                        } else {
                            0.2
                        },
                    )
                })
                .collect(),
        ))
    };
    skim(&store, &shared, SKIM, &unread, skims, |_, _| {}, &|| false)
        .await
        .unwrap();
    let passages: Vec<Chunk> = unread
        .iter()
        .flat_map(|d| cc_ingest::chunks(&store, d).unwrap())
        .collect();
    let typing = async |_state: &str, asks: &[FocusAsk]| {
        Ok::<_, Entry>(FocusSaid::Answers(
            asks.iter()
                .map(|a| {
                    let picked = FocusAnswer::Picked {
                        key: "event".into(),
                        p: 0.9,
                        all: BTreeMap::new(),
                    };
                    (a.name.clone(), picked)
                })
                .collect(),
        ))
    };
    let by = crate::found::FoundBy {
        model: "decider:test",
        under: "v1",
        cause_clauses: true,
    };
    let found = crate::found::find(&store, &shared, by, &passages, typing, &|| false)
        .await
        .unwrap();
    assert_eq!(found.written, 2, "{found:?}");

    let known = [(
        (
            "The exhibition was postponed",
            "the safety inspection failed",
        ),
        "stated",
        asserted(&[("caused", 0.95)], "b_to_a"),
    )];
    let asked = RefCell::new(Vec::new());
    let report = focus(
        &store,
        &shared,
        BY,
        decides(&known, &asked),
        NO_LOCATE,
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!((report.written, report.held), (1, 0), "{report:?}");
    edge(
        &store,
        ("EVENT", "the safety inspection failed"),
        "CAUSED",
        ("EVENT", "The exhibition was postponed"),
    )
    .expect("the link is written");
    let evidence = Graph::new(&store)
        .unwrap()
        .evidence(&EvidenceOf::Edge {
            from: NodeId::of("EVENT", "the safety inspection failed"),
            kind: "CAUSED".into(),
            to: NodeId::of("EVENT", "The exhibition was postponed"),
        })
        .unwrap();
    assert_eq!(
        evidence
            .iter()
            .map(|e| e.snippet.as_str())
            .collect::<Vec<_>>(),
        vec![POSTPONED]
    );
}

/// S426: options many questions share are explained once, beneath the state; one question alone,
/// or questions whose options differ, keep their own.
#[test]
fn options_that_questions_share_are_explained_once() {
    let ask = |name: &str, says: &str| pick(name.into(), format!("{name}?"), &[("x", says)]);
    let mut two = [ask("a", "an ex"), ask("b", "an ex")];
    let state = said_once("The text.", "What it is:", &mut two);
    assert_eq!(state, "The text.\n\nWhat it is:\n- x: an ex");
    let bare = FocusKind::Pick(BTreeMap::from([("x".to_string(), String::new())]));
    assert!(two.iter().all(|a| a.kind == bare));

    for mut own in [
        vec![ask("a", "an ex")],
        vec![ask("a", "an ex"), ask("b", "a why")],
    ] {
        let before = own.clone();
        let state = said_once("The text.", "What it is:", &mut own);
        assert_eq!((state.as_str(), own), ("The text.", before));
    }
}
