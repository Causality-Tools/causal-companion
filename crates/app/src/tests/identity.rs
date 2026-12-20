//! Story S397 (the Backlog's E28), test F13: what the app keeps of a model's answers stands on what
//! the answer depends on, and on nothing else. A folder is mapped, then one thing is changed at a
//! time, each on a folder of its own, and the next map is read from the trace: which steps were not
//! asked at all, which were answered from the saved replies, and which went to the host. The chat
//! model refuses every call, System One is a stub on this machine, and the files are made up.

use super::adopt::open_app;
use super::focus::S1;
use super::paths::{SPRING, SUMMER, sponsor_link, sponsors_proposed, sponsors_scripted};
use super::*;
use cc_models::paths;

/// The map's decision steps, as the trace names them.
const STEPS: [&str; 5] = ["skim", "found", "causes", "who", "focus"];

pub(super) struct Mapped {
    folder: std::path::PathBuf,
    pub(super) app: App,
    pub(super) entry: ProjectEntry,
    pub(super) s1: StubServer,
    /// The decision model, and its host as the app names it.
    model: &'static str,
    host: String,
    _held: (TempDir, StubServer),
}

/// The made-up notes: each says who paid for an event, and so why it went ahead.
const NOTES: [(&str, &str, &str, &str); 2] = [
    (
        "spring.md",
        SPRING,
        "Tidewell Trust",
        "The spring opening went ahead",
    ),
    (
        "summer.md",
        SUMMER,
        "Harbour Lights Ltd",
        "The summer fair went ahead",
    ),
];

/// What a step did in a map: asked nothing, answered from the saved replies, or asked of its host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Did {
    Nothing,
    FromCache,
    AskedHost,
}

type Asked = std::collections::BTreeMap<&'static str, Did>;

impl Mapped {
    /// A folder of the two notes, mapped until nothing is left. The one call the chat model
    /// answers is the proposal of the category their relationship needs.
    async fn new(name: &str) -> Mapped {
        Mapped::with(name, S1).await
    }

    /// The same, the decision model being `model`.
    async fn with(name: &str, model: &'static str) -> Mapped {
        let mapped = Mapped::unmapped(name, model).await;
        let first = mapped.map().await;
        assert_eq!(first, all(Did::AskedHost));
        assert_eq!(mapped.links(), 2);
        mapped
    }

    /// The folder and its models set up, and nothing mapped yet.
    pub(super) async fn unmapped(name: &str, model: &'static str) -> Mapped {
        let t = TempDir::new(name).expect("temp");
        let folder = t.path().join("folder");
        std::fs::create_dir_all(&folder).expect("folder");
        for (file, text, _, _) in NOTES {
            std::fs::write(folder.join(file), text).expect("write");
        }
        let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
        script_probe(&stub);
        let app = open_app(&t);
        app.add_host(&stub.url(), false, |_| {})
            .await
            .expect("host");
        let s1 = system_one_host(model, serde_json::json!({})).await;
        s1.answers_the_skim(0.9);
        sponsors_scripted(&s1);
        let host = app
            .add_host(&s1.url(), false, |_| {})
            .await
            .expect("host")
            .id;
        app.new_project("Harbour Glass", &folder).expect("made");
        let entry = app.projects().expect("list").remove(0);
        stub.refuse_chat_but("new category of link");
        stub.script_chat(ChatScript::answer(&sponsors_proposed()));
        Mapped {
            folder,
            app,
            entry,
            s1,
            model,
            host,
            _held: (t, stub),
        }
    }

    /// Indexes the folder and maps it, saying what each decision step did.
    pub(super) async fn map(&self) -> Asked {
        map_of(&self.app, &self.entry).await
    }

    /// Another project of the same app, on a folder of its own holding the same notes, mapped.
    async fn mapped_beside(&self) -> Asked {
        let folder = self.folder.with_file_name("beside");
        std::fs::create_dir_all(&folder).expect("folder");
        for (file, text, _, _) in NOTES {
            std::fs::write(folder.join(file), text).expect("write");
        }
        self.app.new_project("Beside", &folder).expect("made");
        let entry = self
            .app
            .projects()
            .expect("list")
            .into_iter()
            .find(|p| p.name == "Beside")
            .expect("the project");
        map_of(&self.app, &entry).await
    }

    /// The same host, saying another digest or precision of its model, and measured again as the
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

    /// The notes whose payer is linked to its event, in the category proposed.
    pub(super) fn links(&self) -> usize {
        NOTES
            .iter()
            .filter(|(_, _, payer, event)| {
                sponsor_link(&self.app, &self.entry, payer, event) == ["SPONSORS"]
            })
            .count()
    }
}

