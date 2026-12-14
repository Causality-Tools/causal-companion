//! Story S103, criteria 2 and 3 (the Backlog's E15): every write is in a content-addressed ledger with
//! its author, and undoes on its own; Start fresh archives every lesson and sets the adopted harness
//! aside, in one write that can be undone.

use super::*;
use crate::adopt::tests::new_version;
use crate::curator::tests::{lesson, now};
use crate::{Adopted, Curator, DAY, Lessons, VersionState};
use cc_core::{Layer, Tree};
use cc_store::testing::temp_project;

const RULE: &str = "look the person up in the map before reading, because the link carries it";
const OTHER: &str = "plan the lookups before reading, because it saves a round";

fn sha(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// Backdates every lesson's count by this many days, as if it had been written then.
fn days_ago(store: &ProjectStore, days: i64) {
    store
        .db()
        .exec(
            "UPDATE lesson SET since = since - ?",
            &[(days * DAY).into()],
        )
        .expect("backdated");
}

fn versions(adopted: &Adopted<'_>) -> Vec<(u32, VersionState)> {
    adopted
        .versions()
        .expect("versions")
        .iter()
        .map(|v| (v.number, v.state))
        .collect()
}

#[test]
fn every_write_is_in_the_ledger_content_addressed_with_its_author() {
    let (_t, store) = temp_project("learning-ledger").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let adopted = Adopted::new(&store).expect("adopted");
    let ledger = Ledger::new(&store).expect("ledger");
    assert_eq!(ledger.entries().expect("entries"), []);

    // One write by each author: the review, the person, the curator, a run, the improve pass.
    let mut l = lesson(1, RULE);
    l.quarantined = true;
    lessons.add(&l, false).expect("written");
    lessons.review(&l.id, true).expect("kept");
    days_ago(&store, 31);
    lessons.curate(now(), &Curator::default()).expect("curated");
    lessons
        .used_by("ask-2", std::slice::from_ref(&l.id), now())
        .expect("used");
    lessons.pin(&l.id, true).expect("pinned");
    let first = new_version(
        &Tree::default(),
        "approach.md",
        "Look a name up first.",
        "ask-1",
    );
    adopted.adopt(&first).expect("adopted");
    adopted.go_back().expect("went back");

    let mut entries = ledger.entries().expect("entries");
    entries.reverse();
    let lesson_target = Target::Lesson(l.id.clone());
    assert_eq!(
        entries
            .iter()
            .map(|e| (e.target.clone(), e.action, e.author))
            .collect::<Vec<_>>(),
        [
            (lesson_target.clone(), Action::Written, Author::Review),
            (lesson_target.clone(), Action::Kept, Author::Person),
            (lesson_target.clone(), Action::Stale, Author::Curator),
            (lesson_target.clone(), Action::Fresh, Author::Run),
            (lesson_target.clone(), Action::Pinned, Author::Person),
            (Target::Adopted, Action::Adopted, Author::Improve),
            (Target::Adopted, Action::WentBack, Author::Person),
        ]
    );

    // Each is addressed by its content: the state before and after as text, each with its SHA-256,
    // and an id hashed over the write before it and its own target, action, author and states.
    let mut last = String::new();
    for e in &entries {
        assert_eq!(e.before_sha256, sha(&e.before));
        assert_eq!(e.after_sha256, sha(&e.after));
        assert_ne!(e.before_sha256, e.after_sha256, "a write changed something");
        let mut h = Sha256::new();
        for part in [
            last.as_str(),
            e.target.key().as_str(),
            e.action.key(),
            e.author.key(),
            e.before_sha256.as_str(),
            e.after_sha256.as_str(),
            "",
        ] {
            h.update(part.as_bytes());
            h.update([0]);
        }
        assert_eq!(e.id, hex::encode(h.finalize()));
        assert_eq!(e.undoes, None);
        assert_eq!(e.day.len(), 10, "a day such as 2026-11-10");
        last = e.id.clone();
    }
    // A target's writes follow on: each begins where the one before it ended.
    let of_lesson: Vec<&LedgerEntry> = entries
        .iter()
        .filter(|e| e.target == lesson_target)
        .collect();
    assert_eq!(of_lesson[0].before, "null", "not yet written");
    for pair in of_lesson.windows(2) {
        assert_eq!(pair[1].before_sha256, pair[0].after_sha256);
    }
    assert_eq!(entries[5].before, "[]", "nothing adopted");
    assert_eq!(entries[6].before_sha256, entries[5].after_sha256);
    assert_eq!(
        entries[6].after, "[]",
        "a version set aside is no part of what stands"
    );

    // The text is the state: the lesson as written, and how it stood.
    let written: Option<LessonState> = serde_json::from_str(&entries[0].after).expect("state");
    let written = written.expect("a lesson");
    assert_eq!(
        (written.cue.as_str(), written.lesson.as_str()),
        (l.cue.as_str(), RULE)
    );
    assert_eq!(written.evidence, l.evidence);
    assert!(written.quarantined && !written.pinned && !written.archived && !written.stale);
    let pinned: Option<LessonState> = serde_json::from_str(&entries[4].after).expect("state");
    assert!(pinned.expect("a lesson").pinned);
    let stood: Vec<StandingVersion> = serde_json::from_str(&entries[5].after).expect("state");
    assert_eq!(
        stood,
        [StandingVersion {
            version: 1,
            sha256: crate::edit_sha256(&first.edit),
            state: "current".into(),
        }]
    );

    // A change that leaves things as they were is no write; the same change made again is a new one.
    assert_eq!(lessons.pin(&l.id, true).expect("pinned"), None);
    assert_eq!(ledger.entries().expect("entries").len(), 7);
    let unpinned = lessons
        .pin(&l.id, false)
        .expect("unpinned")
        .expect("a write");
    let again = lessons.pin(&l.id, true).expect("pinned").expect("a write");
    assert_eq!(
        (&again.before_sha256, &again.after_sha256),
        (&entries[4].before_sha256, &entries[4].after_sha256)
    );
    assert_ne!(again.id, entries[4].id);
    assert_ne!(again.id, unpinned.id);
    // A write that fails keeps nothing: the same lesson twice is refused, and the ledger is as it was.
    assert!(lessons.add(&l, false).is_err());
    assert_eq!(ledger.entries().expect("entries").len(), 9);
}

#[test]
fn each_write_to_a_lesson_is_undone_on_its_own() {
    let (_t, store) = temp_project("learning-ledger-undo").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let ledger = Ledger::new(&store).expect("ledger");
    let mut l = lesson(1, RULE);
    l.quarantined = true;
    let other = lesson(2, OTHER);
    lessons.add(&l, false).expect("written");
    lessons.add(&other, false).expect("written");
    let others = |lessons: &Lessons<'_>| {
        let held = lessons.held().expect("held");
        held.into_iter()
            .find(|h| h.lesson.id == other.id)
            .expect("the other")
    };
    let untouched = others(&lessons);
    let last = |ledger: &Ledger<'_>| ledger.entries().expect("entries").remove(0);

    // The person's Keep, undone: the lesson waits for review again, and no run reads it.
    lessons.review(&l.id, true).expect("kept");
    assert_eq!(lessons.for_run().expect("for run").len(), 2);
    let undo = ledger.undo(&last(&ledger).id).expect("undone");
    assert_eq!((undo.action, undo.author), (Action::Undone, Author::Person));
    assert!(lessons.held().expect("held")[0].lesson.quarantined);
    assert_eq!(
        lessons.for_run().expect("for run"),
        std::slice::from_ref(&other)
    );
    // The undo is a write of its own, naming the one it undid, and is undone in turn.
    assert_eq!(
        undo.undoes.as_deref(),
        Some(ledger.entries().expect("entries")[1].id.as_str())
    );
    ledger.undo(&undo.id).expect("the undo undone");
    assert_eq!(lessons.for_run().expect("for run").len(), 2);

    // A pin, undone.
    let pin = lessons.pin(&l.id, true).expect("pinned").expect("a write");
    ledger.undo(&pin.id).expect("undone");
    assert!(lessons.held().expect("held").iter().all(|h| !h.pinned));

    // The curator's archiving, undone: a run reads the lesson again, and its count starts again, so
    // the curator does not archive it at once.
    days_ago(&store, 61);
    let made = lessons.curate(now(), &Curator::default()).expect("curated");
    assert_eq!(made.len(), 2, "both, each in a write of its own");
    assert_eq!(lessons.for_run().expect("for run"), []);
    let of_l = made
        .iter()
        .find(|e| e.target == Target::Lesson(l.id.clone()))
        .expect("its write");
    ledger.undo(&of_l.id).expect("undone");
    assert_eq!(
        lessons.for_run().expect("for run").len(),
        1,
        "only the one undone"
    );
    assert_eq!(lessons.for_run().expect("for run")[0].id, l.id);
    assert_eq!(
        lessons.archived().expect("archived"),
        std::slice::from_ref(&other),
        "the other is as it was"
    );
    assert_eq!(
        lessons.curate(now(), &Curator::default()).expect("curated"),
        []
    );
    let of_other = made
        .iter()
        .find(|e| e.target == Target::Lesson(other.id.clone()))
        .expect("its write");
    ledger.undo(&of_other.id).expect("undone");
    assert_eq!(others(&lessons), untouched);

    // A discard at review, undone: the lesson waits for review again.
    let mut third = lesson(3, "ask for the date first, because the rest hangs on it");
    third.quarantined = true;
    lessons.add(&third, false).expect("written");
    lessons.review(&third.id, false).expect("discarded");
    assert_eq!(lessons.held().expect("held").len(), 2);
    ledger.undo(&last(&ledger).id).expect("undone");
    let held = lessons.held().expect("held");
    assert_eq!(
        (held.len(), held[0].lesson.id.as_str()),
        (3, third.id.as_str())
    );
    assert!(held[0].lesson.quarantined);

    // A lesson's writing, undone: nothing is deleted, so it is archived, and no run reads it.
    let written = ledger
        .entries()
        .expect("entries")
        .into_iter()
        .find(|e| e.action == Action::Written && e.target == Target::Lesson(other.id.clone()))
        .expect("its writing");
    let undo = ledger.undo(&written.id).expect("undone");
    assert!(lessons.holds(&other.id).expect("holds"));
    assert_eq!(
        lessons.archived().expect("archived"),
        std::slice::from_ref(&other)
    );
    assert_eq!(lessons.for_run().expect("for run").len(), 1);
    ledger.undo(&undo.id).expect("the undo undone");
    assert_eq!(others(&lessons), untouched);
    assert_eq!(others(&lessons).lesson, other);
}

