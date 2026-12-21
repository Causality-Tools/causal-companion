//! The in-app embedding model (S019, S044), asked through the model worker (S017): the app's own binary in
//! model mode, started the first time a project is mapped or searched by meaning, if the person has
//! downloaded the model; until then search is by words alone. A crash in the worker fails only the request
//! it was working on, never the app; a second within a minute turns in-app models off for the session.

use crate::{App, AppError, Embedding, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_local_models::worker::{Answer, MODE, Request, WorkerArgs};
use cc_local_models::{Kind, QWEN3_EMBEDDING_0_6B_QDRANT as MODEL};
use cc_store::{DataDir, ProjectEntry};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a map's vectors are saved as: a passage's, never a question's (S397).
const PASSAGE: cc_models::Embedded = cc_models::Embedded::Passage;

/// CPU threads the model may use (S472): every core the computer offers, at least four and at most
/// sixteen, so indexing a folder by meaning takes the machine's whole processor while it runs.
fn embed_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(4, std::num::NonZeroUsize::get)
        .clamp(4, 16)
}

/// The in-app models' worker for this session, shared by mapping and every run's searches, and what the
/// person is told about it.
pub struct InAppModels {
    worker: cc_sandbox::ModelWorker,
    /// The links the model's graph is loaded through, made by the app once a session, since the worker
    /// writes nothing.
    linked: AtomicBool,
    /// Why the last query could not be embedded, for the answer's words; none after one that was.
    failed: Mutex<Option<String>>,
    /// Whether the worker runs in its sandbox, once asked: none when it does, else why not.
    sandbox: std::sync::OnceLock<Option<String>>,
}

impl InAppModels {
    /// The worker for the data folder `dir`, run as `program` (the app's own binary).
    pub(crate) fn new(program: std::path::PathBuf, dir: &DataDir) -> Self {
        let mut args = vec![std::ffi::OsString::from(MODE)];
        args.extend(
            WorkerArgs {
                models: dir.models(),
                data: Some(dir.root().to_path_buf()),
                threads: embed_threads(),
            }
            .to_args(),
        );
        Self::with_launch(cc_sandbox::Launch { program, args })
    }

    /// The worker `launch` starts.
    pub(crate) fn with_launch(launch: cc_sandbox::Launch) -> Self {
        Self {
            worker: cc_sandbox::ModelWorker::new(launch),
            linked: AtomicBool::new(false),
            failed: Mutex::new(None),
            sandbox: std::sync::OnceLock::new(),
        }
    }

    /// What the person is told about the in-app models this session, beside their work: that they are off,
    /// or that their worker runs without its sandbox; none while all is well.
    pub fn notice(&self) -> Option<String> {
        if self.worker.is_off() {
            return Some(cc_sandbox::WorkerError::Off.entry().message);
        }
        self.sandbox
            .get()
            .cloned()
            .flatten()
            .map(|why| format!("The in-app model worker runs without its sandbox: {why}."))
    }

    /// Whether in-app models are off for the session.
    pub fn is_off(&self) -> bool {
        self.worker.is_off()
    }

    /// One request and its answer; a failure the worker answers with is its own entry.
    fn ask(&self, request: &Request) -> std::result::Result<Answer, Entry> {
        let line = serde_json::to_string(request).map_err(|e| unreadable(&e))?;
        let answer = self.worker.request(&line).map_err(|e| e.entry())?;
        match serde_json::from_str::<Answer>(&answer).map_err(|e| unreadable(&e))? {
            Answer::Failed(f) => Err(f.entry()),
            answer => Ok(answer),
        }
    }

