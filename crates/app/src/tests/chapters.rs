//! Story S052 (the Backlog's E09): a map brings its links and events into chapters, lists them in the case
//! index, and writes a chapter's digest only when the chapter's text changed; a digest that could not
//! be written, or that the month's budget kept from its call, is served stale until a later map
//! writes it. The chat model is a stub on this machine.

use super::*;
use crate::{ChapterReport, set_budget};

const MEMO: &str = r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"},{"type":"EVENT","name":"the delay","quote":"decided to delay the launch"}],"relations":[{"from":"Ada Byron","type":"DECIDED","to":"the delay","reason":"she made the call","quote":"Ada Byron decided to delay"}]}"#;
const NOTE: &str = r#"{"entities":[{"type":"EVENT","name":"the late parts","quote":"The parts arrived late"},{"type":"EVENT","name":"the delay","quote":"caused the delay"}],"relations":[{"from":"the late parts","type":"CAUSED","to":"the delay","reason":"nothing could be built without them","quote":"which caused the delay"}]}"#;
/// A document's summary and the whole project's, which a map asks for before the digests.
const SUMMARY: &str = r#"{"sentences":[{"text":"It is about the delay.","quote":"the"}]}"#;
const WHOLE: &str = r#"{"sentences":[{"text":"The folder tells of a delay.","rests_on":["S1"]}]}"#;
const STALE: &str = "Its chapter has changed since this digest was written.";

/// The calls that asked for a chapter's digest, each one's body.
fn digests_asked(stub: &StubServer) -> Vec<String> {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .filter(|b| b.contains("You write the digest of one chapter"))
        .collect()
}

