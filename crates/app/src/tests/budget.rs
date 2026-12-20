//! Story S047: new files within the budget (the Backlog's E07). A map the app starts on its own
//! reads new and changed files until the project's budget in tokens a month is reached; the rest wait
//! until the person maps them. The model is a stub on this machine.

use super::*;
use crate::{budget_state, set_budget};

const NOTHING: &str = r#"{"entities":[],"relations":[]}"#;
const SUMMARY: &str = r#"{"sentences":[{"text":"It is part of the demo.","quote":"the"}]}"#;
const WHOLE: &str = r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#;

/// What one scripted answer costs: the tokens the stub says it read and wrote.
fn cost(answer: &str) -> u64 {
    let script = ChatScript::answer(answer);
    u64::from(script.tokens_in) + u64::from(script.tokens_out)
}

fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .count()
}

async fn app_with_a_host(t: &TempDir, stub: &StubServer) -> App {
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
    app
}

async fn on_its_own(app: &App, entry: &ProjectEntry) -> ExtractionRan {
    let routes = app.routes(app.level(entry)).await.expect("routes");
    match app
        .extract_on_its_own(entry, &routes, |_| {}, &|| false)
        .await
        .expect("ran")
    {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    }
}

async fn by_the_person(app: &App, entry: &ProjectEntry) -> ExtractionRan {
    let routes = app.routes(app.level(entry)).await.expect("routes");
    match app.extract(entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    }
}

