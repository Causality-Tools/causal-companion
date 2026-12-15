//! The host registry (S010): the model hosts the person added and what each model measured, kept in
//! the person's file through the store's SQL surface. Adding a host also allows it in the egress
//! gateway, by exact host and port; removing one never touches the models on it.

use crate::{
    Abilities, ApiKey, DecisionCapability, DecisionModel, DecisionRole, DecisionRoute, Effort,
    Held, HostConfig, HostKind, MEASURE_ROLE, ModelClient, ModelsError, OllamaClient,
    OllamaSystemOne, OpenAiClient, Pool, Probe, Question, ResponseCache, Role, Served,
    is_remote_model, must_be_listed, normalise_base_url, probe_telling, route_decision,
};
use cc_egress::{EgressError, Gateway, HostPort};
use cc_store::{Migrations, PersonStore, Val};
use serde::{Deserialize, Serialize};

/// The tables this crate owns in the person's file. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "models",
    &[
        "CREATE TABLE model_host (
            id TEXT PRIMARY KEY CHECK (length(trim(id)) > 0),
            base_url TEXT NOT NULL UNIQUE,
            trusted_for_private INTEGER NOT NULL DEFAULT 0,
            plain_http_accepted INTEGER NOT NULL DEFAULT 0,
            ollama_version TEXT,
            added_at INTEGER NOT NULL
        );
        CREATE TABLE model_measure (
            host_id TEXT NOT NULL REFERENCES model_host(id) ON DELETE CASCADE,
            model TEXT NOT NULL,
            digest TEXT NOT NULL,
            ollama_version TEXT NOT NULL,
            abilities TEXT NOT NULL,
            notes TEXT NOT NULL,
            measured_at INTEGER NOT NULL,
            PRIMARY KEY (host_id, model, digest, ollama_version)
        );",
        // A measurement that failed, so the person is told why a model is not used and can measure
        // it again; a later measurement that succeeds removes it.
        "CREATE TABLE model_measure_failure (
            host_id TEXT NOT NULL REFERENCES model_host(id) ON DELETE CASCADE,
            model TEXT NOT NULL,
            why TEXT NOT NULL CHECK (length(trim(why)) > 0),
            failed_at INTEGER NOT NULL,
            PRIMARY KEY (host_id, model)
        );",
        // What serves at the address (ADR 0064): Ollama, or an OpenAI-compatible server (SGLang,
        // vLLM). `ollama_version` holds whichever server's version.
        "ALTER TABLE model_host ADD COLUMN kind TEXT NOT NULL DEFAULT 'ollama'
            CHECK (kind IN ('ollama', 'openai'));",
        // The server's API key (S133), sent only to this host; the person file is encrypted.
        "ALTER TABLE model_host ADD COLUMN api_key TEXT
            CHECK (api_key IS NULL OR length(api_key) > 0);",
        // The person's pins (S013): this role always goes to this model on this host.
        "CREATE TABLE role_pin (
            role TEXT PRIMARY KEY CHECK (length(trim(role)) > 0),
            host_id TEXT NOT NULL REFERENCES model_host(id) ON DELETE CASCADE,
            model TEXT NOT NULL CHECK (length(trim(model)) > 0),
            pinned_at INTEGER NOT NULL
        );",
        // The person's thinking effort for a model on a host; none kept means the host's default.
        "CREATE TABLE model_effort (
            host_id TEXT NOT NULL REFERENCES model_host(id) ON DELETE CASCADE,
            model TEXT NOT NULL CHECK (length(trim(model)) > 0),
            effort TEXT NOT NULL CHECK (length(trim(effort)) > 0),
            PRIMARY KEY (host_id, model)
        );",
        // The person's yes to the warning about the app's own tailnet connection (S132): Private
        // material may reach this host over plain HTTP through it. Asked once, kept with the host.
        "ALTER TABLE model_host ADD COLUMN private_through_tailnet INTEGER NOT NULL DEFAULT 0;",
        // What a host serves for a decision model (S359): kept while its digest and the host's runtime
        // are unchanged, so an ordinary start probes nothing.
        "CREATE TABLE decision_capability (
            host_id TEXT NOT NULL REFERENCES model_host(id) ON DELETE CASCADE,
            model TEXT NOT NULL CHECK (length(trim(model)) > 0),
            record TEXT NOT NULL,
            tested_at INTEGER NOT NULL,
            PRIMARY KEY (host_id, model)
        );",
    ],
);

/// A model on a host, as the person sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelView {
    pub name: String,
    pub size: u64,
    pub digest: String,
    pub loaded: bool,
    /// The latest measurement for this digest on this Ollama version, if probed.
    pub abilities: Option<Abilities>,
    /// When it has no measurement and its last one failed: why, in a few plain words ("it timed
    /// out"), from [`ModelsError::measure_failure`].
    pub problem: Option<String>,
}

/// A host, as the person sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostView {
    pub id: String,
    pub base_url: String,
    pub trusted_for_private: bool,
    /// Trusted, and Private material is not sent to it yet (S132): it is reached over plain HTTP
    /// through the app's own tailnet connection just now, and the person has not agreed to that
    /// connection's warning for it ([`ModelsError::PreviewConnectionRisk`]).
    #[serde(default)]
    pub private_waits: bool,
    /// The host has an API key set. The key itself never leaves the person file.
    #[serde(default)]
    pub has_api_key: bool,
    /// What serves there.
    #[serde(default)]
    pub kind: HostKind,
    pub version: Option<String>,
    pub models: Vec<ModelView>,
    /// Why the host could not be read just now, in plain words.
    pub problem: Option<String>,
}

/// What the add-host check found at an address, with nothing saved (S121): the host as adding it would
/// show it, and its id when it is already in the pool.
#[derive(Debug, Clone, PartialEq)]
pub struct HostCheck {
    pub view: HostView,
    pub in_pool: Option<String>,
}

/// A short stable id from a host's address: `localhost-11434`, `100-79-174-118-31434`.
pub fn host_id_for(url: &str) -> Result<String, ModelsError> {
    let hp = HostPort::from_url(url)?;
    let host: String = hp
        .host
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    Ok(format!("{host}-{}", hp.port))
}

