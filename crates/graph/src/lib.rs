//! The causal graph and the work graph: types, reasoned edges, evidence, layers, typed walks and
//! motifs. The only crate that reads or writes graph tables; it owns their migrations. The work graph
//! (`work`, ADR 0056) has its own tables and its own migrations, and the causal graph never reads them.
//!
//! - Node ids are made from the type and the normalised name, so two writers naming `PERSON` "Jane Doe"
//!   land on one node.
//! - Every edge has a [`Reason`], which cannot be built empty; the table refuses an empty one too. A
//!   non-deterministic edge cites evidence: a verbatim span of a document, content-addressed.
//! - The graph is read only through typed walks, each in one read transaction (one snapshot).
//! - Every thing and link stored or taken back is recorded in order (`growth`, S292), and a view reads
//!   what changed since a number, so it grows with a map.
//! - Chapters (`chapters`, S052) hold every link and event in one stable part each, with a derived text.
//! - The person-wide graph (`person_wide`, S048) is the one part kept in the person's file: what each
//!   Shared project's graph holds, copied with the project it came from, and the same-as links across
//!   projects.
//!
//! Specified on the Causal Companion wiki: Causal-Graph.md, Architecture.md.

mod categories;
mod chapters;
mod clear;
mod drawn;
mod events;
mod growth;
mod identity;
mod ontology;
mod person_wide;
mod proposals;
mod shape;
mod work;

pub use categories::{
    Admitted, Against, Batch, CATEGORY_MIGRATIONS, Categories, Category, Example, Family, Frozen,
    IN_USE_MOST, NEW_A_MAP_MOST, Proposal, Refusal, Replaced, Sorted, State as CategoryState,
    TakenBack, Unfit, Unknown, forget_categories, safe_name, safe_words,
};
pub use chapters::{
    CHAPTER_MAX_CHARS, ChapterHandles, ChapterHit, ChapterSummary, ChapterSync, ChapterText,
    THREAD_LINKS, chapter_handle,
};
pub use clear::MAP_TABLES;
pub use drawn::DRAWN_MOST;
pub use events::{
    DEFAULT_LINE, DEFAULT_PAIR_CAP, DIFFERENT_LINE, DecidedBy, EVENT_QUESTION, EventIdentityReport,
    EventPair, JoiningRule, Judgement, MAX_JUDGED_PER_RUN, PAIRS_A_PAGE, PairsPage, UnsurePair,
    joining_rule, judged_pair,
};
pub use growth::{GROWTH_READ, GrownEdge, GrownNode, Growth};
pub use identity::{IdentityReport, SameAs, Unsure, is_web_address};
pub use ontology::{
    BASE_EDGES, BASE_TYPES, HAPPENINGS, Ontology, OverlayError, PROJECT_PREFIX, refined_ends_meet,
};
pub use person_wide::{
    Contribution, PERSON_WIDE_DIFFERENT_LINE, PERSON_WIDE_LINE, PERSON_WIDE_MIGRATIONS,
    PERSON_WIDE_PAIR_CAP, PERSON_WIDE_QUESTION, PersonWide, PwCounts, PwDecided, PwEdge, PwNode,
    PwPair, PwRef, PwReport, PwSameAs, PwUndone, PwUnsure,
};
pub use proposals::{
    Brings, CAUSE_AT, CauseToCheck, Claim, ClaimBy, DENIAL_AT, Decided, FOCUS_PARTS, Ground, Kept,
    LINK_AT, LinkProposal, MAYBE_AT, NEVER_CLASSIFIED, PERSON_PARTS, PROPOSAL_MIGRATIONS,
    Proposals, Speaker, Stance, Verdict, Way, Why, focus_part, forget_proposals, policy,
};
pub use shape::GraphShape;
pub use work::{
    Changed, WALK_CAP, WORK_MIGRATIONS, WhyChanged, WorkEdge, WorkGraph, WorkId, WorkKind,
    WorkLink, WorkNode, WorkTarget, why_changed,
};

use cc_catalogue::{Catalogued, Entry};
use cc_store::{Migrations, ProjectStore, Row, StoreError, Tx, Val};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

