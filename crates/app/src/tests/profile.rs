//! Story S104: the user profile (the Backlog's E15). A chat's turn reads the profile as it stood when
//! the turn began and its question is heard afterwards, by System One, which is shown the person's
//! sentences and nothing else; an undo lands before the next turn; a Private project's turn and a
//! paused profile hear nothing.

use super::harness_page::{ANSWER, PLAN, demo};
use super::*;
use serde_json::json;

const HEAD: &str = "How the person asking likes work done";
const SHORT: &str = "- Keep answers short.\\n";

fn choice(key: &str) -> serde_json::Value {
    if key == "none" {
        return json!({"type": "choice", "probabilities": {"none": 1.0}});
    }
    json!({"type": "choice", "probabilities": {key: 0.95, "none": 0.05}})
}

/// The demo with a System One host beside its chat host, answering `said` to what is asked of the
/// person's sentences.
async fn demo_with_system_one(
    t: &TempDir,
    said: serde_json::Value,
) -> (StubServer, StubServer, App, ProjectEntry, Routes) {
    let (stub, app, entry, _) = demo(t).await;
    let s1 = system_one_host("pplx-decider-flash:4b", said).await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("s1");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert!(routes.system_one().is_some());
    (stub, s1, app, entry, routes)
}

/// Whether a call to the chat model is one of the run's own, its plan or a step of its answer: the
/// checks after the run split claims and read sources, and are not written for the person's taste.
fn own_call(body: &str) -> bool {
    body.contains("You plan how to go about the person's task")
        || body.contains("You answer the person's task from what you are shown")
}

