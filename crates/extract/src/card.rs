//! A card for every document, made by code at map time (S473, arc F1, ADR 0153): what the map knows of
//! a document without asking any model, so that a question knows where to look.
//!
//! - **Pure and quick.** A folder's cards are made together, in one pass over its texts: the key
//!   phrases and sentences are weighed against the whole folder, so a word every document uses says
//!   nothing of any one of them.
//! - **What a card holds**: the document's kind and title, its headings, an email's sender, recipients
//!   and subject, the dates, names, amounts and files it names (found by the rules the map's things
//!   are found by, [`crate::found::names_dates_and_amounts`]), its key phrases, its key sentences, the sentences
//!   that carry a date, and its opening.
//! - **Every word is the document's own.** A card is quoted, never written: a sentence is cut where it
//!   runs long, never reworded.

use crate::found::{Rule, sentences};
use cc_graph::{Graph, NewEvidence, NewNode};
use cc_store::{Migrations, ProjectStore, Val};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The tables of fast prep (arc F1): each document's card and System One's labels of it (S473,
/// S474), its topic (S475), the documents near it (S476), and whether a question has read it in depth
/// (S479). Append a step; never edit one.
pub const CARD_MIGRATIONS: Migrations = (
    "card",
    &[
        "CREATE TABLE doc_card (
            doc_id TEXT PRIMARY KEY,
            sha256 TEXT NOT NULL,
            version TEXT NOT NULL,
            card TEXT NOT NULL CHECK (json_valid(card)),
            labels TEXT CHECK (labels IS NULL OR json_valid(labels)),
            kinds TEXT CHECK (kinds IS NULL OR json_valid(kinds))
        );
        CREATE TABLE doc_topic (
            doc_id TEXT PRIMARY KEY,
            topic INTEGER NOT NULL,
            name TEXT NOT NULL
        );
        CREATE TABLE doc_near (
            doc_id TEXT NOT NULL,
            near TEXT NOT NULL,
            alike REAL NOT NULL,
            why TEXT NOT NULL CHECK (why IN ('meaning', 'reply')),
            PRIMARY KEY (doc_id, near)
        );
        CREATE TABLE doc_depth (
            doc_id TEXT PRIMARY KEY,
            sha256 TEXT NOT NULL,
            read_at TEXT NOT NULL
        );",
        // The text a card's names were written to the graph for, so a map stopped before its graph
        // step writes them at the next (finding 4 of arc F1's review).
        "ALTER TABLE doc_card ADD COLUMN graphed TEXT;",
        // What labels and a reading in depth stood on: the decision model's build, and for depth
        // the ontology too (F13 on the fast map), so another build asks again.
        "ALTER TABLE doc_card ADD COLUMN labels_under TEXT;
         ALTER TABLE doc_depth ADD COLUMN under TEXT;",
    ],
);

/// What System One said a document holds (S474): the chance of each, 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Labels {
    pub decisions: f64,
    pub actions: f64,
    pub dates: f64,
    pub causes: f64,
    pub problems: f64,
}

/// The chance at or above which a label is said to hold.
pub const LABEL_LINE: f64 = 0.5;

impl Labels {
    /// The labels that hold, in plain words.
    pub fn words(&self) -> Vec<&'static str> {
        [
            (self.decisions, "decisions"),
            (self.actions, "actions"),
            (self.dates, "dates and deadlines"),
            (self.causes, "causes"),
            (self.problems, "problems"),
        ]
        .into_iter()
        .filter(|(p, _)| *p >= LABEL_LINE)
        .map(|(_, w)| w)
        .collect()
    }
}

/// A document's card as kept, with what System One said of it: its labels, and the base type of each
/// name it typed (`PERSON`, `ORGANISATION`, `PLACE`), none where it was not asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    pub doc_id: String,
    pub sha256: String,
    pub card: Card,
    pub labels: Option<Labels>,
    pub kinds: Option<BTreeMap<String, String>>,
    /// What the labels stood on: the decision model's build that gave them.
    pub labels_under: Option<String>,
    /// Whether what the card names is in the graph, for its text and labels as they are.
    pub graphed: bool,
}

/// Every document's card kept, current under [`CARD_VERSION`] or not, by document id.
pub fn kept_cards(store: &ProjectStore) -> Result<BTreeMap<String, Kept>, cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT doc_id, sha256, version, card, labels, kinds, graphed, labels_under FROM doc_card
         ORDER BY doc_id",
        &[],
    )?;
    let mut out = BTreeMap::new();
    for r in &rows {
        if r.text(2)? != CARD_VERSION {
            continue;
        }
        let Ok(card) = serde_json::from_str::<Card>(r.text(3)?) else {
            continue;
        };
        let doc_id = r.text(0)?.to_string();
        out.insert(
            doc_id.clone(),
            Kept {
                doc_id,
                sha256: r.text(1)?.to_string(),
                card,
                labels: r.opt_text(4)?.and_then(|l| serde_json::from_str(l).ok()),
                kinds: r.opt_text(5)?.and_then(|k| serde_json::from_str(k).ok()),
                graphed: r.opt_text(6)? == Some(r.text(1)?),
                labels_under: r.opt_text(7)?.map(str::to_string),
            },
        );
    }
    Ok(out)
}

