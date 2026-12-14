//! Why a call went to its host (S394): every call the saved replies could not answer says why, so a
//! miss from an input that need not change is found and taken out.
//!
//! Each step keeps, for each thing it asks about (a passage, a pair, a page, a message), the key of
//! its last call and the parts that key was made of, as hashes only. A call that misses is then
//! first asked, re-sampled by an eval, past its life, asked before without its reply kept, kept and
//! since gone, or asked again because a named part of its key changed.

use super::{CallKey, File, ResponseCache, now_ms};
use crate::ModelsError;
use cc_store::Val;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Why a call went to its host.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Miss {
    /// Nothing about this subject was asked by this step before.
    FirstAsked,
    /// An eval asks the roles it tests again from its second run (ADR 0081): the one deliberate miss.
    Resampled,
    /// Its saved reply outlived the life the person set.
    PastLife,
    /// It was asked before and that reply was not kept: it failed, was cut off or did not fit.
    NotKept,
    /// Its reply was kept and is gone: cleared, or no longer usable.
    Gone,
    /// The parts of its key that changed since the step last asked of the same subject.
    Changed(Vec<String>),
}

impl Miss {
    /// The cause's name, as `--json` gives it.
    pub fn name(&self) -> &'static str {
        match self {
            Miss::FirstAsked => "first_asked",
            Miss::Resampled => "resampled",
            Miss::PastLife => "past_life",
            Miss::NotKept => "not_kept",
            Miss::Gone => "gone",
            Miss::Changed(_) => "changed",
        }
    }

    /// The cause in the person's words, such as "first asked" or "its state changed".
    pub fn words(&self) -> String {
        match self {
            Miss::FirstAsked => "first asked".into(),
            Miss::Resampled => "re-sampled by an eval".into(),
            Miss::PastLife => "past its life".into(),
            Miss::NotKept => "its last reply not kept".into(),
            Miss::Gone => "its saved reply gone or unusable".into(),
            Miss::Changed(parts) => format!("{} changed", parts.join(" and ")),
        }
    }
}

/// One call that went to its host: the step that asked it and why. It holds no text of the call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissNote {
    /// The step, such as `skim`, `join` or `planner`.
    pub step: String,
    /// `first_asked`, `resampled`, `past_life`, `not_kept`, `gone` or `changed`.
    pub cause: &'static str,
    /// The parts of the key that changed, for `changed`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
}

impl MissNote {
    pub(crate) fn of(step: &str, miss: &Miss) -> Self {
        Self {
            step: step.to_string(),
            cause: miss.name(),
            parts: match miss {
                Miss::Changed(parts) => parts.clone(),
                _ => Vec::new(),
            },
        }
    }

    fn miss(&self) -> Miss {
        match self.cause {
            "resampled" => Miss::Resampled,
            "past_life" => Miss::PastLife,
            "not_kept" => Miss::NotKept,
            "gone" => Miss::Gone,
            "changed" => Miss::Changed(self.parts.clone()),
            _ => Miss::FirstAsked,
        }
    }
}

/// The calls asked of a host, by step and cause, in one line, such as "Asked because: join 146
/// (140 its state changed, 6 first asked); skim 16 (first asked)". Empty when none went to a host.
pub fn miss_words(notes: &[MissNote]) -> String {
    let mut by: BTreeMap<&str, BTreeMap<Miss, u64>> = BTreeMap::new();
    for n in notes {
        *by.entry(n.step.as_str())
            .or_default()
            .entry(n.miss())
            .or_default() += 1;
    }
    if by.is_empty() {
        return String::new();
    }
    let steps: Vec<String> = by
        .iter()
        .map(|(step, causes)| {
            let total: u64 = causes.values().sum();
            let why: Vec<String> = match causes.len() {
                1 => causes.keys().map(Miss::words).collect(),
                _ => {
                    let mut c: Vec<(&Miss, &u64)> = causes.iter().collect();
                    c.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
                    c.into_iter()
                        .map(|(m, n)| format!("{n} {}", m.words()))
                        .collect()
                }
            };
            format!("{step} {total} ({})", why.join(", "))
        })
        .collect();
    format!("Asked because: {}", steps.join("; "))
}

/// The first 12 hex digits of SHA-256 over a value's JSON.
fn short(v: &Value) -> String {
    let mut h = hex::encode(Sha256::digest(v.to_string().as_bytes()));
    h.truncate(12);
    h
}

