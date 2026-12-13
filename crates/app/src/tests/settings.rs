//! Story S105: the harness's settings (E15-Learning.md). Every gate with its default, a project's
//! tightening, a change that steers the next run and is kept in the ledger, and the pinned core as it
//! was whatever a setting says.

use super::adopt::{WALK, bare_project, learned, open_app, seed_win, win};
use super::harness_page::{ANSWER, PLAN, demo};
use super::*;
use crate::settings::levers_under;
use cc_learning::{
    Action, Author, Confidence, DAY, Gate, HarnessSettings, Ledger, Lesson, Lessons, PromotionMode,
    PromotionState, Shape, Target,
};
use serde_json::json;

const QUESTION: &str = "What led to the delay, and who decided it?";
const CUE: &str = "a question about who decided something";
const OWN: &str = "plan the lookups before reading, because it saves a round";
const BESIDE: &str =
    "look the person up in the map before reading, because the link carries the decision";
const LATER: &str = "read the decision's own record first, because the others quote it";
const LESSONS: &str = "Lessons from earlier questions asked of this project";

fn problem(e: &AppError) -> (String, String) {
    let entry = cc_catalogue::Catalogued::entry(e);
    (entry.problem.to_string(), entry.message)
}

/// Every value a gate takes: each of its choices, or the ends of its range and its default.
fn values(gate: Gate) -> Vec<String> {
    match gate.shape() {
        Shape::Choice(choices) => choices.iter().map(|(key, _)| (*key).to_string()).collect(),
        Shape::Number { min, max, .. } => {
            let mut v = vec![
                min.to_string(),
                HarnessSettings::default().value(gate),
                max.to_string(),
            ];
            v.dedup();
            v
        }
    }
}

fn own_lesson(n: usize, rule: &str) -> Lesson {
    Lesson {
        id: cc_learning::lesson_id(CUE, rule),
        cue: CUE.into(),
        lesson: rule.into(),
        evidence: vec!["w1".into()],
        confidence: Confidence::Medium,
        run: format!("ask-own-{n}"),
        outcome: format!("w900{n}"),
        beside: Vec::new(),
        quarantined: false,
        unrecorded: false,
    }
}

/// Asks the demo its question on the stub host and gives the answer with every chat the run sent.
async fn asked(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
) -> (AnswerReport, Vec<String>) {
    let before = stub.requests().len();
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let answer = app
        .ask(entry, QUESTION, routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked")
        .answer
        .expect("a delivery");
    let sent = stub.requests()[before..]
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| r.json().to_string())
        .collect();
    (answer, sent)
}

/// The review of `answer`, the model answering with a lesson that cites the run's plan.
async fn reviewed(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
    answer: &AnswerReport,
    rule: &str,
) -> Reviewed {
    let plan_step = {
        let store = app.open_project(&entry.id).expect("store");
        crate::work_graph::review_trail(&store, &answer.run, &answer.question)
            .expect("rows")
            .expect("a delivered run's steps")
            .steps
            .iter()
            .find(|s| s.words.starts_with("Planning"))
            .expect("the plan's step")
            .id
            .clone()
    };
    stub.script_chat(ChatScript::answer(
        &json!({"entry": "lesson", "cue": CUE, "lesson": rule, "evidence": [plan_step], "confidence": "high"})
            .to_string(),
    ));
    app.review(entry, answer, routes, &cc_host::Cancel::new())
        .await
        .expect("reviewed")
}