/// A quick judgement of plain HTTP without a lookup, for wording and display: `None` for HTTPS,
/// this machine, private and tailnet addresses, and names that look local. A name is only a hint:
/// whether to ask is decided by [`plain_http_risk_resolved`], which resolves it.
pub fn plain_http_risk(url: &str) -> Result<Option<ModelsError>, ModelsError> {
    let hp = HostPort::from_url(url)?;
    if is_https(url) || hp.is_loopback() {
        return Ok(None);
    }
    let private = match hp.ip() {
        Some(_) => hp.is_private_network(),
        None => {
            !hp.host.contains('.')
                || [".local", ".lan", ".internal", ".home.arpa", ".ts.net"]
                    .iter()
                    .any(|s| hp.host.ends_with(s))
        }
    };
    Ok((!private).then(|| ModelsError::PlainHttpRisk {
        address: hp.to_string(),
    }))
}

/// The risk of plain HTTP to this address (Models-and-Hosts.md, Adding a host): `None`
/// for HTTPS, or when every address the host resolves to is this machine or a private network
/// (RFC 1918, link-local, 100.64.0.0/10, IPv6 unique local); otherwise the risk, to ask about. A
/// name that does not resolve is asked about too.
pub async fn plain_http_risk_resolved(url: &str) -> Result<Option<ModelsError>, ModelsError> {
    let hp = HostPort::from_url(url)?;
    if is_https(url) {
        return Ok(None);
    }
    let private = cc_egress::guard::resolves_privately(&hp)
        .await
        .unwrap_or(false);
    Ok(plain_http_risk_of(&hp, private))
}

/// [`plain_http_risk_resolved`] for adding a host: a name no lookup finds (a tailnet name while
/// Tailscale is not running here, say) is [`ModelsError::HostNotFound`], before anything is asked.
/// A name this computer's own lookup does not find and the app's own tailnet connection does (S131)
/// is a peer on the person's tailnet: nothing is asked about plain HTTP, and it is reached through
/// that connection.
async fn plain_http_risk_to_add(
    gateway: &Gateway,
    url: &str,
) -> Result<Option<ModelsError>, ModelsError> {
    let hp = HostPort::from_url(url)?;
    let private = match cc_egress::guard::resolves_privately(&hp).await {
        Err(EgressError::NotFound { .. }) if gateway.finds_through_tailnet(&hp).await => true,
        Err(EgressError::NotFound { .. }) => return Err(crate::not_found(url)),
        found => found.unwrap_or(false),
    };
    if is_https(url) {
        return Ok(None);
    }
    Ok(plain_http_risk_of(&hp, private))
}

fn is_https(url: &str) -> bool {
    url.trim().to_ascii_lowercase().starts_with("https://")
}

fn plain_http_risk_of(hp: &HostPort, private: bool) -> Option<ModelsError> {
    (!private).then(|| ModelsError::PlainHttpRisk {
        address: hp.to_string(),
    })
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The registry over the person's file and the gateway.
pub struct Hosts<'s> {
    store: &'s PersonStore,
    gateway: Gateway,
    cache: Option<ResponseCache>,
}

impl<'s> Hosts<'s> {
    /// Opens the registry, running this crate's migrations, and allows every saved host in the
    /// gateway.
    pub fn open(store: &'s PersonStore, gateway: Gateway) -> Result<Self, ModelsError> {
        store.migrate(MIGRATIONS)?;
        let hosts = Self {
            store,
            gateway,
            cache: None,
        };
        for c in hosts.configs()? {
            hosts.gateway.allow_model_host(c.host_port()?);
        }
        for agreed in hosts.agreed_through_tailnet()? {
            hosts.gateway.agree_private_through_tailnet(agreed);
        }
        Ok(hosts)
    }

    /// The hosts the person has agreed may be sent Private material over plain HTTP through the
    /// app's own tailnet connection (S132).
    fn agreed_through_tailnet(&self) -> Result<Vec<HostPort>, ModelsError> {
        let rows = self.store.db().rows(
            "SELECT base_url FROM model_host WHERE private_through_tailnet = 1",
            &[],
        )?;
        rows.iter()
            .map(|r| Ok(HostPort::from_url(r.text(0)?)?))
            .collect()
    }

    /// The same registry, its clients answered from `cache` where they can be (S153).
    pub fn with_cache(mut self, cache: ResponseCache) -> Self {
        self.cache = Some(cache);
        self
    }

    /// Every saved host, in the order added: hosts added within one second by the order their rows
    /// were written (rowid), never by id, which is the address and port.
    pub fn configs(&self) -> Result<Vec<HostConfig>, ModelsError> {
        let rows = self.store.db().rows(
            "SELECT id, base_url, trusted_for_private, api_key FROM model_host ORDER BY added_at, rowid",
            &[],
        )?;
        rows.iter()
            .map(|r| {
                Ok(HostConfig {
                    id: r.text(0)?.to_string(),
                    base_url: r.text(1)?.to_string(),
                    trusted_for_private: r.bool(2)?,
                    api_key: r.opt_text(3)?.map(|k| ApiKey(k.to_string())),
                })
            })
            .collect()
    }

    pub fn config(&self, id: &str) -> Result<HostConfig, ModelsError> {
        self.configs()?
            .into_iter()
            .find(|c| c.id == id)
            .ok_or_else(|| ModelsError::NoSuchHost { id: id.to_string() })
    }

    /// Marks a host as trusted with Private material, or not. This machine is trusted when added;
    /// any other host only when the person marks it.
    ///
    /// A host reached over plain HTTP through the app's own tailnet connection is trusted only with
    /// the person's yes to that connection's warning (S132): without `agreed` it is refused with
    /// [`ModelsError::PreviewConnectionRisk`], the warning, and nothing is changed. The yes is kept
    /// with the host, so it is asked once: taking the trust away keeps it, removing the host does not.
    pub async fn set_trusted(
        &self,
        id: &str,
        trusted: bool,
        agreed: bool,
    ) -> Result<(), ModelsError> {
        let config = self.config(id)?;
        if trusted && agreed {
            self.store.db().exec(
                "UPDATE model_host SET private_through_tailnet = 1 WHERE id = ?1",
                &[Val::from(id)],
            )?;
            self.gateway
                .agree_private_through_tailnet(config.host_port()?);
        } else if trusted && self.gateway.holds_private_from(&config.base_url).await {
            return Err(ModelsError::PreviewConnectionRisk {
                address: config.host_port()?.to_string(),
            });
        }
        self.store.db().exec(
            "UPDATE model_host SET trusted_for_private = ?1 WHERE id = ?2",
            &[Val::from(trusted), Val::from(id)],
        )?;
        Ok(())
    }

