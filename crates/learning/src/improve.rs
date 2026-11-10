//! The improve pass's pure parts (S101; Learning.md, Loop B): what a pass would cost and may spend, what
//! an editor is shown and what its proposal comes to, the blind pool, and the selector's choice checked.
//!
//! - **The cost.** A pass is estimated from the first run's own meter, a run for each candidate, and
//!   has a budget of its own, the run's budget times [`BUDGET_TIMES`]. An estimate over it is refused
//!   before anything is asked, and no editor can raise it: the budget is the caller's, outside the tree.
//! - **The editors.** Two, each scoped to its half of the harness tree ([`Editor`]). Each is shown the
//!   first run's trajectory ([`Trajectory`]): the question, the steps it took and the claims it gave.
//!   Never a score: the type has no field for a verdict, a count of what stood or a measure, so none can
//!   be handed to it. A proposal is checked with no model ([`judge_proposal`]): within its editor's
//!   paths, every edit traced to a step the run took, and through the tree's validator.
//! - **The pool.** The outputs are anonymised and shuffled by a recorded seed ([`blind_pool`]). One
//!   with an unsupported claim, or no output, is out; the first run's output stays in, so the current
//!   harness can win; a candidate that drops a source behind one of the first's supported claims, without
//!   a caveat naming it, is out.
//! - **The choice.** The selector answers with a label and reasons, each citing steps by label and
//!   number; a reason citing no step that exists is refused ([`judge_choice`]).
//!
//! Nothing here does I/O or asks a model: the composition root makes the calls and runs the candidates.

use crate::review::{Step, Trail};
use cc_core::{Author, Budget, Edit, Meter, Tree, apply_edit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// The editors' system prompt: what an editor is, before its own brief.
pub const EDITOR: &str = include_str!("../prompts/editor.md");
/// The selector's system prompt.
pub const SELECTOR: &str = include_str!("../prompts/selector.md");

/// How many candidates a pass runs: one for each editor.
pub const CANDIDATES: u32 = 2;
/// A pass's budget is the run's budget times this (Learning.md, The harness's settings; the default).
pub const BUDGET_TIMES: u32 = 4;
/// The most paths one proposal may change.
pub const EDITS_CAP: usize = 4;

/// One of the two editors, each scoped to its half of the harness tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Editor {
    /// How a task is gone about: planning, reading, walks, citing, the budget.
    Procedure,
    /// What someone who knows this kind of work knows, in the module's words.
    Practice,
}

impl Editor {
    /// Both editors, in the order they propose.
    pub const BOTH: [Editor; 2] = [Editor::Procedure, Editor::Practice];

    /// Its name as a key: in a run's id, a record and a schema's name.
    pub fn key(self) -> &'static str {
        match self {
            Editor::Procedure => "procedure",
            Editor::Practice => "practice",
        }
    }

    /// Its name in a sentence: "the procedure editor".
    pub fn words(self) -> &'static str {
        match self {
            Editor::Procedure => "the procedure editor",
            Editor::Practice => "the practice editor",
        }
    }

    /// The paths of the harness tree it may change, as the surface spec writes them.
    pub fn paths(self) -> &'static [&'static str] {
        match self {
            Editor::Procedure => &[
                "approach.md",
                "checks.md",
                "agents/<role>.md",
                "recipes/<kind>.md",
                "hooks.md",
            ],
            Editor::Practice => &["tools.md", "skills/<kind>/SKILL.md"],
        }
    }

    /// Whether `path` is one this editor may change.
    pub fn may_change(self, path: &str) -> bool {
        self.paths().iter().any(|pattern| matches(pattern, path))
    }

    /// What it is asked to improve, and what is the other editor's.
    fn brief(self) -> &'static str {
        match self {
            Editor::Procedure => {
                "You are the procedure editor. You improve how a task is gone about, and nothing else: \
                 planning, reading, walks, citing and the use of the budget. What someone who knows this \
                 kind of work knows is the other editor's."
            }
            Editor::Practice => {
                "You are the practice editor. You improve what the harness knows of this kind of work, \
                 in the words of the modules switched on: which tool answers which kind of question, and \
                 a skill for a kind of task. How a task is gone about is the other editor's."
            }
        }
    }

    /// The system prompt of this editor's call.
    pub fn system(self) -> String {
        format!("{}\n\n{}", self.brief(), EDITOR.trim())
    }
}