    /// Ready to embed with the model under `models`: its links made, the worker asked once whether it runs
    /// in its sandbox, and the model loaded after its hashes are checked.
    fn load(&self, models: &Path) -> std::result::Result<(), Entry> {
        if !self.linked.load(Ordering::Relaxed) {
            cc_local_models::link_files(&MODEL, models).map_err(|e| e.entry())?;
            self.linked.store(true, Ordering::Relaxed);
        }
        if self.sandbox.get().is_none()
            && let Answer::Status { why, .. } = self.ask(&Request::Status)?
        {
            let _ = self.sandbox.set(why);
        }
        match self.ask(&Request::Load {
            model: MODEL.id.to_string(),
        })? {
            Answer::Loaded => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    /// One unit vector per text, in order.
    fn embed(
        &self,
        models: &Path,
        texts: &[String],
        kind: Kind,
    ) -> std::result::Result<Vec<Vec<f32>>, Entry> {
        self.load(models)?;
        match self.ask(&Request::Embed {
            model: MODEL.id.to_string(),
            kind,
            texts: texts.to_vec(),
        })? {
            Answer::Vectors(v) if v.len() == texts.len() => Ok(v),
            other => Err(unexpected(&other)),
        }
    }
}

fn unreadable(e: &serde_json::Error) -> Entry {
    Entry::new(
        "app/model-worker-unreadable",
        format!("The in-app model worker's answer could not be read ({e})."),
        "Report it: the app and its model worker disagree.",
    )
}

fn unexpected(answer: &Answer) -> Entry {
    let what = match answer {
        Answer::Loaded => "that it loaded",
        Answer::Vectors(_) => "a different number of vectors",
        Answer::Status { .. } => "its status",
        Answer::Failed(_) => "a failure",
    };
    Entry::new(
        "app/model-worker-unexpected",
        format!("The in-app model worker answered with {what}, not what was asked."),
        "Report it: the app and its model worker disagree.",
    )
}

/// The model behind ingest's [`cc_ingest::Embed`].
/// The embedder, its passages answered from the response cache where they can be (S153): a passage
/// embedded for one Shared project is not embedded again for another. The worker is asked a batch at a
/// time, so a question's search embeds its query between batches of a map's (S044).
struct Model<'a> {
    embedding: &'a Embedding,
    models: &'a Path,
    cache: &'a cc_models::ResponseCache,
    project: &'a str,
    private: bool,
}

impl cc_ingest::Embed for Model<'_> {
    fn model(&self) -> &str {
        MODEL.id
    }

    fn documents(&mut self, texts: &[String]) -> std::result::Result<Vec<Vec<f32>>, Entry> {
        let (project, private) = (Some(self.project), self.private);
        let mut out: Vec<Option<Vec<f32>>> = texts
            .iter()
            .map(|t| self.cache.embedding(project, private, MODEL.id, PASSAGE, t))
            .collect();
        let missing: Vec<String> = texts
            .iter()
            .zip(&out)
            .filter(|(_, v)| v.is_none())
            .map(|(t, _)| t.clone())
            .collect();
        if !missing.is_empty() {
            if !here(self.models) {
                return Err(Entry::new(
                    "app/meaning-model-gone",
                    "The meaning model is no longer on this computer.",
                    "Download it again in Settings › On this computer.",
                ));
            }
            let made = self
                .embedding
                .embed(self.models, &missing, Kind::Document)?;
            let mut made = missing.iter().zip(made);
            for slot in out.iter_mut().filter(|v| v.is_none()) {
                if let Some((text, v)) = made.next() {
                    self.cache
                        .keep_embedding(project, private, MODEL.id, PASSAGE, text, &v);
                    *slot = Some(v);
                }
            }
        }
        Ok(out.into_iter().flatten().collect())
    }
}

/// Whether the meaning model is downloaded: without it, search by words alone is expected, not a failure.
pub(crate) fn downloaded(models: &Path) -> bool {
    here(models)
}

/// Whether every file of the model is here at its size (each is hash-checked as it loads).
fn here(models: &Path) -> bool {
    MODEL.files.iter().all(|f| {
        models
            .join(f.sha256)
            .metadata()
            .is_ok_and(|m| m.len() == f.size)
    })
}

/// Loads the model in the worker if it is here: true once ready, false when it is not downloaded.
fn ready(embedding: &Embedding, models: &Path) -> std::result::Result<bool, Entry> {
    if !here(models) {
        return Ok(false);
    }
    embedding.load(models)?;
    Ok(true)
}

