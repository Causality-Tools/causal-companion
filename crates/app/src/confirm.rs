//! The native dialog a class (c) call is confirmed in (S067, ADR 0011, ADR 0033): the shell draws it, with
//! the plain action, the exact text and who or what receives it, "Don't allow" its default. Only its yes
//! makes the approval, so script in the window can never allow a step that cannot be taken back: an
//! approval made any other way, such as [`crate::App::approve`] for a card, does not run a class (c) call.
//! The shell hands the app its dialog as a [`Confirm`]; with none, as in the headless command, nobody is
//! there to answer and the run stops needing approval, unless it runs on a signed allowlist, which then
//! answers every ask (S069).
//!
//! A class (b) call is asked on a card in the window (S190): the shell hands the app its [`Card`], whose
//! answer the person gives with "Allow once" or "Don't allow". Its yes is signed here, inside the app, for
//! exactly that call in that run, and never runs a class (c) call. A card left unanswered for five
//! minutes is refused as expired, and one that cannot be shown or answered is refused.

use cc_approvals::{Approval, Approvals};
use cc_host::{AskRequest, Asked};
use futures_util::future::BoxFuture;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

/// The dialog's yes.
pub const ALLOW: &str = "Allow";
/// The dialog's no: its default, so Return refuses.
pub const DONT_ALLOW: &str = "Don't allow";
/// The dialog's buttons, in order: the first, "Don't allow", is the default.
pub const BUTTONS: [&str; 2] = [DONT_ALLOW, ALLOW];

/// What the model is told when the person chose "Don't allow", or closed the dialog without allowing.
pub const NOT_ALLOWED: &str = "Don't allow, chosen in the app's own dialog";

/// What the dialog asks about (ADR 0124, S353): a call that cannot be taken back, as ever; or a change
/// to files of the Working Folder, which is kept with what it replaced and can be undone, and is said so.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum About {
    /// A call that cannot be taken back: its exact arguments and who receives it.
    #[default]
    Call,
    /// A task's stated list of files it will create or change: asked once, for the list.
    Files,
    /// One file made or changed, off any list: its path in the Working Folder, and the change as a
    /// unified line diff.
    File {
        shown: String,
        creates: bool,
        diff: String,
    },
}

/// The line a dialog's difference follows: the window draws the lines after it, up to the next empty
/// line, as lines taken out and put in.
pub const WHAT_CHANGES: &str = "What changes:";

/// What the native dialog shows for one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    /// The tool, by name.
    pub tool: String,
    /// The plain action, as the step says it.
    pub action: String,
    /// The exact arguments the call runs with, laid out to read.
    pub text: String,
    /// Who or what receives it, as the call's arguments name it.
    pub receiver: String,
    /// What it asks about: a call that cannot be taken back unless said otherwise.
    pub about: About,
}

impl Confirmation {
    /// The dialog for an ask: its words, its exact arguments and its receiver.
    pub fn of(request: &AskRequest) -> Self {
        Confirmation::about(request, About::Call)
    }

    /// The dialog for an ask about `about`.
    pub fn about(request: &AskRequest, about: About) -> Self {
        // For one file, the action without the tool and its arguments, which the difference shows
        // better: why, and anything said of what the run read before it asked.
        let action = match &about {
            About::File { .. } => request
                .words
                .strip_prefix(&format!("Use {} with {}.", request.tool, request.args))
                .unwrap_or(&request.words)
                .trim()
                .to_string(),
            _ => request.words.clone(),
        };
        Confirmation {
            tool: request.tool.clone(),
            action,
            text: serde_json::to_string_pretty(&request.args)
                .unwrap_or_else(|_| request.args.to_string()),
            receiver: request.receiver.clone(),
            about,
        }
    }

    /// The files a list's ask names, each as "Create notes/plan.md": the lines the core marks.
    fn listed(&self) -> Vec<&str> {
        self.action
            .lines()
            .filter_map(|l| l.trim().strip_prefix('\u{2022}'))
            .map(str::trim)
            .collect()
    }

