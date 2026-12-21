//! The wiring both composition roots share (the app and `harness`, ADR 0050): the data folder and its
//! keys, the person's file, the egress gateway with its outbound log, the model-host registry, and
//! projects with the folder each maps. Neither root holds logic the other lacks, so it lives here once.
//!
//! It prints nothing: every function returns values, and long work takes a progress callback. The
//! keys are handed in, in memory ([`Keys`]): only a composition root asks the keychain for them, and a
//! test opens its data with keys of its own.
//!
//! **The outbound log's HMAC key is derived from the data key** (HKDF-SHA256, no salt, info
//! [`LOG_KEY_INFO`]), not kept as a fourth keychain item: it needs no extra keychain prompt, it is
//! the same on every run with the same data, and whoever lacks the data key cannot test a guessed
//! payload against the log's hashes.

use cc_catalogue::{Catalogued, Entry};
use cc_egress::{EgressConfig, EgressError, Gateway, HostPort, JsonlFileSink, OutboundLog};
use cc_ingest::{Caps, IngestError, MapReport, Progress};
use cc_models::{Abilities, HostView, Hosts, ModelsError, Role};
use cc_store::{DataDir, Key, Migrations, PersonStore, ProjectEntry, ProjectStore, StoreError};
use hkdf::Hkdf;
use serde::Serialize;
use sha2::Sha256;
use std::path::{Path, PathBuf};

/// The outbound log, inside the data folder (Architecture.md, Data).
pub const OUTBOUND_LOG: &str = "logs/outbound.jsonl";

/// What the outbound log's key is derived under.
pub const LOG_KEY_INFO: &[u8] = b"causal-companion outbound log key v1";

/// The tables this crate owns in each project's file: the folder the project maps, each run's
/// steps, and the last answer. Kept in the project's own file, so deleting the project erases them
/// with everything else. Append a step; never edit one.
pub const MIGRATIONS: Migrations = (
    "app",
    &[
        "CREATE TABLE source_folder (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            path TEXT NOT NULL CHECK (length(trim(path)) > 0)
        );",
        "CREATE TABLE run_step (
            run TEXT NOT NULL,
            step INTEGER NOT NULL,
            operation TEXT NOT NULL,
            role TEXT,
            after INTEGER,
            reason TEXT NOT NULL CHECK (length(trim(reason)) > 0),
            used TEXT NOT NULL CHECK (json_valid(used)),
            PRIMARY KEY (run, step)
        );
        CREATE TABLE last_answer (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            run TEXT NOT NULL,
            answer TEXT NOT NULL CHECK (json_valid(answer)),
            saved_at INTEGER NOT NULL
        );",
        // The modules a project has switched on, by name (S139).
        "CREATE TABLE project_module (name TEXT PRIMARY KEY CHECK (length(trim(name)) > 0));",
        // A project reads several folders, one the Working Folder (S160, ADR 0085). The folder it had
        // becomes its Working Folder and keeps its documents' paths, so nothing is mapped again.
        "CREATE TABLE project_folder (
            id INTEGER PRIMARY KEY,
            path TEXT NOT NULL UNIQUE CHECK (length(trim(path)) > 0),
            prefix TEXT NOT NULL UNIQUE,
            working INTEGER NOT NULL DEFAULT 0 CHECK (working IN (0, 1)),
            added_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        INSERT INTO project_folder (path, prefix, working) SELECT path, '', 1 FROM source_folder;
        DROP TABLE source_folder;",
        // The Working Document (S162, ADR 0085).
        working::STEP,
        // The web pages saved into the Working Folder (S169).
        web::STEP,
        // Every delivered answer by its run, so one in the thread can be put into the Working Document
        // (S166); the last answer is kept as before.
        "CREATE TABLE answer (
            run TEXT PRIMARY KEY CHECK (length(trim(run)) > 0),
            answer TEXT NOT NULL CHECK (json_valid(answer)),
            saved_at INTEGER NOT NULL
        );
        INSERT INTO answer (run, answer, saved_at) SELECT run, answer, saved_at FROM last_answer;",
        // Claims put into the Working Document, mapped on each save until the editor opens it again (S166).
        working::PENDING_STEP,
        // The project's chat, its turns with their parents (S028).
        chat::STEP,
        // What each run cost, and each improve pass by the run it started from (S101).
        improve::STEP,
        // Each change the agent's file tools made, with what undoing it needs (S070).
        changes::STEP,
        // The profile each chat turn's run was given, by its run (S104).
        profile::STEP,
        // The chat turns a scheduled task's runs asked, by turn (S114).
        chat::SCHEDULED_STEP,
        // Each module a project uses with its role, the modules offered to it, and each run's framing
        // (S118).
        modules::ROLE_STEP,
        // The chat's full-text index, for search across chats (S115).
        chat_search::FTS_STEP,
        // The project's angles, copied from the person's library, and the angles that answered each
        // run (S119).
        angles::STEP,
        // The project's copies of document types, and each document's type, detected and chosen
        // (S120).
        doc_types::STEP,
        // The one backup kept of each file the agent first changed (S191).
        changes::BACKUP_STEP,
        // A skill's checklist (S220).
        checklist::STEP,
        // The version and the hash each module a project switches on had at that moment (S311).
        modules::PIN_STEP,
        // A module's hash covers the files its manifest names, so a pin kept before that is cleared
        // (S317).
        modules::PIN_FILES_STEP,
    ],
);

/// What to do when the data folder holds no data yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IfMissing {
    /// Make the data folder and its keys: the first run.
    Create,
    /// Refuse with [`AppError::NoData`], before the keychain is asked ([`data_folder`]).
    Refuse,
}