/// The graph's own migrations, run by [`Graph::new`]. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "graph",
    &[
        "CREATE TABLE evidence (
            id TEXT PRIMARY KEY,
            doc_id TEXT NOT NULL CHECK (length(doc_id) > 0),
            start_char INTEGER NOT NULL CHECK (start_char >= 0),
            end_char INTEGER NOT NULL CHECK (end_char > start_char),
            snippet TEXT NOT NULL CHECK (length(snippet) > 0),
            snippet_hash TEXT NOT NULL
        );
        CREATE INDEX evidence_doc ON evidence (doc_id, start_char);
        CREATE TABLE graph_node (
            id TEXT PRIMARY KEY,
            layer TEXT NOT NULL DEFAULT 'project' CHECK (layer = 'project'),
            type TEXT NOT NULL CHECK (length(type) > 0),
            apex TEXT NOT NULL CHECK (length(apex) > 0),
            name TEXT NOT NULL CHECK (length(trim(name)) > 0),
            norm_name TEXT NOT NULL CHECK (length(norm_name) > 0),
            occurred_at TEXT,
            props TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(props)),
            first_seen TEXT NOT NULL DEFAULT (datetime('now')),
            last_seen TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE INDEX graph_node_norm ON graph_node (norm_name);
        CREATE INDEX graph_node_time ON graph_node (occurred_at) WHERE occurred_at IS NOT NULL;
        CREATE TABLE graph_node_evidence (
            node_id TEXT NOT NULL REFERENCES graph_node (id),
            evidence_id TEXT NOT NULL REFERENCES evidence (id),
            PRIMARY KEY (node_id, evidence_id)
        );
        CREATE TABLE graph_edge (
            from_id TEXT NOT NULL REFERENCES graph_node (id),
            type TEXT NOT NULL CHECK (length(type) > 0),
            to_id TEXT NOT NULL REFERENCES graph_node (id),
            reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
            deterministic INTEGER NOT NULL DEFAULT 0 CHECK (deterministic IN (0, 1)),
            evidence_ids TEXT NOT NULL DEFAULT '[]'
                CHECK (json_valid(evidence_ids) AND (deterministic = 1 OR json_array_length(evidence_ids) > 0)),
            first_seen TEXT NOT NULL DEFAULT (datetime('now')),
            CHECK (from_id <> to_id),
            PRIMARY KEY (from_id, type, to_id)
        );
        CREATE INDEX graph_edge_to ON graph_edge (to_id);",
        "ALTER TABLE graph_node ADD COLUMN date_inferred INTEGER NOT NULL DEFAULT 0
            CHECK (date_inferred IN (0, 1));
        CREATE TABLE graph_alias (
            node_id TEXT NOT NULL REFERENCES graph_node (id),
            alias TEXT NOT NULL CHECK (length(trim(alias)) > 0),
            norm_alias TEXT NOT NULL CHECK (length(norm_alias) > 0),
            PRIMARY KEY (node_id, norm_alias)
        );
        CREATE INDEX graph_alias_norm ON graph_alias (norm_alias);
        CREATE TABLE graph_identity_undone (
            a TEXT NOT NULL,
            b TEXT NOT NULL,
            reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
            undone_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (a, b)
        );",
        "CREATE TABLE graph_identity_judged (
            a TEXT NOT NULL,
            b TEXT NOT NULL,
            same INTEGER NOT NULL CHECK (same IN (0, 1)),
            confidence REAL NOT NULL CHECK (confidence >= 0 AND confidence <= 1),
            judged_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (a, b)
        );",
        "ALTER TABLE graph_identity_judged ADD COLUMN judged_by TEXT;",
        // Which extraction part wrote each link of a thing or a link to its evidence (S137), so a
        // reading that replaces the part takes back what the old one wrote. `item` is a node's id, or
        // an edge's `from|type|to`; `part` is the part's text hash and prompt version.
        "CREATE TABLE graph_link_part (
            kind TEXT NOT NULL CHECK (kind IN ('node', 'edge')),
            item TEXT NOT NULL,
            evidence_id TEXT NOT NULL,
            doc_id TEXT NOT NULL,
            part TEXT NOT NULL,
            PRIMARY KEY (kind, item, evidence_id, part)
        );
        CREATE INDEX graph_link_part_doc ON graph_link_part (doc_id);",
        // The version of the joining rule that judged each pair of events, and whether that judgement
        // wrote the pair's SAME_AS link (S142). A pair judged before versions were kept has none, so the
        // first rule named judges it again; its link is known as the judging's by its reason.
        "ALTER TABLE graph_identity_judged ADD COLUMN rule TEXT;
        ALTER TABLE graph_identity_judged ADD COLUMN joined INTEGER NOT NULL DEFAULT 0
            CHECK (joined IN (0, 1));
        UPDATE graph_identity_judged SET joined = 1 WHERE EXISTS (
            SELECT 1 FROM graph_edge e WHERE e.type = 'SAME_AS'
              AND ((e.from_id = a AND e.to_id = b) OR (e.from_id = b AND e.to_id = a))
              AND e.reason LIKE 'judged the same event by %');",
        // The project's stable parts (S052): each link and each event in exactly one chapter, under a
        // number it keeps; the chapters' text, derived from them, with its full-text index.
        "CREATE TABLE chapter (
            n INTEGER PRIMARY KEY CHECK (n > 0),
            version INTEGER NOT NULL CHECK (version > 0),
            home TEXT NOT NULL,
            continues INTEGER
        );
        CREATE TABLE chapter_member (
            member TEXT PRIMARY KEY CHECK (length(member) > 2),
            chapter INTEGER NOT NULL REFERENCES chapter (n),
            ord INTEGER NOT NULL CHECK (ord > 0),
            chars INTEGER NOT NULL DEFAULT 0 CHECK (chars >= 0),
            gone INTEGER NOT NULL DEFAULT 0 CHECK (gone IN (0, 1)),
            UNIQUE (chapter, ord)
        );
        CREATE TABLE chapter_text (
            chapter INTEGER PRIMARY KEY REFERENCES chapter (n),
            fingerprint TEXT NOT NULL,
            body TEXT NOT NULL,
            summary TEXT NOT NULL CHECK (json_valid(summary)),
            handles TEXT NOT NULL CHECK (json_valid(handles))
        );
        CREATE VIRTUAL TABLE chapter_fts USING fts5(
            chapter UNINDEXED, words, tokenize = 'unicode61 remove_diacritics 2'
        );",
        // The record of changes (S292, ADR 0115): every thing and link stored and every one taken back,
        // each under a number that only rises and is never used twice, written by the table itself in
        // the transaction of the change, so no path that stores or deletes can miss it. A thing's row
        // has no `to_id`; `words` is a thing's name or a link's reason and, with `occurred_at`, is kept
        // only when stored, so a read of the record needs no other table. What the graph already held
        // is recorded first, things then links, so a replay from nothing draws a project mapped before.
        "CREATE TABLE graph_change (
            n INTEGER PRIMARY KEY AUTOINCREMENT,
            added INTEGER NOT NULL CHECK (added IN (0, 1)),
            from_id TEXT NOT NULL,
            type TEXT NOT NULL,
            to_id TEXT,
            words TEXT,
            occurred_at TEXT
        );
        INSERT INTO graph_change (added, from_id, type, words, occurred_at)
            SELECT 1, id, type, name, occurred_at FROM graph_node ORDER BY rowid;
        INSERT INTO graph_change (added, from_id, type, to_id, words)
            SELECT 1, from_id, type, to_id, reason FROM graph_edge ORDER BY rowid;
        CREATE TRIGGER graph_node_stored AFTER INSERT ON graph_node BEGIN
            INSERT INTO graph_change (added, from_id, type, words, occurred_at)
            VALUES (1, NEW.id, NEW.type, NEW.name, NEW.occurred_at);
        END;
        CREATE TRIGGER graph_node_taken_back AFTER DELETE ON graph_node BEGIN
            INSERT INTO graph_change (added, from_id, type) VALUES (0, OLD.id, OLD.type);
        END;
        CREATE TRIGGER graph_edge_stored AFTER INSERT ON graph_edge BEGIN
            INSERT INTO graph_change (added, from_id, type, to_id, words)
            VALUES (1, NEW.from_id, NEW.type, NEW.to_id, NEW.reason);
        END;
        CREATE TRIGGER graph_edge_taken_back AFTER DELETE ON graph_edge BEGIN
            INSERT INTO graph_change (added, from_id, type, to_id)
            VALUES (0, OLD.from_id, OLD.type, OLD.to_id);
        END;",
        // What is drawn (S301, ADR 0044): a view draws at most `graph_drawn_most.most` things, chosen
        // here and not by the window. `graph_drawn` holds the things drawn; `graph_drawn_change` is the
        // record of the drawn graph, shaped as `graph_change`, which the feed reads. A thing stored joins
        // while there is room and otherwise waits; a link is drawn once both its ends are; nothing drawn
        // leaves but what is taken back, until `Graph::choose_drawn` chooses afresh as a map ends. What
        // the graph already holds is drawn by the same rule: the best connected, a tie to the thing
        // stored first.
        "CREATE TABLE graph_drawn_most (
            one INTEGER PRIMARY KEY CHECK (one = 1),
            most INTEGER NOT NULL CHECK (most > 0)
        );
        INSERT INTO graph_drawn_most (one, most) VALUES (1, 2000);
        CREATE TABLE graph_drawn (id TEXT PRIMARY KEY);
        CREATE TABLE graph_drawn_change (
            n INTEGER PRIMARY KEY AUTOINCREMENT,
            added INTEGER NOT NULL CHECK (added IN (0, 1)),
            from_id TEXT NOT NULL,
            type TEXT NOT NULL,
            to_id TEXT,
            words TEXT,
            occurred_at TEXT
        );
        INSERT INTO graph_drawn (id)
            SELECT n.id FROM graph_node n
            LEFT JOIN (SELECT id, count(*) AS links FROM
                         (SELECT from_id AS id FROM graph_edge UNION ALL SELECT to_id FROM graph_edge)
                       GROUP BY id) d ON d.id = n.id
            ORDER BY coalesce(d.links, 0) DESC, n.first_seen, n.rowid
            LIMIT (SELECT most FROM graph_drawn_most);
        INSERT INTO graph_drawn_change (added, from_id, type, words, occurred_at)
            SELECT 1, id, type, name, occurred_at FROM graph_node WHERE id IN graph_drawn ORDER BY rowid;
        INSERT INTO graph_drawn_change (added, from_id, type, to_id, words)
            SELECT 1, from_id, type, to_id, reason FROM graph_edge
            WHERE from_id IN graph_drawn AND to_id IN graph_drawn ORDER BY rowid;
        CREATE TRIGGER graph_node_drawn AFTER INSERT ON graph_node
        WHEN (SELECT count(*) FROM graph_drawn) < (SELECT most FROM graph_drawn_most) BEGIN
            INSERT INTO graph_drawn (id) VALUES (NEW.id);
            INSERT INTO graph_drawn_change (added, from_id, type, words, occurred_at)
            VALUES (1, NEW.id, NEW.type, NEW.name, NEW.occurred_at);
        END;
        CREATE TRIGGER graph_node_undrawn AFTER DELETE ON graph_node
        WHEN OLD.id IN graph_drawn BEGIN
            DELETE FROM graph_drawn WHERE id = OLD.id;
            INSERT INTO graph_drawn_change (added, from_id, type) VALUES (0, OLD.id, OLD.type);
        END;
        CREATE TRIGGER graph_edge_drawn AFTER INSERT ON graph_edge
        WHEN NEW.from_id IN graph_drawn AND NEW.to_id IN graph_drawn BEGIN
            INSERT INTO graph_drawn_change (added, from_id, type, to_id, words)
            VALUES (1, NEW.from_id, NEW.type, NEW.to_id, NEW.reason);
        END;
        CREATE TRIGGER graph_edge_undrawn AFTER DELETE ON graph_edge
        WHEN OLD.from_id IN graph_drawn AND OLD.to_id IN graph_drawn BEGIN
            INSERT INTO graph_drawn_change (added, from_id, type, to_id)
            VALUES (0, OLD.from_id, OLD.type, OLD.to_id);
        END;",
    ],
);

/// What touches any of `members`, out and in, optionally only by the given edge types. `SAME_AS` links
/// are not listed: for a whole identity they all lie inside it, and for a part of one (S142) they are
/// what joins it to the rest.
pub(crate) fn touching(
    tx: &Tx<'_>,
    members: &[NodeId],
    edge_types: &[&str],
    budget: usize,
) -> Result<Walked<Neighbour>> {
    let rows = tx.rows(
        &format!(
            "SELECT {EDGE_COLS}, {NODE_COLS}, 0 FROM graph_edge e JOIN graph_node n ON n.id = e.to_id
             WHERE e.from_id IN (SELECT value FROM json_each(?1))
             UNION ALL
             SELECT {EDGE_COLS}, {NODE_COLS}, 1 FROM graph_edge e JOIN graph_node n ON n.id = e.from_id
             WHERE e.to_id IN (SELECT value FROM json_each(?1))
             ORDER BY 2, 7"
        ),
        &[identity::class_json(members)],
    )?;
    let wanted: Vec<&Row> = rows
        .iter()
        .filter(|r| !r.text(1).is_ok_and(|t| t == "SAME_AS"))
        .filter(|r| edge_types.is_empty() || r.text(1).is_ok_and(|t| edge_types.contains(&t)))
        .collect();
    budgeted(
        wanted.len(),
        budget,
        wanted.into_iter().map(|r| {
            Ok(Neighbour {
                direction: if r.int(13)? == 0 {
                    Direction::Out
                } else {
                    Direction::In
                },
                edge: edge_from(r, 0)?,
                node: node_from_at(r, 6)?,
            })
        }),
    )
}