async fn memo_project(t: &TempDir, stub: &StubServer) -> (App, ProjectEntry, PathBuf) {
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

async fn extracted(app: &App, entry: &ProjectEntry) -> ExtractionRan {
    let routes = app.routes(app.level(entry)).await.expect("routes");
    match app.extract(entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    }
}

fn digest_page(app: &App, entry: &ProjectEntry) -> cc_codex::Page {
    let store = app.open_project(&entry.id).expect("open");
    cc_codex::Codex::new(&store)
        .expect("codex")
        .page("chapters/c1.md")
        .expect("read")
        .expect("the chapter's digest")
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_places_its_links_in_chapters_and_writes_a_digest_only_when_a_chapters_text_changed()
{
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-chapters").expect("temp");
    let (app, entry, folder) = memo_project(&t, &stub).await;

    // The memo is read, its link and its event are placed, and the chapter's digest is written.
    for answer in [MEMO, SUMMARY, WHOLE] {
        stub.script_chat(ChatScript::answer(answer));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"Ada Byron decided the delay [c1.2]. Nothing else is here [c4.1]."}"#,
    ));
    let ran = extracted(&app, &entry).await;
    assert_eq!(ran.report.edges_added, 1);
    let chapters = ran.chapters.expect("chapters");
    assert_eq!(
        chapters,
        ChapterReport {
            chapters: 1,
            placed: 2,
            written: 1,
            handles_dropped: 1,
            ..ChapterReport::default()
        }
    );
    assert_eq!(
        chapters.words(),
        "Chapters: 1, 2 links and events newly placed. Digests: 1 written, 0 unchanged. 1 handle a \
         digest named is not in its chapter and was taken out."
    );
    // The model was given the chapter's text: each line under its handle, the link with its reason
    // and the passage it quotes.
    let asked = digests_asked(&stub);
    assert_eq!(asked.len(), 1);
    for part in [
        r#"{\"id\":\"c1.1\",\"event\":\"the delay\""#,
        r#"\"reason\":\"she made the call\""#,
        r#"\"quote\":\"Ada Byron decided to delay\""#,
    ] {
        assert!(asked[0].contains(part), "{part} in {}", asked[0]);
    }
    let page = digest_page(&app, &entry);
    assert_eq!(page.stale, None);
    assert!(
        page.body_md.contains(
            "- Written by: qwen3.8:27b.\n\n## Digest\n\nAda Byron decided the delay [c1.2]. Nothing \
             else is here.\n"
        ),
        "{}",
        page.body_md
    );
    // The Wiki's index lists the chapter with its size, and the digest among its pages; it was built
    // after the digest, so it is current.
    let store = app.open_project(&entry.id).expect("open");
    let index = cc_codex::Codex::new(&store)
        .expect("codex")
        .page("index.md")
        .expect("read")
        .expect("index");
    assert_eq!(index.stale, None);
    assert!(
        index.body_md.contains("### Chapters\n\n- `c1` the delay: "),
        "{}",
        index.body_md
    );
    assert!(index.body_md.contains("1 link and 1 event; "));
    assert!(index.body_md.contains(
        "- `chapters/c1.md`: Chapter 1: the delay. Ada Byron decided the delay [c1.2].\n"
    ));
    drop(store);

    // Mapped again with nothing changed: the chapter's text is as it was, so no model is asked.
    let again = extracted(&app, &entry).await;
    assert_eq!(
        again.chapters.expect("chapters"),
        ChapterReport {
            chapters: 1,
            unchanged: 1,
            ..ChapterReport::default()
        }
    );
    assert_eq!(digests_asked(&stub).len(), 1);

    // A new file adds a cause of the delay: it joins the delay's chapter, whose text changes, but
    // the model's reply holds no digest, asked twice. The page is served stale, and the map says so.
    std::fs::write(
        folder.join("note.md"),
        "# Note\n\nThe parts arrived late, which caused the delay.",
    )
    .expect("note");
    app.map(&entry, |_| {}).expect("mapped");
    let blank = r#"{"summary":"  "}"#;
    for answer in [NOTE, SUMMARY, WHOLE, blank, blank] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let failed = extracted(&app, &entry).await;
    assert_eq!(failed.report.edges_added, 1);
    let chapters = failed.chapters.expect("chapters");
    assert_eq!(
        (chapters.chapters, chapters.placed, chapters.written),
        (1, 2, 0)
    );
    assert_eq!(
        chapters.words(),
        "Chapters: 1, 2 links and events newly placed. Digests: 0 written, 0 unchanged, 1 not \
         written. Chapter 1's digest was not written: The model qwen3.8:27b twice gave an answer \
         that does not fit what was asked (`summary` should be at least 20 characters long). It is \
         tried again next time."
    );
    let page = digest_page(&app, &entry);
    assert_eq!(page.stale.as_deref(), Some(STALE));
    assert!(page.body_md.contains("Ada Byron decided the delay [c1.2]."));

    // The next map writes it, from the chapter as it now is, and it is current again.
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"The late parts caused the delay [c1.4], which Ada Byron decided [c1.2]."}"#,
    ));
    let rewritten = extracted(&app, &entry).await;
    assert_eq!(
        rewritten.chapters.expect("chapters"),
        ChapterReport {
            chapters: 1,
            written: 1,
            ..ChapterReport::default()
        }
    );
    let asked = digests_asked(&stub);
    assert_eq!(
        asked.len(),
        4,
        "the first, the reply that did not fit asked twice, and this"
    );
    assert!(asked[3].contains(r#"\"reason\":\"nothing could be built without them\""#));
    let page = digest_page(&app, &entry);
    assert_eq!(page.stale, None);
    assert!(
        page.body_md
            .contains("The late parts caused the delay [c1.4], which Ada Byron decided [c1.2].")
    );
    // What was placed first kept its handle: the link the first digest named is still c1.2.
    let store = app.open_project(&entry.id).expect("open");
    let texts = Graph::new(&store)
        .expect("graph")
        .chapter_texts(&[])
        .expect("texts");
    assert_eq!(
        texts[0].handles.get("c1.2").map(String::as_str),
        Some("e:PERSON:ada byron|DECIDED|EVENT:the delay")
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_digest_waits_once_a_map_started_on_its_own_has_reached_the_months_budget() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-chapters-budget").expect("temp");
    let (app, entry, _folder) = memo_project(&t, &stub).await;
    let store = app.open_project(&entry.id).expect("store");
    // Room to start the memo, which carries the month past its budget.
    set_budget(&store, 5).expect("set");
    drop(store);
    // The memo is read and, as it was started, summarised.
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
    assert_eq!(own.report.edges_added, 1);
    // The chapter is there, listed in the index; its digest is asked of no model and waits.
    let chapters = own.chapters.expect("chapters");
    assert_eq!(
        chapters,
        ChapterReport {
            chapters: 1,
            placed: 2,
            waiting: 1,
            ..ChapterReport::default()
        }
    );
    assert_eq!(
        chapters.words(),
        "Chapters: 1, 2 links and events newly placed. Digests: 0 written, 0 unchanged, 1 waiting \
         for a later map."
    );
    assert!(digests_asked(&stub).is_empty());

    // A map the person starts writes it, after the folder's summary.
    for answer in [
        WHOLE,
        r#"{"summary":"Ada Byron decided the delay [c1.2]."}"#,
    ] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let asked = extracted(&app, &entry).await;
    assert_eq!(asked.chapters.expect("chapters").written, 1);
    assert_eq!(digests_asked(&stub).len(), 1);
    assert_eq!(digest_page(&app, &entry).stale, None);
}

/// Every place given in the project's chapters, as (member, chapter, number, gone), and how many
/// chapters there are.
fn places(app: &App, entry: &ProjectEntry) -> (Vec<(String, i64, i64, bool)>, i64) {
    let store = app.open_project(&entry.id).expect("open");
    let members = store
        .db()
        .rows(
            "SELECT member, chapter, ord, gone FROM chapter_member ORDER BY chapter, ord",
            &[],
        )
        .expect("members")
        .iter()
        .map(|r| {
            (
                r.text(0).expect("member").to_string(),
                r.int(1).expect("chapter"),
                r.int(2).expect("ord"),
                r.bool(3).expect("gone"),
            )
        })
        .collect();
    let chapters = store
        .db()
        .rows("SELECT count(*) FROM chapter", &[])
        .expect("chapters")[0]
        .int(0)
        .expect("count");
    (members, chapters)
}

/// A project read otherwise than it is set, as an eval's arm reads it, is put back afterwards: the
/// reading places nothing in the chapters, no digest is written from it, and nothing of it is left
/// once the project is read as set again.
#[tokio::test(flavor = "current_thread")]
async fn a_reading_that_is_put_back_afterwards_leaves_the_chapters_as_they_were() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-chapters-otherwise").expect("temp");
    let (app, entry, _folder) = memo_project(&t, &stub).await;
    for answer in [
        MEMO,
        SUMMARY,
        WHOLE,
        r#"{"summary":"Ada Byron decided the delay [c1.2]."}"#,
    ] {
        stub.script_chat(ChatScript::answer(answer));
    }
    assert_eq!(
        extracted(&app, &entry)
            .await
            .chapters
            .expect("chapters")
            .written,
        1
    );

    let before = places(&app, &entry);
    assert_eq!((before.0.len(), before.1), (2, 1));

    // Read in two passes this once, the second finding another link between the same two.
    stub.script_chat(ChatScript::answer(
        r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"},{"type":"EVENT","name":"the delay","quote":"decided to delay the launch"}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"relations":[{"from":"Ada Byron","type":"PARTICIPATED_IN","to":"the delay","reason":"she was in the room","quote":"Ada Byron decided to delay"}]}"#,
    ));
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let Extraction::Ran(otherwise) = app
        .extract_as(&entry, &routes, Passes::Two, |_| {})
        .await
        .expect("read in two")
    else {
        panic!("a chat model routes to the extractor");
    };
    assert_eq!(
        otherwise.report.edges_added, 1,
        "the reading found its link"
    );
    // The chapters are left alone: the link only this reading holds is given no place, so no number
    // is spent on it and no chapter is opened for it.
    assert_eq!(otherwise.chapters, None);
    assert_eq!(places(&app, &entry), before);
    assert_eq!(digests_asked(&stub).len(), 1, "no digest is asked for");
    // The digest is judged against the map as it now is, so it is served stale meanwhile.
    assert_eq!(digest_page(&app, &entry).stale.as_deref(), Some(STALE));

    // Read as it is set again, from the saved replies: the link placed first is back under its
    // handle, the chapter's text is what the digest was written from, and no model is asked.
    let back = extracted(&app, &entry).await;
    assert_eq!(
        back.chapters.expect("chapters"),
        ChapterReport {
            chapters: 1,
            unchanged: 1,
            ..ChapterReport::default()
        }
    );
    assert_eq!(digests_asked(&stub).len(), 1);
    assert_eq!(digest_page(&app, &entry).stale, None);
    // Nothing of the other reading is left: no place marked gone, no number spent, no chapter more.
    assert_eq!(places(&app, &entry), before);
}

/// A reply can fit the schema, which counts characters, and still hold no digest: spaces alone, or
/// only handles the chapter does not hold, which are taken out. It is held to the same rule as a
/// reply too short: asked once more, counted as not written, and never kept among the saved replies,
/// so the map still reaches its end and the next one asks afresh.
#[tokio::test(flavor = "current_thread")]
async fn a_reply_that_fits_the_schema_and_holds_no_digest_is_counted_and_asked_afresh_next_time() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-chapters-no-digest").expect("temp");
    let (app, entry, _folder) = memo_project(&t, &stub).await;
    let strays = r#"{"summary":"[c9.1] [c9.2] [c9.3] [c9.4]"}"#;
    let spaces = r#"{"summary":"                              "}"#;
    for answer in [MEMO, SUMMARY, WHOLE, strays, spaces] {
        stub.script_chat(ChatScript::answer(answer));
    }
    let ran = extracted(&app, &entry).await;
    let chapters = ran.chapters.expect("chapters");
    assert_eq!(
        (chapters.chapters, chapters.placed, chapters.written),
        (1, 2, 0)
    );
    assert_eq!(
        chapters.words(),
        "Chapters: 1, 2 links and events newly placed. Digests: 0 written, 0 unchanged, 1 not \
         written. Chapter 1's digest was not written: The model qwen3.8:27b twice gave an answer \
         that does not fit what was asked (`summary` should say in plain sentences what the chapter \
         holds, naming only handles the chapter gives). It is tried again next time."
    );
    // The second ask told the model what was wrong with the first.
    let asked = digests_asked(&stub);
    assert_eq!(asked.len(), 2);
    assert!(
        asked[1].contains("naming only handles the chapter gives"),
        "{}",
        asked[1]
    );
    // The map reached its end: the index is written and lists the chapter, which has no digest yet.
    let store = app.open_project(&entry.id).expect("open");
    let codex = cc_codex::Codex::new(&store).expect("codex");
    let index = codex.page("index.md").expect("read").expect("index");
    assert!(
        index.body_md.contains("### Chapters\n\n- `c1` the delay: "),
        "{}",
        index.body_md
    );
    assert!(codex.page("chapters/c1.md").expect("read").is_none());
    drop(store);

    // Neither reply was kept: the next map asks the model again, and writes what it gives.
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"Ada Byron decided the delay [c1.2]."}"#,
    ));
    let next = extracted(&app, &entry).await;
    assert_eq!(
        next.chapters.expect("chapters"),
        ChapterReport {
            chapters: 1,
            written: 1,
            ..ChapterReport::default()
        }
    );
    assert_eq!(digests_asked(&stub).len(), 3, "asked afresh, not replayed");
    assert_eq!(digest_page(&app, &entry).stale, None);
}

