//! The response cache (S153, ADR 0081, ADR 0082, ADR 0131): every call to a model host answered once.
//! A call is looked up by a key of what the model is sent and which model answers: the request, the
//! model with its digest where the host gives one and its quantisation, the kind of call and
//! [`CACHE_VERSION`]; never where it was sent, for which project or step (S395). A hit returns the
//! stored reply with no call. A reply kept under the key before S395 still answers, and is kept again
//! under its new key. Only a complete reply is kept: an error, a reply cut off at its cap and a
//! cancelled call are not.
//!
//! A call whose context holds nothing Private is kept in the shared cache, an encrypted file every
//! project shares, with the projects that made or used each entry; a call whose context holds anything
//! Private, in its project's own file, which goes when the project is deleted. A call is looked up in its
//! project's file (when Private), then in the shared cache. Embeddings are kept the same way. An entry
//! lives [`DEFAULT_LIFE_DAYS`] unless the person sets otherwise. An evaluation marks the roles it tests
//! as fresh, so their calls are asked again while every other role's are answered from the cache.
//!
//! A cache that cannot be read is passed over: the call goes to its host, and the person is told once.
//!
//! Specified on the Causal Companion wiki: Models-and-Hosts.md and
//! Architecture.md (Caches).

use crate::ModelsError;
use cc_store::{Migrations, PersonStore, ProjectStore, SharedStore, Val};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The cache's own version, part of every key: raised when what a key covers or what an entry holds
/// changes, so no older entry is read as a newer one.
pub const CACHE_VERSION: u32 = 2;

/// The version whose keys also held the host's address and a decision's task, source, ontology,
/// lines, runtime, project and level (S153, S363): a reply kept under one still answers (S395).
const OLD_CACHE_VERSION: u32 = 1;

/// How long an entry lives unless the person sets otherwise.
pub const DEFAULT_LIFE_DAYS: u32 = 60;

/// The longest life the person may set.
pub const MAX_LIFE_DAYS: u32 = 365;

/// The person's setting for an entry's life, in days.
pub const LIFE_SETTING: &str = "response_cache_days";

/// The shared cache's file, `cache.db` in the data folder.
pub const SHARED_FILE: &str = "cache";

/// The role a System One decision is kept under.
pub const SYSTEM_ONE_ROLE: &str = "system-one";

/// The role a call made to measure a host is kept under.
pub const MEASURE_ROLE: &str = "measure";

/// The role an embedding is kept under.
pub const EMBEDDING_ROLE: &str = "embedding";

/// The cache's tables, in the shared cache and in each project's file: a reply is text, an
/// embedding a blob. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "response_cache",
    &[
        "CREATE TABLE response_cache (
            key TEXT PRIMARY KEY CHECK (length(key) = 64),
            role TEXT NOT NULL,
            reply NOT NULL,
            made_at INTEGER NOT NULL
        );
        CREATE INDEX response_cache_made ON response_cache (made_at);
        CREATE TABLE cache_use (
            key TEXT NOT NULL,
            project TEXT NOT NULL CHECK (length(trim(project)) > 0),
            PRIMARY KEY (key, project)
        );
        CREATE INDEX cache_use_project ON cache_use (project);",
        // Each step's last call about each thing it asks of, as hashes, so a miss says why (S394).
        "CREATE TABLE cache_call (
            step TEXT NOT NULL,
            subject TEXT NOT NULL,
            key TEXT NOT NULL CHECK (length(key) = 64),
            parts TEXT NOT NULL,
            kept INTEGER NOT NULL,
            made_at INTEGER NOT NULL,
            PRIMARY KEY (step, subject)
        );",
    ],
);

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// The use a call made for no project records, so deleting a project never removes an entry such a
/// call also relies on. No project's id has brackets.
const NO_PROJECT: &str = "(none)";

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// What one call is: its kind, the model that answers it and the whole request it sends; and, only to
/// find a reply kept before S395, where it went and what else a decision was reused on.
pub(crate) struct CallKey<'a> {
    /// `chat`, `structured` or `decision`.
    pub call: &'static str,
    pub model: &'a str,
    pub digest: Option<&'a str>,
    /// The model's quantisation, where its host says it (a decision model's record).
    pub quantisation: Option<&'a str>,
    /// The body sent, as the host reads it: messages, tools, schema, sampling and thinking effort.
    pub request: &'a Value,
    /// The host's kind and address: in the old key only.
    pub host_kind: &'static str,
    pub address: &'a str,
    /// What a decision was reused on before S395 (S363): in the old key only. None for a chat call.
    pub decision: Option<&'a Value>,
}

