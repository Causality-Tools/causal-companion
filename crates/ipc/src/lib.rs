//! The typed data the window and the core exchange: command inputs and outputs, event payloads and channel
//! frames. The window's TypeScript is generated from these types (`apps/ui/src/bindings.ts`), so the two
//! sides cannot drift: a change here that the window does not follow fails its typecheck.
//!
//! Specified on the Causal Companion wiki: Architecture.md (The IPC surface).

use serde::{Deserialize, Serialize};
use specta::Type;

/// What the app says about itself.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
}

/// One frame of a long job's progress, sent over a channel.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: u32,
    pub total: u32,
}

/// A failure as the window shows it: the catalogue's problem type, plain words and the next step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub problem: String,
    pub message: String,
    pub next_step: String,
}

impl From<cc_catalogue::Entry> for Failure {
    fn from(e: cc_catalogue::Entry) -> Self {
        Failure {
            problem: e.problem.to_string(),
            message: cc_catalogue::without_commands(&e.message),
            next_step: cc_catalogue::without_commands(&e.next_step),
        }
    }
}

/// What a passing check says: what was checked, shown calmly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Checked {
    pub what: String,
}

/// One frame of a long job, sent over the job's channel. The first is `started`; the last is `finished`,
/// `stopped` or `failed`, and nothing follows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum JobFrame {
    /// The job began: its id (to cancel it), what it does, and how many steps it has.
    #[serde(rename_all = "camelCase")]
    Started { job: u32, words: String, total: u32 },
    #[serde(rename_all = "camelCase")]
    Progress { done: u32, total: u32 },
    /// Done: what it did, and a line for each thing a person should know (a file read in part, say).
    #[serde(rename_all = "camelCase")]
    Finished {
        words: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[specta(optional)]
        notes: Vec<String>,
        /// The end in one short line, for a job whose full account runs long (S254): the status bar
        /// shows this, and `words` with the notes behind Details.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[specta(optional)]
        short: Option<String>,
        /// A map that read the files and built nothing, as no model is set up to read them (S422): the
        /// window offers Settings, Models, and never says the map is built.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        #[specta(optional)]
        needs_models: bool,
    },
    /// Cancelled: the steps done before it stopped.
    #[serde(rename_all = "camelCase")]
    Stopped {
        done: u32,
        total: u32,
        /// What was done before it stopped, in plain words, starting "Stopped", when the job says.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[specta(optional)]
        words: Option<String>,
    },
    /// The job failed; the window shows the catalogue entry in place of its progress.
    #[serde(rename_all = "camelCase")]
    Failed { failure: Failure },
}

/// One frame of what a map is doing (S296, ADR 0116), on a channel of the map's own beside its
/// [`JobFrame`]s, which every job shares and which say when it starts and how it ends. A map tells as
/// it goes; nothing here ends it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum MapFrame {
    /// Where the map is now. Each one stands in place of the last `doing`: the window keeps the
    /// newest.
    #[serde(rename_all = "camelCase")]
    Doing {
        step: MapStep,
        /// The step in plain words, as a line of its own: "Reading the documents".
        words: String,
        /// The documents being read now, by their paths in the folder, in the order they were
        /// begun; empty in a step that reads none.
        reading: Vec<String>,
        /// The things and the links the project's graph holds so far.
        things: u32,
        links: u32,
        /// How far the step has got, where it can be counted.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[specta(optional)]
        counted: Option<Counted>,
    },
    /// The pages the map is about to write to the Wiki (S298), told once, before the first model
    /// call for any of them: the folders of the Wiki's tree as they will stand, each page with its
    /// title, its place in the order of writing and whether it waits on a model. It stands until
    /// the map ends.
    #[serde(rename_all = "camelCase")]
    WikiPlan {
        folders: Vec<WikiPlanFolder>,
        /// How many pages the plan holds.
        total: u32,
        /// The plan is still growing (S300): it is told while documents are read, and more pages
        /// join it later, each further document's and then the Wiki's own. False once it is whole.
        growing: bool,
    },
    /// One page of that plan, as the map gets to it (S298): being written, written, or not written
    /// with why. The newest for a path stands in place of the last for that path.
    #[serde(rename_all = "camelCase")]
    WikiPage {
        path: String,
        title: String,
        state: WikiPageState,
        /// Why it was not written, as a sentence of its own; only when it was not.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[specta(optional)]
        why: Option<String>,
        /// The page's place in the order the map writes its pages, from 1: "page 4 of 19".
        number: u32,
        /// The pages the map is through with so far, written or not.
        done: u32,
        /// The pages written so far.
        written: u32,
        /// How many pages the plan holds.
        total: u32,
    },
}

/// A folder of the Wiki's tree in a map's plan (S298), named as the tree names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WikiPlanFolder {
    pub name: String,
    /// Its pages to be written, in the tree's order.
    pub pages: Vec<WikiPlanPage>,
}

/// A page a map is about to write (S298).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WikiPlanPage {
    pub path: String,
    pub title: String,
    /// Its place in the order the map writes its pages, from 1.
    pub number: u32,
    /// Whether it waits on a model's call before it is written.
    pub waits: bool,
}

/// Where a page of a map's plan is (S298).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WikiPageState {
    /// Its material is ready and it is being written; a page that waits on a model is being asked
    /// for.
    Writing,
    Written,
    /// What was to be written was not; the frame says why. A page whose overview could not be had
    /// is still there with its facts, and says so.
    NotWritten,
}

/// A step of a map, in the order a map takes them (S296).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum MapStep {
    /// The folder's files are found, read and cut into passages.
    Files,
    /// The passages are embedded by meaning.
    Passages,
    /// Passages are set aside, each new document's type suggested, what is left to read counted.
    Choosing,
    /// Each document is read into the graph.
    Reading,
    /// Each document's summary, then each folder's.
    Summarising,
    /// The same events across documents are joined.
    Joining,
    /// The Wiki's pages are written.
    Wiki,
}

/// How far a counted step has got: `done` of `total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Counted {
    pub done: u32,
    pub total: u32,
}

/// A Word document for the editor (S090): its file's name, its bytes, and the claims the app anchored in
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WordDocumentView {
    pub name: String,
    pub bytes: Vec<u8>,
    pub claims: Vec<ClaimStateView>,
}

/// The Working Document opened in the editor (S163): its bytes, a stamp of them for noticing a change
/// made outside the app, and the claims anchored in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenedDocumentView {
    pub name: String,
    pub bytes: Vec<u8>,
    pub stamp: String,
    pub claims: Vec<ClaimStateView>,
    /// Why it can't be saved just now (open in Word), when it can't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub problem: Option<String>,
}

/// What saving the Working Document did: the stamp of the file now, its claims read again, and the
/// other side's copy kept beside it when a change made outside was resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SavedDocumentView {
    pub stamp: String,
    pub claims: Vec<ClaimStateView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub kept: Option<String>,
}

/// Whose edits to keep when the Working Document changed outside the app while the person's were
/// unsaved; the other's are kept as a copy beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum KeepView {
    Mine,
    Theirs,
}

/// What the person answered to "Save changes to <name>?" (S163).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UnsavedAnswer {
    Save,
    DontSave,
    Cancel,
}

/// One claim anchored in a Word file: standing on its sources, edited, or gone, with its words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClaimStateView {
    pub id: String,
    /// `standing`, `edited` or `gone`.
    pub state: String,
    pub text: Option<String>,
    /// The hidden bookmark that holds it in the document (S166), for the margin to find its text.
    #[serde(default)]
    pub bookmark: String,
    /// The spans it stands on, each opening over the Companion pane at its passage (S166).
    #[serde(default)]
    pub sources: Vec<CitationView>,
}

/// An answer planned for the Working Document at the cursor (S166): the text the editor puts in, a line a
/// paragraph; each claim's hidden bookmark and its words, in order; the claims left out, each with why;
/// and the document's body style, which paragraphs put in after a heading take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AnswerInsertView {
    pub text: String,
    pub anchors: Vec<PlannedAnchorView>,
    pub left_out: Vec<String>,
    pub body_style: Option<String>,
}

/// One claim of an answer planned for the document, and the hidden bookmark it goes in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PlannedAnchorView {
    pub name: String,
    pub text: String,
}

/// A new version the editor saved (S090): where it was written, and its claims read again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SavedWordView {
    pub file: String,
    pub claims: Vec<ClaimStateView>,
}

/// A deck's slides, for showing in the window (S090): each slide's text, pictures, notes and sources.
/// The app does not edit a deck: PowerPoint is one click away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeckSlides {
    /// The deck's file name.
    pub name: String,
    pub slides: Vec<SlideView>,
    /// The picture files the slides show, each once: a slide's picture names one by its place here.
    pub media: Vec<DeckMediaView>,
    /// The number of the slide that holds the cited passage, when the deck was opened from a citation.
    pub cited: Option<u32>,
}

/// One slide of a deck.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SlideView {
    /// The slide's number in the deck, from 1.
    pub number: u32,
    /// Hidden from the show.
    pub hidden: bool,
    pub title: Option<String>,
    /// Its text, a line a paragraph, in the order of its shapes; a table's rows as Markdown.
    pub lines: Vec<String>,
    /// Its speaker notes, a line a paragraph.
    pub notes: Vec<String>,
    pub pictures: Vec<SlidePictureView>,
    /// The claims the app anchored on it, each with how it stands and its sources.
    pub claims: Vec<ClaimStateView>,
}

