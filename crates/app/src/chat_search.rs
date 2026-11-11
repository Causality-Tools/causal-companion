//! Search across chats (S115): full-text over each project's chat, its turns' questions and answers, by
//! the project's own FTS5 index, in one project or across all of them by reading each project's file in
//! turn. A chat's title is its line's first question. A Private project that is not the one open shows
//! its title and name only: no turn, no question and no words of its answer leave its file into the hit.

use crate::{App, AppError, Result};
use cc_catalogue::Catalogued;
use cc_store::{ProjectEntry, ProjectStore, StoreError, Val};
use std::collections::{BTreeMap, BTreeSet};

/// The chat's index (S115): each turn's question, and its answer's claims and caveats, by the turn's id;
/// filled from the turns already kept, and kept up to date as each turn is kept or removed.
pub(crate) const FTS_STEP: &str = "CREATE VIRTUAL TABLE chat_fts USING fts5(
    question,
    answer,
    tokenize = 'unicode61 remove_diacritics 2'
);
INSERT INTO chat_fts (rowid, question, answer)
    SELECT id, coalesce(json_extract(turn, '$.turn.task'), ''), coalesce((
        SELECT group_concat(v, ' ') FROM (
            SELECT json_extract(c.value, '$.text') AS v FROM json_each(chat_turn.turn, '$.turn.claims') AS c
            UNION ALL
            SELECT k.value AS v FROM json_each(chat_turn.turn, '$.turn.caveats') AS k
        )), '')
    FROM chat_turn;
CREATE TRIGGER chat_fts_kept AFTER INSERT ON chat_turn BEGIN
    INSERT INTO chat_fts (rowid, question, answer) VALUES (
        new.id,
        coalesce(json_extract(new.turn, '$.turn.task'), ''),
        coalesce((
            SELECT group_concat(v, ' ') FROM (
                SELECT json_extract(c.value, '$.text') AS v FROM json_each(new.turn, '$.turn.claims') AS c
                UNION ALL
                SELECT k.value AS v FROM json_each(new.turn, '$.turn.caveats') AS k
            )), '')
    );
END;
CREATE TRIGGER chat_fts_gone AFTER DELETE ON chat_turn BEGIN
    DELETE FROM chat_fts WHERE rowid = old.id;
END;";

/// At most this many hits are read from one project.
pub const HITS_PER_PROJECT: usize = 20;

/// Where a search looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatScope<'a> {
    /// The one project, by its id.
    Project(&'a str),
    /// Every project in the person's list.
    All,
}

/// A piece of a hit's snippet: the words that matched are `hit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnippetPart {
    pub text: String,
    pub hit: bool,
}

/// One hit of a search across chats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatHit {
    /// The project's id and name, and whether it is Private.
    pub project: String,
    pub name: String,
    pub private: bool,
    /// The chat's title: the first question of the line the hit is on.
    pub title: String,
    /// The turn the hit is in, to open the chat at; none for a Private project not open.
    pub turn: Option<u32>,
    /// That turn's question; none for a Private project not open.
    pub question: Option<String>,
    /// The words around what matched; empty for a Private project not open.
    pub snippet: Vec<SnippetPart>,
}

impl ChatHit {
    /// True when the hit is a Private project's, shown by its title only until it is opened.
    pub fn title_only(&self) -> bool {
        self.turn.is_none()
    }
}

/// A project a search could not read, and why in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsearched {
    pub project: String,
    pub name: String,
    pub why: String,
}

/// What a search across chats found: its hits, the open project's first, and each project it could not
/// read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatSearch {
    pub hits: Vec<ChatHit>,
    pub unsearched: Vec<Unsearched>,
}

/// The person's words as an FTS5 query: each word quoted, so nothing they type is read as FTS5's own
/// syntax, and matched as the start of a word; every word must match. None when no word is left.
pub fn fts_query(words: &str) -> Option<String> {
    let terms: Vec<String> = words
        .split_whitespace()
        .map(|w| w.replace('"', ""))
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .map(|w| format!("\"{w}\"*"))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

const MARK_ON: char = '\u{2}';
const MARK_OFF: char = '\u{3}';

/// A snippet FTS5 marked with [`MARK_ON`] and [`MARK_OFF`], in parts.
fn parts(marked: &str) -> Vec<SnippetPart> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut hit = false;
    for c in marked.chars() {
        if c == MARK_ON || c == MARK_OFF {
            if !text.is_empty() {
                out.push(SnippetPart {
                    text: std::mem::take(&mut text),
                    hit,
                });
            }
            hit = c == MARK_ON;
        } else {
            text.push(c);
        }
    }
    if !text.is_empty() {
        out.push(SnippetPart { text, hit });
    }
    out
}

/// Whether the file holds the chat's index: a file opened only to read, and not opened by this version
/// of the app since, has none.
fn has_index(store: &ProjectStore) -> Result<bool> {
    Ok(!store
        .db()
        .rows(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'chat_fts'",
            &[],
        )?
        .is_empty())
}

