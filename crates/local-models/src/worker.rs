//! The model worker's side (S017, ADR 0055): the app's own binary started in model mode answers one JSON
//! request a line on its input with one answer a line on its output, in order, as causality-tools'
//! `native/embed` helper speaks. A model loads on first use, after its files' hashes are checked, and stays
//! loaded; the worker returns after `idle` with nothing asked (five minutes in the app), so the memory is
//! given back. Starting and confining the process are `cc-sandbox`'s; this module only serves.

use crate::{
    Device, Embedder, Kind, LocalModelsError, ModelManifest, QWEN3_EMBEDDING_0_6B_FP16,
    QWEN3_EMBEDDING_0_6B_QDRANT,
};
use cc_catalogue::{Catalogued, Entry};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::collections::hash_map::Entry as Slot;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

/// The worker's first argument, after the program: the app's binary started with it serves as the worker.
pub const MODE: &str = "model-worker";

/// How long the worker waits with nothing asked before it exits.
pub const IDLE: Duration = Duration::from_secs(5 * 60);

/// The models the app's worker may load.
pub const MODELS: &[&ModelManifest] = &[&QWEN3_EMBEDDING_0_6B_QDRANT, &QWEN3_EMBEDDING_0_6B_FP16];

/// One request, a line of JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Request {
    /// Loads the model if it is not loaded yet, after checking its files' hashes.
    Load { model: String },
    /// One unit vector per text, in order, loading the model first if it is not loaded.
    Embed {
        model: String,
        kind: Kind,
        texts: Vec<String>,
    },
    /// Whether the worker runs in its sandbox.
    Status,
}

/// One answer, a line of JSON, for the request before it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answer {
    Loaded,
    Vectors(Vec<Vec<f32>>),
    Status {
        confined: bool,
        /// Why it runs without its sandbox, when it does.
        why: Option<String>,
    },
    Failed(Failure),
}

/// A failure as it crosses the pipe: a catalogue entry's fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub problem: String,
    pub message: String,
    pub next_step: String,
}

/// Every problem the worker may answer with, so the app reads each back as the catalogue's own.
const PROBLEMS: &[&str] = &[
    "local-models/refused",
    "local-models/hash-mismatch",
    "local-models/wrong-size",
    "local-models/stopped",
    "local-models/ended-early",
    "local-models/disk",
    "local-models/embed",
    "local-models/missing",
    "local-models/unknown-model",
    "local-models/bad-request",
];

impl From<Entry> for Failure {
    fn from(e: Entry) -> Self {
        Self {
            problem: e.problem.to_string(),
            message: e.message,
            next_step: e.next_step,
        }
    }
}

impl Failure {
    /// The catalogue entry back again; a problem the app does not know reads as the worker's own.
    pub fn entry(&self) -> Entry {
        let problem = PROBLEMS
            .iter()
            .find(|p| **p == self.problem)
            .copied()
            .unwrap_or("local-models/worker");
        Entry::new(problem, self.message.clone(), self.next_step.clone())
    }
}

/// What the worker is given when it starts.
#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// The folder of model files, each named by its SHA-256.
    pub models: PathBuf,
    /// How long it waits with nothing asked before it returns.
    pub idle: Duration,
    /// CPU threads a model may use.
    pub threads: usize,
    /// Why it runs without its sandbox, when it does; none when it is confined.
    pub unconfined: Option<String>,
    /// The models it may load, by id.
    pub manifests: &'static [&'static ModelManifest],
}

/// Why [`serve`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// Nothing was asked for `idle`.
    Idle,
    /// Its input closed: the app has gone or let it go.
    Closed,
}