    /// The dialog's title: for a change to files, the question itself. A list of one file is asked
    /// as that file is, "Create notes/plan.md?".
    pub fn title(&self) -> String {
        match &self.about {
            About::Call => format!("Allow {}?", self.tool),
            About::Files => match self.listed().as_slice() {
                [one] => format!("{one}?"),
                _ => self
                    .action
                    .lines()
                    .next()
                    .unwrap_or("Change these files?")
                    .trim()
                    .to_string(),
            },
            About::File {
                shown,
                creates: true,
                ..
            } => format!("Create {shown}?"),
            About::File { shown, .. } => format!("Change {shown}?"),
        }
    }

    /// What the dialog says under its title. For a call that cannot be taken back: the action, the
    /// exact text, then who receives it. For a list of files: each file and what is done to it, and
    /// why. For one file: why, and the lines taken out and put in. A change to files says that it can
    /// be undone, since it can.
    pub fn words(&self) -> String {
        match &self.about {
            About::Call => format!(
                "{}\n\nExactly what it runs with:\n{}\n\nWho or what receives it: {}\n\nThis cannot be taken back once done, so only this dialog can allow it.",
                self.action.trim(),
                self.text,
                self.receiver
            ),
            About::Files => {
                // The title gives a list of one; its line is not said twice.
                let one = self.listed().len() == 1;
                let listed: Vec<&str> = self
                    .action
                    .lines()
                    .skip(1)
                    .filter(|l| !(one && l.trim().starts_with('\u{2022}')))
                    .collect();
                format!(
                    "{}\n\nA copy of each file of yours is kept before it is changed, and every change is shown under the answer, where it can be undone.",
                    listed.join("\n").trim()
                )
            }
            About::File { creates, diff, .. } => {
                let said = self.action.trim();
                let kept = match creates {
                    true => {
                        "The new file is shown under the answer, where making it can be undone."
                    }
                    false => {
                        "A copy of the file as it is now is kept first, and the change is shown under the answer, where it can be undone."
                    }
                };
                [said, &format!("{WHAT_CHANGES}\n{}", diff.trim_end()), kept]
                    .into_iter()
                    .filter(|p| !p.trim().is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n")
            }
        }
    }
}

/// What the model is told, and the step shows, when the person chose "Don't allow" on a card (S190).
pub const CARD_NOT_ALLOWED: &str = "Not allowed";
/// When a card was left past its five minutes.
pub const CARD_EXPIRED: &str = "Expired";
/// When a card could not be shown or its answer could not be checked.
pub const CARD_UNCHECKED: &str = "The approval could not be checked, so it was refused";

/// What a card in the window shows for one ask (S190).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardAsk {
    /// The project and the run that ask, and the ask's own number in the run, which the step's row has.
    pub project: String,
    pub run: String,
    pub effect: u32,
    /// The tool, by name; the plain action, as the step says it; and who or what receives it.
    pub tool: String,
    pub words: String,
    pub receiver: String,
}

/// The card's answer, to come once the person gives it.
pub type CardAnswering = BoxFuture<'static, Confirmed>;

/// The window's approval card for a class (b) call (S190). It answers once the person does; a card that
/// cannot be shown answers [`Confirmed::Failed`]. An answer no longer waited for is dropped.
pub trait Card: Send + Sync {
    fn ask(&self, ask: CardAsk) -> CardAnswering;
}

/// The person's answer in the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirmed {
    /// "Allow".
    Allowed,
    /// "Don't allow", or the dialog closed without "Allow", as Escape does.
    NotAllowed,
    /// The dialog could not be shown or answered, with why: a deny.
    Failed(String),
}

/// The dialog's answer, to come once the person gives it.
pub type Answering = BoxFuture<'static, Confirmed>;

/// The shell's native dialog for a class (c) call. It answers once the person does; a dialog that cannot
/// be shown answers [`Confirmed::Failed`].
pub trait Confirm: Send + Sync {
    fn confirm(&self, ask: Confirmation) -> Answering;
}

