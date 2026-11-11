//! Short handles (`N3`, `E12`, `ev_4`, `P2`, `out_1`) for what a run is shown, and the handle book that mints
//! them. A model only ever sees handles, never raw keys: one book per run, so `E12` means one connection
//! throughout. The host maps a handle back to its key through the book.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What a handle points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandleKind {
    /// A node of the causal graph: `N3`.
    Node,
    /// An edge of the causal graph: `E12`.
    Edge,
    /// An evidence span in a document: `ev_4`.
    Evidence,
    /// A Codex page: `P2`. Shown to orient, never citable.
    Page,
    /// What a command wrote when it ran: `out_1` (S073). It shows a change worked, so a change's
    /// delivery cites it; it is never a source for an answer or a document.
    Output,
}

impl HandleKind {
    fn prefix(self) -> &'static str {
        match self {
            HandleKind::Node => "N",
            HandleKind::Edge => "E",
            HandleKind::Evidence => "ev_",
            HandleKind::Page => "P",
            HandleKind::Output => "out_",
        }
    }
}

/// A short handle as written in a prompt or by a model. It holds whatever text was written, so a claim
/// that cites a raw key or a page path can still be read and refused by the verifier.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Handle(String);

/// What a written citation turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Written {
    /// A well-formed handle of this kind.
    Handle(HandleKind),
    /// A raw edge key (`from|type|to`): never a citation, even if the edge exists.
    RawKey,
    /// A page path (`reference/x.md`): never a citation.
    PagePath,
    /// Anything else.
    NotAHandle,
}

impl Handle {
    fn minted(kind: HandleKind, n: u32) -> Self {
        Handle(format!("{}{n}", kind.prefix()))
    }

    /// Reads a citation as the model wrote it, trimmed. Never fails: [`Handle::written`] says what it is.
    pub fn parse(text: &str) -> Self {
        Handle(text.trim().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The kind of handle this is, if it is a well-formed one.
    pub fn kind(&self) -> Option<HandleKind> {
        match self.written() {
            Written::Handle(k) => Some(k),
            _ => None,
        }
    }

    /// What this citation is: a handle of some kind, a raw key, a page path or neither.
    pub fn written(&self) -> Written {
        let s = self.0.as_str();
        let digits = |rest: &str| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
        for kind in [HandleKind::Evidence, HandleKind::Output] {
            if let Some(rest) = s.strip_prefix(kind.prefix())
                && digits(rest)
            {
                return Written::Handle(kind);
            }
        }
        for kind in [HandleKind::Node, HandleKind::Edge, HandleKind::Page] {
            if let Some(rest) = s.strip_prefix(kind.prefix())
                && digits(rest)
            {
                return Written::Handle(kind);
            }
        }
        if s.contains('|') {
            Written::RawKey
        } else if s.contains('/') || s.ends_with(".md") {
            Written::PagePath
        } else {
            Written::NotAHandle
        }
    }
}

impl std::fmt::Display for Handle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Mints handles for keys and resolves them back. Deterministic: the same keys in the same order get
/// the same handles, and minting a key twice returns its first handle.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "BookRows", into = "BookRows")]
pub struct HandleBook {
    by_key: BTreeMap<(HandleKind, String), Handle>,
    by_handle: BTreeMap<Handle, (HandleKind, String)>,
    counts: BTreeMap<HandleKind, u32>,
    order: Vec<Handle>,
}

/// One row of the book as it is written to a run's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookRow {
    pub handle: Handle,
    pub kind: HandleKind,
    pub key: String,
}

#[derive(Serialize, Deserialize)]
#[serde(transparent)]
struct BookRows(Vec<BookRow>);

impl From<BookRows> for HandleBook {
    fn from(rows: BookRows) -> Self {
        let mut book = HandleBook::default();
        for row in rows.0 {
            book.insert(row.handle, row.kind, row.key);
        }
        book
    }
}

impl From<HandleBook> for BookRows {
    fn from(book: HandleBook) -> Self {
        BookRows(book.rows())
    }
}

impl HandleBook {
    pub fn new() -> Self {
        Self::default()
    }

    /// A book holding these rows, as an earlier run of the same chat left them. Minting goes on
    /// from the highest handle of each kind.
    pub fn from_rows(rows: Vec<BookRow>) -> Self {
        BookRows(rows).into()
    }

