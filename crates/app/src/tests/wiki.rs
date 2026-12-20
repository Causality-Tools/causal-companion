//! Story S053 (the Backlog's E09): a map writes the project's wiki from its rows and asks its chat model
//! for a page's overview only when the page's facts changed; an overview cites only passages the
//! model was shown; a page whose overview could not be written keeps its facts and says so; and
//! `App::wiki` writes it on demand. The chat model is a stub on this machine.

use super::*;
use crate::WikiReport;

pub(super) const MEMO: &str = r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"},{"type":"EVENT","name":"the delay","quote":"decided to delay the launch"}],"relations":[{"from":"Ada Byron","type":"DECIDED","to":"the delay","reason":"she made the call","quote":"Ada Byron decided to delay"}]}"#;
const NOTE: &str = r#"{"entities":[{"type":"EVENT","name":"the late parts","quote":"The parts arrived late"},{"type":"EVENT","name":"the delay","quote":"caused the delay"}],"relations":[{"from":"the late parts","type":"CAUSED","to":"the delay","reason":"nothing could be built without them","quote":"which caused the delay"}]}"#;
pub(super) const SUMMARY: &str =
    r#"{"sentences":[{"text":"It is about the delay.","quote":"the"}]}"#;
pub(super) const WHOLE: &str =
    r#"{"sentences":[{"text":"The folder tells of a delay.","rests_on":["S1"]}]}"#;
pub(super) const DIGEST: &str = r#"{"summary":"Ada Byron decided the delay [c1.2]."}"#;

/// The calls that asked for a page's overview, each one's body.
fn overviews_asked(stub: &StubServer) -> Vec<String> {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .filter(|b| b.contains("You write the overview at the top of one page"))
        .collect()
}

pub(super) async fn memo_project(t: &TempDir, stub: &StubServer) -> (App, ProjectEntry, PathBuf) {
    script_probe(stub);
    let folder = t.path().join("memo");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("memo.md"),
        "# Memo\n\nAda Byron decided to delay the launch.",
    )
    .expect("memo");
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
    app.new_project("Memo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    (app, entry, folder)
}

pub(super) async fn extracted(app: &App, entry: &ProjectEntry) -> ExtractionRan {
    let routes = app.routes(app.level(entry)).await.expect("routes");
    match app.extract(entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    }
}

fn page(app: &App, entry: &ProjectEntry, path: &str) -> cc_codex::Page {
    let store = app.open_project(&entry.id).expect("open");
    cc_codex::Codex::new(&store)
        .expect("codex")
        .page(path)
        .expect("read")
        .unwrap_or_else(|| panic!("no page at {path}"))
}

pub(super) const OVERVIEW: &str = r#"{"overview":"Ada Byron decided to delay the launch [e1], which nothing else here explains [e9]."}"#;

