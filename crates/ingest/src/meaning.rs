//! Search by meaning (S044): each chunk's vector from the in-app embedding model, kept with the model
//! that made it, and a search that fuses full-text and meaning hits by reciprocal rank. The model is
//! behind [`Embed`], so this crate never names one.

use crate::{Chunk, ChunkHit, IngestError, MIGRATIONS, Result, chunk_from, search};
use cc_catalogue::Entry;
use cc_store::{ProjectStore, Val};
use std::collections::BTreeMap;

/// Embeds documents' text by meaning: the in-app model behind it.
pub trait Embed {
    /// The model's id, kept with every vector it makes.
    fn model(&self) -> &str;
    /// One unit vector per text, in order.
    fn documents(&mut self, texts: &[String]) -> std::result::Result<Vec<Vec<f32>>, Entry>;
}

/// What embedding the chunks did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbedReport {
    pub embedded: usize,
    /// Chunks that had a vector from this model already.
    pub already: usize,
    /// Stopped before every chunk was embedded; the rest are embedded next time.
    pub stopped: bool,
}

/// Chunks embedded together.
const BATCH: usize = 16;
/// Candidates each kind of search brings to the fusion.
const CANDIDATES: usize = 50;
/// The fusion's constant: the usual 60.
const RRF_K: f64 = 60.0;

/// Embeds every chunk with no vector from `embed`'s model yet, telling `progress` the chunks done
/// and to do, and asking `stop` before each batch.
pub fn embed_chunks(
    store: &ProjectStore,
    embed: &mut dyn Embed,
    mut progress: impl FnMut(usize, usize),
    stop: &dyn Fn() -> bool,
) -> Result<EmbedReport> {
    store.migrate(MIGRATIONS)?;
    let model = embed.model().to_string();
    let todo = store.db().rows(
        "SELECT c.n, c.text FROM chunk c
         WHERE NOT EXISTS (SELECT 1 FROM chunk_vector v WHERE v.chunk_n = c.n AND v.model = ?1)
         ORDER BY c.n",
        &[Val::from(&model)],
    )?;
    let total = store
        .db()
        .rows("SELECT count(*) FROM chunk", &[])?
        .first()
        .map_or(0, |r| usize::try_from(r.int(0).unwrap_or(0)).unwrap_or(0));
    let mut report = EmbedReport {
        already: total.saturating_sub(todo.len()),
        ..EmbedReport::default()
    };
    for batch in todo.chunks(BATCH) {
        if stop() {
            report.stopped = true;
            break;
        }
        let texts: Vec<String> = batch
            .iter()
            .map(|r| r.text(1).map(str::to_string))
            .collect::<std::result::Result<_, _>>()?;
        let vectors = embed.documents(&texts).map_err(IngestError::Embed)?;
        for (row, v) in batch.iter().zip(vectors) {
            store.db().exec(
                "INSERT OR REPLACE INTO chunk_vector (chunk_n, model, vector) VALUES (?1, ?2, ?3)",
                &[
                    Val::Int(row.int(0)?),
                    Val::from(&model),
                    Val::Blob(to_bytes(&v)),
                ],
            )?;
        }
        report.embedded += batch.len();
        progress(report.embedded, todo.len());
    }
    Ok(report)
}

/// The chunks nearest `query` by meaning among those `model` embedded, best first, with their
/// similarity (the vectors are unit length, so their dot product).
pub fn search_by_meaning(
    store: &ProjectStore,
    model: &str,
    query: &[f32],
    limit: usize,
) -> Result<Vec<(Chunk, f32)>> {
    store.migrate(MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT c.id, c.doc_id, c.start_char, c.end_char, c.text, v.vector
         FROM chunk_vector v JOIN chunk c ON c.n = v.chunk_n
         WHERE v.model = ?1",
        &[Val::from(model)],
    )?;
    let mut scored = Vec::with_capacity(rows.len());
    for r in &rows {
        let v = from_bytes(r.blob(5)?);
        let score: f32 = v.iter().zip(query).map(|(a, b)| a * b).sum();
        scored.push((chunk_from(r)?, score));
    }
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.id.cmp(&b.0.id)));
    scored.truncate(limit);
    crate::with_headings(store, scored.iter_mut().map(|(c, _)| c))?;
    Ok(scored)
}

/// Full-text and meaning hits fused by reciprocal rank (each list's 1 / (60 + rank) summed), best
/// first. With no query vector it is the full-text search. A hit only meaning found carries the
/// start of its text as its snippet.
pub fn search_hybrid(
    store: &ProjectStore,
    query: &str,
    limit: usize,
    meaning: Option<(&str, &[f32])>,
) -> Result<Vec<ChunkHit>> {
    let words = search(store, query, CANDIDATES.max(limit))?;
    let Some((model, vector)) = meaning else {
        return Ok(words.into_iter().take(limit).collect());
    };
    let near = search_by_meaning(store, model, vector, CANDIDATES.max(limit))?;
    let mut fused: BTreeMap<String, (f64, ChunkHit)> = BTreeMap::new();
    for (rank, hit) in words.into_iter().enumerate() {
        let score = 1.0 / (RRF_K + rank as f64 + 1.0);
        fused.insert(hit.chunk.id.clone(), (score, hit));
    }
    for (rank, (chunk, _)) in near.into_iter().enumerate() {
        let score = 1.0 / (RRF_K + rank as f64 + 1.0);
        match fused.get_mut(&chunk.id) {
            Some((s, _)) => *s += score,
            None => {
                let snippet: String = chunk.text.chars().take(160).collect();
                let snippet = if chunk.text.chars().count() > 160 {
                    format!("{snippet}…")
                } else {
                    snippet
                };
                fused.insert(
                    chunk.id.clone(),
                    (
                        score,
                        ChunkHit {
                            chunk,
                            snippet,
                            rank: 0.0,
                        },
                    ),
                );
            }
        }
    }
    let mut out: Vec<(f64, ChunkHit)> = fused.into_values().collect();
    out.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| a.1.chunk.id.cmp(&b.1.chunk.id))
    });
    Ok(out
        .into_iter()
        .take(limit)
        .map(|(score, mut hit)| {
            hit.rank = -score;
            hit
        })
        .collect())
}

fn to_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn from_bytes(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

#[cfg(test)]
mod tests;