    /// Whether Private material waits for the person's yes before it is sent to this host (S132):
    /// it is trusted, and reached over plain HTTP through the app's own tailnet connection just now,
    /// with that connection's warning not yet agreed to for it.
    pub async fn private_waits(&self, config: &HostConfig) -> bool {
        config.trusted_for_private && self.gateway.holds_private_from(&config.base_url).await
    }

    /// Sets a saved host's API key, or removes it with `None` (S133).
    pub fn set_api_key(&self, id: &str, key: Option<&ApiKey>) -> Result<(), ModelsError> {
        let changed = self.store.db().exec(
            "UPDATE model_host SET api_key = ?1 WHERE id = ?2",
            &[
                key.map_or(Val::Null, |k| Val::from(k.expose())),
                Val::from(id),
            ],
        )?;
        if changed == 0 {
            return Err(ModelsError::NoSuchHost { id: id.to_string() });
        }
        Ok(())
    }

    /// The person's pins: each role pinned, with its host and model, in role order.
    pub fn pins(&self) -> Result<Vec<(Role, String, String)>, ModelsError> {
        let rows = self
            .store
            .db()
            .rows("SELECT role, host_id, model FROM role_pin", &[])?;
        let mut pins = Vec::new();
        for r in rows {
            if let Some(role) = Role::from_key(r.text(0)?) {
                pins.push((role, r.text(1)?.to_string(), r.text(2)?.to_string()));
            }
        }
        pins.sort_by_key(|(role, _, _)| *role);
        Ok(pins)
    }

    /// Pins a role to a model on a host, in place of any pin it had (S013). The model must have
    /// been measured there: the pool routes only measured models.
    pub fn pin(&self, role: Role, host_id: &str, model: &str) -> Result<(), ModelsError> {
        self.config(host_id)?;
        if self.measured(host_id, model, None)?.is_none() {
            return Err(ModelsError::PinUnmeasured {
                model: model.to_string(),
                host: host_id.to_string(),
            });
        }
        self.store.db().exec(
            "INSERT INTO role_pin (role, host_id, model, pinned_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(role) DO UPDATE SET host_id = excluded.host_id, model = excluded.model,
                pinned_at = excluded.pinned_at",
            &[
                Val::from(role.key()),
                Val::from(host_id),
                Val::from(model),
                Val::Int(now_secs()),
            ],
        )?;
        Ok(())
    }

    /// Unpins a role, so the pool routes it by measurement again. Whether it was pinned.
    pub fn unpin(&self, role: Role) -> Result<bool, ModelsError> {
        Ok(self.store.db().exec(
            "DELETE FROM role_pin WHERE role = ?1",
            &[Val::from(role.key())],
        )? > 0)
    }

    /// The person's pins for the decision roles (S359), each with its host and model, in role order.
    pub fn decision_pins(&self) -> Result<Vec<(DecisionRole, String, String)>, ModelsError> {
        let rows = self
            .store
            .db()
            .rows("SELECT role, host_id, model FROM role_pin", &[])?;
        let mut pins = Vec::new();
        for r in rows {
            if let Some(role) = DecisionRole::from_key(r.text(0)?) {
                pins.push((role, r.text(1)?.to_string(), r.text(2)?.to_string()));
            }
        }
        pins.sort_by_key(|(role, _, _)| *role);
        Ok(pins)
    }

    /// Pins a decision role to a model on a host, in place of any pin it had (S359). Only a model on the
    /// app's list of decision models, whose licence the app has read, can be pinned.
    pub fn pin_decision(
        &self,
        role: DecisionRole,
        host_id: &str,
        model: &str,
    ) -> Result<(), ModelsError> {
        self.config(host_id)?;
        must_be_listed(model)?;
        self.store.db().exec(
            "INSERT INTO role_pin (role, host_id, model, pinned_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(role) DO UPDATE SET host_id = excluded.host_id, model = excluded.model,
                pinned_at = excluded.pinned_at",
            &[
                Val::from(role.key()),
                Val::from(host_id),
                Val::from(model),
                Val::Int(now_secs()),
            ],
        )?;
        Ok(())
    }

    /// Unpins a decision role, so it goes by the list again. Whether it was pinned.
    pub fn unpin_decision(&self, role: DecisionRole) -> Result<bool, ModelsError> {
        Ok(self.store.db().exec(
            "DELETE FROM role_pin WHERE role = ?1",
            &[Val::from(role.key())],
        )? > 0)
    }

    /// What a host was found to serve for a decision model, as last tested (S359); none when it has not
    /// been tested. No host is contacted.
    pub fn decision_capability(
        &self,
        host_id: &str,
        model: &str,
    ) -> Result<Option<DecisionCapability>, ModelsError> {
        let rows = self.store.db().rows(
            "SELECT record FROM decision_capability WHERE host_id = ?1 AND model = ?2",
            &[Val::from(host_id), Val::from(model)],
        )?;
        Ok(rows
            .first()
            .and_then(|r| r.text(0).ok())
            .and_then(|t| serde_json::from_str(t).ok()))
    }

    /// The decision models these hosts hold, each with its record where one still stands for its digest
    /// and its host's runtime (S359). Made from views already read: no host is contacted here.
    pub fn held_decision_models(&self, views: &[HostView]) -> Result<Vec<Held>, ModelsError> {
        let mut held = Vec::new();
        for v in views {
            let runtime = runtime_words(v.kind, v.version.as_deref());
            for m in &v.models {
                if crate::listed(&m.name).is_none() {
                    continue;
                }
                let capability = self
                    .decision_capability(&v.id, &m.name)?
                    .filter(|c| c.stands_for(&m.digest, &runtime));
                held.push(Held {
                    host: v.id.clone(),
                    model: m.name.clone(),
                    digest: m.digest.clone(),
                    runtime: runtime.clone(),
                    capability,
                });
            }
        }
        Ok(held)
    }

