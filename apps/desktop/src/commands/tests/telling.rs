//! Story S296: a map names what it is doing, on a channel of its own beside the frames every job
//! shares (E10-Graph-and-Wiki-Views.md, ADR 0116).

use super::*;
use crate::testing::{EXTRACTED, NOTHING_EXTRACTED, script_finishing, script_probe};
use cc_ipc::{Counted, MapFrame, MapStep};
use std::time::{Duration, Instant};

/// What a map sent on each of its channels.
type Sent = (Arc<Mutex<Vec<JobFrame>>>, Arc<Mutex<Vec<MapFrame>>>);

/// Two sinks, and the closures that fill them.
fn sinks() -> (
    Sent,
    impl Fn(JobFrame) -> bool + Send + 'static,
    impl Fn(MapFrame) -> bool + Send + 'static,
) {
    let sent: Sent = Default::default();
    let (frames, told) = (sent.0.clone(), sent.1.clone());
    (
        sent,
        move |f| {
            frames.lock().expect("frames").push(f);
            true
        },
        move |f| {
            // What the map is doing; the Wiki's plan and pages (S298) are held in wiki_told.rs.
            if matches!(f, MapFrame::Doing { .. }) {
                told.lock().expect("told").push(f);
            }
            true
        },
    )
}

fn step_of(f: &MapFrame) -> MapStep {
    let MapFrame::Doing { step, .. } = f else {
        panic!("these tests keep what a map is doing; the Wiki\'s frames are in wiki_told.rs")
    };
    *step
}

fn words_of(f: &MapFrame) -> String {
    let MapFrame::Doing { words, .. } = f else {
        panic!("these tests keep what a map is doing; the Wiki\'s frames are in wiki_told.rs")
    };
    words.clone()
}

/// `all` with each run of equal neighbours told once.
fn each_once<T: PartialEq>(all: impl Iterator<Item = T>) -> Vec<T> {
    let mut once: Vec<T> = Vec::new();
    for x in all {
        if once.last() != Some(&x) {
            once.push(x);
        }
    }
    once
}

/// A host with a measured chat model and the demo project made, not yet mapped.
async fn demo_with_a_model(core: &Core, stub: &StubServer) -> ProjectSummary {
    script_probe(stub);
    add_host(core, stub.url(), false, None)
        .await
        .expect("host added");
    new_project(core, "Demo".into(), demo_folder())
        .await
        .expect("made")
}