/// S105, criterion 1: every gate of the Learning page is read through the app with its default; the
/// person sets one for every project, a project may tighten any of them for itself, and a loosening,
/// a value that is none of the gate's and a key that names no gate are each refused in words.
#[test]
fn every_gate_is_set_by_the_person_and_only_tightened_by_a_project() {
    let t = TempDir::new("app-settings").expect("temp");
    let app = open_app(&t);
    let (one, two) = (bare_project(&app, "One"), bare_project(&app, "Two"));
    assert_eq!(
        app.harness_settings().expect("read"),
        HarnessSettings::default()
    );
    let harness = app.project_harness(&one).expect("read");
    assert_eq!(harness.effective, HarnessSettings::default());
    assert!(harness.own.is_empty());

    // The person's choice holds for every project.
    let now = app.set_harness_setting("wins", "4").expect("set");
    assert_eq!(now.rule.wins, 4);
    for p in [&one, &two] {
        assert_eq!(app.project_harness(p).expect("read").effective.rule.wins, 4);
    }
    // A project tightens it for itself alone, and may not loosen it.
    let tightened = app
        .tighten_harness(&one, "wins", Some("6"))
        .expect("tightened");
    assert_eq!(tightened.effective.rule.wins, 6);
    assert_eq!(tightened.person.rule.wins, 4);
    assert_eq!(
        tightened.own.get(&Gate::Wins).map(String::as_str),
        Some("6")
    );
    assert_eq!(
        app.project_harness(&two).expect("read").effective.rule.wins,
        4
    );
    let refused = app.tighten_harness(&one, "wins", Some("3")).unwrap_err();
    assert_eq!(
        problem(&refused),
        (
            "learning/setting-refused".to_string(),
            "A project can only tighten a setting. Wins a promotion needs is 4 wins in Settings, for all your projects, and 3 wins would loosen it here.".to_string()
        )
    );
    assert_eq!(
        app.project_harness(&one).expect("read").effective.rule.wins,
        6
    );
    // Every gate can be tightened by a project, to its tightest value.
    for gate in Gate::ALL {
        let person = app.harness_settings().expect("read");
        let tightest = values(gate)
            .into_iter()
            .filter_map(|v| person.with(gate, &v).ok())
            .max_by_key(|s| s.tightness(gate))
            .expect("a value");
        // The curator's two and the rule's two must still agree: leave those that would not.
        let Ok(harness) = app.tighten_harness(&two, gate.key(), Some(&tightest.value(gate))) else {
            assert!(
                matches!(gate, Gate::Projects | Gate::Archive),
                "{}",
                gate.key()
            );
            continue;
        };
        assert_eq!(
            harness.effective.value(gate),
            tightest.value(gate),
            "{}",
            gate.key()
        );
    }
    // Cleared, the project follows the person again.
    let cleared = app.tighten_harness(&one, "wins", None).expect("cleared");
    assert_eq!(cleared.effective.rule.wins, 4);
    assert!(cleared.own.is_empty());

    // None of the gate's, and no gate at all.
    assert_eq!(
        problem(
            &app.set_harness_setting("quarantine", "sometimes")
                .unwrap_err()
        )
        .0,
        "learning/setting-refused"
    );
    for key in [
        "verifier",
        "citation_contract",
        "approvals",
        "core/answer.md",
        "",
    ] {
        assert_eq!(
            problem(&app.set_harness_setting(key, "off").unwrap_err()).0,
            "learning/no-such-setting",
            "{key}"
        );
        assert_eq!(
            problem(&app.tighten_harness(&one, key, Some("off")).unwrap_err()).0,
            "learning/no-such-setting"
        );
    }
    assert_eq!(app.harness_settings().expect("read").rule.wins, 4);
}

/// What stands for the pinned core in a project: the pinned files of the harness its runs assemble,
/// the verifier's verdict on a delivery with one claim that stands and one that cites nothing shown,
/// and what each approval class asks.
fn pinned_core(app: &App, project: &ProjectEntry) -> (cc_core::Tree, String, String) {
    let store = app.open_project(&project.id).expect("store");
    let assembled = app.harness_of(&store).expect("assembled");
    assert_eq!(assembled.tree.pinned_hash(), cc_core::PINNED_HASH);
    let core: cc_core::Tree = assembled
        .tree
        .files()
        .iter()
        .filter(|(path, _)| path.starts_with(cc_core::CORE))
        .map(|(p, t)| (p.clone(), t.clone()))
        .collect();
    let delivery: cc_core::Delivery = serde_json::from_value(json!({
        "kind": "answer",
        "claims": [
            {"text": "Helen Okafor set the opening date herself.", "cites": ["ev_1"]},
            {"text": "The lens was damaged.", "cites": ["ev_999"]},
            {"text": "Nobody objected.", "cites": []}
        ],
        "caveats": []
    }))
    .expect("a delivery");
    let ledger = cc_core::Ledger::from(vec![cc_core::Handle::parse("ev_1")]);
    let verdict =
        serde_json::to_string(&cc_core::verify(&delivery, &ledger)).expect("the verdict as text");
    let classes = [
        cc_approvals::ApprovalClass::A,
        cc_approvals::ApprovalClass::B,
        cc_approvals::ApprovalClass::C,
    ]
    .map(|c| {
        format!(
            "{c:?}: asks {}, dialog {}, allowlist {}",
            c.asks(),
            c.needs_native_dialog(),
            c.may_be_allowlisted()
        )
    })
    .join("; ");
    (core, verdict, classes)
}