impl CallKey<'_> {
    /// The key: SHA-256 of what the model is sent and which model answers, as hex (S395).
    pub fn hash(&self) -> String {
        let mut v = json!({
            "cache": CACHE_VERSION,
            "call": self.call,
            "model": self.model,
            "digest": self.digest,
            "request": self.request,
        });
        if let Some(q) = self.quantisation {
            v["quantisation"] = Value::from(q);
        }
        hex::encode(Sha256::digest(v.to_string().as_bytes()))
    }

    /// The key the same call had before S395, with the host and a decision's reuse in it: a reply
    /// kept under it still answers until its life ends.
    pub fn old_hash(&self) -> String {
        let mut v = json!({
            "cache": OLD_CACHE_VERSION,
            "call": self.call,
            "host": {"kind": self.host_kind, "address": self.address},
            "model": self.model,
            "digest": self.digest,
            "request": self.request,
        });
        if let Some(decision) = self.decision {
            v["decision"] = decision.clone();
        }
        hex::encode(Sha256::digest(v.to_string().as_bytes()))
    }
}

/// Roles whose calls are asked again: those made since `since` are answered from the cache, older
/// ones are not.
#[derive(Debug, Clone)]
struct Fresh {
    roles: BTreeSet<String>,
    since: i64,
}

struct Inner {
    /// The cache's own connection to the person's file: settings and the project list.
    person: Mutex<PersonStore>,
    /// The shared cache, held open: it takes no lock.
    shared: Mutex<SharedStore>,
    /// The name this process writes into a project's lock.
    holder: &'static str,
    fresh: Mutex<Option<Fresh>>,
    /// The first time the cache could not be read or written, until the person is told.
    problem: Mutex<Option<String>>,
    told: std::sync::atomic::AtomicBool,
    /// Files whose expired entries were removed this session (`""` for the shared cache).
    pruned: Mutex<BTreeSet<String>>,
    asked: AtomicU64,
    answered: AtomicU64,
    /// Every call that went to a host, with its step and why (S394).
    misses: Mutex<Vec<MissNote>>,
    /// Every model call made through the cache's clients, answered from it or not (S398).
    trace: Mutex<Vec<crate::Traced>>,
}

/// The response cache over the shared cache and each Private project's file. Clones share it.
#[derive(Clone)]
pub struct ResponseCache(Arc<Inner>);

/// How many calls went to a host, and how many the cache answered, since the cache was opened.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheCounts {
    pub asked: u64,
    pub answered: u64,
}

impl CacheCounts {
    /// The counts in the person's words, such as "12 model calls: 3 asked of a host, 9 answered from
    /// the cache".
    pub fn words(&self) -> String {
        let total = self.asked + self.answered;
        let calls = if total == 1 { "call" } else { "calls" };
        format!(
            "{total} model {calls}: {} asked of a host, {} answered from the cache",
            self.asked, self.answered
        )
    }
}

/// How many saved replies (embeddings included) a file or a project holds, and their size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheSize {
    pub replies: u64,
    pub bytes: u64,
}

impl CacheSize {
    fn add(&mut self, other: CacheSize) {
        self.replies += other.replies;
        self.bytes += other.bytes;
    }

