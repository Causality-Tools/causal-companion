//! Story S118: modules in a project (E16-Modules-and-Angles.md). A project with no module runs on the
//! base ontology and the general angle, kept on its runs; when files arrive, System One suggests the
//! modules that fit on one card, and the best accepted becomes primary, the rest secondary; a better
//! fit later is offered once, and a decline is remembered. Every module and file here is invented.

use super::harness_page::{ANSWER, PLAN, demo};
use super::*;
use crate::modules::{Framing, GENERAL_ANGLE, OFFER_LINE, Role, Suggestion, roles};
use serde_json::json;

fn manifest(id: &str, about: &str, extra: &str) -> String {
    format!(
        r#"{{"id":"{id}","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Invented {id}","about":"{about}","overlays":[{{"name":"{id}.ITEM","refines":"TASK"}}]{extra}}}"#
    )
}

/// Adds an invented tier D module to the app's data folder.
fn add_module(app: &App, id: &str, about: &str, extra: &str) {
    let dir = app.data_dir().added_modules().join(id);
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(dir.join("module.json"), manifest(id, about, extra)).expect("manifest");
}

/// System One's answer to the suggestion's question, the probability of each option.
fn fits(probabilities: serde_json::Value) -> serde_json::Value {
    json!({"pack": {"type": "choice", "probabilities": probabilities}})
}

/// The suggestion's requests to System One so far.
fn asked(s1: &StubServer) -> Vec<serde_json::Value> {
    s1.requests()
        .iter()
        .filter(|r| r.path == "/v1/systemone")
        .map(|r| r.json())
        .filter(|v| v["questions"].get("pack").is_some())
        .collect()
}

/// An app with three invented modules, a System One host answering `said`, and a project over a folder
/// of two notes, not yet mapped.
async fn setup(t: &TempDir, said: serde_json::Value) -> (App, StubServer, String, PathBuf) {
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    add_module(&app, "jots", "For a folder of jotted notes.", "");
    add_module(&app, "tallies", "For a folder of counts kept by hand.", "");
    add_module(&app, "marks", "For a folder of marked-up drafts.", "");
    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("monday.md"),
        "# Monday\n\nJotted: buy string, call the plumber.",
    )
    .expect("note");
    std::fs::write(folder.join("count.txt"), "Birds at the feeder: 4, 7, 2.").expect("note");
    let s1 = system_one_host("pplx-decider-flash:4b", said).await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("s1");
    let id = app.new_project("Notes", &folder).expect("made").id;
    (app, s1, id, folder)
}

fn names(s: &Suggestion) -> Vec<String> {
    match s {
        Suggestion::Offer { modules, .. } => modules.iter().map(|m| m.name.clone()).collect(),
        _ => Vec::new(),
    }
}

/// S118, criterion 1: a project with no module asks on the base ontology alone, and its run keeps the
/// general angle and no module; once a module whose manifest gives a default angle is its primary, a
/// run keeps that angle and the module.
#[tokio::test(flavor = "current_thread")]
async fn a_project_with_no_module_runs_on_the_base_ontology_and_the_general_angle() {
    let t = TempDir::new("app-s118-general").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let store = app.open_project(&entry.id).expect("store");
    assert_eq!(
        app.modules().ontology_of(&store).expect("ontology"),
        cc_graph::Ontology::base()
    );
    let ask = async |q: &str| {
        for reply in [PLAN, ANSWER, ANSWER] {
            stub.script_chat(ChatScript::answer(reply));
        }
        app.ask(&entry, q, &routes, |_| {}, &cc_host::Cancel::new())
            .await
            .expect("asked")
            .answer
            .expect("a delivery")
            .run
    };
    let run = ask("Who decided the opening date?").await;
    assert_eq!(
        app.framing_of_run(&entry.id, &run).expect("framing"),
        Some(Framing {
            angle: GENERAL_ANGLE.to_string(),
            modules: Vec::new(),
            angles: vec![GENERAL_ANGLE.to_string()],
        })
    );

    add_module(
        &app,
        "jots",
        "For a folder of jotted notes.",
        r#","angles":[{"id":"tidy","name":"Tidy","handle":"@tidy"},{"id":"review","name":"Review","default":true,"handle":"@review"}]"#,
    );
    add_module(&app, "tallies", "For a folder of counts.", "");
    app.modules().set(&store, "tallies", true).expect("on");
    // A secondary sets no angle; the first module on is the primary, and one with no default angle
    // leaves the general one.
    assert_eq!(
        app.modules().framing(&store).expect("framing").angle,
        GENERAL_ANGLE
    );
    app.modules().set_primary(&store, "jots").expect("primary");
    let run = ask("Who decided the opening date, again?").await;
    assert_eq!(
        app.framing_of_run(&entry.id, &run).expect("framing"),
        Some(Framing {
            angle: "jots.review".to_string(),
            modules: vec!["jots".to_string(), "tallies".to_string()],
            angles: vec!["jots.review".to_string()],
        })
    );
}

