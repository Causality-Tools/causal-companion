//! What a host is doing now (S141): answering or not, its requests running and waiting where the server
//! says (SGLang's and vLLM's `/metrics`), the models it holds in memory where it says (Ollama's
//! `/api/ps`), and whether everything it runs can be stopped from the app (SGLang's `/abort_request`).
//! A read that failed in passing says so (`unread`), for the caller to keep the last state it read
//! (S172); it never turns an SGLang host into one with no call to stop it all.

use crate::{ModelClient, ModelsError};
use serde::{Deserialize, Serialize};

/// A host's state, read now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostState {
    pub answering: bool,
    /// Why it is not answering, or why it could not be read just now, in plain words.
    pub problem: Option<String>,
    /// What it runs could not be read just now, in a way that may well pass: the connection dropped,
    /// the host was slow or failed inside. A caller showing the last state it read keeps it (S172).
    #[serde(default)]
    pub unread: bool,
    /// No computer by the host's name was found (S131): a tailnet name while Tailscale is not
    /// running here, say. Said as not found, never as not answering.
    #[serde(default)]
    pub not_found: bool,
    /// Requests running and waiting, where the server says.
    pub running: Option<u32>,
    pub waiting: Option<u32>,
    /// Models held in memory, where the server says.
    pub loaded: Vec<String>,
    /// Whether everything it runs can be stopped from the app, and why not when not.
    pub can_stop_all: bool,
    pub stop_all_why_not: Option<String>,
}

impl HostState {
    /// Busy or idle in a few words: "2 running, 1 waiting", "idle", "holds qwen3.8:27b".
    pub fn words(&self) -> String {
        if self.unread {
            return format!(
                "not read just now ({})",
                self.problem.as_deref().unwrap_or("no reply")
            );
        }
        if self.not_found {
            return format!(
                "not found ({})",
                self.problem.as_deref().unwrap_or("no computer by its name")
            );
        }
        if !self.answering {
            return format!(
                "not answering ({})",
                self.problem.as_deref().unwrap_or("no reply")
            );
        }
        let mut parts = Vec::new();
        match (self.running, self.waiting) {
            (Some(0), Some(0) | None) => parts.push("idle".to_string()),
            (Some(r), w) => {
                let mut s = format!("{r} running");
                if let Some(w) = w.filter(|w| *w > 0) {
                    s.push_str(&format!(", {w} waiting"));
                }
                parts.push(s);
            }
            _ => {}
        }
        if !self.loaded.is_empty() {
            parts.push(format!("holds {}", self.loaded.join(", ")));
        } else if self.running.is_none() && self.stop_all_why_not.as_deref() == Some(NO_STOP_OLLAMA)
        {
            // Only Ollama loads models as they are asked for: another server holds the one it serves.
            parts.push("nothing loaded".into());
        }
        match parts.is_empty() {
            true => "answering".into(),
            false => format!("answering; {}", parts.join("; ")),
        }
    }
}

/// The sum of a metric's values over its label sets, from a Prometheus text page.
pub(crate) fn metric(page: &str, name: &str) -> Option<u32> {
    let mut found = false;
    let mut sum = 0.0;
    for line in page.lines().filter(|l| !l.starts_with('#')) {
        let Some(rest) = line.strip_prefix(name) else {
            continue;
        };
        if !(rest.starts_with('{') || rest.starts_with(' ')) {
            continue;
        }
        if let Some(v) = rest.rsplit(' ').next().and_then(|v| v.parse::<f64>().ok()) {
            found = true;
            sum += v;
        }
    }
    // A count is whole: anything else is a reading, not a count.
    found.then(|| sum.round().max(0.0) as u32)
}

const NO_STOP_OLLAMA: &str =
    "Ollama stops a request when the app stops waiting for it, and has no call to stop them all";
const NO_STOP_VLLM: &str = "this server has no call to stop every request it runs";

/// A failed read that may well pass by the next one: the connection dropped, the host was slow, or it
/// failed inside. A host not reached, a key refused or a call the app's mode does not allow is not.
fn passing(e: &ModelsError) -> bool {
    use cc_egress::EgressError;
    match e {
        ModelsError::TimedOut { .. } | ModelsError::BadAnswer { .. } => true,
        ModelsError::HostRefused { status, .. } => *status >= 500,
        ModelsError::Egress(EgressError::Transfer { .. } | EgressError::TimedOut { .. }) => true,
        _ => false,
    }
}

