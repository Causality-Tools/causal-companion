//! One search over the engines the person chose: each asked through the egress gateway as a search, at
//! once, and their results merged. An engine that waits for its key, or fails, is said and the others'
//! results kept; the gateway's own refusal (the egress mode, a log that cannot be written) ends the
//! search with its words.

use crate::engines::{
    brave_request, parse_brave, parse_searxng, parse_wikidata, parse_wikipedia, searxng_request,
    wikidata_request, wikipedia_request,
};
use crate::{Endpoints, Engine, Engines, ResearchError, SearchResult};
use cc_catalogue::Catalogued;
use cc_egress::{EgressError, Gateway, OutboundRequest};
use cc_keychain::Keychain;
use std::collections::BTreeSet;

/// A search to run: the gateway it goes out through, the keychain Brave's key is read from by name (none
/// where there is no keychain to ask), the person's engines, where each is reached, and the project it is
/// recorded against in the outbound log.
pub struct Search<'a> {
    pub gateway: &'a Gateway,
    pub keychain: Option<&'a dyn Keychain>,
    pub engines: &'a Engines,
    pub endpoints: &'a Endpoints,
    pub project: Option<&'a str>,
}

/// What a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Searched {
    /// The results, merged: each engine's first, then each engine's second, and so on, in the engines'
    /// order; an address two engines gave is kept once, as the first gave it.
    pub results: Vec<SearchResult>,
    /// The engines that answered, in the order asked.
    pub answered: Vec<Engine>,
    /// What was skipped or failed, each in plain words.
    pub notes: Vec<String>,
}

impl Search<'_> {
    /// Brave's key from the keychain, or why Brave is skipped, in words that never hold the key.
    fn brave_key(&self) -> Result<String, String> {
        let Some(keychain) = self.keychain else {
            return Err(
                "Brave Search was skipped: there is no keychain here to read its API key from."
                    .into(),
            );
        };
        match crate::key::brave_key(keychain) {
            Ok(Some(key)) => Ok(key),
            Ok(None) => Err(
                "Brave Search was skipped: no API key for it is in the keychain. Add your Brave Search API key to use it."
                    .into(),
            ),
            Err(e) => Err(format!("Brave Search was skipped: {}", e.entry().message)),
        }
    }

    /// The engines a search here would ask now, and what each of the others switched on waits for.
    pub fn engines_ready(&self) -> (Vec<Engine>, Vec<String>) {
        let mut notes = Vec::new();
        let ready = Engine::API
            .into_iter()
            .filter(|e| self.engines.is_on(*e))
            .filter(|e| match e {
                Engine::Brave => self.brave_key().map_err(|why| notes.push(why)).is_ok(),
                _ => true,
            })
            .collect();
        (ready, notes)
    }

    fn request(&self, engine: Engine, query: &str) -> Result<OutboundRequest, String> {
        let at = &self.endpoints;
        Ok(match engine {
            Engine::Brave => brave_request(&at.brave, query, &self.brave_key()?),
            Engine::Searxng => {
                searxng_request(self.engines.searxng.as_deref().unwrap_or_default(), query)
            }
            Engine::Wikipedia => wikipedia_request(&at.wikipedia, query),
            Engine::Wikidata => wikidata_request(&at.wikidata, query),
            scraped => {
                return Err(format!(
                    "{} is a scraped engine, which this app does not run.",
                    scraped.name()
                ));
            }
        })
    }

    fn read(&self, engine: Engine, body: &[u8]) -> Result<Vec<SearchResult>, String> {
        match engine {
            Engine::Brave => parse_brave(body),
            Engine::Searxng => parse_searxng(body),
            Engine::Wikipedia => parse_wikipedia(&self.endpoints.wikipedia, body),
            Engine::Wikidata => parse_wikidata(&self.endpoints.wikidata, body),
            _ => Ok(Vec::new()),
        }
    }

    /// Asks every engine switched on that has what it needs, at once, each through the gateway as a
    /// search recorded against the project. A query of white space alone is refused: no engine is asked
    /// for nothing.
    pub async fn run(&self, query: &str) -> Result<Searched, ResearchError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(ResearchError::NoQuery);
        }
        let mut notes = Vec::new();
        let mut calls = Vec::new();
        for engine in Engine::API.into_iter().filter(|e| self.engines.is_on(*e)) {
            match self.request(engine, query) {
                Ok(req) => calls.push((engine, req.for_project(self.project.map(str::to_string)))),
                Err(why) => notes.push(why),
            }
        }
        if calls.is_empty() {
            return Err(ResearchError::NoEngine { skipped: notes });
        }
        let answers = futures_util::future::join_all(
            calls
                .into_iter()
                .map(|(engine, req)| async move { (engine, self.gateway.send(req).await) }),
        )
        .await;
        let (mut lists, mut answered) = (Vec::new(), Vec::new());
        for (engine, answer) in answers {
            let name = engine.name();
            match answer {
                // The gateway's own no is the search's: nothing may go out, whichever the engine.
                Err(
                    e @ (EgressError::BlockedByMode { .. } | EgressError::LogUnavailable { .. }),
                ) => return Err(ResearchError::Refused(e)),
                Err(e) => notes.push(format!("{name} could not be asked: {}", e.entry().message)),
                Ok(resp) if !resp.is_success() => notes.push(refusal_words(engine, resp.status)),
                Ok(resp) => match self.read(engine, &resp.body) {
                    Ok(results) => {
                        answered.push(engine);
                        lists.push(results);
                    }
                    Err(why) => notes.push(format!("{name}'s answer could not be read: {why}.")),
                },
            }
        }
        if answered.is_empty() {
            return Err(ResearchError::NoAnswer { notes });
        }
        Ok(Searched {
            results: merge(lists),
            answered,
            notes,
        })
    }
}

/// What an engine's refusal means, by its status.
fn refusal_words(engine: Engine, status: u16) -> String {
    let name = engine.name();
    match (engine, status) {
        (Engine::Brave, 401 | 403) => format!(
            "{name} refused the API key it was given (it answered {status}). Check the key and add it again."
        ),
        (Engine::Searxng, 403) => format!(
            "{name} refused the search (it answered 403): the instance's settings must list json among its formats."
        ),
        (_, 429) => format!("{name} is taking no more searches just now (it answered 429)."),
        _ => format!("{name} did not answer the search (it answered {status})."),
    }
}

/// Each list's first, then each list's second, and so on; an address given twice is kept once.
fn merge(lists: Vec<Vec<SearchResult>>) -> Vec<SearchResult> {
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    let mut lists: Vec<_> = lists.into_iter().map(Vec::into_iter).collect();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for _ in 0..longest {
        for list in &mut lists {
            if let Some(r) = list.next()
                && seen.insert(r.url.trim_end_matches('/').to_string())
            {
                out.push(r);
            }
        }
    }
    out
}
