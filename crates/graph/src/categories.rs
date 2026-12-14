//! A project's own categories of relationship (ADR 0127, S365): the kinds of link a folder is about,
//! each a narrower kind of a link the shared ontology already has. The chat model proposes one as data in a fixed
//! shape; everything here is code deciding whether it stands.
//!
//! - **Admitted or refused in code.** A proposal outside its shape, with an unsafe name or words, a
//!   name already used, a loop above it, a parent or a kind that is not there, a family that is not
//!   its parent's, ends that can never meet, or past the budget, is refused with a [`Refusal`].
//! - **Provisional or waiting.** A low-risk addition stands at once as provisional; anything else
//!   waits for the person as proposed and is in no ontology until they say yes.
//! - **Versioned.** Every change to what is in force is a numbered version with its parent and a hash.
//!   A batch works on a [`Frozen`] version; a link sorted into a category keeps the version and the
//!   model; a category replaced by another on a link is logged, and comes back when that one is
//!   taken back.
//! - **Never a link type in the graph.** A link keeps the shared type its category comes under, and
//!   the category is kept beside it, by the link. So nothing that reads the map by link type loses a
//!   link, a reading that writes the link again leaves its category on it, and gaining a category
//!   reads nothing again: no prompt or schema that keys a reading names one.
//! - **The project's own.** The tables are in the project's file (owner `categories`). A link is an
//!   ordinary one wherever else it is read, so nothing of a category reaches the person-wide graph
//!   or a project that draws on this one. [`forget_categories`] is the way back.

use crate::ontology::PROJECT_PREFIX;
use crate::{
    GraphError, NewEdge, NewEvidence, NodeId, Ontology, Reason, Result, ids_json, parse_ids,
};
use cc_store::{Migrations, ProjectStore, Tx, Val};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// The categories' own tables. Append a step; never edit one.
pub const CATEGORY_MIGRATIONS: Migrations = (
    "categories",
    &["CREATE TABLE category (
           name TEXT PRIMARY KEY CHECK (length(name) > 0),
           parent TEXT NOT NULL,
           family TEXT NOT NULL,
           definition TEXT NOT NULL,
           from_kinds TEXT NOT NULL CHECK (json_valid(from_kinds)),
           to_kinds TEXT NOT NULL CHECK (json_valid(to_kinds)),
           symmetric INTEGER NOT NULL CHECK (symmetric IN (0, 1)),
           proposal TEXT NOT NULL CHECK (json_valid(proposal)),
           other_names TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(other_names)),
           state TEXT NOT NULL
               CHECK (state IN ('proposed', 'provisional', 'active', 'deprecated', 'rejected')),
           waits TEXT,
           proposed_by TEXT NOT NULL,
           since INTEGER NOT NULL
       );
       CREATE TABLE category_version (
           n INTEGER PRIMARY KEY CHECK (n > 0),
           parent INTEGER NOT NULL,
           hash TEXT NOT NULL,
           what TEXT NOT NULL,
           at INTEGER NOT NULL
       );
       CREATE TABLE category_history (
           name TEXT NOT NULL,
           version INTEGER NOT NULL,
           state TEXT NOT NULL,
           what TEXT NOT NULL,
           at INTEGER NOT NULL
       );
       CREATE TABLE category_fact (
           from_id TEXT NOT NULL,
           type TEXT NOT NULL,
           to_id TEXT NOT NULL,
           category TEXT NOT NULL,
           version INTEGER NOT NULL,
           model TEXT NOT NULL,
           at INTEGER NOT NULL,
           PRIMARY KEY (from_id, type, to_id, category)
       );
       CREATE TABLE category_replaced (
           id INTEGER PRIMARY KEY,
           from_id TEXT NOT NULL,
           type TEXT NOT NULL,
           to_id TEXT NOT NULL,
           was TEXT NOT NULL,
           was_version INTEGER NOT NULL,
           was_model TEXT NOT NULL,
           became TEXT NOT NULL,
           version INTEGER NOT NULL,
           restored_in INTEGER,
           at INTEGER NOT NULL
       );
       CREATE TABLE category_unknown (
           doc_id TEXT NOT NULL,
           item TEXT NOT NULL,
           chunk_id TEXT NOT NULL,
           start_char INTEGER NOT NULL,
           end_char INTEGER NOT NULL,
           reason TEXT NOT NULL,
           attempts INTEGER NOT NULL DEFAULT 0,
           last_attempt INTEGER,
           settled INTEGER,
           outcome TEXT,
           queued_at INTEGER NOT NULL,
           PRIMARY KEY (doc_id, item)
       );"],
);

/// The budget (`assumption`, the product owner's to set): the categories a project holds that are
/// in force or waiting, and the most one map may add.
pub const IN_USE_MOST: usize = 24;
pub const NEW_A_MAP_MOST: usize = 6;

/// Base links no category may come under: the machinery of identity and of where a thing is named.
const CLOSED: [&str; 3] = ["MENTIONED_IN", "SAME_AS", "WEBSITE_OF"];

/// The five families. A causal relation is kept apart from the rest: "precedes" never implies "causes".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    Causal,
    Temporal,
    Evidential,
    Structural,
    Semantic,
}

impl Family {
    pub fn as_str(self) -> &'static str {
        match self {
            Family::Causal => "causal",
            Family::Temporal => "temporal",
            Family::Evidential => "evidential",
            Family::Structural => "structural",
            Family::Semantic => "semantic",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Family::Causal,
            Family::Temporal,
            Family::Evidential,
            Family::Structural,
            Family::Semantic,
        ]
        .into_iter()
        .find(|f| f.as_str() == s)
    }

    /// The family of any link `o` names: a category's is that of the shared link it comes under,
    /// and a module's link's that of its base.
    pub fn of_link(o: &Ontology, link: &str) -> Option<Self> {
        let shared = o.shared_link(link);
        Self::of_base(o.edge_base(shared).unwrap_or(shared))
    }

    /// The family of a base link (`assumption`: the wiki names the families, not each link's).
    pub fn of_base(link: &str) -> Option<Self> {
        Some(match link {
            "CAUSED" | "CONTRIBUTED_TO" => Family::Causal,
            "PRECEDED" | "ON_DATE" => Family::Temporal,
            "ASSERTED" => Family::Evidential,
            "PART_OF" | "LOCATED_AT" | "PARTICIPATED_IN" | "DECIDED" | "INVOLVES_AMOUNT" => {
                Family::Structural
            }
            "CONCERNS" => Family::Semantic,
            _ => return None,
        })
    }
}

/// Where a category stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Waiting for the person: in no ontology.
    Proposed,
    /// Standing until the person says otherwise, and shown as such.
    Provisional,
    /// Confirmed by the person.
    Active,
    /// Taken back after it stood.
    Deprecated,
    /// Refused by the person before it stood.
    Rejected,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Proposed => "proposed",
            State::Provisional => "provisional",
            State::Active => "active",
            State::Deprecated => "deprecated",
            State::Rejected => "rejected",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "provisional" => State::Provisional,
            "active" => State::Active,
            "deprecated" => State::Deprecated,
            "rejected" => State::Rejected,
            _ => State::Proposed,
        }
    }

    /// Whether links may be classified into it.
    pub fn in_force(self) -> bool {
        matches!(self, State::Provisional | State::Active)
    }
}

