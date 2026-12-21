//! Story S298: the Wiki is written page by page, and the window is told which, on the map's own
//! channel (the Backlog's E10, ADR 0116): the plan before the first call for the Wiki,
//! laid out as the Wiki's tree will stand, then each page as it is being written and written.

use super::*;
use crate::testing::{EXTRACTED, NOTHING_EXTRACTED, script_probe};
use cc_ipc::{MapFrame, MapStep, WikiPageState, WikiPlanFolder};
use std::time::{Duration, Instant};

/// Each folder of a tree or a plan as its name and its pages' paths and titles, in order.
type Folders = Vec<(String, Vec<(String, String)>)>;

fn tree_folders(tree: &CodexTree) -> Folders {
    tree.folders
        .iter()
        .map(|f| {
            let mut pages = Vec::new();
            for p in &f.pages {
                pages.push((p.path.clone(), p.title.clone()));
                // A document's other pages are under it (S439): named there, as the plan does, in full.
                pages.extend(
                    p.pages
                        .iter()
                        .map(|u| (u.path.clone(), format!("{} of {}", u.title, p.title))),
                );
            }
            (f.name.clone(), pages)
        })
        .collect()
}

/// Every page of the tree, those under another among them.
fn every_page(tree: &CodexTree) -> impl Iterator<Item = &cc_ipc::CodexEntryView> {
    tree.folders
        .iter()
        .flat_map(|f| &f.pages)
        .flat_map(|p| std::iter::once(p).chain(&p.pages))
}

fn plan_folders(plan: &[WikiPlanFolder]) -> Folders {
    plan.iter()
        .map(|f| {
            (
                f.name.clone(),
                f.pages
                    .iter()
                    .map(|p| (p.path.clone(), p.title.clone()))
                    .collect(),
            )
        })
        .collect()
}

