//! Where a win goes (S102; Asking.md, Learning, Where a win goes): the project at once, the person's level
//! once measured, and back out on harm.
//!
//! - **Adoption.** A candidate an improve pass chose blind is adopted for its project as the next
//!   version of the project's adopted layer, with its evidence and the hash of the harness it extends
//!   ([`App::adopt_chosen`]). It is adopted only as it won: the layer with its edit must assemble to
//!   the very harness the candidate ran on, or nothing is adopted and the pass says why. The next run
//!   assembles the layer ([`App::harness_of`]) and records its hash. **Go back** restores the version
//!   before ([`App::go_back`]).
//! - **Promotion.** After each adoption the wins of the person's projects are counted
//!   ([`App::promote_wins`]). A project marked Private is never opened for it. A win travels only as
//!   its closed form, the walk recipe of its edit for the kind of task it was measured on, and is
//!   promoted to the person's learned layer after at least three clean wins across at least two
//!   projects, unless its open words carry a contributing project's node id or label. One form is
//!   shared for a kind of task on a module base: of those that meet the rule, the newest win's.
//! - **Revert.** The first unsupported claim in a later run that worked by a promoted form reverts it
//!   ([`App::revert_on_harm`]), with why and the run, which Memory says.
//! - **A win that no longer stands** leaves what is shared at once: its project marked Private
//!   ([`stop_contributing`]) or deleted, or the person gone back from it. A promotion that rested on
//!   it rests on the wins left, or is withdrawn, saying why; every count holds it to the same.

use crate::improve::{Improved, confirmed_output_of, output_of};
use crate::{AnswerReport, App, AppError, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_core::{Assembled, Layer, TaskKind, Tree, kind_key};
use cc_learning::{
    Adopted, ClosedForm, Contribution, Harm, NewVersion, Promotion, PromotionMode, Promotions,
    Standing, Version, WentBack, Who, Win,
};
use cc_store::{PersonStore, ProjectEntry, ProjectStore};

/// The kind of task every question the app asks is: what a win is measured on, and what a promoted
/// form must be for before a run is said to have worked by it.
pub(crate) const ASKED: TaskKind = TaskKind::Answer;

/// The tools a closed form's walk may call: the app's own read tools, which ask nothing and reach
/// nothing outside the project.
const WALK_TOOLS: [&str; 8] = cc_tools::READ_TOOLS;

fn work_error(e: impl Catalogued) -> AppError {
    AppError::Work(e.entry())
}

/// What counting the wins came to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Promoting {
    /// The forms promoted just now.
    pub promoted: Vec<Promotion>,
    /// The forms withdrawn just now: the wins that still stand are too few to share them.
    pub withdrawn: Vec<Promotion>,
    /// Each form that met the rule and was refused, in words that name nothing of a project.
    pub refused: Vec<String>,
    /// The projects that could not be read just now, by id: they contributed nothing this time.
    pub unread: Vec<String>,
    /// Each form that met the rule and was held because promotion is not automatic in the person's
    /// settings (S105), in words.
    pub held: Vec<String>,
}

/// A project's adopted harness, every version, the newest first (S102): what Memory lists.
pub fn harness_versions_in(store: &ProjectStore) -> Result<Vec<Version>> {
    Adopted::new(store)
        .and_then(|a| a.versions())
        .map_err(work_error)
}

/// The person's promotions, the newest first, those reverted among them (S102): what Memory lists.
pub fn promotions_in(person: &PersonStore) -> Result<Vec<Promotion>> {
    Promotions::new(person)
        .and_then(|p| p.all())
        .map_err(work_error)
}

/// Why a promotion is withdrawn when its project is marked Private.
const NOW_PRIVATE: &str = "A project it was measured in is now marked Private, which contributes nothing, and the wins left are too few to share it.";
/// Why, when a project it rested on is deleted.
const DELETED: &str =
    "A project it was measured in was deleted, and the wins left are too few to share it.";