/// Why the app could not do what was asked. Each has its catalogue entry.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("there is no data in {0}")]
    NoData(PathBuf),
    #[error("the outbound log at {path} could not be opened: {why}")]
    OutboundLog { path: PathBuf, why: String },
    #[error("a project needs a name")]
    EmptyName,
    #[error("a project called {0} already exists")]
    ProjectExists(String),
    #[error("a project cannot draw on itself")]
    DrawsOnItself(String),
    #[error("the folder {0} does not exist")]
    NoSuchFolder(PathBuf),
    #[error("{0} is not a folder")]
    NotAFolder(PathBuf),
    #[error("the project {0} has no folder to map")]
    NoFolder(String),
    #[error("{project} is mapped Deep and no model may read it")]
    NoDeepMapper { project: String, next_step: String },
    #[error("a question is being answered")]
    QuestionRunning,
    #[error("the project already reads {0}")]
    FolderTwice(PathBuf),
    #[error("{folder} overlaps the project's folder {other}")]
    FolderOverlaps { folder: PathBuf, other: PathBuf },
    #[error("{folder} is already read by the project {project}")]
    FolderIsProject {
        folder: PathBuf,
        project: String,
        its: PathBuf,
    },
    #[error("{0} is not one of the project's folders")]
    NotTheProjectsFolder(PathBuf),
    #[error("{0} is the Working Folder")]
    RemovingWorkingFolder(PathBuf),
    #[error("the two passphrases differ")]
    PassphrasesDiffer,
    #[error("{to} is inside {folder}, which the project {project} reads")]
    ExportInsideFolder {
        to: PathBuf,
        folder: PathBuf,
        project: String,
    },
    #[error("the project has no Working Folder")]
    NoWorkingFolder,
    #[error("{0} could not be found")]
    DocumentGone(PathBuf),
    #[error("{0} is not a Word document")]
    NotAWordDocument(PathBuf),
    #[error("{0} is open in Word")]
    OpenInWord(PathBuf),
    #[error("{file} is outside the Working Folder {folder}")]
    OutsideWorkingFolder { file: PathBuf, folder: PathBuf },
    #[error("the backup {to} could not be written: {why}")]
    BackupNotWritten { to: PathBuf, why: String },
    #[error("{0:?} can't be a document's name")]
    BadDocumentName(String),
    #[error("{0} already exists")]
    NameTaken(PathBuf),
    #[error("{to} could not be written: {why}")]
    DocumentNotWritten { to: PathBuf, why: String },
    #[error("the project has no Working Document")]
    NoWorkingDocument,
    #[error("{file} could not be saved: {why}")]
    NotSaved { file: PathBuf, why: String },
    #[error("{0} changed outside the app")]
    ChangedOutside(PathBuf),
    #[error("an edit fell inside {0}'s tracked change")]
    EditInTheirChange(String),
    #[error("the editor's save is not a Word document")]
    EditorSaveNotWord,
    #[error("{0}")]
    DraftIncomplete(String),
    #[error("{document} is outside {folder}")]
    WorkingDocumentLeft { document: PathBuf, folder: PathBuf },
    #[error("{0} is not a web address")]
    NotAWebAddress(String),
    #[error("{0} was not fetched: Internet access is Offline")]
    WebOffline(String),
    #[error("{url} answered {status}")]
    WebRefused {
        url: String,
        status: u16,
        said: String,
    },
    #[error("{0} is over 200 MB")]
    WebTooLarge(String),
    #[error("{url} is a {kind} the app can't read")]
    WebTypeUnread { url: String, kind: String },
    #[error("{0} is already saved")]
    WebSavedBefore(String),
    #[error("the project {0} has no answer to draft from yet")]
    NoLastAnswer(String),
    #[error("that answer is no longer kept")]
    AnswerGone,
    #[error("the project {0} has nothing mapped yet")]
    NotMapped(String),
    #[error("there is no in-app model called {0}")]
    NoSuchModel(String),
    #[error("downloading {name} needs a yes")]
    NeedsYes {
        id: String,
        name: String,
        size: String,
    },
    /// A pull onto a host needs the person's yes, once they have seen its size and licence (S015).
    #[error("pulling {model} onto {host} needs a yes")]
    PullNeedsYes {
        host: String,
        model: String,
        size: String,
        limits: Option<String>,
    },
    /// Only an Ollama host pulls models; an SGLang or vLLM server serves the one it was started with.
    #[error("{0} is not an Ollama host")]
    PullNotOllama(String),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Egress(#[from] EgressError),
    #[error(transparent)]
    Tailnet(#[from] cc_egress::TailnetError),
    #[error("{0}")]
    Models(#[from] ModelsError),
    #[error(transparent)]
    Ingest(#[from] IngestError),
    /// A failure in the graph, the Wiki or extraction, in its own catalogue words.
    #[error("{}", .0.message)]
    Work(Entry),
}

impl Catalogued for AppError {
    fn entry(&self) -> Entry {
        match self {
            AppError::NoData(path) => Entry::new(
                "app/no-data",
                format!(
                    "There is no Causal Companion data in {} yet.",
                    path.display()
                ),
                "Open the app once to set it up, or name another folder.",
            ),
            AppError::OutboundLog { path, why } => Entry::new(
                "app/outbound-log",
                format!(
                    "The record of what leaves this computer, {}, could not be opened ({why}), so nothing may leave it.",
                    path.display()
                ),
                "Check the disk has space and the file can be written, then try again.",
            ),
            AppError::EmptyName => Entry::new(
                "app/empty-name",
                "A project needs a name.",
                "Give it a name, then try again.",
            ),
            AppError::DrawsOnItself(name) => Entry::new(
                "app/draws-on-itself",
                format!("{name} cannot draw on itself: its own folder is already its source."),
                "Choose another of your projects to draw on.",
            ),
            AppError::ProjectExists(name) => Entry::new(
                "app/project-exists",
                format!("There is already a project called {name}."),
                "Choose another name, or open that project.",
            ),
            AppError::NoSuchFolder(p) => Entry::new(
                "app/no-such-folder",
                format!("The folder {} could not be found.", p.display()),
                "Check the path, then try again.",
            ),
            AppError::NotAFolder(p) => Entry::new(
                "app/not-a-folder",
                format!("{} is a file, not a folder.", p.display()),
                "Choose the folder that holds it instead.",
            ),
            AppError::NoFolder(name) => Entry::new(
                "app/no-folder",
                format!("The project {name} has no folder to map."),
                "Make a new project with its folder.",
            ),
            AppError::NoDeepMapper { project, next_step } => Entry::new(
                "app/no-deep-mapper",
                format!(
                    "Map again was not started: {project} is mapped Deep, and no model is set up that may read it. What the map made is kept."
                ),
                format!("{next_step} Or choose Fast, then map again."),
            ),
            AppError::QuestionRunning => Entry::new(
                "app/question-running",
                "Map again was not started while a question is being answered: what it reads in depth would go into the map as it is taken away. What the map made is kept.",
                "Map again once the answer has ended.",
            ),
            AppError::FolderTwice(p) => Entry::new(
                "app/folder-twice",
                format!("The project already reads {}.", p.display()),
                "Nothing changed; choose another folder.",
            ),
            AppError::FolderOverlaps { folder, other } => Entry::new(
                "app/folder-overlaps",
                if folder.starts_with(other) {
                    format!(
                        "{} is inside {}, which the project already reads.",
                        folder.display(),
                        other.display()
                    )
                } else {
                    format!(
                        "{} holds {}, which the project already reads.",
                        folder.display(),
                        other.display()
                    )
                },
                "Nothing changed: a folder is read once. Remove the other first to read this one instead.",
            ),
            AppError::FolderIsProject {
                folder,
                project,
                its,
            } => Entry::new(
                "app/folder-is-project",
                if folder == its {
                    format!(
                        "{} is already the project {project}'s folder.",
                        folder.display()
                    )
                } else {
                    format!(
                        "{} overlaps {}, the project {project}'s folder.",
                        folder.display(),
                        its.display()
                    )
                },
                format!(
                    "Draw on {project} instead with Add a project…, so nothing is mapped twice (`harness project draw-on` does the same); or keep it as a folder too (`harness project folder … add --keep` does the same)."
                ),
            ),
            AppError::NotTheProjectsFolder(p) => Entry::new(
                "app/not-the-projects-folder",
                format!("{} is not one of the project's folders.", p.display()),
                "List them with harness inspect, or in Sources.",
            ),
            AppError::RemovingWorkingFolder(p) => Entry::new(
                "app/removing-working-folder",
                format!(
                    "{} is the Working Folder, so it can't be removed.",
                    p.display()
                ),
                "Make another folder the Working Folder first, then remove this one.",
            ),
            AppError::PassphrasesDiffer => Entry::new(
                "app/passphrases-differ",
                "The two passphrases are not the same.",
                "Nothing was written. Type the passphrase again in both boxes, then export again.",
            ),
            AppError::ExportInsideFolder {
                to,
                folder,
                project,
            } => Entry::new(
                "app/export-inside-folder",
                if to == folder {
                    format!(
                        "{} is a folder the project {project} reads, and an export is never written into your work.",
                        to.display()
                    )
                } else {
                    format!(
                        "{} is inside {}, a folder the project {project} reads, and an export is never written into your work.",
                        to.display(),
                        folder.display()
                    )
                },
                "Nothing was written. Choose a folder no project reads, then export again.",
            ),
            AppError::NoWorkingFolder => Entry::new(
                "app/no-working-folder",
                "The project has no Working Folder for its document.",
                "Add a folder to the project first; the first is its Working Folder.",
            ),
            AppError::DocumentGone(p) => Entry::new(
                "app/document-gone",
                format!("{} could not be found.", p.display()),
                "Check it has not been moved or renamed, then choose it again.",
            ),
            AppError::NotAWordDocument(p) => Entry::new(
                "app/not-a-word-document",
                format!(
                    "{} is not a Word document, so it can't be the Working Document.",
                    p.display()
                ),
                "Choose a Word file (.docx), or create a new one.",
            ),
            AppError::OpenInWord(p) => Entry::new(
                "app/open-in-word",
                format!(
                    "{} is open in Word, so the app can't safely edit it.",
                    p.display()
                ),
                "Close it in Word, then choose it again.",
            ),
            AppError::OutsideWorkingFolder { file, folder } => Entry::new(
                "app/outside-working-folder",
                format!(
                    "{} is outside the Working Folder, {}.",
                    file.display(),
                    folder.display()
                ),
                "Copy it into the Working Folder (the original is left as it is), or choose a file there.",
            ),
            AppError::BackupNotWritten { to, why } => Entry::new(
                "app/backup-not-written",
                format!(
                    "The backup {} could not be written ({why}), so the file was not made the Working Document.",
                    to.display()
                ),
                "Check the disk has space and the folder can be written to, or make a backup yourself and choose I have a backup.",
            ),
            AppError::BadDocumentName(name) => Entry::new(
                "app/bad-document-name",
                format!("“{name}” can't be a document's name."),
                "Give it a name without / or :, not starting with a dot.",
            ),
            AppError::NameTaken(p) => Entry::new(
                "app/name-taken",
                format!("{} already exists, so nothing was made.", p.display()),
                "Give the new document another name, or choose that file instead.",
            ),
            AppError::DocumentNotWritten { to, why } => Entry::new(
                "app/document-not-written",
                format!(
                    "{} could not be written ({why}), so nothing was made.",
                    to.display()
                ),
                "Check the disk has space and the Working Folder can be written to, then try again.",
            ),
            AppError::NoWorkingDocument => Entry::new(
                "app/no-working-document",
                "The project has no Working Document.",
                "Choose a Word file in the Working Folder, or create one.",
            ),
            AppError::NotSaved { file, why } => Entry::new(
                "app/not-saved",
                format!(
                    "{} could not be saved ({why}); the file is as it was, and your edits are still in the editor.",
                    file.display()
                ),
                "Check the disk has space and the folder can be written to, then save again.",
            ),
            AppError::ChangedOutside(p) => Entry::new(
                "app/changed-outside",
                format!(
                    "{} was changed outside the app since you opened it, so it was not saved over.",
                    p.display()
                ),
                "Choose whose edits to keep; the other's are kept as a copy beside it.",
            ),
            AppError::EditInTheirChange(author) => Entry::new(
                "app/edit-in-their-change",
                format!(
                    "An edit falls inside {author}'s tracked change, which the editor would write as theirs, so it was not saved."
                ),
                "Undo that edit, then accept or reject their change in the margin first, or make the edit in Word (Open in Word).",
            ),
            AppError::EditorSaveNotWord => Entry::new(
                "app/editor-save-not-word",
                "The editor handed back something that is not a Word document, so nothing was saved.",
                "Save again; if it happens again, close the document and open it again.",
            ),
            AppError::WorkingDocumentLeft { document, folder } => Entry::new(
                "app/working-document-left",
                format!(
                    "The Working Document, {}, is not in {}: it would stay where it is and stop being the Working Document.",
                    document.display(),
                    folder.display()
                ),
                "Say yes to change the Working Folder anyway, then choose or create a Working Document there.",
            ),
            AppError::NotAWebAddress(url) => Entry::new(
                "app/not-a-web-address",
                format!("“{url}” is not a web address the app can fetch."),
                "Give an address starting http:// or https://.",
            ),
            AppError::WebOffline(url) => Entry::new(
                "app/web-offline",
                format!(
                    "{url} was not fetched: Internet access is set to Offline, so nothing leaves this computer."
                ),
                "Change it in Settings › Internet access, then add the address again.",
            ),
            AppError::WebRefused { url, status, said } => Entry::new(
                "app/web-refused",
                if said.is_empty() {
                    format!("{url} answered {status}, so nothing was saved.")
                } else {
                    format!("{url} answered {status} (“{said}”), so nothing was saved.")
                },
                "Check the address in a browser, then add it again.",
            ),
            AppError::WebTooLarge(url) => Entry::new(
                "app/web-too-large",
                format!("{url} is over 200 MB, so nothing was saved."),
                "Download it yourself and add the folder it is in.",
            ),
            AppError::WebTypeUnread { url, kind } => Entry::new(
                "app/web-type-unread",
                format!("{url} is a {kind}, which the app can't read, so nothing was saved."),
                "Add a page or a document the app reads: a web page, PDF, Word, Excel, PowerPoint or text.",
            ),
            AppError::WebSavedBefore(url) => Entry::new(
                "app/web-saved-before",
                format!("{url} is already saved in the Working Folder."),
                "Use Fetch again to replace it with the page as it is now.",
            ),
            AppError::DraftIncomplete(missing) => Entry::new(
                "app/draft-incomplete",
                missing.clone(),
                "Finish that step, then make the project; nothing has been made.",
            ),
            AppError::AnswerGone => Entry::new(
                "app/answer-gone",
                "That answer is no longer kept.".to_string(),
                "Ask the question again, then put its answer in.",
            ),
            AppError::NoLastAnswer(name) => Entry::new(
                "app/no-last-answer",
                format!("The project {name} has no answer to draft from yet."),
                "Ask it a question first; its answer is kept for drafting.",
            ),
            AppError::NoSuchModel(id) => Entry::new(
                "app/no-such-model",
                format!("There is no in-app model called {id}."),
                "List them with harness model list.",
            ),
            AppError::PullNeedsYes {
                host,
                model,
                size,
                limits,
            } => Entry::new(
                "app/pull-needs-yes",
                format!(
                    "Pulling {model} onto {host} needs your yes: it is {size}.{}",
                    limits.as_ref().map(|l| format!(" {l}")).unwrap_or_default()
                ),
                format!("Run harness host pull {host} {model} --yes to agree."),
            ),
            AppError::PullNotOllama(host) => Entry::new(
                "app/pull-not-ollama",
                format!(
                    "{host} is not an Ollama host, so it cannot pull a model: an SGLang or vLLM server serves the one it was started with."
                ),
                "Pull the model onto an Ollama host, or start the server with it.",
            ),
            AppError::NeedsYes { id, name, size } => Entry::new(
                "app/needs-yes",
                format!("Downloading {name} needs your yes: it is {size}."),
                format!("Run harness model get {id} --yes to agree."),
            ),
            AppError::NotMapped(name) => Entry::new(
                "app/not-mapped",
                format!(
                    "The project {name} has nothing mapped yet, so there is nothing to answer from."
                ),
                format!(
                    "Map it first with Map this folder, at the foot of the project (`harness map \"{name}\"` does the same), then ask again."
                ),
            ),
            AppError::Store(e) => e.entry(),
            AppError::Egress(e) => e.entry(),
            AppError::Tailnet(e) => e.entry(),
            AppError::Models(e) => e.entry(),
            AppError::Ingest(e) => e.entry(),
            AppError::Work(e) => e.clone(),
        }
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

/// Now, in milliseconds since 1970, for approvals' expiry.
pub(crate) fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Now, as an ISO 8601 UTC date and time to the second (`2026-11-05T01:02:03Z`), for the Wiki's
/// written-at times and the app's last update check.
pub fn utc_now_iso() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    iso_8601_utc(secs)
}

/// Seconds since 1970 as an ISO 8601 UTC date and time, by the proleptic Gregorian calendar.
pub(crate) fn iso_8601_utc(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Days to a civil date (Howard Hinnant's algorithm), eras of 400 years from 0000-03-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Whether `root` already holds the person's data.
pub fn has_data(root: &Path) -> bool {
    DataDir::new(root).person_db().exists()
}

/// The outbound log's HMAC key: HKDF-SHA256 over the data key with [`LOG_KEY_INFO`].
pub fn log_key(data_key: &[u8; 32]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(None, data_key);
    let mut out = [0u8; 32];
    // A 32-byte output is always within HKDF-SHA256's limit.
    hk.expand(LOG_KEY_INFO, &mut out)
        .unwrap_or_else(|_| unreachable!("32 bytes is a valid length"));
    out
}

/// What a model on a host is for, from the abilities its host declares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    /// It chats: it can plan, read, extract and answer, once measured.
    Chat,
    /// A System One decision model: it answers choices, yes or no and scores, not chat.
    SystemOne,
    /// It makes embeddings; the app makes its own, so it is not used.
    Embedding,
    /// Something else; what the host says it offers.
    Other(Vec<String>),
}

impl ModelKind {
    /// From Ollama's `capabilities` (`/api/show`).
    pub fn from_capabilities(capabilities: &[String]) -> Self {
        let has = |c: &str| capabilities.iter().any(|x| x == c);
        if has("completion") {
            ModelKind::Chat
        } else if has("decision") {
            ModelKind::SystemOne
        } else if has("embedding") {
            ModelKind::Embedding
        } else {
            ModelKind::Other(capabilities.to_vec())
        }
    }
}

/// Whether the drafter goes to a model with the planner and answerer's pin (S341), as the pool routes it
/// ([`cc_models::Pool::drafts_with_planner`]): the planner is pinned to the model, it passed the writing
/// measure, and the drafter has no pin of its own anywhere.
fn drafts_with_planner(pins: &[(Role, String, String)], pinned: &[Role], fits: &[Role]) -> bool {
    pinned.contains(&Role::Planner)
        && fits.contains(&Role::Drafter)
        && !pins.iter().any(|(role, _, _)| *role == Role::Drafter)
}

/// One model on a host, as a person sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ModelReport {
    pub name: String,
    pub kind: ModelKind,
    /// What a probe measured, if it was measured on this digest and Ollama version.
    pub abilities: Option<Abilities>,
    /// The roles those measurements fit.
    pub fits: Vec<Role>,
    /// The roles the person pinned to this model on this host (S013).
    pub pinned: Vec<Role>,
    /// The drafter goes here too, having no pin of its own: the planner and answerer is pinned to this
    /// model and it passed the writing measure (S341).
    pub drafts_with_planner: bool,
    /// The thinking effort it is asked for, on a host that takes one (S134): none on Ollama.
    pub effort: Option<cc_models::Effort>,
    /// How the probe measured each ability, one line each (only just after a probe).
    pub notes: Vec<String>,
    /// Why it could not be read or measured, in plain words.
    pub problem: Option<String>,
    /// For a decision model (S360): what it is to the app, its revision, and what a test of its host
    /// found it serves, a line each.
    pub decision: Vec<String>,
    /// For a decision model on the app's list (S420): the roles of System One it can be pinned to,
    /// each with whether the person pinned it to this model on this host. Empty for any other model.
    pub decision_pins: Vec<(cc_models::DecisionRole, bool)>,
}

/// The roles of System One a decision model can be pinned to, each with whether it is pinned to this
/// model on this host (S420): none for a model off the app's list, which is never pinned.
fn decision_pin_choices(
    pins: &[(cc_models::DecisionRole, String, String)],
    host: &str,
    model: &str,
) -> Vec<(cc_models::DecisionRole, bool)> {
    if cc_models::listed(model).is_none() {
        return Vec::new();
    }
    cc_models::DecisionRole::ALL
        .into_iter()
        .map(|role| {
            let pinned = pins
                .iter()
                .any(|(r, h, m)| *r == role && h == host && m == model);
            (role, pinned)
        })
        .collect()
}

/// A decision model on a host, in lines for the host list: what it is to the app, its revision, and
/// what the last test of its host found (S360). A model off the app's list is said not to be used.
pub fn decision_lines(model: &str, held: Option<&cc_models::Held>) -> Vec<String> {
    use cc_models::{DecisionRole, Served};
    let Some(listed) = cc_models::listed(model) else {
        return vec![cc_models::listed_words(model)];
    };
    let mut lines = Vec::new();
    let has = |r: DecisionRole| listed.roles.contains(&r);
    lines.push(
        match (has(DecisionRole::Decider), has(DecisionRole::Fallback)) {
            (true, _) => "the decision model",
            (false, true) => "the fallback, asked where the decision model does not answer",
            (false, false) => "a decision model",
        }
        .to_string(),
    );
    let Some(held) = held else {
        return lines;
    };
    // A digest is a revision; a host that gives none is known by the name it serves under.
    if held.digest != held.model && !held.digest.trim().is_empty() {
        let short: String = held
            .digest
            .trim_start_matches("sha256:")
            .chars()
            .take(12)
            .collect();
        lines.push(format!("revision {short}"));
    }
    match &held.capability {
        None => lines.push("not tested on this host yet: measure the host to test it".to_string()),
        Some(c) => {
            lines.push(match &c.decisions {
                Served::Yes => "answers decisions".to_string(),
                other => format!("decisions: {}", other.words()),
            });
            lines.push(match (&c.locate, c.offsets) {
                (Served::Yes, Some(unit)) => {
                    format!("finds exact spans (Locate), counted in {}", unit.words())
                }
                (Served::Yes, None) => "finds exact spans (Locate)".to_string(),
                (Served::No(_), _) => "Locate: not served by this host".to_string(),
                (Served::Untested, _) => "Locate: not tested".to_string(),
            });
            let mut on = format!("tested on {}", c.runtime);
            // A runtime that names what runs it already is not said twice.
            if !c.backend.is_empty() && !c.runtime.contains(&c.backend) {
                on.push_str(&format!(" ({})", c.backend));
            }
            if !c.quantisation.is_empty() {
                on.push_str(&format!(", {}", c.quantisation));
            }
            lines.push(on);
        }
    }
    lines
}

impl ModelReport {
    fn new(name: &str, kind: ModelKind) -> Self {
        Self {
            name: name.to_string(),
            kind,
            abilities: None,
            fits: Vec::new(),
            pinned: Vec::new(),
            drafts_with_planner: false,
            effort: None,
            notes: Vec::new(),
            decision: Vec::new(),
            decision_pins: Vec::new(),
            problem: None,
        }
    }

    fn measured(mut self, abilities: Abilities) -> Self {
        self.fits = Role::ALL
            .into_iter()
            .filter(|r| abilities.fits(*r))
            .collect();
        self.abilities = Some(abilities);
        self
    }
}

/// How calls reach a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Https,
    /// Plain HTTP on this machine.
    ThisMachine,
    /// Plain HTTP to a private or tailnet address, or a local name.
    PrivateNetwork,
    /// Plain HTTP the app cannot place on a private network, added with the person's yes.
    PlainHttpAccepted,
}

impl Transport {
    /// How calls reach `url`, judged by where its name resolves, not by the name alone.
    async fn of(url: &str) -> Result<Self> {
        if url.trim().to_ascii_lowercase().starts_with("https://") {
            return Ok(Transport::Https);
        }
        if HostPort::from_url(url)?.is_loopback() {
            return Ok(Transport::ThisMachine);
        }
        Ok(match cc_models::plain_http_risk_resolved(url).await? {
            None => Transport::PrivateNetwork,
            Some(_) => Transport::PlainHttpAccepted,
        })
    }
}

/// The warning a person agrees to before a host reached over plain HTTP through the app's own
/// Tailscale connection is trusted with Private projects (S132), in plain words: what the library
/// is, and what a yes accepts. `address` is the host's, as `host:port` or as it was saved.
pub fn preview_warning(address: &str) -> String {
    let address =
        HostPort::from_url(address).map_or_else(|_| address.to_string(), |hp| hp.to_string());
    ModelsError::PreviewConnectionRisk { address }
        .entry()
        .words()
}

/// The longest the live line waits for a host's state before saying it is not answering (S322), so
/// it never holds the app's other requests for long.
pub const STATE_LIMIT: std::time::Duration = std::time::Duration::from_secs(3);
/// How often the live line asks again a host it found not answering (S322).
pub const DOWN_RECHECK: std::time::Duration = std::time::Duration::from_secs(30);

/// The state of a host that gave none within [`STATE_LIMIT`].
fn no_state_in_time() -> cc_models::HostState {
    cc_models::HostState {
        problem: Some(format!(
            "no answer within {} seconds",
            STATE_LIMIT.as_secs()
        )),
        ..cc_models::HostState::default()
    }
}

/// How often a host that answers while its listing still fails is listed again (S319).
pub const RELIST_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// The rule behind [`App::relist_due`]: a host whose listing failed is listed again when it answers,
/// at once if the window was never told to, else once [`RELIST_EVERY`] has passed since it was.
pub fn relist_now(
    answering: bool,
    told: Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    answering && told.is_none_or(|t| now.saturating_duration_since(t) >= RELIST_EVERY)
}

/// A host and its models, as a person sees it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HostReport {
    pub id: String,
    pub base_url: String,
    pub transport: Transport,
    /// Whether the person trusts it with Private projects: only then do Private projects' map,
    /// questions and answers go to it. Hosts on this computer are trusted when added.
    pub trusted_for_private: bool,
    /// Trusted, and Private projects are not sent to it yet (S132): it is reached over plain HTTP
    /// through the app's own Tailscale connection just now, whose warning the person has not yet
    /// agreed to for this host ([`preview_warning`]).
    pub private_waits: bool,
    /// The host has an API key set (S133); the key itself is never in a report.
    pub has_api_key: bool,
    /// What serves there: Ollama, or an OpenAI-compatible server (SGLang, vLLM).
    pub kind: cc_models::HostKind,
    /// The server's version when it answered: Ollama's, or "vLLM 0.29.0" and the like.
    pub version: Option<String>,
    pub models: Vec<ModelReport>,
    /// Why it could not be read just now, in plain words.
    pub problem: Option<String>,
    /// Not read yet: what the app keeps of it is shown while it is read (S322).
    pub reading: bool,
}

impl HostReport {
    /// Whether any model on it chats.
    pub fn has_chat_model(&self) -> bool {
        self.models.iter().any(|m| m.kind == ModelKind::Chat)
    }
    /// Whether it holds System One decision models.
    pub fn has_system_one(&self) -> bool {
        self.models.iter().any(|m| m.kind == ModelKind::SystemOne)
    }
}

/// Where adding a host is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostStep<'a> {
    /// The host answered as Ollama, holding these models.
    Found { version: &'a str, models: usize },
    /// Measuring a chat model: a few short calls.
    Measuring { model: &'a str },
    /// What of a chat model is being measured now (S423).
    Part {
        model: &'a str,
        what: cc_models::Measure,
    },
}

/// A model host to add, as the person gives it once (S423).
#[derive(Debug, Clone, Copy, Default)]
pub struct NewHost<'a> {
    pub url: &'a str,
    /// The person's yes to plain HTTP the app cannot place on a private network.
    pub accept_plain_http: bool,
    /// The key its server was started with, when it has one.
    pub api_key: Option<&'a str>,
    /// Trust it with Private projects as it is added.
    pub trust: bool,
}

/// A host just added, and measured.
#[derive(Debug, Clone, PartialEq)]
pub struct AddedHost {
    pub host: HostReport,
    /// Trust was asked for and waits for the person's yes to this warning (S132): the host is added,
    /// and not trusted yet.
    pub trust_asks: Option<String>,
}

/// A new project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProject {
    pub id: String,
    pub name: String,
    pub folder: PathBuf,
    pub sharing: Sharing,
}

/// What parsing and indexing a project's folder did. Extraction follows, with [`App::extract`].
#[derive(Debug, Clone, PartialEq)]
pub struct Mapped {
    /// The folders mapped, in the order added.
    pub folders: Vec<PathBuf>,
    pub report: MapReport,
    /// How many of the files seen are pages the person wrote in the project's Wiki, read as documents
    /// (ADR 0123, S344).
    pub own_pages: usize,
}

impl Mapped {
    /// What a map says of the person's own Wiki pages it read as documents (S344); none when it read
    /// none.
    pub fn own_pages_words(&self) -> Option<String> {
        match self.own_pages {
            0 => None,
            1 => Some(
                "1 of them is a page you wrote in the Wiki's folder, read as a document.".into(),
            ),
            n => Some(format!(
                "{n} of them are pages you wrote in the Wiki's folder, read as documents."
            )),
        }
    }
}

/// The levers a question is asked with (S097): each part of the harness a paired eval can switch off to
/// measure what it adds, as `harness eval --arm-b` names them. Every one is on by default but lesson
/// writing (S099), and System One's uses act at provisional lines fixed in code (S361, ADR 0125), as
/// the person's questions run; the window never changes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Levers {
    /// The Wiki's index, the project's and each drawn on project's, orients the run (its orientation).
    pub orientation: bool,
    /// The whole project's, each folder's and each document's summaries are what a question starts
    /// from (ADR 0061, ADR 0067).
    pub summaries: bool,
    /// Search finds passages by meaning beside their words (S044); off, by words alone.
    pub meaning: bool,
    /// What a first answer, or its reading's parts, found missing is looked for with the tools (S035); off,
    /// neither is.
    pub follow_up: bool,
    /// After a reading in parts, what its readers did not find is looked for when the answer names
    /// nothing missing (S035).
    pub after_parts: bool,
    /// The plan names every lookup and code runs them at once, the writer then writing once (S238, ADR
    /// 0110); off, the model chooses its lookups round by round, as before.
    pub at_once: bool,
    /// What the writer is shown of what the lookups found (S241, S361, S367): an evidence packet,
    /// everything while it fits the writing call laid out by what is said, and past that the lines
    /// System One ranks highest within its room; or the same as found, always a ranking within a
    /// size, a brief, or everything as found.
    pub material: cc_core::WriterMaterial,
    /// How the task's kind is routed with System One (S031, S361): it acts at a provisional line, and
    /// unsure, the planner picks; shadowed, it only records; off, it is not asked.
    pub route: cc_core::RouteMode,
    /// How System One triages what the run's tools return for instructions addressed to an AI (S081,
    /// S361): at a provisional line it marks the text, which is kept whole and grants nothing;
    /// shadowed, each choice is recorded and nothing marked; off, it is not asked.
    pub triage: cc_core::TriageMode,
    /// Whether System One chooses between a further look and stopping, once a first writing names
    /// what it lacks (S361); off, the look runs as code's rules allow.
    pub further: cc_core::FurtherMode,
    /// Whether System One picks what a run looks up from the actions code offers, before any plan is
    /// asked of the chat model (S373); off, the chat model plans.
    pub pick: cc_core::PickMode,
    /// Whether System One judges, before any writing, whether what the pick's look-ups found is enough
    /// for the task (S415); off, the run writes once they are back.
    pub gate: cc_core::GateMode,
    /// Whether System One judges, before anything is planned or looked up, that the Wiki and the map
    /// answer the question (S432, ADR 0141); off, search's passages are read with them from the start.
    pub start: cc_core::GateMode,
    /// System One reorders search's first passages for the question (S136).
    pub rerank: bool,
    /// A question starts from every summary and the documents System One chooses to read whole, as it
    /// did before ADR 0141; off, the default, from what fits it, within one reading (S431). Parked, not
    /// removed, so an eval can measure the one against the other.
    pub every_summary: bool,
    /// System One chooses the documents a question reads whole (S126, ADR 0070): asked only with
    /// [`Levers::every_summary`] on.
    pub read_whole: bool,
    /// System One checks each fact before the checker role judges it (S038).
    pub pre_check: bool,
    /// After a delivery, a review may write one lesson (S099), and a run reads the project's lessons
    /// that are out of quarantine (S100). The one lever that is off by default: lesson writing stays
    /// off until it is measured to help, and off, no run reads a lesson. A run takes it as on too when
    /// the harness's settings turn lesson writing on for its project (S105), unless it is an eval's arm.
    pub lessons: bool,
    /// The support check's one correction thinks before it writes (S243): on until the three asks
    /// choose; off, it writes at once, within the same limit on what it may write.
    pub correction_thinking: bool,
    /// How a map reads the folders' passages (S362, ADR 0126): skimmed by System One, each with its
    /// card, and read closely in the cards' order; off, the gate's one question as before.
    pub reader: ReaderMode,
    /// Whether a question about a folder whose every passage fits one reading is written from all of
    /// it at once, with nothing searched, ranked, picked or looked up first (S450, ADR 0145).
    pub direct: cc_core::DirectMode,
    /// The support check asks the chat model too (ADR 0147, S451): it splits a longer claim, judges
    /// what System One is not sure of, and corrects a claim not stated, once. Off, the quick check:
    /// code and System One check alone, and what they leave open is said. On until a claim left open
    /// has a state of its own: its mark is read as a failed check by all that reads a claim's mark.
    pub full_check: bool,
    /// A plain fact the map answers is written by the chat model, where one is set up, from the
    /// links System One judged to answer it and their quotes alone (S457, ADR 0149); off, code
    /// writes it from the links in its fixed form, as it does with no chat model.
    pub links_to_writer: bool,
    /// System One's judgement at the start that the Wiki and the map answer the task also closes
    /// the writer's further look (S458), so the writer is offered no look-ups to name.
    pub start_closes_look: bool,
    /// How the writer thinks before it writes the answer (S459, ADR 0151).
    pub write_think: WriteThink,
    /// What the evidence packet repeats is left out of the writer's material, so what was found is
    /// sent once (S460).
    pub material_once: bool,
    /// A folder past one reading is written from the documents System One chooses for the question,
    /// each whole, where they fit (S461).
    pub chosen_whole: bool,
    /// A question after several things and the state of each is written item by item (S462).
    pub list_by_item: bool,
    /// System One scores each document for a question past one reading from its summary's first
    /// characters, not the whole summary (S467).
    pub short_scores: bool,
    /// Where System One judged what was found enough, the writer is sent the evidence packet alone
    /// (S469).
    pub packet_alone: bool,
    /// A map reads every document in depth, as before arc F1; off, it makes the cards, labels,
    /// topics, graph and Wiki quickly, and depth comes with the questions (ADR 0153).
    pub deep_map: bool,
    /// On the fast map, System One scores up to [`direct::CARDS_SCORED_MOST`] cards for a question
    /// past one reading in a project with no summaries, not [`direct::SCORED_MOST`], taken in turn
    /// from search's ranking and code's by the question's words (S482), each card led by its
    /// document's sentences that share those words (arc F1's refinement).
    pub question_cards: bool,
}