/// Indexes a project's folder and maps it, saying what each decision step did.
async fn map_of(app: &App, entry: &ProjectEntry) -> Asked {
    app.map(entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(entry)).await.expect("routes");
    let from = app.cache().trace().len();
    match app.extract(entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(_) => {}
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    }
    let trace = app.cache().trace().split_off(from);
    assert_eq!(paths::asked_for(&trace, "extract-part").0, 0);
    STEPS
        .into_iter()
        .map(|step| {
            let (calls, cached) = paths::asked_for(&trace, step);
            let did = match (calls, cached) {
                (0, _) => Did::Nothing,
                (n, c) if n == c => Did::FromCache,
                _ => Did::AskedHost,
            };
            (step, did)
        })
        .collect()
}

fn all(did: Did) -> Asked {
    STEPS.into_iter().map(|s| (s, did)).collect()
}

/// The control: with nothing changed, a map asks no decision step anything, of its host or of the
/// saved replies. Without it, what the changes below ask again would mean nothing.
#[tokio::test(flavor = "current_thread")]
async fn with_nothing_changed_a_map_asks_no_step_again() {
    let m = Mapped::new("app-s397-control").await;
    assert_eq!(m.map().await, all(Did::Nothing));
    // Nor does a host measured again that says what it said before.
    m.serve("sha256:0123456789abcdef", "Q4_K_M").await;
    assert_eq!(m.map().await, all(Did::Nothing));
    assert_eq!(m.links(), 2);
}

/// The parts of a key the calls of `steps` said had changed, since `from` in the cache's notes.
fn changed(app: &App, from: usize) -> std::collections::BTreeSet<String> {
    app.cache()
        .misses()
        .split_off(from)
        .into_iter()
        .filter(|m| STEPS.contains(&m.step.as_str()))
        .flat_map(|m| m.parts)
        .collect()
}

/// F13, the model's digest: another build of the decision model under the same name asks every
/// decision step again of its host, and each call says it is the model that changed, never the
/// ontology or the text. What the folder held stays until it is found again, and the first build
/// back again is answered from what was saved, with no request.
#[tokio::test(flavor = "current_thread")]
async fn another_digest_of_the_decision_model_asks_every_decision_step_again() {
    let _ships = crate::tests::ships().deep();
    let m = Mapped::new("app-s397-digest").await;
    let noted = m.app.cache().misses().len();
    m.serve("sha256:another", "Q4_K_M").await;
    assert_eq!(m.map().await, all(Did::AskedHost));
    assert_eq!(m.links(), 2);
    let parts = changed(&m.app, noted);
    assert!(parts.contains("digest"), "{parts:?}");
    assert!(
        !parts.contains("ontology") && !parts.contains("quantisation"),
        "{parts:?}"
    );
    assert_eq!(m.map().await, all(Did::Nothing), "and only once");

    m.serve("sha256:0123456789abcdef", "Q4_K_M").await;
    // The skim's request also says what the map holds by now, which it did not the first time.
    let back = m.map().await;
    for step in ["found", "causes", "who", "focus"] {
        assert_eq!(back[step], Did::FromCache, "{step}: {back:?}");
    }
    assert_eq!(m.links(), 2);
}

/// F13, the model's precision: the same digest served at another precision is another build.
#[tokio::test(flavor = "current_thread")]
async fn another_precision_of_the_decision_model_asks_every_decision_step_again() {
    let _ships = crate::tests::ships().deep();
    let m = Mapped::new("app-s397-precision").await;
    let noted = m.app.cache().misses().len();
    m.serve("sha256:0123456789abcdef", "Q8_0").await;
    assert_eq!(m.map().await, all(Did::AskedHost));
    assert_eq!(m.links(), 2);
    let parts = changed(&m.app, noted);
    assert!(parts.contains("quantisation"), "{parts:?}");
    assert!(
        !parts.contains("ontology") && !parts.contains("digest"),
        "{parts:?}"
    );
    assert_eq!(m.map().await, all(Did::Nothing));
}

/// F13, the Locate ability: a host found to serve Locate asks no decision step again, as none of
/// their answers depends on it. A display setting changed asks nothing again either.
#[tokio::test(flavor = "current_thread")]
async fn locate_gained_or_a_display_setting_changed_asks_nothing_again() {
    let _ships = crate::tests::ships().deep();
    let m = Mapped::with("app-s397-locate", "pplx-decider-v1.3:27b").await;
    let routes = m.app.routes(m.app.level(&m.entry)).await.expect("routes");
    assert!(routes.locate().is_none());
    m.s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({
            "who": {"type": "locate", "spans": [
                {"start": 76, "end": 88, "text": "Maria Keller", "score": 0.97}]},
            "signer": {"type": "locate", "spans": [
                {"start": 44, "end": 56, "text": "Maria Keller", "score": 0.97}]},
        }),
    );
    m.serve("sha256:0123456789abcdef", "Q4_K_M").await;
    let routes = m.app.routes(m.app.level(&m.entry)).await.expect("routes");
    assert!(routes.locate().is_some(), "its test found Locate served");
    assert_eq!(m.map().await, all(Did::Nothing));

    m.app
        .person()
        .set_setting("window.theme", "dark")
        .expect("kept");
    assert_eq!(m.map().await, all(Did::Nothing));
    assert_eq!(m.links(), 2);
}

