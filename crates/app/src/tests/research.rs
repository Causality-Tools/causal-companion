//! Story S082: research as a task (E11-Web-Research.md). Through the app's own `research`, a question
//! is planned as an inquiry, the project's memo is read, the web is searched and pages are read, each
//! call asking the person on its own; the answer cites a span of the memo and of a page; and the
//! run's page in the casebook lists the search, the pages read and not read with why, and what was
//! taken. The search engine, the pages' host and the model are stubs on this machine: no test reaches
//! the internet.

use super::*;
use crate::confirm::{Confirm, Confirmation, Confirmed};
use cc_core::Outcome;
use cc_egress::Mode;
use cc_research::Endpoints;
use futures_util::future::BoxFuture;
use std::sync::{Arc, Mutex};

const QUESTION: &str = "What marks a channel, and when did the quay lights fail?";
const MEMO: &str = "The quay lights failed in March.";
const SENTENCE: &str = "Leading lights are a pair of beacons that mark a channel.";
const SERIES: &str = "research/what-marks-a-channel-and-when-did-the-quay-lights-fail/";

/// A person who allows each search and page read but the members' page; what they were shown is kept.
#[derive(Default)]
struct Person {
    asked: Mutex<Vec<Confirmation>>,
}

impl Confirm for Person {
    fn confirm(&self, ask: Confirmation) -> BoxFuture<'static, Confirmed> {
        let answer = if ask.text.contains("/members") {
            Confirmed::NotAllowed
        } else {
            Confirmed::Allowed
        };
        self.asked
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(ask);
        Box::pin(async move { answer })
    }
}

/// What the app's own research did.
struct Ran {
    asked: crate::Asked,
    /// What the person was shown, in order: each call's exact text.
    shown: Vec<String>,
    /// Each chat request of the research, as the model was sent it.
    told: Vec<String>,
    /// The approvals the app signed during the research.
    signed: u64,
    /// The addresses of the three pages the model asked to read.
    lights: String,
    members: String,
    gone: String,
    /// What reached the pages' host.
    fetched: Vec<String>,
    app: App,
    project: cc_store::ProjectEntry,
    stub: StubServer,
    _hosts: (StubServer, StubServer),
}

