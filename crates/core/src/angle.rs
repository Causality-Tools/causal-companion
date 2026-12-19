//! Angles (S119): the points of view a turn answers from. The composition root gives a run the
//! project's angles it may answer from, the ones the person addressed and the default; the core puts
//! the answering angles' chat framing in the prompt's module-and-angle slot, after the tools and before
//! the person's profile (ADR 0023). An addressed angle always wins and is the person's yes; with none
//! addressed, the planner may pick one, which answers unasked; with none picked, the default answers.
//! Several picked would be past the line, for the plan card to ask about; until there is one, the
//! default answers and the step says so.

use serde::{Deserialize, Serialize};

/// The most angles a project holds, and so the most a turn addresses.
pub const MAX_ANGLES: usize = 4;

/// One angle as a run sees it: its id, how the person addresses it, its name on screen and its chat
/// framing, the standing instructions for every turn it answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Angle {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub framing: String,
}

/// The angles a run is given (S119). Empty: the run is logged as before it, with no angle.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Angles {
    /// The project's angles a turn may answer from, at most [`MAX_ANGLES`]: none switched off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offered: Vec<Angle>,
    /// The ids of the offered angles the person addressed, in their order: these answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addressed: Vec<String>,
    /// The angle that answers when none is addressed and the planner picks none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Angle>,
    /// The offered angle System One picked before the run, where none was addressed (S413): it
    /// answers, and the plan has no pick left to make. An id that is not offered leaves the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picked: Option<String>,
}

impl Angles {
    pub fn is_empty(&self) -> bool {
        self.offered.is_empty() && self.addressed.is_empty() && self.default.is_none()
    }

    /// The angles the person addressed, offered ones only, each once, at most [`MAX_ANGLES`].
    pub fn addressed_angles(&self) -> Vec<Angle> {
        let mut out: Vec<Angle> = Vec::new();
        for id in &self.addressed {
            if out.len() == MAX_ANGLES || out.iter().any(|a| &a.id == id) {
                continue;
            }
            if let Some(a) = self.offered.iter().find(|a| &a.id == id) {
                out.push(a.clone());
            }
        }
        out
    }

    /// The ids the planner may pick from: the offered angles, when none is addressed and there is a
    /// choice to make, that is more than the default alone.
    pub fn pickable(&self) -> Vec<String> {
        if !self.addressed_angles().is_empty() || self.picked.is_some() {
            return Vec::new();
        }
        let ids: Vec<String> = self.offered.iter().map(|a| a.id.clone()).collect();
        let only_default = match (&self.default, ids.as_slice()) {
            (_, []) => true,
            (Some(d), [one]) => &d.id == one,
            _ => false,
        };
        if only_default { Vec::new() } else { ids }
    }

    /// The angles that answer before any plan: those addressed, or else the one System One picked
    /// (S413), or else the default.
    pub fn answering(&self) -> Vec<Angle> {
        let addressed = self.addressed_angles();
        if !addressed.is_empty() {
            return addressed;
        }
        let picked = self
            .picked
            .as_ref()
            .and_then(|id| self.offered.iter().find(|a| &a.id == id));
        match picked {
            Some(a) => vec![a.clone()],
            None => self.default.iter().cloned().collect(),
        }
    }
}

/// What the planner's pick of angles comes to (S119), with what the step says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Picked {
    /// It picked none it was offered: the default answers.
    None,
    /// It picked one, which answers unasked.
    One(Angle),
    /// It picked several: past the line. The plan card is to ask; the default answers until it does.
    Several(Vec<Angle>),
}

pub(crate) fn picked(angles: &Angles, ids: &[String]) -> Picked {
    let pickable = angles.pickable();
    let mut chosen: Vec<Angle> = Vec::new();
    for id in ids {
        if !pickable.contains(id) || chosen.iter().any(|a| &a.id == id) {
            continue;
        }
        if let Some(a) = angles.offered.iter().find(|a| &a.id == id) {
            chosen.push(a.clone());
        }
    }
    match chosen.len() {
        0 => Picked::None,
        1 => Picked::One(chosen.remove(0)),
        _ => Picked::Several(chosen),
    }
}

/// The words a step says when the planner picked several angles (S119).
pub(crate) fn several_words(several: &[Angle], default: Option<&Angle>) -> String {
    let names: Vec<&str> = several.iter().map(|a| a.name.as_str()).collect();
    let answers = match default {
        Some(d) => format!("so the default perspective, {}, answers", d.name),
        None => "so the answer takes no perspective".to_string(),
    };
    format!(
        "The plan picked several perspectives ({}); answering from several needs your yes, and it is not asked here, {answers}. Address them with @ to have each answer.",
        names.join(", ")
    )
}

/// The plan step's module-and-angle slot: the angles addressed, which answer, or those the planner
/// may pick from with the default.
pub(crate) fn plan_section(angles: &Angles) -> String {
    let addressed = angles.addressed_angles();
    if !addressed.is_empty() {
        return answer_section(&addressed);
    }
    let pickable = angles.pickable();
    if pickable.is_empty() {
        return answer_section(&angles.answering());
    }
    let mut p = String::from(
        "Perspectives this project holds (pick in `angles` the one this task is best answered from, or none to leave it to the default; pick several only when the task asks for several points of view):\n",
    );
    for a in angles.offered.iter().filter(|a| pickable.contains(&a.id)) {
        let first = a
            .framing
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("");
        p.push_str(&format!(
            "- {} ({}, {}): {}\n",
            a.id,
            a.name,
            a.handle,
            first.trim()
        ));
    }
    if let Some(d) = &angles.default {
        p.push_str(&format!(
            "The default perspective is {} ({}).\n",
            d.id, d.name
        ));
    }
    p.push('\n');
    p
}

/// The module-and-angle slot of every step that answers: each answering angle's chat framing and, with
/// several, one section of the answer per angle, in order.
pub(crate) fn answer_section(answering: &[Angle]) -> String {
    match answering {
        [] => String::new(),
        [one] => format!(
            "Answer from the perspective {} ({}). Its standing instructions for this turn:\n{}\n\n",
            one.name,
            one.handle,
            framing_of(one)
        ),
        several => {
            let names: Vec<&str> = several.iter().map(|a| a.name.as_str()).collect();
            let mut p = format!(
                "Answer from each of these {} perspectives in turn, as one section each, in this order: {}. Keep each section's claims together, the first claim of each saying which perspective it is from. Their standing instructions for this turn:\n",
                several.len(),
                names.join(", ")
            );
            for a in several {
                p.push_str(&format!(
                    "## {} ({})\n{}\n",
                    a.name,
                    a.handle,
                    framing_of(a)
                ));
            }
            p.push('\n');
            p
        }
    }
}

fn framing_of(a: &Angle) -> String {
    let f = a.framing.trim();
    if f.is_empty() {
        format!("Answer as {} would.", a.name)
    } else {
        f.to_string()
    }
}
