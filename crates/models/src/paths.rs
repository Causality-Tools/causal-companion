//! Checks over a trace (S399): whether a map or an ask took the path it should, for the inversion's
//! functional tests, F02 to F20. Each check reads the calls a command made ([`crate::Traced`]),
//! answered from the cache or not, so a saved reply can never hide a call the path should not make.
//! A check that fails names each call it did not allow.

use crate::{Answered, ChatPurpose, Tier, Traced};
use std::fmt;

/// A check that failed: which, and the calls it did not allow, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathFault {
    /// The check, in words, such as "no call to the chat model".
    pub check: String,
    /// The calls that broke it.
    pub calls: Vec<Traced>,
}

impl fmt::Display for PathFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed", self.check)?;
        for call in &self.calls {
            write!(f, "\n  {}", call.words())?;
        }
        Ok(())
    }
}

impl std::error::Error for PathFault {}

fn holds(check: String, calls: Vec<Traced>) -> Result<(), PathFault> {
    match calls.is_empty() {
        true => Ok(()),
        false => Err(PathFault { check, calls }),
    }
}

fn chat(trace: &[Traced]) -> impl Iterator<Item = &Traced> {
    trace.iter().filter(|t| t.tier == Tier::Chat)
}

/// No call to the chat model at all: asked of its host, answered from the cache, or failed.
pub fn no_chat(trace: &[Traced]) -> Result<(), PathFault> {
    holds(
        "no call to the chat model".into(),
        chat(trace).cloned().collect(),
    )
}

/// Calls to the chat model only for the purposes `allowed`, however answered.
pub fn chat_only(trace: &[Traced], allowed: &[ChatPurpose]) -> Result<(), PathFault> {
    let names: Vec<&str> = allowed.iter().map(|p| p.name()).collect();
    holds(
        format!("chat calls only for {}", names.join(", ")),
        chat(trace)
            .filter(|t| !names.contains(&t.purpose.as_str()))
            .cloned()
            .collect(),
    )
}

/// The first call for `first` comes before every call for `then`, each a chat purpose's name or a
/// System One step. A trace with no call for `then` holds; one that calls for `then` with no call for
/// `first` before it fails, naming each call for `then` that came too soon.
pub fn before(trace: &[Traced], first: &str, then: &str) -> Result<(), PathFault> {
    let at = trace.iter().position(|t| t.purpose == first);
    holds(
        format!("{first} before {then}"),
        trace
            .iter()
            .enumerate()
            .filter(|(i, t)| t.purpose == then && at.is_none_or(|at| *i < at))
            .map(|(_, t)| t.clone())
            .collect(),
    )
}

/// The answer is written once: a second `write` fails, naming every write after the first. A rewrite
/// is a [`ChatPurpose::Repair`] or a [`ChatPurpose::CorrectClaim`], each with its recorded reason.
pub fn writes_once(trace: &[Traced]) -> Result<(), PathFault> {
    holds(
        "the answer written once".into(),
        chat(trace)
            .filter(|t| t.purpose == ChatPurpose::Write.name())
            .skip(1)
            .cloned()
            .collect(),
    )
}

/// How many calls the trace holds for `purpose`, a chat purpose's name or a System One step, and
/// how many of those came from the cache: for asserting that a step was asked at all.
pub fn asked_for(trace: &[Traced], purpose: &str) -> (usize, usize) {
    let calls: Vec<&Traced> = trace.iter().filter(|t| t.purpose == purpose).collect();
    let cached = calls
        .iter()
        .filter(|t| t.answered == Answered::Cache)
        .count();
    (calls.len(), cached)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::SYSTEM_ONE_ROLE;

    fn chat_call(purpose: ChatPurpose, answered: Answered) -> Traced {
        Traced::chat("planner", purpose, "qwen", answered)
    }

    fn decision(step: &str) -> Traced {
        Traced::decision(SYSTEM_ONE_ROLE, step, "decider", Answered::Host)
    }

    /// S399, criteria 3 and 5: a chat call fails the no-chat check whether the host or the cache
    /// answered it, or it failed; a path that asks only System One passes.
    #[test]
    fn a_chat_call_from_the_cache_fails_as_a_live_one_does_and_system_one_alone_passes() {
        for answered in [Answered::Host, Answered::Cache, Answered::Failed] {
            let trace = [
                decision("skim"),
                chat_call(ChatPurpose::ExtractPart, answered),
            ];
            let fault = no_chat(&trace).expect_err("a chat call");
            assert_eq!(fault.calls, [trace[1].clone()]);
        }
        assert_eq!(no_chat(&[decision("skim"), decision("focus")]), Ok(()));
        assert_eq!(no_chat(&[]), Ok(()));
    }

    /// S399, criteria 2 and 7: only the purposes allowed; one before another; the answer written once;
    /// and a check that fails names each call it did not allow, by tier, role and purpose.
    #[test]
    fn the_checks_name_each_call_they_did_not_allow() {
        let trace = [
            decision("pick"),
            chat_call(ChatPurpose::Write, Answered::Host),
            chat_call(ChatPurpose::SplitClaims, Answered::Cache),
            chat_call(ChatPurpose::Write, Answered::Host),
            chat_call(ChatPurpose::Repair, Answered::Host),
        ];
        assert_eq!(
            chat_only(
                &trace,
                &[
                    ChatPurpose::Write,
                    ChatPurpose::SplitClaims,
                    ChatPurpose::Repair
                ]
            ),
            Ok(())
        );
        let fault = chat_only(&trace, &[ChatPurpose::Write]).expect_err("others");
        assert_eq!(fault.calls, [trace[2].clone(), trace[4].clone()]);
        assert_eq!(
            fault.to_string(),
            "chat calls only for write failed\n  chat · planner · split-claims · qwen · from the cache: a claim's facts are split from its free text\n  chat · planner · repair · qwen · from the host: the verifier left claims unsupported"
        );

        assert_eq!(before(&trace, "pick", "write"), Ok(()));
        assert_eq!(before(&trace, "write", "nothing-asked"), Ok(()));
        let fault = before(&trace, "split-claims", "write").expect_err("written first");
        assert_eq!(fault.calls, [trace[1].clone()]);
        let fault = before(&trace, "sufficient", "write").expect_err("never judged");
        assert_eq!(fault.calls, [trace[1].clone(), trace[3].clone()]);

        let fault = writes_once(&trace).expect_err("written twice");
        assert_eq!(fault.calls, [trace[3].clone()]);
        assert_eq!(writes_once(&trace[..3]), Ok(()));
        assert_eq!(asked_for(&trace, "split-claims"), (1, 1));
        assert_eq!(asked_for(&trace, "write"), (2, 0));
    }
}