#[test]
fn an_undo_is_refused_in_words_when_what_it_changed_has_changed_since() {
    let (_t, store) = temp_project("learning-ledger-refused").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let ledger = Ledger::new(&store).expect("ledger");
    let l = lesson(1, RULE);
    lessons.add(&l, false).expect("written");
    let pin = lessons.pin(&l.id, true).expect("pinned").expect("a write");
    let unpin = lessons
        .pin(&l.id, false)
        .expect("unpinned")
        .expect("a write");

    // The pin is not what stands: undoing it would lose the unpinning. Nothing changes.
    let before = ledger.entries().expect("entries");
    let refused = ledger.undo(&pin.id).unwrap_err();
    assert!(matches!(refused, LearningError::ChangedSince(_)));
    let entry = cc_catalogue::Catalogued::entry(&refused);
    assert_eq!(entry.problem, "learning/changed-since");
    assert_eq!(
        entry.message,
        "That change cannot be undone on its own: what it changed has been changed again since."
    );
    assert_eq!(ledger.entries().expect("entries"), before);
    assert!(!lessons.held().expect("held")[0].pinned);
    let can_undo = |ledger: &Ledger<'_>, id: &str| {
        let listed = ledger.listed().expect("listed");
        listed
            .iter()
            .find(|l| l.entry.id == id)
            .expect("listed")
            .can_undo
    };
    assert!(!can_undo(&ledger, &pin.id));
    assert!(can_undo(&ledger, &unpin.id));

    // The later write undone first, the pin stands again and can be undone.
    ledger.undo(&unpin.id).expect("undone");
    assert!(lessons.held().expect("held")[0].pinned);
    assert!(can_undo(&ledger, &pin.id));
    ledger.undo(&pin.id).expect("undone");
    assert!(!lessons.held().expect("held")[0].pinned);

    // No such write.
    let none = ledger.undo(&"0".repeat(64)).unwrap_err();
    assert!(matches!(none, LearningError::NoSuchWrite(_)));
    assert_eq!(
        cc_catalogue::Catalogued::entry(&none).problem,
        "learning/no-such-write"
    );

    // A lesson put back among those the cap counts must fit: nothing is cut for it.
    let made = {
        days_ago(&store, 61);
        lessons.curate(now(), &Curator::default()).expect("curated")
    };
    assert_eq!(made.len(), 1);
    lessons
        .add(&lesson(2, &"x".repeat(crate::LESSONS_CAP - 60)), false)
        .expect("written");
    let no_room = ledger.undo(&made[0].id).unwrap_err();
    assert!(matches!(no_room, LearningError::NoRoom(_)));
    assert_eq!(
        cc_catalogue::Catalogued::entry(&no_room).problem,
        "learning/no-room"
    );
    assert_eq!(lessons.kept().expect("kept").len(), 1);
    assert_eq!(lessons.archived().expect("archived"), [l]);
}

