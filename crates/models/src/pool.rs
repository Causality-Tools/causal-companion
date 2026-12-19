//! The pool of hosts, measured abilities, and routing a role to a host and model.

use crate::{HostConfig, ModelsError};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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
    /// Writes a draft, a rewrite or a transformation (S189): the model the writing measure ranks first.
    Drafter,
}

impl Role {
    pub const ALL: [Role; 6] = [
        Role::Planner,
        Role::PartReader,
        Role::Extractor,
        Role::Summariser,
        Role::Checker,
        Role::Drafter,
    ];

    /// The role's key, as `harness host pin` takes it and the person file keeps it.
    pub fn key(self) -> &'static str {
        match self {
            Role::Planner => "planner",
            Role::PartReader => "part-reader",
            Role::Extractor => "extractor",
            Role::Summariser => "summariser",
            Role::Checker => "checker",
            Role::Drafter => "drafter",
        }
    }

    /// The role with this key, if there is one.
    pub fn from_key(key: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.key() == key.trim())
    }

    /// The role in plain words.
    pub fn words(self) -> &'static str {
        match self {
            Role::Planner => "planner and answerer",
            Role::PartReader => "part reader",
            Role::Extractor => "extractor",
            Role::Summariser => "summariser",
            Role::Checker => "checker",
            Role::Drafter => "drafter",
        }
    }

    /// What a model needs to act as this role, as its measurements decide it ([`Abilities::fits`]), in the
    /// person's words: "reads at least 8,192 tokens and gives structured answers".
    pub fn needs(self) -> String {
        let reads = format!("reads at least {} tokens", thousands(MIN_READING_CONTEXT));
        let structured = "gives structured answers";
        match self {
            Role::Planner | Role::Checker => format!("{reads} and {structured}"),
            Role::PartReader => reads,
            Role::Extractor | Role::Summariser => structured.to_string(),
            Role::Drafter => format!("{reads}, {structured} and passes the writing measure"),
        }
    }
}

/// How hard a thinking model reasons before it answers, for a model on an OpenAI-compatible host
/// whose chat template takes `reasoning_effort` (Qwen3.8-Flash-Next: xhigh, medium, low; gpt-oss: low,
/// medium, high). A template that does not take it ignores it. On the demo eval, Flash-Next at medium
/// answered as fully as at its own xhigh in a sixth of the time, so medium is the default there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    /// Nothing sent: the model's own default.
    Model,
}

impl Effort {
    pub const ALL: [Effort; 5] = [
        Effort::Low,
        Effort::Medium,
        Effort::High,
        Effort::Xhigh,
        Effort::Model,
    ];

    /// The level's key, as `harness host effort` takes it and the person file keeps it.
    pub fn key(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Model => "model",
        }
    }

    pub fn from_key(key: &str) -> Option<Effort> {
        Effort::ALL.into_iter().find(|e| e.key() == key.trim())
    }

    /// The level in plain words.
    pub fn words(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "extra high",
            Effort::Model => "the model's own",
        }
    }

    /// What is sent as `reasoning_effort`, if anything.
    pub fn sent(self) -> Option<&'static str> {
        match self {
            Effort::Model => None,
            e => Some(e.key()),
        }
    }
}

/// How sensitive the material a call carries is (Privacy-and-Security.md). A
/// turn takes the highest level in its context; anything unlabelled counts as Private.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Sensitivity {
    #[serde(rename = "public")]
    Public,
    #[serde(rename = "restricted")]
    Confidential,
    #[default]
    #[serde(rename = "secret")]
    Private,
}

