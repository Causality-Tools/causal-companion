//! The inversion's path tests on the map as it ships (ADR 0153, arc F1): the fast map asks no model
//! but System One's labels, and the readers run in depth on the documents a question settles on
//! ([`App::deepen`]). Each test is the fast version of one that drives the parked deep map
//! (`ships().deep()` in `paths.rs` and `identity.rs`): what the deep map proves at map time, depth
//! proves here. The chat model refuses every call, System One is a stub on this machine, and every
//! file is made up.

use super::adopt::open_app;
use super::focus::S1;
use super::paths::{
    CAUSES, CORRECTED, OPENED, POSTPONED, SPRING, SUMMER, causes_asks, event_link, scripted,
    sponsor_link, sponsors_scripted, time_and_correction_scripted,
};
use super::*;
use crate::fast_prep::{DeepReport, FastReport};
use cc_models::paths;

/// The decision steps of a fast map and a reading in depth, as the trace names them.
const STEPS: [&str; 6] = ["label", "found", "causes", "who", "skim", "focus"];

/// What a step did: asked nothing, answered from the saved replies, or asked of its host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Did {
    Nothing,
    FromCache,
    AskedHost,
}

type Asked = std::collections::BTreeMap<&'static str, Did>;

fn all(did: Did) -> Asked {
    STEPS.into_iter().map(|s| (s, did)).collect()
}

fn did(trace: &[cc_models::Traced]) -> Asked {
    STEPS
        .into_iter()
        .map(|step| {
            let did = match paths::asked_for(trace, step) {
                (0, _) => Did::Nothing,
                (n, c) if n == c => Did::FromCache,
                _ => Did::AskedHost,
            };
            (step, did)
        })
        .collect()
}

/// A folder of made-up files, its models set up as a person's would be, the chat model refusing
/// every call.
struct Fast {
    folder: std::path::PathBuf,
    app: App,
    entry: ProjectEntry,
    s1: StubServer,
    model: &'static str,
    host: String,
    _held: (TempDir, StubServer),
}

impl Fast {
    async fn new(
        name: &str,
        files: &[(&str, &str)],
        model: &'static str,
        script: impl Fn(&StubServer),
    ) -> Fast {
        let t = TempDir::new(name).expect("temp");
        let folder = t.path().join("folder");
        std::fs::create_dir_all(&folder).expect("folder");
        for (file, text) in files {
            std::fs::write(folder.join(file), text).expect("write");
        }
        let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
        script_probe(&stub);
        let app = open_app(&t);
        app.add_host(&stub.url(), false, |_| {})
            .await
            .expect("host");
        let s1 = system_one_host(model, serde_json::json!({})).await;
        // A passage read in depth is skimmed for what focus pairs, as a map in depth skims it.
        s1.answers_the_skim(0.9);
        // The labels a fast map asks of each card: every one answered, the names left as they are.
        let noul = |p: f64| serde_json::json!({"type": "noul", "noul": p});
        s1.answer_questions(
            "/v1/systemone",
            &serde_json::json!({
                "decisions": noul(0.9), "actions": noul(0.2), "dates": noul(0.2),
                "causes": noul(0.9), "problems": noul(0.2)
            }),
        );
        s1.answer_instructed(
            "In this document, what is",
            &serde_json::json!({"type": "choice", "choice": "other",
                "probabilities": {"other": 1.0}, "confidence": 0.9}),
        );
        script(&s1);
        // No category is proposed in depth, so a link no offered kind fits is answered as one: of
        // a kind none of them describes.
        s1.answer_choosing(
            cc_extract::focus::LINK,
            "none of the other answers describes",
            0.95,
        );
        let host = app
            .add_host(&s1.url(), false, |_| {})
            .await
            .expect("host")
            .id;
        app.new_project("Harbour Glass", &folder).expect("made");
        let entry = app.projects().expect("list").remove(0);
        stub.refuse_chat();
        Fast {
            folder,
            app,
            entry,
            s1,
            model,
            host,
            _held: (t, stub),
        }
    }

