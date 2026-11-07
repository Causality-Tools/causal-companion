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

/// Why an overlay could not join the ontology.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayError {
    /// The overlay's name is not `module.TYPE`, or it redeclares a base type.
    BadName(String),
    /// The type it refines is not a base type.
    UnknownBase(String),
}

/// The union of the base and the active modules' overlays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ontology {
    node_types: BTreeMap<String, String>,
    edge_types: BTreeSet<String>,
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
        }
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
        Ok(self)
    }

    /// Adds an overlay edge type, `module.TYPE`.
    pub fn with_edge_overlay(mut self, name: &str) -> Result<Self, OverlayError> {
        if !is_namespaced(name) {
            return Err(OverlayError::BadName(name.to_string()));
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

    pub fn allows_edge(&self, edge_type: &str) -> bool {
        self.edge_types.contains(edge_type)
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

fn is_namespaced(name: &str) -> bool {
    match name.split_once('.') {
        Some((module, t)) => {
            !module.is_empty()
                && !t.is_empty()
                && module
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                && t.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        }
        None => false,
    }
}
