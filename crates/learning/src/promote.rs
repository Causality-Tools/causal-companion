//! Where a win goes next (S102; Learning.md, Where a win goes): the person's level, in closed form,
//! once measured.
//!
//! - **The closed form.** Only typed fields travel above a project ([`ClosedForm`]): the kind of task,
//!   then the walk to start it from, one tool call a step, each argument bound from the plan or a
//!   number. It is read from a win's `recipes/<kind>.md` in a closed grammar ([`ClosedForm::parse`]):
//!   the tools are the app's own, and no value but a whole number is ever written out, so no path or
//!   sentence of a project can be carried. Everything else a win changed, a skill, a tool's words, a
//!   role, stays in its project.
//! - **The lint.** The grammar is the guard and the lint the backstop ([`leaked`]): an argument's
//!   name, what it is bound from and a number written out are the only words not drawn from a closed
//!   list, and a form carrying a contributing project's node id or label in them, a thing named by a
//!   number among them, is refused.
//! - **The rule.** A form is promoted once it won blind selection in at least three runs across at
//!   least two projects, each with no unsupported claim, no recall lost against the base and its pass
//!   under the ceiling ([`judge_wins`]). A project marked Private is never read for its wins: that is
//!   the caller's to hold, who knows which projects those are.
//! - **The record.** The person's file keeps each promotion with which projects and runs it rests on
//!   ([`Promotions`]), and nowhere else. A promoted form is rendered into the learned layer a run
//!   assembles ([`Promotions::layer`]). The first unsupported claim in a later run that worked by it
//!   reverts it, with the run and why; a reverted form is never promoted again.

use crate::{LearningError, Result};
use cc_core::{Layer, TaskKind, Tree, kind_key};
use cc_store::{PersonStore, ProjectStore, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The tables this crate owns in the person's file. Append a step; never edit one.
pub const PERSON_MIGRATIONS: cc_store::Migrations = (
    "learning",
    &[
        "CREATE TABLE promotion (
            id INTEGER PRIMARY KEY,
            key TEXT NOT NULL CHECK (length(key) = 16),
            kind TEXT NOT NULL CHECK (length(trim(kind)) > 0),
            form TEXT NOT NULL CHECK (json_valid(form)),
            h0 TEXT NOT NULL CHECK (length(h0) = 64),
            wins TEXT NOT NULL CHECK (json_valid(wins) AND json_array_length(wins) > 0),
            state TEXT NOT NULL CHECK (state IN ('promoted', 'reverted', 'withdrawn', 'replaced')),
            why TEXT,
            harm_project TEXT,
            harm_run TEXT,
            at TEXT NOT NULL DEFAULT (datetime('now')),
            ended_at TEXT
        );
        CREATE UNIQUE INDEX promotion_kind ON promotion(kind, h0) WHERE state = 'promoted';",
        // The user profile (S104).
        crate::profile::TABLES,
        // The person's choices of the harness's settings (S105).
        crate::settings::TABLE,
        // The ledger of each change to them (S105).
        crate::ledger::PERSON_LEDGER,
    ],
);

/// The most steps a closed form's walk may have (`assumption`).
pub const STEPS_CAP: usize = 12;

/// What an argument of a step is given: a value bound from the plan, by its name, or a number. Never
/// a value written out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bound {
    /// `{name}`: bound from the plan when the walk is taken.
    Plan(String),
    Number(u32),
}

/// One argument of a step: its name, and what it is given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Arg {
    pub name: String,
    pub value: Bound,
}

/// One step of a walk: a tool the app carries, and its arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Call {
    pub tool: String,
    pub args: Vec<Arg>,
}

/// What travels above a project: the kind of task, then the walk to start it from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedForm {
    /// The kind of task, by its key: one of the core's.
    pub kind: String,
    /// The walk, in order. Never empty.
    pub steps: Vec<Call>,
}