    async fn routes(&self) -> Routes {
        self.app
            .routes(self.app.level(&self.entry))
            .await
            .expect("routes")
    }

    /// The folder indexed and mapped fast: the chat model is asked nothing.
    async fn map(&self) -> (FastReport, Vec<cc_models::Traced>) {
        self.app.map(&self.entry, |_| {}).expect("indexed");
        let routes = self.routes().await;
        let from = self.app.cache().trace().len();
        let report = match self
            .app
            .extract(&self.entry, &routes, |_| {})
            .await
            .expect("mapped")
        {
            Extraction::Fast(f) => *f,
            other => panic!("the map as it ships is the fast map: {other:?}"),
        };
        let trace = self.app.cache().trace().split_off(from);
        assert_eq!(paths::no_chat(&trace), Ok(()), "{trace:?}");
        (report, trace)
    }

    fn docs(&self) -> Vec<String> {
        let store = self.app.open_project(&self.entry.id).expect("store");
        cc_ingest::folder_documents(&store)
            .expect("docs")
            .into_iter()
            .map(|d| d.id)
            .collect()
    }

    /// Every document read in depth, as a question that settles on all of them has it read, until
    /// `stop`: the chat model is asked nothing.
    async fn deepen_until(&self, stop: &dyn Fn() -> bool) -> (DeepReport, Vec<cc_models::Traced>) {
        let routes = self.routes().await;
        let from = self.app.cache().trace().len();
        let deep = self
            .app
            .deepen(&self.entry, &routes, &self.docs(), stop)
            .await
            .expect("deepened");
        let trace = self.app.cache().trace().split_off(from);
        assert_eq!(paths::no_chat(&trace), Ok(()), "{trace:?}");
        (deep, trace)
    }

    async fn deepen(&self) -> (DeepReport, Vec<cc_models::Traced>) {
        self.deepen_until(&|| false).await
    }

    /// A map, then every document read in depth: what each decision step did.
    async fn round(&self) -> Asked {
        let (_, mut trace) = self.map().await;
        trace.extend(self.deepen().await.1);
        did(&trace)
    }

    /// The same host, saying another digest or precision of its model, measured again as the
    /// person does from the Hosts screen.
    async fn serve(&self, digest: &str, precision: &str) {
        self.s1.respond_json(
            "/api/tags",
            200,
            &serde_json::json!({"models": [{
                "name": self.model, "model": self.model, "size": 1_000_000_000u64,
                "digest": digest, "modified_at": "2026-11-04T00:00:00Z",
                "details": {"family": "stub", "parameter_size": "1B",
                            "quantization_level": precision}
            }]}),
        );
        self.app
            .remeasure_host(&self.host, |_| {})
            .await
            .expect("measured again");
    }

    fn caused(&self, from: &str, to: &str) -> Vec<String> {
        let store = self.app.open_project(&self.entry.id).expect("store");
        cc_graph::Graph::new(&store)
            .expect("graph")
            .evidence(&cc_graph::EvidenceOf::Edge {
                from: cc_graph::NodeId::of("EVENT", from),
                kind: "CAUSED".into(),
                to: cc_graph::NodeId::of("EVENT", to),
            })
            .expect("read")
            .into_iter()
            .map(|e| e.snippet)
            .collect()
    }
}