/// The whole of a map, told: every step in plain words in the order it is taken, the files and the
/// summaries counted, and the frames every job shares exactly as a map sent them before.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_tells_each_step_on_a_channel_of_its_own_and_its_job_frames_are_as_they_were() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("told-map").expect("temp");
    let core = crate::testing::core(&t);
    let p = demo_with_a_model(&core, &stub).await;
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED));
    }
    script_finishing(&stub);
    let ((frames, told), send, tell) = sinks();
    let last = map_project_told(
        &core,
        7,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        send,
        tell,
    )
    .await
    .expect("mapped");
    let (frames, told) = (
        frames.lock().expect("frames").clone(),
        told.lock().expect("told").clone(),
    );

    assert_eq!(
        each_once(told.iter().map(words_of)),
        [
            "Reading the files",
            "Preparing the passages",
            "Choosing what to read",
            "Reading the documents",
            "Summarising the documents",
            "Summarising the folders",
            "Joining the same events",
            "Writing the Wiki",
        ]
    );
    assert_eq!(
        each_once(told.iter().map(step_of)),
        [
            MapStep::Files,
            MapStep::Passages,
            MapStep::Choosing,
            MapStep::Reading,
            MapStep::Summarising,
            MapStep::Joining,
            MapStep::Wiki,
        ]
    );
    // What the window is handed, word for word: the step entered, then counted file by file.
    assert_eq!(
        serde_json::to_value(&told[..2]).expect("json"),
        serde_json::json!([
            {"kind": "doing", "step": "files", "words": "Reading the files", "reading": [], "things": 0, "links": 0},
            {"kind": "doing", "step": "files", "words": "Reading the files", "reading": [], "things": 0, "links": 0,
             "counted": {"done": 1, "total": 13}},
        ])
    );
    let counted =
        |words: &str| -> Vec<Option<Counted>> {
            each_once(told.iter().filter(|f| words_of(f) == words).map(|f| {
            let MapFrame::Doing { counted, .. } = f else {
        panic!("these tests keep what a map is doing; the Wiki\'s frames are in wiki_told.rs")
    };
            *counted
        }))
        };
    let none_then_each_of_13 = |from: u32| -> Vec<Option<Counted>> {
        (from..=13)
            .map(|done| Some(Counted { done, total: 13 }))
            .collect()
    };
    assert_eq!(
        counted("Reading the files"),
        [vec![None], none_then_each_of_13(1)].concat()
    );
    assert_eq!(counted("Reading the documents"), none_then_each_of_13(0));
    assert_eq!(
        counted("Summarising the documents"),
        none_then_each_of_13(0),
        "a finishing step that can be counted"
    );
    for words in ["Summarising the folders", "Joining the same events"] {
        assert_eq!(counted(words), [None], "{words} has nothing to count");
    }
    // The Wiki's pages are counted as each is written (S298): two a document, the chapter's
    // digest, the wiki's four pages and the index. A document's two were written as it was read
    // (S300), so the step begins with those 26 through.
    assert_eq!(
        counted("Writing the Wiki"),
        [None]
            .into_iter()
            .chain((26..=32).map(|done| Some(Counted { done, total: 32 })))
            .collect::<Vec<_>>()
    );
    // The counts so far: what the first document's reading stored, from then to the end.
    assert_eq!(
        told.last(),
        Some(&MapFrame::Doing {
            step: MapStep::Wiki,
            words: "Writing the Wiki".into(),
            reading: vec![],
            things: 2,
            links: 1,
            counted: Some(Counted {
                done: 32,
                total: 32
            }),
        })
    );

    // The frames every job shares: the three starts and a progress for each file and document that
    // a map sent before it told anything, and nothing of the telling among them.
    assert_eq!(frames.last(), Some(&last));
    let kinds: Vec<&str> = frames
        .iter()
        .map(|f| match f {
            JobFrame::Started { .. } => "started",
            JobFrame::Progress { .. } => "progress",
            JobFrame::Finished { .. } => "finished",
            JobFrame::Stopped { .. } => "stopped",
            JobFrame::Failed { .. } => "failed",
        })
        .collect();
    let mut expected = vec!["started"];
    expected.extend(["progress"; 13]);
    expected.push("started");
    expected.extend(["progress"; 13]);
    expected.extend(["started", "finished"]);
    assert_eq!(kinds, expected);
    assert_eq!(
        frames[0],
        JobFrame::Started {
            job: 7,
            words: "mapping Demo".into(),
            total: 13
        }
    );
    assert_eq!(
        frames[28],
        JobFrame::Started {
            job: 7,
            words: "finishing the map: summaries, the same events and the Wiki".into(),
            total: 0
        }
    );
}

