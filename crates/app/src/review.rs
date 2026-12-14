//! The review after a delivery (S099; Asking.md, Learning, Loop A): once the person has their answer, one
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
//! A lesson whose run had untrusted text in its context is kept in quarantine (S100): a project
//! document, a web page or a tool's output. Every ask starts from what the project's documents hold, so
//! as built an ask's lesson is quarantined. With lesson writing on, a run reads the project's lessons
//! that are out of quarantine (`cc_learning::Lessons::for_run`), and no others; the person keeps or
//! discards a quarantined one at review ([`review_lesson`]).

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
            Reviewed::Kept(l) if l.quarantined => format!(
                "The review kept a lesson in quarantine, {}; it steers no run until you review it: {}",
                l.source_words(),
                l.words()
            ),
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
            Reviewed::Kept(l) if l.quarantined => "quarantined",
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
        // The harness's settings as the review starts (S105): whether a lesson may be written at
        // all, an eval's arm keeping its own switch, and whether one learned beside untrusted text
        // waits.
        let store = self.open_project(&project.id)?;
        let settings = self.settings_of(&store)?;
        if !(self.lessons_on() || (settings.lessons && !self.is_arm())) {
            return Ok(Reviewed::Off);
        }
        if cancel.is_cancelled() {
            return Ok(Reviewed::Stopped);
        }
        let Some(reviewer) = routes.get(Role::Planner) else {
            return Err(routes.missing(Role::Planner).into());
        };
        let Some(trail) = crate::work_graph::review_trail(&store, &answer.run, &answer.question)
            .map_err(work_error)?
        else {
            return Ok(Reviewed::None);
        };
        let lessons = Lessons::new(&store).map_err(work_error)?;
        // Those the cap counts, a quarantined one among them, which the review is never shown; and the
        // rest the project holds, past the cap or discarded, which are never written again.
        let kept = lessons.kept().map_err(work_error)?;
        let mut waiting = lessons.waiting().map_err(work_error)?;
        waiting.extend(lessons.archived().map_err(work_error)?);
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
                purpose: cc_models::ChatPurpose::ReviewRun,
                model: reviewer.model.clone(),
                system: Some(cc_learning::REVIEW.to_string()),
                messages: vec![ChatMessage::user(prompt)],
                format: Some(schema.clone()),
                think: false,
                num_ctx: reviewer.num_ctx(),
                max_reply: None,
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
                    let mut verdict = cc_learning::judge(&reply.value, &trail, &kept, &waiting);
                    // With quarantine off in the settings, a lesson learned beside untrusted text
                    // is kept out of quarantine; what its run had in view is still kept with it.
                    if !settings.quarantine
                        && let Verdict::Kept(lesson) | Verdict::Waiting { lesson, .. } =
                            &mut verdict
                    {
                        lesson.quarantined = false;
                    }
                    match verdict {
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
                props["beside"] = json!(l.beside);
                match l.quarantined {
                    true => format!(
                        "Reviewed the run: one lesson kept in quarantine, {}",
                        l.source_words()
                    ),
                    false => "Reviewed the run: one lesson kept".to_string(),
                }
            }
            Reviewed::Waiting(l) => {
                props["id"] = json!(l.id);
                props["evidence"] = json!(l.evidence);
                props["beside"] = json!(l.beside);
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

    /// The project's kept lessons, in the order kept (S099): those its cap counts, one in quarantine
    /// among them.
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

/// A project's lessons as the person reviews them (S100).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLessons {
    /// Every lesson held and not archived, those in quarantine first.
    pub held: Vec<cc_learning::Held>,
    /// The lessons archived (S103), in the order written: discarded at review, retired by the curator
    /// or set aside by Start fresh. Pinning one brings it back.
    pub archived: Vec<cc_learning::Held>,
    /// Their use of the cap, in words: "67 %: 1,474 of 2,200 characters".
    pub usage: String,
}

/// The lessons a project's file holds, for the person's review (S100): those in quarantine first, then
/// the rest in the order written, with their use of the cap.
pub fn lessons_in(store: &cc_store::ProjectStore) -> Result<ProjectLessons> {
    let lessons = Lessons::new(store).map_err(work_error)?;
    let kept = lessons.kept().map_err(work_error)?;
    Ok(ProjectLessons {
        held: lessons.held().map_err(work_error)?,
        archived: lessons.set_aside().map_err(work_error)?,
        usage: cc_learning::usage_words(cc_learning::used(&kept)),
    })
}

/// The person's review of a quarantined lesson (S100): kept, the project's next run may read it;
/// discarded, it is archived, read by no run and never written again. A lesson that is not in
/// quarantine is refused, and nothing changes.
pub fn review_lesson(store: &cc_store::ProjectStore, id: &str, keep: bool) -> Result<Lesson> {
    Lessons::new(store)
        .and_then(|l| l.review(id, keep))
        .map_err(work_error)
}