/// How the writer thinks before it writes the answer (S459, ADR 0151): the scoreboard's `write-think`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteThink {
    /// Not at all where System One judged what was found enough, at the start or at the gate, and
    /// at low effort elsewhere.
    Judged,
    /// At low effort wherever it thinks; with no thinking only where System One judged at the start
    /// (S434).
    Low,
    /// At the host's own effort; with no thinking only where System One judged at the start (S434):
    /// as written before S459.
    Host,
}

impl WriteThink {
    /// The lever's value, as the scoreboard takes and shows it.
    pub fn key(self) -> &'static str {
        match self {
            WriteThink::Judged => "judged",
            WriteThink::Low => "low",
            WriteThink::Host => "host",
        }
    }

    pub fn from_key(key: &str) -> Option<WriteThink> {
        [WriteThink::Judged, WriteThink::Low, WriteThink::Host]
            .into_iter()
            .find(|w| w.key() == key)
    }
}

impl Levers {
    /// The levers as the product ships them (S463): what a person's run uses. The inversion's path
    /// tests, F01 to F20, run on these, never on settings only tests take.
    pub fn shipping() -> Self {
        Self::with_tests_pinned(false)
    }

    /// The levers, with this crate's older tests' settings where `pinned` (S455 to S462).
    fn with_tests_pinned(pinned: bool) -> Self {
        Levers {
            orientation: true,
            summaries: true,
            meaning: true,
            follow_up: true,
            after_parts: true,
            at_once: true,
            material: cc_core::WriterMaterial::Packet,
            route: cc_core::RouteMode::Provisional {
                line: cc_core::ROUTE_LINE,
            },
            triage: cc_core::TriageMode::Provisional {
                line: cc_core::TRIAGE_LINE,
            },
            further: cc_core::FurtherMode::Provisional {
                line: cc_core::FURTHER_LINE,
            },
            pick: cc_core::PickMode::Provisional {
                line: cc_core::PICK_LINE,
            },
            gate: cc_core::GateMode::Provisional {
                line: cc_core::GATE_LINE,
            },
            start: cc_core::GateMode::Provisional {
                line: cc_core::START_LINE,
            },
            rerank: true,
            every_summary: false,
            read_whole: true,
            pre_check: true,
            lessons: false,
            correction_thinking: true,
            // Deferring is the normal reader (S409, The inversion's deviation 2): a part the skim
            // scores low is put off, still indexed by words and meaning.
            reader: ReaderMode::Defer,
            // This crate's own tests start from the usual path and the full check: the path tests
            // written before the direct path and the quick check assert each step and each call
            // of those. A test of either default sets it, from [`DIRECT`] or [`FULL_CHECK`] (S455,
            // S456).
            direct: match pinned {
                true => cc_core::DirectMode::Off,
                false => DIRECT,
            },
            full_check: pinned || FULL_CHECK,
            // And from code writing a plain fact from the map's links (S457).
            links_to_writer: !pinned && LINKS_TO_WRITER,
            // This crate's tests start from the further look, as written before it (S458).
            start_closes_look: !pinned && START_CLOSES_LOOK,
            // And from the writer thinking at the host's effort (S459).
            write_think: match pinned {
                true => WriteThink::Host,
                false => WRITE_THINK,
            },
            // And from the material sent whole beside the packet (S460).
            material_once: !pinned && MATERIAL_ONCE,
            // And from a folder past one reading searched as before (S461).
            chosen_whole: !pinned && CHOSEN_WHOLE,
            // And from a list written as the writer chooses (S462).
            list_by_item: !pinned && LIST_BY_ITEM,
            // And from each document scored on its whole summary (S467).
            short_scores: !pinned && SHORT_SCORES,
            // And from the material sent beside the packet (S469).
            packet_alone: !pinned && PACKET_ALONE,
            // And from every document read in depth at map time (arc F1, ADR 0153).
            deep_map: pinned || DEEP_MAP,
            // And from the cards scored as arc F1 built them.
            question_cards: !pinned && QUESTION_CARDS,
        }
    }
}

