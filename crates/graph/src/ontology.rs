//! The compiled ontology a project's writes are checked against: the base types under their apexes, and
//! the edge types. Modules add namespaced overlays (`module.TYPE`) that refine a base type and inherit
//! its apex; an overlay may never redeclare a base type (Product/Knowledge/Causal-Graph.md, ADR 0003).

use std::collections::{BTreeMap, BTreeSet};

/// The ten base node types and their apexes.
pub const BASE_TYPES: &[(&str, &str)] = &[
    ("DOCUMENT", "ASSET"),
    ("PERSON", "IDENTITY"),
    ("ORGANISATION", "IDENTITY"),
    ("EVENT", "EVENT"),
    ("AMOUNT", "VALUE"),
    ("DATE", "VALUE"),
    ("CLAIM", "PROPOSITION"),
    ("ISSUE", "PROPOSITION"),
    ("TASK", "OBJECT"),
    ("PLACE", "LOCATION"),
];

/// The base edge types. `assumption`: the wiki names no base edge list yet; this one is the night's
/// default, to be checked on paper against the three sample cases before it ships.
pub const BASE_EDGES: &[&str] = &[
    "CAUSED",
    "CONTRIBUTED_TO",
    "PRECEDED",
    "DECIDED",
    "PARTICIPATED_IN",
    "ASSERTED",
    "CONCERNS",
    "PART_OF",
    "LOCATED_AT",
    "ON_DATE",
    "INVOLVES_AMOUNT",
    "MENTIONED_IN",
    "SAME_AS",
    // A web address and the organisation or product it belongs to (S138): never the same thing.
    "WEBSITE_OF",
];

/// The kinds a cause, a contribution or an order in time may join (S376): events, claims and
/// issues, and tasks, by their apexes.
pub const HAPPENINGS: &[&str] = &["EVENT", "PROPOSITION", "TASK"];

/// What a base link type may join, by the kinds or apexes at its ends (S139): an end not listed is
/// open. On the sales folder 52 of 71 INVOLVES_AMOUNT links pointed at something that is not an amount,
/// and a quarter of all links broke their own type's sense. An overlay type refining a base type
/// carries its apex and its base, so it passes where either is named (S315).
const BASE_ENDS: &[(&str, &[&str], &[&str])] = &[
    ("INVOLVES_AMOUNT", &[], &["AMOUNT"]),
    // S376: a date is said of what happened, was claimed or was done, never of a person or a place.
    (
        "ON_DATE",
        &["EVENT", "PROPOSITION", "OBJECT", "ASSET"],
        &["DATE"],
    ),
    // S376: causes and order in time join what happens, is claimed or is done. A person or an
    // organisation acts through DECIDED and PARTICIPATED_IN; a date, an amount or a place is no cause.
    ("CAUSED", HAPPENINGS, HAPPENINGS),
    ("CONTRIBUTED_TO", HAPPENINGS, HAPPENINGS),
    ("PRECEDED", HAPPENINGS, HAPPENINGS),
    ("LOCATED_AT", &[], &["LOCATION"]),
    // S376: a decision is of what happens, is claimed, is done or is written, never of a date.
    (
        "DECIDED",
        &["IDENTITY"],
        &["EVENT", "PROPOSITION", "TASK", "ASSET"],
    ),
    ("PARTICIPATED_IN", &["IDENTITY"], &[]),
    ("WEBSITE_OF", &[], &["IDENTITY", "OBJECT"]),
];

/// Why an overlay could not join the ontology.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayError {
    /// The overlay's name is not `module.TYPE`, or it redeclares a base type.
    BadName(String),
    /// The type it refines is not a base type, or the link it refines not a base link.
    UnknownBase(String),
}

/// The union of the base and the active modules' overlays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ontology {
    node_types: BTreeMap<String, String>,
    edge_types: BTreeSet<String>,
    /// What each link type may join, by kind or apex at each end; a type not here joins anything.
    ends: BTreeMap<String, (Vec<String>, Vec<String>)>,
    /// The base type each overlay node type refines (S315).
    node_bases: BTreeMap<String, String>,
    /// The base link each overlay link refines, when it names one (S310).
    edge_bases: BTreeMap<String, String>,
    /// What the active modules add to extraction's instructions, each a paragraph.
    guidance: Vec<String>,
    /// The project's own categories of link (S365), each `project.NAME` with the link it comes
    /// under. Never a link type of the graph ([`Ontology::allows_edge`] refuses one): a link keeps
    /// the shared type its category comes under. They are here for what a category may join, and
    /// are no part of [`Ontology::edge_types`], so no prompt that keys a reading names one.
    project_edges: BTreeMap<String, String>,
}

