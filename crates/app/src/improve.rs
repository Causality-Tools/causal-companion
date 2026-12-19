//! The improve pass (S101; Asking.md, Learning, Loop B): the person ticks "Improve the harness with this task",
//! is given their answer as usual, and then a pass with a Stop and a budget of its own tries to answer
//! the same task better.
//!
//! 1. **Estimate.** What the pass would cost is twice what the first run's meter says it cost, a run
//!    for each candidate: the pass says so as it starts and keeps it beside what it spent. Over the
//!    pass's budget, nothing is started. The tip beside the box, read before the question is asked,
//!    goes by the project's last answer instead, and says so.
//! 2. **Propose.** Two editors, each scoped to its half of the harness tree, are each one structured
//!    call to the answering model. Each reads the first run's steps and claims, never a score, and
//!    proposes an edit; `cc_learning::judge_proposal` and the tree's validator check it with no model,
//!    and a refusal's words go back once.
//! 3. **Probe.** Each candidate harness runs the task once, on the project as it stands and from the
//!    same line of the chat, under what the pass has left, and given the person's profile as the
//!    first answer's run was given it (S104), so the pool differs by the harness alone. A probe is
//!    kept in no chat, teaches the profile nothing and never takes the last answer's place.
//! 4. **Select, blind.** The outputs are pooled with the first, anonymised and shuffled by the first
//!    run's id. The first answer is always in the pool; a candidate with an unsupported claim or no
//!    output is out, and so is one that drops a source behind the first answer's supported claims
//!    without saying why. One call chooses, its reasons citing steps; a choice that is refused keeps
//!    the first answer, and with no candidate left no call is made.
//!
//! What the pass came to is kept by the run it started from, with each candidate's edit, so the chosen
//! output is shown beside the first and never in its place. A chosen candidate is adopted for the
//! project at once (S102, `crate::adopt`), and the pass says what came of that. A pass
//! that cannot go on ends as failed, saying why. A pass lives in this process alone: one still kept as
//! running after a restart reads back as failed, and nothing starts it again.

use crate::work::{Asked, Routes};
use crate::{AnswerReport, App, AppError, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_core::{Assembled, Budget, Edit, Ending, Frame, Meter};
use cc_host::Cancel;
use cc_learning::{Because, Editor, Entrant, Output, Pool, Proposed, Ran, Reason, Trajectory, Who};
use cc_models::{ChatMessage, ChatRequest, Role};
use cc_store::{ProjectEntry, ProjectStore, Val};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What each run cost, by its run, and each improve pass, by the run it started from.
pub(crate) const STEP: &str = "CREATE TABLE run_cost (
    run TEXT PRIMARY KEY CHECK (length(trim(run)) > 0),
    meter TEXT NOT NULL CHECK (json_valid(meter)),
    saved_at INTEGER NOT NULL
);
CREATE TABLE improve_pass (
    run TEXT PRIMARY KEY CHECK (length(trim(run)) > 0),
    pass TEXT NOT NULL CHECK (json_valid(pass)),
    saved_at INTEGER NOT NULL
);";

/// What a probe of an improve pass runs on: its candidate's harness, what the pass has left, its own
/// run id, the line of the chat the first answer started from, and the profile its run was given.
pub(crate) struct Probe {
    pub(crate) harness: Assembled,
    pub(crate) budget: Budget,
    pub(crate) run: String,
    /// None: the first answer was asked outside a chat. Some: the turn it was asked after.
    pub(crate) after: Option<Option<u32>>,
    /// The person's profile as the first answer's run was given it (S104), a preference a line.
    pub(crate) profile: Vec<String>,
    /// Whether the first answer's kind was open (S184), so the probe asks as it did.
    pub(crate) open: bool,
}

fn work_error(e: impl Catalogued) -> AppError {
    AppError::Work(e.entry())
}

fn now() -> Val {
    Val::Int(i64::try_from(crate::work::now_secs()).unwrap_or(0))
}

/// Keeps what a run cost, by its run.
pub(crate) fn keep_cost(store: &ProjectStore, run: &str, meter: &Meter) -> Result<()> {
    let json = serde_json::to_string(meter).unwrap_or_default();
    store.db().exec(
        "INSERT INTO run_cost (run, meter, saved_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(run) DO UPDATE SET meter = excluded.meter, saved_at = excluded.saved_at",
        &[Val::from(run.to_string()), Val::from(json), now()],
    )?;
    Ok(())
}

