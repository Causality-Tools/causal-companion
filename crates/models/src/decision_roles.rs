//! Which decision model answers, and what its host serves (S359, Product/Models/System-One.md).
//!
//! No decision model is named in code. The models the app may use are a list shipped as data
//! (`decision-models.json`, each with the licence read from its maker's card); which of them answers comes
//! from its role: the decision model, its fallback, and Locate, each pinned by the person or taken from
//! the list in order. What a host serves for a model is a record kept from a small probe, while the
//! model's digest and the host's runtime are unchanged. An ordinary start probes nothing.

use crate::{Capability, ModelsError, Unit};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// A role a decision model takes, beside the chat roles ([`Role`](crate::Role)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DecisionRole {
    /// Answers every bounded decision.
    #[serde(rename = "decision")]
    Decider,
    /// Answers when the decision model does not, and a step it answered says so.
    #[serde(rename = "decision-fallback")]
    Fallback,
    /// Finds the exact spans that answer.
    Locate,
}

impl DecisionRole {
    pub const ALL: [DecisionRole; 3] = [
        DecisionRole::Decider,
        DecisionRole::Fallback,
        DecisionRole::Locate,
    ];

    /// The role's key, as `harness host pin` takes it and the person file keeps it.
    pub fn key(self) -> &'static str {
        match self {
            DecisionRole::Decider => "decision",
            DecisionRole::Fallback => "decision-fallback",
            DecisionRole::Locate => "locate",
        }
    }

    pub fn from_key(key: &str) -> Option<DecisionRole> {
        DecisionRole::ALL
            .into_iter()
            .find(|r| r.key() == key.trim())
    }

    /// The role in plain words.
    pub fn words(self) -> &'static str {
        match self {
            DecisionRole::Decider => "decision model",
            DecisionRole::Fallback => "decision model's fallback",
            DecisionRole::Locate => "Locate",
        }
    }

    /// What the role's model must serve.
    pub fn needs(self) -> Capability {
        match self {
            DecisionRole::Decider | DecisionRole::Fallback => Capability::Decisions,
            DecisionRole::Locate => Capability::Locate,
        }
    }
}

/// A decision model the app may use.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ListedModel {
    /// The model's name before its tag.
    pub name: String,
    pub maker: String,
    pub licence: String,
    /// The roles it may take, where no pin says otherwise.
    pub roles: Vec<DecisionRole>,
}

#[derive(Deserialize)]
struct List {
    models: Vec<ListedModel>,
}

/// The decision models the app may use, in order of preference (`decision-models.json`).
pub fn listed_models() -> &'static [ListedModel] {
    static LIST: OnceLock<Vec<ListedModel>> = OnceLock::new();
    LIST.get_or_init(|| {
        serde_json::from_str::<List>(include_str!("../decision-models.json"))
            .map(|l| l.models)
            .unwrap_or_default()
    })
}

/// The listed model a host's model is, by its name before the tag; none for any other, whose licence the
/// app has not read.
pub fn listed(model: &str) -> Option<&'static ListedModel> {
    let name = model.trim().split(':').next()?;
    listed_models().iter().find(|m| m.name == name)
}

/// Why the app does or does not use a decision model a host holds, in the person's words (ADR 0069).
pub fn listed_words(model: &str) -> String {
    match listed(model) {
        Some(m) => format!("one of the app's decision models ({}, {})", m.maker, m.licence),
        None => "not used for decisions: it is not one of the app's decision models, whose licences the app has read".to_string(),
    }
}

/// Whether a host serves a capability for a model, as a probe found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Served {
    Yes,
    /// Not served, and what the host said.
    No(String),
    /// Not asked yet.
    Untested,
}

impl Served {
    pub fn is_yes(&self) -> bool {
        matches!(self, Served::Yes)
    }

    pub fn is_no(&self) -> bool {
        matches!(self, Served::No(_))
    }

