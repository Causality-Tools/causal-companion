//! Map again (S486): what a project's map made is taken away, and its folder is mapped from
//! scratch, Fast or Deep as the project is (S485). Update map is the map as it always was: it reads
//! what changed and keeps the rest.
//!
//! Taken away: the graph, the Wiki pages the map wrote, the cards, labels and topics, what reading
//! in depth found, the deep map's readings and summaries, and System One's suggestion of each
//! document's type. Kept: the files' text and passages, which are read again only where a file
//! changed; the saved model replies, so a map made again asks a host only what it had not asked
//! before; and everything the person made or chose, their pages, answers, outputs and lines of
//! inquiry, the causes they said yes or no to (a yes written back at once), the pairs they parted,
//! the categories they settled and the type they chose for a document.

use crate::work::{codex_error, extract_error, graph_error};
use crate::{App, AppError, ProjectEntry, Result, Routes};
use cc_catalogue::Catalogued;
use cc_graph::Graph;
use cc_models::Role;

/// What was taken away before a map made again from scratch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cleared {
    /// The things the graph held.
    pub things: usize,
    /// The links it held.
    pub links: usize,
    /// The map's Wiki pages deleted.
    pub pages: usize,
}

impl App {
    /// Takes away what `project`'s map made (S486), as the module says, and chooses again what the
    /// graph's views draw. Run before a map, never beside one: the next map makes it all again. A
    /// project mapped Deep with no model in `routes` that may read it is refused before anything
    /// goes, as its map could not make it again; a Fast map needs none. So is one while a question
    /// is being answered on this data folder, as its reading in depth writes into the map.
    pub fn clear_map(&self, project: &ProjectEntry, routes: &Routes) -> Result<Cleared> {
        if self.is_asking() {
            return Err(AppError::QuestionRunning);
        }
        if self.maps_deep(&project.id)? && !crate::work::deep_map_reads(routes) {
            let missing = routes.missing(Role::Extractor).entry();
            return Err(AppError::NoDeepMapper {
                project: project.name.clone(),
                next_step: missing.next_step,
            });
        }
        // Questions read as no map has run until the next one ends (S485).
        self.forget_mapped(&project.id)?;
        let store = self.open_project(&project.id)?;
        store.migrate(crate::MIGRATIONS)?;
        let graph = Graph::new(&store).map_err(graph_error)?;
        let held = graph.stats().map_err(graph_error)?;
        let tables: Vec<&str> = cc_graph::MAP_TABLES
            .iter()
            .chain(cc_extract::MAP_TABLES)
            .copied()
            .collect();
        store.empty(&tables)?;
        // System One's suggestion of each document's type goes; the person's own choice stays.
        store.db().exec(
            "UPDATE document_type_of SET asked = NULL, detected = NULL, fit = NULL, too_long = 0",
            &[],
        )?;
        let pages = cc_codex::Codex::new(&store)
            .and_then(|c| c.clear_map())
            .map_err(codex_error)?;
        cc_extract::focus::stand_answers(&store).map_err(extract_error)?;
        graph.choose_drawn().map_err(graph_error)?;
        Ok(Cleared {
            things: usize::try_from(held.nodes).unwrap_or(0),
            links: usize::try_from(held.edges).unwrap_or(0),
            pages,
        })
    }
}
