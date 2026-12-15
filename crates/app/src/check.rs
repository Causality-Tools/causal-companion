//! One check of each role's model on its host (S400, the inversion's test F01): the model each role
//! is routed to as a new project's would be, its identity and protocol, whether its key was accepted,
//! and each ability it is asked to show on made-up text, never from the cache and with no timing. A
//! missing ability fails visibly; the chat model never stands in for a decision.

use crate::{App, Result};
use cc_catalogue::Catalogued;
use cc_models::{
    ChatMessage, ChatPurpose, ChatRequest, DecisionCapability, DecisionRole, HostKind, ModelsError,
    Role, Sensitivity, Served,
};
use serde::Serialize;
use std::collections::BTreeMap;

/// Whether a host's key was accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeyState {
    /// The host is given no key.
    NotSet,
    /// A call with its key was answered.
    Accepted,
    /// The host refused its key.
    Refused,
    /// The host was not reached, so its key was not tried.
    Untried,
}

impl KeyState {
    fn words(self) -> &'static str {
        match self {
            KeyState::NotSet => "no key",
            KeyState::Accepted => "key accepted",
            KeyState::Refused => "key refused",
            KeyState::Untried => "key not tried",
        }
    }
}

/// One ability a model was asked to show, and what it showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ability {
    pub ability: &'static str,
    pub passed: bool,
    /// What was found: why it failed, or a detail of a pass, such as the unit offsets count in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
}

/// A role's model as checked on its host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelCheck {
    /// The host's id, as `harness host list` shows it.
    pub host: String,
    pub model: String,
    /// The model's identity as its host gives it: a digest, a pinned revision, else the name it is
    /// served under.
    pub identity: String,
    /// The interface asked, such as `/v1/systemone` or `/api/chat`.
    pub protocol: String,
    pub key: KeyState,
    pub abilities: Vec<Ability>,
    /// Why the model could not be checked at all: its host not reached, its key refused, the model
    /// not served.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// One role and its model as checked, or why no model takes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RoleCheck {
    /// `decision`, `decision-fallback`, `locate`, or a chat role's key such as `planner`.
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<ModelCheck>,
    /// Why no model takes the role.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
}

impl RoleCheck {
    fn missing(role: &str, why: impl Into<String>) -> Self {
        Self {
            role: role.to_string(),
            checked: None,
            missing: Some(why.into()),
        }
    }

    fn checked(role: &str, checked: ModelCheck) -> Self {
        Self {
            role: role.to_string(),
            checked: Some(checked),
            missing: None,
        }
    }

    /// Whether the role has a model that showed every ability it was asked for.
    pub fn passed(&self) -> bool {
        self.checked
            .as_ref()
            .is_some_and(|c| c.problem.is_none() && c.abilities.iter().all(|a| a.passed))
    }

    /// The role's line in the person's words.
    pub fn words(&self) -> String {
        let Some(c) = &self.checked else {
            return format!(
                "{}: no model. {}",
                self.role,
                self.missing.as_deref().unwrap_or("")
            )
            .trim_end()
            .to_string();
        };
        let mut s = format!(
            "{}: {} on {}, {} over {}, {}",
            self.role,
            c.model,
            c.host,
            c.identity,
            c.protocol,
            c.key.words()
        );
        if let Some(problem) = &c.problem {
            s.push_str(&format!(". Not checked: {problem}"));
            return s;
        }
        for a in &c.abilities {
            let result = if a.passed { "passed" } else { "FAILED" };
            s.push_str(&format!("; {}: {result}", a.ability));
            if let Some(said) = &a.said {
                s.push_str(&format!(" ({said})"));
            }
        }
        s
    }
}

/// What a decision model's check asks of it.
const DECISIONS: &str = "a choice, a yes or no and a score";
/// What a Locate check asks of it.
const LOCATE: &str = "Locate over accented and non-Latin text";
/// What a chat model's check asks of it.
const GENERATION: &str = "one short generation";

