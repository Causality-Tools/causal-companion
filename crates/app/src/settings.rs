//! The harness's settings (S105; Learning.md, The harness's settings): every gate on what the harness
//! learns and promotes, the person's to set, and a project's to tighten for itself.
//!
//! - **Settings, then Harness** reads and sets the person's own ([`harness_settings_in`],
//!   [`set_harness_setting_in`]), for every project. Each change is a write of the ledger of the
//!   person's file, by the person.
//! - **A project's own values are parked** (S287): a project could tighten a gate for itself
//!   ([`project_harness_in`], [`tighten_harness_in`]), and the window no longer offers it. The code
//!   is kept, and a run reads a project's own values only with the `project-harness` feature, left
//!   off.
//! - **A run reads them once, as it starts** ([`App::settings_of`]): the person's. So a change steers
//!   the next run and never one under way.
//! - **What each gate holds**, here and in the modules it steers:
//!   - *Write lessons*: a review after an answer may write one and a run reads the project's
//!     ([`App::writes_lessons`]). An eval's arm is asked as the arm says, whatever the setting:
//!     its own switch turns lesson writing on, and off in it, its runs read and write none.
//!   - *Quarantine*: off, a lesson learned beside untrusted text is kept out of quarantine, still
//!     saying what its run had in view.
//!   - *The curator's days*: when a lesson goes stale and is archived, before a run reads them.
//!   - *The improve pass's budget*: the run's budget so many times ([`App::improve_budget_of`]).
//!   - *Promotion, its wins and its projects*: the count promotes only while promotion is automatic
//!     and holds what is shared to the rule; a project's run assembles a shared win only while
//!     promotion is automatic for it and the win rests on enough wins across enough projects for it
//!     ([`App::harness_of`]).
//!   - *Revert on harm*: off, an unsupported claim reverts no shared win.
//!   - *System One's gate on each passage, its routing and its triage*: shadow only holds each to
//!     recording, whatever its line; a map whose gate is held reads every passage.
//! - **No setting reaches the pinned core**: none is read by the citation contract, the verifier or
//!   the approval rules, and a test sets each to every value to show they are as they were.

use crate::{App, AppError, Result};
use cc_catalogue::Catalogued;
use cc_learning::{Gate, HarnessSettings, LedgerEntry, PromotionMode, Shadowing, Tightened};
use cc_store::{PersonStore, ProjectEntry, ProjectStore};
use std::collections::BTreeMap;

fn work_error(e: impl Catalogued) -> AppError {
    AppError::Work(e.entry())
}

fn gate_of(key: &str) -> Result<Gate> {
    Gate::of(key.trim())
        .ok_or_else(|| work_error(cc_learning::LearningError::NoSuchSetting(key.to_string())))
}

/// The person's settings of the harness: the defaults, with each choice their file holds.
pub fn harness_settings_in(person: &PersonStore) -> Result<HarnessSettings> {
    HarnessSettings::of(person).map_err(work_error)
}

/// Sets one of the harness's settings for all the person's projects, by its key, and gives them as
/// they now stand. Refused in words, with nothing changed, when the value is none of the setting's.
pub fn set_harness_setting_in(
    person: &PersonStore,
    key: &str,
    value: &str,
) -> Result<HarnessSettings> {
    HarnessSettings::set(person, gate_of(key)?, value).map_err(work_error)?;
    harness_settings_in(person)
}

/// Each change to the person's settings of the harness, the newest first, as their ledger keeps it.
pub fn harness_changes_in(person: &PersonStore) -> Result<Vec<LedgerEntry>> {
    HarnessSettings::changes(person).map_err(work_error)
}

/// The harness's settings as one project has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectHarness {
    /// The person's own, for all their projects.
    pub person: HarnessSettings,
    /// The values the project holds of its own, by gate.
    pub own: BTreeMap<Gate, String>,
    /// Each gate at the tighter of the two: what a run in the project works by only with the
    /// parked `project-harness` feature (S287).
    pub effective: HarnessSettings,
}

/// The harness's settings as a project has them: the person's, its own values, and what its runs
/// work by.
pub fn project_harness_in(person: &PersonStore, store: &ProjectStore) -> Result<ProjectHarness> {
    let person = harness_settings_in(person)?;
    let own = Tightened::new(store)
        .and_then(|t| t.own())
        .map_err(work_error)?;
    Ok(ProjectHarness {
        effective: person.tightened_by(&own),
        person,
        own,
    })
}

