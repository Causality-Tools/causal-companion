//! Search by meaning (S044): each chunk's vector from the in-app embedding model, kept with the model
//! that made it, and a search that fuses full-text and meaning hits by reciprocal rank. The model is
//! behind [`Embed`], so this crate never names one.

use crate::{ANSWERS, Chunk, ChunkHit, IngestError, MIGRATIONS, Result, chunk_from, search};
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

/// Chunks sent to the model together (S472): one request, and one write, a batch.
const BATCH: usize = 64;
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
        store.db().tx(|tx| -> Result<()> {
            for (row, v) in batch.iter().zip(&vectors) {
                tx.exec(
                    "INSERT OR REPLACE INTO chunk_vector (chunk_n, model, vector) VALUES (?1, ?2, ?3)",
                    &[
                        Val::Int(row.int(0)?),
                        Val::from(&model),
                        Val::Blob(to_bytes(v)),
                    ],
                )?;
            }
            Ok(())
        })?;
        report.embedded += batch.len();
        progress(report.embedded, todo.len());
    }
    // Every passage has a vector by this model now: the project's search by meaning is this model's.
    if !report.stopped {
        store.db().exec(
            "INSERT INTO meaning_model (one, model) VALUES (1, ?1)
             ON CONFLICT (one) DO UPDATE SET model = excluded.model",
            &[Val::from(&model)],
        )?;
    }
    Ok(report)
}

/// How far a project's search by meaning reaches with `model` (S019): the passages it has embedded, of
/// all, and the model the project's passages were last all embedded with, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meaning {
    pub embedded: usize,
    pub total: usize,
    pub recorded: Option<String>,
}

impl Meaning {
    /// Some passages wait for `model`'s vectors.
    pub fn behind(&self) -> bool {
        self.embedded < self.total
    }
}

/// How far `model` reaches in the project's passages, and the model it records.
pub fn meaning_of(store: &ProjectStore, model: &str) -> Result<Meaning> {
    store.migrate(MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT (SELECT count(*) FROM chunk),
                (SELECT count(*) FROM chunk_vector v JOIN chunk c ON c.n = v.chunk_n WHERE v.model = ?1),
                (SELECT model FROM meaning_model WHERE one = 1)",
        &[Val::from(model)],
    )?;
    let r = rows.first();
    let n = |i: usize| {
        r.and_then(|r| r.int(i).ok())
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0)
    };
    Ok(Meaning {
        total: n(0),
        embedded: n(1),
        recorded: r.and_then(|r| r.opt_text(2).ok().flatten().map(str::to_string)),
    })
}

/// The chunks nearest `query` by meaning among those `model` embedded that may answer ([`ANSWERS`]),
/// best first, with their similarity (the vectors are unit length, so their dot product).
pub fn search_by_meaning(
    store: &ProjectStore,
    model: &str,
    query: &[f32],
    limit: usize,
) -> Result<Vec<(Chunk, f32)>> {
    let mut scored = nearest(store, model, query, limit)?;
    crate::with_headings(store, scored.iter_mut().map(|(c, _)| c))?;
    Ok(scored)
}

/// [`search_by_meaning`]'s chunks before their headings are worked out (S440).
fn nearest(
    store: &ProjectStore,
    model: &str,
    query: &[f32],
    limit: usize,
) -> Result<Vec<(Chunk, f32)>> {
    store.migrate(MIGRATIONS)?;
    let rows = store.db().rows(
        &format!(
            "SELECT c.id, c.doc_id, c.start_char, c.end_char, c.text, v.vector
             FROM chunk_vector v JOIN chunk c ON c.n = v.chunk_n
             JOIN document d ON d.id = c.doc_id
             WHERE v.model = ?1 AND {ANSWERS}"
        ),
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

/// Each document's passages' vectors by the project's meaning model, by document id, the passages in
/// their order (S475, arc F1): what a document's meaning and the folder's topics are made from. Empty
/// before the folder is indexed by meaning.
pub fn document_vectors(
    store: &ProjectStore,
) -> Result<std::collections::HashMap<String, Vec<Vec<f32>>>> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT c.doc_id, v.vector FROM chunk c JOIN chunk_vector v ON v.chunk_n = c.n
         WHERE v.model = (SELECT model FROM meaning_model WHERE one = 1)
         ORDER BY c.doc_id, c.seq",
        &[],
    )?;
    let mut out: std::collections::HashMap<String, Vec<Vec<f32>>> =
        std::collections::HashMap::new();
    for r in &rows {
        out.entry(r.text(0)?.to_string())
            .or_default()
            .push(from_bytes(r.blob(1)?));
    }
    Ok(out)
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

/// A project a question draws on, beside the asking project's own (S158, ADR 0083): its id, its name
/// and its file, opened to read only.
pub struct Drawn<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub store: &'a ProjectStore,
}