/// S105, criterion 2: no setting can change the pinned core. Each gate is set to every value it
/// takes, by the person and then by a project where it tightens, and after each the citation contract
/// and the other pinned prompts a run assembles are what they were: that is what a setting could
/// have moved. The verifier and the approval rules are functions of what they are handed alone, and
/// their crates reach neither the settings nor any store, which is checked here; their verdict and
/// classes are pinned beside, and a run under every changed setting is the test after this one. No
/// key names anything of the core, so nothing of it can be set.
#[test]
fn no_setting_changes_the_citation_contract_the_verifier_or_the_approval_rules() {
    let t = TempDir::new("app-settings-core").expect("temp");
    let app = open_app(&t);
    let project = bare_project(&app, "Asked");
    let before = pinned_core(&app, &project);
    assert_eq!(before.0, cc_core::Tree::pinned());
    assert!(
        before
            .0
            .get("core/answer.md")
            .expect("the answer's contract")
            .contains("cite"),
        "the citation contract is pinned text"
    );
    assert!(before.1.contains("\"verified\":false"), "{}", before.1);
    assert_eq!(
        before.2,
        "A: asks false, dialog false, allowlist true; B: asks true, dialog false, allowlist true; C: asks true, dialog true, allowlist false"
    );
    // The verifier's crate and the approval rules' take nothing from the crate that keeps the
    // settings or from a store: no setting can be read where a claim is checked or a call classed.
    for manifest in [
        include_str!("../../../core/Cargo.toml"),
        include_str!("../../../approvals/Cargo.toml"),
    ] {
        assert!(
            ["cc-learning", "cc-store"]
                .iter()
                .all(|c| !manifest.contains(c)),
            "{manifest}"
        );
    }

    let (mut set, mut tightened) = (0, 0);
    for gate in Gate::ALL {
        for value in values(gate) {
            // Two gates that must agree may refuse a value on its own: that changes nothing either.
            if app.set_harness_setting(gate.key(), &value).is_ok() {
                set += 1;
            }
            assert_eq!(
                pinned_core(&app, &project),
                before,
                "{} = {value}",
                gate.key()
            );
            for own in values(gate) {
                if app
                    .tighten_harness(&project, gate.key(), Some(&own))
                    .is_ok()
                {
                    tightened += 1;
                }
                assert_eq!(
                    pinned_core(&app, &project),
                    before,
                    "{} = {value}, tightened to {own}",
                    gate.key()
                );
            }
            app.tighten_harness(&project, gate.key(), None)
                .expect("cleared");
        }
    }
    assert!(
        set >= 25 && tightened >= 25,
        "{set} set, {tightened} tightened"
    );
    // Every setting away from its default at once.
    for (key, value) in [
        ("promotion", "off"),
        ("projects", "1"),
        ("wins", "1"),
        ("revert", "off"),
        ("lessons", "on"),
        ("quarantine", "off"),
        ("stale_days", "1"),
        ("archive_days", "2"),
        ("improve_budget", "10"),
        ("chunk_gate", "shadow"),
        ("routing", "shadow"),
        ("triage", "shadow"),
    ] {
        app.set_harness_setting(key, value).expect("set");
    }
    assert_eq!(pinned_core(&app, &project), before);
    // The gates are the Learning page's table and nothing else: none is of the core.
    assert_eq!(
        Gate::ALL.map(Gate::key),
        [
            "promotion",
            "wins",
            "projects",
            "revert",
            "lessons",
            "quarantine",
            "stale_days",
            "archive_days",
            "improve_budget",
            "chunk_gate",
            "routing",
            "triage",
            "system_one_first"
        ]
    );
}

/// S105, criterion 2, through a run: with every setting away from its default, a question is asked
/// of the models in the very words it was with the defaults, the citation contract among them, and
/// its claims are checked to the same verdict.
#[tokio::test(flavor = "current_thread")]
async fn with_every_setting_changed_a_run_is_asked_and_checked_as_before() {
    let t = TempDir::new("app-settings-run").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    let (first, sent) = asked(&stub, &app, &entry, &routes).await;
    for (key, value) in [
        ("promotion", "off"),
        ("projects", "1"),
        ("wins", "1"),
        ("revert", "off"),
        ("lessons", "on"),
        ("quarantine", "off"),
        ("stale_days", "1"),
        ("archive_days", "2"),
        ("improve_budget", "10"),
        ("chunk_gate", "shadow"),
        ("routing", "shadow"),
        ("triage", "shadow"),
    ] {
        app.set_harness_setting(key, value).expect("set");
    }
    app.tighten_harness(&entry, "improve_budget", Some("1"))
        .expect("tightened");
    let (second, sent_after) = asked(&stub, &app, &entry, &routes).await;
    assert_eq!(sent_after, sent, "every call of the run, word for word");
    assert!(
        sent.iter().any(|c| c.contains("cite")),
        "the answer's contract is among them"
    );
    assert_eq!(second.harness, first.harness);
    assert_eq!(
        (
            second.verified,
            second.supported,
            second.unsupported,
            &second.verdict
        ),
        (
            first.verified,
            first.supported,
            first.unsupported,
            &first.verdict
        )
    );
    assert_eq!(second.claims, first.claims);
    assert_eq!(second.caveats, first.caveats);
}