/// Why, when the person went back from a win it rested on.
const GONE_BACK: &str =
    "A win it was measured on was gone back from, and the wins left are too few to share it.";
/// Why, when a count finds its wins no longer standing.
const NO_LONGER_STANDS: &str =
    "A win it was measured on no longer stands, and the wins left are too few to share it.";
/// Why, when every win it rested on stands and the person's settings now ask for more (S105).
const RULE_TIGHTENED: &str =
    "Your settings now ask for more wins, or wins across more projects, than it rests on.";

/// Takes the wins that are `gone` out of what is shared (S102): each promotion that rested on one
/// rests on the wins left, when they still meet the rule, and is withdrawn otherwise, saying `why`.
/// Gives the promotions withdrawn. It reads the person's file alone, never a project.
pub(crate) fn without(
    person: &PersonStore,
    why: &str,
    gone: impl Fn(&Contribution) -> bool,
) -> Result<Vec<Promotion>> {
    let promotions = Promotions::new(person).map_err(work_error)?;
    // The wins a promotion needs, as the person's settings have them now (S105).
    let rule = crate::harness_settings_in(person)?.rule;
    let mut withdrawn = Vec::new();
    for p in promotions.promoted().map_err(work_error)? {
        if !p.wins.iter().any(&gone) {
            continue;
        }
        let left: Vec<Contribution> = p.wins.iter().filter(|w| !gone(w)).cloned().collect();
        match cc_learning::judge_wins(&left, &rule) {
            Standing::Promote(wins) => {
                promotions.rest_on(p.id, &wins).map_err(work_error)?;
            }
            Standing::NotYet { .. } => {
                withdrawn.push(promotions.withdraw(p.id, why).map_err(work_error)?);
            }
        }
    }
    Ok(withdrawn)
}

/// A project marked Private contributes nothing, from the moment it is marked (S102): each promotion
/// that rested on one of its wins rests on the wins left, when they still meet the rule, and is
/// withdrawn otherwise, saying why. Gives the promotions withdrawn.
pub fn stop_contributing(person: &PersonStore, project: &str) -> Result<Vec<Promotion>> {
    without(person, NOW_PRIVATE, |w| w.project == project)
}

/// A deleted project's wins hold nothing up (S102): what was shared on them rests on the wins left,
/// or is withdrawn, and the record of what stands names the project and its runs no more.
pub(crate) fn project_deleted(person: &PersonStore, project: &str) -> Result<Vec<Promotion>> {
    without(person, DELETED, |w| w.project == project)
}

/// A form's wins on one module base, gathered across the projects that contribute.
struct Tally {
    form: ClosedForm,
    h0: String,
    wins: Vec<Contribution>,
    /// When the newest of its clean wins was adopted, as its project's file wrote it.
    newest: String,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}

impl App {
    /// The harness a run in this project works by (S030, S102): the pinned core, the base of its
    /// switched-on modules, what the person's projects promoted for that base, and what this project
    /// adopted, the more specific winning except over the pinned core.
    pub fn harness_of(&self, store: &ProjectStore) -> Result<Assembled> {
        let h0 = self.modules().base_in(store)?;
        let learned = self.learned_layer(store, &h0.hash())?;
        let adopted = Adopted::new(store)
            .and_then(|a| a.layer())
            .map_err(work_error)?;
        crate::modules::assembled(&h0, &learned, &adopted)
    }

    /// The learned layer a run in this project assembles on the module base `h0` (S102, S105): each
    /// form promoted on that base that the project takes. It takes one only while promotion is
    /// automatic for it, and the form rests on as many wins, across as many projects, as the
    /// project's settings ask: the person's, or the project's own where they are tighter.
    fn learned_layer(&self, store: &ProjectStore, h0: &str) -> Result<Layer> {
        let settings = self.settings_of(store)?;
        Promotions::new(&self.person)
            .and_then(|p| p.layer_of(h0, |p| App::takes(&settings, &p.wins)))
            .map_err(work_error)
    }