/// Sentences that leave nothing to write, should a call ever hand them on, are a digest not written:
/// the chapter stays owed and the others are still written.
#[tokio::test(flavor = "current_thread")]
async fn sentences_that_leave_nothing_to_write_are_counted_not_fatal() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-chapters-nothing").expect("temp");
    let (app, entry, _folder) = memo_project(&t, &stub).await;
    let store = app.open_project(&entry.id).expect("open");
    Graph::new(&store)
        .expect("graph")
        .add_node(cc_graph::NewNode::new("EVENT", "The delay").occurred_at("2026-03-01"))
        .expect("event");
    let codex = cc_codex::Codex::new(&store).expect("codex");
    // A call that does not hold its reply to the further check.
    let call = async |_: &str, _: &str, _: &serde_json::Value, _: cc_models::Fits<'_>| {
        Ok::<_, cc_catalogue::Entry>(r#"{"summary":"[c9.1] [c9.2] [c9.3] [c9.4]"}"#.to_string())
    };
    let due = crate::chapters::chapters_due(&store, &codex).expect("due");
    let report = crate::chapters::write_digests(
        &codex,
        "map-1",
        "a-model",
        due,
        call,
        &|| Ok(None),
        &crate::wiki_told::untold,
    )
    .await
    .expect("not fatal");
    assert_eq!(
        report,
        ChapterReport {
            chapters: 1,
            placed: 1,
            failed: vec![(1, "The model's reply held no digest.".to_string())],
            ..ChapterReport::default()
        }
    );
    assert!(codex.page("chapters/c1.md").expect("read").is_none());
}