/// S105, criterion 3: a changed setting applies from the next run and is recorded in the ledger.
/// Lesson writing turned on in the settings, the next run reads the project's lessons and its review
/// writes one, in quarantine; quarantine turned off, the next review's lesson is kept out of it and
/// the run after reads it; the curator keeps the days the settings give; and the project turning
/// lesson writing off for itself, its next run reads none and its review asks nothing. Each change is
/// a write by the person, in the person's ledger or the project's.
#[tokio::test(flavor = "current_thread")]
async fn a_changed_setting_applies_from_the_next_run_and_is_recorded_in_the_ledger() {
    let t = TempDir::new("app-settings-next-run").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    let own = own_lesson(1, OWN);
    {
        let store = app.open_project(&entry.id).expect("store");
        Lessons::new(&store)
            .expect("lessons")
            .add(&own, false)
            .expect("written");
    }

    // The defaults: lesson writing is off, so the run reads no lesson and its review asks nothing.
    assert!(!app.writes_lessons(&entry).expect("read"));
    let (answer, sent) = asked(&stub, &app, &entry, &routes).await;
    assert!(sent.iter().all(|c| !c.contains(LESSONS)), "{sent:#?}");
    assert_eq!(
        app.review(&entry, &answer, &routes, &cc_host::Cancel::new())
            .await
            .expect("reviewed"),
        Reviewed::Off
    );

    // Turned on in the settings: the next run reads the project's lessons, and its review writes
    // one, held in quarantine since the run read the project's documents.
    app.set_harness_setting("lessons", "on").expect("set");
    assert!(app.writes_lessons(&entry).expect("read"));
    assert!(!app.lessons_on(), "the eval's own switch is as it was");
    let (answer, sent) = asked(&stub, &app, &entry, &routes).await;
    assert!(
        sent[0].contains(&format!("- When {CUE}: {OWN}\\n")),
        "{}",
        sent[0]
    );
    let Reviewed::Kept(first) = reviewed(&stub, &app, &entry, &routes, &answer, BESIDE).await
    else {
        panic!("a lesson kept");
    };
    assert!(first.quarantined);

    // Quarantine turned off: the next review's lesson is kept out of quarantine, still saying what
    // its run had in view, and the run after reads it. The one quarantined before still waits.
    let now = app.set_harness_setting("quarantine", "off").expect("set");
    assert!(
        now.risk(Gate::Quarantine).is_some(),
        "turning it off says what it risks"
    );
    let (answer, sent) = asked(&stub, &app, &entry, &routes).await;
    assert!(sent.iter().all(|c| !c.contains(BESIDE)), "{sent:#?}");
    let Reviewed::Kept(second) = reviewed(&stub, &app, &entry, &routes, &answer, LATER).await
    else {
        panic!("a lesson kept");
    };
    assert!(!second.quarantined);
    assert_eq!(second.beside, vec![Untrusted::Document]);

    // The curator keeps the settings' days: stale after 5 here, so a lesson unused for 6 is marked
    // stale as the next run starts, which the defaults' 30 would have left fresh.
    app.set_harness_setting("stale_days", "5").expect("set");
    {
        let store = app.open_project(&entry.id).expect("store");
        store
            .db()
            .exec(
                "UPDATE lesson SET since = since - ? WHERE id = ?",
                &[(6 * DAY).into(), second.id.as_str().into()],
            )
            .expect("backdated");
    }
    let (_, sent) = asked(&stub, &app, &entry, &routes).await;
    assert!(
        sent[0].contains(LATER) && sent[0].contains(OWN),
        "{}",
        sent[0]
    );
    assert!(
        !sent[0].contains(BESIDE),
        "the quarantined one steers nothing"
    );
    {
        let store = app.open_project(&entry.id).expect("store");
        let ledger = Ledger::new(&store)
            .expect("ledger")
            .entries()
            .expect("entries");
        assert!(
            ledger
                .iter()
                .any(|e| e.target == Target::Lesson(second.id.clone())
                    && (e.action, e.author) == (Action::Stale, Author::Curator)),
            "{ledger:#?}"
        );
    }

    // A project's own value, lesson writing off, is a write of its own ledger by the person. It is
    // parked (S287): kept and not read, so the project's runs go on by the person's settings. With
    // the `project-harness` feature its next run reads no lesson and its review asks nothing.
    let harness = app
        .tighten_harness(&entry, "lessons", Some("off"))
        .expect("tightened");
    assert!(!harness.effective.lessons && harness.person.lessons);
    if cfg!(feature = "project-harness") {
        assert!(!app.writes_lessons(&entry).expect("read"));
        let (answer, sent) = asked(&stub, &app, &entry, &routes).await;
        assert!(sent.iter().all(|c| !c.contains(LESSONS)), "{sent:#?}");
        assert_eq!(
            app.review(&entry, &answer, &routes, &cc_host::Cancel::new())
                .await
                .expect("reviewed"),
            Reviewed::Off
        );
    } else {
        assert!(app.writes_lessons(&entry).expect("read"));
    }
    let store = app.open_project(&entry.id).expect("store");
    let changes = crate::changes_in(&store).expect("listed");
    assert_eq!(
        (
            changes[0].words.as_str(),
            changes[0].can_undo,
            changes[0].entry.author
        ),
        (
            "You set \"Write lessons\" to Off until measured to help.",
            true,
            Author::Person
        )
    );
    assert_eq!(changes[0].entry.target, Target::Setting("lessons".into()));
    drop(store);
    // Undone in Memory like any other write there, it follows the person's again.
    app.undo(&entry, &changes[0].entry.id).expect("undone");
    assert!(app.writes_lessons(&entry).expect("read"));

    // The person's own changes are in the person's ledger, the newest first.
    let theirs = crate::harness_changes_in(app.person()).expect("changes");
    assert_eq!(
        theirs
            .iter()
            .map(|c| (c.words(), c.author))
            .collect::<Vec<_>>(),
        [
            (
                "You set \"Curator: a lesson is stale after\" to 5 days.".to_string(),
                Author::Person
            ),
            (
                "You set \"Quarantine lessons learned beside untrusted text\" to Off.".to_string(),
                Author::Person
            ),
            (
                "You set \"Write lessons\" to On.".to_string(),
                Author::Person
            ),
        ]
    );
    assert!(
        theirs
            .iter()
            .all(|c| c.id.len() == 64 && c.action == Action::Set)
    );

    // An eval's arm is asked as the arm says, whatever the setting: with lessons off in it, its run
    // reads none and its review asks nothing, so it is never steered by what its other arm wrote;
    // with lessons on in it, its run reads them.
    assert!(!app.is_arm());
    app.set_levers(Levers::default());
    assert!(app.is_arm() && app.twin().expect("twin").is_arm());
    assert!(!app.writes_lessons(&entry).expect("read"));
    let (answer, sent) = asked(&stub, &app, &entry, &routes).await;
    assert!(sent.iter().all(|c| !c.contains(LESSONS)), "{sent:#?}");
    assert_eq!(
        app.review(&entry, &answer, &routes, &cc_host::Cancel::new())
            .await
            .expect("reviewed"),
        Reviewed::Off
    );
    app.set_levers(Levers {
        lessons: true,
        ..Levers::default()
    });
    assert!(app.writes_lessons(&entry).expect("read"));
    let (_, sent) = asked(&stub, &app, &entry, &routes).await;
    assert!(sent[0].contains(OWN), "{}", sent[0]);
}

