//! The pool of hosts, measured abilities, and routing a role to a host and model.

use crate::HostConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What the harness asks a model to do. It asks for a role, never a model by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// Plans each turn and writes the answer.
    Planner,
    /// Reads one part of a large reading.
    PartReader,
    /// Turns a document into graph nodes and edges.
    Extractor,
    /// Compacts a long history.
    Summariser,
    /// The model-judged check beside the deterministic verifier.
    Checker,
}

impl Role {
    pub const ALL: [Role; 5] = [
        Role::Planner,
        Role::PartReader,
        Role::Extractor,
        Role::Summariser,
        Role::Checker,
    ];

    /// The role in plain words.
    pub fn words(self) -> &'static str {
        match self {
            Role::Planner => "planner and answerer",
            Role::PartReader => "part reader",
            Role::Extractor => "extractor",
            Role::Summariser => "summariser",
            Role::Checker => "checker",
        }
    }
}

/// The least usable context, in tokens, for a role that reads (planner, part reader, checker).
pub const MIN_READING_CONTEXT: u32 = 8192;

/// What a probe measured for one model on one host (ADR 0053). Stored by host, model and digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Abilities {
    /// It reasons before answering when `think` is set.
    pub think: bool,
    /// Its answers keep their meaning under a JSON Schema `format`.
    pub format_schemas: bool,
    /// Its native tool calls are valid and correct.
    pub tool_calls: bool,
    /// The most it reads well in one go, in tokens.
    pub context_length: u32,
    /// Time to the first token, warm, in milliseconds.
    pub first_token_ms: Option<u64>,
    /// Tokens a second, warm.
    pub tokens_per_second: Option<f32>,
}

impl Abilities {
    /// Whether these measurements fit a role (Product/Models/Model-Hosts.md, Roles and routing).
    pub fn fits(&self, role: Role) -> bool {
        let reads = self.context_length >= MIN_READING_CONTEXT;
        match role {
            Role::Planner => reads && self.format_schemas,
            Role::PartReader => reads,
            Role::Extractor | Role::Summariser => self.format_schemas,
            Role::Checker => reads && self.format_schemas,
        }
    }
}

/// Whether a model's name marks it as served from outside the person's machines (Ollama's
/// `:cloud` models). Detection is an assumption, checked against each Ollama release.
pub fn is_remote_model(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(":cloud") || n.ends_with("-cloud") || n.contains(":cloud-")
}

#[derive(Debug, Clone)]
struct PoolModel {
    name: String,
    abilities: Option<Abilities>,
    loaded: bool,
}

#[derive(Debug, Clone)]
struct PoolHost {
    config: HostConfig,
    models: Vec<PoolModel>,
}

/// Every host the person added, their models and measurements, and the person's pins.
#[derive(Debug, Clone, Default)]
pub struct Pool {
    hosts: Vec<PoolHost>,
    pins: BTreeMap<Role, (String, String)>,
}

impl Pool {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a host, or replaces the one with the same id (keeping its models).
    pub fn add_host(&mut self, config: HostConfig) {
        match self.hosts.iter_mut().find(|h| h.config.id == config.id) {
            Some(h) => h.config = config,
            None => self.hosts.push(PoolHost {
                config,
                models: Vec::new(),
            }),
        }
    }

    /// Removes a host from the pool. Models on it are untouched.
    pub fn remove_host(&mut self, id: &str) {
        self.hosts.retain(|h| h.config.id != id);
    }

    pub fn hosts(&self) -> impl Iterator<Item = &HostConfig> {
        self.hosts.iter().map(|h| &h.config)
    }

    /// Records a model on a host; `None` abilities means not measured yet.
    pub fn add_model(&mut self, host_id: &str, model: &str, abilities: Option<Abilities>) {
        if let Some(h) = self.hosts.iter_mut().find(|h| h.config.id == host_id) {
            match h.models.iter_mut().find(|m| m.name == model) {
                Some(m) => m.abilities = abilities,
                None => h.models.push(PoolModel {
                    name: model.to_string(),
                    abilities,
                    loaded: false,
                }),
            }
        }
    }

