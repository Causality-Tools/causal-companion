//! Story S127 (E07-Ingest-and-Graph.md): once the person's labels draw the System One gate's line, a
//! map reads only the passages that pass, says so, and counts the passages set aside on each
//! document's extraction page; with no System One model the gate does not run and every passage is
//! read. The chat model and System One are stubs on this machine.

use super::*;
use cc_core::Label;

const S1: &str = "pplx-decider-flash:4b";
const ADA: &str =
    r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"}],"relations":[]}"#;
/// Words only the listing holds.
const LISTED: &str = "Back to top";

/// One paragraph of about 950 characters, which the chunker keeps as one passage.
fn paragraph(lead: &str, filler: &str) -> String {
    let mut p = lead.to_string();
    while p.chars().count() < 900 {
        p.push(' ');
        p.push_str(filler);
    }
    p
}

/// The chats that read a part into the map, each one's body: not a summary's, nor the one that
/// asks for the wiki's overview at the map's end (S053).
fn readings(stub: &StubServer) -> Vec<String> {
    stub.requests()
        .iter()
        .filter(|q| q.path == "/api/chat")
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .filter(|b| !b.contains("You summarise one document"))
        .filter(|b| !b.contains("You write the overview at the top of one page"))
        .collect()
}

async fn mapped(
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
    stub: &StubServer,
) -> ExtractionRan {
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    match app.extract(entry, routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel => panic!("a chat model routes to the extractor"),
    }
}