    /// The decision models kept as answering on the saved hosts a pool allows at `level` (S422): from the
    /// records of their last tests, so no host is contacted.
    pub fn decision_models_kept(
        &self,
        pool: &Pool,
        level: crate::Sensitivity,
    ) -> Result<Vec<Held>, ModelsError> {
        let mut held = Vec::new();
        for c in self.configs()? {
            if !pool.allows(level, &c) {
                continue;
            }
            let rows = self.store.db().rows(
                "SELECT model, record FROM decision_capability WHERE host_id = ?1 ORDER BY model",
                &[Val::from(c.id.as_str())],
            )?;
            for r in &rows {
                let Ok(cap) = serde_json::from_str::<DecisionCapability>(r.text(1)?) else {
                    continue;
                };
                let model = r.text(0)?;
                if cap.decisions.is_yes() && crate::listed(model).is_some() {
                    held.push(Held {
                        host: c.id.clone(),
                        model: model.to_string(),
                        digest: cap.digest.clone(),
                        runtime: cap.runtime.clone(),
                        capability: Some(cap),
                    });
                }
            }
        }
        Ok(held)
    }

    /// A decision model that was seen to answer on one of these hosts, where that host could not be
    /// read just now (S372): the host and the model. It is set up and away, which is not the same as
    /// none being set up. From records kept: no host is contacted.
    pub fn decision_model_away(
        &self,
        views: &[HostView],
    ) -> Result<Option<(String, String)>, ModelsError> {
        for v in views.iter().filter(|v| v.problem.is_some()) {
            let rows = self.store.db().rows(
                "SELECT model, record FROM decision_capability WHERE host_id = ?1 ORDER BY model",
                &[Val::from(v.id.as_str())],
            )?;
            for r in &rows {
                let (Ok(model), Ok(record)) = (r.text(0), r.text(1)) else {
                    continue;
                };
                let answered = serde_json::from_str::<DecisionCapability>(record)
                    .is_ok_and(|c| c.decisions.is_yes());
                if answered && crate::listed(model).is_some() {
                    return Ok(Some((v.id.clone(), model.to_string())));
                }
            }
        }
        Ok(None)
    }

    /// Where a decision role goes among the models these hosts hold: the pin, then the list in order
    /// ([`route_decision`]).
    pub fn decision_route(
        &self,
        role: DecisionRole,
        views: &[HostView],
    ) -> Result<Option<DecisionRoute>, ModelsError> {
        Ok(route_decision(
            role,
            &self.decision_pins()?,
            &self.held_decision_models(views)?,
        ))
    }

    /// Tests what a host serves for a decision model, on made-up text, and keeps the record (S359): one
    /// request of a yes or no, a choice and a score about one state, then one for a span on its own. A
    /// reply must pass every check of the interface to count as served. Run when the person asks for the
    /// host to be measured, never at an ordinary start.
    pub async fn probe_decisions(
        &self,
        id: &str,
        model: &str,
    ) -> Result<DecisionCapability, ModelsError> {
        must_be_listed(model)?;
        // What is tested is the host: a reply kept from before proves nothing about it now.
        let client = self.client(id)?.uncached();
        let kind = client.kind();
        let version = client.check_version().await?;
        let missing = || ModelsError::ModelMissing {
            model: model.to_string(),
            host: id.to_string(),
            role: None,
        };
        // The model's identity as its host gives it: Ollama's digest and quantisation. A decision
        // server gives neither: the name it serves under stands for the digest, as in its host's
        // view. A decision service of its own is asked at its own address, and says the revision
        // it serves, which is its digest, and the precision it loaded at.
        let (digest, quantisation, protocol) = match &client {
            ModelClient::Ollama(c) => {
                let found = c
                    .tags()
                    .await?
                    .into_iter()
                    .find(|m| m.name == model)
                    .ok_or_else(missing)?;
                (
                    found.digest,
                    found.details.quantization_level,
                    crate::Protocol::SystemOne,
                )
            }
            ModelClient::OpenAi(c) => {
                let served = c
                    .models()
                    .await?
                    .into_iter()
                    .find(|m| m.id == model)
                    .ok_or_else(missing)?;
                match served.decides.is_empty() {
                    true => (model.to_string(), String::new(), crate::Protocol::SystemOne),
                    false => {
                        let service = c.decision_service().await.filter(|s| s.model == model);
                        (
                            service
                                .as_ref()
                                .map_or_else(|| model.to_string(), |s| s.revision.clone()),
                            service.and_then(|s| s.precision).unwrap_or_default(),
                            crate::Protocol::Decisions,
                        )
                    }
                }
            }
        };
        let details = client.show(model).await?;
        let runtime = runtime_words(kind, Some(&version));
        let s1 = OllamaSystemOne::over(client.clone(), model)
            .served_by(runtime.clone())
            .with_context(details.context_length.unwrap_or(crate::MIN_READING_CONTEXT))
            .speaking(protocol)
            .testing_the_host();
        let (state, decisions, span) = probe_asks();
        let served = |r: Result<crate::Answers, ModelsError>| match r {
            Ok(a) if a.values().any(|x| *x == crate::Answer::TooLong) => {
                Served::No("it said the probe's two sentences were too long".into())
            }
            Ok(_) => Served::Yes,
            // The text asked about is made up, so the host's own words can be kept: they say why.
            Err(ModelsError::HostRefused { status, said, .. }) if !said.trim().is_empty() => {
                let said: String = said.trim().chars().take(160).collect();
                Served::No(format!("the host refused it with status {status}: {said}"))
            }
            Err(e) => Served::No(e.measure_failure()),
        };
        let decisions_served = served(s1.decide(state, &decisions).await);
        let located = s1.decide(state, &span).await;
        // The unit the host counts offsets in (S364): asked on text where the units differ, an
        // accent and an emoji before the words to find. A host that answers it otherwise than at
        // the words leaves the unit unknown, and each is then tried for every span.
        let offsets = match &located {
            Ok(_) => {
                let (state, span) = probe_unit_ask();
                match s1.decide(state, &span).await {
                    Ok(a) => a.values().find_map(|x| match x {
                        crate::Answer::Locate { spans } => spans.first().map(|s| s.unit),
                        _ => None,
                    }),
                    Err(_) => None,
                }
            }
            Err(_) => None,
        };
        let record = DecisionCapability {
            digest,
            runtime,
            backend: details.runner.clone().unwrap_or_default(),
            protocol: protocol.path().to_string(),
            quantisation,
            questions: if decisions_served.is_yes() {
                decisions.len() as u32
            } else {
                0
            },
            options: if decisions_served.is_yes() { 3 } else { 0 },
            decisions: decisions_served,
            locate: served(located),
            offsets,
            context: details.context_length.unwrap_or(0),
        };
        self.store.db().exec(
            "INSERT OR REPLACE INTO decision_capability (host_id, model, record, tested_at)
             VALUES (?1, ?2, ?3, ?4)",
            &[
                Val::from(id),
                Val::from(model),
                Val::from(serde_json::to_string(&record).unwrap_or_default()),
                Val::Int(now_secs()),
            ],
        )?;
        Ok(record)
    }