    /// The handle for this key, minting the next one of its kind if the key is new.
    pub fn mint(&mut self, kind: HandleKind, key: &str) -> Handle {
        if let Some(h) = self.by_key.get(&(kind, key.to_string())) {
            return h.clone();
        }
        let n = self.counts.get(&kind).copied().unwrap_or(0) + 1;
        let handle = Handle::minted(kind, n);
        self.insert(handle.clone(), kind, key.to_string());
        handle
    }

    fn insert(&mut self, handle: Handle, kind: HandleKind, key: String) {
        let n = handle
            .as_str()
            .strip_prefix(kind.prefix())
            .and_then(|d| d.parse::<u32>().ok())
            .unwrap_or(0);
        let count = self.counts.entry(kind).or_insert(0);
        *count = (*count).max(n);
        self.by_key.insert((kind, key.clone()), handle.clone());
        self.by_handle.insert(handle.clone(), (kind, key));
        self.order.push(handle);
    }

    /// The kind and key a handle stands for, if this book minted it.
    pub fn resolve(&self, handle: &Handle) -> Option<(HandleKind, &str)> {
        self.by_handle
            .get(handle)
            .map(|(k, key)| (*k, key.as_str()))
    }

    /// The handle already minted for this key, if any.
    pub fn handle_for(&self, kind: HandleKind, key: &str) -> Option<&Handle> {
        self.by_key.get(&(kind, key.to_string()))
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Every handle with its key, in the order minted.
    pub fn rows(&self) -> Vec<BookRow> {
        self.order
            .iter()
            .filter_map(|h| {
                self.by_handle.get(h).map(|(kind, key)| BookRow {
                    handle: h.clone(),
                    kind: *kind,
                    key: key.clone(),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_are_minted_per_kind_and_reused_for_the_same_key() {
        let mut book = HandleBook::new();
        assert_eq!(book.mint(HandleKind::Node, "n-a").as_str(), "N1");
        assert_eq!(book.mint(HandleKind::Edge, "a|CAUSED|b").as_str(), "E1");
        assert_eq!(book.mint(HandleKind::Node, "n-b").as_str(), "N2");
        assert_eq!(book.mint(HandleKind::Evidence, "span-9").as_str(), "ev_1");
        assert_eq!(book.mint(HandleKind::Page, "reference/x.md").as_str(), "P1");
        assert_eq!(book.mint(HandleKind::Output, "ls #ab12").as_str(), "out_1");
        assert_eq!(book.mint(HandleKind::Node, "n-a").as_str(), "N1");
        assert_eq!(
            book.resolve(&Handle::parse("E1")),
            Some((HandleKind::Edge, "a|CAUSED|b"))
        );
        assert_eq!(book.resolve(&Handle::parse("E9")), None);
    }

    #[test]
    fn a_written_citation_is_classified() {
        assert_eq!(
            Handle::parse(" ev_12 ").written(),
            Written::Handle(HandleKind::Evidence)
        );
        assert_eq!(Handle::parse("N3").kind(), Some(HandleKind::Node));
        assert_eq!(Handle::parse("a|CAUSED|b").written(), Written::RawKey);
        assert_eq!(
            Handle::parse("practice/notes.md").written(),
            Written::PagePath
        );
        assert_eq!(Handle::parse("Nope").written(), Written::NotAHandle);
        assert_eq!(Handle::parse("ev_").written(), Written::NotAHandle);
        assert_eq!(Handle::parse("out_3").kind(), Some(HandleKind::Output));
        assert_eq!(Handle::parse("out_").written(), Written::NotAHandle);
        assert_eq!(Handle::parse("out_x").written(), Written::NotAHandle);
    }

    #[test]
    fn the_book_round_trips_through_json() {
        let mut book = HandleBook::new();
        book.mint(HandleKind::Node, "x");
        book.mint(HandleKind::Evidence, "y");
        let json = serde_json::to_string(&book).unwrap_or_default();
        let back: HandleBook = serde_json::from_str(&json).unwrap_or_default();
        assert_eq!(back, book);
        let mut back = back;
        assert_eq!(back.mint(HandleKind::Node, "z").as_str(), "N2");
    }
}
