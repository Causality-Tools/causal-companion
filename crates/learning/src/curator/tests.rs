//! Story S103, criterion 1 (the Backlog's E15): a lesson unused by any supported delivery for 30 days is
//! stale, and archived at 60; nothing is deleted; a pinned one is exempt. The curator is given the
//! time, so these tests move it.

use super::*;
use crate::ledger::Ledger;
use crate::lesson::{Confidence, LESSONS_CAP, Lesson, lesson_id};
use cc_store::testing::temp_project;

/// A lesson a run can read: drawn from the person's own words, so out of quarantine.
pub(crate) fn lesson(n: usize, rule: &str) -> Lesson {
    let cue = "a question about who decided something";
    Lesson {
        id: lesson_id(cue, rule),
        cue: cue.into(),
        lesson: rule.into(),
        evidence: vec!["w2".into()],
        confidence: Confidence::High,
        run: format!("ask-{n}"),
        outcome: format!("w{n}"),
        beside: Vec::new(),
        quarantined: false,
        unrecorded: false,
    }
}

/// The time now, in seconds: what the file's clock stamps a write with, within a moment.
pub(crate) fn now() -> i64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock after 1970");
    i64::try_from(since.as_secs()).expect("seconds")
}

const HOUR: i64 = 3_600;

fn ids(lessons: &[Lesson]) -> Vec<&str> {
    lessons.iter().map(|l| l.id.as_str()).collect()
}

fn actions(made: &[LedgerEntry]) -> Vec<(Action, Author)> {
    made.iter().map(|e| (e.action, e.author)).collect()
}

#[test]
fn a_lesson_is_stale_from_30_days_without_use_and_archived_from_60() {
    let c = Curator::default();
    assert_eq!((c.stale_days, c.archive_days), (30, 60));
    assert_eq!(c.age(0), Age::Fresh);
    assert_eq!(c.age(30 * DAY - 1), Age::Fresh);
    assert_eq!(c.age(30 * DAY), Age::Stale);
    assert_eq!(c.age(60 * DAY - 1), Age::Stale);
    assert_eq!(c.age(60 * DAY), Age::Archive);
    // The days are the caller's to set.
    let short = Curator {
        stale_days: 2,
        archive_days: 3,
    };
    assert_eq!(short.age(2 * DAY), Age::Stale);
    assert_eq!(short.age(3 * DAY), Age::Archive);
}

#[test]
fn a_lesson_unused_for_30_days_is_stale_and_still_steers_and_at_60_it_is_archived_never_deleted() {
    let (_t, store) = temp_project("learning-curator").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let l = lesson(
        1,
        "look the person up in the map before reading, because the link carries it",
    );
    lessons.add(&l, false).expect("added");
    let t0 = now();
    let c = Curator::default();

    // Before 30 days: nothing to do.
    assert_eq!(
        lessons.curate(t0 + 30 * DAY - HOUR, &c).expect("curated"),
        []
    );
    assert!(!lessons.held().expect("held")[0].stale);

    // At 30 days it is stale, by the curator's write, and a run still reads it.
    let made = lessons.curate(t0 + 30 * DAY + HOUR, &c).expect("curated");
    assert_eq!(actions(&made), [(Action::Stale, Author::Curator)]);
    assert!(lessons.held().expect("held")[0].stale);
    assert_eq!(ids(&lessons.for_run().expect("for run")), [l.id.as_str()]);
    // The same lessons at the same time give no write again.
    assert_eq!(
        lessons.curate(t0 + 30 * DAY + HOUR, &c).expect("curated"),
        []
    );
    assert_eq!(
        lessons.curate(t0 + 60 * DAY - HOUR, &c).expect("curated"),
        []
    );

    // At 60 days it is archived: no run reads it, and it is held all the same.
    let made = lessons.curate(t0 + 60 * DAY + HOUR, &c).expect("curated");
    assert_eq!(actions(&made), [(Action::Archived, Author::Curator)]);
    assert_eq!(lessons.for_run().expect("for run"), []);
    assert_eq!(lessons.held().expect("held"), []);
    assert!(lessons.holds(&l.id).expect("holds"), "nothing is deleted");
    assert_eq!(ids(&lessons.archived().expect("archived")), [l.id.as_str()]);
    assert_eq!(
        lessons.set_aside().expect("set aside")[0].lesson,
        l,
        "as it was written"
    );
    // An archived lesson is the curator's no more.
    assert_eq!(lessons.curate(t0 + 400 * DAY, &c).expect("curated"), []);
}

#[test]
fn a_lesson_never_curated_in_between_is_archived_in_one_write_at_60_days() {
    let (_t, store) = temp_project("learning-curator-late").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let l = lesson(
        1,
        "plan the lookups before reading, because it saves a round",
    );
    lessons.add(&l, false).expect("added");
    let made = lessons
        .curate(now() + 75 * DAY, &Curator::default())
        .expect("curated");
    assert_eq!(actions(&made), [(Action::Archived, Author::Curator)]);
    assert_eq!(lessons.for_run().expect("for run"), []);
    assert!(lessons.holds(&l.id).expect("holds"));
}