/// Keeps a document's card, made from its text of `sha256`; a card made again loses its labels.
pub fn keep_card(
    store: &ProjectStore,
    doc_id: &str,
    sha256: &str,
    card: &Card,
) -> Result<(), cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    let json = serde_json::to_string(card).unwrap_or_else(|_| "{}".into());
    store.db().exec(
        "INSERT INTO doc_card (doc_id, sha256, version, card) VALUES (?, ?, ?, ?)
         ON CONFLICT (doc_id) DO UPDATE SET sha256 = excluded.sha256, version = excluded.version,
           card = excluded.card,
           labels = CASE WHEN doc_card.sha256 = excluded.sha256 AND doc_card.version = excluded.version
                    THEN doc_card.labels ELSE NULL END,
           kinds = CASE WHEN doc_card.sha256 = excluded.sha256 AND doc_card.version = excluded.version
                   THEN doc_card.kinds ELSE NULL END,
           labels_under = CASE WHEN doc_card.sha256 = excluded.sha256
                          AND doc_card.version = excluded.version
                          THEN doc_card.labels_under ELSE NULL END,
           graphed = CASE WHEN doc_card.sha256 = excluded.sha256 AND doc_card.version = excluded.version
                     THEN doc_card.graphed ELSE NULL END",
        &[doc_id.into(), sha256.into(), CARD_VERSION.into(), json.into()],
    )?;
    Ok(())
}

/// Keeps what System One said of a document's card, and the build of it that said so (`under`).
pub fn keep_labels(
    store: &ProjectStore,
    doc_id: &str,
    labels: &Labels,
    kinds: &BTreeMap<String, String>,
    under: &str,
) -> Result<(), cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    store.db().exec(
        "UPDATE doc_card SET labels = ?, kinds = ?, labels_under = ?, graphed = NULL
         WHERE doc_id = ?",
        &[
            serde_json::to_string(labels).unwrap_or_default().into(),
            serde_json::to_string(kinds).unwrap_or_default().into(),
            under.into(),
            doc_id.into(),
        ],
    )?;
    Ok(())
}

/// Marks what a document's card names as written to the graph, for its text of `sha256`.
pub fn mark_graphed(
    store: &ProjectStore,
    doc_id: &str,
    sha256: &str,
) -> Result<(), cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    store.db().exec(
        "UPDATE doc_card SET graphed = ? WHERE doc_id = ?",
        &[sha256.into(), doc_id.into()],
    )?;
    Ok(())
}

/// Every document a card was kept for, under any version, with the text and version it was made
/// for: what a changed document's old card wrote is taken back by these.
pub fn carded(
    store: &ProjectStore,
) -> Result<BTreeMap<String, (String, String)>, cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    store
        .db()
        .rows("SELECT doc_id, sha256, version FROM doc_card", &[])?
        .iter()
        .map(|r| {
            Ok((
                r.text(0)?.to_string(),
                (r.text(1)?.to_string(), r.text(2)?.to_string()),
            ))
        })
        .collect()
}

/// Forgets the cards, topics, nearness and depth of documents no longer among `current`: one that
/// comes back is carded and read in depth again.
pub fn forget_cards_not_in(
    store: &ProjectStore,
    current: &[String],
) -> Result<usize, cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    let mut gone = 0;
    for r in &store.db().rows("SELECT doc_id FROM doc_card", &[])? {
        let id = r.text(0)?;
        if !current.iter().any(|c| c == id) {
            for sql in [
                "DELETE FROM doc_card WHERE doc_id = ?",
                "DELETE FROM doc_topic WHERE doc_id = ?",
                "DELETE FROM doc_near WHERE doc_id = ? OR near = ?1",
                "DELETE FROM doc_depth WHERE doc_id = ?",
            ] {
                store.db().exec(sql, &[id.into()])?;
            }
            gone += 1;
        }
    }
    Ok(gone)
}

/// Keeps the folder's topics, each document's by its id, replacing those kept before.
pub fn keep_topics(
    store: &ProjectStore,
    topics: &[(String, usize, String)],
) -> Result<(), cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    store.db().tx(|tx| -> Result<(), cc_store::StoreError> {
        tx.exec("DELETE FROM doc_topic", &[])?;
        for (doc, topic, name) in topics {
            tx.exec(
                "INSERT INTO doc_topic (doc_id, topic, name) VALUES (?, ?, ?)",
                &[
                    doc.as_str().into(),
                    Val::from(*topic as i64),
                    name.as_str().into(),
                ],
            )?;
        }
        Ok(())
    })
}

/// The documents near each other, `(doc, near, how alike, why)`, replacing those kept before.
pub fn keep_near(
    store: &ProjectStore,
    near: &[(String, String, f64, &str)],
) -> Result<(), cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    store.db().tx(|tx| -> Result<(), cc_store::StoreError> {
        tx.exec("DELETE FROM doc_near", &[])?;
        for (doc, other, alike, why) in near {
            tx.exec(
                "INSERT OR REPLACE INTO doc_near (doc_id, near, alike, why) VALUES (?, ?, ?, ?)",
                &[
                    doc.as_str().into(),
                    other.as_str().into(),
                    Val::from(*alike),
                    (*why).into(),
                ],
            )?;
        }
        Ok(())
    })
}

/// The documents near `doc_id`, the most alike first: `(near, how alike, why)`.
pub fn near(
    store: &ProjectStore,
    doc_id: &str,
) -> Result<Vec<(String, f64, String)>, cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT near, alike, why FROM doc_near WHERE doc_id = ? ORDER BY alike DESC, near",
            &[doc_id.into()],
        )?
        .iter()
        .map(|r| Ok((r.text(0)?.to_string(), r.real(1)?, r.text(2)?.to_string())))
        .collect()
}

