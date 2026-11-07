//! What a host is doing now (S141): answering or not, its requests running and waiting where the server
//! says (SGLang's and vLLM's `/metrics`), the models it holds in memory where it says (Ollama's
//! `/api/ps`), and whether everything it runs can be stopped from the app (SGLang's `/abort_request`).

use crate::{ModelClient, ModelsError};
use serde::{Deserialize, Serialize};

/// A host's state, read now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostState {
    pub answering: bool,
    /// Why it is not answering, in plain words.
    pub problem: Option<String>,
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
        } else if self.running.is_none() {
            parts.push("nothing loaded".into());
        }
        format!("answering; {}", parts.join("; "))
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

impl ModelClient {
    /// What the host is doing now. Never fails: a host not answering says why in its state.
    pub async fn state(&self) -> HostState {
        let not = |e: ModelsError| HostState {
            problem: Some(cc_catalogue::Catalogued::entry(&e).message),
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
                Err(_) => match c.health().await {
                    Ok(()) => HostState {
                        answering: true,
                        stop_all_why_not: Some(NO_STOP_VLLM.into()),
                        ..HostState::default()
                    },
                    Err(e) => not(e),
                },
            },
        }
    }

    /// Stops every request the host runs, where its server has a call for it (SGLang). Returns how
    /// many were running just before. Refused, in words, where it has none.
    pub async fn stop_all(&self) -> Result<u32, ModelsError> {
        let state = self.state().await;
        if !state.can_stop_all {
            return Err(ModelsError::CannotStopAll {
                host: self.host().id.clone(),
                why: state
                    .stop_all_why_not
                    .or(state.problem)
                    .unwrap_or_else(|| NO_STOP_VLLM.into()),
            });
        }
        match self {
            ModelClient::OpenAi(c) => c.abort_all().await?,
            ModelClient::Ollama(_) => unreachable!("Ollama cannot stop all"),
        }
        Ok(state.running.unwrap_or(0))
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
        let down = HostState {
            problem: Some("The host is not answering.".into()),
            ..HostState::default()
        };
        assert_eq!(down.words(), "not answering (The host is not answering.)");
    }
}