/// A picture on a slide: the file in [`DeckSlides::media`] that holds it, or why it is not shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SlidePictureView {
    /// The file's name in the deck.
    pub name: String,
    /// What the deck says the picture shows, when it says.
    pub description: Option<String>,
    pub media: Option<u32>,
    /// Why the picture is not shown, in words, when it is not.
    pub left_out: Option<String>,
}

/// A picture file of a deck: its media type and its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DeckMediaView {
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// A project another draws on, as its Sources list shows it (S157).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SourceView {
    pub id: String,
    pub name: String,
    pub private: bool,
    pub documents: u32,
    /// It was deleted after it was added.
    pub gone: bool,
    /// Its level, documents and when it was mapped, or why it cannot be read, in words.
    pub words: String,
    /// It is the organisation's folder, which every project draws on (S288): set in the app's
    /// settings, so Sources offers no Remove for it.
    pub organisation: bool,
}

/// The organisation's folder as Settings shows it (S288): the one folder every project draws on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OrganisationView {
    /// Its project's name, when one is chosen.
    pub name: Option<String>,
    /// Its level, documents and when it was mapped, or that none is chosen, in words.
    pub words: String,
}

/// One of a project's folders, as Sources shows it (S160).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    /// Its full path: how the window names it back to the core, never typed.
    pub path: String,
    /// Its name, the last part of its path.
    pub name: String,
    /// The Working Folder, where the Working Document lives.
    pub working: bool,
    /// It can't be read just now.
    pub unreadable: bool,
    /// "Working Folder", "read", or "can't be read: …".
    pub words: String,
}

/// Folders added from the Finder's drop (S161): the project's folders after, and each one refused, in
/// the core's words (a file where folders go, a folder already read).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddedFolders {
    pub folders: Vec<FolderView>,
    pub refused: Vec<Failure>,
}

/// A project exported (S108): where its folder was made, and what the person is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectExported {
    /// The export's folder, as the core made it.
    pub folder: String,
    /// What was written and what opens it, in the core's words.
    pub words: String,
}

/// A project's Working Document (S162), as the toolbar names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkingDocumentView {
    /// Its full path, as the core gave it.
    pub path: String,
    /// Its file name.
    pub name: String,
    /// Why it can't be opened just now (gone, not Word, open in Word), when it can't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub problem: Option<String>,
    /// The backup just made of it, by its name in Backups, when one was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub backup: Option<String>,
}

/// A new project as the three-step sheet holds it (S165). Paths are those the core handed the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NewProjectDraft {
    pub name: String,
    pub folders: Vec<DraftFolderView>,
    /// Which folder is the Working Folder, by its place in `folders`.
    pub working: u32,
    pub draw_on: Vec<String>,
    pub document: DraftDocumentView,
    pub private: bool,
}

/// A folder in the draft; `keep` keeps one another project reads, rather than drawing on that project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DraftFolderView {
    pub path: String,
    pub keep: bool,
}

/// The draft's Working Document: `undecided`, `choose` (an existing file, with `backup` true to make
/// one), `create` (a new one named `name`, a copy of `from` when given) or `skip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DraftDocumentView {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub backup: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub from: Option<String>,
}

/// One step of the sheet: whether Next is offered, and if not, what is missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StepView {
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub missing: Option<String>,
}

/// What the core found of one folder in the draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DraftFolderCheck {
    pub path: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub problem: Option<String>,
    /// The project that already reads it, by id, offered as "Use the project".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub project_name: Option<String>,
}

/// What the core found of the draft, step by step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DraftCheckView {
    pub steps: Vec<StepView>,
    pub folders: Vec<DraftFolderCheck>,
    /// Projects to draw on that cannot be (deleted since), by id.
    pub gone: Vec<String>,
    pub sharing_words: String,
    pub private_warnings: Vec<String>,
}

/// The project made from the draft, or the step a failure belongs to and the failure; nothing is made
/// then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NewProjectMade {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub project: Option<ProjectSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub step: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub failure: Option<Failure>,
}

/// What the person answered to the backup warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum BackupAnswerView {
    Make,
    Have,
    Cancel,
}

/// Folders dropped onto the new-project sheet: those that are folders, and each refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DroppedView {
    pub folders: Vec<PickedFolder>,
    pub refused: Vec<Failure>,
}

/// A web page saved into the Working Folder, as Sources lists it (S169).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WebPageView {
    pub url: String,
    /// The file it was saved as, by name.
    pub file: String,
    /// When it was saved, as "3 Nov 2026".
    pub saved: String,
}

/// A document with pages the app couldn't read, as Sources lists it (S043).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UnreadView {
    /// Its path in the project, handed back to the core as it was given.
    pub path: String,
    /// The file, by name.
    pub name: String,
    /// Which of it was not read: "page 3", "pages 2 and 5", or "all 4 pages".
    pub pages: String,
    /// Why, in the core's words.
    pub why: String,
}

/// A project's extraction budget, as its settings and Sources show it (S047).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ExtractionBudgetView {
    /// The tokens a month the app may spend reading new and changed files on its own; 0 reads none.
    pub tokens: u32,
    /// The budget and this month so far, in the core's words.
    pub words: String,
    /// The files the budget is holding back, by their paths in the project.
    pub waiting: Vec<String>,
    /// What Sources says when files wait, in the core's words; none when none do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub waiting_words: Option<String>,
}

/// What Try again came to (S043): the documents still listed, and what the reading made of the one asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReadAgainView {
    pub unread: Vec<UnreadView>,
    /// What became of the file, in the core's words.
    pub words: String,
}

/// A folder the person chose in the system's dialog, before the project it is for is made (S161).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PickedFolder {
    /// Its full path, handed back to the core as it was given, never typed.
    pub path: String,
    pub name: String,
}

/// An in-app model on offer, as Settings › On this computer shows it before it downloads (S018).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelOfferView {
    pub id: String,
    pub name: String,
    /// What the app uses it for, in plain words.
    pub purpose: String,
    /// Its size in the person's words: "2.4 GB".
    pub size: String,
    pub licence: String,
    /// What the licence limits, in plain words, when it limits use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub licence_limits: Option<String>,
    /// Every file is on this computer.
    pub here: bool,
}

/// A model on offer to pull onto an Ollama host, before the person says yes (S015): its name, its size and
/// its licence, read from Ollama's registry, and what the licence limits in plain words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PullOfferView {
    /// The model as Ollama names it: "qwen3:8b".
    pub model: String,
    /// Its size in the person's words: "5.2 GB".
    pub size: String,
    /// Its size in whole megabytes, at least 1: what the pull's progress counts to, as the person was told.
    pub mb: u32,
    /// The licence's name, "Apache-2.0" or its first line, when the model carries one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub licence: Option<String>,
    /// The licence's whole text, to read before the yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub licence_text: Option<String>,
    /// What the licence limits, in plain words; none for Apache-2.0 or MIT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub licence_limits: Option<String>,
}

/// What protects the data key on this computer, as Settings › Security says it (S106).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KeyProtectionView {
    /// Whether a key the computer's secure hardware holds wraps the data key. Where it does not, the
    /// words say what protects the key instead.
    pub hardware: bool,
    /// What protects the key, in plain words.
    pub words: String,
}

/// What the window does about the recovery code when it opens (S107): a new code to show once, or the
/// offer to type one where this computer cannot unlock the data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryView {
    /// A recovery code just made, as 7 groups of 5 characters: shown once, for the person to keep. It is
    /// handed over this once and kept nowhere.
    pub code: Option<String>,
    /// Whether to offer the person their recovery code's entry: this computer cannot unlock the data,
    /// and the data folder has a recovery file a code can open.
    pub entry: bool,
    /// Whether restoring replaces a key this computer already holds: the keychain's key works and is
    /// another data folder's, so whatever it opens stays shut afterwards. The entry says so first.
    pub replaces_key: bool,
}

/// The saved model replies, as Settings › Model hosts shows them (S153).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CacheSettingsView {
    /// How long each saved reply is kept, in days.
    pub life_days: u32,
    pub replies: u32,
    /// "4,812 replies · 38.4 MB".
    pub words: String,
}

/// One project's saved replies, as its settings show them (S153).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCacheView {
    pub replies: u32,
    /// How many, their size and where they are kept, in the person's words.
    pub words: String,
}

/// The Word editor's two settings (ADR 0080): pictures in documents, on by default; HarfBuzz text
/// shaping, off by default. A change applies when the window reloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EditorSettingsView {
    pub pictures: bool,
    pub harfbuzz: bool,
}

/// Updates as Settings › About shows them (S112): whether this build can update at all, the person's
/// choice to check automatically (off until they turn it on), the version running, when a check last
/// succeeded, and where the last check or download left things.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdatesView {
    /// False in a build with no update feed or key built in: it never checks.
    pub set_up: bool,
    pub automatic: bool,
    pub running: String,
    /// When a check last reached the feed, in words (`2026-11-11 14:02 UTC`).
    pub last_checked: Option<String>,
    pub state: UpdateStateView,
}