impl Default for Levers {
    fn default() -> Self {
        #[cfg(test)]
        if let Some(shipped) = tests::SHIPS.with(std::cell::Cell::get) {
            // A path test of the readers' work at map time drives them through the deep map, parked
            // since ADR 0153 (`Ships::deep`); every other takes the fast map as shipped.
            let shipping = Levers {
                deep_map: tests::SHIPS_DEEP.with(std::cell::Cell::get) || DEEP_MAP,
                ..Self::shipping()
            };
            return match shipped {
                tests::Shipped::Whole => shipping,
                tests::Shipped::TheLoop => Levers {
                    direct: cc_core::DirectMode::Off,
                    ..shipping
                },
            };
        }
        Self::with_tests_pinned(cfg!(test))
    }
}

/// Whether the support check is the full one by default (S451, S456, ADR 0148): it is not. Code and
/// System One check each fact, the chat model judges only what they leave open, and nothing is
/// corrected; the full check, in which the chat model also splits and corrects, is asked for.
pub const FULL_CHECK: bool = false;

/// Whether the chat model writes a plain fact the map answers, where one is set up (S457, ADR
/// 0149): it does, from the links that answer and their quotes alone. Code's own wording of a
/// link read as a statement about the map, not as an answer.
pub const LINKS_TO_WRITER: bool = true;

/// Whether System One's judgement at the start closes the writer's further look by default (S458,
/// ADR 0150): it does. On the scoreboard, three asks a task on the usual path, the writing call was
/// 1,307 tokens smaller wherever System One judged at the start, and the answers said no fewer of
/// the reference's lines (21.3 of 30 against 19.7).
pub const START_CLOSES_LOOK: bool = true;

/// How the writer thinks by default (S459, ADR 0151): not at all where System One judged what was
/// found enough, at low effort elsewhere. On the list question of the demo folder, one ask with the
/// same prompt (56,444 characters) thought for 49 s at low effort against 81 s at medium, the answer
/// as good; the product owner chose no thinking where System One has judged (19 December 2026).
pub const WRITE_THINK: WriteThink = WriteThink::Judged;

/// Whether what the evidence packet repeats is left out of the writer's material by default (S460):
/// it is. On the list question of the demo folder, 11 of the material's 55 lines, 4,665 of its 35,654
/// characters, were in the packet as well; the rest of the material is not repeated there.
pub const MATERIAL_ONCE: bool = true;

/// Whether a folder past one reading is written from the documents System One chooses for the
/// question, each whole, by default (S461): it is, as the product owner agreed for arc N3 (19
/// December 2026); its measure is owed.
pub const CHOSEN_WHOLE: bool = true;

/// Whether a question after several things and the state of each is written item by item, each
/// with its state and source, by default (S462): it is, as the product owner agreed for arc N3 (19
/// December 2026). On the list question the direct path had left items and their state out.
pub const LIST_BY_ITEM: bool = true;

/// Whether System One scores each document for a question past one reading from its summary's
/// first [`work::SCORED_CHARS`] characters by default (S467, `assumption`): it does, for the arc N4
/// measure to keep or drop.
pub const SHORT_SCORES: bool = true;

/// Whether, where System One judged what was found enough, the writer is sent the evidence packet
/// alone by default (S469, `assumption`): it is, for the arc N4 measure to keep or drop.
pub const PACKET_ALONE: bool = true;

/// Whether a map reads every document in depth by default (arc F1, ADR 0153): it does not. A map
/// does only what is quick; a project is mapped Deep where the person chose it (S485, ADR 0154),
/// and an eval or a test turns the `deep-map` lever on.
pub const DEEP_MAP: bool = false;

/// Whether, on the fast map, System One scores more cards for a question, each led by the sentences
/// that share its words, by default (arc F1's refinement, `assumption`): it does, for the measure
/// on three asks as a pair that decides it (Jon, 20 December 2026).
pub const QUESTION_CARDS: bool = true;

/// How a question about a folder that fits one reading is asked by default (S450, S455): written at
/// once from all of it, with no thinking first. On the scoreboard its first word came in under half
/// a second against eleven to seventeen, and it said as much of the reference.
pub const DIRECT: cc_core::DirectMode = cc_core::DirectMode::Quick;

impl Levers {
    /// The levers switched off, in the person's words, for "How this answer was made": none at the
    /// defaults.
    pub fn off_words(&self) -> Vec<&'static str> {
        [
            (self.orientation, "the Wiki's index's orientation"),
            (self.summaries, "the summaries"),
            (self.meaning, "search by meaning"),
            (self.follow_up, "the follow-up of the gaps"),
            (self.after_parts, "the investigation after parts"),
            (self.at_once, "looking everything up at once"),
            (
                self.route != cc_core::RouteMode::Off,
                "System One's routing",
            ),
            (
                self.triage != cc_core::TriageMode::Off,
                "System One's triage of what tools return",
            ),
            (
                self.further != cc_core::FurtherMode::Off,
                "System One's choice to look further or stop",
            ),
            (
                self.pick != cc_core::PickMode::Off,
                "System One's pick of what to look up",
            ),
            (
                self.gate != cc_core::GateMode::Off,
                "System One's judgement of what was found before writing",
            ),
            (
                self.start != cc_core::GateMode::Off,
                "answering from the Wiki first",
            ),
            (self.rerank, "System One's reordering of search"),
            (
                self.read_whole,
                "System One's choice of documents to read whole",
            ),
            (self.pre_check, "System One's pre-check of each fact"),
            (
                self.correction_thinking,
                "thinking in the support check's correction",
            ),
        ]
        .into_iter()
        .filter(|(on, _)| !on)
        .map(|(_, words)| words)
        .collect()
    }
}