/// The dialog as one run holds it: the shell's, if any, the run's class (c) tools, and the approvals its
/// yes gave, the only ones a class (c) call runs on. A run with nobody present holds its signed allowlist
/// and the turn's level instead, and the list answers every ask (S069).
#[derive(Default)]
pub(crate) struct Dialog {
    confirm: Option<Arc<dyn Confirm>>,
    tools: BTreeSet<String>,
    given: Mutex<BTreeSet<u64>>,
    /// The calls this run last asked as class (c), whatever their tool's own class: one raised by
    /// what it would do, as a command System One's answer raised is (S072).
    raised: Mutex<BTreeSet<cc_approvals::CallHash>>,
    unattended: Option<(Arc<cc_approvals::Allowlist>, cc_approvals::TurnLevel)>,
    /// The window's card for a class (b) ask, the project it asks for, and how long it waits (S190).
    card: Option<(Arc<dyn Card>, String)>,
    card_wait: Option<std::time::Duration>,
    /// The list of changes to files the person allowed for this run (S190).
    listed: Mutex<Listed>,
    /// The files a change to which the person did not allow in this run, by a no or by leaving the
    /// ask to expire (S340): a change to one is not asked for again.
    refused: Mutex<BTreeSet<String>>,
    /// The task as the person put it, which whether it asked for a file is judged from (S340).
    task: Option<String>,
    /// Whether the task asked for a file to be made or changed, once judged: `Some(None)` when it
    /// could not be judged, so the person is asked as before (S340).
    file_asked: Mutex<Option<Option<f64>>>,
    /// Whether the person refused a new file in this run, asked in the dialog (S353).
    refused_new: Mutex<bool>,
    /// Parked by ADR 0124, and left off: a task's list of changes and a new file are asked on a card
    /// in the Companion pane, as they were before every change to files was asked in the dialog.
    files_on_cards: bool,
}

/// A task's list of changes, allowed once on a card (S190, ADR 0108): the changes no write has used
/// yet, and the yes the app gave each write under the list, with the change it covers. A yes under the
/// list runs exactly that change, once.
#[derive(Default)]
struct Listed {
    open: Vec<cc_tools::StatedChange>,
    given: std::collections::BTreeMap<u64, cc_tools::StatedChange>,
}

impl Dialog {
    pub(crate) fn new(confirm: Option<Arc<dyn Confirm>>, tools: BTreeSet<String>) -> Self {
        Dialog {
            confirm,
            tools,
            given: Mutex::default(),
            raised: Mutex::default(),
            unattended: None,
            card: None,
            card_wait: None,
            listed: Mutex::default(),
            refused: Mutex::default(),
            task: None,
            file_asked: Mutex::default(),
            refused_new: Mutex::default(),
            files_on_cards: false,
        }
    }

    /// The same dialog, for the task the person put in these words (S340).
    pub(crate) fn for_task(mut self, task: &str) -> Self {
        self.task = Some(task.to_string());
        self
    }

    /// The task as the person put it, when the run was told.
    pub(crate) fn task(&self) -> Option<&str> {
        self.task.as_deref()
    }

    /// The person did not allow a change to these files in this run (S340).
    pub(crate) fn refuse(&self, files: &[String]) {
        self.refused
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .extend(files.iter().map(|f| f.to_lowercase()));
    }

    /// The first of these files a change to which was not allowed earlier in this run (S340), whatever
    /// the case its name is now given in: `Note.md` and `note.md` are one file to the person.
    pub(crate) fn refused_before(&self, files: &[String]) -> Option<String> {
        let refused = self.refused.lock().unwrap_or_else(|p| p.into_inner());
        files
            .iter()
            .find(|f| refused.contains(&f.to_lowercase()))
            .cloned()
    }

    /// The person did not allow a new file to be made in this run (S353).
    pub(crate) fn refuse_a_new_file(&self) {
        *self.refused_new.lock().unwrap_or_else(|p| p.into_inner()) = true;
    }