/// What a run cost, when it was kept.
pub(crate) fn cost_of(store: &ProjectStore, run: &str) -> Result<Option<Meter>> {
    let rows = store.db().rows(
        "SELECT meter FROM run_cost WHERE run = ?1",
        &[Val::from(run.to_string())],
    )?;
    Ok(rows
        .first()
        .and_then(|r| r.text(0).ok())
        .and_then(|t| serde_json::from_str(t).ok()))
}

/// What ticking the box would cost, for the tip beside it: a forecast from the project's last answer,
/// the question the box is ticked for not being asked yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImproveEstimate {
    /// The meter of the project's last answer, when it has one whose cost was kept.
    pub last: Option<Meter>,
    /// What a pass would cost if the answer to come costs what that one did.
    pub cost: Option<Meter>,
    /// The pass's own budget.
    pub budget: Budget,
    /// Whether the estimate is over the budget: the pass would not start.
    pub over: bool,
    /// All of it in a sentence or two.
    pub words: String,
}

/// How a pass ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImproveEnding {
    /// It is running now, in this process.
    Running,
    /// A candidate's output was chosen, blind: it is shown beside the first.
    Chosen,
    /// The first answer stands: it was chosen, or nothing else was left to choose.
    KeptFirst,
    /// Nothing was started: the estimate was over the pass's budget, or there was nothing to start from.
    Refused,
    /// The pass reached its budget and ended.
    OverBudget,
    /// The person stopped it.
    Stopped,
    /// It could not go on, or was cut short by a restart.
    Failed,
}

/// Where one editor's candidate got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneState {
    /// Its editor has not answered yet.
    Proposing,
    /// Its editor proposed nothing, or nothing that stands: the inherited harness stands.
    NoEdit,
    /// Its edit stands and its run has not ended yet.
    Probing,
    /// Its run gave an output.
    Answered,
    /// Its run gave no output.
    NoOutput,
    /// Its editor's call or its run did not answer: no result either way.
    Outage,
}

/// One editor's lane of a pass: what it proposed, and how its candidate's run went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lane {
    pub editor: Editor,
    pub state: LaneState,
    /// What came of it, in a sentence.
    pub words: String,
    /// The edit that stands, kept so a chosen candidate can be adopted (S102).
    #[serde(default)]
    pub edit: Edit,
    /// The steps of the first run each change answers.
    #[serde(default)]
    pub because: Vec<Because>,
    /// Why its proposals were refused, when they were.
    #[serde(default)]
    pub refusals: Vec<String>,
    /// The hash of the candidate harness.
    #[serde(default)]
    pub harness: Option<String>,
    /// The run its candidate answered under.
    #[serde(default)]
    pub run: Option<String>,
}

impl Lane {
    fn new(editor: Editor) -> Lane {
        Lane {
            editor,
            state: LaneState::Proposing,
            words: "Its editor has not answered yet.".into(),
            edit: Edit::new(),
            because: Vec::new(),
            refusals: Vec::new(),
            harness: None,
            run: None,
        }
    }
}

/// An improve pass, as kept by the run it started from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Improved {
    /// The run of the first answer.
    pub run: String,
    pub ending: ImproveEnding,
    /// What it came to, in the person's words; while it runs, the stage it is at.
    pub words: String,
    /// What it was expected to cost, from the first run's meter.
    pub estimate: Meter,
    pub budget: Budget,
    /// What it spent: the editors' and the selector's calls and the candidates' runs.
    pub spent: Meter,
    pub lanes: Vec<Lane>,
    /// The blind pool, once it was drawn: who was in it under which label, and who was out, with why.
    #[serde(default)]
    pub pool: Option<Pool>,
    /// The selector's reasons for its choice.
    #[serde(default)]
    pub reasons: Vec<Reason>,
    /// The editor whose candidate was chosen, when one was.
    #[serde(default)]
    pub chosen: Option<Editor>,
    /// What came of adopting the chosen candidate for the project (S102), in a sentence or two: the
    /// version it now is and what Go back restores, or why it was not adopted. None when no candidate
    /// was chosen.
    #[serde(default)]
    pub adoption: Option<String>,
}

impl Improved {
    /// The run the chosen output is kept under, when a candidate was chosen.
    pub fn chosen_run(&self) -> Option<&str> {
        let editor = self.chosen?;
        self.lanes
            .iter()
            .find(|l| l.editor == editor)
            .and_then(|l| l.run.as_deref())
    }
}