/// Sets a project's own value of one of the harness's settings, by its key, or clears it with none,
/// and gives the project's settings as they now stand. A value that would loosen the person's is
/// refused in words, with nothing changed.
pub fn tighten_harness_in(
    person: &PersonStore,
    store: &ProjectStore,
    key: &str,
    value: Option<&str>,
) -> Result<ProjectHarness> {
    let gate = gate_of(key)?;
    let theirs = harness_settings_in(person)?;
    Tightened::new(store)
        .and_then(|t| t.set(&theirs, gate, value))
        .map_err(work_error)?;
    project_harness_in(person, store)
}

/// Whether a promotion resting on `wins` meets the rule these settings ask of it.
pub(crate) fn meets(settings: &HarnessSettings, wins: &[cc_learning::Contribution]) -> bool {
    wins.len() >= settings.rule.wins && crate::projects_of(wins) >= settings.rule.projects
}

/// The levers a run is asked with, as the settings hold them (S105): lesson writing is on when the
/// setting says so, and a System One use set to shadow only records and never acts, whatever its
/// line. An eval's `arm` keeps its own lesson writing, on or off, so its two arms differ as asked.
pub(crate) fn levers_under(
    mut levers: crate::Levers,
    settings: &HarnessSettings,
    arm: bool,
) -> crate::Levers {
    levers.lessons |= settings.lessons && !arm;
    // Held to shadow by the person, a use records and never acts, whichever line it would act on: one
    // drawn from their labels or the provisional one it acts on by default (S361).
    if settings.routing == Shadowing::Only
        && matches!(
            levers.route,
            cc_core::RouteMode::Act { .. } | cc_core::RouteMode::Provisional { .. }
        )
    {
        levers.route = cc_core::RouteMode::Shadow;
    }
    if settings.triage == Shadowing::Only
        && matches!(
            levers.triage,
            cc_core::TriageMode::Mark { .. } | cc_core::TriageMode::Provisional { .. }
        )
    {
        levers.triage = cc_core::TriageMode::Shadow;
    }
    levers
}

impl App {
    /// The harness's settings a run in this project works by (S105), read once as the run starts:
    /// the person's, set once for every project (S287). A project tightens nothing: a value one was
    /// given of its own is kept and not read, unless the parked `project-harness` feature is on,
    /// which reads each gate at the tighter of the person's and the project's own.
    pub fn settings_of(&self, store: &ProjectStore) -> Result<HarnessSettings> {
        if cfg!(feature = "project-harness") {
            Ok(project_harness_in(&self.person, store)?.effective)
        } else {
            harness_settings_in(&self.person)
        }
    }

    /// The person's settings of the harness.
    pub fn harness_settings(&self) -> Result<HarnessSettings> {
        harness_settings_in(&self.person)
    }

    /// Sets one of the harness's settings for all the person's projects.
    pub fn set_harness_setting(&self, key: &str, value: &str) -> Result<HarnessSettings> {
        set_harness_setting_in(&self.person, key, value)
    }

    /// The harness's settings as a project has them.
    pub fn project_harness(&self, project: &ProjectEntry) -> Result<ProjectHarness> {
        project_harness_in(&self.person, &self.open_project(&project.id)?)
    }

    /// Sets a project's own value of one of the harness's settings, or clears it with none.
    pub fn tighten_harness(
        &self,
        project: &ProjectEntry,
        key: &str,
        value: Option<&str>,
    ) -> Result<ProjectHarness> {
        tighten_harness_in(&self.person, &self.open_project(&project.id)?, key, value)
    }

    /// Whether a review may write a lesson for this project's answers, and its runs read its lessons
    /// (S099, S105): when lesson writing was switched on for this app's questions, or the harness's
    /// settings say so for the project and the questions are no eval's arm.
    pub fn writes_lessons(&self, project: &ProjectEntry) -> Result<bool> {
        if self.lessons_on() {
            return Ok(true);
        }
        Ok(!self.is_arm() && self.settings_of(&self.open_project(&project.id)?)?.lessons)
    }

    /// Whether a win shared across the person's projects is one a run in this project works by: only
    /// while promotion is automatic for the project, and the win rests on as many wins, across as
    /// many projects, as the project's settings ask.
    pub(crate) fn takes(settings: &HarnessSettings, wins: &[cc_learning::Contribution]) -> bool {
        settings.promotion == PromotionMode::Automatic && meets(settings, wins)
    }
}
