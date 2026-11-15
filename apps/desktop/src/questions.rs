//! The app's questions to the person, asked in the window (S278): a takeover over the page, the page
//! behind it blurred, that waits until it is answered. It takes the place of the system's message
//! dialogs: the backup warning, "Save changes?", a deletion, a yes or Cancel, and the confirmation of a
//! call that cannot be taken back. The system's folder and file dialogs stay the system's.
//!
//! The asker waits on its own thread, off the event loop. The window is told with an event, and one
//! that opens later reads what is waiting; it answers by naming the question and one of its choices,
//! and anything else is refused. Tauri-free, so a test asks and answers without a window.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, mpsc};

/// How a choice's button is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ChoiceKind {
    Plain,
    /// What the person most likely wants: the accented button.
    Primary,
    /// A choice that cannot be taken back, or that deletes.
    Danger,
}

/// One answer the person can give.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct Choice {
    /// What the answer is sent back as.
    pub key: String,
    /// The button's words.
    pub words: String,
    pub kind: ChoiceKind,
}

impl Choice {
    /// A choice whose key is its words.
    pub fn of(words: &str, kind: ChoiceKind) -> Self {
        Choice {
            key: words.to_string(),
            words: words.to_string(),
            kind,
        }
    }
}

/// A question the window shows as a takeover until the person answers it.
#[derive(
    Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type, tauri_specta::Event,
)]
pub struct QuestionAsked {
    pub id: u32,
    pub title: String,
    pub words: String,
    pub choices: Vec<Choice>,
    /// The choice that changes nothing: what Escape gives, and what a question never shown is.
    pub cancel: String,
}

/// The questions waiting for the person.
#[derive(Default)]
pub struct Questions {
    last: AtomicU32,
    waiting: Mutex<BTreeMap<u32, (QuestionAsked, mpsc::Sender<String>)>>,
}

impl Questions {
    /// Asks, and waits for the person however long they take: the key of the choice they made. `show`
    /// tells the window. The choice that changes nothing is given if the question can never be answered.
    pub fn ask(
        &self,
        title: &str,
        words: &str,
        choices: Vec<Choice>,
        cancel: &str,
        show: impl FnOnce(&QuestionAsked),
    ) -> String {
        let id = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let asked = QuestionAsked {
            id,
            title: title.to_string(),
            words: words.to_string(),
            choices,
            cancel: cancel.to_string(),
        };
        let (tx, rx) = mpsc::channel();
        self.held().insert(id, (asked.clone(), tx));
        show(&asked);
        rx.recv().unwrap_or_else(|_| cancel.to_string())
    }

    /// The person's answer to question `id`: true when it was waiting and `choice` is one of its own.
    /// Any other answer changes nothing, and the question goes on waiting.
    pub fn answer(&self, id: u32, choice: &str) -> bool {
        let mut held = self.held();
        let Some((asked, _)) = held.get(&id) else {
            return false;
        };
        if !asked.choices.iter().any(|c| c.key == choice) {
            return false;
        }
        match held.remove(&id) {
            Some((_, tx)) => tx.send(choice.to_string()).is_ok(),
            None => false,
        }
    }

    /// The questions not yet answered, oldest first: what a window that opens late shows.
    pub fn waiting(&self) -> Vec<QuestionAsked> {
        self.held().values().map(|(q, _)| q.clone()).collect()
    }

    fn held(
        &self,
    ) -> std::sync::MutexGuard<'_, BTreeMap<u32, (QuestionAsked, mpsc::Sender<String>)>> {
        self.waiting.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn choices() -> Vec<Choice> {
        vec![
            Choice::of("Cancel", ChoiceKind::Plain),
            Choice::of("Delete", ChoiceKind::Danger),
        ]
    }

    /// S278: a question waits until the person answers it with one of its own choices; another
    /// question's number, or a choice it never offered, answers nothing and it goes on waiting.
    #[test]
    fn a_question_waits_for_one_of_its_own_choices() {
        let questions = Arc::new(Questions::default());
        let (shown_tx, shown_rx) = mpsc::channel();
        let asker = {
            let questions = questions.clone();
            std::thread::spawn(move || {
                questions.ask("Delete Demo?", "Its file goes.", choices(), "Cancel", |q| {
                    shown_tx.send(q.clone()).expect("shown")
                })
            })
        };
        let shown = shown_rx.recv().expect("the window is told");
        assert_eq!(shown.title, "Delete Demo?");
        assert_eq!(questions.waiting(), vec![shown.clone()]);
        assert!(
            !questions.answer(shown.id + 1, "Delete"),
            "another question"
        );
        assert!(
            !questions.answer(shown.id, "Allow"),
            "a choice never offered"
        );
        assert!(!asker.is_finished(), "it still waits");
        assert!(questions.answer(shown.id, "Delete"));
        assert_eq!(asker.join().expect("asked"), "Delete");
        assert!(questions.waiting().is_empty());
        assert!(!questions.answer(shown.id, "Delete"), "answered once");
    }
}