/// S118: at most one primary. The first module on is the primary, any after it secondary; making
/// another the primary keeps the first on as a secondary; a second primary is refused by the file.
#[test]
fn a_project_has_at_most_one_primary_module() {
    let t = TempDir::new("app-s118-roles").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    add_module(&app, "jots", "For jotted notes.", "");
    add_module(&app, "tallies", "For counts.", "");
    let (_p, store) = cc_store::testing::temp_project("s118-roles").expect("project");
    app.modules().set(&store, "jots", true).expect("on");
    app.modules().set(&store, "tallies", true).expect("on");
    assert_eq!(
        roles(&store).expect("roles"),
        [
            ("jots".to_string(), Role::Primary),
            ("tallies".to_string(), Role::Secondary)
        ]
    );
    app.modules()
        .set_primary(&store, "tallies")
        .expect("primary");
    assert_eq!(
        roles(&store).expect("roles"),
        [
            ("tallies".to_string(), Role::Primary),
            ("jots".to_string(), Role::Secondary)
        ]
    );
    assert!(
        store
            .db()
            .exec(
                "UPDATE project_module SET role = 'primary' WHERE name = 'jots'",
                &[]
            )
            .is_err(),
        "two primaries are refused"
    );
    assert!(app.modules().set_primary(&store, "nothing-here").is_err());
}

/// S118, criterion 2: files arriving ask System One once, from their names and opening text, over the
/// modules' descriptions; the card offers those over the line, best first, and nothing is switched on
/// until the person accepts. The best accepted becomes primary, the rest secondary, and one offered
/// but not accepted is declined.
#[tokio::test(flavor = "current_thread")]
async fn files_arriving_bring_one_card_and_the_best_accepted_becomes_primary() {
    let t = TempDir::new("app-s118-card").expect("temp");
    let (app, s1, id, _) = setup(
        &t,
        fits(json!({"jots": 0.55, "tallies": 0.3, "marks": 0.1, "(none)": 0.05})),
    )
    .await;
    let card = app.suggest_modules(&id).await.expect("suggested");
    assert_eq!(
        names(&card),
        ["jots", "tallies"],
        "over the line, best first"
    );
    assert!(matches!(card, Suggestion::Offer { adds: false, .. }));
    assert!(
        card.words()
            .contains("the best match becomes the Main pack")
    );
    let sent = asked(&s1);
    assert_eq!(sent.len(), 1);
    let state = sent[0]["state"].as_str().expect("state");
    assert!(
        state.contains("monday.md") && state.contains("buy string"),
        "{state}"
    );
    assert!(state.contains("count.txt") && state.contains("Birds at the feeder"));
    let criteria = &sent[0]["questions"]["pack"]["criteria"];
    assert!(
        criteria["jots"]
            .as_str()
            .is_some_and(|c| c.contains("For a folder of jotted notes."))
    );
    assert!(criteria.get("(none)").is_some());
    let store = app.open_project(&id).expect("store");
    assert!(
        crate::modules::active(&store).expect("on").is_empty(),
        "nothing unasked"
    );

    // The card waits: asking again asks nothing and shows the same card.
    assert_eq!(app.suggest_modules(&id).await.expect("again"), card);
    assert_eq!(asked(&s1).len(), 1);
    assert_eq!(
        crate::modules::suggestion(app.modules(), &store).expect("card"),
        card
    );

    // A pack not on the card is refused, and nothing changes.
    assert!(crate::modules::accept(app.modules(), &store, &["marks".to_string()]).is_err());
    // Accepted in either order, the better fit is the primary.
    crate::modules::accept(
        app.modules(),
        &store,
        &["tallies".to_string(), "jots".to_string()],
    )
    .expect("accepted");
    assert_eq!(
        roles(&store).expect("roles"),
        [
            ("jots".to_string(), Role::Primary),
            ("tallies".to_string(), Role::Secondary)
        ]
    );
    assert_eq!(
        crate::modules::suggestion(app.modules(), &store).expect("card"),
        Suggestion::Nothing
    );
}

/// S118, criterion 2: of the modules on the card, the best one accepted is the primary: accepting only
/// the second makes it primary, and the first is declined.
#[tokio::test(flavor = "current_thread")]
async fn the_best_accepted_module_is_primary_and_the_rest_are_declined() {
    let t = TempDir::new("app-s118-some").expect("temp");
    let (app, _s1, id, _) = setup(
        &t,
        fits(json!({"jots": 0.5, "tallies": 0.4, "(none)": 0.1})),
    )
    .await;
    app.suggest_modules(&id).await.expect("suggested");
    let store = app.open_project(&id).expect("store");
    crate::modules::accept(app.modules(), &store, &["tallies".to_string()]).expect("accepted");
    assert_eq!(
        roles(&store).expect("roles"),
        [("tallies".to_string(), Role::Primary)]
    );
    let state: String = store
        .db()
        .rows("SELECT state FROM module_offer WHERE name = 'jots'", &[])
        .expect("rows")[0]
        .text(0)
        .expect("state")
        .to_string();
    assert_eq!(state, "declined");
}