    /// "4,812 replies · 38 MB".
    pub fn words(&self) -> String {
        let replies = match self.replies {
            1 => "1 reply".to_string(),
            n => format!("{} replies", thousands(n)),
        };
        let mb = self.bytes as f64 / 1_000_000.0;
        let size = if mb < 0.1 && self.bytes > 0 {
            "under 0.1 MB".to_string()
        } else {
            format!("{mb:.1} MB")
        };
        format!("{replies} · {size}")
    }
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What marking a project Private, or Shared again, moved (S156, ADR 0082).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CacheMoved {
    /// Entries moved between the shared cache and the project's file.
    pub moved: u64,
    /// Entries other projects also used, copied into the project's file and kept in the shared cache.
    pub copied: u64,
}

/// Which file an entry lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum File<'a> {
    Shared,
    Project(&'a str),
}

impl ResponseCache {
    /// The cache over the shared cache and each Private project's file. `person` is a connection of
    /// its own to the person's file (such as [`PersonStore::reopen`]); projects' files are opened under
    /// `holder`'s lock.
    pub fn open(person: PersonStore, holder: &'static str) -> Result<Self, ModelsError> {
        let shared = person.open_shared(SHARED_FILE)?;
        shared.migrate(MIGRATIONS)?;
        Ok(Self(Arc::new(Inner {
            person: Mutex::new(person),
            shared: Mutex::new(shared),
            holder,
            fresh: Mutex::new(None),
            problem: Mutex::new(None),
            told: std::sync::atomic::AtomicBool::new(false),
            pruned: Mutex::new(BTreeSet::new()),
            asked: AtomicU64::new(0),
            answered: AtomicU64::new(0),
            misses: Mutex::new(Vec::new()),
            trace: Mutex::new(Vec::new()),
        })))
    }

    /// How long an entry lives, in days: read from the person's file each time, so a change made
    /// through another connection (the window's reader) holds at once.
    pub fn life_days(&self) -> u32 {
        self.person()
            .setting(LIFE_SETTING)
            .ok()
            .flatten()
            .and_then(|d| d.trim().parse::<u32>().ok())
            .filter(|d| (1..=MAX_LIFE_DAYS).contains(d))
            .unwrap_or(DEFAULT_LIFE_DAYS)
    }

    /// Sets how long an entry lives, 1 to [`MAX_LIFE_DAYS`] days, and keeps it in the person's file.
    pub fn set_life_days(&self, days: u32) -> Result<(), ModelsError> {
        if !(1..=MAX_LIFE_DAYS).contains(&days) {
            return Err(ModelsError::CacheLife { days });
        }
        self.person().set_setting(LIFE_SETTING, &days.to_string())?;
        Ok(())
    }

    /// Every saved reply: the shared cache's and every Private project's.
    pub fn size(&self) -> Result<CacheSize, ModelsError> {
        let mut total = self.with(File::Shared, |db| size_of(&db, None))?;
        // The ids first: the person's file is locked only while they are read.
        let private: Vec<String> = self
            .person()
            .projects()?
            .into_iter()
            .filter(|p| p.private)
            .map(|p| p.id)
            .collect();
        for id in private {
            total.add(self.with(File::Project(&id), |db| size_of(&db, None))?);
        }
        Ok(total)
    }

    /// One project's saved replies: in its own file when it is Private, else those in the shared
    /// cache it made or used.
    pub fn project_size(&self, id: &str) -> Result<CacheSize, ModelsError> {
        if self.is_private(id)? {
            self.with(File::Project(id), |db| size_of(&db, None))
        } else {
            self.with(File::Shared, |db| size_of(&db, Some(id)))
        }
    }

    /// Removes every saved reply, or one project's, and says how many went. A project's are those in
    /// its file and those in the shared cache only it used; an entry another project also used stays.
    pub fn clear(&self, project: Option<&str>) -> Result<u64, ModelsError> {
        let wipe = |db: cc_store::Db<'_>| -> Result<u64, ModelsError> {
            let n = db.exec("DELETE FROM response_cache", &[])?;
            db.exec("DELETE FROM cache_use", &[])?;
            Ok(n as u64)
        };
        match project {
            Some(id) => {
                let mut n = 0;
                if self.is_private(id)? {
                    n += self.with(File::Project(id), wipe)?;
                }
                Ok(n + self.forget_project(id)?)
            }
            None => {
                let ids: Vec<String> = self
                    .person()
                    .projects()?
                    .into_iter()
                    .map(|p| p.id)
                    .collect();
                let mut n = self.with(File::Shared, wipe)?;
                for id in ids {
                    n += self.with(File::Project(&id), wipe)?;
                }
                Ok(n)
            }
        }
    }

