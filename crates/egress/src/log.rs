//! The outbound log: everything that left this computer, and everything blocked.
//!
//! - Append-only, one entry per decision, each entry carrying the hash of the one before it.
//! - Allowlisted fields only: never a body, a path or a query, which can hold document text.
//!   The payload is recorded as an HMAC, so two identical payloads can be matched without
//!   either being readable.
//! - If an entry cannot be written, the call is refused ([`crate::EgressError::LogUnavailable`]).

use crate::{EgressError, Method, Purpose};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{BufRead, Write};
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
    /// SHA-256 over this entry with `hash` empty, hex.
    pub hash: String,
}

impl LogEntry {
    fn computed_hash(&self) -> String {
        let mut unhashed = self.clone();
        unhashed.hash = String::new();
        let bytes = serde_json::to_vec(&unhashed).unwrap_or_default();
        hex::encode(Sha256::digest(bytes))
    }
}

/// Checks a chain read back from a sink: each entry's hash is right and names the one before.
/// On a break, returns the `seq` of the first bad entry.
pub fn verify_chain(entries: &[LogEntry]) -> Result<(), u64> {
    let mut prev = GENESIS.to_string();
    for e in entries {
        if e.prev != prev || e.hash != e.computed_hash() {
            return Err(e.seq);
        }
        prev = e.hash.clone();
    }
    Ok(())
}

/// Where entries are written. Implementations append and never rewrite.
pub trait LogSink: Send {
    /// Appends one entry. An error refuses the call it records.
    fn append(&mut self, entry: &LogEntry) -> std::io::Result<()>;
    /// The last entry already written, so a reopened log continues its chain.
    fn last(&self) -> Option<LogEntry>;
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
}

/// A JSON-lines file, opened for appending; each entry is flushed before the call is made.
pub struct JsonlFileSink {
    path: PathBuf,
    file: std::fs::File,
    last: Option<LogEntry>,
}

impl JsonlFileSink {
    /// Opens (or creates) the file and reads its last entry to continue the chain. A file whose
    /// last line is not an entry is refused: the chain could not be continued honestly.
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref().to_path_buf();
        let last = match std::fs::File::open(&path) {
            Ok(f) => {
                let mut last_line = None;
                for line in std::io::BufReader::new(f).lines() {
                    let line = line?;
                    if !line.trim().is_empty() {
                        last_line = Some(line);
                    }
                }
                match last_line {
                    Some(l) => Some(serde_json::from_str::<LogEntry>(&l).map_err(|e| {
                        std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
                    })?),
                    None => None,
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        Ok(Self { path, file, last })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads every entry in a log file, for checking or export.
    pub fn read_all(path: impl AsRef<Path>) -> std::io::Result<Vec<LogEntry>> {
        let text = std::fs::read_to_string(path)?;
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                serde_json::from_str(l).map_err(|e| {
                    std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
                })
            })
            .collect()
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
}

/// The outbound log. Clones share one chain.
#[derive(Clone)]
pub struct OutboundLog {
    inner: Arc<Mutex<Inner>>,
}

impl OutboundLog {
    /// A log over a sink, continuing the sink's chain. `hmac_key` keys the payload hashes; the
    /// composition root keeps it in the keychain.
    pub fn new(sink: impl LogSink + 'static, hmac_key: [u8; 32]) -> Self {
        let (seq, prev) = sink
            .last()
            .map_or((0, GENESIS.to_string()), |e| (e.seq, e.hash));
        Self {
            inner: Arc::new(Mutex::new(Inner {
                sink: Box::new(sink),
                key: hmac_key,
                seq,
                prev,
            })),
        }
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
        entry.hash = entry.computed_hash();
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
        entries[1].host = "elsewhere.org:443".into();
        assert_eq!(verify_chain(&entries), Err(2));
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
        assert_eq!(verify_chain(&all), Ok(()));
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
