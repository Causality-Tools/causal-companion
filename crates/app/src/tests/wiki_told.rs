//! Story S298 (E10-Graph-and-Wiki-Views.md): the Wiki is written page by page, and the core says
//! which. The plan is told before the first call for the Wiki; each page is written as its material
//! is ready and told as it is being written, written, or not written with why; the finished Wiki
//! holds what the old order wrote; a stop keeps what is written and the folder's copy is written
//! once, at the end. The chat model is a stub on this machine.

use super::telling::{ready, ready_with};
use super::*;
use crate::{PagePlanned, PageState, PageTold};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

const DIGEST: &str = r#"{"summary":"The director decided the new opening date [c1.2]."}"#;

/// The calls made so far for a chapter's digest or a page's overview: the Wiki's model calls.
fn wiki_calls(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .filter(|b| {
            b.contains("You write the digest of one chapter")
                || b.contains("You write the overview at the top of one page")
        })
        .count()
}

/// A page as the Wiki keeps it now, read on a connection of its own as a view reads it.
fn kept(app: &App, entry: &ProjectEntry, path: &str) -> Option<cc_codex::Page> {
    let store = app.open_project(&entry.id).expect("open");
    cc_codex::Codex::new(&store)
        .expect("codex")
        .page(path)
        .expect("read")
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_tells_the_wikis_plan_before_its_first_call_and_writes_and_tells_each_page_as_its_material_is_ready()
 {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-told").expect("temp");
    let (app, entry, routes) = ready(&stub, &t).await;
    // The person keeps a copy of the Wiki in a folder of theirs.
    let chosen = t.path().join("Wiki");
    app.set_codex_folder(Some(&chosen)).expect("chosen");
    // The copy after work is parked (ADR 0121): switched on here by its setting.
    app.person()
        .set_setting(crate::codex_folder::MIRRORS, "on")
        .expect("on");
    let copy = chosen.join(format!("Demo ({})", entry.id));
    let copied = || copy.join("index.md").exists();

    let plans = RefCell::new(Vec::<Vec<PagePlanned>>::new());
    let pages = RefCell::new(Vec::<PageTold>::new());
    let counted = RefCell::new(Vec::<Option<(usize, usize)>>::new());
    // What was true as each thing was told: the Wiki's calls made so far, and of the page told.
    let calls_at_plan = Cell::new(usize::MAX);
    let calls_at = RefCell::new(BTreeMap::<(String, bool), usize>::new());
    // The step the map was at as each page was told, and the things in the map as the first plan was.
    let step = Cell::new(MapStep::Choosing);
    let steps_at = RefCell::new(BTreeMap::<String, MapStep>::new());
    let things_at_plan = Cell::new(usize::MAX);
    let things = Cell::new(0usize);
    // The documents' pages as the Wiki's step began: written as they were read, and still current
    // once every document was read, summarised and its events joined (S300).
    let current_at_wiki = RefCell::new(Vec::<(String, bool)>::new());
    let Extraction::Ran(ran) = app
        .extract(&entry, &routes, |s| match s {
            ExtractStep::WikiPlan(plan, growing) => {
                // Still growing while documents are read; whole once the Wiki's step tells it.
                assert_eq!(
                    growing,
                    step.get() != MapStep::Wiki,
                    "the plan says it grows"
                );
                calls_at_plan.set(wiki_calls(&stub));
                if plans.borrow().is_empty() {
                    assert!(pages.borrow().is_empty(), "the plan comes before any page");
                    things_at_plan.set(things.get());
                }
                if step.get() == MapStep::Wiki {
                    let store = app.open_project(&entry.id).expect("store");
                    let codex = cc_codex::Codex::new(&store).expect("codex");
                    for p in codex.list().expect("list") {
                        if p.path.starts_with("documents/") {
                            current_at_wiki
                                .borrow_mut()
                                .push((p.path.clone(), p.stale.is_none()));
                        }
                    }
                }
                assert!(!copied(), "nothing is copied to the folder part way");
                plans.borrow_mut().push(plan.to_vec());
            }
            ExtractStep::WikiPage(page) => {
                assert!(!copied(), "nothing is copied to the folder part way");
                steps_at.borrow_mut().insert(page.path.clone(), step.get());
                let writing = page.state == PageState::Writing;
                calls_at
                    .borrow_mut()
                    .insert((page.path.clone(), writing), wiki_calls(&stub));
                let now = kept(&app, &entry, &page.path);
                if writing {
                    // A first map: the page is not there until its material is, so it never says
                    // its overview has not been asked for while that overview is on its way.
                    assert_eq!(now, None, "{} before it is written", page.path);
                } else {
                    // Written while the map still runs, it is there and is not out of date.
                    let now = now.unwrap_or_else(|| panic!("{} is kept", page.path));
                    assert_eq!(now.stale, None, "{}", page.path);
                    assert!(!now.body_md.contains("it has not been asked for yet"));
                }
                pages.borrow_mut().push(page.clone());
            }
            ExtractStep::Doing(d) => {
                step.set(d.step);
                things.set(d.things);
                if d.step == MapStep::Wiki {
                    counted.borrow_mut().push(d.counted);
                }
            }
            _ => {}
        })
        .await
        .expect("ran")
    else {
        panic!("a chat model routes to the extractor");
    };
    assert!(!ran.stopped);
    let (plans, pages) = (plans.into_inner(), pages.into_inner());

    // The plan, told as soon as the first document's extraction is stored and grown by each
    // document read (S300), then told whole before the first call for the Wiki: each document's two
    // pages, the chapter's digest, the wiki's pages with the front page last, then the index; each
    // with its title, its folder in the tree and whether it waits on a model.
    assert_eq!(plans.len(), DEMO_DOCS + 1);
    assert!(
        things_at_plan.get() > 0,
        "the first document's extraction is stored"
    );
    for (n, grown) in plans.windows(2).enumerate() {
        assert_eq!(
            grown[0][..],
            grown[1][..grown[0].len()],
            "a plan only grows"
        );
        if n + 1 < DEMO_DOCS {
            assert_eq!(grown[1].len(), grown[0].len() + 2, "a document's two pages");
        }
    }
    assert_eq!(plans[0].len(), 2);
    assert_eq!(calls_at_plan.get(), 0, "no call for the Wiki was made yet");
    let plan = &plans[DEMO_DOCS];
    assert_eq!(plan.len(), 2 * DEMO_DOCS + 1 + 4 + 1);
    let documents = &plan[..2 * DEMO_DOCS];
    assert!(
        documents
            .iter()
            .all(|p| p.folder == "documents" && !p.waits)
    );
    for pair in documents.chunks(2) {
        let id = pair[0].path.split('/').nth(1).expect("a document's id");
        assert_eq!(pair[0].path, format!("documents/{id}/source.md"));
        assert_eq!(pair[1].path, format!("documents/{id}/extraction.md"));
        assert_eq!(pair[1].title, format!("Extraction of {}", pair[0].title));
    }
    let store = app.open_project(&entry.id).expect("store");
    let mut listed: Vec<String> = cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .map(|d| d.path)
        .collect();
    let mut titled: Vec<String> = documents.chunks(2).map(|p| p[0].title.clone()).collect();
    listed.sort();
    titled.sort();
    assert_eq!(
        titled, listed,
        "a source page is titled by its document's path"
    );
    let rest: Vec<(&str, &str, &str, bool)> = plan[2 * DEMO_DOCS..]
        .iter()
        .map(|p| {
            (
                p.path.as_str(),
                p.title.as_str(),
                p.folder.as_str(),
                p.waits,
            )
        })
        .collect();
    assert_eq!(rest[0].0, "chapters/c1.md");
    assert!(rest[0].1.starts_with("Chapter 1: "), "{}", rest[0].1);
    assert_eq!((rest[0].2, rest[0].3), ("chapters", true));
    assert_eq!(
        rest[1..],
        [
            ("entities/index.md", "Entities", "entities", false),
            ("figures.md", "Figures", "Pages", false),
            ("timeline.md", "Timeline", "Pages", false),
            ("overview.md", "What this project knows", "Pages", true),
            ("index.md", "Case index", "Pages", false),
        ]
    );

    // Each page in the plan's order, told as it is being written and then as written, numbered by
    // its place and counted as the map gets through them; a document's pages while documents are
    // still read, out of the plan as it stood then.
    assert_eq!(pages.len(), 2 * plan.len());
    let steps_at = steps_at.into_inner();
    for (at, planned) in plan.iter().enumerate() {
        let read = at < 2 * DEMO_DOCS;
        assert_eq!(
            steps_at[&planned.path] == MapStep::Reading,
            read,
            "{}",
            planned.path
        );
    }
    let current_at_wiki = current_at_wiki.into_inner();
    assert_eq!(current_at_wiki.len(), 2 * DEMO_DOCS);
    assert!(
        current_at_wiki.iter().all(|p| p.1),
        "not out of date once summaries and joins are made: {current_at_wiki:?}"
    );
    for (at, (planned, told)) in plan.iter().zip(pages.chunks(2)).enumerate() {
        let total = if at < 2 * DEMO_DOCS {
            (at / 2 + 1) * 2
        } else {
            plan.len()
        };
        for (one, state, done) in [
            (&told[0], PageState::Writing, at),
            (&told[1], PageState::Written, at + 1),
        ] {
            assert_eq!(
                one,
                &PageTold {
                    path: planned.path.clone(),
                    title: planned.title.clone(),
                    state,
                    number: at + 1,
                    done,
                    written: done,
                    total,
                }
            );
        }
    }
    // A page that waits on a model is told as being written before its call, and is written as soon
    // as that call has given its material: the digest's, then the front page's overview.
    let calls_at = calls_at.into_inner();
    let at = |path: &str, writing: bool| calls_at[&(path.to_string(), writing)];
    assert_eq!(
        (at("chapters/c1.md", true), at("chapters/c1.md", false)),
        (0, 1)
    );
    assert_eq!(
        at("timeline.md", false),
        1,
        "written before the overview is asked for"
    );
    assert_eq!((at("overview.md", true), at("overview.md", false)), (1, 2));
    assert_eq!(at("index.md", false), 2);

    // The step is counted, a page at a time.
    let mut once = counted.into_inner();
    once.dedup();
    let mut expected = vec![None];
    expected.extend((2 * DEMO_DOCS..=plan.len()).map(|n| Some((n, plan.len()))));
    assert_eq!(once, expected);

    // The folder's copy is written once every page is, and what the map reports is as it was.
    assert!(copied());
    assert_eq!(
        (ran.source_pages, ran.extraction_pages),
        (DEMO_DOCS, DEMO_DOCS)
    );
    assert_eq!(ran.chapters.expect("chapters").written, 1);
    let wiki = ran.wiki.expect("wiki");
    assert_eq!((wiki.pages, wiki.written, wiki.failed.len()), (4, 1, 0));
}

/// The wiki as a map wrote it before this story: every overview owed asked for in the order of the
/// pages' paths and kept, then every page written at once.
async fn write_wiki_at_once(
    store: &ProjectStore,
    codex: &cc_codex::Codex<'_>,
    run: &str,
    model: &str,
    reply: &dyn Fn(&str) -> std::result::Result<String, String>,
) -> (cc_codex::WikiWritten, Vec<String>) {
    let plan = cc_codex::plan_wiki(&cc_codex::gather_wiki(store).expect("rows"));
    let questions = plan.questions(crate::wiki::WIKI_INSTRUCTIONS);
    let due = codex.overviews_due(&questions).expect("due");
    let mut not_written = BTreeMap::new();
    let mut asked = Vec::new();
    for q in &due {
        asked.push(q.path.clone());
        match reply(&q.text) {
            Ok(words) => codex.keep_overview(q, &words, model).expect("kept"),
            Err(why) => {
                not_written.insert(q.path.clone(), why);
            }
        }
    }
    let written = codex
        .write_wiki(run, &plan, &questions, &not_written)
        .expect("written");
    (written, asked)
}

/// Every page the wiki's writer keeps: path, title, description, text, and whether it is current.
fn wiki_pages(codex: &cc_codex::Codex<'_>) -> Vec<(String, String, String, String, bool)> {
    codex
        .list()
        .expect("list")
        .into_iter()
        .filter(|p| cc_codex::Writer::Wiki.owns(&p.path))
        .map(|p| {
            let page = codex.page(&p.path).expect("read").expect("page");
            (
                page.path,
                page.title,
                page.description,
                page.body_md,
                page.stale.is_none(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "current_thread")]
async fn the_wiki_written_page_by_page_holds_the_same_pages_with_the_same_text_as_the_old_order_wrote()
 {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-orders").expect("temp");
    script_probe(&stub);
    let folder = t.path().join("plan");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("plan.md"),
        "# Plan\n\nAda Byron decided to delay the launch. Ada Byron approved the budget. Ada Byron \
         hired the contractor.",
    )
    .expect("plan");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Plan", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");

    // One person with three links has a page of her own, so two overviews are owed: hers, which the
    // model fails twice over, and the front page's.
    let read = r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"},{"type":"EVENT","name":"the delay","quote":"decided to delay the launch"},{"type":"EVENT","name":"the budget approval","quote":"approved the budget"},{"type":"EVENT","name":"the hiring","quote":"hired the contractor"}],"relations":[{"from":"Ada Byron","type":"DECIDED","to":"the delay","reason":"she made the call","quote":"Ada Byron decided to delay"},{"from":"Ada Byron","type":"DECIDED","to":"the budget approval","reason":"she signed it off","quote":"Ada Byron approved the budget"},{"from":"Ada Byron","type":"DECIDED","to":"the hiring","reason":"she chose the firm","quote":"Ada Byron hired the contractor"}]}"#;
    let front = "Ada Byron decided to delay the launch [e1] and approved the budget [e2], which \
                 nothing else here explains [e77].";
    let blank = r#"{"overview":"  "}"#;
    for answer in [
        read,
        r#"{"sentences":[{"text":"It is about the launch.","quote":"the"}]}"#,
        r#"{"sentences":[{"text":"The folder tells of a launch.","rests_on":["S1"]}]}"#,
        DIGEST,
        blank,
        blank,
        &serde_json::json!({ "overview": front }).to_string(),
    ] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let told = RefCell::new(Vec::<PageTold>::new());
    let Extraction::Ran(ran) = app
        .extract(&entry, &routes, |s| {
            if let ExtractStep::WikiPage(p) = s {
                told.borrow_mut().push(p.clone());
            }
        })
        .await
        .expect("ran")
    else {
        panic!("a chat model routes to the extractor");
    };
    // Page by page: her page could not have its overview and is told so, with why, and says so; the
    // map went on to the front page and the index.
    let wiki = ran.wiki.expect("wiki");
    let why = "The model qwen3.8:27b twice gave an answer that does not fit what was asked \
               (`overview` should be at least 40 characters long).";
    assert_eq!(
        (wiki.pages, wiki.entity_pages, wiki.written, &wiki.failed),
        (
            5,
            1,
            1,
            &vec![("entities/ada-byron.md".to_string(), why.to_string())]
        )
    );
    let told = told.into_inner();
    let state_of = |path: &str| {
        told.iter()
            .rev()
            .find(|p| p.path == path)
            .map(|p| p.state.clone())
            .unwrap_or_else(|| panic!("{path} was told"))
    };
    assert_eq!(
        state_of("entities/ada-byron.md"),
        PageState::NotWritten(format!(
            "Its overview was not written: {why} The page keeps its facts."
        ))
    );
    assert_eq!(state_of("overview.md"), PageState::Written);
    assert_eq!(state_of("index.md"), PageState::Written);
    let last = told.last().expect("told");
    assert_eq!(
        (last.path.as_str(), last.done, last.total),
        ("index.md", last.total, last.total)
    );
    let store = app.open_project(&entry.id).expect("store");
    let codex = cc_codex::Codex::new(&store)
        .expect("codex")
        .at(crate::utc_now_iso());
    let by_page = wiki_pages(&codex);
    assert_eq!(
        by_page.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(),
        [
            "entities/ada-byron.md",
            "entities/index.md",
            "figures.md",
            "overview.md",
            "timeline.md"
        ]
    );
    assert!(by_page.iter().all(|p| p.4), "every page is current");
    let hers = &by_page[0].3;
    assert!(
        hers.contains(&format!(
            "The overview is not written: {why} The facts below are whole."
        )),
        "{hers}"
    );
    assert!(hers.contains("Ada Byron -DECIDED-> the hiring"), "{hers}");
    let run = codex
        .page("overview.md")
        .expect("read")
        .expect("front")
        .written_by_run;

    // The same wiki in the old order, from nothing: the earlier pages and overviews are cleared,
    // every overview is asked for by path and kept, then every page is written at once.
    codex
        .write_wiki(&run, &cc_codex::WikiPlan::default(), &[], &BTreeMap::new())
        .expect("cleared");
    assert!(wiki_pages(&codex).is_empty());
    let reply = |facts: &str| {
        if facts.starts_with("PAGE: Ada Byron\n") {
            Err(why.to_string())
        } else {
            Ok(front.to_string())
        }
    };
    let (written, asked) = write_wiki_at_once(&store, &codex, &run, "qwen3.8:27b", &reply).await;
    assert_eq!(asked, ["entities/ada-byron.md", "overview.md"]);
    assert_eq!(
        (
            written.pages,
            written.not_written,
            written.citations_dropped
        ),
        (wiki.pages, wiki.failed.len(), wiki.citations_dropped)
    );
    assert_eq!(wiki_pages(&codex), by_page);
}

#[tokio::test(flavor = "current_thread")]
async fn a_stop_while_the_wiki_is_written_keeps_the_pages_written_and_the_rest_say_why() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-told-stop").expect("temp");
    // The digest's reply is scripted; the overview's call is never made.
    let (app, entry, routes) = ready_with(&stub, &t, vec![ChatScript::answer(DIGEST)]).await;
    let chosen = t.path().join("Wiki");
    app.set_codex_folder(Some(&chosen)).expect("chosen");
    // The copy after work is parked (ADR 0121): switched on here by its setting.
    app.person()
        .set_setting(crate::codex_folder::MIRRORS, "on")
        .expect("on");
    let copy = chosen.join(format!("Demo ({})", entry.id));
    let told = RefCell::new(Vec::<PageTold>::new());
    // Stop is pressed as the chapter's digest is written.
    let pressed = Cell::new(false);
    let Extraction::Ran(ran) = app
        .extract_until(
            &entry,
            &routes,
            |s| {
                if let ExtractStep::WikiPage(p) = s {
                    assert!(!copy.join("index.md").exists(), "never copied part way");
                    if p.path == "chapters/c1.md" && p.state == PageState::Written {
                        pressed.set(true);
                    }
                    told.borrow_mut().push(p.clone());
                }
            },
            &|| pressed.get(),
        )
        .await
        .expect("stopped, not failed")
    else {
        panic!("a chat model routes to the extractor");
    };
    let told = told.into_inner();
    assert_eq!(wiki_calls(&stub), 1, "nothing is asked after the stop");
    // The pages written so far are kept, and the wiki's pages that need no call are still written.
    let total = told.last().expect("told").total;
    let written: Vec<&str> = told
        .iter()
        .filter(|p| p.state == PageState::Written)
        .map(|p| p.path.as_str())
        .collect();
    assert_eq!(written.len(), total - 1);
    for path in &written {
        assert!(kept(&app, &entry, path).is_some(), "{path} is kept");
    }
    // The front page's overview waits: it is told as not written with why, and its page says so
    // beside its facts.
    let front = told
        .iter()
        .filter(|p| p.path == "overview.md")
        .map(|p| p.state.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        front,
        [PageState::NotWritten(
            "Its overview was not written: the map was stopped first. The page keeps its facts."
                .into()
        )]
    );
    let page = kept(&app, &entry, "overview.md")
        .expect("front page")
        .body_md;
    assert!(
        page.contains("The overview is not written: the map was stopped first. The facts below"),
        "{page}"
    );
    assert_eq!(ran.wiki.as_ref().expect("wiki").waiting, 1);
    // The map says it was stopped in the Wiki step, with the pages written of those planned, and
    // each telling counts the pages written apart from those it is through with.
    assert!(!ran.stopped, "every document was read");
    assert_eq!(ran.wiki_stopped, Some((total - 1, total)));
    let last = told.last().expect("told");
    assert_eq!(last.written, total - 1);
    assert_eq!(
        (last.path.as_str(), &last.state, last.done),
        ("index.md", &PageState::Written, total)
    );
    // The folder's copy is written once, at the end, with what the Wiki now holds.
    assert!(copy.join("index.md").exists());
    assert!(copy.join("overview.md").exists());
}

/// S300: three invented documents, the first two reading the same decision, so the second's reading
/// adds to a link the first's pages were written from.
const GATE_A: &str =
    "# Gate\n\nBram Visser decided to close the north gate. The storm came at night.";
const GATE_B: &str =
    "# Storm\n\nBram Visser decided to close the north gate. The storm caused the closure.";
const GATE_C: &str = "# Notes\n\nNothing of note happened at the quay.";

/// A map of a copy of the gate folder, every reply scripted, writing a document's pages as it is read
/// or, with `at_the_end`, only at the Wiki's step as maps did before. Gives every page the map left,
/// as path, title, description, text with the run named `RUN`, and whether it is current; and each
/// page written while documents were still read, as it was then, and whether each of those was
/// current as the Wiki's step began, every document read, summarised and its events joined.
async fn gate_map(
    at_the_end: bool,
) -> (
    Vec<(String, String, String, String, bool)>,
    Vec<cc_codex::Page>,
    Vec<bool>,
) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-pages-as-read").expect("temp");
    script_probe(&stub);
    let folder = t.path().join("gate");
    std::fs::create_dir_all(&folder).expect("folder");
    for (name, text) in [
        ("a-gate.md", GATE_A),
        ("b-storm.md", GATE_B),
        ("c-notes.md", GATE_C),
    ] {
        std::fs::write(folder.join(name), text).expect("file");
    }
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Gate", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let decided = r#"{"type":"DECIDED","from":"Bram Visser","to":"the gate closure","reason":"he gave the order","quote":"Bram Visser decided to close the north gate"}"#;
    let person = r#"{"type":"PERSON","name":"Bram Visser","quote":"Bram Visser"}"#;
    let closure = r#"{"type":"EVENT","name":"the gate closure","quote":"close the north gate"}"#;
    let storm = r#"{"type":"EVENT","name":"the storm","quote":"The storm"}"#;
    let caused = r#"{"type":"CAUSED","from":"the storm","to":"the gate closure","reason":"the text says so","quote":"The storm caused the closure"}"#;
    for answer in [
        format!(r#"{{"entities":[{person},{closure},{storm}],"relations":[{decided}]}}"#),
        format!(r#"{{"entities":[{person},{closure},{storm}],"relations":[{decided},{caused}]}}"#),
        r#"{"entities":[],"relations":[]}"#.to_string(),
        r#"{"sentences":[{"text":"The gate was closed.","quote":"close"}]}"#.to_string(),
        r#"{"sentences":[{"text":"A storm closed the gate.","quote":"storm"}]}"#.to_string(),
        r#"{"sentences":[{"text":"Nothing happened.","quote":"Nothing"}]}"#.to_string(),
        r#"{"sentences":[{"text":"The folder tells of a closed gate.","rests_on":["S1"]}]}"#.to_string(),
        DIGEST.to_string(),
        serde_json::json!({ "overview": "Bram Visser decided to close the north gate [e1] after the storm [e2]." })
            .to_string(),
    ] {
        stub.script_chat(ChatScript::answer(&answer));
    }
    crate::work::PAGES_AT_THE_END.with(|c| c.set(at_the_end));
    let reading = Cell::new(true);
    let early = RefCell::new(Vec::<cc_codex::Page>::new());
    let current_at_wiki = RefCell::new(Vec::new());
    let ran = app
        .extract(&entry, &routes, |s| match s {
            ExtractStep::Doing(d) => reading.set(d.step == MapStep::Reading),
            ExtractStep::WikiPlan(..) if !reading.get() => {
                for page in early.borrow().iter() {
                    let now = kept(&app, &entry, &page.path).expect("kept");
                    current_at_wiki.borrow_mut().push(now.stale.is_none());
                }
            }
            ExtractStep::WikiPage(p) if reading.get() && p.state == PageState::Written => {
                let page = kept(&app, &entry, &p.path).expect("written as told");
                early.borrow_mut().push(page);
            }
            _ => {}
        })
        .await;
    crate::work::PAGES_AT_THE_END.with(|c| c.set(false));
    let Extraction::Ran(ran) = ran.expect("ran") else {
        panic!("a chat model routes to the extractor");
    };
    assert!(!ran.stopped);
    let store = app.open_project(&entry.id).expect("store");
    let codex = cc_codex::Codex::new(&store).expect("codex");
    let run = codex
        .page(cc_codex::INDEX_PATH)
        .expect("read")
        .expect("index")
        .written_by_run;
    let pages = codex
        .list()
        .expect("list")
        .into_iter()
        .map(|p| {
            let page = codex.page(&p.path).expect("read").expect("page");
            (
                page.path,
                page.title,
                page.description,
                page.body_md.replace(&run, "RUN"),
                page.stale.is_none(),
            )
        })
        .collect();
    (pages, early.into_inner(), current_at_wiki.into_inner())
}

#[tokio::test(flavor = "current_thread")]
async fn a_documents_pages_written_as_it_is_read_leave_the_wiki_as_writing_them_at_the_end_did() {
    let (as_read, early, current_at_wiki) = gate_map(false).await;
    let (at_the_end, none, _) = gate_map(true).await;
    assert!(
        none.is_empty(),
        "the old order writes nothing while documents are read"
    );

    // Every document's two pages were written while documents were still read, in the order read.
    let paths: Vec<&str> = early.iter().map(|p| p.path.as_str()).collect();
    let id = |path: &str| cc_ingest::doc_id(path);
    assert_eq!(
        paths,
        [
            format!("documents/{}/source.md", id("a-gate.md")),
            format!("documents/{}/extraction.md", id("a-gate.md")),
            format!("documents/{}/source.md", id("b-storm.md")),
            format!("documents/{}/extraction.md", id("b-storm.md")),
            format!("documents/{}/source.md", id("c-notes.md")),
            format!("documents/{}/extraction.md", id("c-notes.md")),
        ]
    );
    // The second document read the first's decision again, so the link the first's pages were
    // written from gained its evidence: they are still current as the Wiki's step begins.
    assert_eq!(current_at_wiki, vec![true; early.len()]);
    // What the Wiki holds at the end is the same, page for page and word for word, and current.
    assert!(!as_read.is_empty());
    assert!(
        as_read.iter().all(|p| p.4),
        "every page is current: {as_read:?}"
    );
    assert_eq!(as_read, at_the_end);
    // An extraction page says at once what it says at the end; a source page gains its summary and
    // the links later documents read with it.
    for page in &early {
        let last = as_read
            .iter()
            .find(|p| p.0 == page.path)
            .expect("kept at the end");
        if page.path.ends_with("extraction.md") {
            assert_eq!(page.body_md, last.3, "{}", page.path);
        } else {
            assert!(!page.body_md.contains("Summary"), "{}", page.body_md);
            assert!(last.3.contains("Summary"), "{}", last.3);
        }
        assert_eq!(page.title, last.1);
    }
}
