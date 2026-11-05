//! The outbound log: everything that left this computer, and everything blocked.
//!
//! - Append-only, one entry per decision. Each entry's `hash` is an HMAC-SHA256 under the log key
//!   over the entry, and names the one before it, so an entry changed or removed without the key
//!   shows as a break.
//! - The chain is checked when the log is opened. A break (a line cut short by a crash or a full
//!   disk, or an entry changed) is reported by [`OutboundLog::breaks`] and the log goes on from the
//!   last whole entry: a damaged log never stops the app from starting.
//! - Not yet encrypted at rest (Data-at-Rest asks for it): it holds no document text, only hosts,
//!   sizes and HMACs.
//! - Allowlisted fields only: never a body, a path or a query, which can hold document text.
//!   The payload is recorded as an HMAC, so two identical payloads can be matched without
//!   either being readable.
//! - If an entry cannot be written, the call is refused ([`crate::EgressError::LogUnavailable`]).

use crate::{EgressError, Method, Purpose};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fmt;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The `prev` of the first entry in a chain.
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Whether the call went out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decision {
    Allowed,
    Blocked,
}

/// One line of the outbound log. Every field is on the allowlist; nothing here can hold
/// document text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    /// Position in the chain, from 1.
    pub seq: u64,
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// The project's id, when the call was made for one.
    pub project: Option<String>,
    pub purpose: Purpose,
    pub method: Method,
    /// `host:port` only: never the path or query.
    pub host: String,
    /// Bytes in the request body.
    pub bytes_out: u64,
    /// HMAC-SHA256 of the request body, hex.
    pub payload_hmac: String,
    pub decision: Decision,
    /// Why: `configured model host`, `public address`, or the refusal's problem type.
    pub reason: String,
    /// The previous entry's hash ([`GENESIS`] for the first).
    pub prev: String,
    /// HMAC-SHA256 under the log key over this entry with `hash` empty, hex.
    pub hash: String,
}

impl LogEntry {
    fn computed_hash(&self, key: &[u8; 32]) -> String {
        let mut unhashed = self.clone();
        unhashed.hash = String::new();
        let bytes = serde_json::to_vec(&unhashed).unwrap_or_default();
        let Ok(mut mac) = <Hmac<Sha256> as Mac>::new_from_slice(key) else {
            return String::new();
        };
        mac.update(&bytes);
        hex::encode(mac.finalize().into_bytes())
    }
}

/// Checks only that each entry names the one before it. Without the key it cannot tell a changed
/// entry: use [`verify_chain_keyed`] where the key is at hand.
pub fn verify_chain(entries: &[LogEntry]) -> Result<(), u64> {
    let mut prev = GENESIS;
    for e in entries {
        if e.prev != prev {
            return Err(e.seq);
        }
        prev = &e.hash;
    }
    Ok(())
}

/// Checks the whole chain under the log key: each entry's HMAC is right and names the one before.
/// On a break, returns the `seq` of the first bad entry.
pub fn verify_chain_keyed(entries: &[LogEntry], key: &[u8; 32]) -> Result<(), u64> {
    match chain_breaks(entries, key).first() {
        Some(b) => Err(b.seq.unwrap_or(0)),
        None => Ok(()),
    }
}

/// Entries read back with their line numbers (from 1), and the lines that could not be read.
pub type LogHistory = (Vec<(usize, LogEntry)>, Vec<LogBreak>);

/// A place where the chain does not hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogBreak {
    /// The line in the file (from 1), or the position in a memory log.
    pub line: usize,
    /// The entry's `seq`, when the line could be read.
    pub seq: Option<u64>,
    pub kind: BreakKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakKind {
    /// The line is not a whole entry: a write cut short, by a crash or a full disk.
    Unreadable,
    /// The entry's HMAC is wrong: it was changed after it was written, or under another key.
    Changed,
    /// The entry does not name the one before it: an entry is missing or out of place.
    Unlinked,
}

impl fmt::Display for LogBreak {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.kind {
            BreakKind::Unreadable => {
                "could not be read: a write was cut short, perhaps by a crash or a full disk"
            }
            BreakKind::Changed => "was changed after it was written",
            BreakKind::Unlinked => "does not follow the entry before it: one may be missing",
        };
        write!(
            f,
            "Line {} of the record of what left this computer {what}.",
            self.line
        )
    }
}