/// Whether `path` fits `pattern`, segment by segment; a `<name>` in a segment takes any text there.
fn matches(pattern: &str, path: &str) -> bool {
    let (want, got): (Vec<&str>, Vec<&str>) =
        (pattern.split('/').collect(), path.split('/').collect());
    want.len() == got.len()
        && want.iter().zip(&got).all(|(w, g)| match w.split_once('<') {
            None => w == g,
            Some((before, rest)) => {
                let after = rest.split_once('>').map_or("", |(_, a)| a);
                g.len() > before.len() + after.len() && g.starts_with(before) && g.ends_with(after)
            }
        })
}

/// A pass's own budget: the run's budget times [`BUDGET_TIMES`]. It is the caller's to set, so nothing
/// an editor proposes can raise it.
pub fn pass_budget(run: Budget) -> Budget {
    Budget {
        calls: run.calls.saturating_mul(BUDGET_TIMES),
        tokens: run.tokens.saturating_mul(u64::from(BUDGET_TIMES)),
        millis: run.millis.saturating_mul(u64::from(BUDGET_TIMES)),
    }
}

/// What a pass is expected to cost, from the first run's meter: a run like it for each candidate. Calls
/// the first run was answered from the cache are counted at what they spent when made.
pub fn estimate(first: &Meter) -> Meter {
    Meter {
        calls: first.calls.saturating_mul(CANDIDATES),
        tokens: first.tokens.saturating_mul(u64::from(CANDIDATES)),
        millis: first.millis.saturating_mul(u64::from(CANDIDATES)),
        cached: 0,
        cached_tokens: 0,
    }
}

/// Whether `cost` is more than `budget` allows, on any of its three ceilings.
pub fn over(cost: &Meter, budget: &Budget) -> bool {
    cost.calls > budget.calls || cost.tokens > budget.tokens || cost.millis > budget.millis
}

/// A count with thousands separated: "1,474".
fn thousands(n: u64) -> String {
    crate::lesson::thousands(usize::try_from(n).unwrap_or(usize::MAX))
}

/// A time in words, to the minute once it is one: "under a minute", "about 1 minute", "about 12 minutes".
fn minutes(millis: u64) -> String {
    match (millis + 30_000) / 60_000 {
        0 => "under a minute".to_string(),
        1 => "about 1 minute".to_string(),
        n => format!("about {} minutes", thousands(n)),
    }
}

fn calls(n: u32) -> String {
    match n {
        1 => "1 model call".to_string(),
        n => format!("{} model calls", thousands(u64::from(n))),
    }
}

/// A meter in words: "12 model calls, 48,000 tokens and about 3 minutes".
pub fn cost_words(cost: &Meter) -> String {
    format!(
        "{}, {} tokens and {}",
        calls(cost.calls),
        thousands(cost.tokens),
        minutes(cost.millis)
    )
}

/// A budget in words: "160 model calls, 1,600,000 tokens or about 120 minutes".
pub fn budget_words(budget: &Budget) -> String {
    format!(
        "{}, {} tokens or {}",
        calls(budget.calls),
        thousands(budget.tokens),
        minutes(budget.millis)
    )
}

/// The tip beside the box: what a pass would cost, from the meter of the answer it would start from,
/// and where it stops; that it would not start, when the estimate is over its budget; or, with no
/// answer's meter to go by, only where it stops.
pub fn estimate_words(first: Option<&Meter>, budget: &Budget) -> String {
    let stops = format!(
        "The pass has its own budget and stops at {}.",
        budget_words(budget)
    );
    match first {
        None => format!(
            "The cost is estimated from the answer's own meter once it is given: about twice what the answer cost. {stops}"
        ),
        Some(first) => {
            let cost = estimate(first);
            match over(&cost, budget) {
                false => format!(
                    "About {} more: twice what the last answer cost ({}), a run for each of {CANDIDATES} candidates. {stops}",
                    cost_words(&cost),
                    cost_words(first)
                ),
                true => format!(
                    "It would cost about {}, twice what the last answer cost, which is over the pass's budget of {}, so it would not start.",
                    cost_words(&cost),
                    budget_words(budget)
                ),
            }
        }
    }
}