/// S105: the count keeps the person's rule and promotes only while promotion is automatic; a project
/// takes a shared win only while its own settings, where tighter, are met; and a rule tightened past
/// what a shared win rests on withdraws it at the next count, saying so.
#[test]
fn promotion_keeps_the_settings_rule_and_a_project_takes_only_what_its_own_allow() {
    let t = TempDir::new("app-settings-promotion").expect("temp");
    let app = open_app(&t);
    let (one, two, other) = (
        bare_project(&app, "One"),
        bare_project(&app, "Two"),
        bare_project(&app, "Other"),
    );
    // Four wins across two projects asked for: three are not enough.
    app.set_harness_setting("wins", "4").expect("set");
    seed_win(&app, &one.id, win("ask-1", "answer"), WALK);
    seed_win(&app, &one.id, win("ask-2", "answer"), WALK);
    seed_win(&app, &two.id, win("ask-3", "answer"), WALK);
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());

    // A fourth meets the rule, but promotion is off: it is held, in words, and nothing is shared.
    app.set_harness_setting("promotion", "off").expect("set");
    seed_win(&app, &two.id, win("ask-4", "answer"), WALK);
    let held = app.promote_wins().expect("counted");
    assert_eq!(held.promoted, []);
    assert_eq!(held.held.len(), 1, "{held:#?}");
    assert!(
        held.held[0].ends_with("Promotion to your level is off in Settings."),
        "{}",
        held.held[0]
    );
    assert_eq!(app.promotions().expect("read"), []);
    app.set_harness_setting("promotion", "ask_first")
        .expect("set");
    let asked = app.promote_wins().expect("counted");
    assert_eq!(asked.promoted, []);
    assert!(asked.held[0].contains("set to ask you first, which is not built yet"));

    // Automatic again: the next count promotes it, and every project's next run assembles it.
    app.set_harness_setting("promotion", "automatic")
        .expect("set");
    let promoting = app.promote_wins().expect("counted");
    assert_eq!(promoting.promoted.len(), 1, "{promoting:#?}");
    assert_eq!(promoting.promoted[0].wins.len(), 4);
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));

    // A project's own values are parked (S287): one that asks for more wins than the win rests on
    // still takes it, as every project does. With the `project-harness` feature it takes none of
    // it while the others still do, nor does one for which promotion is off, or asked first.
    app.tighten_harness(&other, "wins", Some("5"))
        .expect("tightened");
    let fourth = bare_project(&app, "Fourth");
    assert_eq!(learned(&app, &fourth.id).as_deref(), Some(WALK));
    if cfg!(feature = "project-harness") {
        assert_eq!(learned(&app, &other.id), None);
    } else {
        assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));
    }
    app.tighten_harness(&other, "wins", None).expect("cleared");
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));
    for mode in ["off", "ask_first"] {
        app.tighten_harness(&other, "promotion", Some(mode))
            .expect("tightened");
        if cfg!(feature = "project-harness") {
            assert_eq!(learned(&app, &other.id), None, "{mode}");
        } else {
            assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK), "{mode}");
        }
    }
    app.tighten_harness(&other, "promotion", None)
        .expect("cleared");

    // Promotion off for the person: no run of any project works by what was shared, which stays
    // on record as it was.
    app.set_harness_setting("promotion", "off").expect("set");
    assert_eq!(learned(&app, &other.id), None);
    assert_eq!(learned(&app, &bare_project(&app, "Later").id), None);
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    assert_eq!(
        app.promotions().expect("read")[0].state,
        PromotionState::Promoted
    );
    app.set_harness_setting("promotion", "automatic")
        .expect("set");
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));

    // The rule tightened past what it rests on: the next count withdraws it, saying so; loosened
    // again, the count after shares it again.
    app.set_harness_setting("wins", "5").expect("set");
    assert_eq!(
        learned(&app, &other.id),
        None,
        "no run takes it from the change on"
    );
    let withdrawn = app.promote_wins().expect("counted").withdrawn;
    assert_eq!(withdrawn.len(), 1);
    assert_eq!(
        withdrawn[0].why.as_deref(),
        Some(
            "Your settings now ask for more wins, or wins across more projects, than it rests on."
        )
    );
    app.set_harness_setting("wins", "3").expect("set");
    assert_eq!(app.promote_wins().expect("counted").promoted.len(), 1);
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));
    assert_eq!(
        app.harness_settings().expect("read").promotion,
        PromotionMode::Automatic
    );
}