/// Where the last update check or download left things.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UpdateStateView {
    /// No check since the app started.
    NotChecked,
    /// The feed offers nothing newer than the version running.
    UpToDate,
    /// The feed offers a newer version; nothing is downloaded until the person asks.
    Available {
        version: String,
        notes: Option<String>,
    },
    /// Downloaded, signed with this build's key, and the version inside it newer than this one.
    Ready { version: String, words: String },
    /// A check or a download failed, or a download was refused (not signed with this build's key, or older):
    /// nothing was installed, and the failure says why.
    Failed { failure: Failure },
}

/// One search engine as Settings lists it (S079).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchEngineView {
    /// The engine's key, as `set_search_engine` takes it: `brave`, `searxng`, `wikipedia`, `wikidata`,
    /// `bing`, `duck-duck-go` or `google-html`.
    pub id: String,
    pub name: String,
    pub on: bool,
    /// On, and with what it needs to be asked: Brave its key, SearXNG its address.
    pub runs: bool,
    /// Scraped, so off, labelled "at your own risk", and never run.
    pub scraped: bool,
    /// Its state in the person's words.
    pub words: String,
}

/// The search engines the web is researched on (S079): every engine the app knows of, whether Brave's
/// API key is in the keychain (never the key itself), and the address of the person's SearXNG instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchEnginesView {
    pub engines: Vec<SearchEngineView>,
    pub has_brave_key: bool,
    pub searxng: Option<String>,
    /// Why Brave's key could not be looked for, when the keychain would not say.
    pub key_note: Option<String>,
}

/// Where the Wiki is mirrored as plain files (S058).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceFolderState {
    /// Not asked yet: the first launch asks.
    NotAsked,
    /// The person said "Not now".
    Declined,
    /// A folder is chosen.
    Chosen,
}

/// The workspace folder as Settings and the first launch show it (S058): the choice, in words, a
/// mirror that failed (said once in a session, naming the folder) and the files edited by hand there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFolderView {
    pub state: WorkspaceFolderState,
    /// The folder, when one is chosen.
    pub folder: Option<String>,
    pub words: String,
    pub notice: Option<String>,
    /// By their path inside the folder: left as the person made them, never read back.
    pub edited: Vec<String>,
}

/// An add-on read without running it, as the install dialog shows it (S074): what it is, every host it
/// can reach, its tools with their classes, its scripts and its files, and the hash of them all that an
/// install approves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonView {
    /// The source as the person gave it, which an install is given again.
    pub given: String,
    /// The source in words.
    pub source: String,
    pub name: String,
    /// What it is, in words: "an MCP server" or "a skill".
    pub what: String,
    pub version: Option<String>,
    pub description: String,
    pub hosts: Vec<String>,
    pub tools: Vec<AddonToolView>,
    pub scripts: Vec<String>,
    /// Every file, by its path inside the add-on: the detail behind the count.
    pub files: Vec<String>,
    /// Front matter keys it gives that nothing here acts on.
    pub not_used: Vec<String>,
    /// A skill's description as the model sees it until the skill is used, where its own fits in 60
    /// characters (S077).
    pub catalogue: Option<String>,
    /// Where a skill's description is longer than that, the short one offered: the install sends back
    /// the one the person keeps (S077).
    pub offered: Option<String>,
    /// What a skill gives that is never honoured here: `allowed-tools`, each !`cmd` by its line (S077).
    pub not_honoured: Vec<String>,
    /// The SHA-256 of all its files, which the install approves.
    pub content: String,
}

/// A tool an add-on offers, with its class: `b` or `c`, never below (b).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddonToolView {
    pub name: String,
    pub description: String,
    pub class: String,
    /// When it asks, in words.
    pub asks: String,
}

/// One add-on installed (S074): each version its own, in its own folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct InstalledAddonView {
    pub name: String,
    pub what: String,
    pub version: Option<String>,
    pub pin: String,
    pub hosts: Vec<String>,
    pub tools: u32,
    pub files: u32,
}

/// A document's parsed text, for the document view: every citation's span counts characters in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocumentText {
    /// The document's path in its folder.
    pub title: String,
    pub text: String,
    /// Each page's place in `text`, in order: a PDF's pages; one page for a file without pages.
    pub pages: Vec<PageMark>,
}

/// One page's place in a document's text, in characters (Unicode scalar values), end exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PageMark {
    /// The page's number, from 1.
    pub number: u32,
    pub start: u32,
    pub end: u32,
}

/// A project in the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    /// The folder the project reads, if it has one.
    pub folder: Option<String>,
    pub documents: u32,
    /// Whether the folder has been mapped into the graph.
    pub mapped: bool,
    /// The person marked it Private; every other project is Shared (S156).
    pub private: bool,
    /// When its folder was last mapped, as "3 Nov 2026", once it has been.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub mapped_on: Option<String>,
    /// Why the project can't be opened just now, in plain words (such as "Open in the harness command."),
    /// when it can't; its folder and counts are then unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub unavailable: Option<String>,
    /// Its Working Document's file name, when it has one (S164).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub working_document: Option<String>,
    /// When its Working Document was last edited, as "today" or "3 Nov 2026".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub edited: Option<String>,
}

/// One file in the Working Folder, as the project pane lists it (S164).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileView {
    pub name: String,
    /// Its path in the Working Folder, folders joined by `/`.
    pub path: String,
    /// How deep it sits: 0 at the top of the Working Folder.
    pub depth: u32,
    pub folder: bool,
    /// The project's id for it once it is mapped, to open it read only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub doc: Option<String>,
    /// It is the Working Document.
    pub working: bool,
    /// It is the folder the project keeps its Wiki in: listed closed, opened on a click (S342).
    #[serde(default)]
    pub wiki: bool,
    /// The path of the Wiki's folder this row sits in: shown only while that folder is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub inside: Option<String>,
    /// The Wiki page this file is, to open in the Wiki's view (S438).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub page: Option<String>,
    /// A folder whose files are not listed: it is too deep, or the Working Folder is too large (S439).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub unlisted: bool,
}

/// The Working Folder's files, and how many backups sit in its Backups folders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkingFilesView {
    pub folder: String,
    pub files: Vec<FileView>,
    pub backups: u32,
}

/// The window's panes as the person left them: each open or not, and its width in pixels (S164).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LayoutView {
    pub project_open: bool,
    pub companion_open: bool,
    pub project_width: u32,
    pub companion_width: u32,
}

/// One thing the app needs to work, and whether it is there (S422).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReadyLineView {
    /// What it is for: "A model for decisions".
    pub name: String,
    pub ready: bool,
    /// The app works without it.
    pub optional: bool,
    /// What does it, or what is missing and what to do.
    pub words: String,
}

/// Whether the app can work, as far as it knows without asking a host (S422).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReadinessView {
    /// A project can be mapped and asked.
    pub ready: bool,
    pub lines: Vec<ReadyLineView>,
    /// What a Private project still needs where a Shared one is ready.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub private: Option<String>,
}

/// One line of the check of the models (S424).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckedLineView {
    /// The job its model does: "Decisions", "Reading and writing".
    pub name: String,
    pub passed: bool,
    pub words: String,
}

/// What the check of the models found, each asked on its host (S424).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckedModelsView {
    pub lines: Vec<CheckedLineView>,
    /// Whether Private projects have their models too.
    pub private: CheckedLineView,
}

/// A model host to add, all in one step (S423).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NewHostView {
    pub url: String,
    /// The person's yes to plain HTTP off a private network.
    pub accept_plain_http: bool,
    /// The server's key, pasted.
    pub api_key: Option<String>,
    /// The server's key, in a file chosen before: the number the core gave it.
    pub key_file: Option<u32>,
    /// Trust it with Private projects.
    pub trust: bool,
}

/// Where adding or measuring a host is (S423): "Measuring Qwen4-35B: how it writes at length", the
/// fourth of four.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostStepView {
    pub words: String,
    pub done: u32,
    /// How many there are; 0 where nothing is counted.
    pub total: u32,
}

/// A host just added (S423).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddedHostView {
    pub host: HostView,
    /// Trust was asked for and waits for a yes to this warning (S132); the host is added all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub trust_asks: Option<String>,
}

/// A key's file as chosen (S423): the number the core keeps its key under, and the file's name. The key
/// never comes to the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KeyFileView {
    pub id: u32,
    pub name: String,
}

/// A model host and what it was measured to hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostView {
    pub id: String,
    pub base_url: String,
    /// The machine's name, without its network or port: "gpu-box".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[specta(optional)]
    pub name: String,
    /// What serves there, with its version when it answered: "Ollama 0.40.13", "vLLM 0.29.0".
    pub server: String,
    pub reachable: bool,
    /// Why it is not answering, in the core's words, when it is not (S319).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub problem: Option<String>,
    /// Not read yet: its address, trust and key are shown while it is read (S322).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub reading: bool,
    pub trusted_for_private: bool,
    /// Trusted, and Private projects are not sent to it yet (S132): it is reached over plain HTTP
    /// through the app's own Tailscale connection, and this is the warning the person says yes to
    /// first, in plain words. Absent when nothing waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub preview_warning: Option<String>,
    /// The host has an API key set (S133). The key itself never comes to the window.
    pub has_api_key: bool,
    /// The host can pull a model onto itself: an Ollama host, never an SGLang or vLLM server (S015).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub can_pull: bool,
    pub models: Vec<ModelView>,
}