/// F02 and F16 on the fast map: a stated cause is found by code and System One when its document is
/// read in depth, and the link is written with the sentence as its evidence. Neither the map nor
/// the reading asks the chat model anything.
#[tokio::test(flavor = "current_thread")]
async fn a_stated_cause_is_linked_in_depth_with_the_chat_model_refusing() {
    let _ships = crate::tests::ships();
    let f = Fast::new("app-f1-f02", &[("notice.md", POSTPONED)], S1, scripted).await;
    let (report, trace) = f.map().await;
    assert_eq!(report.labelled, 1, "{report:?}");
    for step in ["found", "causes", "who", "skim", "focus"] {
        assert_eq!(
            paths::asked_for(&trace, step).0,
            0,
            "{step} waits for depth"
        );
    }
    let (deep, trace) = f.deepen().await;
    assert_eq!(deep.read, f.docs(), "{deep:?}");
    assert_eq!(paths::asked_for(&trace, "extract-part").0, 0);
    assert!(paths::asked_for(&trace, "causes").0 >= 1, "{trace:?}");
    assert_eq!(
        f.caused(
            "the safety inspection failed",
            "The exhibition was postponed"
        ),
        [POSTPONED]
    );
}

/// F03 on the fast map: a relationship no shared type names is never put to the chat model at
/// question time, nor forced into a category: System One says no offered kind fits, no category is
/// proposed, and no link is made up for it. Proposing a category stays with the deep map.
#[tokio::test(flavor = "current_thread")]
async fn a_new_kind_of_relationship_is_never_proposed_in_depth_nor_made_up() {
    let _ships = crate::tests::ships();
    let f = Fast::new(
        "app-f1-f03",
        &[("spring.md", SPRING)],
        S1,
        sponsors_scripted,
    )
    .await;
    f.map().await;
    let (deep, trace) = f.deepen().await;
    assert!(deep.why.is_none(), "{deep:?}");
    assert_eq!(paths::asked_for(&trace, "propose-categories").0, 0);
    assert!(paths::asked_for(&trace, "focus").0 >= 1, "{trace:?}");
    assert_eq!(
        sponsor_link(
            &f.app,
            &f.entry,
            "Tidewell Trust",
            "The spring opening went ahead"
        ),
        Vec::<String>::new()
    );
}

/// F04 on the fast map: read in depth, a stated cause makes the link and "after" alone makes an
/// order in time, never a cause; a correction read later keeps its denial, and the link it denies
/// is held as a disputed proposal, asserted by neither.
#[tokio::test(flavor = "current_thread")]
async fn in_depth_a_correction_is_kept_against_a_cause_and_after_alone_is_no_cause() {
    let _ships = crate::tests::ships();
    let f = Fast::new(
        "app-f1-f04",
        &[("notice.md", POSTPONED), ("opening.md", OPENED)],
        S1,
        |s1| time_and_correction_scripted(s1, false),
    )
    .await;
    f.map().await;
    f.deepen().await;
    let (failed, cause) = (
        "the safety inspection failed",
        "The exhibition was postponed",
    );
    let opened = ("the safety inspection passed", "The exhibition opened");
    assert!(event_link(&f.app, &f.entry, failed, "CAUSED", cause));
    assert!(event_link(&f.app, &f.entry, opened.0, "PRECEDED", opened.1));
    assert!(
        !event_link(&f.app, &f.entry, opened.0, "CAUSED", opened.1),
        "coming first in time is no cause"
    );
    std::fs::write(f.folder.join("correction.md"), CORRECTED).expect("write");
    time_and_correction_scripted(&f.s1, true);
    f.map().await;
    let (deep, _) = f.deepen().await;
    assert_eq!((deep.read.len(), deep.already), (1, 2), "{deep:?}");
    let store = f.app.open_project(&f.entry.id).expect("open");
    let kept = cc_graph::Proposals::open(&store)
        .expect("proposals")
        .list()
        .expect("listed");
    let denied: Vec<(&str, String, bool)> = kept
        .iter()
        .filter(|p| p.stance.as_str() == "denied")
        .map(|p| (p.kind.as_str(), p.doc_id.clone(), p.written))
        .collect();
    let mut kinds: Vec<&str> = denied.iter().map(|d| d.0).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["CAUSED", "CONTRIBUTED_TO"], "{kept:?}");
    assert!(denied.iter().all(|d| !d.2), "a denial is never a link");
    let stated: Vec<(&str, bool, &str)> = kept
        .iter()
        .filter(|p| p.kind == "CAUSED" && p.stance.as_str() == "asserted")
        .map(|p| (p.doc_id.as_str(), p.written, p.why.as_str()))
        .collect();
    assert_eq!(stated.len(), 1, "{kept:?}");
    assert_ne!(stated[0].0, denied[0].1, "each on its own document");
    assert_eq!(
        (stated[0].1, stated[0].2),
        (false, cc_graph::Why::DisputedElsewhere.words()),
        "{kept:?}"
    );
    assert!(
        !event_link(&f.app, &f.entry, failed, "CAUSED", cause),
        "a disputed cause is not asserted"
    );
}