/// S105: with the revert switched off in the settings, an answer with a claim its sources do not
/// support, in a run that worked by a shared win, takes no win back; switched on again, the next such
/// answer does.
#[tokio::test(flavor = "current_thread")]
async fn with_the_revert_off_an_unsupported_claim_takes_no_shared_win_back() {
    let t = TempDir::new("app-settings-revert").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    let (one, two) = (bare_project(&app, "One"), bare_project(&app, "Two"));
    seed_win(&app, &one.id, win("ask-1", "answer"), WALK);
    seed_win(&app, &one.id, win("ask-2", "answer"), WALK);
    seed_win(&app, &two.id, win("ask-3", "answer"), WALK);
    assert_eq!(app.promote_wins().expect("counted").promoted.len(), 1);
    assert_eq!(learned(&app, &entry.id).as_deref(), Some(WALK));

    // The check after the delivery finds a figure its sources do not state; the claim is marked.
    let harmed = async || {
        for reply in [PLAN, ANSWER, ANSWER] {
            stub.script_chat(ChatScript::answer(reply));
        }
        stub.script_chat(ChatScript::answer(
            r#"{"claims":[{"n":1,"facts":["The date was set 99 days late."]},{"n":2,"facts":[]}]}"#,
        ));
        let answer = app
            .ask(&entry, QUESTION, &routes, |_| {}, &cc_host::Cancel::new())
            .await
            .expect("asked")
            .answer
            .expect("a delivery");
        assert!(
            answer.claims[0].support.is_some(),
            "the claim is marked: {answer:#?}"
        );
    };
    app.set_harness_setting("revert", "off").expect("set");
    harmed().await;
    assert_eq!(
        app.promotions().expect("read")[0].state,
        PromotionState::Promoted
    );
    assert_eq!(learned(&app, &entry.id).as_deref(), Some(WALK));

    app.set_harness_setting("revert", "on").expect("set");
    harmed().await;
    assert_eq!(
        app.promotions().expect("read")[0].state,
        PromotionState::Reverted
    );
}

/// S276: a checked run is not done until its claims are checked fact by fact: its last step says that
/// check is running, and the run's end is the last frame, after it.
#[tokio::test(flavor = "current_thread")]
async fn a_checked_run_ends_only_once_its_claims_are_checked() {
    let t = TempDir::new("app-settings-ends").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"claims":[{"n":1,"facts":[]},{"n":2,"facts":[]}]}"#,
    ));
    let frames = std::sync::Mutex::new(Vec::new());
    app.ask(
        &entry,
        QUESTION,
        &routes,
        |f| frames.lock().expect("frames").push(f),
        &cc_host::Cancel::new(),
    )
    .await
    .expect("asked")
    .answer
    .expect("a delivery");
    let frames = frames.lock().expect("frames");
    let ends: Vec<usize> = (0..frames.len())
        .filter(|i| matches!(frames[*i], cc_core::Frame::Ended { .. }))
        .collect();
    assert_eq!(ends, vec![frames.len() - 1], "the end comes once, last");
    let noted = frames
        .iter()
        .position(|f| matches!(f, cc_core::Frame::Noted { words } if words == crate::work::CHECKING_FACTS))
        .expect("the check is said on the step");
    let verified = frames
        .iter()
        .position(|f| matches!(f, cc_core::Frame::Verified { .. }))
        .expect("the verifier's word");
    assert!(verified < noted && noted < ends[0], "{frames:?}");
}