/// The topic of each document kept, by document id: `(topic, name)`.
pub fn kept_topics(
    store: &ProjectStore,
) -> Result<BTreeMap<String, (usize, String)>, cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    store
        .db()
        .rows("SELECT doc_id, topic, name FROM doc_topic", &[])?
        .iter()
        .map(|r| {
            Ok((
                r.text(0)?.to_string(),
                (
                    usize::try_from(r.int(1)?).unwrap_or(0),
                    r.text(2)?.to_string(),
                ),
            ))
        })
        .collect()
}

/// Marks a document read in depth by a question or in the background (S479), at its text of `sha256`.
pub fn mark_deep(
    store: &ProjectStore,
    doc_id: &str,
    sha256: &str,
    at: &str,
    under: &str,
) -> Result<(), cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    store.db().exec(
        "INSERT OR REPLACE INTO doc_depth (doc_id, sha256, read_at, under) VALUES (?, ?, ?, ?)",
        &[doc_id.into(), sha256.into(), at.into(), under.into()],
    )?;
    Ok(())
}

/// The documents read in depth at their current text under `under` (the decision model's build
/// and the ontology), of those `of` gives `(id, sha256)`: the others are read again.
pub fn read_deep_under(
    store: &ProjectStore,
    of: &[(String, String)],
    under: &str,
) -> Result<HashSet<String>, cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    let kept: HashMap<String, (String, Option<String>)> = store
        .db()
        .rows("SELECT doc_id, sha256, under FROM doc_depth", &[])?
        .iter()
        .map(|r| {
            Ok((
                r.text(0)?.to_string(),
                (r.text(1)?.to_string(), r.opt_text(2)?.map(str::to_string)),
            ))
        })
        .collect::<Result<_, cc_store::StoreError>>()?;
    Ok(of
        .iter()
        .filter(|(id, sha)| {
            kept.get(id)
                .is_some_and(|(s, u)| s == sha && u.as_deref() == Some(under))
        })
        .map(|(id, _)| id.clone())
        .collect())
}

/// The documents read in depth at their current text, under any build, of those `of` gives
/// `(id, sha256)`: what the Wiki shows as read, which stays until it is found again.
pub fn read_deep(
    store: &ProjectStore,
    of: &[(String, String)],
) -> Result<HashSet<String>, cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    let kept: HashMap<String, String> = store
        .db()
        .rows("SELECT doc_id, sha256 FROM doc_depth", &[])?
        .iter()
        .map(|r| Ok((r.text(0)?.to_string(), r.text(1)?.to_string())))
        .collect::<Result<_, cc_store::StoreError>>()?;
    Ok(of
        .iter()
        .filter(|(id, sha)| kept.get(id) == Some(sha))
        .map(|(id, _)| id.clone())
        .collect())
}

/// The part a card's things are written under in the graph: it stands while the document's text
/// does, so a reading in depth of the same text takes none of them back.
pub fn card_part(doc_id: &str, sha256: &str) -> String {
    format!("card:{doc_id}:{sha256}:{CARD_VERSION}")
}

/// The card parts that stand for `doc_id`: its card's, when kept for its current text.
pub fn standing_parts(
    store: &ProjectStore,
    doc_id: &str,
) -> Result<Vec<String>, cc_store::StoreError> {
    store.migrate(CARD_MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT c.sha256 FROM doc_card c JOIN document d ON d.id = c.doc_id
             WHERE c.doc_id = ? AND c.sha256 = d.sha256 AND c.version = ?",
            &[doc_id.into(), CARD_VERSION.into()],
        )?
        .iter()
        .map(|r| Ok(card_part(doc_id, r.text(0)?)))
        .collect()
}

/// The things a card names, written to the graph (S476): each person, organisation and place System
/// One typed, each date and amount, under the card's part, with its first place in `text` as
/// evidence. Returns how many were written.
pub fn write_graph(
    graph: &Graph<'_>,
    doc_id: &str,
    text: &str,
    card: &Card,
    kinds: &BTreeMap<String, String>,
) -> Result<usize, cc_graph::GraphError> {
    let chars: Vec<char> = text.chars().collect();
    let found_at = |name: &str| -> Option<(usize, usize)> {
        let byte = as_a_word(text, name)?;
        let start = text[..byte].chars().count();
        Some((start, start + name.chars().count()))
    };
    let mut things: Vec<(String, &str)> = Vec::new();
    for n in &card.names {
        if let Some(k) = kinds.get(n)
            && matches!(k.as_str(), "PERSON" | "ORGANISATION" | "PLACE")
        {
            things.push((n.clone(), k.as_str()));
        }
    }
    things.extend(card.dates.iter().map(|d| (d.clone(), "DATE")));
    things.extend(card.amounts.iter().map(|a| (a.clone(), "AMOUNT")));
    let mut written = 0;
    for (name, kind) in things {
        let Some((start, end)) = found_at(&name) else {
            continue;
        };
        let snippet: String = chars[start..end].iter().collect();
        let node = NewNode::new(kind, name).with_evidence(NewEvidence {
            doc_id: doc_id.to_string(),
            start,
            end,
            snippet,
        });
        match graph.add_node(node) {
            Ok(_) => written += 1,
            Err(cc_graph::GraphError::TypeNotAllowed(_) | cc_graph::GraphError::EmptyName) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(written)
}

/// Where `name` first stands in `text` as words of its own, never inside another word or figure
/// ("3 March" in "13 March"); failing that, where it first appears at all. In bytes.
fn as_a_word(text: &str, name: &str) -> Option<usize> {
    let alone = |at: usize| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    };
    text.match_indices(name)
        .map(|(at, _)| at)
        .find(|at| alone(*at))
        .or_else(|| text.find(name))
}

/// The version of the rules a card is made by: a card made by another is made again.
pub const CARD_VERSION: &str = "card-1";

const NAMES_MOST: usize = 12;
const DATES_MOST: usize = 12;
const DATED_MOST: usize = 12;
const AMOUNTS_MOST: usize = 8;
const FILES_MOST: usize = 8;
const HEADINGS_MOST: usize = 12;
const PHRASES_MOST: usize = 8;
const SENTENCES_MOST: usize = 3;
/// The characters of a document's opening on its card.
const OPENING_CHARS: usize = 400;
/// A quoted sentence past this many characters is cut at a word.
const SENTENCE_CHARS_MOST: usize = 300;
/// The fewest words of a key sentence.
const SENTENCE_WORDS_LEAST: usize = 5;
/// How far into a document its email headers are looked for, in lines.
const HEADER_LINES: usize = 40;

/// A document as its card is made from it: its path in the folder and its text as the map read it.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub path: &'a str,
    pub text: &'a str,
}

