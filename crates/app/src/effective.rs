//! The settings a map or a question ran with (S401; The inversion, before the inversion (2)): System
//! One first, the reader's mode, each System One use's mode, and each role's model with its
//! fallback, read from the run's own levers and routes, so what is said is what reached the run.
//!
//! - **One record, said the same everywhere**: a map's report and an answer's carry it, the `harness`
//!   command prints its [`Effective::lines`] and the window shows the same lines.
//! - **Whose each value is**: the default, the person's (a setting changed in Settings, or a choice
//!   given with the command), an eval arm's, or unknown when it could not be read. A value the
//!   person set to what the default already is reads as the default.
//! - **A project's own values stay parked** (S287): a project made by an earlier version reports as a
//!   new one does, unless the person changed a setting.

use crate::{App, Levers, ReaderMode, Routed, Routes};
use cc_learning::HarnessSettings;
use cc_models::Role;
use serde::{Deserialize, Serialize};

/// Whose a setting's value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// The app's default.
    Default,
    /// The person's: changed in Settings, or chosen with the command.
    You,
    /// An eval's arm, which sets its own levers.
    Eval,
    /// It could not be read; never shown as a default.
    Unknown,
}

impl By {
    pub fn words(self) -> &'static str {
        match self {
            By::Default => "default",
            By::You => "yours",
            By::Eval => "the eval's",
            By::Unknown => "unknown",
        }
    }
}

/// One setting as the run used it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Used {
    pub setting: String,
    pub value: String,
    pub by: By,
}

/// The settings and models a map or a question ran with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Effective {
    pub settings: Vec<Used>,
    /// Each role's model, its fallbacks after it, System One's and Locate's, one line each.
    pub models: Vec<String>,
}

impl Effective {
    /// The record in words, a line a setting and a line a role, as `harness` prints it and the
    /// window shows it.
    pub fn lines(&self) -> Vec<String> {
        self.settings
            .iter()
            .map(|u| format!("{}: {} ({})", u.setting, u.value, u.by.words()))
            .chain(self.models.iter().cloned())
            .collect()
    }

    /// A setting's entry, by its name.
    pub fn get(&self, setting: &str) -> Option<&Used> {
        self.settings.iter().find(|u| u.setting == setting)
    }
}

pub const SYSTEM_ONE_FIRST: &str = "System One first";
pub const READER: &str = "Reader";
pub const PICK: &str = "Pick of what to look up";
pub const FURTHER: &str = "Further look";
pub const GATE: &str = "Enough found before writing";
pub const START: &str = "Answered from the Wiki first";
pub const DIRECT: &str = "A folder that fits one reading";
pub const CHECK: &str = "The check of each fact";
pub const FACT: &str = "A plain fact the map answers";
pub const WRITER_THINKS: &str = "The writer's thinking";

/// Who writes a plain fact the map answers, in the person's words (S457).
/// How the writer thinks, in the person's words (S459).
fn think_words(think: crate::WriteThink) -> &'static str {
    match think {
        crate::WriteThink::Judged => {
            "none where System One judged what was found enough, low effort elsewhere"
        }
        crate::WriteThink::Low => "low effort",
        crate::WriteThink::Host => "the host's own effort",
    }
}

fn fact_words(by_the_writer: bool) -> &'static str {
    match by_the_writer {
        true => "written by the chat model from the links that answer it",
        false => "written by code from the links that answer it",
    }
}

/// The support check in the person's words (S451).
fn check_words(full: bool) -> &'static str {
    match full {
        true => "in full: the chat model splits, judges and corrects",
        false => "quick: by code and System One, the chat model judging what they leave open",
    }
}
pub const ROUTING: &str = "Routing";
pub const TRIAGE: &str = "Triage";

fn reader_words(reader: ReaderMode) -> &'static str {
    match reader {
        ReaderMode::Order => "order: every passage is read, in the skim's order",
        ReaderMode::Defer => "defer: a part the skim scores low is put off",
    }
}

fn route_words(mode: cc_core::RouteMode) -> &'static str {
    match mode {
        cc_core::RouteMode::Off => "off",
        cc_core::RouteMode::Shadow => "records only",
        cc_core::RouteMode::Act { .. } => "acts at a calibrated line",
        cc_core::RouteMode::Provisional { .. } => "acts at a provisional line",
    }
}

fn triage_words(mode: cc_core::TriageMode) -> &'static str {
    match mode {
        cc_core::TriageMode::Off => "off",
        cc_core::TriageMode::Shadow => "records only",
        cc_core::TriageMode::Mark { .. } => "marks at a calibrated line",
        cc_core::TriageMode::Provisional { .. } => "marks at a provisional line",
    }
}

fn further_words(mode: cc_core::FurtherMode) -> &'static str {
    match mode {
        cc_core::FurtherMode::Off => "off: the look runs as code's rules allow",
        cc_core::FurtherMode::Provisional { .. } => "stops at a provisional line",
    }
}

fn gate_words(mode: cc_core::GateMode) -> &'static str {
    match mode {
        cc_core::GateMode::Off => "off: the run writes once its look-ups are back",
        cc_core::GateMode::Provisional { .. } => "judged at a provisional line",
    }
}

fn start_words(mode: cc_core::GateMode) -> &'static str {
    match mode {
        cc_core::GateMode::Off => "off: search's passages are read with the Wiki from the start",
        cc_core::GateMode::Provisional { .. } => "judged at a provisional line",
    }
}

fn direct_words(mode: cc_core::DirectMode) -> &'static str {
    match mode {
        cc_core::DirectMode::Off => "searched and looked up, as any folder",
        cc_core::DirectMode::Thinking => "written from all of it at once, thinking first",
        cc_core::DirectMode::Quick => "written from all of it at once, with no thinking",
    }
}