/// While a model call is held open the window has been told which document is being read, and the
/// things and links stored so far.
#[tokio::test(flavor = "multi_thread")]
async fn the_document_being_read_and_the_counts_so_far_are_told_while_a_model_call_is_held_open() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("told-mid-map").expect("temp");
    let core = crate::testing::core(&t);
    let p = demo_with_a_model(&core, &stub).await;
    // The first document's reading stores two things and a link; the second's reply is held.
    stub.script_chat(ChatScript::answer(EXTRACTED));
    stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED).delayed(4000));
    for _ in 0..11 {
        stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED));
    }
    script_finishing(&stub);
    let ((frames, told), send, tell) = sinks();
    let job = {
        let (core, id) = (core.clone(), p.id.clone());
        tokio::spawn(async move {
            map_project_told(&core, 7, id, Arc::new(AtomicBool::new(false)), send, tell).await
        })
    };
    let second = "02-conservation-cover-note.txt".to_string();
    let reading_the_second = |f: &MapFrame| {
        let MapFrame::Doing { reading, .. } = f else {
            panic!("these tests keep what a map is doing; the Wiki\'s frames are in wiki_told.rs")
        };
        reading.as_slice() == std::slice::from_ref(&second)
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    while !told
        .lock()
        .expect("told")
        .last()
        .is_some_and(reading_the_second)
    {
        assert!(
            Instant::now() < deadline,
            "the second was not begun in a minute"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        told.lock().expect("told").last(),
        Some(&MapFrame::Doing {
            step: MapStep::Reading,
            words: "Reading the documents".into(),
            reading: vec![second],
            things: 2,
            links: 1,
            counted: Some(Counted { done: 1, total: 13 }),
        })
    );
    assert!(
        !job.is_finished()
            && !frames
                .lock()
                .expect("frames")
                .iter()
                .any(|f| matches!(f, JobFrame::Finished { .. })),
        "the map is still running: its second model call is held open"
    );
    let last = job.await.expect("joined").expect("mapped");
    assert!(matches!(last, JobFrame::Finished { .. }), "{last:?}");
}

/// A map the app starts by itself tells nothing until it has something to read: none for a project
/// never mapped, none when nothing is new, and with a new file its first words are the reading.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_the_app_starts_by_itself_tells_nothing_until_it_has_something_to_read() {
    const SUMMARY: &str = r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#;
    const WHOLE: &str = r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#;
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("told-own").expect("temp");
    let core = crate::testing::core(&t);
    script_probe(&stub);
    add_host(&core, stub.url(), false, None)
        .await
        .expect("host added");
    let folder = demo_in(&t, "folder");
    let p = new_project(&core, "Demo".into(), folder.clone())
        .await
        .expect("made");
    let flag = || Arc::new(AtomicBool::new(false));

    // Never mapped: no map, no frame, no telling.
    let ((frames, told), send, tell) = sinks();
    let none = map_new_files_told(&core, 1, p.id.clone(), flag(), send, tell)
        .await
        .expect("answered");
    assert_eq!(none, None);
    assert!(frames.lock().expect("frames").is_empty() && told.lock().expect("told").is_empty());

    // The person maps it.
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED));
    }
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(SUMMARY));
    }
    stub.script_chat(ChatScript::answer(WHOLE));
    let first = map_project(&core, 2, p.id.clone(), flag(), |_| true)
        .await
        .expect("mapped");
    assert!(matches!(first, JobFrame::Finished { .. }), "{first:?}");

    // Opened with nothing new: the files are looked over and nothing is said on either channel.
    let ((frames, told), send, tell) = sinks();
    let quiet = map_new_files_told(&core, 3, p.id.clone(), flag(), send, tell)
        .await
        .expect("answered");
    assert!(
        matches!(quiet, Some(JobFrame::Finished { .. })),
        "{quiet:?}"
    );
    assert!(
        frames.lock().expect("frames").is_empty() && told.lock().expect("told").is_empty(),
        "{:?}",
        told.lock().expect("told")
    );

    // A file added since: the telling begins with the reading, never with the steps before it.
    std::fs::write(
        Path::new(&folder).join("14-lighting-order.md"),
        "# Lighting order\n\nThe lighting for the main hall was ordered on 2 March 2026.\n",
    )
    .expect("added");
    stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED));
    stub.script_chat(ChatScript::answer(SUMMARY));
    stub.script_chat(ChatScript::answer(WHOLE));
    let ((frames, told), send, tell) = sinks();
    let own = map_new_files_told(&core, 4, p.id.clone(), flag(), send, tell)
        .await
        .expect("mapped");
    assert!(matches!(own, Some(JobFrame::Finished { .. })), "{own:?}");
    assert!(
        matches!(frames.lock().expect("frames").first(), Some(JobFrame::Started { words, .. }) if words.starts_with("extracting the map: 1 documents to read")),
        "its frames begin with the reading too"
    );
    let told = told.lock().expect("told").clone();
    assert_eq!(
        told.first(),
        Some(&MapFrame::Doing {
            step: MapStep::Reading,
            words: "Reading the documents".into(),
            reading: vec![],
            things: 0,
            links: 0,
            counted: Some(Counted { done: 0, total: 14 }),
        })
    );
    assert!(
        told.iter().any(|f| {
            let MapFrame::Doing { reading, .. } = f else {
                panic!(
                    "these tests keep what a map is doing; the Wiki\'s frames are in wiki_told.rs"
                )
            };
            reading == &["14-lighting-order.md".to_string()]
        }),
        "the new file is named as it is read"
    );
    assert!(
        !told.iter().any(|f| matches!(
            step_of(f),
            MapStep::Files | MapStep::Passages | MapStep::Choosing
        )),
        "{told:?}"
    );
}

/// A window that has gone ends the map's telling, not the map.
#[tokio::test(flavor = "multi_thread")]
async fn a_window_that_has_gone_is_told_nothing_more_and_the_map_goes_on() {
    let (_t, core) = core("told-gone");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let asked = Arc::new(Mutex::new(0u32));
    let count = asked.clone();
    let last = map_project_told(
        &core,
        1,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        |_| true,
        move |_| {
            *count.lock().expect("count") += 1;
            false
        },
    )
    .await
    .expect("mapped");
    assert_eq!(*asked.lock().expect("count"), 1, "told once, then no more");
    assert!(matches!(last, JobFrame::Finished { .. }), "{last:?}");
    assert_eq!(list_projects(&core).await.expect("list")[0].documents, 13);
}