#[tokio::test(flavor = "current_thread")]
async fn a_map_writes_the_wiki_from_its_rows_and_asks_for_an_overview_only_when_a_pages_facts_changed()
 {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki").expect("temp");
    let (app, entry, folder) = memo_project(&t, &stub).await;

    // The memo is read and the wiki written: the front page, the entities, the timeline and the
    // figures, and one overview asked for, whose reply cites a passage shown and one that was not.
    for answer in [MEMO, SUMMARY, WHOLE, DIGEST, OVERVIEW] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let ran = extracted(&app, &entry).await;
    let wiki = ran.wiki.expect("wiki");
    assert_eq!(
        wiki,
        WikiReport {
            pages: 4,
            written: 1,
            citations_dropped: 1,
            ..WikiReport::default()
        }
    );
    assert_eq!(
        wiki.words(),
        "Wiki: 4 pages, with 0 entity pages and 0 theme pages. Overviews: 1 written, 0 unchanged. 1 \
         citation an overview gave to nothing it was shown was taken out."
    );
    // The model was asked from the facts on the page, each passage under its handle.
    let asked = overviews_asked(&stub);
    assert_eq!(asked.len(), 1);
    for part in [
        "PAGE: What this project knows",
        r"- Ada Byron (person): 1 link. Ada Byron -DECIDED-> the delay: she made the call [e1]",
        r"## Events with no date\n- the delay [e2] [e1]",
        r#"[e1] memo.md: \"Ada Byron decided to delay\""#,
    ] {
        assert!(asked[0].contains(part), "{part} in {}", asked[0]);
    }
    // The front page opens with the overview: the citation of the passage shown stays, with the
    // passage; the one of a passage never shown is taken out and counted on the page.
    let front = page(&app, &entry, "overview.md");
    assert_eq!(front.stale, None);
    assert!(front.written_by_run.starts_with("map-"));
    assert!(
        front.body_md.contains(
            "## Overview\n\n\
             Ada Byron decided to delay the launch [e1], which nothing else here explains.\n\n\
             - Written by: qwen3.8:27b, from the facts on this page.\n\
             - 1 citation it gave is to nothing it was shown and was taken out.\n\
             - [e1] memo.md, characters 8–34: \"Ada Byron decided to delay\"\n\n\
             - The map holds 2 things and 1 link, from 1 document.\n"
        ),
        "{}",
        front.body_md
    );
    assert!(!front.body_md.contains("e9"));
    // The facts beside it are the map's rows.
    assert!(
        page(&app, &entry, "timeline.md")
            .body_md
            .contains("## Undated\n\n- the delay. Source: memo.md.\n")
    );
    assert!(
        page(&app, &entry, "entities/index.md")
            .body_md
            .contains("- Ada Byron (person): 1 link.\n")
    );
    assert!(
        page(&app, &entry, "figures.md")
            .body_md
            .contains("The map holds no figure.\n")
    );
    // The Wiki's index was built after the wiki, lists its pages and is current.
    let index = page(&app, &entry, "index.md");
    assert_eq!(index.stale, None);
    assert!(
        index
            .body_md
            .contains("- `overview.md`: What this project knows. The front page: ")
    );

    // Mapped again with nothing changed: the page's facts are as they were, so no model is asked.
    let again = extracted(&app, &entry).await.wiki.expect("wiki");
    assert_eq!(
        again,
        WikiReport {
            pages: 4,
            unchanged: 1,
            citations_dropped: 1,
            ..WikiReport::default()
        }
    );
    assert_eq!(overviews_asked(&stub).len(), 1);
    assert!(
        page(&app, &entry, "overview.md")
            .body_md
            .contains("Ada Byron decided to delay the launch [e1]")
    );

    // A new file adds a cause of the delay, so the front page's facts change; the model's reply
    // holds no overview, asked twice. The page keeps its facts, the new link among them, and says
    // its overview is not written and why; the map says so too and goes on to its index.
    std::fs::write(
        folder.join("note.md"),
        "# Note\n\nThe parts arrived late, which caused the delay.",
    )
    .expect("note");
    app.map(&entry, |_| {}).expect("mapped");
    let blank = r#"{"overview":"  "}"#;
    for answer in [NOTE, SUMMARY, WHOLE, DIGEST, blank, blank] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let failed = extracted(&app, &entry).await;
    assert_eq!(failed.report.edges_added, 1);
    let wiki = failed.wiki.expect("wiki");
    let why = "The model qwen3.8:27b twice gave an answer that does not fit what was asked \
               (`overview` should be at least 40 characters long).";
    assert_eq!(
        wiki,
        WikiReport {
            pages: 4,
            failed: vec![("overview.md".into(), why.into())],
            ..WikiReport::default()
        }
    );
    assert_eq!(
        wiki.words(),
        format!(
            "Wiki: 4 pages, with 0 entity pages and 0 theme pages. Overviews: 0 written, 0 unchanged, 1 \
             not written. The overview of overview.md was not written: {why} Its page keeps its \
             facts, and it is asked for again next time."
        )
    );
    let front = page(&app, &entry, "overview.md");
    assert_eq!(front.stale, None);
    assert!(
        front.body_md.contains(&format!(
            "## Overview\n\nThe overview is not written: {why} The facts below are whole. It is \
             asked for again when the wiki is next written.\n\n\
             - The map holds 3 things and 2 links, from 2 documents.\n"
        )),
        "{}",
        front.body_md
    );
    assert!(front.body_md.contains(
        "## What led to what\n\n- the late parts -CAUSED-> the delay: nothing could be built \
         without them. Source: note.md.\n"
    ));
    assert!(
        !front
            .body_md
            .contains("Ada Byron decided to delay the launch [e1]")
    );
    assert_eq!(page(&app, &entry, "index.md").stale, None);

    // Written on demand, the overview is asked for again and the page has it; the run is the
    // wiki's own, and a second time nothing is asked.
    stub.script_chat(ChatScript::answer(
        r#"{"overview":"The parts arrived late, which caused the delay [e3] that Ada Byron decided [e1]."}"#,
    ));
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let on_demand = app.wiki(&entry, &routes, &|| false).await.expect("wiki");
    assert_eq!(
        on_demand,
        WikiReport {
            pages: 4,
            written: 1,
            ..WikiReport::default()
        }
    );
    let front = page(&app, &entry, "overview.md");
    assert!(front.written_by_run.starts_with("wiki-"));
    assert!(
        front
            .body_md
            .contains("## Overview\n\nThe parts arrived late, which caused the delay [e3] that Ada Byron decided [e1].\n"),
        "{}",
        front.body_md
    );
    let asked = overviews_asked(&stub).len();
    let once_more = app.wiki(&entry, &routes, &|| false).await.expect("wiki");
    assert_eq!((once_more.written, once_more.unchanged), (0, 1));
    assert_eq!(overviews_asked(&stub).len(), asked);
}