/// The hits in one project's chat, best first.
fn search_in(store: &ProjectStore, entry: &ProjectEntry, query: &str) -> Result<Vec<ChatHit>> {
    let found = store.db().rows(
        "SELECT rowid, snippet(chat_fts, -1, char(2), char(3), '…', 16) FROM chat_fts
         WHERE chat_fts MATCH ?1 ORDER BY rank LIMIT ?2",
        &[
            query.into(),
            Val::Int(i64::try_from(HITS_PER_PROJECT).unwrap_or(20)),
        ],
    )?;
    if found.is_empty() {
        return Ok(Vec::new());
    }
    // Each turn's parent and question, for the title of its line.
    let mut turns: BTreeMap<u32, (Option<u32>, String)> = BTreeMap::new();
    for r in store.db().rows(
        "SELECT id, parent, coalesce(json_extract(turn, '$.turn.task'), '') FROM chat_turn",
        &[],
    )? {
        let id = u32::try_from(r.int(0)?).unwrap_or(0);
        let parent = r.opt_int(1)?.and_then(|p| u32::try_from(p).ok());
        turns.insert(id, (parent, r.text(2)?.to_string()));
    }
    let title_of = |turn: u32| -> String {
        let mut at = turn;
        let mut seen = BTreeSet::new();
        while let Some(parent) = turns.get(&at).and_then(|(p, _)| *p) {
            if !seen.insert(at) || !turns.contains_key(&parent) {
                break;
            }
            at = parent;
        }
        turns.get(&at).map(|(_, q)| q.clone()).unwrap_or_default()
    };
    let mut hits = Vec::new();
    for r in &found {
        let turn = u32::try_from(r.int(0)?).unwrap_or(0);
        hits.push(ChatHit {
            project: entry.id.clone(),
            name: entry.name.clone(),
            private: entry.private,
            title: title_of(turn),
            turn: Some(turn),
            question: turns.get(&turn).map(|(_, q)| q.clone()),
            snippet: parts(r.text(1)?),
        });
    }
    Ok(hits)
}

/// A Private project's hits as shown while it is not open: one per title, the title and project only.
fn titles_only(hits: Vec<ChatHit>) -> Vec<ChatHit> {
    let mut seen = BTreeSet::new();
    hits.into_iter()
        .filter(|h| seen.insert(h.title.clone()))
        .map(|h| ChatHit {
            turn: None,
            question: None,
            snippet: Vec::new(),
            ..h
        })
        .collect()
}

impl App {
    /// Searches the person's chats for `words` (S115), in one project or all of them, `opened` being the
    /// project the window has open. Each project's file is opened in turn and its chat's index made if
    /// it has none yet; one another app holds is read without its lock. A hit names its project, its
    /// chat's title, its turn and the words around what matched; a Private project that is not `opened`
    /// gives its title and name only. A project that cannot be read is named with why, and the search
    /// goes on.
    pub fn search_chats(
        &self,
        words: &str,
        scope: ChatScope<'_>,
        opened: Option<&str>,
    ) -> Result<ChatSearch> {
        let Some(query) = fts_query(words) else {
            return Ok(ChatSearch::default());
        };
        let mut projects = self.projects()?;
        if let ChatScope::Project(id) = scope {
            projects.retain(|p| p.id == id);
            if projects.is_empty() {
                return Err(AppError::Store(StoreError::NoSuchProject(id.to_string())));
            }
        }
        // The open project's hits come first; then each other project's, in the list's order.
        projects.sort_by_key(|p| Some(p.id.as_str()) != opened);
        let mut out = ChatSearch::default();
        for p in &projects {
            match self.search_one(p, &query) {
                Ok(hits) if p.private && Some(p.id.as_str()) != opened => {
                    out.hits.extend(titles_only(hits));
                }
                Ok(hits) => out.hits.extend(hits),
                Err(why) => out.unsearched.push(Unsearched {
                    project: p.id.clone(),
                    name: p.name.clone(),
                    why,
                }),
            }
        }
        Ok(out)
    }

    /// One project's hits, or why it could not be searched, in words.
    fn search_one(
        &self,
        p: &ProjectEntry,
        query: &str,
    ) -> std::result::Result<Vec<ChatHit>, String> {
        let said = |e: AppError| {
            let e = e.entry();
            format!("{} {}", e.message, e.next_step).trim().to_string()
        };
        let store = match self.open_project(&p.id) {
            Ok(store) => {
                store
                    .migrate(crate::MIGRATIONS)
                    .map_err(|e| said(e.into()))?;
                store
            }
            Err(AppError::Store(StoreError::ProjectInUse { holder })) => {
                let store = self
                    .person()
                    .open_project_to_read(&p.id)
                    .map_err(|e| said(e.into()))?;
                if !has_index(&store).map_err(said)? {
                    return Err(format!(
                        "It is open in {holder}, and its chats can be searched once it has been opened here."
                    ));
                }
                store
            }
            Err(e) => return Err(said(e)),
        };
        search_in(&store, p, query).map_err(said)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_persons_words_are_quoted_for_fts5() {
        assert_eq!(
            fts_query("opening  date").as_deref(),
            Some("\"opening\"* \"date\"*")
        );
        assert_eq!(
            fts_query("\"NEAR\" OR -x*").as_deref(),
            Some("\"NEAR\"* \"OR\"* \"-x*\"*")
        );
        assert_eq!(fts_query("  - * \" "), None);
    }

    #[test]
    fn a_marked_snippet_is_split_into_parts() {
        assert_eq!(
            parts("the \u{2}opening\u{3} date"),
            [
                SnippetPart {
                    text: "the ".into(),
                    hit: false
                },
                SnippetPart {
                    text: "opening".into(),
                    hit: true
                },
                SnippetPart {
                    text: " date".into(),
                    hit: false
                },
            ]
        );
    }
}