/// What was already asked in one check, by host and model: a model two roles, or two levels, share is
/// asked once.
#[derive(Default)]
struct Asked {
    decisions: BTreeMap<(String, String), std::result::Result<DecisionCapability, ModelsError>>,
    chats: BTreeMap<(String, String), ModelCheck>,
}

/// One line of the window's check (S424): what a model is for, and whether it answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckedLine {
    /// What it was asked to do, in the person's words: "Decisions", "Reading and writing".
    pub name: String,
    pub passed: bool,
    /// The model and its host, and what is wrong where something is.
    pub words: String,
}

/// The window's check of the models (S424): a line for each job, then whether Private projects have
/// their models too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checked {
    pub lines: Vec<CheckedLine>,
    /// Private projects, in one line: the same models, or what is missing.
    pub private: CheckedLine,
}

/// The jobs a role's check is shown under.
fn job_of(role: &str) -> &'static str {
    if role == DecisionRole::Decider.key() || role == DecisionRole::Fallback.key() {
        "Decisions"
    } else if role == DecisionRole::Locate.key() {
        "Finding the exact words"
    } else {
        "Reading and writing"
    }
}

impl App {
    /// Checks the models as the window shows it (S424): each job's model asked on its host as a Shared
    /// project's is, then a Private project's, where another host answers for it. A role no model takes
    /// is a line that failed, but for the fallback and for Locate, which a project works without.
    pub async fn check_models_in_words(&self) -> Result<Checked> {
        let mut asked = Asked::default();
        let shared = self
            .check_models_at(Sensitivity::Confidential, &mut asked)
            .await?;
        let private = self
            .check_models_at(Sensitivity::Private, &mut asked)
            .await?;
        let names = self.host_names()?;
        let lines = job_lines(&shared, &names);
        let apart: Vec<CheckedLine> = job_lines(&private, &names)
            .into_iter()
            .filter(|l| !lines.contains(l))
            .collect();
        let failed: Vec<&CheckedLine> = apart.iter().filter(|l| !l.passed).collect();
        let private = CheckedLine {
            name: "Private projects".into(),
            passed: lines.iter().all(|l| l.passed) && failed.is_empty(),
            words: match (failed.first(), apart.is_empty()) {
                (Some(l), _) => format!("{}: {}", l.name, l.words),
                (None, true) => "The same models, on hosts you trust.".into(),
                (None, false) => apart
                    .iter()
                    .map(|l| format!("{}: {}", l.name, l.words))
                    .collect::<Vec<_>>()
                    .join(" "),
            },
        };
        Ok(Checked { lines, private })
    }

    /// Checks each role's model on its host (S400): the decision model, its fallback and Locate, each
    /// asked on made-up text, and each chat role's model asked for one short generation, all never
    /// from the cache. Roles are routed as a Private project's are. A model two roles share is asked
    /// once. Nothing is timed; each test of a decision model is kept as its host's record.
    pub async fn check_models(&self) -> Result<(Sensitivity, Vec<RoleCheck>)> {
        let level = Sensitivity::default();
        let checks = self.check_models_at(level, &mut Asked::default()).await?;
        Ok((level, checks))
    }

