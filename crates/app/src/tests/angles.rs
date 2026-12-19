//! Story S119: angles and @angle (the Backlog's E16). A project holds copies of up to 4 angles
//! from the person's library: its primary module's default first, then the module's others in order,
//! the general angle giving way; taking another in at the cap asks which goes. A turn's @handle
//! addresses an angle, which always answers, its framing in the prompt's module-and-angle slot; with
//! none addressed, the plan's pick or the default answers. Every module, angle and file is invented.

use super::harness_page::{ANSWER, PLAN, demo};
use super::*;
use crate::angles::{
    ANGLE_CAP, PACK_OFF, ProjectAngle, handles_in, library, project_angles, swap_in,
};
use crate::modules::GENERAL_ANGLE;

/// An invented tier D module in the app's data folder, its angles given as JSON, with a prompt file
/// `tidy.md` beside its manifest.
fn add_module(app: &App, id: &str, angles: &str) {
    let dir = app.data_dir().added_modules().join(id);
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(
        dir.join("module.json"),
        format!(
            r#"{{"id":"{id}","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Invented {id}","about":"For invented notes.","overlays":[{{"name":"{id}.ITEM","refines":"TASK"}}],"angles":{angles}}}"#
        ),
    )
    .expect("manifest");
    std::fs::write(
        dir.join("tidy.md"),
        "Put every loose end in order, and name the ones left loose.",
    )
    .expect("prompt");
}

/// Two angles: `tidy` with its framing in a prompt file, and `review`, the default, in a line.
const JOTS: &str = r#"[{"id":"tidy","name":"Tidy","handle":"@tidy","chatFraming":"tidy.md"},
  {"id":"review","name":"Review","default":true,"handle":"@review","chatFraming":"Read it as a reviewer would, for what does not hold."}]"#;

fn ids(held: &[ProjectAngle]) -> Vec<String> {
    held.iter().map(|a| a.angle.id.clone()).collect()
}

fn open_app(t: &TempDir) -> App {
    App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
}

fn project(app: &App, t: &TempDir) -> cc_store::ProjectStore {
    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    let id = app.new_project("Notes", &folder).expect("made").id;
    app.open_project(&id).expect("store")
}

/// S119: a project with no module holds the general angle alone; a primary module adds its default
/// angle first and then its others in the manifest's order, the general angle last while there is
/// room; a module with more angles than the cap fills it, and the general angle gives way.
#[test]
fn a_project_holds_up_to_four_angles_its_primarys_default_first() {
    let t = TempDir::new("app-s119-fill").expect("temp");
    let app = open_app(&t);
    let store = project(&app, &t);
    let held = project_angles(app.modules(), &store).expect("angles");
    assert_eq!(ids(&held), [GENERAL_ANGLE]);
    assert!(held[0].default && held[0].off.is_none());

    add_module(&app, "jots", JOTS);
    app.modules().set(&store, "jots", true).expect("on");
    let held = project_angles(app.modules(), &store).expect("angles");
    assert_eq!(ids(&held), ["jots.review", "jots.tidy", GENERAL_ANGLE]);
    assert!(held[0].default && !held[1].default);
    assert_eq!(held[0].angle.handle, "@review");
    assert_eq!(
        held[1].angle.framing,
        "Put every loose end in order, and name the ones left loose."
    );

    add_module(
        &app,
        "many",
        r#"[{"id":"a","name":"A","handle":"@a"},{"id":"b","name":"B","handle":"@b"},{"id":"c","name":"C","default":true,"handle":"@c"}]"#,
    );
    app.modules().set(&store, "many", true).expect("on");
    let held = project_angles(app.modules(), &store).expect("angles");
    assert_eq!(held.len(), ANGLE_CAP);
    // Its default first, then its others in order: the general angle gave way to `a`, and the cap
    // stopped `b`.
    assert_eq!(ids(&held), ["jots.review", "jots.tidy", "many.c", "many.a"]);
    // The primary's default leads the list whichever joined first.
    app.modules().set_primary(&store, "many").expect("primary");
    let held = project_angles(app.modules(), &store).expect("angles");
    assert_eq!(ids(&held)[0], "many.c");
    assert!(held[0].default);
}

