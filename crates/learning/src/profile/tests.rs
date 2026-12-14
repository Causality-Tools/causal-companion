//! Story S104: the user profile (the Backlog's E15). What it holds and its caps, that only the
//! person's own words are written, the undo of one change, the pause and a Private turn, each with
//! no model.

use super::*;
use cc_store::testing::TempDir;

fn person(name: &str) -> (TempDir, PersonStore) {
    let t = TempDir::new(name).expect("temp");
    let dir = cc_store::DataDir::new(t.path().join("data"));
    let store = PersonStore::open(&dir, &cc_store::Key::generate(), &[7; 32]).expect("person");
    (t, store)
}

fn here(turn: u32) -> Origin<'static> {
    Origin {
        project: "p1",
        turn: Some(turn),
        private: false,
    }
}

fn remembered(kept: Kept) -> Change {
    match kept {
        Kept::Remembered(c) => c,
        other => panic!("not remembered: {other:?}"),
    }
}

/// S104, criterion 1: a typed preference is one of its field's enumerated values, and a later one for
/// the same field takes its place; a free-text one is the person's sentence, word for word. A run's
/// prompt carries each on a line.
#[test]
fn the_profile_holds_typed_preferences_and_the_persons_own_sentences() {
    let (_t, store) = person("profile-holds");
    let profile = Profile::new(&store).expect("profile");
    assert!(profile.typed().expect("typed").is_empty());
    assert!(profile.lines().expect("lines").is_empty());

    let words = PersonWords::message(
        "Keep answers short. Always name the page a figure is on! Who decided the opening date?",
    );
    assert_eq!(
        words.sentences(),
        [
            "Keep answers short.",
            "Always name the page a figure is on!",
            "Who decided the opening date?"
        ]
    );
    let short = remembered(
        profile
            .remember(&words, 0, Heard::Typed(Preference::LengthShort), here(1))
            .expect("kept"),
    );
    assert_eq!(short.words, "you like short answers");
    assert_eq!((short.turn, short.undone), (Some(1), false));
    let note = remembered(
        profile
            .remember(&words, 1, Heard::Free, here(1))
            .expect("kept"),
    );
    assert_eq!(note.words, "\"Always name the page a figure is on!\"");
    // A question states nothing, and a sentence that is none of theirs is nothing to write from.
    assert_eq!(
        profile
            .remember(&words, 2, Heard::Nothing, here(1))
            .expect("asked"),
        Kept::Nothing
    );
    assert_eq!(
        profile
            .remember(&words, 9, Heard::Free, here(1))
            .expect("asked"),
        Kept::Nothing
    );

    assert_eq!(profile.typed().expect("typed"), [Preference::LengthShort]);
    assert_eq!(
        profile.lines().expect("lines"),
        [
            "Keep answers short.",
            "In their words: \"Always name the page a figure is on!\""
        ]
    );
    // Said again, nothing changes; another value of the field takes its place.
    assert_eq!(
        profile
            .remember(&words, 0, Heard::Typed(Preference::LengthShort), here(2))
            .expect("asked"),
        Kept::Nothing
    );
    assert_eq!(
        profile
            .remember(&words, 1, Heard::Free, here(2))
            .expect("asked"),
        Kept::Nothing
    );
    let detailed = PersonWords::edit("Give me detailed answers from now on.");
    remembered(
        profile
            .remember(
                &detailed,
                0,
                Heard::Typed(Preference::LengthDetailed),
                here(2),
            )
            .expect("kept"),
    );
    assert_eq!(
        profile.typed().expect("typed"),
        [Preference::LengthDetailed]
    );
    // Every value belongs to one field, and reads back by its key.
    for p in Preference::ALL {
        assert_eq!(Preference::from_key(p.key()), Some(p));
        assert!(p.field().values().contains(&p));
    }
}