fn write_pass(store: &ProjectStore, pass: &Improved) -> Result<()> {
    let json = serde_json::to_string(pass).map_err(|e| {
        AppError::Work(Entry::new(
            "app/improve-not-kept",
            format!("The improve pass could not be kept ({e})."),
            "The first result stands. Tick the box on your next question to try again.",
        ))
    })?;
    store.db().exec(
        "INSERT INTO improve_pass (run, pass, saved_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(run) DO UPDATE SET pass = excluded.pass, saved_at = excluded.saved_at",
        &[Val::from(pass.run.clone()), Val::from(json), now()],
    )?;
    Ok(())
}

fn read_pass(store: &ProjectStore, run: &str) -> Result<Option<Improved>> {
    let rows = store.db().rows(
        "SELECT pass FROM improve_pass WHERE run = ?1",
        &[Val::from(run.to_string())],
    )?;
    Ok(rows
        .first()
        .and_then(|r| r.text(0).ok())
        .and_then(|t| serde_json::from_str(t).ok()))
}

/// What a pass kept as running that no process holds reads back as: the app closed while it ran, or
/// its ending could not be written.
pub const CUT_SHORT: &str = "This pass was cut short: the app closed while it was running, or its ending could not be kept. It was not started again. The first result stands.";

/// A pass among those running in this process, taken out again when it ends however it ends.
struct Running<'a> {
    app: &'a App,
    key: String,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.app
            .improving
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.key);
    }
}

fn pass_key(project: &str, run: &str) -> String {
    format!("{project}\n{run}")
}

/// An answer as the pool reads it: each claim with the documents it cites, and whether it stood.
/// The output as [`output_of`] gives it, less the claims whose check was not finished (S456): what a
/// chosen version lost against the base is read on confirmed claims only, so a source behind an open
/// claim is not counted as kept. Read for that alone: a claim left open is no failure either.
pub(crate) fn confirmed_output_of(answer: &AnswerReport) -> Output {
    let mut output = output_of(answer);
    let mut open = answer.claims.iter().map(|c| c.open.is_some());
    output.claims.retain(|_| !open.next().unwrap_or(false));
    output
}

pub(crate) fn output_of(answer: &AnswerReport) -> Output {
    Output {
        claims: answer
            .claims
            .iter()
            .map(|c| cc_learning::Claim {
                text: c.text.clone(),
                sources: c
                    .citations
                    .iter()
                    .map(|s| cc_learning::Source {
                        id: s.doc_id.clone(),
                        name: s.document.clone(),
                    })
                    .collect(),
                // A claim the support check marked is not backed by its sources (S038).
                supported: c.support.is_none(),
            })
            .collect(),
        caveats: answer.caveats.clone(),
        unsupported: answer.unsupported,
    }
}

fn claims_of(answer: &AnswerReport) -> Vec<String> {
    answer.claims.iter().map(|c| c.text.clone()).collect()
}

/// What `budget` has left after `spent`, and never more than one run's own budget.
fn left_for_a_run(budget: &Budget, spent: &Meter) -> Budget {
    let run = Budget::default();
    Budget {
        calls: budget.calls.saturating_sub(spent.calls).min(run.calls),
        tokens: budget.tokens.saturating_sub(spent.tokens).min(run.tokens),
        millis: budget.millis.saturating_sub(spent.millis).min(run.millis),
    }
}

/// What a pass starts from, read before it is kept as running: the first answer with its run's trail,
/// the harness it ran on, the line of the chat it started from, and the pass's budget.
#[derive(Clone, Copy)]
struct Start<'a> {
    store: &'a ProjectStore,
    first: &'a AnswerReport,
    trail: &'a cc_learning::Trail,
    base: &'a Assembled,
    after: Option<Option<u32>>,
    /// The profile the first answer's run was given, which each candidate's run is given too.
    profile: &'a [String],
    budget: Budget,
}

/// Says a stage of a running pass to the caller and keeps it as the pass's words, for a reader that
/// was not listening when it was said.
fn stage(
    store: &ProjectStore,
    pass: &mut Improved,
    progress: &mut impl FnMut(&str),
    words: &str,
) -> Result<()> {
    pass.words = format!("{words}.");
    write_pass(store, pass)?;
    progress(words);
    Ok(())
}

/// One structured call's reply and what it cost; none when it was stopped.
type Called = Option<std::result::Result<(Value, Meter), String>>;