    /// Adopts the candidate a pass chose for its project, and counts the person's wins again. Gives
    /// what came of it in a sentence or two, for the pass to keep: the version it now is and what Go
    /// back restores, or why it was not adopted, the project's harness then being as it was.
    pub(crate) fn adopt_chosen(
        &self,
        store: &ProjectStore,
        pass: &Improved,
        first: &AnswerReport,
        base: &Assembled,
    ) -> String {
        let version = match self.adopt_in(store, pass, first, base) {
            Ok(version) => version,
            Err(e) => {
                return format!(
                    "It was not adopted for this project: {} The project's harness is as it was.",
                    e.entry().message.trim()
                );
            }
        };
        let back = match version.previous {
            Some(n) => format!("version {n}"),
            None => "the harness this project inherits".to_string(),
        };
        let mut words = format!(
            "It was adopted for this project as version {} of its harness, which its next question runs on. Go back, in Memory, restores {back}.",
            version.number
        );
        match self.promote_wins() {
            Ok(promoting) => {
                for p in &promoting.promoted {
                    words.push_str(&format!(
                        " How {} is now shared with your other projects, measured in {} across {}.",
                        p.form.words(),
                        plural(p.wins.len(), "win", "wins"),
                        plural(projects_of(&p.wins), "project", "projects")
                    ));
                }
                for p in &promoting.withdrawn {
                    words.push_str(&format!(
                        " How {} is no longer shared with your other projects. {}",
                        p.form.words(),
                        p.why.as_deref().unwrap_or_default()
                    ));
                }
                for said in promoting.refused.iter().chain(&promoting.held) {
                    words.push(' ');
                    words.push_str(said);
                }
            }
            Err(e) => words.push_str(&format!(
                " Whether it is now shared with your other projects could not be worked out. {}",
                e.entry().message.trim()
            )),
        }
        words
    }

    fn adopt_in(
        &self,
        store: &ProjectStore,
        pass: &Improved,
        first: &AnswerReport,
        base: &Assembled,
    ) -> Result<Version> {
        let not_adopted = |why: &str| {
            AppError::Work(Entry::new(
                "app/not-adopted",
                why.to_string(),
                "The first result stands. Tick the box on a later question to try again.",
            ))
        };
        let lane = pass
            .chosen
            .and_then(|editor| pass.lanes.iter().find(|l| l.editor == editor))
            .ok_or_else(|| not_adopted("The pass chose no candidate."))?;
        let (Some(harness), Some(chosen_run)) = (lane.harness.clone(), lane.run.clone()) else {
            return Err(not_adopted("The chosen candidate's run was not kept."));
        };
        let chosen = crate::work::answer_in(store, &chosen_run)?
            .ok_or_else(|| not_adopted("The chosen candidate's answer was not kept."))?;
        let adopted = Adopted::new(store).map_err(work_error)?;
        let h0 = self.modules().base_in(store)?;
        let h0_hash = h0.hash();
        // The layer the candidate was built over: the project's own, unless it sits on another module
        // base, when the run left it out and the candidate was built without it.
        let under = match adopted.layer().map_err(work_error)? {
            layer if layer.base.as_deref() == Some(h0_hash.as_str()) => layer.tree,
            _ => Tree::default(),
        };
        let layer = cc_learning::layer_with(&under, &lane.edit);
        // Adopted only as it won: with this layer the project's harness must be the very one the
        // candidate's run worked by. A layer cannot take away what the project inherits, and what it
        // inherits may have changed while the pass ran.
        let learned = self.learned_layer(store, &h0_hash)?;
        let with = crate::modules::assembled(
            &h0,
            &learned,
            &Layer {
                tree: layer.clone(),
                base: Some(h0_hash.clone()),
            },
        )?;
        if with.hash != harness {
            return Err(not_adopted(
                "The project's adopted harness cannot hold this change as it won: it takes away something the project inherits, or what the project inherits changed while the pass ran.",
            ));
        }
        let pool = pass.pool.as_ref();
        let chosen_output = output_of(&chosen);
        let evidence = Win {
            run: pass.run.clone(),
            chosen_run,
            editor: lane.editor,
            kind: kind_key(ASKED).to_string(),
            seed: pool.map(|p| p.seed.clone()).unwrap_or_default(),
            label: pool
                .and_then(|p| {
                    p.labelled
                        .iter()
                        .find(|l| l.who == Who::Candidate(lane.editor))
                })
                .map(|l| l.label.clone())
                .unwrap_or_default(),
            pool: pool.map_or(0, |p| p.labelled.len()),
            reasons: pass.reasons.clone(),
            because: lane.because.clone(),
            unsupported: cc_learning::unsupported_in(&chosen_output),
            // An open claim keeps no source (S456): its check was not finished.
            lost: cc_learning::lost_sources(
                &confirmed_output_of(first),
                &confirmed_output_of(&chosen),
            ),
            within_ceiling: pass.budget.reached(&pass.spent).is_none(),
        };
        adopted
            .adopt(&NewVersion {
                edit: lane.edit.clone(),
                layer,
                harness,
                extends: base.hash.clone(),
                h0: h0_hash,
                evidence,
            })
            .map_err(work_error)
    }