    pub fn words(&self) -> String {
        match self {
            Served::Yes => "yes".into(),
            Served::No(why) => format!("no ({why})"),
            Served::Untested => "not tested".into(),
        }
    }
}

/// What a host serves for one decision model: kept while `digest` and `runtime` are unchanged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionCapability {
    /// The model's digest as its host gave it when tested: Ollama's digest, a decision service's
    /// pinned revision, else the name it is served under.
    pub digest: String,
    /// What serves it, such as "ollama 0.40.22".
    pub runtime: String,
    /// The engine under the runtime, where the host says (Ollama's `runner`, such as "mlx").
    pub backend: String,
    /// The interface asked: "/v1/systemone", or a decision service's own "/v1/decisions".
    pub protocol: String,
    pub quantisation: String,
    pub decisions: Served,
    pub locate: Served,
    /// The unit the host counted a span's offsets in, where Locate answered.
    #[serde(default)]
    pub offsets: Option<Unit>,
    /// The limits tested: the most questions asked in one request that answered.
    pub questions: u32,
    /// The most options offered in one choice that answered.
    pub options: u32,
    /// The context the host declares for the model, in tokens; 0 when it does not say.
    pub context: u32,
}

impl DecisionCapability {
    /// Whether the record still stands for a model with this digest on this runtime.
    pub fn stands_for(&self, digest: &str, runtime: &str) -> bool {
        self.digest == digest && self.runtime == runtime
    }

    pub fn serves(&self, capability: Capability) -> &Served {
        match capability {
            Capability::Decisions => &self.decisions,
            Capability::Locate => &self.locate,
        }
    }

    /// "decisions yes, Locate no (type must be choice, noul, or score); up to 64 questions, 255 options".
    pub fn words(&self) -> String {
        format!(
            "decisions {}, Locate {}; tested to {} questions and {} options a request; reads {} tokens",
            self.decisions.words(),
            self.locate.words(),
            self.questions,
            self.options,
            self.context
        )
    }
}

/// A decision model a host holds: enough to route a role to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub host: String,
    pub model: String,
    pub digest: String,
    /// The host's runtime, such as "ollama 0.40.22".
    pub runtime: String,
    /// The stored record for this model on this host, if it still stands.
    pub capability: Option<DecisionCapability>,
}

/// Where a decision role goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionRoute {
    pub held: Held,
    /// The role whose model answers: the fallback's, when the decision model's own does not.
    pub as_role: DecisionRole,
}

/// Whether a held model can take a role: listed, and not recorded as failing what the role needs. Locate
/// is never assumed: only a record that says yes serves it. Decisions are assumed of a listed model until
/// a probe says otherwise, so a host needs no probe to go on answering.
fn can_take(held: &Held, role: DecisionRole) -> bool {
    if listed(&held.model).is_none() {
        return false;
    }
    match (role.needs(), &held.capability) {
        (Capability::Locate, Some(c)) => c.locate.is_yes(),
        (Capability::Locate, None) => false,
        (Capability::Decisions, Some(c)) => !c.decisions.is_no(),
        (Capability::Decisions, None) => true,
    }
}