/// What a map knows of one document, by code.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub path: String,
    /// "email", "minutes", "report", "spreadsheet" and so on: from the file's type and its name.
    pub kind: String,
    pub title: String,
    pub headings: Vec<String>,
    /// An email's sender and recipients, by the names its headers give.
    pub from: Vec<String>,
    pub to: Vec<String>,
    pub subject: Option<String>,
    /// The date the document is of: an email's, or the first it names.
    pub when: Option<String>,
    pub dates: Vec<String>,
    /// People, organisations and places, as runs of capitalised words, the most named first.
    pub names: Vec<String>,
    pub amounts: Vec<String>,
    /// Other files the document names ("budget.xlsx").
    pub files: Vec<String>,
    /// The words and pairs of words that set the document apart from the rest of the folder.
    pub phrases: Vec<String>,
    /// The sentences that carry most of what sets it apart, in the document's order.
    pub sentences: Vec<String>,
    /// Each sentence that names a date, with the date: what the folder's timeline is made of.
    pub dated: Vec<(String, String)>,
    pub opening: String,
}

impl Card {
    /// The card as System One reads it to score or label the document: short, one fact a line.
    pub fn brief(&self, most: usize) -> String {
        let mut lines = vec![format!("{} ({})", self.title, self.kind)];
        if let Some(when) = &self.when {
            lines.push(format!("Date: {when}"));
        }
        if !self.from.is_empty() {
            lines.push(format!("From: {}", self.from.join(", ")));
        }
        if !self.headings.is_empty() {
            lines.push(format!("Headings: {}", self.headings.join("; ")));
        }
        if !self.names.is_empty() {
            lines.push(format!("Names: {}", self.names.join(", ")));
        }
        if !self.phrases.is_empty() {
            lines.push(format!("Key phrases: {}", self.phrases.join(", ")));
        }
        for s in &self.sentences {
            lines.push(format!("- {s}"));
        }
        if self.sentences.is_empty() && !self.opening.is_empty() {
            lines.push(self.opening.clone());
        }
        cut(&lines.join("\n"), most)
    }

    /// The card at most `most` characters long for one question (arc F1's refinement): as
    /// [`Card::brief`], but led, after its title and date, by the sentences of `text` (the
    /// document's own) that share the most of the question's words, then its key sentences, and
    /// only then its headings, names and phrases. Code alone picks them: no model.
    pub fn brief_for(&self, text: &str, question: &str, most: usize) -> String {
        let asked = content_words(question);
        let mut lines = vec![format!("{} ({})", self.title, self.kind)];
        if let Some(when) = &self.when {
            lines.push(format!("Date: {when}"));
        }
        if !self.from.is_empty() {
            lines.push(format!("From: {}", self.from.join(", ")));
        }
        let chars: Vec<char> = text.chars().collect();
        let mut matched: Vec<(usize, usize, String)> = Vec::new();
        for (k, (a, b)) in sentences(&chars).into_iter().enumerate() {
            let s: String = chars[a..b].iter().collect();
            let line = s.trim();
            if line.starts_with('#') || is_header(line) {
                continue;
            }
            let shared = shared_words(&asked, line);
            if shared > 0 {
                matched.push((k, shared, cut(line, SENTENCE_CHARS_MOST)));
            }
        }
        matched.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        matched.truncate(SENTENCES_MOST);
        matched.sort_by_key(|m| m.0);
        let mut said: Vec<String> = matched.into_iter().map(|m| m.2).collect();
        for s in &self.sentences {
            if said.len() >= SENTENCES_MOST {
                break;
            }
            if !said.contains(s) {
                said.push(s.clone());
            }
        }
        for s in &said {
            lines.push(format!("- {s}"));
        }
        if said.is_empty() && !self.opening.is_empty() {
            lines.push(self.opening.clone());
        }
        if !self.headings.is_empty() {
            lines.push(format!("Headings: {}", self.headings.join("; ")));
        }
        if !self.names.is_empty() {
            lines.push(format!("Names: {}", self.names.join(", ")));
        }
        if !self.phrases.is_empty() {
            lines.push(format!("Key phrases: {}", self.phrases.join(", ")));
        }
        cut(&lines.join("\n"), most)
    }