/// A query's vector, with the model's id, for `search_project`; none when the model is not here or
/// could not embed it, so the search goes on by words, and why is kept for the answer's words.
pub(crate) fn query_vector(
    embedding: &Embedding,
    models: &Path,
    text: &str,
) -> Option<(String, Vec<f32>)> {
    if !here(models) {
        return None;
    }
    let made = embedding.embed(models, &[text.to_string()], Kind::Query);
    let mut failed = embedding.failed.lock().unwrap_or_else(|p| p.into_inner());
    match made {
        Ok(mut v) => {
            *failed = None;
            Some((MODEL.id.to_string(), v.pop()?))
        }
        Err(e) => {
            *failed = Some(e.message);
            None
        }
    }
}

/// Why search cannot use meaning although the model is downloaded, in words; none when it can, or when
/// the model is not downloaded, where search by words alone is expected.
pub(crate) fn meaning_failure(embedding: &Embedding, models: &Path) -> Option<String> {
    if !here(models) {
        return None;
    }
    let failed = embedding
        .failed
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let why = match failed {
        Some(why) => why,
        None => ready(embedding, models).err()?.message,
    };
    let why = why.trim_end_matches('.');
    Some(if embedding.is_off() {
        format!("Search found passages by words alone. {why}.")
    } else {
        format!(
            "Search found passages by words alone: the meaning model is downloaded but could not be used ({why})."
        )
    })
}

impl App {
    /// The shared embedder and where its files are, for a run's searches.
    pub(crate) fn embedding(&self) -> (Embedding, std::path::PathBuf) {
        (self.embedder.clone(), self.data_dir().models())
    }

    /// The in-app models' worker for this session, for a caller that tells the person about it beside a
    /// long job, such as the window's status bar.
    pub fn in_app_models(&self) -> Embedding {
        self.embedder.clone()
    }