    async fn check_models_at(
        &self,
        level: Sensitivity,
        asked: &mut Asked,
    ) -> Result<Vec<RoleCheck>> {
        let hosts = self.hosts()?;
        let views = hosts.list().await?;
        let pool = hosts.pool_now().await?;
        let configs = hosts.configs()?;
        let allowed: Vec<cc_models::HostView> = views
            .iter()
            .filter(|v| {
                configs
                    .iter()
                    .any(|c| c.id == v.id && pool.allows(level, c))
            })
            .cloned()
            .collect();
        let key_set = |host: &str| configs.iter().any(|c| c.id == host && c.api_key.is_some());
        let mut checks = Vec::new();
        let probed = &mut asked.decisions;
        for role in [DecisionRole::Decider, DecisionRole::Fallback] {
            let check = match hosts.decision_route(role, &allowed)? {
                Some(route) if route.as_role == role => {
                    let held = route.held;
                    let at = (held.host.clone(), held.model.clone());
                    if !probed.contains_key(&at) {
                        let found = hosts.probe_decisions(&held.host, &held.model).await;
                        probed.insert(at.clone(), found);
                    }
                    RoleCheck::checked(
                        role.key(),
                        decision_check(&held, &probed[&at], key_set(&held.host), false),
                    )
                }
                Some(_) => RoleCheck::missing(
                    role.key(),
                    "No decision model of its own is set up: its fallback answers decisions.",
                ),
                None => RoleCheck::missing(role.key(), "No host this level allows holds one."),
            };
            checks.push(check);
        }
        // Locate goes where a test found it served: routed after the tests above.
        let locate = match hosts.decision_route(DecisionRole::Locate, &allowed)? {
            Some(route) => {
                let held = route.held;
                let at = (held.host.clone(), held.model.clone());
                if !probed.contains_key(&at) {
                    let found = hosts.probe_decisions(&held.host, &held.model).await;
                    probed.insert(at.clone(), found);
                }
                RoleCheck::checked(
                    DecisionRole::Locate.key(),
                    decision_check(&held, &probed[&at], key_set(&held.host), true),
                )
            }
            None => RoleCheck::missing(
                DecisionRole::Locate.key(),
                "No host this level allows was found to serve it: maps and asks place quotes by code alone.",
            ),
        };
        checks.push(locate);

        let routes = self.routes(level).await?;
        let generated = &mut asked.chats;
        for role in Role::ALL {
            let Some(r) = routes.get(role) else {
                checks.push(RoleCheck::missing(
                    role.key(),
                    routes.missing(role).entry().message,
                ));
                continue;
            };
            let at = (r.host.clone(), r.model.clone());
            let checked = match generated.get(&at) {
                Some(c) => c.clone(),
                None => {
                    let identity = views
                        .iter()
                        .filter(|v| v.id == r.host)
                        .flat_map(|v| v.models.iter())
                        .find(|m| m.name == r.model)
                        .map(|m| m.digest.clone())
                        .filter(|d| !d.is_empty())
                        .unwrap_or_else(|| r.model.clone());
                    let c = chat_check(r, identity, key_set(&r.host)).await;
                    generated.insert(at, c.clone());
                    c
                }
            };
            checks.push(RoleCheck::checked(role.key(), checked));
        }
        Ok(checks)
    }
}