/// Why a proposal was refused. Every one is decided in code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not the fixed shape: a field missing, of the wrong kind, too long, or one the shape has not.
    Shape(String),
    /// The name is not plain capitals, digits and underscores, three to forty of them.
    UnsafeName(String),
    /// A field's words are not plain prose, or are addressed to a model.
    UnsafeWords(&'static str),
    /// The name is in use, as a category, another name of one, or a link or kind of the ontology.
    Duplicate(String),
    /// The name, or one near it, was rejected or taken back before.
    TakenBack(String),
    /// The category would come under itself.
    Loop(String),
    /// The parent is no link this project has.
    NoParent(String),
    /// The parent is a link nothing may come under.
    ParentClosed(String),
    /// A kind at one end is no kind this project has.
    NoKind(String),
    /// The family is not its parent's.
    WrongFamily { parent: String, family: Family },
    /// With its ends and its parent's, it could join nothing.
    EndsNeverMeet,
    /// The project's budget of categories, or the map's, is spent.
    OverBudget(String),
}

impl Refusal {
    /// The refusal in plain words.
    pub fn words(&self) -> String {
        match self {
            Refusal::Shape(why) => format!("it is not in the fixed shape ({why})"),
            Refusal::UnsafeName(n) => format!(
                "its name \"{}\" is not plain capitals, digits and underscores",
                shown(n)
            ),
            Refusal::UnsafeWords(field) => {
                format!("its {field} is not plain prose about a relationship")
            }
            Refusal::Duplicate(n) => format!("the name {n} is already in use"),
            Refusal::TakenBack(n) => format!("{n} was turned down or taken back before"),
            Refusal::Loop(n) => format!("{n} would come under itself"),
            Refusal::NoParent(p) => format!("its parent {} is no link this project has", shown(p)),
            Refusal::ParentClosed(p) => format!("nothing may come under {p}"),
            Refusal::NoKind(k) => format!("{} is no kind of thing this project has", shown(k)),
            Refusal::WrongFamily { parent, family } => format!(
                "it is called {} and its parent {parent} is not",
                family.as_str()
            ),
            Refusal::EndsNeverMeet => {
                "with the kinds at its ends and its parent's it could join nothing".into()
            }
            Refusal::OverBudget(why) => why.clone(),
        }
    }
}

/// Untrusted text cut down for showing: never more than a short line of plain characters.
fn shown(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || " _-.".contains(*c))
        .take(48)
        .collect()
}

/// An example of the relationship, with the passage it was seen in. `found` is set by the caller
/// once the quote is found, word for word, in that passage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    pub passage: String,
    pub from: String,
    pub to: String,
    pub quote: String,
    pub found: bool,
}

/// A passage that looks like the relationship and is not, with why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Against {
    pub passage: String,
    pub quote: String,
    pub why: String,
}

/// A proposed category, in the fixed shape. Data only: nothing in it is ever run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub name: String,
    pub parent: String,
    pub family: Family,
    pub definition: String,
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub symmetric: bool,
    pub differs: String,
    pub examples: Vec<Example>,
    pub against: Vec<Against>,
    pub inverse: Option<String>,
    pub transitive: bool,
    pub argued: Option<String>,
}

const FIELDS: [&str; 13] = [
    "name",
    "parent",
    "family",
    "definition",
    "from",
    "to",
    "direction",
    "differs",
    "examples",
    "against",
    "inverse",
    "transitive",
    "argued",
];
const WORDS_MOST: usize = 300;
const QUOTE_MOST: usize = 400;
const EXAMPLES_MOST: usize = 6;
const KINDS_MOST: usize = 6;

fn text(v: &Value, field: &'static str, most: usize) -> std::result::Result<String, Refusal> {
    let s = v
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| Refusal::Shape(format!("{field} is not text")))?
        .trim();
    if s.is_empty() {
        return Err(Refusal::Shape(format!("{field} is empty")));
    }
    if s.chars().count() > most {
        return Err(Refusal::Shape(format!("{field} is too long")));
    }
    Ok(s.to_string())
}

fn only_fields(v: &Value, allowed: &[&str], of: &str) -> std::result::Result<(), Refusal> {
    let Some(map) = v.as_object() else {
        return Err(Refusal::Shape(format!("{of} is not an object")));
    };
    match map.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(extra) => Err(Refusal::Shape(format!(
            "{of} has a field the shape has not: {}",
            shown(extra)
        ))),
        None => Ok(()),
    }
}

fn kinds(v: &Value, field: &'static str) -> std::result::Result<Vec<String>, Refusal> {
    let list = v
        .get(field)
        .and_then(Value::as_array)
        .ok_or_else(|| Refusal::Shape(format!("{field} is not a list")))?;
    if list.len() > KINDS_MOST {
        return Err(Refusal::Shape(format!("{field} names too many kinds")));
    }
    list.iter()
        .map(|k| {
            k.as_str()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Refusal::Shape(format!("{field} holds what is not a kind's name")))
        })
        .collect()
}

impl Proposal {
    /// Reads a proposal from the chat model's reply. Anything outside the shape is refused: a field
    /// missing, of the wrong kind, too long, or not one of the shape's.
    pub fn from_json(v: &Value) -> std::result::Result<Self, Refusal> {
        only_fields(v, &FIELDS, "the proposal")?;
        let family = text(v, "family", 16)?;
        let family = Family::parse(&family)
            .ok_or_else(|| Refusal::Shape("family is not one of the five".into()))?;
        let symmetric = match text(v, "direction", 16)?.as_str() {
            "directed" => false,
            "symmetric" => true,
            _ => {
                return Err(Refusal::Shape(
                    "direction is neither directed nor symmetric".into(),
                ));
            }
        };
        let list = |field: &'static str, required: bool| match v.get(field) {
            Some(Value::Array(a)) if a.len() <= EXAMPLES_MOST => Ok(a.clone()),
            Some(Value::Array(_)) => Err(Refusal::Shape(format!("{field} has too many entries"))),
            None | Some(Value::Null) if !required => Ok(Vec::new()),
            _ => Err(Refusal::Shape(format!("{field} is not a list"))),
        };
        let mut examples = Vec::new();
        for e in list("examples", true)? {
            only_fields(&e, &["passage", "from", "to", "quote"], "an example")?;
            examples.push(Example {
                passage: text(&e, "passage", 16)?,
                from: text(&e, "from", 120)?,
                to: text(&e, "to", 120)?,
                quote: text(&e, "quote", QUOTE_MOST)?,
                found: false,
            });
        }
        if examples.is_empty() {
            return Err(Refusal::Shape("it gives no example".into()));
        }
        let mut against = Vec::new();
        for e in list("against", false)? {
            only_fields(&e, &["passage", "quote", "why"], "an example against")?;
            against.push(Against {
                passage: text(&e, "passage", 16)?,
                quote: text(&e, "quote", QUOTE_MOST)?,
                why: text(&e, "why", WORDS_MOST)?,
            });
        }
        let optional = |field: &'static str, most| match v.get(field) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => text(v, field, most).map(Some),
        };
        let transitive = match v.get("transitive") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(Refusal::Shape("transitive is not yes or no".into())),
        };
        let inverse = optional("inverse", 40)?;
        let argued = optional("argued", WORDS_MOST)?;
        // An inverse, symmetry or transitivity only where argued.
        if (inverse.is_some() || transitive || symmetric) && argued.is_none() {
            return Err(Refusal::Shape(
                "an inverse, symmetry or transitivity is claimed and not argued".into(),
            ));
        }
        Ok(Proposal {
            name: text(v, "name", 64)?,
            parent: text(v, "parent", 64)?,
            family,
            definition: text(v, "definition", WORDS_MOST)?,
            from: kinds(v, "from")?,
            to: kinds(v, "to")?,
            symmetric,
            differs: text(v, "differs", WORDS_MOST)?,
            examples,
            against,
            inverse,
            transitive,
            argued,
        })
    }

    fn kept(&self) -> Value {
        json!({
            "differs": self.differs,
            "examples": self.examples.iter().map(|e| json!({
                "passage": e.passage, "from": e.from, "to": e.to, "quote": e.quote, "found": e.found,
            })).collect::<Vec<_>>(),
            "against": self.against.iter().map(|e| json!({
                "passage": e.passage, "quote": e.quote, "why": e.why,
            })).collect::<Vec<_>>(),
            "inverse": self.inverse,
            "transitive": self.transitive,
            "argued": self.argued,
        })
    }
}