#[test]
fn an_adoption_and_a_go_back_are_each_undone_on_their_own() {
    let (_t, store) = temp_project("learning-ledger-adopted").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let adopted = Adopted::new(&store).expect("adopted");
    let ledger = Ledger::new(&store).expect("ledger");
    let l = lesson(1, RULE);
    lessons.add(&l, false).expect("written");
    let first = new_version(
        &Tree::default(),
        "approach.md",
        "Look a name up first.",
        "ask-1",
    );
    let v1 = adopted.adopt(&first).expect("adopted");
    let second = new_version(&first.layer, "tools.md", "resolve finds a name.", "ask-2");
    adopted.adopt(&second).expect("adopted");
    let entries = ledger.entries().expect("entries");
    assert_eq!(
        (entries[0].action, entries[0].author),
        (Action::Adopted, Author::Improve)
    );

    // The second adoption, undone: the first version is the project's again, exactly as adopted, and
    // the second is set aside, never deleted. The lesson is as it was.
    ledger.undo(&entries[0].id).expect("undone");
    assert_eq!(
        versions(&adopted),
        [(2, VersionState::SetAside), (1, VersionState::Current)]
    );
    assert_eq!(adopted.current().expect("current"), Some(v1.clone()));
    assert_eq!(adopted.layer().expect("layer").tree, first.layer);
    assert_eq!(
        lessons.for_run().expect("for run"),
        std::slice::from_ref(&l)
    );

    // The undo, undone: the second version is the project's again.
    let undo = ledger.entries().expect("entries").remove(0);
    ledger.undo(&undo.id).expect("the undo undone");
    assert_eq!(
        versions(&adopted),
        [(2, VersionState::Current), (1, VersionState::Earlier)]
    );
    assert_eq!(adopted.layer().expect("layer").tree, second.layer);

    // Go back, undone: the version gone back from is the project's again.
    adopted.go_back().expect("went back");
    let back = ledger.entries().expect("entries").remove(0);
    assert_eq!(
        (back.action, back.author),
        (Action::WentBack, Author::Person)
    );
    assert_eq!(adopted.layer().expect("layer").tree, first.layer);
    ledger.undo(&back.id).expect("undone");
    assert_eq!(
        versions(&adopted),
        [(2, VersionState::Current), (1, VersionState::Earlier)]
    );

    // The first adoption cannot be undone on its own while the second stands on it.
    let first_adoption = ledger
        .entries()
        .expect("entries")
        .into_iter()
        .rev()
        .find(|e| e.action == Action::Adopted)
        .expect("the first adoption");
    assert!(matches!(
        ledger.undo(&first_adoption.id),
        Err(LearningError::ChangedSince(_))
    ));
    assert_eq!(
        versions(&adopted),
        [(2, VersionState::Current), (1, VersionState::Earlier)]
    );
}