    /// Removes a project from the shared cache: the entries only it made or used go, and those another
    /// project also used stay. Called when the project is deleted, or its replies cleared.
    pub fn forget_project(&self, id: &str) -> Result<u64, ModelsError> {
        self.with(File::Shared, |db| {
            let n = db.exec(
                "DELETE FROM response_cache
                 WHERE key IN (SELECT key FROM cache_use WHERE project = ?1)
                   AND key NOT IN (SELECT key FROM cache_use WHERE project != ?1)",
                &[Val::from(id)],
            )?;
            db.exec("DELETE FROM cache_use WHERE project = ?1", &[Val::from(id)])?;
            Ok(n as u64)
        })
    }

    /// For a project just marked Private: the shared entries only it used move into its own file, and
    /// those another project also used are copied there and stay.
    pub fn make_private(&self, id: &str) -> Result<CacheMoved, ModelsError> {
        let rows = self.with(File::Shared, |db| {
            Ok(db.rows(
                "SELECT r.key, r.role, r.reply, r.made_at,
                        (SELECT count(*) FROM cache_use o WHERE o.key = r.key AND o.project != ?1)
                 FROM response_cache r JOIN cache_use u ON u.key = r.key AND u.project = ?1",
                &[Val::from(id)],
            )?)
        })?;
        let mut moved = CacheMoved::default();
        self.with(File::Project(id), |db| {
            for r in &rows {
                insert(&db, r.values(), "INSERT OR REPLACE")?;
                if r.int(4)? > 0 {
                    moved.copied += 1;
                } else {
                    moved.moved += 1;
                }
            }
            Ok(())
        })?;
        self.forget_project(id)?;
        Ok(moved)
    }

    /// For a project marked Shared again: the entries in its own file move into the shared cache, as
    /// used by it.
    pub fn make_shared(&self, id: &str) -> Result<CacheMoved, ModelsError> {
        let rows = self.with(File::Project(id), |db| {
            Ok(db.rows("SELECT key, role, reply, made_at FROM response_cache", &[])?)
        })?;
        self.with(File::Shared, |db| {
            for r in &rows {
                insert(&db, r.values(), "INSERT OR IGNORE")?;
                db.exec(
                    "INSERT OR IGNORE INTO cache_use (key, project) VALUES (?1, ?2)",
                    &[Val::from(r.text(0)?), Val::from(id)],
                )?;
            }
            Ok(())
        })?;
        self.with(File::Project(id), |db| {
            db.exec("DELETE FROM response_cache", &[])?;
            Ok(())
        })?;
        Ok(CacheMoved {
            moved: rows.len() as u64,
            copied: 0,
        })
    }

    /// Marks `roles` (role keys, such as `planner`) as asked again from now: their entries made
    /// before now are passed over, and replaced by the new replies. Every other role is answered from
    /// the cache as before.
    pub fn refresh(&self, roles: impl IntoIterator<Item = impl Into<String>>) {
        let fresh = Fresh {
            roles: roles.into_iter().map(Into::into).collect(),
            since: now_ms(),
        };
        *self.0.fresh.lock().unwrap_or_else(|p| p.into_inner()) = Some(fresh);
    }