    /// Every word a question might name the document by, lowercased: its names, dates, phrases, the
    /// files it names, and who it is from and to.
    pub fn handles(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .names
            .iter()
            .chain(&self.dates)
            .chain(&self.phrases)
            .chain(&self.files)
            .chain(&self.from)
            .chain(&self.to)
            .map(|s| s.to_lowercase())
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

/// The cards of a folder's documents, in their order.
pub fn cards(docs: &[Source<'_>]) -> Vec<Card> {
    let words: Vec<Vec<String>> = docs.iter().map(|d| content_words(d.text)).collect();
    // In how many documents each word and pair of words stands.
    let mut spread: HashMap<String, usize> = HashMap::new();
    for ws in &words {
        let mut seen = HashSet::new();
        for t in terms(ws) {
            if seen.insert(t.clone()) {
                *spread.entry(t).or_default() += 1;
            }
        }
    }
    let n = docs.len().max(1) as f64;
    docs.iter()
        .zip(&words)
        .map(|(d, ws)| {
            let weight = |t: &str| -> f64 {
                let df = spread.get(t).copied().unwrap_or(1) as f64;
                ((n + 1.0) / df).ln() + if n < 2.0 { 1.0 } else { 0.0 }
            };
            card(d, ws, &weight)
        })
        .collect()
}

fn card(d: &Source<'_>, ws: &[String], weight: &dyn Fn(&str) -> f64) -> Card {
    let headers = headers(d.text);
    let headings: Vec<String> = d
        .text
        .lines()
        .filter_map(|l| {
            let t = l.trim();
            t.starts_with('#')
                .then(|| t.trim_start_matches('#').trim().to_string())
        })
        .filter(|h| !h.is_empty())
        .take(HEADINGS_MOST)
        .collect();
    let subject = headers.get("subject").map(|s| s.to_string());
    let title = headings
        .first()
        .cloned()
        .or_else(|| subject.clone())
        .or_else(|| {
            d.text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && l.chars().count() <= 120 && !is_header(l))
                .map(str::to_string)
        })
        .unwrap_or_else(|| stem(d.path));
    // Never blank: a page of the Wiki needs a title (finding 8 of arc F1's review).
    let title = match title.trim() {
        "" => match d.path.rsplit(['/', '\\']).next().map(str::trim) {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => "Untitled document".to_string(),
        },
        t => t.to_string(),
    };
    let found = crate::found::names_dates_and_amounts(d.text);
    let of = |rule: Rule, most: usize| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in found.iter().filter(|c| c.rule == rule) {
            let t = c.text.trim().to_string();
            if !t.is_empty() && !out.contains(&t) {
                out.push(t);
            }
        }
        out.truncate(most);
        out
    };
    let dates = of(Rule::Date, DATES_MOST);
    let amounts = of(Rule::Amount, AMOUNTS_MOST);
    // Names, the most named first, then by where they first stand.
    let mut counted: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (i, c) in found.iter().filter(|c| c.rule == Rule::Name).enumerate() {
        let t = c.text.trim().to_string();
        if t.chars().count() < 2 || is_header_word(&t) {
            continue;
        }
        let e = counted.entry(t).or_insert((0, i));
        e.0 += 1;
    }
    let mut names: Vec<(String, (usize, usize))> = counted.into_iter().collect();
    names.sort_by(|a, b| b.1.0.cmp(&a.1.0).then(a.1.1.cmp(&b.1.1)));
    let names: Vec<String> = names.into_iter().map(|(n, _)| n).take(NAMES_MOST).collect();
    let from = headers.get("from").map(|v| people(v)).unwrap_or_default();
    let mut to = headers.get("to").map(|v| people(v)).unwrap_or_default();
    to.extend(headers.get("cc").map(|v| people(v)).unwrap_or_default());
    let when = headers
        .get("date")
        .map(|s| s.to_string())
        .or_else(|| dates.first().cloned());
    // Key phrases: the terms that weigh most here against the folder, a pair of words before either.
    let mut tf: HashMap<String, usize> = HashMap::new();
    for t in terms(ws) {
        *tf.entry(t).or_default() += 1;
    }
    let mut scored: Vec<(String, f64)> = tf
        .iter()
        .filter(|(t, c)| **c > 1 || t.contains(' '))
        .map(|(t, c)| {
            let pair = if t.contains(' ') { 1.5 } else { 1.0 };
            (t.clone(), *c as f64 * weight(t) * pair)
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut phrases: Vec<String> = Vec::new();
    for (t, _) in scored {
        if phrases.len() == PHRASES_MOST {
            break;
        }
        // A word already in a pair kept adds nothing.
        if phrases
            .iter()
            .any(|p| p.split(' ').any(|w| w == t) || t.split(' ').all(|w| p.contains(w)))
        {
            continue;
        }
        phrases.push(t);
    }
    let term_weight: HashMap<&str, f64> = tf
        .keys()
        .map(|t| (t.as_str(), weight(t)))
        .filter(|(t, _)| !t.contains(' '))
        .collect();
    // Key sentences and the dated ones, by the characters of the text.
    let chars: Vec<char> = d.text.chars().collect();
    let date_spans: Vec<(usize, usize, &str)> = found
        .iter()
        .filter(|c| c.rule == Rule::Date)
        .map(|c| (c.start, c.end, c.text.as_str()))
        .collect();
    let mut ranked: Vec<(usize, f64, String)> = Vec::new();
    let mut dated: Vec<(String, String)> = Vec::new();
    for (k, (a, b)) in sentences(&chars).into_iter().enumerate() {
        let s: String = chars[a..b].iter().collect();
        let line = s.trim();
        if line.starts_with('#') || is_header(line) {
            continue;
        }
        let sw = content_words(line);
        if dated.len() < DATED_MOST
            && let Some((_, _, date)) = date_spans.iter().find(|(da, db, _)| *da >= a && *db <= b)
            && line.split_whitespace().count() >= 3
        {
            dated.push((date.to_string(), cut(line, SENTENCE_CHARS_MOST)));
        }
        if line.split_whitespace().count() < SENTENCE_WORDS_LEAST {
            continue;
        }
        let total: f64 = sw
            .iter()
            .map(|w| term_weight.get(w.as_str()).copied().unwrap_or(0.0))
            .sum();
        let score = total / (sw.len().max(1) as f64).sqrt();
        ranked.push((k, score, cut(line, SENTENCE_CHARS_MOST)));
    }
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    ranked.truncate(SENTENCES_MOST);
    ranked.sort_by_key(|r| r.0);
    let body: String = d
        .text
        .lines()
        .filter(|l| !is_header(l.trim()))
        .collect::<Vec<_>>()
        .join("\n");
    Card {
        path: d.path.to_string(),
        kind: kind(d.path, &title, !headers.is_empty()),
        title: cut(&title, 160),
        headings,
        from,
        to,
        subject,
        when,
        dates,
        names,
        amounts,
        files: files(d.text, d.path),
        phrases,
        sentences: ranked.into_iter().map(|r| r.2).collect(),
        dated,
        opening: cut(body.trim(), OPENING_CHARS),
    }
}

/// `text` whole where it fits `most` characters, else cut at the last space before them.
pub fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let head: String = text.chars().take(most).collect();
    match head.rfind(char::is_whitespace) {
        Some(i) if i > 0 => format!("{}…", head[..i].trim_end()),
        _ => format!("{head}…"),
    }
}

const HEADER_NAMES: &[&str] = &["from", "to", "cc", "subject", "date", "sent"];

fn is_header(line: &str) -> bool {
    line.split_once(':').is_some_and(|(k, _)| {
        HEADER_NAMES.contains(&k.trim().to_lowercase().as_str()) && !k.contains(' ')
    })
}

fn is_header_word(name: &str) -> bool {
    HEADER_NAMES.contains(&name.to_lowercase().as_str())
}

/// An email's headers near the top of its text, by their lowercased names.
fn headers(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines().take(HEADER_LINES) {
        let t = line.trim();
        if is_header(t)
            && let Some((k, v)) = t.split_once(':')
        {
            let v = v.trim();
            if !v.is_empty() {
                out.entry(k.trim().to_lowercase())
                    .or_insert_with(|| v.to_string());
            }
        }
    }
    // A date line alone does not make an email.
    if !(out.contains_key("from") || out.contains_key("to")) {
        out.clear();
    }
    out
}

/// The people a header names: the name before an address, or the address where it has none.
fn people(value: &str) -> Vec<String> {
    value
        .split([',', ';'])
        .map(|p| {
            let p = p.trim();
            match p.split_once('<') {
                Some((name, addr)) if !name.trim().is_empty() => {
                    let _ = addr;
                    name.trim().trim_matches('"').to_string()
                }
                Some((_, addr)) => addr.trim_end_matches('>').trim().to_string(),
                None => p.to_string(),
            }
        })
        .filter(|p| !p.is_empty())
        .collect()
}

/// The kinds a document's name or title may say it is, in the order they are looked for.
const KINDS: &[&str] = &[
    "minutes",
    "agenda",
    "report",
    "letter",
    "memo",
    "log",
    "plan",
    "notice",
    "newsletter",
    "contract",
    "proposal",
    "note",
];

fn kind(path: &str, title: &str, email: bool) -> String {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    if email || ext == "eml" || ext == "msg" {
        return "email".into();
    }
    match ext.as_str() {
        "xlsx" | "xls" | "csv" | "ods" => return "spreadsheet".into(),
        "pptx" | "ppt" | "odp" => return "slides".into(),
        _ => {}
    }
    let named = format!("{} {}", stem(path), title).to_lowercase();
    let said = named
        .split(|c: char| !c.is_alphanumeric())
        .find_map(|w| KINDS.iter().find(|k| w == **k || w == format!("{k}s")));
    match (said, ext.as_str()) {
        (Some(k), _) => (*k).to_string(),
        (None, "pdf") => "pdf".into(),
        (None, _) => "document".into(),
    }
}

fn stem(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.')
        .map_or(name, |(s, _)| s)
        .replace(['-', '_'], " ")
}

const FILE_TYPES: &[&str] = &[
    "docx", "doc", "pdf", "xlsx", "xls", "csv", "pptx", "md", "txt", "eml", "msg",
];

/// The other files a text names, by their names.
fn files(text: &str, own: &str) -> Vec<String> {
    let own = own.rsplit(['/', '\\']).next().unwrap_or(own);
    let mut out: Vec<String> = Vec::new();
    for raw in text.split(|c: char| c.is_whitespace() || "()[]<>\"'`,;".contains(c)) {
        let w = raw.trim_end_matches(['.', ':', '!', '?']);
        if let Some((name, ext)) = w.rsplit_once('.')
            && !name.is_empty()
            && FILE_TYPES.contains(&ext.to_lowercase().as_str())
            && !w.contains('@')
            && w != own
            && !out.iter().any(|o| o == w)
        {
            out.push(w.to_string());
        }
        if out.len() == FILES_MOST {
            break;
        }
    }
    out
}

/// Words that say nothing of what a document is about.
const STOP: &[&str] = &[
    "the", "and", "for", "that", "this", "with", "was", "were", "are", "is", "be", "been", "being",
    "have", "has", "had", "not", "but", "from", "they", "their", "them", "there", "then", "than",
    "will", "would", "should", "could", "can", "may", "might", "must", "shall", "our", "ours",
    "you", "your", "yours", "his", "her", "hers", "its", "it's", "who", "whom", "which", "what",
    "when", "where", "why", "how", "all", "any", "each", "every", "some", "such", "into", "onto",
    "over", "under", "about", "after", "before", "also", "only", "very", "more", "most", "other",
    "same", "both", "few", "many", "much", "own", "out", "off", "upon", "per", "via", "did",
    "does", "doing", "done", "just", "yet", "still", "here", "these", "those", "one", "two",
    "three", "four", "five", "six", "seven", "eight", "nine", "ten", "new", "now", "made", "make",
    "said", "say", "see", "use", "used", "within", "without", "while", "during", "until", "since",
    "because", "though", "although", "however", "whether", "again", "once", "between", "against",
    "among", "being", "we", "us", "she", "he", "him", "my", "me", "an", "as", "at", "by", "if",
    "in", "of", "on", "or", "so", "to", "up", "no", "do", "re", "dear", "regards", "thanks",
    "kind", "best", "sent", "subject", "from", "date", "cc", "please", "let", "know", "get", "got",
];

/// A text's words that may say what it is about, lowercased, in order.
fn content_words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’'))
        .map(|w| w.trim_matches(['\'', '’']).to_lowercase())
        .filter(|w| {
            w.chars().count() >= 3
                && w.chars().any(char::is_alphabetic)
                && !w.chars().all(|c| c.is_ascii_digit())
                && !STOP.contains(&w.as_str())
        })
        .collect()
}

/// How many of the question's words the best sentence of `text` holds (arc F1's refinement): code's
/// own ranking of a document for a question, beside search's, as [`Card::brief_for`] judges them.
pub fn question_overlap(text: &str, question: &str) -> usize {
    let asked = content_words(question);
    let chars: Vec<char> = text.chars().collect();
    sentences(&chars)
        .into_iter()
        .map(|(a, b)| shared_words(&asked, &chars[a..b].iter().collect::<String>()))
        .max()
        .unwrap_or(0)
}

/// How many of the `asked` words `line` holds, each counted once.
fn shared_words(asked: &[String], line: &str) -> usize {
    let words = content_words(line);
    asked
        .iter()
        .filter(|q| words.iter().any(|w| alike(q, w)))
        .collect::<HashSet<_>>()
        .len()
}

/// Whether two content words are one word for a question: the same, or the shorter, of three
/// characters or more, beginning the longer ("feb" and "february", "agree" and "agreed").
fn alike(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    short == long || (short.chars().count() >= 3 && long.starts_with(short))
}

/// Each word, and each pair of words that stand together in `ws`.
fn terms(ws: &[String]) -> Vec<String> {
    let mut out: Vec<String> = ws.to_vec();
    out.extend(ws.windows(2).map(|p| format!("{} {}", p[0], p[1])));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thing's evidence is where it stands as words of its own, never inside another figure or
    /// word; found only inside one, it is placed there rather than lost.
    #[test]
    fn a_thing_is_placed_where_it_stands_alone() {
        let text = "On 13 March the board met. On 3 March the Lodges shut and the Lodge closed.";
        assert_eq!(
            as_a_word(text, "3 March"),
            text.find("On 3 March").map(|b| b + "On ".len())
        );
        assert_eq!(as_a_word(text, "Lodge"), text.find("Lodge closed"));
        assert_eq!(as_a_word("the Lodges reopened", "Lodge"), Some(4));
    }

    const MINUTES: &str = "# Steering Group minutes, 24 February\n\nPresent: Helen Price, Tom Reyes.\n\n\
        ## Actions\n\nTom Reyes to reorder the display cases from Northwood Glass by 3 March.\n\
        Helen Price to send the revised budget.xlsx to the board.\n\
        The fit-out handover moved to 12 March because the furnace failed.\n\
        The display cases will cost £40,000 in all.\n";
    const EMAIL: &str = "From: Tom Reyes <tom@example.org>\nTo: Helen Price <helen@example.org>, Ana Diaz\n\
        Subject: Display cases\nDate: 26 February 2026\n\nHelen,\n\n\
        The display cases from Northwood Glass are late again: the furnace failure at the works stopped \
        them. I have asked for a revised date.\n\nTom\n";
    const NEWSLETTER: &str = "Volunteer newsletter\n\nThe harbour cafe opens on Saturday. \
        Volunteers are asked to help with the opening day and the cafe rota.\n";

    fn three() -> Vec<Card> {
        cards(&[
            Source {
                path: "minutes/09-steering-group-minutes.docx",
                text: MINUTES,
            },
            Source {
                path: "08-display-cases.eml",
                text: EMAIL,
            },
            Source {
                path: "11-volunteer-newsletter.txt",
                text: NEWSLETTER,
            },
        ])
    }

    /// Arc F1's refinement: a card scored for a question leads with its document's sentences that
    /// share the question's words, a short word standing for the long one, before its names and
    /// phrases, so a cut brief still shows them; a question that shares none gets the key sentences.
    #[test]
    fn a_brief_for_a_question_leads_with_the_sentences_that_share_its_words() {
        const LOG: &str = "# Project log\n\nKept by Tom Reyes. One line per event.\n\n\
            | Tue 6 Jan 2026 | The exhibition plan is issued and the opening is set for March. |\n\
            | Tue 24 Feb 2026 | Steering Group in the Chart Room: the opening is moved to May. |\n\
            | Wed 25 Feb 2026 | Helen Price tells the volunteers about the new date. |\n\
            | Wed 4 Mar 2026 | Northwood Glass fits the heavier closers on both doors. |\n";
        let card = cards(&[Source {
            path: "10-project-log.md",
            text: LOG,
        }])
        .remove(0);
        let brief = card.brief_for(
            LOG,
            "What did the Steering Group agree on 24 February?",
            2_000,
        );
        let lines: Vec<&str> = brief.lines().collect();
        let steering = lines
            .iter()
            .position(|l| l.contains("Steering Group in the Chart Room"))
            .expect("the sentence that shares the question's words");
        let names = lines.iter().position(|l| l.starts_with("Names:"));
        assert!(names.is_none_or(|n| steering < n), "{brief}");
        let first = lines.iter().position(|l| l.starts_with("- "));
        assert_eq!(first, Some(steering), "led by it: {brief}");
        let none = card.brief_for(LOG, "Which kayaks were hired?", 2_000);
        for s in &card.sentences {
            assert!(none.contains(s.as_str()), "{none}");
        }
        assert!(card.brief_for(LOG, "Steering Group", 120).chars().count() <= 120);
        // S482: code ranks a document by its best sentence: steering, group and "feb" for february.
        assert_eq!(
            question_overlap(LOG, "What did the Steering Group agree on 24 February?"),
            3
        );
        assert_eq!(question_overlap(LOG, "Which kayaks were hired?"), 0);
    }

    /// Arc F2's review: a long document's names are counted over all of it, so one it names often
    /// only after its first lines is on its card, ahead of those its first lines name once.
    #[test]
    fn a_long_documents_names_are_counted_over_the_whole_of_it() {
        let mut text = String::from("# Annual report\n\n");
        for i in 0..30 {
            text.push_str(&format!(
                "Trustee {} Marsh met Visitor {} Grey at the Lodge on Tuesday.\n",
                ["Anna", "Bea", "Cal", "Dot", "Eli", "Fay"][i % 6],
                ["Gil", "Hal", "Ivo", "Jo", "Kit", "Lin"][i % 6]
            ));
        }
        for _ in 0..8 {
            text.push_str("The glass came late from Harrowgate Works again this month.\n");
        }
        let card = cards(&[Source {
            path: "annual-report.md",
            text: &text,
        }])
        .remove(0);
        assert!(
            card.names.iter().take(3).any(|n| n == "Harrowgate Works"),
            "{:?}",
            card.names
        );
    }

    #[test]
    fn a_card_says_what_a_document_is_and_what_it_names_without_a_model() {
        let c = three();
        let m = &c[0];
        assert_eq!(m.kind, "minutes");
        assert_eq!(m.title, "Steering Group minutes, 24 February");
        assert_eq!(
            m.headings,
            ["Steering Group minutes, 24 February", "Actions"]
        );
        assert!(m.names.iter().any(|n| n == "Tom Reyes"), "{:?}", m.names);
        assert!(
            m.names.iter().any(|n| n == "Northwood Glass"),
            "{:?}",
            m.names
        );
        assert!(m.dates.iter().any(|d| d.contains("March")), "{:?}", m.dates);
        assert!(
            m.amounts.iter().any(|a| a.contains("40,000")),
            "{:?}",
            m.amounts
        );
        assert_eq!(m.files, ["budget.xlsx"]);
        assert!(!m.sentences.is_empty() && m.sentences.len() <= SENTENCES_MOST);
        // Every key sentence is the document's own words.
        for s in &m.sentences {
            assert!(MINUTES.contains(s.trim_end_matches('…')), "{s}");
        }
        assert!(
            m.dated
                .iter()
                .any(|(d, s)| d.contains("12 March") && s.contains("handover")),
            "{:?}",
            m.dated
        );
        assert!(!m.phrases.is_empty());
    }

    /// Arc F1's review, finding 8: a document with no text line and a name that is only marks
    /// still has a title, as a Wiki page needs one.
    #[test]
    fn a_card_is_never_untitled() {
        let blank = cards(&[Source {
            path: "/folder/_.pdf",
            text: "  \n\n",
        }]);
        assert_eq!(blank[0].title, "_.pdf");
    }

    #[test]
    fn an_email_card_names_its_sender_and_recipients_by_name() {
        let e = &three()[1];
        assert_eq!(e.kind, "email");
        assert_eq!(e.from, ["Tom Reyes"]);
        assert_eq!(e.to, ["Helen Price", "Ana Diaz"]);
        assert_eq!(e.subject.as_deref(), Some("Display cases"));
        assert_eq!(e.title, "Display cases");
        assert_eq!(e.when.as_deref(), Some("26 February 2026"));
        assert!(!e.opening.contains("From:"), "{}", e.opening);
        assert!(!e.names.iter().any(|n| n == "From" || n == "Subject"));
    }

    #[test]
    fn key_phrases_set_a_document_apart_from_the_folder() {
        let c = three();
        let n = &c[2];
        assert_eq!(n.kind, "newsletter");
        assert!(
            n.phrases.iter().any(|p| p.contains("cafe")),
            "{:?}",
            n.phrases
        );
        // What two documents share weighs less than what one alone says.
        assert!(!c[1].phrases.iter().any(|p| p == "cafe"));
    }

    #[test]
    fn a_brief_holds_the_card_in_few_characters_and_handles_name_it() {
        let m = &three()[0];
        let b = m.brief(300);
        assert!(b.chars().count() <= 301, "{b}");
        assert!(b.starts_with("Steering Group minutes, 24 February (minutes)"));
        let h = m.handles();
        assert!(h.iter().any(|x| x == "tom reyes"));
    }

    #[test]
    fn a_long_sentence_is_cut_at_a_word() {
        assert_eq!(cut("one two three", 9), "one two…");
        assert_eq!(cut("short", 9), "short");
        assert_eq!(cut("Ünïcödé wörds hëre", 10), "Ünïcödé…");
    }
}