    /// The thinking effort a model on a host is asked for: the person's choice, else `medium` on an
    /// OpenAI-compatible host (where the default xhigh of Qwen3.8-Flash-Next took six times as long
    /// for no fuller answer) and the model's own on Ollama, which takes no effort.
    pub fn effort_of(&self, host_id: &str, model: &str) -> Result<Effort, ModelsError> {
        let rows = self.store.db().rows(
            "SELECT effort FROM model_effort WHERE host_id = ?1 AND model = ?2",
            &[Val::from(host_id), Val::from(model)],
        )?;
        let chosen = rows
            .first()
            .and_then(|r| r.text(0).ok())
            .and_then(Effort::from_key);
        Ok(effective_effort(
            chosen,
            self.taken_efforts(host_id, model)?.as_deref(),
            self.kind(host_id)?,
        ))
    }

    /// The thinking efforts a model's server said it takes when it was last measured, by key.
    pub fn taken_efforts(
        &self,
        host_id: &str,
        model: &str,
    ) -> Result<Option<Vec<String>>, ModelsError> {
        Ok(self.measured(host_id, model, None)?.and_then(|a| a.efforts))
    }

    /// Sets the thinking effort for a model on a host (S134). Only an OpenAI-compatible host takes one.
    pub fn set_effort(
        &self,
        host_id: &str,
        model: &str,
        effort: Effort,
    ) -> Result<(), ModelsError> {
        if self.kind(host_id)? != HostKind::OpenAi {
            return Err(ModelsError::EffortNotTaken {
                host: host_id.to_string(),
            });
        }
        if effort != Effort::Model
            && let Some(taken) = self.taken_efforts(host_id, model)?
            && !taken.iter().any(|k| k == effort.key())
        {
            return Err(ModelsError::EffortNotOffered {
                host: host_id.to_string(),
                effort: effort.key().to_string(),
                taken: taken.join(", "),
            });
        }
        self.store.db().exec(
            "INSERT INTO model_effort (host_id, model, effort) VALUES (?1, ?2, ?3)
             ON CONFLICT(host_id, model) DO UPDATE SET effort = excluded.effort",
            &[
                Val::from(host_id),
                Val::from(model),
                Val::from(effort.key()),
            ],
        )?;
        Ok(())
    }

    /// A client for a model on a saved host, asking for the model's thinking effort.
    pub fn client_for(&self, id: &str, model: &str) -> Result<ModelClient, ModelsError> {
        Ok(self.client(id)?.with_effort(self.effort_of(id, model)?))
    }

    /// A client for a saved host.
    pub fn client(&self, id: &str) -> Result<ModelClient, ModelsError> {
        let config = self.config(id)?;
        Ok(self.client_of(self.kind(id)?, config))
    }

    /// What serves at a saved host.
    pub fn kind(&self, id: &str) -> Result<HostKind, ModelsError> {
        let rows = self.store.db().rows(
            "SELECT kind FROM model_host WHERE id = ?1",
            &[Val::from(id)],
        )?;
        match rows.first() {
            Some(r) => Ok(HostKind::from_key(r.text(0)?)),
            None => Err(ModelsError::NoSuchHost { id: id.to_string() }),
        }
    }

    fn client_of(&self, kind: HostKind, config: HostConfig) -> ModelClient {
        let client = match kind {
            HostKind::Ollama => {
                ModelClient::Ollama(OllamaClient::new(self.gateway.clone(), config))
            }
            HostKind::OpenAi => {
                ModelClient::OpenAi(OpenAiClient::new(self.gateway.clone(), config))
            }
        };
        match &self.cache {
            Some(cache) => client.with_cache(cache.clone()),
            None => client,
        }
    }

    /// Finds what serves at an address: Ollama answers `/api/version`; failing that, an
    /// OpenAI-compatible server lists what it serves at `/v1/models`. Neither is Ollama's own refusal.
    async fn detect(&self, config: &HostConfig) -> Result<(ModelClient, String), ModelsError> {
        let ollama = OllamaClient::new(self.gateway.clone(), config.clone());
        match ollama.check_version().await {
            Ok(version) => Ok((ModelClient::Ollama(ollama), version)),
            Err(e @ (ModelsError::NotOllama { .. } | ModelsError::HostRefused { .. })) => {
                let other = OpenAiClient::new(self.gateway.clone(), config.clone());
                match other.models().await {
                    Ok(served) if !served.is_empty() => {
                        let version = other.version().await?;
                        Ok((ModelClient::OpenAi(other), version))
                    }
                    _ => Err(match e {
                        ModelsError::HostRefused { .. } => ModelsError::NotOllama {
                            address: config.base_url.clone(),
                        },
                        e => e,
                    }),
                }
            }
            Err(e) => Err(e),
        }
    }