/// A step that fails is named in the failure the window shows: here the only chat model was never
/// measured, so once the files are read there is none to choose to read with.
#[tokio::test(flavor = "multi_thread")]
async fn a_step_that_fails_is_named_in_the_failure() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("told-failed").expect("temp");
    let core = crate::testing::core(&t);
    stub.script_chat(ChatScript::error(503, "server busy"));
    add_host(&core, stub.url(), false, None)
        .await
        .expect("host added");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let ((frames, told), send, tell) = sinks();
    let last = map_project_told(
        &core,
        1,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        send,
        tell,
    )
    .await
    .expect("answered");
    let JobFrame::Failed { failure } = &last else {
        panic!("expected Failed, got {last:?}");
    };
    assert!(
        failure
            .message
            .starts_with("The map failed while choosing what to read: qwen3.8:27b on 127.0.0.1:")
            && failure
                .message
                .ends_with(" has not been measured (the host refused it with status 503)."),
        "{}",
        failure.message
    );
    assert_eq!(failure.problem, "models/not-measured");
    assert!(!failure.next_step.is_empty());
    assert_eq!(frames.lock().expect("frames").last(), Some(&last));
    assert_eq!(
        each_once(told.lock().expect("told").iter().map(words_of)),
        [
            "Reading the files",
            "Preparing the passages",
            "Choosing what to read"
        ],
        "the last step told is the one the failure names"
    );
}

/// A map stopped while it reads says what was kept, and the last thing told is what it held then.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_stopped_while_it_reads_says_what_was_kept() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("told-stopped").expect("temp");
    let core = crate::testing::core(&t);
    let p = demo_with_a_model(&core, &stub).await;
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED));
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let told = Arc::new(Mutex::new(Vec::new()));
    let (sink, flag) = (told.clone(), cancel.clone());
    let last = map_project_told(
        &core,
        1,
        p.id.clone(),
        cancel,
        |_| true,
        move |f| {
            // Stop is pressed once the first document is read.
            if matches!(
                &f,
                MapFrame::Doing {
                    step: MapStep::Reading,
                    counted: Some(Counted { done: 1, .. }),
                    ..
                }
            ) {
                flag.store(true, Ordering::Relaxed);
            }
            if matches!(f, MapFrame::Doing { .. }) {
                sink.lock().expect("told").push(f);
            }
            true
        },
    )
    .await
    .expect("stopped, not failed");
    assert_eq!(
        last,
        JobFrame::Stopped {
            done: 1,
            total: 13,
            words: Some(
                "Stopped after extracting 1 of 13 documents (1 parts). What was extracted is kept. 15 Wiki pages are written. Map again to go on."
                    .into()
            ),
        }
    );
    let told = told.lock().expect("told").clone();
    assert!(
        !told
            .iter()
            .any(|f| matches!(step_of(f), MapStep::Summarising | MapStep::Joining)),
        "no step is named that the stop kept the map from"
    );
    let Some(MapFrame::Doing { things, links, .. }) = told.last() else {
        panic!("told");
    };
    assert_eq!((*things, *links), (2, 1), "what was read is kept");
}

/// A map of a project that is not there is refused in words, and nothing is told on either channel.
#[tokio::test(flavor = "multi_thread")]
async fn a_map_of_a_project_that_is_not_there_is_refused_and_tells_nothing() {
    let (_t, core) = core("told-refused");
    let ((frames, told), send, tell) = sinks();
    let refused = map_project_told(
        &core,
        1,
        "nope".into(),
        Arc::new(AtomicBool::new(false)),
        send,
        tell,
    )
    .await
    .unwrap_err();
    assert_eq!(
        (refused.problem.as_str(), refused.message.as_str()),
        (
            "desktop/no-such-project",
            "That project is not in your list any more."
        )
    );
    assert!(frames.lock().expect("frames").is_empty() && told.lock().expect("told").is_empty());
    let ((frames, told), send, tell) = sinks();
    let refused = map_new_files_told(
        &core,
        2,
        "nope".into(),
        Arc::new(AtomicBool::new(false)),
        send,
        tell,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.problem, "desktop/no-such-project");
    assert!(frames.lock().expect("frames").is_empty() && told.lock().expect("told").is_empty());
}