/// S331: every digest owed is asked at once, and each is kept in the chapters' order.
#[tokio::test(flavor = "current_thread")]
async fn the_digests_owed_are_asked_side_by_side() {
    use std::cell::Cell;
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-chapters-at-once").expect("temp");
    let (app, entry, _folder) = memo_project(&t, &stub).await;
    let store = app.open_project(&entry.id).expect("open");
    let graph = Graph::new(&store).expect("graph");
    // Enough events for several chapters: a chapter holds 25,000 characters.
    for year in 1961..=2010 {
        for month in 1..=12 {
            graph
                .add_node(
                    cc_graph::NewNode::new(
                        "EVENT",
                        format!(
                            "The delay of {year}-{month:02}, when the parts for the launch came \
                             late once more and the launch was put back by a further month"
                        ),
                    )
                    .occurred_at(format!("{year}-{month:02}-01")),
                )
                .expect("event");
        }
    }
    let codex = cc_codex::Codex::new(&store)
        .expect("codex")
        .at("2026-11-30T01:00:00Z");
    let due = crate::chapters::chapters_due(&store, &codex).expect("due");
    let owed = due.due.len();
    assert!(owed >= 2, "{owed} chapters owed");
    let (in_flight, most) = (Cell::new(0), Cell::new(0));
    let call = async |_: &str, user: &str, _: &serde_json::Value, _: cc_models::Fits<'_>| {
        in_flight.set(in_flight.get() + 1);
        most.set(most.get().max(in_flight.get()));
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        in_flight.set(in_flight.get() - 1);
        let handle = user
            .split('[')
            .nth(1)
            .and_then(|rest| rest.split(']').next())
            .unwrap_or_default();
        Ok::<_, cc_catalogue::Entry>(format!(
            r#"{{"summary":"The launch was delayed again and again over these months [{handle}]."}}"#
        ))
    };
    let report = crate::chapters::write_digests(
        &codex,
        "map-1",
        "a-model",
        due,
        call,
        &|| Ok(None),
        &crate::wiki_told::untold,
    )
    .await
    .expect("written");
    assert_eq!(most.get(), owed, "every digest owed was asked at once");
    assert_eq!(
        (report.written, report.failed.len()),
        (owed, 0),
        "{report:?}"
    );
}