/// The app's own research over a folder of one memo, Shared, under "Web search on": the model plans
/// the inquiry, searches, asks to read three pages (one the person refuses, one that is gone), and
/// answers from the memo and the page it read.
async fn researched(t: &TempDir) -> Ran {
    let pages = StubServer::start().await.expect("pages");
    pages.respond("/robots.txt", 404, "text/plain", "");
    pages.respond(
        "/lights",
        200,
        "text/html; charset=utf-8",
        format!(
            "<html><head><title>Leading lights</title></head><body><p>{SENTENCE}</p></body></html>"
        ),
    );
    pages.respond("/members", 200, "text/html", "<p>Members only.</p>");
    pages.respond("/gone", 404, "text/html", "<p>Gone.</p>");
    let wikipedia = StubServer::start().await.expect("wikipedia");
    wikipedia.respond_json(
        "/w/api.php",
        200,
        &serde_json::json!({"query": {"search": [
            {"title": "Leading lights", "snippet": "A pair of lights that mark a channel"}
        ]}}),
    );
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let person = Arc::new(Person::default());
    let app = App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
    .with_confirm(person.clone())
    .with_search_endpoints(Endpoints {
        brave: "http://127.0.0.1:9".into(),
        wikipedia: wikipedia.url(),
        wikidata: "http://127.0.0.1:9".into(),
    });
    // Wikipedia alone is asked: Wikidata is switched off, and Brave has no key.
    app.set_search_engine(crate::SearchEngine::Wikidata, false)
        .expect("off");
    app.gateway().set_search_hosts(vec![wikipedia.host_port()]);
    app.gateway().stand_in_for_public(pages.host_port());
    app.gateway().set_mode(Mode::WebOn);
    // System One is not there, and nothing of it is asked for.
    app.set_levers(crate::Levers {
        triage: cc_core::TriageMode::Off,
        rerank: false,
        read_whole: false,
        pre_check: false,
        ..crate::Levers::default()
    });
    app.add_host(&stub.url(), true, |_| {}).await.expect("host");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("memo.md"), MEMO).expect("memo");
    app.new_project("Demo", &folder).expect("made");
    let made = app.projects().expect("list").remove(0);
    app.map(&made, |_| {}).expect("mapped");
    let project = app.projects().expect("list").remove(0);
    let routes = app.routes(app.ask_level(&project)).await.expect("routes");
    let before = stub
        .requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .count();
    let signed = |app: &App| {
        app.approvals()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .granted()
    };
    let signed_before = signed(&app);
    let address = |path: &str| format!("{}{path}", pages.url());
    let (lights, members, gone) = (address("/lights"), address("/members"), address("/gone"));
    for reply in [
        r#"{"approach":"Read the memo for the failure, then search the web for what marks a channel.","look_for":["leading lights"],"tools":["web_search","read_page"],"parts":[{"part":"what marks a channel and when the quay lights failed","look_for":["beacons","a month"]}],"queries":["leading lights channel"],"sources":["the memo in the project","a pilotage guide on the web"]}"#.to_string(),
        r#"{"step":"call_tools","calls":[{"name":"web_search","args":{"query":"leading lights channel"},"why":"find a guide","part":1}]}"#.to_string(),
        format!(
            r#"{{"step":"call_tools","calls":[{{"name":"read_page","args":{{"url":"{lights}"}},"why":"read the guide","part":1}},{{"name":"read_page","args":{{"url":"{members}"}},"why":"read the members' list","part":1}},{{"name":"read_page","args":{{"url":"{gone}"}},"why":"read the older guide","part":1}}]}}"#
        ),
        // The memo's passage is the run's first quote; the page's sentence follows its title.
        format!(
            r#"{{"step":"final_answer","claims":[{{"text":"{SENTENCE}","cites":["ev_3"],"part":1}},{{"text":"{MEMO}","cites":["ev_1"],"part":1}}],"caveats":["Two pages could not be read."],"gaps":[]}}"#
        ),
    ] {
        stub.script_chat(ChatScript::answer(&reply));
    }
    let asked = app
        .research(&project, QUESTION, &routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("researched");
    Ran {
        asked,
        shown: person
            .asked
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|c| c.text.clone())
            .collect(),
        told: stub
            .requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .skip(before)
            .map(|q| String::from_utf8_lossy(&q.body).into_owned())
            .collect(),
        signed: signed(&app) - signed_before,
        lights,
        members,
        gone,
        fetched: pages.requests().into_iter().map(|r| r.path).collect(),
        app,
        project,
        stub,
        _hosts: (pages, wikipedia),
    }
}

/// The casebook's research pages, by path.
fn research_pages(app: &App, project: &cc_store::ProjectEntry) -> Vec<String> {
    let store = app.open_project(&project.id).expect("open");
    cc_codex::Codex::new(&store)
        .expect("codex")
        .list()
        .expect("list")
        .into_iter()
        .map(|p| p.path)
        .filter(|p| p.starts_with("research/"))
        .collect()
}

