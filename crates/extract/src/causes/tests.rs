#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::*;
use cc_graph::{EvidenceOf, Graph, LinkProposal};
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use std::cell::Cell;

/// Made-up minutes: a decision, then its two reasons in a later paragraph with no word that joins
/// them; a worry, a rumour, a rule and a line nothing came of.
const MINUTES: &str = "Millbrook Hall, minutes\n\nThe trustees closed the main hall for the winter.\n\n\
The caretaker read out the bookings. Mr Hale asked for the window to be opened.\n\n\
There were two reasons. The boiler would not light. The insurer had withdrawn its cover.\n\n\
Doors must be locked after every booking. Some say the choir left over the rent.";

const CLOSED: &str = "The trustees closed the main hall for the winter";
const BOILER: &str = "The boiler would not light";
const INSURER: &str = "The insurer had withdrawn its cover";

/// What a scripted decision model holds: each statement's kind (an event unless said), the causes it
/// picks and how the check puts them, and the statements it says hold a cause of their own.
#[derive(Default)]
struct Script {
    kinds: Vec<(&'static str, &'static str)>,
    causes: Vec<(&'static str, &'static str, &'static str, f64)>,
    inside: Vec<(&'static str, &'static str, &'static str)>,
    asked: Cell<usize>,
    fails: Cell<usize>,
}

fn quoted(text: &str, n: usize) -> &str {
    text.split('"').nth(2 * n + 1).unwrap_or_default()
}

impl Script {
    fn said(&self, state: &str, a: &FocusAsk) -> FocusAnswer {
        let page: Vec<(&str, &str)> = state
            .lines()
            .filter_map(|l| l.strip_prefix('[')?.split_once("] "))
            .collect();
        let number = a.instructions.split(['[', ']']).nth(1).unwrap_or_default();
        let words = page.iter().find(|(n, _)| *n == number).map(|(_, w)| *w);
        let about = |name: &str| a.name.starts_with(name);
        let words = words.unwrap_or_default();
        let o = match &a.kind {
            FocusKind::YesNo => {
                let yes = if about("holds_") {
                    self.inside.iter().any(|i| i.0 == words)
                } else if about("leads_") {
                    self.causes.iter().any(|c| c.0 == words)
                } else {
                    self.causes.iter().any(|c| c.1 == words)
                };
                return FocusAnswer::Yes(if yes { 0.97 } else { 0.03 });
            }
            FocusKind::Pick(o) => o,
        };
        let numbered = |says: &str| {
            let (n, _) = page.iter().find(|(_, w)| *w == says)?;
            o.contains_key(*n).then(|| (*n).to_string())
        };
        let phrase = |says: &str| {
            assert!(o.contains_key(says), "{says} is a phrase");
            says.to_string()
        };
        let (key, p) = if about("states_") {
            let kind = self.kinds.iter().find(|k| k.0 == words);
            (kind.map_or("event", |k| k.1).to_string(), 0.95)
        } else if about("cause_") {
            let it = self.inside.iter().find(|i| i.0 == words).unwrap();
            (phrase(it.1), 0.9)
        } else if about("result_") {
            let it = self.inside.iter().find(|i| i.0 == words).unwrap();
            (phrase(it.2), 0.9)
        } else if about("effects_") {
            let it = self.causes.iter().filter(|c| c.0 == words);
            let found = it.filter_map(|c| Some((numbered(c.1)?, 0.9))).next();
            found.unwrap_or(("none".into(), 0.97))
        } else if about("reason_") {
            let it = self.causes.iter().filter(|c| c.1 == words);
            let found = it.filter_map(|c| Some((numbered(c.0)?, 0.9))).next();
            found.unwrap_or(("none".into(), 0.97))
        } else {
            let pair = (quoted(&a.instructions, 0), quoted(&a.instructions, 1));
            let it = self.causes.iter().find(|c| (c.0, c.1) == pair);
            let own = self.inside.iter().any(|i| (i.1, i.2) == pair);
            match it {
                Some(c) => (c.2.to_string(), c.3),
                None if own => ("cause".into(), 0.95),
                None => ("none".into(), 0.97),
            }
        };
        let all = BTreeMap::from([(key.clone(), p)]);
        FocusAnswer::Picked { key, p, all }
    }

    async fn find(&self, store: &ProjectStore, stop: bool) -> CausesReport {
        let decide = async |state: &str, asks: &[FocusAsk]| {
            self.asked.set(self.asked.get() + 1);
            if self.fails.get() > 0 {
                self.fails.set(self.fails.get() - 1);
                return Err(Entry::new("test/failed", "It failed.", "Try again."));
            }
            Ok(FocusSaid::Answers(
                asks.iter()
                    .map(|a| (a.name.clone(), self.said(state, a)))
                    .collect(),
            ))
        };
        find(
            store,
            &Ontology::base(),
            BY,
            &passages(store),
            decide,
            &|| stop,
        )
        .await
        .unwrap()
    }
}

const BY: CausesBy<'static> = CausesBy {
    model: "decider:test",
    under: "v1",
};

fn folder(files: &[(&str, &str)]) -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("causes-folder").unwrap();
    for (name, text) in files {
        std::fs::write(folder.path().join(name), text).unwrap();
    }
    let (data, store) = temp_project("causes").unwrap();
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

fn proposals(store: &ProjectStore) -> Vec<LinkProposal> {
    Proposals::open(store).unwrap().list().unwrap()
}

/// Each cause kept, by name: cause, link, effect, whether written.
fn told(store: &ProjectStore) -> Vec<(String, String, String, bool)> {
    let graph = Graph::new(store).unwrap();
    let name = |id: &NodeId| graph.node(id).unwrap().map(|n| n.name);
    let mut out: Vec<_> = proposals(store)
        .iter()
        .map(|p| {
            let own = p.names.clone().expect("its ends' names");
            if p.written {
                assert_eq!(name(&p.from).as_ref(), Some(&own.0));
                assert_eq!(name(&p.to).as_ref(), Some(&own.1));
            }
            (own.0, p.kind.clone(), own.1, p.written)
        })
        .collect();
    out.sort();
    out
}

fn row(a: &str, link: &str, b: &str, written: bool) -> (String, String, String, bool) {
    (a.into(), link.into(), b.into(), written)
}

fn minutes() -> Script {
    Script {
        kinds: vec![
            ("Millbrook Hall, minutes", "label"),
            ("There were two reasons", "pointer"),
            ("Doors must be locked after every booking", "rule"),
            (BOILER, "state"),
        ],
        causes: vec![
            (BOILER, CLOSED, "reason", 0.95),
            (INSURER, CLOSED, "cause", 0.96),
        ],
        ..Script::default()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_decisions_reasons_paragraphs_later_are_both_its_causes() {
    let (_f, _d, store) = folder(&[("minutes.md", MINUTES)]);
    let script = minutes();
    let report = script.find(&store, false).await;
    assert_eq!((report.written, report.held), (2, 0), "{report:?}");
    assert_eq!(
        told(&store),
        [
            row(BOILER, "CONTRIBUTED_TO", CLOSED, true),
            row(INSURER, "CAUSED", CLOSED, true),
        ]
    );
    // Only what a cause joins is a thing of the map: no line that stands alone.
    let graph = Graph::new(&store).unwrap();
    assert_eq!(report.things, 3);
    assert_eq!(graph.stats().unwrap().nodes, 3, "{:?}", graph.stats());

    // Read once: the same text asks nothing again.
    let asked = script.asked.get();
    let again = script.find(&store, false).await;
    assert_eq!((again.stretches, script.asked.get()), (0, asked));
}

/// A statement's own words are its evidence, and the two are two quotes where they lie far apart.
#[tokio::test(flavor = "current_thread")]
async fn a_cause_stands_on_the_words_that_state_both_its_ends() {
    let far = MINUTES.replace(
        "Mr Hale asked",
        &format!("{}Mr Hale asked", "The list was long. ".repeat(40)),
    );
    for (text, quotes) in [(MINUTES, 1), (far.as_str(), 2)] {
        let (_f, _d, store) = folder(&[("minutes.md", text)]);
        minutes().find(&store, false).await;
        let evidence = Graph::new(&store)
            .unwrap()
            .evidence(&EvidenceOf::Edge {
                from: NodeId::of("EVENT", INSURER),
                kind: "CAUSED".into(),
                to: NodeId::of("EVENT", CLOSED),
            })
            .unwrap();
        assert_eq!(evidence.len(), quotes, "{evidence:?}");
        let all: String = evidence.iter().map(|e| e.snippet.as_str()).collect();
        assert!(all.contains(INSURER) && all.contains(CLOSED), "{all}");
        for e in &evidence {
            assert!(text.contains(&e.snippet), "word for word: {}", e.snippet);
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_rumour_a_risk_and_a_mistake_are_kept_to_check_and_never_written() {
    for (put, p, links, why) in [
        ("claimed", 0.9, 1, "someone the source reports"),
        ("possible", 0.9, 1, "as a possibility"),
        ("wrong", 0.9, 2, "it is not so"),
        // Not surely denied: kept to check, and no link elsewhere is held on it.
        ("wrong", 0.6, 1, "not sure enough"),
    ] {
        let (_f, _d, store) = folder(&[("minutes.md", MINUTES)]);
        let script = Script {
            causes: vec![(BOILER, CLOSED, put, p)],
            ..minutes()
        };
        let report = script.find(&store, false).await;
        assert_eq!((report.written, report.held), (0, 1), "{put}: {report:?}");
        // What waits to be checked puts nothing in the map, where it would stand without a link.
        assert_eq!(Graph::new(&store).unwrap().stats().unwrap().nodes, 0);
        assert!(told(&store).iter().all(|t| t.0 == BOILER && t.2 == CLOSED));
        let kept = proposals(&store);
        assert_eq!(kept.len(), links, "{put}: {kept:?}");
        assert!(kept.iter().all(|k| k.why.contains(why)), "{kept:?}");
        let denied = kept.iter().any(|k| k.stance == Stance::Denied);
        assert_eq!(denied, put == "wrong" && p >= DENIAL_AT);
    }
}

/// "Because" in one statement and a chain from it: what came of the statement came of its result.
#[tokio::test(flavor = "current_thread")]
async fn a_chain_through_a_statement_that_holds_its_own_cause_is_one_chain() {
    const STRIKE: &str = "The strike at the port delayed the spring deliveries";
    const SHOPS: &str = "Three shops ran out of seed";
    let (_f, _d, store) = folder(&[(
        "note.md",
        "The strike at the port delayed the spring deliveries. Three shops ran out of seed.",
    )]);
    let script = Script {
        causes: vec![
            (STRIKE, SHOPS, "cause", 0.96),
            ("the spring deliveries", SHOPS, "cause", 0.95),
        ],
        inside: vec![(STRIKE, "The strike at the port", "the spring deliveries")],
        ..Script::default()
    };
    script.find(&store, false).await;
    assert_eq!(
        told(&store),
        [
            row(
                "The strike at the port",
                "CAUSED",
                "the spring deliveries",
                true
            ),
            row("the spring deliveries", "CAUSED", SHOPS, true),
        ]
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_request_is_tried_up_to_its_limit_and_a_stop_is_no_try() {
    let (_f, _d, store) = folder(&[("minutes.md", MINUTES)]);
    let script = minutes();
    let stopped = script.find(&store, true).await;
    assert_eq!((stopped.left, script.asked.get()), (1, 0), "{stopped:?}");
    script.fails.set(usize::MAX);
    for _ in 0..TRIES_MOST {
        assert_eq!(script.find(&store, false).await.failed, 1);
    }
    let asked = script.asked.get();
    assert_eq!(script.find(&store, false).await.failed, 0);
    assert_eq!(script.asked.get(), asked, "left alone after its last try");
}

/// The decision model going away ends the step, and the stretch waits, untried.
#[tokio::test(flavor = "current_thread")]
async fn with_the_decision_model_away_the_step_ends_and_the_text_waits() {
    let (_f, _d, store) = folder(&[("minutes.md", MINUTES)]);
    let away = async |_: &str, _: &[FocusAsk]| {
        Err(Entry::new(
            cc_catalogue::DECISION_AWAY,
            "It is away.",
            "Wait.",
        ))
    };
    let report = find(
        &store,
        &Ontology::base(),
        BY,
        &passages(&store),
        away,
        &|| false,
    )
    .await
    .unwrap();
    assert!(report.ended.is_some() && report.left == 1, "{report:?}");
    assert_eq!(minutes().find(&store, false).await.written, 2);
}

/// What the step wrote stands while the text does, and goes with it.
#[tokio::test(flavor = "current_thread")]
async fn an_edited_document_takes_back_the_causes_of_its_old_text() {
    let (f, _d, store) = folder(&[("minutes.md", MINUTES)]);
    minutes().find(&store, false).await;
    let doc = cc_ingest::documents(&store).unwrap().remove(0);
    let graph = Graph::new(&store).unwrap();
    let standing = || {
        let mut parts = crate::focus::standing_parts(&store, &doc.id, &passages(&store)).unwrap();
        parts.extend(crate::found::standing_parts(&store, &doc.id, &passages(&store)).unwrap());
        parts
    };
    crate::focus::tidy(&store).unwrap();
    graph.retract_stale(&doc.id, &standing()).unwrap();
    assert_eq!(told(&store).len(), 2, "an unchanged text keeps them");
    assert_eq!(graph.stats().unwrap().edges, 2);

    std::fs::write(
        f.path().join("minutes.md"),
        "Nothing was decided this month.",
    )
    .unwrap();
    map_folder(f.path(), &store, |_| {}).unwrap();
    crate::focus::tidy(&store).unwrap();
    crate::found::forget_gone(&store, &passages(&store)).unwrap();
    graph.retract_stale(&doc.id, &standing()).unwrap();
    assert_eq!(told(&store).len(), 0);
    assert_eq!(graph.stats().unwrap().nodes, 0);
}

/// The cut is the one the method was proven with, over sixteen invented documents end to end.
#[test]
fn a_long_text_is_cut_where_the_method_was_proven() {
    let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/causes");
    let golden: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(at.join("golden.json")).unwrap()).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(at.join("documents"))
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    files.sort();
    let text: Vec<String> = files
        .iter()
        .map(|f| std::fs::read_to_string(f).unwrap())
        .collect();
    let cut: serde_json::Value = stretches("d", &text.join("\n"))
        .iter()
        .map(|s| serde_json::json!([s.start, s.end]))
        .collect();
    assert_eq!(cut, golden["stretches"]);
}

/// A request asks no more than the app sends at once, and every question is asked once.
#[test]
fn questions_are_shared_out_by_how_much_they_say() {
    let asks = |n: usize, long: usize| -> Vec<FocusAsk> {
        (0..n)
            .map(|i| yes_or_no(format!("q{i:03}"), "x".repeat(long)))
            .collect()
    };
    let sizes = |asks: &[FocusAsk]| -> Vec<usize> {
        let mut r = requests(asks);
        r.reverse();
        assert_eq!(r.concat(), asks, "each once, in order");
        r.iter().map(|x| x.len()).collect()
    };
    assert_eq!(sizes(&asks(150, 40)), [64, 64, 22]);
    assert_eq!(sizes(&asks(40, 4_000)), [10, 10, 10, 10]);
    assert_eq!(
        sizes(&asks(2, 60_000)),
        [1, 1],
        "one too long is still asked"
    );
}

/// A page is sent whole in each request and its statements are never repeated as options: what a
/// decision costs is the text it reads.
#[tokio::test(flavor = "current_thread")]
async fn a_page_is_read_by_its_numbers_and_never_sent_again_as_options() {
    let (_f, _d, store) = folder(&[("minutes.md", MINUTES)]);
    let script = minutes();
    let seen = std::cell::RefCell::new(Vec::new());
    let decide = async |state: &str, asks: &[FocusAsk]| {
        seen.borrow_mut().push((state.to_string(), asks.to_vec()));
        let said = asks.iter().map(|a| (a.name.clone(), script.said(state, a)));
        Ok(FocusSaid::Answers(said.collect()))
    };
    let passages = passages(&store);
    find(&store, &Ontology::base(), BY, &passages, decide, &|| false)
        .await
        .unwrap();
    let seen = seen.into_inner();
    // What each is; whether anything came of it; what did; whether the rest have a reason; the check.
    assert_eq!(
        seen.len(),
        5,
        "{:?}",
        seen.iter().map(|s| &s.1[0].name).collect::<Vec<_>>()
    );
    for (state, asks) in &seen {
        assert!(state.starts_with("The passage, as numbered statements in order:\n["));
        for a in asks {
            if let FocusKind::Pick(o) = &a.kind {
                assert!(o.values().all(String::is_empty), "{a:?}");
                assert!(!o.contains_key(BOILER), "{a:?}");
            }
        }
    }
}

/// The unsure check is asked again with its answers spelt out, and the mean of the two stands.
#[tokio::test(flavor = "current_thread")]
async fn an_unsure_check_is_asked_again_and_the_mean_stands() {
    let pairs = BTreeMap::from([
        ("check_000_001".to_string(), ("A1".into(), "B1".into())),
        ("check_000_002".to_string(), ("A2".into(), "B2".into())),
    ]);
    let asked = Cell::new(0);
    let decide = async |_: &str, asks: &[FocusAsk]| {
        asked.set(asked.get() + asks.len());
        let said = asks.iter().map(|a| {
            let FocusKind::Pick(o) = &a.kind else {
                panic!("a check is a choice")
            };
            let p = match (a.name.as_str(), o["cause"].is_empty()) {
                ("check_000_001", true) => 0.5,
                ("check_000_001", false) => 0.9,
                _ => 0.95,
            };
            let all = BTreeMap::from([("cause".to_string(), p), ("none".to_string(), 1.0 - p)]);
            let key = "cause".to_string();
            (a.name.clone(), FocusAnswer::Picked { key, p, all })
        });
        Ok(FocusSaid::Answers(said.collect()))
    };
    let Ok(said) = check(&decide, "page", &pairs).await else {
        panic!("answered")
    };
    assert!((of(&said["check_000_001"], "cause") - 0.7).abs() < 1e-9);
    assert!((of(&said["check_000_002"], "cause") - 0.95).abs() < 1e-9);
    assert_eq!(asked.get(), 3, "only the unsure one twice");
}

/// A large request that fails is asked once more, in halves; one that still fails ends the stretch.
#[tokio::test(flavor = "current_thread")]
async fn a_large_request_that_fails_is_asked_again_in_halves() {
    let asks: Vec<FocusAsk> = (0..32)
        .map(|i| yes_or_no(format!("q{i:03}"), "Is it?".into()))
        .collect();
    for (most, answered) in [(16, true), (8, false)] {
        let sent = Cell::new(0);
        let decide = async |_: &str, some: &[FocusAsk]| {
            sent.set(sent.get() + 1);
            if some.len() > most {
                return Err(Entry::new("test/slow", "Too slow.", "Try again."));
            }
            let said = some.iter().map(|a| (a.name.clone(), FocusAnswer::Yes(0.9)));
            Ok(FocusSaid::Answers(said.collect()))
        };
        let out = put(&decide, "page", &asks).await;
        assert_eq!(out.is_ok_and(|o| o.len() == 32), answered);
        assert_eq!(sent.get(), if answered { 3 } else { 2 });
    }
}

/// S428: a phrase that only points back is never offered to the person as a cause.
#[test]
fn a_phrase_that_only_points_back_names_no_cause() {
    for points in ["This means", "which meant that", "This is the reason"] {
        assert!(only_points(points), "{points}");
    }
    for names in ["the storm", "this delay", "It did not light", "The lens"] {
        assert!(!only_points(names), "{names}");
    }
}