/// F05 on the fast map: every passage is indexed, and none is read for things at map time, so all
/// of it waits for a question; a question aimed at one line of a long list finds it by its words (no
/// embedding model is set up here).
#[tokio::test(flavor = "current_thread")]
async fn every_passage_waits_indexed_and_a_targeted_question_finds_a_low_one() {
    let _ships = crate::tests::ships();
    let mut text = String::new();
    for n in 0..600 {
        text.push_str(&format!(
            "Stock list line {n}: Ada Byron counted the plain shelf brackets in bay {n}.\n\n"
        ));
    }
    let f = Fast::new("app-f1-f05", &[("stock.md", text.trim_end())], S1, |_| {}).await;
    let (_, trace) = f.map().await;
    for step in ["found", "skim", "causes", "focus"] {
        assert_eq!(
            paths::asked_for(&trace, step).0,
            0,
            "nothing is read for {step} at map time"
        );
    }
    let store = f.app.open_project(&f.entry.id).expect("open");
    let line = "Stock list line 417: Ada Byron counted the plain shelf brackets in bay 417.";
    let hits = f
        .app
        .fused_passages(
            &crate::Levers::default(),
            &store,
            &[],
            "What did Ada Byron count in bay 417?",
            5,
        )
        .expect("search");
    assert!(
        hits.iter().any(|h| h.chunk.text.contains(line)),
        "{line} among {:?}",
        hits.iter().map(|h| &h.snippet).collect::<Vec<_>>()
    );
}

/// F06 and F07 on the fast map: a reading in depth stopped once the first text was asked about
/// resumes with nothing answered asked again and no link written twice; then a map of the unchanged
/// folder, and a reading of it, ask System One nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_stopped_reading_in_depth_resumes_with_nothing_twice_and_an_unchanged_folder_asks_nothing()
 {
    let _ships = crate::tests::ships();
    let files: Vec<(&str, &str)> = CAUSES.iter().map(|(f, t, _)| (*f, *t)).collect();
    let f = Fast::new("app-f1-f06", &files, S1, scripted).await;
    f.map().await;
    let s1 = &f.s1;
    let stop = || causes_asks(s1).values().sum::<usize>() >= 1;
    let (first, _) = f.deepen_until(&stop).await;
    assert!(first.why.is_some() && first.read.is_empty(), "{first:?}");
    let (resumed, _) = f.deepen().await;
    assert_eq!(resumed.read.len(), 3, "{resumed:?}");
    let times: Vec<usize> = causes_asks(s1).into_values().collect();
    assert!(
        times.contains(&1) && times.iter().all(|n| (1..=2).contains(n)),
        "the one answered is not asked again: {times:?}"
    );
    for (_, text, (cause, effect)) in CAUSES {
        assert_eq!(
            f.caused(cause, effect),
            [text],
            "one link, on its one sentence"
        );
    }
    assert_eq!(f.round().await, all(Did::Nothing));
}