/// A run as an editor reads it: the question, each step it took by number, and the claims it gave.
///
/// It holds no score: no verdict, no count of what stood, no measure against a key. It is built only
/// from a run's steps and its claims' words ([`Trajectory::of`]), so nothing else can be passed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Trajectory {
    pub question: String,
    /// Each step's line, numbered from 1 in the order taken: what it was, the lookup it made with what
    /// that showed, and why.
    pub steps: Vec<String>,
    /// The claims the run gave, in its words.
    pub claims: Vec<String>,
}

impl Trajectory {
    /// The trajectory of a run from its trail and the claims it gave. The trail's sentence of how the
    /// run went, its verdict, is left out, and so is each step's row id: a step is cited by its number.
    pub fn of(trail: &Trail, claims: &[String]) -> Trajectory {
        Trajectory {
            question: trail.question.trim().to_string(),
            steps: trail.steps.iter().map(Step::shows).collect(),
            claims: claims.iter().map(|c| c.trim().to_string()).collect(),
        }
    }

    /// Its steps and claims as a prompt lists them, each step led by `prefix` and its number.
    fn listed(&self, prefix: &str) -> String {
        let steps: Vec<String> = self
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| format!("{prefix}{} {s}", i + 1))
            .collect();
        let claims: Vec<String> = self.claims.iter().map(|c| format!("- {c}")).collect();
        format!(
            "{}\n\nWhat it answered:\n{}",
            match steps.is_empty() {
                true => "(no step was kept)".to_string(),
                false => steps.join("\n"),
            },
            match claims.is_empty() {
                true => "(nothing)".to_string(),
                false => claims.join("\n"),
            }
        )
    }
}

/// What an editor is asked: the paths it may change with their text now, the question and the steps the
/// run took, and, the second time, why its first proposal was refused.
pub fn editor_prompt(
    editor: Editor,
    tree: &Tree,
    trajectory: &Trajectory,
    refusals: &[String],
) -> String {
    let paths: Vec<String> = editor.paths().iter().map(|p| format!("- {p}")).collect();
    let files: Vec<String> = tree
        .files()
        .iter()
        .filter(|(path, _)| editor.may_change(path))
        .map(|(path, text)| format!("--- {path}\n{text}"))
        .collect();
    let mut prompt = format!(
        "The paths you may change:\n{}\n\nTheir text now:\n{}\n\nThe question: \"{}\"\n\n\
         The steps it took (cite them by number, such as S3):\n{}",
        paths.join("\n"),
        match files.is_empty() {
            true => "(none of them holds any text yet)".to_string(),
            false => files.join("\n\n"),
        },
        trajectory.question,
        trajectory.listed("S"),
    );
    if !refusals.is_empty() {
        let listed: Vec<String> = refusals.iter().map(|r| format!("- {r}")).collect();
        prompt.push_str(&format!(
            "\n\nYour last proposal was refused:\n{}\nPropose again within the rules, or propose nothing.",
            listed.join("\n")
        ));
    }
    prompt
}

/// The shape an editor answers in: the paths it changes, each with its whole new text or none to remove
/// it, and what in the trajectory each change answers.
pub fn proposal_schema() -> Value {
    json!({
        "type": "object",
        "required": ["edits", "because"],
        "additionalProperties": false,
        "properties": {
            "edits": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["path"],
                    "additionalProperties": false,
                    "properties": {
                        "path": {"type": "string"},
                        "text": {"type": ["string", "null"]}
                    }
                }
            },
            "because": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["step", "note"],
                    "additionalProperties": false,
                    "properties": {
                        "step": {"type": "string"},
                        "note": {"type": "string"}
                    }
                }
            }
        }
    })
}

/// The moment in the trajectory a change answers: a step by its number, and what it showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Because {
    pub step: String,
    pub note: String,
}

/// A candidate harness: an editor's edit, validated, with the tree it gives and that tree's hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub edit: Edit,
    pub tree: Tree,
    pub hash: String,
    pub because: Vec<Because>,
}

