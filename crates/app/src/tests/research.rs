//! Story S082: research as a task (the Backlog's E11). Through the app's own `research`, a question
//! is planned as an inquiry, the project's memo is read, the web is searched and pages are read, each
//! call asking the person on its own; the answer cites a span of the memo and of a page; and the
//! run's page in the Wiki lists the search, the pages read and not read with why, and what was
//! taken. With nobody there, as in the headless command, the run stops at its first search and its
//! page says so; on a signed allowlist the page says nobody was asked; a page that cannot be written
//! is said beside the answer, which is kept. The search engine, the pages' host and the model are
//! stubs on this machine: no test reaches the internet.
//!
//! Those run round by round, the parked way. Story S247: the same inquiry on the way runs now work,
//! looked up at once: the plan names its search, the first writing names the pages to read, they are
//! fetched in the one further pass, and it writes again; a search that finds nothing is said.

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

/// Who answers the research's asks.
#[derive(Clone, Copy, PartialEq)]
enum Who {
    /// A person, in the app's own dialog.
    Person,
    /// Nobody, and no allowlist: the headless command.
    Nobody,
    /// Nobody, on a signed allowlist that holds the search in full.
    List,
}

/// How one research is set up.
#[derive(Clone, Copy)]
struct Setup {
    who: Who,
    /// The project's Wiki refuses a research page, as a file it cannot write would.
    closed: bool,
    /// The plan names every lookup and code runs them at once, as runs now work (S238, S247); off, the
    /// model chooses its lookups round by round, the parked way.
    at_once: bool,
    /// The web search finds nothing.
    nothing_found: bool,
}

const PERSON: Setup = Setup {
    who: Who::Person,
    closed: false,
    at_once: false,
    nothing_found: false,
};

/// A person there, the run looking everything up at once (S247).
const AT_ONCE: Setup = Setup {
    who: Who::Person,
    closed: false,
    at_once: true,
    nothing_found: false,
};

/// What the app's own research did.
struct Ran {
    asked: crate::Asked,
    /// The run's page as kept, or why it was not.
    page: std::result::Result<crate::ResearchPage, String>,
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
    /// The run's frames, as the step list is sent them.
    frames: Vec<cc_core::Frame>,
    /// How many requests reached the search engine.
    searches: usize,
    app: App,
    project: cc_store::ProjectEntry,
    stub: StubServer,
    _hosts: (StubServer, StubServer),
}

/// The app's own research over a folder of one memo, Shared, under "Web search on": the model plans
/// the inquiry, searches, asks to read three pages (one the person refuses, one that is gone), and
/// answers from the memo and the page it read.
async fn researched(t: &TempDir) -> Ran {
    researched_as(t, PERSON).await
}

