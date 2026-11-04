//! Every way a model-host call can fail, each with its catalogue entry.

use crate::Role;
use cc_catalogue::{Catalogued, Entry};
use cc_egress::EgressError;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelsError {
    /// The gateway refused or could not make the call.
    Egress(EgressError),
    /// The host is not answering.
    HostUnreachable { host: String, address: String },
    /// Something answered, but not as Ollama does.
    NotOllama { address: String },
    /// The model is not on the host.
    ModelMissing { model: String, host: String },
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
            Self::HostUnreachable { host, address } => Entry::new(
                "models/host-unreachable",
                format!("The model host {host} is not answering at {address}."),
                "Check it is running and that this computer can reach it.",
            ),
            Self::NotOllama { address } => Entry::new(
                "models/not-ollama",
                format!("Something answered at {address}, but it is not Ollama."),
                "Check the address and port of your Ollama.",
            ),
            Self::ModelMissing { model, host } => Entry::new(
                "models/model-missing",
                format!("The model {model} is not on {host}."),
                "Pull it on that host, or choose another model.",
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
            Self::NoModelForRole { role } => Entry::new(
                "models/no-model-for-role",
                format!(
                    "No model in your hosts can act as the {} yet.",
                    role.words()
                ),
                "Add a host with a model that fits, or pin one to this role.",
            ),
        }
    }
}

impl fmt::Display for ModelsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.entry().words())
    }
}

impl std::error::Error for ModelsError {}
