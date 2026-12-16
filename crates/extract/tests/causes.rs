//! Story S426, held to its result: sixteen invented documents, each with the causes a reader told
//! nothing of the method found in it (`causes/key.json`), are read for their causes as a map reads
//! them, with the decision model's own answers replayed from `causes/recorded.json`. So a change to
//! the rules, the checks or the policy that loses causes, or writes one a document denies, fails
//! here with no model at hand.
//!
//! An answer is found by its whole question. A change to a question, to how a text is cut or to
//! the decision model needs the answers recorded again, which asks the model and is a measurement:
//! `CC_LIVE_S1=<url> CC_LIVE_S1_KEY_FILE=<path> CC_LIVE_S1_MODEL=<name> cargo test -p cc-extract
//! --test causes -- --nocapture`. It keeps each answer as it comes, so it can be stopped and run on.

use cc_catalogue::{Catalogued, Entry};
use cc_extract::causes::{CausesBy, find};
use cc_extract::focus::{FocusAnswer, FocusAsk, FocusKind, FocusSaid};
use cc_graph::{Graph, Ontology, Proposals};
use cc_models::{Answer, DecisionModel, OllamaSystemOne, Protocol, Question};
use cc_store::testing::temp_project;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// Of the causes a reader must find, how many the recorded answers give: no fewer may be found.
const FOUND_LEAST: usize = 147;

/// The key a yes or no's answer is kept under.
const YES: &str = "yes";

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/causes")
}

fn live() -> Option<OllamaSystemOne> {
    use cc_egress::{EgressConfig, Gateway, HostPort, Mode, OutboundLog};
    let url = std::env::var("CC_LIVE_S1").ok()?;
    let key = std::fs::read_to_string(std::env::var("CC_LIVE_S1_KEY_FILE").ok()?).ok()?;
    let gateway = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![HostPort::from_url(&url).ok()?],
        },
        OutboundLog::memory().0,
    )
    .ok()?;
    let host = cc_models::HostConfig {
        id: "live".into(),
        base_url: url,
        trusted_for_private: false,
        api_key: cc_models::ApiKey::parse(&key).ok(),
    };
    let client = cc_models::ModelClient::OpenAi(cc_models::OpenAiClient::new(gateway, host));
    let model = std::env::var("CC_LIVE_S1_MODEL").ok()?;
    Some(OllamaSystemOne::over(client, model).speaking(Protocol::Decisions))
}

/// A question by its whole text: the state, what is asked and every option.
fn key_of(state: &str, ask: &FocusAsk) -> String {
    let options = match &ask.kind {
        FocusKind::Pick(o) => json!(o),
        FocusKind::YesNo => Value::Null,
    };
    let whole = json!([state, ask.instructions, options]).to_string();
    hex::encode(&Sha256::digest(whole.as_bytes())[..8])
}

/// The decision model's answers as kept: each option at 0.01 or more, to three places; a yes or no
/// by how surely yes.
struct Recorded {
    answers: RefCell<BTreeMap<String, BTreeMap<String, f64>>>,
    asked: RefCell<BTreeSet<String>>,
    missing: Cell<usize>,
    live: Option<OllamaSystemOne>,
}

impl Recorded {
    fn open() -> Self {
        let kept = std::fs::read_to_string(fixtures().join("recorded.json")).unwrap_or_default();
        Self {
            answers: RefCell::new(serde_json::from_str(&kept).unwrap_or_default()),
            asked: RefCell::default(),
            missing: Cell::new(0),
            live: live(),
        }
    }

    fn save(&self, only_asked: bool) {
        let asked = self.asked.borrow();
        let lines: Vec<String> = self
            .answers
            .borrow()
            .iter()
            .filter(|(k, _)| !only_asked || asked.contains(*k))
            .map(|(k, v)| format!("{}:{}", json!(k), json!(v)))
            .collect();
        let path = fixtures().join("recorded.json");
        std::fs::write(path, format!("{{\n{}\n}}\n", lines.join(",\n"))).expect("saved");
    }

