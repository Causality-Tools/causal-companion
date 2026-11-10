//! Every way a search can fail, each with its catalogue entry.

use cc_catalogue::{Catalogued, Entry};
use cc_egress::EgressError;
use std::fmt;

/// Why a search gave nothing, or a search engine's key was not kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResearchError {
    /// The query held nothing to search for: empty, or white space alone. No engine was asked.
    NoQuery,
    /// No engine could be asked: none is switched on, or the only ones that are wait for something.
    /// `skipped` says what each waits for.
    NoEngine { skipped: Vec<String> },
    /// The gateway refused the search itself: the egress mode, or a log that cannot be written.
    Refused(EgressError),
    /// Every engine asked failed; `notes` says how, each in plain words.
    NoAnswer { notes: Vec<String> },
    /// A SearXNG address that is not a web address.
    BadAddress { address: String },
    /// A pasted key that cannot be one; why, never the key.
    BadKey { why: &'static str },
    /// The keychain would not keep, give or remove the key.
    Keychain { reason: String },
}

impl Catalogued for ResearchError {
    fn entry(&self) -> Entry {
        match self {
            Self::NoQuery => Entry::new(
                "research/no-query",
                "The search had no words to search for, so no search engine was asked.",
                "Search again with a few words.",
            ),
            Self::NoEngine { skipped } => Entry::new(
                "research/no-engine",
                match skipped.as_slice() {
                    [] => "Add a search engine to research the web.".to_string(),
                    some => format!(
                        "Add a search engine to research the web. {}",
                        some.join(" ")
                    ),
                },
                "Switch on Wikipedia or Wikidata, add a Brave Search API key, or give the address of a SearXNG instance you run.",
            ),
            Self::Refused(e) => e.entry(),
            Self::NoAnswer { notes } => Entry::new(
                "research/no-answer",
                format!("No search engine answered. {}", notes.join(" ")),
                "Check your connection and your search engines, then search again.",
            ),
            Self::BadAddress { address } => Entry::new(
                "research/bad-address",
                format!(
                    "{address} is not an address a SearXNG instance can be reached at, so it was not kept."
                ),
                "Give its address as you open it in a browser, such as http://localhost:8080.",
            ),
            Self::BadKey { why } => Entry::new(
                "research/bad-key",
                format!(
                    "That is not an API key a search engine gives ({why}), so it was not kept."
                ),
                "Copy the key from your Brave Search API dashboard and paste it whole.",
            ),
            Self::Keychain { reason } => Entry::new(
                "research/keychain",
                format!(
                    "The search engine's API key could not be reached in the keychain ({reason})."
                ),
                "Unlock your keychain and allow the app when asked, then try again.",
            ),
        }
    }
}

impl fmt::Display for ResearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.entry().words())
    }
}

impl std::error::Error for ResearchError {}