/// An id from a project drawn on, `{project}/{id}`, so it never meets the same id in another file:
/// a document's id depends only on its path, so `README.md` has the same id in every project.
pub fn qualify(project: &str, id: &str) -> String {
    format!("{project}/{id}")
}

/// The project an id came from, when it came from one drawn on, and the id in its own file.
pub fn unqualify(id: &str) -> (Option<&str>, &str) {
    match id.split_once('/') {
        Some((project, rest)) => (Some(project), rest),
        None => (None, id),
    }
}

/// [`search_hybrid`] over the asking project's file and each one it draws on: each searched in its
/// own file, a drawn project's hits given qualified ids ([`qualify`]), and the lists fused by rank
/// (each hit's 1 / (60 + its place in its own list)), the asking project's first on a tie. A project
/// drawn on that cannot be searched is passed over and named in the second value.
pub fn search_across(
    own: &ProjectStore,
    drawn: &[Drawn<'_>],
    query: &str,
    limit: usize,
    meaning: Option<(&str, &[f32])>,
) -> Result<(Vec<ChunkHit>, Vec<String>)> {
    let mut lists = vec![search_hybrid(own, query, limit, meaning)?];
    let mut passed_over = Vec::new();
    for d in drawn {
        match search_hybrid(d.store, query, limit, meaning) {
            Ok(hits) => lists.push(
                hits.into_iter()
                    .map(|mut h| {
                        h.chunk.id = qualify(d.id, &h.chunk.id);
                        h.chunk.doc_id = qualify(d.id, &h.chunk.doc_id);
                        h
                    })
                    .collect(),
            ),
            Err(_) => passed_over.push(d.name.to_string()),
        }
    }
    if lists.len() == 1 {
        return Ok((lists.remove(0), passed_over));
    }
    let mut fused: Vec<(f64, usize, ChunkHit)> = Vec::new();
    for (list, hits) in lists.into_iter().enumerate() {
        for (rank, hit) in hits.into_iter().enumerate() {
            fused.push((1.0 / (RRF_K + rank as f64 + 1.0), list, hit));
        }
    }
    fused.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    Ok((
        fused.into_iter().take(limit).map(|(_, _, h)| h).collect(),
        passed_over,
    ))
}

/// One project's two lists for a query, each as deep as it was gathered, their headings not yet read.
struct Channels {
    words: Vec<ChunkHit>,
    /// The chunks nearest by meaning, best first; none when the search had no query vector.
    near: Option<Vec<Chunk>>,
}

impl Channels {
    fn gather(
        store: &ProjectStore,
        query: &str,
        depth: usize,
        meaning: Option<(&str, &[f32])>,
    ) -> Result<Self> {
        let words = crate::search_unheaded(store, query, depth)?;
        let near = match meaning {
            Some((model, vector)) => Some(
                nearest(store, model, vector, depth)?
                    .into_iter()
                    .map(|(chunk, _)| chunk)
                    .collect(),
            ),
            None => None,
        };
        Ok(Self { words, near })
    }

    /// The first `limit` hits as [`search_hybrid`] fuses them at that limit: from each list's first
    /// [`CANDIDATES`], or its first `limit` when that is more. Both lists are ordered the same way
    /// whatever their depth, so the start of a deeper one is the shallower one.
    fn first(&self, store: &ProjectStore, limit: usize) -> Result<Vec<ChunkHit>> {
        let deep = CANDIDATES.max(limit);
        let mut hits: Vec<ChunkHit> = match &self.near {
            None => self.words.iter().take(limit).cloned().collect(),
            Some(near) => {
                let mut fused: BTreeMap<&str, (f64, ChunkHit)> = BTreeMap::new();
                for (rank, hit) in self.words.iter().take(deep).enumerate() {
                    let score = 1.0 / (RRF_K + rank as f64 + 1.0);
                    fused.insert(&hit.chunk.id, (score, hit.clone()));
                }
                for (rank, chunk) in near.iter().take(deep).enumerate() {
                    let score = 1.0 / (RRF_K + rank as f64 + 1.0);
                    match fused.get_mut(chunk.id.as_str()) {
                        Some((s, _)) => *s += score,
                        None => {
                            fused.insert(&chunk.id, (score, meaning_hit(chunk.clone())));
                        }
                    }
                }
                let mut out: Vec<(f64, ChunkHit)> = fused.into_values().collect();
                out.sort_by(|a, b| {
                    b.0.total_cmp(&a.0)
                        .then_with(|| a.1.chunk.id.cmp(&b.1.chunk.id))
                });
                out.into_iter()
                    .take(limit)
                    .map(|(score, mut hit)| {
                        hit.rank = -score;
                        hit
                    })
                    .collect()
            }
        };
        crate::with_headings(store, hits.iter_mut().map(|h| &mut h.chunk))?;
        Ok(hits)
    }

    /// Whether every chunk gathered is still in the project with the text it had, in a document
    /// that may still answer ([`ANSWERS`]).
    fn stands(&self, store: &ProjectStore) -> Result<bool> {
        let mut had: BTreeMap<&str, &str> = BTreeMap::new();
        for c in self
            .words
            .iter()
            .map(|h| &h.chunk)
            .chain(self.near.iter().flatten())
        {
            had.insert(&c.id, &c.text);
        }
        let ids: Vec<&str> = had.keys().copied().collect();
        // Asked a few hundred at a time, under SQLite's limit on a statement's values.
        for some in ids.chunks(500) {
            let marks = vec!["?"; some.len()].join(", ");
            let rows = store.db().rows(
                &format!(
                    "SELECT c.id, c.text FROM chunk c JOIN document d ON d.id = c.doc_id
                     WHERE c.id IN ({marks}) AND {ANSWERS}"
                ),
                &some.iter().map(|id| Val::from(*id)).collect::<Vec<_>>(),
            )?;
            if rows.len() != some.len() {
                return Ok(false);
            }
            for r in &rows {
                if had.get(r.text(0)?).copied() != Some(r.text(1)?) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// A hit only meaning found: the start of its text is its snippet.
fn meaning_hit(chunk: Chunk) -> ChunkHit {
    let snippet: String = chunk.text.chars().take(160).collect();
    let snippet = if chunk.text.chars().count() > 160 {
        format!("{snippet}…")
    } else {
        snippet
    };
    ChunkHit {
        chunk,
        snippet,
        rank: 0.0,
    }
}

/// One query's search of the asking project and each it draws on, made once and kept for as long as
/// one question is worked on (S440): every list [`search_across`] would search for, gathered as deep
/// as the question will need, so each shorter list it asks for later is cut from these and nothing
/// is searched again.
pub struct Gathered {
    depth: usize,
    own: Channels,
    /// Each project drawn on that could be searched, by its id.
    drawn: Vec<(String, Channels)>,
    passed_over: Vec<String>,
}

/// Searches as [`search_across`] does, once, as deep as a list of `depth` hits needs.
pub fn gather_across(
    own: &ProjectStore,
    drawn: &[Drawn<'_>],
    query: &str,
    depth: usize,
    meaning: Option<(&str, &[f32])>,
) -> Result<Gathered> {
    let deep = CANDIDATES.max(depth);
    let mut out = Gathered {
        depth,
        own: Channels::gather(own, query, deep, meaning)?,
        drawn: Vec::new(),
        passed_over: Vec::new(),
    };
    for d in drawn {
        match Channels::gather(d.store, query, deep, meaning) {
            Ok(found) => out.drawn.push((d.id.to_string(), found)),
            Err(_) => out.passed_over.push(d.name.to_string()),
        }
    }
    Ok(out)
}

impl Gathered {
    /// The deepest list it can give.
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// The projects drawn on that could not be searched, by name.
    pub fn passed_over(&self) -> &[String] {
        &self.passed_over
    }

    /// The first `limit` hits, exactly as [`search_across`] gives them at that limit, for a `limit`
    /// no deeper than it was gathered for. Each hit's heading is read here, from its document as it
    /// now stands. A project no longer among `drawn` gives nothing.
    pub fn first(
        &self,
        own: &ProjectStore,
        drawn: &[Drawn<'_>],
        limit: usize,
    ) -> Result<Vec<ChunkHit>> {
        let limit = limit.min(self.depth);
        let mut lists = vec![self.own.first(own, limit)?];
        for (id, found) in &self.drawn {
            let Some(d) = drawn.iter().find(|d| d.id == id) else {
                continue;
            };
            let Ok(hits) = found.first(d.store, limit) else {
                continue;
            };
            lists.push(
                hits.into_iter()
                    .map(|mut h| {
                        h.chunk.id = qualify(id, &h.chunk.id);
                        h.chunk.doc_id = qualify(id, &h.chunk.doc_id);
                        h
                    })
                    .collect(),
            );
        }
        if lists.len() == 1 {
            return Ok(lists.remove(0));
        }
        let mut fused: Vec<(f64, usize, ChunkHit)> = Vec::new();
        for (list, hits) in lists.into_iter().enumerate() {
            for (rank, hit) in hits.into_iter().enumerate() {
                fused.push((1.0 / (RRF_K + rank as f64 + 1.0), list, hit));
            }
        }
        fused.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        Ok(fused.into_iter().take(limit).map(|(_, _, h)| h).collect())
    }

    /// Whether what was gathered may still be shown (S440): the same projects are drawn on, each was
    /// searched, and every passage gathered is still in its project with the text it had, in a
    /// document that may still answer. Otherwise the search is made again. A passage mapped since is
    /// not looked for: the question's search is the one made when it was asked.
    pub fn stands(&self, own: &ProjectStore, drawn: &[Drawn<'_>]) -> bool {
        if !self.passed_over.is_empty()
            || drawn.len() != self.drawn.len()
            || !self.own.stands(own).unwrap_or(false)
        {
            return false;
        }
        self.drawn
            .iter()
            .zip(drawn)
            .all(|((id, found), d)| d.id == id && found.stands(d.store).unwrap_or(false))
    }
}

/// The file a document id is read from: the asking project's for its own ids, the project drawn on
/// for a qualified one, with the id in that file. None for a project not drawn on.
pub fn file_of<'a>(
    own: &'a ProjectStore,
    drawn: &'a [Drawn<'a>],
    doc: &'a str,
) -> Option<(&'a ProjectStore, &'a str)> {
    match unqualify(doc) {
        (None, id) => Some((own, id)),
        (Some(p), id) => drawn.iter().find(|d| d.id == p).map(|d| (d.store, id)),
    }
}

/// A document's parsed text, from whichever file it is in ([`file_of`]).
pub fn parsed_across(
    own: &ProjectStore,
    drawn: &[Drawn<'_>],
    doc: &str,
) -> Result<Option<crate::Parsed>> {
    match file_of(own, drawn, doc) {
        Some((store, id)) => crate::parsed(store, id),
        None => Ok(None),
    }
}

/// A document's chunks, from whichever file it is in, with ids as the question knows them.
pub fn chunks_across(own: &ProjectStore, drawn: &[Drawn<'_>], doc: &str) -> Result<Vec<Chunk>> {
    let Some((store, id)) = file_of(own, drawn, doc) else {
        return Ok(Vec::new());
    };
    let mut chunks = crate::chunks(store, id)?;
    if let (Some(p), _) = unqualify(doc) {
        for c in &mut chunks {
            c.id = qualify(p, &c.id);
            c.doc_id = qualify(p, &c.doc_id);
        }
    }
    Ok(chunks)
}

/// Every document a question can read: the asking project's, then each drawn project's with its id
/// qualified and its path under the project's name ("Company project › sales/case-studies.md").
pub fn documents_across(own: &ProjectStore, drawn: &[Drawn<'_>]) -> Result<Vec<crate::Document>> {
    let mut docs = crate::documents(own)?;
    for d in drawn {
        if let Ok(theirs) = crate::documents(d.store) {
            docs.extend(theirs.into_iter().map(|mut doc| {
                doc.id = qualify(d.id, &doc.id);
                doc.path = format!("{} › {}", d.name, doc.path);
                doc
            }));
        }
    }
    Ok(docs)
}

/// A handle's key from a project drawn on (S158): a span's document qualified (`span:{project}/doc_…`),
/// so it reads from that project's file like any of its documents; any other key (a node, a link, the
/// graph's evidence) under `@{project}/`, so a walk from it runs in that project's graph.
pub fn qualify_key(project: &str, key: &str) -> String {
    match key.strip_prefix("span:") {
        Some(rest) => format!("span:{}", qualify(project, rest)),
        None => format!("@{project}/{key}"),
    }
}

/// The project a handle's key came from, when one drawn on, and the key in its own file.
pub fn unqualify_key(key: &str) -> (Option<&str>, String) {
    if let Some(rest) = key.strip_prefix("span:") {
        return match unqualify(rest) {
            (Some(p), r) => (Some(p), format!("span:{r}")),
            (None, _) => (None, key.to_string()),
        };
    }
    match key.strip_prefix('@').and_then(|r| r.split_once('/')) {
        Some((p, r)) => (Some(p), r.to_string()),
        None => (None, key.to_string()),
    }
}

/// Whether a project's file can be searched by meaning with `model`: it holds chunks, and every chunk
/// has a vector by that model. A project drawn on whose passages another model embedded, or none yet,
/// is searched by its words alone (S158).
pub fn searchable_by_meaning(store: &ProjectStore, model: &str) -> Result<bool> {
    store.migrate(MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT (SELECT count(*) FROM chunk),
                (SELECT count(*) FROM chunk_vector WHERE model = ?1)",
        &[cc_store::Val::from(model)],
    )?;
    let n = |i: usize| rows.first().and_then(|r| r.int(i).ok()).unwrap_or(0);
    Ok(n(0) > 0 && n(1) >= n(0))
}