    async fn decide(&self, state: &str, asks: &[FocusAsk]) -> Result<FocusSaid, Entry> {
        let keys: Vec<String> = asks.iter().map(|a| key_of(state, a)).collect();
        self.asked.borrow_mut().extend(keys.iter().cloned());
        let unknown: BTreeMap<String, Question> = asks
            .iter()
            .zip(&keys)
            .filter(|(_, k)| !self.answers.borrow().contains_key(*k))
            .map(|(a, _)| {
                let instructions = a.instructions.clone();
                let ask = match a.kind.clone() {
                    FocusKind::Pick(criteria) => Question::Choice {
                        instructions,
                        criteria,
                    },
                    FocusKind::YesNo => Question::Noul { instructions },
                };
                (a.name.clone(), ask)
            })
            .collect();
        if !unknown.is_empty() {
            let Some(s1) = &self.live else {
                self.missing.set(self.missing.get() + unknown.len());
                return Err(Entry::new(
                    "test/not-recorded",
                    "A question has no recorded answer.",
                    "Record the answers again, as this file's head says.",
                ));
            };
            let said = s1.decide(state, &unknown).await.map_err(|e| e.entry())?;
            for (a, k) in asks.iter().zip(&keys) {
                let short = |p: f64| (p * 1000.0).round() / 1000.0;
                let kept = match said.get(&a.name) {
                    Some(Answer::Choice { probabilities, .. }) => probabilities
                        .iter()
                        .filter(|(_, p)| **p >= 0.01)
                        .map(|(o, p)| (o.clone(), short(*p)))
                        .collect(),
                    Some(Answer::Noul { yes, .. }) => {
                        BTreeMap::from([(YES.to_string(), short(*yes))])
                    }
                    _ => continue,
                };
                self.answers.borrow_mut().insert(k.clone(), kept);
            }
            self.save(false);
        }
        let answers = self.answers.borrow();
        Ok(FocusSaid::Answers(
            asks.iter()
                .zip(&keys)
                .filter_map(|(a, k)| {
                    let all = answers.get(k)?.clone();
                    if a.kind == FocusKind::YesNo {
                        return Some((a.name.clone(), FocusAnswer::Yes(*all.get(YES)?)));
                    }
                    let (key, p) = all.iter().max_by(|a, b| a.1.total_cmp(b.1))?;
                    let (key, p) = (key.clone(), *p);
                    Some((a.name.clone(), FocusAnswer::Picked { key, p, all }))
                })
                .collect(),
        ))
    }
}

/// Whether an end's name holds one of the words the key gives for it.
fn names(words: &Value, name: &str) -> bool {
    let name = name.to_lowercase();
    let words = words.as_array().expect("words");
    words
        .iter()
        .any(|w| name.contains(w.as_str().expect("a word")))
}

#[tokio::test]
async fn the_causes_readers_found_are_found_and_none_a_document_denies_is_written() {
    let folder = fixtures().join("documents");
    let (_t, store) = temp_project("causes-key").expect("project");
    cc_ingest::map_folder(&folder, &store, |_| {}).expect("mapped");
    let recorded = Recorded::open();
    let key: Value =
        serde_json::from_str(&std::fs::read_to_string(fixtures().join("key.json")).expect("key"))
            .expect("its JSON");
    let by = CausesBy {
        model: "recorded",
        under: "v1",
    };
    let (mut found, mut needed, mut in_key, mut written) = (0, 0, 0, 0);
    let (mut denied, mut missed) = (Vec::new(), Vec::new());
    for doc in cc_ingest::documents(&store).expect("documents") {
        let from = std::time::Instant::now();
        let passages = cc_ingest::chunks(&store, &doc.id).expect("passages");
        let report = find(
            &store,
            &Ontology::base(),
            by,
            &passages,
            async |state: &str, asks: &[FocusAsk]| recorded.decide(state, asks).await,
            &|| false,
        )
        .await
        .expect("found");
        assert_eq!(recorded.missing.get(), 0, "{}: not recorded", doc.path);
        assert_eq!((report.failed, report.left), (0, 0), "{}", doc.path);
        let graph = Graph::new(&store).expect("graph");
        let name = |id| graph.node(id).expect("read").expect("a thing").name;
        let links: Vec<(String, String)> = Proposals::open(&store)
            .expect("open")
            .list()
            .expect("listed")
            .iter()
            .filter(|p| p.doc_id == doc.id && p.written)
            .map(|p| (name(&p.from), name(&p.to)))
            .collect();
        let of = &key[doc.path.as_str()];
        let says =
            |c: &Value, l: &(String, String)| names(&c["cause"], &l.0) && names(&c["effect"], &l.1);
        let list = |what: &str| of[what].as_array().cloned().unwrap_or_default();
        let before = (found, needed);
        for c in list("causes").iter().filter(|c| c["must"] == true) {
            needed += 1;
            match links.iter().any(|l| says(c, l)) {
                true => found += 1,
                false => missed.push(c["id"].as_str().unwrap_or_default().to_string()),
            }
        }
        written += links.len();
        for l in &links {
            if list("causes").iter().any(|c| says(c, l)) {
                in_key += 1;
            } else if list("denied").iter().any(|c| says(c, l)) {
                denied.push(format!("{}: {} => {}", doc.path, l.0, l.1));
            }
        }
        println!(
            "{}: {} of {} found; {} written, {} held; {:.0} s",
            doc.path,
            found - before.0,
            needed - before.1,
            report.written,
            report.held,
            from.elapsed().as_secs_f32()
        );
    }
    println!(
        "{found} of {needed} causes found; {in_key} of {written} links in the key; missed {missed:?}; denied {denied:?}"
    );
    if recorded.live.is_some() {
        recorded.save(true);
    }
    assert!(denied.is_empty(), "written though denied: {denied:#?}");
    assert!(found >= FOUND_LEAST, "{found} of {needed}: {missed:?}");
}