/// Answers each request on `reader` with one line on `writer`, in order, until nothing is asked for the
/// config's `idle` or the input closes. A line is read on a thread of its own, so the wait can end.
pub fn serve<R, W>(reader: R, mut writer: W, config: &WorkerConfig) -> std::io::Result<Ended>
where
    R: BufRead + Send + 'static,
    W: Write,
{
    let (tx, rx) = mpsc::sync_channel::<std::io::Result<String>>(1);
    std::thread::spawn(move || {
        let mut reader = reader;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if tx.send(Ok(line)).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    break;
                }
            }
        }
    });
    let mut loaded: HashMap<&'static str, Embedder> = HashMap::new();
    loop {
        let line = match rx.recv_timeout(config.idle) {
            Ok(line) => line?,
            Err(mpsc::RecvTimeoutError::Timeout) => return Ok(Ended::Idle),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(Ended::Closed),
        };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Request>(&line) {
            Ok(request) => answer(request, config, &mut loaded),
            Err(e) => Answer::Failed(Failure {
                problem: "local-models/bad-request".into(),
                message: format!("The model worker could not read a request: {e}."),
                next_step: "Report it: the app and its worker disagree.".into(),
            }),
        };
        serde_json::to_writer(&mut writer, &answer)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
    }
}

fn answer(
    request: Request,
    config: &WorkerConfig,
    loaded: &mut HashMap<&'static str, Embedder>,
) -> Answer {
    let failed = |e: LocalModelsError| Answer::Failed(e.entry().into());
    match request {
        Request::Status => Answer::Status {
            confined: config.unconfined.is_none(),
            why: config.unconfined.clone(),
        },
        Request::Load { model } => match embedder(&model, config, loaded) {
            Ok(_) => Answer::Loaded,
            Err(a) => a,
        },
        Request::Embed { model, kind, texts } => match embedder(&model, config, loaded) {
            Ok(e) => e.embed(&texts, kind).map_or_else(failed, Answer::Vectors),
            Err(a) => a,
        },
    }
}

/// The model loaded, loading it first if it is not: its files are hashed before anything loads, and a
/// model that does not load is not kept, so the next request checks it again.
fn embedder<'a>(
    id: &str,
    config: &WorkerConfig,
    loaded: &'a mut HashMap<&'static str, Embedder>,
) -> Result<&'a mut Embedder, Answer> {
    let Some(manifest) = config.manifests.iter().find(|m| m.id == id) else {
        return Err(Answer::Failed(Failure {
            problem: "local-models/unknown-model".into(),
            message: format!("The model worker does not know the model {id}."),
            next_step: "Report it: the app and its worker disagree.".into(),
        }));
    };
    match loaded.entry(manifest.id) {
        Slot::Occupied(o) => Ok(o.into_mut()),
        Slot::Vacant(v) => {
            let e = Embedder::load(manifest, &config.models, config.threads, Device::Cpu)
                .map_err(|e| Answer::Failed(e.entry().into()))?;
            Ok(v.insert(e))
        }
    }
}

/// The worker's arguments after [`MODE`]: `--models <dir>`, and optionally `--data <dir>` (the app's data
/// folder, never read) and `--threads <n>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerArgs {
    pub models: PathBuf,
    pub data: Option<PathBuf>,
    pub threads: usize,
}

impl WorkerArgs {
    /// The arguments as the app starts the worker with them, after the program and [`MODE`].
    pub fn to_args(&self) -> Vec<std::ffi::OsString> {
        let mut args = vec!["--models".into(), self.models.clone().into_os_string()];
        if let Some(d) = &self.data {
            args.extend(["--data".into(), d.clone().into_os_string()]);
        }
        args.extend(["--threads".into(), self.threads.to_string().into()]);
        args
    }

    /// Reads them back; what is wrong, in words.
    pub fn parse(args: &[std::ffi::OsString]) -> Result<Self, String> {
        let (mut models, mut data, mut threads) = (None, None, 1usize);
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let mut value = || {
                it.next()
                    .cloned()
                    .ok_or_else(|| format!("{} needs a value", a.to_string_lossy()))
            };
            match a.to_str() {
                Some("--models") => models = Some(PathBuf::from(value()?)),
                Some("--data") => data = Some(PathBuf::from(value()?)),
                Some("--threads") => {
                    threads = value()?
                        .to_string_lossy()
                        .parse()
                        .map_err(|_| "--threads needs a number".to_string())?;
                }
                _ => return Err(format!("unknown argument {}", a.to_string_lossy())),
            }
        }
        Ok(Self {
            models: models.ok_or("--models names the folder of model files")?,
            data,
            threads: threads.max(1),
        })
    }
}

#[cfg(test)]
mod tests;