/// S280: Stop ends a map during a model call, not after it: a call the host keeps open for seconds
/// is given up as soon as the person stops the map, and what was read before it is kept.
#[tokio::test(flavor = "current_thread")]
async fn a_stop_ends_a_map_during_a_model_call() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-budget-stop").expect("temp");
    let app = app_with_a_host(&t, &stub).await;
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    // The first document's reading takes five seconds; Stop is pressed after a third of one.
    stub.script_chat(ChatScript::answer(NOTHING).delayed(5_000));
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let began = std::time::Instant::now();
    let stop = || began.elapsed() > std::time::Duration::from_millis(300);
    let ran = match app
        .extract_until(&entry, &routes, |_| {}, &stop)
        .await
        .expect("ran")
    {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel | Extraction::Fast(_) => {
            panic!("a chat model routes to the extractor")
        }
    };
    assert!(ran.stopped, "the map says it was stopped");
    assert!(
        began.elapsed() < std::time::Duration::from_secs(3),
        "stopped during the call, not after it: {:?}",
        began.elapsed()
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_map_started_on_its_own_stops_at_the_months_budget_and_the_rest_wait_until_mapped_now() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-budget").expect("temp");
    let app = app_with_a_host(&t, &stub).await;
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    // Room for one document and a little: the second is started under it and carries it past.
    set_budget(&store, cost(NOTHING) + 7).expect("set");

    // Two documents read, then their two summaries: what is started is finished.
    for _ in 0..2 {
        stub.script_chat(ChatScript::answer(NOTHING));
    }
    for _ in 0..2 {
        stub.script_chat(ChatScript::answer(SUMMARY));
    }
    let before = chats(&stub);
    let ran = on_its_own(&app, &entry).await;
    assert_eq!(ran.report.parts_done, 2);
    assert_eq!(ran.waiting.len(), DEMO_DOCS - 2, "{:?}", ran.waiting);
    assert_eq!(ran.waiting[0], "03-display-cases-revised-date.eml");
    assert!(!ran.stopped, "waiting on the budget is not a stop");
    assert!(ran.report.failures.is_empty(), "nor a failure");
    assert_eq!(ran.summaries.written, 2);
    assert!(
        ran.summaries.failed.is_empty(),
        "{:?}",
        ran.summaries.failed
    );
    assert!(ran.folders.is_none(), "no folder is summarised meanwhile");
    assert_eq!(
        ran.joining.words(),
        "Same events not joined: the month's extraction budget was reached first."
    );
    assert_eq!(
        chats(&stub) - before,
        4,
        "no model call once it was reached"
    );

    let state = budget_state(&store).expect("state");
    let own = 2 * cost(NOTHING) + 2 * cost(SUMMARY);
    assert_eq!(
        (state.tokens, state.spent, state.asked),
        (cost(NOTHING) + 7, own, 0)
    );
    assert_eq!(state.waiting, ran.waiting);
    assert_eq!(
        state.waiting_words().as_deref(),
        Some(
            format!(
                "11 files wait: this month's extraction budget of {} tokens is reached.",
                cost(NOTHING) + 7
            )
            .as_str()
        )
    );

    // Opened again in the same month, they still wait, and no model is asked.
    let before = chats(&stub);
    let again = on_its_own(&app, &entry).await;
    assert_eq!(again.report.parts_done, 0);
    assert_eq!(again.waiting, ran.waiting);
    assert_eq!(chats(&stub), before);

    // Map them now: the person's own map reads them whatever the month has spent.
    for _ in 0..DEMO_DOCS - 2 {
        stub.script_chat(ChatScript::answer(NOTHING));
    }
    for _ in 0..DEMO_DOCS - 2 {
        stub.script_chat(ChatScript::answer(SUMMARY));
    }
    stub.script_chat(ChatScript::answer(WHOLE));
    let now = by_the_person(&app, &entry).await;
    assert_eq!(
        (now.report.parts_done, now.report.parts_skipped),
        (DEMO_DOCS - 2, 2)
    );
    assert!(now.waiting.is_empty());
    assert_eq!(now.summaries.written, DEMO_DOCS - 2);
    assert!(now.folders.is_some());
    let state = budget_state(&store).expect("state");
    assert!(state.waiting.is_empty(), "{:?}", state.waiting);
    assert_eq!(state.waiting_words(), None);
    let rest = (DEMO_DOCS as u64 - 2) * (cost(NOTHING) + cost(SUMMARY)) + cost(WHOLE);
    assert_eq!(
        (state.spent, state.asked),
        (own, rest),
        "what the person's map spent is not held against the budget"
    );

    // The same folder as a second project, on its own under the same small budget: every reply comes
    // from the response cache, so nothing is spent and nothing waits.
    let second = app
        .new_project("Second", &demo_in(&t, "second"))
        .expect("made");
    let second = app
        .projects()
        .expect("list")
        .into_iter()
        .find(|p| p.id == second.id)
        .expect("listed");
    app.map(&second, |_| {}).expect("mapped");
    let its = app.open_project(&second.id).expect("store");
    set_budget(&its, cost(NOTHING) + 7).expect("set");
    let before = chats(&stub);
    let cached = on_its_own(&app, &second).await;
    assert_eq!(cached.report.parts_done, DEMO_DOCS);
    assert!(cached.waiting.is_empty(), "{:?}", cached.waiting);
    assert_eq!(chats(&stub), before, "no call was made");
    let state = budget_state(&its).expect("state");
    assert_eq!(
        (state.spent, state.asked),
        (0, 0),
        "a cached reply costs nothing"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_new_and_a_changed_file_are_read_on_their_own_within_the_budget() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-budget-new").expect("temp");
    let app = app_with_a_host(&t, &stub).await;
    let folder = demo_in(&t, "folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(NOTHING));
    }
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(SUMMARY));
    }
    stub.script_chat(ChatScript::answer(WHOLE));
    let first = by_the_person(&app, &entry).await;
    assert_eq!(first.report.parts_done, DEMO_DOCS);
    let store = app.open_project(&entry.id).expect("store");
    assert_eq!(
        budget_state(&store).expect("state").tokens,
        cc_extract::DEFAULT_MONTHLY_TOKENS,
        "the default until the person sets one"
    );

    // A file added and a file changed since; the project is opened and mapped on its own.
    std::fs::write(
        folder.join("14-lighting-order.md"),
        "# Lighting order\n\nThe lighting for the main hall was ordered on 2 March 2026.\n",
    )
    .expect("added");
    std::fs::write(
        folder.join("04-harbour-cafe-notice.txt"),
        "The harbour cafe closes for the winter on 1 November and opens again in the spring.\n",
    )
    .expect("changed");
    let mapped = app.map(&entry, |_| {}).expect("mapped");
    assert_eq!(mapped.report.parsed, 2, "only the new and the changed file");
    for _ in 0..2 {
        stub.script_chat(ChatScript::answer(NOTHING));
    }
    for _ in 0..2 {
        stub.script_chat(ChatScript::answer(SUMMARY));
    }
    stub.script_chat(ChatScript::answer(WHOLE));
    let before = chats(&stub);
    let ran = on_its_own(&app, &entry).await;
    assert_eq!(
        (ran.report.parts_done, ran.report.parts_skipped),
        (2, DEMO_DOCS - 1)
    );
    assert!(ran.waiting.is_empty());
    assert_eq!(ran.summaries.written, 2);
    assert!(ran.folders.is_some(), "and the folder is summarised again");
    assert_eq!(chats(&stub) - before, 5);
    let state = budget_state(&store).expect("state");
    assert_eq!(
        state.spent,
        2 * cost(NOTHING) + 2 * cost(SUMMARY) + cost(WHOLE),
        "what it read on its own is counted against the month"
    );
    assert_eq!(state.waiting_words(), None);
}