impl Ontology {
    /// The base alone: what a project with no module allows.
    pub fn base() -> Self {
        Self {
            node_types: BASE_TYPES
                .iter()
                .map(|(t, a)| ((*t).to_string(), (*a).to_string()))
                .collect(),
            edge_types: BASE_EDGES.iter().map(|e| (*e).to_string()).collect(),
            ends: BASE_ENDS
                .iter()
                .map(|(e, f, t)| {
                    (
                        (*e).to_string(),
                        (
                            f.iter().map(|x| (*x).to_string()).collect(),
                            t.iter().map(|x| (*x).to_string()).collect(),
                        ),
                    )
                })
                .collect(),
            node_bases: BTreeMap::new(),
            edge_bases: BTreeMap::new(),
            guidance: Vec::new(),
            project_edges: BTreeMap::new(),
        }
    }

    /// What a link type may join: the kinds or apexes allowed at each end, an empty list open.
    pub fn with_ends(mut self, edge: &str, from: &[&str], to: &[&str]) -> Self {
        self.ends.insert(
            edge.to_string(),
            (
                from.iter().map(|x| (*x).to_string()).collect(),
                to.iter().map(|x| (*x).to_string()).collect(),
            ),
        );
        self
    }

    /// Adds a module's paragraph to extraction's instructions.
    pub fn with_guidance(mut self, words: &str) -> Self {
        let words = words.trim();
        if !words.is_empty() {
            self.guidance.push(words.to_string());
        }
        self
    }

    /// The active modules' paragraphs for extraction's instructions, in the order they were added.
    pub fn guidance(&self) -> &[String] {
        &self.guidance
    }

    /// Whether a link of `edge` may join a thing of kind `from` to one of kind `to` (S139). A link
    /// refining a base link must fit its base's ends as well as its own (S310, `assumption`: both
    /// apply, rather than its own replacing its base's).
    pub fn allows_ends(&self, edge: &str, from: &str, to: &str) -> bool {
        // A project's own link fits its own ends and those of every link it comes under (S365).
        let mut edge = edge;
        let mut steps = 0;
        while let Some(parent) = self.project_edges.get(edge) {
            if !self.fits_own_ends(edge, from, to) || steps > self.project_edges.len() {
                return false;
            }
            edge = parent;
            steps += 1;
        }
        self.fits_own_ends(edge, from, to)
            && self
                .edge_bases
                .get(edge)
                .is_none_or(|base| self.fits_own_ends(base, from, to))
    }

    fn fits_own_ends(&self, edge: &str, from: &str, to: &str) -> bool {
        let Some((f, t)) = self.ends.get(edge) else {
            return true;
        };
        let fits = |allowed: &[String], kind: &str| {
            let base = self.node_bases.get(kind).map_or(kind, String::as_str);
            allowed.is_empty()
                || allowed.iter().any(|a| {
                    a == kind || a == base || self.apex(kind).is_some_and(|apex| apex == a)
                })
        };
        fits(f, from) && fits(t, to)
    }

    /// Adds an overlay node type, `module.TYPE`, refining a base type and inheriting its apex.
    pub fn with_node_overlay(mut self, name: &str, refines: &str) -> Result<Self, OverlayError> {
        if !is_namespaced(name) {
            return Err(OverlayError::BadName(name.to_string()));
        }
        let apex = BASE_TYPES
            .iter()
            .find(|(t, _)| *t == refines)
            .map(|(_, a)| (*a).to_string())
            .ok_or_else(|| OverlayError::UnknownBase(refines.to_string()))?;
        self.node_types.insert(name.to_string(), apex);
        self.node_bases
            .insert(name.to_string(), refines.to_string());
        Ok(self)
    }

    /// Adds an overlay edge type, `module.TYPE`, refining the base link `refines` when it names one
    /// (S310). A refined link is its base only in the ends it may join; elsewhere it is its own
    /// (`assumption`, as a node overlay is its base only in its apex).
    pub fn with_edge_overlay(
        mut self,
        name: &str,
        refines: Option<&str>,
    ) -> Result<Self, OverlayError> {
        if !is_namespaced(name) {
            return Err(OverlayError::BadName(name.to_string()));
        }
        if let Some(base) = refines {
            if !BASE_EDGES.contains(&base) {
                return Err(OverlayError::UnknownBase(base.to_string()));
            }
            self.edge_bases.insert(name.to_string(), base.to_string());
        }
        self.edge_types.insert(name.to_string());
        Ok(self)
    }