#[test]
fn a_supported_delivery_planned_with_a_lesson_starts_its_count_again() {
    let (_t, store) = temp_project("learning-curator-use").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let l = lesson(
        1,
        "look the person up in the map before reading, because the link carries it",
    );
    lessons.add(&l, false).expect("added");
    let t0 = now();
    let c = Curator::default();
    assert_eq!(lessons.last_used(&l.id).expect("read"), None);

    // Used on day 20: on day 45 it is 25 days unused, and fresh; on day 51 it is stale.
    let used = lessons
        .used_by("ask-7", std::slice::from_ref(&l.id), t0 + 20 * DAY)
        .expect("used");
    assert_eq!(used, [], "a fresh lesson's use is no write to it");
    assert_eq!(lessons.last_used(&l.id).expect("read"), Some(t0 + 20 * DAY));
    assert_eq!(lessons.curate(t0 + 45 * DAY, &c).expect("curated"), []);
    let made = lessons.curate(t0 + 51 * DAY, &c).expect("curated");
    assert_eq!(actions(&made), [(Action::Stale, Author::Curator)]);

    // A supported delivery planned with the stale lesson makes it fresh again: the run's write.
    let used = lessons
        .used_by("ask-8", std::slice::from_ref(&l.id), t0 + 52 * DAY)
        .expect("used");
    assert_eq!(actions(&used), [(Action::Fresh, Author::Run)]);
    assert!(!lessons.held().expect("held")[0].stale);
    assert_eq!(lessons.curate(t0 + 81 * DAY, &c).expect("curated"), []);
    // 60 days from its last use, not from its writing.
    let made = lessons.curate(t0 + 113 * DAY, &c).expect("curated");
    assert_eq!(actions(&made), [(Action::Archived, Author::Curator)]);

    // A lesson the project does not hold is passed over.
    assert_eq!(
        lessons
            .used_by("ask-9", &["000000000000".to_string()], t0)
            .expect("used"),
        []
    );
}

#[test]
fn a_pinned_lesson_is_exempt_and_pinning_an_archived_one_brings_it_back() {
    let (_t, store) = temp_project("learning-curator-pin").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let pinned = lesson(
        1,
        "look the person up in the map before reading, because the link carries it",
    );
    let left = lesson(
        2,
        "plan the lookups before reading, because it saves a round",
    );
    lessons.add(&pinned, false).expect("added");
    lessons.add(&left, false).expect("added");
    let t0 = now();
    let c = Curator::default();

    let write = lessons
        .pin(&pinned.id, true)
        .expect("pinned")
        .expect("a write");
    assert_eq!(
        (write.action, write.author),
        (Action::Pinned, Author::Person)
    );
    assert_eq!(
        lessons.pin(&pinned.id, true).expect("pinned"),
        None,
        "already so"
    );
    assert!(lessons.held().expect("held")[0].pinned);

    // Ninety days on, the pinned lesson is as it was, and the other is archived.
    let made = lessons.curate(t0 + 90 * DAY, &c).expect("curated");
    assert_eq!(actions(&made), [(Action::Archived, Author::Curator)]);
    assert_eq!(
        ids(&lessons.for_run().expect("for run")),
        [pinned.id.as_str()]
    );
    let held = lessons.held().expect("held");
    assert_eq!(
        (held.len(), held[0].pinned, held[0].stale),
        (1, true, false)
    );

    // Pinning the archived one brings it back: a run reads it again, and the curator leaves it.
    lessons
        .pin(&left.id, true)
        .expect("pinned")
        .expect("a write");
    assert_eq!(
        ids(&lessons.for_run().expect("for run")),
        [pinned.id.as_str(), left.id.as_str()]
    );
    assert_eq!(lessons.archived().expect("archived"), []);
    assert_eq!(lessons.curate(t0 + 400 * DAY, &c).expect("curated"), []);

    // Unpinned, its count starts again from then: it is not archived at once.
    let write = lessons
        .pin(&left.id, false)
        .expect("unpinned")
        .expect("a write");
    assert_eq!(write.action, Action::Unpinned);
    assert_eq!(
        lessons
            .curate(now() + 30 * DAY - HOUR, &c)
            .expect("curated"),
        []
    );
    let made = lessons
        .curate(now() + 30 * DAY + HOUR, &c)
        .expect("curated");
    assert_eq!(actions(&made), [(Action::Stale, Author::Curator)]);
    // Pinning a stale lesson: it is stale no more.
    lessons.pin(&left.id, true).expect("pinned");
    assert!(
        lessons
            .held()
            .expect("held")
            .iter()
            .all(|h| h.pinned && !h.stale)
    );

    assert!(matches!(
        lessons.pin("000000000000", true),
        Err(LearningError::NoSuchLesson(_))
    ));
}