fn pick_words(mode: cc_core::PickMode) -> &'static str {
    match mode {
        cc_core::PickMode::Off => "off: the chat model plans",
        cc_core::PickMode::Provisional { .. } => "picks at a provisional line",
    }
}

fn on(routed: &Routed) -> String {
    format!("{} on {}", routed.model, routed.host)
}

/// The record of a run with these levers, under these settings (none when they could not be read),
/// on these routes. `arm` is whether an eval's arm set the levers.
pub fn effective(
    levers: &Levers,
    settings: std::result::Result<&HarnessSettings, &str>,
    arm: bool,
    routes: &Routes,
) -> Effective {
    let defaults =
        crate::settings::levers_under(Levers::default(), &HarnessSettings::default(), false);
    let whose = |value: &str, default: &str| match (value == default, arm) {
        (true, _) => By::Default,
        (false, true) => By::Eval,
        (false, false) => By::You,
    };
    // Where System One answers no step, its uses are said as not asked, and why.
    let asked = |words: &str| match routes.system_one() {
        Some(_) => words.to_string(),
        None => format!("{words}, not asked: {}", routes.no_system_one()),
    };
    let first = match routes.system_one_off() {
        true => "off",
        false => "on",
    };
    let mut settings_used = vec![
        Used {
            setting: SYSTEM_ONE_FIRST.into(),
            value: first.into(),
            // Only the person's setting turns it off: an eval's arm leaves it as it is.
            by: match routes.system_one_off() {
                false => By::Default,
                true => By::You,
            },
        },
        Used {
            setting: READER.into(),
            value: reader_words(levers.reader).into(),
            by: whose(reader_words(levers.reader), reader_words(defaults.reader)),
        },
        Used {
            setting: PICK.into(),
            value: asked(pick_words(levers.pick)),
            by: whose(pick_words(levers.pick), pick_words(defaults.pick)),
        },
        Used {
            setting: START.into(),
            value: asked(start_words(levers.start)),
            by: whose(start_words(levers.start), start_words(defaults.start)),
        },
        Used {
            setting: GATE.into(),
            value: asked(gate_words(levers.gate)),
            by: whose(gate_words(levers.gate), gate_words(defaults.gate)),
        },
        Used {
            setting: FURTHER.into(),
            value: asked(further_words(levers.further)),
            by: whose(
                further_words(levers.further),
                further_words(defaults.further),
            ),
        },
        Used {
            setting: DIRECT.into(),
            value: direct_words(levers.direct).into(),
            by: whose(direct_words(levers.direct), direct_words(defaults.direct)),
        },
        Used {
            setting: CHECK.into(),
            value: check_words(levers.full_check).into(),
            by: whose(
                check_words(levers.full_check),
                check_words(defaults.full_check),
            ),
        },
        Used {
            setting: FACT.into(),
            value: fact_words(levers.links_to_writer).into(),
            by: whose(
                fact_words(levers.links_to_writer),
                fact_words(defaults.links_to_writer),
            ),
        },
        Used {
            setting: WRITER_THINKS.into(),
            value: think_words(levers.write_think).into(),
            by: whose(
                think_words(levers.write_think),
                think_words(defaults.write_think),
            ),
        },
    ];
    // Routing and triage are held to recording by the person's settings: unread, each is unknown.
    match settings {
        Ok(settings) => {
            let under = crate::settings::levers_under(*levers, settings, arm);
            settings_used.push(Used {
                setting: ROUTING.into(),
                value: asked(route_words(under.route)),
                by: whose(route_words(under.route), route_words(defaults.route)),
            });
            settings_used.push(Used {
                setting: TRIAGE.into(),
                value: asked(triage_words(under.triage)),
                by: whose(triage_words(under.triage), triage_words(defaults.triage)),
            });
        }
        Err(why) => {
            for setting in [ROUTING, TRIAGE] {
                settings_used.push(Used {
                    setting: setting.into(),
                    value: format!("could not be read: {why}"),
                    by: By::Unknown,
                });
            }
        }
    }
    let mut models: Vec<String> = Role::ALL
        .into_iter()
        .map(|role| {
            let spread = routes.spread(role);
            match spread.split_first() {
                None => format!("{}: no model", role.key()),
                Some((first, [])) => format!("{}: {}, no fallback", role.key(), on(first)),
                Some((first, rest)) => format!(
                    "{}: {}, then {}",
                    role.key(),
                    on(first),
                    rest.iter()
                        .map(|r| on(r))
                        .collect::<Vec<_>>()
                        .join(", then ")
                ),
            }
        })
        .collect();
    models.push(match routes.system_one() {
        Some(s1) if routes.decided_by_fallback() => {
            format!(
                "System One: {}, the fallback: the decider is not served",
                on(s1)
            )
        }
        Some(s1) => format!("System One: {}", on(s1)),
        None => format!("System One: none: {}", routes.no_decision_model()),
    });
    models.push(match routes.locate() {
        Some(locate) => format!("Locate: served by {}", on(locate)),
        None => "Locate: not served".to_string(),
    });
    Effective {
        settings: settings_used,
        models,
    }
}

impl App {
    /// The settings and models a run in `store`'s project works with on `routes`, read as a run
    /// reads them as it starts.
    pub fn effective(&self, store: &cc_store::ProjectStore, routes: &Routes) -> Effective {
        let settings = self.settings_of(store);
        let why = settings.as_ref().err().map(|e| e.to_string());
        effective(
            &self.levers(),
            settings
                .as_ref()
                .map_err(|_| why.as_deref().unwrap_or_default()),
            self.is_arm(),
            routes,
        )
    }
}
