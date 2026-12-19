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
    Ending, Failure, KindView, MadeView, ReadingView, TurnFrame, VerificationView,
    WrittenSectionView, WrittenView,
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

/// The improve passes running now (S101), each under a Stop of its own: the pass's switch is not the
/// question's, so stopping one never stops the other. A pass runs on the asker's thread after the
/// answer it started from, so a new question stops every pass still running rather than wait for it.
#[derive(Debug, Default)]
pub struct Passes(Mutex<RunningPasses>);

/// The passes running, by project, each with its number, and the last number given.
#[derive(Debug, Default)]
struct RunningPasses {
    last: u64,
    by_project: HashMap<String, (u64, Cancel)>,
}

impl Passes {
    /// Registers a pass on `project`: its number and the `Cancel` it runs under. A pass already
    /// running there is stopped, as one project runs one pass at a time.
    pub fn start(&self, project: &str) -> (u64, Cancel) {
        let mut passes = self.lock();
        passes.last += 1;
        let (id, cancel) = (passes.last, Cancel::new());
        if let Some((_, earlier)) = passes
            .by_project
            .insert(project.to_string(), (id, cancel.clone()))
        {
            earlier.cancel();
        }
        (id, cancel)
    }

    /// Stops the pass running on `project`. False if none is running.
    pub fn cancel(&self, project: &str) -> bool {
        match self.lock().by_project.get(project) {
            Some((_, c)) => {
                c.cancel();
                true
            }
            None => false,
        }
    }

    /// Stops every pass running, as a new question does.
    pub fn stop_all(&self) {
        for (_, c) in self.lock().by_project.values() {
            c.cancel();
        }
    }