    /// Embeds the project's chunks not yet embedded by meaning, telling `progress` the chunks done and
    /// to do; none when the model is not downloaded.
    pub fn embed_project(
        &self,
        project: &ProjectEntry,
        progress: impl FnMut(usize, usize),
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<cc_ingest::EmbedReport>> {
        let models = self.data_dir().models();
        if !ready(&self.embedder, &models).map_err(AppError::Work)? {
            return Ok(None);
        }
        let store = self.open_project(&project.id)?;
        let mut model = Model {
            embedding: &self.embedder,
            models: &models,
            cache: &self.cache,
            project: &project.id,
            private: project.private,
        };
        let began = std::time::Instant::now();
        let report = cc_ingest::embed_chunks(&store, &mut model, progress, stop)?;
        cc_models::trace!(
            "embedding: {} passages in {:.1} s, {} had their vectors{}",
            report.embedded,
            began.elapsed().as_secs_f64(),
            report.already,
            if report.stopped { "; stopped" } else { "" }
        );
        Ok(Some(report))
    }
}

impl App {
    /// What the project's search by meaning cannot reach yet, in words, when the meaning model is here and
    /// some of its passages wait for this model's vectors (S019): after the model changes, or while new
    /// passages wait. None when search by meaning reaches every passage, or the model is not downloaded.
    pub fn meaning_behind(&self, project: &ProjectEntry) -> Result<Option<String>> {
        let store = self.open_project(&project.id)?;
        behind_in(&self.data_dir().models(), &store)
    }
}

/// How many of a project's passages the meaning model has embedded (S446); none when the model is
/// not downloaded, where no vector is used, whatever an earlier model left behind.
pub(crate) fn embedded_in(models: &Path, store: &cc_store::ProjectStore) -> Result<Option<usize>> {
    if !here(models) {
        return Ok(None);
    }
    Ok(Some(cc_ingest::meaning_of(store, MODEL.id)?.embedded))
}

/// [`App::meaning_behind`] for a project already open.
pub(crate) fn behind_in(models: &Path, store: &cc_store::ProjectStore) -> Result<Option<String>> {
    if !here(models) {
        return Ok(None);
    }
    Ok(behind_words(&cc_ingest::meaning_of(store, MODEL.id)?))
}

/// "Search by meaning reaches 120 of 400 passages: …", when some wait for the model's vectors.
pub(crate) fn behind_words(m: &cc_ingest::Meaning) -> Option<String> {
    if !m.behind() {
        return None;
    }
    let (n, of) = (m.embedded, m.total);
    Some(match &m.recorded {
        Some(before) if before != MODEL.id => format!(
            "Search by meaning reaches {n} of {of} passages: the meaning model changed to {}, and the rest are \
             being embedded with it. Until then they are found by words alone.",
            MODEL.name
        ),
        _ => format!(
            "Search by meaning reaches {n} of {of} passages: the rest are being embedded with {}, and until then \
             are found by words alone.",
            MODEL.name
        ),
    })
}

/// The embedding model's files made "here" under `models` at their sizes, holding nothing (sparse), so the
/// model worker is asked: for tests with a stand-in worker (S017).
#[cfg(any(test, feature = "test-support"))]
pub fn stand_in_embedding_model(models: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(models)?;
    for f in MODEL.files {
        std::fs::File::create(models.join(f.sha256))?.set_len(f.size)?;
    }
    Ok(())
}

/// The id of the model that embeds, and its files' total size, for the person's words.
pub fn embedding_model() -> (&'static str, &'static str) {
    (MODEL.id, MODEL.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IfMissing;

    const HOLDER: &str = "the test";
    use crate::Keys;
    use cc_store::testing::TempDir;

    fn model_here(models: &Path) {
        stand_in_embedding_model(models).expect("stand-in files");
    }

    #[test]
    fn a_crash_fails_the_search_and_a_second_within_a_minute_turns_in_app_models_off() {
        let t = TempDir::new("app-worker-crash").expect("temp");
        // A stand-in worker that exits at once with a fault.
        let app = App::open(
            t.path().join("data"),
            &Keys::generate(),
            IfMissing::Create,
            HOLDER,
        )
        .expect("open")
        .with_model_worker(cc_sandbox::Launch {
            program: "/usr/bin/false".into(),
            args: Vec::new(),
        });
        let (embedding, models) = app.embedding();
        // Not downloaded: no worker is started, and search by words alone is expected, so nothing is said.
        assert_eq!(query_vector(&embedding, &models, "a question"), None);
        assert_eq!(meaning_failure(&embedding, &models), None);
        model_here(&models);

        assert_eq!(query_vector(&embedding, &models, "a question"), None);
        let said = meaning_failure(&embedding, &models).expect("said");
        assert!(
            said.starts_with("Search found passages by words alone: the meaning model is downloaded but could not be used (The in-app model worker stopped while it was working (it ended with code 1)"),
            "{said}"
        );
        assert_eq!(app.in_app_models().notice(), None);

        // The second crash within the minute: off for the session, and said beside the answer and the work.
        assert_eq!(query_vector(&embedding, &models, "a question"), None);
        let off =
            "In-app models are off for this session: their worker stopped twice within a minute.";
        assert_eq!(
            meaning_failure(&embedding, &models),
            Some(format!("Search found passages by words alone. {off}"))
        );
        assert_eq!(app.in_app_models().notice().as_deref(), Some(off));
        let folder = t.path().join("folder");
        std::fs::create_dir_all(&folder).expect("folder");
        app.new_project("Demo", &folder).expect("made");
        let entry = app.projects().expect("list").remove(0);
        let e = app
            .embed_project(&entry, |_, _| {}, &|| false)
            .expect_err("off");
        assert_eq!(e.entry().problem, "sandbox/models-off");
        assert_eq!(e.entry().message, off);
    }

    /// S097: with search by meaning off, a question's search asks the meaning model nothing, so it finds
    /// by words alone; on, the model is asked (here a stand-in that fails, which is said).
    #[test]
    fn with_search_by_meaning_off_a_search_asks_the_meaning_model_nothing() {
        let t = TempDir::new("app-meaning-off").expect("temp");
        let app = App::open(
            t.path().join("data"),
            &Keys::generate(),
            IfMissing::Create,
            HOLDER,
        )
        .expect("open")
        .with_model_worker(cc_sandbox::Launch {
            program: "/usr/bin/false".into(),
            args: Vec::new(),
        });
        let folder = t.path().join("folder");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(
            folder.join("note.md"),
            "# Note\n\nThe opening moved to May.",
        )
        .expect("note");
        app.new_project("Demo", &folder).expect("made");
        let entry = app.projects().expect("list").remove(0);
        app.map(&entry, |_| {}).expect("mapped");
        let store = app.open_project(&entry.id).expect("store");
        let (embedding, models) = app.embedding();
        model_here(&models);
        let failed = || embedding.failed.lock().expect("lock").clone();
        let off = crate::Levers {
            meaning: false,
            ..crate::Levers::default()
        };
        let found = app
            .fused_passages(&off, &store, &[], "When is the opening?", 5)
            .expect("search");
        assert_eq!(found.len(), 1, "found by its words");
        assert_eq!(failed(), None, "the meaning model was not asked");
        app.fused_passages(
            &crate::Levers::default(),
            &store,
            &[],
            "When is the opening?",
            5,
        )
        .expect("search");
        assert!(failed().is_some(), "on, the meaning model is asked");
    }

    /// S097: a run's own `search_project` follows the levers it was asked with: with System One's
    /// reordering off, System One is not asked; with search by meaning off, the meaning model is not;
    /// each on, it is; and either way the search finds the passage by its words.
    #[tokio::test(flavor = "current_thread")]
    async fn a_runs_search_project_follows_the_reordering_and_meaning_levers() {
        use cc_host::Performer;
        let t = TempDir::new("app-search-levers").expect("temp");
        let app = App::open(
            t.path().join("data"),
            &Keys::generate(),
            IfMissing::Create,
            HOLDER,
        )
        .expect("open")
        .with_model_worker(cc_sandbox::Launch {
            program: "/usr/bin/false".into(),
            args: Vec::new(),
        });
        let folder = t.path().join("folder");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(
            folder.join("note.md"),
            "# Note\n\nThe opening moved to May.",
        )
        .expect("note");
        app.new_project("Demo", &folder).expect("made");
        let entry = app.projects().expect("list").remove(0);
        app.map(&entry, |_| {}).expect("mapped");
        let (embedding, models) = app.embedding();
        model_here(&models);
        let failed = || embedding.failed.lock().expect("lock").clone();
        let s1 = crate::tests::system_one_host(
            "pplx-decider-flash:4b",
            serde_json::json!({"answers": {"type": "noul", "noul": 0.7}}),
        )
        .await;
        let asked = || {
            s1.requests()
                .iter()
                .filter(|r| r.path == "/v1/systemone")
                .count()
        };
        let client = cc_models::OllamaClient::new(
            cc_egress::Gateway::new(
                cc_egress::EgressConfig {
                    model_hosts: vec![cc_egress::HostPort::from_url(&s1.url()).unwrap()],
                    ..cc_egress::EgressConfig::default()
                },
                cc_egress::OutboundLog::memory().0,
            )
            .unwrap(),
            cc_models::HostConfig {
                id: "s1".into(),
                base_url: s1.url(),
                trusted_for_private: true,
                api_key: None,
            },
        );
        let performer = |levers: crate::Levers| crate::work::AppPerformer {
            spans: Default::default(),
            asked_once: Default::default(),
            store: Mutex::new(app.open_project(&entry.id).expect("open")),
            drawn: Mutex::new(Vec::new()),
            routes: crate::Routes::default(),
            project: entry.id.clone(),
            run: "ask-1".into(),
            system_one: Some(cc_models::OllamaSystemOne::new(
                client.clone(),
                "pplx-decider-flash:4b",
            )),
            routed: Mutex::new(None),
            web: None,
            pages: None,
            commands: None,
            approvals: app.approvals(),
            asking: Default::default(),
            embedding: app.embedding(),
            levers,
            readers: Default::default(),
            lost: Default::default(),
            work: Default::default(),
            dialog: Default::default(),
        };
        let call = cc_tools::ToolCall {
            id: cc_core::EffectId(1),
            name: "search_project".into(),
            args: serde_json::json!({"query": "When is the opening?"}),
        };
        let book = cc_core::HandleBook::default();
        let search = async |levers: crate::Levers| {
            performer(levers)
                .tool(call.clone(), &book, None)
                .await
                .expect("searched")
                .text
        };

        // Both off: neither model is asked.
        let shown = search(crate::Levers {
            rerank: false,
            meaning: false,
            ..crate::Levers::default()
        })
        .await;
        assert!(shown.contains("The opening moved to May."), "{shown}");
        assert_eq!(asked(), 0, "System One was not asked");
        assert_eq!(failed(), None, "the meaning model was not asked");
        // Reordering on, meaning still off: System One reorders, the meaning model is still not asked.
        let shown = search(crate::Levers {
            meaning: false,
            ..crate::Levers::default()
        })
        .await;
        assert!(shown.contains("The opening moved to May."), "{shown}");
        assert!(asked() > 0, "System One reordered the search");
        assert_eq!(failed(), None, "the meaning model was not asked");
        // Reordering off, meaning on: System One is not asked again, the meaning model is.
        let before = asked();
        let shown = search(crate::Levers {
            rerank: false,
            ..crate::Levers::default()
        })
        .await;
        assert!(shown.contains("The opening moved to May."), "{shown}");
        assert_eq!(asked(), before, "System One was not asked");
        assert!(failed().is_some(), "the meaning model was asked");
    }

    #[test]
    fn a_worker_without_its_sandbox_is_said() {
        let t = TempDir::new("app-worker-plain").expect("temp");
        // A stand-in answering every request as an unconfined worker answers its status.
        let status = r#"{"status":{"confined":false,"why":"the system refused it"}}"#;
        let app = App::open(
            t.path().join("data"),
            &Keys::generate(),
            IfMissing::Create,
            HOLDER,
        )
        .expect("open")
        .with_model_worker(cc_sandbox::Launch {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                format!("while read line; do echo '{status}'; done").into(),
            ],
        });
        let (embedding, models) = app.embedding();
        model_here(&models);
        // The status is read; the load is then answered with a status, which is not what was asked.
        assert_eq!(query_vector(&embedding, &models, "a question"), None);
        assert_eq!(
            app.in_app_models().notice().as_deref(),
            Some("The in-app model worker runs without its sandbox: the system refused it.")
        );
        let said = meaning_failure(&embedding, &models).expect("said");
        assert!(
            said.contains("answered with its status, not what was asked"),
            "{said}"
        );
    }

    #[test]
    fn what_search_by_meaning_cannot_reach_yet_is_said_and_why() {
        let m = |embedded, recorded: Option<&str>| cc_ingest::Meaning {
            embedded,
            total: 400,
            recorded: recorded.map(str::to_string),
        };
        assert_eq!(behind_words(&m(400, Some(MODEL.id))), None);
        assert_eq!(
            behind_words(&m(120, Some("an-older-model"))).as_deref(),
            Some(
                format!(
                    "Search by meaning reaches 120 of 400 passages: the meaning model changed to {}, and the rest \
                     are being embedded with it. Until then they are found by words alone.",
                    MODEL.name
                )
                .as_str()
            )
        );
        assert_eq!(
            behind_words(&m(390, Some(MODEL.id))).as_deref(),
            Some(
                format!(
                    "Search by meaning reaches 390 of 400 passages: the rest are being embedded with {}, and until \
                     then are found by words alone.",
                    MODEL.name
                )
                .as_str()
            )
        );
    }
}
