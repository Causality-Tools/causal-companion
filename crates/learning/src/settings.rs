//! The harness's settings (S105; Learning.md, The harness's settings): every gate on what the harness
//! learns and promotes, the person's to set.
//!
//! - **One typed value each** ([`HarnessSettings`]), by its gate ([`Gate`]), with the defaults of the
//!   Learning page. A value is one of a gate's few choices or a whole number in its range; anything
//!   else is refused in words.
//! - **The person's choice** is kept in the person's file ([`HarnessSettings::set`]) and holds for
//!   every project.
//! - **A project may only tighten** ([`Tightened`]): its own value of a gate is kept in the project's
//!   file, refused when it would loosen what the person chose, and a run takes the tighter of the two
//!   whatever either says later ([`HarnessSettings::tightened_by`]).
//! - **Each change is a write of the ledger** of the file it is kept in, with the person as its author
//!   ([`crate::Ledger`]); a project's is undone on its own like any other write there.
//!
//! Nothing here reads a setting into a run: the composition root reads them once as a run starts. No
//! setting names anything of the pinned core: there is no gate for the citation contract, the
//! verifier or the approval rules.

use crate::ledger::{self, Action, Author, LedgerEntry, Target};
use crate::{Curator, LearningError, Result, Rule};
use cc_store::{PersonStore, ProjectStore};
use std::collections::BTreeMap;

/// The step that adds the settings a file holds (see [`crate::MIGRATIONS`] and
/// [`crate::PERSON_MIGRATIONS`]): a value only where one was chosen.
pub(crate) const TABLE: &str = "CREATE TABLE harness_setting (
    key TEXT PRIMARY KEY CHECK (length(trim(key)) > 0),
    value TEXT NOT NULL
);";

/// One gate of the harness's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Gate {
    /// Promotion to the person's level.
    Promotion,
    /// The wins a promotion needs.
    Wins,
    /// Across how many projects.
    Projects,
    /// Revert a promoted win on the first unsupported claim.
    Revert,
    /// Write lessons.
    Lessons,
    /// Quarantine lessons learned beside untrusted text.
    Quarantine,
    /// The curator: stale after.
    Stale,
    /// The curator: archive after.
    Archive,
    /// The improve pass's budget.
    ImproveBudget,
    /// System One's gate on each chunk at mapping.
    ChunkGate,
    /// System One's routing of a task by its kind.
    Routing,
    /// System One's triage of what tools return.
    Triage,
    /// System One first (S369, ADR 0125): the one coarse setting. Off, no step is given to the
    /// decision model, and every use takes its slower path.
    SystemOneFirst,
}

/// What a gate's value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// One of a few choices, each by its key and in words.
    Choice(&'static [(&'static str, &'static str)]),
    /// A whole number in a range, with its unit for one and for many.
    Number {
        min: u32,
        max: u32,
        unit: (&'static str, &'static str),
    },
}

const ON_OFF: &[(&str, &str)] = &[("on", "On"), ("off", "Off")];
const SHADOWING: &[(&str, &str)] = &[
    ("until_calibrated", "Shadow until calibrated, then acting"),
    ("shadow", "Shadow only"),
];
/// A use that acts at a provisional line fixed in code until one is calibrated (S361, ADR 0125).
const ACTING: &[(&str, &str)] = &[
    ("until_calibrated", "Acting, on a provisional line"),
    ("shadow", "Shadow only"),
];

impl Gate {
    pub const ALL: [Gate; 13] = [
        Gate::Promotion,
        Gate::Wins,
        Gate::Projects,
        Gate::Revert,
        Gate::Lessons,
        Gate::Quarantine,
        Gate::Stale,
        Gate::Archive,
        Gate::ImproveBudget,
        Gate::ChunkGate,
        Gate::Routing,
        Gate::Triage,
        Gate::SystemOneFirst,
    ];

