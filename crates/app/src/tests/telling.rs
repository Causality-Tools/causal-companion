//! Story S296 (E10-Graph-and-Wiki-Views.md): a map names what it is doing. Each step in plain words,
//! the documents being read now, the things and links the graph holds so far, and how far a step
//! that can be counted has got. The chat model is a stub on this machine.

use super::*;

/// The first document gives two things and a decision; the others give nothing.
const TWO_THINGS_AND_A_LINK: &str = r#"{"entities":[
  {"type":"PERSON","name":"Helen Okafor","quote":"Helen Okafor"},
  {"type":"EVENT","name":"Exhibition opening","quote":"The exhibition opens to the public on Saturday 14 March 2026."}],
 "relations":[
  {"from":"Helen Okafor","type":"DECIDED","to":"Exhibition opening","reason":"She holds the authority to set the opening date.","quote":"holds delegated authority to set and change the opening date"}]}"#;

/// The demo made and its files read, with a measured chat model and every reply of its map scripted.
pub(super) async fn ready(stub: &StubServer, t: &TempDir) -> (App, ProjectEntry, Routes) {
    ready_with(
        stub,
        t,
        vec![
            ChatScript::answer(r#"{"summary":"The director decided the new opening date [c1.2]."}"#),
            ChatScript::answer(
                r#"{"overview":"The director decided the new opening date of the exhibition [e1]."}"#,
            ),
        ],
    )
    .await
}

/// The same, with the replies to the calls for the chapter's digest and the front page's overview
/// given: `last`, in the order they are asked for.
pub(super) async fn ready_with(
    stub: &StubServer,
    t: &TempDir,
    last: Vec<ChatScript>,
) -> (App, ProjectEntry, Routes) {
    script_probe(stub);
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
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    stub.script_chat(ChatScript::answer(TWO_THINGS_AND_A_LINK));
    for _ in 1..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    for reply in last {
        stub.script_chat(reply);
    }
    (app, entry, routes)
}

/// `all` with each run of equal neighbours told once.
fn each_once<T: PartialEq + Clone>(all: impl Iterator<Item = T>) -> Vec<T> {
    let mut once: Vec<T> = Vec::new();
    for x in all {
        if once.last() != Some(&x) {
            once.push(x);
        }
    }
    once
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_tells_each_step_the_document_being_read_the_counts_and_how_far_a_counted_step_has_got()
 {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-telling").expect("temp");
    let (app, entry, routes) = ready(&stub, &t).await;
    let told = std::cell::RefCell::new(Vec::<Doing>::new());
    let Extraction::Ran(ran) = app
        .extract(&entry, &routes, |s| {
            if let ExtractStep::Doing(d) = s {
                told.borrow_mut().push(d.clone());
            }
        })
        .await
        .expect("ran")
    else {
        panic!("a chat model routes to the extractor");
    };
    assert!(!ran.stopped);
    let told = told.into_inner();

    // Each step, in the order a map takes them, in plain words.
    assert_eq!(
        each_once(told.iter().map(|d| d.step)),
        [
            MapStep::Choosing,
            MapStep::Reading,
            MapStep::Summarising,
            MapStep::Joining,
            MapStep::Wiki,
        ]
    );
    assert_eq!(
        each_once(told.iter().map(|d| d.words.as_str())),
        [
            "Choosing what to read",
            "Reading the documents",
            "Summarising the documents",
            "Summarising the folders",
            "Joining the same events",
            "Writing the Wiki",
        ]
    );

    // The documents being read now: one host that takes one at a time reads each alone, and none
    // is named outside the step that reads them.
    let reading: Vec<&Doing> = told.iter().filter(|d| d.step == MapStep::Reading).collect();
    let named = each_once(
        reading
            .iter()
            .filter(|d| !d.reading.is_empty())
            .map(|d| d.reading.clone()),
    );
    assert_eq!(named.len(), DEMO_DOCS, "{named:?}");
    assert!(named.iter().all(|now| now.len() == 1));
    let store = app.open_project(&entry.id).expect("store");
    let mut paths: Vec<String> = cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .map(|d| d.path)
        .collect();
    let mut read: Vec<String> = named.into_iter().flatten().collect();
    paths.sort();
    read.sort();
    assert_eq!(read, paths, "by the paths the folder has them under");
    assert!(
        told.iter()
            .filter(|d| d.step != MapStep::Reading)
            .all(|d| d.reading.is_empty())
    );

    // How far the reading has got: none of 13 before the first, one more as each is done.
    assert_eq!(
        each_once(reading.iter().map(|d| d.counted)),
        (0..=DEMO_DOCS)
            .map(|n| Some((n, DEMO_DOCS)))
            .collect::<Vec<_>>()
    );

    // The counts so far: nothing until the first document's part is stored, then its two things
    // and its link while that document is still the one being read, and never fewer after.
    let first = told
        .iter()
        .position(|d| d.things > 0 || d.links > 0)
        .expect("counts were told");
    assert!(first > 0 && told[..first].iter().all(|d| (d.things, d.links) == (0, 0)));
    let at = &told[first];
    assert_eq!(
        (at.step, at.things, at.links, at.counted, at.reading.len()),
        (MapStep::Reading, 2, 1, Some((0, DEMO_DOCS)), 1)
    );
    assert!(
        told[first..].iter().all(|d| (d.things, d.links) == (2, 1)),
        "what the graph holds, told with every step after"
    );
    let stats = Graph::new(&store).expect("graph").stats().expect("stats");
    assert_eq!((stats.nodes, stats.edges), (2, 1));

    // A finishing step that can be counted: each document's summary, one of 13 at a time. Those
    // that cannot be counted say so by carrying no count.
    let summaries: Vec<&Doing> = told
        .iter()
        .filter(|d| d.words == "Summarising the documents")
        .collect();
    assert_eq!(
        each_once(summaries.iter().map(|d| d.counted)),
        (0..=DEMO_DOCS)
            .map(|n| Some((n, DEMO_DOCS)))
            .collect::<Vec<_>>()
    );
    // The Wiki's pages are counted too, a page at a time (S298).
    for words in [
        "Choosing what to read",
        "Summarising the folders",
        "Joining the same events",
    ] {
        assert!(
            told.iter()
                .filter(|d| d.words == words)
                .all(|d| d.counted.is_none()),
            "{words}"
        );
    }
}

/// A stop while the documents are read: the steps that need every document read are never named.
#[tokio::test(flavor = "current_thread")]
async fn a_stopped_map_names_no_step_it_did_not_take() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-telling-stop").expect("temp");
    let (app, entry, routes) = ready(&stub, &t).await;
    let told = std::cell::RefCell::new(Vec::<Doing>::new());
    let read = std::cell::Cell::new(0);
    let Extraction::Ran(ran) = app
        .extract_until(
            &entry,
            &routes,
            |s| {
                if let ExtractStep::Doing(d) = s {
                    if let (MapStep::Reading, Some((done, _))) = (d.step, d.counted) {
                        read.set(done);
                    }
                    told.borrow_mut().push(d.clone());
                }
            },
            &|| read.get() >= 1,
        )
        .await
        .expect("stopped, not failed")
    else {
        panic!("a chat model routes to the extractor");
    };
    assert!(ran.stopped);
    assert_eq!(
        each_once(told.borrow().iter().map(|d| d.words.clone())),
        [
            "Choosing what to read",
            "Reading the documents",
            "Writing the Wiki"
        ],
        "what was read has its pages written; nothing is summarised or joined"
    );
    let last = told.borrow().last().cloned().expect("told");
    assert_eq!((last.things, last.links), (2, 1), "what was read is kept");
}