/// S104, criterion 1: the free-text list is capped at 20 sentences of at most 300 characters. Past
/// either, the sentence is not kept and the writer says which, never cutting one to fit.
#[test]
fn the_free_text_list_is_capped_and_a_sentence_is_never_cut() {
    let (_t, store) = person("profile-cap");
    let profile = Profile::new(&store).expect("profile");
    for n in 0..NOTES_CAP {
        let words = PersonWords::message(&format!("Always do thing number {n} for me"));
        remembered(
            profile
                .remember(&words, 0, Heard::Free, here(1))
                .expect("kept"),
        );
    }
    let more = PersonWords::message("Always do one more thing for me");
    assert_eq!(
        profile
            .remember(&more, 0, Heard::Free, here(2))
            .expect("asked"),
        Kept::Full
    );
    assert_eq!(profile.notes().expect("notes").len(), NOTES_CAP);
    // A typed preference still has its field.
    remembered(
        profile
            .remember(&more, 0, Heard::Typed(Preference::ToneFormal), here(2))
            .expect("kept"),
    );
    // Removing one makes room.
    let first = profile.notes().expect("notes")[0].id;
    profile.forget(first).expect("forgotten");
    remembered(
        profile
            .remember(&more, 0, Heard::Free, here(3))
            .expect("kept"),
    );

    let long = PersonWords::message(&format!("Always {}", "and again ".repeat(40)));
    assert!(long.sentences()[0].chars().count() > NOTE_CHARS);
    assert_eq!(
        profile
            .remember(&long, 0, Heard::Free, here(4))
            .expect("asked"),
        Kept::TooLong
    );
    assert_eq!(profile.notes().expect("notes").len(), NOTES_CAP);
    // Only the first sentences of a long message are any the writer has.
    let many = PersonWords::message(&"One more. ".repeat(SENTENCES_CAP + 5));
    assert_eq!(many.sentences().len(), SENTENCES_CAP);
}

/// S104, criterion 1: only the person's words can be written. What a decision made of a sentence
/// carries no text, so a sentence that is not one of the person's own cannot be kept, whatever was
/// decided of it; and a decision below the line, or with a key that is no option, hears nothing.
#[test]
fn only_the_persons_own_words_reach_the_profile() {
    let (_t, store) = person("profile-own-words");
    let profile = Profile::new(&store).expect("profile");
    let question = PersonWords::message("What does the report say about the opening?");
    // The person's question has one sentence. A free-text preference "heard" at any other place has
    // no sentence of theirs to keep, so nothing is written: there is no way to hand the writer text.
    for at in 1..4 {
        assert_eq!(
            profile
                .remember(&question, at, Heard::Free, here(1))
                .expect("asked"),
            Kept::Nothing
        );
    }
    assert!(profile.notes().expect("notes").is_empty());
    // What is kept is their sentence, byte for byte.
    remembered(
        profile
            .remember(&question, 0, Heard::Free, here(1))
            .expect("kept"),
    );
    assert_eq!(
        profile.notes().expect("notes")[0].text,
        "What does the report say about the opening?"
    );

    assert_eq!(
        Heard::from_choice("length_short", 0.9),
        Heard::Typed(Preference::LengthShort)
    );
    assert_eq!(Heard::from_choice(OTHER_KEY, HEARD_LINE), Heard::Free);
    assert_eq!(
        Heard::from_choice("length_short", HEARD_LINE - 0.01),
        Heard::Nothing
    );
    assert_eq!(Heard::from_choice(NONE_KEY, 1.0), Heard::Nothing);
    assert_eq!(Heard::from_choice("anything else", 1.0), Heard::Nothing);
    assert_eq!(Heard::from_choice(OTHER_KEY, f64::NAN), Heard::Nothing);
    // The decision reads their sentences, numbered, and nothing else.
    let two = PersonWords::message("Keep answers short. Who decided?");
    assert_eq!(state(&two), "1. Keep answers short.\n2. Who decided?");
    assert!(instructions(2).starts_with("Sentence 2 was written by a person"));
    // The decision's options: none, each typed value, and other.
    let keys: Vec<&str> = options().iter().map(|(k, _)| *k).collect();
    assert_eq!(keys.len(), Preference::ALL.len() + 2);
    assert_eq!((keys[0], keys[keys.len() - 1]), (NONE_KEY, OTHER_KEY));
}

