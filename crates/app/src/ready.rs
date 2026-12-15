//! Whether the app is ready to work (S422): which model decides, which reads and writes, and whether
//! search goes by meaning, for Shared and for Private projects. Read from what the app keeps of its
//! hosts and their last measurements: no host is asked, since a window looks at this as it opens and a
//! host may be shared. [`App::check_models_in_words`] is the one that asks.

use crate::{App, Result};
use cc_catalogue::Catalogued;
use cc_models::{DecisionRole, ModelsError, Pool, Role, Sensitivity};
use serde::Serialize;
use std::collections::BTreeMap;

/// What a decision line says where no host allowed holds a decision model.
pub const NO_DECISIONS: &str =
    "No model host that serves Decider v1.3 is set up. Add one in Settings, Models.";

/// One thing the app needs, and whether it is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReadyLine {
    /// What it is for, in the person's words.
    pub name: String,
    pub ready: bool,
    /// The app works without it.
    pub optional: bool,
    /// What does it, or what is missing and what to do.
    pub words: String,
}

/// Whether the app can work, as far as it knows without asking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Readiness {
    /// A Shared project can be mapped and asked.
    pub ready: bool,
    pub lines: Vec<ReadyLine>,
    /// What a Private project still needs, where a Shared one is ready: none when nothing.
    pub private: Option<String>,
}

/// A model's name without its maker's: "Qwen4-35B" of "Qwen/Qwen4-35B".
pub fn model_name(model: &str) -> &str {
    model.rsplit('/').next().unwrap_or(model)
}

/// A host's name as a person says it: the machine's, without its network or port; its address where it
/// has only one. "This computer" for one on it.
pub fn host_name(base_url: &str) -> String {
    let Ok(hp) = cc_egress::HostPort::from_url(base_url) else {
        return base_url.to_string();
    };
    if hp.is_loopback() {
        return "this computer".into();
    }
    if hp.ip().is_some() {
        return hp.to_string();
    }
    hp.host.split('.').next().unwrap_or(&hp.host).to_string()
}

/// What a level's projects have: the decision model and the chat model, each with its host's id, or why
/// one is missing.
struct Has {
    deciding: Option<(String, String)>,
    writing: std::result::Result<(String, String), ModelsError>,
}

impl App {
    /// Each saved host's name by its id; two machines' ports, or two networks' machines, of one name
    /// keep their address.
    pub fn host_names(&self) -> Result<BTreeMap<String, String>> {
        let configs = self.hosts()?.configs()?;
        let named: Vec<(String, String, String)> = configs
            .into_iter()
            .map(|c| (c.id, host_name(&c.base_url), c.base_url))
            .collect();
        Ok(named
            .iter()
            .map(|(id, name, url)| {
                let shared = named.iter().filter(|(_, n, _)| n == name).count() > 1;
                let name = match shared {
                    true => crate::work::address_of(url),
                    false => name.clone(),
                };
                (id.clone(), name)
            })
            .collect())
    }

