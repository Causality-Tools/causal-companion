//! Every way a model-host call can fail, each with its catalogue entry.

use crate::{Capability, Role, Sensitivity};
use cc_catalogue::{Catalogued, Entry};
use cc_egress::EgressError;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelsError {
    /// The gateway refused or could not make the call.
    Egress(EgressError),
    /// The host is not answering; how many seconds ago it last did, if it has since the app started,
    /// and the network's words for what happened, where there are any.
    HostUnreachable {
        host: String,
        address: String,
        last_answered: Option<u64>,
        detail: Option<String>,
    },
    /// No computer by the host's name was found: a tailnet name while Tailscale is not running
    /// on this computer, say, or a name mistyped.
    HostNotFound { name: String },
    /// Something answered, but not as Ollama does.
    NotOllama { address: String },
    /// The model is not on the host; the role that uses it, where the call named one.
    ModelMissing {
        model: String,
        host: String,
        role: Option<Role>,
    },
    /// The host cannot load the model: it needs more memory than the host has free, in the host's sizes.
    TooBigForMemory {
        model: String,
        host: String,
        needs: String,
        free: String,
    },
    /// The host answered with an error.
    HostRefused {
        host: String,
        status: u16,
        said: String,
    },
    /// The answer could not be read.
    BadAnswer { host: String, detail: String },
    /// A chat call without its context size: it is always set, never Ollama's default.
    NoContextSet { model: String },
    /// A model served from outside the person's machines.
    RemoteModelRefused { model: String },
    /// No model in the pool fits a role.
    NoModelForRole { role: Role },
    /// Models fit the role, but none on a host trusted with Private material: the model and host
    /// that would have acted and were not asked, and whether any host is trusted at all (S447).
    NoTrustedHost {
        role: Role,
        model: String,
        address: String,
        some_trusted: bool,
    },
    /// Models fit the role, but none on a host that may read Confidential material.
    NoHostForConfidential { role: Role },
    /// Models fit the role on a host trusted with Private material, but that host is reached over
    /// plain HTTP through the app's own tailnet connection and the person has not yet agreed to that
    /// connection's warning for it (S132): Private material waits for the yes.
    PrivateWaitsForYes {
        role: Role,
        /// The host's id, as `harness host list` shows it.
        id: String,
        /// Its address, as `host:port`.
        address: String,
    },
    /// Nothing arrived from the host for too long.
    TimedOut { host: String, secs: u64 },
    /// No place came back on the host's queue for so long that every one was held by a request
    /// nobody was finishing (a fault): this request was given up unsent, never left to wait.
    QueueJammed { host: String, secs: u64 },
    /// The decision model on this host has failed a run of requests (S372): it is not asked again
    /// until a little later, and this request was not sent.
    DecisionAway { host: String, model: String },
    /// A call was still writing its answer after the longest a caller lets one run (S330): the host
    /// kept sending, so it is not a host that sent nothing.
    StillWriting { host: String, mins: u64 },
    /// The model stopped before it finished its answer.
    StoppedMidStream { host: String, model: String },
    /// The server said it does not take this thinking effort (S134).
    EffortNotOffered {
        host: String,
        effort: String,
        taken: String,
    },
    /// The host's server has no call to stop every request it runs (S141).
    CannotStopAll { host: String, why: String },
    /// The model wrote up to its reply cap without finishing its answer (S140).
    ReplyCut {
        host: String,
        model: String,
        cap: u32,
    },
    /// The host sent an error part way through an answer (inside a stream it had begun with
    /// success), and again when asked once more.
    FailedMidAnswer {
        host: String,
        model: String,
        said: String,
    },
    /// The host's Ollama is older than the app needs.
    VersionTooOld {
        host: String,
        found: String,
        needed: String,
    },
    /// A structured answer still did not fit its schema after the one retry.
    MalformedAnswer { model: String, problems: String },
    /// Plain HTTP to a host that may be outside a private network: added only with a yes.
    PlainHttpRisk { address: String },
    /// A host reached over plain HTTP through the app's own tailnet connection, whose library is a
    /// preview: trusted with Private material only with a yes to this warning, asked once (S132).
    PreviewConnectionRisk { address: String },
    /// No host with this id.
    NoSuchHost { id: String },
    /// No model fits a role, and a chat model that might was never measured because its
    /// measurement failed: an unmeasured model is never routed.
    NotMeasured {
        model: String,
        /// The host's address as the person typed it (`host:port`).
        address: String,
        id: String,
        /// Why its measurement failed, from [`ModelsError::measure_failure`].
        why: String,
    },
    /// The person's file could not be read or written.
    Store(Entry),
    /// The server needs an API key and was given none (S133).
    NeedsApiKey { host: String, address: String },
    /// The server refused the API key it was given.
    ApiKeyRefused { host: String, address: String },
    /// A model could not be pulled, in the host's or the registry's words (S015).
    PullFailed { model: String, why: String },
    /// A pull the person stopped; what arrived stays on the host, so the next pull goes on from there.
    PullStopped { model: String },
    /// A pasted API key that cannot be one: empty, or holding a space, a line break or a character
    /// a key never has.
    ApiKeyUnusable,
    /// A pin to a model that has not been measured on that host: the pool routes only measured ones.
    PinUnmeasured { model: String, host: String },
    /// A role asked for by a key no role has.
    NoSuchRole { key: String },
    /// A thinking effort for a host whose server takes none (Ollama).
    EffortNotTaken { host: String },
    /// An effort asked for by a key no level has.
    NoSuchEffort { key: String },
    /// A life for the response cache outside 1 to 365 days (S153).
    CacheLife { days: u32 },
    /// The decision model's host does not serve a kind of question (S359): Locate, on a runtime that
    /// answers only decisions; or decisions, where the model does not load there.
    DecisionNotServed {
        host: String,
        model: String,
        capability: Capability,
    },
    /// The text is longer than the decision model reads at once (S359). Nothing was cut and nothing sent.
    DecisionTooLong { model: String },
    /// No decision model is on a host trusted with material at this level (S359).
    DecisionNotTrusted { level: Sensitivity },
    /// A model that is not on the app's list of decision models was named for a decision role (S359):
    /// the app has not read its licence.
    DecisionModelNotListed { model: String },
    /// A decision role asked for by a key none has (S359).
    NoSuchDecisionRole { key: String },
}