    /// The project's adopted harness, every version, the newest first.
    pub fn harness_versions(&self, project: &ProjectEntry) -> Result<Vec<Version>> {
        harness_versions_in(&self.open_project(&project.id)?)
    }

    /// Go back (S102): the project's current adopted version is set aside and the one before it is
    /// the project's again; with none before it, the project runs on what it inherits, which is what
    /// the person's projects still share. The win gone back from counts for nothing above the
    /// project from here on: a promotion that rested on it rests on the wins left, or is withdrawn.
    pub fn go_back(&self, project: &ProjectEntry) -> Result<WentBack> {
        let back = {
            let store = self.open_project(&project.id)?;
            Adopted::new(&store)
                .and_then(|a| a.go_back())
                .map_err(work_error)?
        };
        without(&self.person, GONE_BACK, |w| {
            w.project == project.id && w.version == back.from.number
        })?;
        Ok(back)
    }

    /// The person's promotions, the newest first, those reverted among them.
    pub fn promotions(&self) -> Result<Vec<Promotion>> {
        promotions_in(&self.person)
    }

    /// The wins that stand in the person's projects, gathered by closed form and module base, and
    /// the projects that could not be read just now, by id. A project marked Private is never opened;
    /// a win gone back from is not among them.
    fn tallies(&self) -> Result<(Vec<Tally>, Vec<String>)> {
        let (mut tallies, mut unread): (Vec<Tally>, Vec<String>) = (Vec::new(), Vec::new());
        for project in self.person.projects()?.into_iter().filter(|p| !p.private) {
            let standing = self
                .open_project(&project.id)
                .map(|store| Adopted::new(&store).and_then(|a| a.standing()));
            let Ok(Ok(standing)) = standing else {
                unread.push(project.id);
                continue;
            };
            // In the order adopted: a run counted once is counted by its first win.
            for v in standing.iter().rev() {
                for form in cc_learning::closed_forms(&v.edit, &WALK_TOOLS) {
                    if form.kind != v.evidence.kind {
                        continue;
                    }
                    let win = Contribution {
                        project: project.id.clone(),
                        version: v.number,
                        run: v.evidence.run.clone(),
                        unsupported: v.evidence.unsupported,
                        lost_recall: !v.evidence.lost.is_empty(),
                        within_ceiling: v.evidence.within_ceiling,
                    };
                    let at = match win.clean() {
                        true => v.at.clone(),
                        false => String::new(),
                    };
                    match tallies.iter_mut().find(|t| t.form == form && t.h0 == v.h0) {
                        Some(t) => {
                            t.newest = std::mem::take(&mut t.newest).max(at);
                            t.wins.push(win);
                        }
                        None => tallies.push(Tally {
                            form,
                            h0: v.h0.clone(),
                            wins: vec![win],
                            newest: at,
                        }),
                    }
                }
            }
        }
        Ok((tallies, unread))
    }