impl Sensitivity {
    /// The level as the person sees it.
    pub fn words(self) -> &'static str {
        match self {
            Sensitivity::Public => "Public",
            Sensitivity::Confidential => "Confidential",
            Sensitivity::Private => "Private",
        }
    }

    /// Whether a host may read material at this level: Public, any host; Confidential, a host
    /// on this machine, on a private network or behind HTTPS, or one the person trusts; Private,
    /// only hosts trusted with Private material (this machine is, when added).
    pub fn allows(self, host: &HostConfig) -> bool {
        match self {
            Sensitivity::Public => true,
            Sensitivity::Private => host.trusted_for_private,
            Sensitivity::Confidential => {
                host.trusted_for_private
                    || host
                        .base_url
                        .trim()
                        .to_ascii_lowercase()
                        .starts_with("https://")
                    || host
                        .host_port()
                        .is_ok_and(|hp| hp.is_loopback() || hp.is_private_network())
            }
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
    /// How many calls the host takes at once with no loss (ADR 0064): one until measured, as
    /// Ollama serves by default.
    #[serde(default = "one_slot")]
    pub parallel_slots: u32,
    /// The tokens a second all its calls wrote together at that many at once (S332): what a map's
    /// time is estimated from, since sixteen calls at once each write far slower than one alone.
    /// None for a model measured before this was kept, or whose calls at once were not measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_per_second_at_once: Option<f32>,
    /// The thinking efforts its server says it takes, by key, where it says (SGLang 0.5.23 takes low,
    /// medium and xhigh, and refuses high); none when it did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Vec<String>>,
    /// The writing measure (S189): a fixed passage rewritten at length, checked in code. None until
    /// measured, as for a model measured before it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writing: Option<Writing>,
    /// The context its host serves it at whatever a call asks for, in tokens (S325): what an
    /// OpenAI-compatible server (SGLang, vLLM) declares, fixed when the server started. None on a host
    /// that loads a model at the size each call asks for (Ollama), where more would cost its memory,
    /// and for a model measured before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub served_context: Option<u32>,
}

/// What the writing measure found (S189, `assumption`: what the measure is): whether the rewrite was in
/// English, at length and ended whole, how fast it wrote, and why it failed, in plain words, when it did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Writing {
    pub passed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_per_second: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

fn one_slot() -> u32 {
    1
}

impl Abilities {
    /// The room one call has for its prompt and its reply, in tokens (S325): what the host serves the
    /// model at, where that is fixed, and never less than what it is asked to read in one go. The
    /// writing call may fill it; a reading is still cut into parts of [`Abilities::context_length`].
    pub fn room(&self) -> u32 {
        self.served_context
            .map_or(self.context_length, |s| s.max(self.context_length))
    }

    /// Whether these measurements fit a role (Models-and-Hosts.md, Roles and routing).
    pub fn fits(&self, role: Role) -> bool {
        let reads = self.context_length >= MIN_READING_CONTEXT;
        match role {
            Role::Planner => reads && self.format_schemas,
            Role::PartReader => reads,
            Role::Extractor | Role::Summariser => self.format_schemas,
            Role::Checker => reads && self.format_schemas,
            Role::Drafter => {
                reads && self.format_schemas && self.writing.as_ref().is_some_and(|w| w.passed)
            }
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
    /// Hosts Private material is held from until the person agrees ([`Pool::hold_private`]), by id.
    held: BTreeSet<String>,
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

    /// The pin a role goes by: its own, or for a drafter with none, the planner and answerer's, when
    /// that model passed the writing measure (S341). The person chose that model to answer them, so
    /// it writes their drafts too, before a model that only writes faster.
    fn pin_of(&self, role: Role) -> Option<&(String, String)> {
        self.pins.get(&role).or_else(|| {
            let with_planner = self.pins.get(&Role::Planner)?;
            (role == Role::Drafter && self.fits_on(with_planner, Role::Drafter))
                .then_some(with_planner)
        })
    }

    /// Whether the model a pin names is in the pool and measured to fit a role.
    fn fits_on(&self, (host_id, model): &(String, String), role: Role) -> bool {
        self.hosts
            .iter()
            .filter(|h| &h.config.id == host_id)
            .flat_map(|h| &h.models)
            .any(|m| &m.name == model && m.abilities.as_ref().is_some_and(|a| a.fits(role)))
    }

    /// Whether the drafter goes to this model because the planner and answerer is pinned to it, the
    /// drafter having no pin of its own (S341): what a list of the hosts says beside the model.
    pub fn drafts_with_planner(&self, host_id: &str, model: &str) -> bool {
        !self.pins.contains_key(&Role::Drafter)
            && self
                .pin_of(Role::Drafter)
                .is_some_and(|(h, m)| h == host_id && m == model)
    }

    /// Holds Private material from a host, whatever its trust (S132): one reached over plain HTTP
    /// through the app's own tailnet connection, until the person has agreed to that connection's
    /// warning for it. Public and Confidential material go to it as before.
    pub fn hold_private(&mut self, host_id: &str) {
        self.held.insert(host_id.to_string());
    }

    /// Whether a host may read material at `level` now: [`Sensitivity::allows`], and for Private
    /// material not a host it is held from ([`Pool::hold_private`]).
    pub fn allows(&self, level: Sensitivity, host: &HostConfig) -> bool {
        level.allows(host) && !(level == Sensitivity::Private && self.held.contains(&host.id))
    }

    /// The host and model for a role, for a caller that passes no level: any host in the pool.
    /// The person's pin when its host and model are in the pool; otherwise a measured model that
    /// fits, preferring one already loaded, then the earlier host. Unmeasured and remote models
    /// are never chosen; `None` means nothing fits. Material with a level goes through
    /// [`Pool::route_for`].
    pub fn route(&self, role: Role) -> Option<(HostConfig, String)> {
        self.route_among(role, |_| true)
    }

    /// The host and model for a role and material at `level`, as [`Pool::route`] but only among
    /// hosts the level allows ([`Pool::allows`]). A pin to a host the level does not allow
    /// is passed over. When models fit only on hosts the level does not allow, it says so and
    /// names the fix: for Private material held from a trusted host until the person agrees to the
    /// warning about the app's own tailnet connection, that host and the warning.
    pub fn route_for(
        &self,
        role: Role,
        level: Sensitivity,
    ) -> Result<(HostConfig, String), ModelsError> {
        if let Some(found) = self.route_among(role, |h| self.allows(level, h)) {
            return Ok(found);
        }
        Err(match (self.route(role), level) {
            (None, _) | (Some(_), Sensitivity::Public) => ModelsError::NoModelForRole { role },
            (Some((refused, model)), Sensitivity::Private) => {
                match self.route_among(role, |h| level.allows(h)) {
                    Some((waiting, _)) => ModelsError::PrivateWaitsForYes {
                        role,
                        address: waiting
                            .host_port()
                            .map_or_else(|_| waiting.base_url.clone(), |hp| hp.to_string()),
                        id: waiting.id,
                    },
                    None => ModelsError::NoTrustedHost {
                        role,
                        model,
                        address: refused
                            .host_port()
                            .map_or_else(|_| refused.base_url.clone(), |hp| hp.to_string()),
                        some_trusted: self.hosts.iter().any(|h| self.allows(level, &h.config)),
                    },
                }
            }
            (Some(_), Sensitivity::Confidential) => ModelsError::NoHostForConfidential { role },
        })
    }

    /// The host and model for a role at `level`, as [`Pool::route_for`], but kept on `host` while the level
    /// allows it and it holds a measured model that fits, its loaded one first (S013: a chat's later turns
    /// go where it began). A pin still wins.
    pub fn route_keeping(
        &self,
        role: Role,
        level: Sensitivity,
        host: &str,
    ) -> Result<(HostConfig, String), ModelsError> {
        if self.pin_of(role).is_none()
            && let Some(h) = self
                .hosts
                .iter()
                .find(|h| h.config.id == host && self.allows(level, &h.config))
            && let Some(m) = best_on(h, role)
        {
            return Ok((h.config.clone(), m.name.clone()));
        }
        self.route_for(role, level)
    }

    /// Every host a role's work can be spread across at `level`: the host [`Pool::route_for`] picks
    /// first, then each other allowed host with a measured model that fits, its loaded one first. A
    /// role the person pinned goes only to the pin.
    pub fn spread_for(&self, role: Role, level: Sensitivity) -> Vec<(HostConfig, String)> {
        let Ok(first) = self.route_for(role, level) else {
            return Vec::new();
        };
        if self.pin_of(role).is_some() {
            return vec![first];
        }
        let mut out = vec![first];
        for h in self.hosts.iter().filter(|h| self.allows(level, &h.config)) {
            if out.iter().any(|(c, _)| c.id == h.config.id) {
                continue;
            }
            let mut best: Option<&PoolModel> = None;
            for m in &h.models {
                let fits =
                    !is_remote_model(&m.name) && m.abilities.as_ref().is_some_and(|a| a.fits(role));
                if fits && best.is_none_or(|b| m.loaded && !b.loaded) {
                    best = Some(m);
                }
            }
            if let Some(m) = best {
                out.push((h.config.clone(), m.name.clone()));
            }
        }
        out
    }

    fn route_among(
        &self,
        role: Role,
        allowed: impl Fn(&HostConfig) -> bool,
    ) -> Option<(HostConfig, String)> {
        if let Some((host_id, model)) = self.pin_of(role)
            && !is_remote_model(model)
            && let Some(h) = self.hosts.iter().find(|h| &h.config.id == host_id)
            && allowed(&h.config)
            && h.models.iter().any(|m| &m.name == model)
        {
            return Some((h.config.clone(), model.clone()));
        }
        let mut best: Option<(&PoolHost, &PoolModel)> = None;
        // The drafter is the model that writes fastest of those that pass the writing measure (S189).
        let writes = |m: &PoolModel| {
            m.abilities
                .as_ref()
                .and_then(|a| a.writing.as_ref())
                .and_then(|w| w.tokens_per_second)
                .unwrap_or(0.0)
        };
        for h in self.hosts.iter().filter(|h| allowed(&h.config)) {
            for m in &h.models {
                let fits =
                    !is_remote_model(&m.name) && m.abilities.as_ref().is_some_and(|a| a.fits(role));
                let better = match role {
                    Role::Drafter => best.is_none_or(|(_, b)| writes(m) > writes(b)),
                    _ => best.is_none_or(|(_, b)| m.loaded && !b.loaded),
                };
                if fits && better {
                    best = Some((h, m));
                }
            }
        }
        best.map(|(h, m)| (h.config.clone(), m.name.clone()))
    }
}

/// A host's measured model that fits a role, its loaded one first.
fn best_on(h: &PoolHost, role: Role) -> Option<&PoolModel> {
    let mut best: Option<&PoolModel> = None;
    for m in &h.models {
        let fits = !is_remote_model(&m.name) && m.abilities.as_ref().is_some_and(|a| a.fits(role));
        if fits && best.is_none_or(|b| m.loaded && !b.loaded) {
            best = Some(m);
        }
    }
    best
}

/// `8192` as `8,192`.
fn thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(id: &str) -> HostConfig {
        HostConfig {
            id: id.into(),
            base_url: format!("http://{id}:11434"),
            trusted_for_private: false,
            api_key: None,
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
            parallel_slots: 1,
            efforts: None,
            writing: None,
            tokens_per_second_at_once: None,
            served_context: None,
        }
    }

    #[test]
    fn a_role_spreads_across_every_allowed_host_with_a_fitting_model_unless_pinned() {
        let mut p = Pool::new();
        let trusted = |id: &str| HostConfig {
            trusted_for_private: true,
            ..host(id)
        };
        p.add_host(trusted("spark-1"));
        p.add_model("spark-1", "qwen3.8:27b", Some(good()));
        p.add_host(trusted("spark-2"));
        p.add_model("spark-2", "qwen3.8:27b", Some(good()));
        p.add_host(host("lan-box"));
        p.add_model("lan-box", "qwen3.8:27b", Some(good()));
        p.add_host(trusted("mac"));
        p.add_model("mac", "unmeasured:1b", None);
        let ids =
            |v: Vec<(HostConfig, String)>| v.into_iter().map(|(c, _)| c.id).collect::<Vec<_>>();
        assert_eq!(
            ids(p.spread_for(Role::Extractor, Sensitivity::Private)),
            ["spark-1", "spark-2"],
            "trusted and measured only, the first pick first"
        );
        p.pin(Role::Extractor, "spark-2", "qwen3.8:27b");
        assert_eq!(
            ids(p.spread_for(Role::Extractor, Sensitivity::Private)),
            ["spark-2"]
        );
    }

    #[test]
    fn a_chats_later_turns_keep_their_host_while_it_fits_and_a_pin_still_wins() {
        let mut p = Pool::new();
        p.add_host(host("spark"));
        p.add_model("spark", "qwen3.8:27b", Some(good()));
        p.add_host(HostConfig {
            trusted_for_private: true,
            ..host("mac")
        });
        p.add_model("mac", "qwen3.8:27b", Some(good()));
        p.set_loaded("mac", &["qwen3.8:27b".to_string()]);
        let on = |r: Result<(HostConfig, String), ModelsError>| r.expect("routes").0.id;
        assert_eq!(
            on(p.route_for(Role::Planner, Sensitivity::Public)),
            "mac",
            "loaded first"
        );
        assert_eq!(
            on(p.route_keeping(Role::Planner, Sensitivity::Public, "spark")),
            "spark",
            "kept where the chat began"
        );
        assert_eq!(
            on(p.route_keeping(Role::Planner, Sensitivity::Private, "spark")),
            "mac",
            "not kept on a host the level does not allow"
        );
        assert_eq!(
            on(p.route_keeping(Role::Planner, Sensitivity::Public, "gone")),
            "mac"
        );
        p.add_host(host("tiny"));
        p.add_model(
            "tiny",
            "small:1b",
            Some(Abilities {
                context_length: 2048,
                ..good()
            }),
        );
        assert_eq!(
            on(p.route_keeping(Role::Planner, Sensitivity::Public, "tiny")),
            "mac",
            "not kept on a host whose model no longer fits"
        );
        p.pin(Role::Planner, "mac", "qwen3.8:27b");
        assert_eq!(
            on(p.route_keeping(Role::Planner, Sensitivity::Public, "spark")),
            "mac"
        );
    }

    #[test]
    fn one_measured_model_serves_every_role() {
        let mut p = Pool::new();
        p.add_host(host("spark"));
        p.add_model("spark", "qwen3.8:27b", Some(good()));
        // Every role but the drafter, which needs a writing measure the model passed (S189).
        for r in Role::ALL.into_iter().filter(|r| *r != Role::Drafter) {
            assert_eq!(p.route(r).map(|(_, m)| m).as_deref(), Some("qwen3.8:27b"));
        }
        assert_eq!(p.route(Role::Drafter), None);
    }

    /// S325: a call's room is the size its host serves the model at, where that is fixed, and what the
    /// model reads in one go elsewhere; a model measured before the served size was kept reads back
    /// with none.
    #[test]
    fn a_calls_room_is_the_size_its_host_serves_the_model_at() {
        let served = Abilities {
            tokens_per_second_at_once: None,
            served_context: Some(262_144),
            ..good()
        };
        assert_eq!(served.context_length, 32_768);
        assert_eq!(served.room(), 262_144);
        assert_eq!(good().room(), 32_768);
        let mut before = serde_json::to_value(good()).unwrap();
        assert!(before.get("served_context").is_none());
        before["context_length"] = serde_json::json!(8_192);
        let before: Abilities = serde_json::from_value(before).unwrap();
        assert_eq!((before.served_context, before.room()), (None, 8_192));
    }

    /// S189: the drafter is the model that writes fastest of those that pass the writing measure; one
    /// that failed it, or was never measured, is never the drafter; a pin wins.
    #[test]
    fn the_drafter_writes_fastest_of_those_that_pass_the_writing_measure() {
        let writes = |passed: bool, tps: f32| Abilities {
            writing: Some(Writing {
                passed,
                tokens_per_second: Some(tps),
                why: (!passed).then(|| "its rewrite was too short".into()),
            }),
            ..good()
        };
        let mut p = Pool::new();
        p.add_host(host("a"));
        p.add_host(host("b"));
        p.add_host(host("c"));
        p.add_model("a", "slow", Some(writes(true, 12.0)));
        p.add_model("b", "fast", Some(writes(true, 40.0)));
        p.add_model("c", "fails", Some(writes(false, 90.0)));
        assert_eq!(
            p.route(Role::Drafter).map(|(_, m)| m).as_deref(),
            Some("fast")
        );
        p.pin(Role::Drafter, "a", "slow");
        assert_eq!(
            p.route(Role::Drafter).map(|(_, m)| m).as_deref(),
            Some("slow")
        );
        assert_eq!(Role::from_key("drafter"), Some(Role::Drafter));
    }

    /// S341: a drafter with no pin of its own goes where the planner and answerer is pinned, when that
    /// model passed the writing measure, and only there; its own pin wins; a planner's model that
    /// failed the measure leaves the drafter to the fastest writer.
    #[test]
    fn an_unpinned_drafter_follows_the_planners_pin() {
        let writes = |passed: bool, tps: f32| Abilities {
            writing: Some(Writing {
                passed,
                tokens_per_second: Some(tps),
                why: (!passed).then(|| "its rewrite was too short".into()),
            }),
            ..good()
        };
        let mut p = Pool::new();
        p.add_host(host("chosen"));
        p.add_host(host("quick"));
        p.add_host(host("poor"));
        p.add_model("chosen", "strong", Some(writes(true, 40.0)));
        p.add_model("quick", "fast", Some(writes(true, 160.0)));
        p.add_model("poor", "fails", Some(writes(false, 90.0)));
        let drafter = |p: &Pool| p.route(Role::Drafter).map(|(_, m)| m);
        assert_eq!(drafter(&p).as_deref(), Some("fast"));
        assert!(!p.drafts_with_planner("chosen", "strong"));

        p.pin(Role::Planner, "chosen", "strong");
        assert_eq!(drafter(&p).as_deref(), Some("strong"));
        assert!(p.drafts_with_planner("chosen", "strong"));
        assert!(!p.drafts_with_planner("quick", "fast"));
        // Only there: a draft's writing is not spread to the quicker host.
        let spread = p.spread_for(Role::Drafter, Sensitivity::Public);
        assert_eq!(spread.len(), 1);
        assert_eq!(spread[0].1, "strong");

        // Its own pin wins, and is then no longer the planner's.
        p.pin(Role::Drafter, "quick", "fast");
        assert_eq!(drafter(&p).as_deref(), Some("fast"));
        assert!(!p.drafts_with_planner("chosen", "strong"));
        p.unpin(Role::Drafter);

        // A planner's model that failed the writing measure does not draft.
        p.pin(Role::Planner, "poor", "fails");
        assert_eq!(drafter(&p).as_deref(), Some("fast"));
        assert!(!p.drafts_with_planner("poor", "fails"));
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

    fn at(id: &str, url: &str, trusted: bool) -> HostConfig {
        HostConfig {
            id: id.into(),
            base_url: url.into(),
            trusted_for_private: trusted,
            api_key: None,
        }
    }

    #[test]
    fn private_material_goes_only_to_trusted_hosts() {
        use cc_catalogue::Catalogued;
        let mut p = Pool::new();
        p.add_host(at("spark", "http://100.64.0.7:31434", false));
        p.add_model("spark", "big", Some(good()));
        p.set_loaded("spark", &["big".to_string()]);
        let err = p
            .route_for(Role::Planner, Sensitivity::Private)
            .unwrap_err();
        assert_eq!(err.entry().problem, "models/no-trusted-host");
        assert_eq!(
            err.entry().words(),
            "No model host is trusted with Private projects. big on 100.64.0.7:31434 was not asked. \
             Tick Trust with Private projects on a host in Settings, Models, or add a model on this computer."
        );
        // A tailnet address may read Confidential and Public material.
        assert_eq!(
            p.route_for(Role::Planner, Sensitivity::Confidential)
                .unwrap()
                .0
                .id,
            "spark"
        );
        assert_eq!(
            p.route_for(Role::Planner, Sensitivity::Public)
                .unwrap()
                .0
                .id,
            "spark"
        );

        // A model on this machine takes Private material, though the other is loaded and pinned.
        p.add_host(at("here", "http://localhost:11434", true));
        p.add_model("here", "small", Some(good()));
        p.pin(Role::Planner, "spark", "big");
        assert_eq!(
            p.route_for(Role::Planner, Sensitivity::Private)
                .unwrap()
                .0
                .id,
            "here"
        );
        assert_eq!(
            p.route(Role::Planner).unwrap().0.id,
            "spark",
            "no level: the pin wins"
        );
    }

    #[test]
    fn confidential_material_needs_a_private_network_https_or_trust() {
        let mut p = Pool::new();
        p.add_host(at("far", "http://models.example.org:11434", false));
        p.add_model("far", "m", Some(good()));
        assert!(matches!(
            p.route_for(Role::Extractor, Sensitivity::Confidential),
            Err(ModelsError::NoHostForConfidential { .. })
        ));
        p.add_host(at("tls", "https://models.example.org", false));
        p.add_model("tls", "m", Some(good()));
        assert_eq!(
            p.route_for(Role::Extractor, Sensitivity::Confidential)
                .unwrap()
                .0
                .id,
            "tls"
        );
        assert!(matches!(
            Pool::new().route_for(Role::Extractor, Sensitivity::Private),
            Err(ModelsError::NoModelForRole { .. })
        ));
        assert_eq!(
            Sensitivity::default(),
            Sensitivity::Private,
            "unlabelled counts as Private"
        );
    }
    /// S132: Private material is held from a trusted host until the person agrees, and from no other
    /// level; the refusal names the host that waits.
    #[test]
    fn private_material_is_held_from_a_host_until_the_person_agrees() {
        let mut p = Pool::new();
        p.add_host(HostConfig {
            trusted_for_private: true,
            ..host("spark")
        });
        p.add_model("spark", "big:36b", Some(good()));
        assert!(p.route_for(Role::Planner, Sensitivity::Private).is_ok());

        p.hold_private("spark");
        let spark = p.hosts().next().cloned().unwrap();
        assert!(!p.allows(Sensitivity::Private, &spark));
        assert!(p.allows(Sensitivity::Confidential, &spark));
        assert!(p.allows(Sensitivity::Public, &spark));
        assert_eq!(
            p.route_for(Role::Planner, Sensitivity::Private),
            Err(ModelsError::PrivateWaitsForYes {
                role: Role::Planner,
                id: "spark".into(),
                address: "spark:11434".into(),
            })
        );
        assert!(p.spread_for(Role::Planner, Sensitivity::Private).is_empty());
        assert!(
            p.route_keeping(Role::Planner, Sensitivity::Private, "spark")
                .is_err()
        );
        assert!(
            p.route_for(Role::Planner, Sensitivity::Confidential)
                .is_ok()
        );
        // A pin to it does not carry Private material past the hold.
        p.pin(Role::Planner, "spark", "big:36b");
        assert!(p.route_for(Role::Planner, Sensitivity::Private).is_err());

        // Another trusted host takes the Private material meanwhile.
        p.add_host(HostConfig {
            trusted_for_private: true,
            ..host("here")
        });
        p.add_model("here", "small:4b", Some(good()));
        assert_eq!(
            p.route_for(Role::Planner, Sensitivity::Private)
                .map(|(h, _)| h.id),
            Ok("here".into())
        );
    }
}