/// Every break in entries read back in order, `lines[i]` being the line entry `i` came from.
fn chain_breaks_at(entries: &[(usize, LogEntry)], key: &[u8; 32]) -> Vec<LogBreak> {
    let mut breaks = Vec::new();
    let mut prev = GENESIS.to_string();
    for (line, e) in entries {
        let at = |kind| LogBreak {
            line: *line,
            seq: Some(e.seq),
            kind,
        };
        if e.hash != e.computed_hash(key) {
            breaks.push(at(BreakKind::Changed));
        } else if e.prev != prev {
            breaks.push(at(BreakKind::Unlinked));
        }
        prev = e.hash.clone();
    }
    breaks
}

fn chain_breaks(entries: &[LogEntry], key: &[u8; 32]) -> Vec<LogBreak> {
    let numbered: Vec<(usize, LogEntry)> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (i + 1, e.clone()))
        .collect();
    chain_breaks_at(&numbered, key)
}

/// Where entries are written. Implementations append and never rewrite.
pub trait LogSink: Send {
    /// Appends one entry. An error refuses the call it records.
    fn append(&mut self, entry: &LogEntry) -> std::io::Result<()>;
    /// The last entry already written, so a reopened log continues its chain.
    fn last(&self) -> Option<LogEntry>;
    /// Every entry already written with its line, and the lines that could not be read, so the
    /// chain can be checked when the log opens.
    fn history(&self) -> LogHistory {
        (Vec::new(), Vec::new())
    }
}

/// An in-memory sink. Clones share the same entries; tests can make writes fail.
#[derive(Clone, Default)]
pub struct MemorySink {
    entries: Arc<Mutex<Vec<LogEntry>>>,
    failing: Arc<AtomicBool>,
}

impl MemorySink {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every entry written so far.
    pub fn entries(&self) -> Vec<LogEntry> {
        self.entries.lock().map(|e| e.clone()).unwrap_or_default()
    }

    /// Makes every later write fail (or succeed again), to test that calls are refused.
    pub fn fail_writes(&self, failing: bool) {
        self.failing.store(failing, Ordering::SeqCst);
    }
}

impl LogSink for MemorySink {
    fn append(&mut self, entry: &LogEntry) -> std::io::Result<()> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("writes are failing"));
        }
        self.entries
            .lock()
            .map_err(|_| std::io::Error::other("the log's lock is poisoned"))?
            .push(entry.clone());
        Ok(())
    }

    fn last(&self) -> Option<LogEntry> {
        self.entries.lock().ok().and_then(|e| e.last().cloned())
    }

    fn history(&self) -> LogHistory {
        let entries = self.entries();
        let numbered = entries
            .into_iter()
            .enumerate()
            .map(|(i, e)| (i + 1, e))
            .collect();
        (numbered, Vec::new())
    }
}

impl MemorySink {
    /// Replaces an entry, to test that a changed entry is found.
    pub fn tamper(&self, index: usize, f: impl FnOnce(&mut LogEntry)) {
        if let Ok(mut e) = self.entries.lock()
            && let Some(entry) = e.get_mut(index)
        {
            f(entry);
        }
    }
}

/// A JSON-lines file, opened for appending; each entry is flushed before the call is made.
pub struct JsonlFileSink {
    path: PathBuf,
    file: std::fs::File,
    last: Option<LogEntry>,
}

impl JsonlFileSink {
    /// Opens (or creates) the file and finds its last whole entry to continue the chain. A line
    /// that cannot be read never stops it opening: it is reported as a break when the log opens
    /// ([`OutboundLog::breaks`]), and the next entry starts on a line of its own.
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let (entries, _) = match Self::read_report(&path) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), Vec::new()),
            Err(e) => return Err(e),
        };
        let last = entries.last().map(|(_, e)| e.clone());
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(&path)?;
        // A torn last line has no newline: end it, so the next entry is a line of its own.
        let len = file.metadata()?.len();
        if len > 0 {
            let mut lastbyte = [0u8; 1];
            file.seek(SeekFrom::Start(len - 1))?;
            file.read_exact(&mut lastbyte)?;
            if lastbyte[0] != b'\n' {
                file.write_all(b"\n")?;
                file.flush()?;
            }
        }
        Ok(Self { path, file, last })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads every whole entry in a log file, for checking or export; lines that cannot be read
    /// are left out (see [`JsonlFileSink::read_report`]).
    pub fn read_all(path: impl AsRef<Path>) -> std::io::Result<Vec<LogEntry>> {
        Ok(Self::read_report(path)?
            .0
            .into_iter()
            .map(|(_, e)| e)
            .collect())
    }

    /// Every whole entry with its line number, and every line that could not be read.
    pub fn read_report(path: impl AsRef<Path>) -> std::io::Result<LogHistory> {
        let bytes = std::fs::read(path)?;
        let text = String::from_utf8_lossy(&bytes);
        let mut entries = Vec::new();
        let mut breaks = Vec::new();
        for (i, l) in text.lines().enumerate() {
            if l.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<LogEntry>(l) {
                Ok(e) => entries.push((i + 1, e)),
                Err(_) => breaks.push(LogBreak {
                    line: i + 1,
                    seq: None,
                    kind: BreakKind::Unreadable,
                }),
            }
        }
        Ok((entries, breaks))
    }
}