/// F13 on the fast map, the control: with nothing changed, a map and a reading in depth ask no
/// decision step again; nor does a host measured again that says what it said before.
#[tokio::test(flavor = "current_thread")]
async fn with_nothing_changed_the_fast_map_and_depth_ask_nothing_again() {
    let _ships = crate::tests::ships();
    let f = notes("app-f1-f13-control", S1).await;
    assert_eq!(f.round().await, all(Did::Nothing));
    f.serve("sha256:0123456789abcdef", "Q4_K_M").await;
    assert_eq!(f.round().await, all(Did::Nothing));
}

/// The two made-up notes of `identity.rs`, mapped and read in depth until nothing is left.
async fn notes(name: &str, model: &'static str) -> Fast {
    let f = Fast::new(
        name,
        &[("spring.md", SPRING), ("summer.md", SUMMER)],
        model,
        sponsors_scripted,
    )
    .await;
    let first = f.round().await;
    for step in STEPS {
        assert_eq!(first[step], Did::AskedHost, "{step}: {first:?}");
    }
    f
}

/// F13 on the fast map, the model's digest: another build of the decision model labels every card
/// again and reads every document in depth again, of its host, once; the first build back again is
/// answered from what was saved.
#[tokio::test(flavor = "current_thread")]
async fn another_digest_of_the_decision_model_labels_and_reads_in_depth_again() {
    let _ships = crate::tests::ships();
    let f = notes("app-f1-f13-digest", S1).await;
    f.serve("sha256:another", "Q4_K_M").await;
    assert_eq!(f.round().await, all(Did::AskedHost));
    assert_eq!(f.round().await, all(Did::Nothing), "and only once");
    f.serve("sha256:0123456789abcdef", "Q4_K_M").await;
    assert_eq!(f.round().await, all(Did::FromCache));
}

/// F13 on the fast map, the model's precision: the same digest at another precision is another
/// build.
#[tokio::test(flavor = "current_thread")]
async fn another_precision_of_the_decision_model_labels_and_reads_in_depth_again() {
    let _ships = crate::tests::ships();
    let f = notes("app-f1-f13-precision", S1).await;
    f.serve("sha256:0123456789abcdef", "Q8_0").await;
    assert_eq!(f.round().await, all(Did::AskedHost));
    assert_eq!(f.round().await, all(Did::Nothing));
}

/// F13 on the fast map, the Locate ability and a display setting: neither asks anything again.
#[tokio::test(flavor = "current_thread")]
async fn locate_gained_or_a_display_setting_changed_asks_nothing_again_on_the_fast_map() {
    let _ships = crate::tests::ships();
    let f = notes("app-f1-f13-locate", "pplx-decider-v1.3:27b").await;
    f.serve("sha256:0123456789abcdef", "Q4_K_M").await;
    assert_eq!(f.round().await, all(Did::Nothing));
    f.app
        .person()
        .set_setting("window.theme", "dark")
        .expect("kept");
    assert_eq!(f.round().await, all(Did::Nothing));
}

/// F13 on the fast map, a passage's text: a note rewritten is labelled and read in depth again, and
/// the note beside it is not asked about.
#[tokio::test(flavor = "current_thread")]
async fn a_note_rewritten_is_labelled_and_read_again_and_the_one_beside_it_is_not() {
    let _ships = crate::tests::ships();
    let f = notes("app-f1-f13-passage", S1).await;
    let sent = f.s1.requests().len();
    std::fs::write(
        f.folder.join("summer.md"),
        "The summer fair was moved indoors because Harbour Lights Ltd asked for it.",
    )
    .expect("write");
    let asked = f.round().await;
    for step in ["label", "found", "causes", "who"] {
        assert_eq!(asked[step], Did::AskedHost, "{step}: {asked:?}");
    }
    let about_spring: Vec<String> =
        f.s1.requests()
            .split_off(sent)
            .iter()
            .filter(|q| q.path == "/v1/systemone")
            .map(|q| q.json().to_string())
            .filter(|q| q.contains("Tidewell Trust") || q.contains("spring opening"))
            .collect();
    assert!(about_spring.is_empty(), "{about_spring:?}");
}