#[test]
fn start_fresh_archives_every_lesson_and_sets_the_adopted_harness_aside_in_one_write_undone_whole()
{
    let (_t, store) = temp_project("learning-ledger-fresh").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let adopted = Adopted::new(&store).expect("adopted");
    let ledger = Ledger::new(&store).expect("ledger");
    assert!(matches!(
        ledger.start_fresh(),
        Err(LearningError::NothingLearned)
    ));

    // A pinned lesson, one waiting for review, one a run reads and one discarded; two versions.
    let pinned = lesson(1, RULE);
    let mut waiting = lesson(2, OTHER);
    waiting.quarantined = true;
    let read = lesson(3, "ask for the date first, because the rest hangs on it");
    let mut discarded = lesson(
        4,
        "read the newest file first, because it supersedes the rest",
    );
    discarded.quarantined = true;
    for l in [&pinned, &waiting, &read, &discarded] {
        lessons.add(l, false).expect("written");
    }
    lessons.pin(&pinned.id, true).expect("pinned");
    lessons.review(&discarded.id, false).expect("discarded");
    let first = new_version(
        &Tree::default(),
        "approach.md",
        "Look a name up first.",
        "ask-1",
    );
    adopted.adopt(&first).expect("adopted");
    let second = new_version(&first.layer, "tools.md", "resolve finds a name.", "ask-2");
    adopted.adopt(&second).expect("adopted");

    let held_before = lessons.held().expect("held");
    let for_run_before = lessons.for_run().expect("for run");
    let versions_before = adopted.versions().expect("versions");
    assert_eq!((held_before.len(), for_run_before.len()), (3, 2));
    let writes_before = ledger.entries().expect("entries").len();

    // Start fresh: one write, by the person.
    let fresh = ledger.start_fresh().expect("started fresh");
    assert_eq!(
        (fresh.target.clone(), fresh.action, fresh.author),
        (Target::Learning, Action::StartedFresh, Author::Person)
    );
    assert_eq!(ledger.entries().expect("entries").len(), writes_before + 1);
    assert_eq!(
        fresh.words(),
        "You started this project fresh: 3 lessons archived, and its adopted harness set aside."
    );

    // The next run plans as if the project had learned nothing: no lesson, and what it inherits.
    assert_eq!(lessons.for_run().expect("for run"), []);
    assert_eq!(lessons.held().expect("held"), []);
    assert_eq!(lessons.kept().expect("kept"), []);
    assert_eq!(adopted.current().expect("current"), None);
    assert_eq!(adopted.layer().expect("layer"), Layer::default());
    assert_eq!(adopted.standing().expect("standing"), []);
    // Nothing is deleted.
    assert_eq!(lessons.archived().expect("archived").len(), 4);
    assert_eq!(
        versions(&adopted),
        [(2, VersionState::SetAside), (1, VersionState::SetAside)]
    );
    // Nothing is left to start fresh from.
    assert!(matches!(
        ledger.start_fresh(),
        Err(LearningError::NothingLearned)
    ));

    // One undo puts all of it back: each lesson as it stood, the pin and the discard among them, and
    // each version.
    let undo = ledger.undo(&fresh.id).expect("undone");
    assert_eq!(undo.undoes.as_deref(), Some(fresh.id.as_str()));
    assert_eq!(ledger.entries().expect("entries").len(), writes_before + 2);
    assert_eq!(lessons.held().expect("held"), held_before);
    assert_eq!(lessons.for_run().expect("for run"), for_run_before);
    assert_eq!(
        lessons.archived().expect("archived"),
        std::slice::from_ref(&discarded)
    );
    assert_eq!(adopted.versions().expect("versions"), versions_before);
    assert_eq!(adopted.layer().expect("layer").tree, second.layer);
    assert_eq!(undo.after_sha256, fresh.before_sha256, "exactly as it was");

    // Started fresh again, then a lesson learned since: it is no part of what Start fresh changed, so
    // the undo is not held to it, and leaves it as it is.
    let again = ledger.start_fresh().expect("started fresh");
    let since = lesson(5, "count the sources first, because a gap shows early");
    lessons.add(&since, false).expect("written");
    assert!(
        ledger.listed().expect("listed")[1].can_undo,
        "Start fresh can still be undone"
    );
    ledger.undo(&again.id).expect("undone");
    let mut for_run = for_run_before.clone();
    for_run.push(since.clone());
    assert_eq!(lessons.for_run().expect("for run"), for_run);
    assert_eq!(adopted.versions().expect("versions"), versions_before);
    assert_eq!(
        lessons.archived().expect("archived"),
        std::slice::from_ref(&discarded)
    );
}