/// Why the graph refused a write or could not walk.
#[derive(Debug, thiserror::Error)]
pub enum GraphError {
    #[error("an edge's reason was empty")]
    EmptyReason,
    #[error("a non-deterministic edge cited no evidence")]
    NoEvidence,
    #[error("the type {0} is not in this project's ontology")]
    TypeNotAllowed(String),
    #[error("a name was empty")]
    EmptyName,
    #[error("an edge pointed from a node to itself")]
    SelfLoop,
    #[error("an edge's end {0} is not in the graph")]
    MissingEnd(String),
    #[error("an evidence span was empty or ran backwards")]
    BadSpan,
    #[error("no node with id {0}")]
    NoSuchNode(String),
    #[error("a {0} link joined a {1} to a {2}, which its type does not allow")]
    EndsNotAllowed(String, String, String),
    #[error("a same-as link joined a {0} to a {1}")]
    SameAsAcrossKinds(String, String),
    #[error("a same-as link was undone before: {0}")]
    IdentityUndone(String),
    #[error("two things of one project were joined across projects")]
    NotAcrossProjects,
    #[error("no category called {0}")]
    NoSuchCategory(String),
    #[error("the category {0} cannot change so: {1}")]
    CategoryState(String, String),
    #[error("the project's categories changed while a batch was at work")]
    CategoriesMoved,
    #[error("no link {0}")]
    NoSuchLink(String),
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl Catalogued for GraphError {
    fn entry(&self) -> Entry {
        let refused = "It was not saved, and is counted among what was dropped.";
        match self {
            GraphError::EmptyReason => Entry::new(
                "graph/empty-reason",
                "A link between two things had no reason, so it was not saved.",
                refused,
            ),
            GraphError::NoEvidence => Entry::new(
                "graph/no-evidence",
                "A link between two things quoted no source, so it was not saved.",
                refused,
            ),
            GraphError::TypeNotAllowed(t) => Entry::new(
                "graph/type-not-allowed",
                format!("The type {t} is not one this project uses, so it was not saved."),
                refused,
            ),
            GraphError::EmptyName => Entry::new(
                "graph/empty-name",
                "Something without a name was not saved.",
                refused,
            ),
            GraphError::SelfLoop => Entry::new(
                "graph/self-loop",
                "A link from something to itself was not saved.",
                refused,
            ),
            GraphError::MissingEnd(id) => Entry::new(
                "graph/missing-end",
                format!("A link pointed at {id}, which is not in the map, so it was not saved."),
                refused,
            ),
            GraphError::BadSpan => Entry::new(
                "graph/bad-span",
                "A quoted source had no text or its place in the document was wrong.",
                refused,
            ),
            GraphError::NoSuchNode(id) => Entry::new(
                "graph/no-such-node",
                format!("Nothing called {id} is in this project's map."),
                "Search for it by name instead.",
            ),
            GraphError::EndsNotAllowed(kind, from, to) => Entry::new(
                "graph/ends-not-allowed",
                format!(
                    "{} {kind} link from {} {from} to {} {to} does not fit what that link joins, so it was not saved.",
                    article(kind, true),
                    article(from, false),
                    article(to, false)
                ),
                "Each link type joins only the kinds of thing it means: an amount to an AMOUNT, a date to a DATE.",
            ),
            GraphError::SameAsAcrossKinds(a, b) => Entry::new(
                "graph/same-as-across-kinds",
                format!("A {a} and a {b} were said to be the same, so the link was not saved."),
                "Things of different kinds are never joined.",
            ),
            GraphError::IdentityUndone(why) => Entry::new(
                "graph/identity-undone",
                format!("These two were said to be the same, but that was undone before ({why})."),
                "The link was not saved again. Join them yourself if they are the same after all.",
            ),
            GraphError::NotAcrossProjects => Entry::new(
                "graph/not-across-projects",
                "These two are in the same project, so nothing across projects joins or parts them.",
                "Two things in one project are joined or parted in that project's own map.",
            ),
            GraphError::NoSuchCategory(name) => Entry::new(
                "graph/no-such-category",
                format!("This project has no category called {name}."),
                "List the project's categories to see their names.",
            ),
            GraphError::CategoryState(name, why) => Entry::new(
                "graph/category-state",
                format!("The category {name} was left as it is: {why}."),
                "List the project's categories to see where each stands.",
            ),
            GraphError::CategoriesMoved => Entry::new(
                "graph/categories-moved",
                "The project's categories changed while links were being sorted into them, so the rest were left as they were.",
                "Map the folder again: what is left is sorted under the categories as they now stand.",
            ),
            GraphError::NoSuchLink(link) => Entry::new(
                "graph/no-such-link",
                format!("The link {link} is not in this project's map."),
                refused,
            ),
            GraphError::Store(e) => e.entry(),
        }
    }
}

pub type Result<T> = std::result::Result<T, GraphError>;

/// A name as ids compare it: lower case, letters and digits only, single spaces.
pub fn normalise(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.trim_end().to_string()
}

/// A name as aliases compare it: normalised, without a leading "the", "a" or "an", so "the Director"
/// and "Director" meet.
pub fn name_key(name: &str) -> String {
    let n = normalise(name);
    for article in ["the ", "a ", "an "] {
        if let Some(rest) = n.strip_prefix(article)
            && !rest.is_empty()
        {
            return rest.to_string();
        }
    }
    n
}

/// A node's id: its type and its normalised name, such as `PERSON:jane doe`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(String);

impl NodeId {
    pub fn of(kind: &str, name: &str) -> Self {
        Self(format!("{kind}:{}", normalise(name)))
    }
    /// An id read back from a row, a handle book or a tool argument.
    pub fn from_stored(id: impl Into<String>) -> Self {
        Self(id.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for NodeId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why an edge holds. It cannot be built empty or blank.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason(String);

/// The reason recorded when none was given (the core's `NO_REASON`): never invented.
pub const NO_REASON: &str = "no reason given";

impl Reason {
    pub fn new(text: impl Into<String>) -> Result<Self> {
        let text = text.into();
        if text.trim().is_empty() {
            Err(GraphError::EmptyReason)
        } else {
            Ok(Self(text))
        }
    }
    /// The reason given, trimmed, or [`NO_REASON`] when it is blank.
    pub fn or_none(text: &str) -> Self {
        match text.trim() {
            "" => Self(NO_REASON.to_string()),
            t => Self(t.to_string()),
        }
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
    /// The reason as a person is shown it (S378): without the tail a link written by decision keeps
    /// of the model that classified it, which says how the link was made, not why it holds.
    pub fn shown(&self) -> &str {
        match self.0.split_once(CLASSIFIED_BY) {
            Some((words, _)) => words,
            None => &self.0,
        }
    }
}

/// Where a link written by decision starts to say which model classified it (S376, S378).
pub(crate) const CLASSIFIED_BY: &str = "; classified as ";

impl TryFrom<&str> for Reason {
    type Error = GraphError;
    fn try_from(s: &str) -> Result<Self> {
        Reason::new(s)
    }
}

impl TryFrom<String> for Reason {
    type Error = GraphError;
    fn try_from(s: String) -> Result<Self> {
        Reason::new(s)
    }
}

/// A verbatim span of a document, before it is stored. Offsets count characters in the parsed text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvidence {
    pub doc_id: String,
    pub start: usize,
    pub end: usize,
    pub snippet: String,
}

impl NewEvidence {
    /// The content-addressed id this span is stored under: the same span always gets the same id.
    pub fn id(&self) -> String {
        let mut h = Sha256::new();
        h.update(self.doc_id.as_bytes());
        h.update([0]);
        h.update(self.start.to_string().as_bytes());
        h.update([0]);
        h.update(self.end.to_string().as_bytes());
        h.update([0]);
        h.update(self.snippet.as_bytes());
        format!("ev_{}", &hex::encode(h.finalize())[..16])
    }
}

/// A stored evidence span. A citation opens the document at `start..end`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub id: String,
    pub doc_id: String,
    pub start: usize,
    pub end: usize,
    pub snippet: String,
}

/// A node to add. Its id comes from its type and normalised name ([`NewNode::id`]).
#[derive(Debug, Clone, PartialEq)]
pub struct NewNode {
    pub kind: String,
    pub name: String,
    /// When an event happened, at its own precision (`2026`, `2026-03`, `2026-03-14`).
    pub occurred_at: Option<String>,
    pub props: serde_json::Map<String, serde_json::Value>,
    pub evidence: Vec<NewEvidence>,
    /// `occurred_at` is the document's own date, not one the quote states.
    pub date_inferred: bool,
    /// Other names the source uses for the same thing ("the Director", "H. Okafor").
    pub aliases: Vec<String>,
}

impl NewNode {
    pub fn new(kind: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            name: name.into(),
            occurred_at: None,
            props: serde_json::Map::new(),
            evidence: Vec::new(),
            date_inferred: false,
            aliases: Vec::new(),
        }
    }
    /// The date of the document it came from, marked as inferred: a date the source states wins over it.
    pub fn date_from_document(mut self, when: impl Into<String>) -> Self {
        self.occurred_at = Some(when.into());
        self.date_inferred = true;
        self
    }
    pub fn with_alias(mut self, alias: impl Into<String>) -> Self {
        self.aliases.push(alias.into());
        self
    }
    pub fn occurred_at(mut self, when: impl Into<String>) -> Self {
        self.occurred_at = Some(when.into());
        self
    }
    pub fn with_evidence(mut self, ev: NewEvidence) -> Self {
        self.evidence.push(ev);
        self
    }
    pub fn id(&self) -> NodeId {
        NodeId::of(&self.kind, &self.name)
    }
}

/// An edge to add: every edge has a reason; a non-deterministic one cites evidence.
#[derive(Debug, Clone, PartialEq)]
pub struct NewEdge {
    pub from: NodeId,
    pub kind: String,
    pub to: NodeId,
    pub reason: Reason,
    pub deterministic: bool,
    pub evidence: Vec<NewEvidence>,
}

/// A stored node.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: NodeId,
    pub kind: String,
    pub apex: String,
    pub name: String,
    pub occurred_at: Option<String>,
    pub props: serde_json::Value,
    /// `occurred_at` is the document's date, not one the source states for the event.
    pub date_inferred: bool,
}

/// A link found by the words of a question (S378): its two ends, its kind and the first quote it
/// was written from.
#[derive(Debug, Clone, PartialEq)]
pub struct WordedLink {
    pub from: Node,
    pub kind: String,
    pub to: Node,
    pub quote: Option<String>,
}

/// A stored edge.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub from: NodeId,
    pub kind: String,
    pub to: NodeId,
    pub reason: Reason,
    pub deterministic: bool,
    pub evidence_ids: Vec<String>,
}

/// What a walk found, and whether it stopped at its budget before covering everything.
#[derive(Debug, Clone, PartialEq)]
pub struct Walked<T> {
    pub items: Vec<T>,
    pub stopped_at_budget: bool,
}

/// Which way an edge points from the node a neighbourhood was asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Out,
    In,
}

/// One edge touching a node, and the node at its other end.
#[derive(Debug, Clone, PartialEq)]
pub struct Neighbour {
    pub direction: Direction,
    pub edge: Edge,
    pub node: Node,
}

/// One way A led to B: the edges in order.
#[derive(Debug, Clone, PartialEq)]
pub struct CausalPath {
    pub edges: Vec<Edge>,
}

/// Which slice of time a timeline covers. Dates compare as text, so `2026-03` sorts before `2026-03-14`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimelineQuery {
    pub around: Option<NodeId>,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// Whose evidence to fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvidenceOf {
    Ids(Vec<String>),
    Edge {
        from: NodeId,
        kind: String,
        to: NodeId,
    },
    Node(NodeId),
    /// The evidence lying wholly inside one stretch of a document's text (S364).
    Passage {
        doc_id: String,
        start: usize,
        end: usize,
    },
}

/// Whether an edge was new or merged into one already there (its evidence joined).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Added {
    New,
    Merged,
}

/// The nodes and edges whose evidence cites one document, for its source page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocumentFacts {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// Counts for the Wiki's index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphStats {
    pub nodes: i64,
    pub edges: i64,
    pub evidence: i64,
}

