//! The project's own categories, as the person sees and decides them (S365, ADR 0127): each listed
//! with where it stands, and confirmed, turned down or taken back. One person's desktop: the choice
//! is theirs, beside the project, with no role to ask.

use crate::work::graph_error;
use crate::{App, Result};
use cc_graph::{Categories, CategoryState, Graph, Proposals, Speaker, Stance};
use cc_store::ProjectEntry;
use std::collections::BTreeSet;

/// A category as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryShown {
    pub name: String,
    /// Where it stands, in a word: waiting, provisional, confirmed, taken back, turned down.
    pub state: &'static str,
    /// The link type it is a narrower kind of.
    pub parent: String,
    pub family: &'static str,
    pub definition: String,
    /// The kinds of thing it joins; an empty end is open.
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub other_names: Vec<String>,
    /// Why it waits for the person, while it does.
    pub waits: Option<String>,
    /// The links of the map that carry it.
    pub links: usize,
    /// A quote found in the project that shows it, when one was.
    pub example: Option<String>,
    /// The model that proposed it.
    pub proposed_by: String,
}

/// A link the decision model classified, as it is shown (S366): a link of the map, or a claim kept
/// apart from it with why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalShown {
    pub from: String,
    /// The link type, and the project's own category beside it when it has one.
    pub link: String,
    pub category: Option<String>,
    pub to: String,
    /// How the source puts it, and who says it, in words.
    pub stance: &'static str,
    pub speaker: &'static str,
    /// Whether it is a link of the map.
    pub written: bool,
    /// Why it is not, when it is not.
    pub why: String,
    /// The words of the source that state it, when they were found, and the document they are in.
    pub quote: Option<String>,
    pub path: String,
    /// What the decision model said, with how sure of each: the figures the policy read (S376).
    pub figures: serde_json::Value,
}

fn state_word(state: CategoryState) -> &'static str {
    match state {
        CategoryState::Proposed => "waiting",
        CategoryState::Provisional => "provisional",
        CategoryState::Active => "confirmed",
        CategoryState::Deprecated => "taken back",
        CategoryState::Rejected => "turned down",
    }
}

impl App {
    /// The links the decision model classified in a project (S366): those kept as proposals first,
    /// which are claims and no part of the map, then those that became links.
    pub fn proposals(&self, project: &ProjectEntry) -> Result<Vec<ProposalShown>> {
        let store = self.open_project(&project.id)?;
        let graph = Graph::new(&store).map_err(graph_error)?;
        let paths: std::collections::BTreeMap<String, String> = cc_ingest::documents(&store)?
            .into_iter()
            .map(|d| (d.id, d.path))
            .collect();
        let mut shown = Vec::new();
        let all = Proposals::open(&store)
            .map_err(graph_error)?
            .list()
            .map_err(graph_error)?;
        // A cause denied is kept against both links it may be (S426), and shown once.
        let denied: BTreeSet<_> = all
            .iter()
            .filter(|p| p.stance == Stance::Denied && p.kind == "CAUSED")
            .map(|p| (p.from.clone(), p.to.clone(), p.item.clone()))
            .collect();
        for p in all {
            if p.stance == Stance::Denied
                && p.kind == "CONTRIBUTED_TO"
                && denied.contains(&(p.from.clone(), p.to.clone(), p.item.clone()))
            {
                continue;
            }
            // A held cause's two ends are in no map: the proposal itself names them (S426).
            let name = |id: &cc_graph::NodeId, own: Option<&String>| -> Result<String> {
                Ok(graph
                    .node(id)
                    .map_err(graph_error)?
                    .map(|n| n.name)
                    .or_else(|| own.cloned())
                    .unwrap_or_else(|| id.to_string()))
            };
            shown.push(ProposalShown {
                from: name(&p.from, p.names.as_ref().map(|n| &n.0))?,
                to: name(&p.to, p.names.as_ref().map(|n| &n.1))?,
                link: p.kind,
                category: p.category,
                stance: match p.stance {
                    Stance::Asserted => "stated as fact",
                    Stance::Supposed => "put as a possibility",
                    Stance::Denied => "denied",
                    Stance::Disputed => "said to be contested",
                    Stance::Follows => "said only to follow in time",
                },
                speaker: match p.speaker {
                    Speaker::Source => "by the document itself",
                    Speaker::Named => "by someone the document reports",
                    Speaker::Unclear => "by whom is not clear",
                },
                written: p.written,
                why: p.why,
                quote: p.evidence.map(|(_, _, text)| text),
                path: paths.get(&p.doc_id).cloned().unwrap_or_default(),
                figures: p.decision,
            });
        }
        shown.sort_by_key(|p| p.written);
        Ok(shown)
    }

