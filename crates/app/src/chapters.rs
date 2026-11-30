//! Chapters and their digests at a map's end (S052): the map's links and events are brought into
//! their chapters, and each chapter whose text changed has its digest written again by the map's
//! chat model. A chapter whose text is as it was makes no call. A digest a stop, a lost host or the
//! month's budget kept from its call stays owed, and is served stale, until a later map writes it; so
//! does one whose reply held no digest, which is never kept among the saved replies.

use cc_catalogue::Entry;
use cc_codex::Codex;
use cc_graph::Graph;
use cc_store::ProjectStore;
use serde_json::Value;

use crate::Result;
use crate::wiki_told::{PageState, Told};
use crate::work::{codex_error, graph_error};

/// What the model is told when it writes a chapter's digest.
pub(crate) const DIGEST_INSTRUCTIONS: &str = "You write the digest of one chapter of a project's map, so that someone planning a question about the project knows what the chapter holds and whether to read it.

The chapter is given as JSON lines, one event or one link each, every line under its handle in \"id\", such as c3.12. A link has the two things it joins, its type, the reason it holds and the passages it quotes.

In two to four plain sentences say what the chapter covers and when, who and what is at its centre, and how its steps connect. Name a link or an event by its handle in square brackets, such as [c3.12], where that helps a reader find it; use only handles the chapter gives.

Say only what the chapter's lines say. A digest is a map, never evidence: add no fact, no judgement and no conclusion of your own.";

const NO_DIGEST: &str = "The model's reply held no digest.";

/// What a map did to the project's chapters and their digests.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChapterReport {
    /// The chapters that hold something.
    pub chapters: usize,
    /// Links and events placed this time; none of them was placed before, and none placed moved.
    pub placed: usize,
    /// Digests written, each because its chapter's text changed or it had none.
    pub written: usize,
    /// Chapters whose text is as it was when their digest was written: no call was made.
    pub unchanged: usize,
    /// Chapters whose digest could not be written, with why; tried again next time.
    pub failed: Vec<(i64, String)>,
    /// Chapters whose digest waits for a later map: this one was stopped, lost its host or reached
    /// the month's budget first.
    pub waiting: usize,
    /// Handles the digests named that their chapter does not hold, taken out.
    pub handles_dropped: usize,
}

impl ChapterReport {
    pub fn words(&self) -> String {
        if self.chapters == 0 {
            return "Chapters: none, as the map holds no link or event.".into();
        }
        let mut s = format!(
            "Chapters: {}, {} newly placed. Digests: {} written, {} unchanged",
            self.chapters,
            match self.placed {
                1 => "1 link or event".to_string(),
                n => format!("{n} links and events"),
            },
            self.written,
            self.unchanged
        );
        if !self.failed.is_empty() {
            s.push_str(&format!(", {} not written", self.failed.len()));
        }
        if self.waiting > 0 {
            s.push_str(&format!(", {} waiting for a later map", self.waiting));
        }
        s.push('.');
        // Each digest not written is named with why, and tried again next time.
        for (n, why) in &self.failed {
            s.push_str(&format!(
                " Chapter {n}'s digest was not written: {why} It is tried again next time."
            ));
        }
        if self.handles_dropped > 0 {
            s.push_str(&format!(
                " {} a digest named {} not in its chapter and {} taken out.",
                match self.handles_dropped {
                    1 => "1 handle".to_string(),
                    n => format!("{n} handles"),
                },
                if self.handles_dropped == 1 {
                    "is"
                } else {
                    "are"
                },
                if self.handles_dropped == 1 {
                    "was"
                } else {
                    "were"
                }
            ));
        }
        s
    }
}

/// The reply a digest's call is held to. A reply too short to say what a chapter holds does not fit,
/// so it is asked for once more and, failing again, is not kept among the saved replies: the next
/// map asks afresh.
fn digest_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "required": ["summary"],
        "properties": {"summary": {"type": "string", "minLength": cc_codex::DIGEST_MIN_CHARS}}
    })
}

/// What a reply that fits the schema is told when it still holds no digest: the schema counts
/// characters, so spaces alone fit it, and so do handles the chapter does not hold, which are taken
/// out. Such a reply is held to the same rule as one too short: asked once more, never kept.
const SAYS_TOO_LITTLE: &str = "`summary` should say in plain sentences what the chapter holds, \
     naming only handles the chapter gives";

/// The chapters brought up to the map, and those owed a digest, lowest first (S298): what a map
/// knows of its digests before it asks for the first.
pub(crate) struct ChaptersDue {
    report: ChapterReport,
    pub(crate) due: Vec<cc_graph::ChapterText>,
}