/// A project in a folder of its own, mapped and read through by the person.
async fn read_by_the_person(
    app: &App,
    stub: &StubServer,
    folder: &Path,
    summaries: &[&str],
) -> (ProjectEntry, ExtractionRan) {
    app.new_project("Demo", folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    for _ in 0..DEMO_DOCS {
        stub.script_chat(ChatScript::answer(NOTHING));
    }
    for summary in summaries {
        stub.script_chat(ChatScript::answer(summary));
    }
    stub.script_chat(ChatScript::answer(WHOLE));
    let first = by_the_person(app, &entry).await;
    assert_eq!(first.report.parts_done, DEMO_DOCS);
    assert!(first.folders.is_some());
    (entry, first)
}

const BUDGET_FIRST: &str =
    "Same events not joined: the month's extraction budget was reached first.";

#[tokio::test(flavor = "current_thread")]
async fn past_the_budget_a_map_on_its_own_asks_the_chat_model_nothing_though_no_document_waits() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-budget-past").expect("temp");
    let app = app_with_a_host(&t, &stub).await;
    let folder = demo_in(&t, "folder");
    let (entry, _) = read_by_the_person(&app, &stub, &folder, &[SUMMARY; DEMO_DOCS]).await;
    let store = app.open_project(&entry.id).expect("store");

    // A budget of nothing, and a file gone: the folder holds something else now, its summary is
    // not written again, and no document waits.
    set_budget(&store, 0).expect("set");
    std::fs::remove_file(folder.join("04-harbour-cafe-notice.txt")).expect("removed");
    app.map(&entry, |_| {}).expect("mapped");
    let before = chats(&stub);
    let ran = on_its_own(&app, &entry).await;
    assert_eq!(chats(&stub), before, "0 reads nothing unasked");
    assert!(ran.waiting.is_empty(), "{:?}", ran.waiting);
    assert!(ran.folders.is_none(), "no folder is summarised");
    assert_eq!(ran.joining.words(), BUDGET_FIRST);
    assert!(!ran.stopped);
    let state = budget_state(&store).expect("state");
    assert_eq!((state.spent, state.waiting_words()), (0, None));

    // A new file waits, unread.
    std::fs::write(
        folder.join("14-lighting-order.md"),
        "# Lighting order\n\nThe lighting for the main hall was ordered on 2 March 2026.\n",
    )
    .expect("added");
    app.map(&entry, |_| {}).expect("mapped");
    let ran = on_its_own(&app, &entry).await;
    assert_eq!(chats(&stub), before);
    assert_eq!(ran.waiting, ["14-lighting-order.md"]);
    assert_eq!(
        budget_state(&store)
            .expect("state")
            .waiting_words()
            .as_deref(),
        Some("1 file waits: this month's extraction budget of 0 tokens is reached.")
    );

    // With room for its reading and no more, it is read and summarised: what is started is
    // finished. That reaches the budget, so the folder's summary and the joining wait for room,
    // though no document does.
    set_budget(&store, cost(NOTHING)).expect("set");
    stub.script_chat(ChatScript::answer(NOTHING));
    stub.script_chat(ChatScript::answer(SUMMARY));
    let ran = on_its_own(&app, &entry).await;
    assert_eq!(chats(&stub) - before, 2, "its reading and its summary");
    assert_eq!((ran.report.parts_done, ran.summaries.written), (1, 1));
    assert!(ran.waiting.is_empty(), "{:?}", ran.waiting);
    assert!(ran.folders.is_none(), "no folder is summarised");
    assert_eq!(ran.joining.words(), BUDGET_FIRST);
    let state = budget_state(&store).expect("state");
    assert_eq!(state.spent, cost(NOTHING) + cost(SUMMARY));
    assert_eq!(state.waiting_words(), None);

    // Opened again, nothing more is asked.
    let again = on_its_own(&app, &entry).await;
    assert_eq!(chats(&stub) - before, 2);
    assert!(again.waiting.is_empty() && again.folders.is_none());

    // The person's map writes the folder's summary from what it now holds.
    stub.script_chat(ChatScript::answer(WHOLE));
    let now = by_the_person(&app, &entry).await;
    assert_eq!(chats(&stub) - before, 3);
    assert_eq!(now.folders.map(|f| f.written), Some(1));
}

