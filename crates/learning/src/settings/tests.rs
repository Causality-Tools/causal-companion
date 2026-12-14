//! Story S105 (the Backlog's E15): the harness's settings. Every gate with the Learning page's default;
//! a project may only tighten; each change is a write of its file's ledger, by the person.

use super::*;
use crate::{Ledger, PromotionMode, Shadowing};
use cc_store::testing::{TempDir, temp_project};

fn person(name: &str) -> (TempDir, PersonStore) {
    let t = TempDir::new(name).expect("temp");
    let dir = cc_store::DataDir::new(t.path().join("data"));
    let store = PersonStore::open(&dir, &cc_store::Key::generate(), &[7; 32]).expect("person");
    (t, store)
}

fn why(e: LearningError) -> String {
    match e {
        LearningError::SettingRefused(why) => why,
        other => panic!("not a refusal in words: {other:?}"),
    }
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

/// S105, criterion 1: every gate of the Learning page's table is a setting, with the default the page
/// gives it.
#[test]
fn every_gate_has_the_learning_pages_default() {
    let d = HarnessSettings::default();
    let said: Vec<(&str, String)> = Gate::ALL.iter().map(|g| (g.key(), d.words(*g))).collect();
    assert_eq!(
        said,
        [
            ("promotion", "Automatic once measured".to_string()),
            ("wins", "3 wins".to_string()),
            ("projects", "2 projects".to_string()),
            ("revert", "On".to_string()),
            ("lessons", "Off until measured to help".to_string()),
            ("quarantine", "On".to_string()),
            ("stale_days", "30 days".to_string()),
            ("archive_days", "60 days".to_string()),
            ("improve_budget", "4 times the run's budget".to_string()),
            ("routing", "Acting, on a provisional line".to_string()),
            ("triage", "Acting, on a provisional line".to_string()),
            ("system_one_first", "On".to_string()),
        ]
    );
    assert_eq!(d.promotion, PromotionMode::Automatic);
    assert_eq!((d.rule.wins, d.rule.projects), (3, 2));
    assert!(d.revert && !d.lessons && d.quarantine);
    assert_eq!((d.curator.stale_days, d.curator.archive_days), (30, 60));
    assert_eq!(d.improve_budget_times, 4);
    assert_eq!(
        (d.routing, d.triage),
        (Shadowing::UntilCalibrated, Shadowing::UntilCalibrated)
    );
    // Each gate names itself, says what it holds and reads its own key back.
    for g in Gate::ALL {
        assert_eq!(Gate::of(g.key()), Some(g));
        assert!(!g.label().is_empty() && !g.note().is_empty());
        assert!(d.check().is_ok());
    }
    assert_eq!(Gate::of("verifier"), None);
}

/// A value is one of its gate's choices or a whole number in its range, and each one a gate takes is
/// read back as it was set; anything else is refused in words.
#[test]
fn a_value_is_one_of_its_gates_and_anything_else_is_refused_in_words() {
    let d = HarnessSettings::default();
    for g in Gate::ALL {
        for v in values(g) {
            let with = d.with(g, &v).expect("a value of the gate");
            assert_eq!(with.value(g), v, "{}", g.key());
            assert!(g.words(&v).is_some());
        }
    }
    assert_eq!(
        why(d.with(Gate::Promotion, "always").unwrap_err()),
        "Promotion to my level is one of Automatic once measured, Ask me first, Off; that is none of them."
    );
    assert_eq!(
        why(d.with(Gate::Wins, "0").unwrap_err()),
        "Wins a promotion needs is a whole number from 1 to 50 wins; that is none."
    );
    for bad in ["51", "-3", "three", "", "3.5"] {
        assert!(d.with(Gate::Wins, bad).is_err(), "{bad}");
    }
    // What two gates hold between them.
    assert_eq!(
        why(d
            .with(Gate::Stale, "60")
            .expect("in range")
            .check()
            .unwrap_err()),
        "A lesson is stale before it is archived: stale after (60 days) must be fewer days than archive after (60 days)."
    );
    assert!(
        why(d.with(Gate::Projects, "4").expect("in range").check().unwrap_err())
            .starts_with("Wins cannot be measured across more projects than there are wins: 3 wins across 4 projects")
    );
}

/// Turning quarantine off says what it risks; no other value does.
#[test]
fn turning_quarantine_off_says_what_it_risks() {
    let d = HarnessSettings::default();
    assert_eq!(d.risk(Gate::Quarantine), None);
    let off = d.with(Gate::Quarantine, "off").expect("off");
    assert!(
        off.risk(Gate::Quarantine)
            .expect("a risk")
            .contains("an instruction planted in that text can become a habit")
    );
    for g in Gate::ALL {
        for v in values(g) {
            let with = d.with(g, &v).expect("set");
            assert_eq!(
                with.risk(g).is_some(),
                g == Gate::Quarantine && v == "off",
                "{} {v}",
                g.key()
            );
        }
    }
}

/// S105, criterion 3: the person's choice is kept in their file, read by the next reader, and each
/// change is a write of the person's ledger, content-addressed, by the person. A value that changes
/// nothing is no write, and a refusal changes nothing.
#[test]
fn the_persons_choice_is_kept_and_recorded_in_their_ledger() {
    let (_t, store) = person("settings-person");
    assert_eq!(
        HarnessSettings::of(&store).expect("read"),
        HarnessSettings::default()
    );
    assert_eq!(HarnessSettings::changes(&store).expect("changes"), []);

    let first = HarnessSettings::set(&store, Gate::Lessons, "on")
        .expect("set")
        .expect("a write");
    assert_eq!(first.target, Target::Setting("lessons".into()));
    assert_eq!((first.action, first.author), (Action::Set, Author::Person));
    assert_eq!(
        (first.before.as_str(), first.after.as_str()),
        ("null", "\"on\"")
    );
    assert_eq!(first.before_sha256, ledger::sha256_of("null"));
    assert_eq!(first.after_sha256, ledger::sha256_of("\"on\""));
    assert_eq!(first.words(), "You set \"Write lessons\" to On.");
    let second = HarnessSettings::set(&store, Gate::Wins, " 5 ")
        .expect("set")
        .expect("a write");
    assert_eq!(second.after, "\"5\"");
    assert_ne!(second.id, first.id);
    // The same value again is no write.
    assert_eq!(
        HarnessSettings::set(&store, Gate::Wins, "5").expect("set"),
        None
    );

    // Refused: nothing changes and nothing is recorded.
    assert!(HarnessSettings::set(&store, Gate::Projects, "6").is_err());
    assert!(HarnessSettings::set(&store, Gate::Stale, "90").is_err());
    assert!(HarnessSettings::set(&store, Gate::Triage, "acting").is_err());

    let again = store.reopen().expect("reopened");
    let now = HarnessSettings::of(&again).expect("read");
    assert!(now.lessons);
    assert_eq!(now.rule.wins, 5);
    assert_eq!(
        HarnessSettings {
            lessons: false,
            rule: crate::Rule::default(),
            ..now
        },
        HarnessSettings::default()
    );
    let changes = HarnessSettings::changes(&again).expect("changes");
    assert_eq!(
        changes.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        [second.id.as_str(), first.id.as_str()]
    );
}

/// S105, criterion 1: a project may tighten any gate, each to every value at least as tight as the
/// person's, and a loosening is refused in words, with nothing changed.
/// S381: the gate on each passage at mapping is removed. A value of it kept before is no gate this
/// version knows: the settings read as they would without it, and its old change is said as unknown.
#[test]
fn a_value_of_the_removed_passage_gate_is_ignored() {
    let (_t, store) = person("settings-removed-gate");
    store.migrate(crate::PERSON_MIGRATIONS).expect("migrate");
    store
        .db()
        .exec(
            "INSERT INTO harness_setting (key, value) VALUES ('chunk_gate', 'shadow')",
            &[],
        )
        .expect("kept before");
    assert_eq!(Gate::of("chunk_gate"), None);
    assert_eq!(
        HarnessSettings::of(&store).expect("read"),
        HarnessSettings::default()
    );
    assert_eq!(
        change_words("chunk_gate", Some("shadow")),
        "You changed a setting of the harness this version does not know."
    );
}

#[test]
fn a_project_may_tighten_any_gate_and_never_loosen_one() {
    let (_t, store) = temp_project("settings-tighten").expect("project");
    let own = Tightened::new(&store).expect("own");
    let person = HarnessSettings::default();
    assert_eq!(own.over(&person).expect("effective"), person);

    // Each gate, tightened one step from the default, holds for the project.
    let tighter = [
        (Gate::Promotion, "ask_first"),
        (Gate::Wins, "5"),
        (Gate::Projects, "3"),
        (Gate::Archive, "45"),
        (Gate::Stale, "14"),
        (Gate::ImproveBudget, "2"),
        (Gate::Routing, "shadow"),
        (Gate::Triage, "shadow"),
    ];
    for (g, v) in tighter {
        assert!(
            own.set(&person, g, Some(v)).expect("tightened").is_some(),
            "{}",
            g.key()
        );
        assert_eq!(own.over(&person).expect("effective").value(g), v);
    }
    // Promotion off is tighter still than asked first.
    own.set(&person, Gate::Promotion, Some("off"))
        .expect("tighter");
    assert_eq!(
        own.over(&person).expect("effective").promotion,
        PromotionMode::Off
    );

    // The defaults of revert, lessons and quarantine are their tightest: the project may say so,
    // which holds it there whatever the person chooses later, and may not loosen them.
    for (g, loose, tight) in [
        (Gate::Revert, "off", "on"),
        (Gate::Lessons, "on", "off"),
        (Gate::Quarantine, "off", "on"),
    ] {
        let refused = why(own.set(&person, g, Some(loose)).unwrap_err());
        assert!(
            refused.starts_with("A project can only tighten a setting."),
            "{refused}"
        );
        assert_eq!(own.over(&person).expect("effective").value(g), tight);
        own.set(&person, g, Some(tight)).expect("held");
    }
    assert_eq!(
        why(own.set(&person, Gate::Wins, Some("2")).unwrap_err()),
        "A project can only tighten a setting. Wins a promotion needs is 3 wins in Settings, for all your projects, and 2 wins would loosen it here."
    );
    for (g, loose) in [
        (Gate::Promotion, "automatic"),
        (Gate::Projects, "1"),
        (Gate::Stale, "31"),
        (Gate::Archive, "61"),
        (Gate::ImproveBudget, "5"),
    ] {
        // Promotion is off here, so automatic would loosen the project's own too; it is the
        // person's value each is held to.
        let loosened = PromotionMode::Automatic;
        let person_now = HarnessSettings {
            promotion: match g {
                Gate::Promotion => PromotionMode::AskFirst,
                _ => loosened,
            },
            ..person
        };
        assert!(own.set(&person_now, g, Some(loose)).is_err(), "{}", g.key());
    }
    // Two gates must still agree once the project's values are over the person's.
    assert!(own.set(&person, Gate::Projects, Some("6")).is_err());
    assert!(own.set(&person, Gate::Archive, Some("10")).is_err());

    // The person's own loosening reaches a project only where the project holds no value.
    let looser = HarnessSettings {
        lessons: true,
        quarantine: false,
        rule: crate::Rule {
            wins: 1,
            projects: 1,
        },
        ..person
    };
    let effective = own.over(&looser).expect("effective");
    assert!(!effective.lessons && effective.quarantine);
    assert_eq!((effective.rule.wins, effective.rule.projects), (5, 3));
    // And a value of the project's that has become looser than the person's changes nothing.
    let stricter = HarnessSettings {
        rule: crate::Rule {
            wins: 9,
            projects: 4,
        },
        improve_budget_times: 1,
        ..person
    };
    let effective = own.over(&stricter).expect("effective");
    assert_eq!((effective.rule.wins, effective.rule.projects), (9, 4));
    assert_eq!(effective.improve_budget_times, 1);
}

/// A lesson stays stale before it is archived whatever the person and the project chose apart.
#[test]
fn a_lesson_is_stale_before_it_is_archived_whatever_was_chosen_apart() {
    let (_t, store) = temp_project("settings-curator").expect("project");
    let own = Tightened::new(&store).expect("own");
    let person = HarnessSettings::default();
    own.set(&person, Gate::Archive, Some("40"))
        .expect("tightened");
    // The person then moves stale past the project's archive, which their own allows.
    let later = person.with(Gate::Stale, "50").expect("in range");
    later.check().expect("agrees with their own archive");
    let effective = own.over(&later).expect("effective");
    assert_eq!(
        (effective.curator.stale_days, effective.curator.archive_days),
        (39, 40)
    );
}

/// S105, criterion 3: a project's change is a write of the project's ledger, by the person, listed in
/// a sentence, and undone on its own like any other write there; clearing follows the person again.
#[test]
fn a_projects_change_is_a_write_of_its_ledger_and_is_undone_on_its_own() {
    let (_t, store) = temp_project("settings-ledger").expect("project");
    let own = Tightened::new(&store).expect("own");
    let ledger = Ledger::new(&store).expect("ledger");
    let person = HarnessSettings::default();

    let set = own
        .set(&person, Gate::ImproveBudget, Some("2"))
        .expect("set")
        .expect("a write");
    assert_eq!(set.target, Target::Setting("improve_budget".into()));
    assert_eq!((set.action, set.author), (Action::Set, Author::Person));
    assert_eq!((set.before.as_str(), set.after.as_str()), ("null", "\"2\""));
    // The same again is no write.
    assert_eq!(
        own.set(&person, Gate::ImproveBudget, Some("2"))
            .expect("set"),
        None
    );
    let tighter = own
        .set(&person, Gate::ImproveBudget, Some("1"))
        .expect("set")
        .expect("a write");

    let listed = ledger.listed().expect("listed");
    assert_eq!(
        listed
            .iter()
            .map(|l| (l.words.as_str(), l.can_undo))
            .collect::<Vec<_>>(),
        [
            (
                "You set \"The improve pass's budget\" to 1 time the run's budget.",
                true
            ),
            (
                "You set \"The improve pass's budget\" to 2 times the run's budget.",
                false
            ),
        ]
    );
    // The earlier write is not undone over the later one; the later one is, on its own.
    assert!(matches!(
        ledger.undo(&set.id),
        Err(LearningError::ChangedSince(_))
    ));
    let undone = ledger.undo(&tighter.id).expect("undone");
    assert_eq!(
        (undone.action, undone.author),
        (Action::Undone, Author::Person)
    );
    assert_eq!(
        own.over(&person).expect("effective").improve_budget_times,
        2
    );
    // Cleared, the project follows the person's value; the clearing is a write too.
    let cleared = own
        .set(&person, Gate::ImproveBudget, None)
        .expect("cleared")
        .expect("a write");
    assert_eq!(
        cleared.words(),
        "You cleared this project's own value of \"The improve pass's budget\": it follows your Settings again."
    );
    assert_eq!(own.over(&person).expect("effective"), person);
    assert_eq!(own.own().expect("own"), BTreeMap::new());
    assert_eq!(ledger.entries().expect("entries").len(), 4);
}
