//! The in-app embedding model (S019, S044): loaded once, the first time a project is mapped or
//! searched by meaning, if the person has downloaded it; until then search is by words alone.

use crate::{App, AppError, Embedding, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_local_models::{Device, Embedder, Kind, QWEN3_EMBEDDING_0_6B_QDRANT as MODEL};
use cc_store::ProjectEntry;
use std::path::Path;

/// CPU threads the model may use.
const EMBED_THREADS: usize = 4;

/// The model behind ingest's [`cc_ingest::Embed`].
/// The embedder, its passages answered from the response cache where they can be (S153): a passage
/// embedded for one Shared project is not embedded again for another. It is locked a batch at a time,
/// so a question's search embeds its query between batches of a map's (S044).
struct Model<'a> {
    embedding: &'a Embedding,
    models: &'a Path,
    cache: &'a cc_models::ResponseCache,
    project: &'a str,
    private: bool,
}

impl cc_ingest::Embed for Model<'_> {
    fn model(&self) -> &str {
        MODEL.id
    }

    fn documents(&mut self, texts: &[String]) -> std::result::Result<Vec<Vec<f32>>, Entry> {
        let (project, private) = (Some(self.project), self.private);
        let mut out: Vec<Option<Vec<f32>>> = texts
            .iter()
            .map(|t| self.cache.embedding(project, private, MODEL.id, t))
            .collect();
        let missing: Vec<String> = texts
            .iter()
            .zip(&out)
            .filter(|(_, v)| v.is_none())
            .map(|(t, _)| t.clone())
            .collect();
        if !missing.is_empty() {
            let made = {
                let mut slot = self.embedding.lock().unwrap_or_else(|p| p.into_inner());
                ready(&mut slot, self.models)?;
                let Some(embedder) = slot.as_mut() else {
                    return Err(Entry::new(
                        "app/meaning-model-gone",
                        "The meaning model is no longer on this computer.",
                        "Download it again in Settings › On this computer.",
                    ));
                };
                embedder
                    .embed(&missing, Kind::Document)
                    .map_err(|e| e.entry())?
            };
            let mut made = missing.iter().zip(made);
            for slot in out.iter_mut().filter(|v| v.is_none()) {
                if let Some((text, v)) = made.next() {
                    self.cache
                        .keep_embedding(project, private, MODEL.id, text, &v);
                    *slot = Some(v);
                }
            }
        }
        Ok(out.into_iter().flatten().collect())
    }
}

/// Whether every file of the model is here at its size (each is hash-checked as it loads).
fn here(models: &Path) -> bool {
    MODEL.files.iter().all(|f| {
        models
            .join(f.sha256)
            .metadata()
            .is_ok_and(|m| m.len() == f.size)
    })
}

/// Loads the model into `slot` if it is here and not loaded yet: true once ready, false when it is
/// not downloaded.
fn ready(slot: &mut Option<Embedder>, models: &Path) -> std::result::Result<bool, Entry> {
    if slot.is_some() {
        return Ok(true);
    }
    if !here(models) {
        return Ok(false);
    }
    *slot =
        Some(Embedder::load(&MODEL, models, EMBED_THREADS, Device::Cpu).map_err(|e| e.entry())?);
    Ok(true)
}

/// A query's vector, with the model's id, for `search_project`; none when the model is not here or
/// could not embed it, so the search goes on by words.
pub(crate) fn query_vector(
    embedding: &Embedding,
    models: &Path,
    text: &str,
) -> Option<(String, Vec<f32>)> {
    let mut slot = embedding.lock().unwrap_or_else(|p| p.into_inner());
    if !ready(&mut slot, models).ok()? {
        return None;
    }
    let v = slot
        .as_mut()?
        .embed(&[text.to_string()], Kind::Query)
        .ok()?
        .pop()?;
    Some((MODEL.id.to_string(), v))
}