impl LogSink for JsonlFileSink {
    fn append(&mut self, entry: &LogEntry) -> std::io::Result<()> {
        let mut line = serde_json::to_vec(entry).map_err(std::io::Error::other)?;
        line.push(b'\n');
        self.file.write_all(&line)?;
        self.file.flush()?;
        self.last = Some(entry.clone());
        Ok(())
    }

    fn last(&self) -> Option<LogEntry> {
        self.last.clone()
    }

    fn history(&self) -> LogHistory {
        Self::read_report(&self.path).unwrap_or_default()
    }
}

/// What the gateway asks the log to record; the log adds the time, the HMAC and the chain.
pub(crate) struct Draft<'a> {
    pub project: Option<String>,
    pub purpose: Purpose,
    pub method: Method,
    pub host: String,
    pub body: &'a [u8],
    pub decision: Decision,
    pub reason: String,
}

struct Inner {
    sink: Box<dyn LogSink>,
    key: [u8; 32],
    seq: u64,
    prev: String,
    breaks: Vec<LogBreak>,
}

/// The outbound log. Clones share one chain.
#[derive(Clone)]
pub struct OutboundLog {
    inner: Arc<Mutex<Inner>>,
}

impl OutboundLog {
    /// A log over a sink, checking the sink's chain and continuing it from its last whole entry.
    /// `hmac_key` keys the chain and the payload hashes; the composition root derives it from the
    /// key in the keychain.
    pub fn new(sink: impl LogSink + 'static, hmac_key: [u8; 32]) -> Self {
        let (entries, mut breaks) = sink.history();
        breaks.extend(chain_breaks_at(&entries, &hmac_key));
        breaks.sort_by_key(|b| b.line);
        let (seq, prev) = sink
            .last()
            .map_or((0, GENESIS.to_string()), |e| (e.seq, e.hash));
        Self {
            inner: Arc::new(Mutex::new(Inner {
                sink: Box::new(sink),
                key: hmac_key,
                seq,
                prev,
                breaks,
            })),
        }
    }

    /// Where the chain did not hold when the log was opened; empty when it is whole.
    pub fn breaks(&self) -> Vec<LogBreak> {
        self.inner
            .lock()
            .map(|i| i.breaks.clone())
            .unwrap_or_default()
    }

    /// An in-memory log with a fixed key, and the sink to read it back.
    pub fn memory() -> (Self, MemorySink) {
        let sink = MemorySink::new();
        (Self::new(sink.clone(), [0; 32]), sink)
    }

