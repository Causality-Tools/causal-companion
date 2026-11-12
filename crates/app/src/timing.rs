//! A run timed call by call (S237): with timing on, every chat-model call of a run is kept with its role,
//! model, host, seconds, its tokens by the host's own count and its prompt's size by section, for
//! `harness ask --timing`. A measure for the person who builds the harness: off unless that command turns it
//! on, kept in memory only, and nothing reads it back into a run.

use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// One chat-model call of a run.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct CallTiming {
    /// Seconds from when timing was turned on to when the call was made.
    pub at: f64,
    /// Who asked: the planner, the drafter, a part's reader, the checker.
    pub role: String,
    pub model: String,
    pub host: String,
    /// Whether the call asked the model to think first.
    pub think: bool,
    pub seconds: f64,
    /// The host's own counts; none when it gave no count, never a zero standing for one.
    pub tokens_in: Option<u32>,
    pub tokens_out: Option<u32>,
    /// Answered from the response cache: no model ran.
    pub cached: bool,
    /// Whether the call gave its answer; one that failed or was stopped is kept with the time it took.
    pub finished: bool,
    pub system_chars: usize,
    pub schema_chars: usize,
    pub prompt_chars: usize,
    /// The prompt's sections in order, each with its characters.
    pub sections: Vec<(String, usize)>,
}

struct Timing {
    since: Instant,
    calls: Vec<CallTiming>,
}

fn kept() -> &'static Mutex<Option<Timing>> {
    static KEPT: OnceLock<Mutex<Option<Timing>>> = OnceLock::new();
    KEPT.get_or_init(|| Mutex::new(None))
}

/// Turns timing on, from now, forgetting any calls kept before.
pub fn start() {
    *kept().lock().unwrap_or_else(|e| e.into_inner()) = Some(Timing {
        since: Instant::now(),
        calls: Vec::new(),
    });
}

/// The calls kept since [`start`], in the order they were made, and timing turned off.
pub fn take() -> Vec<CallTiming> {
    let mut calls = kept()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .map(|t| t.calls)
        .unwrap_or_default();
    calls.sort_by(|a, b| a.at.total_cmp(&b.at));
    calls
}

/// A call about to be made, when timing is on: [`Started::done`] keeps it.
pub(crate) struct Started {
    made: Instant,
    call: Option<CallTiming>,
}

impl Drop for Started {
    /// A call let go of before it answered, failed or stopped, is kept as unfinished.
    fn drop(&mut self) {
        if let Some(call) = self.call.take() {
            keep(call, self.made);
        }
    }
}

fn keep(mut call: CallTiming, made: Instant) {
    call.seconds = made.elapsed().as_secs_f64();
    if let Some(t) = kept().lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        t.calls.push(call);
    }
}

/// Notes a call as it is made; none with timing off, so an untimed run does no work here.
pub(crate) fn started(
    role: &str,
    model: &str,
    host: &str,
    think: bool,
    system: &str,
    schema: Option<&serde_json::Value>,
    prompt: &str,
) -> Option<Started> {
    let since = kept()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .map(|t| t.since)?;
    let made = Instant::now();
    Some(Started {
        made,
        call: Some(CallTiming {
            at: made.duration_since(since).as_secs_f64(),
            role: role.to_string(),
            model: model.to_string(),
            host: host.to_string(),
            think,
            seconds: 0.0,
            tokens_in: None,
            tokens_out: None,
            cached: false,
            finished: false,
            system_chars: system.chars().count(),
            schema_chars: schema.map_or(0, |s| s.to_string().chars().count()),
            prompt_chars: prompt.chars().count(),
            sections: cc_core::prompt_sections(prompt)
                .into_iter()
                .map(|(name, chars)| (name.to_string(), chars))
                .collect(),
        }),
    })
}

impl Started {
    /// Keeps the call as finished, with how long it took and, when the host counted them, its tokens.
    pub(crate) fn done(mut self, usage: Option<&cc_models::Usage>) {
        let Some(mut call) = self.call.take() else {
            return;
        };
        call.finished = true;
        if let Some(u) = usage {
            call.cached = u.cached;
            if u.tokens_in > 0 || u.tokens_out > 0 {
                call.tokens_in = Some(u.tokens_in);
                call.tokens_out = Some(u.tokens_out);
            }
        }
        keep(call, self.made);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_are_kept_only_while_timing_is_on_and_a_host_that_counts_nothing_is_not_counted() {
        // One test holds the whole sequence: the record is the process's, so tests must not share it.
        assert!(started("planner", "m", "h", true, "s", None, "Task: x\n").is_none());
        start();
        let call = started("planner", "m", "h", true, "sys", None, "Task: x\n").unwrap();
        call.done(Some(&cc_models::Usage {
            tokens_in: 120,
            tokens_out: 30,
            ..Default::default()
        }));
        let uncounted = started("checker", "m", "h", false, "sys", None, "Read this.").unwrap();
        uncounted.done(None);
        // A call let go of before it answered is kept as unfinished.
        drop(started("drafter", "m", "h", true, "sys", None, "p"));
        let calls = take();
        assert_eq!(calls.len(), 3);
        assert!(calls[0].finished && !calls[2].finished);
        assert_eq!(calls[0].tokens_in, Some(120));
        assert_eq!(calls[0].sections, [("task".to_string(), 8)]);
        assert_eq!(calls[1].tokens_in, None);
        assert_eq!(calls[1].role, "checker");
        assert!(take().is_empty());
        assert!(started("planner", "m", "h", true, "s", None, "p").is_none());
    }
}