/// F13, a passage's text: a note rewritten is asked about again, and the note beside it is not.
#[tokio::test(flavor = "current_thread")]
async fn a_passage_rewritten_is_asked_about_again_and_the_one_beside_it_is_not() {
    let _ships = crate::tests::ships().deep();
    let m = Mapped::new("app-s397-passage").await;
    let sent = m.s1.requests().len();
    std::fs::write(
        m.folder.join("summer.md"),
        "The summer fair was moved indoors because Harbour Lights Ltd asked for it.",
    )
    .expect("write");
    let asked = m.map().await;
    for step in ["skim", "found", "causes", "who"] {
        assert_eq!(asked[step], Did::AskedHost, "{step}: {asked:?}");
    }
    let about_spring: Vec<String> =
        m.s1.requests()
            .split_off(sent)
            .iter()
            .filter(|q| q.path == "/v1/systemone")
            .map(|q| q.json().to_string())
            .filter(|q| q.contains("Tidewell Trust") || q.contains("spring opening"))
            .collect();
    assert!(about_spring.is_empty(), "{about_spring:?}");
}

/// F13, the ontology: a module switched on, which adds a kind of thing, has every step look again,
/// as each one's records stand on the ontology. A step whose request holds nothing of the kind
/// added sends the request it sent before, and is answered from what was saved; the skim, which
/// asks what is new of a document with something still to read, asks its host.
#[tokio::test(flavor = "current_thread")]
async fn another_ontology_asks_again_the_steps_that_stand_on_it() {
    let _ships = crate::tests::ships().deep();
    let m = Mapped::new("app-s397-ontology").await;
    let dir = m.app.data_dir().added_modules().join("jots");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(
        dir.join("module.json"),
        r#"{"id":"jots","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Invented jots","about":"Jotted notes.","overlays":[{"name":"jots.ITEM","refines":"TASK"}]}"#,
    )
    .expect("manifest");
    let store = m.app.open_project(&m.entry.id).expect("store");
    m.app.modules().set(&store, "jots", true).expect("on");
    drop(store);
    let noted = m.app.cache().misses().len();
    let asked = m.map().await;
    assert_eq!(asked["skim"], Did::AskedHost, "{asked:?}");
    for step in ["found", "causes", "who", "focus"] {
        assert_eq!(asked[step], Did::FromCache, "{step}: {asked:?}");
    }
    let parts = changed(&m.app, noted);
    assert!(
        !parts.contains("digest") && !parts.contains("quantisation"),
        "{parts:?}"
    );
    assert_eq!(m.links(), 2);
    assert_eq!(m.map().await, all(Did::Nothing));
}

/// A folder mapped before the build was kept (S397): its records stand on the build first met,
/// and the first map after asks nothing again.
#[tokio::test(flavor = "current_thread")]
async fn a_folder_mapped_before_the_build_was_kept_is_not_asked_again() {
    let m = Mapped::new("app-s397-before").await;
    let store = m.app.open_project(&m.entry.id).expect("store");
    store
        .db()
        .exec("DELETE FROM decision_build", &[])
        .expect("as it was before");
    drop(store);
    assert_eq!(m.map().await, all(Did::Nothing));
    // And the build then kept is the one a change is told against.
    m.serve("sha256:another", "Q4_K_M").await;
    assert_eq!(m.map().await, all(Did::AskedHost));
}

/// Another build with System One then not answering takes nothing back: what the folder held of
/// the first build stays until the new one has looked. And a request that got no answer is never
/// kept as an answer: its passages wait, counted as waiting, and are asked about once it answers.
#[tokio::test(flavor = "current_thread")]
async fn another_build_that_does_not_answer_takes_nothing_back_and_nothing_is_kept_of_it() {
    let m = Mapped::new("app-s397-away").await;
    m.serve("sha256:another", "Q4_K_M").await;
    m.s1.hang_up("/v1/systemone");
    m.app.map(&m.entry, |_| {}).expect("mapped");
    let routes = m.app.routes(m.app.level(&m.entry)).await.expect("routes");
    let ran = match m.app.extract(&m.entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("System One maps with no chat model")
        }
    };
    let backlog = ran.backlog.expect("inverted");
    assert_eq!(
        (backlog.enriched, backlog.waiting),
        (0, 2),
        "none looked at, both waiting: {backlog:?}"
    );
    assert_eq!(m.links(), 2);

    // Answering again, it is asked what it was not able to say.
    m.s1.answer_questions("/v1/systemone", &serde_json::json!({}));
    assert_eq!(m.map().await, all(Did::AskedHost));
    assert_eq!(m.links(), 2);
    assert_eq!(m.map().await, all(Did::Nothing));
}