impl From<cc_store::StoreError> for ModelsError {
    fn from(e: cc_store::StoreError) -> Self {
        Self::Store(e.entry())
    }
}

impl From<EgressError> for ModelsError {
    fn from(e: EgressError) -> Self {
        Self::Egress(e)
    }
}

impl Catalogued for ModelsError {
    fn entry(&self) -> Entry {
        match self {
            Self::Egress(e) => e.entry(),
            Self::HostUnreachable {
                host,
                address,
                last_answered,
                detail,
            } => Entry::new(
                "models/host-unreachable",
                {
                    let said = detail
                        .as_deref()
                        .map_or_else(String::new, |d| format!(" ({d})"));
                    match last_answered {
                        Some(secs) => format!(
                            "The model host {host} is not answering at {address}{said}; it last answered {}.",
                            crate::seen::words(*secs)
                        ),
                        None => {
                            format!("The model host {host} is not answering at {address}{said}.")
                        }
                    }
                },
                "Check it is running and that this computer can reach it.",
            ),
            Self::HostNotFound { name } => Entry::new(
                "models/host-not-found",
                format!("No computer called {name} was found."),
                "Start Tailscale on this computer, or check the name.",
            ),
            Self::NotOllama { address } => Entry::new(
                "models/not-ollama",
                format!("Something answered at {address}, but it is not Ollama, SGLang or vLLM."),
                "Check the address and port of your model server.",
            ),
            Self::ModelMissing { model, host, role } => Entry::new(
                "models/model-missing",
                match role {
                    Some(r) => format!(
                        "The model {model}, which the {} uses, is not on {host}.",
                        r.words()
                    ),
                    None => format!("The model {model} is not on {host}."),
                },
                "Pull it on that host, or choose another model.",
            ),
            Self::TooBigForMemory {
                model,
                host,
                needs,
                free,
            } => Entry::new(
                "models/too-big-for-memory",
                format!(
                    "The model {model} needs {needs} of memory to run on {host}, which has {free} free."
                ),
                "Use it on a host with more memory, or choose a smaller model or quantisation.",
            ),
            Self::HostRefused { host, status, said } => Entry::new(
                "models/host-refused",
                format!("The model host {host} refused the request (status {status}: {said})."),
                "Try again; if it keeps happening, check the host's own log.",
            ),
            Self::BadAnswer { host, detail } => Entry::new(
                "models/bad-answer",
                format!("The answer from {host} could not be read ({detail})."),
                "Try again; if it keeps happening, check the host's Ollama version.",
            ),
            Self::NoContextSet { model } => Entry::new(
                "models/no-context-set",
                format!("The call to {model} did not say how much it may read."),
                "This is a fault in the app: report it.",
            ),
            Self::RemoteModelRefused { model } => Entry::new(
                "models/remote-model-refused",
                format!("{model} runs on someone else's servers, so it is not used."),
                "Choose a model that runs on one of your own hosts.",
            ),
            Self::DecisionAway { host, model } => Entry::new(
                cc_catalogue::DECISION_AWAY,
                format!(
                    "The decision model {model} on {host} has stopped answering, so it was not asked."
                ),
                "Check that the model host is running and still serves it. It is asked again as soon as it answers.",
            ),
            Self::TimedOut { host, secs } => Entry::new(
                "models/timed-out",
                format!(
                    "The model host {host} sent nothing for {secs} seconds, so the call was stopped."
                ),
                "Check the host is not overloaded, then try again.",
            ),
            Self::QueueJammed { host, secs } => Entry::new(
                cc_catalogue::QUEUE_JAMMED,
                format!(
                    "No request to {host} could be sent for {secs} seconds: every place on its queue was held by a request the app had stopped finishing, so this one was given up."
                ),
                "This is a fault in the app: try again, and report it if it happens again.",
            ),
            Self::StillWriting { host, mins } => Entry::new(
                "models/still-writing",
                format!(
                    "A call to the model host {host} was still writing its answer after {mins} minutes, so it was stopped."
                ),
                "Update the map to read what is left; if it keeps happening, the host is slow or busy.",
            ),
            Self::StoppedMidStream { host, model } => Entry::new(
                "models/stopped-mid-stream",
                format!("The model {model} on {host} stopped before it finished its answer."),
                "Try again; if it keeps happening, check the host has enough memory for the model.",
            ),
            Self::EffortNotOffered {
                host,
                effort,
                taken,
            } => Entry::new(
                "models/effort-not-offered",
                format!(
                    "The host {host} does not take the thinking effort {effort}; its server takes {taken}."
                ),
                "Choose one of those, or the model's own.",
            ),
            Self::CannotStopAll { host, why } => Entry::new(
                "models/cannot-stop-all",
                format!("The app cannot stop everything {host} runs: {why}."),
                "Stop it on the host itself, or wait for it to finish.",
            ),
            Self::ReplyCut { host, model, cap } => Entry::new(
                "models/reply-cut",
                format!(
                    "The model {model} on {host} wrote past its limit of {cap} tokens without finishing its answer, so it was stopped."
                ),
                "Ask again; if it keeps happening, lower its thinking effort in the Model hosts tab.",
            ),
            Self::FailedMidAnswer { host, model, said } => Entry::new(
                "models/failed-mid-answer",
                format!(
                    "The model {model} on {host} stopped part way through its answer, twice, with an error ({said})."
                ),
                "Try again; if it keeps happening, check the host's own log or try another model.",
            ),
            Self::VersionTooOld {
                host,
                found,
                needed,
            } => Entry::new(
                "models/version-too-old",
                format!(
                    "The model host {host} runs Ollama {found}, but the app needs {needed} or newer."
                ),
                "Update Ollama on that host, then add it again.",
            ),
            Self::MalformedAnswer { model, problems } => Entry::new(
                "models/malformed-answer",
                format!(
                    "The model {model} twice gave an answer that does not fit what was asked ({problems})."
                ),
                "Try again, or pin a stronger model to this role.",
            ),
            Self::PlainHttpRisk { address } => Entry::new(
                "models/plain-http-risk",
                format!(
                    "{address} is reached over plain HTTP, and the app cannot tell it is on your private network. \
                     Ollama has no sign-in and its traffic is not encrypted, so anyone along the way could read or use it."
                ),
                "Add it only if it is on a network you trust, such as Tailscale or your own LAN, and confirm to add it anyway.",
            ),
            Self::PreviewConnectionRisk { address } => Entry::new(
                "models/preview-connection-risk",
                format!(
                    "{address} is reached over plain HTTP through the app's own Tailscale connection. The library that \
                     makes that connection is a preview whose encryption has not been independently checked, so what a \
                     Private project sends to this host may not be protected on the way."
                ),
                "Say yes only if you accept that for your Private projects. A host behind HTTPS, or one reached through the \
                 Tailscale app on this computer, is not asked about.",
            ),
            Self::NoSuchHost { id } => Entry::new(
                "models/no-such-host",
                format!("There is no model host called {id}."),
                "List your hosts to see their names.",
            ),
            Self::NotMeasured {
                model,
                address,
                id,
                why,
            } => Entry::new(
                "models/not-measured",
                format!("{model} on {address} has not been measured ({why})."),
                format!(
                    "Measure it again: Measure again on the host in Settings, Models (`harness host measure {id}` does the same)."
                ),
            ),
            Self::Store(entry) => entry.clone(),
            Self::NoTrustedHost {
                role,
                model,
                address,
                some_trusted,
            } => Entry::new(
                "models/no-trusted-host",
                match some_trusted {
                    false => format!(
                        "No model host is trusted with Private projects. {model} on {address} was not asked."
                    ),
                    true => format!(
                        "No host trusted with Private projects holds a model that can act as the {}. {model} on {address} was not asked.",
                        role.words()
                    ),
                },
                "Tick Trust with Private projects on a host in Settings, Models, or add a model on this computer.",
            ),
            Self::PrivateWaitsForYes { role, address, .. } => Entry::new(
                "models/private-waits-for-yes",
                format!(
                    "Private projects are not sent to {address} yet, so nothing can act as the {}. It is reached over plain \
                     HTTP through the app's own Tailscale connection, and the library that makes that connection is a \
                     preview whose encryption has not been independently checked.",
                    role.words()
                ),
                "In Model hosts, read the warning on that host and say yes if you accept it; or start the Tailscale app on \
                 this computer, or use a host behind HTTPS.",
            ),
            Self::NoHostForConfidential { role } => Entry::new(
                "models/no-host-for-confidential",
                format!(
                    "No model host that Shared projects may use can act as the {}.",
                    role.words()
                ),
                "On a host you control, tick Trust with Private projects, in Settings, Models; or use one on this computer, at a private network address or behind HTTPS.",
            ),
            Self::NeedsApiKey { host, address } => Entry::new(
                "models/needs-api-key",
                format!("The model server at {address} needs an API key."),
                format!(
                    "Give it the server's key: paste it in the host's API key field or choose its file, in Settings, Models (`harness host add --api-key-stdin` and `harness host key {host}` do the same)."
                ),
            ),
            Self::ApiKeyRefused { host, address } => Entry::new(
                "models/api-key-refused",
                format!("The model server at {address} refused the API key it was given."),
                format!(
                    "Check the key with whoever runs the server, then set it again on the host in Settings, Models (`harness host key {host}` does the same)."
                ),
            ),
            Self::PullFailed { model, why } => Entry::new(
                "models/pull-failed",
                format!(
                    "{model} could not be pulled ({}).",
                    why.trim().trim_end_matches('.')
                ),
                "Check the model's name on ollama.com and that the host can reach the internet, then pull again.",
            ),
            Self::PullStopped { model } => Entry::new(
                "models/pull-stopped",
                format!("The pull of {model} was stopped. What arrived is kept on the host."),
                "Pull it again to go on from where it stopped.",
            ),
            Self::ApiKeyUnusable => Entry::new(
                "models/api-key-unusable",
                "That API key cannot be used: it is empty, or holds a space, a line break or a character a key never has.",
                "Paste the key alone, on one line.",
            ),
            Self::PinUnmeasured { model, host } => Entry::new(
                "models/pin-unmeasured",
                format!("{model} has not been measured on {host}, so no role can be pinned to it."),
                format!(
                    "Measure it first: Measure again on the host in Settings, Models (`harness host measure {host}` does the same). Only a chat model is measured."
                ),
            ),
            Self::EffortNotTaken { host } => Entry::new(
                "models/effort-not-taken",
                format!("{host} is an Ollama host, which takes no thinking effort."),
                "Set a thinking effort on an SGLang or vLLM host.",
            ),
            Self::NoSuchEffort { key } => Entry::new(
                "models/no-such-effort",
                format!("No thinking effort is called {key}."),
                "Choose one of: low, medium, high, xhigh, model (the model's own).",
            ),
            Self::CacheLife { days } => Entry::new(
                "models/cache-life",
                format!("Saved model replies cannot be kept for {days} days."),
                "Choose from 1 to 365 days.",
            ),
            Self::DecisionNotServed {
                host,
                model,
                capability,
            } => Entry::new(
                "models/decision-not-served",
                format!(
                    "{model} on {host} does not serve {}, so the step took its slower way.",
                    capability.words()
                ),
                "Nothing is needed. It is used as soon as the host serves it: measure the host again after updating it.",
            ),
            Self::DecisionTooLong { model } => Entry::new(
                "models/decision-too-long",
                format!(
                    "The text is longer than {model} reads at once, so it was not asked and the step took its slower way."
                ),
                "Nothing is needed: nothing was cut and nothing was left out.",
            ),
            Self::DecisionNotTrusted { level } => Entry::new(
                "models/decision-not-trusted",
                format!(
                    "No decision model is on a host trusted with {} material, so the step took its slower way.",
                    level.words()
                ),
                "Add the decision model to a host you trust with it, or trust the host that holds it, in Settings, Models.",
            ),
            Self::DecisionModelNotListed { model } => Entry::new(
                "models/decision-model-not-listed",
                format!(
                    "{model} is not one of the app's decision models, so it is not used for decisions."
                ),
                "Choose one the app lists, each with its licence, in Settings, Models (`harness host list` shows the same).",
            ),
            Self::NoSuchDecisionRole { key } => Entry::new(
                "models/no-such-decision-role",
                format!("No decision role is called {key}."),
                "Choose one of: decision, decision-fallback, locate.",
            ),
            Self::NoSuchRole { key } => Entry::new(
                "models/no-such-role",
                format!("No role is called {key}."),
                "Choose one of: planner, part-reader, extractor, summariser, checker.",
            ),
            Self::NoModelForRole { role } => Entry::new(
                "models/no-model-for-role",
                format!(
                    "No model in your hosts can act as the {} yet: it needs a model that {}.",
                    role.words(),
                    role.needs()
                ),
                "Add a host with a model that fits, or pin one to this role.",
            ),
        }
    }
}