    /// Ends [`ResponseCache::refresh`]: every role is answered from the cache again.
    pub fn end_refresh(&self) {
        *self.0.fresh.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Why the cache could not be read or written, the first time it could not, once: each call it
    /// could not answer went to its host.
    pub fn take_problem(&self) -> Option<String> {
        let problem = self.0.problem.lock().unwrap_or_else(|p| p.into_inner());
        let why = problem.as_ref()?;
        if self.0.told.swap(true, Ordering::Relaxed) {
            return None;
        }
        Some(format!(
            "The saved model replies could not be read ({why}), so those calls were asked of their hosts again."
        ))
    }

    /// The calls asked and answered since the cache was opened.
    pub fn counts(&self) -> CacheCounts {
        CacheCounts {
            asked: self.0.asked.load(Ordering::Relaxed),
            answered: self.0.answered.load(Ordering::Relaxed),
        }
    }

    /// A stored embedding for `text` by `model`, embedded as `what`, if one is alive (S153): looked
    /// up as a reply is.
    pub fn embedding(
        &self,
        project: Option<&str>,
        private: bool,
        model: &str,
        what: Embedded,
        text: &str,
    ) -> Option<Vec<f32>> {
        let (key, old) = embedding_keys(model, what, text);
        let found = match self.lookup(project, private, EMBEDDING_ROLE, &key) {
            Some(found) => found,
            None => {
                // Kept before S395: kept again under its new key.
                let old = old?;
                let found = self.lookup(project, private, EMBEDDING_ROLE, &old)?;
                self.rekey(project, private, &old, &key);
                found
            }
        };
        let bytes = match found {
            Val::Blob(b) => b,
            _ => return None,
        };
        let (words, rest) = bytes.as_chunks::<4>();
        if !rest.is_empty() {
            return None;
        }
        Some(words.iter().map(|w| f32::from_le_bytes(*w)).collect())
    }

    /// Keeps an embedding for `text` by `model`, embedded as `what`, where a reply would be kept.
    pub fn keep_embedding(
        &self,
        project: Option<&str>,
        private: bool,
        model: &str,
        what: Embedded,
        text: &str,
        vector: &[f32],
    ) {
        let (key, _) = embedding_keys(model, what, text);
        let bytes: Vec<u8> = vector.iter().flat_map(|f| f.to_le_bytes()).collect();
        self.store(project, private, EMBEDDING_ROLE, &key, Val::Blob(bytes));
    }

    fn person(&self) -> std::sync::MutexGuard<'_, PersonStore> {
        self.0.person.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn is_private(&self, id: &str) -> Result<bool, ModelsError> {
        Ok(self
            .person()
            .projects()?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| ModelsError::from(cc_store::StoreError::NoSuchProject(id.to_string())))?
            .private)
    }

    fn project(&self, id: &str) -> Result<ProjectStore, ModelsError> {
        let store = self.person().open_project(id, self.0.holder)?;
        store.migrate(MIGRATIONS)?;
        Ok(store)
    }

    fn note(&self, e: &ModelsError) {
        let mut problem = self.0.problem.lock().unwrap_or_else(|p| p.into_inner());
        if problem.is_none() {
            *problem = Some(e.measure_failure());
        }
    }

    /// Runs `f` over a file, first removing its expired entries once this session.
    fn with<T>(
        &self,
        file: File<'_>,
        f: impl FnOnce(cc_store::Db<'_>) -> Result<T, ModelsError>,
    ) -> Result<T, ModelsError> {
        let cutoff = now_ms() - i64::from(self.life_days()) * DAY_MS;
        let name = match file {
            File::Shared => String::new(),
            File::Project(id) => id.to_string(),
        };
        let first = self
            .0
            .pruned
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(name);
        let prune = |db: &cc_store::Db<'_>| -> Result<(), ModelsError> {
            if first {
                db.exec(
                    "DELETE FROM response_cache WHERE made_at < ?1",
                    &[Val::Int(cutoff)],
                )?;
                // A step's record outlives its reply by one life, so a reply past its life says so.
                db.exec(
                    "DELETE FROM cache_call WHERE made_at < ?1",
                    &[Val::Int(cutoff - i64::from(self.life_days()) * DAY_MS)],
                )?;
            }
            Ok(())
        };
        match file {
            File::Project(id) => {
                let store = self.project(id)?;
                prune(&store.db())?;
                f(store.db())
            }
            File::Shared => {
                let shared = self.0.shared.lock().unwrap_or_else(|p| p.into_inner());
                prune(&shared.db())?;
                f(shared.db())
            }
        }
    }