/// What each of an ask's calls did, by the step that made it.
fn asked_of(app: &App, from: usize) -> std::collections::BTreeMap<String, (usize, usize)> {
    let trace = app.cache().trace().split_off(from);
    let mut out = std::collections::BTreeMap::new();
    for t in &trace {
        out.insert(t.purpose.clone(), paths::asked_for(&trace, &t.purpose));
    }
    out
}

/// F13, a question's wording, and a display setting. The same question asked again is answered
/// with no request to the decision model's host; worded another way, what reads the question is
/// asked again (the pick, the reordering of its passages) and the fact check, which reads only
/// the claim and its passages, is answered from what was saved. A display setting changed asks
/// nothing again.
#[tokio::test(flavor = "current_thread")]
async fn a_question_reworded_asks_again_only_what_reads_the_question() {
    let _ships = crate::tests::ships_the_loop();
    let t = TempDir::new("app-s397-ask").expect("temp");
    let (app, entry, stub, s1) = super::pick::project(&t, "fact").await;
    s1.answer_offering("take", &super::quick::sure("leave"));
    s1.answer_offering("answers", &super::quick::sure("answers"));
    let noul = |yes: f64| serde_json::json!({"type": "noul", "noul": yes});
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({"states": noul(0.97), "answers": noul(0.7), "read": noul(0.1)}),
    );
    super::paths::a_cause_in_the_map(&app, &entry);
    app.set_levers(crate::Levers {
        rerank: true,
        pre_check: true,
        ..app.levers()
    });
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.refuse_chat();
    // The decisions the host was sent, its listing of what it holds aside.
    let decisions = || {
        s1.requests()
            .iter()
            .filter(|q| q.path == "/v1/systemone")
            .count()
    };
    let ask = async |question: &str| {
        let (from, sent) = (app.cache().trace().len(), decisions());
        let asked = app
            .ask(&entry, question, &routes, |_| {}, &cc_host::Cancel::new())
            .await
            .expect("asked");
        let claims: Vec<String> = asked
            .answer
            .expect("an answer")
            .claims
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert_eq!(
            claims,
            ["The failed safety inspection caused the postponement."]
        );
        (asked_of(&app, from), decisions() - sent)
    };

    let (first, sent) = ask("What caused the postponement?").await;
    assert!(sent > 0);
    for step in ["fact", "rerank", "support"] {
        let (calls, cached) = first[step];
        assert!(calls > 0 && cached == 0, "{step}: {first:?}");
    }

    let (again, sent) = ask("What caused the postponement?").await;
    assert_eq!(sent, 0, "{again:?}");
    assert_eq!(
        again.keys().collect::<Vec<_>>(),
        first.keys().collect::<Vec<_>>()
    );
    for (step, (calls, cached)) in &again {
        // The chat model, asked to write from the links (ADR 0149), refuses here: a refusal is never
        // saved, so it is asked again, and code writes the link each time.
        if step == "write" {
            assert_eq!((*calls, *cached), (1, 0), "{again:?}");
            continue;
        }
        assert_eq!(calls, cached, "{step}: {again:?}");
    }

    let (reworded, _) = ask("What led to the postponement?").await;
    for step in ["fact", "rerank"] {
        let (calls, cached) = reworded[step];
        assert!(calls > 0 && cached == 0, "{step}: {reworded:?}");
    }
    assert_eq!(reworded["support"], (1, 1), "{reworded:?}");

    app.person()
        .set_setting("window.theme", "dark")
        .expect("kept");
    let (themed, sent) = ask("What caused the postponement?").await;
    assert_eq!(sent, 0, "{themed:?}");
}

/// A Private project's saved replies never answer another project. Two projects hold the same
/// notes: mapped after a shared one, the second is answered from what the first saved; mapped
/// after one marked Private, it asks the host.
#[tokio::test(flavor = "current_thread")]
async fn a_private_projects_saved_replies_never_answer_another_project() {
    let shared = Mapped::new("app-s397-shared").await;
    let beside = shared.mapped_beside().await;
    for step in ["found", "causes", "who"] {
        assert_eq!(beside[step], Did::FromCache, "{step}: {beside:?}");
    }

    let private = Mapped::new("app-s397-private").await;
    private
        .app
        .set_sharing(&private.entry.id, crate::Sharing::Private)
        .expect("marked");
    let beside = private.mapped_beside().await;
    for step in ["skim", "found", "causes", "who"] {
        assert_eq!(beside[step], Did::AskedHost, "{step}: {beside:?}");
    }
}