#[test]
fn start_fresh_stays_undoable_when_a_lesson_written_since_is_itself_undone() {
    let (_t, store) = temp_project("learning-fresh-since").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let adopted = Adopted::new(&store).expect("adopted");
    let ledger = Ledger::new(&store).expect("ledger");
    let (a, b) = (lesson(1, RULE), lesson(2, OTHER));
    // One the curator archived before, which the person pins after: Start fresh never changed it.
    let old = lesson(3, "ask for the date first, because the rest hangs on it");
    lessons.add(&old, false).expect("written");
    lessons
        .curate(now() + 61 * DAY, &Curator::default())
        .expect("curated");
    lessons.add(&a, false).expect("written");
    lessons.add(&b, false).expect("written");
    let first = new_version(
        &Tree::default(),
        "approach.md",
        "Look a name up first.",
        "ask-1",
    );
    adopted.adopt(&first).expect("adopted");
    let fresh = ledger.start_fresh().expect("started fresh");

    // The very next review writes a lesson, and the person undoes its writing: it is archived, never
    // deleted, so the project's lessons are not what Start fresh left. Its undo is held to what it
    // changed alone, and still stands.
    let since = lesson(5, "count the sources first, because a gap shows early");
    lessons.add(&since, false).expect("written");
    let written = ledger.entries().expect("entries")[0].clone();
    assert_eq!(written.action, Action::Written);
    ledger.undo(&written.id).expect("its writing undone");
    lessons
        .pin(&old.id, true)
        .expect("pinned")
        .expect("a write");
    let start = |l: &Ledger<'_>| {
        l.listed()
            .expect("listed")
            .into_iter()
            .find(|c| c.entry.id == fresh.id)
            .expect("Start fresh")
    };
    assert!(start(&ledger).can_undo);

    ledger.undo(&fresh.id).expect("Start fresh undone");
    // What it changed is back; what it never changed is as the person left it since.
    let read: Vec<String> = lessons
        .for_run()
        .expect("for run")
        .into_iter()
        .map(|l| l.id)
        .collect();
    assert_eq!(read, [old.id.clone(), a.id.clone(), b.id.clone()]);
    assert!(lessons.held().expect("held")[0].pinned, "the pin stands");
    assert_eq!(
        lessons.archived().expect("archived"),
        std::slice::from_ref(&since)
    );
    assert_eq!(versions(&adopted), [(1, VersionState::Current)]);
    assert_eq!(adopted.layer().expect("layer").tree, first.layer);
    assert!(!start(&ledger).can_undo, "it was undone");
}