    /// When `role` began to be asked again, while an eval asks it again.
    fn fresh_since(&self, role: &str) -> Option<i64> {
        self.0
            .fresh
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|f| f.roles.contains(role))
            .map(|f| f.since)
    }

    /// The stored value in one file, when it is alive and its role is not being asked again.
    fn find(&self, file: File<'_>, role: &str, key: &str) -> Result<Option<Val>, ModelsError> {
        let cutoff = now_ms() - i64::from(self.life_days()) * DAY_MS;
        let since = self.fresh_since(role);
        self.with(file, |db| {
            let rows = db.rows(
                "SELECT reply, made_at FROM response_cache WHERE key = ?1",
                &[Val::from(key)],
            )?;
            let Some(r) = rows.first() else {
                return Ok(None);
            };
            let made = r.int(1)?;
            if made < cutoff || since.is_some_and(|s| made < s) {
                return Ok(None);
            }
            Ok(r.get(0).cloned())
        })
    }

    /// A call's stored value: in its project's file when the call is Private, then in the shared
    /// cache. A hit in the shared cache records the project as using it. A file that cannot be read
    /// answers nothing, and is noted.
    fn lookup(&self, project: Option<&str>, private: bool, role: &str, key: &str) -> Option<Val> {
        if private && let Some(id) = project {
            match self.find(File::Project(id), role, key) {
                Ok(Some(v)) => return Some(v),
                Ok(None) => {}
                Err(e) => self.note(&e),
            }
        }
        match self.find(File::Shared, role, key) {
            Ok(Some(v)) => {
                if !private
                    && let Err(e) = self.with(File::Shared, |db| {
                        db.exec(
                            "INSERT OR IGNORE INTO cache_use (key, project) VALUES (?1, ?2)",
                            &[Val::from(key), Val::from(project.unwrap_or(NO_PROJECT))],
                        )?;
                        Ok(())
                    })
                {
                    self.note(&e);
                }
                Some(v)
            }
            Ok(None) => None,
            Err(e) => {
                self.note(&e);
                None
            }
        }
    }

    /// Keeps a value where its call belongs: a Private call in its project's file (none with no
    /// project), any other in the shared cache with the project that made it.
    fn store(&self, project: Option<&str>, private: bool, role: &str, key: &str, value: Val) {
        let row = [Val::from(key), Val::from(role), value, Val::Int(now_ms())];
        let kept = match (private, project) {
            (true, None) => Ok(()),
            (true, Some(id)) => self.with(File::Project(id), |db| {
                insert(&db, &row, "INSERT OR REPLACE")
            }),
            (false, project) => self.with(File::Shared, |db| {
                insert(&db, &row, "INSERT OR REPLACE")?;
                db.exec(
                    "INSERT OR IGNORE INTO cache_use (key, project) VALUES (?1, ?2)",
                    &[Val::from(key), Val::from(project.unwrap_or(NO_PROJECT))],
                )?;
                Ok(())
            }),
        };
        if let Err(e) = kept {
            self.note(&e);
        }
    }

    /// The stored reply for a call, if any (see [`ResponseCache::lookup`]).
    pub(crate) fn get(
        &self,
        project: Option<&str>,
        private: bool,
        role: &str,
        key: &str,
    ) -> Option<Value> {
        let v = match self.lookup(project, private, role, key)? {
            Val::Text(t) => serde_json::from_str::<Value>(&t).ok()?,
            _ => return None,
        };
        self.0.answered.fetch_add(1, Ordering::Relaxed);
        Some(v)
    }

    /// Keeps an entry found under the key it had before S395 under its new key too, in whichever file
    /// holds it, with its age and the projects that used it, so its life ends when it would have.
    pub(crate) fn rekey(&self, project: Option<&str>, private: bool, old: &str, new: &str) {
        fn copy(db: cc_store::Db<'_>, old: &str, new: &str) -> Result<(), ModelsError> {
            let keys = [Val::from(old), Val::from(new)];
            db.exec(
                "INSERT OR IGNORE INTO response_cache (key, role, reply, made_at)
                 SELECT ?2, role, reply, made_at FROM response_cache WHERE key = ?1",
                &keys,
            )?;
            db.exec(
                "INSERT OR IGNORE INTO cache_use (key, project)
                 SELECT ?2, project FROM cache_use WHERE key = ?1",
                &keys,
            )?;
            Ok(())
        }
        if private
            && let Some(id) = project
            && let Err(e) = self.with(File::Project(id), |db| copy(db, old, new))
        {
            self.note(&e);
        }
        if let Err(e) = self.with(File::Shared, |db| copy(db, old, new)) {
            self.note(&e);
        }
    }

    /// Notes that a call went to its host.
    pub(crate) fn asked(&self) {
        self.0.asked.fetch_add(1, Ordering::Relaxed);
    }

    /// Keeps a complete reply where its call belongs.
    pub(crate) fn put(
        &self,
        project: Option<&str>,
        private: bool,
        role: &str,
        key: &str,
        reply: &Value,
    ) {
        self.store(project, private, role, key, Val::from(reply.to_string()));
    }
}