    /// Counts the wins of the person's projects (S102): what is shared is held to the wins that
    /// stand now, and each closed form that meets the rule, at least three clean wins across at least
    /// two projects on one module base, is promoted.
    ///
    /// - A project marked Private is never opened: it contributes nothing, closed form included.
    /// - A win travels only as the walk recipe its edit set for the kind of task it was measured on,
    ///   read in the closed grammar; a win gone back from counts for nothing.
    /// - A promotion rests on the wins that stand now, or is withdrawn when they are too few: a win
    ///   gone back from, or a project since deleted or marked Private, holds nothing up. A project
    ///   that cannot be read just now keeps what the record says of it.
    /// - One form is shared for a kind of task on a module base: of those that meet the rule, the one
    ///   whose clean win is the newest. It takes the place of the one shared before, and that one
    ///   comes back only by a newer win of its own, so two forms never swap places count after count.
    /// - A form whose open words carry a node id or label of any project it was measured in is
    ///   refused, and so is one whose projects cannot all be read for that check.
    /// - A form that reverted itself once is never promoted again.
    pub fn promote_wins(&self) -> Result<Promoting> {
        let promotions = Promotions::new(&self.person).map_err(work_error)?;
        // The person's settings as they are now (S105): the wins a promotion needs and across how
        // many projects, and whether a win that meets them is promoted at all.
        let settings = self.harness_settings()?;
        let rule = settings.rule;
        let (tallies, unread) = self.tallies()?;
        let mut promoting = Promoting {
            unread,
            ..Promoting::default()
        };
        for p in promotions.promoted().map_err(work_error)? {
            let mut wins: Vec<Contribution> = tallies
                .iter()
                .find(|t| t.form == p.form && t.h0 == p.h0)
                .map(|t| t.wins.clone())
                .unwrap_or_default();
            wins.extend(
                p.wins
                    .iter()
                    .filter(|w| promoting.unread.contains(&w.project))
                    .cloned(),
            );
            match cc_learning::judge_wins(&wins, &rule) {
                Standing::Promote(wins) if wins == p.wins => {}
                Standing::Promote(wins) => {
                    promotions.rest_on(p.id, &wins).map_err(work_error)?;
                }
                Standing::NotYet { .. } => {
                    // Every win it rested on stands: it is the rule that asks for more now.
                    let why = match p.wins.iter().all(|w| wins.contains(w)) {
                        true => RULE_TIGHTENED,
                        false => NO_LONGER_STANDS,
                    };
                    promoting
                        .withdrawn
                        .push(promotions.withdraw(p.id, why).map_err(work_error)?);
                }
            }
        }
        let shared = promotions.promoted().map_err(work_error)?;
        let is_shared = |t: &Tally| shared.iter().any(|p| p.form == t.form && p.h0 == t.h0);
        let mut contenders: Vec<(&Tally, Vec<Contribution>)> = Vec::new();
        for t in &tallies {
            if promotions
                .was_reverted(&t.form, &t.h0)
                .map_err(work_error)?
            {
                continue;
            }
            if let Standing::Promote(wins) = cc_learning::judge_wins(&t.wins, &rule) {
                contenders.push((t, wins));
            }
        }
        // The newest win's form first. Two as new as each other: the one shared now stays, then the
        // one with more wins, then by key, so the same wins always give the same form.
        contenders.sort_by(|(a, a_wins), (b, b_wins)| {
            b.newest
                .cmp(&a.newest)
                .then_with(|| is_shared(b).cmp(&is_shared(a)))
                .then_with(|| b_wins.len().cmp(&a_wins.len()))
                .then_with(|| a.form.key().cmp(&b.form.key()))
        });
        // The kinds of task, each on its module base, whose shared form is settled for this count.
        let mut settled: Vec<(&str, &str)> = Vec::new();
        for (t, wins) in &contenders {
            let place = (t.form.kind.as_str(), t.h0.as_str());
            if settled.contains(&place) {
                continue;
            }
            // With a project unread the count is not whole: what is shared for the place stays.
            let held = shared
                .iter()
                .any(|p| p.form.kind == t.form.kind && p.h0 == t.h0);
            if is_shared(t) || (held && !promoting.unread.is_empty()) {
                settled.push(place);
                continue;
            }
            // Promotion is automatic only while the person's settings say so (S105): asked first
            // or off, a win that meets the rule is held, and says so.
            if settings.promotion != PromotionMode::Automatic {
                promoting.held.push(format!(
                    "A win meets your rule and was not shared with your other projects: how {}. Promotion to your level is {} in Settings.",
                    t.form.words(),
                    match settings.promotion {
                        PromotionMode::AskFirst => "set to ask you first, which is not built yet",
                        _ => "off",
                    }
                ));
                settled.push(place);
                continue;
            }
            if self.carries_a_name(&t.form, wins) {
                promoting.refused.push(format!(
                    "A win was not shared with your other projects: how {} carries the name of something in a project it was measured in, or a project could not be read to check.",
                    t.form.words()
                ));
                continue;
            }
            promoting.promoted.push(
                promotions
                    .promote(&t.form, &t.h0, wins)
                    .map_err(work_error)?,
            );
            settled.push(place);
        }
        Ok(promoting)
    }

