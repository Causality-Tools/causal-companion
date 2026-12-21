//! Gathering the rows the Wiki's own pages are written from, through the public reads of the crates
//! that own them (`ingest` for documents, `graph` for the map), never their tables.

use std::collections::HashMap;

use cc_graph::{Graph, NodeId};
use cc_ingest::DocState;
use cc_store::ProjectStore;

use crate::writer::extraction_path;
use crate::{CaseFacts, Codex, Extracted, Result, SourceRow};

/// One source row per document the project lists, in path order, with the size of its text and the
/// nodes and links whose evidence cites it.
pub fn gather_sources(store: &ProjectStore) -> Result<Vec<SourceRow>> {
    gather_rows(store, cc_ingest::documents(store)?)
}

/// The source row of one document, as [`gather_sources`] gathers each: for a page written as soon as
/// its document is kept, such as a page read from the web (S080).
pub fn gather_source(store: &ProjectStore, document: cc_ingest::Document) -> Result<SourceRow> {
    let mut rows = gather_rows(store, vec![document])?;
    Ok(rows.remove(0))
}

fn gather_rows(
    store: &ProjectStore,
    documents: Vec<cc_ingest::Document>,
) -> Result<Vec<SourceRow>> {
    let graph = Graph::new(store)?;
    let mut names: HashMap<NodeId, String> = HashMap::new();
    let mut rows = Vec::new();
    for document in documents {
        let parsed = cc_ingest::parsed(store, &document.id)?;
        let facts = graph.cited_by_document(&document.id)?;
        for n in &facts.nodes {
            names.insert(n.id.clone(), n.name.clone());
        }
        let nodes = facts
            .nodes
            .iter()
            .map(|n| match &n.occurred_at {
                Some(date) => format!("{} ({}), {date}", n.name, n.kind),
                None => format!("{} ({})", n.name, n.kind),
            })
            .collect();
        let mut links = Vec::new();
        for e in &facts.edges {
            let mut name = |id: &NodeId| -> Result<String> {
                if let Some(n) = names.get(id) {
                    return Ok(n.clone());
                }
                let n = graph.node(id)?.map_or_else(|| id.to_string(), |n| n.name);
                names.insert(id.clone(), n.clone());
                Ok(n)
            };
            let (from, to) = (name(&e.from)?, name(&e.to)?);
            links.push(format!(
                "{from} -{}-> {to}: {}",
                e.kind,
                e.reason
                    .as_str()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
        rows.push(SourceRow {
            chars: parsed.as_ref().map(|p| p.text.chars().count()),
            pages: parsed.as_ref().map(|p| p.pages.len().max(1)),
            document,
            extracted: Some(Extracted { nodes, links }),
            summary: None,
        });
    }
    Ok(rows)
}

/// The Wiki's index's facts that live in rows the Wiki can read: documents by state, what was not
/// read and why, documents never extracted (no extraction page nor card), the map's counts and its chapters,
/// each with its size. The caller
/// adds what only it knows (the brief, runs, checks, the last output), for example
/// `CaseFacts { brief, latest_runs, ..gather_case_facts(store)? }`.
pub fn gather_case_facts(store: &ProjectStore) -> Result<CaseFacts> {
    let codex = Codex::new(store)?;
    let pages: std::collections::BTreeSet<String> = codex
        .rows_listed()?
        .into_iter()
        .map(|(p, _)| p.path)
        .collect();
    let mut facts = CaseFacts::default();
    for d in cc_ingest::documents(store)? {
        // A page read from the web is counted as one, and is none of the map's to extract (S080).
        if d.fetched.is_some() {
            facts.pages_read += 1;
            continue;
        }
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
        // A document the fast map carded is in the map too: its names, dates and amounts are.
        let in_map = |path: String| pages.contains(&path);
        if has_text && !in_map(extraction_path(&d.id)) && !in_map(crate::writer::card_path(&d.id)) {
            facts.never_extracted.push(d.path.clone());
        }
    }
    let stats = Graph::new(store)?.stats()?;
    if stats.nodes > 0 || stats.edges > 0 {
        facts.graph_nodes = Some(stats.nodes);
        facts.graph_edges = Some(stats.edges);
    }
    // The project's parts, each with its size (S052), as last brought up to the map.
    facts.chapters = Graph::new(store)?
        .chapters()?
        .iter()
        .map(crate::digest::index_line)
        .collect();
    Ok(facts)
}