/// Asks in the project's chat and gives what asking gave, the turn, and the bodies of the run's own
/// calls to the chat model.
async fn turn(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
    question: &str,
    after: Option<u32>,
) -> (Asked, u32, Vec<String>) {
    let before = stub.requests().len();
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let (asked, id) = app
        .ask_in_chat(
            entry,
            question,
            routes,
            after,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let calls: Vec<String> = stub.requests()[before..]
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .filter(|c| own_call(c))
        .collect();
    assert!(calls.len() >= 2, "a plan and an answer at least");
    (asked, id, calls)
}

/// What System One was asked of the person's sentences: each such request's state.
fn heard_states(s1: &StubServer) -> Vec<String> {
    s1.requests()
        .iter()
        .filter(|r| r.path == "/v1/systemone")
        .map(|r| r.json())
        .filter(|v| v["questions"].get("said_1").is_some())
        .map(|v| v["state"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// S104, criterion 2: what a turn's question teaches is in none of that turn's prompts and in every
/// one of the next turn's, the answer's among them; the turn gives the change back to show as
/// "Remembered: …"; and undone before the turn after, it steers nothing. Criterion 1: System One is
/// shown the person's sentences, numbered, and nothing else, while the run itself read the project.
#[tokio::test(flavor = "current_thread")]
async fn a_change_takes_effect_from_the_next_turn_and_an_undo_lands_before_it() {
    let t = TempDir::new("app-profile-turns").expect("temp");
    let (stub, s1, app, entry, routes) = demo_with_system_one(
        &t,
        json!({"said_1": choice("length_short"), "said_2": choice("none")}),
    )
    .await;
    assert!(app.profile().expect("profile").learning);

    let (asked, first, calls) = turn(
        &stub,
        &app,
        &entry,
        &routes,
        "Keep answers short. Who decided the opening date?",
        None,
    )
    .await;
    assert!(calls.iter().all(|c| !c.contains(HEAD)), "not this turn's");
    assert_eq!(asked.taught.not_kept, None);
    assert_eq!(asked.taught.remembered.len(), 1, "{:?}", asked.taught);
    let change = asked.taught.remembered[0].clone();
    assert_eq!(change.words, "you like short answers");
    assert_eq!(
        app.remembered_in(&entry.id).expect("said"),
        [(first, change.clone())]
    );
    // System One read their two sentences and nothing of the project, which the run did read.
    assert_eq!(
        heard_states(&s1),
        ["1. Keep answers short.\n2. Who decided the opening date?"]
    );
    assert!(calls.iter().any(|c| c.contains("Helen Okafor")));
    let sent = s1
        .requests()
        .iter()
        .map(|r| r.json())
        .find(|v| v["questions"].get("said_1").is_some())
        .expect("asked of the sentences");
    assert_eq!(sent["questions"]["said_2"]["type"], "choice");
    assert_eq!(
        sent["questions"]["said_1"]["criteria"]["length_short"],
        "From now on, answers should be short."
    );

    // The next turn: every prompt carries it, and a question that states nothing teaches nothing.
    s1.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": {"said_1": choice("none")}}),
    );
    let (asked, second, calls) = turn(
        &stub,
        &app,
        &entry,
        &routes,
        "And who else was involved?",
        Some(first),
    )
    .await;
    assert!(
        calls.iter().all(|c| c.contains(HEAD) && c.contains(SHORT)),
        "{calls:#?}"
    );
    assert_eq!(asked.taught, Taught::default());

    // Undone before the turn after: it steers nothing there, and the thread no longer shows it.
    app.undo_remembered(change.id).expect("undone");
    assert!(app.remembered_in(&entry.id).expect("said").is_empty());
    let (_, _, calls) = turn(
        &stub,
        &app,
        &entry,
        &routes,
        "And when was that?",
        Some(second),
    )
    .await;
    assert!(calls.iter().all(|c| !c.contains(HEAD)), "{calls:#?}");

    // An ask outside a chat, an eval's or a fill's, neither reads the profile nor is heard for it.
    app.set_preference("tone", Some("tone_formal"))
        .expect("set");
    let heard = heard_states(&s1).len();
    let before = stub.requests().len();
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let afresh = app
        .ask(
            &entry,
            "Keep answers short. Who decided the opening date?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert_eq!(afresh.taught, Taught::default());
    assert_eq!(heard_states(&s1).len(), heard);
    assert!(
        stub.requests()[before..]
            .iter()
            .filter(|r| r.path == "/api/chat")
            .map(|r| String::from_utf8_lossy(&r.body).into_owned())
            .filter(|c| own_call(c))
            .all(|c| !c.contains(HEAD) && c.contains("Who decided the opening date?"))
    );
}

/// S104, criterion 1: a preference no typed field covers is kept as the person's sentence, word for
/// word, and past the cap it is not kept and the turn says so. Criterion 2: paused under About you,
/// no question is heard and nothing is written, while what is held still steers; the person's own
/// choices there are theirs to make.
#[tokio::test(flavor = "current_thread")]
async fn a_sentence_is_kept_in_the_persons_words_and_a_paused_profile_hears_nothing() {
    let t = TempDir::new("app-profile-paused").expect("temp");
    let (stub, s1, app, entry, routes) = demo_with_system_one(
        &t,
        json!({"said_1": choice("other"), "said_2": choice("none")}),
    )
    .await;
    let question = "Always name the page a figure is on. Who decided the opening date?";
    let (asked, first, _) = turn(&stub, &app, &entry, &routes, question, None).await;
    assert_eq!(asked.taught.remembered.len(), 1, "{:?}", asked.taught);
    assert_eq!(
        asked.taught.remembered[0].words,
        "\"Always name the page a figure is on.\""
    );
    let state = app.profile().expect("profile");
    assert_eq!(state.notes.len(), 1);
    assert_eq!(state.notes[0].text, "Always name the page a figure is on.");

    // Paused: the next question is not heard at all, and what is held still steers.
    assert!(!app.keep_learning(false).expect("paused").learning);
    let heard = heard_states(&s1).len();
    let (asked, second, calls) = turn(
        &stub,
        &app,
        &entry,
        &routes,
        "Never use tables. Who decided the opening date?",
        Some(first),
    )
    .await;
    assert_eq!(asked.taught, Taught::default());
    assert_eq!(heard_states(&s1).len(), heard, "System One was not asked");
    assert!(
        calls.iter().all(
            |c| c.contains("- In their words: \\\"Always name the page a figure is on.\\\"\\n")
        ),
        "{calls:#?}"
    );
    // Their own choices under About you: a typed value set and cleared, a sentence removed.
    let state = app
        .set_preference("dates", Some("dates_day_first"))
        .expect("set");
    assert_eq!(state.typed.iter().filter(|(_, v)| v.is_some()).count(), 1);
    assert!(app.set_preference("dates", Some("tone_formal")).is_err());
    assert!(app.set_preference("nothing", None).is_err());
    let state = app.set_preference("dates", None).expect("cleared");
    assert!(state.typed.iter().all(|(_, v)| v.is_none()));
    let note = state.notes[0].id;
    assert!(
        app.forget_preference(note)
            .expect("removed")
            .notes
            .is_empty()
    );

    // Learning again, with the list at its cap: the sentence is not kept, and the turn says so.
    assert!(app.keep_learning(true).expect("resumed").learning);
    {
        let profile = cc_learning::Profile::new(app.person()).expect("profile");
        for n in 0..cc_learning::NOTES_CAP {
            let words = cc_learning::PersonWords::message(&format!("Always do thing {n}"));
            profile
                .remember(
                    &words,
                    0,
                    cc_learning::Heard::Free,
                    cc_learning::Origin {
                        project: &entry.id,
                        turn: None,
                        private: false,
                    },
                )
                .expect("kept");
        }
    }
    let (asked, _, _) = turn(
        &stub,
        &app,
        &entry,
        &routes,
        "Never use tables. Who decided the opening date?",
        Some(second),
    )
    .await;
    assert!(asked.taught.remembered.is_empty());
    assert_eq!(
        asked.taught.not_kept.as_deref(),
        Some(
            "Not remembered: \"Never use tables.\". The app keeps at most 20 preferences in your own words; remove one under Memory, About you, to make room."
        )
    );
}

/// S104 (ADR 0024, ADR 0090): a turn in a Private project teaches the profile nothing, and System
/// One is not asked of its question; the profile still steers it. The same question in the project
/// once it is Shared again is heard. With no System One model nothing is heard, and nothing is said.
#[tokio::test(flavor = "current_thread")]
async fn a_private_projects_turn_teaches_the_profile_nothing() {
    let t = TempDir::new("app-profile-private").expect("temp");
    let (stub, app, entry, without) = demo(&t).await;
    let question = "Keep answers short. Who decided the opening date?";
    assert!(without.system_one().is_none());
    let (asked, first, _) = turn(&stub, &app, &entry, &without, question, None).await;
    assert_eq!(asked.taught, Taught::default());

    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        json!({"said_1": choice("length_short"), "said_2": choice("none")}),
    )
    .await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("s1");
    let routes = app
        .routes(cc_models::Sensitivity::Private)
        .await
        .expect("routes");
    assert!(routes.system_one().is_some());
    app.set_preference("tone", Some("tone_formal"))
        .expect("set");
    app.set_sharing(&entry.id, Sharing::Private)
        .expect("private");
    let entry = app.projects().expect("list").remove(0);
    assert!(entry.private);
    let (asked, second, calls) = turn(&stub, &app, &entry, &routes, question, Some(first)).await;
    assert_eq!(asked.taught, Taught::default());
    assert!(heard_states(&s1).is_empty(), "System One was not asked");
    assert!(
        calls
            .iter()
            .all(|c| c.contains("- Write in a formal tone.\\n")),
        "{calls:#?}"
    );
    let held = |app: &App| -> Vec<Preference> {
        app.profile()
            .expect("profile")
            .typed
            .iter()
            .filter_map(|(_, v)| *v)
            .collect()
    };
    assert_eq!(held(&app), [Preference::ToneFormal]);

    // Shared again, the same question is heard.
    app.set_sharing(&entry.id, Sharing::Shared).expect("shared");
    let entry = app.projects().expect("list").remove(0);
    let (asked, _, _) = turn(&stub, &app, &entry, &routes, question, Some(second)).await;
    assert_eq!(asked.taught.remembered.len(), 1, "{:?}", asked.taught);
    assert_eq!(
        held(&app),
        [Preference::LengthShort, Preference::ToneFormal]
    );
}

/// S104, criterion 1: a sentence longer than one may be is not kept, never cut, and the turn says
/// so; and a choice System One gives less than 0.7 of the probability is acted on for neither a
/// typed value nor a sentence, though it was asked.
#[tokio::test(flavor = "current_thread")]
async fn a_sentence_too_long_is_not_kept_and_a_choice_under_the_line_writes_nothing() {
    let t = TempDir::new("app-profile-caps").expect("temp");
    let (stub, s1, app, entry, routes) = demo_with_system_one(
        &t,
        json!({"said_1": choice("other"), "said_2": choice("none")}),
    )
    .await;
    let long = format!(
        "Always {} name the page a figure is on.",
        "carefully ".repeat(30).trim_end()
    );
    assert!(long.chars().count() > cc_learning::NOTE_CHARS);
    let (asked, first, _) = turn(
        &stub,
        &app,
        &entry,
        &routes,
        &format!("{long} Who decided the opening date?"),
        None,
    )
    .await;
    assert!(asked.answer.is_some(), "the answer is given all the same");
    assert!(asked.taught.remembered.is_empty());
    assert_eq!(
        asked.taught.not_kept.as_deref(),
        Some(
            "Not remembered: a preference kept in your own words is at most 300 characters, and that sentence is longer. Say it more briefly to have it remembered."
        )
    );
    assert!(app.profile().expect("profile").notes.is_empty());

    // Under the line: a typed value at 0.69 and a sentence at 0.69 are heard as nothing.
    let under = |key: &str| json!({"type": "choice", "probabilities": {key: 0.69, "none": 0.31}});
    s1.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": {"said_1": under("length_short"), "said_2": under("other")}}),
    );
    let heard = heard_states(&s1).len();
    let (asked, second, _) = turn(
        &stub,
        &app,
        &entry,
        &routes,
        "Keep answers short. Never use tables.",
        Some(first),
    )
    .await;
    assert_eq!(heard_states(&s1).len(), heard + 1, "System One was asked");
    assert_eq!(asked.taught, Taught::default());
    let state = app.profile().expect("profile");
    assert!(state.typed.iter().all(|(_, v)| v.is_none()) && state.notes.is_empty());
    assert!(app.remembered_in(&entry.id).expect("said").is_empty());

    // At the line it is acted on (other words, so the reply is System One's and not a saved one).
    let at = |key: &str| json!({"type": "choice", "probabilities": {key: 0.7, "none": 0.3}});
    s1.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": {"said_1": at("length_short"), "said_2": at("other")}}),
    );
    let (asked, _, _) = turn(
        &stub,
        &app,
        &entry,
        &routes,
        "Keep answers brief. Never use charts.",
        Some(second),
    )
    .await;
    assert_eq!(asked.taught.remembered.len(), 2, "{:?}", asked.taught);
}

/// S104 (ADR 0090): marking a project Private takes back the sentences its turns taught the
/// profile, as it takes back what the project gave the person's other projects, and says so before:
/// kept word for word, one may say what the project is about. A typed value its turns set stays,
/// and so does a sentence said in another project. The sentence's words are left nowhere in the
/// person's file, and marking the project Shared again does not put it back.
#[tokio::test(flavor = "current_thread")]
async fn marking_a_project_private_takes_back_the_sentences_its_turns_taught() {
    let t = TempDir::new("app-profile-taken-back").expect("temp");
    let (stub, _s1, app, entry, routes) = demo_with_system_one(
        &t,
        json!({"said_1": choice("other"), "said_2": choice("length_short"), "said_3": choice("none")}),
    )
    .await;
    let question =
        "Always call the pool by its full name. Keep answers short. Who decided the opening date?";
    let (asked, _, _) = turn(&stub, &app, &entry, &routes, question, None).await;
    assert_eq!(asked.taught.remembered.len(), 2, "{:?}", asked.taught);
    // A sentence said in another project of theirs.
    cc_learning::Profile::new(app.person())
        .expect("profile")
        .remember(
            &cc_learning::PersonWords::message("Spell it the British way"),
            0,
            cc_learning::Heard::Free,
            cc_learning::Origin {
                project: "another",
                turn: Some(1),
                private: false,
            },
        )
        .expect("kept");
    assert_eq!(app.profile().expect("profile").notes.len(), 2);
    assert!(
        Sharing::Private
            .change_words("Demo")
            .ends_with("Preferences in your own words that its chat taught the app about you will be removed from About you.")
    );

    app.set_sharing(&entry.id, Sharing::Private)
        .expect("private");
    let state = app.profile().expect("profile");
    assert_eq!(
        state
            .notes
            .iter()
            .map(|n| n.text.as_str())
            .collect::<Vec<_>>(),
        ["Spell it the British way"]
    );
    assert_eq!(
        state
            .typed
            .iter()
            .filter_map(|(_, v)| *v)
            .collect::<Vec<_>>(),
        [Preference::LengthShort]
    );
    // The typed value keeps its undo in the thread; the sentence's words are in no row.
    let said = app.remembered_in(&entry.id).expect("said");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].1.words, "you like short answers");
    let left = app
        .person()
        .db()
        .rows(
            "SELECT count(*) FROM profile_change WHERE text LIKE '%full name%'
             UNION ALL SELECT count(*) FROM profile_note WHERE text LIKE '%full name%'",
            &[],
        )
        .expect("rows");
    assert!(left.iter().all(|r| r.int(0).expect("count") == 0));

    // Shared again: nothing is put back.
    app.set_sharing(&entry.id, Sharing::Shared).expect("shared");
    assert_eq!(app.profile().expect("profile").notes.len(), 1);
}

