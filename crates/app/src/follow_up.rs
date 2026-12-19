//! A chat's follow-up, and a project's perspectives, read before the run without the planner (S413).
//! The plan carried two bounded choices: whether a follow-up stands on its own, and which
//! perspective a task takes. System One makes both here, sure at a line; unsure, or with no decision
//! model, the planner reads them as before, where there is one.

use cc_core::{Angles, FollowUp};
use cc_models::{Answer, DecisionModel, OllamaSystemOne, Question};
use std::collections::BTreeMap;

/// What System One is asked of a follow-up, shown what was asked before it.
pub const STANDS_ALONE_QUESTION: &str = "Can the last question be understood and answered on its own, without knowing what was asked just before it?";

/// What System One is asked of a task in a project that holds more than its default perspective.
pub const PERSPECTIVE_QUESTION: &str = "Which one perspective is this task best answered from?";

/// System One is sure at or above this, either way (an `assumption`, the pick's own line).
pub const SURE_AT: f64 = 0.6;

/// The most of the question before that a bound follow-up carries: its opening says what it asked.
const BEFORE_CHARS: usize = 300;

/// The option that leaves a project's default perspective to answer.
const NO_PERSPECTIVE: &str = "none";

/// What was asked before a follow-up, as it is bound to: the turn's own words, after those it was
/// itself bound to, so a follow-up to a follow-up still carries what the first one asked about.
pub(crate) fn asked_before(before: &cc_core::PastTurn) -> String {
    match &before.bound_to {
        Some(to) => format!("{to} {}", before.task),
        None => before.task.clone(),
    }
}

/// How a follow-up is read: standing on its own, bound to the question before it, or unread where
/// System One is unsure, away or not set up.
pub(crate) async fn read(s1: Option<&OllamaSystemOne>, question: &str, before: &str) -> FollowUp {
    let Some(s1) = s1 else {
        return FollowUp::Unread;
    };
    let before: String = before.trim().chars().take(BEFORE_CHARS).collect();
    if before.is_empty() {
        return FollowUp::Unread;
    }
    let qs: BTreeMap<String, Question> = [(
        "alone".to_string(),
        Question::Noul {
            instructions: STANDS_ALONE_QUESTION.to_string(),
        },
    )]
    .into_iter()
    .collect();
    let state = format!(
        "Asked just before: {before}\n\nThe last question: {}",
        question.trim()
    );
    let s1 = s1.clone().for_task("follow-up");
    match s1
        .decide(&state, &qs)
        .await
        .ok()
        .as_ref()
        .and_then(|a| a.get("alone"))
    {
        Some(Answer::Noul { yes, .. }) if *yes >= SURE_AT => FollowUp::Alone,
        Some(Answer::Noul { yes, .. }) if *yes <= 1.0 - SURE_AT => FollowUp::Bound { to: before },
        _ => FollowUp::Unread,
    }
}

/// The words a question is searched by: a bound follow-up's with those of the question before it,
/// its own first, as the run's own search has them.
pub(crate) fn searched(follow_up: &FollowUp, question: &str) -> String {
    match follow_up {
        FollowUp::Bound { to } => format!("{question} {to}"),
        _ => question.to_string(),
    }
}

/// Has System One pick the perspective a task takes, where the project holds more than its default
/// and the person addressed none. Sure, the pick is kept on the angles and what it was is returned,
/// to be said beside the answer; unsure, or with no decision model, the angles are left for the plan.
pub(crate) async fn pick_perspective(
    s1: Option<&OllamaSystemOne>,
    question: &str,
    angles: &mut Angles,
) -> Option<String> {
    let pickable = angles.pickable();
    if pickable.is_empty() {
        return None;
    }
    let mut criteria: BTreeMap<String, String> = angles
        .offered
        .iter()
        .filter(|a| pickable.contains(&a.id))
        .map(|a| (a.id.clone(), a.name.clone()))
        .collect();
    criteria.insert(
        NO_PERSPECTIVE.to_string(),
        "No one of these in particular".to_string(),
    );
    let qs: BTreeMap<String, Question> = [(
        "perspective".to_string(),
        Question::Choice {
            instructions: PERSPECTIVE_QUESTION.to_string(),
            criteria,
        },
    )]
    .into_iter()
    .collect();
    let s1 = s1?.clone().for_task("perspective");
    let answers = s1
        .decide(&format!("Task: {}", question.trim()), &qs)
        .await
        .ok()?;
    let Some(Answer::Choice {
        choice,
        probabilities,
        ..
    }) = answers.get("perspective")
    else {
        return None;
    };
    if probabilities.get(choice).copied().unwrap_or(0.0) < SURE_AT {
        return None;
    }
    let name = angles
        .offered
        .iter()
        .find(|a| &a.id == choice)
        .map(|a| a.name.clone());
    angles.picked = Some(choice.clone());
    Some(match name {
        Some(name) => format!("System One picked the perspective {name}."),
        None => {
            "System One picked no perspective in particular, so the default answers.".to_string()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// S413: a follow-up to a follow-up is bound to what the first one asked about too: the turn
    /// before it is read with the question it was itself bound to, that question first.
    #[test]
    fn a_follow_up_to_a_follow_up_carries_what_the_first_asked_about() {
        let mut before = cc_core::PastTurn {
            task: "And why did that happen?".into(),
            claims: Vec::new(),
            caveats: Vec::new(),
            bound_to: None,
        };
        assert_eq!(asked_before(&before), "And why did that happen?");
        before.bound_to = Some("What caused the postponement?".into());
        assert_eq!(
            asked_before(&before),
            "What caused the postponement? And why did that happen?"
        );
        // Its own words open what it is searched by, so a search's limit cuts the earlier question.
        assert_eq!(
            searched(
                &FollowUp::Bound {
                    to: asked_before(&before)
                },
                "And who decided it?"
            ),
            "And who decided it? What caused the postponement? And why did that happen?"
        );
        assert_eq!(
            searched(&FollowUp::Alone, "Who decided it?"),
            "Who decided it?"
        );
    }
}