impl CallKey<'_> {
    /// The parts the key is made of, each as a short hash, by a name a person can read: the cache's
    /// version, the kind of call, the model, its digest and quantisation; the request's instructions,
    /// earlier turns, message, state, questions, schema, tools and settings.
    pub(crate) fn parts(&self) -> BTreeMap<String, String> {
        let mut p = BTreeMap::new();
        let mut put = |name: &str, v: Value| {
            p.insert(name.to_string(), short(&v));
        };
        put("cache version", Value::from(super::CACHE_VERSION));
        put("kind of call", Value::from(self.call));
        put("digest", serde_json::json!(self.digest));
        if let Some(q) = self.quantisation {
            put("quantisation", Value::from(q));
        }
        let mut model = vec![Value::from(self.model)];
        let mut settings = serde_json::Map::new();
        match self.request.as_object() {
            Some(fields) => {
                for (k, v) in fields {
                    match k.as_str() {
                        "model" => model.push(v.clone()),
                        "messages" => {
                            let all = v.as_array().cloned().unwrap_or_default();
                            let system = |m: &Value| m["role"] == "system";
                            let (instructions, turns): (Vec<Value>, Vec<Value>) =
                                all.into_iter().partition(system);
                            if !instructions.is_empty() {
                                put("instructions", Value::Array(instructions));
                            }
                            let mut turns = turns;
                            if let Some(last) = turns.pop() {
                                put("message", last);
                            }
                            if !turns.is_empty() {
                                put("earlier turns", Value::Array(turns));
                            }
                        }
                        "system" => put("instructions", v.clone()),
                        "state" => put("state", v.clone()),
                        "questions" => put("questions", v.clone()),
                        "format" | "response_format" | "schema" => put("schema", v.clone()),
                        "tools" | "tool_choice" => put("tools", v.clone()),
                        _ => {
                            settings.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
            None => put("request", self.request.clone()),
        }
        if !settings.is_empty() {
            put("settings", Value::Object(settings));
        }
        put("model", Value::Array(model));
        p
    }

    /// What the call is about, as a hash: `about` where the step names it (a passage, a pair), else
    /// the decision's state or the chat's last message, else the whole call.
    pub(crate) fn subject(&self, about: Option<&str>, parts: &BTreeMap<String, String>) -> String {
        if let Some(about) = about {
            return short(&Value::from(about));
        }
        parts
            .get("state")
            .or_else(|| parts.get("message"))
            .cloned()
            .unwrap_or_else(|| self.hash())
    }
}

/// One call as the cache sees it: where its reply belongs, the step that asks it, what it is about,
/// its key and the parts the key is made of.
#[derive(Clone)]
pub(crate) struct Asking {
    pub project: Option<String>,
    pub private: bool,
    pub role: String,
    pub step: String,
    pub subject: String,
    pub key: String,
    /// The key the call had before S395, looked up when the key finds nothing.
    pub old_key: String,
    pub parts: BTreeMap<String, String>,
}

impl Asking {
    /// The call `key` describes, asked by `step` about `about` where the step names it.
    pub(crate) fn of(
        key: &CallKey<'_>,
        project: Option<&str>,
        private: bool,
        role: &str,
        step: &str,
        about: Option<&str>,
    ) -> Self {
        let parts = key.parts();
        Self {
            project: project.map(str::to_string),
            private,
            role: role.to_string(),
            step: step.to_string(),
            subject: key.subject(about, &parts),
            key: key.hash(),
            old_key: key.old_hash(),
            parts,
        }
    }

    /// The file its reply and its record belong in; none for a Private call with no project.
    pub(super) fn file(&self) -> Option<File<'_>> {
        match (self.private, self.project.as_deref()) {
            (true, Some(id)) => Some(File::Project(id)),
            (true, None) => None,
            (false, _) => Some(File::Shared),
        }
    }
}

/// The step's last call about a subject.
struct Last {
    key: String,
    parts: BTreeMap<String, String>,
    kept: bool,
    made_at: i64,
}

impl ResponseCache {
    fn last(&self, a: &Asking) -> Result<Option<Last>, ModelsError> {
        let Some(file) = a.file() else {
            return Ok(None);
        };
        self.with(file, |db| {
            let rows = db.rows(
                "SELECT key, parts, kept, made_at FROM cache_call WHERE step = ?1 AND subject = ?2",
                &[Val::from(a.step.as_str()), Val::from(a.subject.as_str())],
            )?;
            let Some(r) = rows.first() else {
                return Ok(None);
            };
            Ok(Some(Last {
                key: r.text(0)?.to_string(),
                parts: serde_json::from_str(r.text(1)?).unwrap_or_default(),
                kept: r.int(2)? != 0,
                made_at: r.int(3)?,
            }))
        })
    }

    fn record(&self, a: &Asking, kept: bool) {
        let Some(file) = a.file() else {
            return;
        };
        let parts = serde_json::to_string(&a.parts).unwrap_or_default();
        let done = self.with(file, |db| {
            db.exec(
                "INSERT OR REPLACE INTO cache_call (step, subject, key, parts, kept, made_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                &[
                    Val::from(a.step.as_str()),
                    Val::from(a.subject.as_str()),
                    Val::from(a.key.as_str()),
                    Val::from(parts),
                    Val::Int(i64::from(kept)),
                    Val::Int(now_ms()),
                ],
            )?;
            Ok(())
        });
        if let Err(e) = done {
            self.note(&e);
        }
    }

    /// A saved reply under the call's key, alive or not: when it was made.
    fn made_at(&self, a: &Asking) -> Option<i64> {
        let file = a.file()?;
        let found = self.with(file, |db| {
            let rows = db.rows(
                "SELECT made_at FROM response_cache WHERE key = ?1",
                &[Val::from(a.key.as_str())],
            )?;
            Ok(rows.first().map(|r| r.int(0)).transpose()?)
        });
        found.ok().flatten()
    }

    /// A call the saved replies could not answer is going to its host: counted, its cause found and
    /// noted, and the call recorded as the step's last about its subject, its reply not yet kept.
    pub(crate) fn missed(&self, a: &Asking) -> Miss {
        self.asked();
        let cutoff = now_ms() - i64::from(self.life_days()) * super::DAY_MS;
        let since = self.fresh_since(&a.role);
        let last = self.last(a).unwrap_or_else(|e| {
            self.note(&e);
            None
        });
        let miss = match (self.made_at(a), last) {
            (Some(made), _) if made < cutoff => Miss::PastLife,
            (Some(made), _) if since.is_some_and(|s| made < s) => Miss::Resampled,
            (Some(_), _) => Miss::Gone,
            (None, None) => Miss::FirstAsked,
            (None, Some(last)) if last.key == a.key => match last.kept {
                false => Miss::NotKept,
                true if last.made_at < cutoff => Miss::PastLife,
                true => Miss::Gone,
            },
            (None, Some(last)) => {
                let mut changed: Vec<String> = a
                    .parts
                    .iter()
                    .filter(|(name, hash)| last.parts.get(*name) != Some(*hash))
                    .map(|(name, _)| name.clone())
                    .collect();
                changed.extend(
                    last.parts
                        .keys()
                        .filter(|name| !a.parts.contains_key(*name))
                        .cloned(),
                );
                if changed.is_empty() {
                    changed.push("key".into());
                }
                Miss::Changed(changed)
            }
        };
        self.record(a, false);
        self.0
            .misses
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(MissNote::of(&a.step, &miss));
        miss
    }

    /// A call answered from the cache: the step's record of its subject is brought up to this key
    /// when it held another, so a later miss is told against the call last made.
    pub(crate) fn answered_from(&self, a: &Asking) {
        match self.last(a) {
            Ok(Some(last)) if last.key == a.key && last.kept => {}
            Ok(_) => self.record(a, true),
            Err(e) => self.note(&e),
        }
    }

    /// Keeps the complete reply a call made where it belongs, and records it kept.
    pub(crate) fn keep(&self, a: &Asking, reply: &Value) {
        self.put(a.project.as_deref(), a.private, &a.role, &a.key, reply);
        self.record(a, true);
    }

    /// The saved reply for a call, if one is alive and its role is not being asked again: under its
    /// key, or under the key it had before S395, then kept again under its key (ADR 0131).
    pub(crate) fn reply(&self, a: &Asking) -> Option<Value> {
        let (project, role) = (a.project.as_deref(), a.role.as_str());
        if let Some(v) = self.get(project, a.private, role, &a.key) {
            return Some(v);
        }
        let v = self.get(project, a.private, role, &a.old_key)?;
        self.rekey(project, a.private, &a.old_key, &a.key);
        Some(v)
    }

    /// Every call that went to a host since the cache was opened, with its step and why.
    pub fn misses(&self) -> Vec<MissNote> {
        self.0
            .misses
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// Every model call made through this cache's clients since it was opened, in order, answered
    /// from it or not (S398).
    pub fn trace(&self) -> Vec<crate::Traced> {
        self.0
            .trace
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub(crate) fn traced(&self, call: crate::Traced) {
        self.0
            .trace
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(call);
    }
}