fn is_word(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn is_kind(kind: &str) -> bool {
    [
        TaskKind::Answer,
        TaskKind::Research,
        TaskKind::Draft,
        TaskKind::General,
        TaskKind::Change,
    ]
    .into_iter()
    .any(|k| kind_key(k) == kind)
}

impl ClosedForm {
    /// Reads a walk recipe in its closed grammar: one step a line, `- tool(name: {bound}, depth: 2)`,
    /// the tool one of `tools`, each argument bound from the plan in braces or a whole number. Refused,
    /// each reason in words: a kind that is none of the core's, no step or more than [`STEPS_CAP`], a
    /// line that is no step, a tool the app does not carry, and any argument given a value written out.
    pub fn parse(
        kind: &str,
        text: &str,
        tools: &[&str],
    ) -> std::result::Result<ClosedForm, Vec<String>> {
        let mut refusals = Vec::new();
        if !is_kind(kind) {
            refusals.push(format!("{kind} is no kind of task"));
        }
        let mut steps = Vec::new();
        for (i, line) in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .enumerate()
        {
            match step_of(line, tools) {
                Ok(step) => steps.push(step),
                Err(why) => refusals.push(format!("line {}: {why}", i + 1)),
            }
        }
        if steps.is_empty() && refusals.is_empty() {
            refusals.push("it has no step".to_string());
        }
        if steps.len() > STEPS_CAP {
            refusals.push(format!(
                "it has {} steps, over the {STEPS_CAP} a walk may have",
                steps.len()
            ));
        }
        match refusals.is_empty() {
            true => Ok(ClosedForm {
                kind: kind.to_string(),
                steps,
            }),
            false => Err(refusals),
        }
    }

    /// The walk as its recipe is written, one step a line: what the learned layer holds, and what
    /// reading it back gives the same form from.
    pub fn render(&self) -> String {
        self.steps
            .iter()
            .map(|s| {
                let args: Vec<String> = s
                    .args
                    .iter()
                    .map(|a| match &a.value {
                        Bound::Plan(name) => format!("{}: {{{name}}}", a.name),
                        Bound::Number(n) => format!("{}: {n}", a.name),
                    })
                    .collect();
                format!("- {}({})\n", s.tool, args.join(", "))
            })
            .collect()
    }

    /// The path of the harness tree the form is rendered at.
    pub fn path(&self) -> String {
        format!("recipes/{}.md", self.kind)
    }

    /// The form's identity: the same kind and walk give the same key, whichever project they won in.
    pub fn key(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.kind.as_bytes());
        h.update([0]);
        h.update(self.render().as_bytes());
        hex::encode(h.finalize())[..16].to_string()
    }

    /// The form in a sentence: "an answer task starts from resolve, then neighbourhood".
    pub fn words(&self) -> String {
        let tools: Vec<&str> = self.steps.iter().map(|s| s.tool.as_str()).collect();
        let article = match self.kind.starts_with(['a', 'e', 'i', 'o', 'u']) {
            true => "an",
            false => "a",
        };
        format!(
            "{article} {} task starts from {}",
            self.kind,
            tools.join(", then ")
        )
    }

    /// The words of the form that come from no closed list: each argument's name and what it is given,
    /// the name it is bound from or the number written out, a line each. A number is one of them: a
    /// project may know a thing by a year or a reference number. The kind and the tools are the
    /// grammar's own.
    pub fn open_words(&self) -> String {
        self.steps
            .iter()
            .flat_map(|s| &s.args)
            .flat_map(|a| {
                let given = match &a.value {
                    Bound::Plan(name) => name.clone(),
                    Bound::Number(n) => n.to_string(),
                };
                [a.name.clone(), given]
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn step_of(line: &str, tools: &[&str]) -> std::result::Result<Call, String> {
    let no_step = || format!("\"{line}\" is no step: a step is written - tool(name: {{bound}})");
    let call = line.strip_prefix('-').map(str::trim).ok_or_else(no_step)?;
    let (tool, rest) = call.split_once('(').ok_or_else(no_step)?;
    let inner = rest.trim_end().strip_suffix(')').ok_or_else(no_step)?;
    let tool = tool.trim();
    if !tools.contains(&tool) {
        return Err(format!("{tool} is no tool the app carries"));
    }
    let mut args = Vec::new();
    for arg in inner.split(',').map(str::trim).filter(|a| !a.is_empty()) {
        let (name, value) = arg
            .split_once(':')
            .map(|(n, v)| (n.trim(), v.trim()))
            .ok_or_else(|| format!("the argument \"{arg}\" has no name"))?;
        if !is_word(name) {
            return Err(format!("\"{name}\" is no argument's name"));
        }
        let bound = value
            .strip_prefix('{')
            .and_then(|v| v.strip_suffix('}'))
            .map(str::trim);
        let value = match bound {
            Some(from) if is_word(from) => Bound::Plan(from.to_string()),
            Some(from) => return Err(format!("\"{from}\" is no name to bind {name} from")),
            None => match value.parse::<u32>() {
                Ok(n) if value.chars().all(|c| c.is_ascii_digit()) => Bound::Number(n),
                _ => {
                    return Err(format!(
                        "{name} is given a value written out; it is bound from the plan, as {{{name}}}, or a whole number"
                    ));
                }
            },
        };
        args.push(Arg {
            name: name.to_string(),
            value,
        });
    }
    Ok(Call {
        tool: tool.to_string(),
        args,
    })
}

/// The closed forms an edit carries: each walk recipe it sets that reads in the closed grammar, in
/// path order. Whatever else it changes, and a recipe that does not read, stays in its project.
pub fn closed_forms(edit: &cc_core::Edit, tools: &[&str]) -> Vec<ClosedForm> {
    edit.changes
        .iter()
        .filter_map(|(path, text)| {
            let kind = path.strip_prefix("recipes/")?.strip_suffix(".md")?;
            ClosedForm::parse(kind, text.as_deref()?, tools).ok()
        })
        .collect()
}

/// The lint (the backstop behind the grammar): the names of the things in a project's map that the
/// form's open words carry, by id or by label, each once. Any is a refusal. The names are the
/// project's own and are for the caller's eyes alone: they are never written above the project.
pub fn leaked(form: &ClosedForm, store: &ProjectStore) -> Result<Vec<String>> {
    let map = |e: cc_graph::GraphError| LearningError::Unreadable(e.to_string());
    let graph = cc_graph::Graph::new(store).map_err(map)?;
    let mut names: Vec<String> = graph
        .carried_by(&form.open_words(), 20)
        .map_err(map)?
        .into_iter()
        .map(|n| n.name)
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

/// How many wins a promotion needs, and across how many projects: the defaults of the harness's
/// settings (`assumption`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub wins: usize,
    pub projects: usize,
}

impl Default for Rule {
    fn default() -> Self {
        Rule {
            wins: 3,
            projects: 2,
        }
    }
}

/// One win behind a form: the project it was adopted in, as which version, from which run, and what
/// was measured of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contribution {
    pub project: String,
    pub version: u32,
    /// The run of the first answer, which the pass started from.
    pub run: String,
    /// How many claims of the chosen output its sources do not support.
    pub unsupported: usize,
    /// Whether the chosen output lost a source behind the first answer's supported claims.
    pub lost_recall: bool,
    /// Whether the pass ended under its ceiling.
    pub within_ceiling: bool,
}

impl Contribution {
    /// Whether it counts: no unsupported claim, no recall lost, under the ceiling.
    pub fn clean(&self) -> bool {
        self.unsupported == 0 && !self.lost_recall && self.within_ceiling
    }
}

/// Where a form stands against the rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It is promoted, on these wins: the ones that count, a run once.
    Promote(Vec<Contribution>),
    /// Not yet: how many wins count, across how many projects.
    NotYet { wins: usize, projects: usize },
}

/// Judges a form's wins against the rule. A win counts only when it is clean, and a run counts once.
pub fn judge_wins(wins: &[Contribution], rule: &Rule) -> Standing {
    let mut counted: Vec<Contribution> = Vec::new();
    for w in wins.iter().filter(|w| w.clean()) {
        if !counted
            .iter()
            .any(|c| c.project == w.project && c.run == w.run)
        {
            counted.push(w.clone());
        }
    }
    let projects: std::collections::BTreeSet<&str> =
        counted.iter().map(|c| c.project.as_str()).collect();
    let projects = projects.len();
    match counted.len() >= rule.wins && projects >= rule.projects {
        true => Standing::Promote(counted),
        false => Standing::NotYet {
            wins: counted.len(),
            projects,
        },
    }
}

/// Where a promotion stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PromotionState {
    /// In the person's learned layer: runs on its module base work by it.
    Promoted,
    /// A later run that worked by it had an unsupported claim: out of the layer, and never promoted
    /// again.
    Reverted,
    /// A win it rested on no longer stands (its project is Private now or deleted, or the person went
    /// back from it), and too few are left: out of the layer until it is measured again.
    Withdrawn,
    /// A later promotion for the same kind of task took its place.
    Replaced,
}

impl PromotionState {
    const ALL: [PromotionState; 4] = [
        PromotionState::Promoted,
        PromotionState::Reverted,
        PromotionState::Withdrawn,
        PromotionState::Replaced,
    ];

    /// The state as the table keeps it.
    pub fn key(self) -> &'static str {
        match self {
            PromotionState::Promoted => "promoted",
            PromotionState::Reverted => "reverted",
            PromotionState::Withdrawn => "withdrawn",
            PromotionState::Replaced => "replaced",
        }
    }
}