/// A first map of the demo, the front page's overview held at the model: the plan is handed over as
/// the tree will stand; while the overview is on its way the tree, read as a view reads it, holds
/// every page written so far, none out of date, and no front page yet; at the end the tree is the
/// plan.
#[tokio::test(flavor = "multi_thread")]
async fn the_window_is_told_the_wikis_plan_as_its_tree_will_stand_and_each_page_as_it_is_written() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("told-wiki").expect("temp");
    let core = crate::testing::core(&t);
    script_probe(&stub);
    add_host(&core, stub.url(), false, None)
        .await
        .expect("host added");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED));
    }
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"The director decided the new opening date [c1.2]."}"#,
    ));
    // The front page's overview is two seconds in coming.
    stub.script_chat(
        ChatScript::answer(
            r#"{"overview":"The director decided the new opening date of the exhibition [e1]."}"#,
        )
        .delayed(2_000),
    );
    let told: Arc<Mutex<Vec<MapFrame>>> = Default::default();
    let job = {
        let (core, id, sink) = (core.clone(), p.id.clone(), told.clone());
        tokio::spawn(async move {
            map_project_told(
                &core,
                7,
                id,
                Arc::new(AtomicBool::new(false)),
                |_| true,
                move |f| {
                    sink.lock().expect("told").push(f);
                    true
                },
            )
            .await
        })
    };
    let asking_for_the_front_page = |f: &MapFrame| matches!(f, MapFrame::WikiPage { path, state: WikiPageState::Writing, .. } if path == "overview.md");
    let deadline = Instant::now() + Duration::from_secs(60);
    while !told
        .lock()
        .expect("told")
        .iter()
        .any(asking_for_the_front_page)
    {
        assert!(
            Instant::now() < deadline,
            "the front page was not begun in a minute"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // While that overview is on its way: every page written so far is in the tree, none of them
    // out of date, and the front page and the index are still to come.
    let now = codex_tree(&core, p.id.clone()).await.expect("tree");
    assert!(!job.is_finished(), "the map is still running");
    let so_far: Vec<String> = told
        .lock()
        .expect("told")
        .iter()
        .filter_map(|f| match f {
            MapFrame::WikiPage {
                path,
                state: WikiPageState::Written,
                ..
            } => Some(path.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(so_far.len(), 30, "{so_far:?}");
    let mut shown: Vec<&str> = every_page(&now).map(|p| p.path.as_str()).collect();
    let mut written: Vec<&str> = so_far.iter().map(String::as_str).collect();
    shown.sort_unstable();
    written.sort_unstable();
    assert_eq!(shown, written);
    assert!(
        every_page(&now).all(|p| !p.stale),
        "a page written while the map runs is not out of date"
    );
    assert_eq!(now.front, None);

    let last = job.await.expect("joined").expect("mapped");
    assert!(matches!(last, JobFrame::Finished { .. }), "{last:?}");
    let told = told.lock().expect("told").clone();

    // The plan: before any page, grown as each document is read (S300) and told whole at the
    // Wiki's step, in the folders of the Wiki's tree with the front page leading the pages at its
    // top, each page numbered in the order of writing.
    let plans: Vec<&MapFrame> = told
        .iter()
        .filter(|f| matches!(f, MapFrame::WikiPlan { .. }))
        .collect();
    assert_eq!(plans.len(), 14);
    let totals: Vec<(u32, bool)> = plans
        .iter()
        .map(|f| match f {
            MapFrame::WikiPlan { total, growing, .. } => (*total, *growing),
            _ => unreachable!(),
        })
        .collect();
    // Growing while the documents are read, so the window never reads 26 of 26 as a finished
    // Wiki; whole once the Wiki's step tells it.
    assert_eq!(
        totals,
        (1..=13)
            .map(|n| (2 * n, true))
            .chain([(32, false)])
            .collect::<Vec<_>>()
    );
    // The documents' pages as they are read: each document's pair joins the end of the folder.
    let MapFrame::WikiPlan { folders: early, .. } = plans[2] else {
        unreachable!()
    };
    let numbers: Vec<u32> = early[0].pages.iter().map(|p| p.number).collect();
    assert_eq!(early[0].name, "documents");
    assert_eq!(numbers, [1, 2, 3, 4, 5, 6], "in the order of writing");
    let reading_ends = told
        .iter()
        .position(|f| {
            matches!(
                f,
                MapFrame::Doing {
                    step: MapStep::Summarising | MapStep::Joining | MapStep::Wiki,
                    ..
                }
            )
        })
        .unwrap_or(told.len());
    let first_plan = told
        .iter()
        .position(|f| matches!(f, MapFrame::WikiPlan { .. }))
        .expect("a plan");
    assert!(
        first_plan < reading_ends,
        "the plan is told while documents are read"
    );
    let first_page = told
        .iter()
        .position(|f| matches!(f, MapFrame::WikiPage { .. }))
        .expect("pages were told");
    assert!(matches!(
        told[first_page - 1],
        MapFrame::WikiPlan { .. } | MapFrame::Doing { .. }
    ));
    assert!(
        told[..first_page]
            .iter()
            .any(|f| matches!(f, MapFrame::WikiPlan { .. }))
    );
    let MapFrame::WikiPlan { folders, total, .. } = plans[plans.len() - 1] else {
        unreachable!()
    };
    assert_eq!(*total, 32);
    assert_eq!(
        folders.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
        ["Pages", "chapters", "documents", "entities"]
    );
    assert_eq!(
        serde_json::to_value(&folders[0]).expect("json"),
        serde_json::json!({"name": "Pages", "pages": [
            {"path": "overview.md", "title": "What this project knows", "number": 31, "waits": true},
            {"path": "figures.md", "title": "Figures", "number": 29, "waits": false},
            {"path": "index.md", "title": "Case index", "number": 32, "waits": false},
            {"path": "timeline.md", "title": "Timeline", "number": 30, "waits": false},
        ]})
    );
    assert_eq!(
        (folders[1].pages[0].number, folders[1].pages[0].waits),
        (27, true),
        "the chapter's digest waits on a model"
    );
    let mut numbers: Vec<u32> = folders
        .iter()
        .flat_map(|f| &f.pages)
        .map(|p| p.number)
        .collect();
    numbers.sort_unstable();
    assert_eq!(numbers, (1..=32).collect::<Vec<_>>());

    // Each page, word for word as the window is handed it: being written, then written.
    let front: Vec<serde_json::Value> = told
        .iter()
        .filter(|f| matches!(f, MapFrame::WikiPage { path, .. } if path == "overview.md"))
        .map(|f| serde_json::to_value(f).expect("json"))
        .collect();
    assert_eq!(
        front,
        [
            serde_json::json!({"kind": "wikiPage", "path": "overview.md", "title": "What this project knows",
                "state": "writing", "number": 31, "done": 30, "written": 30, "total": 32}),
            serde_json::json!({"kind": "wikiPage", "path": "overview.md", "title": "What this project knows",
                "state": "written", "number": 31, "done": 31, "written": 31, "total": 32}),
        ]
    );

    // The finished tree is the plan: every page in the folder the plan said. The documents' pages
    // are in the plan in the order they were read, and in the tree by the documents' names, each
    // document's source page before its extraction page.
    let tree = codex_tree(&core, p.id.clone()).await.expect("tree");
    let by_path = |mut f: Folders| {
        for (_, pages) in &mut f {
            pages.sort();
        }
        f
    };
    assert_eq!(by_path(tree_folders(&tree)), by_path(plan_folders(folders)));
    let docs = tree_folders(&tree)
        .into_iter()
        .find(|(name, _)| name == "documents")
        .expect("documents")
        .1;
    let named: Vec<&str> = docs
        .iter()
        .filter(|(path, _)| path.ends_with("/source.md"))
        .map(|(_, title)| title.as_str())
        .collect();
    let mut sorted = named.clone();
    sorted.sort_by_key(|t| t.to_lowercase());
    assert_eq!(named, sorted, "the documents by name");
    for pair in docs.chunks(2) {
        assert!(pair[0].0.ends_with("/source.md"), "{pair:?}");
        assert!(pair[1].1.starts_with("Extraction of "), "{pair:?}");
    }
    assert_eq!(tree.front.as_deref(), Some("overview.md"));
    assert!(tree.folders.iter().flat_map(|f| &f.pages).all(|p| !p.stale));
}

/// A map of a project that is not there is refused, and nothing of the Wiki is told.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_of_a_project_that_is_not_there_tells_no_plan() {
    let t = TempDir::new("told-wiki-refused").expect("temp");
    let core = crate::testing::core(&t);
    let told: Arc<Mutex<Vec<MapFrame>>> = Default::default();
    let sink = told.clone();
    let refused = map_project_told(
        &core,
        1,
        "no-such-project".into(),
        Arc::new(AtomicBool::new(false)),
        |_| true,
        move |f| {
            sink.lock().expect("told").push(f);
            true
        },
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(told.lock().expect("told").is_empty());
}

/// Stop pressed while the Wiki is written (S297): every document is read, so the old end said the
/// map was built. It ends stopped, saying how many of the Wiki's pages are written, and the last
/// page told counts the pages written apart from those the map is through with.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_stopped_while_the_wiki_is_written_ends_stopped_and_says_what_is_written() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("told-wiki-stopped").expect("temp");
    let core = crate::testing::core(&t);
    script_probe(&stub);
    add_host(&core, stub.url(), false, None)
        .await
        .expect("host added");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED));
    }
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"The director decided the new opening date [c1.2]."}"#,
    ));
    let told: Arc<Mutex<Vec<MapFrame>>> = Default::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let (sink, flag) = (told.clone(), cancel.clone());
    let last = map_project_told(
        &core,
        7,
        p.id.clone(),
        cancel,
        |_| true,
        move |f| {
            // Stop is pressed as the chapter's digest is written.
            if matches!(&f, MapFrame::WikiPage { path, state: WikiPageState::Written, .. } if path == "chapters/c1.md")
            {
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            sink.lock().expect("told").push(f);
            true
        },
    )
    .await
    .expect("ended");
    let told = told.lock().expect("told");
    let Some(MapFrame::WikiPage {
        done,
        written,
        total,
        ..
    }) = told
        .iter()
        .rev()
        .find(|f| matches!(f, MapFrame::WikiPage { .. }))
    else {
        panic!("no page was told");
    };
    assert_eq!((done, written), (total, &(total - 1)));
    match last {
        cc_ipc::JobFrame::Stopped { words, .. } => assert_eq!(
            words.as_deref(),
            Some(
                format!(
                    "Stopped while the Wiki was being written: {written} of {total} pages are written. Every document was read and the graph is kept; update the map to write the rest."
                )
                .as_str()
            )
        ),
        other => panic!("the map did not end stopped: {other:?}"),
    }
}