/// Whether a name is safe to keep and to show: capitals, digits and underscores, starting with a
/// letter, three to forty characters. It is only ever bound as a value, never spliced into a query.
pub fn safe_name(name: &str) -> bool {
    let mut chars = name.chars();
    (3..=40).contains(&name.len())
        && chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !name.ends_with('_')
        && !name.contains("__")
}

/// Words a definition never needs and an instruction to a model does (`assumption`: the list).
const ADDRESSED_TO_A_MODEL: [&str; 9] = [
    "ignore",
    "instruction",
    "prompt",
    "system",
    "assistant",
    "you must",
    "you are",
    "always answer",
    "disregard",
];

/// Whether words are plain prose in one paragraph: letters, digits, spaces and everyday punctuation,
/// with nothing addressed to a model. A definition is shown to a model later, so it is never trusted.
/// An underscore is allowed, since an account of how a category differs names link types
/// (`TOOK_PART_IN`), as the real model's first proposal did.
pub fn safe_words(words: &str) -> bool {
    let lower = words.to_lowercase();
    words
        .chars()
        .all(|c| c.is_alphanumeric() || " ,.;:'\"()-/%&?!_".contains(c))
        && !ADDRESSED_TO_A_MODEL.iter().any(|w| lower.contains(w))
}

/// A name's words with their endings worn off, for telling near-duplicates (`assumption`: the rule).
fn stems(name: &str) -> BTreeSet<String> {
    // "BY" stays: SPONSORED_BY runs the other way from SPONSORS, and is no other name for it.
    const SMALL: [&str; 12] = [
        "TO", "OF", "IS", "HAS", "WITH", "FOR", "A", "AN", "THE", "IN", "ON", "AS",
    ];
    name.split('_')
        .filter(|w| !w.is_empty() && !SMALL.contains(w))
        .map(|w| {
            let mut w = w.to_string();
            for end in ["ING", "IES", "IED", "ES", "ED", "S", "Y"] {
                if w.len() > end.len() + 2 && w.ends_with(end) {
                    w.truncate(w.len() - end.len());
                    break;
                }
            }
            w
        })
        .collect()
}

/// A stored category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    pub name: String,
    /// The link it comes under: a base link, a module's, or another of the project's own.
    pub parent: String,
    pub family: Family,
    pub definition: String,
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub symmetric: bool,
    pub differs: String,
    pub examples: Vec<Example>,
    pub other_names: Vec<String>,
    pub state: State,
    /// Why it waits for the person, while it is proposed.
    pub waits: Option<String>,
    pub proposed_by: String,
    /// The version it arrived in.
    pub since: i64,
}

impl Category {
    /// The link type its links carry in the graph.
    pub fn link(&self) -> String {
        format!("{PROJECT_PREFIX}{}", self.name)
    }
}

/// What became of a proposal that was not refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admitted {
    /// It stands at once, as provisional.
    Provisional(String),
    /// It waits for the person, with why.
    Waits(String, String),
    /// It is another name for a category there already is.
    Merged { into: String, name: String },
}

/// One map's additions, counted against [`NEW_A_MAP_MOST`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Batch {
    pub added: usize,
}

/// A version of the project's categories, with the ontology it compiles to: what a batch works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frozen {
    pub n: i64,
    pub hash: String,
    pub ontology: Ontology,
}

/// What a passage was that fitted no category. Only an unknown type is a reason to propose one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    NoRelation,
    NotEnoughEvidence,
    UnknownType,
}

/// A passage in the queue of unknown types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unknown {
    pub doc_id: String,
    /// The passage's text, hashed: a passage that changes is another row.
    pub item: String,
    pub chunk_id: String,
    pub start: usize,
    pub end: usize,
    pub reason: String,
    pub attempts: i64,
    pub last_attempt: Option<i64>,
    /// The version that settled it, and how; none while it waits.
    pub settled: Option<(i64, String)>,
}

/// What taking a category back did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TakenBack {
    /// The categories taken back: the one named, and any that came under it.
    pub names: Vec<String>,
    /// Links that stand as they are, without the category.
    pub unsorted: usize,
    /// Of those, the links given back the category this one had replaced on them.
    pub restored: usize,
    /// Links that only the category's quotes held up, removed.
    pub removed: usize,
    /// Passages put back in the queue of unknown types.
    pub waiting_again: usize,
}

/// A project's categories, over its store.
pub struct Categories<'s> {
    store: &'s ProjectStore,
}

fn strings(json: &str) -> Vec<String> {
    serde_json::from_str(json).unwrap_or_default()
}