#[tokio::test(flavor = "current_thread")]
async fn what_a_map_tried_and_could_not_do_does_not_wait_on_the_budget() {
    // A summary resting on words the document does not hold: kept out, so the summary fails.
    const UNFOUNDED: &str =
        r#"{"sentences":[{"text":"It is about a regatta.","quote":"a regatta of tall ships"}]}"#;
    const STOPPED: &str = "Stopped before this part was read.";
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-budget-failed").expect("temp");
    let app = app_with_a_host(&t, &stub).await;
    let folder = demo_in(&t, "folder");
    // A file with nothing in it: there is nothing to read or summarise, and no model is asked.
    std::fs::write(folder.join("00-blank.txt"), "").expect("added");
    let mut summaries = [SUMMARY; DEMO_DOCS];
    summaries[0] = UNFOUNDED;
    let (entry, first) = read_by_the_person(&app, &stub, &folder, &summaries).await;
    let failed: Vec<&str> = first
        .summaries
        .failed
        .iter()
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(failed, ["00-blank.txt", "01-exhibition-plan.md"]);
    let store = app.open_project(&entry.id).expect("store");

    // Past the budget neither is called waiting: mapping them now would fail the same way.
    set_budget(&store, 0).expect("set");
    let before = chats(&stub);
    let ran = on_its_own(&app, &entry).await;
    assert_eq!(chats(&stub), before, "and no model is asked about them");
    assert!(ran.waiting.is_empty(), "{:?}", ran.waiting);
    assert_eq!(budget_state(&store).expect("state").waiting_words(), None);

    // A summary a stop kept from its call was never asked for: it waits.
    let stopped = cc_ingest::document_by_path(&store, "02-conservation-cover-note.txt")
        .expect("read")
        .expect("listed");
    store
        .db()
        .exec(
            "UPDATE doc_summary SET problem = ?1 WHERE doc_id = ?2",
            &[Val::from(STOPPED), Val::from(&stopped.id)],
        )
        .expect("marked");
    let ran = on_its_own(&app, &entry).await;
    assert_eq!(chats(&stub), before);
    assert_eq!(ran.waiting, ["02-conservation-cover-note.txt"]);

    // Map them now ends the wait, and the next map on its own holds nothing back, though the two
    // summaries failed once more.
    let now = by_the_person(&app, &entry).await;
    assert!(now.waiting.is_empty(), "{:?}", now.waiting);
    assert_eq!(now.summaries.failed.len(), 2, "{:?}", now.summaries.failed);
    let ran = on_its_own(&app, &entry).await;
    assert!(ran.waiting.is_empty(), "{:?}", ran.waiting);
    assert_eq!(budget_state(&store).expect("state").waiting_words(), None);
}