/// A module the person may switch on for a project (S139): its name, what it is about, its kinds of
/// thing and link, whether the project has it on and, when it is on, whether it is the project's
/// primary, its Main pack, rather than Also used (S118).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModuleView {
    pub name: String,
    pub title: String,
    pub about: String,
    pub kinds: Vec<String>,
    pub on: bool,
    pub primary: bool,
}

/// The suggestion card in the Companion pane (S118). `kind` is `nothing` (no card), `offer` (packs
/// that fit the files, the best accepted becoming the Main pack), `adds` (one pack that fits better
/// than those the project uses, to add as Also used, asked once), `none-fits` or `cannot` ("Choose a
/// pack yourself", with what the suggestion needs). `words` are the card's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModuleSuggestionView {
    pub kind: String,
    pub words: String,
    pub modules: Vec<OfferedModuleView>,
}

/// A pack the suggestion card offers, best first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OfferedModuleView {
    pub name: String,
    pub title: String,
    pub about: String,
}

/// A perspective, an angle (S119): its id, the `@handle` that addresses it, its name and its pack,
/// none for the base perspective and the person's own; whether it is the project's default, and why
/// it is greyed when its pack is off in the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AngleView {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub module: Option<String>,
    pub default: bool,
    pub off: Option<String>,
}

/// A project's perspectives, as the composer's picker lists them (S119): those it holds, at most
/// `cap`, its default first; and the rest of the person's library, which can be taken in, asking
/// which one goes when the project holds `cap`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAnglesView {
    pub held: Vec<AngleView>,
    pub library: Vec<AngleView>,
    pub cap: u32,
}

/// A field documents of a type carry (S120): its name, its kind in a word (`text`, `number`, `date`,
/// `flag`, `oneOf:a|b` or `entity:PERSON`), and whether a document of the type must have it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TypeFieldView {
    pub name: String,
    pub kind: String,
    pub required: bool,
}

/// A document type (S120): its id, name and pack (none for the person's own), how to recognise it, its
/// fields and summary, the level it raises the project's to (none keeps the project's), how sources
/// show (`comments`, `footnotes` or `notes`), its marking (`none`, `header` or `footer`), its
/// template's file name and what it writes (`word` or `powerpoint`), and, for a project's copy,
/// whether its library entry has an update to review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocumentTypeView {
    pub id: String,
    pub name: String,
    pub module: Option<String>,
    pub recognise: String,
    pub fields: Vec<TypeFieldView>,
    pub summary: String,
    pub sensitivity: Option<String>,
    pub sources: String,
    pub marking: String,
    pub template: Option<String>,
    pub writes: Option<String>,
    pub update: bool,
}

/// One document's type in a project (S120): what System One suggested, what the person chose, and the
/// type it has, the person's choice outranking the suggestion, which counts on its own only once
/// calibrated on the person's corrections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocumentTypeOfView {
    pub document: String,
    pub suggested: Option<String>,
    pub chosen: Option<String>,
    pub type_id: Option<String>,
    pub too_long: bool,
}

/// A project's document types, as the window lists them (S120): those it holds, the rest of the
/// person's library, and each document's type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DocumentTypesView {
    pub held: Vec<DocumentTypeView>,
    pub library: Vec<DocumentTypeView>,
    pub documents: Vec<DocumentTypeOfView>,
}

/// A module, as Settings › Add-ons lists it (S116, S117): what it says of itself and, when the
/// validator refused it, every problem, each naming its field. A refused module never loads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddOnModuleView {
    pub name: String,
    pub title: String,
    pub about: String,
    pub version: String,
    /// D, B or X; empty when the manifest does not say.
    pub tier: String,
    pub kinds: Vec<String>,
    /// Why it was refused, one line per problem; empty when it loads.
    pub refused: Vec<String>,
    /// Installed but off (S117): why it cannot run here, such as a tier X module's "Can't run on this
    /// computer yet", and what would turn it on. None when it loads or was refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub off: Option<String>,
    /// Whether the person added it to the data folder's `modules`, rather than the app carrying it.
    pub added: bool,
}

/// A lesson a project holds, as Memory lists it (S100): when it applies, the rule, and where it came
/// from and stands, in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct LessonView {
    pub id: String,
    /// When it applies: the kind of question.
    pub cue: String,
    /// The rule, with its clause of why.
    pub lesson: String,
    /// How sure its review was: `low`, `medium` or `high`.
    pub confidence: String,
    /// Whether it waits for the person's review: it steers no run until they keep it.
    pub quarantined: bool,
    /// Where it came from: the person's own words alone, or what its run had in view.
    pub source: String,
    /// Where it stands, in a sentence.
    pub standing: String,
    /// Whether the person pinned it (S103): the curator leaves it alone.
    pub pinned: bool,
}

/// A write to what a project has learned, as Memory lists it from the project's ledger (S103).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChangeView {
    pub id: String,
    /// What it did and who made it, in a sentence.
    pub words: String,
    /// The day it was made, such as `2026-11-10`.
    pub day: String,
    /// Whether it can be undone now: what it changed still stands as it left it.
    pub can_undo: bool,
}

/// The harness a project adopted, as Memory says it (S102): the version its runs work by, and what
/// Go back restores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AdoptedView {
    /// The version, when it was adopted and on what evidence, in a sentence.
    pub words: String,
    /// What Go back restores, in a sentence.
    pub back: String,
}

/// One project's lessons, as Memory lists them (S100): those waiting for review first. With them
/// (S103), the lessons archived and the project's ledger, each write with its undo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProjectLessonsView {
    pub project: String,
    pub name: String,
    pub lessons: Vec<LessonView>,
    /// Their use of the cap: "67 %: 1,474 of 2,200 characters".
    pub usage: String,
    /// Why the project's lessons could not be read just now, if they could not.
    pub unavailable: Option<String>,
    /// The harness the project adopted from a win, when it works by one (S102).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub adopted: Option<AdoptedView>,
    /// The lessons archived (S103): discarded at review, retired by the curator or set aside by Start
    /// fresh. No run reads one; pinning one brings it back.
    pub archived: Vec<LessonView>,
    /// The newest writes of the project's ledger (S103), the newest first.
    pub changes: Vec<ChangeView>,
    /// How many earlier writes the ledger holds beyond those listed.
    pub earlier_changes: u32,
    /// Whether the project has learned anything that stands, for Start fresh to set aside.
    pub can_start_fresh: bool,
}

/// A win shared with the person's projects in closed form, or one that was and is no longer (S102).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SharedWinView {
    pub id: String,
    /// `promoted`, `reverted`, `withdrawn` or `replaced`.
    pub state: String,
    /// What it is and what it rests on, in a sentence: which wins, across which projects.
    pub words: String,
    /// Why it is no longer shared, and the run that showed harm when one did; none while it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub why: Option<String>,
}

/// What Memory shows of the person's projects (S100, S102): each project that holds a lesson or works
/// by an adopted harness, what is true of every lesson now, and the wins shared across projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MemoryView {
    pub note: String,
    pub projects: Vec<ProjectLessonsView>,
    /// The wins shared with every project, the newest first, those taken back among them.
    pub shared: Vec<SharedWinView>,
}

/// What a host is doing now (S141): answering or not, busy or idle, in words, and whether the app can
/// stop everything it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HostStateView {
    pub id: String,
    pub answering: bool,
    /// What it runs could not be read just now, in a way that may well pass: the tab keeps the
    /// last state it read (S172).
    pub unread: bool,
    /// "answering; 2 running, 1 waiting", "answering; holds qwen3.8:27b", "not answering (…)".
    pub words: String,
    /// The host answers now, but its last listing failed: the hosts are to be listed again (S319). The
    /// core says it at once, then at most once a minute while the listing still fails.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub relist: bool,
    /// Requests running now, where the server says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub running: Option<u32>,
    pub can_stop_all: bool,
    /// Why the app cannot stop everything it runs, when it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub stop_all_why_not: Option<String>,
}

/// The app's own connection to a tailnet (S130), as the Model hosts tab shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TailnetView {
    /// Whether this build can join a tailnet itself. Where it cannot, the tab shows nothing of it.
    pub available: bool,
    /// Whether the app has joined a tailnet and not left it.
    pub joined: bool,
    /// `off`, `signing-in`, `on` or `unreachable`.
    pub state: String,
    /// The state in plain words: "On, as causal-companion at 100.64.0.1."
    pub words: String,
    /// On: the app's name on the tailnet and its address there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub address: Option<String>,
    /// Signing in: the link to open on a device already signed in to Tailscale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub link: Option<String>,
    /// The link as a QR code: its rows from the top, `#` a dark module and `.` a light one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub code: Option<Vec<String>>,
    /// What the act just asked for did, when it has more to say than the state: leaving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub said: Option<String>,
}