    /// The apex of a node type, or `None` when the ontology does not allow it.
    pub fn apex(&self, node_type: &str) -> Option<&str> {
        self.node_types.get(node_type).map(String::as_str)
    }

    pub fn allows_node(&self, node_type: &str) -> bool {
        self.node_types.contains_key(node_type)
    }

    /// Whether a link of this type may be written. One of the project's own categories never is.
    pub fn allows_edge(&self, edge_type: &str) -> bool {
        self.edge_types.contains(edge_type)
    }

    /// Whether `name` is a link type or one of the project's own categories.
    pub(crate) fn names_link(&self, name: &str) -> bool {
        self.edge_types.contains(name) || self.project_edges.contains_key(name)
    }

    /// Adds one of the project's own categories (S365), `project.NAME`, under `parent`: a base link,
    /// a module's, or another of the project's own already added. It may join what its own ends
    /// allow and what every link above it allows.
    pub fn with_project_edge(
        mut self,
        name: &str,
        parent: &str,
        from: &[&str],
        to: &[&str],
    ) -> Result<Self, OverlayError> {
        let own = name
            .strip_prefix(PROJECT_PREFIX)
            .is_some_and(|n| !n.is_empty() && is_namespaced(name) && !n.contains('.'));
        if !own || self.names_link(name) {
            return Err(OverlayError::BadName(name.to_string()));
        }
        if !self.names_link(parent) {
            return Err(OverlayError::UnknownBase(parent.to_string()));
        }
        self.project_edges
            .insert(name.to_string(), parent.to_string());
        if !from.is_empty() || !to.is_empty() {
            self = self.with_ends(name, from, to);
        }
        Ok(self)
    }

    /// The link one of the project's own categories comes under, or `None` for any other name.
    pub fn project_parent(&self, edge_type: &str) -> Option<&str> {
        self.project_edges.get(edge_type).map(String::as_str)
    }

    /// The link type that `edge_type` is written as: itself, unless it is one of the project's own
    /// categories, which is then followed up to the first link that is not.
    pub fn shared_link<'a>(&'a self, edge_type: &'a str) -> &'a str {
        let mut edge = edge_type;
        let mut steps = 0;
        while let Some(parent) = self.project_edges.get(edge) {
            if steps > self.project_edges.len() {
                break;
            }
            edge = parent;
            steps += 1;
        }
        edge
    }

    /// The base link a module's link refines, when it names one.
    pub fn edge_base(&self, edge_type: &str) -> Option<&str> {
        self.edge_bases.get(edge_type).map(String::as_str)
    }

    /// The project's own categories in a stable order. Never in a prompt that keys a reading.
    pub fn project_edge_types(&self) -> impl Iterator<Item = &str> {
        self.project_edges.keys().map(String::as_str)
    }

    /// Node types in a stable order, for prompts and schemas.
    pub fn node_types(&self) -> impl Iterator<Item = &str> {
        self.node_types.keys().map(String::as_str)
    }

    /// Edge types in a stable order, for prompts and schemas.
    pub fn edge_types(&self) -> impl Iterator<Item = &str> {
        self.edge_types.iter().map(String::as_str)
    }
}

/// Whether a kind of link refining the base link `base`, with its own kinds or apexes `from` and `to`
/// at its ends, could join anything at each end, its base's ends applying as well (S310): (from, to).
/// `kinds` are the module's own kinds of thing, each with the base kind it refines. The module
/// validator is handed this, so what fits an end is decided here alone.
pub fn refined_ends_meet(
    base: &str,
    from: &[&str],
    to: &[&str],
    kinds: &[(&str, &str)],
) -> (bool, bool) {
    const LINK: &str = "ends.MEET";
    let mut o = Ontology::base();
    for (kind, refines) in kinds {
        if let Ok(with) = o.clone().with_node_overlay(kind, refines) {
            o = with;
        }
    }
    // A base that is not a base link is refused on its own account.
    let Ok(o) = o.with_edge_overlay(LINK, Some(base)) else {
        return (true, true);
    };
    let meets = |from: &[&str], to: &[&str]| {
        let o = o.clone().with_ends(LINK, from, to);
        o.node_types()
            .any(|a| o.node_types().any(|b| o.allows_ends(LINK, a, b)))
    };
    (meets(from, &[]), meets(&[], to))
}

/// What every one of a project's own link types begins with.
pub const PROJECT_PREFIX: &str = "project.";

fn is_namespaced(name: &str) -> bool {
    match name.split_once('.') {
        Some((module, t)) => {
            !module.is_empty()
                && !t.is_empty()
                // A module's id is lowercase kebab (S116); an underscore is kept for overlays named before.
                && module
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
                && t.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        }
        None => false,
    }
}