/// S118, criterion 3: once a project uses a module, a module that fits newly arrived files better than
/// it is offered alone, as Also used; accepted, it joins as a secondary and the primary stays. A module
/// that fits less well is not offered, and one declined is never offered again, so nothing is asked.
#[tokio::test(flavor = "current_thread")]
async fn a_better_fit_later_is_offered_once_and_a_decline_is_remembered() {
    let t = TempDir::new("app-s118-drift").expect("temp");
    let (app, s1, id, folder) = setup(
        &t,
        fits(json!({"jots": 0.8, "tallies": 0.1, "(none)": 0.1})),
    )
    .await;
    app.suggest_modules(&id).await.expect("suggested");
    let store = app.open_project(&id).expect("store");
    crate::modules::accept(app.modules(), &store, &["jots".to_string()]).expect("accepted");
    // tallies was under the line, so it was not offered: it can still be offered later.
    assert_eq!(
        roles(&store).expect("roles"),
        [("jots".to_string(), Role::Primary)]
    );

    // New files, which fit marks less well than jots: nothing offered.
    s1.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": fits(json!({"jots": 0.6, "tallies": 0.1, "marks": 0.3}))}),
    );
    std::fs::write(folder.join("tuesday.md"), "More jotted notes.").expect("file");
    assert_eq!(
        app.suggest_modules(&id).await.expect("asked"),
        Suggestion::Nothing
    );
    assert_eq!(asked(&s1).len(), 2);
    // Nothing new arrived: nothing asked.
    app.suggest_modules(&id).await.expect("not asked");
    assert_eq!(asked(&s1).len(), 2);

    // Files that fit marks better than jots: marks offered alone, as Also used.
    s1.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": fits(json!({"jots": 0.2, "tallies": 0.3, "marks": 0.45, "(none)": 0.05}))}),
    );
    std::fs::write(folder.join("draft.md"), "A marked-up draft.").expect("file");
    let card = app.suggest_modules(&id).await.expect("offered");
    assert_eq!(names(&card), ["marks"], "the better fit alone");
    assert!(matches!(card, Suggestion::Offer { adds: true, .. }));
    assert!(
        card.words()
            .contains("Add it as Also used? You are asked once.")
    );
    crate::modules::decline(&store).expect("declined");
    assert_eq!(
        crate::modules::suggestion(app.modules(), &store).expect("card"),
        Suggestion::Nothing
    );

    // More such files: marks is never offered again; tallies, never offered, is the one asked about.
    std::fs::write(folder.join("draft2.md"), "Another marked-up draft.").expect("file");
    s1.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": fits(json!({"jots": 0.2, "tallies": 0.5, "(none)": 0.3}))}),
    );
    let card = app.suggest_modules(&id).await.expect("offered");
    assert_eq!(names(&card), ["tallies"]);
    let last = asked(&s1).pop().expect("asked");
    assert!(
        last["questions"]["pack"]["criteria"].get("marks").is_none(),
        "a declined module is not asked about"
    );
    crate::modules::accept(app.modules(), &store, &["tallies".to_string()]).expect("accepted");
    assert_eq!(
        roles(&store).expect("roles"),
        [
            ("jots".to_string(), Role::Primary),
            ("tallies".to_string(), Role::Secondary)
        ],
        "the primary stays"
    );

    // New files again: the modules on and those never offered, the ones the app carries, are asked
    // about; marks never again. Nothing fits better, so no card.
    let carried: Vec<String> = crate::modules::Modules::carried()
        .available()
        .expect("carried")
        .into_iter()
        .map(|m| m.name)
        .collect();
    std::fs::write(folder.join("draft3.md"), "A third draft.").expect("file");
    assert_eq!(
        app.suggest_modules(&id).await.expect("nothing"),
        Suggestion::Nothing
    );
    let last = asked(&s1).pop().expect("asked");
    let options: Vec<String> = last["questions"]["pack"]["criteria"]
        .as_object()
        .expect("criteria")
        .keys()
        .cloned()
        .collect();
    let mut expected = vec!["(none)".to_string(), "jots".into(), "tallies".into()];
    expected.extend(carried.iter().cloned());
    expected.sort();
    assert_eq!(options, expected);

    // Once every module is on or has been offered, new files ask nothing.
    for name in &carried {
        store
            .db()
            .exec(
                "INSERT INTO module_offer (name, fit, state, offered_at) VALUES (?1, 0, 'declined', 0)",
                &[name.clone().into()],
            )
            .expect("declined");
    }
    let before = asked(&s1).len();
    std::fs::write(folder.join("draft4.md"), "A fourth draft.").expect("file");
    assert_eq!(
        app.suggest_modules(&id).await.expect("nothing"),
        Suggestion::Nothing
    );
    assert_eq!(asked(&s1).len(), before);
}