impl App {
    /// The improve pass's own budget in this project: the run's budget times four, or the multiple the
    /// harness's settings give the project (S105; Asking.md, Learning, The harness's settings), read as the
    /// pass starts. It is the host's, outside the harness tree, so no editor can raise it.
    pub fn improve_budget_of(&self, store: &ProjectStore) -> Result<Budget> {
        Ok(cc_learning::pass_budget_times(
            Budget::default(),
            self.settings_of(store)?.improve_budget_times,
        ))
    }

    /// What ticking "Improve the harness with this task" would cost (S101), for the tip beside the box.
    /// The question is not asked yet, so this goes by the meter of the project's last answer, with the
    /// pass's own budget, and says so; the pass's own estimate is [`App::improve_estimate_of`].
    pub fn improve_estimate(&self, project: &ProjectEntry) -> Result<ImproveEstimate> {
        let store = self.open_project(&project.id)?;
        store.migrate(crate::MIGRATIONS)?;
        let last = match self.last_answer(project)? {
            Some(answer) => cost_of(&store, &answer.run)?,
            None => None,
        };
        let budget = self.improve_budget_of(&store)?;
        let cost = last.as_ref().map(cc_learning::estimate);
        Ok(ImproveEstimate {
            over: cost.as_ref().is_some_and(|c| cc_learning::over(c, &budget)),
            words: cc_learning::estimate_words(last.as_ref(), &budget),
            last,
            cost,
            budget,
        })
    }

    /// What a pass on the answer of `run` is expected to cost, from that run's own meter, with where
    /// the pass stops, in a sentence (S101): what the pass is shown with from its start. None when the
    /// run's cost was not kept, and then no pass starts on it.
    pub fn improve_estimate_of(&self, project: &ProjectEntry, run: &str) -> Result<Option<String>> {
        let store = self.open_project(&project.id)?;
        store.migrate(crate::MIGRATIONS)?;
        let budget = self.improve_budget_of(&store)?;
        Ok(cost_of(&store, run)?
            .map(|first| cc_learning::pass_words(&cc_learning::estimate(&first), &budget)))
    }

    /// The improve pass kept for an answer's run, if one was started (S101). One kept as running that
    /// is not running in this process was cut short by a restart: it reads back as failed, and nothing
    /// starts it again.
    pub fn improved(&self, project: &ProjectEntry, run: &str) -> Result<Option<Improved>> {
        let store = self.open_project(&project.id)?;
        store.migrate(crate::MIGRATIONS)?;
        Ok(read_pass(&store, run)?.map(|mut pass| {
            if pass.ending == ImproveEnding::Running && !self.is_improving(&project.id, run) {
                pass.ending = ImproveEnding::Failed;
                pass.words = CUT_SHORT.to_string();
            }
            pass
        }))
    }