impl ModelClient {
    /// What the host is doing now. Never fails: a host not answering says why in its state.
    pub async fn state(&self) -> HostState {
        let not = |e: ModelsError| HostState {
            problem: Some(cc_catalogue::Catalogued::entry(&e).message),
            not_found: matches!(e, ModelsError::HostNotFound { .. }),
            ..HostState::default()
        };
        match self {
            ModelClient::Ollama(c) => match c.ps().await {
                Ok(loaded) => HostState {
                    answering: true,
                    loaded: loaded.into_iter().map(|m| m.name).collect(),
                    stop_all_why_not: Some(NO_STOP_OLLAMA.into()),
                    ..HostState::default()
                },
                Err(e) => not(e),
            },
            ModelClient::OpenAi(c) => match c.metrics().await {
                Ok(page) => {
                    let sglang = page.contains("sglang:");
                    let (running, waiting) = if sglang {
                        (
                            metric(&page, "sglang:num_running_reqs"),
                            metric(&page, "sglang:num_queue_reqs"),
                        )
                    } else {
                        (
                            metric(&page, "vllm:num_requests_running"),
                            metric(&page, "vllm:num_requests_waiting"),
                        )
                    };
                    HostState {
                        answering: true,
                        running,
                        waiting,
                        can_stop_all: sglang,
                        stop_all_why_not: (!sglang).then(|| NO_STOP_VLLM.into()),
                        ..HostState::default()
                    }
                }
                // No `/metrics`: whether it answers is read from `/health` (which SGLang answers by
                // running a request, so only here), and Stop all is offered for the server to refuse
                // in its own words if it has no such call.
                Err(ModelsError::HostRefused { status: 404, .. }) => match c.health().await {
                    Ok(()) => HostState {
                        answering: true,
                        can_stop_all: true,
                        ..HostState::default()
                    },
                    Err(e) => not(e),
                },
                Err(e) if passing(&e) => HostState {
                    unread: true,
                    problem: Some(cc_catalogue::Catalogued::entry(&e).message),
                    ..HostState::default()
                },
                Err(e) => not(e),
            },
        }
    }

    /// Stops every request the host runs, where its server has a call for it (SGLang). Returns how
    /// many were running just before, where that was read. Refused, in words, where it has none.
    pub async fn stop_all(&self) -> Result<Option<u32>, ModelsError> {
        let refuse = |why: String| ModelsError::CannotStopAll {
            host: self.host().id.clone(),
            why,
        };
        let ModelClient::OpenAi(c) = self else {
            return Err(refuse(NO_STOP_OLLAMA.into()));
        };
        let state = self.state().await;
        // A host read as having no such call, or not reached, is refused in words. One whose read
        // failed just now is asked all the same: Stop all never waits on a fresh read (S172).
        if !state.can_stop_all && !state.unread {
            return Err(refuse(
                state
                    .stop_all_why_not
                    .or(state.problem)
                    .unwrap_or_else(|| NO_STOP_VLLM.into()),
            ));
        }
        match c.abort_all().await {
            Ok(()) => Ok(state.running),
            Err(ModelsError::HostRefused {
                status: 404 | 405, ..
            }) => Err(refuse(NO_STOP_VLLM.into())),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_metrics_page_gives_requests_running_and_waiting() {
        let page = "# HELP sglang:num_running_reqs The number of running requests.\n\
            sglang:num_running_reqs{engine_type=\"unified\",tp_rank=\"0\"} 2.0\n\
            sglang:num_queue_reqs{engine_type=\"unified\",tp_rank=\"0\"} 1.0\n\
            sglang:num_running_reqs_offline_batch 9.0\n";
        assert_eq!(metric(page, "sglang:num_running_reqs"), Some(2));
        assert_eq!(metric(page, "sglang:num_queue_reqs"), Some(1));
        assert_eq!(metric(page, "vllm:num_requests_running"), None);
        let s = HostState {
            answering: true,
            running: Some(2),
            waiting: Some(1),
            ..HostState::default()
        };
        assert_eq!(s.words(), "answering; 2 running, 1 waiting");
        let idle = HostState {
            answering: true,
            running: Some(0),
            waiting: Some(0),
            ..HostState::default()
        };
        assert_eq!(idle.words(), "answering; idle");
        let ollama = HostState {
            answering: true,
            loaded: vec!["qwen3.8:27b".into()],
            ..HostState::default()
        };
        assert_eq!(ollama.words(), "answering; holds qwen3.8:27b");
        let empty = HostState {
            answering: true,
            stop_all_why_not: Some(NO_STOP_OLLAMA.into()),
            ..HostState::default()
        };
        assert_eq!(empty.words(), "answering; nothing loaded");
        // A server of one model that tells no counts (S423): it holds its model all the same.
        let one = HostState {
            answering: true,
            can_stop_all: true,
            ..HostState::default()
        };
        assert_eq!(one.words(), "answering");
        let down = HostState {
            problem: Some("The host is not answering.".into()),
            ..HostState::default()
        };
        assert_eq!(down.words(), "not answering (The host is not answering.)");
        let missing = HostState {
            problem: Some("No computer called spark-1 was found.".into()),
            not_found: true,
            ..HostState::default()
        };
        assert_eq!(
            missing.words(),
            "not found (No computer called spark-1 was found.)"
        );
    }
}