/// S118, failures: with no module over the line the card says so and the project goes on with the
/// general angle; with no System One model it says "Choose a pack yourself" and what the suggestion
/// needs, and asks again once one is there.
#[tokio::test(flavor = "current_thread")]
async fn no_fit_and_no_system_one_are_said_on_the_card() {
    let t = TempDir::new("app-s118-none").expect("temp");
    let (app, s1, id, _) = setup(
        &t,
        fits(json!({"jots": OFFER_LINE - 0.05, "(none)": 1.05 - OFFER_LINE})),
    )
    .await;
    let card = app.suggest_modules(&id).await.expect("asked");
    assert_eq!(card, Suggestion::NoneFits);
    assert_eq!(card.words(), crate::modules::NONE_FITS);
    let store = app.open_project(&id).expect("store");
    crate::modules::decline(&store).expect("put away");
    assert_eq!(
        crate::modules::suggestion(app.modules(), &store).expect("card"),
        Suggestion::Nothing
    );
    drop(s1);

    // A project with no System One host to use.
    let t2 = TempDir::new("app-s118-cannot").expect("temp");
    let app = App::open(
        t2.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    add_module(&app, "jots", "For jotted notes.", "");
    let folder = t2.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("a.md"), "A note.").expect("note");
    let id = app.new_project("Notes", &folder).expect("made").id;
    let card = app.suggest_modules(&id).await.expect("said");
    assert!(matches!(card, Suggestion::Cannot { .. }), "{card:?}");
    assert!(
        card.words().starts_with(
            "Choose a pack yourself: the suggestion needs a System One decision model"
        ),
        "{}",
        card.words()
    );
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        fits(json!({"jots": 0.9, "(none)": 0.1})),
    )
    .await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("s1");
    assert_eq!(
        names(&app.suggest_modules(&id).await.expect("asked")),
        ["jots"]
    );
}

/// What the suggestion knows files by: their names, so a new file changes it and nothing else does.
#[test]
fn files_arriving_change_what_the_suggestion_was_asked_from() {
    let t = TempDir::new("app-s118-files").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let folder = t.path().join("notes");
    std::fs::create_dir_all(folder.join(".hidden")).expect("folder");
    std::fs::write(folder.join("a.md"), "First   note,\n\nspread out.").expect("note");
    std::fs::write(folder.join(".hidden/b.md"), "Hidden.").expect("note");
    let id = app.new_project("Notes", &folder).expect("made").id;
    let store = app.open_project(&id).expect("store");
    let (files, before) = crate::modules::files_of(&store).expect("files");
    assert_eq!(
        files,
        [("a.md".to_string(), "First note, spread out.".to_string())]
    );
    assert_eq!(crate::modules::files_of(&store).expect("files").1, before);
    std::fs::write(folder.join("b.pdf"), "not read as text").expect("file");
    let (files, after) = crate::modules::files_of(&store).expect("files");
    assert_ne!(after, before);
    assert!(files.contains(&("b.pdf".to_string(), String::new())));
}

/// An app with the invented module `jots` added, and a project file with no module on.
fn pin_setup(t: &TempDir) -> (App, cc_store::ProjectStore) {
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    add_module(&app, "jots", "For jotted notes.", "");
    let (_p, store) = cc_store::testing::temp_project("s311-pin").expect("project");
    (app, store)
}

/// S311: a module switched on for a project keeps, on its row, the version and the hash the module had
/// at that moment.
#[test]
fn switching_a_module_on_records_its_version_and_hash() {
    let t = TempDir::new("app-s311-recorded").expect("temp");
    let (app, store) = pin_setup(&t);
    app.modules().set(&store, "jots", true).expect("on");
    let loaded = app.modules().loaded_modules();
    let jots = loaded
        .iter()
        .find(|l| l.manifest().id == "jots")
        .expect("jots loads");
    let rows = store
        .db()
        .rows(
            "SELECT version, hash FROM project_module WHERE name = 'jots'",
            &[],
        )
        .expect("the row says what was switched on");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].opt_text(0).expect("version"), Some("1.0.0"));
    assert_eq!(
        rows[0].opt_text(1).expect("hash"),
        Some(jots.pin().as_str())
    );
}

/// S311: a module's pin is its content alone. How Reference renders it, which an app update may change,
/// is in the hash its Reference is rendered from and never in the pin, so a new renderer renders every
/// Reference again and leaves every pin the same.
#[test]
fn a_new_reference_renderer_renders_again_and_leaves_the_pin_the_same() {
    let t = TempDir::new("app-s311-renderer").expect("temp");
    let (app, store) = pin_setup(&t);
    app.modules().set(&store, "jots", true).expect("on");
    crate::module_reference::render_all(
        app.person(),
        &app.modules().loaded_modules(),
        "2026-11-24T00:00:00Z",
    )
    .expect("rendered");
    let stamped = cc_codex::Reference::new(app.person())
        .expect("reference")
        .hash_of("jots")
        .expect("hash")
        .expect("rendered");
    let pin = pin_of(&app, &store);
    assert_ne!(pin.hash.as_deref(), Some(stamped.as_str()));
    let loaded = app.modules().loaded_modules();
    let jots = loaded
        .iter()
        .find(|l| l.manifest().id == "jots")
        .expect("jots loads");
    let next = crate::module_reference::rendered_from("reference renderer 2", jots);
    assert_ne!(next, stamped, "a new renderer renders its Reference again");
    assert_eq!(pin.hash, Some(jots.pin()));
    assert_eq!(pin.now, crate::modules::Pinned::Same);
}