/// Brings the chapters up to the map, deletes the digests of chapters that hold nothing any more,
/// and gives the chapters owed a digest. No model is asked.
pub(crate) fn chapters_due(store: &ProjectStore, codex: &Codex<'_>) -> Result<ChaptersDue> {
    let graph = Graph::new(store).map_err(graph_error)?;
    let sync = graph.sync_chapters().map_err(graph_error)?;
    codex.clear_digests().map_err(codex_error)?;
    let chapters = graph.chapters().map_err(graph_error)?.len();
    let due = codex.digests_due().map_err(codex_error)?;
    Ok(ChaptersDue {
        report: ChapterReport {
            chapters,
            placed: sync.placed,
            unchanged: chapters - due.len(),
            ..ChapterReport::default()
        },
        due,
    })
}

/// Writes each digest that is owed, lowest chapter first, telling each as it is asked for, written
/// or not written with why (S298). `call` asks the map's chat model (instructions, the chapter, the
/// reply's schema, and what else a reply that fits it must pass) and gives its reply. The digests
/// owed are asked side by side (S331): `may_ask` is asked once, before them all, and when it gives
/// why not they all wait, each told so. A digest
/// whose call or reply fails is counted, not fatal: the chapter stays owed.
pub(crate) async fn write_digests(
    codex: &Codex<'_>,
    run: &str,
    model: &str,
    due: ChaptersDue,
    call: impl AsyncFn(&str, &str, &Value, cc_models::Fits<'_>) -> std::result::Result<String, Entry>,
    may_ask: &dyn Fn() -> Result<Option<String>>,
    told: Told<'_>,
) -> Result<ChapterReport> {
    let ChaptersDue { mut report, due } = due;
    let schema = digest_schema();
    // The digests left wait for a later map, each told why.
    let waits = |report: &mut ChapterReport, chapter: &cc_graph::ChapterText, why: &str| {
        report.waiting += 1;
        told(
            &cc_codex::digest_path(chapter.summary.n),
            PageState::NotWritten(format!("Its digest waits for a later map: {why}")),
        );
    };
    if let Some(why) = may_ask()? {
        for chapter in &due {
            waits(&mut report, chapter, &why);
        }
        return Ok(report);
    }
    // Every digest owed is asked at once (S331), each told as being written before its call; the
    // host's own slots hold the calls to what it takes. Each is then kept in the chapters' order.
    let asked = due.iter().map(async |chapter| {
        let n = chapter.summary.n;
        told(&cc_codex::digest_path(n), PageState::Writing);
        let user = format!(
            "CHAPTER {n}: {} (JSON lines, one event or one link each):\n{}\nWrite this chapter's digest.",
            chapter.summary.title, chapter.body
        );
        let says_enough = |v: &Value| -> Vec<String> {
            match v["summary"].as_str() {
                Some(s) if cc_codex::digest_says_enough(s, chapter) => Vec::new(),
                _ => vec![SAYS_TOO_LITTLE.to_string()],
            }
        };
        call(DIGEST_INSTRUCTIONS, &user, &schema, &says_enough).await
    });
    let replies = futures_util::future::join_all(asked).await;
    for (chapter, reply) in due.iter().zip(replies) {
        let n = chapter.summary.n;
        let path = cc_codex::digest_path(n);
        let sentences = match reply {
            Ok(reply) => serde_json::from_str::<Value>(&reply)
                .ok()
                .and_then(|v| v["summary"].as_str().map(str::to_string))
                .ok_or_else(|| NO_DIGEST.to_string()),
            // A call a stop or a lost host kept from being made is not a failure: it waits.
            Err(e) if e.problem == crate::work::STOPPED => {
                waits(&mut report, chapter, "the map was stopped first.");
                continue;
            }
            Err(e) => Err(e.message),
        };
        let why = match sentences.map(|s| codex.write_digest(run, chapter, &s, model)) {
            Ok(Ok(written)) => {
                report.written += 1;
                report.handles_dropped += written.handles_dropped;
                told(&path, PageState::Written);
                continue;
            }
            // Sentences that leave nothing to write are a reply that failed, as any other: the
            // chapter stays owed and the map goes on to its index.
            Ok(Err(cc_codex::CodexError::EmptyField(_))) => NO_DIGEST.to_string(),
            Ok(Err(e)) => return Err(codex_error(e)),
            Err(why) => why,
        };
        told(
            &path,
            PageState::NotWritten(format!("Its digest was not written: {why}")),
        );
        report.failed.push((n, why));
    }
    Ok(report)
}