/// What an editor's answer came to, once checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proposed {
    /// It proposed nothing, or nothing that changes the tree: the inherited harness stands.
    Nothing,
    /// An edit that passed every check.
    Candidate(Box<Candidate>),
    /// It was refused, each reason in words that go back to the editor once.
    Refused(Vec<String>),
}

/// The number a citation of a step names: `S3`, `s3` or `3`. None when it names no step.
fn step_number(cited: &str, prefix: &str) -> Option<usize> {
    let cited = cited.trim();
    let digits = match cited.get(..prefix.len()) {
        Some(p) if p.eq_ignore_ascii_case(prefix) => &cited[prefix.len()..],
        _ => cited,
    };
    digits.parse().ok().filter(|n| *n > 0)
}

/// Checks an editor's answer against the tree it edits and the trajectory it was shown, with no model.
/// It is refused when it does not answer in its form, changes more than [`EDITS_CAP`] paths or a path
/// that is not its editor's, gives no step for its changes or one the run did not take, or when the
/// tree's validator refuses it, in the validator's words. Nothing refused is half-applied.
pub fn judge_proposal(
    editor: Editor,
    reply: &Value,
    tree: &Tree,
    trajectory: &Trajectory,
) -> Proposed {
    let Some(edits) = reply.get("edits").and_then(Value::as_array) else {
        return Proposed::Refused(vec!["the proposal did not answer in its form".into()]);
    };
    if edits.is_empty() {
        return Proposed::Nothing;
    }
    let mut refusals = Vec::new();
    if edits.len() > EDITS_CAP {
        refusals.push(format!(
            "it changes {} paths, and a proposal changes at most {EDITS_CAP}",
            edits.len()
        ));
    }
    let mut edit = Edit::new();
    for e in edits {
        let Some(path) = e.get("path").and_then(Value::as_str).map(str::trim) else {
            refusals.push("a change names no path".into());
            continue;
        };
        if !editor.may_change(path) {
            refusals.push(format!(
                "{path} is not a path {} may change",
                editor.words()
            ));
            continue;
        }
        edit = match e.get("text").and_then(Value::as_str) {
            Some(text) => edit.set(path, text),
            None => edit.remove(path),
        };
    }
    let because: Vec<Because> = reply
        .get("because")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|b| serde_json::from_value(b.clone()).ok())
        .collect();
    if because.is_empty() {
        refusals.push(
            "it traces its changes to no step; every change answers a moment in the trajectory"
                .into(),
        );
    }
    let not_taken: Vec<&str> = because
        .iter()
        .filter(|b| step_number(&b.step, "S").is_none_or(|n| n > trajectory.steps.len()))
        .map(|b| b.step.as_str())
        .collect();
    if !not_taken.is_empty() {
        refusals.push(format!(
            "it cites {}, which this run did not take",
            not_taken.join(", ")
        ));
    }
    if !refusals.is_empty() {
        return Proposed::Refused(refusals);
    }
    match apply_edit(tree, &edit, Author::Editor) {
        Err(refused) => Proposed::Refused(refused.into_iter().map(|r| r.words).collect()),
        Ok(applied) if applied.hash == tree.hash() => Proposed::Nothing,
        Ok(applied) => Proposed::Candidate(Box::new(Candidate {
            edit,
            tree: applied.tree,
            hash: applied.hash,
            because,
        })),
    }
}

/// Whose output: the first run's, on the current harness, or a candidate's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// The first run, on the harness the project runs on now.
    Base,
    /// The run on the harness this editor proposed.
    Candidate(Editor),
}

impl Who {
    /// In a sentence: "the first answer", "the procedure editor's candidate".
    pub fn words(self) -> String {
        match self {
            Who::Base => "the first answer".to_string(),
            Who::Candidate(e) => format!("{}'s candidate", e.words()),
        }
    }
}

/// A source a claim cites: what it is known by, and its name as a caveat would write it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
}

/// One claim of an output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub text: String,
    pub sources: Vec<Source>,
    /// Whether it stood: its sources were shown to the run, and no check marked it as not backed.
    pub supported: bool,
}