/// One model on a host, with its measured abilities in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ModelView {
    pub name: String,
    /// What it does for the person, in one line (S423): "Qwen4-35B reads and writes".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    #[specta(optional)]
    pub does: String,
    /// The roles the pool routes to it.
    pub roles: Vec<String>,
    /// Measured abilities, such as "structured output" or "32k context".
    pub abilities: Vec<String>,
    /// True when this is a chat model the app has not measured (or whose measurement failed), so the
    /// window can offer "Measure again" without reading the words.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub needs_measuring: bool,
    /// Each role the person may pin to this model, and whether it is pinned here (S013). Empty for
    /// a model that cannot be pinned: one not measured, or not a chat model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub pins: Vec<PinChoice>,
    /// The thinking efforts it may be asked for, and the one it is (S134). Empty for a model on a host
    /// that takes none (Ollama) or that is not a chat model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub efforts: Vec<EffortChoice>,
}

/// One thinking effort a model can be asked for, in words, and whether it is the one it is asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EffortChoice {
    /// The level's key, sent back to set it: `low`, `medium`, `high`, `xhigh`, `model`.
    pub effort: String,
    /// The level in words: "extra high", "the model's own".
    pub words: String,
    pub chosen: bool,
}

/// One role a model can be pinned to, in words, and whether it is pinned to it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PinChoice {
    /// The role's key, sent back to pin or unpin it: `planner`, `part-reader`, ...
    pub role: String,
    /// The role in words: "planner and answerer".
    pub words: String,
    pub pinned: bool,
}

/// The approval class a card asks under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum ApprovalClassView {
    A,
    B,
    C,
}

/// How a turn ended, in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum Ending {
    Delivered,
    OverBudget,
    Stopped,
    Failed,
    /// The run needs an approval it does not have (no approver present, as in the headless command).
    NeedsApproval,
}

/// The verifier's verdict, counted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VerificationView {
    /// Every claim backed by what the run was shown. Deterministic, never a model's opinion.
    pub verified: bool,
    pub supported: u32,
    pub unsupported: u32,
}

/// One frame of a turn, sent over the turn's channel as it happens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TurnFrame {
    #[serde(rename_all = "camelCase")]
    StepStarted {
        step: u32,
        words: String,
        role: Option<String>,
        /// The model that runs this step, and its host's address (`host:port`), when the step calls
        /// a model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[specta(optional)]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[specta(optional)]
        host: Option<String>,
        /// The step that summarised the chat's earlier turns: the step list shows it as a divider (S028).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[specta(optional)]
        divider: Option<bool>,
    },
    /// What a model streams, in words a person reads: its reply's own sentences, without the structure
    /// they come in, or what it thinks before it. Sent a few times a second, and nothing of it is checked.
    #[serde(rename_all = "camelCase")]
    Token {
        effect: u32,
        text: String,
        /// How many pieces of the reply this holds; none of thinking.
        tokens: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[specta(optional)]
        thinking: Option<bool>,
    },
    #[serde(rename_all = "camelCase")]
    ToolCall {
        effect: u32,
        name: String,
        summary: String,
    },
    /// A lookup that failed (S251): the tool call of this effect could not be made, and why, in the
    /// person's words. Its row says so, and never shows it as done.
    #[serde(rename_all = "camelCase")]
    ToolFailed { effect: u32, why: String },
    #[serde(rename_all = "camelCase")]
    ApprovalNeeded {
        effect: u32,
        tool: String,
        class: ApprovalClassView,
        words: String,
    },
    /// The ask of this number was not put to the person after all (S190, S353): its row shows these
    /// words, no question and no buttons.
    #[serde(rename_all = "camelCase")]
    NotAsked { effect: u32, words: String },
    #[serde(rename_all = "camelCase")]
    Verified { verification: VerificationView },
    /// The step's model call was answered from the response cache: no model ran (S153).
    #[serde(rename_all = "camelCase")]
    FromCache { effect: u32 },
    /// The step's model call ran on another host than its role's, because that host stopped answering,
    /// in the person's words (S014).
    #[serde(rename_all = "camelCase")]
    Moved { effect: u32, words: String },
    /// A word on the step in progress: what was set aside to fit the model's context (S122), or that
    /// what a tool returned was flagged as addressing an AI with instructions, or could not be asked
    /// about (S081).
    #[serde(rename_all = "camelCase")]
    Noted { words: String },
    /// A tool call changed a file of the project (S070): the step shows the change as a diff, with
    /// Undo.
    #[serde(rename_all = "camelCase")]
    Changed { effect: u32, change: FileChangeView },
    #[serde(rename_all = "camelCase")]
    Outcome { ending: Ending, words: String },
}

/// A change the agent made to a file of the project, as the step that made it shows it (S070).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct FileChangeView {
    /// The change, by its number in the project: what `undo_file_change` takes.
    pub id: u32,
    /// The file, by its path in the project's Working Folder.
    pub path: String,
    /// The file's SHA-256 before the change; absent when the change created it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub before: Option<String>,
    /// The file's SHA-256 after the change; absent when the change deleted it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub after: Option<String>,
    /// The change as a unified line diff.
    pub diff: String,
}

/// What Undo on a change came to (S070): whether the file was put back, and the words to show, which
/// say why when it was not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UndoneView {
    pub restored: bool,
    pub words: String,
}

/// A cause System One found that waits for the person, or that they have answered (S428).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CauseToCheckView {
    /// The two ends, by what `check_cause` takes.
    pub from: String,
    pub to: String,
    /// What they are called.
    pub cause: String,
    pub effect: String,
    /// Why it waits, in a sentence.
    pub why: String,
    /// The words of the document it rests on.
    pub quote: CitationView,
    /// The person's answer: yes, no, or none yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub answer: Option<bool>,
}

/// One source of a claim: the document and span it rests on, with the snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CitationView {
    /// The document's id: what `document_text` takes.
    pub doc: String,
    pub start: u32,
    pub end: u32,
    pub snippet: String,
    /// The document's name as the person knows it (its file name or title), for display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub title: Option<String>,
    /// The source's number in the answer, in reading order: the same span always has the same number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub number: Option<u32>,
    /// True for a passage the support check found in a document the claim cites: the run was not
    /// shown it (ADR 0076).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub found: Option<bool>,
    /// Where the span is, as a person cites it: a workbook's cell (`Costs!C14`) or a PDF's page
    /// (`page 3`); absent in a document of one page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub place: Option<String>,
}

/// One claim of an answer, its sources, and whether the verifier backed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClaimView {
    pub text: String,
    pub citations: Vec<CitationView>,
    pub supported: bool,
    /// Why the claim is open (S456): its check could not be finished, so it is shown as not
    /// confirmed, never as not backed. Absent when it was checked to the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub open: Option<String>,
    /// The scholarly references the claim gives that were not verified, each as it is shown: "Reference
    /// not verified", the reference and why (S083). Absent when it gives none, or each was verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub unverified_references: Option<Vec<String>>,
}

/// An answer as the thread shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AnswerView {
    /// The run that answered it: what putting it into the Working Document names (S166).
    #[serde(default)]
    pub run: String,
    pub claims: Vec<ClaimView>,
    pub caveats: Vec<String>,
    pub verification: VerificationView,
    /// What "How this answer was made" shows beyond the claims and the verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub made: Option<MadeView>,
    /// The kind the run worked as, shown on the turn (S181); none for an answer kept before kinds were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub kind: Option<KindView>,
    /// What an unchecked kind delivered (S182): never shown as checked, and it holds no claims.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub written: Option<WrittenView>,
    /// What the run drew on (S186), under every result: none for an answer kept before it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub drew_on: Option<DrewOnView>,
    /// The line under a checked answer (S249), counting its claims as the support check left them; none
    /// for an unchecked kind's result, which says "Not source-checked" in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub headline: Option<HeadlineView>,
}

/// The line under a checked answer (S249): its words, and whether it carries a tick (every claim
/// stated by its sources), a cross (a claim marked or left out), or neither (not checked fact by fact).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HeadlineView {
    pub mark: HeadlineMark,
    pub words: String,
}

/// What stands before an answer's headline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum HeadlineMark {
    Tick,
    Cross,
    None,
}

/// What a run drew on, as the turn lists it under its result (S186): each document, opening at the first
/// passage it was shown, and the Wiki pages; `words` sums it up, or says it drew on nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DrewOnView {
    pub words: String,
    pub documents: Vec<DrewOnDocumentView>,
    pub pages: Vec<String>,
}

/// One document a run drew on: how many of its passages, and where it opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DrewOnDocumentView {
    pub passages: u32,
    pub opens: CitationView,
}

/// The file open in front of the person as the window reads it when a task is sent (S194): its name,
/// its outline's headings, the selection, the heading of the section the cursor is in, the whole text,
/// and the section's text. The core decides how much of it a run is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenFileView {
    pub file: String,
    pub outline: Vec<String>,
    pub selection: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub section: Option<String>,
    pub text: String,
    pub section_text: String,
}

