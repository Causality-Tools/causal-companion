//! Annotations: a person's typed acts beside a page (S057), never edits to it.
//!
//! An annotation is kept in its own table, keyed by the page's path, so writing a page again, or clearing
//! and rewriting it, leaves every annotation where it was; a read of the page appends them. Each carries
//! its act, its author, when it was made and its text: a dispute without its reason is refused.

use crate::{Codex, CodexError, Result, check_path};

/// What an annotation does to the page or finding it sits beside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    /// The person agrees with it.
    Confirm,
    /// The person disagrees with it, and says why.
    Dispute,
    /// The person adds what it does not say.
    Explain,
    /// The person sets it aside.
    Exclude,
    /// A note with no judgement.
    Note,
}

impl Act {
    /// Every act, in the order the person is offered them.
    pub const ALL: [Act; 5] = [
        Act::Confirm,
        Act::Dispute,
        Act::Explain,
        Act::Exclude,
        Act::Note,
    ];

    /// The act's word, as stored.
    pub fn word(self) -> &'static str {
        match self {
            Act::Confirm => "confirm",
            Act::Dispute => "dispute",
            Act::Explain => "explain",
            Act::Exclude => "exclude",
            Act::Note => "note",
        }
    }

    /// The act a stored word names; an unknown word is refused.
    pub fn parse(word: &str) -> Result<Self> {
        Act::ALL
            .into_iter()
            .find(|a| a.word() == word)
            .ok_or_else(|| CodexError::UnknownAct(word.to_string()))
    }
}

/// One annotation, as a read of its page returns it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Annotation {
    /// The page it sits beside.
    pub path: String,
    /// The finding on the page it is about, when it is about one rather than the whole page.
    pub target: Option<String>,
    pub act: Act,
    /// Who made it.
    pub author: String,
    /// What it says: for a dispute, the stated reason.
    pub text: String,
    /// When it was made, an ISO 8601 UTC date and time from the caller ([`Codex::at`]).
    pub at: String,
}

impl Codex<'_> {
    /// Keeps an annotation beside the page at `path` (or a finding on it, `target`), made by `author`
    /// at this Codex's time ([`Codex::at`]), and returns it. The page must exist; the text must say
    /// something, so a dispute always carries its reason. The page itself is not touched.
    pub fn annotate(
        &self,
        path: &str,
        target: Option<&str>,
        act: Act,
        author: &str,
        text: &str,
    ) -> Result<Annotation> {
        check_path(path)?;
        let at = self.written_at.clone().unwrap_or_default();
        for (name, value) in [("author", author), ("text", text), ("time", at.as_str())] {
            if value.trim().is_empty() {
                return Err(CodexError::EmptyAnnotation(name));
            }
        }
        if self.page_alone(path)?.is_none() {
            return Err(CodexError::NoPage(path.to_string()));
        }
        let target = target.map(str::trim).filter(|t| !t.is_empty());
        self.store.db().exec(
            "INSERT INTO codex_annotation (path, target, act, author, text, at)
             VALUES (?, ?, ?, ?, ?, ?)",
            &[
                path.into(),
                target.into(),
                act.word().into(),
                author.trim().into(),
                text.trim().into(),
                at.as_str().into(),
            ],
        )?;
        Ok(Annotation {
            path: path.to_string(),
            target: target.map(str::to_string),
            act,
            author: author.trim().to_string(),
            text: text.trim().to_string(),
            at,
        })
    }

    /// Every annotation beside the page at `path`, oldest first.
    pub fn annotations(&self, path: &str) -> Result<Vec<Annotation>> {
        self.store
            .db()
            .rows(
                "SELECT path, target, act, author, text, at FROM codex_annotation
                 WHERE path = ? ORDER BY id",
                &[path.into()],
            )?
            .iter()
            .map(|r| {
                Ok(Annotation {
                    path: r.text(0)?.to_string(),
                    target: r.opt_text(1)?.map(str::to_string),
                    act: Act::parse(r.text(2)?)?,
                    author: r.text(3)?.to_string(),
                    text: r.text(4)?.to_string(),
                    at: r.text(5)?.to_string(),
                })
            })
            .collect()
    }
}