    /// Writes one entry, or says why it could not.
    pub(crate) fn record(&self, draft: Draft<'_>) -> Result<LogEntry, EgressError> {
        let unavailable = |detail: String| EgressError::LogUnavailable { detail };
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| unavailable("the log's lock is poisoned".into()))?;
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&inner.key)
            .map_err(|e| unavailable(e.to_string()))?;
        mac.update(draft.body);
        let at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let mut entry = LogEntry {
            seq: inner.seq + 1,
            at_ms,
            project: draft.project,
            purpose: draft.purpose,
            method: draft.method,
            host: draft.host,
            bytes_out: draft.body.len() as u64,
            payload_hmac: hex::encode(mac.finalize().into_bytes()),
            decision: draft.decision,
            reason: draft.reason,
            prev: inner.prev.clone(),
            hash: String::new(),
        };
        entry.hash = entry.computed_hash(&inner.key);
        inner
            .sink
            .append(&entry)
            .map_err(|e| unavailable(e.to_string()))?;
        inner.seq = entry.seq;
        inner.prev = entry.hash.clone();
        Ok(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(body: &[u8]) -> Draft<'_> {
        Draft {
            project: Some("p1".into()),
            purpose: Purpose::PageRead,
            method: Method::Post,
            host: "example.org:443".into(),
            body,
            decision: Decision::Allowed,
            reason: "public address".into(),
        }
    }

    #[test]
    fn entries_form_a_chain_and_a_changed_entry_breaks_it() {
        let (log, sink) = OutboundLog::memory();
        for _ in 0..3 {
            log.record(draft(b"body")).unwrap();
        }
        let mut entries = sink.entries();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].prev, GENESIS);
        assert_eq!(verify_chain(&entries), Ok(()));
        assert_eq!(verify_chain_keyed(&entries, &[0; 32]), Ok(()));
        entries[1].host = "elsewhere.org:443".into();
        assert_eq!(verify_chain_keyed(&entries, &[0; 32]), Err(2));
        // Without the key only the links are checked; a wrong key fails every entry.
        assert_eq!(verify_chain(&entries), Ok(()));
        assert_eq!(verify_chain_keyed(&entries, &[1; 32]), Err(1));
    }

    #[test]
    fn a_file_log_reopened_continues_its_chain() {
        let dir = std::env::temp_dir().join(format!("cc-egress-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbound.jsonl");
        std::fs::remove_file(&path).ok();
        {
            let log = OutboundLog::new(JsonlFileSink::open(&path).unwrap(), [7; 32]);
            log.record(draft(b"one")).unwrap();
            log.record(draft(b"two")).unwrap();
        }
        let log = OutboundLog::new(JsonlFileSink::open(&path).unwrap(), [7; 32]);
        let third = log.record(draft(b"three")).unwrap();
        assert_eq!(third.seq, 3);
        let all = JsonlFileSink::read_all(&path).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(all.len(), 3);
        assert_eq!(verify_chain_keyed(&all, &[7; 32]), Ok(()));
    }

    #[test]
    fn a_tampered_entry_is_found_when_the_log_opens() {
        let (log, sink) = OutboundLog::memory();
        for _ in 0..3 {
            log.record(draft(b"x")).unwrap();
        }
        sink.tamper(1, |e| e.bytes_out = 0);
        let reopened = OutboundLog::new(sink.clone(), [0; 32]);
        let breaks = reopened.breaks();
        assert_eq!(breaks.len(), 1, "{breaks:?}");
        assert_eq!((breaks[0].line, breaks[0].kind), (2, BreakKind::Changed));
        assert_eq!(
            breaks[0].to_string(),
            "Line 2 of the record of what left this computer was changed after it was written."
        );
        assert!(log.breaks().is_empty(), "the log as first opened was whole");
    }

    #[test]
    fn a_torn_last_line_is_reported_and_the_log_goes_on() {
        let dir = std::env::temp_dir().join(format!("cc-egress-torn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("outbound.jsonl");
        std::fs::remove_file(&path).ok();
        {
            let log = OutboundLog::new(JsonlFileSink::open(&path).unwrap(), [7; 32]);
            log.record(draft(b"one")).unwrap();
            log.record(draft(b"two")).unwrap();
        }
        // A crash part way through the third write.
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(br#"{"seq":3,"at_ms":17"#).unwrap();
        drop(f);

        let log = OutboundLog::new(JsonlFileSink::open(&path).unwrap(), [7; 32]);
        let breaks = log.breaks();
        assert_eq!(breaks.len(), 1, "{breaks:?}");
        assert_eq!((breaks[0].line, breaks[0].kind), (3, BreakKind::Unreadable));
        assert!(breaks[0].to_string().contains("a write was cut short"));
        let next = log.record(draft(b"three")).unwrap();
        assert_eq!(next.seq, 3, "the chain goes on from the last whole entry");

        let (entries, unreadable) = JsonlFileSink::read_report(&path).unwrap();
        let all = JsonlFileSink::read_all(&path).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(entries.len(), 3);
        assert_eq!(unreadable.len(), 1);
        assert_eq!(entries[2].0, 4, "the new entry is a line of its own");
        assert_eq!(verify_chain_keyed(&all, &[7; 32]), Ok(()));
    }

    #[test]
    fn a_log_that_cannot_be_written_says_so() {
        let (log, sink) = OutboundLog::memory();
        sink.fail_writes(true);
        let err = log.record(draft(b"x")).unwrap_err();
        assert!(matches!(err, EgressError::LogUnavailable { .. }));
        assert!(sink.entries().is_empty());
    }

    #[test]
    fn the_body_never_reaches_the_log() {
        let (log, sink) = OutboundLog::memory();
        log.record(draft(b"the confidential paragraph")).unwrap();
        let line = serde_json::to_string(&sink.entries()[0]).unwrap();
        assert!(!line.contains("confidential"), "{line}");
    }
}