/// The run that showed harm: the project it was in, and its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Harm {
    pub project: String,
    pub run: String,
}

/// One promotion, as the person's file keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Promotion {
    pub id: i64,
    pub form: ClosedForm,
    /// The hash of the module base its wins were measured on: it steers runs on that base alone.
    pub h0: String,
    /// The wins it rests on: which projects, which runs. Kept here and nowhere else.
    pub wins: Vec<Contribution>,
    pub state: PromotionState,
    /// Why it is no longer promoted, in words; none while it is.
    pub why: Option<String>,
    /// The run that showed harm, when it reverted itself.
    pub harm: Option<Harm>,
    pub at: String,
    pub ended_at: Option<String>,
}

/// The person's promotions, over their own file.
pub struct Promotions<'p> {
    person: &'p PersonStore,
}

const COLS: &str = "id, form, h0, wins, state, why, harm_project, harm_run, at, ended_at";

impl<'p> Promotions<'p> {
    /// The promotions in the person's file. Runs this crate's migrations there.
    pub fn new(person: &'p PersonStore) -> Result<Self> {
        person.migrate(PERSON_MIGRATIONS)?;
        Ok(Self { person })
    }

    /// Every promotion, the newest first, those reverted among them.
    pub fn all(&self) -> Result<Vec<Promotion>> {
        self.list("1 = 1", &[])
    }