    /// The project's own categories, those in use first, then those that wait, then the rest.
    pub fn categories(&self, project: &ProjectEntry) -> Result<Vec<CategoryShown>> {
        let store = self.open_project(&project.id)?;
        let cats = Categories::open(&store).map_err(graph_error)?;
        let mut shown = Vec::new();
        for c in cats.list().map_err(graph_error)? {
            shown.push(CategoryShown {
                links: cats.links(&c.name).map_err(graph_error)?,
                state: state_word(c.state),
                family: c.family.as_str(),
                example: c.examples.iter().find(|e| e.found).map(|e| e.quote.clone()),
                name: c.name,
                parent: c.parent,
                definition: c.definition,
                from: c.from,
                to: c.to,
                other_names: c.other_names,
                waits: c.waits,
                proposed_by: c.proposed_by,
            });
        }
        let rank = |s: &str| match s {
            "confirmed" => 0,
            "provisional" => 1,
            "waiting" => 2,
            _ => 3,
        };
        shown.sort_by(|a, b| (rank(a.state), &a.name).cmp(&(rank(b.state), &b.name)));
        Ok(shown)
    }

    /// The person's yes to a category that waits or stands as provisional. Says what happened.
    pub fn confirm_category(&self, project: &ProjectEntry, name: &str) -> Result<String> {
        let store = self.open_project(&project.id)?;
        let shared = self.modules().ontology_of(&store)?;
        let c = Categories::open(&store)
            .and_then(|cats| cats.confirm(&shared, name))
            .map_err(graph_error)?;
        Ok(format!(
            "{} is confirmed for {}: links may be sorted into it from the next map on.",
            c.name, project.name
        ))
    }

    /// The person's no to a category that waits: its name is not proposed again.
    pub fn reject_category(&self, project: &ProjectEntry, name: &str) -> Result<String> {
        let store = self.open_project(&project.id)?;
        Categories::open(&store)
            .and_then(|cats| cats.reject(name))
            .map_err(graph_error)?;
        Ok(format!(
            "{name} is turned down for {}: it is not proposed again.",
            project.name
        ))
    }

    /// Takes back a category in use: the links it sorted stand without it, and a link only its own
    /// quote held up is removed.
    pub fn take_back_category(&self, project: &ProjectEntry, name: &str) -> Result<String> {
        let store = self.open_project(&project.id)?;
        let back = Categories::open(&store)
            .and_then(|cats| cats.take_back(name))
            .map_err(graph_error)?;
        let one = |n: usize, one: &'static str, many: &'static str| if n == 1 { one } else { many };
        let mut words = format!(
            "{} {} taken back for {}: {} link{} without it, and {} link{} only it had made {} removed.",
            back.names.join(" and "),
            one(back.names.len(), "is", "are"),
            project.name,
            back.unsorted,
            one(back.unsorted, " stands", "s stand"),
            back.removed,
            one(back.removed, "", "s"),
            one(back.removed, "is", "are"),
        );
        if back.restored > 0 {
            words.push_str(&format!(
                " {} link{} back under the category {} had before.",
                back.restored,
                one(back.restored, " is", "s are"),
                one(back.restored, "it", "they"),
            ));
        }
        if back.waiting_again > 0 {
            words.push_str(&format!(
                " {} passage{} again for a category.",
                back.waiting_again,
                if back.waiting_again == 1 {
                    " waits"
                } else {
                    "s wait"
                }
            ));
        }
        words.push_str(" The Wiki catches up at the next map.");
        Ok(words)
    }
}