/// What a run gave: its claims, its caveats, and how many claims cited nothing the run was shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    pub claims: Vec<Claim>,
    pub caveats: Vec<String>,
    pub unsupported: usize,
}

impl Output {
    /// The sources behind its supported claims.
    fn behind(&self) -> BTreeSet<&Source> {
        self.claims
            .iter()
            .filter(|c| c.supported)
            .flat_map(|c| &c.sources)
            .collect()
    }

    /// Whether any claim is unsupported.
    fn has_unsupported(&self) -> bool {
        self.unsupported > 0 || self.claims.iter().any(|c| !c.supported)
    }
}

/// How one harness's run of the task went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    /// It gave an output.
    Answered(Output),
    /// Its editor proposed no change that stands, so there was nothing to run.
    NoEdit,
    /// It ran and gave no output, with why in words: stopped, over its budget, in need of an approval.
    NoOutput(String),
    /// The model or its host did not answer. An outage is no result: nothing is concluded from it.
    Outage(String),
}

/// One harness in a pass: whose it is, how its run went, and the trajectory the selector reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entrant {
    pub who: Who,
    pub ran: Ran,
    pub trajectory: Trajectory,
}

/// An output in the pool, by the label the selector knows it by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Labelled {
    pub label: String,
    pub who: Who,
}

/// An output left out of the pool before the selector saw it, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Out {
    pub who: Who,
    pub why: String,
}

/// The pool the selector chooses from: the outputs in the running, labelled A, B, C in shuffled order,
/// those left out with why, and the seed the order came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pool {
    pub seed: String,
    pub labelled: Vec<Labelled>,
    pub out: Vec<Out>,
}

impl Pool {
    /// Whose output a label names.
    pub fn who(&self, label: &str) -> Option<Who> {
        self.labelled
            .iter()
            .find(|l| l.label.eq_ignore_ascii_case(label.trim()))
            .map(|l| l.who)
    }
}

/// `items` in an order fixed by `seed`: the same seed gives the same order, and the seed is recorded.
pub fn shuffled<T>(mut items: Vec<T>, seed: &str) -> Vec<T> {
    // Each draw is the SHA-256 of the seed and the draw's number: no clock and no randomness.
    let draw = |i: usize| {
        let mut h = Sha256::new();
        h.update(seed.as_bytes());
        h.update((i as u64).to_be_bytes());
        let d = h.finalize();
        u64::from_be_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
    };
    for i in (1..items.len()).rev() {
        let j = usize::try_from(draw(i) % (i as u64 + 1)).unwrap_or(0);
        items.swap(i, j);
    }
    items
}

/// The pool for a pass's entries (Learning.md, Loop B, Select). An entry with no output is out, and so
/// is one with an unsupported claim or no claim at all, the first run's included. The first run's
/// output is otherwise in the pool, so the current harness can win. A candidate that drops a source
/// behind one of the first run's supported claims is out unless one of its caveats names that source:
/// saying less is never the safe answer. What is left is shuffled by `seed` and labelled.
pub fn blind_pool(entries: &[Entrant], seed: &str) -> Pool {
    let base = entries.iter().find_map(|e| match (&e.who, &e.ran) {
        (Who::Base, Ran::Answered(o)) => Some(o),
        _ => None,
    });
    let behind = base.map(Output::behind).unwrap_or_default();
    let mut out = Vec::new();
    let mut within = Vec::new();
    for e in entries {
        let why = match &e.ran {
            Ran::NoEdit => {
                Some("its editor proposed no change, so there was nothing to run".into())
            }
            Ran::NoOutput(why) => Some(format!("it gave no output: {why}")),
            Ran::Outage(why) => Some(format!(
                "its run did not answer, which is no result either way: {why}"
            )),
            Ran::Answered(o) if o.claims.is_empty() => Some("it gave no claim".into()),
            Ran::Answered(o) if o.has_unsupported() => {
                Some("it holds a claim its sources do not support".into())
            }
            Ran::Answered(o) if e.who != Who::Base => {
                let kept = o.behind();
                let said = o.caveats.join("\n").to_lowercase();
                let dropped: Vec<&str> = behind
                    .iter()
                    .filter(|s| !kept.contains(*s))
                    .filter(|s| s.name.trim().is_empty() || !said.contains(&s.name.to_lowercase()))
                    .map(|s| s.name.as_str())
                    .collect();
                (!dropped.is_empty()).then(|| {
                    format!(
                        "it drops {} behind the first answer's supported claims without saying why",
                        dropped.join(", ")
                    )
                })
            }
            Ran::Answered(_) => None,
        };
        match why {
            Some(why) => out.push(Out { who: e.who, why }),
            None => within.push(e.who),
        }
    }
    // Sorted first, so the order rests on the seed alone and never on the order the runs were made in.
    within.sort();
    let labelled = shuffled(within, seed)
        .into_iter()
        .zip('A'..='Z')
        .map(|(who, label)| Labelled {
            label: label.to_string(),
            who,
        })
        .collect();
    Pool {
        seed: seed.to_string(),
        labelled,
        out,
    }
}