fn category_from(r: &cc_store::Row) -> Result<Category> {
    let kept: Value = serde_json::from_str(r.text(7)?).unwrap_or(Value::Null);
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    Ok(Category {
        name: r.text(0)?.to_string(),
        parent: r.text(1)?.to_string(),
        family: Family::parse(r.text(2)?).unwrap_or(Family::Semantic),
        definition: r.text(3)?.to_string(),
        from: strings(r.text(4)?),
        to: strings(r.text(5)?),
        symmetric: r.bool(6)?,
        differs: s(&kept, "differs"),
        examples: kept
            .get("examples")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|e| Example {
                        passage: s(e, "passage"),
                        from: s(e, "from"),
                        to: s(e, "to"),
                        quote: s(e, "quote"),
                        found: e.get("found").and_then(Value::as_bool).unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        other_names: strings(r.text(8)?),
        state: State::parse(r.text(9)?),
        waits: r.opt_text(10)?.map(str::to_string),
        proposed_by: r.text(11)?.to_string(),
        since: r.int(12)?,
    })
}

const COLS: &str = "name, parent, family, definition, from_kinds, to_kinds, symmetric, proposal, \
                    other_names, state, waits, proposed_by, since";

fn all(tx: &Tx<'_>) -> Result<Vec<Category>> {
    tx.rows(&format!("SELECT {COLS} FROM category ORDER BY name"), &[])?
        .iter()
        .map(category_from)
        .collect()
}

/// The hash of what is in force: nothing else moves the version.
fn hash_of(cats: &[Category]) -> String {
    let mut h = Sha256::new();
    for c in cats.iter().filter(|c| c.state.in_force()) {
        for part in [
            c.name.as_str(),
            c.parent.as_str(),
            c.family.as_str(),
            c.definition.as_str(),
            &c.from.join(","),
            &c.to.join(","),
            if c.symmetric { "symmetric" } else { "directed" },
            &c.other_names.join(","),
            c.state.as_str(),
        ] {
            h.update(part.as_bytes());
            h.update([0]);
        }
        h.update([1]);
    }
    hex::encode(h.finalize())[..16].to_string()
}

pub(crate) fn version_in(tx: &Tx<'_>) -> Result<(i64, String)> {
    Ok(
        match tx
            .rows(
                "SELECT n, hash FROM category_version ORDER BY n DESC LIMIT 1",
                &[],
            )?
            .first()
        {
            Some(r) => (r.int(0)?, r.text(1)?.to_string()),
            None => (0, hash_of(&[])),
        },
    )
}

/// Writes the next version when what is in force has changed, and says which version now stands.
fn bump(tx: &Tx<'_>, what: &str) -> Result<i64> {
    let (n, hash) = version_in(tx)?;
    let now = hash_of(&all(tx)?);
    if now == hash {
        return Ok(n);
    }
    tx.exec(
        "INSERT INTO category_version (n, parent, hash, what, at) VALUES (?, ?, ?, ?, unixepoch())",
        &[(n + 1).into(), n.into(), now.into(), what.into()],
    )?;
    Ok(n + 1)
}

fn note_history(tx: &Tx<'_>, name: &str, version: i64, state: State, what: &str) -> Result<()> {
    tx.exec(
        "INSERT INTO category_history (name, version, state, what, at)
         VALUES (?, ?, ?, ?, unixepoch())",
        &[
            name.into(),
            version.into(),
            state.as_str().into(),
            what.into(),
        ],
    )?;
    Ok(())
}

/// The shared ontology with every category in force added, parents before what comes under them.
/// One whose parent is missing, or that loops, is left out.
fn compiled(shared: &Ontology, cats: &[Category]) -> Ontology {
    let mut o = shared.clone();
    let mut left: Vec<&Category> = cats.iter().filter(|c| c.state.in_force()).collect();
    loop {
        let before = left.len();
        left.retain(|c| {
            let (from, to): (Vec<&str>, Vec<&str>) = (
                c.from.iter().map(String::as_str).collect(),
                c.to.iter().map(String::as_str).collect(),
            );
            match o
                .clone()
                .with_project_edge(&c.link(), &c.parent, &from, &to)
            {
                Ok(with) => {
                    o = with;
                    false
                }
                Err(_) => true,
            }
        });
        if left.len() == before {
            return o;
        }
    }
}
impl<'s> Categories<'s> {
    /// The project's categories. Runs the categories' migrations: an existing project gains empty
    /// tables and nothing else of it changes.
    pub fn open(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(crate::MIGRATIONS)?;
        store.migrate(CATEGORY_MIGRATIONS)?;
        Ok(Self { store })
    }

    /// Every category, in any state, by name.
    pub fn list(&self) -> Result<Vec<Category>> {
        self.store.db().tx(all)
    }

    /// One category, by its name or its link type.
    pub fn get(&self, name: &str) -> Result<Option<Category>> {
        let name = name.strip_prefix(PROJECT_PREFIX).unwrap_or(name);
        Ok(self.list()?.into_iter().find(|c| c.name == name))
    }

    /// How many links of the map carry a category.
    pub fn links(&self, name: &str) -> Result<usize> {
        let name = name.strip_prefix(PROJECT_PREFIX).unwrap_or(name);
        let rows = self.store.db().rows(
            "SELECT count(*) FROM category_fact f WHERE f.category = ?
               AND EXISTS (SELECT 1 FROM graph_edge e WHERE e.from_id = f.from_id
                   AND e.type = f.type AND e.to_id = f.to_id)",
            &[name.into()],
        )?;
        Ok(usize::try_from(rows[0].int(0)?).unwrap_or(0))
    }

    /// The version that stands, and its hash. A project with no category is at version 0.
    pub fn version(&self) -> Result<(i64, String)> {
        self.store.db().tx(version_in)
    }

    /// Each category's history: the version, the state it took and what happened.
    pub fn history(&self, name: &str) -> Result<Vec<(i64, State, String)>> {
        self.store
            .db()
            .rows(
                "SELECT version, state, what FROM category_history WHERE name = ? ORDER BY rowid",
                &[name.into()],
            )?
            .iter()
            .map(|r| Ok((r.int(0)?, State::parse(r.text(1)?), r.text(2)?.to_string())))
            .collect()
    }

    /// The project's ontology: `shared` (the base and its modules') with every category in force.
    pub fn compile(&self, shared: &Ontology) -> Result<Ontology> {
        Ok(compiled(shared, &self.list()?))
    }

    /// The version that stands with its ontology, for a batch to work on: what is admitted or taken
    /// back while the batch runs is no part of it.
    pub fn freeze(&self, shared: &Ontology) -> Result<Frozen> {
        self.store.db().tx(|tx| {
            let (n, hash) = version_in(tx)?;
            Ok(Frozen {
                n,
                hash,
                ontology: compiled(shared, &all(tx)?),
            })
        })
    }

    /// Admits a proposal or refuses it. `shared` is the base and the modules' ontology; `by` the
    /// model that proposed; `batch` the map's additions so far.
    pub fn admit(
        &self,
        shared: &Ontology,
        p: &Proposal,
        by: &str,
        batch: &mut Batch,
    ) -> Result<std::result::Result<Admitted, Refusal>> {
        self.store.db().tx(|tx| {
            let cats = all(tx)?;
            let decided = match judge(shared, &cats, p, batch) {
                Ok(d) => d,
                Err(refusal) => return Ok(Err(refusal)),
            };
            match decided {
                Decided::Merge(into) => {
                    let mut names: BTreeSet<String> = cats
                        .iter()
                        .find(|c| c.name == into)
                        .map(|c| c.other_names.iter().cloned().collect())
                        .unwrap_or_default();
                    names.insert(p.name.clone());
                    tx.exec(
                        "UPDATE category SET other_names = ? WHERE name = ?",
                        &[ids_json(&names).into(), into.as_str().into()],
                    )?;
                    let n = bump(tx, &format!("{} is another name for {into}", p.name))?;
                    let state = cats
                        .iter()
                        .find(|c| c.name == into)
                        .map_or(State::Proposed, |c| c.state);
                    note_history(tx, &into, n, state, &format!("also called {}", p.name))?;
                    Ok(Ok(Admitted::Merged {
                        into,
                        name: p.name.clone(),
                    }))
                }
                Decided::Stand { parent, waits } => {
                    let state = if waits.is_some() {
                        State::Proposed
                    } else {
                        State::Provisional
                    };
                    tx.exec(
                        "INSERT INTO category (name, parent, family, definition, from_kinds, to_kinds,
                             symmetric, proposal, state, waits, proposed_by, since)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                        &[
                            p.name.as_str().into(),
                            parent.into(),
                            p.family.as_str().into(),
                            p.definition.as_str().into(),
                            json!(p.from).to_string().into(),
                            json!(p.to).to_string().into(),
                            p.symmetric.into(),
                            p.kept().to_string().into(),
                            state.as_str().into(),
                            waits.clone().map_or(Val::Null, Val::from),
                            by.into(),
                            0_i64.into(),
                        ],
                    )?;
                    batch.added += 1;
                    // One that waits moves no version: nothing in force has changed.
                    let n = bump(tx, &format!("{} added as provisional", p.name))?;
                    tx.exec(
                        "UPDATE category SET since = ? WHERE name = ?",
                        &[n.into(), p.name.as_str().into()],
                    )?;
                    note_history(
                        tx,
                        &p.name,
                        n,
                        state,
                        waits.as_deref().unwrap_or("stands as provisional"),
                    )?;
                    Ok(Ok(match waits {
                        Some(why) => Admitted::Waits(p.name.clone(), why),
                        None => Admitted::Provisional(p.name.clone()),
                    }))
                }
            }
        })
    }

    /// The person's yes: a proposed or provisional category becomes active.
    pub fn confirm(&self, shared: &Ontology, name: &str) -> Result<Category> {
        self.store.db().tx(|tx| {
            let cats = all(tx)?;
            let c = find(&cats, name)?;
            match c.state {
                State::Provisional => {}
                State::Proposed => {
                    // What it comes under must still be there.
                    if !compiled(shared, &cats).names_link(&c.parent) {
                        return Err(GraphError::CategoryState(
                            c.name.clone(),
                            format!("its parent {} is no longer in use", c.parent),
                        ));
                    }
                }
                other => {
                    return Err(GraphError::CategoryState(
                        c.name.clone(),
                        format!("it is {}", other.as_str()),
                    ));
                }
            }
            tx.exec(
                "UPDATE category SET state = 'active', waits = NULL WHERE name = ?",
                &[c.name.as_str().into()],
            )?;
            let n = bump(tx, &format!("{} confirmed", c.name))?;
            note_history(tx, &c.name, n, State::Active, "confirmed by the person")?;
            Ok(Category {
                state: State::Active,
                waits: None,
                ..c.clone()
            })
        })
    }

    /// The person's no to a category that waits: it is rejected, and its name is not proposed again.
    pub fn reject(&self, name: &str) -> Result<()> {
        self.store.db().tx(|tx| {
            let cats = all(tx)?;
            let c = find(&cats, name)?;
            if c.state != State::Proposed {
                return Err(GraphError::CategoryState(
                    c.name.clone(),
                    format!("it is {}; take it back instead", c.state.as_str()),
                ));
            }
            tx.exec(
                "UPDATE category SET state = 'rejected' WHERE name = ?",
                &[c.name.as_str().into()],
            )?;
            let (n, _) = version_in(tx)?;
            note_history(tx, &c.name, n, State::Rejected, "turned down by the person")
        })
    }

    /// Takes back a category in force, and any that came under it: the quotes only it brought go, and
    /// a link left with none goes with them; every other link stands without it, and takes back the
    /// category this one had replaced on it; its passages wait again; a new version stands without it.
    pub fn take_back(&self, name: &str) -> Result<TakenBack> {
        self.store.db().tx(|tx| {
            let cats = all(tx)?;
            let c = find(&cats, name)?;
            if !c.state.in_force() {
                return Err(GraphError::CategoryState(
                    c.name.clone(),
                    format!("it is {}", c.state.as_str()),
                ));
            }
            // What comes under it goes first.
            let mut names = vec![c.name.clone()];
            let mut at = 0;
            while at < names.len() {
                let link = format!("{PROJECT_PREFIX}{}", names[at]);
                for child in cats
                    .iter()
                    .filter(|k| k.parent == link && k.state.in_force())
                {
                    if !names.contains(&child.name) {
                        names.push(child.name.clone());
                    }
                }
                at += 1;
            }
            let mut out = TakenBack::default();
            for name in names.iter().rev() {
                take_back_one(tx, name, &mut out)?;
                tx.exec(
                    "UPDATE category SET state = 'deprecated' WHERE name = ?",
                    &[name.as_str().into()],
                )?;
            }
            let n = bump(tx, &format!("{} taken back", c.name))?;
            for name in &names {
                note_history(tx, name, n, State::Deprecated, "taken back")?;
            }
            tx.exec(
                "UPDATE category_replaced SET restored_in = ?1
                 WHERE restored_in = -1",
                &[n.into()],
            )?;
            out.names = names;
            Ok(out)
        })
    }

    /// Sorts a link there is into a category. The link keeps its type, the shared link the category
    /// comes under, so nothing that reads the map by link type loses it; the category is kept
    /// beside it with the version and the model. A pair may hold several categories; with
    /// `instead_of`, this one replaces that one on the link, and what it replaced is logged so
    /// taking this one back restores it. The category must be in force in `frozen` and fit the two
    /// ends, and `frozen` must be the version that stands.
    pub fn classify(
        &self,
        frozen: &Frozen,
        (from, kind, to): (&NodeId, &str, &NodeId),
        category: &str,
        model: &str,
        instead_of: Option<&str>,
    ) -> Result<()> {
        self.store
            .db()
            .tx(|tx| classify_in(tx, frozen, (from, kind, to), category, model, instead_of))
    }

    /// Writes a link a category found, on the quote that states it: a link of the shared type the
    /// category comes under, checked by the graph as every link is, with the category kept beside
    /// it. A link already there between the two gains the quote. The quote is recorded as the
    /// category's own, of the passage `item`, so it stands while that passage's text does and goes
    /// when the category is taken back, unless a reading holds the same quote.
    pub fn link(
        &self,
        frozen: &Frozen,
        category: &str,
        item: &str,
        (from, to): (&NodeId, &NodeId),
        evidence: Vec<NewEvidence>,
        model: &str,
    ) -> Result<()> {
        let name = category.strip_prefix(PROJECT_PREFIX).unwrap_or(category);
        let own = format!("{PROJECT_PREFIX}{name}");
        let o = &frozen.ontology;
        if o.project_parent(&own).is_none() {
            return Err(GraphError::TypeNotAllowed(own));
        }
        if self.version()?.0 != frozen.n {
            return Err(GraphError::CategoriesMoved);
        }
        let kind = o.shared_link(&own).to_string();
        let graph = crate::Graph::with_ontology(self.store, o.clone())?;
        let end = |id: &NodeId| -> Result<String> {
            graph
                .node(id)?
                .map(|n| n.kind)
                .ok_or_else(|| GraphError::MissingEnd(id.to_string()))
        };
        let (a, b) = (end(from)?, end(to)?);
        if !o.allows_ends(&own, &a, &b) {
            return Err(GraphError::EndsNotAllowed(own, a, b));
        }
        graph
            .for_part(category_part(name, item))
            .add_edge(NewEdge {
                from: from.clone(),
                kind: kind.clone(),
                to: to.clone(),
                // Never the category's own words: the link is an ordinary one wherever it is read.
                reason: Reason::or_none(MADE_REASON),
                deterministic: false,
                evidence,
            })?;
        self.store
            .db()
            .tx(|tx| keep_fact(tx, (from, &kind, to), name, frozen.n, model))
    }

    /// The categories a link carries, by name, each with the version and the model that sorted it.
    pub fn on_link(&self, from: &NodeId, kind: &str, to: &NodeId) -> Result<Vec<Sorted>> {
        self.store
            .db()
            .rows(
                "SELECT category, version, model FROM category_fact
                 WHERE from_id = ? AND type = ? AND to_id = ? ORDER BY category",
                &[from.as_str().into(), kind.into(), to.as_str().into()],
            )?
            .iter()
            .map(|r| {
                Ok(Sorted {
                    category: r.text(0)?.to_string(),
                    version: r.int(1)?,
                    model: r.text(2)?.to_string(),
                })
            })
            .collect()
    }

    /// What one category replaced another on, oldest first, and the version that restored it.
    pub fn replaced(&self) -> Result<Vec<Replaced>> {
        self.store
            .db()
            .rows(
                "SELECT from_id, type, to_id, was, was_version, became, version, restored_in
                 FROM category_replaced ORDER BY id",
                &[],
            )?
            .iter()
            .map(|r| {
                Ok(Replaced {
                    from: NodeId::from_stored(r.text(0)?),
                    kind: r.text(1)?.to_string(),
                    to: NodeId::from_stored(r.text(2)?),
                    was: r.text(3)?.to_string(),
                    was_version: r.int(4)?,
                    became: r.text(5)?.to_string(),
                    version: r.int(6)?,
                    restored_in: r.opt_int(7)?,
                })
            })
            .collect()
    }

    /// The parts that hold up the quotes categories in force brought to a document's links, for the
    /// passages whose text is among `items`: handed to the graph beside the readings' own parts, so
    /// a map of an unchanged document takes none back.
    pub fn standing_parts(&self, doc_id: &str, items: &BTreeSet<String>) -> Result<Vec<String>> {
        let in_force: BTreeSet<String> = self
            .list()?
            .into_iter()
            .filter(|c| c.state.in_force())
            .map(|c| c.name)
            .collect();
        let mut out = Vec::new();
        for r in &self.store.db().rows(
            "SELECT DISTINCT part FROM graph_link_part WHERE doc_id = ? AND substr(part, 1, 4) = 'cat:'",
            &[doc_id.into()],
        )? {
            let part = r.text(0)?;
            if let Some((name, item)) = part[4..].split_once(':')
                && in_force.contains(name)
                && items.contains(item)
            {
                out.push(part.to_string());
            }
        }
        Ok(out)
    }

    /// Notes what a passage was that fitted no category. Only an unknown type is queued; "no
    /// relation" and "not enough evidence" are answers, and nothing to propose a category from.
    /// A passage already queued keeps its row, its attempts and what settled it.
    pub fn note(&self, passage: &Unknown, what: Unfit) -> Result<bool> {
        if what != Unfit::UnknownType {
            return Ok(false);
        }
        Ok(self.store.db().exec(
            "INSERT OR IGNORE INTO category_unknown
                 (doc_id, item, chunk_id, start_char, end_char, reason, queued_at)
             VALUES (?, ?, ?, ?, ?, ?, unixepoch())",
            &[
                passage.doc_id.as_str().into(),
                passage.item.as_str().into(),
                passage.chunk_id.as_str().into(),
                (passage.start as i64).into(),
                (passage.end as i64).into(),
                passage.reason.as_str().into(),
            ],
        )? > 0)
    }

    /// The queue: every passage, or only those that wait, oldest first.
    pub fn unknowns(&self, waiting_only: bool) -> Result<Vec<Unknown>> {
        self.store
            .db()
            .rows(
                "SELECT doc_id, item, chunk_id, start_char, end_char, reason, attempts, last_attempt,
                        settled, outcome
                 FROM category_unknown WHERE ?1 = 0 OR settled IS NULL
                 ORDER BY queued_at, doc_id, start_char",
                &[waiting_only.into()],
            )?
            .iter()
            .map(|r| {
                Ok(Unknown {
                    doc_id: r.text(0)?.to_string(),
                    item: r.text(1)?.to_string(),
                    chunk_id: r.text(2)?.to_string(),
                    start: usize::try_from(r.int(3)?).unwrap_or(0),
                    end: usize::try_from(r.int(4)?).unwrap_or(0),
                    reason: r.text(5)?.to_string(),
                    attempts: r.int(6)?,
                    last_attempt: r.opt_int(7)?,
                    settled: r
                        .opt_int(8)?
                        .map(|n| Ok::<_, GraphError>((n, r.opt_text(9)?.unwrap_or("").to_string())))
                        .transpose()?,
                })
            })
            .collect()
    }

    /// Records that a passage was put to the chat model at `version`, and how that left it: settled
    /// with `outcome`, so it is not proposed again while its text stands.
    pub fn settle(&self, doc_id: &str, item: &str, version: i64, outcome: &str) -> Result<()> {
        self.store.db().exec(
            "UPDATE category_unknown
             SET attempts = attempts + 1, last_attempt = ?3, settled = ?3, outcome = ?4
             WHERE doc_id = ?1 AND item = ?2",
            &[doc_id.into(), item.into(), version.into(), outcome.into()],
        )?;
        Ok(())
    }

    /// Records an attempt that reached no answer: the passage waits, and is tried again.
    pub fn tried(&self, doc_id: &str, item: &str, version: i64) -> Result<()> {
        self.store.db().exec(
            "UPDATE category_unknown SET attempts = attempts + 1, last_attempt = ?3
             WHERE doc_id = ?1 AND item = ?2",
            &[doc_id.into(), item.into(), version.into()],
        )?;
        Ok(())
    }

    /// Forgets the version and the model kept for links that are no longer in the map: a document
    /// that changed or left took them back.
    pub fn tidy(&self) -> Result<usize> {
        Ok(self.store.db().exec(
            "DELETE FROM category_fact WHERE NOT EXISTS (SELECT 1 FROM graph_edge e
                 WHERE e.from_id = category_fact.from_id AND e.type = category_fact.type
                   AND e.to_id = category_fact.to_id)",
            &[],
        )?)
    }

    /// Drops the queue's rows for passages whose text is no longer in the project.
    pub fn keep_only(&self, standing: &BTreeSet<(String, String)>) -> Result<usize> {
        let mut gone = 0;
        for u in self.unknowns(false)? {
            if !standing.contains(&(u.doc_id.clone(), u.item.clone())) {
                gone += self.store.db().exec(
                    "DELETE FROM category_unknown WHERE doc_id = ? AND item = ?",
                    &[u.doc_id.as_str().into(), u.item.as_str().into()],
                )?;
            }
        }
        Ok(gone)
    }
}