/// Routes a decision role among the models the allowed hosts hold: the person's pin first, then a model
/// a test of its host found serving what the role needs, in the list's order, then one not tested yet.
/// The decision model's role falls to its fallback when none can take it, and also while the decision
/// model is untested and a fallback is held (S360): a model nobody has seen answer does not take the
/// decisions from one that answers. Measuring its host is what makes it the decision model.
pub fn route_decision(
    role: DecisionRole,
    pins: &[(DecisionRole, String, String)],
    held: &[Held],
) -> Option<DecisionRoute> {
    // The model for a role, and whether it is the person's pin or was seen to serve the role.
    let by_role = |r: DecisionRole| -> Option<(&Held, bool)> {
        let pinned = pins
            .iter()
            .find(|(p, _, _)| *p == r)
            .and_then(|(_, host, model)| {
                held.iter()
                    .find(|h| h.host == *host && h.model == *model && can_take(h, r))
            });
        if let Some(h) = pinned {
            return Some((h, true));
        }
        let candidates: Vec<&Held> = listed_models()
            .iter()
            .filter(|m| m.roles.contains(&r))
            .flat_map(|m| {
                held.iter().filter(|h| {
                    listed(&h.model).is_some_and(|l| l.name == m.name) && can_take(h, r)
                })
            })
            .collect();
        let seen = candidates.iter().copied().find(|h| {
            h.capability
                .as_ref()
                .is_some_and(|c| c.serves(r.needs()).is_yes())
        });
        match seen {
            Some(h) => Some((h, true)),
            None => candidates.first().map(|h| (*h, false)),
        }
    };
    let route = |h: &Held, as_role| DecisionRoute {
        held: h.clone(),
        as_role,
    };
    if role != DecisionRole::Decider {
        return by_role(role).map(|(h, _)| route(h, role));
    }
    match (
        by_role(DecisionRole::Decider),
        by_role(DecisionRole::Fallback),
    ) {
        (Some((h, true)), _) | (Some((h, false)), None) => Some(route(h, DecisionRole::Decider)),
        (_, Some((f, _))) => Some(route(f, DecisionRole::Fallback)),
        (None, None) => None,
    }
}