/// What the project says of `jots` now: its pinned version and hash and how the module compares.
fn pin_of(app: &App, store: &cc_store::ProjectStore) -> crate::modules::Pin {
    let pins = app.modules().pins(store).expect("pins");
    assert_eq!(pins.len(), 1, "{pins:?}");
    pins.into_iter().next().expect("one pin")
}

/// S311: the project can tell whether a module it uses is still the one it switched on. It is the same
/// after switching on; changed once the module's content or its version changes under the project;
/// pinned afresh when it is switched off and on again; and gone when the module no longer loads.
#[test]
fn a_project_tells_whether_a_module_changed_since_it_was_switched_on() {
    use crate::modules::Pinned;
    let t = TempDir::new("app-s311-drift").expect("temp");
    let (app, store) = pin_setup(&t);
    app.modules().set(&store, "jots", true).expect("on");
    let first = pin_of(&app, &store);
    assert_eq!(first.name, "jots");
    assert_eq!(first.version.as_deref(), Some("1.0.0"));
    assert_eq!(first.now, Pinned::Same);

    // The module's content changes, its version kept.
    add_module(&app, "jots", "For jotted notes, now with dates.", "");
    let changed = pin_of(&app, &store);
    assert_eq!(changed.now, Pinned::Changed);
    assert_eq!(changed.hash, first.hash, "the pin is what was switched on");

    // Its version changes too.
    let dir = app.data_dir().added_modules().join("jots");
    let json = manifest("jots", "For jotted notes, now with dates.", "").replace("1.0.0", "1.1.0");
    std::fs::write(dir.join("module.json"), json).expect("manifest");
    assert_eq!(pin_of(&app, &store).now, Pinned::Changed);

    // Switched off and on again, the pin is written afresh.
    app.modules().set(&store, "jots", false).expect("off");
    app.modules().set(&store, "jots", true).expect("on");
    let again = pin_of(&app, &store);
    assert_eq!(again.version.as_deref(), Some("1.1.0"));
    assert_eq!(again.now, Pinned::Same);

    // The module is removed from the data folder.
    std::fs::remove_dir_all(&dir).expect("removed");
    assert_eq!(pin_of(&app, &store).now, Pinned::Gone);
}

/// S311: a module switched on before the pin was kept has neither a version nor a hash, and says it
/// was not recorded rather than claiming the module as it is now.
#[test]
fn a_module_switched_on_before_pins_were_kept_was_not_recorded() {
    use crate::modules::Pinned;
    let t = TempDir::new("app-s311-old").expect("temp");
    let (app, store) = pin_setup(&t);
    let steps = crate::MIGRATIONS.1;
    let at = steps
        .iter()
        .position(|s| *s == crate::modules::PIN_STEP)
        .expect("the pin is a step");
    store
        .migrate(("app", &steps[..at]))
        .expect("migrated to before the pin");
    store
        .db()
        .exec(
            "INSERT INTO project_module (name, role) VALUES ('jots', 'primary')",
            &[],
        )
        .expect("an old row");
    let old = pin_of(&app, &store);
    assert_eq!((old.version, old.hash), (None, None));
    assert_eq!(old.now, Pinned::NotRecorded);
}

/// An app whose added module `jots` names its extraction guidance as a file, switched on for a project.
fn guided_setup(t: &TempDir) -> (App, cc_store::ProjectStore, PathBuf) {
    let (app, store) = pin_setup(t);
    let dir = app.data_dir().added_modules().join("jots");
    add_module(&app, "jots", "For jotted notes.", GUIDED);
    std::fs::write(dir.join("guidance.md"), "Read each jot as one task.").expect("guidance");
    app.modules().set(&store, "jots", true).expect("on");
    (app, store, dir)
}

/// The manifest field naming `jots`'s guidance file.
const GUIDED: &str = r#","extraction":{"guidance":"guidance.md"}"#;

/// S317: a module the person added changes when its manifest is edited.
#[test]
fn an_added_module_changes_when_its_manifest_is_edited() {
    use crate::modules::Pinned;
    let t = TempDir::new("app-s317-manifest").expect("temp");
    let (app, store, _dir) = guided_setup(&t);
    assert_eq!(pin_of(&app, &store).now, Pinned::Same);
    add_module(&app, "jots", "For jotted notes, now with dates.", GUIDED);
    assert_eq!(pin_of(&app, &store).now, Pinned::Changed);
}

/// S317: a module the person added is pinned on what a run reads of it, so editing only a file its
/// manifest names, its guidance, is a change; a file in its folder the app never reads, such as an
/// editor's backup, is not.
#[test]
fn an_added_module_changes_when_only_a_file_it_names_is_edited() {
    use crate::modules::Pinned;
    let t = TempDir::new("app-s317-guidance").expect("temp");
    let (app, store, dir) = guided_setup(&t);
    assert_eq!(pin_of(&app, &store).now, Pinned::Same);

    std::fs::write(dir.join("guidance.md~"), "An editor's backup.").expect("backup");
    assert_eq!(pin_of(&app, &store).now, Pinned::Same, "a backup file");

    std::fs::write(dir.join("guidance.md"), "Read each jot as two tasks.").expect("guidance");
    assert_eq!(pin_of(&app, &store).now, Pinned::Changed, "the guidance");
}

