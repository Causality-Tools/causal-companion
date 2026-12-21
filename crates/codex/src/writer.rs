//! The Wiki's writers, each owning the paths it writes and replaces, and the pages written from rows:
//! a source page per document and an extraction page per extracted document.

use std::collections::BTreeMap;

use cc_ingest::{DocState, Document};

use crate::{Basis, Codex, Page, Result, SECTION_BUDGET};

/// The Wiki's tables of a map's work: the overviews a model wrote for the Wiki run, each kept while
/// the question it answers is as it was. A map made again from scratch (S486) asks again.
const MAP_TABLES: &[&str] = &["codex_wiki_overview"];

/// Who writes a page. Each writer owns its paths: it writes and deletes only those, so one writer
/// can never overwrite or clear another's pages. Exactly one writer builds `index.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    /// `index.md` alone.
    Index,
    /// `documents/<id>/source.md`, from ingest's rows.
    Sources,
    /// `documents/<id>/extraction.md`, from what the map stored and dropped.
    Extraction,
    /// `overview.md`, `timeline.md`, `figures.md`, `entities/` and `themes/`: the wiki run.
    Wiki,
    /// `brief.md`.
    Brief,
    /// `answers/`: verified answers.
    Answers,
    /// `outputs/`: documents the agent wrote or changed.
    Outputs,
    /// `research/`: lines of inquiry.
    Research,
    /// `chapters/`: chapter digests.
    Chapters,
    /// `harness/`: how the harness worked here.
    Harness,
    /// `reference/<module>/`: a module's Reference, rendered by the app into the person's file and
    /// never a project's ([`crate::Reference`]). A project's Wiki refuses it.
    Reference,
    /// `documents/<id>/card.md`: a document's card, made by code at map time (S477).
    Cards,
}

/// Whether `path` is one the app itself writes: one of its writers owns it. A file of the person's
/// there is copied aside and written again by the next map (S337), so it is never a page of their own
/// (ADR 0123).
pub fn app_writes(path: &str) -> bool {
    Writer::ALL.iter().any(|w| w.owns(path))
}

/// The folder of the harness's own pages, which no run is shown.
pub(crate) const HARNESS_DIR: &str = "harness/";

impl Writer {
    /// Every writer.
    pub const ALL: [Writer; 12] = [
        Writer::Index,
        Writer::Sources,
        Writer::Extraction,
        Writer::Wiki,
        Writer::Brief,
        Writer::Answers,
        Writer::Outputs,
        Writer::Research,
        Writer::Chapters,
        Writer::Harness,
        Writer::Reference,
        Writer::Cards,
    ];

    /// Whether this writer owns a path.
    pub fn owns(self, path: &str) -> bool {
        let under = |prefix: &str| {
            path.strip_prefix(prefix)
                .is_some_and(|rest| !rest.is_empty())
        };
        let document_page = |name: &str| {
            path.strip_prefix("documents/")
                .and_then(|rest| rest.strip_suffix(name))
                .and_then(|id| id.strip_suffix('/'))
                .is_some_and(|id| !id.is_empty() && !id.contains('/'))
        };
        match self {
            Writer::Index => path == crate::INDEX_PATH,
            Writer::Sources => document_page("source.md"),
            Writer::Extraction => document_page("extraction.md"),
            Writer::Cards => document_page("card.md"),
            Writer::Wiki => {
                matches!(path, "overview.md" | "timeline.md" | "figures.md")
                    || under("entities/")
                    || under("themes/")
            }
            Writer::Brief => path == "brief.md",
            Writer::Answers => under("answers/"),
            Writer::Outputs => under("outputs/"),
            Writer::Research => under("research/"),
            Writer::Chapters => under("chapters/"),
            Writer::Harness => under(HARNESS_DIR),
            Writer::Reference => path
                .strip_prefix(crate::REFERENCE_DIR)
                .and_then(|rest| rest.split_once('/'))
                .is_some_and(|(module, page)| !module.is_empty() && !page.is_empty()),
        }
    }