    /// The gate as its file keeps it.
    pub fn key(self) -> &'static str {
        match self {
            Gate::Promotion => "promotion",
            Gate::Wins => "wins",
            Gate::Projects => "projects",
            Gate::Revert => "revert",
            Gate::Lessons => "lessons",
            Gate::Quarantine => "quarantine",
            Gate::Stale => "stale_days",
            Gate::Archive => "archive_days",
            Gate::ImproveBudget => "improve_budget",
            Gate::ChunkGate => "chunk_gate",
            Gate::Routing => "routing",
            Gate::Triage => "triage",
            Gate::SystemOneFirst => "system_one_first",
        }
    }

    /// The gate a key names, if it names one.
    pub fn of(key: &str) -> Option<Gate> {
        Gate::ALL.into_iter().find(|g| g.key() == key)
    }

    /// The gate as Settings names it.
    pub fn label(self) -> &'static str {
        match self {
            Gate::Promotion => "Promotion to my level",
            Gate::Wins => "Wins a promotion needs",
            Gate::Projects => "Projects those wins are measured across",
            Gate::Revert => "Revert a promoted win on the first unsupported claim",
            Gate::Lessons => "Write lessons",
            Gate::Quarantine => "Quarantine lessons learned beside untrusted text",
            Gate::Stale => "Curator: a lesson is stale after",
            Gate::Archive => "Curator: a lesson is archived after",
            Gate::ImproveBudget => "The improve pass's budget",
            Gate::ChunkGate => "System One: the gate on each passage at mapping",
            Gate::Routing => "System One: routing a question by its kind",
            Gate::Triage => "System One: triage of what tools return",
            Gate::SystemOneFirst => "System One first",
        }
    }

    /// What the gate holds, in a sentence or two.
    pub fn note(self) -> &'static str {
        match self {
            Gate::Promotion => {
                "Whether a win measured in your projects is shared with all of them. Ask me first holds a win for your yes; asking is not built yet, so until it is nothing is shared, as with Off."
            }
            Gate::Wins => {
                "How many blind wins, each with no unsupported claim and no lost source, a win needs before it is shared."
            }
            Gate::Projects => {
                "Across how many of your projects those wins must have been measured."
            }
            Gate::Revert => {
                "The first claim its sources do not support, in an answer that worked by a shared win, takes that win back for good."
            }
            Gate::Lessons => {
                "After an answer, a review may write one lesson citing the run's steps, and later runs read the project's lessons. Off until it is measured to help."
            }
            Gate::Quarantine => {
                "A lesson learned while a document, a web page or a tool's output was in view waits for your review in Memory before it steers a run."
            }
            Gate::Stale => {
                "Days with no supported answer planned with it before a lesson is marked stale. A stale lesson still steers."
            }
            Gate::Archive => {
                "Days without use before a lesson is archived and steers no more. A pinned lesson is exempt."
            }
            Gate::ImproveBudget => {
                "What one improve pass may spend, as a multiple of a question's own budget."
            }
            Gate::ChunkGate => {
                "System One reads each passage as a project is mapped and records whether it is worth reading into the map. Once your labels draw its line, a map sets aside the passages under it; Shadow only keeps every passage read."
            }
            Gate::Routing => {
                "System One reads the kind of a task you type with no kind chosen. Sure of it, the run works that way; unsure, the planner chooses. Its line is provisional until it is measured. Shadow only keeps it recording what it would choose."
            }
            Gate::Triage => {
                "System One reads what tools return for instructions addressed to an AI. Text that does is marked and kept whole, and an ask after it says so; a mark allows nothing. Its line is provisional until it is measured. Shadow only keeps it recording what it would flag."
            }
            Gate::SystemOneFirst => {
                "Each bounded decision goes to the decision model before the chat model: what to read first, which things are the same, what a passage states of two things, what to look up. Off, no decision is asked of it: a map reads every passage with the chat model and a question takes its slower paths. Nothing is lost from your sources or the map, and what it decided before stays."
            }
        }
    }

    /// What the gate's value is: its choices, or its range.
    pub fn shape(self) -> Shape {
        match self {
            Gate::Promotion => Shape::Choice(&[
                ("automatic", "Automatic once measured"),
                ("ask_first", "Ask me first"),
                ("off", "Off"),
            ]),
            Gate::Wins => Shape::Number {
                min: 1,
                max: 50,
                unit: ("win", "wins"),
            },
            Gate::Projects => Shape::Number {
                min: 1,
                max: 20,
                unit: ("project", "projects"),
            },
            Gate::Revert | Gate::Quarantine | Gate::SystemOneFirst => Shape::Choice(ON_OFF),
            Gate::Lessons => Shape::Choice(&[("off", "Off until measured to help"), ("on", "On")]),
            Gate::Stale => Shape::Number {
                min: 1,
                max: 3_649,
                unit: ("day", "days"),
            },
            Gate::Archive => Shape::Number {
                min: 2,
                max: 3_650,
                unit: ("day", "days"),
            },
            Gate::ImproveBudget => Shape::Number {
                min: 1,
                max: 10,
                unit: ("time the run's budget", "times the run's budget"),
            },
            Gate::ChunkGate => Shape::Choice(SHADOWING),
            Gate::Routing | Gate::Triage => Shape::Choice(ACTING),
        }
    }

    /// A value of this gate in words: "Automatic once measured", "3 wins". None when it is no value
    /// of the gate.
    pub fn words(self, value: &str) -> Option<String> {
        match self.shape() {
            Shape::Choice(choices) => choices
                .iter()
                .find(|(key, _)| *key == value)
                .map(|(_, words)| (*words).to_string()),
            Shape::Number { min, max, unit } => {
                let n = value.trim().parse::<u32>().ok()?;
                (min..=max).contains(&n).then(|| match n {
                    1 => format!("1 {}", unit.0),
                    n => format!("{n} {}", unit.1),
                })
            }
        }
    }
}

