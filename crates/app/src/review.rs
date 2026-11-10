//! The review after a delivery (S099; Learning.md, Loop A): once the person has their answer, one
//! structured call to the answering model reads the run's steps, as the work graph kept them, and
//! answers with at most one lesson, or with none, the default. Its answer is checked with no model
//! (`cc_learning::judge`) before anything keeps it, and what the review came to is kept as a step after
//! the run's outcome, a refusal with why.
//!
//! Lesson writing is off until it is switched on ([`crate::App::set_lessons`]): off, nothing is asked
//! and nothing is written. The review never costs the person their answer: it is asked for after the
//! answer is in their hands, it stops when its switch is cancelled (a new question), and a call that
//! fails is kept as a step and nothing else.
//!
//! A kept lesson reaches no prompt yet.

use crate::work::Routes;
use crate::{AnswerReport, App, AppError, Result};
use cc_catalogue::Catalogued;
use cc_host::Cancel;
use cc_learning::{Lesson, Lessons, Verdict};
use cc_models::{ChatMessage, ChatRequest, Role};
use cc_store::ProjectEntry;
use serde_json::json;

/// What the review after a delivery came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reviewed {
    /// Lesson writing is off: nothing was asked and nothing written.
    Off,
    /// The review answered none, the default, or the run kept no steps to review: nothing written.
    None,
    /// One lesson was kept.
    Kept(Lesson),
    /// One lesson passed every check but would take the project's lessons past their cap: it waits,
    /// and nothing was cut.
    Waiting(Lesson),
    /// The lesson was refused, with why: nothing written but the review's step.
    Refused(String),
    /// The review was cancelled before it answered, as when a new question is asked: nothing written.
    Stopped,
    /// The review could not be asked, or its call failed, in the person's words: nothing written but
    /// the review's step.
    Failed(String),
}

impl Reviewed {
    /// What the review came to in a line, for a command's output; none when it was off.
    pub fn words(&self) -> Option<String> {
        Some(match self {
            Reviewed::Off => return None,
            Reviewed::None => "The review kept no lesson.".to_string(),
            Reviewed::Kept(l) => format!("The review kept a lesson: {}", l.words()),
            Reviewed::Waiting(l) => format!(
                "A lesson waits, since the project's lessons are full; nothing was cut: {}",
                l.words()
            ),
            Reviewed::Refused(why) => format!("The review's lesson was refused: {why}."),
            Reviewed::Stopped => "The review was stopped before it answered.".to_string(),
            Reviewed::Failed(why) => format!("The review did not run. {why}"),
        })
    }

    /// What the review came to in a word, as its step keeps it and a command's log counts it.
    pub fn key(&self) -> &'static str {
        match self {
            Reviewed::Off => "off",
            Reviewed::None => "none",
            Reviewed::Kept(_) => "kept",
            Reviewed::Waiting(_) => "waiting",
            Reviewed::Refused(_) => "refused",
            Reviewed::Stopped => "stopped",
            Reviewed::Failed(_) => "failed",
        }
    }
}

fn work_error(e: impl Catalogued) -> AppError {
    AppError::Work(e.entry())
}