/// S105: the improve pass's budget is the run's so many times as the settings give when the pass
/// starts, the project's own where tighter; and a System One use set to shadow only records and
/// never acts, whatever its line, while lesson writing follows the setting or an eval's own switch.
#[test]
fn the_improve_budget_and_system_ones_shadow_follow_the_settings() {
    let t = TempDir::new("app-settings-budget").expect("temp");
    let app = open_app(&t);
    let project = bare_project(&app, "Asked");
    let run = cc_core::Budget::default();
    let budget = |app: &App| app.improve_estimate(&project).expect("estimate").budget;
    assert_eq!(budget(&app), cc_learning::pass_budget(run));
    app.set_harness_setting("improve_budget", "6").expect("set");
    assert_eq!(budget(&app), cc_learning::pass_budget_times(run, 6));
    // A project's own value is parked (S287): kept, and read only with the `project-harness`
    // feature, so the pass's budget stays the person's.
    app.tighten_harness(&project, "improve_budget", Some("2"))
        .expect("tightened");
    let times = if cfg!(feature = "project-harness") {
        2
    } else {
        6
    };
    assert_eq!(budget(&app), cc_learning::pass_budget_times(run, times));
    assert_eq!(budget(&app).calls, run.calls * times);

    let line = cc_core::calibrate(
        (0..cc_core::MIN_KEPT).map(|_| (500 + cc_core::MARGIN, cc_core::Label::Kept)),
    )
    .line
    .expect("calibrated");
    let acting = Levers {
        route: cc_core::RouteMode::Act { line },
        triage: cc_core::TriageMode::Mark { line },
        ..Levers::default()
    };
    let defaults = HarnessSettings::default();
    assert_eq!(
        levers_under(acting, &defaults, false),
        acting,
        "calibrated, each acts"
    );
    let shadowed = defaults
        .with(Gate::Routing, "shadow")
        .and_then(|s| s.with(Gate::Triage, "shadow"))
        .expect("shadow only");
    let held = levers_under(acting, &shadowed, false);
    assert_eq!(held.route, cc_core::RouteMode::Shadow);
    assert_eq!(held.triage, cc_core::TriageMode::Shadow);
    // One switched off by an eval stays off, and one in shadow stays there.
    let off = Levers {
        route: cc_core::RouteMode::Off,
        triage: cc_core::TriageMode::Off,
        ..Levers::default()
    };
    assert_eq!(levers_under(off, &shadowed, true), off);
    let in_shadow = Levers {
        route: cc_core::RouteMode::Shadow,
        triage: cc_core::TriageMode::Shadow,
        ..Levers::default()
    };
    assert_eq!(levers_under(in_shadow, &shadowed, false), in_shadow);
    // S361: by default each acts at its provisional line, and the setting holds that to shadow too.
    assert_eq!(
        levers_under(Levers::default(), &defaults, false),
        Levers::default()
    );
    assert_eq!(levers_under(Levers::default(), &shadowed, false), in_shadow);
    // An eval's arm is held to shadow like any other run.
    assert_eq!(
        levers_under(acting, &shadowed, true).route,
        cc_core::RouteMode::Shadow
    );
    // Lesson writing: the setting for the person's questions, and for an eval's arm its own
    // switch alone, on or off.
    let on = defaults.with(Gate::Lessons, "on").expect("on");
    let learning = Levers {
        lessons: true,
        ..Levers::default()
    };
    assert!(levers_under(Levers::default(), &on, false).lessons);
    assert!(!levers_under(Levers::default(), &defaults, false).lessons);
    assert!(levers_under(learning, &defaults, false).lessons);
    assert!(levers_under(learning, &defaults, true).lessons);
    assert!(levers_under(learning, &on, true).lessons);
    assert!(
        !levers_under(Levers::default(), &on, true).lessons,
        "an arm without lessons reads none, whatever the setting"
    );
}

/// S105: a pass started after the budget was changed runs under it. The person's six times and the
/// project's own two, the pass that starts is kept with the run's budget twice, and its sentence
/// says where it stops; stopped as its first editor is asked, nothing was spent to show it.
#[tokio::test(flavor = "current_thread")]
async fn a_started_improve_pass_runs_under_the_settings_budget() {
    let t = TempDir::new("app-settings-pass").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let (first, _) = asked(&stub, &app, &entry, &routes).await;
    app.set_harness_setting("improve_budget", "2").expect("set");
    let twice = cc_learning::pass_budget_times(cc_core::Budget::default(), 2);
    let said = app
        .improve_estimate_of(&entry, &first.run)
        .expect("estimate")
        .expect("the run's cost was kept");
    assert!(
        said.contains(&format!("stops at {} model calls", twice.calls)),
        "{said}"
    );
    let stop = cc_host::Cancel::new();
    let pass = app
        .improve(
            &entry,
            &first.run,
            &routes,
            |w| {
                if w.starts_with("Asking the procedure editor") {
                    stop.cancel();
                }
            },
            &stop,
        )
        .await
        .expect("a pass");
    assert_eq!(pass.ending, crate::improve::ImproveEnding::Stopped);
    assert_eq!(pass.budget, twice, "the settings' budget");
    assert_eq!(
        app.improved(&entry, &first.run).expect("read"),
        Some(pass),
        "kept with the budget it started under"
    );
}