/// S119: taking an angle in at the cap asks which one goes, naming those held; named, it goes and the
/// new one takes its place, kept in the person's library. Under the cap it simply joins.
#[test]
fn taking_an_angle_in_at_the_cap_asks_which_goes() {
    let t = TempDir::new("app-s119-swap").expect("temp");
    let app = open_app(&t);
    let store = project(&app, &t);
    add_module(
        &app,
        "many",
        r#"[{"id":"a","name":"A","default":true,"handle":"@a"},{"id":"b","name":"B","handle":"@b"},{"id":"c","name":"C","handle":"@c"},{"id":"d","name":"D","handle":"@d"},{"id":"e","name":"E","handle":"@e"}]"#,
    );
    app.modules().set(&store, "many", true).expect("on");
    assert_eq!(
        ids(&project_angles(app.modules(), &store).expect("angles")),
        ["many.a", "many.b", "many.c", "many.d"]
    );
    let lib = library(app.modules(), app.person()).expect("library");
    let lib_ids: Vec<&str> = lib.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(
        lib_ids,
        [
            GENERAL_ANGLE,
            "many.a",
            "many.b",
            "many.c",
            "many.d",
            "many.e"
        ]
    );

    let full = swap_in(app.modules(), app.person(), &store, "many.e", None).expect_err("full");
    let entry = cc_catalogue::Catalogued::entry(&full);
    assert_eq!(entry.problem, "app/angles-full");
    assert_eq!(
        entry.message,
        "This project already holds 4 perspectives: A, B, C, D."
    );
    assert_eq!(entry.next_step, "Choose which one to swap out for it.");

    let held = swap_in(
        app.modules(),
        app.person(),
        &store,
        "many.e",
        Some("many.c"),
    )
    .expect("swapped");
    assert_eq!(ids(&held), ["many.a", "many.b", "many.e", "many.d"]);
    // The general angle swapped in, for the one the person names; the person chose it, so a module
    // switched on later does not push it out.
    let held = swap_in(
        app.modules(),
        app.person(),
        &store,
        GENERAL_ANGLE,
        Some("many.b"),
    )
    .expect("swapped");
    assert_eq!(ids(&held), ["many.a", "many.e", "many.d", GENERAL_ANGLE]);
    add_module(&app, "jots", JOTS);
    app.modules().set(&store, "jots", true).expect("on");
    assert!(
        ids(&project_angles(app.modules(), &store).expect("angles"))
            .contains(&GENERAL_ANGLE.to_string())
    );

    // The angle taken in is kept in the person's library, even once its module is gone.
    std::fs::remove_dir_all(app.data_dir().added_modules().join("many")).expect("gone");
    let lib = library(app.modules(), app.person()).expect("library");
    assert!(lib.iter().any(|a| a.id == "many.e" && a.name == "E"));
    assert!(!lib.iter().any(|a| a.id == "many.b"));
}

/// S119, the failures: an angle whose module is switched off in the project stays, greyed with "Its
/// pack is off in this project", and it is not offered to a turn.
#[test]
fn an_angle_whose_pack_is_off_is_greyed() {
    let t = TempDir::new("app-s119-off").expect("temp");
    let app = open_app(&t);
    let store = project(&app, &t);
    add_module(&app, "jots", JOTS);
    app.modules().set(&store, "jots", true).expect("on");
    app.modules().set(&store, "jots", false).expect("off");
    let held = project_angles(app.modules(), &store).expect("angles");
    assert_eq!(ids(&held), [GENERAL_ANGLE, "jots.review", "jots.tidy"]);
    assert_eq!(held[0].off, None);
    assert!(held[0].default);
    assert_eq!(held[1].off.as_deref(), Some(PACK_OFF));
    assert_eq!(PACK_OFF, "Its pack is off in this project");
    let (angles, said) =
        crate::angles::for_turn(app.modules(), &store, "@tidy, what is loose?").expect("turn");
    assert_eq!(angles.offered.len(), 1);
    assert!(angles.addressed.is_empty());
    assert_eq!(
        said,
        ["Tidy (@tidy) did not answer: its pack is off in this project."]
    );
}

/// S119: a handle starts a word; one inside an address is not one.
#[test]
fn handles_are_read_from_the_turns_words() {
    assert_eq!(
        handles_in("Mail jo@example.org: @Tidy, then (@review-x) and @tidy again; @ alone; @-"),
        ["@tidy", "@review-x"]
    );
    assert!(handles_in("No handle here.").is_empty());
}

/// Every text in a request of the core's steps to the chat host, joined: its messages' words as the
/// model reads them. The support check's own calls, which carry no task, are left out.
fn words_sent(stub: &StubServer) -> Vec<String> {
    fn texts(v: &serde_json::Value, out: &mut String) {
        match v {
            serde_json::Value::String(s) => {
                out.push_str(s);
                out.push('\n');
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| texts(x, out)),
            serde_json::Value::Object(o) => o.values().for_each(|x| texts(x, out)),
            _ => {}
        }
    }
    stub.requests()
        .iter()
        .filter(|r| r.path.contains("chat"))
        .map(|r| {
            let mut out = String::new();
            texts(&r.json()["messages"], &mut out);
            out
        })
        .filter(|w| w.contains("Task: "))
        .collect()
}

