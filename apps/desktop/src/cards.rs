//! The window's approval cards (S190): a class (b) call of a run started in the window waits here for
//! "Allow once" or "Don't allow". The card's answer is only a yes or a no; the approval itself is signed
//! inside the app, for exactly the call that asked, and no card's yes runs a call that cannot be taken
//! back, which only the native dialog allows (S067).
//!
//! Specified on the Causal Companion wiki: Product/Security/Approvals-and-Sandboxing.md ("What an
//! approval is"), ADR 0108.

use cc_app::{CardAsk, Confirmed};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

/// The asks waiting on a card, each by its project and its number in its run, as the step's row has it.
#[derive(Default)]
pub struct Cards {
    waiting: Mutex<BTreeMap<(String, u32), oneshot::Sender<Confirmed>>>,
}

impl Cards {
    /// Answers the card of `project`'s ask `effect`: whether one was still waiting. An ask already
    /// answered, expired or of a run that has ended has nothing waiting, and nothing happens.
    pub fn answer(&self, project: &str, effect: u32, allow: bool) -> bool {
        let waiting = self
            .waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&(project.to_string(), effect));
        let answer = match allow {
            true => Confirmed::Allowed,
            false => Confirmed::NotAllowed,
        };
        waiting.is_some_and(|tx| tx.send(answer).is_ok())
    }

    /// How many asks are waiting for an answer.
    pub fn waiting(&self) -> usize {
        let mut waiting = self.waiting.lock().unwrap_or_else(|p| p.into_inner());
        waiting.retain(|_, tx| !tx.is_closed());
        waiting.len()
    }
}

/// The cards as the app asks on them.
pub struct ShellCard(pub Arc<Cards>);

impl cc_app::Card for ShellCard {
    fn ask(&self, ask: CardAsk) -> cc_app::confirm::CardAnswering {
        let (tx, rx) = oneshot::channel();
        {
            let mut waiting = self.0.waiting.lock().unwrap_or_else(|p| p.into_inner());
            // An ask nobody waits on any more, expired or its run ended, is forgotten.
            waiting.retain(|_, tx| !tx.is_closed());
            waiting.insert((ask.project, ask.effect), tx);
        }
        Box::pin(async move {
            rx.await.unwrap_or_else(|_| {
                Confirmed::Failed("the card was replaced before an answer".into())
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_app::Card;

    fn ask(project: &str, effect: u32) -> CardAsk {
        CardAsk {
            project: project.into(),
            run: "ask-1".into(),
            effect,
            tool: "write_file".into(),
            words: "Use write_file.".into(),
            receiver: "notes.md in the project's Working Folder".into(),
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn a_card_is_answered_once_by_its_project_and_number_and_no_other() {
        let cards = Arc::new(Cards::default());
        let shell = ShellCard(cards.clone());
        let first = shell.ask(ask("p1", 7));
        let second = shell.ask(ask("p2", 7));
        assert_eq!(cards.waiting(), 2);
        // Another project's ask of the same number, and a number nobody asked, are not this card.
        assert!(!cards.answer("p3", 7, true));
        assert!(!cards.answer("p1", 8, true));
        assert!(cards.answer("p1", 7, true));
        assert_eq!(first.await, Confirmed::Allowed);
        // Answered, it is gone: a second answer does nothing.
        assert!(!cards.answer("p1", 7, false));
        assert!(cards.answer("p2", 7, false));
        assert_eq!(second.await, Confirmed::NotAllowed);
        assert_eq!(cards.waiting(), 0);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_ask_nobody_waits_on_is_not_answered() {
        let cards = Arc::new(Cards::default());
        let shell = ShellCard(cards.clone());
        // The app stopped waiting: the card expired, or its run ended.
        drop(shell.ask(ask("p1", 7)));
        assert_eq!(cards.waiting(), 0);
        assert!(!cards.answer("p1", 7, true), "a late yes allows nothing");
        // The same ask made again replaces the card; the first is told it was replaced.
        let old = shell.ask(ask("p1", 9));
        let new = shell.ask(ask("p1", 9));
        assert!(matches!(old.await, Confirmed::Failed(_)));
        assert!(cards.answer("p1", 9, true));
        assert_eq!(new.await, Confirmed::Allowed);
    }
}