    fn is_improving(&self, project: &str, run: &str) -> bool {
        self.improving
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&pass_key(project, run))
    }

    /// Runs the improve pass on a delivered answer (S101), under the pass's own budget. See
    /// [`App::improve_within`].
    pub async fn improve(
        &self,
        project: &ProjectEntry,
        run: &str,
        routes: &Routes,
        progress: impl FnMut(&str) + Send,
        cancel: &Cancel,
    ) -> Result<Improved> {
        // The budget as the harness's settings give it when the pass starts (S105).
        let budget = self.improve_budget_of(&self.open_project(&project.id)?)?;
        self.improve_within(project, run, routes, budget, progress, cancel)
            .await
    }

    /// Runs the improve pass on the delivered answer of `run` within `budget`: the two editors propose,
    /// each candidate runs the task once, and a blind selector chooses with the first answer in the
    /// pool. `progress` is told each stage in words, and `cancel` is the pass's own Stop. What it came
    /// to is kept by `run` and returned; the first answer is never changed. A chosen candidate is
    /// adopted for the project at once (S102).
    pub async fn improve_within(
        &self,
        project: &ProjectEntry,
        run: &str,
        routes: &Routes,
        budget: Budget,
        mut progress: impl FnMut(&str) + Send,
        cancel: &Cancel,
    ) -> Result<Improved> {
        if routes.get(Role::Planner).is_none() {
            return Err(routes.missing(Role::Planner).into());
        }
        let store = self.open_project(&project.id)?;
        store.migrate(crate::MIGRATIONS)?;
        let Some(first) = crate::work::answer_in(&store, run)? else {
            return Err(AppError::Work(Entry::new(
                "app/nothing-to-improve",
                "There is no delivered answer here to improve on.",
                "Ask the question again with the box ticked.",
            )));
        };
        let Some(cost) = cost_of(&store, run)? else {
            return Err(AppError::Work(Entry::new(
                "app/improve-no-meter",
                "This answer was kept before its cost was, so an improve pass on it cannot be estimated.",
                "Ask the question again with the box ticked.",
            )));
        };
        if self.is_improving(&project.id, run) {
            return Err(AppError::Work(Entry::new(
                "app/improve-running",
                "An improve pass on this answer is already running.",
                "Wait for it to end, or stop it.",
            )));
        }
        let mut pass = Improved {
            run: run.to_string(),
            ending: ImproveEnding::Running,
            words: "Starting.".into(),
            estimate: cc_learning::estimate(&cost),
            budget,
            spent: Meter::default(),
            lanes: Editor::BOTH.map(Lane::new).to_vec(),
            pool: None,
            reasons: Vec::new(),
            chosen: None,
            adoption: None,
        };
        let end = |mut pass: Improved, ending: ImproveEnding, words: String| -> Result<Improved> {
            pass.ending = ending;
            pass.words = words;
            for lane in &mut pass.lanes {
                if matches!(lane.state, LaneState::Proposing | LaneState::Probing) {
                    lane.state = LaneState::NoOutput;
                    lane.words = "The pass ended before this candidate gave an output.".into();
                }
            }
            write_pass(&store, &pass)?;
            Ok(pass)
        };

        // Above its budget the pass refuses, before anything is asked.
        if cc_learning::over(&pass.estimate, &budget) {
            let words = format!(
                "Nothing was started: the pass would cost about {}, over its budget of {}. The first result stands.",
                cc_learning::cost_words(&pass.estimate),
                cc_learning::budget_words(&budget)
            );
            return end(pass, ImproveEnding::Refused, words);
        }
        let Some(trail) =
            crate::work_graph::review_trail(&store, run, &first.question).map_err(work_error)?
        else {
            return end(
                pass,
                ImproveEnding::Refused,
                "Nothing was started: this answer's run kept no steps to learn from. The first result stands.".into(),
            );
        };
        // The first answer is the current harness's entry in the pool, so it must be the current
        // harness's answer.
        let base = self.harness_of(&store)?;
        if first.harness.as_deref().is_some_and(|h| h != base.hash) {
            return end(
                pass,
                ImproveEnding::Refused,
                "Nothing was started: the project's harness has changed since this answer was given. Ask again with the box ticked. The first result stands.".into(),
            );
        }
        // The first answer was written to the person's profile as its turn read it (S104): each
        // candidate's run is given the same, so the pool differs by the harness alone. A preference
        // of it changed or removed since is sent to no model again, so the pass is not started.
        let profile = match self.profile_for_probes(&store, run)? {
            Ok(lines) => lines,
            Err(why) => return end(pass, ImproveEnding::Refused, why),
        };
        // The line of the chat the first answer started from, which each candidate starts from too.
        let after = {
            let chat = crate::chat::load(&store)?;
            chat.turn_of_run(run)
                .and_then(|t| chat.chat.turn(t).map(|t| t.parent))
        };

        // Among those running here before its row says so, so no reader takes it for one cut short.
        self.improving
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(pass_key(&project.id, run));
        let _running = Running {
            app: self,
            key: pass_key(&project.id, run),
        };
        // From here on the pass is kept as running, so whatever happens it is given an ending: an
        // error part way ends it as failed, saying why, and never leaves it for a reader to take as
        // cut short by a restart.
        let start = Start {
            store: &store,
            first: &first,
            trail: &trail,
            base: &base,
            after,
            profile: &profile,
            budget,
        };
        let ended = self
            .pass_stages(project, routes, &start, &mut pass, &mut progress, cancel)
            .await;
        let (ending, words) = match ended {
            Ok(ended) => ended,
            Err(e) => (
                ImproveEnding::Failed,
                format!(
                    "The pass could not go on and ended there. {} The first result stands.",
                    e.entry().message.trim()
                ),
            ),
        };
        // A win is adopted for its project at once (S102). The pass ends as it ended either way: a
        // candidate that cannot be adopted is still the one chosen, shown beside the first.
        if ending == ImproveEnding::Chosen {
            pass.adoption = Some(self.adopt_chosen(&store, &pass, &first, &base));
        }
        end(pass, ending, words)
    }

    /// The stages of a pass that is kept as running: propose, probe, select. It gives how the pass
    /// ended and in what words; an error is the caller's to end the pass on, as failed.
    async fn pass_stages(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        start: &Start<'_>,
        pass: &mut Improved,
        progress: &mut (impl FnMut(&str) + Send),
        cancel: &Cancel,
    ) -> Result<(ImproveEnding, String)> {
        let Start {
            store,
            first,
            trail,
            base,
            after,
            profile,
            budget,
        } = *start;
        let Some(model) = routes.get(Role::Planner) else {
            return Err(routes.missing(Role::Planner).into());
        };
        let run = pass.run.clone();
        let run = run.as_str();
        write_pass(store, pass)?;
        let stopped = "The pass was stopped. The first result stands.".to_string();
        let over_budget = |budget: &Budget| {
            format!(
                "The pass reached its budget of {} and ended. The first result stands.",
                cc_learning::budget_words(budget)
            )
        };

        // 1. Propose: each editor reads the first run's steps and claims, and never a score.
        let trajectory = Trajectory::of(trail, &claims_of(first));
        let mut candidates: Vec<(Editor, Assembled)> = Vec::new();
        for (i, editor) in Editor::BOTH.into_iter().enumerate() {
            let said = format!("Asking {} what it would change", editor.words());
            stage(store, pass, progress, &said)?;
            let mut refusals: Vec<String> = Vec::new();
            let mut proposed = None;
            // The validator's words go back once; then the inherited harness stands.
            for _ in 0..2 {
                let prompt = cc_learning::editor_prompt(editor, &base.tree, &trajectory, &refusals);
                let called = self
                    .structured(
                        project,
                        model,
                        cc_models::ChatPurpose::ImprovePropose,
                        &editor.system(),
                        prompt,
                        cc_learning::proposal_schema(),
                        cancel,
                    )
                    .await;
                let Some(called) = called else {
                    return Ok((ImproveEnding::Stopped, stopped));
                };
                match called {
                    Err(why) => {
                        pass.lanes[i].state = LaneState::Outage;
                        pass.lanes[i].words = format!(
                            "Its editor could not be asked, which is no result either way. {why}"
                        );
                        break;
                    }
                    Ok((reply, meter)) => {
                        pass.spent.add(meter);
                        match cc_learning::judge_proposal(editor, &reply, &base.tree, &trajectory) {
                            Proposed::Refused(why) => refusals = why,
                            other => {
                                proposed = Some(other);
                                break;
                            }
                        }
                    }
                }
                if budget.reached(&pass.spent).is_some() {
                    break;
                }
            }
            let lane = &mut pass.lanes[i];
            match proposed {
                Some(Proposed::Candidate(c)) => {
                    let paths: Vec<&str> = c.edit.changes.keys().map(String::as_str).collect();
                    lane.state = LaneState::Probing;
                    lane.words = format!("It proposed a change to {}.", paths.join(", "));
                    lane.edit = c.edit.clone();
                    lane.because = c.because.clone();
                    lane.harness = Some(c.hash.clone());
                    lane.refusals = refusals;
                    candidates.push((
                        editor,
                        Assembled {
                            tree: c.tree,
                            hash: c.hash,
                            suspended: base.suspended.clone(),
                        },
                    ));
                }
                Some(_) => {
                    lane.state = LaneState::NoEdit;
                    lane.words = "It proposed no change.".into();
                    lane.refusals = refusals;
                }
                None if lane.state == LaneState::Outage => {}
                None => {
                    lane.state = LaneState::NoEdit;
                    lane.words = format!(
                        "Its proposal was refused, so the harness stands as it was: {}.",
                        refusals.join("; ").trim_end_matches('.')
                    );
                    lane.refusals = refusals;
                }
            }
            write_pass(store, pass)?;
            if budget.reached(&pass.spent).is_some() {
                return Ok((ImproveEnding::OverBudget, over_budget(&budget)));
            }
        }

        // 2. Probe: each candidate harness runs the task once, on the project as it stands.
        let mut entries = vec![Entrant {
            who: Who::Base,
            ran: Ran::Answered(output_of(first)),
            trajectory: trajectory.clone(),
        }];
        let mut answers: Vec<(Editor, AnswerReport)> = Vec::new();
        for (i, editor) in Editor::BOTH.into_iter().enumerate() {
            let who = Who::Candidate(editor);
            let Some((_, harness)) = candidates.iter().find(|(e, _)| *e == editor) else {
                entries.push(Entrant {
                    who,
                    ran: match pass.lanes[i].state {
                        LaneState::Outage => Ran::Outage(pass.lanes[i].words.clone()),
                        _ => Ran::NoEdit,
                    },
                    trajectory: Trajectory::of(trail, &[]),
                });
                continue;
            };
            if cancel.is_cancelled() {
                return Ok((ImproveEnding::Stopped, stopped));
            }
            let probe = Probe {
                harness: harness.clone(),
                budget: left_for_a_run(&budget, &pass.spent),
                run: format!("{run}-improve-{}", editor.key()),
                after,
                profile: profile.to_vec(),
                open: first.open,
            };
            pass.lanes[i].run = Some(probe.run.clone());
            let said = format!("Running the task on {}'s candidate", editor.words());
            stage(store, pass, progress, &said)?;
            let asked = self
                .ask_probe(
                    project,
                    &first.question,
                    routes,
                    &probe,
                    |f| match f {
                        Frame::StepStarted { words, .. } => progress(&format!("{said}: {words}")),
                        // What is left of its run is the check after a delivery.
                        Frame::Ended {
                            ending: Ending::Delivered,
                            ..
                        } => progress(&format!("{said}: its run has answered")),
                        _ => {}
                    },
                    cancel,
                )
                .await;
            let (ran, state, words) = match asked {
                Err(e) => {
                    let why = e.entry().message;
                    (
                        Ran::Outage(why.clone()),
                        LaneState::Outage,
                        format!("Its run could not be made, which is no result either way. {why}"),
                    )
                }
                Ok(Asked {
                    outcome,
                    answer,
                    spent,
                    ..
                }) => {
                    pass.spent.add(spent);
                    match (outcome.ending(), answer) {
                        // The chat model did not write, so what was delivered is the passages
                        // found, quoted (S445): an outage, and no answer to judge the candidate by.
                        (Ending::Delivered, _) if outcome.chat_failed().is_some() => {
                            let why = outcome
                                .chat_failed()
                                .map(|f| f.message.clone())
                                .unwrap_or_default();
                            (
                                Ran::Outage(why.clone()),
                                LaneState::Outage,
                                format!(
                                    "Its run was not written, which is no result either way. {why}"
                                ),
                            )
                        }
                        (Ending::Delivered, Some(answer)) => {
                            let ran = Ran::Answered(output_of(&answer));
                            let words = format!("Its run answered: {}", answer.verdict);
                            answers.push((editor, answer));
                            (ran, LaneState::Answered, words)
                        }
                        (Ending::Stopped, _) if cancel.is_cancelled() => {
                            return Ok((ImproveEnding::Stopped, stopped));
                        }
                        (Ending::Failed, _) => (
                            Ran::Outage(outcome.words()),
                            LaneState::Outage,
                            format!(
                                "Its run did not answer, which is no result either way. {}",
                                outcome.words()
                            ),
                        ),
                        (_, _) => (
                            Ran::NoOutput(outcome.words()),
                            LaneState::NoOutput,
                            format!("Its run gave no output. {}", outcome.words()),
                        ),
                    }
                }
            };
            let probed = match &ran {
                Ran::Answered(_) => {
                    crate::work_graph::review_trail(store, &probe.run, &first.question)
                        .map_err(work_error)?
                }
                _ => None,
            };
            entries.push(Entrant {
                who,
                trajectory: match (&probed, answers.last()) {
                    (Some(t), Some((_, a))) => Trajectory::of(t, &claims_of(a)),
                    _ => Trajectory::of(trail, &[]),
                },
                ran,
            });
            pass.lanes[i].state = state;
            pass.lanes[i].words = words;
            write_pass(store, pass)?;
            if budget.reached(&pass.spent).is_some() {
                return Ok((ImproveEnding::OverBudget, over_budget(&budget)));
            }
        }
        // A Stop pressed since the last candidate's run was handed over, as during the check after its
        // delivery, is honoured before anything is chosen, a call to choose or none.
        if cancel.is_cancelled() {
            return Ok((ImproveEnding::Stopped, stopped));
        }

        // 3. Select, blind: the first answer always in the pool, shuffled by the first run's id.
        let pool = cc_learning::blind_pool(&entries, run);
        pass.pool = Some(pool.clone());
        let candidates_left = pool.labelled.iter().filter(|l| l.who != Who::Base).count();
        let (who, refused) = match candidates_left {
            // The first answer alone: nothing to choose between, and no call is made.
            0 => (Who::Base, None),
            _ => {
                let said = format!("Choosing blind among {} answers", pool.labelled.len());
                stage(store, pass, progress, &said)?;
                let prompt = cc_learning::selector_prompt(&first.question, &pool, &entries);
                let called = self
                    .structured(
                        project,
                        model,
                        cc_models::ChatPurpose::ImproveSelect,
                        cc_learning::SELECTOR,
                        prompt,
                        cc_learning::choice_schema(),
                        cancel,
                    )
                    .await;
                let Some(called) = called else {
                    return Ok((ImproveEnding::Stopped, stopped));
                };
                let judged = called.and_then(|(reply, meter)| {
                    pass.spent.add(meter);
                    cc_learning::judge_choice(&reply, &pool, &entries)
                });
                match judged {
                    Ok(chosen) => {
                        pass.reasons = chosen.reasons;
                        (chosen.who, None)
                    }
                    // A choice that does not stand keeps the first answer.
                    Err(why) => (Who::Base, Some(why)),
                }
            }
        };
        Ok(match (who, refused) {
            // A candidate is chosen only by the selector, blind, and only with the first answer in
            // the pool beside it.
            (Who::Candidate(editor), _) => {
                pass.chosen = Some(editor);
                (
                    ImproveEnding::Chosen,
                    format!(
                        "The answer made on {}'s candidate was chosen, blind, with the first answer in the pool. It is shown beside the first, which stands as it was given.",
                        editor.words()
                    ),
                )
            }
            (Who::Base, Some(why)) => (
                ImproveEnding::KeptFirst,
                format!(
                    "The selector's choice was refused ({}), so the first result stands.",
                    why.trim_end_matches('.')
                ),
            ),
            (Who::Base, None) if candidates_left == 0 => (
                ImproveEnding::KeptFirst,
                "No candidate's answer was left to choose from, so the first result stands.".into(),
            ),
            (Who::Base, None) => (
                ImproveEnding::KeptFirst,
                "The first answer was chosen, blind, over the candidates: the harness as it is did best, and the first result stands.".into(),
            ),
        })
    }

    /// The chosen output of a pass, as an answer to show beside the first; none when the first stands.
    pub fn improved_answer(
        &self,
        project: &ProjectEntry,
        pass: &Improved,
    ) -> Result<Option<AnswerReport>> {
        match pass.chosen_run() {
            Some(run) => self.answer_by_run(project, run),
            None => Ok(None),
        }
    }

    /// One structured call of the pass to `model`, with no tools: the reply and what it cost, a
    /// failure in the person's words, or none when `cancel` stopped it. A prompt longer than the model
    /// reads is not cut to fit: the call is not made, and says so. Its purpose names the call in the
    /// trace (S398).
    #[allow(clippy::too_many_arguments)]
    async fn structured(
        &self,
        project: &ProjectEntry,
        model: &crate::work::Routed,
        purpose: cc_models::ChatPurpose,
        system: &str,
        prompt: String,
        schema: Value,
        cancel: &Cancel,
    ) -> Called {
        let asked = system.chars().count() + prompt.chars().count();
        let room = cc_core::Limits::prompt_chars_for(model.num_ctx());
        if asked > usize::try_from(room).unwrap_or(usize::MAX) {
            return Some(Err(format!(
                "The run's steps are longer than {} reads with room for its reply.",
                model.model
            )));
        }
        let req = ChatRequest {
            purpose,
            model: model.model.clone(),
            system: Some(system.to_string()),
            messages: vec![ChatMessage::user(prompt)],
            format: Some(schema.clone()),
            think: false,
            num_ctx: model.num_ctx(),
            max_reply: None,
        };
        let client = model.client.clone().for_project(Some(project.id.clone()));
        Some(match cancel.until(client.chat_json(&req, &schema)).await? {
            Err(e) => Err(e.entry().message),
            Ok(reply) => {
                let usage = &reply.reply.usage;
                Ok((
                    reply.value,
                    Meter {
                        calls: 1,
                        tokens: u64::from(usage.tokens_in) + u64::from(usage.tokens_out),
                        millis: usage.total_ms,
                        cached: u32::from(usage.cached),
                        cached_tokens: match usage.cached {
                            true => u64::from(usage.tokens_in) + u64::from(usage.tokens_out),
                            false => 0,
                        },
                    },
                ))
            }
        })
    }
}