/// S119, criteria 1 and 2 through the app: a turn's @handle addresses the project's angle, whose
/// framing from its prompt file is in the steps that answer and which is kept as the run's angle; with
/// none addressed the default answers; the one angle the plan picked answers unasked.
#[tokio::test(flavor = "current_thread")]
async fn an_addressed_angle_answers_and_is_kept_on_its_run() {
    let t = TempDir::new("app-s119-ask").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let store = app.open_project(&entry.id).expect("store");
    add_module(&app, "jots", JOTS);
    app.modules().set(&store, "jots", true).expect("on");
    let ask = async |q: &str, plan: &str| {
        for reply in [plan, ANSWER, ANSWER] {
            stub.script_chat(ChatScript::answer(reply));
        }
        let before = words_sent(&stub).len();
        let run = app
            .ask(&entry, q, &routes, |_| {}, &cc_host::Cancel::new())
            .await
            .expect("asked")
            .answer
            .expect("a delivery")
            .run;
        let sent = words_sent(&stub)[before..].to_vec();
        (run, sent)
    };

    let (run, sent) = ask("@tidy who decided the opening date?", PLAN).await;
    let framing = "Answer from the perspective Tidy (@tidy). Its standing instructions for this turn:\nPut every loose end in order, and name the ones left loose.";
    assert!(sent.iter().all(|w| w.contains(framing)), "{sent:?}");
    assert!(sent.iter().all(|w| !w.contains("as a reviewer would")));
    let kept = app
        .framing_of_run(&entry.id, &run)
        .expect("framing")
        .expect("kept");
    assert_eq!(kept.angle, "jots.tidy");
    assert_eq!(kept.angles, ["jots.tidy"]);

    // None addressed, none picked: the default, the primary's, answers.
    let (run, sent) = ask("Who decided the opening date?", PLAN).await;
    assert!(
        sent[1..]
            .iter()
            .all(|w| w.contains("Answer from the perspective Review (@review)"))
    );
    assert!(sent[0].contains("- jots.tidy (Tidy, @tidy): Put every loose end in order"));
    assert_eq!(
        app.framing_of_run(&entry.id, &run)
            .expect("framing")
            .expect("kept")
            .angle,
        "jots.review"
    );

    // The one the plan picked answers unasked.
    let picked = r#"{"approach":"Find who decided the opening date.","look_for":["the decision"],"tools":["resolve","neighbourhood"],"angles":["jots.tidy"]}"#;
    let (run, sent) = ask("Who set the opening date?", picked).await;
    assert!(sent[1..].iter().all(|w| w.contains(framing)));
    assert_eq!(
        app.framing_of_run(&entry.id, &run)
            .expect("framing")
            .expect("kept")
            .angles,
        ["jots.tidy"]
    );

    // Two addressed answer one section each, in the order typed.
    let (run, sent) = ask("@review and @tidy: who decided the opening date?", PLAN).await;
    assert!(sent.last().expect("sent").contains(
        "Answer from each of these 2 perspectives in turn, as one section each, in this order: Review, Tidy."
    ));
    assert_eq!(
        app.framing_of_run(&entry.id, &run)
            .expect("framing")
            .expect("kept")
            .angles,
        ["jots.review", "jots.tidy"]
    );
}

/// S413: where a project holds more than its default perspective and the person addressed none,
/// System One picks the one the task is best answered from, sure at its line; the plan, which
/// carried that pick, is not asked for. The perspective picked frames the writing and is kept on the
/// run, and the answer says who picked it.
#[tokio::test(flavor = "current_thread")]
async fn system_one_picks_the_perspective_and_no_plan_is_asked_for() {
    let t = TempDir::new("app-s413-angle").expect("temp");
    let (app, entry, stub, s1) = super::pick::project(&t, "look_up").await;
    let store = app.open_project(&entry.id).expect("store");
    add_module(&app, "jots", JOTS);
    app.modules().set(&store, "jots", true).expect("on");
    drop(store);
    s1.answer_instructed(
        "Which one perspective",
        &serde_json::json!({"type": "choice", "choice": "jots.tidy",
            "probabilities": {"jots.tidy": 0.93, "none": 0.07}, "confidence": 0.9}),
    );
    let routes = app.routes(app.ask_level(&entry)).await.expect("routes");
    stub.script_chat(ChatScript::answer(
        r#"{"step":"final_answer","claims":[],"caveats":["The folder was looked at."]}"#,
    ));
    let from = app.cache().trace().len();
    let before = words_sent(&stub).len();
    let asked = app
        .ask(
            &entry,
            "What does the folder say about the delay?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    assert!(
        matches!(asked.outcome, cc_core::Outcome::Delivered { .. }),
        "{:?}",
        asked.outcome
    );
    let trace = app.cache().trace().split_off(from);
    assert_eq!(
        cc_models::paths::asked_for(&trace, "plan").0,
        0,
        "{trace:?}"
    );
    let sent = words_sent(&stub)[before..].to_vec();
    assert!(
        sent.iter()
            .all(|w| w.contains("Answer from the perspective Tidy (@tidy)")),
        "the writing is framed by the perspective picked: {sent:?}"
    );
    let answer = asked.answer.expect("an answer");
    assert_eq!(
        app.framing_of_run(&entry.id, &answer.run)
            .expect("framing")
            .expect("kept")
            .angles,
        ["jots.tidy"]
    );
}