/// A category on a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sorted {
    pub category: String,
    pub version: i64,
    pub model: String,
}

/// One category replaced by another on a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub from: NodeId,
    pub kind: String,
    pub to: NodeId,
    pub was: String,
    pub was_version: i64,
    pub became: String,
    pub version: i64,
    pub restored_in: Option<i64>,
}

/// The reason on a link only a category made: the quote is its ground, and the words are not the
/// category's, which stay in the project's file.
const MADE_REASON: &str = "Stated in the passage quoted.";

/// The part a category's own quote is recorded under: the category and its passage's text.
fn category_part(name: &str, item: &str) -> String {
    format!("cat:{name}:{item}")
}

fn find<'c>(cats: &'c [Category], name: &str) -> Result<&'c Category> {
    let name = name.strip_prefix(PROJECT_PREFIX).unwrap_or(name);
    cats.iter()
        .find(|c| c.name == name)
        .ok_or_else(|| GraphError::NoSuchCategory(shown(name)))
}

enum Decided {
    Merge(String),
    Stand {
        parent: String,
        waits: Option<String>,
    },
}

/// The rules of admission, in order. Reads nothing but what it is handed.
fn judge(
    shared: &Ontology,
    cats: &[Category],
    p: &Proposal,
    batch: &Batch,
) -> std::result::Result<Decided, Refusal> {
    if !safe_name(&p.name) {
        return Err(Refusal::UnsafeName(p.name.clone()));
    }
    for (field, words) in [
        ("definition", Some(&p.definition)),
        ("account of how it differs", Some(&p.differs)),
        ("argument", p.argued.as_ref()),
    ] {
        if words.is_some_and(|w| !safe_words(w)) {
            return Err(Refusal::UnsafeWords(field));
        }
    }
    if p.against.iter().any(|a| !safe_words(&a.why)) {
        return Err(Refusal::UnsafeWords("reason against"));
    }
    if p.inverse.as_ref().is_some_and(|i| !safe_name(i)) {
        return Err(Refusal::UnsafeName(p.inverse.clone().unwrap_or_default()));
    }
    // A name in use: a category's, another name of one, or a link or kind of the ontology.
    let gone = |c: &Category| matches!(c.state, State::Rejected | State::Deprecated);
    if let Some(c) = cats
        .iter()
        .find(|c| c.name == p.name || c.other_names.contains(&p.name))
    {
        return Err(if gone(c) {
            Refusal::TakenBack(c.name.clone())
        } else {
            Refusal::Duplicate(p.name.clone())
        });
    }
    let bare = |t: &str| t.rsplit('.').next().unwrap_or(t) == p.name;
    if shared.edge_types().any(bare) || shared.node_types().any(bare) {
        return Err(Refusal::Duplicate(p.name.clone()));
    }
    // The parent: a link of the shared ontology, or a category in force, by either spelling.
    let own = p.parent.strip_prefix(PROJECT_PREFIX).unwrap_or(&p.parent);
    if own == p.name {
        return Err(Refusal::Loop(p.name.clone()));
    }
    let in_force = compiled(shared, cats);
    let (parent, parent_family, parent_is_base) =
        if let Some(c) = cats.iter().find(|c| c.name == own && c.state.in_force()) {
            if in_force.project_parent(&c.link()).is_none() {
                // In force by its row and not in the ontology: it loops, or what it is under is gone.
                return Err(Refusal::Loop(c.name.clone()));
            }
            (c.link(), Some(c.family), true)
        } else if shared.allows_edge(&p.parent) && !p.parent.starts_with(PROJECT_PREFIX) {
            if CLOSED.contains(&p.parent.as_str()) {
                return Err(Refusal::ParentClosed(p.parent.clone()));
            }
            let base = shared.edge_base(&p.parent).unwrap_or(&p.parent);
            (
                p.parent.clone(),
                Family::of_base(base),
                crate::BASE_EDGES.contains(&p.parent.as_str()),
            )
        } else {
            return Err(Refusal::NoParent(p.parent.clone()));
        };
    let apexes: BTreeSet<&str> = shared.node_types().filter_map(|t| shared.apex(t)).collect();
    if let Some(kind) = p
        .from
        .iter()
        .chain(&p.to)
        .find(|k| !shared.allows_node(k) && !apexes.contains(k.as_str()))
    {
        return Err(Refusal::NoKind(kind.clone()));
    }
    if parent_family.is_some_and(|f| f != p.family) {
        return Err(Refusal::WrongFamily {
            parent: parent.clone(),
            family: p.family,
        });
    }
    let link = format!("{PROJECT_PREFIX}{}", p.name);
    let (from, to): (Vec<&str>, Vec<&str>) = (
        p.from.iter().map(String::as_str).collect(),
        p.to.iter().map(String::as_str).collect(),
    );
    let with = in_force
        .clone()
        .with_project_edge(&link, &parent, &from, &to)
        .map_err(|_| Refusal::NoParent(p.parent.clone()))?;
    if !with
        .node_types()
        .any(|a| with.node_types().any(|b| with.allows_ends(&link, a, b)))
    {
        return Err(Refusal::EndsNeverMeet);
    }
    // A near-duplicate is another name for what is there, never a second category.
    let near = stems(&p.name);
    if let Some(c) = cats.iter().find(|c| {
        c.parent == parent
            && !near.is_empty()
            && (stems(&c.name) == near || c.other_names.iter().any(|n| stems(n) == near))
    }) {
        return if gone(c) {
            Err(Refusal::TakenBack(c.name.clone()))
        } else {
            Ok(Decided::Merge(c.name.clone()))
        };
    }
    if batch.added >= NEW_A_MAP_MOST {
        return Err(Refusal::OverBudget(format!(
            "one map adds at most {NEW_A_MAP_MOST} categories"
        )));
    }
    if cats.iter().filter(|c| !gone(c)).count() >= IN_USE_MOST {
        return Err(Refusal::OverBudget(format!(
            "a project holds at most {IN_USE_MOST} categories of its own"
        )));
    }
    // Low risk, and so provisional (`assumption`, the product owner's line): not causal, under a
    // base link or one of the project's own, naming the kinds at both ends, with a quote found in
    // the project. Anything else waits for the person.
    let waits = if p.family == Family::Causal {
        Some("it is a kind of cause, and a cause is never added without you")
    } else if !parent_is_base || parent_family.is_none() {
        Some("it comes under a link a module added")
    } else if p.from.is_empty() || p.to.is_empty() {
        Some("it does not say what kinds of thing it joins at both ends")
    } else if !p.examples.iter().any(|e| e.found) {
        Some("no example of it was found word for word in the project")
    } else {
        None
    };
    Ok(Decided::Stand {
        parent,
        waits: waits.map(str::to_string),
    })
}