/// S105: the gate on each passage at mapping, held to shadow only in the settings. Its line drawn by
/// the person's labels, a map still keeps its answers and says so, sets no passage aside and reads
/// every one into the map; set to act once calibrated again, the next map acts under its line.
#[tokio::test(flavor = "current_thread")]
async fn held_to_shadow_the_passage_gate_sets_nothing_aside_and_every_passage_is_read() {
    const S1: &str = "pplx-decider-flash:4b";
    const ADA: &str =
        r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"}],"relations":[]}"#;
    const LISTED: &str = "Back to top";
    let paragraph = |lead: &str, filler: &str| {
        let mut p = lead.to_string();
        while p.chars().count() < 900 {
            p.push(' ');
            p.push_str(filler);
        }
        p
    };
    let t = TempDir::new("app-settings-gate").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    let filler = "The room was booked for the morning.";
    let notes: Vec<String> = (0..41)
        .map(|i| paragraph(&format!("Item {i} was agreed by Ada Byron."), filler))
        .collect();
    std::fs::write(folder.join("notes.md"), notes.join("\n\n")).expect("write");
    std::fs::write(
        folder.join("listing.md"),
        paragraph("Contents. See also. Back to top.", "Page one. Page two."),
    )
    .expect("write");

    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    // The gate, as a map ran it before the reader took its place (S362): kept, and off by default.
    app.read_as(crate::ReaderMode::Off);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let s1 = system_one_host(S1, json!({"worth": {"type": "noul", "noul": 0.9}})).await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("host");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(routes.system_one().is_some(), "System One is routed");
    // The gate's answers as an earlier map kept them, and the person's labels, which draw its line
    // above the listing.
    {
        let store = app.open_project(&entry.id).expect("open");
        let judge =
            async |text: &str| Ok::<_, Entry>(if text.contains(LISTED) { 0.02 } else { 0.9 });
        cc_extract::gate_chunks(&store, S1, &judge, &|| false)
            .await
            .expect("answers");
    }
    let state = app.system_one_gate(&entry).expect("gate").expect("ran");
    for p in state
        .passages
        .iter()
        .filter(|p| p.text.starts_with("Item "))
    {
        app.label_passage(&entry, &p.item, cc_core::Label::Kept)
            .expect("label");
    }
    let state = app.system_one_gate(&entry).expect("gate").expect("ran");
    assert!(state.calibration.line.is_ok(), "the labels draw its line");
    assert_eq!(
        state.set_aside().count(),
        1,
        "it would set the listing aside"
    );

    // Held to shadow only: the map keeps the gate's answers, sets nothing aside and reads the listing.
    app.set_harness_setting("chunk_gate", "shadow")
        .expect("set");
    let readings = || -> Vec<String> {
        stub.requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .map(|q| String::from_utf8_lossy(&q.body).into_owned())
            .filter(|b| !b.contains("You summarise one document"))
            .collect()
    };
    let mapped = async || {
        for _ in 0..12 {
            stub.script_chat(ChatScript::answer(ADA));
        }
        match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
            Extraction::Ran(ran) => *ran,
            Extraction::NoChatModel => panic!("a chat model routes to the extractor"),
        }
    };
    let ran = mapped().await;
    let crate::work::Gate::Shadowed(gate) = &ran.gate else {
        panic!("held to shadow: {:?}", ran.gate);
    };
    assert_eq!((gate.already, gate.total), (42, 42));
    assert_eq!(ran.gate.line(), None, "it acted under no line");
    assert_eq!(
        ran.gate.words(),
        "The System One gate read 42 passages and set none aside: your labels have drawn its line, and the harness's settings hold it to shadow only, so every passage is read."
    );
    assert_eq!((ran.report.passages, ran.report.set_aside), (42, 0));
    assert!(
        readings().iter().any(|b| b.contains(LISTED)),
        "the listing was read"
    );
    {
        let store = app.open_project(&entry.id).expect("open");
        assert_eq!(cc_extract::set_aside(&store, None).expect("aside").len(), 0);
    }

    // Acting once calibrated again, the next map acts under the line its labels drew.
    app.set_harness_setting("chunk_gate", "until_calibrated")
        .expect("set");
    let ran = mapped().await;
    assert!(
        matches!(ran.gate, crate::work::Gate::Ran(_)),
        "{:?}",
        ran.gate
    );
    assert_eq!(ran.gate.line(), Some((S1, 850)));
}