/// Copies the folder `from` into `to`, returning each file's path inside it, with `/`.
fn copy_folder(from: &Path, to: &Path) -> Vec<String> {
    let mut files = Vec::new();
    std::fs::create_dir_all(to).expect("folder");
    for e in std::fs::read_dir(from).expect("read").flatten() {
        let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        if path.is_dir() {
            let inner = copy_folder(&path, &to.join(&name));
            files.extend(inner.into_iter().map(|f| format!("{name}/{f}")));
        } else {
            std::fs::copy(&path, to.join(&name)).expect("copy");
            files.push(name);
        }
    }
    files.sort();
    files
}

/// S317, S311: a module the person added is pinned on what the app reads of it. Over every file in the
/// worked example's folder, and a stray one beside them, editing the file changes the module's pin
/// exactly when it changes what the app is handed of the module: its manifest, guidance, harness,
/// angles and document types. A file it names that the app does not read, such as its Reference prose,
/// changes neither.
#[test]
fn an_added_modules_pin_changes_exactly_when_what_the_app_reads_of_it_changes() {
    use crate::modules::{Modules, Pinned, Registry};
    let t = TempDir::new("app-s317-every-file").expect("temp");
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/examples/student-research");
    let added = t.path().join("modules");
    let dir = added.join("student-research");
    let mut files = copy_folder(&example, &dir);
    let stray = "prompts/extraction-guidance.md~";
    std::fs::write(dir.join(stray), "An editor's backup.").expect("stray");
    files.push(stray.to_string());
    let modules = Modules::new(&added, Registry::new());
    let (_p, store) = cc_store::testing::temp_project("s317-every-file").expect("project");
    let id = "student-research";
    let handed = || {
        let loaded = modules.loaded_modules();
        let l = loaded
            .iter()
            .find(|l| l.manifest().id == id)
            .expect("loads");
        let ontology = crate::modules::ontology_from(&loaded, &[id.to_string()]).expect("ontology");
        format!(
            "{:?}",
            (
                l.manifest(),
                ontology.guidance(),
                &l.harness,
                l.angles(),
                l.document_types()
            )
        )
    };
    let pinned = || modules.pins(&store).expect("pins").remove(0).now;
    let mut read = Vec::new();
    for file in &files {
        modules.set(&store, id, false).expect("off");
        modules.set(&store, id, true).expect("pinned afresh");
        assert_eq!(pinned(), Pinned::Same, "{file}");
        let before = handed();
        let path = dir.join(file);
        let mut bytes = std::fs::read(&path).expect("read");
        if file == "module.json" {
            bytes = String::from_utf8(bytes)
                .expect("text")
                .replace("For literature reviews", "For reviews")
                .into_bytes();
        } else {
            bytes.extend_from_slice(b"\nEdited.\n");
        }
        std::fs::write(&path, bytes).expect("edited");
        let moved = handed() != before;
        assert_eq!(
            pinned(),
            if moved { Pinned::Changed } else { Pinned::Same },
            "{file}: what the app is handed changed: {moved}"
        );
        if moved {
            read.push(file.as_str());
        }
    }
    // The fixture holds every kind of file a manifest names that the app reads.
    assert_eq!(
        read,
        [
            "harness/tools.md",
            "module.json",
            "prompts/extraction-guidance.md",
            "prompts/paper-summary.md",
            "prompts/review-angle.md",
            "recipes/citation-trail.md",
            "skills/research/SKILL.md",
            "templates/review.dotx",
        ]
    );
}