impl ModelsError {
    /// Whether this says the service gave no answer at all (S372): it could not be reached or
    /// found, sent nothing in time, or failed on its own side. A reply that was read and refused,
    /// or that fails its checks, is an answer.
    pub fn is_no_answer(&self) -> bool {
        match self {
            Self::HostUnreachable { .. }
            | Self::HostNotFound { .. }
            | Self::TimedOut { .. }
            | Self::DecisionAway { .. }
            | Self::Egress(EgressError::TimedOut { .. } | EgressError::Unreachable { .. }) => true,
            Self::HostRefused { status, .. } => *status >= 500,
            _ => false,
        }
    }

    /// Why a measurement failed, in a few plain words that read after "has not been measured", such
    /// as "it timed out". Kept with the model until a measurement succeeds.
    pub fn measure_failure(&self) -> String {
        match self {
            Self::TimedOut { .. } | Self::Egress(EgressError::TimedOut { .. }) => {
                "it timed out".into()
            }
            Self::HostUnreachable { .. } | Self::Egress(EgressError::Unreachable { .. }) => {
                "the host was not answering".into()
            }
            Self::StoppedMidStream { .. } | Self::FailedMidAnswer { .. } => {
                "it stopped part way through an answer".into()
            }
            Self::ReplyCut { .. } => "it wrote past its limit without finishing".into(),
            Self::BadAnswer { .. } | Self::MalformedAnswer { .. } => {
                "its answer could not be read".into()
            }
            Self::HostRefused { status, .. } => format!("the host refused it with status {status}"),
            Self::ModelMissing { .. } => "it is no longer on the host".into(),
            Self::VersionTooOld { found, needed, .. } => {
                format!("the host runs Ollama {found}, older than {needed}")
            }
            other => {
                let message = other.entry().message;
                let message = message.trim_end_matches('.');
                let mut chars = message.chars();
                chars
                    .next()
                    .map(|c| c.to_lowercase().chain(chars).collect())
                    .unwrap_or_else(|| "it failed".into())
            }
        }
    }
}

impl fmt::Display for ModelsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.entry().words())
    }
}

impl std::error::Error for ModelsError {}