#[test]
fn a_lesson_no_run_can_read_is_not_counted_until_one_can() {
    let (_t, store) = temp_project("learning-curator-quarantine").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let mut waiting_review = lesson(
        1,
        "look the person up in the map before reading, because the link carries it",
    );
    waiting_review.quarantined = true;
    let past_cap = lesson(
        2,
        "plan the lookups before reading, because it saves a round",
    );
    lessons.add(&waiting_review, false).expect("added");
    lessons
        .add(&past_cap, true)
        .expect("added, waiting past the cap");
    let c = Curator::default();

    // In quarantine or waiting past the cap, a lesson had no chance to be used: it is left alone.
    assert_eq!(lessons.curate(now() + 400 * DAY, &c).expect("curated"), []);
    assert_eq!(lessons.held().expect("held").len(), 2);

    // Kept at review, its count starts then.
    lessons.review(&waiting_review.id, true).expect("kept");
    assert_eq!(
        lessons
            .curate(now() + 30 * DAY - HOUR, &c)
            .expect("curated"),
        []
    );
    let made = lessons
        .curate(now() + 30 * DAY + HOUR, &c)
        .expect("curated");
    assert_eq!(actions(&made), [(Action::Stale, Author::Curator)]);
}

#[test]
fn an_archived_lesson_pinned_back_waits_when_the_cap_is_full_and_one_discarded_waits_for_review() {
    let (_t, store) = temp_project("learning-curator-cap").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let old = lesson(
        1,
        "plan the lookups before reading, because it saves a round",
    );
    lessons.add(&old, false).expect("added");
    lessons
        .curate(now() + 61 * DAY, &Curator::default())
        .expect("curated");
    assert_eq!(lessons.kept().expect("kept"), []);

    // The project's lessons fill up while it is archived.
    let long = "x".repeat(LESSONS_CAP - 60);
    lessons.add(&lesson(2, &long), false).expect("added");
    lessons
        .pin(&old.id, true)
        .expect("pinned")
        .expect("a write");
    assert_eq!(ids(&lessons.waiting().expect("waiting")), [old.id.as_str()]);
    assert_eq!(
        lessons.kept().expect("kept").len(),
        1,
        "nothing was cut for it"
    );

    // A lesson discarded at review comes back to where it stood: waiting for the person's review.
    let mut beside = lesson(3, "ask for the date first, because the rest hangs on it");
    beside.quarantined = true;
    lessons.add(&beside, true).expect("added");
    lessons.review(&beside.id, false).expect("discarded");
    lessons
        .pin(&beside.id, true)
        .expect("pinned")
        .expect("a write");
    let back = lessons.held().expect("held");
    assert_eq!(back[0].lesson.id, beside.id);
    assert!(back[0].lesson.quarantined && back[0].pinned);
    assert_eq!(
        lessons.for_run().expect("for run").len(),
        1,
        "only the long one"
    );

    // Every one of those changes is in the ledger.
    assert_eq!(
        Ledger::new(&store)
            .expect("ledger")
            .entries()
            .expect("entries")
            .len(),
        7
    );
}

#[test]
fn a_lesson_written_before_the_curator_counts_from_when_it_was_written() {
    let (_t, store) = temp_project("learning-curator-before").expect("project");
    // The project's file as it was before this step: a lesson with no count of its own.
    let before: cc_store::Migrations = ("learning", &crate::MIGRATIONS.1[..3]);
    store.migrate(before).expect("the earlier steps");
    let l = lesson(
        1,
        "plan the lookups before reading, because it saves a round",
    );
    store
        .db()
        .exec(
            "INSERT INTO lesson (id, cue, lesson, evidence, confidence, run, outcome, beside, quarantined, at)
             VALUES (?, ?, ?, '[\"w2\"]', 'high', 'ask-1', 'w1', '[]', 0, '2026-01-01 00:00:00')",
            &[l.id.as_str().into(), l.cue.as_str().into(), l.lesson.as_str().into()],
        )
        .expect("written before");
    let lessons = Lessons::new(&store).expect("lessons");
    let written = 1_767_225_600; // 2026-01-01 00:00:00, in seconds.
    let c = Curator::default();
    assert_eq!(
        lessons.curate(written + 30 * DAY - 1, &c).expect("curated"),
        []
    );
    let made = lessons.curate(written + 30 * DAY, &c).expect("curated");
    assert_eq!(actions(&made), [(Action::Stale, Author::Curator)]);
    let made = lessons.curate(written + 60 * DAY, &c).expect("curated");
    assert_eq!(actions(&made), [(Action::Archived, Author::Curator)]);
    assert!(lessons.holds(&l.id).expect("holds"));
}