/// The roles' checks gathered by job, in order: one line for each model that does a job, and one for
/// what no model does.
fn job_lines(checks: &[RoleCheck], names: &BTreeMap<String, String>) -> Vec<CheckedLine> {
    let mut lines: Vec<CheckedLine> = Vec::new();
    for c in checks {
        // A project decides without a fallback of its own, places words by code without Locate, and
        // writes with the planner without a drafter.
        let optional = [DecisionRole::Fallback.key(), DecisionRole::Locate.key()]
            .contains(&c.role.as_str())
            || c.role == Role::Drafter.key();
        let name = job_of(&c.role).to_string();
        let line = match &c.checked {
            None if optional => continue,
            // One line for a job no model does, not one for each of its roles.
            None if lines.iter().any(|l| l.name == name && !l.passed) => continue,
            None => CheckedLine {
                name,
                passed: false,
                words: match c.role == DecisionRole::Decider.key() {
                    // Its fallback has a line of its own where it answers.
                    true if checks
                        .iter()
                        .any(|f| f.role == DecisionRole::Fallback.key() && f.checked.is_some()) =>
                    {
                        continue;
                    }
                    true => crate::ready::NO_DECISIONS.into(),
                    false => {
                        cc_catalogue::without_commands(c.missing.as_deref().unwrap_or_default())
                    }
                },
            },
            Some(m) => {
                let wrong = m
                    .problem
                    .as_deref()
                    .map(cc_catalogue::without_commands)
                    .or_else(|| {
                        m.abilities.iter().find(|a| !a.passed).map(|a| {
                            let said = a.said.as_deref().unwrap_or("it did not answer as asked");
                            format!("It failed {}: {said}.", a.ability)
                        })
                    });
                let at = format!(
                    "{} on {}",
                    crate::ready::model_name(&m.model),
                    names.get(&m.host).unwrap_or(&m.host)
                );
                CheckedLine {
                    name,
                    passed: wrong.is_none(),
                    words: match wrong {
                        None => format!("{at} answered."),
                        Some(why) => format!("{at}: {why}"),
                    },
                }
            }
        };
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}

/// A decision model's check from its test: its decisions, or for Locate its spans.
fn decision_check(
    held: &cc_models::Held,
    found: &std::result::Result<DecisionCapability, ModelsError>,
    key_set: bool,
    locate: bool,
) -> ModelCheck {
    let mut check = ModelCheck {
        host: held.host.clone(),
        model: held.model.clone(),
        identity: held.digest.clone(),
        protocol: String::new(),
        key: if key_set {
            KeyState::Untried
        } else {
            KeyState::NotSet
        },
        abilities: Vec::new(),
        problem: None,
    };
    match found {
        Err(e) => {
            if matches!(e, ModelsError::ApiKeyRefused { .. }) {
                check.key = KeyState::Refused;
            }
            check.problem = Some(e.entry().message);
        }
        Ok(cap) => {
            if key_set {
                check.key = KeyState::Accepted;
            }
            check.identity = cap.digest.clone();
            check.protocol = cap.protocol.clone();
            let ability = |name: &'static str, served: &Served| Ability {
                ability: name,
                passed: served.is_yes(),
                said: match served {
                    Served::Yes => None,
                    Served::No(why) => Some(why.clone()),
                    Served::Untested => Some("not asked".into()),
                },
            };
            check.abilities = match locate {
                false => vec![ability(DECISIONS, &cap.decisions)],
                true => {
                    let mut a = ability(LOCATE, &cap.locate);
                    // A span is placed at the right characters only in the unit its host counts in:
                    // one whose unit could not be found does not pass.
                    match (a.passed, cap.offsets) {
                        (true, Some(unit)) => a.said = Some(format!("offsets in {}", unit.words())),
                        (true, None) => {
                            a.passed = false;
                            a.said = Some(
                                "its spans could not be placed at the right characters".into(),
                            );
                        }
                        (false, _) => {}
                    }
                    vec![a]
                }
            };
        }
    }
    check
}

/// A chat model's check: one short generation, never from the cache.
async fn chat_check(r: &crate::work::Routed, identity: String, key_set: bool) -> ModelCheck {
    let req = ChatRequest {
        purpose: ChatPurpose::Measure,
        model: r.model.clone(),
        system: None,
        messages: vec![ChatMessage::user("Reply with the one word: ready.")],
        format: None,
        think: false,
        num_ctx: r.num_ctx(),
        max_reply: None,
    };
    let protocol = match r.client.kind() {
        HostKind::Ollama => "/api/chat",
        HostKind::OpenAi => "/v1/chat/completions",
    };
    let mut check = ModelCheck {
        host: r.host.clone(),
        model: r.model.clone(),
        identity,
        protocol: protocol.to_string(),
        key: if key_set {
            KeyState::Untried
        } else {
            KeyState::NotSet
        },
        abilities: Vec::new(),
        problem: None,
    };
    match r.client.clone().uncached().chat_reply(&req).await {
        Ok(reply) => {
            if key_set {
                check.key = KeyState::Accepted;
            }
            let said = reply.text.trim();
            check.abilities.push(Ability {
                ability: GENERATION,
                passed: !said.is_empty(),
                said: said.is_empty().then(|| "it came back empty".to_string()),
            });
        }
        Err(e) => {
            if matches!(e, ModelsError::ApiKeyRefused { .. }) {
                check.key = KeyState::Refused;
            }
            check.problem = Some(e.entry().message);
        }
    }
    check
}