/// Why search cannot use meaning although the model is downloaded, in words; none when it can, or when
/// the model is not downloaded, where search by words alone is expected.
pub(crate) fn meaning_failure(embedding: &Embedding, models: &Path) -> Option<String> {
    let mut slot = embedding.lock().unwrap_or_else(|p| p.into_inner());
    ready(&mut slot, models).err().map(|e| {
        format!(
            "Search found passages by words alone: the meaning model is downloaded but did not load ({}).",
            e.message.trim_end_matches('.')
        )
    })
}

impl App {
    /// The shared embedder and where its files are, for a run's searches.
    pub(crate) fn embedding(&self) -> (Embedding, std::path::PathBuf) {
        (self.embedder.clone(), self.data_dir().models())
    }

    /// Embeds the project's chunks not yet embedded by meaning, telling `progress` the chunks done and
    /// to do; none when the model is not downloaded.
    pub fn embed_project(
        &self,
        project: &ProjectEntry,
        progress: impl FnMut(usize, usize),
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<cc_ingest::EmbedReport>> {
        let models = self.data_dir().models();
        {
            let mut slot = self.embedder.lock().unwrap_or_else(|p| p.into_inner());
            if !ready(&mut slot, &models).map_err(AppError::Work)? {
                return Ok(None);
            }
        }
        let store = self.open_project(&project.id)?;
        let mut model = Model {
            embedding: &self.embedder,
            models: &models,
            cache: &self.cache,
            project: &project.id,
            private: project.private,
        };
        let report = cc_ingest::embed_chunks(&store, &mut model, progress, stop)?;
        Ok(Some(report))
    }
}

impl App {
    /// What the project's search by meaning cannot reach yet, in words, when the meaning model is here and
    /// some of its passages wait for this model's vectors (S019): after the model changes, or while new
    /// passages wait. None when search by meaning reaches every passage, or the model is not downloaded.
    pub fn meaning_behind(&self, project: &ProjectEntry) -> Result<Option<String>> {
        let store = self.open_project(&project.id)?;
        behind_in(&self.data_dir().models(), &store)
    }
}

/// [`App::meaning_behind`] for a project already open.
pub(crate) fn behind_in(models: &Path, store: &cc_store::ProjectStore) -> Result<Option<String>> {
    if !here(models) {
        return Ok(None);
    }
    Ok(behind_words(&cc_ingest::meaning_of(store, MODEL.id)?))
}

/// "Search by meaning reaches 120 of 400 passages: …", when some wait for the model's vectors.
pub(crate) fn behind_words(m: &cc_ingest::Meaning) -> Option<String> {
    if !m.behind() {
        return None;
    }
    let (n, of) = (m.embedded, m.total);
    Some(match &m.recorded {
        Some(before) if before != MODEL.id => format!(
            "Search by meaning reaches {n} of {of} passages: the meaning model changed to {}, and the rest are \
             being embedded with it. Until then they are found by words alone.",
            MODEL.name
        ),
        _ => format!(
            "Search by meaning reaches {n} of {of} passages: the rest are being embedded with {}, and until then \
             are found by words alone.",
            MODEL.name
        ),
    })
}

/// The id of the model that embeds, and its files' total size, for the person's words.
pub fn embedding_model() -> (&'static str, &'static str) {
    (MODEL.id, MODEL.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_search_by_meaning_cannot_reach_yet_is_said_and_why() {
        let m = |embedded, recorded: Option<&str>| cc_ingest::Meaning {
            embedded,
            total: 400,
            recorded: recorded.map(str::to_string),
        };
        assert_eq!(behind_words(&m(400, Some(MODEL.id))), None);
        assert_eq!(
            behind_words(&m(120, Some("an-older-model"))).as_deref(),
            Some(
                format!(
                    "Search by meaning reaches 120 of 400 passages: the meaning model changed to {}, and the rest \
                     are being embedded with it. Until then they are found by words alone.",
                    MODEL.name
                )
                .as_str()
            )
        );
        assert_eq!(
            behind_words(&m(390, Some(MODEL.id))).as_deref(),
            Some(
                format!(
                    "Search by meaning reaches 390 of 400 passages: the rest are being embedded with {}, and until \
                     then are found by words alone.",
                    MODEL.name
                )
                .as_str()
            )
        );
    }
}