/// Whether a win measured in the person's projects is shared with all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromotionMode {
    /// Once it meets the rule.
    Automatic,
    /// Held for the person's yes.
    AskFirst,
    Off,
}

/// How far a System One use goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shadowing {
    /// The use's own default: the gate at mapping in shadow until its line is calibrated on the
    /// person's own labels; routing and triage acting at a provisional line (S361).
    UntilCalibrated,
    /// In shadow whatever its line: it records and never acts.
    Only,
}

/// The harness's settings, each with the default of the Learning page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HarnessSettings {
    pub promotion: PromotionMode,
    /// The wins a promotion needs, and across how many projects.
    pub rule: Rule,
    /// A promoted win is reverted on the first unsupported claim.
    pub revert: bool,
    /// A review may write a lesson, and a run reads the project's.
    pub lessons: bool,
    /// A lesson learned beside untrusted text waits for the person's review.
    pub quarantine: bool,
    pub curator: Curator,
    /// The improve pass's budget, in times the run's own.
    pub improve_budget_times: u32,
    pub chunk_gate: Shadowing,
    pub routing: Shadowing,
    pub triage: Shadowing,
    /// Each bounded decision goes to the decision model first (S369). Off, none does.
    pub system_one_first: bool,
}

impl Default for HarnessSettings {
    fn default() -> Self {
        HarnessSettings {
            promotion: PromotionMode::Automatic,
            rule: Rule::default(),
            revert: true,
            lessons: false,
            quarantine: true,
            curator: Curator::default(),
            improve_budget_times: crate::BUDGET_TIMES,
            chunk_gate: Shadowing::UntilCalibrated,
            routing: Shadowing::UntilCalibrated,
            triage: Shadowing::UntilCalibrated,
            system_one_first: true,
        }
    }
}

fn on_off(on: bool) -> String {
    match on {
        true => "on",
        false => "off",
    }
    .to_string()
}

fn shadowing(s: Shadowing) -> String {
    match s {
        Shadowing::UntilCalibrated => "until_calibrated",
        Shadowing::Only => "shadow",
    }
    .to_string()
}

fn refused(words: String) -> LearningError {
    LearningError::SettingRefused(words)
}