    /// Whether a form's open words carry a node id or label of any project behind these wins. A
    /// project that cannot be read for the check counts as carrying one: nothing unchecked travels.
    fn carries_a_name(&self, form: &ClosedForm, wins: &[Contribution]) -> bool {
        let projects: std::collections::BTreeSet<&str> =
            wins.iter().map(|w| w.project.as_str()).collect();
        projects.into_iter().any(|id| {
            let leaked = self
                .open_project(id)
                .map_err(|e| e.entry().message)
                .and_then(|store| cc_learning::leaked(form, &store).map_err(|e| e.to_string()));
            !matches!(leaked, Ok(names) if names.is_empty())
        })
    }

    /// The first unsupported claim in a later run reverts a promoted win (S102). The run worked by a
    /// promoted form when the form is for the kind of task it was and the harness it ran on carries
    /// the form as promoted; then an answer with a claim its sources do not support, marked by the
    /// check or citing nothing the run was shown, reverts it, with why and the run. Gives what was
    /// reverted.
    pub(crate) fn revert_on_harm(
        &self,
        project: &ProjectEntry,
        worked_by: &Assembled,
        answer: &AnswerReport,
    ) -> Result<Vec<Promotion>> {
        let unsupported =
            answer.unsupported + answer.claims.iter().filter(|c| c.support.is_some()).count();
        if unsupported == 0 {
            return Ok(Vec::new());
        }
        let promotions = Promotions::new(&self.person).map_err(work_error)?;
        let mut reverted = Vec::new();
        for p in promotions.promoted().map_err(work_error)? {
            let worked_by_it = p.form.kind == kind_key(ASKED)
                && worked_by.tree.get(&p.form.path()) == Some(p.form.render().as_str());
            if !worked_by_it {
                continue;
            }
            let why = format!(
                "A later answer that worked by it had {} its sources do not support.",
                plural(unsupported, "claim", "claims")
            );
            let harm = Harm {
                project: project.id.clone(),
                run: answer.run.clone(),
            };
            reverted.push(promotions.revert(p.id, &why, &harm).map_err(work_error)?);
        }
        Ok(reverted)
    }
}

/// Across how many projects these wins were measured.
pub fn projects_of(wins: &[Contribution]) -> usize {
    wins.iter()
        .map(|w| w.project.as_str())
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}
