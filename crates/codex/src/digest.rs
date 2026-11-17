//! Chapter digests (S052): a page per chapter saying what it holds, by handle, in a few sentences a
//! model wrote from the chapter's text. The chapter's text itself is never a page: it stays in the
//! map's own table, so no verbatim passage reaches a page through it. A digest is written only when
//! its chapter's text changed, and is served stale from the moment the text changes until it is
//! written again. A map, never evidence.

use cc_graph::{ChapterSummary, ChapterText, Graph};

use crate::writer::count;
use crate::{Basis, Codex, Page, Result, Writer};

/// The most characters a digest's sentences run to.
const DIGEST_CHARS: usize = 1_200;

/// The fewest characters that say what a chapter holds (`assumption`).
pub const DIGEST_MIN_CHARS: usize = 20;

/// A chapter digest's path.
pub fn digest_path(chapter: i64) -> String {
    format!("chapters/c{chapter}.md")
}

/// The title of a chapter's digest page.
pub fn digest_title(c: &ChapterSummary) -> String {
    format!("Chapter {}: {}", c.n, c.title)
}

/// What writing one digest did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestWritten {
    pub path: String,
    /// Handles the sentences named that the chapter does not hold, taken out.
    pub handles_dropped: usize,
}

/// The dates a chapter covers, in plain words.
fn span_words(c: &ChapterSummary) -> String {
    match (&c.from, &c.to) {
        (Some(from), Some(to)) if from == to => from.clone(),
        (Some(from), Some(to)) => format!("{from} to {to}"),
        _ => "undated".into(),
    }
}

fn holds_words(c: &ChapterSummary) -> String {
    format!(
        "{} and {}",
        count(c.links, "link"),
        count(c.events, "event")
    )
}

/// A chapter as the Wiki's index lists it: its handle, what it is about, the dates it covers and its
/// size, so a planner can choose what to read.
pub(crate) fn index_line(c: &ChapterSummary) -> String {
    format!(
        "`c{}` {}: {}; {}; {} of text.",
        c.n,
        c.title,
        span_words(c),
        holds_words(c),
        count(c.chars, "character")
    )
}

/// The sentences as a page keeps them: on one line each run of spaces, no handle the chapter does not
/// hold, and no more than [`DIGEST_CHARS`], cut at a sentence's end. Gives how many handles went.
fn kept_sentences(words: &str, chapter: &ChapterText) -> (String, usize) {
    let flat = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::with_capacity(flat.len());
    let mut dropped = 0;
    let mut rest = flat.as_str();
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find(']') {
            Some(close) if is_handle(&after[..close]) => {
                if chapter.handles.contains_key(&after[..close]) {
                    out.push_str(&rest[open..open + close + 2]);
                } else {
                    dropped += 1;
                    // The space before a handle taken out goes with it.
                    if out.ends_with(' ') {
                        out.pop();
                    }
                }
                rest = &after[close + 1..];
            }
            _ => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let out = out.trim().to_string();
    if out.chars().count() <= DIGEST_CHARS {
        return (out, dropped);
    }
    let cut: String = out.chars().take(DIGEST_CHARS).collect();
    let end = cut.rfind(". ").map_or(cut.len(), |i| i + 1);
    (cut[..end].trim().to_string(), dropped)
}

/// Whether the sentences a model gave for a chapter say enough to be its digest, as a page would
/// keep them: at least [`DIGEST_MIN_CHARS`] once runs of spaces are one and the handles the chapter
/// does not hold are out. Spaces alone, or such handles alone, however long, say nothing.
pub fn digest_says_enough(sentences: &str, chapter: &ChapterText) -> bool {
    kept_sentences(sentences, chapter).0.chars().count() >= DIGEST_MIN_CHARS
}

/// Whether `s` reads as a handle: `c`, a chapter's number, a dot and a member's number.
fn is_handle(s: &str) -> bool {
    s.strip_prefix('c')
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(c, o)| {
            !c.is_empty()
                && !o.is_empty()
                && c.chars().all(|x| x.is_ascii_digit())
                && o.chars().all(|x| x.is_ascii_digit())
        })
}