impl HarnessSettings {
    /// A gate's value, as its file keeps it.
    pub fn value(&self, gate: Gate) -> String {
        match gate {
            Gate::Promotion => match self.promotion {
                PromotionMode::Automatic => "automatic",
                PromotionMode::AskFirst => "ask_first",
                PromotionMode::Off => "off",
            }
            .to_string(),
            Gate::Wins => self.rule.wins.to_string(),
            Gate::Projects => self.rule.projects.to_string(),
            Gate::Revert => on_off(self.revert),
            Gate::Lessons => on_off(self.lessons),
            Gate::Quarantine => on_off(self.quarantine),
            Gate::Stale => self.curator.stale_days.to_string(),
            Gate::Archive => self.curator.archive_days.to_string(),
            Gate::ImproveBudget => self.improve_budget_times.to_string(),
            Gate::ChunkGate => shadowing(self.chunk_gate),
            Gate::Routing => shadowing(self.routing),
            Gate::Triage => shadowing(self.triage),
            Gate::SystemOneFirst => on_off(self.system_one_first),
        }
    }

    /// A gate's value in words.
    pub fn words(&self, gate: Gate) -> String {
        let value = self.value(gate);
        gate.words(&value).unwrap_or(value)
    }

    /// These settings with one gate set to `value`. Refused in words when it is none of the gate's
    /// choices, or no whole number in its range. What two gates must hold between them is
    /// [`HarnessSettings::check`]'s.
    pub fn with(&self, gate: Gate, value: &str) -> Result<HarnessSettings> {
        let value = value.trim();
        let not_one = || {
            refused(match gate.shape() {
                Shape::Choice(choices) => format!(
                    "{} is one of {}; that is none of them.",
                    gate.label(),
                    choices
                        .iter()
                        .map(|(_, words)| *words)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Shape::Number { min, max, unit } => format!(
                    "{} is a whole number from {min} to {max} {}; that is none.",
                    gate.label(),
                    unit.1
                ),
            })
        };
        if gate.words(value).is_none() {
            return Err(not_one());
        }
        let number = || value.parse::<u32>().map_err(|_| not_one());
        let count = || value.parse::<usize>().map_err(|_| not_one());
        let on = value == "on";
        let shadow = match value {
            "shadow" => Shadowing::Only,
            _ => Shadowing::UntilCalibrated,
        };
        let mut out = *self;
        match gate {
            Gate::Promotion => {
                out.promotion = match value {
                    "automatic" => PromotionMode::Automatic,
                    "ask_first" => PromotionMode::AskFirst,
                    _ => PromotionMode::Off,
                }
            }
            Gate::Wins => out.rule.wins = count()?,
            Gate::Projects => out.rule.projects = count()?,
            Gate::Revert => out.revert = on,
            Gate::Lessons => out.lessons = on,
            Gate::Quarantine => out.quarantine = on,
            Gate::Stale => out.curator.stale_days = number()?,
            Gate::Archive => out.curator.archive_days = number()?,
            Gate::ImproveBudget => out.improve_budget_times = number()?,
            Gate::ChunkGate => out.chunk_gate = shadow,
            Gate::Routing => out.routing = shadow,
            Gate::Triage => out.triage = shadow,
            Gate::SystemOneFirst => out.system_one_first = on,
        }
        Ok(out)
    }

    /// What two gates must hold between them: a lesson is stale before it is archived, and a
    /// promotion's wins come from no more projects than there are wins. Refused in words otherwise.
    pub fn check(&self) -> Result<()> {
        if self.curator.stale_days >= self.curator.archive_days {
            return Err(refused(format!(
                "A lesson is stale before it is archived: stale after ({}) must be fewer days than archive after ({}).",
                self.words(Gate::Stale),
                self.words(Gate::Archive)
            )));
        }
        if self.rule.projects > self.rule.wins {
            return Err(refused(format!(
                "Wins cannot be measured across more projects than there are wins: {} across {} could never be met, so nothing would be shared. Turn promotion off for that.",
                self.words(Gate::Wins),
                self.words(Gate::Projects)
            )));
        }
        Ok(())
    }

    /// How tight a gate's value is: the higher, the less the harness learns, promotes or acts on its
    /// own. More wins and more projects are tighter; fewer days and a smaller budget are; so are
    /// revert on, lessons off, quarantine on, shadow only, and promotion asked first, then off.
    pub fn tightness(&self, gate: Gate) -> i64 {
        let n = |v: u32| i64::from(v);
        let count = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
        match gate {
            Gate::Promotion => match self.promotion {
                PromotionMode::Automatic => 0,
                PromotionMode::AskFirst => 1,
                PromotionMode::Off => 2,
            },
            Gate::Wins => count(self.rule.wins),
            Gate::Projects => count(self.rule.projects),
            Gate::Revert => i64::from(self.revert),
            Gate::Lessons => i64::from(!self.lessons),
            Gate::Quarantine => i64::from(self.quarantine),
            Gate::Stale => -n(self.curator.stale_days),
            Gate::Archive => -n(self.curator.archive_days),
            Gate::ImproveBudget => -n(self.improve_budget_times),
            Gate::ChunkGate => i64::from(self.chunk_gate == Shadowing::Only),
            Gate::Routing => i64::from(self.routing == Shadowing::Only),
            Gate::Triage => i64::from(self.triage == Shadowing::Only),
            Gate::SystemOneFirst => i64::from(!self.system_one_first),
        }
    }

    /// What a value risks, when it risks something the person should be told as they choose it.
    pub fn risk(&self, gate: Gate) -> Option<&'static str> {
        match gate {
            Gate::Quarantine if !self.quarantine => Some(
                "With quarantine off, a lesson learned while a document, a web page or a tool's output was in view steers the next run without your review: an instruction planted in that text can become a habit.",
            ),
            _ => None,
        }
    }