#[tokio::test(flavor = "current_thread")]
async fn an_overview_waits_when_the_budget_or_a_stop_comes_first_and_its_page_says_so() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-waits").expect("temp");
    let (app, entry, _folder) = memo_project(&t, &stub).await;
    let store = app.open_project(&entry.id).expect("store");
    // Room to start the memo, which carries the month past its budget.
    crate::set_budget(&store, 5).expect("set");
    drop(store);
    for answer in [MEMO, SUMMARY] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let Extraction::Ran(own) = app
        .extract_on_its_own(&entry, &routes, |_| {}, &|| false)
        .await
        .expect("ran")
    else {
        panic!("a chat model routes to the extractor");
    };
    // The wiki's facts are written; its overview is asked of no model and waits.
    let wiki = own.wiki.expect("wiki");
    assert_eq!(
        wiki,
        WikiReport {
            pages: 4,
            waiting: 1,
            ..WikiReport::default()
        }
    );
    assert_eq!(
        wiki.words(),
        "Wiki: 4 pages, with 0 entity pages and 0 theme pages. Overviews: 0 written, 0 unchanged, 1 \
         waiting."
    );
    assert!(overviews_asked(&stub).is_empty());
    let front = page(&app, &entry, "overview.md").body_md;
    assert!(
        front.contains(
            "The overview is not written: the month's budget for maps the app starts on its own \
             was reached first. The facts below are whole."
        ),
        "{front}"
    );
    assert!(front.contains("## Key entities\n\n- Ada Byron (person): 1 link."));

    // Asked for on demand and stopped before its call, it still waits, and says why.
    let stopped = app.wiki(&entry, &routes, &|| true).await.expect("wiki");
    assert_eq!((stopped.pages, stopped.waiting), (4, 1));
    assert!(overviews_asked(&stub).is_empty());
    assert!(
        page(&app, &entry, "overview.md")
            .body_md
            .contains("The overview is not written: the run was stopped first. The facts below")
    );
}

/// A project read otherwise than it is set, as an eval's arm reads it, is put back afterwards: no
/// wiki is written from that reading.
#[tokio::test(flavor = "current_thread")]
async fn a_reading_that_is_put_back_afterwards_writes_no_wiki() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-otherwise").expect("temp");
    let (app, entry, _folder) = memo_project(&t, &stub).await;
    // Read in two passes this once: things first, then the links between them.
    stub.script_chat(ChatScript::answer(
        r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"},{"type":"EVENT","name":"the delay","quote":"decided to delay the launch"}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"relations":[{"from":"Ada Byron","type":"DECIDED","to":"the delay","reason":"she made the call","quote":"Ada Byron decided to delay"}]}"#,
    ));
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let Extraction::Ran(ran) = app
        .extract_as(&entry, &routes, cc_extract::Passes::Two, |_| {})
        .await
        .expect("ran")
    else {
        panic!("a chat model routes to the extractor");
    };
    assert_eq!(ran.report.edges_added, 1, "the reading found its link");
    assert_eq!(ran.wiki, None);
    assert!(overviews_asked(&stub).is_empty());
    let store = app.open_project(&entry.id).expect("open");
    assert_eq!(
        cc_codex::Codex::new(&store)
            .expect("codex")
            .page("overview.md")
            .expect("read"),
        None
    );
}

/// S331: the overviews a map owes are asked side by side, within the host's slots.
#[tokio::test(flavor = "current_thread")]
async fn the_overviews_owed_are_asked_side_by_side() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-wiki-at-once").expect("temp");
    let (app, entry, folder) = memo_project(&t, &stub).await;
    std::fs::write(
        folder.join("memo.md"),
        "# Memo\n\nAda Byron decided to delay the launch. Ada Byron approved the budget. Ada Byron cancelled the trial.",
    )
    .expect("memo");
    app.map(&entry, |_| {}).expect("mapped");
    app.person()
        .db()
        .exec(
            "UPDATE model_measure SET abilities = json_set(abilities, '$.parallel_slots', 4)",
            &[],
        )
        .expect("slots");
    // Ada Byron has three links, so she has a page of her own, with its own overview.
    let memo = r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"},{"type":"EVENT","name":"the delay","quote":"decided to delay the launch"},{"type":"EVENT","name":"the budget","quote":"approved the budget"},{"type":"EVENT","name":"the trial","quote":"cancelled the trial"}],"relations":[{"from":"Ada Byron","type":"DECIDED","to":"the delay","reason":"she made the call","quote":"Ada Byron decided to delay"},{"from":"Ada Byron","type":"DECIDED","to":"the budget","reason":"she approved it","quote":"Ada Byron approved the budget"},{"from":"Ada Byron","type":"DECIDED","to":"the trial","reason":"she cancelled it","quote":"Ada Byron cancelled the trial"}]}"#;
    for answer in [memo, SUMMARY, WHOLE, DIGEST] {
        stub.script_chat(ChatScript::answer(answer));
    }
    for _ in 0..2 {
        stub.script_chat(ChatScript::answer(OVERVIEW).delayed(80));
    }
    let ran = extracted(&app, &entry).await;
    let wiki = ran.wiki.expect("wiki");
    assert_eq!((wiki.entity_pages, wiki.written), (1, 2), "{wiki:?}");
    assert_eq!(overviews_asked(&stub).len(), 2);
    assert_eq!(stub.max_in_flight(), 2, "both overviews at once");
}
