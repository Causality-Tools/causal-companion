//! Asking a project a question: the run's frames mapped to the window's `TurnFrame`s as they happen, and
//! its answer to an `AnswerView` with numbered, resolved citations and how it was made. Once an answer is
//! in the person's hands its run may be reviewed in the background, and a new question stops that
//! review (S099). Tauri-free, so it can move to the shared wiring in Phase 2.

use crate::commands::{entry_of, fail};
use crate::core::Core;
use cc_app::{AnswerReport, Routes, pool_role};
use cc_core::{Frame, Outcome, ToolClass};
use cc_host::Cancel;
use cc_ipc::{
    AnswerView, AnswererView, ApprovalClassView, AskResult, CheckView, CitationView, ClaimView,
    Ending, Failure, MadeView, ReadingView, TurnFrame, VerificationView,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// What "How this answer was made" says of an answer kept before its harness tree's hash was (S030).
pub const HARNESS_NOT_RECORDED: &str = "not yet recorded";

/// How many characters of the harness tree's hash "How this answer was made" shows, as a commit's short
/// hash is shown.
pub const HARNESS_SHOWN: usize = 12;

/// The asks running now, by project, each with the `Cancel` its run honours.
#[derive(Debug, Default)]
pub struct Asks(Mutex<HashMap<String, Cancel>>);

impl Asks {
    /// Registers an ask on `project`: the `Cancel` it runs under.
    pub fn start(&self, project: &str) -> Cancel {
        let cancel = Cancel::new();
        self.lock().insert(project.to_string(), cancel.clone());
        cancel
    }

    /// Stops the ask running on `project`. False if none is running.
    pub fn cancel(&self, project: &str) -> bool {
        match self.lock().get(project) {
            Some(c) => {
                c.cancel();
                true
            }
            None => false,
        }
    }

    /// Forgets an ask once it has ended.
    pub fn end(&self, project: &str) {
        self.lock().remove(project);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Cancel>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The switch the reviews after an answer run under (S099). A new question sets it, stopping any
/// review still running or waiting its turn, and reviews started after that run under a new one.
#[derive(Debug, Default)]
pub struct Reviews(Mutex<Cancel>);

impl Reviews {
    /// The switch a review started now runs under.
    pub fn switch(&self) -> Cancel {
        self.lock().clone()
    }

    /// Stops every review started so far, as a new question does.
    pub fn stop(&self) {
        let mut current = self.lock();
        current.cancel();
        *current = Cancel::new();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Cancel> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn ending(e: cc_core::Ending) -> Ending {
    match e {
        cc_core::Ending::Delivered => Ending::Delivered,
        cc_core::Ending::OverBudget => Ending::OverBudget,
        cc_core::Ending::Stopped => Ending::Stopped,
        cc_core::Ending::Failed => Ending::Failed,
        cc_core::Ending::NeedsApproval => Ending::NeedsApproval,
    }
}

/// A run's frame as the window's step list takes it. A step names its role and, when a model runs it,
/// the model and host; each role used is noted in `used` for "How this answer was made".
fn turn_frame(f: Frame, routes: &Routes, used: &Mutex<Vec<AnswererView>>) -> TurnFrame {
    match f {
        Frame::StepStarted {
            step, role, words, ..
        } => {
            let routed = role.and_then(|r| routes.get(pool_role(r)));
            let role_words = role.map(|r| pool_role(r).words().to_string());
            if let (Some(r), Some(rt)) = (&role_words, routed) {
                let mut used = used.lock().unwrap_or_else(|p| p.into_inner());
                if !used.iter().any(|a| &a.role == r) {
                    used.push(AnswererView {
                        role: r.clone(),
                        model: rt.model.clone(),
                        host: rt.address.clone(),
                    });
                }
            }
            TurnFrame::StepStarted {
                step,
                words,
                role: role_words,
                model: routed.map(|r| r.model.clone()),
                host: routed.map(|r| r.address.clone()),
                // A turn's only summariser step summarises the chat's earlier turns (S028).
                divider: (role == Some(cc_core::Role::Summariser)).then_some(true),
            }
        }
        Frame::Token { effect, text } => TurnFrame::Token {
            effect: effect.0,
            text,
        },
        Frame::ToolCalled {
            effect,
            name,
            summary,
        } => TurnFrame::ToolCall {
            effect: effect.0,
            name,
            summary,
        },
        Frame::ApprovalNeeded {
            effect,
            tool,
            class,
            words,
        } => TurnFrame::ApprovalNeeded {
            effect: effect.0,
            tool,
            class: match class {
                ToolClass::A => ApprovalClassView::A,
                ToolClass::B => ApprovalClassView::B,
                ToolClass::C => ApprovalClassView::C,
            },
            words,
        },
        Frame::Verified {
            verified,
            supported,
            unsupported,
        } => TurnFrame::Verified {
            verification: VerificationView {
                verified,
                supported,
                unsupported,
            },
        },
        Frame::FromCache { effect } => TurnFrame::FromCache { effect: effect.0 },
        Frame::Moved { effect, words } => TurnFrame::Moved {
            effect: effect.0,
            words,
        },
        Frame::Noted { words } => TurnFrame::Noted { words },
        Frame::Ended { ending: e, words } => TurnFrame::Outcome {
            ending: ending(e),
            words,
        },
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// An answer as the thread shows it: claims with numbered sources (`doc` for `document_text`, `title` the
/// document's path), caveats, the verdict, and how it was made.
pub fn answer_view(
    r: AnswerReport,
    reading: ReadingView,
    answered_by: Vec<AnswererView>,
) -> AnswerView {
    let sources = if r.unsupported == 0 {
        format!(
            "Every claim cites a source the run was shown: {} supported.",
            r.supported
        )
    } else {
        format!(
            "{} supported; {} cited nothing the run was shown and became caveats.",
            r.supported, r.unsupported
        )
    };
    AnswerView {
        run: r.run.clone(),
        claims: r
            .claims
            .into_iter()
            .map(|c| ClaimView {
                text: c.text,
                citations: c
                    .citations
                    .into_iter()
                    .map(|s| CitationView {
                        found: (s.handle == cc_app::FOUND_BY_CHECK).then_some(true),
                        doc: s.doc_id,
                        start: count(s.start),
                        end: count(s.end),
                        snippet: s.snippet,
                        title: Some(s.document),
                        number: Some(count(s.number)),
                        place: s.place,
                    })
                    .collect(),
                // Only claims that stood reach the answer; a dropped claim became a caveat. One the
                // support check marked as not stated by its sources is shown as not backed (S038).
                supported: c.support.is_none(),
            })
            .collect(),
        caveats: r.caveats,
        verification: VerificationView {
            verified: r.verified,
            supported: count(r.supported),
            unsupported: count(r.unsupported),
        },
        made: Some(MadeView {
            checks: std::iter::once(CheckView {
                name: "Sources".into(),
                passed: r.verified,
                words: format!("{} {sources}", r.verdict),
            })
            .chain(r.support.as_ref().map(|s| CheckView {
                // The support check fact by fact (S038): passed when no claim is marked.
                name: "Support (fact by fact)".into(),
                passed: s.marked == 0 && s.note.is_none(),
                words: s.words(),
            }))
            .chain(r.routing.map(|words| CheckView {
                // Routing runs in shadow, learning from the person's decisions: what System One read
                // the task as is shown, and the kind given stands.
                name: "Task type (System One)".into(),
                passed: true,
                words,
            }))
            .collect(),
            reading,
            answered_by,
            harness: r.harness.as_deref().map_or_else(
                || HARNESS_NOT_RECORDED.to_string(),
                |h| h.chars().take(HARNESS_SHOWN).collect(),
            ),
        }),
    }
}

/// What the run read, from its outcome when delivered; otherwise only the sentence the answer kept.
fn reading_of(outcome: &Outcome, words: &str) -> ReadingView {
    match outcome {
        Outcome::Delivered { reading, .. } => ReadingView {
            words: reading.words(),
            in_full: reading.in_full.clone(),
            in_parts: reading.in_parts.clone(),
            searched_only: reading.searched_only.clone(),
            not_read: reading.not_read.clone(),
        },
        _ => words_only(words),
    }
}

fn words_only(words: &str) -> ReadingView {
    ReadingView {
        words: words.to_string(),
        in_full: Vec::new(),
        in_parts: Vec::new(),
        searched_only: Vec::new(),
        not_read: Vec::new(),
    }
}

/// Asks `question` of `project` in its chat after the turn `after` (none for a new line) under `cancel`,
/// sending each step to `send` as it happens. The result carries the ending in words, the turn it made,
/// and, when delivered, the answer.
pub async fn ask(
    core: &Core,
    project: String,
    question: String,
    after: Option<u32>,
    cancel: Cancel,
    send: impl Fn(TurnFrame) + Send + Sync + 'static,
) -> Result<AskResult, Failure> {
    // On the asker's thread, so a question is answered while a map goes on (S044).
    core.ask_call(move |app, rt| {
        let entry = entry_of(app, &project)?;
        // The chat's later turns stay on the host its last one was answered on (S013).
        let routes = rt.block_on(app.chat_routes(&entry)).map_err(fail)?;
        let used = Arc::new(Mutex::new(Vec::new()));
        let frames = {
            let (routes, used) = (routes.clone(), used.clone());
            move |f: Frame| send(turn_frame(f, &routes, &used))
        };
        let (asked, turn) = rt
            .block_on(app.ask_in_chat(&entry, &question, &routes, after, frames, &cancel))
            .map_err(fail)?;
        let answered_by = used.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let answer = asked.answer.map(|r| {
            let reading = reading_of(&asked.outcome, &r.reading);
            answer_view(r, reading, answered_by)
        });
        Ok(AskResult {
            ending: ending(asked.outcome.ending()),
            words: asked.outcome.words(),
            answer,
            turn,
        })
    })
    .await
}

/// Reviews the run of a delivered answer once the person has it (S099): on the asker's thread, after the
/// question's own work, under `cancel`, which a new question sets. With lesson writing off, as it is
/// until it is measured to help, nothing is asked. What the review came to is kept as a step of its run
/// and shown nowhere in the thread.
pub async fn review(
    core: &Core,
    project: String,
    run: String,
    cancel: Cancel,
) -> Result<cc_app::Reviewed, Failure> {
    core.ask_call(move |app, rt| {
        if !app.lessons_on() {
            return Ok(cc_app::Reviewed::Off);
        }
        if cancel.is_cancelled() {
            return Ok(cc_app::Reviewed::Stopped);
        }
        let entry = entry_of(app, &project)?;
        let Some(answer) = app.answer_by_run(&entry, &run).map_err(fail)? else {
            return Ok(cc_app::Reviewed::None);
        };
        let routes = rt.block_on(app.chat_routes(&entry)).map_err(fail)?;
        rt.block_on(app.review(&entry, &answer, &routes, &cancel))
            .map_err(fail)
    })
    .await
}

/// The project's chat on the line through `through` to its newest turn, or, with none, the line of the
/// chat's newest turn: each turn's question, its answer when delivered, and its branches (S028). Empty
/// before the first question.
pub async fn chat(
    core: &Core,
    project: String,
    through: Option<u32>,
) -> Result<Vec<cc_ipc::ChatTurnView>, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let chat = app.chat(&entry).map_err(fail)?;
        let Some(tip) = through
            .or_else(|| chat.latest())
            .map(|t| chat.newest_from(t))
        else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for t in chat.line(tip) {
            let answer = match chat.run_of(t.id) {
                Some(run) => app.answer_by_run(&entry, run).map_err(fail)?.map(|r| {
                    let reading = words_only(&r.reading);
                    answer_view(r, reading, Vec::new())
                }),
                None => None,
            };
            out.push(cc_ipc::ChatTurnView {
                id: t.id,
                parent: t.parent,
                question: t.turn.task.clone(),
                answer,
                siblings: chat.siblings(t.id),
            });
        }
        Ok(out)
    })
    .await
}

/// The project's last delivered answer, for reopening it. Who answered is not kept with it yet.
pub async fn last_answer(core: &Core, project: String) -> Result<Option<AnswerView>, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        Ok(app.last_answer(&entry).map_err(fail)?.map(|r| {
            let reading = words_only(&r.reading);
            answer_view(r, reading, Vec::new())
        }))
    })
    .await
}

#[cfg(test)]
mod tests;