/// S104, criterion 2: a change is undone on its own. A typed field goes back to what it held before,
/// a free-text preference is removed, and a field changed again since is refused in words. Undone
/// changes are no longer among those a project's thread shows.
#[test]
fn a_change_is_undone_on_its_own() {
    let (_t, store) = person("profile-undo");
    let profile = Profile::new(&store).expect("profile");
    let words = PersonWords::message("Keep it short. Always name the page.");
    let short = remembered(
        profile
            .remember(&words, 0, Heard::Typed(Preference::LengthShort), here(1))
            .expect("kept"),
    );
    let note = remembered(
        profile
            .remember(&words, 1, Heard::Free, here(1))
            .expect("kept"),
    );
    let later = PersonWords::message("Detailed answers, please.");
    let detailed = remembered(
        profile
            .remember(&later, 0, Heard::Typed(Preference::LengthDetailed), here(2))
            .expect("kept"),
    );
    // The thread shows what still stands: the note, and the field's latest change alone.
    assert_eq!(
        profile.said_in("p1").expect("said"),
        [note.clone(), detailed.clone()]
    );
    assert!(profile.said_in("p2").expect("said").is_empty());

    // The first change's field has been changed again: undoing it alone is refused, nothing changed.
    let refused = profile.undo(short.id).expect_err("changed since");
    assert!(
        matches!(refused, LearningError::ProfileChangedSince(ref f) if f == "length"),
        "{refused}"
    );
    assert_eq!(
        profile.typed().expect("typed"),
        [Preference::LengthDetailed]
    );
    // The later one undone, the field holds what it held before; then the first can be undone too.
    assert!(profile.undo(detailed.id).expect("undone").undone);
    assert_eq!(profile.typed().expect("typed"), [Preference::LengthShort]);
    assert_eq!(
        profile.said_in("p1").expect("said"),
        [short.clone(), note.clone()]
    );
    // Said again in a later turn after another value: the earlier change of the same value is not
    // the one that stands, and undoing it alone is refused.
    let third = remembered(
        profile
            .remember(&later, 0, Heard::Typed(Preference::LengthDetailed), here(3))
            .expect("kept"),
    );
    let again = remembered(
        profile
            .remember(&words, 0, Heard::Typed(Preference::LengthShort), here(4))
            .expect("kept"),
    );
    assert_eq!(
        profile.said_in("p1").expect("said"),
        [note.clone(), again.clone()]
    );
    assert!(matches!(
        profile.undo(short.id),
        Err(LearningError::ProfileChangedSince(_))
    ));
    profile.undo(again.id).expect("undone");
    profile.undo(third.id).expect("undone");
    assert_eq!(profile.typed().expect("typed"), [Preference::LengthShort]);
    // The person's own choice under About you changes it too: the change no longer stands.
    profile
        .set(Field::Length, Some(Preference::LengthDetailed))
        .expect("set");
    assert_eq!(
        profile.said_in("p1").expect("said"),
        std::slice::from_ref(&note)
    );
    assert!(matches!(
        profile.undo(short.id),
        Err(LearningError::ProfileChangedSince(_))
    ));
    profile
        .set(Field::Length, Some(Preference::LengthShort))
        .expect("set");
    profile.undo(short.id).expect("undone");
    assert!(profile.typed().expect("typed").is_empty());
    // A sentence the person removed themselves is no longer shown with an undo.
    let other = remembered(
        profile
            .remember(
                &PersonWords::message("Never use tables"),
                0,
                Heard::Free,
                here(5),
            )
            .expect("kept"),
    );
    let removed = profile.notes().expect("notes")[1].id;
    profile.forget(removed).expect("removed");
    assert_eq!(
        profile.said_in("p1").expect("said"),
        std::slice::from_ref(&note)
    );
    assert!(profile.undo(other.id).expect("nothing left to undo").undone);
    // The note goes; undone twice it stays undone.
    profile.undo(note.id).expect("undone");
    assert!(profile.undo(note.id).expect("again").undone);
    assert!(profile.notes().expect("notes").is_empty());
    assert!(profile.lines().expect("lines").is_empty());
    assert!(profile.said_in("p1").expect("said").is_empty());
    assert!(matches!(
        profile.undo(999),
        Err(LearningError::NoSuchChange(999))
    ));
}