/// What the selector is asked: the question, then each output in the pool under its label, with the
/// steps behind it numbered by that label. Nothing says which is the current harness's: no run's id, no
/// row's id, no editor's name.
pub fn selector_prompt(question: &str, pool: &Pool, entries: &[Entrant]) -> String {
    let shown: Vec<String> = pool
        .labelled
        .iter()
        .filter_map(|l| {
            let e = entries.iter().find(|e| e.who == l.who)?;
            Some(format!(
                "=== Answer {}\nThe steps it took:\n{}",
                l.label,
                e.trajectory.listed(&format!("{}:", l.label))
            ))
        })
        .collect();
    format!(
        "The question: \"{}\"\n\n{}\n\nChoose one answer by its label.",
        question.trim(),
        shown.join("\n\n")
    )
}

/// The shape the selector answers in: a label, and reasons each citing steps by label and number.
pub fn choice_schema() -> Value {
    json!({
        "type": "object",
        "required": ["choice", "reasons"],
        "additionalProperties": false,
        "properties": {
            "choice": {"type": "string"},
            "reasons": {
                "type": "array",
                "items": {
                    "type": "object",
                    "required": ["text", "steps"],
                    "additionalProperties": false,
                    "properties": {
                        "text": {"type": "string"},
                        "steps": {"type": "array", "items": {"type": "string"}}
                    }
                }
            }
        }
    })
}

/// One reason for a choice, with the steps it rests on, such as `B:4`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
    pub text: String,
    pub steps: Vec<String>,
}

/// A choice that stood: whose output, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub who: Who,
    pub reasons: Vec<Reason>,
}

/// Checks the selector's answer with no model: its label must be one in the pool, and it must give at
/// least one reason, every reason citing a step that exists by label and number. Refused, in words,
/// otherwise; the caller then keeps the first output.
pub fn judge_choice(reply: &Value, pool: &Pool, entries: &[Entrant]) -> Result<Chosen, String> {
    let label = reply
        .get("choice")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let Some(who) = pool.who(label) else {
        return Err(format!("\"{label}\" is not an answer in the pool"));
    };
    let reasons: Vec<Reason> = reply
        .get("reasons")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| serde_json::from_value(r.clone()).ok())
        .collect();
    if reasons.is_empty() {
        return Err("it gave no reason".into());
    }
    // How many steps each label's output took.
    let taken: BTreeMap<String, usize> = pool
        .labelled
        .iter()
        .map(|l| {
            let steps = entries
                .iter()
                .find(|e| e.who == l.who)
                .map_or(0, |e| e.trajectory.steps.len());
            (l.label.to_uppercase(), steps)
        })
        .collect();
    let exists = |cited: &str| {
        cited.split_once(':').is_some_and(|(label, n)| {
            let steps = taken
                .get(&label.trim().to_uppercase())
                .copied()
                .unwrap_or(0);
            step_number(n, "S").is_some_and(|n| n <= steps)
        })
    };
    let uncited = reasons
        .iter()
        .filter(|r| r.steps.is_empty() || !r.steps.iter().all(|s| exists(s)))
        .count();
    match uncited {
        0 => Ok(Chosen { who, reasons }),
        1 => Err("1 of its reasons cites no step that exists".into()),
        n => Err(format!("{n} of its reasons cite no step that exists")),
    }
}

#[cfg(test)]
mod tests;