/// A digest page's body: the chapter's own row, from the map, then the model's sentences.
fn digest_body(c: &ChapterSummary, sentences: &str, model: &str, dropped: usize) -> String {
    let mut out = format!("# Chapter {}: {}\n\n", c.n, c.title);
    out.push_str(
        "_A map, not a source: its sentences were written by a model from the chapter's text. Cite \
         the passages the links it names quote, never this page._\n\n",
    );
    out.push_str(&format!("- Covers: {}.\n", span_words(c)));
    out.push_str(&format!(
        "- Holds: {}, in {} of text.\n",
        holds_words(c),
        count(c.chars, "character")
    ));
    let listed = |v: &[(String, usize)]| -> String {
        v.iter()
            .map(|(k, n)| format!("{k} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !c.kinds.is_empty() {
        out.push_str(&format!("- Links by type: {}.\n", listed(&c.kinds)));
    }
    if !c.things.is_empty() {
        out.push_str(&format!("- Most linked: {}.\n", listed(&c.things)));
    }
    if let Some(of) = c.continues {
        out.push_str(&format!("- Continues chapter {of}, which was full.\n"));
    }
    out.push_str(&format!("- Written by: {model}.\n"));
    out.push_str(&format!("\n## Digest\n\n{sentences}\n"));
    if dropped > 0 {
        out.push_str(&format!(
            "\n{} it named {} not in this chapter and {} taken out.\n",
            count(dropped, "handle"),
            if dropped == 1 { "is" } else { "are" },
            if dropped == 1 { "was" } else { "were" }
        ));
    }
    out
}

impl Codex<'_> {
    /// The chapters owed a digest, lowest first: those with none, and those whose text is no longer
    /// the text their digest was written from. A chapter whose text is as it was is not listed, so it
    /// costs no model call. The chapters are read as last brought up to the map.
    pub fn digests_due(&self) -> Result<Vec<ChapterText>> {
        let written: Vec<(String, String)> = self
            .store
            .db()
            .rows(
                "SELECT path, as_of FROM codex_page WHERE basis LIKE 'chapter:%'",
                &[],
            )?
            .iter()
            .map(|r| Ok((r.text(0)?.to_string(), r.text(1)?.to_string())))
            .collect::<Result<_>>()?;
        Ok(Graph::new(self.store)?
            .chapter_texts(&[])?
            .into_iter()
            .filter(|c| {
                let path = digest_path(c.summary.n);
                !written
                    .iter()
                    .any(|(p, as_of)| *p == path && *as_of == c.summary.fingerprint)
            })
            .collect())
    }

    /// Writes a chapter's digest from the sentences a model gave for its text: the chapter's row from
    /// the map, then the sentences, without any handle the chapter does not hold. The page is marked
    /// with the fingerprint of the text it was written from. Blank sentences are refused.
    pub fn write_digest(
        &self,
        run: &str,
        chapter: &ChapterText,
        sentences: &str,
        model: &str,
    ) -> Result<DigestWritten> {
        let c = &chapter.summary;
        let (kept, handles_dropped) = kept_sentences(sentences, chapter);
        if kept.is_empty() {
            return Err(crate::CodexError::EmptyField("digest"));
        }
        let first = kept.split_inclusive(". ").next().unwrap_or(&kept).trim();
        let description = if first.chars().count() <= 160 {
            first.to_string()
        } else {
            format!("{}…", first.chars().take(159).collect::<String>())
        };
        let path = digest_path(c.n);
        self.write(
            Writer::Chapters,
            &Page {
                path: path.clone(),
                title: digest_title(c),
                description,
                body_md: digest_body(c, &kept, model, handles_dropped),
                written_by_run: run.to_string(),
                as_of: c.fingerprint.clone(),
                basis: Basis::Chapter(c.n),
                written_at: String::new(),
                stale: None,
                annotations: Vec::new(),
            },
        )?;
        Ok(DigestWritten {
            path,
            handles_dropped,
        })
    }

    /// Deletes the digests of chapters that hold nothing any more, or are no longer the project's
    /// (after it is partitioned from scratch), and gives how many went.
    pub fn clear_digests(&self) -> Result<usize> {
        let keep: Vec<String> = Graph::new(self.store)?
            .chapters()?
            .iter()
            .map(|c| digest_path(c.n))
            .collect();
        self.clear(Writer::Chapters, &keep)
    }
}

#[cfg(test)]
mod tests;
