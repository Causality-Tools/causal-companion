//! Failures of in-app models, each with the words the person sees.

use cc_catalogue::{Catalogued, Entry};

#[derive(Debug, thiserror::Error)]
pub enum LocalModelsError {
    #[error("{}", .0.message)]
    Fetch(Entry),
    #[error("{url} answered {status}")]
    Refused { url: String, status: u16 },
    #[error("{file} did not match its fingerprint")]
    HashMismatch { file: String },
    #[error("{file} is {found} bytes, not {expected}")]
    WrongSize {
        file: String,
        found: u64,
        expected: u64,
    },
    #[error("stopped")]
    Stopped,
    #[error("{file} ended at {have} of {size} bytes")]
    EndedEarly { file: String, have: u64, size: u64 },
    #[error("{path}: {why}")]
    Disk { path: String, why: String },
    #[error("{file} is not there")]
    Missing { file: String },
    #[error("{why}")]
    Embed { why: String },
}

impl Catalogued for LocalModelsError {
    fn entry(&self) -> Entry {
        match self {
            Self::Fetch(e) => e.clone(),
            Self::Refused { url, status } => Entry::new(
                "local-models/refused",
                format!("The model's file could not be fetched: {url} answered {status}."),
                "Try again later; if it keeps happening, the file may have moved.",
            ),
            Self::HashMismatch { file } => Entry::new(
                "local-models/hash-mismatch",
                format!(
                    "{file} did not match its expected fingerprint, so it was not kept and will never be loaded."
                ),
                "Download it again; if it keeps happening, report it.",
            ),
            Self::WrongSize {
                file,
                found,
                expected,
            } => Entry::new(
                "local-models/wrong-size",
                format!(
                    "{file} came to {found} bytes, not the {expected} expected, so it was not kept."
                ),
                "Download it again.",
            ),
            Self::Stopped => Entry::new(
                "local-models/stopped",
                "The download was stopped. What arrived is kept.",
                "Download again to go on from where it stopped.",
            ),
            Self::EndedEarly { file, have, size } => Entry::new(
                "local-models/ended-early",
                format!(
                    "The download of {file} ended early, at {have} of {size} bytes. What arrived is kept."
                ),
                "Download again to go on from where it stopped.",
            ),
            Self::Disk { path, why } => Entry::new(
                "local-models/disk",
                format!("The model's file {path} could not be written: {why}."),
                "Check the disk has space, then download again.",
            ),
            Self::Embed { why } => Entry::new(
                "local-models/embed",
                format!("The embedding model could not do its work: {why}."),
                "Download the model again; if it keeps happening, report it.",
            ),
            Self::Missing { file } => Entry::new(
                "local-models/missing",
                format!("The model's file {file} is not on this computer."),
                "Download the model first.",
            ),
        }
    }
}