/// A project's checklist as the project pane shows it (S226): the skill that gave it, each item, and the
/// progress in words ("7 of 12"), all from the core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistView {
    pub skill: String,
    pub items: Vec<ChecklistItemView>,
    pub progress: String,
}

/// One item of a checklist: its title, its weight where the work gives one, and whether it is done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChecklistItemView {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub weight: Option<String>,
    pub done: bool,
}

/// A skill a person can start from the window (S220): its name, which a question starting `/name` uses,
/// its words, its short description, and the kind of task starting it sets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StartSkillView {
    pub name: String,
    pub words: String,
    pub description: String,
    pub kind: KindView,
    /// What to give it, said in the composer once it is started (S253): "What should it write?".
    pub asks: String,
}

/// A task's kind as the turn shows it (S181): its key, its words, and whether it is source-checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KindView {
    pub key: String,
    pub words: String,
    pub checked: bool,
}

/// What an unchecked kind delivered (S182): a draft's, an edit's or a transformation's title and
/// sections, each gap marked `[missing: …]` where it goes; or a chat's reply, or what file work did, in
/// `done`, with the files it changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WrittenView {
    pub title: String,
    pub sections: Vec<WrittenSectionView>,
    pub done: String,
    pub files: Vec<String>,
    /// A review's changes to the open document (S223), each put in as a tracked change with its why.
    pub changes: Vec<SuggestedView>,
    /// The run asked to change something with a tool, made or not (S350): nothing of what it wrote is put
    /// into the open file.
    pub acted: bool,
    /// The words every unchecked result carries: "Not source-checked".
    pub label: String,
}

/// One change a review suggests (S223): the document's words, the new words, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedView {
    pub find: String,
    pub replace: String,
    pub why: String,
}

/// A heading and its paragraphs: their words, with no mark of the writer's markup (S264).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WrittenSectionView {
    pub heading: String,
    pub paragraphs: Vec<String>,
    /// Each paragraph as runs of plain, bold and italic text, one entry a paragraph; empty when none of
    /// the section's paragraphs has any formatting.
    pub runs: Vec<Vec<RunView>>,
}

/// A piece of a paragraph with one look (S264).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RunView {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
}

/// One thing a turn's question taught the person's profile (S104), as the thread shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RememberedView {
    /// The change, by which it is undone.
    pub id: u32,
    /// What was remembered, in words, after "Remembered: ".
    pub words: String,
}

/// A value a typed field of the profile may hold (S104).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProfileOptionView {
    pub key: String,
    pub label: String,
}

/// A typed field of the profile, as About you shows it (S104): what it holds, and what it may.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProfileFieldView {
    pub key: String,
    pub label: String,
    /// The key of the value it holds; none when the person has no preference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub value: Option<String>,
    pub options: Vec<ProfileOptionView>,
}

/// A preference kept in the person's own words (S104).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProfileNoteView {
    pub id: u32,
    pub text: String,
}

/// The person's profile, as Memory shows it under About you (S104).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ProfileView {
    /// Keep learning: whether what the person says in a chat is heard for preferences.
    pub learning: bool,
    pub fields: Vec<ProfileFieldView>,
    pub notes: Vec<ProfileNoteView>,
    /// What the profile is and how it stands, in a sentence or two.
    pub note: String,
    /// How full the list of the person's own sentences is, in a sentence.
    pub room: String,
}

/// One choice a setting of the harness offers (S105).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessChoiceView {
    pub value: String,
    /// "Automatic once measured".
    pub words: String,
}

/// One of the harness's settings, as Settings › Harness and a project's settings show it (S105).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessSettingView {
    pub key: String,
    /// "Wins a promotion needs".
    pub label: String,
    /// What the gate holds, in a sentence or two.
    pub note: String,
    /// The value in force here: the person's own, or in a project the tighter of theirs and its own.
    pub value: String,
    /// The value in words: "3 wins".
    pub words: String,
    /// The default in words.
    pub default_words: String,
    /// The choices offered here, for a setting that is one of a few; in a project only those at least
    /// as tight as the person's. Empty for a number.
    pub choices: Vec<HarnessChoiceView>,
    /// For a number: the least and the most offered here, and its unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub min: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub max: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub unit: Option<String>,
    /// What the value in force risks, when the person should be told as they choose it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub risk: Option<String>,
    /// In a project: the person's own value, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub inherited: Option<String>,
    /// In a project: whether it holds a value of its own for this setting.
    pub own: bool,
}

/// The harness's settings (S105): the person's, or one project's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HarnessSettingsView {
    pub settings: Vec<HarnessSettingView>,
    /// What they are and when a change applies, in a sentence or two.
    pub note: String,
    /// The newest changes to the person's own, each in a sentence with its day; a project's are
    /// listed in Memory, where each can be undone.
    pub changes: Vec<String>,
}

/// A turn asked by starting a skill (S253): the skill in words, what was asked of it, and whether it
/// can still be used here. The turn shows these, never the `/name` the question was sent as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SkillAskedView {
    /// The skill's name, as a question uses it: what an edited question is sent with again.
    pub name: String,
    pub words: String,
    pub asked: String,
    pub installed: bool,
}

/// How an ask ended: the ending, its words, and the answer when one was delivered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AskResult {
    pub ending: Ending,
    pub words: String,
    pub answer: Option<AnswerView>,
    /// The turn the question made in the project's chat (S028).
    pub turn: u32,
    /// What the question taught the person's profile (S104), each shown as "Remembered: …" with Undo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub remembered: Vec<RememberedView>,
    /// Why something heard in the question was not remembered, in a sentence, when it was not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub not_remembered: Option<String>,
    /// The skill the question started, when it started one (S253).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub skill: Option<SkillAskedView>,
}

/// One turn of a project's chat on the line the window shows (S028): the question, its answer when it was
/// delivered, and the turns sharing its parent, itself among them, so the person can move between branches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurnView {
    pub id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub parent: Option<u32>,
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub answer: Option<AnswerView>,
    pub siblings: Vec<u32>,
    /// The improve pass started from this turn's answer, when one was (S101): what it came to, with
    /// the chosen output to show beside the answer, never in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub improved: Option<ImprovedView>,
    /// What this turn's question taught the person's profile and still stands (S104).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub remembered: Vec<RememberedView>,
    /// When a scheduled task asked this turn (S114): "Scheduled", or "Scheduled, ran late".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub scheduled: Option<String>,
    /// The skill this turn's question started, when it started one (S253).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub skill: Option<SkillAskedView>,
}

/// A piece of a search hit's words (S115): the words that matched are `hit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct SnippetPartView {
    pub text: String,
    pub hit: bool,
}

/// One hit of a search across chats (S115): its project, its chat's title (the line's first question),
/// and the turn to open the chat at with its question and the words around what matched. A Private
/// project's hit while it is not the open project has its title and project only: `titleOnly`, and no
/// turn, question or words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatHitView {
    pub project: String,
    pub name: String,
    pub private: bool,
    pub title: String,
    pub title_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub turn: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub question: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub snippet: Vec<SnippetPartView>,
}

/// A project a search across chats could not read, and why in the core's words (S115).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct UnsearchedView {
    pub project: String,
    pub name: String,
    pub why: String,
}

/// What a search across chats found (S115): its hits, the open project's first, and each project it
/// could not read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ChatSearchView {
    pub hits: Vec<ChatHitView>,
    pub unsearched: Vec<UnsearchedView>,
}

/// What ticking "Improve the harness with this task" would cost (S101), for the tip beside the box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImproveEstimateView {
    /// What a pass would cost if the answer to come costs what the project's last one did, by that
    /// answer's meter, with where the pass stops, in a sentence or two. The pass's own estimate, from
    /// the meter of the answer it starts from, comes with the pass ([`ImprovedView::estimate`]).
    pub words: String,
    /// Whether a pass costing that would be over its budget, and so would not start.
    pub over: bool,
}

/// One stage of an improve pass as it happens (S101), in words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImproveFrame {
    pub words: String,
    /// What the pass is expected to cost, from the meter of the answer it started from, and where it
    /// stops, in a sentence: said with every stage, so the thread shows it from the pass's start.
    pub estimate: Option<String>,
}

/// One editor's lane of an improve pass (S101): who, and what came of its candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImproveLaneView {
    /// "The procedure editor" or "The practice editor".
    pub editor: String,
    pub words: String,
}

/// An improve pass as the thread shows it under the answer it started from (S101).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImprovedView {
    /// The run of the answer it started from.
    pub run: String,
    /// `running`, `chosen`, `kept_first`, `refused`, `over_budget`, `stopped` or `failed`.
    pub ending: String,
    /// What it came to, in the person's words; while it runs, the stage it is at.
    pub words: String,
    /// What it was expected to cost, from the meter of the answer it started from, and where it
    /// stops, in a sentence.
    pub estimate: String,
    /// What it spent, in words: "12 model calls, 48,000 tokens and about 3 minutes".
    pub spent: String,
    pub lanes: Vec<ImproveLaneView>,
    /// Each answer left out of the blind pool, and why.
    pub out: Vec<String>,
    /// The selector's reasons for its choice.
    pub reasons: Vec<String>,
    /// The chosen output, when a candidate's was chosen: shown beside the first answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub chosen: Option<AnswerView>,
}