/// A project's causal graph, over its store.
pub struct Graph<'s> {
    store: &'s ProjectStore,
    ontology: Ontology,
    /// The extraction part what is added comes from, recorded with each link to evidence (S137).
    part: Option<String>,
    /// The version of the rule that joins the same events, kept by judge with each pair (S142, S396).
    rule: Option<events::JoiningRule>,
}

/// What retracting a document's stale readings took back (S137).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Retracted {
    /// Links of things and links to evidence no current reading wrote.
    pub evidence_links: usize,
    /// Links left with no evidence, taken out.
    pub edges: usize,
    /// Things left with no evidence, taken out with their links and other names.
    pub nodes: usize,
}

impl Retracted {
    pub fn absorb(&mut self, other: Retracted) {
        self.evidence_links += other.evidence_links;
        self.edges += other.edges;
        self.nodes += other.nodes;
    }
}

const NODE_COLS: &str = "n.id, n.type, n.apex, n.name, n.occurred_at, n.props, n.date_inferred";
const EDGE_COLS: &str = "e.from_id, e.type, e.to_id, e.reason, e.deterministic, e.evidence_ids";
const EV_COLS: &str = "ev.id, ev.doc_id, ev.start_char, ev.end_char, ev.snippet";

/// Whether the judging of same events holds the `SAME_AS` link between the two (S374).
fn judged_join(tx: &Tx<'_>, from: &str, to: &str) -> Result<bool> {
    Ok(!tx
        .rows(
            "SELECT 1 FROM graph_identity_judged
             WHERE joined = 1 AND ((a = ?1 AND b = ?2) OR (a = ?2 AND b = ?1))",
            &[from.into(), to.into()],
        )?
        .is_empty())
}

/// Whether a quote is still cited by a thing, or by a link that is not itself a join made by
/// judgement: two such joins never hold a quote up between them.
fn cited_beside_joins(tx: &Tx<'_>, evidence_id: &str) -> Result<bool> {
    Ok(!tx
        .rows(
            "SELECT 1 FROM graph_node_evidence WHERE evidence_id = ?1
             UNION ALL
             SELECT 1 FROM graph_edge e, json_each(e.evidence_ids) q
             WHERE q.value = ?1
               AND NOT (e.type = 'SAME_AS' AND EXISTS (SELECT 1 FROM graph_identity_judged j
                   WHERE j.joined = 1 AND ((j.a = e.from_id AND j.b = e.to_id)
                       OR (j.a = e.to_id AND j.b = e.from_id))))
             LIMIT 1",
            &[evidence_id.into()],
        )?
        .is_empty())
}

/// Marks a join to be judged again, as one made under another version of the rule is (S142): what
/// it rested on has changed. It stands until that answer comes.
fn judge_join_again(tx: &Tx<'_>, from: &str, to: &str) -> Result<()> {
    tx.exec(
        "UPDATE graph_identity_judged SET rule = NULL
         WHERE joined = 1 AND ((a = ?1 AND b = ?2) OR (a = ?2 AND b = ?1))",
        &[from.into(), to.into()],
    )?;
    Ok(())
}

/// Forgets the judgement behind a join whose link is gone, so its pair is put to the judge afresh:
/// a pair the person parted stays parted by its own record.
pub(crate) fn forget_joins_that_are_gone(tx: &Tx<'_>) -> Result<()> {
    tx.exec(
        "DELETE FROM graph_identity_judged
         WHERE joined = 1 AND NOT EXISTS (SELECT 1 FROM graph_edge e WHERE e.type = 'SAME_AS'
             AND ((e.from_id = graph_identity_judged.a AND e.to_id = graph_identity_judged.b)
               OR (e.from_id = graph_identity_judged.b AND e.to_id = graph_identity_judged.a)))",
        &[],
    )?;
    Ok(())
}

impl<'s> Graph<'s> {
    /// The graph over a project's store, with the base ontology. Runs the graph's migrations.
    pub fn new(store: &'s ProjectStore) -> Result<Self> {
        Self::with_ontology(store, Ontology::base())
    }

    /// The graph with a compiled ontology (the base and the project's overlays).
    pub fn with_ontology(store: &'s ProjectStore, ontology: Ontology) -> Result<Self> {
        store.migrate(MIGRATIONS)?;
        Ok(Self {
            store,
            ontology,
            part: None,
            rule: None,
        })
    }