    /// The writer's name in plain words.
    pub fn words(self) -> &'static str {
        match self {
            Writer::Index => "index writer",
            Writer::Sources => "source page writer",
            Writer::Extraction => "extraction page writer",
            Writer::Wiki => "wiki writer",
            Writer::Brief => "brief writer",
            Writer::Answers => "answer writer",
            Writer::Outputs => "output writer",
            Writer::Research => "research writer",
            Writer::Chapters => "chapter writer",
            Writer::Harness => "harness writer",
            Writer::Reference => "Reference writer",
            Writer::Cards => "card writer",
        }
    }
}

/// What the map holds from one document, as lines ready to list: each node's name, type and date, and
/// each link's ends, type and reason. [`crate::gather_sources`] reads it from `graph`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Extracted {
    pub nodes: Vec<String>,
    pub links: Vec<String>,
}

/// The rows a source page is written from: a document as ingest lists it and the size of its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRow {
    pub document: Document,
    /// Characters of parsed text, when any was read.
    pub chars: Option<usize>,
    /// Pages of parsed text, when any was read.
    pub pages: Option<usize>,
    /// What the map holds from it; `None` when it was not gathered.
    pub extracted: Option<Extracted>,
    /// Its summary (S125), given by the caller; `None` when it has none yet.
    pub summary: Option<SourceSummary>,
}

/// A document's summary on its source page: each sentence with the characters of the passage it
/// rests on, the sentences left out, or why it could not be summarised.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SourceSummary {
    pub sentences: Vec<(String, usize, usize)>,
    pub dropped: usize,
    pub problem: Option<String>,
}

/// The rows an extraction page is written from: what extraction stored for a document and what it
/// dropped, counted by reason.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtractionRow {
    pub doc_id: String,
    pub path: String,
    pub nodes_written: usize,
    pub links_written: usize,
    /// Drops by reason, as the extractor counts them.
    pub dropped: BTreeMap<String, usize>,
}

/// A source page's path.
pub(crate) fn source_path(doc_id: &str) -> String {
    format!("{}/{doc_id}/source.md", crate::DOCUMENTS_FOLDER)
}

/// An extraction page's path.
pub(crate) fn extraction_path(doc_id: &str) -> String {
    format!("{}/{doc_id}/extraction.md", crate::DOCUMENTS_FOLDER)
}

/// The path of a document's card page, which the fast map writes (S477) in place of an
/// extraction page.
pub fn card_path(doc_id: &str) -> String {
    format!("{}/{doc_id}/card.md", crate::DOCUMENTS_FOLDER)
}

fn listed(out: &mut String, what: &str, lines: &[String]) {
    out.push_str(&format!("- {}:\n", count(lines.len(), what)));
    for l in lines.iter().take(SECTION_BUDGET) {
        out.push_str(&format!("  - {l}\n"));
    }
    if lines.len() > SECTION_BUDGET {
        out.push_str(&format!(
            "  - … and {} more, not shown.\n",
            lines.len() - SECTION_BUDGET
        ));
    }
}