    /// What the app has and what it lacks, from what it keeps (S422). No host is contacted.
    pub async fn readiness(&self) -> Result<Readiness> {
        let hosts = self.hosts()?;
        let any = !hosts.configs()?.is_empty();
        let pool = hosts.pool_now().await?;
        let names = self.host_names()?;
        let on = |(host, model): &(String, String)| {
            format!(
                "{} on {}",
                model_name(model),
                names.get(host).unwrap_or(host)
            )
        };
        let shared = self.has(&pool, Sensitivity::Confidential)?;
        let private = self.has(&pool, Sensitivity::Private)?;
        // What is there at all: a host whose way the app cannot tell is private has its model, and no
        // project may use it until the person trusts it.
        let there = self.has(&pool, Sensitivity::Public)?;
        let untrusted = |found: &(String, String)| {
            format!(
                "{} is there, but the app cannot tell that the way to it is private. If you control that machine, tick Trust with Private projects on it, in Settings, Models.",
                on(found)
            )
        };
        let deciding = ReadyLine {
            name: "A model for decisions".into(),
            ready: shared.deciding.is_some(),
            optional: false,
            words: match (&shared.deciding, any) {
                (Some(d), _) => on(d),
                (None, _) if there.deciding.is_some() => {
                    there.deciding.as_ref().map(untrusted).unwrap_or_default()
                }
                (None, false) => "Add the model host that serves Decider v1.3.".into(),
                (None, true) => "None of your model hosts is known to make decisions yet. Add one that serves Decider v1.3, or check the ones you have.".into(),
            },
        };
        let writing = ReadyLine {
            name: "A model for reading and writing".into(),
            ready: shared.writing.is_ok(),
            optional: false,
            words: match (&shared.writing, any) {
                (Ok(w), _) => on(w),
                (Err(_), false) => "Add the model host that serves your chat model.".into(),
                (Err(_), true) if there.writing.is_ok() => {
                    there.writing.as_ref().map(untrusted).unwrap_or_default()
                }
                (Err(ModelsError::NoModelForRole { .. }), true) => "None of your model hosts has a chat model measured to do it yet. Add one, or measure again the ones you have.".into(),
                (Err(e), true) => cc_catalogue::without_commands(&e.entry().words()),
            },
        };
        let (id, _) = crate::embedding_model();
        let offer = self.models_offered().into_iter().find(|m| m.id == id);
        let search = offer.map(|m| ReadyLine {
            name: "Search by meaning".into(),
            ready: m.here,
            optional: true,
            words: match m.here {
                true => "On this computer".into(),
                false => format!(
                    "Optional, and best before your first map: a {} download that runs on this computer. Without it, search goes by words alone.",
                    crate::size_words(m.size)
                ),
            },
        });
        let ready = deciding.ready && writing.ready;
        let waits = match (&private.deciding, &private.writing) {
            _ if !ready => None,
            (Some(_), Ok(_)) => None,
            // The warning about the app's own connection has its own words, and its yes on the host.
            (_, Err(e @ ModelsError::PrivateWaitsForYes { .. })) => {
                Some(cc_catalogue::without_commands(&e.entry().words()))
            }
            (deciding, writing) => {
                let mut needed: Vec<&String> = Vec::new();
                if deciding.is_none() {
                    needed.extend(shared.deciding.as_ref().map(|(h, _)| h));
                }
                if writing.is_err() {
                    needed.extend(shared.writing.as_ref().ok().map(|(h, _)| h));
                }
                needed.dedup();
                let on: Vec<&str> = needed
                    .into_iter()
                    .map(|h| names.get(h).map_or(h.as_str(), String::as_str))
                    .collect();
                Some(format!(
                    "Private projects need a host you trust. If you trust {}, tick Trust with Private projects there, in Settings, Models.",
                    on.join(" and ")
                ))
            }
        };
        Ok(Readiness {
            ready,
            lines: [deciding, writing].into_iter().chain(search).collect(),
            private: waits,
        })
    }

    /// What projects at `level` have, from the kept records.
    fn has(&self, pool: &Pool, level: Sensitivity) -> Result<Has> {
        let hosts = self.hosts()?;
        let kept = hosts.decision_models_kept(pool, level)?;
        let deciding =
            cc_models::route_decision(DecisionRole::Decider, &hosts.decision_pins()?, &kept)
                .map(|r| (r.held.host, r.held.model));
        // Every chat role but the drafter, whose work the planner does where there is none.
        let mut writing = pool.route_for(Role::Planner, level);
        for role in Role::ALL {
            if role != Role::Drafter && writing.is_ok() {
                writing = pool.route_for(role, level).and(writing);
            }
        }
        Ok(Has {
            deciding,
            writing: writing.map(|(c, model)| (c.id, model)),
        })
    }
}