/// [`researched`] as `setup` has it. With nobody there, on an allowlist or not, the model plans and
/// asks to search.
async fn researched_as(t: &TempDir, setup: Setup) -> Ran {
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
        &if setup.nothing_found {
            serde_json::json!({"query": {"search": []}})
        } else {
            serde_json::json!({"query": {"search": [
                {"title": "Leading lights", "snippet": "A pair of lights that mark a channel"}
            ]}})
        },
    );
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let person = Arc::new(Person::default());
    let address = |path: &str| format!("{}{path}", pages.url());
    let (lights, members, gone) = (address("/lights"), address("/members"), address("/gone"));
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let app = match setup.who {
        Who::Person => app.with_confirm(person.clone()),
        Who::Nobody => app,
        Who::List => {
            let call = cc_tools::ToolCall {
                id: cc_core::EffectId(0),
                name: "web_search".into(),
                args: serde_json::json!({ "query": "leading lights channel" }),
            };
            let mut list = cc_approvals::Allowlist::new();
            list.add(
                cc_approvals::AllowEntry {
                    tool: call.name.clone(),
                    host: call.host(),
                    args: call.args.clone(),
                },
                cc_approvals::ApprovalClass::B,
            )
            .expect("listed");
            app.with_allowlist(list)
        }
    };
    let app = app.with_search_endpoints(Endpoints {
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
    // An inquiry searches, then reads the pages its searches found: a chain no plan can name before it
    // runs. Round by round, the parked way (S238), the model chooses each; at once, the plan names the
    // searches and the first writing names the pages to read, fetched in the one further pass (S240,
    // S247).
    app.set_levers(crate::Levers {
        at_once: setup.at_once,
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
    if setup.closed {
        let store = app.open_project(&project.id).expect("open");
        cc_codex::Codex::new(&store).expect("codex");
        store
            .db()
            .exec(
                "CREATE TRIGGER closed_to_research BEFORE INSERT ON codex_page
                 WHEN NEW.path LIKE 'research/%'
                 BEGIN SELECT RAISE(ABORT, 'the Wiki is closed to research'); END",
                &[],
            )
            .expect("closed");
    }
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
    let plan = r#"{"approach":"Read the memo for the failure, then search the web for what marks a channel.","look_for":["leading lights"],"tools":["web_search","read_page"],"parts":[{"part":"what marks a channel and when the quay lights failed","look_for":["beacons","a month"]}],"queries":["leading lights channel"],"sources":["the memo in the project","a pilotage guide on the web"]}"#.to_string();
    let search = r#"{"step":"call_tools","calls":[{"name":"web_search","args":{"query":"leading lights channel"},"why":"find a guide","part":1}]}"#.to_string();
    let read = |pages: &[(&String, &str)]| {
        let calls: Vec<String> = pages
            .iter()
            .map(|(url, why)| {
                format!(r#"{{"name":"read_page","args":{{"url":"{url}"}},"why":"{why}","part":1}}"#)
            })
            .collect();
        format!(r#"{{"step":"call_tools","calls":[{}]}}"#, calls.join(","))
    };
    let (guide, list, older) = (
        (&lights, "read the guide"),
        (&members, "read the members' list"),
        (&gone, "read the older guide"),
    );
    // At once (S247): the plan names its search as a lookup; the first writing, shown what the search
    // found, names the three pages to read; they are fetched in the one further pass, and it writes
    // again, citing the page it read and the memo, naming what is still missing.
    let plan_at_once = r#"{"approach":"Read the memo for the failure, then search the web for what marks a channel.","look_for":["leading lights"],"lookups":[{"name":"web_search","args":{"query":"leading lights channel"},"why":"find a guide","part":1}],"parts":[{"part":"what marks a channel and when the quay lights failed","look_for":["beacons","a month"]}],"queries":["leading lights channel"],"sources":["the memo in the project","a pilotage guide on the web"]}"#.to_string();
    let named = |pages: &[(&String, &str)]| {
        let calls: Vec<String> = pages
            .iter()
            .map(|(url, why)| {
                format!(r#"{{"name":"read_page","args":{{"url":"{url}"}},"why":"{why}","part":1}}"#)
            })
            .collect();
        calls.join(",")
    };
    // The search found nothing: the writing says so and names the gap, which the one further pass
    // searches the documents for; written again, the gap stands as a caveat.
    let unanswered = format!(
        r#"{{"step":"final_answer","claims":[{{"text":"{MEMO}","cites":["ev_1"],"part":1}}],"caveats":["The web search found nothing on what marks a channel."],"gaps":[{{"part":1,"words":"what marks a channel"}}],"lookups":[]}}"#
    );
    let replies = match setup.who {
        Who::Person if setup.at_once && setup.nothing_found => {
            vec![plan_at_once, unanswered.clone(), unanswered]
        }
        Who::Person if setup.at_once => vec![
            plan_at_once,
            format!(
                r#"{{"step":"final_answer","claims":[{{"text":"{MEMO}","cites":["ev_1"],"part":1}}],"caveats":[],"gaps":[{{"part":1,"words":"what marks a channel"}}],"lookups":[{}]}}"#,
                named(&[guide, list, older])
            ),
            format!(
                r#"{{"step":"final_answer","claims":[{{"text":"{SENTENCE}","cites":["ev_3"],"part":1}},{{"text":"{MEMO}","cites":["ev_1"],"part":1}}],"caveats":["Two pages could not be read."],"gaps":[{{"part":1,"words":"who keeps the lights"}}],"lookups":[]}}"#
            ),
        ],
        Who::Person => vec![
            plan,
            search,
            read(&[guide, list, older]),
            // The memo's passage is the run's first quote; the page's sentence follows its title.
            format!(
                r#"{{"step":"final_answer","claims":[{{"text":"{SENTENCE}","cites":["ev_3"],"part":1}},{{"text":"{MEMO}","cites":["ev_1"],"part":1}}],"caveats":["Two pages could not be read."],"gaps":[]}}"#
            ),
        ],
        Who::Nobody | Who::List => vec![plan, search],
    };
    for reply in replies {
        stub.script_chat(ChatScript::answer(&reply));
    }
    let frames = Mutex::new(Vec::new());
    let crate::Researched { asked, page } = app
        .research(
            &project,
            QUESTION,
            &routes,
            |f| frames.lock().unwrap_or_else(|p| p.into_inner()).push(f),
            &cc_host::Cancel::new(),
        )
        .await
        .expect("researched");
    Ran {
        asked,
        page,
        frames: frames.into_inner().unwrap_or_else(|p| p.into_inner()),
        searches: wikipedia.requests().len(),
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

/// The Wiki's research pages, by path.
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
        6,
        "a plan, two rounds, the answer, and the check of its two claims once the run is done"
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

/// The run's page in the Wiki, under its series: the search, the page read, the two not read with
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
    // The page given with the research is the page kept, and the app reads it back by its run.
    let given = ran.page.clone().expect("the page, given with the research");
    assert_eq!((&given.path, &given.body), (&path, &page.body_md));
    assert_eq!(
        ran.app
            .research_page(&ran.project, &answer.run)
            .expect("read back"),
        Some(given)
    );
    assert!(
        page.body_md
            .contains("Each search and each page read asked before it ran")
    );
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
    assert_eq!(
        ran.app
            .research_page(&ran.project, "ask-0")
            .expect("looked for"),
        None,
        "a run that wrote no research page has none"
    );
}

/// With nobody there to answer, as in the headless command, the research stops at its first search
/// needing approval: nothing is signed and no engine is asked. It gives no answer, and its page is
/// written all the same, saying the query was not searched and why.
#[tokio::test(flavor = "current_thread")]
async fn research_with_nobody_there_stops_at_its_first_search_and_its_page_says_so() {
    let t = TempDir::new("app-research-nobody").expect("temp");
    let ran = researched_as(
        &t,
        Setup {
            who: Who::Nobody,
            closed: false,
            at_once: false,
            nothing_found: false,
        },
    )
    .await;
    assert!(
        matches!(&ran.asked.outcome, Outcome::NeedsApproval { tool, paused: None, .. } if tool == "web_search"),
        "{:?}",
        ran.asked.outcome
    );
    assert!(ran.asked.answer.is_none());
    assert_eq!(
        ran.told.len(),
        2,
        "a plan and the round that asked to search"
    );
    assert_eq!((ran.signed, ran.searches), (0, 0));
    assert!(ran.fetched.is_empty(), "{:?}", ran.fetched);

    let page = ran.page.clone().expect("a page, with no answer");
    assert_eq!(research_pages(&ran.app, &ran.project), [page.path.as_str()]);
    let run = page
        .path
        .strip_prefix(SERIES)
        .and_then(|p| p.strip_suffix(".md"))
        .expect("under its series");
    assert_eq!(
        ran.app.research_page(&ran.project, run).expect("read back"),
        Some(page.clone())
    );
    let body = &page.body;
    assert!(
        body.contains(&format!(
            "- Ended: {}",
            ran.asked.outcome.words().trim_end_matches('.')
        )),
        "{body}"
    );
    for words in [
        "- Seed queries: leading lights channel.\n",
        "## Searches\n\n- \"leading lights channel\": not searched. Nobody was there to allow it.\n",
        "## Pages read\n\nNo page was read from the web.\n",
        "### From the web\n\nNothing.\n\n### From the project's files\n\nNothing.\n",
    ] {
        assert!(body.contains(words), "missing {words:?} in:\n{body}");
    }
    assert!(!body.contains("\": searched."), "{body}");
}

/// With nobody there and a signed allowlist, the list answers each ask. A Shared project's search
/// asks as a call that cannot be taken back, which no list covers, so even the query the list holds
/// in full pauses the run for its person: nothing is signed and no engine is asked. The page says
/// nobody was asked, and why the query was not searched.
#[tokio::test(flavor = "current_thread")]
async fn research_on_an_allowlist_pauses_at_its_first_search_and_its_page_says_nobody_was_asked() {
    let t = TempDir::new("app-research-list").expect("temp");
    let ran = researched_as(
        &t,
        Setup {
            who: Who::List,
            closed: false,
            at_once: false,
            nothing_found: false,
        },
    )
    .await;
    let Outcome::NeedsApproval {
        tool,
        paused: Some(paused),
        ..
    } = &ran.asked.outcome
    else {
        panic!("{:?}", ran.asked.outcome)
    };
    assert_eq!(tool, "web_search");
    assert_eq!(
        paused,
        "web_search cannot be undone, so no allowlist covers it: only you can allow it, in the app's own dialog."
    );
    assert!(ran.asked.answer.is_none());
    assert!(ran.shown.is_empty(), "no dialog opens: {:?}", ran.shown);
    assert_eq!((ran.signed, ran.searches), (0, 0));
    assert!(ran.fetched.is_empty(), "{:?}", ran.fetched);

    let body = ran.page.clone().expect("a page").body;
    assert!(
        body.contains(
            "Nobody was present to ask: the run's signed allowlist answered for each search and each page read, and its plan approved none of them."
        ),
        "{body}"
    );
    assert!(!body.contains("asked before it ran"), "{body}");
    assert!(
        body.contains(&format!(
            "## Searches\n\n- \"leading lights channel\": not searched. The run paused for its person: {paused}\n"
        )),
        "{body}"
    );
    assert!(
        body.contains("## Pages read\n\nNo page was read from the web.\n"),
        "{body}"
    );
}

/// A research page that cannot be written never costs the person their answer: the answer is
/// delivered, verified and kept, with a caveat saying the page was not written and why.
#[tokio::test(flavor = "current_thread")]
async fn a_research_page_that_cannot_be_written_is_a_caveat_beside_the_answer() {
    let t = TempDir::new("app-research-closed").expect("temp");
    let ran = researched_as(
        &t,
        Setup {
            who: Who::Person,
            closed: true,
            at_once: false,
            nothing_found: false,
        },
    )
    .await;
    assert!(
        matches!(ran.asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.asked.outcome
    );
    let answer = ran.asked.answer.as_ref().expect("an answer");
    assert!(answer.verified, "{answer:?}");
    assert_eq!(answer.claims.len(), 2);
    let why = ran.page.clone().expect_err("no page was written");
    assert!(
        why.starts_with("This research's page could not be written to the Wiki ("),
        "{why}"
    );
    assert_eq!(
        answer.caveats.last().map(String::as_str),
        Some(format!("{why}; the answer and its sources are as shown.").as_str())
    );
    assert!(research_pages(&ran.app, &ran.project).is_empty());
    assert_eq!(
        ran.app
            .research_page(&ran.project, &answer.run)
            .expect("looked for"),
        None
    );
    // The answer as kept carries the caveat too.
    let kept = ran
        .app
        .answer_by_run(&ran.project, &answer.run)
        .expect("read")
        .expect("kept");
    assert_eq!(kept.caveats, answer.caveats);
}

/// The page's rows from a run's log alone, for the answers no run here reaches: a call an allowlist
/// blocked, one whose ask or call the run ended before, a query refused and then searched, and a tool
/// that is not the web's.
#[test]
fn a_research_pages_rows_say_why_each_call_was_not_made() {
    use cc_core::{
        Answer, Effect, EffectId, EffectResult, Failure, Meter, RunInput, RunLog, TaskKind,
        ToolClass, ToolOutput, Turn,
    };
    let ask = |id: u32, tool: &str, args: serde_json::Value| Effect::Ask {
        id: EffectId(id),
        tool: tool.into(),
        args,
        class: ToolClass::B,
        words: String::new(),
    };
    let call = |id: u32, tool: &str, args: serde_json::Value| Effect::Tool {
        id: EffectId(id),
        name: tool.into(),
        args,
        approval: None,
    };
    let said = |id: u32, answer: Answer| EffectResult::Asked {
        id: EffectId(id),
        answer,
    };
    let ran_ok = |id: u32| EffectResult::Tool {
        id: EffectId(id),
        output: ToolOutput {
            text: String::new(),
            shown: Vec::new(),
            meter: Meter::default(),
        },
    };
    let query = |q: &str| serde_json::json!({ "query": q });
    let url = |u: &str| serde_json::json!({ "url": u });
    let input = RunInput::new(TaskKind::Research, QUESTION);
    let mut log = RunLog::new(input.clone());
    log.turns = vec![
        Turn {
            effects: vec![
                ask(1, "web_search", query("tides")),
                ask(2, "web_search", query("buoys")),
                ask(3, "read_page", url("https://pilot.example/a")),
                ask(4, "send_note", serde_json::json!({ "to": "the harbour" })),
                ask(5, "read_page", url("https://pilot.example/b")),
                ask(6, "web_search", query("  ")),
            ],
            results: vec![
                said(
                    1,
                    Answer::Refused {
                        words: "Not now.".into(),
                    },
                ),
                said(
                    2,
                    Answer::Blocked {
                        words: "its arguments would come from Private material".into(),
                    },
                ),
                said(3, Answer::Allowed),
                said(
                    4,
                    Answer::Refused {
                        words: "No.".into(),
                    },
                ),
                // The fifth and sixth asks were never answered.
            ],
        },
        Turn {
            effects: vec![
                ask(7, "web_search", query("tides")),
                call(8, "web_search", query("tides")),
                call(9, "read_page", url("https://pilot.example/c")),
                call(10, "read_page", url("https://pilot.example/d")),
            ],
            results: vec![
                said(7, Answer::Listed),
                ran_ok(8),
                EffectResult::Failed {
                    id: EffectId(9),
                    failure: Failure {
                        problem: "research/page-not-read".into(),
                        message:
                            "Not read: https://pilot.example/c, because its host asks for a sign-in."
                                .into(),
                        next_step: String::new(),
                    },
                },
                // The tenth, a read, never came back.
            ],
        },
    ];
    let outcome = Outcome::Stopped { effects_done: 9 };
    let rows = crate::inquiry::rows(
        "ask-1",
        QUESTION,
        &log,
        &cc_core::Run::start(input),
        &outcome,
        None,
        &std::collections::BTreeSet::new(),
    );
    assert!(rows.by_allowlist, "asks were answered by a list");
    assert!(rows.questions.is_empty() && rows.queries.is_empty());
    // Refused once and searched on a later call, which the list allowed: searched, and not listed as
    // not searched.
    assert_eq!(rows.searched, ["tides"]);
    let lines = |items: &[cc_codex::NotDone]| -> Vec<String> {
        items
            .iter()
            .map(|n| format!("{}: {}", n.what, n.why))
            .collect()
    };
    assert_eq!(
        lines(&rows.not_searched),
        [
            "buoys: Blocked: its arguments would come from Private material",
            // A query of spaces is listed by its arguments as the call gave them.
            "{\"query\":\"  \"}: The run ended before it was answered",
        ]
    );
    assert!(rows.read.is_empty());
    assert_eq!(
        lines(&rows.not_read),
        [
            "https://pilot.example/b: The run ended before it was answered",
            "https://pilot.example/c: Its host asks for a sign-in.",
            "https://pilot.example/d: The run ended before it ran",
            "https://pilot.example/a: Allowed, but the run ended before it ran",
        ]
    );
    assert!(rows.taken.is_empty());
}

/// S247: research on the way runs now work. The plan names its search, which runs at once; the first
/// writing, shown what the search found, names the pages to read; they are fetched in the one further
/// pass, each asked of the person, and the run writes again, citing the page it read and the memo. A
/// page that cannot be read says so on its own line, and what is still missing after the pass is a
/// caveat: there is no second pass.
#[tokio::test(flavor = "current_thread")]
async fn research_looked_up_at_once_searches_then_reads_in_one_further_pass_and_cites_both() {
    let t = TempDir::new("app-research-at-once").expect("temp");
    let ran = researched_as(&t, AT_ONCE).await;
    assert!(
        matches!(ran.asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.asked.outcome
    );
    // The plan is the inquiry's and names its search as a lookup; nothing chooses lookups round by round.
    assert!(ran.told[0].contains("the plan is the plan of an inquiry"));
    assert!(ran.told[0].contains("\"lookups\"") && ran.told[0].contains("\"queries\""));
    assert!(!ran.told.iter().any(|t| t.contains("\"call_tools\"")));
    // The first writing is shown the memo and what the search found, and may name lookups, once.
    assert!(ran.told[1].contains(MEMO));
    assert!(
        ran.told[1]
            .contains("Web search for \\\"leading lights channel\\\" on Wikipedia: 1 result")
    );
    assert!(ran.told[1].contains("Lookups you may name for what you were not shown"));
    // The second is shown the page it read, the page that was gone and the one refused, and no more
    // lookups: there is no second pass.
    assert!(
        ran.told[2].contains(&format!("ev_3 {SENTENCE}")),
        "{}",
        ran.told[2]
    );
    assert!(ran.told[2].contains("because its host answered 404 in place of the page"));
    assert!(ran.told[2].contains("You were not allowed to run read_page"));
    assert!(ran.told[2].contains("What you named missing was looked for once more"));
    assert!(!ran.told[2].contains("Lookups you may name"));

    // Each search and each page read still asks the person on its own, with its exact text.
    assert_eq!(ran.shown.len(), 4, "{:?}", ran.shown);
    assert!(ran.shown[0].contains("\"query\": \"leading lights channel\""));
    for (shown, address) in ran.shown[1..]
        .iter()
        .zip([&ran.lights, &ran.members, &ran.gone])
    {
        assert_eq!(*shown, format!("{{\n  \"url\": \"{address}\"\n}}"));
    }
    assert_eq!(ran.signed, 3);
    assert_eq!(ran.searches, 1);
    assert!(ran.fetched.contains(&"/lights".to_string()));
    assert!(ran.fetched.contains(&"/gone".to_string()));
    assert!(!ran.fetched.contains(&"/members".to_string()));

    // The steps: the search at once, then the one further pass as its own step, counted by what ran;
    // the page that could not be read says so on its own line, in plain words.
    let steps: Vec<&str> = ran
        .frames
        .iter()
        .filter_map(|f| match f {
            cc_core::Frame::StepStarted { words, .. } => Some(words.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        steps,
        [
            "Planning",
            "Asking before web_search",
            "Looking something up",
            "Writing the answer",
            "Asking before read_page, read_page, read_page",
            "Looking once more for 2 things",
            "Writing the answer",
            "Checking every source",
        ]
    );
    let failed: Vec<&str> = ran
        .frames
        .iter()
        .filter_map(|f| match f {
            cc_core::Frame::ToolFailed { why, .. } => Some(why.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        failed,
        [format!(
            "Not read: {}, because its host answered 404 in place of the page",
            ran.gone
        )]
    );

    // The answer cites the page it read and the memo; what is still missing after the pass is a caveat.
    let answer = ran.asked.answer.expect("an answer");
    assert!(answer.verified, "{answer:?}");
    let cited: Vec<(&str, &str)> = answer
        .claims
        .iter()
        .flat_map(|c| c.citations.iter())
        .map(|c| (c.document.as_str(), c.snippet.as_str()))
        .collect();
    assert_eq!(cited, [(ran.lights.as_str(), SENTENCE), ("memo.md", MEMO)]);
    assert!(
        answer
            .caveats
            .iter()
            .any(|c| c.ends_with("is answered only in part: who keeps the lights.")),
        "{:?}",
        answer.caveats
    );
    assert!(
        answer
            .caveats
            .iter()
            .any(|c| c == "Two pages could not be read.")
    );
}

/// S247: a search that finds nothing is told to the writing, which says so; the gap it names is looked
/// for once more in the project's documents, and written again it stands as a caveat.
#[tokio::test(flavor = "current_thread")]
async fn research_at_once_whose_search_finds_nothing_says_so_and_names_the_gap() {
    let t = TempDir::new("app-research-nothing").expect("temp");
    let ran = researched_as(
        &t,
        Setup {
            nothing_found: true,
            ..AT_ONCE
        },
    )
    .await;
    assert!(
        matches!(ran.asked.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.asked.outcome
    );
    assert!(
        ran.told[1]
            .contains("Web search for \\\"leading lights channel\\\" on Wikipedia found nothing."),
        "{}",
        ran.told[1]
    );
    // No page was named, so none was asked for or fetched: one ask, the search's.
    assert_eq!(ran.shown.len(), 1, "{:?}", ran.shown);
    assert!(!ran.fetched.contains(&"/lights".to_string()));
    let steps: Vec<&str> = ran
        .frames
        .iter()
        .filter_map(|f| match f {
            cc_core::Frame::StepStarted { words, .. } => Some(words.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        steps.contains(&"Looking once more for one thing"),
        "{steps:?}"
    );
    let answer = ran.asked.answer.expect("an answer");
    assert!(
        answer
            .caveats
            .iter()
            .any(|c| c == "The web search found nothing on what marks a channel."),
        "{:?}",
        answer.caveats
    );
    assert!(
        answer
            .caveats
            .iter()
            .any(|c| c.contains("what marks a channel") && c.starts_with("Part 1")),
        "{:?}",
        answer.caveats
    );
}