/// S104: paused, nothing is written from a turn, and what is held stays and can be changed by the
/// person themselves; a Private project's turn writes nothing either. A deleted project's changes
/// no longer name it, and what they taught stays.
#[test]
fn paused_or_private_nothing_is_written() {
    let (_t, store) = person("profile-paused");
    let profile = Profile::new(&store).expect("profile");
    assert!(profile.learning().expect("on by default"));
    let words = PersonWords::message("Keep it short. Always name the page.");
    let private = Origin {
        private: true,
        ..here(1)
    };
    assert_eq!(
        profile
            .remember(&words, 0, Heard::Typed(Preference::LengthShort), private)
            .expect("asked"),
        Kept::Nothing
    );
    assert_eq!(
        profile
            .remember(&words, 1, Heard::Free, private)
            .expect("asked"),
        Kept::Nothing
    );

    profile.set_learning(false).expect("paused");
    assert!(!profile.learning().expect("paused"));
    assert_eq!(
        profile
            .remember(&words, 0, Heard::Typed(Preference::LengthShort), here(1))
            .expect("asked"),
        Kept::Nothing
    );
    assert_eq!(
        profile
            .remember(&words, 1, Heard::Free, here(1))
            .expect("asked"),
        Kept::Nothing
    );
    assert!(profile.lines().expect("lines").is_empty());
    // Their own choice is theirs to make, paused or not; a value of another field is refused.
    profile
        .set(Field::Tone, Some(Preference::ToneFormal))
        .expect("set");
    assert!(
        profile
            .set(Field::Tone, Some(Preference::LengthShort))
            .is_err()
    );
    assert_eq!(profile.lines().expect("lines"), ["Write in a formal tone."]);
    profile.set(Field::Tone, None).expect("cleared");
    assert!(profile.typed().expect("typed").is_empty());

    profile.set_learning(true).expect("resumed");
    remembered(
        profile
            .remember(&words, 1, Heard::Free, here(1))
            .expect("kept"),
    );
    Profile::project_deleted(&store, "p1").expect("deleted");
    assert!(profile.said_in("p1").expect("said").is_empty());
    assert_eq!(profile.notes().expect("notes").len(), 1);
}

/// How many of the profile's changes still keep a sentence's words or the project it was said in.
fn kept_with_words(store: &PersonStore) -> i64 {
    store
        .db()
        .rows(
            "SELECT count(*) FROM profile_change
             WHERE note IS NOT NULL AND (text IS NOT NULL OR project IS NOT NULL)",
            &[],
        )
        .expect("rows")[0]
        .int(0)
        .expect("a count")
}

/// S104: a sentence the person removes or undoes is kept nowhere, its change holding neither its
/// words nor where it was said. A project marked Private takes back the sentences its turns taught,
/// and those alone: a typed value they set stays, with its undo, and so does another project's
/// sentence.
#[test]
fn a_sentence_removed_or_taken_back_is_kept_nowhere() {
    let (_t, store) = person("profile-taken-back");
    let profile = Profile::new(&store).expect("profile");
    let words = PersonWords::message("Keep it short. Always name the page. Never use tables.");
    let short = remembered(
        profile
            .remember(&words, 0, Heard::Typed(Preference::LengthShort), here(1))
            .expect("kept"),
    );
    let page = remembered(
        profile
            .remember(&words, 1, Heard::Free, here(1))
            .expect("kept"),
    );
    let tables = remembered(
        profile
            .remember(&words, 2, Heard::Free, here(1))
            .expect("kept"),
    );
    let elsewhere = Origin {
        project: "p2",
        ..here(1)
    };
    let other = remembered(
        profile
            .remember(
                &PersonWords::message("Spell it the British way"),
                0,
                Heard::Free,
                elsewhere,
            )
            .expect("kept"),
    );
    assert_eq!(kept_with_words(&store), 3);

    // Removed under About you, and undone from the thread: neither's words are left in the file.
    let removed = profile.notes().expect("notes")[0].id;
    profile.forget(removed).expect("removed");
    assert_eq!(kept_with_words(&store), 2);
    let undone = profile.undo(tables.id).expect("undone");
    assert!(undone.undone);
    assert_eq!(
        undone.words,
        "a preference in your own words, since removed"
    );
    assert_eq!(kept_with_words(&store), 1);
    assert!(profile.undo(page.id).expect("already gone").undone);

    // The project marked Private: its sentences are taken back, the typed value stays.
    let again = remembered(
        profile
            .remember(&words, 1, Heard::Free, here(2))
            .expect("kept"),
    );
    assert_eq!(Profile::project_private(&store, "p1").expect("taken"), 1);
    assert_eq!(Profile::project_private(&store, "p1").expect("again"), 0);
    assert_eq!(kept_with_words(&store), 1, "the other project's");
    assert_eq!(
        profile.lines().expect("lines"),
        [
            "Keep answers short.",
            "In their words: \"Spell it the British way\""
        ]
    );
    assert_eq!(
        profile.said_in("p1").expect("said"),
        std::slice::from_ref(&short)
    );
    assert_eq!(
        profile.said_in("p2").expect("said"),
        std::slice::from_ref(&other)
    );
    assert!(profile.undo(again.id).expect("nothing left").undone);
    profile.undo(short.id).expect("undone");
    assert!(profile.typed().expect("typed").is_empty());
}