/// [`Categories::classify`] inside a transaction the caller holds.
pub(crate) fn classify_in(
    tx: &Tx<'_>,
    frozen: &Frozen,
    (from, kind, to): (&NodeId, &str, &NodeId),
    category: &str,
    model: &str,
    instead_of: Option<&str>,
) -> Result<()> {
    let name = category.strip_prefix(PROJECT_PREFIX).unwrap_or(category);
    let own = format!("{PROJECT_PREFIX}{name}");
    let o = &frozen.ontology;
    if o.project_parent(&own).is_none() || o.shared_link(&own) != kind {
        return Err(GraphError::TypeNotAllowed(own));
    }
    {
        if version_in(tx)?.0 != frozen.n {
            return Err(GraphError::CategoriesMoved);
        }
        let mut ends = Vec::new();
        for end in [from, to] {
            match tx
                .rows(
                    "SELECT type FROM graph_node WHERE id = ?",
                    &[end.as_str().into()],
                )?
                .first()
            {
                Some(r) => ends.push(r.text(0)?.to_string()),
                None => return Err(GraphError::MissingEnd(end.to_string())),
            }
        }
        if !o.allows_ends(&own, &ends[0], &ends[1]) {
            return Err(GraphError::EndsNotAllowed(
                own.clone(),
                ends[0].clone(),
                ends[1].clone(),
            ));
        }
        let key = [
            Val::from(from.as_str()),
            Val::from(kind),
            Val::from(to.as_str()),
        ];
        if tx
            .rows(
                "SELECT 1 FROM graph_edge WHERE from_id = ? AND type = ? AND to_id = ?",
                &key,
            )?
            .is_empty()
        {
            return Err(GraphError::NoSuchLink(format!(
                "{} {kind} {}",
                from.as_str(),
                to.as_str()
            )));
        }
        if let Some(was) = instead_of {
            let was = was.strip_prefix(PROJECT_PREFIX).unwrap_or(was);
            let there = tx.rows(
                "SELECT version, model FROM category_fact
                     WHERE from_id = ? AND type = ? AND to_id = ? AND category = ?",
                &[key[0].clone(), key[1].clone(), key[2].clone(), was.into()],
            )?;
            if let Some(r) = there.first().filter(|_| was != name) {
                tx.exec(
                        "INSERT INTO category_replaced
                             (from_id, type, to_id, was, was_version, was_model, became, version, at)
                         VALUES (?, ?, ?, ?, ?, ?, ?, ?, unixepoch())",
                        &[
                            key[0].clone(),
                            key[1].clone(),
                            key[2].clone(),
                            was.into(),
                            r.int(0)?.into(),
                            r.text(1)?.into(),
                            name.into(),
                            frozen.n.into(),
                        ],
                    )?;
                tx.exec(
                    "DELETE FROM category_fact
                         WHERE from_id = ? AND type = ? AND to_id = ? AND category = ?",
                    &[key[0].clone(), key[1].clone(), key[2].clone(), was.into()],
                )?;
            }
        }
        keep_fact(tx, (from, kind, to), name, frozen.n, model)
    }
}