/// F13 on the fast map, the ontology: a module that adds a kind of thing leaves the labels, which
/// do not stand on it, alone, and has every document read in depth again; a request that holds
/// nothing of the kind added is the one sent before, answered from what was saved.
#[tokio::test(flavor = "current_thread")]
async fn another_ontology_reads_in_depth_again_and_leaves_the_labels() {
    let _ships = crate::tests::ships();
    let f = notes("app-f1-f13-ontology", S1).await;
    let dir = f.app.data_dir().added_modules().join("jots");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(
        dir.join("module.json"),
        r#"{"id":"jots","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Invented jots","about":"Jotted notes.","overlays":[{"name":"jots.ITEM","refines":"TASK"}]}"#,
    )
    .expect("manifest");
    let store = f.app.open_project(&f.entry.id).expect("store");
    f.app.modules().set(&store, "jots", true).expect("on");
    drop(store);
    let asked = f.round().await;
    assert_eq!(asked["label"], Did::Nothing, "{asked:?}");
    for step in ["found", "causes", "who", "focus"] {
        assert_eq!(asked[step], Did::FromCache, "{step}: {asked:?}");
    }
}

/// The documents a question settles on are the ones read in depth, focus too: what an earlier
/// reading left unpaired in another document is left for that document's own reading, and never
/// holds up this one.
#[tokio::test(flavor = "current_thread")]
async fn depth_pairs_only_the_passages_of_the_documents_it_reads() {
    let _ships = crate::tests::ships();
    let f = Fast::new(
        "app-f2-only",
        &[("spring.md", SPRING), ("summer.md", SUMMER)],
        S1,
        sponsors_scripted,
    )
    .await;
    f.map().await;
    let store = f.app.open_project(&f.entry.id).expect("store");
    let id = |file: &str| {
        cc_ingest::folder_documents(&store)
            .expect("docs")
            .into_iter()
            .find(|d| d.path.ends_with(file))
            .expect("the note")
            .id
    };
    let (spring, summer) = (id("spring.md"), id("summer.md"));
    let routes = f.routes().await;
    let pairing = "a relationship between A and B";
    let asked_to_pair = |from: usize| -> Vec<String> {
        f.s1.requests()
            .split_off(from)
            .iter()
            .filter(|q| q.path == "/v1/systemone")
            .map(|q| q.json().to_string())
            .filter(|q| q.contains(pairing))
            .collect()
    };
    // The summer note is skimmed as likely to state a link, and every request to pair its things
    // fails: its passage is left unpaired.
    f.s1.fail_where(pairing, 500);
    let sent = f.s1.requests().len();
    let first = f
        .app
        .deepen(&f.entry, &routes, std::slice::from_ref(&summer), &|| false)
        .await
        .expect("deepened");
    assert!(first.read.is_empty(), "{first:?}");
    assert!(
        asked_to_pair(sent)
            .iter()
            .any(|q| q.contains("Harbour Lights")),
        "the summer note's things were put to focus"
    );
    f.s1.answer_all_again();
    // Its failures may have marked System One as not answering: that it is heard again stands in for
    // the look every 30 seconds, which a test cannot wait for.
    cc_models::HostQueue::of(&f.s1.url()).heard(S1, true);
    let sent = f.s1.requests().len();
    let second = f
        .app
        .deepen(&f.entry, &routes, std::slice::from_ref(&spring), &|| false)
        .await
        .expect("deepened");
    assert_eq!(second.read, std::slice::from_ref(&spring), "{second:?}");
    let paired = asked_to_pair(sent);
    assert!(
        paired.iter().any(|q| q.contains("Tidewell Trust")),
        "{paired:?}"
    );
    assert!(
        !paired.iter().any(|q| q.contains("Harbour Lights")),
        "{paired:?}"
    );
}