pub(crate) fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// A source page's body, from its rows alone.
pub(crate) fn source_body(row: &SourceRow) -> String {
    let d = &row.document;
    let mut out = format!("# {}\n\n", d.path);
    // A page read from the web leads with where it came from (S080).
    if let Some(from) = &d.fetched {
        out.push_str(
            "- Read during research: a page read from the web and kept in the project, not a file of \
             its folders. It is Public, and its words are the web's.\n",
        );
        out.push_str(&format!("- Address: {}\n", d.path));
        if !from.host.is_empty() {
            out.push_str(&format!("- Host: {}\n", from.host));
        }
        if !from.at_words.is_empty() {
            out.push_str(&format!("- Fetched: {}.\n", from.at_words));
        }
        match &from.query {
            Some(q) => out.push_str(&format!("- Found by the search: \"{q}\".\n")),
            None => out.push_str("- Found by: no search; its address was given.\n"),
        }
        for other in &from.also_at {
            out.push_str(&format!(
                "- Also read, with the same content, at: {other}\n"
            ));
        }
    }
    let kind = if d.kind.is_empty() {
        "a file with no extension".to_string()
    } else if d.fetched.is_some() && d.kind.contains('/') {
        format!("a file of type {}", d.kind)
    } else {
        format!("a .{} file", d.kind)
    };
    out.push_str(&format!("- Kind: {kind}.\n"));
    match &d.date {
        Some(date) => out.push_str(&format!("- Date: {date}.\n")),
        None => out.push_str("- Date: none stated.\n"),
    }
    match (row.chars, row.pages) {
        (Some(c), Some(p)) => out.push_str(&format!(
            "- Size: {} of text, {}.\n",
            count(c, "character"),
            count(p, "page")
        )),
        (Some(c), None) => out.push_str(&format!("- Size: {} of text.\n", count(c, "character"))),
        _ => out.push_str("- Size: no text was read.\n"),
    }
    let problem = d.problem.as_deref();
    let read = match d.state {
        DocState::Parsed => "- Read: in full.\n".to_string(),
        // A cap reached is said in its own words, without their "Read in part:" (S042).
        DocState::ReadInPart => format!(
            "- Read: in part, because {}.\n",
            problem
                .map(|p| p.trim_start_matches("Read in part: ").trim_end_matches('.'))
                .unwrap_or("not all of it could be read")
        ),
        DocState::Unreadable => format!(
            "- Read: not read, because {}.\n",
            problem.unwrap_or("no parser could read it")
        ),
        DocState::Missing => {
            "- Read: its file is gone; the text as last read is kept.\n".to_string()
        }
    };
    out.push_str(&read);
    if let Some(note) = &d.note {
        out.push_str(&format!("- Note: {note}.\n"));
    }
    if let Some(s) = &row.summary {
        out.push_str("\n## Summary\n\n");
        match &s.problem {
            Some(why) => out.push_str(&format!(
                "Not summarised: {why} Try again by mapping it again.\n"
            )),
            None => {
                for (text, start, end) in &s.sentences {
                    out.push_str(&format!("- {text} (characters {start}–{end})\n"));
                }
                if s.dropped > 0 {
                    out.push_str(&format!(
                        "\n{} left out: the passage it rested on is not in the text.\n",
                        count(s.dropped, "sentence")
                    ));
                }
            }
        }
    }
    out.push_str("\n## Taken into the map\n\n");
    if d.fetched.is_some() {
        // The map extracts the folders' files; a page read is cited from its text alone.
        out.push_str(
            "Nothing: a page read during research is cited, not extracted into the map.\n",
        );
        return out;
    }
    match &row.extracted {
        Some(x) if !x.nodes.is_empty() || !x.links.is_empty() => {
            listed(&mut out, "node", &x.nodes);
            listed(&mut out, "link", &x.links);
        }
        _ if d.state == DocState::Unreadable => {
            out.push_str("Nothing: it was not read.\n");
        }
        Some(_) => out.push_str("Nothing yet: no node or link in the map cites it.\n"),
        None => out.push_str("Not listed: what the map took from it was not gathered.\n"),
    }
    out
}

/// An extraction page's body, from its rows alone.
pub(crate) fn extraction_body(row: &ExtractionRow) -> String {
    let mut out = format!("# What was taken from {}\n\n", row.path);
    out.push_str(&format!(
        "- Written to the map: {} and {}.\n",
        count(row.nodes_written, "node"),
        count(row.links_written, "link")
    ));
    let total: usize = row.dropped.values().sum();
    if total == 0 {
        out.push_str("- Dropped: nothing.\n");
    } else {
        out.push_str(&format!(
            "- Dropped: {}, by reason:\n",
            count(total, "item")
        ));
        for (reason, n) in &row.dropped {
            out.push_str(&format!("  - {}: {n}\n", reason.replace('_', " ")));
        }
    }
    out
}

impl SourceRow {
    /// Where the document's source page is written, and its title: the document's path.
    pub fn page(&self) -> (String, String) {
        (source_path(&self.document.id), self.document.path.clone())
    }
}