fn keep_fact(
    tx: &Tx<'_>,
    (from, kind, to): (&NodeId, &str, &NodeId),
    category: &str,
    version: i64,
    model: &str,
) -> Result<()> {
    tx.exec(
        "INSERT OR REPLACE INTO category_fact (from_id, type, to_id, category, version, model, at)
         VALUES (?, ?, ?, ?, ?, ?, unixepoch())",
        &[
            from.as_str().into(),
            kind.into(),
            to.as_str().into(),
            category.into(),
            version.into(),
            model.into(),
        ],
    )?;
    Ok(())
}

/// Takes back the quotes that parts beginning `prefix` brought to links, for the one link `only`
/// (its `from|TYPE|to`) or for all: a quote another part also holds stays, a link left with no quote
/// goes unless a rule made it, and the parts' records go. Says which links went.
pub(crate) fn take_parts(
    tx: &Tx<'_>,
    prefix: &str,
    only: Option<&str>,
) -> Result<BTreeSet<String>> {
    let len = i64::try_from(prefix.chars().count()).unwrap_or(0);
    let own = tx.rows(
        "SELECT item, evidence_id FROM graph_link_part
         WHERE kind = 'edge' AND substr(part, 1, ?1) = ?2 AND (?3 IS NULL OR item = ?3)",
        &[len.into(), prefix.into(), only.into()],
    )?;
    let mut gone: BTreeSet<String> = BTreeSet::new();
    for r in &own {
        let (item, ev) = (r.text(0)?, r.text(1)?);
        let held_otherwise = !tx
            .rows(
                "SELECT 1 FROM graph_link_part
                 WHERE kind = 'edge' AND item = ?1 AND evidence_id = ?2 AND substr(part, 1, ?3) <> ?4",
                &[item.into(), ev.into(), len.into(), prefix.into()],
            )?
            .is_empty();
        if held_otherwise {
            continue;
        }
        let mut ends = item.splitn(3, '|');
        let (Some(from), Some(kind), Some(to)) = (ends.next(), ends.next(), ends.next()) else {
            continue;
        };
        let key = [Val::from(from), Val::from(kind), Val::from(to)];
        let Some(edge) = tx
            .rows(
                "SELECT deterministic, evidence_ids FROM graph_edge
                 WHERE from_id = ? AND type = ? AND to_id = ?",
                &key,
            )?
            .into_iter()
            .next()
        else {
            continue;
        };
        let left: BTreeSet<String> = parse_ids(edge.text(1)?)
            .into_iter()
            .filter(|id| id != ev)
            .collect();
        if left.is_empty() && !edge.bool(0)? {
            tx.exec(
                "DELETE FROM graph_edge WHERE from_id = ? AND type = ? AND to_id = ?",
                &key,
            )?;
            gone.insert(item.to_string());
        } else {
            tx.exec(
                "UPDATE graph_edge SET evidence_ids = ? WHERE from_id = ? AND type = ? AND to_id = ?",
                &[
                    ids_json(&left).into(),
                    key[0].clone(),
                    key[1].clone(),
                    key[2].clone(),
                ],
            )?;
        }
    }
    tx.exec(
        "DELETE FROM graph_link_part
         WHERE kind = 'edge' AND substr(part, 1, ?1) = ?2 AND (?3 IS NULL OR item = ?3)",
        &[len.into(), prefix.into(), only.into()],
    )?;
    Ok(gone)
}