    /// Checks a host by its address as [`Hosts::add`] does, and saves nothing (S121, `harness
    /// check-host`): the same refusals, then what serves there and its models. The gateway allows the
    /// host only while it is read, unless it is already in the pool, which the check says.
    pub async fn check(
        &self,
        url: &str,
        accept_plain_http: bool,
        api_key: Option<ApiKey>,
    ) -> Result<HostCheck, ModelsError> {
        let base_url = normalise_base_url(url);
        if let Some(risk) = plain_http_risk_to_add(&self.gateway, &base_url).await?
            && !accept_plain_http
        {
            return Err(risk);
        }
        let hp = HostPort::from_url(&base_url)?;
        let saved = self.configs()?.into_iter().find(|c| c.base_url == base_url);
        let config = HostConfig {
            id: host_id_for(&base_url)?,
            base_url: base_url.clone(),
            trusted_for_private: hp.is_loopback(),
            api_key: api_key.or(saved.as_ref().and_then(|c| c.api_key.clone())),
        };
        self.gateway.allow_model_host(hp.clone());
        let read = match self.detect(&config).await {
            Ok((client, version)) => {
                let mut view = self.view(&client, &config).await;
                view.version.get_or_insert(version);
                Ok(view)
            }
            Err(e) => Err(e),
        };
        if saved.is_none() {
            self.gateway.remove_model_host(&hp);
        }
        Ok(HostCheck {
            view: read?,
            in_pool: saved.map(|c| c.id),
        })
    }

    /// Adds a host by its address: checks it is Ollama and new enough, lists its models, and
    /// allows it in the gateway. Plain HTTP the app cannot place on a private network is refused
    /// with [`ModelsError::PlainHttpRisk`] unless `accept_plain_http` (the person's yes). A server
    /// started with an API key is given `api_key`; adding a saved host again without one keeps its key.
    pub async fn add(
        &self,
        url: &str,
        accept_plain_http: bool,
        api_key: Option<ApiKey>,
    ) -> Result<HostView, ModelsError> {
        let base_url = normalise_base_url(url);
        let risk = plain_http_risk_to_add(&self.gateway, &base_url).await?;
        if let Some(risk) = risk.clone()
            && !accept_plain_http
        {
            return Err(risk);
        }
        let hp = HostPort::from_url(&base_url)?;
        let config = HostConfig {
            id: host_id_for(&base_url)?,
            base_url: base_url.clone(),
            trusted_for_private: hp.is_loopback(),
            api_key: None,
        };
        let saved = self.configs()?.into_iter().find(|c| c.base_url == base_url);
        let known = saved.is_some();
        let config = HostConfig {
            api_key: api_key.or(saved.and_then(|c| c.api_key)),
            ..config
        };
        self.gateway.allow_model_host(hp.clone());
        let (client, version) = match self.detect(&config).await {
            Ok(found) => found,
            Err(e) => {
                if !known {
                    self.gateway.remove_model_host(&hp);
                }
                return Err(e);
            }
        };
        self.store.db().exec(
            "INSERT INTO model_host (id, base_url, trusted_for_private, plain_http_accepted, ollama_version, added_at, kind, api_key)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET ollama_version = excluded.ollama_version, kind = excluded.kind,
                api_key = excluded.api_key",
            &[
                Val::from(&config.id),
                Val::from(&base_url),
                Val::from(config.trusted_for_private),
                Val::from(risk.is_some()),
                Val::from(&version),
                Val::Int(now_secs()),
                Val::from(client.kind().key()),
                config.api_key.as_ref().map_or(Val::Null, |k| Val::from(k.expose())),
            ],
        )?;
        Ok(self.view(&client, &config).await)
    }

    /// Every host with its models now and their measurements. A host that cannot be read is
    /// listed with the problem, never left out.
    pub async fn list(&self) -> Result<Vec<HostView>, ModelsError> {
        // Every host at once (S321): the list takes as long as its slowest host, and one that gives
        // no connection waits once, since a host's read ends at its first failure.
        let mut reads = Vec::new();
        for c in self.configs()? {
            let client = self.client_of(self.kind(&c.id)?, c.clone());
            reads.push(async move { self.view(&client, &c).await });
        }
        Ok(futures_util::future::join_all(reads).await)
    }

    /// Reads one saved host again: its version and models, or why it did not answer (S321).
    pub async fn read(&self, id: &str) -> Result<HostView, ModelsError> {
        let c = self.config(id)?;
        let client = self.client_of(self.kind(id)?, c.clone());
        Ok(self.view(&client, &c).await)
    }

    /// A saved host as the app keeps it, before it is read (S322): its address, trust and key, with no
    /// version or models yet. No host is asked.
    pub async fn as_saved(&self, id: &str) -> Result<HostView, ModelsError> {
        let c = self.config(id)?;
        Ok(HostView {
            id: c.id.clone(),
            base_url: c.base_url.clone(),
            trusted_for_private: c.trusted_for_private,
            private_waits: self.private_waits(&c).await,
            has_api_key: c.api_key.is_some(),
            kind: self.kind(id)?,
            version: None,
            models: Vec::new(),
            problem: None,
        })
    }

    /// A host as it was last read, with what the app keeps of it now (S321): its address, trust and
    /// key, as they may have changed since, and whether Private projects wait on it. No host is asked.
    pub async fn as_kept_now(&self, mut view: HostView) -> Result<HostView, ModelsError> {
        let c = self.config(&view.id)?;
        view.private_waits = self.private_waits(&c).await;
        view.base_url = c.base_url;
        view.trusted_for_private = c.trusted_for_private;
        view.has_api_key = c.api_key.is_some();
        Ok(view)
    }

    /// Removes a host and its measurements, and stops allowing it. Models on it are untouched.
    pub fn remove(&self, id: &str) -> Result<(), ModelsError> {
        let c = self.config(id)?;
        let db = self.store.db();
        db.exec(
            "DELETE FROM model_measure WHERE host_id = ?1",
            &[Val::from(id)],
        )?;
        db.exec(
            "DELETE FROM model_measure_failure WHERE host_id = ?1",
            &[Val::from(id)],
        )?;
        db.exec(
            "DELETE FROM decision_capability WHERE host_id = ?1",
            &[Val::from(id)],
        )?;
        db.exec("DELETE FROM role_pin WHERE host_id = ?1", &[Val::from(id)])?;
        db.exec(
            "DELETE FROM model_effort WHERE host_id = ?1",
            &[Val::from(id)],
        )?;
        db.exec("DELETE FROM model_host WHERE id = ?1", &[Val::from(id)])?;
        self.gateway.remove_model_host(&c.host_port()?);
        Ok(())
    }

