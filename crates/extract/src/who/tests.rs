//! Story S427: who, when and where of each statement. The decision model is a script; the causes are
//! written first as that step writes them.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use super::*;
use crate::causes::{CausesBy, find as find_causes};
use crate::focus::{FocusAnswer, FocusKind};
use crate::found::{FoundBy, find as find_names};
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use std::cell::{Cell, RefCell};

/// Invented minutes: a heading, a decision with the date it was moved from and the one it was moved to,
/// a report of someone else's failure, and a log whose dates stand in a column of their own.
const MINUTES: &str = "Orchard Mill, minutes by Ines Duarte\n\n\
On 4 March 2031 Ines Duarte moved the opening from 9 April to 20 May.\n\n\
The kiln cracked at Orchard Mill. The tiles were late.\n\n\
| Date | Entry |\n| --- | --- |\n\
| 2 Feb 2031 | Piotr Lind signed for the tiles at the gate. Nobody checked them. |\n";
const MOVED: &str = "On 4 March 2031 Ines Duarte moved the opening from 9 April to 20 May";

/// The script: what each name is typed as, what is a label, the one cause, and each name's part in a
/// statement ("named" unless said).
struct Script {
    kinds: &'static [(&'static str, &'static str)],
    labels: &'static [&'static str],
    cause: (&'static str, &'static str),
    parts: &'static [(&'static str, &'static str, &'static str, f64)],
    asked: RefCell<Vec<(String, String)>>,
    fails: Cell<usize>,
}

fn script() -> Script {
    Script {
        kinds: &[
            ("Ines Duarte", "person"),
            ("Piotr Lind", "person"),
            ("Orchard Mill", "place"),
        ],
        labels: &["Orchard Mill, minutes by Ines Duarte"],
        cause: ("The kiln cracked at Orchard Mill", "The tiles were late"),
        parts: &[
            ("4 March 2031", "moved the opening", "when", 0.95),
            ("Ines Duarte", "moved the opening", "decided", 0.9),
            ("9 April", "moved the opening", "former", 0.9),
            ("20 May", "moved the opening", "when", 0.6),
            ("Orchard Mill", "kiln cracked", "there", 0.9),
            ("2 February 2031", "signed for the tiles", "when", 0.96),
            ("2 February 2031", "Nobody checked", "when", 0.96),
            ("Piotr Lind", "signed for the tiles", "did", 0.97),
            ("Ines Duarte", "minutes by", "did", 0.97),
        ],
        asked: RefCell::default(),
        fails: Cell::new(0),
    }
}

fn quoted(text: &str, n: usize) -> &str {
    text.split('"').nth(2 * n + 1).unwrap_or_default()
}

impl Script {
    fn said(&self, state: &str, a: &FocusAsk) -> FocusAnswer {
        let FocusKind::Pick(options) = &a.kind else {
            return FocusAnswer::Yes(0.03);
        };
        let number = a.instructions.split(['[', ']']).nth(1).unwrap_or_default();
        let words = state
            .lines()
            .filter_map(|l| l.strip_prefix('[')?.split_once("] "))
            .find(|(n, _)| *n == number)
            .map(|(_, w)| w)
            .unwrap_or_default();
        let (key, p) = if a.name.starts_with("kind_") {
            let name = quoted(&a.instructions, 0);
            let kind = self.kinds.iter().find(|k| k.0 == name).map(|k| k.1);
            let kind = kind.unwrap_or("none");
            assert!(options.contains_key(kind), "{kind}");
            (kind.to_string(), 0.95)
        } else if a.name.starts_with("states_") {
            let label = self.labels.contains(&words);
            (if label { "label" } else { "event" }.to_string(), 0.95)
        } else if a.name.starts_with("check_") {
            let pair = (quoted(&a.instructions, 0), quoted(&a.instructions, 1));
            let cause = pair == self.cause;
            (if cause { "cause" } else { "none" }.to_string(), 0.95)
        } else if a.name.starts_with("part_") {
            self.asked
                .borrow_mut()
                .push((a.instructions.clone(), words.to_string()));
            // Of a phrase, or of an entry beside its date, the question says which.
            let of_it = a.instructions.split(" of \"").nth(1);
            let about = of_it.map_or(words, |s| s.trim_end_matches(['"', '?']));
            let name = quoted(&a.instructions, 0);
            self.parts
                .iter()
                .find(|x| x.0 == name && about.contains(x.1))
                .map_or(("named".into(), 0.9), |x| (x.2.to_string(), x.3))
        } else {
            let effect = state
                .lines()
                .filter_map(|l| l.strip_prefix('[')?.split_once("] "))
                .find(|(_, w)| words == self.cause.0 && *w == self.cause.1)
                .map(|(n, _)| n.to_string());
            (effect.unwrap_or_else(|| "none".into()), 0.95)
        };
        let all = BTreeMap::from([(key.clone(), p)]);
        FocusAnswer::Picked { key, p, all }
    }