/// One check behind an answer (files opened, sensitivity, internet access, sources) and its result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CheckView {
    pub name: String,
    pub passed: bool,
    pub words: String,
}

/// What the run read for an answer. Targeted reading names every part it skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ReadingView {
    /// One line in plain words, such as "Read in full: everything the question rests on."
    pub words: String,
    pub in_full: Vec<String>,
    pub in_parts: Vec<String>,
    pub searched_only: Vec<String>,
    pub not_read: Vec<String>,
}

/// Who answered: a model and its host, by role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AnswererView {
    pub role: String,
    pub model: String,
    /// The host's address as the person typed it (`host:port`), never its id.
    pub host: String,
}

/// What "How this answer was made" shows beyond the claims and the verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct MadeView {
    pub checks: Vec<CheckView>,
    pub reading: ReadingView,
    pub answered_by: Vec<AnswererView>,
    /// The harness tree's hash.
    pub harness: String,
    /// The settings and models the run worked with (S401), a line each, as `harness` says them;
    /// none for an answer kept before they were recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub ran_with: Vec<String>,
    /// How far the project's folder was read when the run ended (S446), a line each, as `harness
    /// project reading` says them; none for an answer kept before it was recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub coverage: Vec<String>,
}

/// A node in a slice of the graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GraphNodeView {
    pub id: String,
    pub label: String,
    pub kind: String,
    /// When it happened, `YYYY-MM-DD` or its start, for the 3D view's time layout (S060).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub date: Option<String>,
    /// Whether a view draws it (S301): the core draws at most 2,000 things, the best connected. A slice
    /// of the stored graph marks each thing; every thing the feed hands is drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub drawn: Option<bool>,
}

/// An edge in a slice of the graph. Every edge carries its reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdgeView {
    pub id: String,
    pub from: String,
    pub to: String,
    pub kind: String,
    pub reason: String,
    /// The quoted spans behind this connection, each openable at its span.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub evidence: Vec<CitationView>,
}

/// The part of the graph a view shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GraphSlice {
    pub nodes: Vec<GraphNodeView>,
    pub edges: Vec<GraphEdgeView>,
}

/// What changed in a project's graph after a number of its record of changes (S292, ADR 0115): what a
/// view applies, as given, to grow with a map. The core has netted it: a thing or link stored and taken
/// back within the read is not here, nor is one taken back and stored again, which the view still
/// draws; a link's ends are in `nodes` or were handed by an earlier read. It is the record of what is
/// drawn (S301): a thing joining what is drawn comes as stored, one leaving it as taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GraphGrowth {
    /// Things stored, in the order written.
    pub nodes: Vec<GraphNodeView>,
    /// Links stored, in the order written, each with its reason and without its evidence, which a
    /// slice around either end carries.
    pub edges: Vec<GraphEdgeView>,
    /// The ids of things taken back.
    pub gone_nodes: Vec<String>,
    /// The ids of links taken back, each `from|TYPE|to` as a slice's edge has it.
    pub gone_edges: Vec<String>,
    /// The number of the last change this read covers: what the next read is asked from.
    pub newest: u32,
    /// The record holds more after `newest` than one read hands: read again from it.
    pub more: bool,
    /// The number asked from is beyond the record (a project's file put back from a backup): drop
    /// what is drawn, then apply this read, which starts from nothing.
    pub restart: bool,
    /// How many things the graph holds that are not drawn (S301): the core draws at most 2,000, and a
    /// thing waiting for room is not in the feed until it is drawn.
    pub hidden: u32,
}

/// A node of the agent's work graph as the graph's work view draws it (S061): a step, an action, an
/// approval, a decision or a run's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkNodeView {
    /// `w12`: never the id of a thing in the map.
    pub id: String,
    /// The run it belongs to, as its answer names it.
    pub run: String,
    /// `step`, `action`, `approval`, `decision` or `outcome`.
    pub kind: String,
    pub words: String,
    pub reason: String,
    /// A step's number in its run, as its turn's step list numbers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub step: Option<u32>,
}

/// An edge of the work graph (S061). Every edge carries its reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkEdgeView {
    pub id: String,
    pub from: String,
    /// What it is drawn to: another work node's id, or the id of a thing or the key of a link in the
    /// map. None when its far end is drawn nowhere: a quoted source, a page, a file, or something no
    /// longer in the map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub to: Option<String>,
    /// `LED_TO`, `USED`, `CHANGED`, `APPROVED_BY` or `DECIDED_BY`.
    pub link: String,
    /// Its far end in words.
    pub far: String,
    pub reason: String,
}

/// The work view of a project's graph (S061): its newest runs' work graph, and the things and links in
/// the map their steps used, so each can be drawn where the map's own slice leaves it out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WorkGraphView {
    pub nodes: Vec<WorkNodeView>,
    pub edges: Vec<WorkEdgeView>,
    pub used: GraphSlice,
    /// How many older runs are not drawn.
    pub runs_left_out: u32,
}

/// One page in the Wiki's tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CodexEntryView {
    pub path: String,
    pub title: String,
    /// True when the rows the page was written from have changed since.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub stale: bool,
    /// The pages kept under it: the files of the folder beside its own (S439).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub pages: Vec<CodexEntryView>,
    /// A folder with no page of its own: it holds pages, and opens none.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub folder: bool,
}

/// One folder of the Wiki (Reference, Practice, a Wiki) and its pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CodexFolderView {
    pub name: String,
    pub pages: Vec<CodexEntryView>,
}

/// Where a project's Wiki is kept, as its view says it (ADR 0121): a folder of Markdown files in the
/// project's Working Folder, or the project's file alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WikiFolderView {
    /// The folder its pages are files in, when they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub folder: Option<String>,
    /// The state in the person's words.
    pub words: String,
    /// What the person should know about the folder and its files, a sentence each: a page of theirs
    /// a map did not write over, a file that could not be written or read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Whether reading the folder changed the list of pages: a file added, changed or removed in
    /// another editor, or pages written out. The view then reads its list again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub changed: bool,
}

/// The Wiki as its side panel lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CodexTree {
    pub folders: Vec<CodexFolderView>,
    /// The page the Wiki opens on: the project's front page, once the living wiki has written it
    /// (S062).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<String>,
}

/// One Wiki page to read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CodexPageView {
    pub path: String,
    pub title: String,
    pub body_md: String,
    /// The run that wrote it, if the agent did.
    pub written_by_run: Option<String>,
    /// When it was last written, as an ISO 8601 date and time.
    pub as_of: String,
    /// The page's one-line description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub description: Option<String>,
    /// The body as typed blocks, parsed from Markdown in Rust, so the window renders text and never
    /// parses Markdown or inserts HTML.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub blocks: Vec<CodexBlock>,
    /// Plain words saying the page is out of date and why, when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub stale: Option<String>,
    /// The person's annotations beside the page, oldest first (S057): typed acts, never edits to it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[specta(optional)]
    pub annotations: Vec<CodexAnnotationView>,
    /// The page is the person's own, a file of theirs in the Wiki's folder: the view offers Edit (S216).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[specta(optional)]
    pub yours: bool,
}

/// A page of the person's as its file holds it, for the Wiki view's editor (S216).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct WikiSourceView {
    /// The page's path in the Wiki.
    pub path: String,
    /// The file's whole text, as Markdown.
    pub text: String,
}

/// What an annotation does to the page or finding it sits beside (S057).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CodexAct {
    Confirm,
    Dispute,
    Explain,
    Exclude,
    Note,
}

/// One annotation beside a Wiki page (S057).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CodexAnnotationView {
    pub act: CodexAct,
    /// Who made it.
    pub author: String,
    /// What it says: for a dispute, its stated reason.
    pub text: String,
    /// When it was made, as an ISO 8601 date and time.
    pub at: String,
    /// The finding on the page it is about, when it is about one rather than the whole page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(optional)]
    pub target: Option<String>,
}

/// Something the app ships that is not its own, a font or a library, with its licence's name, its copyright
/// line where it has one to show, and the licence's full text, for Settings › About (S090, S302).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NoticeView {
    pub name: String,
    pub licence: String,
    pub copyright: Option<String>,
    pub text: String,
}

/// One part of About's list, in the core's words and order: the Word editor's fonts, the window's fonts, the
/// 3D graph's libraries (S302).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NoticeGroupView {
    pub heading: String,
    pub notices: Vec<NoticeView>,
}

/// One part of Settings › Help, in the core's words: its heading and its lines (S429).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct HelpSectionView {
    pub heading: String,
    pub lines: Vec<String>,
}

/// How a project's graph is shown, kept by the core for the next time it opens (S060): `2d` or `3d`, and the
/// 3D layout, `gravity`, `sphere` or `time`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GraphViewChoice {
    pub mode: String,
    pub layout: String,
}

/// A Wiki page search found (S062): its path to open, its title and the words around what matched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CodexHitView {
    pub path: String,
    pub title: String,
    pub snippet: String,
}