    /// Those promoted now.
    pub fn promoted(&self) -> Result<Vec<Promotion>> {
        self.list("state = 'promoted'", &[])
    }

    fn list(&self, state: &str, params: &[cc_store::Val]) -> Result<Vec<Promotion>> {
        self.person
            .db()
            .rows(
                &format!("SELECT {COLS} FROM promotion WHERE {state} ORDER BY id DESC"),
                params,
            )?
            .iter()
            .map(promotion_from)
            .collect()
    }

    /// Whether this form on this module base reverted itself once: it is never promoted again.
    pub fn was_reverted(&self, form: &ClosedForm, h0: &str) -> Result<bool> {
        Ok(!self
            .list(
                "state = 'reverted' AND key = ? AND h0 = ?",
                &[form.key().into(), h0.into()],
            )?
            .is_empty())
    }

    /// The learned layer a run on the module base `h0` assembles: each promoted form measured on that
    /// base, rendered at its recipe's path. Empty when nothing is promoted on this base: a form
    /// measured on another project's base was never this one's, so the run assembles nothing of it
    /// and has nothing to say of it.
    pub fn layer(&self, h0: &str) -> Result<Layer> {
        self.layer_of(h0, |_| true)
    }

    /// [`Promotions::layer`] of the promoted forms a project takes (S105): those `takes` says yes
    /// to, as the harness's settings hold for the project the run is in.
    pub fn layer_of(&self, h0: &str, takes: impl Fn(&Promotion) -> bool) -> Result<Layer> {
        let tree: Tree = self
            .promoted()?
            .iter()
            .filter(|p| p.h0 == h0 && takes(p))
            .map(|p| (p.form.path(), p.form.render()))
            .collect();
        Ok(match tree.is_empty() {
            true => Layer::default(),
            false => Layer {
                tree,
                base: Some(h0.to_string()),
            },
        })
    }

