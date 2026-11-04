//! Gathering the rows the Codex's own pages are written from, through the public reads of the crates
//! that own them (`ingest` for documents, `graph` for the map), never their tables.

use cc_graph::Graph;
use cc_ingest::DocState;
use cc_store::ProjectStore;

use crate::writer::extraction_path;
use crate::{CaseFacts, Codex, Result, SourceRow};

/// One source row per document the project lists, in path order, with the size of its text.
pub fn gather_sources(store: &ProjectStore) -> Result<Vec<SourceRow>> {
    let mut rows = Vec::new();
    for document in cc_ingest::documents(store)? {
        let parsed = cc_ingest::parsed(store, &document.id)?;
        rows.push(SourceRow {
            chars: parsed.as_ref().map(|p| p.text.chars().count()),
            pages: parsed.as_ref().map(|p| p.pages.len().max(1)),
            document,
            extracted: None,
        });
    }
    Ok(rows)
}

/// The case index's facts that live in rows the Codex can read: documents by state, what was not
/// read and why, documents never extracted (no extraction page), and the map's counts. The caller
/// adds what only it knows (the brief, runs, checks, the last output), for example
/// `CaseFacts { brief, latest_runs, ..gather_case_facts(store)? }`.
pub fn gather_case_facts(store: &ProjectStore) -> Result<CaseFacts> {
    let codex = Codex::new(store)?;
    let extracted: Vec<String> = codex
        .rows_listed()?
        .into_iter()
        .map(|(p, _)| p.path)
        .collect();
    let mut facts = CaseFacts::default();
    for d in cc_ingest::documents(store)? {
        facts.documents_listed += 1;
        match d.state {
            DocState::Parsed => facts.documents_read += 1,
            DocState::ReadInPart => facts.documents_read_in_part += 1,
            DocState::Missing => facts.documents_missing += 1,
            DocState::Unreadable => facts.not_read.push(format!(
                "{}: {}",
                d.path,
                d.problem.as_deref().unwrap_or("no parser could read it")
            )),
        }
        let has_text = matches!(d.state, DocState::Parsed | DocState::ReadInPart);
        if has_text && !extracted.contains(&extraction_path(&d.id)) {
            facts.never_extracted.push(d.path.clone());
        }
    }
    let stats = Graph::new(store)?.stats()?;
    if stats.nodes > 0 || stats.edges > 0 {
        facts.graph_nodes = Some(stats.nodes);
        facts.graph_edges = Some(stats.edges);
    }
    Ok(facts)
}