    async fn decide(&self, state: &str, asks: &[FocusAsk]) -> Result<FocusSaid, Entry> {
        if self.fails.get() > 0 {
            self.fails.set(self.fails.get() - 1);
            return Err(Entry::new("test/failed", "It failed.", "Try again."));
        }
        Ok(FocusSaid::Answers(
            asks.iter()
                .map(|a| {
                    // The gates say yes to the cause alone.
                    let yes = a.kind == FocusKind::YesNo
                        && (a.name.starts_with("leads_") || a.name.starts_with("reasoned_"));
                    let said = match yes {
                        true => FocusAnswer::Yes(0.9),
                        false => self.said(state, a),
                    };
                    (a.name.clone(), said)
                })
                .collect(),
        ))
    }

    /// The names, then the causes, as a map finds them before this step.
    async fn before(&self, store: &ProjectStore) {
        let o = Ontology::base();
        let by = FoundBy {
            model: "decider:test",
            under: "v1",
            cause_clauses: false,
        };
        let decide = async |s: &str, a: &[FocusAsk]| self.decide(s, a).await;
        find_names(store, &o, by, &passages(store), decide, &|| false)
            .await
            .unwrap();
        let by = CausesBy {
            model: "decider:test",
            under: "v1",
        };
        let r = find_causes(store, &o, by, &passages(store), decide, &|| false)
            .await
            .unwrap();
        assert_eq!(r.written, 1, "{r:?}");
    }

    async fn find(&self, store: &ProjectStore, stop: bool) -> WhoReport {
        let by = WhoBy {
            model: "decider:test",
            under: "v1",
        };
        let decide = async |s: &str, a: &[FocusAsk]| self.decide(s, a).await;
        find(
            store,
            &Ontology::base(),
            by,
            &passages(store),
            decide,
            &|| stop,
        )
        .await
        .unwrap()
    }
}

fn folder(text: &str) -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("who-folder").unwrap();
    std::fs::write(folder.path().join("minutes.md"), text).unwrap();
    let (data, store) = temp_project("who").unwrap();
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

/// The map's links but its causes, by name.
fn links(store: &ProjectStore) -> Vec<String> {
    let g = Graph::new(store).unwrap();
    let nodes = g.best_connected(500).unwrap().items;
    let ids: Vec<NodeId> = nodes.iter().map(|n| n.id.clone()).collect();
    let name = |id: &NodeId| nodes.iter().find(|n| n.id == *id).unwrap().name.clone();
    let mut out: Vec<String> = g
        .edges_among(&ids)
        .unwrap()
        .iter()
        .filter(|e| e.kind != "CAUSED")
        .map(|e| format!("{} {} {}", name(&e.from), e.kind, name(&e.to)))
        .collect();
    out.sort();
    out
}