/// The research is planned as an inquiry and works as research; each search and each page read asks
/// the person on its own, with its exact text, and only what they allowed is signed and run; the
/// answer cites a span of the memo and of the page read.
#[tokio::test(flavor = "current_thread")]
async fn research_plans_an_inquiry_asks_for_each_search_and_read_and_cites_a_file_and_a_page() {
    let t = TempDir::new("app-research").expect("temp");
    let ran = researched(&t).await;
    assert!(
        matches!(ran.asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.asked.outcome
    );
    // The plan step is the inquiry's: it is asked for seed queries and the sources that bear.
    assert_eq!(
        ran.told.len(),
        5,
        "a plan, two rounds, the answer, and the check of its claims once the run is done"
    );
    assert!(ran.told[0].contains("the plan is the plan of an inquiry"));
    assert!(ran.told[0].contains("\"queries\"") && ran.told[0].contains("\"sources\""));
    for step in &ran.told[1..4] {
        assert!(step.contains("This task is research: an inquiry answered from the project"));
        assert!(step.contains("Seed queries: leading lights channel"));
    }
    // The memo is read as any question's material is, before anything is searched.
    assert!(ran.told[1].contains(MEMO));

    // One ask a call: the search, then each of the three reads, with its exact text.
    assert_eq!(ran.shown.len(), 4, "{:?}", ran.shown);
    assert!(ran.shown[0].contains("\"query\": \"leading lights channel\""));
    for (shown, address) in ran.shown[1..]
        .iter()
        .zip([&ran.lights, &ran.members, &ran.gone])
    {
        assert_eq!(*shown, format!("{{\n  \"url\": \"{address}\"\n}}"));
    }
    // The plan named both tools and approved neither: three approvals were signed, one for each call
    // the person allowed, and the page they refused was never asked of its host.
    assert_eq!(ran.signed, 3);
    assert!(ran.fetched.contains(&"/lights".to_string()));
    assert!(ran.fetched.contains(&"/gone".to_string()));
    assert!(!ran.fetched.contains(&"/members".to_string()));

    let answer = ran.asked.answer.expect("an answer");
    assert!(answer.verified, "{answer:?}");
    let cited: Vec<(&str, &str)> = answer
        .claims
        .iter()
        .flat_map(|c| c.citations.iter())
        .map(|c| (c.document.as_str(), c.snippet.as_str()))
        .collect();
    assert_eq!(cited, [(ran.lights.as_str(), SENTENCE), ("memo.md", MEMO)]);
}

/// The run's page in the casebook, under its series: the search, the page read, the two not read with
/// why, and the spans taken from the web and from the project's files. An answer, which is not
/// research, writes no such page.
#[tokio::test(flavor = "current_thread")]
async fn a_research_runs_page_lists_what_it_searched_read_did_not_read_and_took() {
    let t = TempDir::new("app-research-page").expect("temp");
    let ran = researched(&t).await;
    let answer = ran.asked.answer.as_ref().expect("an answer");
    let path = format!("{SERIES}{}.md", answer.run);
    assert_eq!(research_pages(&ran.app, &ran.project), [path.as_str()]);
    let store = ran.app.open_project(&ran.project.id).expect("open");
    let page = cc_codex::Codex::new(&store)
        .expect("codex")
        .page(&path)
        .expect("read")
        .expect("the run's page");
    assert_eq!(page.written_by_run, answer.run);
    assert_eq!(page.title, format!("Research: {QUESTION}"));
    let body = page.body_md;
    assert!(
        body.contains(
            "## The inquiry\n\n- Questions to answer: what marks a channel and when the quay lights failed.\n- Seed queries: leading lights channel.\n- Sources that bear: the memo in the project; a pilotage guide on the web.\n"
        ),
        "{body}"
    );
    assert!(
        body.contains("## Searches\n\n- \"leading lights channel\": searched.\n"),
        "{body}"
    );
    assert!(
        body.contains(&format!("## Pages read\n\n- {}\n", ran.lights)),
        "{body}"
    );
    assert!(
        body.contains(&format!(
            "## Pages not read, and why\n\n- {}: Not allowed: Don't allow, chosen in the app's own dialog.\n- {}: Its host answered 404 in place of the page.\n",
            ran.members, ran.gone
        )),
        "{body}"
    );
    let (span, memo) = {
        let c = |n: usize| &answer.claims[n].citations[0];
        (
            format!("characters {}–{}", c(0).start, c(0).end),
            format!("characters {}–{}", c(1).start, c(1).end),
        )
    };
    assert!(
        body.contains(&format!("### From the web\n\n- {}, ", ran.lights))
            && body.contains(&format!("{span}: {SENTENCE}\n")),
        "{body}"
    );
    assert!(
        body.contains("### From the project's files\n\n- memo.md, ")
            && body.contains(&format!("{memo}: {MEMO}\n")),
        "{body}"
    );
    // The page holds the app's words and the answer's, never the words of a page read beyond a claim.
    assert!(!body.contains("Members only"));
    drop(store);

    // An answer to the same question is not research: no page is written for it.
    for reply in [
        r#"{"approach":"Read the memo.","look_for":[],"tools":[]}"#,
        r#"{"step":"final_answer","claims":[{"text":"The quay lights failed in March.","cites":["ev_1"]}],"caveats":[]}"#,
    ] {
        ran.stub.script_chat(ChatScript::answer(reply));
    }
    let routes = ran
        .app
        .routes(ran.app.ask_level(&ran.project))
        .await
        .expect("routes");
    let asked = ran
        .app
        .ask(
            &ran.project,
            QUESTION,
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(matches!(asked.outcome, Outcome::Delivered { .. }));
    assert_eq!(research_pages(&ran.app, &ran.project), [path]);
}