    /// Measures a model on a host and stores the result by host, model, digest and version. A
    /// measurement that fails is recorded with why, so the model shows why it is not used (an
    /// unmeasured model is never routed) until a later measurement succeeds.
    pub async fn probe(&self, id: &str, model: &str) -> Result<Probe, ModelsError> {
        self.probe_telling(id, model, &mut |_| {}).await
    }

    /// [`Hosts::probe`], telling `tell` each measure as it starts (S423).
    pub async fn probe_telling(
        &self,
        id: &str,
        model: &str,
        tell: &mut impl FnMut(crate::Measure),
    ) -> Result<Probe, ModelsError> {
        let found = self.probe_once(id, model, tell).await;
        let db = self.store.db();
        match &found {
            Ok(_) => {
                db.exec(
                    "DELETE FROM model_measure_failure WHERE host_id = ?1 AND model = ?2",
                    &[Val::from(id), Val::from(model)],
                )?;
            }
            Err(ModelsError::NoSuchHost { .. }) => {}
            Err(e) => {
                db.exec(
                    "INSERT OR REPLACE INTO model_measure_failure (host_id, model, why, failed_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    &[
                        Val::from(id),
                        Val::from(model),
                        Val::from(e.measure_failure()),
                        Val::Int(now_secs()),
                    ],
                )?;
            }
        }
        found
    }

    async fn probe_once(
        &self,
        id: &str,
        model: &str,
        tell: &mut impl FnMut(crate::Measure),
    ) -> Result<Probe, ModelsError> {
        let client = self.client(id)?;
        let version = client.check_version().await?;
        let digest = match &client {
            ModelClient::Ollama(c) => c
                .tags()
                .await?
                .into_iter()
                .find(|m| m.name == model)
                .map(|m| m.digest),
            // A server serves the model it was started with: its name stands for its digest.
            ModelClient::OpenAi(c) => c
                .models()
                .await?
                .into_iter()
                .find(|m| m.id == model)
                .map(|m| m.id),
        }
        .ok_or_else(|| ModelsError::ModelMissing {
            model: model.to_string(),
            host: id.to_string(),
            role: None,
        })?;
        let measuring = client.for_role(MEASURE_ROLE).with_digest(digest.clone());
        let found = probe_telling(&measuring, model, tell).await?;
        let abilities = serde_json::to_string(&found.abilities).unwrap_or_default();
        self.store.db().exec(
            "INSERT OR REPLACE INTO model_measure (host_id, model, digest, ollama_version, abilities, notes, measured_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            &[
                Val::from(id),
                Val::from(model),
                Val::from(&digest),
                Val::from(&version),
                Val::from(abilities),
                Val::from(found.notes.join("\n")),
                Val::Int(now_secs()),
            ],
        )?;
        Ok(found)
    }

    /// Whether a model needs a probe: never measured for this digest on this Ollama version.
    pub fn needs_probe(
        &self,
        id: &str,
        model: &str,
        digest: &str,
        version: &str,
    ) -> Result<bool, ModelsError> {
        Ok(self.measured(id, model, Some((digest, version)))?.is_none())
    }

    /// The pool as calls are routed now: [`Hosts::pool`], with Private material held from each
    /// trusted host that waits for the person's yes ([`Hosts::private_waits`], S132). What decides
    /// it is how each host is reached just now, so it is asked each time routes are made.
    pub async fn pool_now(&self) -> Result<Pool, ModelsError> {
        let mut pool = self.pool()?;
        for c in self.configs()? {
            if self.private_waits(&c).await {
                pool.hold_private(&c.id);
            }
        }
        Ok(pool)
    }

    /// The pool from saved hosts and their latest measurements (no host is contacted).
    pub fn pool(&self) -> Result<Pool, ModelsError> {
        let mut pool = Pool::new();
        for c in self.configs()? {
            let rows = self.store.db().rows(
                "SELECT model, abilities FROM model_measure WHERE host_id = ?1 ORDER BY measured_at",
                &[Val::from(&c.id)],
            )?;
            pool.add_host(c.clone());
            for r in rows {
                let abilities = serde_json::from_str(r.text(1)?).ok();
                pool.add_model(&c.id, r.text(0)?, abilities);
            }
        }
        for (role, host_id, model) in self.pins()? {
            pool.pin(role, &host_id, &model);
        }
        Ok(pool)
    }

    fn measured(
        &self,
        id: &str,
        model: &str,
        exact: Option<(&str, &str)>,
    ) -> Result<Option<Abilities>, ModelsError> {
        let rows = match exact {
            Some((digest, version)) => self.store.db().rows(
                "SELECT abilities FROM model_measure
                 WHERE host_id = ?1 AND model = ?2 AND digest = ?3 AND ollama_version = ?4",
                &[
                    Val::from(id),
                    Val::from(model),
                    Val::from(digest),
                    Val::from(version),
                ],
            )?,
            None => self.store.db().rows(
                "SELECT abilities FROM model_measure WHERE host_id = ?1 AND model = ?2
                 ORDER BY measured_at DESC LIMIT 1",
                &[Val::from(id), Val::from(model)],
            )?,
        };
        Ok(rows
            .first()
            .and_then(|r| r.text(0).ok())
            .and_then(|t| serde_json::from_str(t).ok()))
    }

    /// Why a model's last measurement failed, if it did.
    fn measure_failed(&self, id: &str, model: &str) -> Result<Option<String>, ModelsError> {
        let rows = self.store.db().rows(
            "SELECT why FROM model_measure_failure WHERE host_id = ?1 AND model = ?2",
            &[Val::from(id), Val::from(model)],
        )?;
        Ok(rows
            .first()
            .and_then(|r| r.text(0).ok())
            .map(str::to_string))
    }

    /// One saved host with its models now and their measurements.
    pub async fn host(&self, id: &str) -> Result<HostView, ModelsError> {
        let c = self.config(id)?;
        let client = self.client(id)?;
        Ok(self.view(&client, &c).await)
    }

    async fn view(&self, client: &ModelClient, c: &HostConfig) -> HostView {
        let mut view = HostView {
            id: c.id.clone(),
            base_url: c.base_url.clone(),
            trusted_for_private: c.trusted_for_private,
            private_waits: self.private_waits(c).await,
            has_api_key: c.api_key.is_some(),
            kind: client.kind(),
            version: None,
            models: Vec::new(),
            problem: None,
        };
        let read = async {
            let version = client.check_version().await?;
            let (tags, loaded) = match client {
                ModelClient::Ollama(client) => {
                    let tags = client.tags().await?;
                    let loaded: Vec<String> = client
                        .ps()
                        .await
                        .map(|p| p.into_iter().map(|m| m.name).collect())
                        .unwrap_or_default();
                    (tags, loaded)
                }
                // What a server serves is loaded; its name stands for its digest. A decision
                // service of its own says the revision it serves, and that is its digest (S360).
                ModelClient::OpenAi(client) => {
                    let served = client.models().await?;
                    let names: Vec<String> = served.iter().map(|m| m.id.clone()).collect();
                    let service = match served.iter().any(|m| !m.decides.is_empty()) {
                        true => client.decision_service().await,
                        false => None,
                    };
                    let tags = served
                        .into_iter()
                        .map(|m| crate::ModelInfo {
                            name: m.id.clone(),
                            size: 0,
                            digest: match &service {
                                Some(s) if !m.decides.is_empty() && s.model == m.id => {
                                    s.revision.clone()
                                }
                                _ => m.id,
                            },
                            details: Default::default(),
                        })
                        .collect();
                    (tags, names)
                }
            };
            Ok::<_, ModelsError>((version, tags, loaded))
        };
        match read.await {
            Ok((version, tags, loaded)) => {
                for m in tags.into_iter().filter(|m| !is_remote_model(&m.name)) {
                    let abilities = self
                        .measured(&c.id, &m.name, Some((&m.digest, &version)))
                        .ok()
                        .flatten();
                    let problem = match abilities {
                        Some(_) => None,
                        None => self.measure_failed(&c.id, &m.name).ok().flatten(),
                    };
                    view.models.push(ModelView {
                        loaded: loaded.contains(&m.name),
                        name: m.name,
                        size: m.size,
                        digest: m.digest,
                        abilities,
                        problem,
                    });
                }
                view.version = Some(version);
            }
            Err(e) => view.problem = Some(e.to_string()),
        }
        view
    }
}