/// Writes one entry's four values.
fn insert(db: &cc_store::Db<'_>, row: &[Val], verb: &str) -> Result<(), ModelsError> {
    db.exec(
        &format!("{verb} INTO response_cache (key, role, reply, made_at) VALUES (?1, ?2, ?3, ?4)"),
        &row[..4],
    )?;
    Ok(())
}

/// The entries in a file, or those one project used.
fn size_of(db: &cc_store::Db<'_>, project: Option<&str>) -> Result<CacheSize, ModelsError> {
    let rows = match project {
        None => db.rows(
            "SELECT count(*), coalesce(sum(length(reply)), 0) FROM response_cache",
            &[],
        )?,
        Some(id) => db.rows(
            "SELECT count(*), coalesce(sum(length(r.reply)), 0)
             FROM response_cache r JOIN cache_use u ON u.key = r.key AND u.project = ?1",
            &[Val::from(id)],
        )?,
    };
    let r = rows.first();
    let n = |i: usize| r.and_then(|r| r.int(i).ok()).map_or(0, |v| v.max(0) as u64);
    Ok(CacheSize {
        replies: n(0),
        bytes: n(1),
    })
}

/// What a text was embedded as. An embedding model reads a question another way than a passage, so
/// the same words have two vectors, and one saved for a passage never answers for a question (S397).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Embedded {
    Passage,
    Question,
}

/// An embedding's key, and the key it had before S395 where it could have one. A passage's key is the
/// one it has always had, so no vector saved is lost; a question's says that it is one.
fn embedding_keys(model: &str, what: Embedded, text: &str) -> (String, Option<String>) {
    let request = match what {
        Embedded::Passage => json!({ "text": text }),
        Embedded::Question => json!({ "text": text, "as": "question" }),
    };
    let key = CallKey {
        call: "embed",
        model,
        digest: None,
        quantisation: None,
        request: &request,
        host_kind: "app",
        address: "",
        decision: None,
    };
    (
        key.hash(),
        (what == Embedded::Passage).then(|| key.old_hash()),
    )
}

/// How a client's calls are cached: the cache, the role they are kept under, the model's digest where
/// the host gives one, and whether its calls are Private, so kept in their project's file. A client
/// without a cache asks its host every time; one that skips its lookups does too, its calls still
/// traced through the cache (S398).
#[derive(Clone, Default)]
pub(crate) struct Caching {
    pub cache: Option<ResponseCache>,
    /// Asks its host every time, neither reading nor keeping a reply.
    pub skip_lookup: bool,
    pub role: String,
    pub digest: Option<String>,
    pub private: bool,
}

mod miss;
pub(crate) use miss::Asking;
pub use miss::{Miss, MissNote, miss_words};

#[cfg(test)]
mod tests;