/// S317: loading an added module, as every turn does, keeps no template's bytes: its pin covers each
/// template by a hash taken as the file is read, and the bytes are read again only where a document
/// type is copied in, refused when they are not the bytes pinned.
#[test]
fn loading_an_added_module_keeps_its_templates_hash_not_its_bytes() {
    use crate::modules::{Modules, Registry};
    let t = TempDir::new("app-s317-template").expect("temp");
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/examples/student-research");
    let added = t.path().join("modules");
    let dir = added.join("student-research");
    copy_folder(&example, &dir);
    let file = "templates/review.dotx";
    let modules = Modules::new(&added, Registry::new());
    let loaded = modules.loaded_modules();
    let l = loaded
        .iter()
        .find(|l| l.manifest().id == "student-research")
        .expect("loads");
    assert!(!l.holds(file), "the template's bytes are not held");
    let template = |types: Vec<crate::doc_types::DocumentType>| {
        types
            .into_iter()
            .find_map(|t| t.template)
            .expect("a type with its template")
    };
    let on_disk = std::fs::read(dir.join(file)).expect("template");
    let handed = template(l.document_types().expect("read"));
    assert_eq!(handed.bytes, on_disk, "where it is used, the file's bytes");

    // An edit that keeps its size is refused by its hash alone. Its modified time is set on, as a
    // file system with coarse times may not move it, so loading again reads it through.
    let mut flipped = on_disk.clone();
    let at = flipped.len() / 2;
    flipped[at] ^= 0xff;
    let path = dir.join(file);
    let was = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .expect("modified");
    std::fs::write(&path, &flipped).expect("flipped");
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|f| f.set_modified(was + std::time::Duration::from_secs(60)))
        .expect("modified time set on");
    let refused = l
        .document_types()
        .expect_err("bytes of the same size its pin does not cover are not handed over");
    let words = refused.entry().message;
    assert!(
        words.contains("student-research") && words.contains(file),
        "{words}"
    );
    let reloaded = modules.loaded_modules();
    let flipped_in = reloaded
        .iter()
        .find(|l| l.manifest().id == "student-research")
        .expect("loads again");
    assert_ne!(
        flipped_in.pin(),
        l.pin(),
        "the pin covers an edit of the same size"
    );
    flipped_in
        .document_types()
        .expect("the bytes it pins are handed over");

    let mut other = on_disk.clone();
    other.extend_from_slice(b"\nEdited.\n");
    std::fs::write(dir.join(file), &other).expect("edited");
    let refused = l
        .document_types()
        .expect_err("bytes its pin does not cover are not handed over");
    let words = refused.entry().message;
    assert!(
        words.contains("student-research") && words.contains(file),
        "{words}"
    );
    let reloaded = modules.loaded_modules();
    let again = reloaded
        .iter()
        .find(|l| l.manifest().id == "student-research")
        .expect("loads again");
    assert_ne!(again.pin(), l.pin(), "the pin covers the edit");
    assert_eq!(template(again.document_types().expect("read")).bytes, other);
}

/// S317: a template swapped for a pipe after its folder was looked at, and before it is read again as
/// its type is copied in, is refused without waiting for something to write to the pipe: the file is
/// opened without blocking and read only when what was opened is a plain file.
#[cfg(unix)]
#[test]
fn a_template_swapped_for_a_pipe_is_refused_without_waiting_on_it() {
    use crate::modules::{BEFORE_OPEN, Modules, Registry};
    let t = TempDir::new("app-s317-pipe").expect("temp");
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/examples/student-research");
    let added = t.path().join("modules");
    let dir = added.join("student-research");
    copy_folder(&example, &dir);
    let file = "templates/review.dotx";
    let path = dir.join(file);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let modules = Modules::new(&added, Registry::new());
        let loaded = modules.loaded_modules();
        let l = loaded
            .iter()
            .find(|l| l.manifest().id == "student-research")
            .expect("loads");
        BEFORE_OPEN.with(|b| {
            *b.borrow_mut() = Some(Box::new(move |p: &Path| {
                if p.ends_with(file) {
                    std::fs::remove_file(p).expect("removed");
                    let made = cc_sandbox::testing::make_fifo(p);
                    assert!(made.is_ok(), "a pipe made: {made:?}");
                }
            }));
        });
        let read = l.document_types().map(drop).map_err(|e| e.entry().problem);
        let _ = tx.send(read);
    });
    match rx.recv_timeout(std::time::Duration::from_secs(10)) {
        Ok(read) => assert_eq!(read, Err("app/module-changed")),
        Err(_) => {
            // Writing to the pipe lets the reader waiting on it go, so the thread ends.
            let _ = std::fs::OpenOptions::new().write(true).open(&path);
            panic!("the template was opened waiting for something to write to the pipe");
        }
    }
}

/// S317: every turn loads the modules, so a template an added module names is read through for its hash
/// only when it is new or its size or modified time has changed since; one unchanged is not read again.
#[test]
fn loading_an_added_module_again_reads_no_template_unchanged_since() {
    use crate::modules::{Modules, Registry, STREAMED};
    let t = TempDir::new("app-s317-cached").expect("temp");
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/examples/student-research");
    let added = t.path().join("modules");
    let dir = added.join("student-research");
    copy_folder(&example, &dir);
    let modules = Modules::new(&added, Registry::new());
    let streamed = || {
        let before = STREAMED.with(std::cell::Cell::get);
        let pin = modules
            .loaded_modules()
            .iter()
            .find(|l| l.manifest().id == "student-research")
            .expect("loads")
            .pin();
        (STREAMED.with(std::cell::Cell::get) - before, pin)
    };
    let (first, pin) = streamed();
    assert_eq!(first, 1, "a template new to the app is read");
    assert_eq!(streamed(), (0, pin.clone()), "one unchanged is not");

    let file = dir.join("templates/review.dotx");
    let mut bytes = std::fs::read(&file).expect("template");
    bytes.extend_from_slice(b"\nEdited.\n");
    std::fs::write(&file, &bytes).expect("edited");
    let (edited, again) = streamed();
    assert_eq!(edited, 1, "one edited is read again");
    assert_ne!(again, pin, "and its pin covers the edit");
}