/// The effort a call asks for: the person's choice when the server takes it, else `medium` on an
/// OpenAI-compatible server that takes it, else the model's own (S134). A level an upgrade dropped
/// falls back as if none was chosen.
pub fn effective_effort(
    chosen: Option<Effort>,
    taken: Option<&[String]>,
    kind: HostKind,
) -> Effort {
    let takes =
        |e: Effort| e == Effort::Model || taken.is_none_or(|t| t.iter().any(|k| k == e.key()));
    match chosen.filter(|e| takes(*e)) {
        Some(e) => e,
        None => match kind {
            HostKind::OpenAi if takes(Effort::Medium) => Effort::Medium,
            HostKind::OpenAi | HostKind::Ollama => Effort::Model,
        },
    }
}

/// What serves at a host, for a decision's record: "ollama 0.40.22".
pub fn runtime_words(kind: HostKind, version: Option<&str>) -> String {
    match (kind, version) {
        // An OpenAI-compatible server's version names the server already ("vLLM 0.29.0").
        (HostKind::OpenAi, Some(v)) => v.to_string(),
        (_, Some(v)) => format!("{} {v}", kind.key()),
        (_, None) => kind.key().to_string(),
    }
}

/// The made-up text and questions the decision probe asks: three decisions about one state, and one span.
fn probe_asks() -> (
    &'static str,
    std::collections::BTreeMap<String, Question>,
    std::collections::BTreeMap<String, Question>,
) {
    use std::collections::BTreeMap;
    let state = "The parcel arrived two days late because the courier had the wrong address. \
                 Maria Keller signed for it on 4 March.";
    let decisions = BTreeMap::from([
        (
            "late".to_string(),
            Question::Noul {
                instructions: "Was something late?".into(),
            },
        ),
        (
            "topic".to_string(),
            Question::Choice {
                instructions: "What is this about?".into(),
                criteria: BTreeMap::from([
                    ("delivery".into(), "Parcels, post and couriers".into()),
                    ("weather".into(), "Weather".into()),
                    (
                        "unknown".into(),
                        "None of these, or it cannot be told".into(),
                    ),
                ]),
            },
        ),
        (
            "clear".to_string(),
            Question::Score {
                instructions: "How clear is the cause of the delay?".into(),
                levels: vec![
                    "no cause is given".into(),
                    "a cause is hinted at".into(),
                    "the cause is stated".into(),
                ],
            },
        ),
    ]);
    let span = BTreeMap::from([(
        "who".to_string(),
        Question::Locate {
            instructions: "The person who signed for the parcel".into(),
        },
    )]);
    (state, decisions, span)
}

/// The probe of the unit a host counts a span's offsets in: made-up text with an accent and an emoji
/// before the words to find, so that characters, UTF-8 bytes and UTF-16 units each give other numbers.
fn probe_unit_ask() -> (&'static str, std::collections::BTreeMap<String, Question>) {
    // An accent, an emoji and two Han characters before the words (S400): each unit places them
    // apart, and a non-Latin script is read.
    let state = "Zo\u{eb} at the caf\u{e9} \u{1f44d} in \u{6771}\u{4eac} noted that Maria Keller signed for the parcel.";
    let span = std::collections::BTreeMap::from([(
        "signer".to_string(),
        Question::Locate {
            instructions: "The person who signed for the parcel".into(),
        },
    )]);
    (state, span)
}