    /// Forgets the pass numbered `id` once it has ended, unless a later pass took its place.
    pub fn end(&self, project: &str, id: u64) {
        let mut passes = self.lock();
        if passes
            .by_project
            .get(project)
            .is_some_and(|(n, _)| *n == id)
        {
            passes.by_project.remove(project);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RunningPasses> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The work that follows an answer on the asker's thread, which a new question stops rather than wait
/// for: the review of its run (S099) and any improve pass (S101).
#[derive(Debug, Default)]
pub struct AfterAnswer {
    pub reviews: Reviews,
    pub passes: Passes,
}

impl AfterAnswer {
    /// Stops every review and every pass still running, as a new question does.
    pub fn stop(&self) {
        self.reviews.stop();
        self.passes.stop_all();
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
            // A drafter's step with no drafter routed was the planner's model's (S189).
            let routed = role.and_then(|r| {
                routes.get(pool_role(r)).or_else(|| {
                    (r == cc_core::Role::Drafter)
                        .then(|| routes.get(cc_models::Role::Planner))
                        .flatten()
                })
            });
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
        // Gathered and read by `streaming` before they come here; one that does is passed on as it is.
        Frame::Token { effect, text } => TurnFrame::Token {
            effect: effect.0,
            text,
            tokens: 1,
            thinking: None,
        },
        Frame::Thinking { effect, text } => TurnFrame::Token {
            effect: effect.0,
            text,
            tokens: 0,
            thinking: Some(true),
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
        Frame::ToolFailed { effect, why, .. } => TurnFrame::ToolFailed {
            effect: effect.0,
            why,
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
        Frame::NotAsked { effect, words } => TurnFrame::NotAsked {
            effect: effect.0,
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
        Frame::Changed { effect, change } => TurnFrame::Changed {
            effect: effect.0,
            change: cc_ipc::FileChangeView {
                // A project keeps far fewer changes than this holds; one past it could not be undone
                // by number, so it is never shown as another's.
                id: u32::try_from(change.id).unwrap_or(u32::MAX),
                path: change.path,
                before: change.before,
                after: change.after,
                diff: change.diff,
            },
        },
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
/// The kinds a person can choose for a task, in order (S184), each with its key and words.
pub fn kind_views() -> Vec<KindView> {
    cc_core::TaskKind::ALL.iter().map(|k| kind_of(*k)).collect()
}

fn kind_of(kind: cc_core::TaskKind) -> KindView {
    KindView {
        key: cc_core::kind_key(kind).to_string(),
        words: kind.words().to_string(),
        checked: kind.checked(),
    }
}

/// A kind by its key, as the turn shows it; an older run's `general`, or no key, reads as an answer.
pub fn kind_view(key: Option<&str>) -> KindView {
    kind_of(
        key.and_then(cc_core::kind_from_key)
            .unwrap_or(cc_core::TaskKind::Answer),
    )
}

/// The most characters of the open file a run is shown whole (S194), as the core's wording holds it.
pub use cc_app::open::OPEN_WHOLE_CHARS;

/// The open file as a run is shown it (S194), in the one wording the window and `harness ask --open`
/// share ([`cc_app::open::OpenFile::words`]).
pub fn open_words(o: &cc_ipc::OpenFileView) -> String {
    cc_app::open::OpenFile {
        file: o.file.clone(),
        outline: o.outline.clone(),
        selection: o.selection.clone(),
        section: o.section.clone(),
        text: o.text.clone(),
        section_text: o.section_text.clone(),
    }
    .words()
}

/// What a run drew on, as the turn lists it (S186).
pub fn drew_on_view(d: &cc_app::DrewOn) -> cc_ipc::DrewOnView {
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let words = match (d.documents.len(), d.pages.len()) {
        // Read after "What it drew on:", so it says only what (S250).
        (0, 0) => "nothing in the project.".to_string(),
        (docs, 0) => format!("{}.", plural(docs, "document", "documents")),
        (0, pages) => format!("{}.", plural(pages, "Wiki page", "Wiki pages")),
        (docs, pages) => format!(
            "{} and {}.",
            plural(docs, "document", "documents"),
            plural(pages, "Wiki page", "Wiki pages")
        ),
    };
    cc_ipc::DrewOnView {
        words,
        documents: d
            .documents
            .iter()
            .map(|doc| cc_ipc::DrewOnDocumentView {
                passages: count(doc.passages),
                opens: CitationView {
                    found: None,
                    doc: doc.first.doc_id.clone(),
                    start: count(doc.first.start),
                    end: count(doc.first.end),
                    snippet: doc.first.snippet.clone(),
                    title: Some(doc.first.document.clone()),
                    number: None,
                    place: doc.first.place.clone(),
                },
            })
            .collect(),
        pages: d.pages.clone(),
    }
}

/// What an unchecked kind delivered, as the window shows it (S182).
fn written_view(w: cc_app::Written) -> WrittenView {
    WrittenView {
        title: w.title,
        sections: w
            .sections
            .into_iter()
            .map(|s| WrittenSectionView {
                heading: s.heading,
                paragraphs: s.paragraphs,
                runs: s
                    .runs
                    .into_iter()
                    .map(|p| {
                        p.into_iter()
                            .map(|r| cc_ipc::RunView {
                                text: r.text,
                                bold: r.bold,
                                italic: r.italic,
                            })
                            .collect()
                    })
                    .collect(),
            })
            .collect(),
        done: w.done,
        files: w.files,
        changes: w
            .changes
            .into_iter()
            .map(|c| cc_ipc::SuggestedView {
                find: c.find,
                replace: c.replace,
                why: c.why,
            })
            .collect(),
        acted: w.acted,
        label: cc_core::NOT_SOURCE_CHECKED.to_string(),
    }
}

/// The line under a checked answer (S249): its claims counted as the support check left them, so a
/// tick never stands above a claim marked as not stated; where that check did not run, the claims are
/// said to be cited and not checked fact by fact, with no tick.
pub fn headline_view(r: &AnswerReport) -> Option<cc_ipc::HeadlineView> {
    use cc_ipc::{HeadlineMark, HeadlineView};
    if !r.checked() {
        return None;
    }
    let n = r.claims.len();
    let claims = |n: usize| if n == 1 { "claim" } else { "claims" };
    let left_out = match r.unsupported {
        0 => String::new(),
        k => format!(
            "; {k} more cited nothing the run was shown and {} left out as {}",
            if k == 1 { "was" } else { "were" },
            if k == 1 { "a caveat" } else { "caveats" }
        ),
    };
    if n == 0 {
        return Some(HeadlineView {
            mark: HeadlineMark::None,
            words: format!("No claim stood, so there was none to check{left_out}"),
        });
    }
    let marked = r.claims.iter().filter(|c| c.support.is_some()).count();
    // Claims whose check could not be finished (S456): not stated, and no failed check.
    let open = r.claims.iter().filter(|c| c.open.is_some()).count();
    let not_confirmed = match open {
        0 => String::new(),
        k => format!(", {k} not confirmed"),
    };
    let ran = r.support.as_ref().is_some_and(cc_app::SupportReport::ran);
    Some(if !ran {
        HeadlineView {
            mark: HeadlineMark::None,
            words: format!(
                "Sources cited: {n} {} {} a passage the run was shown; not checked fact by fact{left_out}",
                claims(n),
                if n == 1 { "cites" } else { "cite" }
            ),
        }
    } else if marked == 0 {
        HeadlineView {
            // An open claim is no failure, and no tick either.
            mark: match (r.unsupported, open) {
                (0, 0) => HeadlineMark::Tick,
                (0, _) => HeadlineMark::None,
                _ => HeadlineMark::Cross,
            },
            words: format!(
                "Sources checked: {} of {n} {} stated by their sources{not_confirmed}{left_out}",
                n - open,
                claims(n)
            ),
        }
    } else {
        HeadlineView {
            mark: HeadlineMark::Cross,
            words: format!(
                "Sources checked: {} of {n} {} stated by their sources, {marked} marked{not_confirmed}{left_out}",
                n - marked - open,
                claims(n)
            ),
        }
    })
}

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
    let kind = Some(kind_view(r.kind.as_deref()));
    let checked = r.checked();
    let written = r.written.clone().map(written_view);
    // An answer kept before kinds were recorded kept no record of what it drew on either: nothing is said.
    let drew_on = r.kind.is_some().then(|| drew_on_view(&r.drew_on));
    let headline = headline_view(&r);
    AnswerView {
        kind,
        written,
        drew_on,
        headline,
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
                // One whose check could not be finished is open (S456): not confirmed, not failed.
                open: c.open,
                // A reference that was not verified is said beside its claim (S083).
                unverified_references: (!c.references.is_empty()).then_some(c.references),
            })
            .collect(),
        caveats: r.caveats,
        verification: VerificationView {
            verified: r.verified,
            supported: count(r.supported),
            unsupported: count(r.unsupported),
        },
        made: Some(MadeView {
            // An unchecked kind ran no check of its sources, so none is listed as failed (S250): the
            // result says "Not source-checked" where it is read.
            checks: checked
                .then(|| CheckView {
                    name: "Sources".into(),
                    passed: r.verified,
                    words: format!("{} {sources}", r.verdict),
                })
                .into_iter()
                .chain(r.support.as_ref().map(|s| CheckView {
                    // The support check fact by fact (S038): passed when no claim is marked.
                    name: "Support (fact by fact)".into(),
                    passed: s.marked == 0 && s.note.is_none(),
                    words: s.words(),
                }))
                .chain(r.routing.map(|words| CheckView {
                    // What System One read the task as, and whether the run worked that way (S361).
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
            ran_with: r.settings.map(|s| s.lines()).unwrap_or_default(),
            coverage: r.coverage,
        }),
    }
}

/// A skill's name in words: `review-a-document` is "Review a document".
pub fn skill_words(name: &str) -> String {
    let words = name.replace('-', " ");
    let mut c = words.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// What a started skill asks for, said in the composer (S253, an assumption): by the kind it sets.
pub fn skill_asks(kind: &str) -> &'static str {
    match kind {
        "draft" => "What should it write?",
        "edit" => "What should it change? Leave this empty to review the whole document.",
        "fill" => "Which questions should it answer? Leave this empty for all of them.",
        _ => "What should it do?",
    }
}

/// The skill a question started, as its turn shows it (S253): its name in words, what was asked of it,
/// and whether it can still be used in the project. A question starting `/name` where no such skill is
/// installed is read as one only when the name is shaped as the box's are, with a hyphen.
pub fn skill_asked_view(
    app: &cc_app::App,
    project: &str,
    question: &str,
) -> Option<cc_ipc::SkillAskedView> {
    let (name, asked) = cc_app::addons::skill_asked(question)?;
    let installed = app.skill_installed(project, name);
    (installed || name.contains('-')).then(|| cc_ipc::SkillAskedView {
        name: name.to_string(),
        words: skill_words(name),
        asked: asked.to_string(),
        installed,
    })
}

/// What the run read, from its outcome when delivered, each document by the name the person knows
/// (S250); otherwise, or where the names cannot be read, only the sentence the answer kept: never a key.
fn reading_of(
    outcome: &Outcome,
    words: &str,
    named: impl FnOnce(&cc_core::Reading) -> Option<cc_app::ReadNamed>,
) -> ReadingView {
    match outcome {
        Outcome::Delivered { reading, .. } => match named(reading) {
            Some(read) => ReadingView {
                words: reading.words(),
                in_full: read.in_full,
                in_parts: read.in_parts,
                searched_only: read.searched_only,
                not_read: read.not_read,
            },
            None => words_only(&reading.words()),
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

/// One thing a turn taught the person's profile, as the thread shows it (S104).
fn remembered(r: cc_app::Remembered) -> cc_ipc::RememberedView {
    cc_ipc::RememberedView {
        id: u32::try_from(r.id).unwrap_or(u32::MAX),
        words: r.words,
    }
}

/// Asks `question` of `project` in its chat after the turn `after` (none for a new line) under `cancel`,
/// sending each step to `send` as it happens. The result carries the ending in words, the turn it made,
/// and, when delivered, the answer.
#[allow(clippy::too_many_arguments)]
pub async fn ask(
    core: &Core,
    project: String,
    question: String,
    after: Option<u32>,
    kind: Option<String>,
    open: Option<cc_ipc::OpenFileView>,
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
            let mut streaming = crate::streaming::Streaming::default();
            move |f: Frame| {
                let (due, f) = streaming.take(f, std::time::Instant::now());
                due.into_iter().for_each(&send);
                if let Some(f) = f {
                    send(turn_frame(f, &routes, &used));
                }
            }
        };
        // The kind the person chose, if any (S184); an unknown key is no choice.
        let kind = kind.as_deref().and_then(cc_core::kind_from_key);
        // The open file as the run is shown it (S194).
        let open = open.as_ref().map(open_words);
        let asking = cc_app::Asking {
            kind,
            open: open.as_deref(),
        };
        let (asked, turn) = rt
            .block_on(
                app.ask_in_chat_as(&entry, &question, &routes, after, asking, frames, &cancel),
            )
            .map_err(fail)?;
        // A question is asked: the project no longer opens with a skill started (S253).
        let _ = app.set_started_with(&entry.id, None);
        let answered_by = used.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let answer = asked.answer.map(|r| {
            let reading = reading_of(&asked.outcome, &r.reading, |read| {
                app.read_named(&entry, read).ok()
            });
            answer_view(r, reading, answered_by)
        });
        Ok(AskResult {
            ending: ending(asked.outcome.ending()),
            words: asked.outcome.words(),
            answer,
            turn,
            remembered: asked
                .taught
                .remembered
                .into_iter()
                .map(remembered)
                .collect(),
            not_remembered: asked.taught.not_kept,
            skill: skill_asked_view(app, &entry.id, &question),
        })
    })
    .await
}

/// Reviews the run of a delivered answer once the person has it (S099): on the asker's thread, after the
/// question's own work, under `cancel`, which a new question sets. With lesson writing off, as it is
/// until it is measured to help or the person turns it on in the harness's settings (S105), nothing is
/// asked. What the review came to is kept as a step of its run
/// and shown nowhere in the thread.
pub async fn review(
    core: &Core,
    project: String,
    run: String,
    cancel: Cancel,
) -> Result<cc_app::Reviewed, Failure> {
    core.ask_call(move |app, rt| {
        let entry = entry_of(app, &project)?;
        if !app.writes_lessons(&entry).map_err(fail)? {
            return Ok(cc_app::Reviewed::Off);
        }
        if cancel.is_cancelled() {
            return Ok(cc_app::Reviewed::Stopped);
        }
        let Some(answer) = app.answer_by_run(&entry, &run).map_err(fail)? else {
            return Ok(cc_app::Reviewed::None);
        };
        let routes = rt.block_on(app.chat_routes(&entry)).map_err(fail)?;
        rt.block_on(app.review(&entry, &answer, &routes, &cancel))
            .map_err(fail)
    })
    .await
}

/// What ticking "Improve the harness with this task" would cost (S101), for the tip beside the box: the
/// question is not asked yet, so it goes by the meter of the project's last answer, with the pass's own
/// budget. The pass's own estimate, from the answer it starts from, comes with the pass.
pub async fn improve_estimate(
    core: &Core,
    project: String,
) -> Result<cc_ipc::ImproveEstimateView, Failure> {
    core.call(move |app, _| {
        let entry = entry_of(app, &project)?;
        let estimate = app.improve_estimate(&entry).map_err(fail)?;
        Ok(cc_ipc::ImproveEstimateView {
            words: estimate.words,
            over: estimate.over,
        })
    })
    .await
}

/// An improve pass as the thread shows it: what it came to, each editor's lane, what was left out of the
/// pool and why, the selector's reasons, and the chosen output when a candidate's was chosen.
fn improved_view(
    app: &cc_app::App,
    entry: &cc_store::ProjectEntry,
    pass: cc_app::Improved,
) -> Result<cc_ipc::ImprovedView, Failure> {
    let chosen = app.improved_answer(entry, &pass).map_err(fail)?.map(|r| {
        let reading = words_only(&r.reading);
        answer_view(r, reading, Vec::new())
    });
    let capital = |words: &str| {
        let mut c = words.chars();
        c.next()
            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
            .unwrap_or_default()
    };
    Ok(cc_ipc::ImprovedView {
        run: pass.run,
        ending: serde_json::to_value(pass.ending)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default(),
        // What came of adopting the chosen candidate is said with what the pass came to (S102).
        words: match &pass.adoption {
            Some(adoption) => format!("{} {adoption}", pass.words),
            None => pass.words,
        },
        estimate: cc_app::improve_pass_words(&pass.estimate, &pass.budget),
        spent: cc_app::improve_cost_words(&pass.spent),
        lanes: pass
            .lanes
            .iter()
            .map(|l| cc_ipc::ImproveLaneView {
                editor: capital(l.editor.words()),
                words: l.words.clone(),
            })
            .collect(),
        out: pass
            .pool
            .iter()
            .flat_map(|p| &p.out)
            .map(|o| {
                format!(
                    "{}: {}.",
                    capital(&o.who.words()),
                    o.why.trim_end_matches('.')
                )
            })
            .collect(),
        reasons: pass
            .reasons
            .iter()
            .map(|r| format!("{} ({})", r.text.trim(), r.steps.join(", ")))
            .collect(),
        chosen,
    })
}

/// Runs the improve pass on the delivered answer of `run` (S101), on the asker's thread, under `cancel`,
/// the pass's own Stop, sending each stage to `send` as it happens, each with the pass's estimate from
/// that answer's own meter. What it came to is kept by the run and returned with the chosen output,
/// which the thread shows beside the first answer.
pub async fn improve(
    core: &Core,
    project: String,
    run: String,
    cancel: Cancel,
    send: impl Fn(cc_ipc::ImproveFrame) + Send + Sync + 'static,
) -> Result<cc_ipc::ImprovedView, Failure> {
    core.ask_call(move |app, rt| {
        let entry = entry_of(app, &project)?;
        let routes = rt.block_on(app.chat_routes(&entry)).map_err(fail)?;
        let estimate = app.improve_estimate_of(&entry, &run).map_err(fail)?;
        let pass = rt
            .block_on(app.improve(
                &entry,
                &run,
                &routes,
                |words| {
                    send(cc_ipc::ImproveFrame {
                        words: words.to_string(),
                        estimate: estimate.clone(),
                    })
                },
                &cancel,
            ))
            .map_err(fail)?;
        improved_view(app, &entry, pass)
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
        // What each turn's question taught the person's profile and still stands (S104). A profile
        // that cannot be read never keeps the chat from opening: its turns are shown without their
        // "Remembered" lines, and About you says why it cannot be read.
        let taught = app.remembered_in(&entry.id).unwrap_or_default();
        let mut out = Vec::new();
        for t in chat.line(tip) {
            let answer = match chat.run_of(t.id) {
                Some(run) => app.answer_by_run(&entry, run).map_err(fail)?.map(|r| {
                    let reading = words_only(&r.reading);
                    answer_view(r, reading, Vec::new())
                }),
                None => None,
            };
            // The improve pass started from this turn's answer, when one was (S101).
            let improved = match chat.run_of(t.id) {
                Some(run) => match app.improved(&entry, run).map_err(fail)? {
                    Some(pass) => Some(improved_view(app, &entry, pass)?),
                    None => None,
                },
                None => None,
            };
            out.push(cc_ipc::ChatTurnView {
                id: t.id,
                parent: t.parent,
                question: t.turn.task.clone(),
                answer,
                siblings: chat.siblings(t.id),
                improved,
                remembered: taught
                    .iter()
                    .filter(|(turn, _)| *turn == t.id)
                    .map(|(_, r)| remembered(r.clone()))
                    .collect(),
                skill: skill_asked_view(app, &entry.id, &t.turn.task),
                // A scheduled task's turn is marked so (S114).
                scheduled: chat.scheduled(t.id).map(|late| match late {
                    true => "Scheduled, ran late".to_string(),
                    false => "Scheduled".to_string(),
                }),
            });
        }
        Ok(out)
    })
    .await
}

/// Searches the person's chats for `words` (S115): in the project `opened` (the one the window has open)
/// when `all` is false, or every project's when it is true. A Private project that is not `opened` gives
/// its chat's title and its name only, which the core decides.
pub async fn search_chats(
    core: &Core,
    words: String,
    all: bool,
    opened: Option<String>,
) -> Result<cc_ipc::ChatSearchView, Failure> {
    core.call(move |app, _| {
        let scope = match (&opened, all) {
            (Some(id), false) => cc_app::ChatScope::Project(id),
            _ => cc_app::ChatScope::All,
        };
        let found = app
            .search_chats(&words, scope, opened.as_deref())
            .map_err(fail)?;
        Ok(chat_search_view(found))
    })
    .await
}

/// A search's hits and the projects it could not read, for the window.
pub fn chat_search_view(found: cc_app::ChatSearch) -> cc_ipc::ChatSearchView {
    cc_ipc::ChatSearchView {
        hits: found
            .hits
            .into_iter()
            .map(|h| cc_ipc::ChatHitView {
                title_only: h.title_only(),
                project: h.project,
                name: h.name,
                private: h.private,
                title: h.title,
                turn: h.turn,
                question: h.question,
                snippet: h
                    .snippet
                    .into_iter()
                    .map(|p| cc_ipc::SnippetPartView {
                        text: p.text,
                        hit: p.hit,
                    })
                    .collect(),
            })
            .collect(),
        unsearched: found
            .unsearched
            .into_iter()
            .map(|u| cc_ipc::UnsearchedView {
                project: u.project,
                name: u.name,
                why: u.why,
            })
            .collect(),
    }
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