    /// Each gate at the tighter of this value and `own`'s, with nothing put right between them.
    fn tighter_of(&self, own: &BTreeMap<Gate, String>) -> HarnessSettings {
        let mut out = *self;
        for (gate, value) in own {
            if let Ok(with) = out.with(*gate, value)
                && with.tightness(*gate) > out.tightness(*gate)
            {
                out = with;
            }
        }
        out
    }

    /// These settings as a project tightens them: each gate at the tighter of the person's value and
    /// the project's own. A value of the project's that would loosen the person's, as when the
    /// person has tightened theirs since, changes nothing, and one that cannot be read is no value.
    /// A lesson stays stale before it is archived: when the two no longer agree, it is stale the day
    /// before.
    pub fn tightened_by(&self, own: &BTreeMap<Gate, String>) -> HarnessSettings {
        let mut out = self.tighter_of(own);
        if out.curator.stale_days >= out.curator.archive_days {
            out.curator.stale_days = out.curator.archive_days.saturating_sub(1).max(1);
            out.curator.archive_days = out.curator.archive_days.max(2);
        }
        out
    }

    /// The person's settings: the defaults, with each choice their file holds. A value kept that is
    /// none this version knows is no choice. Runs this crate's migrations there.
    pub fn of(person: &PersonStore) -> Result<HarnessSettings> {
        person.migrate(crate::PERSON_MIGRATIONS)?;
        let mut out = HarnessSettings::default();
        for (gate, value) in kept(person.db())? {
            if let Ok(with) = out.with(gate, &value) {
                out = with;
            }
        }
        Ok(match out.check() {
            Ok(()) => out,
            // Never kept so by this crate: a file that says otherwise is read as the defaults.
            Err(_) => HarnessSettings::default(),
        })
    }