#[tokio::test(flavor = "current_thread")]
async fn a_host_that_reports_no_tokens_is_counted_by_the_characters_sent_and_received() {
    let said = cc_models::Usage {
        tokens_in: 40,
        tokens_out: 2,
        ..Default::default()
    };
    assert_eq!(crate::work::tokens_counted(&said, 900), 42);
    let silent = cc_models::Usage::default();
    assert_eq!(
        crate::work::tokens_counted(&silent, 900),
        300,
        "three characters a token"
    );
    assert_eq!(crate::work::tokens_counted(&silent, 1), 1);
    let cached = cc_models::Usage {
        cached: true,
        ..said
    };
    assert_eq!(crate::work::tokens_counted(&cached, 900), 0);

    // A host that says nothing of what its calls read and wrote: the budget is reached there too.
    let unsaid = |answer: &str| ChatScript {
        tokens_in: 0,
        tokens_out: 0,
        ..ChatScript::answer(answer)
    };
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("app-budget-silent").expect("temp");
    let app = app_with_a_host(&t, &stub).await;
    app.new_project("Demo", &demo_folder()).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    set_budget(&store, 1).expect("set");
    stub.script_chat(unsaid(NOTHING));
    stub.script_chat(unsaid(SUMMARY));
    let before = chats(&stub);
    let ran = on_its_own(&app, &entry).await;
    assert_eq!(chats(&stub) - before, 2);
    assert_eq!(ran.report.parts_done, 1);
    assert_eq!(ran.waiting.len(), DEMO_DOCS - 1, "{:?}", ran.waiting);
    let state = budget_state(&store).expect("state");
    let least = u64::try_from((NOTHING.len() + SUMMARY.len()) / 3).expect("small");
    assert!(state.spent > least, "{} counted", state.spent);
}

/// S287: the budget is the person's, set once for every project. Until they set one, a project keeps
/// the figure it has; once set, each project takes it up, whatever it held before.
#[test]
fn the_budget_set_in_the_apps_settings_is_followed_by_every_project() {
    use super::adopt::{bare_project, open_app};
    use crate::{app_budget, app_budget_words, follow_app_budget, set_app_budget};
    let t = TempDir::new("app-budget-app-level").expect("temp");
    let app = open_app(&t);
    let (one, two) = (bare_project(&app, "One"), bare_project(&app, "Two"));
    let (one, two) = (
        app.open_project(&one.id).expect("store"),
        app.open_project(&two.id).expect("store"),
    );
    assert_eq!(
        app_budget(app.person()).expect("read"),
        cc_extract::DEFAULT_MONTHLY_TOKENS
    );
    assert_eq!(
        app_budget_words(cc_extract::DEFAULT_MONTHLY_TOKENS),
        "New and changed files are read on their own up to 2,000,000 tokens a month in each project."
    );

    // Not yet set: a figure a project was given before stays its own.
    set_budget(&one, 150_000).expect("set");
    follow_app_budget(app.person(), &one).expect("followed");
    assert_eq!(budget_state(&one).expect("state").tokens, 150_000);

    // Set once: both follow, the one that held its own figure too.
    set_app_budget(app.person(), 500_000).expect("set");
    assert_eq!(app_budget(app.person()).expect("read"), 500_000);
    for store in [&one, &two] {
        follow_app_budget(app.person(), store).expect("followed");
        assert_eq!(budget_state(store).expect("state").tokens, 500_000);
    }

    // Nothing is read on its own at 0, said in words.
    set_app_budget(app.person(), 0).expect("set");
    follow_app_budget(app.person(), &two).expect("followed");
    assert_eq!(budget_state(&two).expect("state").tokens, 0);
    assert_eq!(
        app_budget_words(0),
        "New and changed files are not read on their own: the budget is 0 tokens a month."
    );
}
