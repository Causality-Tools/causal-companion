//! What one question has embedded and searched already (S440). A question's words are turned into a
//! vector once and each project is searched once for them, as deep as the search tool shows; the
//! passages the question starts from, the thirty System One reorders and the tool's own list are all
//! cut from that one search, and System One's order is kept beside it. The same words asked for again,
//! by the run's own `search_project`, embed, search and reorder nothing. Other words are another
//! search: a question cut to the tool's 200 characters is not the question. How the words are spaced
//! is not part of them.
//!
//! Nothing is kept past the question, and nothing that failed is kept at all: a vector that could not
//! be made, a search made without it, or a reordering System One did not finish is tried again by the
//! next call, as it was before.

use crate::{Embedding, Result};
use cc_store::ProjectStore;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// A query's vector, with the id of the model that made it.
pub(crate) type Vector = (String, Vec<f32>);

#[derive(Default)]
pub(crate) struct Searched {
    vectors: Mutex<BTreeMap<String, Vector>>,
    gathered: Mutex<BTreeMap<String, Arc<cc_ingest::Gathered>>>,
    /// System One's order of a query's first passages, by their chunk ids, best first.
    orders: Mutex<BTreeMap<String, Vec<String>>>,
    /// How many times the projects were searched.
    searches: AtomicUsize,
}

/// A question's words as they are kept and searched by: each a space apart, so the same words set
/// out with a line break or two spaces, as a person types them and as the run's own search rebuilds
/// them, are one search.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Searched {
    /// `text`'s vector by meaning, made once; none with search by meaning off, or when the model is
    /// not here or could not embed it (which is not kept).
    pub(crate) fn vector(
        &self,
        by_meaning: bool,
        embedding: &Embedding,
        models: &Path,
        text: &str,
    ) -> Option<Vector> {
        if !by_meaning {
            return None;
        }
        let text = words(text);
        if let Some(v) = held(&self.vectors).get(&text) {
            return Some(v.clone());
        }
        let v = crate::embedding::query_vector(embedding, models, &text)?;
        held(&self.vectors).insert(text, v.clone());
        Some(v)
    }

    /// The search of `store` and the projects it draws on for `query`, made once, deep enough for a
    /// list of `depth`. One made before is checked first ([`cc_ingest::Gathered::stands`]): with a
    /// passage changed or gone, or other projects drawn on, it and System One's order of it are
    /// dropped and the search is made again.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn gathered(
        &self,
        by_meaning: bool,
        embedding: &Embedding,
        models: &Path,
        store: &ProjectStore,
        drawn: &[cc_ingest::Drawn<'_>],
        query: &str,
        depth: usize,
    ) -> Result<Arc<cc_ingest::Gathered>> {
        let query = words(query);
        let query = query.as_str();
        let before = held(&self.gathered).get(query).cloned();
        if let Some(found) = before {
            if found.depth() >= depth && found.stands(store, drawn) {
                return Ok(found);
            }
            held(&self.gathered).remove(query);
            held(&self.orders).remove(query);
        }
        let vector = self.vector(by_meaning, embedding, models, query);
        let found = Arc::new(cc_ingest::gather_across(
            store,
            drawn,
            query,
            depth,
            vector.as_ref().map(|(m, v)| (m.as_str(), v.as_slice())),
        )?);
        self.searches.fetch_add(1, Ordering::Relaxed);
        // Made by words alone because the meaning model failed, it is not kept: the next search asks
        // the model again.
        if vector.is_some() || !by_meaning || !crate::embedding::downloaded(models) {
            held(&self.gathered).insert(query.to_string(), found.clone());
        }
        Ok(found)
    }

    /// System One's order of `query`'s first passages, when it gave one for the search kept.
    pub(crate) fn order(&self, query: &str) -> Option<Vec<String>> {
        held(&self.orders).get(&words(query)).cloned()
    }

    /// Keeps System One's order of `query`'s first passages, beside the search it was made on.
    pub(crate) fn keep_order(&self, query: &str, order: Vec<String>) {
        let query = words(query);
        if held(&self.gathered).contains_key(&query) {
            held(&self.orders).insert(query, order);
        }
    }

    /// How many times the projects were searched for this question.
    #[cfg(test)]
    pub(crate) fn searches(&self) -> usize {
        self.searches.load(Ordering::Relaxed)
    }
}