    /// The same graph, recording `part` as the source of everything it adds (S137).
    pub fn for_part(&self, part: impl Into<String>) -> Graph<'s> {
        Graph {
            store: self.store,
            ontology: self.ontology.clone(),
            part: Some(part.into()),
            rule: self.rule.clone(),
        }
    }

    /// The same graph, joining the same events under `rule`: the version of the joining rule in force
    /// (see [`joining_rule`]), kept with every pair it judges. A pair judged under another version, or
    /// before versions were kept, is judged again (S142).
    pub fn under_rule(&self, rule: impl Into<events::JoiningRule>) -> Graph<'s> {
        Graph {
            store: self.store,
            ontology: self.ontology.clone(),
            part: self.part.clone(),
            rule: Some(rule.into()),
        }
    }

    /// Takes back what earlier readings of a document wrote and no current reading did (S137): each
    /// link of a thing or a link to evidence in `doc_id` whose recorded part is not in `current` (or
    /// that has none, written before parts were recorded). A link left with no evidence goes, as does
    /// a thing left with none, with its links and other names, and evidence nothing cites. With
    /// `current` empty, everything the document's text holds up goes: for a document no longer there.
    ///
    /// A join the judging of same events made (S374) records no part of a reading: it rests on its two
    /// events' quotes. Each of its quotes stands while something else in the map still cites it, so a
    /// map of an unchanged folder takes no join back. One that loses a quote is judged again, standing
    /// until then on what is left; one left with none goes, and its pair is judged afresh.
    pub fn retract_stale(&self, doc_id: &str, current: &[String]) -> Result<Retracted> {
        let mut out = Retracted::default();
        self.store.db().tx(|tx| -> Result<()> {
            let kept = |kind: &str, item: &str, ev: &str| -> Result<bool> {
                for part in current {
                    if !tx
                        .rows(
                            "SELECT 1 FROM graph_link_part WHERE kind = ? AND item = ? AND evidence_id = ? AND part = ?",
                            &[kind.into(), item.into(), ev.into(), part.as_str().into()],
                        )?
                        .is_empty()
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
            // Things' links to this document's evidence.
            let links = tx.rows(
                "SELECT ne.node_id, ne.evidence_id FROM graph_node_evidence ne
                 JOIN evidence ev ON ev.id = ne.evidence_id WHERE ev.doc_id = ?",
                &[doc_id.into()],
            )?;
            let mut touched: BTreeSet<String> = BTreeSet::new();
            for r in &links {
                let (node, ev) = (r.text(0)?.to_string(), r.text(1)?.to_string());
                if !kept("node", &node, &ev)? {
                    tx.exec(
                        "DELETE FROM graph_node_evidence WHERE node_id = ? AND evidence_id = ?",
                        &[node.as_str().into(), ev.as_str().into()],
                    )?;
                    out.evidence_links += 1;
                    touched.insert(node);
                }
            }
            // Links' evidence in this document.
            let doc_ev: BTreeSet<String> = tx
                .rows("SELECT id FROM evidence WHERE doc_id = ?", &[doc_id.into()])?
                .iter()
                .map(|r| r.text(0).map(str::to_string))
                .collect::<std::result::Result<_, _>>()?;
            // Joins made by judgement wait until everything else is settled.
            let mut joins: Vec<(String, String, Vec<String>)> = Vec::new();
            for r in &tx.rows(
                "SELECT from_id, type, to_id, deterministic, evidence_ids FROM graph_edge",
                &[],
            )? {
                let (from, kind, to) = (r.text(0)?, r.text(1)?, r.text(2)?);
                let deterministic = r.int(3)? == 1;
                let ids = parse_ids(r.text(4)?);
                if kind == "SAME_AS" && judged_join(tx, from, to)? {
                    joins.push((from.to_string(), to.to_string(), ids));
                    continue;
                }
                let item = format!("{from}|{kind}|{to}");
                let mut left = BTreeSet::new();
                let mut dropped = 0;
                for id in ids {
                    if doc_ev.contains(&id) && !kept("edge", &item, &id)? {
                        dropped += 1;
                    } else {
                        left.insert(id);
                    }
                }
                if dropped == 0 {
                    continue;
                }
                out.evidence_links += dropped;
                let key = [Val::from(from), Val::from(kind), Val::from(to)];
                if left.is_empty() && !deterministic {
                    tx.exec(
                        "DELETE FROM graph_edge WHERE from_id = ? AND type = ? AND to_id = ?",
                        &key,
                    )?;
                    out.edges += 1;
                } else {
                    tx.exec(
                        "UPDATE graph_edge SET evidence_ids = ? WHERE from_id = ? AND type = ? AND to_id = ?",
                        &[ids_json(&left).into(), key[0].clone(), key[1].clone(), key[2].clone()],
                    )?;
                }
            }
            // Things this took the last evidence from.
            for node in touched {
                let left = tx.rows(
                    "SELECT 1 FROM graph_node_evidence WHERE node_id = ? LIMIT 1",
                    &[node.as_str().into()],
                )?;
                if !left.is_empty() {
                    continue;
                }
                let gone = tx.rows(
                    "SELECT count(*) FROM graph_edge WHERE from_id = ?1 OR to_id = ?1",
                    &[node.as_str().into()],
                )?;
                out.edges += usize::try_from(gone.first().map_or(Ok(0), |r| r.int(0))?).unwrap_or(0);
                tx.exec(
                    "DELETE FROM graph_edge WHERE from_id = ?1 OR to_id = ?1",
                    &[node.as_str().into()],
                )?;
                tx.exec("DELETE FROM graph_alias WHERE node_id = ?", &[node.as_str().into()])?;
                tx.exec("DELETE FROM graph_node WHERE id = ?", &[node.as_str().into()])?;
                out.nodes += 1;
            }
            // Joins made by judgement: a quote stands while anything else still cites it.
            for (from, to, ids) in joins {
                let ends: [Val; 2] = [from.as_str().into(), to.as_str().into()];
                let stands = tx.rows(
                    "SELECT 1 FROM graph_edge WHERE type = 'SAME_AS' AND from_id = ? AND to_id = ?",
                    &ends,
                )?;
                if stands.is_empty() {
                    // Gone with an event that lost its last evidence, and counted there.
                    continue;
                }
                let mut left = BTreeSet::new();
                let mut dropped = 0;
                for id in ids {
                    if doc_ev.contains(&id) && !cited_beside_joins(tx, &id)? {
                        dropped += 1;
                    } else {
                        left.insert(id);
                    }
                }
                if dropped == 0 {
                    continue;
                }
                out.evidence_links += dropped;
                if left.is_empty() {
                    tx.exec(
                        "DELETE FROM graph_edge WHERE type = 'SAME_AS' AND from_id = ? AND to_id = ?",
                        &ends,
                    )?;
                    out.edges += 1;
                } else {
                    tx.exec(
                        "UPDATE graph_edge SET evidence_ids = ? WHERE type = 'SAME_AS' AND from_id = ? AND to_id = ?",
                        &[ids_json(&left).into(), ends[0].clone(), ends[1].clone()],
                    )?;
                    judge_join_again(tx, &from, &to)?;
                }
            }
            forget_joins_that_are_gone(tx)?;
            // Records of parts no longer current, and evidence nothing cites.
            let placeholders = vec!["?"; current.len()].join(", ");
            let mut args: Vec<Val> = vec![doc_id.into()];
            args.extend(current.iter().map(|p| Val::from(p.as_str())));
            let not_current = if current.is_empty() {
                String::new()
            } else {
                format!(" AND part NOT IN ({placeholders})")
            };
            tx.exec(
                &format!("DELETE FROM graph_link_part WHERE doc_id = ?{not_current}"),
                &args,
            )?;
            tx.exec(
                "DELETE FROM evidence WHERE doc_id = ?
                   AND NOT EXISTS (SELECT 1 FROM graph_node_evidence ne WHERE ne.evidence_id = evidence.id)
                   AND NOT EXISTS (SELECT 1 FROM graph_edge e, json_each(e.evidence_ids) j
                                   WHERE j.value = evidence.id)",
                &[doc_id.into()],
            )?;
            Ok(())
        })?;
        Ok(out)
    }

    /// Takes a document out of the graph's evidence (S174), as when it becomes the person's Working Document:
    /// each thing and link loses the document's evidence; a link left with none, and not one the rules made,
    /// goes; a thing left with no evidence and no link goes, with its other names. Nothing else changes.
    pub fn retract_document(&self, doc_id: &str) -> Result<Retracted> {
        let mut out = Retracted::default();
        self.store.db().tx(|tx| -> Result<()> {
            let doc_ev: BTreeSet<String> = tx
                .rows("SELECT id FROM evidence WHERE doc_id = ?", &[doc_id.into()])?
                .iter()
                .map(|r| r.text(0).map(str::to_string))
                .collect::<std::result::Result<_, _>>()?;
            if doc_ev.is_empty() {
                return Ok(());
            }
            let mut touched: BTreeSet<String> = BTreeSet::new();
            for r in &tx.rows(
                "SELECT ne.node_id FROM graph_node_evidence ne
                 JOIN evidence ev ON ev.id = ne.evidence_id WHERE ev.doc_id = ?",
                &[doc_id.into()],
            )? {
                touched.insert(r.text(0)?.to_string());
                out.evidence_links += 1;
            }
            tx.exec(
                "DELETE FROM graph_node_evidence WHERE evidence_id IN (SELECT id FROM evidence WHERE doc_id = ?)",
                &[doc_id.into()],
            )?;
            for r in &tx.rows(
                "SELECT from_id, type, to_id, deterministic, evidence_ids FROM graph_edge",
                &[],
            )? {
                let (from, kind, to) = (r.text(0)?, r.text(1)?, r.text(2)?);
                let deterministic = r.int(3)? == 1;
                let ids = parse_ids(r.text(4)?);
                let left: BTreeSet<String> = ids.iter().filter(|id| !doc_ev.contains(*id)).cloned().collect();
                let dropped = ids.len() - left.len();
                if dropped == 0 {
                    continue;
                }
                out.evidence_links += dropped;
                let key = [Val::from(from), Val::from(kind), Val::from(to)];
                if left.is_empty() && !deterministic {
                    tx.exec(
                        "DELETE FROM graph_edge WHERE from_id = ? AND type = ? AND to_id = ?",
                        &key,
                    )?;
                    out.edges += 1;
                    touched.insert(from.to_string());
                    touched.insert(to.to_string());
                } else {
                    tx.exec(
                        "UPDATE graph_edge SET evidence_ids = ? WHERE from_id = ? AND type = ? AND to_id = ?",
                        &[ids_json(&left).into(), key[0].clone(), key[1].clone(), key[2].clone()],
                    )?;
                    if kind == "SAME_AS" {
                        judge_join_again(tx, from, to)?;
                    }
                }
            }
            // A thing with no evidence and no link left is no longer held up by anything.
            for node in touched {
                let held = tx.rows(
                    "SELECT 1 FROM graph_node_evidence WHERE node_id = ?1
                     UNION ALL SELECT 1 FROM graph_edge WHERE from_id = ?1 OR to_id = ?1 LIMIT 1",
                    &[node.as_str().into()],
                )?;
                if !held.is_empty() {
                    continue;
                }
                tx.exec("DELETE FROM graph_alias WHERE node_id = ?", &[node.as_str().into()])?;
                tx.exec("DELETE FROM graph_node WHERE id = ?", &[node.as_str().into()])?;
                out.nodes += 1;
            }
            forget_joins_that_are_gone(tx)?;
            tx.exec("DELETE FROM graph_link_part WHERE doc_id = ?", &[doc_id.into()])?;
            tx.exec("DELETE FROM evidence WHERE doc_id = ?", &[doc_id.into()])?;
            Ok(())
        })?;
        Ok(out)
    }

    pub fn ontology(&self) -> &Ontology {
        &self.ontology
    }

    /// Adds a node, or marks an existing one seen again and joins the new evidence to it.
    pub fn add_node(&self, node: NewNode) -> Result<NodeId> {
        self.store.db().tx(|tx| self.add_node_in(tx, &node))
    }

    /// [`Graph::add_node`] inside a transaction the caller holds, so a thing that is there only for
    /// its link is written with it or not at all (S426).
    pub(crate) fn add_node_in(&self, tx: &Tx<'_>, node: &NewNode) -> Result<NodeId> {
        let norm = normalise(&node.name);
        if norm.is_empty() {
            return Err(GraphError::EmptyName);
        }
        let apex = self
            .ontology
            .apex(&node.kind)
            .ok_or_else(|| GraphError::TypeNotAllowed(node.kind.clone()))?
            .to_string();
        let id = node.id();
        let props = serde_json::Value::Object(node.props.clone()).to_string();
        tx.exec(
            "INSERT INTO graph_node (id, type, apex, name, norm_name, occurred_at, props, date_inferred)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (id) DO UPDATE SET last_seen = datetime('now'),
                 occurred_at = CASE WHEN graph_node.occurred_at IS NULL
                     OR (graph_node.date_inferred = 1 AND excluded.occurred_at IS NOT NULL
                         AND excluded.date_inferred = 0)
                     THEN excluded.occurred_at ELSE graph_node.occurred_at END,
                 date_inferred = CASE WHEN graph_node.occurred_at IS NULL
                     OR (graph_node.date_inferred = 1 AND excluded.occurred_at IS NOT NULL
                         AND excluded.date_inferred = 0)
                     THEN excluded.date_inferred ELSE graph_node.date_inferred END",
            &[
                id.as_str().into(),
                node.kind.as_str().into(),
                apex.into(),
                node.name.trim().into(),
                norm.as_str().into(),
                node.occurred_at.clone().into(),
                props.into(),
                (node.date_inferred && node.occurred_at.is_some()).into(),
            ],
        )?;
        for alias in &node.aliases {
            let a = name_key(alias);
            if !a.is_empty() && a != name_key(&node.name) {
                tx.exec(
                    "INSERT OR IGNORE INTO graph_alias (node_id, alias, norm_alias) VALUES (?, ?, ?)",
                    &[id.as_str().into(), alias.trim().into(), a.into()],
                )?;
            }
        }
        for ev in &node.evidence {
            let ev_id = put_evidence(tx, ev)?;
            tx.exec(
                "INSERT OR IGNORE INTO graph_node_evidence (node_id, evidence_id) VALUES (?, ?)",
                &[id.as_str().into(), ev_id.as_str().into()],
            )?;
            if let Some(part) = &self.part {
                tx.exec(
                    "INSERT OR IGNORE INTO graph_link_part (kind, item, evidence_id, doc_id, part)
                     VALUES ('node', ?, ?, ?, ?)",
                    &[
                        id.as_str().into(),
                        ev_id.into(),
                        ev.doc_id.as_str().into(),
                        part.as_str().into(),
                    ],
                )?;
            }
        }
        Ok(id)
    }

    /// Adds an edge. One already there between the same ends with the same type keeps its first reason
    /// and gains the new evidence.
    pub fn add_edge(&self, edge: NewEdge) -> Result<Added> {
        self.store.db().tx(|tx| self.add_edge_in(tx, &edge))
    }

    /// [`Graph::add_edge`] inside a transaction the caller holds, so a link and what is kept beside
    /// it are written whole or not at all (S368).
    pub(crate) fn add_edge_in(&self, tx: &Tx<'_>, edge: &NewEdge) -> Result<Added> {
        if !self.ontology.allows_edge(&edge.kind) {
            return Err(GraphError::TypeNotAllowed(edge.kind.clone()));
        }
        if edge.from == edge.to {
            return Err(GraphError::SelfLoop);
        }
        if !edge.deterministic && edge.evidence.is_empty() {
            return Err(GraphError::NoEvidence);
        }
        {
            let mut kinds = Vec::new();
            for end in [&edge.from, &edge.to] {
                match tx
                    .rows(
                        "SELECT type FROM graph_node WHERE id = ?",
                        &[end.as_str().into()],
                    )?
                    .first()
                {
                    Some(r) => kinds.push(r.text(0)?.to_string()),
                    None => return Err(GraphError::MissingEnd(end.to_string())),
                }
            }
            if !self.ontology.allows_ends(&edge.kind, &kinds[0], &kinds[1]) {
                return Err(GraphError::EndsNotAllowed(
                    edge.kind.clone(),
                    kinds[0].clone(),
                    kinds[1].clone(),
                ));
            }
            if edge.kind == "SAME_AS" {
                if kinds[0] != kinds[1] {
                    return Err(GraphError::SameAsAcrossKinds(
                        kinds[0].clone(),
                        kinds[1].clone(),
                    ));
                }
                if let Some(why) = identity::undone_reason(tx, &edge.from, &edge.to)? {
                    return Err(GraphError::IdentityUndone(why));
                }
            }
            let mut ids = BTreeSet::new();
            let item = format!("{}|{}|{}", edge.from.as_str(), edge.kind, edge.to.as_str());
            for ev in &edge.evidence {
                let ev_id = put_evidence(tx, ev)?;
                if let Some(part) = &self.part {
                    tx.exec(
                        "INSERT OR IGNORE INTO graph_link_part (kind, item, evidence_id, doc_id, part)
                         VALUES ('edge', ?, ?, ?, ?)",
                        &[
                            item.as_str().into(),
                            ev_id.as_str().into(),
                            ev.doc_id.as_str().into(),
                            part.as_str().into(),
                        ],
                    )?;
                }
                ids.insert(ev_id);
            }
            let key = [
                Val::from(edge.from.as_str()),
                Val::from(edge.kind.as_str()),
                Val::from(edge.to.as_str()),
            ];
            let existing = tx.rows(
                "SELECT evidence_ids FROM graph_edge WHERE from_id = ? AND type = ? AND to_id = ?",
                &key,
            )?;
            if let Some(row) = existing.first() {
                ids.extend(parse_ids(row.text(0)?));
                tx.exec(
                    "UPDATE graph_edge SET evidence_ids = ? WHERE from_id = ? AND type = ? AND to_id = ?",
                    &[ids_json(&ids).into(), key[0].clone(), key[1].clone(), key[2].clone()],
                )?;
                return Ok(Added::Merged);
            }
            tx.exec(
                "INSERT INTO graph_edge (from_id, type, to_id, reason, deterministic, evidence_ids)
                 VALUES (?, ?, ?, ?, ?, ?)",
                &[
                    key[0].clone(),
                    key[1].clone(),
                    key[2].clone(),
                    edge.reason.as_str().into(),
                    edge.deterministic.into(),
                    ids_json(&ids).into(),
                ],
            )?;
            Ok(Added::New)
        }
    }

    /// One node by id.
    pub fn node(&self, id: &NodeId) -> Result<Option<Node>> {
        let rows = self.store.db().rows(
            &format!("SELECT {NODE_COLS} FROM graph_node n WHERE n.id = ?"),
            &[id.as_str().into()],
        )?;
        rows.first().map(node_from).transpose()
    }

    /// One edge by its ends and type.
    pub fn edge(&self, from: &NodeId, kind: &str, to: &NodeId) -> Result<Option<Edge>> {
        let rows = self.store.db().rows(
            &format!(
                "SELECT {EDGE_COLS} FROM graph_edge e WHERE e.from_id = ? AND e.type = ? AND e.to_id = ?"
            ),
            &[from.as_str().into(), kind.into(), to.as_str().into()],
        )?;
        rows.first().map(|r| edge_from(r, 0)).transpose()
    }

    /// Which nodes a name means: every top-ranked candidate (exact, then starts with, then contains),
    /// never just the first. A recorded alias counts as a name, and each candidate is given as the node
    /// that stands for its identity (so "Ms Okafor" resolves to Helen Okafor).
    pub fn resolve(&self, name: &str, budget: usize) -> Result<Walked<Node>> {
        let norm = normalise(name);
        if norm.is_empty() {
            return Ok(Walked {
                items: Vec::new(),
                stopped_at_budget: false,
            });
        }
        self.store.db().read_tx(|tx| {
            let rows = tx.rows(
                &format!(
                    "SELECT {NODE_COLS},
                        CASE WHEN n.id = ?4 OR n.norm_name = ?1
                                  OR n.id IN (SELECT node_id FROM graph_alias WHERE norm_alias = ?5) THEN 0
                             WHEN n.norm_name LIKE ?2 THEN 1 ELSE 2 END AS rank
                     FROM graph_node n
                     WHERE n.id = ?4 OR n.norm_name LIKE ?3
                        OR n.id IN (SELECT node_id FROM graph_alias WHERE norm_alias = ?5)
                     ORDER BY rank, n.id"
                ),
                &[
                    norm.as_str().into(),
                    format!("{norm}%").into(),
                    format!("%{norm}%").into(),
                    name.into(),
                    name_key(name).into(),
                ],
            )?;
            // No name holds the query whole: things whose names hold the most of its words (a long
            // name the planner made up, such as "display cases furnace failure" for "failure of the
            // furnace"), at least two when it has two or more.
            let rows = if rows.is_empty() {
                let words: Vec<String> = norm
                    .split(' ')
                    .filter(|w| w.chars().count() >= 3 && !STOP_WORDS.contains(w))
                    .map(str::to_string)
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                if words.is_empty() {
                    rows
                } else {
                    let score: Vec<String> = (0..words.len())
                        .map(|i| {
                            format!("(CASE WHEN ' ' || n.norm_name || ' ' LIKE ?{} THEN 1 ELSE 0 END)", i + 2)
                        })
                        .collect();
                    let need = if words.len() >= 2 { 2 } else { 1 };
                    let mut args: Vec<Val> = vec![Val::Int(need)];
                    args.extend(words.iter().map(|w| Val::from(format!("% {w} %"))));
                    tx.rows(
                        &format!(
                            "SELECT * FROM (SELECT {NODE_COLS}, -({sum}) AS rank FROM graph_node n)
                             WHERE -rank >= ?1 ORDER BY rank, id",
                            sum = score.join(" + ")
                        ),
                        &args,
                    )?
                }
            } else {
                rows
            };
            let best = match rows.first() {
                Some(r) => r.int(7)?,
                None => -1,
            };
            let mut seen = BTreeSet::new();
            let mut top = Vec::new();
            for r in rows.iter().filter(|r| r.int(7).ok() == Some(best)) {
                let id = NodeId::from_stored(r.text(0)?);
                let canon = identity::canonical_in(tx, &identity::class_in(tx, &id)?)?;
                if seen.insert(canon.clone()) {
                    top.push(canon);
                }
            }
            let mut nodes = Vec::new();
            for id in &top {
                let r = tx.rows(
                    &format!("SELECT {NODE_COLS} FROM graph_node n WHERE n.id = ?"),
                    &[id.as_str().into()],
                )?;
                if let Some(r) = r.first() {
                    nodes.push(node_from(r));
                }
            }
            budgeted(nodes.len(), budget, nodes.into_iter())
        })
    }

    /// The things with evidence lying wholly inside one stretch of a document's text, each with its
    /// first span there, in the order they come (S366): what the parsers and a reading found in a
    /// passage. Only reads.
    pub fn mentions_in(
        &self,
        doc_id: &str,
        start: usize,
        end: usize,
    ) -> Result<Vec<(Node, usize, usize)>> {
        let rows = self.store.db().rows(
            &format!(
                "SELECT {NODE_COLS}, min(ev.start_char) AS s, min(ev.end_char) AS e
                 FROM graph_node_evidence ne
                 JOIN evidence ev ON ev.id = ne.evidence_id
                 JOIN graph_node n ON n.id = ne.node_id
                 WHERE ev.doc_id = ?1 AND ev.start_char >= ?2 AND ev.end_char <= ?3
                 GROUP BY n.id ORDER BY s, n.id"
            ),
            &[doc_id.into(), start.into(), end.into()],
        )?;
        let width = rows.first().map_or(0, |r| r.len());
        rows.iter()
            .map(|r| {
                Ok((
                    node_from(r)?,
                    usize::try_from(r.int(width - 2)?).unwrap_or(0),
                    usize::try_from(r.int(width - 1)?).unwrap_or(0),
                ))
            })
            .collect()
    }

    /// The links there are between two things, either way: each as its type and whether it runs
    /// from the first to the second. With `but_for`, a link held up only by parts that begin so is
    /// left out: what a step's own classifications wrote is not what it finds already there, so
    /// another passage may still bear it out or deny it. Only reads.
    pub fn links_between(
        &self,
        a: &NodeId,
        b: &NodeId,
        but_for: Option<&str>,
    ) -> Result<Vec<(String, bool)>> {
        const PART: &str = "SELECT 1 FROM graph_link_part p WHERE p.kind = 'edge'
            AND p.item = e.from_id || '|' || e.type || '|' || e.to_id
            AND substr(p.part, 1, length(?3))";
        self.store
            .db()
            .rows(
                &format!(
                    "SELECT e.type, e.from_id = ?1 FROM graph_edge e
                     WHERE ((e.from_id = ?1 AND e.to_id = ?2) OR (e.from_id = ?2 AND e.to_id = ?1))
                       AND (?3 IS NULL OR NOT EXISTS ({PART} = ?3) OR EXISTS ({PART} <> ?3))
                     ORDER BY e.type"
                ),
                &[a.as_str().into(), b.as_str().into(), but_for.into()],
            )?
            .iter()
            .map(|r| Ok((r.text(0)?.to_string(), r.bool(1)?)))
            .collect()
    }

    /// The links whose ends' names or first quote carry any of `words` (S378), each word matched in
    /// lower case anywhere in them, those carrying the most first, at most `limit`: how a question
    /// finds what the map holds of a thing it names only in other words ("postpone the opening" for
    /// "the spring exhibition", whose decision is quoted as "decided ... to postpone the opening").
    /// The links joining one thing under two names are not listed. Lower case holds outside ASCII
    /// (S388): SQLite's `lower()` folds only A to Z, so it reads the links holding a part of a word
    /// it cannot miss, and each is counted here. Only reads.
    pub fn links_carrying(&self, words: &[String], limit: usize) -> Result<Vec<WordedLink>> {
        if words.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        let keys: Vec<String> = words.iter().map(|w| ascii_safe(w)).collect();
        let ends = |a: &str| {
            format!(
                "{a}.id, {a}.type, {a}.apex, {a}.name, {a}.occurred_at, {a}.props, {a}.date_inferred"
            )
        };
        let mut found: Vec<(usize, WordedLink)> = self
            .store
            .db()
            .rows(
                &format!(
                    "SELECT {}, {}, e.type, ev.snippet
                     FROM graph_edge e
                     JOIN graph_node a ON a.id = e.from_id
                     JOIN graph_node b ON b.id = e.to_id
                     LEFT JOIN evidence ev ON ev.id = json_extract(e.evidence_ids, '$[0]')
                     WHERE e.type <> 'SAME_AS'
                       AND EXISTS (SELECT 1 FROM json_each(?1) w
                                   WHERE instr(lower(a.name || ' ' || b.name || ' '
                                                     || coalesce(ev.snippet, '')), w.value) > 0)",
                    ends("a"),
                    ends("b")
                ),
                &[serde_json::to_string(&keys)
                    .unwrap_or_else(|_| "[]".into())
                    .into()],
            )?
            .iter()
            .map(|r| {
                Ok(WordedLink {
                    from: node_from_at(r, 0)?,
                    to: node_from_at(r, 7)?,
                    kind: r.text(14)?.to_string(),
                    quote: r
                        .opt_text(15)?
                        .map(str::to_string)
                        .filter(|q| !q.trim().is_empty()),
                })
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .filter_map(|l| {
                let text = format!(
                    "{} {} {}",
                    l.from.name,
                    l.to.name,
                    l.quote.as_deref().unwrap_or("")
                )
                .to_lowercase();
                let hits = words.iter().filter(|w| text.contains(w.as_str())).count();
                (hits > 0).then_some((hits, l))
            })
            .collect();
        found.sort_by(|(h, x), (k, y)| {
            k.cmp(h)
                .then_with(|| x.from.id.as_str().cmp(y.from.id.as_str()))
                .then_with(|| x.kind.cmp(&y.kind))
                .then_with(|| x.to.id.as_str().cmp(y.to.id.as_str()))
        });
        found.truncate(limit);
        Ok(found.into_iter().map(|(_, l)| l).collect())
    }

    /// The things a text names (S171): each whose name, or another name recorded for it, appears in the text
    /// as whole words, of four letters or more, longest names first, at most `limit`. Only reads.
    pub fn named_in(&self, text: &str, limit: usize) -> Result<Vec<Node>> {
        self.named(text, 4, limit)
    }

    /// The things a text carries the name of (S102): each whose name, or another name recorded for it,
    /// appears in the text as whole words, however short the name, longest names first, at most `limit`.
    /// A thing's id is its type and its name as compared here, so a text carrying an id carries the name
    /// too. What a lint against a project's ids and labels asks. Only reads.
    pub fn carried_by(&self, text: &str, limit: usize) -> Result<Vec<Node>> {
        self.named(text, 1, limit)
    }

    fn named(&self, text: &str, least: i64, limit: usize) -> Result<Vec<Node>> {
        let padded = format!(" {} ", normalise(text));
        let rows = self.store.db().rows(
            &format!(
                "SELECT {NODE_COLS}, length(m.norm) AS l FROM (
                     SELECT id AS node_id, norm_name AS norm FROM graph_node
                     UNION SELECT node_id, norm_alias FROM graph_alias
                 ) m JOIN graph_node n ON n.id = m.node_id
                 WHERE length(m.norm) >= ?2 AND instr(?1, ' ' || m.norm || ' ') > 0
                 ORDER BY l DESC, n.id"
            ),
            &[padded.into(), least.into()],
        )?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for r in &rows {
            let node = node_from(r)?;
            if seen.insert(node.id.clone()) {
                out.push(node);
            }
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// What touches a node or anything the same as it, out and in, optionally only by the given edge
    /// types. The `SAME_AS` links inside its identity are not listed.
    pub fn neighbourhood(
        &self,
        id: &NodeId,
        edge_types: &[&str],
        budget: usize,
    ) -> Result<Walked<Neighbour>> {
        self.store.db().read_tx(|tx| {
            if tx
                .rows(
                    "SELECT 1 FROM graph_node WHERE id = ?",
                    &[id.as_str().into()],
                )?
                .is_empty()
            {
                return Err(GraphError::NoSuchNode(id.to_string()));
            }
            let class = identity::class_in(tx, id)?;
            touching(tx, &class, edge_types, budget)
        })
    }

    /// How A led to B: every simple path along edges' direction, shortest first, up to `max_hops`. A node
    /// stands for its whole identity: its paths start from, pass through and end at any `SAME_AS` member.
    pub fn causal_paths(
        &self,
        from: &NodeId,
        to: &NodeId,
        max_hops: usize,
        budget: usize,
    ) -> Result<Walked<CausalPath>> {
        const MAX_EXPANSIONS: usize = 10_000;
        self.store.db().read_tx(|tx| {
            let mut out_edges: HashMap<NodeId, Vec<Edge>> = HashMap::new();
            let targets = identity::class_in(tx, to)?;
            let starts = identity::class_in(tx, from)?;
            let mut queue: VecDeque<(NodeId, Vec<Edge>)> = VecDeque::new();
            queue.push_back((from.clone(), Vec::new()));
            let mut found = Vec::new();
            let mut stopped = false;
            let mut expansions = 0;
            while let Some((at, path)) = queue.pop_front() {
                if path.len() >= max_hops {
                    continue;
                }
                expansions += 1;
                if expansions > MAX_EXPANSIONS {
                    stopped = true;
                    break;
                }
                if !out_edges.contains_key(&at) {
                    let class = identity::class_in(tx, &at)?;
                    let rows = tx.rows(
                        &format!(
                            "SELECT {EDGE_COLS} FROM graph_edge e
                             WHERE e.from_id IN (SELECT value FROM json_each(?)) AND e.type <> 'SAME_AS'
                             ORDER BY e.type, e.to_id, e.from_id"
                        ),
                        &[identity::class_json(&class)],
                    )?;
                    let edges = rows.iter().map(|r| edge_from(r, 0)).collect::<Result<Vec<_>>>()?;
                    out_edges.insert(at.clone(), edges);
                }
                for e in out_edges.get(&at).map(Vec::as_slice).unwrap_or_default() {
                    if starts.contains(&e.to) || path.iter().any(|p| p.from == e.to) {
                        continue;
                    }
                    let mut next = path.clone();
                    next.push(e.clone());
                    if targets.contains(&e.to) {
                        if found.len() == budget {
                            stopped = true;
                            break;
                        }
                        found.push(CausalPath { edges: next });
                    } else {
                        queue.push_back((e.to.clone(), next));
                    }
                }
                if stopped {
                    break;
                }
            }
            Ok(Walked {
                items: found,
                stopped_at_budget: stopped,
            })
        })
    }

    /// What happened, in date order: dated nodes around a node (its identity and their neighbours) or in a
    /// span. Each node says whether its date is the source's own or inferred from its document's date.
    pub fn timeline(&self, q: &TimelineQuery, budget: usize) -> Result<Walked<Node>> {
        self.store.db().read_tx(|tx| {
            let around = match &q.around {
                Some(n) => identity::class_json(&identity::class_in(tx, n)?),
                None => Val::Null,
            };
            let rows = tx.rows(
                &format!(
                    "SELECT {NODE_COLS} FROM graph_node n
                     WHERE n.occurred_at IS NOT NULL
                       AND (?1 IS NULL OR n.occurred_at >= ?1)
                       AND (?2 IS NULL OR n.occurred_at <= ?2)
                       AND (?3 IS NULL OR n.id IN (SELECT value FROM json_each(?3))
                            OR n.id IN (SELECT to_id FROM graph_edge
                                        WHERE from_id IN (SELECT value FROM json_each(?3)))
                            OR n.id IN (SELECT from_id FROM graph_edge
                                        WHERE to_id IN (SELECT value FROM json_each(?3))))
                     ORDER BY n.occurred_at, n.id"
                ),
                &[q.from.clone().into(), q.to.clone().into(), around],
            )?;
            budgeted(rows.len(), budget, rows.iter().map(node_from))
        })
    }

    /// The quoted spans behind evidence ids, an edge or a node, in document order.
    pub fn evidence(&self, of: &EvidenceOf) -> Result<Vec<Evidence>> {
        self.store.db().read_tx(|tx| {
            let rows = match of {
                EvidenceOf::Ids(ids) => tx.rows(
                    &format!(
                        "SELECT {EV_COLS} FROM evidence ev
                         WHERE ev.id IN (SELECT value FROM json_each(?))
                         ORDER BY ev.doc_id, ev.start_char, ev.id"
                    ),
                    &[serde_json::to_string(ids).unwrap_or_else(|_| "[]".into()).into()],
                )?,
                EvidenceOf::Edge { from, kind, to } => tx.rows(
                    &format!(
                        "SELECT {EV_COLS} FROM graph_edge e, json_each(e.evidence_ids) j
                         JOIN evidence ev ON ev.id = j.value
                         WHERE e.from_id = ? AND e.type = ? AND e.to_id = ?
                         ORDER BY ev.doc_id, ev.start_char, ev.id"
                    ),
                    &[from.as_str().into(), kind.as_str().into(), to.as_str().into()],
                )?,
                EvidenceOf::Node(id) => tx.rows(
                    &format!(
                        "SELECT {EV_COLS} FROM graph_node_evidence l JOIN evidence ev ON ev.id = l.evidence_id
                         WHERE l.node_id = ?
                         ORDER BY ev.doc_id, ev.start_char, ev.id"
                    ),
                    &[id.as_str().into()],
                )?,
                EvidenceOf::Passage { doc_id, start, end } => tx.rows(
                    &format!(
                        "SELECT {EV_COLS} FROM evidence ev
                         WHERE ev.doc_id = ? AND ev.start_char >= ? AND ev.end_char <= ?
                         ORDER BY ev.start_char, ev.end_char, ev.id"
                    ),
                    &[doc_id.as_str().into(), (*start).into(), (*end).into()],
                )?,
            };
            rows.iter().map(evidence_from).collect()
        })
    }

    /// The nodes and edges whose evidence cites `doc_id`, in id order, from one snapshot.
    pub fn cited_by_document(&self, doc_id: &str) -> Result<DocumentFacts> {
        self.store.db().read_tx(|tx| {
            let nodes = tx
                .rows(
                    &format!(
                        "SELECT DISTINCT {NODE_COLS} FROM graph_node n
                         JOIN graph_node_evidence l ON l.node_id = n.id
                         JOIN evidence ev ON ev.id = l.evidence_id
                         WHERE ev.doc_id = ? ORDER BY n.id"
                    ),
                    &[doc_id.into()],
                )?
                .iter()
                .map(node_from)
                .collect::<Result<Vec<_>>>()?;
            let edges = tx
                .rows(
                    &format!(
                        "SELECT DISTINCT {EDGE_COLS} FROM graph_edge e, json_each(e.evidence_ids) j
                         JOIN evidence ev ON ev.id = j.value
                         WHERE ev.doc_id = ? ORDER BY e.from_id, e.type, e.to_id"
                    ),
                    &[doc_id.into()],
                )?
                .iter()
                .map(|r| edge_from(r, 0))
                .collect::<Result<Vec<_>>>()?;
            Ok(DocumentFacts { nodes, edges })
        })
    }

    /// What every document's evidence cites, by document, from one snapshot (S327): for each document
    /// exactly what [`Graph::cited_by_document`] gives it, in the same order, read in one pass over
    /// the map instead of one for each document. A document that cites nothing has no entry.
    pub fn cited_by_every_document(&self) -> Result<HashMap<String, DocumentFacts>> {
        self.store.db().tx(|tx| {
            let mut all: HashMap<String, DocumentFacts> = HashMap::new();
            for r in tx.rows(
                &format!(
                    "SELECT DISTINCT ev.doc_id, {NODE_COLS} FROM graph_node n
                     JOIN graph_node_evidence l ON l.node_id = n.id
                     JOIN evidence ev ON ev.id = l.evidence_id
                     ORDER BY ev.doc_id, n.id"
                ),
                &[],
            )? {
                all.entry(r.text(0)?.to_string())
                    .or_default()
                    .nodes
                    .push(node_from_at(&r, 1)?);
            }
            for r in tx.rows(
                &format!(
                    "SELECT DISTINCT ev.doc_id, {EDGE_COLS} FROM graph_edge e, json_each(e.evidence_ids) j
                     JOIN evidence ev ON ev.id = j.value
                     ORDER BY ev.doc_id, e.from_id, e.type, e.to_id"
                ),
                &[],
            )? {
                all.entry(r.text(0)?.to_string())
                    .or_default()
                    .edges
                    .push(edge_from(&r, 1)?);
            }
            Ok(all)
        })
    }

    /// Each document's own evidence, by its ids (S327): what [`Graph::cited_by_document_alone`] keeps
    /// on each edge, for every document at once.
    pub fn evidence_by_document(&self) -> Result<HashMap<String, BTreeSet<String>>> {
        let mut all: HashMap<String, BTreeSet<String>> = HashMap::new();
        for r in self
            .store
            .db()
            .rows("SELECT doc_id, id FROM evidence", &[])?
        {
            all.entry(r.text(0)?.to_string())
                .or_default()
                .insert(r.text(1)?.to_string());
        }
        Ok(all)
    }

    /// What `doc_id` alone gives the map: [`Graph::cited_by_document`], each edge keeping only this
    /// document's own evidence, so another document that cites the same link leaves it as it was.
    pub fn cited_by_document_alone(&self, doc_id: &str) -> Result<DocumentFacts> {
        let mut facts = self.cited_by_document(doc_id)?;
        let own = self
            .store
            .db()
            .rows("SELECT id FROM evidence WHERE doc_id = ?", &[doc_id.into()])?
            .iter()
            .map(|r| Ok(r.text(0)?.to_string()))
            .collect::<Result<BTreeSet<String>>>()?;
        for e in &mut facts.edges {
            e.evidence_ids.retain(|id| own.contains(id));
        }
        Ok(facts)
    }

    /// Counts of nodes, edges and evidence spans.
    pub fn stats(&self) -> Result<GraphStats> {
        let r = self.store.db().rows(
            "SELECT (SELECT count(*) FROM graph_node), (SELECT count(*) FROM graph_edge),
                    (SELECT count(*) FROM evidence)",
            &[],
        )?;
        let r = r.first().ok_or(GraphError::Store(StoreError::Database(
            "a count returned no row".into(),
        )))?;
        Ok(GraphStats {
            nodes: r.int(0)?,
            edges: r.int(1)?,
            evidence: r.int(2)?,
        })
    }

    /// A content hash of the nodes and edges, recorded on a run and on a Wiki page to tell staleness.
    /// The same graph always gives the same fingerprint; times seen do not count.
    pub fn fingerprint(&self) -> Result<String> {
        self.store.db().tx(|tx| {
            let mut h = Sha256::new();
            for r in tx.rows(
                "SELECT id, type, name, coalesce(occurred_at, ''), props FROM graph_node ORDER BY id",
                &[],
            )? {
                for i in 0..5 {
                    h.update(r.text(i)?.as_bytes());
                    h.update([0]);
                }
            }
            for r in tx.rows(
                "SELECT from_id, type, to_id, reason, CAST(deterministic AS TEXT), evidence_ids
                 FROM graph_edge ORDER BY from_id, type, to_id",
                &[],
            )? {
                for i in 0..6 {
                    h.update(r.text(i)?.as_bytes());
                    h.update([1]);
                }
            }
            Ok(hex::encode(h.finalize())[..16].to_string())
        })
    }
}

fn put_evidence(tx: &Tx<'_>, ev: &NewEvidence) -> Result<String> {
    if ev.snippet.is_empty() || ev.end <= ev.start || ev.doc_id.is_empty() {
        return Err(GraphError::BadSpan);
    }
    let id = ev.id();
    let hash = hex::encode(Sha256::digest(ev.snippet.as_bytes()));
    tx.exec(
        "INSERT OR IGNORE INTO evidence (id, doc_id, start_char, end_char, snippet, snippet_hash)
         VALUES (?, ?, ?, ?, ?, ?)",
        &[
            id.as_str().into(),
            ev.doc_id.as_str().into(),
            ev.start.into(),
            ev.end.into(),
            ev.snippet.as_str().into(),
            hash.into(),
        ],
    )?;
    Ok(id)
}

fn budgeted<T>(
    total: usize,
    budget: usize,
    items: impl Iterator<Item = Result<T>>,
) -> Result<Walked<T>> {
    Ok(Walked {
        items: items.take(budget).collect::<Result<_>>()?,
        stopped_at_budget: total > budget,
    })
}

/// Words too common to match a thing by (S138's lookup by words).
const STOP_WORDS: &[&str] = &[
    "the", "and", "for", "with", "from", "into", "that", "this", "its", "their", "our", "was",
    "were", "are", "has", "had", "have", "not", "but", "out", "over", "under", "about",
];

/// "a" or "an" before a word, by its first letter's sound as a vowel.
fn article(word: &str, capital: bool) -> &'static str {
    let vowel = word
        .chars()
        .next()
        .is_some_and(|c| "AEIOUaeiou".contains(c));
    match (vowel, capital) {
        (true, true) => "An",
        (true, false) => "an",
        (false, true) => "A",
        (false, false) => "a",
    }
}

fn parse_ids(json: &str) -> Vec<String> {
    serde_json::from_str(json).unwrap_or_default()
}

fn ids_json(ids: &BTreeSet<String>) -> String {
    serde_json::to_string(ids).unwrap_or_else(|_| "[]".into())
}

fn node_from(r: &Row) -> Result<Node> {
    node_from_at(r, 0)
}

/// The longest run of a lower-case word that SQLite's ASCII-only `lower()` cannot miss (S388): of
/// ASCII and of characters with no case, so "ökologie" is looked for as "kologie" and a Han name
/// whole. Empty when every character is a cased one outside ASCII: then every link is read.
fn ascii_safe(word: &str) -> String {
    word.split(|c: char| !c.is_ascii() && (c.is_lowercase() || c.is_uppercase()))
        .max_by_key(|run| run.chars().count())
        .unwrap_or("")
        .to_string()
}

fn node_from_at(r: &Row, at: usize) -> Result<Node> {
    Ok(Node {
        id: NodeId::from_stored(r.text(at)?),
        kind: r.text(at + 1)?.to_string(),
        apex: r.text(at + 2)?.to_string(),
        name: r.text(at + 3)?.to_string(),
        occurred_at: r.opt_text(at + 4)?.map(str::to_string),
        props: serde_json::from_str(r.text(at + 5)?).unwrap_or(serde_json::Value::Null),
        date_inferred: r.bool(at + 6)?,
    })
}

fn edge_from(r: &Row, at: usize) -> Result<Edge> {
    Ok(Edge {
        from: NodeId::from_stored(r.text(at)?),
        kind: r.text(at + 1)?.to_string(),
        to: NodeId::from_stored(r.text(at + 2)?),
        reason: Reason::new(r.text(at + 3)?)?,
        deterministic: r.bool(at + 4)?,
        evidence_ids: parse_ids(r.text(at + 5)?),
    })
}

fn evidence_from(r: &Row) -> Result<Evidence> {
    let at = |i: usize| -> Result<usize> { Ok(usize::try_from(r.int(i)?).unwrap_or(0)) };
    Ok(Evidence {
        id: r.text(0)?.to_string(),
        doc_id: r.text(1)?.to_string(),
        start: at(2)?,
        end: at(3)?,
        snippet: r.text(4)?.to_string(),
    })
}

#[cfg(test)]
mod tests;
