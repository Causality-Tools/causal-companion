//! Story S103: curator, ledger and Start fresh (E15-Learning.md). The curator runs before a run reads
//! its project's lessons, and a supported delivery planned with a lesson is its use; Start fresh and
//! an undo are followed by a count of what is shared across the person's projects.

use super::adopt::{WALK, bare_project, learned, open_app, seed_win, win};
use super::harness_page::{ANSWER, PLAN, ROUND_1, ROUND_2, demo};
use super::*;
use cc_learning::{
    Action, Adopted, Author, Confidence, DAY, Ledger, Lesson, Lessons, PromotionState,
};

const CUE: &str = "a question about who decided something";
const OWN: &str = "plan the lookups before reading, because it saves a round";
const OLD: &str = "read the newest file first, because it supersedes the rest";
const QUESTION: &str = "What led to the delay, and who decided it?";

fn lesson(n: usize, rule: &str) -> Lesson {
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

/// Backdates a lesson's count by this many days, as if it had last been put back then.
fn days_ago(store: &cc_store::ProjectStore, id: &str, days: i64) {
    store
        .db()
        .exec(
            "UPDATE lesson SET since = since - ? WHERE id = ?",
            &[(days * DAY).into(), id.into()],
        )
        .expect("backdated");
}

/// Asks the demo its question and gives the answer with the plan's call, the one that reads the
/// project's lessons.
async fn plan_of(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
) -> (AnswerReport, String) {
    let before = stub.requests().len();
    for reply in [PLAN, ROUND_1, ROUND_2, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let answer = app
        .ask(entry, QUESTION, routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked")
        .answer
        .expect("a delivery");
    let plan = stub.requests()[before..]
        .iter()
        .find(|r| r.path == "/api/chat")
        .map(|r| r.json().to_string())
        .expect("the plan's call");
    (answer, plan)
}

fn problem(e: &AppError) -> String {
    cc_catalogue::Catalogued::entry(e).problem.to_string()
}

/// S103, criterion 1, as a run meets it: with lesson writing on the curator goes first, so a lesson
/// unused for 60 days is archived and the plan does not read it, while one unused for 30 is stale and
/// still read. The delivery, supported, is then the use of each lesson its plan carried: the stale one
/// is fresh again, by the run's write. With lesson writing off nothing is read, and nothing curated.
#[tokio::test(flavor = "current_thread")]
async fn the_curator_runs_before_a_run_reads_its_lessons_and_a_supported_delivery_is_their_use() {
    let t = TempDir::new("app-curation-run").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let (own, old) = (lesson(1, OWN), lesson(2, OLD));
    {
        let store = app.open_project(&entry.id).expect("store");
        let lessons = Lessons::new(&store).expect("lessons");
        lessons.add(&own, false).expect("written");
        lessons.add(&old, false).expect("written");
        days_ago(&store, &own.id, 31);
        days_ago(&store, &old.id, 61);
    }

    // Off: no run reads a lesson, and the curator retires none.
    let (_, plan) = plan_of(&stub, &app, &entry, &routes).await;
    assert!(!plan.contains(OWN) && !plan.contains(OLD), "{plan}");
    {
        let store = app.open_project(&entry.id).expect("store");
        let lessons = Lessons::new(&store).expect("lessons");
        assert_eq!(lessons.for_run().expect("for run").len(), 2);
        assert_eq!(
            Ledger::new(&store)
                .expect("ledger")
                .entries()
                .expect("entries")
                .len(),
            2
        );
    }

    // On: the archived lesson is not in the plan; the stale one is.
    app.set_lessons(true);
    let (answer, plan) = plan_of(&stub, &app, &entry, &routes).await;
    assert!(
        answer.verified && answer.supported > 0,
        "a supported delivery"
    );
    assert!(plan.contains(&format!("- When {CUE}: {OWN}\\n")), "{plan}");
    assert!(!plan.contains(OLD), "{plan}");

    let store = app.open_project(&entry.id).expect("store");
    let lessons = Lessons::new(&store).expect("lessons");
    assert_eq!(
        lessons.archived().expect("archived"),
        std::slice::from_ref(&old)
    );
    let held = lessons.held().expect("held");
    assert_eq!(held.len(), 1);
    assert!(
        !held[0].stale,
        "used by a supported delivery, it is fresh again"
    );
    assert!(lessons.last_used(&own.id).expect("read").is_some());
    assert_eq!(lessons.last_used(&old.id).expect("read"), None);
    let mut writes: Vec<(Action, Author)> = Ledger::new(&store)
        .expect("ledger")
        .entries()
        .expect("entries")
        .iter()
        .map(|e| (e.action, e.author))
        .collect();
    writes.reverse();
    assert_eq!(
        writes[2..],
        [
            (Action::Stale, Author::Curator),
            (Action::Archived, Author::Curator),
            (Action::Fresh, Author::Run),
        ]
    );
    // Its count runs from that use: thirty-one more days without one and it would be stale again,
    // though it was written longer ago than that.
    assert_eq!(
        lessons
            .curate(
                crate::work::now_i64() + 29 * DAY,
                &cc_learning::Curator::default()
            )
            .expect("curated"),
        []
    );
}

/// S103, criterion 3, with what is shared: Start fresh archives every lesson and sets the adopted
/// harness aside in one write, the project's next run assembling what a project that never learned
/// does; its wins hold nothing up above it. One undo puts all of it back, and the wins count again.
#[test]
fn start_fresh_leaves_the_project_as_if_it_had_learned_nothing_and_one_undo_puts_it_all_back() {
    let t = TempDir::new("app-curation-fresh").expect("temp");
    let app = open_app(&t);
    let (one, two, other) = (
        bare_project(&app, "One"),
        bare_project(&app, "Two"),
        bare_project(&app, "Other"),
    );
    let refused = app.start_fresh(&other).unwrap_err();
    assert_eq!(problem(&refused), "learning/nothing-learned");

    seed_win(&app, &one.id, win("ask-1", "answer"), WALK);
    seed_win(&app, &one.id, win("ask-2", "answer"), WALK);
    seed_win(&app, &two.id, win("ask-3", "answer"), WALK);
    assert_eq!(app.promote_wins().expect("counted").promoted.len(), 1);
    let own = lesson(1, OWN);
    {
        let store = app.open_project(&two.id).expect("store");
        Lessons::new(&store)
            .expect("lessons")
            .add(&own, false)
            .expect("written");
        crate::pin_lesson(&store, &own.id, true).expect("pinned");
    }
    let hash_of = |project: &ProjectEntry| {
        let store = app.open_project(&project.id).expect("store");
        app.harness_of(&store).expect("assembled").hash
    };
    let before = hash_of(&two);
    let writes = |project: &ProjectEntry| {
        let store = app.open_project(&project.id).expect("store");
        crate::changes_in(&store).expect("changes")
    };
    let writes_before = writes(&two).len();

    let fresh = app.start_fresh(&two).expect("started fresh");
    assert_eq!(
        (fresh.action, fresh.author),
        (Action::StartedFresh, Author::Person)
    );
    assert_eq!(writes(&two).len(), writes_before + 1, "one write");
    {
        let store = app.open_project(&two.id).expect("store");
        let lessons = Lessons::new(&store).expect("lessons");
        assert_eq!(lessons.for_run().expect("for run"), []);
        assert_eq!(
            lessons.archived().expect("archived"),
            std::slice::from_ref(&own)
        );
        assert_eq!(
            Adopted::new(&store)
                .expect("adopted")
                .current()
                .expect("read"),
            None
        );
    }
    // Its win set aside, two wins are left: the form is withdrawn, saying why, and Two assembles
    // what a project that never learned anything does.
    let all = app.promotions().expect("read");
    assert_eq!(all[0].state, PromotionState::Withdrawn);
    assert_eq!(
        all[0].why.as_deref(),
        Some(
            "A project it was measured in started fresh, which set its win aside, and the wins left are too few to share it."
        )
    );
    assert_eq!(learned(&app, &two.id), None);
    assert_eq!(hash_of(&two), hash_of(&other));

    // One undo: the lesson is pinned and read again, the version is the project's again, and its win
    // counts, so the form is shared again.
    let undo = app.undo(&two, &fresh.id).expect("undone");
    assert_eq!(undo.undoes.as_deref(), Some(fresh.id.as_str()));
    {
        let store = app.open_project(&two.id).expect("store");
        let lessons = Lessons::new(&store).expect("lessons");
        assert_eq!(
            lessons.for_run().expect("for run"),
            std::slice::from_ref(&own)
        );
        assert!(lessons.held().expect("held")[0].pinned);
    }
    assert_eq!(hash_of(&two), before);
    let shared: Vec<PromotionState> = app
        .promotions()
        .expect("read")
        .iter()
        .map(|p| p.state)
        .collect();
    assert!(shared.contains(&PromotionState::Promoted), "{shared:?}");
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));

    // The same write cannot be undone twice: nothing stands as it left it.
    let twice = app.undo(&two, &fresh.id).unwrap_err();
    assert_eq!(problem(&twice), "learning/changed-since");
    assert_eq!(hash_of(&two), before);
}

/// S103, criterion 2, with what is shared: an adoption undone on its own sets its version aside, so
/// its win holds nothing up; the undo undone, the win counts again.
#[test]
fn an_adoption_undone_takes_its_win_out_of_what_is_shared() {
    let t = TempDir::new("app-curation-undo").expect("temp");
    let app = open_app(&t);
    let (one, two, other) = (
        bare_project(&app, "One"),
        bare_project(&app, "Two"),
        bare_project(&app, "Other"),
    );
    seed_win(&app, &one.id, win("ask-1", "answer"), WALK);
    seed_win(&app, &one.id, win("ask-2", "answer"), WALK);
    seed_win(&app, &two.id, win("ask-3", "answer"), WALK);
    assert_eq!(app.promote_wins().expect("counted").promoted.len(), 1);
    let adoption = {
        let store = app.open_project(&two.id).expect("store");
        crate::changes_in(&store).expect("changes").remove(0)
    };
    assert_eq!(
        (
            adoption.entry.action,
            adoption.entry.author,
            adoption.can_undo
        ),
        (Action::Adopted, Author::Improve, true)
    );

    let undo = app.undo(&two, &adoption.entry.id).expect("undone");
    let all = app.promotions().expect("read");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].state, PromotionState::Withdrawn);
    assert_eq!(
        all[0].why.as_deref(),
        Some("A win it was measured on was undone, and the wins left are too few to share it.")
    );
    assert_eq!(learned(&app, &other.id), None);
    assert_eq!(
        app.harness_versions(&two).expect("versions").len(),
        1,
        "nothing is deleted"
    );

    // A lesson's write undone counts nothing again: what is shared is as it was.
    let own = lesson(1, OWN);
    let written = {
        let store = app.open_project(&one.id).expect("store");
        Lessons::new(&store)
            .expect("lessons")
            .add(&own, false)
            .expect("written");
        crate::changes_in(&store).expect("changes").remove(0)
    };
    app.undo(&one, &written.entry.id).expect("undone");
    assert_eq!(app.promotions().expect("read"), all);

    app.undo(&two, &undo.id).expect("the undo undone");
    let shared: Vec<PromotionState> = app
        .promotions()
        .expect("read")
        .iter()
        .map(|p| p.state)
        .collect();
    assert!(shared.contains(&PromotionState::Promoted), "{shared:?}");
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));
}