    /// Sets one gate for all the person's projects, as a write of the person's ledger, by the person.
    /// Refused in words, with nothing changed, when the value is none of the gate's or two gates
    /// would no longer agree. A value that changes nothing is no write.
    pub fn set(person: &PersonStore, gate: Gate, value: &str) -> Result<Option<LedgerEntry>> {
        let next = HarnessSettings::of(person)?.with(gate, value)?;
        next.check()?;
        let value = next.value(gate);
        let (_, entry) = ledger::write_in(
            person.db(),
            &Target::Setting(gate.key().to_string()),
            Action::Set,
            Author::Person,
            |tx| ledger::put_setting(tx, gate.key(), Some(&value)),
        )?;
        Ok(entry)
    }

    /// Every change to the person's settings, the newest first, as their ledger keeps them.
    pub fn changes(person: &PersonStore) -> Result<Vec<LedgerEntry>> {
        person.migrate(crate::PERSON_MIGRATIONS)?;
        ledger::setting_entries(person.db())
    }
}

/// The values a file holds, by gate: those whose key names a gate this version knows.
fn kept(db: cc_store::Db<'_>) -> Result<BTreeMap<Gate, String>> {
    let mut out = BTreeMap::new();
    for r in db.rows("SELECT key, value FROM harness_setting", &[])? {
        if let Some(gate) = Gate::of(r.text(0)?) {
            out.insert(gate, r.text(1)?.to_string());
        }
    }
    Ok(out)
}

/// A project's own values of the harness's settings, in its own file: each may only tighten what the
/// person chose.
pub struct Tightened<'s> {
    store: &'s ProjectStore,
}

impl<'s> Tightened<'s> {
    /// The project's own values. Runs this crate's migrations, so the store must be open to write.
    pub fn new(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(crate::MIGRATIONS)?;
        Ok(Self { store })
    }

    /// The values the project holds, by gate.
    pub fn own(&self) -> Result<BTreeMap<Gate, String>> {
        kept(self.store.db())
    }

    /// The settings a run in this project works by: the person's, each at the tighter of theirs and
    /// the project's own.
    pub fn over(&self, person: &HarnessSettings) -> Result<HarnessSettings> {
        Ok(person.tightened_by(&self.own()?))
    }

    /// Sets the project's own value of one gate, or clears it with none, as a write of the project's
    /// ledger, by the person. A value that would loosen the person's is refused in words, with
    /// nothing changed; so is one that is none of the gate's, or that leaves two gates disagreeing
    /// once the project's values are over the person's. Clearing is never refused: the project then
    /// follows the person's value. A change that changes nothing is no write.
    pub fn set(
        &self,
        person: &HarnessSettings,
        gate: Gate,
        value: Option<&str>,
    ) -> Result<Option<LedgerEntry>> {
        let value = match value {
            None => None,
            Some(value) => {
                let with = person.with(gate, value)?;
                if with.tightness(gate) < person.tightness(gate) {
                    return Err(refused(format!(
                        "A project can only tighten a setting. {} is {} in Settings, for all your projects, and {} would loosen it here.",
                        gate.label(),
                        person.words(gate),
                        with.words(gate)
                    )));
                }
                let mut own = self.own()?;
                own.insert(gate, with.value(gate));
                person.tighter_of(&own).check()?;
                Some(with.value(gate))
            }
        };
        let (_, entry) = ledger::write(
            self.store,
            &Target::Setting(gate.key().to_string()),
            Action::Set,
            Author::Person,
            |tx| ledger::put_setting(tx, gate.key(), value.as_deref()),
        )?;
        Ok(entry)
    }
}

/// A change to a setting in a sentence, as the ledger lists it: the value it was set to, or that a
/// project's own value was cleared.
pub(crate) fn change_words(key: &str, after: Option<&str>) -> String {
    let Some(gate) = Gate::of(key) else {
        return "You changed a setting of the harness this version does not know.".to_string();
    };
    match after {
        Some(value) => format!(
            "You set \"{}\" to {}.",
            gate.label(),
            gate.words(value).unwrap_or_else(|| value.to_string())
        ),
        None => format!(
            "You cleared this project's own value of \"{}\": it follows your Settings again.",
            gate.label()
        ),
    }
}

#[cfg(test)]
mod tests;