    /// Promotes a form on the wins it rests on. One promoted before for the same kind of task on the
    /// same base is replaced by it, saying so.
    pub fn promote(&self, form: &ClosedForm, h0: &str, wins: &[Contribution]) -> Result<Promotion> {
        let unreadable = |e: serde_json::Error| LearningError::Unreadable(e.to_string());
        let json = serde_json::to_string(form).map_err(unreadable)?;
        let rests_on = serde_json::to_string(wins).map_err(unreadable)?;
        let id = self.person.db().tx(|tx| -> Result<i64> {
            tx.exec(
                "UPDATE promotion SET state = 'replaced', ended_at = datetime('now'),
                    why = 'A later win for the same kind of task took its place.'
                 WHERE state = 'promoted' AND kind = ? AND h0 = ?",
                &[form.kind.as_str().into(), h0.into()],
            )?;
            tx.exec(
                "INSERT INTO promotion (key, kind, form, h0, wins, state)
                 VALUES (?, ?, ?, ?, ?, 'promoted')",
                &[
                    form.key().into(),
                    form.kind.as_str().into(),
                    json.as_str().into(),
                    h0.into(),
                    rests_on.as_str().into(),
                ],
            )?;
            Ok(tx
                .rows("SELECT last_insert_rowid()", &[])?
                .first()
                .map(|r| r.int(0))
                .transpose()?
                .unwrap_or(0))
        })?;
        self.by_id(id)
    }

    /// The wins a promotion rests on, written again: as when a win it rested on no longer stands and
    /// enough others still do, or when more have been measured since.
    pub fn rest_on(&self, id: i64, wins: &[Contribution]) -> Result<Promotion> {
        let rests_on =
            serde_json::to_string(wins).map_err(|e| LearningError::Unreadable(e.to_string()))?;
        self.person.db().exec(
            "UPDATE promotion SET wins = ? WHERE id = ? AND state = 'promoted'",
            &[rests_on.into(), id.into()],
        )?;
        self.by_id(id)
    }

    /// Reverts a promoted form on harm: out of the learned layer from the next run, with why and the
    /// run that showed it. One that is not promoted is not changed.
    pub fn revert(&self, id: i64, why: &str, harm: &Harm) -> Result<Promotion> {
        self.end(
            id,
            PromotionState::Reverted,
            why,
            Some(harm.project.as_str()),
            Some(harm.run.as_str()),
        )
    }

    /// Withdraws a promoted form whose wins no longer hold it up, with why.
    pub fn withdraw(&self, id: i64, why: &str) -> Result<Promotion> {
        self.end(id, PromotionState::Withdrawn, why, None, None)
    }

    fn end(
        &self,
        id: i64,
        state: PromotionState,
        why: &str,
        project: Option<&str>,
        run: Option<&str>,
    ) -> Result<Promotion> {
        let changed = self.person.db().exec(
            "UPDATE promotion SET state = ?, why = ?, harm_project = ?, harm_run = ?,
                ended_at = datetime('now')
             WHERE id = ? AND state = 'promoted'",
            &[
                state.key().into(),
                why.into(),
                project.into(),
                run.into(),
                id.into(),
            ],
        )?;
        match changed {
            0 => Err(LearningError::NotPromoted(id)),
            _ => self.by_id(id),
        }
    }

    fn by_id(&self, id: i64) -> Result<Promotion> {
        self.list("id = ?", &[id.into()])?
            .into_iter()
            .next()
            .ok_or(LearningError::NotPromoted(id))
    }
}

fn promotion_from(r: &Row) -> Result<Promotion> {
    let unreadable = |e: serde_json::Error| LearningError::Unreadable(e.to_string());
    let state = r.text(4)?;
    Ok(Promotion {
        id: r.int(0)?,
        form: serde_json::from_str(r.text(1)?).map_err(unreadable)?,
        h0: r.text(2)?.to_string(),
        wins: serde_json::from_str(r.text(3)?).map_err(unreadable)?,
        state: PromotionState::ALL
            .into_iter()
            .find(|s| s.key() == state)
            .ok_or_else(|| {
                LearningError::Unreadable(format!("the state {state} is none it knows"))
            })?,
        why: r.opt_text(5)?.map(str::to_string),
        harm: match (r.opt_text(6)?, r.opt_text(7)?) {
            (Some(project), Some(run)) => Some(Harm {
                project: project.to_string(),
                run: run.to_string(),
            }),
            _ => None,
        },
        at: r.text(8)?.to_string(),
        ended_at: r.opt_text(9)?.map(str::to_string),
    })
}

#[cfg(test)]
mod tests;