impl ExtractionRow {
    /// Where the document's extraction page is written, and its title.
    pub fn page(&self) -> (String, String) {
        (
            extraction_path(&self.doc_id),
            format!("Extraction of {}", self.path),
        )
    }
}

impl Codex<'_> {
    /// Writes one document's source page and gives its path; every other source page is left as it
    /// is. For a document kept between maps, such as a page read from the web (S080), and for a map
    /// writing its pages one at a time (S298).
    pub fn write_source(&self, run: &str, row: &SourceRow) -> Result<String> {
        let d = &row.document;
        let (path, title) = row.page();
        self.write(
            Writer::Sources,
            &Page {
                path: path.clone(),
                title,
                description: format!(
                    "What {} is, whether it was read, and what the map took from it.",
                    d.path
                ),
                body_md: source_body(row),
                written_by_run: run.to_string(),
                as_of: String::new(),
                basis: Basis::DocumentAlone(d.id.clone()),
                written_at: String::new(),
                stale: None,
                annotations: Vec::new(),
            },
        )?;
        Ok(path)
    }

    /// Writes a source page for every row, including documents that were not read, and deletes the
    /// source pages of documents no longer listed. Returns how many pages it wrote.
    pub fn write_sources(&self, run: &str, rows: &[SourceRow]) -> Result<usize> {
        let mut keep = Vec::new();
        for row in rows {
            keep.push(self.write_source(run, row)?);
        }
        self.clear_sources(&keep)?;
        Ok(keep.len())
    }

    /// Deletes the source pages of documents no longer listed: every one not in `keep`.
    pub fn clear_sources(&self, keep: &[String]) -> Result<usize> {
        self.clear(Writer::Sources, keep)
    }

    /// Deletes every page a map wrote, for a map made again from scratch (S486): the cards, the
    /// extraction pages, the chapters' digests, the Wiki run's and the living Wiki's pages, and the
    /// source pages but those of pages read from the web, which a question kept. The index stays for
    /// the map to write again. A page the person edited stays, as every clear leaves it (ADR 0121),
    /// and so does every page of theirs, the answers', the outputs' and the lines of inquiry's.
    /// Says how many went.
    pub fn clear_map(&self) -> Result<usize> {
        let fetched: Vec<String> = cc_ingest::documents(self.store)?
            .into_iter()
            .filter(|d| d.fetched.is_some())
            .map(|d| source_path(&d.id))
            .collect();
        let mut gone = self.clear(Writer::Sources, &fetched)?;
        for by in [
            Writer::Cards,
            Writer::Extraction,
            Writer::Chapters,
            Writer::Wiki,
        ] {
            gone += self.clear(by, &[])?;
        }
        self.store.empty(MAP_TABLES)?;
        Ok(gone)
    }

    /// Whether a document has an extraction page yet.
    pub fn has_extraction_page(&self, doc_id: &str) -> Result<bool> {
        Ok(self.page(&extraction_path(doc_id))?.is_some())
    }

    /// Writes one document's extraction page and gives its path; every other is left as it is.
    pub fn write_extraction_page(&self, run: &str, row: &ExtractionRow) -> Result<String> {
        let (path, title) = row.page();
        self.write(
            Writer::Extraction,
            &Page {
                path: path.clone(),
                title,
                description: format!(
                    "What extraction wrote to the map from {} and what it dropped, with why.",
                    row.path
                ),
                body_md: extraction_body(row),
                written_by_run: run.to_string(),
                as_of: String::new(),
                basis: Basis::DocumentAlone(row.doc_id.clone()),
                written_at: String::new(),
                stale: None,
                annotations: Vec::new(),
            },
        )?;
        Ok(path)
    }

    /// Writes an extraction page for each document extracted. Pages of documents not in `rows` are
    /// kept: extraction runs document by document. Returns how many pages it wrote.
    pub fn write_extraction(&self, run: &str, rows: &[ExtractionRow]) -> Result<usize> {
        for row in rows {
            self.write_extraction_page(run, row)?;
        }
        Ok(rows.len())
    }
}