/// Refuses a model that is not on the list, for a pin.
pub fn must_be_listed(model: &str) -> Result<&'static ListedModel, ModelsError> {
    listed(model).ok_or_else(|| ModelsError::DecisionModelNotListed {
        model: model.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(host: &str, model: &str, capability: Option<DecisionCapability>) -> Held {
        Held {
            host: host.into(),
            model: model.into(),
            digest: "d1".into(),
            runtime: "ollama 0.40.22".into(),
            capability,
        }
    }

    fn record(decisions: Served, locate: Served) -> DecisionCapability {
        DecisionCapability {
            digest: "d1".into(),
            runtime: "ollama 0.40.22".into(),
            backend: "mlx".into(),
            protocol: "/v1/systemone".into(),
            quantisation: "nvfp4".into(),
            decisions,
            locate,
            offsets: None,
            questions: 3,
            options: 3,
            context: 32768,
        }
    }

    /// The two listed models' names, read from the list: no model is named in code, tests included.
    fn first_and_fallback() -> (String, String) {
        let of = |role| {
            listed_models()
                .iter()
                .find(|m| m.roles.contains(&role))
                .map(|m| format!("{}:tag", m.name))
                .expect("the list holds one for each role")
        };
        (of(DecisionRole::Decider), of(DecisionRole::Fallback))
    }

    /// S359: the list is read, every model on it carries its licence, and a model off it is refused.
    #[test]
    fn a_decision_model_comes_from_the_list_with_its_licence() {
        assert!(!listed_models().is_empty());
        assert!(
            listed_models()
                .iter()
                .all(|m| !m.licence.is_empty() && !m.roles.is_empty())
        );
        let (first, _) = first_and_fallback();
        assert!(listed(&first).is_some());
        assert!(listed("some-other-decider:2b").is_none());
        let err = must_be_listed("some-other-decider:2b").unwrap_err();
        assert!(
            matches!(err, ModelsError::DecisionModelNotListed { .. }),
            "{err:?}"
        );
        assert!(listed_words("some-other-decider:2b").starts_with("not used for decisions"));
    }

    /// S359: the decision role takes the first listed model a host holds; when a probe has found that it
    /// does not answer there, the fallback answers and the route says so.
    #[test]
    fn the_decision_role_goes_to_the_list_in_order_and_falls_to_the_fallback() {
        let (first, fallback) = first_and_fallback();
        // Seen to answer when its host was measured: it is the decision model.
        let answering = Some(record(Served::Yes, Served::Untested));
        let both = [
            held("local", &fallback, None),
            held("local", &first, answering.clone()),
        ];
        let route = route_decision(DecisionRole::Decider, &[], &both).unwrap();
        assert_eq!(
            (route.held.model.as_str(), route.as_role),
            (first.as_str(), DecisionRole::Decider)
        );
        // S360: not tested yet, it does not take the decisions from a fallback that is held; alone, it
        // is asked, since a host needs no test to go on answering.
        let untested = [held("local", &fallback, None), held("local", &first, None)];
        let route = route_decision(DecisionRole::Decider, &[], &untested).unwrap();
        assert_eq!(
            (route.held.model.as_str(), route.as_role),
            (fallback.as_str(), DecisionRole::Fallback)
        );
        let alone = [held("local", &first, None)];
        let route = route_decision(DecisionRole::Decider, &[], &alone).unwrap();
        assert_eq!(route.as_role, DecisionRole::Decider);
        // Of two hosts holding it, the one seen to answer is asked, wherever it comes in the list.
        let two = [
            held("first", &first, None),
            held("second", &first, answering),
        ];
        let route = route_decision(DecisionRole::Decider, &[], &two).unwrap();
        assert_eq!(route.held.host, "second");

        let not_loading = [
            held("local", &fallback, None),
            held(
                "local",
                &first,
                Some(record(
                    Served::No("unsupported protocol".into()),
                    Served::Untested,
                )),
            ),
        ];
        let route = route_decision(DecisionRole::Decider, &[], &not_loading).unwrap();
        assert_eq!(
            (route.held.model.as_str(), route.as_role),
            (fallback.as_str(), DecisionRole::Fallback)
        );

        let unlisted = [held("local", "some-other-decider:2b", None)];
        assert_eq!(route_decision(DecisionRole::Decider, &[], &unlisted), None);
    }

    /// S359: a pin wins over the list's order, and a pin to a model the host no longer holds is passed over.
    #[test]
    fn a_pin_wins_and_a_pin_to_a_missing_model_is_passed_over() {
        let (first, fallback) = first_and_fallback();
        let both = [
            held("local", &first, Some(record(Served::Yes, Served::Untested))),
            held("pc", &fallback, None),
        ];
        let pins = [(DecisionRole::Decider, "pc".to_string(), fallback.clone())];
        let route = route_decision(DecisionRole::Decider, &pins, &both).unwrap();
        assert_eq!(
            (route.held.host.as_str(), route.held.model.as_str()),
            ("pc", fallback.as_str())
        );
        let gone = [(
            DecisionRole::Decider,
            "pc".to_string(),
            "gone:1b".to_string(),
        )];
        let route = route_decision(DecisionRole::Decider, &gone, &both).unwrap();
        assert_eq!(route.held.model, first);
    }

    /// S359: Locate is never assumed. Only a record that says a host serves it routes the role.
    #[test]
    fn locate_is_routed_only_where_a_probe_found_it_served() {
        let (first, _) = first_and_fallback();
        assert_eq!(
            route_decision(DecisionRole::Locate, &[], &[held("local", &first, None)]),
            None
        );
        let refused = held(
            "local",
            &first,
            Some(record(
                Served::Yes,
                Served::No("type must be choice".into()),
            )),
        );
        assert_eq!(route_decision(DecisionRole::Locate, &[], &[refused]), None);
        let served = held("local", &first, Some(record(Served::Yes, Served::Yes)));
        assert!(route_decision(DecisionRole::Locate, &[], &[served]).is_some());
    }

    #[test]
    fn a_record_stands_only_for_its_digest_and_runtime() {
        let r = record(Served::Yes, Served::Untested);
        assert!(r.stands_for("d1", "ollama 0.40.22"));
        assert!(!r.stands_for("d2", "ollama 0.40.22"));
        assert!(!r.stands_for("d1", "ollama 0.41.0"));
        assert!(
            r.words().contains("decisions yes, Locate not tested"),
            "{}",
            r.words()
        );
    }
}