#[test]
fn start_fresh_is_not_undone_over_a_later_write_to_what_it_changed_until_that_is_undone() {
    let (_t, store) = temp_project("learning-fresh-later").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let adopted = Adopted::new(&store).expect("adopted");
    let ledger = Ledger::new(&store).expect("ledger");
    let (a, b) = (lesson(1, RULE), lesson(2, OTHER));
    lessons.add(&a, false).expect("written");
    lessons.add(&b, false).expect("written");
    let first = new_version(
        &Tree::default(),
        "approach.md",
        "Look a name up first.",
        "ask-1",
    );
    adopted.adopt(&first).expect("adopted");
    let fresh = ledger.start_fresh().expect("started fresh");

    // The person pins a lesson it archived, which brings it back: the undo would lose the pin.
    let pin = lessons.pin(&a.id, true).expect("pinned").expect("a write");
    let refused = ledger.undo(&fresh.id).expect_err("changed since");
    assert!(matches!(refused, LearningError::ChangedSince(_)));
    assert_eq!(
        cc_catalogue::Catalogued::entry(&refused).next_step,
        "Nothing was changed. Undo the later change to it first, under Changes in Memory."
    );
    // The words hold: the later write undone, Start fresh can be undone again.
    ledger.undo(&pin.id).expect("the pin undone");

    // A win adopted since: the undo would set it aside unsaid.
    let second = new_version(
        &Tree::default(),
        "tools.md",
        "resolve finds a name.",
        "ask-2",
    );
    adopted.adopt(&second).expect("adopted");
    let adoption = ledger.entries().expect("entries")[0].clone();
    assert_eq!(adoption.action, Action::Adopted);
    assert!(matches!(
        ledger.undo(&fresh.id),
        Err(LearningError::ChangedSince(_))
    ));
    assert_eq!(lessons.for_run().expect("for run"), []);
    assert_eq!(
        adopted.current().expect("current").map(|v| v.number),
        Some(2)
    );
    ledger.undo(&adoption.id).expect("the adoption undone");

    ledger.undo(&fresh.id).expect("Start fresh undone");
    assert_eq!(lessons.for_run().expect("for run"), [a.clone(), b.clone()]);
    assert!(lessons.held().expect("held").iter().all(|h| !h.pinned));
    assert_eq!(
        versions(&adopted),
        [(2, VersionState::SetAside), (1, VersionState::Current)]
    );
    assert_eq!(adopted.layer().expect("layer").tree, first.layer);
}

