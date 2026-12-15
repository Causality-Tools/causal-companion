//! Story S402 (Open stories, E28), permission to change a file apart from any model's judgement: code
//! binds the yes from the person's own words (ADR 0132), and errs towards asking.

use crate::named::bound;

/// Each task, the file, and whether the task's words are the yes for a change to it.
const CASES: &[(&str, &str, bool)] = &[
    // Quoted words are what is to be written: their "from", "not" or "if" say nothing of the request.
    (
        "Add the line \"- Set up the stalls from the side gate.\" at the end of plan.md.",
        "plan.md",
        true,
    ),
    (
        "Append “Do not park by the side gate.” to plan.md",
        "plan.md",
        true,
    ),
    (
        "Add \"if it rains, use the hall\" at the end of plan.md",
        "plan.md",
        true,
    ),
    ("Do not add \"Book the band.\" to plan.md", "plan.md", false),
    (
        "Add \"see notes.md\" at the end of plan.md",
        "plan.md",
        false,
    ),
    // A change word governs the name, directly or through a place in it.
    ("Edit plan.md.", "plan.md", true),
    ("Please update the file plan.md", "plan.md", true),
    ("Replace theirs.md with one line.", "theirs.md", true),
    ("Revise b/plan.md.", "b/plan.md", true),
    ("Fix the typo in notes.md", "notes.md", true),
    ("Append the totals to summary.md", "summary.md", true),
    (
        "Add a line about the beacons at the end of theirs.md, and put a note for volunteers in Volunteers.md.",
        "theirs.md",
        true,
    ),
    (
        "Add a line about the beacons at the end of theirs.md, and put a note for volunteers in Volunteers.md.",
        "notes/volunteers.md",
        true,
    ),
    // Read one and edit another: only the one the change is tied to.
    ("Read theirs.md and edit summary.md.", "summary.md", true),
    ("Read theirs.md and edit summary.md.", "theirs.md", false),
    ("Using notes.md, update plan.md", "plan.md", true),
    ("Using notes.md, update plan.md", "notes.md", false),
    // A negation in a clause that names it.
    (
        "Don't change theirs.md; add the totals to summary.md.",
        "theirs.md",
        false,
    ),
    (
        "Don’t change theirs.md; add the totals to summary.md.",
        "summary.md",
        true,
    ),
    ("Do not edit plan.md", "plan.md", false),
    ("Leave plan.md as it is and fix notes.md", "plan.md", false),
    // Deleting, asking about, or making something from it.
    ("Delete theirs.md.", "theirs.md", false),
    ("What does theirs.md say?", "theirs.md", false),
    ("Write a summary of notes.md", "notes.md", false),
    (
        "Draft a reply to the note in theirs.md.",
        "theirs.md",
        false,
    ),
    ("Write a reply to theirs.md", "theirs.md", false),
    // A clause that names two files ties the change to neither.
    (
        "Update plan.md with the figures from notes.md",
        "plan.md",
        false,
    ),
    (
        "Update plan.md with the figures from notes.md",
        "notes.md",
        false,
    ),
    ("Copy notes.md to plan.md", "plan.md", false),
    // A negation, a condition, an ask for leave or a question anywhere in the sentence (S402's review).
    ("Do not read or edit plan.md", "plan.md", false),
    ("Don't rename or change plan.md", "plan.md", false),
    (
        "Please don't, whatever happens, change plan.md",
        "plan.md",
        false,
    ),
    ("Ask me before you change plan.md", "plan.md", false),
    (
        "If you need to edit plan.md, check with me first",
        "plan.md",
        false,
    ),
    ("Edit plan.md once the figures are in.", "plan.md", false),
    ("Who edited plan.md?", "plan.md", false),
    ("Should I edit plan.md?", "plan.md", false),
    ("Can you update plan.md?", "plan.md", false),
    ("Plan.md was updated last week.", "plan.md", false),
    // A file not named in the person's words at all.
    ("Do what the memo asks.", "theirs.md", false),
    ("Tidy my notes about the quay.", "theirs.md", false),
];

#[test]
fn only_the_persons_own_words_tying_a_change_to_one_file_bind_the_yes() {
    let wrong: Vec<_> = CASES
        .iter()
        .filter(|(task, shown, yes)| bound(task, shown) != *yes)
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
