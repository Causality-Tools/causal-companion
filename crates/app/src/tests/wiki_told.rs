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
    let copy = chosen.join(format!("Demo ({})", entry.id));
    let copied = || copy.join("index.md").exists();

    let plans = RefCell::new(Vec::<Vec<PagePlanned>>::new());
    let pages = RefCell::new(Vec::<PageTold>::new());
    let counted = RefCell::new(Vec::<Option<(usize, usize)>>::new());
    // What was true as each thing was told: the Wiki's calls made so far, and of the page told.
    let calls_at_plan = Cell::new(usize::MAX);
    let calls_at = RefCell::new(BTreeMap::<(String, bool), usize>::new());
    let Extraction::Ran(ran) = app
        .extract(&entry, &routes, |s| match s {
            ExtractStep::WikiPlan(plan) => {
                calls_at_plan.set(wiki_calls(&stub));
                assert!(pages.borrow().is_empty(), "the plan comes before any page");
                assert!(!copied(), "nothing is copied to the folder part way");
                plans.borrow_mut().push(plan.to_vec());
            }
            ExtractStep::WikiPage(page) => {
                assert!(!copied(), "nothing is copied to the folder part way");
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
            ExtractStep::Doing(d) if d.step == MapStep::Wiki => {
                counted.borrow_mut().push(d.counted);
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

    // The plan, once, before the first call for the Wiki: each document's two pages, the chapter's
    // digest, the wiki's pages with the front page last, then the index; each with its title, its
    // folder in the tree and whether it waits on a model.
    assert_eq!(plans.len(), 1);
    assert_eq!(calls_at_plan.get(), 0, "no call for the Wiki was made yet");
    let plan = &plans[0];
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
    // its place and counted as the map gets through them.
    assert_eq!(pages.len(), 2 * plan.len());
    for (at, (planned, told)) in plan.iter().zip(pages.chunks(2)).enumerate() {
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
                    total: plan.len(),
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
    expected.extend((0..=plan.len()).map(|n| Some((n, plan.len()))));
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