/// S317: a template whose bytes changed after its module was read leaves its document type in the
/// library without it, as a template the office crate refuses does; the library is not refused whole.
#[test]
fn a_template_changed_after_its_module_was_read_leaves_its_type_listed_without_it() {
    use crate::modules::{Modules, Registry};
    let t = TempDir::new("app-s317-listed").expect("temp");
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/examples/student-research");
    let added = t.path().join("modules");
    let dir = added.join("student-research");
    copy_folder(&example, &dir);
    let modules = Modules::new(&added, Registry::new());
    let loaded = modules.loaded_modules();
    let l = loaded
        .iter()
        .find(|l| l.manifest().id == "student-research")
        .expect("loads");
    let file = dir.join("templates/review.dotx");
    let mut bytes = std::fs::read(&file).expect("template");
    bytes.extend_from_slice(b"\nEdited.\n");
    std::fs::write(&file, &bytes).expect("edited");

    let types = l.listed_types();
    let review = types
        .iter()
        .find(|t| t.name == "Literature review")
        .expect("the type is still listed");
    assert_eq!(review.template, None, "without the template that changed");
    assert_eq!(types.len(), l.manifest().document_types.len());
}

/// S317: a template a document type of an added module names that cannot be read refuses the module,
/// as an unreadable summary does, in words naming the type and the file.
#[cfg(unix)]
#[test]
fn an_unreadable_template_refuses_its_module_naming_the_type_and_the_file() {
    use crate::modules::{Modules, Registry};
    use std::os::unix::fs::PermissionsExt;
    let t = TempDir::new("app-s317-unreadable").expect("temp");
    let example =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/examples/student-research");
    let added = t.path().join("modules");
    let dir = added.join("student-research");
    copy_folder(&example, &dir);
    let file = "templates/review.dotx";
    let path = dir.join(file);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("unreadable");
    if std::fs::read(&path).is_ok() {
        eprintln!("skipped: this user reads a file whatever its permissions");
        return;
    }
    let modules = Modules::new(&added, Registry::new());
    let module = modules
        .listing()
        .into_iter()
        .find(|m| m.name == "student-research")
        .expect("listed");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("readable");
    let line = module
        .refused
        .iter()
        .find(|l| l.contains(file))
        .unwrap_or_else(|| panic!("refused naming the file: {:?}", module.refused));
    assert!(line.contains("Literature review"), "{line}");
}

/// S120, S317: the summary a document type of an added module names as a file is read from its folder,
/// as its guidance is; one that cannot be read as text refuses the module in words naming it, rather
/// than leaving the type with an empty summary.
#[test]
fn an_added_modules_document_type_summary_is_read_from_its_file() {
    use crate::modules::{Modules, Registry};
    let t = TempDir::new("app-s120-summary").expect("temp");
    let added = t.path().join("modules");
    let dir = added.join("jots");
    std::fs::create_dir_all(&dir).expect("folder");
    let typed = r#","documentTypes":[{"name":"Jotting","recognise":"A short jotted note.","summary":"summary.md"}]"#;
    std::fs::write(
        dir.join("module.json"),
        manifest("jots", "For jotted notes.", typed),
    )
    .expect("manifest");
    std::fs::write(dir.join("summary.md"), "Say what the jot is about.").expect("summary");
    let modules = Modules::new(&added, Registry::new());
    let types = modules
        .loaded_modules()
        .into_iter()
        .find(|l| l.manifest().id == "jots")
        .expect("loads")
        .document_types()
        .expect("its types are read");
    assert_eq!(types[0].summary, "Say what the jot is about.");

    std::fs::write(dir.join("summary.md"), [0xff, 0xfe, 0x00]).expect("not text");
    let jots = modules
        .listing()
        .into_iter()
        .find(|m| m.name == "jots")
        .expect("listed");
    assert_eq!(
        jots.refused,
        ["documentTypes[0].summary: summary.md could not be read as text"]
    );
}

/// S317: a hash pinned before it covered the files a module's manifest names cannot be compared with
/// one that does, so it says the pin was not recorded rather than that the module changed. Its version
/// is kept.
#[test]
fn a_pin_kept_before_it_covered_named_files_was_not_recorded() {
    use crate::modules::Pinned;
    let t = TempDir::new("app-s317-old").expect("temp");
    let (app, store) = pin_setup(&t);
    let steps = crate::MIGRATIONS.1;
    let at = steps
        .iter()
        .position(|s| *s == crate::modules::PIN_FILES_STEP)
        .expect("the wider pin is a step");
    store
        .migrate(("app", &steps[..at]))
        .expect("migrated to before the wider pin");
    store
        .db()
        .exec(
            "INSERT INTO project_module (name, role, version, hash)
             VALUES ('jots', 'primary', '1.0.0', '0123456789abcdef')",
            &[],
        )
        .expect("a pin of the old form");
    let old = pin_of(&app, &store);
    assert_eq!(
        (old.version.as_deref(), old.hash.as_deref()),
        (Some("1.0.0"), None)
    );
    assert_eq!(old.now, Pinned::NotRecorded);
}