/// One block of a Wiki page's body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CodexBlock {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph {
        text: String,
    },
    ListItem {
        text: String,
    },
    Quote {
        text: String,
    },
    Code {
        text: String,
    },
    /// A diagram the window cannot draw: its language and source, shown as they are (S062).
    #[serde(rename_all = "camelCase")]
    Diagram {
        language: String,
        source: String,
    },
}

/// One call a scheduled task's runs may make with nobody present (S114, S069): the tool, the host it
/// reaches, and its arguments as a JSON object of fixed values and open slots such as `"{topic}"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskEntryView {
    pub tool: String,
    pub host: String,
    /// The arguments' template, as JSON text.
    pub args: String,
}

/// When a scheduled task runs (S114): every day, or on one day of the week, at a time of the person's
/// day, with their time's offset from UTC as the window read it when the task was saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleView {
    /// Monday 0 to Sunday 6 for a weekly task; none for a daily one.
    pub weekday: Option<u8>,
    /// Minutes after midnight.
    pub minute: u16,
    /// Minutes east of UTC.
    pub offset: i16,
}

/// A scheduled task as the person writes it (S114).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskDraftView {
    pub words: String,
    /// The project it asks in, by id.
    pub project: String,
    pub allowlist: Vec<TaskEntryView>,
    /// Its budget: model calls, tokens and minutes.
    pub calls: u32,
    pub tokens: u32,
    pub minutes: u32,
    pub schedule: ScheduleView,
}

/// A scheduled task's last run (S114): when it ran, in the person's time, whether late, how it ended
/// (`done`, `paused` or `failed`) and why in words, and its turn in the project's chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskRunView {
    pub at: String,
    pub late: bool,
    pub outcome: String,
    pub words: String,
    pub turn: Option<u32>,
}

/// A scheduled task on the Scheduled tasks screen (S114): what it is, its project's name, its schedule in
/// words, whether its approval holds and under which egress mode, its next and last run, and what it may
/// do on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScheduledTaskView {
    pub id: u32,
    pub draft: TaskDraftView,
    pub project_name: String,
    pub schedule_words: String,
    pub approved: bool,
    /// "Approved under Standard", "Needs approval", or "Needs approval again" once an approved task changed.
    pub status: String,
    pub next_run: Option<String>,
    pub last: Option<TaskRunView>,
    pub may_do: Vec<String>,
}

/// A scheduled run paused (S114): the task, its project, and why, for the notice with "Review".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TaskPausedView {
    pub task: u32,
    pub words: String,
    /// The project's name, and its id for "Review", which opens it.
    pub project: String,
    pub project_id: String,
    pub why: String,
    pub turn: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_catalogue::{Catalogued, Entry};

    struct Planted;
    impl Catalogued for Planted {
        fn entry(&self) -> Entry {
            Entry::new(
                "ipc/planted",
                "The planted thing failed.",
                "Plant it again.",
            )
        }
    }

    #[test]
    fn a_failure_carries_the_catalogue_words() {
        let f: Failure = Planted.entry().into();
        assert_eq!(f.problem, "ipc/planted");
        assert_eq!(f.message, "The planted thing failed.");
        assert_eq!(f.next_step, "Plant it again.");
    }

    #[test]
    fn a_turn_frame_is_tagged_by_kind_in_camel_case() {
        let f = TurnFrame::Outcome {
            ending: Ending::OverBudget,
            words: "Stopped.".into(),
        };
        let json = serde_json::to_string(&f).expect("serialises");
        assert_eq!(
            json,
            r#"{"kind":"outcome","ending":"overBudget","words":"Stopped."}"#
        );
    }

    /// What a map is doing crosses on a frame of its own, tagged by kind (S296): a step that cannot
    /// be counted carries no count.
    #[test]
    fn a_map_frame_is_tagged_by_kind_and_names_its_step() {
        let f = MapFrame::Doing {
            step: MapStep::Reading,
            words: "Reading the documents".into(),
            reading: vec!["minutes/board-2026-01.md".into()],
            things: 12,
            links: 7,
            counted: Some(Counted { done: 3, total: 13 }),
        };
        assert_eq!(
            serde_json::to_string(&f).expect("serialises"),
            r#"{"kind":"doing","step":"reading","words":"Reading the documents","reading":["minutes/board-2026-01.md"],"things":12,"links":7,"counted":{"done":3,"total":13}}"#
        );
        let f = MapFrame::Doing {
            step: MapStep::Wiki,
            words: "Writing the Wiki".into(),
            reading: vec![],
            things: 12,
            links: 7,
            counted: None,
        };
        assert_eq!(
            serde_json::to_string(&f).expect("serialises"),
            r#"{"kind":"doing","step":"wiki","words":"Writing the Wiki","reading":[],"things":12,"links":7}"#
        );
    }

    /// The Wiki's plan and each of its pages cross on the map's own channel (S298): a page written
    /// carries no reason, one not written carries why.
    #[test]
    fn a_maps_wiki_plan_and_pages_are_frames_of_their_own() {
        let plan = MapFrame::WikiPlan {
            folders: vec![WikiPlanFolder {
                name: "Pages".into(),
                pages: vec![WikiPlanPage {
                    path: "overview.md".into(),
                    title: "What this project knows".into(),
                    number: 2,
                    waits: true,
                }],
            }],
            total: 2,
            growing: false,
        };
        assert_eq!(
            serde_json::to_string(&plan).expect("serialises"),
            r#"{"kind":"wikiPlan","folders":[{"name":"Pages","pages":[{"path":"overview.md","title":"What this project knows","number":2,"waits":true}]}],"total":2,"growing":false}"#
        );
        let page = |state, why: Option<&str>| MapFrame::WikiPage {
            path: "overview.md".into(),
            title: "What this project knows".into(),
            state,
            why: why.map(str::to_string),
            number: 2,
            done: 1,
            written: 1,
            total: 2,
        };
        assert_eq!(
            serde_json::to_string(&page(WikiPageState::Writing, None)).expect("serialises"),
            r#"{"kind":"wikiPage","path":"overview.md","title":"What this project knows","state":"writing","number":2,"done":1,"written":1,"total":2}"#
        );
        assert_eq!(
            serde_json::to_string(&page(WikiPageState::NotWritten, Some("No model.")))
                .expect("serialises"),
            r#"{"kind":"wikiPage","path":"overview.md","title":"What this project knows","state":"notWritten","why":"No model.","number":2,"done":1,"written":1,"total":2}"#
        );
    }

    /// The frames every job shares are as they were (S296): a map's telling added none to them.
    #[test]
    fn the_frames_every_job_shares_are_as_they_were() {
        let frames = [
            JobFrame::Started {
                job: 7,
                words: "mapping Demo".into(),
                total: 13,
            },
            JobFrame::Progress { done: 1, total: 13 },
            JobFrame::Finished {
                words: "Mapped Demo.".into(),
                notes: vec!["a.txt: read in part.".into()],
                short: Some("Mapped Demo: 13 documents.".into()),
                needs_models: false,
            },
            JobFrame::Finished {
                words: "Done.".into(),
                notes: vec![],
                short: None,
                needs_models: false,
            },
            JobFrame::Stopped {
                done: 1,
                total: 13,
                words: None,
            },
            JobFrame::Failed {
                failure: Planted.entry().into(),
            },
        ];
        let json: Vec<String> = frames
            .iter()
            .map(|f| serde_json::to_string(f).expect("serialises"))
            .collect();
        assert_eq!(
            json,
            [
                r#"{"kind":"started","job":7,"words":"mapping Demo","total":13}"#,
                r#"{"kind":"progress","done":1,"total":13}"#,
                r#"{"kind":"finished","words":"Mapped Demo.","notes":["a.txt: read in part."],"short":"Mapped Demo: 13 documents."}"#,
                r#"{"kind":"finished","words":"Done."}"#,
                r#"{"kind":"stopped","done":1,"total":13}"#,
                r#"{"kind":"failed","failure":{"problem":"ipc/planted","message":"The planted thing failed.","nextStep":"Plant it again."}}"#,
            ]
        );
        let types = specta::Types::default().register::<JobFrame>();
        let ts = specta_typescript::Typescript::default()
            .export(&types, specta_serde::Format)
            .expect("exports");
        assert!(!ts.contains("doing") && !ts.contains("MapStep"), "{ts}");
    }

    /// Every type here exports to TypeScript (no 64-bit integers, which the bindings refuse), so
    /// registering them in the app later cannot fail.
    #[test]
    fn every_view_exports_to_typescript() {
        let types = specta::Types::default()
            .register::<ProjectSummary>()
            .register::<HostView>()
            .register::<TurnFrame>()
            .register::<AnswerView>()
            .register::<GraphSlice>()
            .register::<GraphGrowth>()
            .register::<CodexTree>()
            .register::<CodexPageView>()
            .register::<Failure>()
            .register::<Checked>()
            .register::<JobFrame>()
            .register::<MapFrame>()
            .register::<DocumentText>()
            .register::<AskResult>();
        let ts = specta_typescript::Typescript::default().export(&types, specta_serde::Format);
        let ts = ts.expect("the views export to TypeScript");
        assert!(ts.contains("TurnFrame"));
        assert!(ts.contains("reason: string"));
    }
}