fn extraction_page(app: &App, entry: &ProjectEntry, path: &str) -> String {
    let store = app.open_project(&entry.id).expect("open");
    let doc = cc_ingest::document_by_path(&store, path)
        .expect("ok")
        .expect("doc");
    cc_codex::Codex::new(&store)
        .expect("codex")
        .page(&format!("documents/{}/extraction.md", doc.id))
        .expect("read")
        .expect("its extraction page")
        .body_md
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_reads_only_the_passages_that_pass_and_counts_those_set_aside_on_their_page() {
    let t = TempDir::new("app-gate-acts").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    let filler = "The room was booked for the morning.";
    let notes: Vec<String> = (0..41)
        .map(|i| paragraph(&format!("Item {i} was agreed by Ada Byron."), filler))
        .collect();
    std::fs::write(folder.join("notes.md"), notes.join("\n\n")).expect("write");
    let minutes = [
        paragraph("Ada Byron decided to delay the launch.", filler),
        paragraph("Contents. See also. Back to top.", "Page one. Page two."),
        paragraph("The parts arrived late, which caused the delay.", filler),
    ];
    std::fs::write(folder.join("minutes.md"), minutes.join("\n\n")).expect("write");
    // A document that is nothing but the listing.
    std::fs::write(folder.join("listing.md"), &minutes[1]).expect("write");

    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    // The gate, as a map ran it before the reader took its place (S362): kept, and off by default.
    app.read_as(crate::ReaderMode::Off);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let without_system_one = app.routes(app.level(&entry)).await.expect("routes");
    assert!(without_system_one.system_one().is_none());
    let s1 = system_one_host(
        S1,
        serde_json::json!({"worth": {"type": "noul", "noul": 0.9}}),
    )
    .await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(routes.system_one().is_some(), "System One is routed");

    // The gate's answers, as an earlier map would have kept them: the listing holds nothing. Then
    // the person keeps the 41 items, which draws the line 0.050 under them.
    {
        let store = app.open_project(&entry.id).expect("open");
        let judge =
            async |text: &str| Ok::<_, Entry>(if text.contains(LISTED) { 0.02 } else { 0.9 });
        cc_extract::gate_chunks(&store, S1, &judge, &|| false)
            .await
            .expect("answers");
    }
    let state = app.system_one_gate(&entry).expect("gate").expect("ran");
    assert_eq!(state.passages.len(), 45);
    for p in state
        .passages
        .iter()
        .filter(|p| p.text.starts_with("Item "))
    {
        app.label_passage(&entry, &p.item, Label::Kept)
            .expect("label");
    }

    let before = readings(&stub).len();
    let mut estimated = 0;
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(ADA));
    }
    let Extraction::Ran(ran) = app
        .extract(&entry, &routes, |s| {
            if let ExtractStep::Estimated { estimate, .. } = s {
                estimated = estimate.calls;
            }
        })
        .await
        .expect("ran")
    else {
        panic!("a chat model routes to the extractor");
    };
    // Each passage was asked once, before: the map asks none again, and acts under the line.
    let crate::work::Gate::Ran(gate) = &ran.gate else {
        panic!("the gate ran: {:?}", ran.gate);
    };
    assert_eq!((gate.asked, gate.already, gate.total), (0, 45, 45));
    assert_eq!(ran.gate.line(), Some((S1, 850)));
    let words = ran.gate.words();
    assert!(
        words.contains("Below its line are 2 passages (4%): it sets aside 2, listed for your review, and sends 0 the slow way as the 1 in 20 sample. Extraction reads only the passages that pass; a document already read in full stays as read until it has to be read again."),
        "{words}"
    );
    // The listing went to no call that reads a part, and the estimate, made once the gate had run,
    // counted the parts as read: the minutes in two, on each side of the listing.
    assert!(ran.report.failures.is_empty(), "{:?}", ran.report.failures);
    assert_eq!((ran.report.passages, ran.report.set_aside), (45, 2));
    let read = readings(&stub)[before..].to_vec();
    assert_eq!(read.len(), ran.report.parts_done);
    assert_eq!(estimated, ran.report.parts_done);
    assert!(
        read.iter().all(|b| !b.contains(LISTED)),
        "the listing was not read"
    );
    assert_eq!(
        read.iter()
            .filter(|b| b.contains("decided to delay") || b.contains("arrived late"))
            .count(),
        2,
        "the minutes in two parts"
    );
    // Counted on its document's extraction page, with the reason; a document with none says none.
    let page = extraction_page(&app, &entry, "minutes.md");
    assert!(
        page.ends_with(
            "- Set aside by System One: 1 of 3 passages, not read into the map, as pplx-decider-flash:4b scored it under its line of 0.850, drawn from your labels. It stays searchable, by words and by meaning.\n"
        ),
        "{page}"
    );
    let page = extraction_page(&app, &entry, "notes.md");
    assert!(
        page.ends_with("- Set aside by System One: none of 41 passages.\n"),
        "{page}"
    );
    // A document with every passage set aside has its page too, though no part of it was read.
    let page = extraction_page(&app, &entry, "listing.md");
    assert_eq!(
        page,
        "# What was taken from listing.md\n\n- Written to the map: 0 nodes and 0 links.\n- Dropped: nothing.\n\
         - Set aside by System One: 1 of 1 passage, not read into the map, as pplx-decider-flash:4b scored it under its line of 0.850, drawn from your labels. It stays searchable, by words and by meaning.\n"
    );
    // Mapped again, nothing is read or written again: the pages stand as they were.
    let written = |path: &str| {
        let store = app.open_project(&entry.id).expect("open");
        let doc = cc_ingest::document_by_path(&store, path)
            .expect("ok")
            .expect("doc");
        cc_codex::Codex::new(&store)
            .expect("codex")
            .page(&format!("documents/{}/extraction.md", doc.id))
            .expect("read")
            .expect("page")
            .written_by_run
    };
    let first = (written("listing.md"), written("minutes.md"));
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let before = readings(&stub).len();
    let again = mapped(&app, &entry, &routes, &stub).await;
    assert_eq!((again.report.parts_done, again.report.set_aside), (0, 2));
    assert_eq!(readings(&stub).len(), before);
    assert_eq!((written("listing.md"), written("minutes.md")), first);
    // Still found by its words.
    {
        let store = app.open_project(&entry.id).expect("open");
        let hits = cc_ingest::search(&store, LISTED, 3).expect("search");
        assert!(hits.iter().any(|h| h.chunk.text.contains(LISTED)));
        assert_eq!(cc_extract::set_aside(&store, None).expect("aside").len(), 2);
    }

    // With no System One model the gate does not run, says so, and the listing is read after all.
    let before = readings(&stub).len();
    let ran = mapped(&app, &entry, &without_system_one, &stub).await;
    assert_eq!(ran.gate, crate::work::Gate::NotRun);
    assert_eq!(
        ran.gate.words(),
        "The System One gate did not run: no System One model, so no passage was asked."
    );
    assert_eq!((ran.report.parts_done, ran.report.set_aside), (2, 0));
    let read = readings(&stub)[before..].to_vec();
    assert!(
        read.len() == 2 && read.iter().all(|b| b.contains(LISTED)),
        "the minutes whole, and the listing: {read:?}"
    );
    let page = extraction_page(&app, &entry, "minutes.md");
    assert!(!page.contains("Set aside by System One"), "{page}");

    // System One back: the minutes, read in full, stay as read, and nothing is asked again.
    let before = readings(&stub).len();
    let ran = mapped(&app, &entry, &routes, &stub).await;
    assert_eq!(ran.gate.line(), Some((S1, 850)));
    assert_eq!((ran.report.parts_done, ran.report.set_aside), (0, 0));
    assert_eq!(readings(&stub).len(), before);
}