#[test]
fn a_lesson_start_freshs_undo_puts_back_past_the_cap_waits_and_nothing_is_cut_for_it() {
    let (_t, store) = temp_project("learning-fresh-cap").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let ledger = Ledger::new(&store).expect("ledger");
    let (a, b) = (lesson(1, RULE), lesson(2, &"y".repeat(400)));
    lessons.add(&a, false).expect("written");
    lessons.add(&b, false).expect("written");
    let fresh = ledger.start_fresh().expect("started fresh");

    // The project's lessons fill up again after it.
    let long = lesson(3, &"x".repeat(LESSONS_CAP - 300));
    lessons.add(&long, false).expect("written");

    // The undo is not refused: the earliest written takes the room there is, and the one that no
    // longer fits waits past the cap.
    let undo = ledger.undo(&fresh.id).expect("undone");
    let ids = |list: Vec<crate::Lesson>| list.into_iter().map(|l| l.id).collect::<Vec<_>>();
    assert_eq!(
        ids(lessons.kept().expect("kept")),
        [a.id.clone(), long.id.clone()]
    );
    assert_eq!(
        ids(lessons.waiting().expect("waiting")),
        std::slice::from_ref(&b.id)
    );
    assert!(crate::used(&lessons.kept().expect("kept")) <= LESSONS_CAP);
    assert_eq!(lessons.archived().expect("archived"), []);

    // Undone in turn, all of it is as Start fresh left it, and that can be undone once more.
    ledger.undo(&undo.id).expect("the undo undone");
    assert_eq!(
        ids(lessons.kept().expect("kept")),
        std::slice::from_ref(&long.id)
    );
    assert_eq!(lessons.archived().expect("archived").len(), 2);
    assert!(
        ledger
            .listed()
            .expect("listed")
            .iter()
            .find(|c| c.entry.id == fresh.id)
            .expect("Start fresh")
            .can_undo
    );
}

#[test]
fn the_ledger_lists_each_write_in_a_sentence_saying_whether_it_can_be_undone() {
    let (_t, store) = temp_project("learning-ledger-listed").expect("project");
    let lessons = Lessons::new(&store).expect("lessons");
    let adopted = Adopted::new(&store).expect("adopted");
    let ledger = Ledger::new(&store).expect("ledger");
    let l = lesson(1, RULE);
    lessons.add(&l, false).expect("written");
    let pin = lessons.pin(&l.id, true).expect("pinned").expect("a write");
    ledger.undo(&pin.id).expect("undone");
    adopted
        .adopt(&new_version(
            &Tree::default(),
            "approach.md",
            "Look a name up first.",
            "ask-1",
        ))
        .expect("adopted");
    adopted.go_back().expect("went back");

    let listed = ledger.listed().expect("listed");
    let said: Vec<(&str, bool)> = listed
        .iter()
        .map(|l| (l.words.as_str(), l.can_undo))
        .collect();
    let when = format!("when {}: {RULE}", l.cue);
    assert_eq!(
        said,
        [
            (
                "You went back from version 1 of this project's harness.",
                true
            ),
            (
                "An improve pass's win was adopted as version 1 of this project's harness.",
                false
            ),
            (
                format!("You undid this: You pinned a lesson: {when}").as_str(),
                true
            ),
            (format!("You pinned a lesson: {when}").as_str(), false),
            // The writing stands again as it left the lesson, the pin being undone.
            (format!("The review wrote a lesson: {when}").as_str(), true),
        ]
    );
}