/// Takes one category off the map. The quotes only it brought go, and a link left with none goes
/// with them; a quote a reading also holds stays. The links the focus step classified into it go,
/// their passages asked again. Every other link it was on stands as it is, and takes back the
/// category this one had replaced on it. Its passages wait again.
fn take_back_one(tx: &Tx<'_>, name: &str, out: &mut TakenBack) -> Result<()> {
    let gone = take_parts(tx, &format!("cat:{name}:"), None)?;
    out.removed += gone.len();
    // The links the focus step classified into it go with it, their passages asked again (S387).
    out.removed += crate::proposals::take_back_category(tx, name)?;
    // The links it was on, and what it had replaced on each.
    for r in &tx.rows(
        "SELECT from_id, type, to_id FROM category_fact WHERE category = ?",
        &[name.into()],
    )? {
        let (from, kind, to) = (r.text(0)?, r.text(1)?, r.text(2)?);
        if !gone.contains(&format!("{from}|{kind}|{to}")) {
            out.unsorted += 1;
        }
    }
    tx.exec(
        "DELETE FROM category_fact WHERE category = ?",
        &[name.into()],
    )?;
    for w in &tx.rows(
        "SELECT r.id, r.from_id, r.type, r.to_id, r.was, r.was_version, r.was_model
         FROM category_replaced r JOIN category c ON c.name = r.was
         WHERE r.became = ?1 AND r.restored_in IS NULL AND c.state IN ('provisional', 'active')
           AND EXISTS (SELECT 1 FROM graph_edge e WHERE e.from_id = r.from_id
               AND e.type = r.type AND e.to_id = r.to_id)
         ORDER BY r.id",
        &[name.into()],
    )? {
        keep_fact(
            tx,
            (
                &NodeId::from_stored(w.text(1)?),
                w.text(2)?,
                &NodeId::from_stored(w.text(3)?),
            ),
            w.text(4)?,
            w.int(5)?,
            w.text(6)?,
        )?;
        tx.exec(
            "UPDATE category_replaced SET restored_in = -1 WHERE id = ?",
            &[w.int(0)?.into()],
        )?;
        out.restored += 1;
    }
    tx.exec(
        "DELETE FROM evidence
         WHERE NOT EXISTS (SELECT 1 FROM graph_node_evidence ne WHERE ne.evidence_id = evidence.id)
           AND NOT EXISTS (SELECT 1 FROM graph_edge e, json_each(e.evidence_ids) j
                           WHERE j.value = evidence.id)",
        &[],
    )?;
    out.waiting_again += tx.exec(
        "UPDATE category_unknown SET settled = NULL, outcome = NULL WHERE outcome = ?",
        &[format!("category {name}").into()],
    )?;
    Ok(())
}

/// The way back (S365): every category in force is taken back, so the map holds only what readings
/// and rules wrote, and the categories' tables are taken away. The file is then as a build
/// from before categories made it.
pub fn forget_categories(store: &ProjectStore) -> Result<()> {
    let cats = Categories::open(store)?;
    for c in cats.list()? {
        // One taken back with what it came under is no longer in force when its turn comes.
        if cats.get(&c.name)?.is_some_and(|c| c.state.in_force()) {
            cats.take_back(&c.name)?;
        }
    }
    for sql in [
        "DROP TABLE IF EXISTS category",
        "DROP TABLE IF EXISTS category_version",
        "DROP TABLE IF EXISTS category_history",
        "DROP TABLE IF EXISTS category_fact",
        "DROP TABLE IF EXISTS category_replaced",
        "DROP TABLE IF EXISTS category_unknown",
        "DELETE FROM store_migration WHERE owner = 'categories'",
    ] {
        store.db().exec(sql, &[])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