    /// Records which models are loaded on a host now (from `/api/ps`).
    pub fn set_loaded(&mut self, host_id: &str, loaded: &[String]) {
        if let Some(h) = self.hosts.iter_mut().find(|h| h.config.id == host_id) {
            for m in &mut h.models {
                m.loaded = loaded.contains(&m.name);
            }
        }
    }

    /// The person's pin: this role always goes to this model on this host.
    pub fn pin(&mut self, role: Role, host_id: &str, model: &str) {
        self.pins
            .insert(role, (host_id.to_string(), model.to_string()));
    }

    pub fn unpin(&mut self, role: Role) {
        self.pins.remove(&role);
    }

    /// The host and model for a role: the person's pin when its host and model are in the pool;
    /// otherwise a measured model that fits, preferring one already loaded, then the earlier
    /// host. Unmeasured and remote models are never chosen; `None` means nothing fits.
    pub fn route(&self, role: Role) -> Option<(HostConfig, String)> {
        if let Some((host_id, model)) = self.pins.get(&role)
            && !is_remote_model(model)
            && let Some(h) = self.hosts.iter().find(|h| &h.config.id == host_id)
            && h.models.iter().any(|m| &m.name == model)
        {
            return Some((h.config.clone(), model.clone()));
        }
        let mut best: Option<(&PoolHost, &PoolModel)> = None;
        for h in &self.hosts {
            for m in &h.models {
                let fits =
                    !is_remote_model(&m.name) && m.abilities.as_ref().is_some_and(|a| a.fits(role));
                let better = best.is_none_or(|(_, b)| m.loaded && !b.loaded);
                if fits && better {
                    best = Some((h, m));
                }
            }
        }
        best.map(|(h, m)| (h.config.clone(), m.name.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(id: &str) -> HostConfig {
        HostConfig {
            id: id.into(),
            base_url: format!("http://{id}:11434"),
            trusted_for_private: false,
        }
    }

    fn good() -> Abilities {
        Abilities {
            think: true,
            format_schemas: true,
            tool_calls: true,
            context_length: 32768,
            first_token_ms: Some(300),
            tokens_per_second: Some(30.0),
        }
    }

    #[test]
    fn one_measured_model_serves_every_role() {
        let mut p = Pool::new();
        p.add_host(host("spark"));
        p.add_model("spark", "qwen3.8:27b", Some(good()));
        for r in Role::ALL {
            assert_eq!(p.route(r).map(|(_, m)| m).as_deref(), Some("qwen3.8:27b"));
        }
    }

    #[test]
    fn a_loaded_model_is_preferred_and_a_pin_wins() {
        let mut p = Pool::new();
        p.add_host(host("a"));
        p.add_host(host("b"));
        p.add_model("a", "m1", Some(good()));
        p.add_model("b", "m2", Some(good()));
        assert_eq!(p.route(Role::Planner).unwrap().0.id, "a");
        p.set_loaded("b", &["m2".to_string()]);
        assert_eq!(p.route(Role::Planner).unwrap().0.id, "b");
        p.pin(Role::Planner, "a", "m1");
        assert_eq!(p.route(Role::Planner).unwrap().1, "m1");
    }

    #[test]
    fn unmeasured_misfit_and_remote_models_are_never_routed() {
        let mut p = Pool::new();
        p.add_host(host("a"));
        p.add_model("a", "unmeasured", None);
        p.add_model(
            "a",
            "small",
            Some(Abilities {
                context_length: 2048,
                ..good()
            }),
        );
        p.add_model("a", "big:cloud", Some(good()));
        assert_eq!(p.route(Role::PartReader), None);
        p.pin(Role::PartReader, "a", "big:cloud");
        assert_eq!(p.route(Role::PartReader), None);
        // The small model still fits a role that reads nothing long.
        assert_eq!(p.route(Role::Extractor).unwrap().1, "small");
    }
}