#[tokio::test(flavor = "current_thread")]
async fn each_name_is_joined_to_what_its_statement_tells_as_system_one_puts_it() {
    let (_f, _d, store) = folder(MINUTES);
    let s = script();
    s.before(&store).await;
    let report = s.find(&store, false).await;
    assert_eq!(
        links(&store),
        [
            "Ines Duarte DECIDED ".to_string() + MOVED,
            "Nobody checked them ON_DATE 2 February 2031".into(),
            MOVED.to_string() + " ON_DATE 4 March 2031",
            "Piotr Lind PARTICIPATED_IN Piotr Lind signed for the tiles at the gate".into(),
            "Piotr Lind signed for the tiles at the gate ON_DATE 2 February 2031".into(),
            "The kiln cracked at Orchard Mill LOCATED_AT Orchard Mill".into(),
        ],
        "the date it was moved from is no link, nor is one not sure enough"
    );
    assert_eq!((report.written, report.held, report.things), (6, 1, 3));
    // The kiln was in the map already, as a cause; the heading names people and tells nothing.
    let asked = s.asked.borrow().clone();
    assert!(asked.iter().all(|(_, words)| !words.contains("minutes by")));
    // An entry of a log is read with its row's date, and the question says which entry.
    let (ask, words) = asked.iter().find(|a| a.0.contains("Nobody")).unwrap();
    assert!(
        words.starts_with("2 Feb 2031: Nobody checked them"),
        "{words}"
    );
    assert!(ask.ends_with("tells of \"Nobody checked them\"?"), "{ask}");
    // Once read, nothing is asked again.
    assert_eq!(s.find(&store, false).await, WhoReport::default());
    assert_eq!(s.asked.borrow().len(), asked.len());
}

#[tokio::test(flavor = "current_thread")]
async fn a_stretch_waits_for_its_causes_and_a_failed_request_is_tried_again() {
    let (_f, _d, store) = folder(MINUTES);
    let s = script();
    assert_eq!(s.find(&store, false).await.left, 1, "its causes first");
    s.before(&store).await;
    assert!(s.find(&store, true).await.ended.is_some());
    s.fails.set(1);
    let failed = s.find(&store, false).await;
    assert_eq!((failed.failed, failed.written), (1, 0));
    assert!(failed.words().unwrap().contains("tried at the next map"));
    assert_eq!(s.find(&store, false).await.written, 6);
}

/// Arc F2's review: a stretch the causes step gave up after its tries is read for who it names all
/// the same: it has no causes to join them to, and left waiting on them it would stay unread for
/// good, and its document with it.
#[tokio::test(flavor = "current_thread")]
async fn a_stretch_its_causes_gave_up_is_read_and_never_left_waiting() {
    let (_f, _d, store) = folder(MINUTES);
    let s = script();
    let o = Ontology::base();
    let decide = async |st: &str, a: &[FocusAsk]| s.decide(st, a).await;
    let by = FoundBy {
        model: "decider:test",
        under: "v1",
        cause_clauses: false,
    };
    find_names(&store, &o, by, &passages(&store), decide, &|| false)
        .await
        .unwrap();
    let by = CausesBy {
        model: "decider:test",
        under: "v1",
    };
    for _ in 0..TRIES_MOST {
        s.fails.set(1_000);
        let r = find_causes(&store, &o, by, &passages(&store), decide, &|| false)
            .await
            .unwrap();
        assert_eq!(r.written, 0, "{r:?}");
    }
    s.fails.set(0);
    let r = s.find(&store, false).await;
    assert_eq!(r.left, 0, "{r:?}");
    assert!(r.written > 0, "{r:?}");
}

#[test]
fn a_name_bears_on_the_whole_statement_or_the_phrase_that_holds_it() {
    let node = |name: &str| Node {
        id: NodeId::of("EVENT", name),
        kind: "EVENT".into(),
        apex: "EVENT".into(),
        name: name.into(),
        occurred_at: None,
        props: serde_json::Value::Null,
        date_inferred: false,
    };
    let held = |name: &str, at| Held {
        node: node(name),
        at,
    };
    let (cause, result) = (held("the storm", (0, 10)), held("the delay", (20, 30)));
    let both = [cause.clone(), result.clone()];
    let is = |t: To, h: &Held| assert_eq!(t, To::Thing(h.clone()));
    is(bears_on(&both, (0, 30), (4, 8)), &cause);
    is(bears_on(&both, (0, 30), (21, 25)), &result);
    is(bears_on(&both, (0, 40), (33, 38)), &result);
    let whole = held("all of it", (0, 30));
    let three = [cause, result, whole.clone()];
    is(bears_on(&three, (0, 30), (4, 8)), &whole);
    assert_eq!(bears_on(&[], (0, 30), (4, 8)), To::Statement);
}