impl App {
    /// Reviews a delivered answer's run (S099): with lesson writing on, one structured call to the
    /// answering model, which may write one lesson citing the run's steps, or none. A lesson citing no
    /// step, a step the run did not take, or a name or number no cited step shows is refused. Call it
    /// once the person has their answer; `cancel` stops it, as a new question does.
    pub async fn review(
        &self,
        project: &ProjectEntry,
        answer: &AnswerReport,
        routes: &Routes,
        cancel: &Cancel,
    ) -> Result<Reviewed> {
        if !self.lessons_on() {
            return Ok(Reviewed::Off);
        }
        if cancel.is_cancelled() {
            return Ok(Reviewed::Stopped);
        }
        let Some(reviewer) = routes.get(Role::Planner) else {
            return Err(routes.missing(Role::Planner).into());
        };
        let store = self.open_project(&project.id)?;
        let Some(trail) = crate::work_graph::review_trail(&store, &answer.run, &answer.question)
            .map_err(work_error)?
        else {
            return Ok(Reviewed::None);
        };
        let lessons = Lessons::new(&store).map_err(work_error)?;
        let (kept, waiting) = (
            lessons.kept().map_err(work_error)?,
            lessons.waiting().map_err(work_error)?,
        );
        let prompt = cc_learning::prompt(&trail, &kept);
        let mut props = json!({
            "operation": crate::work_graph::REVIEW_OPERATION,
            "role": "planner",
            "model": reviewer.model,
            "host": reviewer.host,
        });
        let asked = cc_learning::REVIEW.chars().count() + prompt.chars().count();
        let room = cc_core::Limits::prompt_chars_for(reviewer.num_ctx());
        let reviewed = if asked > usize::try_from(room).unwrap_or(usize::MAX) {
            // Nothing is cut to make it fit: the run is not reviewed, and its step says so.
            Reviewed::Failed(format!(
                "The run's steps are longer than {} reads with room for its reply.",
                reviewer.model
            ))
        } else {
            let schema = cc_learning::schema();
            let req = ChatRequest {
                model: reviewer.model.clone(),
                system: Some(cc_learning::REVIEW.to_string()),
                messages: vec![ChatMessage::user(prompt)],
                format: Some(schema.clone()),
                think: false,
                num_ctx: reviewer.num_ctx(),
            };
            let client = reviewer
                .client
                .clone()
                .for_project(Some(project.id.clone()));
            match cancel.until(client.chat_json(&req, &schema)).await {
                None => return Ok(Reviewed::Stopped),
                Some(Err(e)) => Reviewed::Failed(e.entry().message),
                Some(Ok(reply)) => {
                    let usage = &reply.reply.usage;
                    props["meter"] = json!({
                        "calls": 1,
                        "tokens": u64::from(usage.tokens_in) + u64::from(usage.tokens_out),
                        "millis": usage.total_ms,
                        "cached": u32::from(usage.cached),
                    });
                    match cc_learning::judge(&reply.value, &trail, &kept, &waiting) {
                        Verdict::None => Reviewed::None,
                        Verdict::Refused(why) => Reviewed::Refused(why),
                        Verdict::Kept(lesson) => {
                            lessons.add(&lesson, false).map_err(work_error)?;
                            Reviewed::Kept(lesson)
                        }
                        Verdict::Waiting { lesson, wanted } => {
                            lessons.add(&lesson, true).map_err(work_error)?;
                            props["wanted"] = json!(wanted);
                            Reviewed::Waiting(lesson)
                        }
                    }
                }
            }
        };
        props["lesson"] = json!(reviewed.key());
        let words = match &reviewed {
            Reviewed::Kept(l) => {
                props["id"] = json!(l.id);
                props["evidence"] = json!(l.evidence);
                "Reviewed the run: one lesson kept".to_string()
            }
            Reviewed::Waiting(l) => {
                props["id"] = json!(l.id);
                props["evidence"] = json!(l.evidence);
                "Reviewed the run: one lesson waits, the project's lessons being full".to_string()
            }
            Reviewed::Refused(why) => {
                props["why"] = json!(why);
                format!("Reviewed the run: a lesson was refused, since {why}")
            }
            Reviewed::Failed(why) => {
                props["why"] = json!(why);
                format!("The run was not reviewed. {why}")
            }
            Reviewed::None | Reviewed::Off | Reviewed::Stopped => {
                "Reviewed the run: no lesson".to_string()
            }
        };
        crate::work_graph::reviewed(&store, &trail.run, &words, &props).map_err(work_error)?;
        Ok(reviewed)
    }

    /// The project's kept lessons, in the order kept (S099).
    pub fn lessons(&self, project: &ProjectEntry) -> Result<Vec<Lesson>> {
        let store = self.open_project(&project.id)?;
        Lessons::new(&store)
            .and_then(|l| l.kept())
            .map_err(work_error)
    }

    /// The project's lessons waiting past the cap, in the order written (S099).
    pub fn lessons_waiting(&self, project: &ProjectEntry) -> Result<Vec<Lesson>> {
        let store = self.open_project(&project.id)?;
        Lessons::new(&store)
            .and_then(|l| l.waiting())
            .map_err(work_error)
    }
}