/// A question being asked, counted until it ends (S481).
pub(crate) struct AskingNow(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl Drop for AskingNow {
    fn drop(&mut self) {
        self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// The data folder opened: the person's file, the gateway and its outbound log.
pub struct App {
    dir: DataDir,
    person: PersonStore,
    gateway: Gateway,
    /// The app's own connection to a tailnet (S130), held by the gateway too: this build's library,
    /// if it has one, with the node's keys in the person's file.
    tailnet: cc_egress::Tailnet,
    holder: &'static str,
    /// Approvals the person gives, signed under a key made fresh at each launch: an approval from an
    /// earlier launch never checks, so none can be replayed after a restart.
    approvals: std::sync::Arc<std::sync::Mutex<cc_approvals::Approvals>>,
    /// The in-app embedding model, loaded the first time meaning is needed (S044).
    embedder: Embedding,
    /// The sandbox every child process runs in, and whether it holds, checked once (S063).
    sandbox: std::sync::Arc<cc_sandbox::Sandbox>,
    /// The modules it works with (S117): those carried, the person's own in the data folder, and the
    /// tier B code the composition root compiled in.
    modules: modules::Modules,
    /// Who reads each mapped file (S042): the parser worker in the app and the `harness` command, which
    /// choose it ([`App::parsing_in_worker`]); this process's own parsers otherwise, as in tests.
    parser: std::sync::Arc<dyn cc_ingest::Parser>,
    /// Every model call's complete reply, kept so the same call is never made twice (S153).
    cache: cc_models::ResponseCache,
    /// The host each project's last question was asked on, by project id, so its chat's later turns go
    /// there while it answers (S013).
    pub(crate) answered_on: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
    /// The improve passes running in this process, each by its project and the run it started from
    /// (S101), shared with every twin: a pass kept as running that is not among them was cut short by a
    /// restart, and is never started again.
    pub(crate) improving: std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// The hosts whose last listing failed, each with when the window was last told to list them
    /// again (S319), shared with every twin.
    relist: std::sync::Arc<
        std::sync::Mutex<std::collections::BTreeMap<String, Option<std::time::Instant>>>,
    >,
    /// What was last read of each host, by its id (S321): a change to one host answers from it rather
    /// than asking every host again. Shared with every twin.
    last_read: std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, HostView>>>,
    /// Each model's kind, by its host and digest, as its details last gave it (S321): a model is
    /// asked for its details once, not on every listing. Shared with every twin.
    kinds:
        std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<(String, String), ModelKind>>>,
    /// The hosts the live line last found not answering, each with when it was asked and what it
    /// said (S322): each is said so again without a call until [`DOWN_RECHECK`] has passed.
    down: std::sync::Arc<
        std::sync::Mutex<
            std::collections::BTreeMap<String, (std::time::Instant, cc_models::HostState)>,
        >,
    >,
    /// The levers this app's questions are asked with (S035, S097): every one on, as the person's questions
    /// run, unless an eval switches one off to measure what it adds.
    levers: std::sync::Mutex<Levers>,
    /// What ends a map's reading (S363): the reader's caps, far above an ordinary folder unless a
    /// command or a test sets them lower.
    reading_caps: std::sync::Mutex<cc_extract::reader::queue::Caps>,
    /// Whether those levers are an eval's arm ([`App::set_levers`]): an arm is asked as it says, so
    /// the harness's settings turn lesson writing on for none of its runs (S105).
    arm: std::sync::atomic::AtomicBool,
    /// How many questions are being asked now (S481): reading in depth in the background stops the
    /// moment one starts. Shared by every handle on this data folder.
    asking: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// Where a pull's offer is read (S015): Ollama's registry unless a test serves one from its stub host.
    pull_registry: Option<String>,
    /// The shell's native dialog, where a class (c) call is confirmed (S067); none in the headless command,
    /// whose runs then stop needing approval.
    confirm: Option<std::sync::Arc<dyn Confirm>>,
    /// The window's approval card, where a class (b) call is answered (S190); none in the headless
    /// command, whose runs then stop needing approval.
    card: Option<std::sync::Arc<dyn confirm::Card>>,
    /// The signed allowlist a run with nobody present answers its asks from, when it has one (S069).
    allowlist: Option<std::sync::Arc<cc_approvals::Allowlist>>,
    /// The key scheduled tasks are approved under (S114): the keychain's approval key, handed over by the
    /// composition root, so an approval holds from one launch to the next; none, and no task runs.
    task_key: Option<cc_approvals::SigningKey>,
    /// The budget this app's runs are asked under in place of the default, as a scheduled task's are
    /// (S114).
    run_budget: Option<cc_core::Budget>,
    /// The class a test offers one of the app's own tools at in its runs (S069): none unless a test offers
    /// one that asks, as no tool the app has yet does.
    offered_as: std::collections::BTreeMap<String, cc_core::ToolClass>,
    /// Whether this app's runs are offered the file tools, `read_file` and `write_file` (S070): only
    /// where it was opened with them ([`App::with_file_tools`]).
    file_tools: bool,
    /// Whether the file tools are kept for the kinds of task that change files
    /// ([`App::with_file_tools_for_file_kinds`]).
    file_tools_for_file_kinds: bool,
    /// Parked by ADR 0124, and left off ([`App::with_file_asks_on_cards`]).
    file_asks_on_cards: bool,
    /// Whether this app's runs are offered the command tool, `run_command` (S071): only where it was
    /// opened with it ([`App::with_command_tool`]).
    command_tool: bool,
    /// Where a search engine's API key is kept and read from when a search runs (S079): the shell's
    /// keychain, behind the search's own port; none where none was handed over, and Brave is then
    /// skipped, saying so.
    search_keys: Option<std::sync::Arc<dyn cc_research::KeyStore>>,
    /// Where the public search engines are reached (S079): their own addresses unless a test names its
    /// stubs.
    search_endpoints: cc_research::Endpoints,
    /// Where Crossref and OpenAlex are reached to check a reference (S083): their own addresses unless
    /// a test names its stubs.
    reference_endpoints: cc_research::ReferenceEndpoints,
    /// The pace every page read keeps (S080): one request at a time to a host, and what each host's
    /// `robots.txt` asked, kept a day. Shared with twins, so two runs take turns at a host too.
    page_pace: std::sync::Arc<cc_research::Pace>,
    /// What this session's mirrors into the workspace folder said (S058), shared with every twin and
    /// the window's reader, so a failure is said once.
    mirror_notes: codex_folder::MirrorNotes,
    /// The folder of the skills in the box (S220), each a skill's folder: none until the composition
    /// root says where it ships them, as in tests.
    box_skills: Option<PathBuf>,
}

/// Marks a project Shared or Private over `person`, and moves its saved replies with `cache`: into its
/// own file when it becomes Private, back to the shared cache when it becomes Shared (ADR 0082). What
/// it gave the person-wide graph is taken out when it becomes Private, before the mark is saved and
/// again after, and put back when it becomes Shared, or at its next map (S048). For a caller holding
/// the person's file but not the app, such as the window's reader.
pub fn apply_sharing(
    person: &PersonStore,
    cache: &cc_models::ResponseCache,
    id: &str,
    sharing: Sharing,
) -> Result<cc_models::CacheMoved> {
    let was = person
        .projects()?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| cc_store::StoreError::NoSuchProject(id.to_string()))?
        .private;
    if sharing.is_private() {
        person_wide::leave_person_wide(person, id)?;
        // The sentences its turns taught the person's profile are taken back too (S104): kept word
        // for word, one may say what the project is about. Whenever it is marked Private, so a mark
        // that failed part way takes them back when it is made again.
        profile::project_private(person, id)?;
    }
    person.set_private(id, sharing.is_private())?;
    let moved = match (was, sharing.is_private()) {
        (false, true) => {
            // Again, for a map that finished between the two, and a turn heard between them.
            person_wide::leave_person_wide(person, id)?;
            profile::project_private(person, id)?;
            cache.make_private(id)?
        }
        (true, false) => {
            person_wide::rejoin_person_wide(person, id)?;
            cache.make_shared(id)?
        }
        _ => cc_models::CacheMoved::default(),
    };
    // A project marked Private contributes nothing from here on: what was shared on its wins rests
    // on the wins left, or is withdrawn (S102). Last, so the saved replies have moved whatever comes
    // of it; a count of the wins never opens a Private project either way.
    if !was && sharing.is_private() {
        adopt::stop_contributing(person, id)?;
    }
    Ok(moved)
}

/// The app's one embedding model, asked through the model worker (S017), shared by mapping and every run's
/// searches.
pub type Embedding = std::sync::Arc<InAppModels>;

impl App {
    /// Opens the data folder at `root` with `keys`, which the composition root unlocked and hands over
    /// in memory: nothing here asks a keychain. With [`IfMissing::Create`] a first run makes the folder;
    /// otherwise missing data is refused. The root asks [`data_folder`] before it unlocks, so the
    /// keychain is not asked when there is no data, and a missing key is refused there rather than
    /// made. `holder` names this process in a project's lock, so whoever is refused is told who holds
    /// it.
    pub fn open(
        root: impl Into<PathBuf>,
        keys: &Keys,
        if_missing: IfMissing,
        holder: &'static str,
    ) -> Result<Self> {
        let dir = DataDir::new(root);
        data_folder(dir.root(), if_missing)?;
        let person = PersonStore::open(&dir, &keys.data_key, &keys.person_salt)?;
        let path = dir.root().join(OUTBOUND_LOG);
        let sink = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| JsonlFileSink::open(&path))
            .map_err(|e| AppError::OutboundLog {
                path: path.clone(),
                why: e.to_string(),
            })?;
        let log = OutboundLog::new(sink, log_key(keys.data_key.as_bytes()));
        let gateway = Gateway::new(EgressConfig::default(), log)?;
        let tailnet = tailnet::attach(&gateway, &person, cc_egress::tailnet::library())?;
        let approval_key = cc_approvals::SigningKey::new(*Key::generate().as_bytes());
        let cache = cc_models::ResponseCache::open(person.reopen()?, holder)?;
        // The model worker is this program started again in model mode (S017), and the sandbox's
        // trampoline this program started again in sandboxed mode (S063). The sandbox has no sink yet: a
        // parser worker the system ended, or the launcher stopped, is said on its file's source page
        // instead (S042), and the first command or add-on gives it one, to the step and the log (S063
        // remains).
        let program = std::env::current_exe().unwrap_or_default();
        let sandbox = std::sync::Arc::new(cc_sandbox::Sandbox::for_app(
            cc_sandbox::Launch {
                program: program.clone(),
                args: Vec::new(),
            },
            dir.root(),
        ));
        let embedder = std::sync::Arc::new(InAppModels::new(program, &dir));
        let modules = modules::Modules::new(dir.added_modules(), modules::Registry::new());
        let app = Self {
            modules,
            dir,
            person,
            gateway,
            tailnet,
            holder,
            approvals: std::sync::Arc::new(std::sync::Mutex::new(cc_approvals::Approvals::new(
                approval_key,
            ))),
            embedder,
            sandbox,
            parser: std::sync::Arc::new(cc_ingest::InProcess),
            cache,
            answered_on: Default::default(),
            improving: Default::default(),
            relist: Default::default(),
            last_read: Default::default(),
            down: Default::default(),
            kinds: Default::default(),
            levers: std::sync::Mutex::new(Levers::default()),
            reading_caps: Default::default(),
            arm: Default::default(),
            asking: Default::default(),
            pull_registry: None,
            confirm: None,
            card: None,
            allowlist: None,
            task_key: None,
            run_budget: None,
            offered_as: Default::default(),
            file_tools: false,
            file_tools_for_file_kinds: false,
            file_asks_on_cards: false,
            command_tool: false,
            search_keys: None,
            search_endpoints: Default::default(),
            reference_endpoints: Default::default(),
            page_pace: Default::default(),
            mirror_notes: Default::default(),
            box_skills: None,
        };
        // A search engine the person runs is admitted for searches from the start (S079).
        app.admit_search_host()?;
        // Each module's Reference, rendered into the person's file, again only when it changed (S055).
        render_reference(&app.person, &utc_now_iso())?;
        Ok(app)
    }

    /// The app with `code`, the tier B module code the composition root compiles in, each under its
    /// module's id (S117). Twins made after share it.
    pub fn with_tier_b(mut self, code: modules::Registry) -> Self {
        self.modules = self.modules.with_code(code);
        self
    }

    /// The modules this app works with: those carried, the person's own added to the data folder (read
    /// again at every call) and the tier B code compiled in (S117).
    pub fn modules(&self) -> &modules::Modules {
        &self.modules
    }

    /// The app confirming each class (c) call in `confirm`, the shell's native dialog (S067): only its yes
    /// makes the approval such a call runs on. Twins made after share it.
    pub fn with_confirm(mut self, confirm: std::sync::Arc<dyn Confirm>) -> Self {
        self.confirm = Some(confirm);
        self
    }

    /// The shell's native dialog, if it gave one.
    pub(crate) fn confirm(&self) -> Option<std::sync::Arc<dyn Confirm>> {
        self.confirm.clone()
    }

    /// The app with the window's approval card (S190): a class (b) call of its runs is answered there,
    /// with "Allow once" or "Don't allow", and waits at most an approval's five minutes. Its yes is
    /// signed inside the app for exactly that call and never runs a class (c) call, which only the
    /// native dialog allows ([`App::with_confirm`]). Twins made after share it.
    pub fn with_card(mut self, card: std::sync::Arc<dyn confirm::Card>) -> Self {
        self.card = Some(card);
        self
    }

    /// The window's approval card, if the shell gave one.
    pub(crate) fn card(&self) -> Option<std::sync::Arc<dyn confirm::Card>> {
        self.card.clone()
    }

    /// The app running unattended on `list`, a signed allowlist whose signature held
    /// ([`open_allowlist`]): nobody is present, so the list answers every ask of its runs and no dialog
    /// opens. A call on it runs on a signed single-use approval; one outside it, or filling its open slots
    /// from a Confidential turn, pauses the run; one whose arguments would come from Private material is
    /// blocked (S069). Twins made after share it.
    pub fn with_allowlist(mut self, list: cc_approvals::Allowlist) -> Self {
        self.allowlist = Some(std::sync::Arc::new(list));
        self
    }

    /// The app offering its runs the file tools (S070): `read_file`, which reads a file of the
    /// project's Working Folder, and `write_file`, which creates, changes or deletes one and asks before
    /// each call. No run is offered them otherwise: the window has no card yet to answer a class (b) ask
    /// on, so only the `harness` command opens the app with them. Twins made after share it.
    /// The skills in the box (S220), in `dir`, one folder each: on in every project with no install.
    pub fn with_box_skills(mut self, dir: PathBuf) -> Self {
        self.box_skills = Some(dir);
        self
    }

    /// The skills in the box, each loaded and checked as an added skill is; one that will not load is
    /// left out with why, in words.
    pub fn box_skills(&self) -> (Vec<cc_extensions::Skill>, Vec<String>) {
        let Some(dir) = &self.box_skills else {
            return (Vec::new(), Vec::new());
        };
        let mut folders: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("SKILL.md").is_file())
            .collect();
        folders.sort();
        let mut skills = Vec::new();
        let mut left_out = Vec::new();
        for f in folders {
            match cc_extensions::Skill::in_the_box(&f) {
                Ok(s) => skills.push(s),
                Err(e) => left_out.push(format!(
                    "The skill in {} was not loaded: {}",
                    f.display(),
                    cc_catalogue::Catalogued::entry(&e).message
                )),
            }
        }
        (skills, left_out)
    }

    pub fn with_file_tools(mut self) -> Self {
        self.file_tools = true;
        self
    }

    /// The file tools as the window offers them (S209): to a task whose kind is changing files (an
    /// edit, a tidy-up), and to one whose kind is still open until it is chosen. No other kind is
    /// offered them: asked a question it answers, asked for a draft it delivers its text, and neither
    /// makes or overwrites a file nobody asked to have changed.
    pub fn with_file_tools_for_file_kinds(mut self) -> Self {
        self.file_tools = true;
        self.file_tools_for_file_kinds = true;
        self
    }

    /// Parked by ADR 0124 and left off: a task's list of changes to files, and a new file, asked on a
    /// card in the Companion pane. As built now, with someone present every change to files that is
    /// asked at all is asked in the dialog over the whole window.
    pub fn with_file_asks_on_cards(mut self) -> Self {
        self.file_asks_on_cards = true;
        self
    }

    /// Whether this app's runs are offered the file tools ([`App::with_file_tools`]).
    pub fn file_tools(&self) -> bool {
        self.file_tools
    }

    /// Whether the file tools are kept for the kinds that change files ([`App::with_file_tools_for_file_kinds`]).
    pub fn file_tools_for_file_kinds(&self) -> bool {
        self.file_tools_for_file_kinds
    }

    /// The app offering its runs the command tool (S071): `run_command`, which runs one program in the
    /// project's Working Folder, inside the sandbox, with no network. A command known only to read
    /// runs without asking; any other asks before each call. No run is offered it otherwise: the
    /// window has no card yet to answer a class (b) ask on, so only the `harness` command opens the
    /// app with it. Twins made after share it.
    pub fn with_command_tool(mut self) -> Self {
        self.command_tool = true;
        self
    }

    /// Whether this app's runs are offered the command tool ([`App::with_command_tool`]).
    pub(crate) fn command_tool(&self) -> bool {
        self.command_tool
    }

    /// The app asking its runs under `budget` in place of the default, as a scheduled task's run is (S114).
    pub fn with_run_budget(mut self, budget: cc_core::Budget) -> Self {
        self.run_budget = Some(budget);
        self
    }

    /// The allowlist the app's runs answer from, if it runs unattended.
    pub(crate) fn allowlist(&self) -> Option<std::sync::Arc<cc_approvals::Allowlist>> {
        self.allowlist.clone()
    }

    /// The app offering `tool`, one of its own, at `class` in its runs: for tests, so a run asks as one
    /// with a tool that acts would, while no tool the app has yet asks (S069).
    #[cfg(any(test, feature = "test-support"))]
    pub fn offering_as(mut self, tool: &str, class: cc_core::ToolClass) -> Self {
        self.offered_as.insert(tool.to_string(), class);
        self
    }

    /// The app reading a pull's offer from `registry`, a configured model host that serves the registry's
    /// paths, in place of Ollama's own: for tests, so none reaches the internet (S015).
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_pull_registry(mut self, registry: impl Into<String>) -> Self {
        self.pull_registry = Some(registry.into());
        self
    }

    /// The app asking its in-app models through the worker `launch` starts, in place of this program in model
    /// mode: for tests, whose own program is no worker (S017).
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_model_worker(mut self, launch: cc_sandbox::Launch) -> Self {
        self.embedder = std::sync::Arc::new(InAppModels::with_launch(launch));
        self
    }

    /// The app's sandbox started through `trampoline`, in place of this program in sandboxed mode: for
    /// tests, whose own program is no trampoline (S063).
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_sandbox(mut self, trampoline: cc_sandbox::Launch) -> Self {
        self.sandbox =
            std::sync::Arc::new(cc_sandbox::Sandbox::for_app(trampoline, self.dir.root()));
        self
    }

    /// The app reading each mapped file in the parser worker (S042): this program started again in parser
    /// mode, through the sandbox under the parser's policy, a worker a file. Its composition roots choose
    /// it, since a test's own program is no worker. Twins made after share it.
    pub fn parsing_in_worker(mut self) -> Self {
        let program = std::env::current_exe().unwrap_or_default();
        self.parser = std::sync::Arc::new(cc_ingest::ParserWorker::new(
            self.sandbox.clone(),
            cc_sandbox::Launch {
                program,
                args: Vec::new(),
            },
        ));
        self
    }

    /// The app reading each mapped file with `parser`: for tests (S042).
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_parser(mut self, parser: std::sync::Arc<dyn cc_ingest::Parser>) -> Self {
        self.parser = parser;
        self
    }

    /// The sandbox every child process the app starts runs in (S063), shared with its twins and readers.
    pub fn sandbox(&self) -> std::sync::Arc<cc_sandbox::Sandbox> {
        self.sandbox.clone()
    }

    /// A second app over the same data folder (S044). It has its own connection to the person's file and
    /// shares the gateway and its log, the approvals, the response cache and the embedding model, so a
    /// model is loaded once and an approval given to one is checked by both. Projects' locks are this
    /// process's either way. It shares the gateway's connections too, so it is for work this app's own
    /// runtime drives: a thread with a runtime of its own takes [`App::twin_with_own_connections`].
    pub fn twin(&self) -> Result<App> {
        Ok(App {
            modules: self.modules.clone(),
            dir: self.dir.clone(),
            person: self.person.reopen()?,
            gateway: self.gateway.clone(),
            tailnet: self.tailnet.clone(),
            holder: self.holder,
            approvals: self.approvals.clone(),
            embedder: self.embedder.clone(),
            sandbox: self.sandbox.clone(),
            parser: self.parser.clone(),
            cache: self.cache.clone(),
            answered_on: Default::default(),
            improving: self.improving.clone(),
            relist: self.relist.clone(),
            last_read: self.last_read.clone(),
            down: self.down.clone(),
            kinds: self.kinds.clone(),
            levers: std::sync::Mutex::new(self.levers()),
            reading_caps: std::sync::Mutex::new(self.reading_caps()),
            arm: self.is_arm().into(),
            asking: self.asking.clone(),
            pull_registry: self.pull_registry.clone(),
            confirm: self.confirm.clone(),
            card: self.card.clone(),
            allowlist: self.allowlist.clone(),
            task_key: self.task_key.clone(),
            run_budget: self.run_budget,
            offered_as: self.offered_as.clone(),
            file_tools: self.file_tools,
            file_tools_for_file_kinds: self.file_tools_for_file_kinds,
            file_asks_on_cards: self.file_asks_on_cards,
            command_tool: self.command_tool,
            search_keys: self.search_keys.clone(),
            search_endpoints: self.search_endpoints.clone(),
            reference_endpoints: self.reference_endpoints.clone(),
            page_pace: self.page_pace.clone(),
            mirror_notes: self.mirror_notes.clone(),
            box_skills: self.box_skills.clone(),
        })
    }

    /// A twin ([`App::twin`]) whose calls go out on connections of its own, its gateway's settings and log
    /// still shared: for work on a thread and runtime of its own, as the window's questions (S044) and a
    /// model's pull (S015) are, since a pooled connection is driven by the runtime that opened it and would
    /// wait while that one is idle.
    pub fn twin_with_own_connections(&self) -> Result<App> {
        let mut twin = self.twin()?;
        twin.gateway = self.gateway.with_own_pool()?;
        Ok(twin)
    }

    /// Turns the follow-up after an answer's or a reading's gaps on or off for this app's questions (S035):
    /// off, an eval measures the answers without it.
    pub fn set_follow_up(&self, on: bool) {
        self.levers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .follow_up = on;
    }

    /// Whether questions follow up what was found missing.
    pub fn follows_up(&self) -> bool {
        self.levers().follow_up
    }

    /// Turns lesson writing on or off for this app's questions (S099). It is off until switched on: the
    /// review after a delivery ([`App::review`]) asks nothing and writes nothing while it is off, and no
    /// run reads the project's lessons (S100).
    pub fn set_lessons(&self, on: bool) {
        self.levers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .lessons = on;
    }

    /// Whether the review after a delivery may write a lesson, and a run read the project's.
    pub fn lessons_on(&self) -> bool {
        self.levers().lessons
    }

    /// Whether a question is being asked now on this data folder (S481).
    pub fn is_asking(&self) -> bool {
        self.asking.load(std::sync::atomic::Ordering::SeqCst) > 0
    }

    /// Counts a question as being asked until the guard is dropped (S481).
    pub(crate) fn asking_now(&self) -> AskingNow {
        self.asking
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        AskingNow(self.asking.clone())
    }

    /// Sets the levers this app's questions are asked with (S097): a paired eval sets each arm's before
    /// its runs. A twin made after takes them. From here on the questions are an arm's, asked as the
    /// arm says: with lessons off in it, no run reads a lesson and no review writes one, whatever the
    /// harness's settings say (S105), so an arm without lessons is never steered by another's.
    pub fn set_levers(&self, levers: Levers) {
        *self.levers.lock().unwrap_or_else(|p| p.into_inner()) = levers;
        self.arm.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Sets whether a question about a folder that fits one reading is written from all of it at once
    /// (S450), the other levers left as they are.
    pub fn set_direct(&self, direct: cc_core::DirectMode) {
        self.levers.lock().unwrap_or_else(|p| p.into_inner()).direct = direct;
    }

    /// Sets whether the chat model writes a plain fact the map answers (S457), the other levers
    /// left as they are.
    pub fn set_links_to_writer(&self, on: bool) {
        self.levers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .links_to_writer = on;
    }

    /// Sets whether the support check asks the chat model too (S451), the other levers left as they
    /// are.
    pub fn set_full_check(&self, on: bool) {
        self.levers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .full_check = on;
    }

    /// Sets whether a map reads every document in depth, as before arc F1 (ADR 0153), the other
    /// levers left as they are.
    pub fn set_deep_map(&self, on: bool) {
        self.levers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .deep_map = on;
    }

    /// Sets how a map reads the folders' passages, the other levers left as they are.
    pub fn read_as(&self, reader: ReaderMode) {
        self.levers.lock().unwrap_or_else(|p| p.into_inner()).reader = reader;
    }

    /// Sets what ends a map's reading (S363).
    pub fn read_within(&self, caps: cc_extract::reader::queue::Caps) {
        *self.reading_caps.lock().unwrap_or_else(|p| p.into_inner()) = caps;
    }

    /// What ends a map's reading now.
    pub fn reading_caps(&self) -> cc_extract::reader::queue::Caps {
        *self.reading_caps.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether this app's questions are an eval's arm: its levers were set whole.
    pub fn is_arm(&self) -> bool {
        self.arm.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The levers questions are asked with now.
    pub fn levers(&self) -> Levers {
        *self.levers.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The response cache: every model call's complete reply, in the project's file or the person's.
    pub fn cache(&self) -> &cc_models::ResponseCache {
        &self.cache
    }

    /// The person's yes to one call in one run, signed for [`cc_approvals::LIFETIME_MILLIS`]: what an
    /// approval card sends back. The run checks it once, before the tool runs. A class (c) call never
    /// runs on it: only the shell's native dialog allows one ([`App::with_confirm`], S067).
    pub fn approve(&self, run: &str, call: &cc_approvals::CallHash) -> cc_approvals::Approval {
        let now = now_millis();
        self.approvals
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .grant(run, call, now + cc_approvals::LIFETIME_MILLIS)
    }

    pub(crate) fn approvals(&self) -> std::sync::Arc<std::sync::Mutex<cc_approvals::Approvals>> {
        self.approvals.clone()
    }

    pub fn data_dir(&self) -> &DataDir {
        &self.dir
    }

    pub fn person(&self) -> &PersonStore {
        &self.person
    }

    /// The one way out; clones share its settings and log.
    pub fn gateway(&self) -> &Gateway {
        &self.gateway
    }

    /// The name this process writes into a project's lock.
    pub fn holder(&self) -> &'static str {
        self.holder
    }

    /// The host registry, with every saved host allowed in the gateway.
    pub fn hosts(&self) -> Result<Hosts<'_>> {
        Ok(Hosts::open(&self.person, self.gateway.clone())?.with_cache(self.cache.clone()))
    }

    /// Each saved host's state now (S141): its id, address and state, read side by side. A host not
    /// answering says why in its state; this never fails for one host.
    pub async fn host_states(&self) -> Result<Vec<(String, String, cc_models::HostState)>> {
        let hosts = self.hosts()?;
        let now = std::time::Instant::now();
        let down = self.down.lock().map(|m| m.clone()).unwrap_or_default();
        let mut asks = Vec::new();
        for c in hosts.configs()? {
            let client = hosts.client(&c.id)?;
            // A host found not answering is said so again, unasked, until it is due to be asked (S322).
            let held = down
                .get(&c.id)
                .filter(|(at, _)| now.saturating_duration_since(*at) < DOWN_RECHECK)
                .map(|(_, state)| state.clone());
            asks.push(async move {
                let address = crate::work::address_of(&c.base_url);
                match held {
                    Some(state) => (c.id.clone(), address, state, false),
                    None => {
                        let state = tokio::time::timeout(STATE_LIMIT, client.state())
                            .await
                            .unwrap_or_else(|_| no_state_in_time());
                        (c.id.clone(), address, state, true)
                    }
                }
            });
        }
        let states = futures_util::future::join_all(asks).await;
        if let Ok(mut kept) = self.down.lock() {
            for (id, _, state, asked) in &states {
                if state.answering {
                    kept.remove(id);
                } else if *asked && !state.unread {
                    kept.insert(id.clone(), (now, state.clone()));
                }
            }
        }
        Ok(states
            .into_iter()
            .map(|(id, address, state, _)| (id, address, state))
            .collect())
    }

    /// Stops everything a host runs, where its server can (S141); how many requests were running,
    /// where that was read (S172).
    pub async fn stop_all(&self, host: &str) -> Result<Option<u32>> {
        let client = self.hosts()?.client(host)?;
        Ok(client.stop_all().await?)
    }

    /// Adds a host: checks it is Ollama, then measures each chat model on it. A model that is not a
    /// chat model (a System One decision model, an embedding model) is listed as what it is and not
    /// measured; a host with no chat model is added all the same. A model that fails its probe is
    /// listed with the reason, and the host is still added.
    pub async fn add_host(
        &self,
        url: &str,
        accept_plain_http: bool,
        progress: impl FnMut(HostStep<'_>),
    ) -> Result<HostReport> {
        self.add_host_with_key(url, accept_plain_http, None, progress)
            .await
    }

    /// [`App::add_host`] for a server started with an API key (S133): the pasted key is checked,
    /// kept with the host in the person file and sent only to it.
    pub async fn add_host_with_key(
        &self,
        url: &str,
        accept_plain_http: bool,
        api_key: Option<&str>,
        progress: impl FnMut(HostStep<'_>),
    ) -> Result<HostReport> {
        let new = NewHost {
            url,
            accept_plain_http,
            api_key,
            trust: false,
        };
        Ok(self.add_new_host(new, progress).await?.host)
    }

    /// Adds a host in one step (S423): its address, key and trust together, then its models measured.
    /// It is saved, and trusted, before anything is measured, so a window closed meanwhile loses
    /// nothing. A host reached over plain HTTP through the app's own Tailscale connection is added and
    /// not trusted until the person says yes to that connection's warning (S132), which comes back.
    pub async fn add_new_host(
        &self,
        new: NewHost<'_>,
        mut progress: impl FnMut(HostStep<'_>),
    ) -> Result<AddedHost> {
        let key = new.api_key.map(cc_models::ApiKey::parse).transpose()?;
        let hosts = self.hosts()?;
        let view = hosts.add(new.url, new.accept_plain_http, key).await?;
        let trust_asks = match new.trust {
            true => match hosts.set_trusted(&view.id, true, false).await {
                Ok(()) => None,
                Err(ModelsError::PreviewConnectionRisk { .. }) => {
                    Some(preview_warning(&view.base_url))
                }
                Err(e) => return Err(e.into()),
            },
            false => None,
        };
        let view = hosts.as_kept_now(view).await?;
        let host = self.measure(&hosts, view, &mut progress).await?;
        Ok(AddedHost { host, trust_asks })
    }

    /// Removes a host, with its key, its measurements and the roles pinned to it (S423). The models on
    /// it are untouched, and a project's maps and answers stay as they are.
    pub fn remove_host(&self, id: &str) -> Result<()> {
        self.hosts()?.remove(id)?;
        if let Ok(mut kept) = self.last_read.lock() {
            kept.remove(id);
        }
        if let Ok(mut failing) = self.relist.lock() {
            failing.remove(id);
        }
        if let Ok(mut down) = self.down.lock() {
            down.remove(id);
        }
        Ok(())
    }

    /// Runs the add-host check on an address and saves nothing (S121, `harness check-host`): the same
    /// refusals as [`App::add_host_with_key`], then what serves there and its models, and whether it is
    /// already in the pool. Nothing is measured.
    pub async fn check_host(
        &self,
        url: &str,
        accept_plain_http: bool,
        api_key: Option<&str>,
    ) -> Result<cc_models::HostCheck> {
        let key = api_key.map(cc_models::ApiKey::parse).transpose()?;
        Ok(self.hosts()?.check(url, accept_plain_http, key).await?)
    }

    /// Replaces a host's API key with a pasted one, or removes it with `None` (S133).
    pub fn set_host_key(&self, id: &str, api_key: Option<&str>) -> Result<()> {
        let key = api_key.map(cc_models::ApiKey::parse).transpose()?;
        Ok(self.hosts()?.set_api_key(id, key.as_ref())?)
    }

    /// What a model is before it is pulled (S015): its size and its licence from Ollama's registry, read
    /// through the gateway, and what the licence limits in plain words.
    pub async fn pull_offer(&self, model: &str) -> Result<cc_models::PullOffer> {
        Ok(match &self.pull_registry {
            None => {
                cc_models::pull_offer(self.gateway(), cc_models::OLLAMA_REGISTRY, model).await?
            }
            Some(stub) => {
                cc_models::pull_offer_as(self.gateway(), stub, cc_egress::Purpose::ModelCall, model)
                    .await?
            }
        })
    }

    /// Pulls a model onto a saved Ollama host, only with the person's yes, telling `progress` the bytes so
    /// far and in all; a stop keeps what arrived, so pulling again goes on from there. Then the host's models
    /// are measured again, the new one with them.
    pub async fn pull_model(
        &self,
        host: &str,
        model: &str,
        yes: bool,
        progress: impl FnMut(u64, u64),
        stop: &dyn Fn() -> bool,
    ) -> Result<HostReport> {
        if !yes {
            let offer = self.pull_offer(model).await?;
            return Err(AppError::PullNeedsYes {
                host: host.to_string(),
                model: model.to_string(),
                size: size_words(offer.size),
                limits: offer.limits,
            });
        }
        let hosts = self.hosts()?;
        let client = hosts.client(host)?;
        let ollama = client
            .ollama()
            .ok_or_else(|| AppError::PullNotOllama(host.to_string()))?;
        ollama.pull(model, progress, stop).await?;
        self.remeasure_host(host, |_| {}).await
    }

    /// Measures every chat model on a saved host again, as adding it did: for a model whose
    /// measurement failed (the host was busy, say), or after the host changed. A model that fails
    /// again is listed with why, and stays unused.
    pub async fn remeasure_host(
        &self,
        id: &str,
        mut progress: impl FnMut(HostStep<'_>),
    ) -> Result<HostReport> {
        let hosts = self.hosts()?;
        let view = hosts.host(id).await?;
        if view.problem.is_some() {
            return self.report(&hosts, view).await;
        }
        self.measure(&hosts, view, &mut progress).await
    }

    /// Measures each chat model on a host just read, and reports it.
    async fn measure(
        &self,
        hosts: &Hosts<'_>,
        view: HostView,
        progress: &mut impl FnMut(HostStep<'_>),
    ) -> Result<HostReport> {
        let version = view.version.clone().unwrap_or_default();
        progress(HostStep::Found {
            version: &version,
            models: view.models.len(),
        });
        let client = hosts.client(&view.id)?;
        let mut models = Vec::new();
        for m in &view.models {
            let kind = match client.show(&m.name).await {
                Ok(d) => ModelKind::from_capabilities(&d.capabilities),
                Err(e) => {
                    let mut r = ModelReport::new(&m.name, ModelKind::Other(Vec::new()));
                    r.problem = Some(e.entry().message);
                    models.push(r);
                    continue;
                }
            };
            if kind == ModelKind::SystemOne && cc_models::listed(&m.name).is_some() {
                // The person asked for this host to be measured: its decision model is tested too,
                // on made-up text (S360). An ordinary start tests nothing.
                progress(HostStep::Measuring { model: &m.name });
                let mut r = ModelReport::new(&m.name, kind);
                if let Err(e) = hosts.probe_decisions(&view.id, &m.name).await {
                    r.problem = Some(e.measure_failure());
                }
                models.push(r);
                continue;
            }
            if kind != ModelKind::Chat {
                models.push(ModelReport::new(&m.name, kind));
                continue;
            }
            progress(HostStep::Measuring { model: &m.name });
            let mut tell = |what| {
                progress(HostStep::Part {
                    model: &m.name,
                    what,
                })
            };
            let report = match hosts.probe_telling(&view.id, &m.name, &mut tell).await {
                Ok(p) => {
                    let mut r = ModelReport::new(&m.name, kind).measured(p.abilities);
                    r.notes = p.notes;
                    r
                }
                Err(e) => {
                    let mut r = ModelReport::new(&m.name, kind);
                    r.problem = Some(e.measure_failure());
                    r
                }
            };
            models.push(report);
        }
        let held = hosts.held_decision_models(std::slice::from_ref(&view))?;
        let pins = hosts.pins()?;
        let decision_pins = hosts.decision_pins()?;
        for r in &mut models {
            if r.kind == ModelKind::SystemOne {
                r.decision = decision_lines(&r.name, held.iter().find(|h| h.model == r.name));
                r.decision_pins = decision_pin_choices(&decision_pins, &view.id, &r.name);
            }
            r.pinned = pins
                .iter()
                .filter(|(_, host, model)| *host == view.id && *model == r.name)
                .map(|(role, _, _)| *role)
                .collect();
            r.drafts_with_planner = drafts_with_planner(&pins, &r.pinned, &r.fits);
            if view.kind == cc_models::HostKind::OpenAi && r.kind == ModelKind::Chat {
                r.effort = Some(hosts.effort_of(&view.id, &r.name)?);
            }
        }
        Ok(HostReport {
            transport: Transport::of(&view.base_url).await?,
            trusted_for_private: view.trusted_for_private,
            private_waits: view.private_waits,
            has_api_key: view.has_api_key,
            id: view.id,
            base_url: view.base_url,
            kind: view.kind,
            version: view.version,
            models,
            problem: view.problem,
            reading: false,
        })
    }

    /// Every saved host with its models now and what each measured. A host that cannot be read is
    /// listed with the problem, never left out.
    pub async fn list_hosts(&self) -> Result<Vec<HostReport>> {
        let hosts = self.hosts()?;
        let views = hosts.list().await?;
        if let Ok(mut kept) = self.last_read.lock() {
            *kept = views.iter().map(|v| (v.id.clone(), v.clone())).collect();
        }
        let mut out = Vec::new();
        for view in views {
            out.push(self.report(&hosts, view).await?);
        }
        // A host listed with a problem is listed again once it answers (S319); one listed whole is not.
        if let Ok(mut failing) = self.relist.lock() {
            for r in &out {
                if r.problem.is_some() {
                    failing.entry(r.id.clone()).or_insert(None);
                } else {
                    failing.remove(&r.id);
                }
            }
        }
        Ok(out)
    }

    /// The hosts as last read, with what the app keeps of them now: their trust, keys, pins and
    /// efforts (S321). No host is asked again, except one never read yet. What a change to one host
    /// answers with, so a host that is down never holds it up.
    pub async fn hosts_as_known(&self) -> Result<Vec<HostReport>> {
        let hosts = self.hosts()?;
        let kept = self.last_read.lock().map(|m| m.clone()).unwrap_or_default();
        let mut out = Vec::new();
        for c in hosts.configs()? {
            let view = match kept.get(&c.id) {
                Some(view) => hosts.as_kept_now(view.clone()).await?,
                None => self.read_host(&hosts, &c.id).await?,
            };
            out.push(self.report(&hosts, view).await?);
        }
        Ok(out)
    }

    /// The saved hosts at once, with no host asked (S322): each as last read, or, never read yet, as
    /// the app keeps it, marked as being read. What the window shows while [`App::list_hosts`] reads.
    pub async fn saved_hosts(&self) -> Result<Vec<HostReport>> {
        let hosts = self.hosts()?;
        let kept = self.last_read.lock().map(|m| m.clone()).unwrap_or_default();
        let mut out = Vec::new();
        for c in hosts.configs()? {
            let (view, reading) = match kept.get(&c.id) {
                Some(view) => (hosts.as_kept_now(view.clone()).await?, false),
                None => (hosts.as_saved(&c.id).await?, true),
            };
            let mut report = self.report(&hosts, view).await?;
            report.reading = reading;
            out.push(report);
        }
        Ok(out)
    }

    /// Reads one host again, as after its key changed, and lists the rest as last read (S321).
    pub async fn hosts_reading_again(&self, id: &str) -> Result<Vec<HostReport>> {
        let hosts = self.hosts()?;
        self.read_host(&hosts, id).await?;
        self.hosts_as_known().await
    }

    async fn read_host(&self, hosts: &Hosts<'_>, id: &str) -> Result<HostView> {
        let view = hosts.read(id).await?;
        if let Ok(mut kept) = self.last_read.lock() {
            kept.insert(id.to_string(), view.clone());
        }
        Ok(view)
    }

    /// Whether the hosts should be listed again because this one, whose last listing failed, answers
    /// now (S319): at once the first time, then at most once every [`RELIST_EVERY`] while its listing
    /// still fails. Saying yes counts as the time it was told.
    pub fn relist_due(&self, id: &str, answering: bool) -> bool {
        let Ok(mut failing) = self.relist.lock() else {
            return false;
        };
        let Some(told) = failing.get_mut(id) else {
            return false;
        };
        let now = std::time::Instant::now();
        if !relist_now(answering, *told, now) {
            return false;
        }
        *told = Some(now);
        true
    }

    /// Pins a role to a measured model on a host, in place of any pin it had (S013): the person's
    /// choice wins over routing by measurement wherever the host is allowed.
    pub fn set_role_pin(&self, role: Role, host_id: &str, model: &str) -> Result<()> {
        Ok(self.hosts()?.pin(role, host_id, model)?)
    }

    /// Sets how hard a model on an OpenAI-compatible host thinks (S134).
    pub fn set_model_effort(
        &self,
        host_id: &str,
        model: &str,
        effort: cc_models::Effort,
    ) -> Result<()> {
        Ok(self.hosts()?.set_effort(host_id, model, effort)?)
    }

    /// Unpins a role, so it is routed by measurement again. Whether it was pinned.
    pub fn clear_role_pin(&self, role: Role) -> Result<bool> {
        Ok(self.hosts()?.unpin(role)?)
    }

    /// Pins one of System One's roles to a decision model on a host (S420): only a model on the app's
    /// list of decision models, whose licence the app has read.
    pub fn set_decision_pin(
        &self,
        role: cc_models::DecisionRole,
        host_id: &str,
        model: &str,
    ) -> Result<()> {
        Ok(self.hosts()?.pin_decision(role, host_id, model)?)
    }

    /// Unpins one of System One's roles, so it goes by the app's list again. Whether it was pinned.
    pub fn clear_decision_pin(&self, role: cc_models::DecisionRole) -> Result<bool> {
        Ok(self.hosts()?.unpin_decision(role)?)
    }

    /// Marks whether a host is trusted with Private projects (the person's choice, kept with it).
    /// A host reached over plain HTTP through the app's own Tailscale connection is trusted only
    /// with `agreed`, the person's yes to that connection's warning ([`preview_warning`], S132):
    /// without it the warning comes back as the failure and nothing is changed. The yes is kept
    /// with the host, so it is asked once.
    pub async fn set_host_trust(&self, id: &str, trusted: bool, agreed: bool) -> Result<()> {
        Ok(self.hosts()?.set_trusted(id, trusted, agreed).await?)
    }

    async fn report(&self, hosts: &Hosts<'_>, view: HostView) -> Result<HostReport> {
        let client = hosts.client(&view.id)?;
        let held = hosts.held_decision_models(std::slice::from_ref(&view))?;
        let mut models = Vec::new();
        for m in view.models {
            let key = (view.id.clone(), m.digest.clone());
            let known = self.kinds.lock().ok().and_then(|k| k.get(&key).cloned());
            let mut r = match known {
                Some(kind) => ModelReport::new(&m.name, kind),
                None => match client.show(&m.name).await {
                    Ok(d) => {
                        let kind = ModelKind::from_capabilities(&d.capabilities);
                        if let Ok(mut kinds) = self.kinds.lock() {
                            kinds.insert(key, kind.clone());
                        }
                        ModelReport::new(&m.name, kind)
                    }
                    Err(e) => {
                        let mut r = ModelReport::new(&m.name, ModelKind::Other(Vec::new()));
                        r.problem = Some(e.entry().message);
                        r
                    }
                },
            };
            match (m.abilities, m.problem) {
                (Some(a), _) => r = r.measured(a),
                // Its last measurement failed: why, until it is measured again.
                (None, Some(why)) => r.problem = r.problem.or(Some(why)),
                (None, None) => {}
            }
            models.push(r);
        }
        let pins = hosts.pins()?;
        let decision_pins = hosts.decision_pins()?;
        for r in &mut models {
            if r.kind == ModelKind::SystemOne {
                r.decision = decision_lines(&r.name, held.iter().find(|h| h.model == r.name));
                r.decision_pins = decision_pin_choices(&decision_pins, &view.id, &r.name);
            }
            r.pinned = pins
                .iter()
                .filter(|(_, host, model)| *host == view.id && *model == r.name)
                .map(|(role, _, _)| *role)
                .collect();
            r.drafts_with_planner = drafts_with_planner(&pins, &r.pinned, &r.fits);
            if view.kind == cc_models::HostKind::OpenAi && r.kind == ModelKind::Chat {
                r.effort = Some(hosts.effort_of(&view.id, &r.name)?);
            }
        }
        Ok(HostReport {
            transport: Transport::of(&view.base_url).await?,
            trusted_for_private: view.trusted_for_private,
            private_waits: view.private_waits,
            has_api_key: view.has_api_key,
            id: view.id,
            base_url: view.base_url,
            kind: view.kind,
            version: view.version,
            models,
            problem: view.problem,
            reading: false,
        })
    }

    /// The projects, in the order made.
    pub fn projects(&self) -> Result<Vec<ProjectEntry>> {
        Ok(self.person.projects()?)
    }

    /// Makes a Shared project over a folder ([`App::new_project_as`]).
    pub fn new_project(&self, name: &str, folder: &Path) -> Result<NewProject> {
        self.new_project_as(name, folder, Sharing::Shared)
    }

    /// The level a project's material is read at: Confidential for a Shared project, Private for a
    /// Private one (S156).
    pub fn level(&self, project: &ProjectEntry) -> cc_models::Sensitivity {
        Sharing::of(project.private).level()
    }

    /// Marks a project Shared or Private, moving its saved replies to where they now belong.
    /// [`Sharing::change_words`] says what changes, before.
    pub fn set_sharing(&self, id: &str, sharing: Sharing) -> Result<cc_models::CacheMoved> {
        apply_sharing(&self.person, &self.cache, id, sharing)
    }

    /// Deletes a project: its file, scratch folder and key, the shared cache's entries only it
    /// used (ADR 0082), and what it gave the person-wide graph (S048). Its wins hold nothing up
    /// from here on: what was shared on them rests on the wins left, or is withdrawn (S102).
    pub fn delete_project(&self, id: &str) -> Result<()> {
        person_wide::leave_person_wide(&self.person, id)?;
        // What its turns taught the profile is the person's and stays; it no longer names them
        // (S104). Before the project goes, so a failure here is of a deletion that did not happen.
        cc_learning::Profile::project_deleted(&self.person, id)
            .map_err(|e| AppError::Work(cc_catalogue::Catalogued::entry(&e)))?;
        // The organisation's folder is no longer chosen once its project is deleted (S288).
        if self.organisation()?.is_some_and(|p| p.id == id) {
            self.clear_organisation()?;
        }
        // A project another draws on keeps its row there, by name, so it shows as gone (S157).
        self.person.delete_project(id)?;
        // Again, for a map that finished between the two: nothing else would take out what it fed.
        person_wide::leave_person_wide(&self.person, id)?;
        self.cache.forget_project(id)?;
        adopt::project_deleted(&self.person, id)?;
        Ok(())
    }

    /// Makes a project over a folder, Shared or Private, the folder its Working Folder. The folder must
    /// exist and be no other project's; its full path is kept in the project's own file. A second
    /// project with the same name (ignoring case) is refused.
    pub fn new_project_as(
        &self,
        name: &str,
        folder: &Path,
        sharing: Sharing,
    ) -> Result<NewProject> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::EmptyName);
        }
        let lower = name.to_lowercase();
        if self
            .projects()?
            .iter()
            .any(|p| p.name.to_lowercase() == lower)
        {
            return Err(AppError::ProjectExists(name.to_string()));
        }
        folders::precheck(&self.person, folder)?;
        let entry = self.person.create_project_as(name, sharing.is_private())?;
        let store = self.open_project(&entry.id)?;
        let added = folders::add_to(&self.person, &entry.id, &store, folder, false);
        let folder = match added {
            Ok(f) => f.path,
            Err(e) => {
                // Nothing is made unless every check passes.
                drop(store);
                self.person.delete_project(&entry.id)?;
                return Err(e);
            }
        };
        // Its Wiki is a folder in its Working Folder from the start (ADR 0121), so a `wiki` folder
        // already there is taken as the Wiki before the first map could read it as documents.
        wiki_folder::read(&store);
        Ok(NewProject {
            id: entry.id,
            name: entry.name,
            folder,
            sharing,
        })
    }

    /// Opens a project's file under this process's lock.
    pub fn open_project(&self, id: &str) -> Result<ProjectStore> {
        Ok(self.person.open_project(id, self.holder)?)
    }

    /// Maps the project's folder: parse, chunk and index what changed, calling `progress` after each
    /// file. A file that cannot be read is no failure: the report names it and says why.
    pub fn map(
        &self,
        project: &ProjectEntry,
        progress: impl FnMut(&Progress<'_>),
    ) -> Result<Mapped> {
        self.map_until(project, progress, &|| false)
    }

    /// [`App::map`], asking `stop` before each file. A stopped mapping keeps what it mapped and says
    /// so in its report (`stopped`); the next mapping picks up, skipping what is unchanged.
    pub fn map_until(
        &self,
        project: &ProjectEntry,
        progress: impl FnMut(&Progress<'_>),
        stop: &dyn Fn() -> bool,
    ) -> Result<Mapped> {
        let store = self.open_project(&project.id)?;
        let all = folders::folders(&store)?;
        if all.is_empty() {
            return Err(AppError::NoFolder(project.name.clone()));
        }
        // The project's Wiki is a folder in its Working Folder (ADR 0121), started here for a project
        // made before, so the map passes it over.
        wiki_folder::read(&store);
        let roots = folders::roots(&store)?;
        let report = cc_ingest::map_roots_with(
            &roots,
            &store,
            &Caps::default(),
            self.parser.as_ref(),
            progress,
            stop,
        )?;
        // The person's own pages among the files seen: each named to be kept, and there to read.
        let own_pages = roots
            .iter()
            .flat_map(|r| r.keep.iter().map(move |page| r.path.join(page)))
            .filter(|file| file.is_file())
            .count();
        Ok(Mapped {
            folders: all.into_iter().map(|f| f.path).collect(),
            own_pages,
            report,
        })
    }

    /// The project's documents with pages no OCR engine read (S043), by path.
    pub fn unread_pages(&self, project: &str) -> Result<Vec<cc_ingest::UnreadPages>> {
        Ok(cc_ingest::unread_pages(&self.open_project(project)?)?)
    }

    /// "Try again" on a document with pages OCR did not read (S043): that one file is read again as the
    /// map reads a changed file, its pages with no text layer by OCR, and what was stored of it replaced
    /// by this reading. Its new text is found by its words at once; the next map embeds and extracts it.
    pub fn read_again(&self, project: &str, path: &str) -> Result<cc_ingest::MapReport> {
        let store = self.open_project(project)?;
        let roots = folders::roots(&store)?;
        Ok(cc_ingest::read_again(
            &roots,
            &store,
            &Caps::default(),
            self.parser.as_ref(),
            path,
        )?)
    }
}

/// An in-app model on offer, as the person sees it before it downloads (S018).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelOffer {
    pub id: String,
    pub name: String,
    pub purpose: String,
    /// In bytes, every file together.
    pub size: u64,
    pub licence: String,
    /// What the licence limits, in plain words, when it limits use.
    pub licence_limits: Option<String>,
    /// Every file is on this computer at its size (its hash is checked before it is used).
    pub here: bool,
}

/// The in-app models the app offers.
/// Qwen3-Embedding at fp32 in Qdrant's export: on the CPU it embeds in a third of the fp16 export's time
/// with the same vectors, and Core ML ran either slower or not at all (5 November 2026).
const OFFERED: &[cc_local_models::ModelManifest] = &[cc_local_models::QWEN3_EMBEDDING_0_6B_QDRANT];

/// A size in the person's words: "1.2 GB", "11 MB", "583 KB".
pub fn size_words(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", (b / 1e3).max(1.0))
    }
}

impl App {
    /// Each in-app model on offer, and whether it is here.
    pub fn models_offered(&self) -> Vec<ModelOffer> {
        let dir = self.data_dir().models();
        OFFERED
            .iter()
            .map(|m| ModelOffer {
                id: m.id.to_string(),
                name: m.name.to_string(),
                purpose: m.purpose.to_string(),
                size: m.size(),
                licence: m.licence.to_string(),
                licence_limits: m.licence_limits.map(str::to_string),
                here: m.files.iter().all(|f| {
                    dir.join(f.sha256)
                        .metadata()
                        .is_ok_and(|md| md.len() == f.size)
                }),
            })
            .collect()
    }

    /// Downloads an in-app model through the egress gateway, only with the person's yes, telling
    /// `progress` each file's path, bytes so far and size. A stop keeps what arrived.
    pub async fn download_model(
        &self,
        id: &str,
        yes: bool,
        mut progress: impl FnMut(&str, u64, u64),
        stop: &dyn Fn() -> bool,
    ) -> Result<cc_local_models::Downloaded> {
        let m = OFFERED
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| AppError::NoSuchModel(id.to_string()))?;
        if !yes {
            return Err(AppError::NeedsYes {
                id: m.id.to_string(),
                name: m.name.to_string(),
                size: size_words(m.size()),
            });
        }
        let source = cc_local_models::GatewaySource::new(self.gateway().clone());
        cc_local_models::download(
            &source,
            &self.data_dir().models(),
            m,
            |f, done| progress(f.path, done, f.size),
            stop,
        )
        .await
        .map_err(|e| AppError::Work(e.entry()))
    }
}

/// The project's Working Folder, if it has a folder.
pub fn folder(store: &ProjectStore) -> Result<Option<PathBuf>> {
    folders::working_folder(store)
}

pub mod addons;
// A skill's checklist (S220).
pub mod check;
pub mod checklist;
pub mod ready;
// Angles, shown as Perspectives: the person's library and a project's copies (S119).
pub mod angles;
mod chapters;
pub mod codex_folder;
pub mod doc_types;
mod follow_up;
mod know_how;
pub mod wiki_folder;
pub mod wiki_pages;
pub use chapters::ChapterReport;
pub use codex_folder::{CodexFolder, FolderChoice, MirrorNotes};
pub mod open;
pub mod timing;
mod wiki;
pub use wiki::WikiReport;
mod wiki_told;
pub use wiki_told::{PagePlanned, PageState, PageTold};
mod budget;
pub use budget::{
    BudgetState, app_budget, app_budget_words, budget_state, follow_app_budget, set_app_budget,
    set_budget,
};
mod changes;
mod commands;
#[cfg(any(test, feature = "test-support"))]
pub use changes::write_as_agent;
pub use changes::{KeptChange, Undone, file_changes_in, undo_in};
mod categories;
pub use categories::{CategoryShown, ProposalShown};
mod chat;
pub use chat::ProjectChat;
mod chat_search;
pub use chat_search::{
    ChatHit, ChatScope, ChatSearch, HITS_PER_PROJECT, SnippetPart, Unsearched, fts_query,
};
mod keys;
pub use keys::{DataFolder, Keys, data_folder, opens_with};
mod tasks;
pub use tasks::{
    Due, LATE_AFTER_MILLIS, NEEDS_APPROVAL, RAN_LATE, Schedule, ScheduledTask, TASK_MIGRATIONS,
    TaskDraft, TaskOutcome, TaskRun, at_words, due, tasks_in,
};
mod allowlist;
pub use allowlist::{
    AddedEntry, AllowlistFile, KeptAllowlist, add_to_allowlist, allowlist_file, open_allowlist,
    read_allowlist, tool_class,
};
/// The key allowlists are signed under, as a composition root hands it over from the keychain.
pub use cc_approvals::SigningKey as ApprovalKey;
pub use cc_approvals::{AllowEntry, Allowlist, ApprovalClass, LOCAL_HOST, place as host_place};
pub mod confirm;
pub use confirm::{About, Card, CardAsk, Confirm, Confirmation, Confirmed};
mod outputs;
pub use outputs::{Created, DeckRevised, DocumentChange, UpdateInto, Updated};
pub(crate) mod work;
mod work_graph;
/// How a project's documents are read into the graph (S046): one combined pass, or two.
pub use cc_extract::Passes;
/// A drop's words by its key, for the roots that show an extraction report.
pub use cc_extract::drop_words;
pub use work::{
    AnswerReport, Asked, Asking, Citation, CitedClaim, DOCUMENT_GONE, Doing, Drafted, DrewOn,
    DrewOnDocument, EXTRACT_CTX, ExtractStep, Extraction, ExtractionRan, Gate, JoinedEvents,
    Joining, MapStep, NO_DECISION_MODEL, ReadNamed, Routed, Routes, SYSTEM_ONE_OFF, SummaryReport,
    Written, WrittenSection, answer_draft, book_of, decision_words, is_system_one, pool_role,
    supported_claims, system_one_first_words,
};
pub use work_graph::{WORK_VIEW_RUNS, WorkView, WorkViewEdge, work_view};

mod embedding;
#[cfg(any(test, feature = "test-support"))]
pub use embedding::stand_in_embedding_model;
pub use embedding::{InAppModels, embedding_model};
mod model_worker;
/// The parser worker (S042): this program started as `<program> parse-worker <kind> ... <file>`, inside the
/// sandbox, reads its one file and answers.
pub use cc_ingest::serve_parser_if_asked;
/// The sandbox's trampoline (S063): this program started as `<program> sandboxed <profile> <child> ...`
/// confines itself and becomes the child.
pub use cc_sandbox::serve_sandboxed_if_asked;
pub use model_worker::serve_model_worker_if_asked;

pub mod export;
pub use export::ProjectExport;
pub mod figures;
pub mod folders;
pub mod markup;
pub use folders::Folder;
pub mod draft;
mod inquiry;
pub use inquiry::{ResearchPage, Researched};
mod module_reference;
pub mod modules;
pub use module_reference::render_reference;
mod pages;
mod references;
pub use references::{CHECK_REFERENCES, LOOKED_UP_MAX, LOOKUPS_WITHIN};
mod search;
mod searched;
pub use cc_research::Engine as SearchEngine;
/// Where a search engine's API key is kept: the port the shell puts its keychain behind.
pub use cc_research::KeyStore as SearchKeys;
/// A search engine's API key as that port hands it over: wiped from memory when dropped.
pub use cc_research::Secret as SearchSecret;
pub use search::{EngineLine, SearchEngines};
pub mod web;
pub mod working;
pub use working::{Backup, Keep, WorkingDocument};
mod sharing;
pub use sharing::Sharing;
mod person_wide;
pub use person_wide::{
    PersonWideFed, PersonWideJoined, PersonWideJoining, PersonWideState, SharedFeed, SharedJoin,
    SharedThing, SharedUnsure,
};
pub mod tailnet;
pub use cc_egress::Tailnet;
pub use cc_egress::tailnet::Library as TailnetLibrary;
pub use tailnet::TailnetReport;
mod organisation;
pub use organisation::{ORGANISATION_MODULE, drawn_in, organisation_in, organisation_words_in};
mod direct;
pub mod fast_prep;
pub mod living_wiki;
mod map_again;
pub use map_again::Cleared;
mod map_mode;
pub use map_mode::{choose_deep_in, chosen_deep_in};
mod sources;
mod starting;
pub use sources::{Source, draw_on_in, draw_on_warning_in, mapped_on, private_warning, sources_of};
mod adopt;
pub use adopt::{Promoting, harness_versions_in, projects_of, promotions_in, stop_contributing};
pub use cc_learning::{
    ClosedForm, Contribution, Promotion, PromotionState, Version as HarnessVersion,
    VersionState as HarnessVersionState, WentBack, Win,
};
mod improve;
pub use cc_learning::cost_words as improve_cost_words;
pub use cc_learning::pass_words as improve_pass_words;
pub use cc_learning::{Editor, Who as PoolEntrant, shuffled as pool_order};
pub use improve::{ImproveEnding, ImproveEstimate, Improved, Lane, LaneState};
mod profile;
pub use cc_learning::{
    Field as ProfileField, NOTES_CAP as PROFILE_NOTES_CAP, Note as ProfileNote, Preference,
};
pub use profile::{ProfileState, Remembered, Taught};
mod curation;
pub use cc_learning::{
    Action as LedgerAction, Author as LedgerAuthor, Curator, LedgerEntry, Listed as LedgerChange,
};
pub use curation::{changes_in, pin_lesson};
mod review;
pub use cc_learning::{Confidence, Held as HeldLesson, Lesson, Untrusted};
pub use review::{ProjectLessons, Reviewed, lessons_in, review_lesson};
pub mod effective;
mod named;
mod settings;
pub use cc_learning::{
    Gate as HarnessGate, HarnessSettings, PromotionMode, Shadowing, Shape as HarnessShape,
};
pub use effective::Effective;
pub use settings::{
    ProjectHarness, harness_changes_in, harness_settings_in, project_harness_in,
    set_harness_setting_in, tighten_harness_in,
};
mod reader;
mod reading_state;
mod spans;
pub use reader::ReaderMode;
pub use reading_state::{DecisionState, Embedded, FastRead, ReadingState, map_took, took_words};
pub use spans::{ChatSent, Fallback, StepSpan};
mod support;
mod system_one;
pub use support::{FACT_QUESTION, FOUND_BY_CHECK, NOT_STATED_BELOW, SupportReport};

#[cfg(test)]
mod tests;

/// The window's core sends a twin of the app to a thread of its own for questions (S044), so the app
/// must be `Send`.
const _: fn() = || {
    fn sendable<T: Send>() {}
    sendable::<App>();
};