/// S104: a profile that cannot be read never costs the person their answer. The turn runs without
/// it and says so beside the answer, its question is not heard, saying why, and the project can
/// still be deleted. A turn that was stopped is not heard either.
#[tokio::test(flavor = "current_thread")]
async fn a_profile_that_cannot_be_read_never_costs_the_answer() {
    let t = TempDir::new("app-profile-unread").expect("temp");
    let (stub, s1, app, entry, routes) = demo_with_system_one(
        &t,
        json!({"said_1": choice("length_short"), "said_2": choice("none")}),
    )
    .await;
    // Stopped before it began: the turn ends stopped, and System One is not asked of its question.
    let stopped = cc_host::Cancel::new();
    stopped.cancel();
    let (asked, _) = app
        .ask_in_chat(
            &entry,
            "Keep answers short. Who decided the opening date?",
            &routes,
            None,
            |_| {},
            &stopped,
        )
        .await
        .expect("asked");
    assert!(asked.answer.is_none(), "{:?}", asked.outcome);
    assert_eq!(asked.taught, Taught::default());
    assert!(heard_states(&s1).is_empty(), "System One was not asked");

    // A value the app does not know, as a file from a later version might hold.
    app.set_preference("tone", Some("tone_formal"))
        .expect("set");
    app.person()
        .db()
        .exec(
            "UPDATE profile_field SET value = 'tone_sung' WHERE field = 'tone'",
            &[],
        )
        .expect("written");
    assert!(app.profile().is_err(), "About you says it cannot be read");
    let (asked, _, calls) = turn(
        &stub,
        &app,
        &entry,
        &routes,
        "Keep answers short. Who decided the opening date?",
        None,
    )
    .await;
    assert!(calls.iter().all(|c| !c.contains(HEAD)), "{calls:#?}");
    let answer = asked.answer.expect("the answer is given all the same");
    assert!(
        answer.caveats.iter().any(|c| c.starts_with(
            "What the app keeps about how you like work done could not be read, so this answer was written without it."
        )),
        "{:#?}",
        answer.caveats
    );
    // Its question was heard and what it taught written: only reading the whole profile fails.
    assert_eq!(asked.taught.remembered.len(), 1, "{:?}", asked.taught);
    // The project is deleted all the same, and its changes name it no more.
    app.delete_project(&entry.id).expect("deleted");
    assert!(app.projects().expect("list").is_empty());
    assert!(app.remembered_in(&entry.id).expect("said").is_empty());
}