    /// Whether a new file was refused earlier in this run: the same file under another name is not
    /// asked for again (S353).
    pub(crate) fn refused_a_new_file(&self) -> bool {
        *self.refused_new.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// How sure System One was that the task asks for a file, if it has been judged (S340).
    pub(crate) fn file_asked(&self) -> Option<Option<f64>> {
        *self.file_asked.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Keeps the judgement of whether the task asked for a file: made once a run (S340).
    pub(crate) fn keep_file_asked(&self, judged: Option<f64>) {
        *self.file_asked.lock().unwrap_or_else(|p| p.into_inner()) = Some(judged);
    }

    /// The changes the person allowed on a list: each may be made once with no further ask (S190).
    pub(crate) fn list(&self, changes: Vec<cc_tools::StatedChange>) {
        let mut listed = self.listed.lock().unwrap_or_else(|p| p.into_inner());
        for change in changes {
            if !listed.open.contains(&change) {
                listed.open.push(change);
            }
        }
    }

    /// Takes `change` off the list, if it is on it: the write that makes it is then covered, once.
    pub(crate) fn take_listed(&self, change: &cc_tools::StatedChange) -> bool {
        let mut listed = self.listed.lock().unwrap_or_else(|p| p.into_inner());
        match listed.open.iter().position(|c| c == change) {
            Some(at) => {
                listed.open.remove(at);
                true
            }
            None => false,
        }
    }

    /// Keeps `approval` as the yes the app gave under the list, for `change` alone.
    pub(crate) fn gave_listed(&self, approval: &Approval, change: cc_tools::StatedChange) {
        self.listed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .given
            .insert(approval.id, change);
    }

    /// The change `approval` was given for under the list; none for any other approval.
    pub(crate) fn listed_for(&self, approval: &Approval) -> Option<cc_tools::StatedChange> {
        self.listed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .given
            .get(&approval.id)
            .cloned()
    }

    /// The run's class (b) asks answered on `card`, the window's, for `project` (S190).
    pub(crate) fn with_card(mut self, card: Option<Arc<dyn Card>>, project: &str) -> Self {
        self.card = card.map(|c| (c, project.to_string()));
        self
    }

    /// The parked way of asking about files (ADR 0124): the list and a new file on a card in the pane.
    pub(crate) fn with_files_on_cards(mut self, parked: bool) -> Self {
        self.files_on_cards = parked;
        self
    }

    /// Whether changes to files are asked the way built now (ADR 0124): in the dialog, when the shell
    /// gave one and someone is there to answer it, with a file the person named needing no ask. Not on
    /// a signed allowlist, not in the headless command, and not the parked way.
    pub(crate) fn asks_about_files(&self) -> bool {
        self.unattended.is_none() && self.confirm.is_some() && !self.files_on_cards
    }

    /// How long a card waits for its answer, in place of an approval's five minutes: for a test.
    #[cfg(test)]
    pub(crate) fn card_waiting(mut self, wait: std::time::Duration) -> Self {
        self.card_wait = Some(wait);
        self
    }

    /// The run answered by `list`, if it has one, at the turn's `level`: nobody is present, so no dialog
    /// opens (S069).
    pub(crate) fn unattended(
        mut self,
        list: Option<Arc<cc_approvals::Allowlist>>,
        level: cc_approvals::TurnLevel,
    ) -> Self {
        self.unattended = list.map(|l| (l, level));
        self
    }

    /// Asks the person in the dialog, for a class (c) call when the shell gave one: its yes is signed for
    /// exactly this call in `run`, through the app's approvals; "Don't allow", Escape or an error refuse,
    /// in words the model is told. Any other ask, or one with no dialog, has nobody to answer it here.
    #[cfg(test)]
    pub(crate) async fn ask(
        &self,
        request: &AskRequest,
        run: &str,
        approvals: &Mutex<Approvals>,
    ) -> Asked {
        self.ask_about(request, About::Call, run, approvals).await
    }

    /// [`Dialog::ask`], with what the dialog is about said: a change to files reads as one (S353).
    pub(crate) async fn ask_about(
        &self,
        request: &AskRequest,
        about: About,
        run: &str,
        approvals: &Mutex<Approvals>,
    ) -> Asked {
        // A call asked as class (c) runs only on this dialog's yes (S072), until it is asked again
        // at a lower class: what a call would do is read anew each time it is asked.
        {
            let mut raised = self.raised.lock().unwrap_or_else(|p| p.into_inner());
            match request.class.needs_native_dialog() {
                true => raised.insert(request.call.clone()),
                false => raised.remove(&request.call),
            };
        }
        if let Some((list, level)) = &self.unattended {
            return crate::allowlist::answer(list, *level, request, run, approvals);
        }
        if !request.class.needs_native_dialog() {
            return self.ask_on_card(request, run, approvals).await;
        }
        let Some(confirm) = self.confirm.as_ref() else {
            return Asked::NoApprover;
        };
        match confirm.confirm(Confirmation::about(request, about)).await {
            Confirmed::Allowed => {
                let approval = approvals.lock().unwrap_or_else(|p| p.into_inner()).grant(
                    run,
                    &request.call,
                    crate::now_millis() + cc_approvals::LIFETIME_MILLIS,
                );
                self.lock().insert(approval.id);
                Asked::Allowed(approval)
            }
            Confirmed::NotAllowed => Asked::Refused(NOT_ALLOWED.into()),
            Confirmed::Failed(why) => Asked::Refused(format!(
                "The app's dialog could not be shown ({}), so it was refused",
                why.trim()
            )),
        }
    }

    /// Asks the person on the window's card, for a class (b) call (S190): "Allow once" is signed for
    /// exactly this call in `run`, and is not the dialog's, so it never runs a class (c) call. "Don't
    /// allow", a card left past an approval's five minutes and a card that cannot be shown each
    /// refuse, in the words the step shows. With no card, nobody is there to answer.
    async fn ask_on_card(
        &self,
        request: &AskRequest,
        run: &str,
        approvals: &Mutex<Approvals>,
    ) -> Asked {
        let Some((card, project)) = &self.card else {
            return Asked::NoApprover;
        };
        let wait = self.card_wait.unwrap_or(std::time::Duration::from_millis(
            cc_approvals::LIFETIME_MILLIS,
        ));
        let asked = card.ask(CardAsk {
            project: project.clone(),
            run: run.to_string(),
            effect: request.id.0,
            tool: request.tool.clone(),
            words: request.words.clone(),
            receiver: request.receiver.clone(),
        });
        match tokio::time::timeout(wait, asked).await {
            Ok(Confirmed::Allowed) => {
                let approval = approvals.lock().unwrap_or_else(|p| p.into_inner()).grant(
                    run,
                    &request.call,
                    crate::now_millis() + cc_approvals::LIFETIME_MILLIS,
                );
                Asked::Allowed(approval)
            }
            Ok(Confirmed::NotAllowed) => Asked::Refused(CARD_NOT_ALLOWED.into()),
            Ok(Confirmed::Failed(_)) => Asked::Refused(CARD_UNCHECKED.into()),
            Err(_) => Asked::Refused(CARD_EXPIRED.into()),
        }
    }

    /// Whether someone is present to be asked: false for a run answered by its signed allowlist.
    pub(crate) fn attended(&self) -> bool {
        self.unattended.is_none()
    }

    /// Whether `tool` is one of the run's class (c) tools, which run only on the dialog's yes.
    pub(crate) fn asks_for(&self, tool: &str) -> bool {
        self.tools.contains(tool)
    }

    /// Whether this run last asked `call` as class (c): it then runs only on the dialog's yes.
    pub(crate) fn asked_as_c(&self, call: &cc_approvals::CallHash) -> bool {
        self.raised
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(call)
    }

    /// Takes `approval` as one this run's dialog gave; false for any other, such as a card's.
    pub(crate) fn took(&self, approval: &Approval) -> bool {
        self.lock().remove(&approval.id)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeSet<u64>> {
        self.given.lock().unwrap_or_else(|p| p.into_inner())
    }
}
