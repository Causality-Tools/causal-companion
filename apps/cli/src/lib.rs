//! `harness`: the headless command, built on the same crates as the app (ADR 0050). The second composition
//! root: it wires the keychain and the store together and holds no logic the app lacks.
//!
//! Output is plain text for people and, with `--json`, JSON lines for scripts: one object per line, each with
//! a `kind`. Every failure prints its catalogue entry. The keychain is passed in, so tests never touch the
//! real one; only `main` asks for the system keychain.

use cc_app::{
    AnswerReport, App, AppError, ExtractStep, Extraction, HostReport, HostStep, IfMissing,
    ModelKind, Routes, Sharing, Transport, pool_role,
};
use cc_catalogue::{Catalogued, Entry};
use cc_core::{Frame, Outcome};
use cc_ingest::{FileNote, MapReport};
use cc_keychain::{DataDirState, Keychain, KeychainError};
use cc_models::{Abilities, Effort, ModelsError, Role};
use cc_store::{ProjectEntry, StoreError};
use clap::{CommandFactory, Parser, Subcommand};
use serde::Serialize;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(feature = "dev-keychain")]
pub mod dev_keychain;
pub mod eval;
pub mod slots;

/// The name this command writes into a project's lock, so whoever is refused can be told who holds it.
pub const HOLDER: &str = "the harness command";

/// The app's identifier (`apps/desktop/tauri.conf.json`), which names its data folder.
const APP_ID: &str = "tools.causality.companion";

/// Done.
pub const EXIT_OK: u8 = 0;
/// Failed; the reason and what to do were printed.
pub const EXIT_FAILED: u8 = 1;
/// The command was not understood.
pub const EXIT_USAGE: u8 = 2;
/// The run stopped: a tool needed the person's approval, and nobody was there to give it.
pub const EXIT_NEEDS_APPROVAL: u8 = 3;

const EXIT_HELP: &str = "Exit codes: 0 done; 1 failed, with the reason and what to do; 2 the command was not understood; 3 a run stopped because a tool needs your approval, or paused because its allowlist does not cover a call (run it in the app).\n\nTo see where a question or a map waits, set CC_TRACE to a file's absolute path, or to 1 for standard error: each wait for a decision host, each System One request and each step of reading in depth is a line, with counts and no document's words.";

#[derive(Debug, Parser)]
#[command(
    name = "harness",
    about = "Causal Companion with no window: map folders, ask about them, work on Word files and decks, and evaluate.",
    disable_version_flag = true,
    after_help = EXIT_HELP
)]
struct Args {
    /// Print the version and stop.
    #[arg(short = 'V', long)]
    version: bool,
    /// Print JSON lines, one object per line, for scripts.
    #[arg(long, global = true)]
    json: bool,
    /// With --json, also print each streamed model token as a frame.
    #[arg(long, global = true)]
    tokens: bool,
    /// After the command, print every model call it made, in order: its tier, role, purpose and
    /// model, whether the cache or the host answered and, for a chat call, why it went to the
    /// chat model.
    ///
    /// No text of a call is printed.
    #[arg(long, global = true)]
    trace: bool,
    /// The data folder to read (default: the app's own).
    #[arg(long, global = true, value_name = "FOLDER")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// List the projects in the data folder.
    Projects,
    /// Show what the store holds for a project: its name, id, file, migrations and graph.
    Inspect {
        /// The project's name or id.
        project: String,
    },
    /// Add or list model hosts.
    Host {
        #[command(subcommand)]
        action: HostAction,
    },
    /// Join, show or leave your tailnet from the app itself, with no Tailscale app on this computer.
    Tailnet {
        #[command(subcommand)]
        action: TailnetAction,
    },
    /// Make a project, change it, export it, or see where its reading stands.
    Project {
        #[command(subcommand)]
        action: ProjectAction,
    },
    /// List or download the in-app models (embeddings), each named, sized and licensed first.
    Model {
        #[command(subcommand)]
        action: ModelAction,
    },
    /// Map a project's folder into its graph and its Wiki.
    ///
    /// Parses, cuts into passages and indexes what changed; code makes each document a card (its
    /// title, dates, names and key sentences), System One labels it, and the cards' things make the
    /// graph and the living Wiki. A later map reads only what changed. Depth comes with a question:
    /// the documents it chooses are read for their things, causes and who, when and where, and
    /// `harness deepen` reads the rest. The deep map skims and reads every passage before any
    /// question: a project is mapped Deep where the person chose it (`--mode deep`, or Deep beside
    /// the window's map buttons).
    Map {
        /// The project's name or id.
        project: String,
        /// How this project is mapped, kept for its later maps and questions as the window's
        /// Fast or Deep is (S485): `fast`, the app's own way, or `deep`.
        #[arg(long, value_name = "WAY", value_parser = ["fast", "deep"])]
        mode: Option<String>,
        /// Map again from scratch (S486): first take away what the map made, its graph, its Wiki
        /// pages, its cards and what was read in depth, keeping the files' passages, the saved model
        /// replies and everything of the person's.
        #[arg(long)]
        again: bool,
        /// The deep map's: how the passages are chosen for the closer reading: `defer`, the
        /// default, puts off the parts System One's skim scores low, keeping them indexed for a
        /// later map; `order` looks at them all, the low ones last.
        #[arg(long, value_name = "HOW", value_parser = ["order", "defer"])]
        reader: Option<String>,
        /// The deep map's: the most parts this map's reading asks a model about; what is past it
        /// is kept for the next map.
        #[arg(long, value_name = "PARTS")]
        parts_at_most: Option<usize>,
    },
    /// Read a mapped project's documents in depth, the most linked first (arc F1).
    ///
    /// What the app does when no question is asked: System One finds the things, the causes and
    /// who, when and where of the next documents not yet read in depth, and the Wiki shows what was
    /// found. Runs batch after batch until every document is read so, or `--batches` is reached.
    Deepen {
        /// The project's name or id, already mapped.
        project: String,
        /// The documents read together in one batch.
        #[arg(long, value_name = "DOCUMENTS", default_value_t = 4)]
        most: usize,
        /// The most batches this run reads.
        #[arg(long, value_name = "BATCHES")]
        batches: Option<usize>,
    },
    /// Write a project's Wiki again from its map.
    ///
    /// Writes the front page, a page for each well-connected thing, a page for each theme, the
    /// timeline and the figures, every fact read from the map. The overview at the top of a
    /// page is asked of the chat model only when the page's facts changed; one that cannot be
    /// written leaves its page with its facts, saying so.
    Wiki {
        /// The project's name or id, already mapped.
        project: String,
    },
    /// Ask a question of a project, and see the steps and the answer with its sources.
    ///
    /// Alone, it starts afresh, is kept in no chat and is asked as the window asks with no kind
    /// chosen: System One chooses the kind where it is sure, the planner where not. With --chat
    /// or --after it is a turn of the project's chat, shown the line before it.
    Ask {
        /// The project's name or id.
        project: String,
        /// The question.
        question: String,
        /// Ask it in the project's chat, after its newest turn.
        #[arg(long)]
        chat: bool,
        /// Ask it in the project's chat after this turn: after an earlier one than its line's last, a branch.
        #[arg(long, value_name = "TURN")]
        after: Option<u32>,
        /// Run it with nobody present, on this signed allowlist.
        ///
        /// A call on it runs; one outside it, or filling its open slots from a Shared
        /// project's material, pauses the run; one whose arguments would come from a
        /// Private project's material is blocked. Made with `harness allowlist add`.
        #[arg(long, value_name = "FILE")]
        allowlist: Option<PathBuf>,
        /// Offer the run the file tools: `read_file`, which reads a file of the project's
        /// Working Folder, and `write_file`, which creates, changes or deletes one.
        ///
        /// Each write asks first, and nobody is present in this command: a write runs only
        /// when the allowlist fixes it in full, and one that would overwrite or delete a
        /// file of yours is never allowed from a list. Each change is printed with its
        /// number and its diff; `harness undo` takes the number.
        #[arg(long)]
        files: bool,
        /// Offer the run the command tool: `run_command`, which runs one program in the
        /// project's Working Folder, inside the sandbox, with no network.
        ///
        /// A command known only to read (ls, cat, head, tail, wc, grep, find, git status,
        /// diff, log and show) runs without asking; any other asks first, and nobody is
        /// present in this command: it runs only when the allowlist fixes it in full. A
        /// command that fails prints its exit code and its last lines.
        #[arg(long)]
        commands: bool,
        /// Whether a review after the answer may write one lesson for the project: `off`
        /// (the default, until lessons are measured to help) or `on`.
        ///
        /// The lesson cites the run's steps, and one citing none, a step not taken, or a
        /// name or number no cited step shows is refused. On, the run reads the project's
        /// lessons too, never one in quarantine: a lesson learned with a project document,
        /// a web page or a tool's output in view waits there for review.
        #[arg(long, value_name = "ON|OFF", default_value = "off", value_parser = ["on", "off"])]
        lessons: String,
        /// Research the question: the run plans an inquiry and reads the project's files as
        /// any question does.
        ///
        /// Nobody is present in this command, so under "Web search on" its first search or
        /// page read stops the run needing approval, with an allowlist or without: research
        /// here is over the project's files. What it searched, read and took, and what it
        /// was not allowed, is kept as a page of the project's Wiki and printed after the
        /// answer, or alone when there is none. It is kept in no chat.
        #[arg(long, conflicts_with_all = ["chat", "after"])]
        research: bool,
        /// Ask it as this kind of task, as the window's kind picker does: answer, research,
        /// fill, draft, edit, transform, organise or chat.
        ///
        /// Without it System One chooses where it is sure, and the planner where it is not.
        /// With --kind or --open the run is made as the window makes it, and kept as a turn
        /// of the project's chat: after --after's turn, its newest with --chat, or the
        /// first of a new line.
        #[arg(long, value_name = "KIND", conflicts_with = "research")]
        kind: Option<String>,
        /// The Word file open in front of you, as the window shows a run its Working
        /// Document: its outline, its text, and with --selection what is selected and the
        /// section that is in.
        ///
        /// An edit needs one.
        #[arg(long, value_name = "FILE", conflicts_with = "research")]
        open: Option<PathBuf>,
        /// What is selected in the open file: words the file holds.
        #[arg(long, value_name = "TEXT", requires = "open")]
        selection: Option<String>,
        /// After the run, print each chat-model call: when it was made, its role, model and
        /// host, its seconds, its tokens by the host's own count ("not counted" when it
        /// gives none), and its prompt's size by section.
        #[arg(long)]
        timing: bool,
        /// How a question about a folder whose every passage fits one reading is asked:
        /// `thinking` or `quick` writes the answer from all of it at once, with nothing
        /// searched or looked up first; `off` searches and looks up as for any folder.
        ///
        /// `quick` writes with no thinking: the first words come sooner. Without the flag
        /// the app's default stands, and the run says which it used.
        #[arg(long, value_name = "MODE", value_parser = ["off", "thinking", "quick"])]
        direct: Option<String>,
        /// How each fact is checked: `quick`, the default, by code and System One, the chat
        /// model judging only a fact they leave open and nothing corrected; or `full`, the
        /// chat model also splitting a longer claim and correcting, once, a claim its sources
        /// do not state.
        ///
        /// Without the flag the app's default stands, and the run says which it used.
        #[arg(long, value_name = "HOW", value_parser = ["full", "quick"])]
        check: Option<String>,
    },
    /// Check a module's folder.
    ///
    /// Uses the validator the app loads every module through, and says every problem at once,
    /// each naming its field. Exits 1 on any problem. Needs no data folder.
    CheckModule {
        /// The module's folder, holding its module.json.
        dir: PathBuf,
    },
    /// Check an angle file, angle.json.
    ///
    /// Says every problem at once, each naming its field, against the module it sits over.
    /// Exits 1 on any problem. Needs no data folder.
    CheckAngle {
        /// The angle's file.
        file: PathBuf,
        /// The folder of the module it sits over, checked first as every module is.
        ///
        /// Without it, the module named in its `over` is found among those that load here:
        /// the app's own, then those added to the data folder.
        #[arg(long, value_name = "DIR")]
        module: Option<PathBuf>,
    },
    /// Check a document type's folder.
    ///
    /// Checks its document-type.json and the template it names, and says every problem at once,
    /// each naming its field, the template opened as the document type library opens every
    /// template, and the type held to the library's own check. Exits 1 on any problem. Needs no
    /// data folder.
    CheckDocumentType {
        /// The type's folder, holding its document-type.json.
        dir: PathBuf,
    },
    /// Check a model host by its address, and save nothing.
    ///
    /// Says what serves there, whether it is new enough, and its models with their sizes and
    /// digests, as adding it does. A host already added is refused. Nothing is measured. It
    /// opens the data folder, making one where there is none, as `host add` does. Exits 1 on
    /// any refusal.
    CheckHost {
        /// The host's address, as `harness host add` takes it.
        url: String,
        /// Check a plain-HTTP host the app cannot place on your private network.
        #[arg(long)]
        accept_plain_http: bool,
        /// Read the server's API key from standard input, as `harness host add` does.
        #[arg(long)]
        api_key_stdin: bool,
    },
    /// Check a skill's folder as its install does.
    ///
    /// Says every problem at once, each naming its field or file; the fields the loader
    /// honours; a description too long for the catalogue with the short one the install would
    /// offer; what is never honoured here (`allowed-tools`, each !`cmd`); every script; and the
    /// SHA-256 of its file set, since a changed file set voids an approval. Exits 1 on any
    /// problem. Needs no data folder, and runs nothing in it.
    CheckSkill {
        /// The skill's folder, holding its SKILL.md and named as the skill is.
        dir: PathBuf,
    },
    /// Make or show the signed list of calls a run with nobody present may make.
    ///
    /// Each entry binds a tool, the host it reaches and its arguments. Signed with this
    /// computer's keychain key, so an edit to the file voids it.
    Allowlist {
        #[command(subcommand)]
        action: AllowlistAction,
    },
    /// Get your data back on a new computer with your recovery code.
    ///
    /// The code is read from standard input, its keys go into this computer's keychain, and a
    /// new code replaces it, printed this once. Where the keychain already holds a key to other
    /// data, it asks for --yes first.
    Recover {
        /// Yes: replace the key this computer's keychain holds, which opens other data, not this folder.
        #[arg(long)]
        yes: bool,
    },
    /// List a project's chat: each turn, with the turn it follows.
    Chat {
        /// The project's name or id.
        project: String,
    },
    /// List the places a response document wants an answer.
    ///
    /// Reads a form someone sent you, or your own template, and writes nothing.
    Slots {
        /// The response document, a .docx file.
        file: PathBuf,
        /// A document key whose requirements a template's sections are matched to.
        #[arg(long, value_name = "FILE")]
        key: Option<PathBuf>,
    },
    /// Fill a response document from a project.
    ///
    /// Each slot is asked as a question of its own, and each answer is written into its slot
    /// with its claims anchored, as a new version beside the original.
    Fill {
        /// The project's name or id, already mapped.
        project: String,
        /// The response document, a .docx file.
        file: PathBuf,
        /// Where to write the filled version (default: beside the original, named so).
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
        /// How many slots to ask at once.
        #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u32).range(1..=8))]
        at_once: u32,
        /// A document key whose requirements split a template's section, when its answer
        /// runs past the model's cap and it is asked again in parts.
        #[arg(long, value_name = "FILE")]
        key: Option<PathBuf>,
    },
    /// Draft a Word document from a project's last answer.
    ///
    /// Each claim is anchored to its sources; the caveats and the sources follow.
    Draft {
        /// The project's name or id.
        project: String,
        /// Draft from the project's last answer (the only source for now).
        #[arg(long)]
        last_answer: bool,
        /// Where to write the .docx file.
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        /// A Word template (.dotx or .docx) whose styles the draft takes.
        #[arg(long, value_name = "FILE")]
        template: Option<PathBuf>,
    },
    /// Say why a file was changed.
    ///
    /// From the project's record of its own work: each change, your yes it ran under, and the
    /// steps that led to it, back to the plan and System One's decision. No model is asked.
    Why {
        /// The project's name or id.
        project: String,
        /// The file, as a path, or relative to one of the project's folders.
        file: PathBuf,
    },
    /// Undo a change the agent made to a file.
    ///
    /// Takes the number the change was printed with. The file is put back as it was only while
    /// it is still exactly what the change left; one that has changed since is left alone, and
    /// why is said.
    Undo {
        /// The project's name or id.
        project: String,
        /// The change's number.
        change: i64,
    },
    /// Change a Word file as a tracked change, or update a deck.
    ///
    /// In a Word file, a paragraph is changed as the agent's tracked change, with a comment
    /// saying why: its text replaced (--text), or its formatting changed (--bold, --italic,
    /// --underline, --style). Or update a deck: a shape's text replaced in place (--slide,
    /// --shape, --text), or a slide added in the deck's own layout (--add-after, --title,
    /// --text), the change listed in the slide's notes with why. Written as `<name>
    /// (agent).docx` or `.pptx` beside it, or with --into-original into the file itself.
    Revise {
        /// The Word file, or the deck.
        file: PathBuf,
        /// In a Word file: the paragraph to change, counting from 1 in reading order, tables included.
        #[arg(
            long,
            value_parser = clap::value_parser!(u32).range(1..),
            required_unless_present_any = ["slide", "add_after"],
            conflicts_with_all = ["slide", "add_after"]
        )]
        paragraph: Option<u32>,
        /// In a deck: the slide whose shape's text is replaced, counting from 1.
        #[arg(
            long,
            value_parser = clap::value_parser!(u32).range(1..),
            conflicts_with_all = ["add_after", "bold", "italic", "underline", "style"]
        )]
        slide: Option<u32>,
        /// In a deck: the shape of --slide to change: its title, its body, or a shape by its id.
        #[arg(
            long,
            value_name = "title|body|ID",
            requires = "slide",
            default_value = "body",
            value_parser = deck_shape
        )]
        shape: cc_office::ShapeTarget,
        /// In a deck: add a slide after this one (0 puts it first), in the deck's own Title and Content
        /// layout, with --title as its title and each line of --text a paragraph of its body.
        #[arg(
            long,
            value_name = "SLIDE",
            requires = "title",
            conflicts_with_all = ["bold", "italic", "underline", "style"]
        )]
        add_after: Option<u32>,
        /// In a deck: the title of the slide --add-after adds.
        #[arg(long, requires = "add_after")]
        title: Option<String>,
        /// Its new text: the paragraph is replaced, as a tracked deletion and insertion. In a deck, the
        /// shape's new text or the new slide's body, each line a paragraph.
        #[arg(
            long,
            required_unless_present_any = ["bold", "italic", "underline", "style", "add_after"],
            conflicts_with_all = ["bold", "italic", "underline", "style"]
        )]
        text: Option<String>,
        /// Turn bold on or off for its text, as a tracked formatting change.
        #[arg(long, value_name = "ON|OFF", value_parser = ["on", "off"])]
        bold: Option<String>,
        /// Turn italic on or off for its text, as a tracked formatting change.
        #[arg(long, value_name = "ON|OFF", value_parser = ["on", "off"])]
        italic: Option<String>,
        /// Turn underline on or off for its text, as a tracked formatting change.
        #[arg(long, value_name = "ON|OFF", value_parser = ["on", "off"])]
        underline: Option<String>,
        /// Give it one of the document's own paragraph styles, by the name Word shows, as a tracked
        /// formatting change. A style the document does not have is refused.
        #[arg(long, value_name = "NAME")]
        style: Option<String>,
        /// Why, written as a comment on the change; in a deck, in the slide's notes.
        #[arg(long, default_value = "")]
        why: String,
        /// Write into the file itself rather than a new version beside it.
        #[arg(long)]
        into_original: bool,
    },
    /// Ask an answer key's question several times and score each answer.
    ///
    /// Or every key of a set. The question is asked as the window asks with no kind chosen.
    #[command(after_help = KEY_HELP)]
    Eval {
        /// The project's name or id, already mapped; left out, the key's '## Project' names it.
        project: Option<String>,
        /// The answer key, a Markdown file (format below).
        #[arg(long, value_name = "FILE", required_unless_present = "set")]
        key: Option<PathBuf>,
        /// A set of tasks: a folder of answer keys (`*.key.md`), each naming its mapped
        /// project in a '## Project' section.
        ///
        /// Every task is run, with a summary for each and one for the set.
        #[arg(long, value_name = "FOLDER", conflicts_with_all = ["key", "project", "response"])]
        set: Option<PathBuf>,
        /// How many times to ask.
        #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u32).range(1..=50))]
        runs: u32,
        /// A folder to write each run's answer to, as `harness ask` prints it (run-1.txt and so on).
        #[arg(long, value_name = "FOLDER")]
        answers: Option<PathBuf>,
        /// Score this Word file against the key instead of asking: a response written
        /// elsewhere, or the one that was sent. Nothing is asked.
        #[arg(long, value_name = "FILE", requires = "key")]
        response: Option<PathBuf>,
        /// The roles asked again from the second run on, their saved replies passed over
        /// (default: planner,part-reader,checker); every other call is answered from the
        /// cache.
        #[arg(long, value_name = "ROLES", value_delimiter = ',', value_parser = parse_fresh_role)]
        fresh: Vec<String>,
        /// Whether each run follows up what its answer, or its reading's parts, found
        /// missing: `on` (the default) or `off`, to compare the answers without it.
        #[arg(long, value_name = "ON|OFF", default_value = "on", value_parser = ["on", "off"])]
        follow_up: String,
        /// Whether each run's plan names every lookup and code runs them at once: `on` (the
        /// default) or `off`, the model choosing them round by round, so a whole eval can
        /// be asked that way.
        #[arg(long, value_name = "ON|OFF", default_value = "on", value_parser = ["on", "off"])]
        at_once: String,
        /// Whether each delivered run is reviewed and may write one lesson for the project:
        /// `off` (the default) or `on`.
        ///
        /// To pair it, leave it off and give `--arm-b lessons=on`. On, a run reads the
        /// project's lessons too, never one in quarantine. An eval keeps to this whatever
        /// Write lessons is set to in the app's settings: off, its runs read and write no
        /// lesson.
        #[arg(long, value_name = "ON|OFF", default_value = "off", value_parser = ["on", "off"])]
        lessons: String,
        /// Whether the Wiki's index orients each run: `on` (the default), `off`, or `both`,
        /// which asks each task --runs times with it and as many without, in turn, and
        /// compares them: key lines stated, invented evidence (which must be none) and what
        /// each run cost, beside each other.
        ///
        /// `both` is `--pairs N --arm-b orientation=off` with N from --runs.
        #[arg(long, value_name = "ON|OFF|BOTH", default_value = "on", value_parser = ["on", "off", "both"])]
        orientation: String,
        /// Paired runs: each task asked N times on arm A, as the other options set it, and
        /// N times on arm B, alternately; each arm's mean and spread, and their difference
        /// read against the task's noise floor.
        #[arg(
            long,
            value_name = "N",
            requires = "arm_b",
            conflicts_with_all = ["runs", "response", "noise"],
            value_parser = clap::value_parser!(u32).range(1..=25)
        )]
        pairs: Option<u32>,
        /// Arm B of paired runs: the levers it sets apart from arm A, `lever=value,...`,
        /// such as `--arm-b follow-up=off` or `--arm-b orientation=off,rerank=off`.
        ///
        /// The levers, each on by default: orientation, summaries, meaning (search by
        /// meaning beside words), follow-up, after-parts (the investigation after a reading
        /// in parts), at-once (the plan's lookups run at once; off, chosen round by round),
        /// material (packet, the default, fit, all, rank or brief: what the writer is shown
        /// of what was found), route (off, shadow or act, the default), rerank, read-whole
        /// and pre-check (System One's uses); passes (one or two), how the project's
        /// documents are read into its graph: arm A reads it as it is set, and it is read
        /// again for arm B; and lessons, off by default.
        #[arg(long, value_name = "LEVER=VALUE,...", requires = "pairs", value_parser = eval::parse_levers)]
        arm_b: Option<eval::Levers>,
        /// The noise floor: each task asked twice on the same harness, and each measure's
        /// difference between the two runs kept as the task's floor, which paired runs of
        /// the task read until its key changes.
        #[arg(long, conflicts_with_all = ["runs", "response", "pairs"])]
        noise: bool,
        /// How arm A asks a question about a folder whose every passage fits one reading:
        /// `off`, searched and looked up as for any folder, or `thinking` or `quick`, written
        /// from all of it at once. Without the flag the app's default stands.
        ///
        /// `--direct off --pairs N --arm-b direct=quick` sets the two ways beside each other.
        #[arg(long, value_name = "MODE", value_parser = ["off", "thinking", "quick"])]
        direct: Option<String>,
        /// How arm A checks each fact: `full` or `quick`, as `harness ask --check` says.
        /// Without the flag the app's default stands.
        #[arg(long, value_name = "HOW", value_parser = ["full", "quick"])]
        check: Option<String>,
    },
    /// Show the saved model replies: how long each is kept, how many there are and their size.
    Cache {
        #[command(subcommand)]
        action: Option<CacheAction>,
    },
    /// System One first, on or off, and the labels you give its answers.
    ///
    /// `first` is the one setting for every project. The rest is the line your own labels draw
    /// over System One's answers on passages: whether it is learning from your decisions, how
    /// well it tells kept from set aside, what is below it, and the passages to label. Nothing
    /// acts on it at mapping.
    #[command(name = "system-one")]
    SystemOne {
        #[command(subcommand)]
        action: SystemOneAction,
    },
    /// Document types: your library, and each project's copies.
    ///
    /// Each has its fields, summary, template, how its sources show and its marking. Shows
    /// System One's suggestion of each document's type, and your correction, which outranks it.
    Types {
        #[command(subcommand)]
        action: TypesAction,
    },
    /// Look at, install, switch on and list add-ons.
    ///
    /// An add-on is looked at before it is installed, and exactly what was shown is installed.
    /// A source is a folder, a .zip archive with its SHA-256 (`<file or address>#sha256:<64
    /// hex>`), or a git URL with its commit (`git+https://…#<commit>`, not yet fetched).
    /// Nothing an add-on holds is run here.
    Addon {
        #[command(subcommand)]
        action: AddonAction,
    },
    /// Show what your Shared projects know in common.
    ///
    /// The graph across your projects: what each Shared project gives it, the people and
    /// organisations joined across projects and why, and the pairs left for you to decide.
    #[command(name = "person-graph")]
    PersonGraph {
        #[command(subcommand)]
        action: Option<PersonGraphAction>,
    },
}

#[derive(Debug, Subcommand)]
enum TypesAction {
    /// List the types in your library; with a project, the types it holds and each document's type.
    List {
        /// The project's name or id.
        project: Option<String>,
    },
    /// Make one of your own types in the library, or change the one of that name.
    ///
    /// Each project's copy then has an update to review.
    Add {
        #[arg(long)]
        name: String,
        /// How a file of this type is recognised, in a sentence: the suggestion reads it.
        #[arg(long)]
        recognise: String,
        /// A field, as name:kind or name:kind:required, where kind is text, number, date, flag,
        /// oneOf:a|b or entity:PERSON. Repeat for each field.
        #[arg(long = "field", value_name = "NAME:KIND[:required]")]
        fields: Vec<String>,
        /// The summary instructions used when the map is built.
        #[arg(long, default_value = "")]
        summary: String,
        /// Hold documents of this type as Private, whatever the project's level: a type only raises it.
        #[arg(long)]
        private: bool,
        /// A Word or PowerPoint template (.dotx or .potx) it is written in; copied in, never linked.
        #[arg(long, value_name = "FILE")]
        template: Option<PathBuf>,
        /// How a written document shows its sources.
        #[arg(long, value_parser = ["comments", "footnotes", "notes"], default_value = "comments")]
        sources: String,
        /// Where a written document says its level.
        #[arg(long, value_parser = ["none", "header", "footer"], default_value = "none")]
        marking: String,
    },
    /// Copy a type from your library into a project with its template, or take its library entry's
    /// update into the project's copy.
    Take {
        /// The project's name or id.
        project: String,
        /// The type's id, as `harness types list` gives it.
        id: String,
    },
    /// Ask System One for the type of each document not yet asked about, as a map does.
    Suggest {
        /// The project's name or id.
        project: String,
    },
    /// Set a document's type yourself, outranking System One's suggestion.
    ///
    /// With no type, take your choice back.
    Correct {
        /// The project's name or id.
        project: String,
        /// The document's path in the project, as the map lists it.
        document: String,
        /// The type's id, one the project holds.
        r#type: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum AddonAction {
    /// Read an add-on without running it.
    ///
    /// Says what it is, every host it can reach, its tools with their classes, its scripts and
    /// its files, and the SHA-256 of all of them that `install --approve` takes. An archive's
    /// SHA-256 is checked before it is unpacked; one that does not match is not read.
    Inspect {
        /// The source: a folder, `<archive.zip>#sha256:<64 hex>`, or `git+https://…#<commit>`.
        source: String,
    },
    /// Install an add-on as `inspect` showed it.
    ///
    /// Copies it into the data folder's extensions/: --approve takes the SHA-256 of its files
    /// that `inspect` printed, and --host each host it reaches. If the add-on has changed
    /// since, nothing is installed. An update is a new install, shown and approved again.
    Install {
        /// The source, as `inspect` was given it.
        source: String,
        /// The SHA-256 of its files, as `inspect` printed it.
        #[arg(long, value_name = "SHA-256")]
        approve: String,
        /// A host it may reach, as `inspect` named it; once for each.
        #[arg(long = "host", value_name = "HOST")]
        hosts: Vec<String>,
        /// A skill's description for the catalogue, at most 60 characters: needed where its own is
        /// longer, as `inspect` says, which offers one.
        #[arg(long, value_name = "TEXT")]
        short: Option<String>,
    },
    /// List the add-ons installed, each version its own.
    List,
    /// Switch an installed skill on in a project.
    ///
    /// The project's questions are then given its name and short description, and its body when
    /// one starts /<name>. Installing switches it on nowhere.
    On {
        /// The skill's name, as `list` shows it.
        name: String,
        /// The project, by name or id.
        #[arg(long)]
        project: String,
        /// The version, by its pin, where several are installed.
        #[arg(long)]
        pin: Option<String>,
    },
    /// Switch a skill off in a project.
    Off {
        /// The skill's name.
        name: String,
        /// The project, by name or id.
        #[arg(long)]
        project: String,
    },
    /// Compare an MCP server's tools with those you approved.
    ///
    /// Each tool as approved is on; one changed since, or never approved, is off, shown with
    /// the change as a diff and the hash that approves it. --approve records that change as
    /// approved.
    Review {
        /// The server's name, as `list` shows it.
        name: String,
        /// The version, by its pin, where several are installed.
        #[arg(long)]
        pin: Option<String>,
        /// A file holding the server's answer to `tools/list`, as JSON.
        #[arg(long, value_name = "FILE")]
        tools: PathBuf,
        /// The hash of a change, as `review` printed it, to approve; once for each.
        #[arg(long, value_name = "SHA-256")]
        approve: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
enum PersonGraphAction {
    /// Say two things in two Shared projects are the same: they are joined, whatever System One said.
    Same {
        /// The first thing's project, by name or id.
        project_a: String,
        /// Its key in that project, from `harness person-graph`, such as "PERSON:helen okafor".
        thing_a: String,
        /// The second thing's project, by name or id.
        project_b: String,
        /// Its key in that project.
        thing_b: String,
    },
    /// Say two things in two Shared projects are not the same.
    ///
    /// A join is undone, a listed pair is rejected, and the pair is never put forward again.
    /// Two that are one through other things are refused, naming them: part one of those joins
    /// first.
    Different {
        /// The first thing's project, by name or id.
        project_a: String,
        /// Its key in that project, from `harness person-graph`, such as "PERSON:helen okafor".
        thing_a: String,
        /// The second thing's project, by name or id.
        project_b: String,
        /// Its key in that project.
        thing_b: String,
    },
}

#[derive(Debug, Subcommand)]
enum AllowlistAction {
    /// Add an entry to the allowlist in FILE, making it if there is none, and sign it again.
    ///
    /// Only the app's own tools are added, never one that cannot be undone (class c), and a
    /// list changed since it was signed is not signed again.
    Add {
        /// The allowlist file (JSON).
        file: PathBuf,
        /// The tool, by name.
        #[arg(long)]
        tool: String,
        /// The host its calls reach, as their address names it (with its port when it is not the scheme's
        /// own): `local` for this computer.
        #[arg(long, default_value = cc_app::LOCAL_HOST)]
        host: String,
        /// Its arguments as a JSON object: each value fixed, or an open slot such as "{topic}" that the run
        /// fills with a string, a number or true-or-false.
        #[arg(long, value_name = "JSON", default_value = "{}", value_parser = parse_template)]
        args: serde_json::Value,
    },
    /// Show the allowlist in FILE: each entry, and whether its signature holds on this computer.
    Show {
        /// The allowlist file (JSON).
        file: PathBuf,
    },
}

/// An entry's arguments: a JSON object.
fn parse_template(text: &str) -> Result<serde_json::Value, String> {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(v) if v.is_object() => Ok(v),
        Ok(_) => {
            Err("the arguments must be a JSON object, such as {\"query\": \"{topic}\"}".into())
        }
        Err(e) => Err(format!("the arguments are not JSON: {e}")),
    }
}

#[derive(Debug, Subcommand)]
enum SystemOneAction {
    /// Show the line your labels draw.
    ///
    /// Whether the line your labels draw over System One's answers on passages is learning or
    /// calibrated: the line, how well it tells what you kept from what you set aside, and how
    /// many passages are below it. A map sets none aside: the reader skims every passage.
    Status {
        /// The project's name or id.
        project: String,
    },
    /// The passages to label next, each with its key.
    ///
    /// Those below the line first, then those System One scored lowest, whose labels draw the
    /// line.
    Review {
        /// The project's name or id.
        project: String,
        /// How many to list.
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Label a passage by its key: kept (it holds something worth the map) or set-aside (fine to skip).
    Label {
        /// The project's name or id.
        project: String,
        /// The passage's key, from `harness system-one review`.
        key: String,
        /// kept or set-aside.
        #[arg(value_parser = ["kept", "set-aside"])]
        label: String,
    },
    /// Show or set System One first, for every project.
    ///
    /// With no word, says whether each bounded decision goes to the decision model before the
    /// chat model; with on or off, set it. Off, no decision is asked of it and every use takes
    /// its slower path; nothing is lost.
    First {
        /// on or off; leave it out to see how it stands.
        #[arg(value_parser = ["on", "off"])]
        to: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum CacheAction {
    /// Remove every saved model reply, or with --project one project's.
    ///
    /// Those in its own file and those in the shared cache only it used.
    Clear {
        /// The project's name or id.
        #[arg(long, value_name = "PROJECT")]
        project: Option<String>,
    },
    /// Keep each saved reply this many days, 1 to 365 (60 unless set).
    Life { days: u32 },
}

/// The roles `harness eval` asks again by default: those it evaluates.
const FRESH_ROLES: [&str; 3] = ["planner", "part-reader", "checker"];

fn parse_fresh_role(key: &str) -> Result<String, String> {
    let key = key.trim();
    if key == cc_models::SYSTEM_ONE_ROLE || Role::from_key(key).is_some() {
        Ok(key.to_string())
    } else {
        let keys: Vec<&str> = Role::ALL.iter().map(|r| r.key()).collect();
        Err(format!(
            "no role is called `{key}`; the roles are {}, and {}",
            keys.join(", "),
            cc_models::SYSTEM_ONE_ROLE
        ))
    }
}

/// A role key in the person's words.
fn role_words(key: &str) -> String {
    Role::from_key(key).map_or_else(|| "System One".to_string(), |r| r.words().to_string())
}

/// The shape of a slide `harness revise --shape` names: its title, its body, or a shape by its id.
fn deck_shape(value: &str) -> std::result::Result<cc_office::ShapeTarget, String> {
    match value {
        "title" => Ok(cc_office::ShapeTarget::Title),
        "body" => Ok(cc_office::ShapeTarget::Body),
        id => id
            .parse()
            .map(cc_office::ShapeTarget::Id)
            .map_err(|_| "give title, body, or a shape's id, a number".to_string()),
    }
}

/// Adds to a line about a file changed the projects whose work graph keeps the change, and any that
/// could not, with why.
fn kept_words(s: &mut String, kept_in: &[String], not_kept: &[String]) {
    if !kept_in.is_empty() {
        s.push_str(&format!(
            " Kept in the work graph of {}, so `harness why` can say why it changed.",
            kept_in.join(", ")
        ));
    }
    for n in not_kept {
        s.push_str(&format!(" Not kept in the work graph of {n}"));
        if !s.ends_with('.') {
            s.push('.');
        }
    }
}

/// Says how many model calls the command asked of a host and answered from the cache, and why each
/// went to its host by step (S394), and, once, why the cache could not be read when it could not
/// (S153). With `trace`, then each model call the command made, in order (S398).
fn said_cache(app: &App, trace: bool, say: &mut dyn FnMut(Line)) {
    let counts = app.cache().counts();
    if counts.asked + counts.answered > 0 {
        let misses = app.cache().misses();
        let why = cc_models::miss_words(&misses);
        let words = match why.is_empty() {
            true => counts.words(),
            false => format!("{}. {why}", counts.words()),
        };
        say(Line::CacheCalls {
            asked: counts.asked,
            answered: counts.answered,
            words,
            misses,
        });
    }
    if let Some(words) = app.cache().take_problem() {
        say(Line::CacheProblem { words });
    }
    if trace {
        for call in app.cache().trace() {
            say(Line::Traced { call });
        }
    }
}

const KEY_HELP: &str = "The answer key is Markdown, as samples/demo-folder.key.md is: a '## Question' section whose first \
paragraph is the question; an '## Expected answer' section, whose names (two or more capitalised words) are looked \
for in each answer; and a '## Supporting quotes' table of rows '| sentence | file | verbatim quote |'. Rows that \
share a sentence number are alternatives: the sentence, the headline score, is covered when any one of its rows is. \
A row is covered when a citation in the answer is in that file and overlaps the quote there; the quote is found \
as extraction finds one (exactly, then ignoring spacing, case and curly quotes). A row whose file the project did not \
read, or whose quote its text does not hold, cannot be scored, and is said.\n\n\
Each run is also scored four other ways. By meaning: System One is asked of each of the expected answer's numbered \
lines whether some claim makes it, in substance if not in the same words; a line is made at 0.3 and stated at 0.7 \
(it needs a System One decision model). Figures: each figure a claim states is looked for in the \
passages it cites, then anywhere in the folder; one found nowhere was invented or computed. Traps: an optional \
'## Trap phrases' table of rows '| trap | phrase |' or '| trap | phrase | page |'; a trap is hit when a claim says \
one of its phrases, case ignored, and, when the row names a page, cites that page.\n\n\
A document key adds a '## Requirements' table of rows '| n | requirement | file | quote | limit |': each \
requirement in the buyer's documents, in their words, the quote that places it in the buyer's file, and any limit \
the buyer set ('300 words'). A key may have requirements instead of supporting quotes. A requirement scores when \
a supported claim answers it (System One finds the claim answers it, at 0.3); beneath that score, it is said whether \
any claim answers it (fully at 0.7), whether a cited claim does, and whether it is within its word limit. With \
--response <file.docx>, nothing is asked: that Word file is scored, its anchored claims cited and supported while \
their anchors stand, its other paragraphs cited by nothing, and its key lines judged over its supported claims; \
and it is reopened in the core, as below.\n\n\
A document key may give its runs a task in a '## Task' section, a line 'kind: <kind>' and the file it needs, beside \
the key unless its path is whole: 'kind: draft-section' with 'file: <response.docx>' fills the response document's \
empty slots from the project, as harness fill does; 'kind: revise-clause' with 'file: <file.docx>' and \
'paragraph: <n>' (counting from 1, as harness revise counts) asks the question and writes its answer's supported \
claims in place of that paragraph as Causal Companion's tracked change, their sources in its comment; 'kind: deck', \
with 'template: <file.potx>' or none, asks it and builds a deck of those claims, each anchored. Without one, or with \
'kind: answer', the question is answered. The task's file is read, and checked to fit the task, before anything is \
asked. Each run's file is written to the --answers folder as run-<n>.docx or run-<n>.pptx, when one is given, and \
reopened in the core and read whole, as Word or as PowerPoint, to see that it opens cleanly: a damaged part is \
named, and an anchor no longer standing is said. Word and PowerPoint themselves are never opened.\n\n\
A key item counts only when a supported claim carries it: one that cites a source, and that the support check ran \
over and did not mark as not stated by its sources. A run whose support check did not run (no model for the \
checker role, or the check failed) credits nothing, and says so. A row whose file no folder of the project holds, or whose read file does not \
hold its quote, is refused when the key is loaded, naming each such row; a row whose file the folder holds but the \
project could not read is said and not scored. Each run also counts the claims left unsupported and the evidence \
invented (figures found nowhere, sources cited that the run was never shown), and what it spent: model calls, \
tokens, those answered from the saved replies, time, and the models and hosts each role went to.\n\n\
A key may name its mapped project in a '## Project' section, whose first line is the project's name or id. With \
--set <folder>, every '*.key.md' in the folder is a task, each naming its project so; the folder's name is the set's. \
The results are kept as JSON in the data folder's eval-log folder, <date>-<set or key>.json, whose place is said; \
never in a repository.\n\n\
Paired runs and the noise floor (S093). --noise asks each task twice on the same harness and keeps each measure's \
difference between the two runs as the task's noise floor, in eval-log/noise/<the key's folder>-<a short hash of \
its path>/<task>.json, so that a key asked alone and in its set share one floor, until the key's file changes; a \
run that gave no answer, or whose support check did not run, keeps none. --pairs N --arm-b follow-up=off asks each \
task N times on arm A, as the other options set it, and N times on arm B, alternately, and gives each arm's mean \
and spread, and the difference of the means, marked within or beyond the task's floor, or saying that no floor is \
stored or that the key has changed since; and says when the floor was measured on other models or another arm. \
In paired and noise runs every run asks the roles under test \
again, the first too, so that no run is a replay of an earlier one. Beside the measures, each pair compares what \
a run cost, model calls and tokens; and an arm that invented any evidence is said to have, as it must invent none.\n\n\
Orientation, measured (S054). --orientation both asks each task --runs times with the Wiki's index orienting it \
and as many without, in turn, as --pairs with --arm-b orientation=off does; --orientation off asks every run \
without it. Every run says the orientation it had: what it was made of (the project's index, and each \
project drawn on), its size and whether it was cut to fit, or why it had none.\n\n\
The levers arm B can set (S097), each on by default, as the person's questions run: orientation (the Wiki's index \
orients the run), summaries (the project's, folders' and documents' summaries a question starts from), meaning \
(search by meaning beside words), follow-up (what an answer names missing looked for), after-parts (after a \
reading in parts, what its readers did not find looked for), at-once (the plan names every lookup and code runs \
them at once; off, the model chooses them round by round), material (what the writer is shown of what was \
found: all, rank or brief), route (System One asked the task's kind: off, or \
shadow, the default), rerank (System One's reordering of search), read-whole (System One's choice of documents to \
read whole) and pre-check (System One's check of each fact before the checker's). One more acts when the project \
is mapped, not when a question is asked: passes (one combined pass, or two: each part asked for its things, then \
for the links between them). Arm A asks the project as it is set (harness project passes); with --arm-b passes=two \
or passes=one, arm A's runs are asked first, the project's documents are then read the other way for arm B's, and \
read as set again at the end, the setting never changed. Each reading says what it will ask and its progress; a \
call made before is answered from the saved replies, and one that was not kept (a reply cut at its cap, a cleared \
or expired cache, another host or model) is asked again, so the eval says when the reading put back is a new one. \
Another is off by default: \
lessons (a review after each delivered run, which may write one lesson citing the run's steps, and each run reading \
the project's lessons that are out of quarantine; a lesson learned with a project document, a web page or a tool's \
output in view is kept in quarantine and read by no run; --lessons on sets it for arm A, --arm-b lessons=on pairs \
it). Chapters, seed skills and native tool calls are refused, each saying what it \
waits on.\n\n\
Private keys stay out of repositories (S094). A key marks itself in a line above its first section: 'public: true' \
for a public sample, with nothing private in it, as samples/demo-folder.key.md is. A key, or a set's key, not marked \
public is refused when it lies inside a git repository, where it could be committed, before anything is asked; so \
is a folder for --answers inside one, unless every key is public; and the results are never kept inside one. A key \
marked 'private: true', or a project kept Private, keeps the log to its scores: the numbers, the set's name, each \
task by its number in the set, the models and hosts, and how each run ended in one word; no question, quote, file, \
name, claim or figure, and none of a failed run's message, which may quote what a host or model said.";

#[derive(Debug, Subcommand)]
enum HostAction {
    /// Add a model host (Ollama, SGLang or vLLM) by its address or its name on your network, and
    /// measure each chat model on it.
    Add {
        /// The host's address, such as localhost:11434, or its name and port on your
        /// network or tailnet, such as gpu-box:11434 (found through the Tailscale app on
        /// this computer).
        ///
        /// An address with no http:// or https:// is plain HTTP; the name is kept, never
        /// the address it finds.
        url: String,
        /// Add a plain-HTTP host the app cannot place on your private network.
        #[arg(long)]
        accept_plain_http: bool,
        /// Trust it with Private projects: only a trusted host reads them (one on this computer is
        /// trusted when added).
        #[arg(long)]
        trust_private: bool,
        /// With --trust-private, for a host reached over plain HTTP through the app's own
        /// Tailscale connection: yes, trust it that way.
        ///
        /// The library that makes that connection is a preview whose encryption has not
        /// been independently checked.
        #[arg(long)]
        accept_preview: bool,
        /// Read the server's API key from standard input, for an SGLang or vLLM server started
        /// with one. Paste it when asked, or pipe it in; never give it as an argument.
        #[arg(long)]
        api_key_stdin: bool,
    },
    /// List the hosts, their models and what each measured.
    List,
    /// Show what each host is doing now: answering or not, requests running and waiting, models held.
    Status,
    /// Check each role's model on its host, never from the cache.
    ///
    /// The decision model, its fallback and Locate are each asked on made-up text (a choice, a
    /// yes or no, a score, and Locate over accented and non-Latin text), and each chat role's
    /// model asked for one short generation. Says each model's identity, the interface asked
    /// and whether its key was accepted; nothing is timed. Roles are routed as a new project's
    /// are. Exits 1 when a model fails a check.
    Check,
    /// Stop every request a host runs, where its server can (SGLang); say how many were running.
    StopAll {
        /// The host's id, as `harness host list` shows it.
        host: String,
    },
    /// Measure each chat model on a host again, as adding it did.
    ///
    /// For a model whose measurement failed (the host was busy, say), or after the host
    /// changed.
    Measure {
        /// The host's id, as `harness host list` shows it.
        id: String,
    },
    /// Pull a model onto an Ollama host.
    ///
    /// Without --yes, says its size and licence and pulls nothing; with it, pulls, then
    /// measures the host's models again.
    Pull {
        /// The host's id, as `harness host list` shows it.
        id: String,
        /// The model, as Ollama names it: `qwen3:8b`.
        model: String,
        /// Agree to the pull, having seen its size and licence.
        #[arg(long)]
        yes: bool,
    },
    /// Pin a role to a model on a host: that role always goes there while the host is allowed.
    ///
    /// Roles: planner (plans and answers), part-reader, extractor, summariser, checker, drafter
    /// (writes drafts and edits: with no pin of its own it goes where the planner is pinned);
    /// and System One's: decision, decision-fallback and locate, each only to a decision model
    /// the app lists.
    Pin {
        /// The role: planner, part-reader, extractor, summariser, checker, drafter, decision,
        /// decision-fallback or locate.
        #[arg(value_parser = parse_pin_role)]
        role: PinRole,
        /// The host's id, as `harness host list` shows it.
        id: String,
        /// The model on that host, as `harness host list` shows it.
        model: String,
    },
    /// Set how hard a model on an SGLang or vLLM host thinks before it answers.
    ///
    /// Low, medium (the default there), high, xhigh, or model (the model's own default).
    Effort {
        /// The host's id, as `harness host list` shows it.
        id: String,
        /// The model on that host.
        model: String,
        /// low, medium, high, xhigh or model.
        #[arg(value_parser = parse_effort)]
        effort: Effort,
    },
    /// Unpin a role, so it is routed by what each model measured again.
    Unpin {
        /// The role: planner, part-reader, extractor, summariser, checker, drafter, decision,
        /// decision-fallback or locate.
        #[arg(value_parser = parse_pin_role)]
        role: PinRole,
    },
    /// Set a host's API key from standard input (paste it when asked, or pipe it in), or with
    /// --clear remove it.
    Key {
        /// The host's id, as `harness host list` shows it.
        id: String,
        /// Remove the key.
        #[arg(long)]
        clear: bool,
    },
    /// Trust a host with Private projects, or with --off stop trusting it.
    ///
    /// A host reached over plain HTTP through the app's own Tailscale connection is trusted
    /// only with --accept-preview, asked once.
    Trust {
        /// The host's id, as `harness host list` shows it.
        id: String,
        /// Stop trusting it.
        #[arg(long)]
        off: bool,
        /// For a host reached over plain HTTP through the app's own Tailscale connection:
        /// yes, trust it that way.
        ///
        /// The library that makes that connection is a preview whose encryption has not
        /// been independently checked, so what a Private project sends may not be protected
        /// on the way.
        #[arg(long, conflicts_with = "off")]
        accept_preview: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ModelAction {
    /// List the in-app models on offer: what each is for, its size and licence, and whether it is here.
    List,
    /// Download an in-app model through the gateway, checked against its fingerprints.
    Get {
        /// The model's id, as `harness model list` shows it.
        id: String,
        /// Your yes to the download (its size is shown first).
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
enum TailnetAction {
    /// Show the app's own Tailscale connection.
    ///
    /// Off, signing in, on with its name and address, or unreachable. A joined connection is
    /// started to see.
    Status,
    /// Join your tailnet: prints a link and its QR code to open on a device already signed in
    /// to Tailscale, and waits until you have.
    ///
    /// The app never asks for your password.
    Join {
        /// Read a Tailscale auth key from standard input and join with it, with no link.
        ///
        /// The key is used once and never kept. Paste it when asked, or pipe it in; never
        /// give it as an argument.
        #[arg(long)]
        auth_key_stdin: bool,
    },
    /// Leave the tailnet: stop the app's own connection and delete its keys.
    Leave,
}

#[derive(Debug, Subcommand)]
enum ProjectAction {
    /// Make a project over a folder: Shared, unless marked Private.
    New {
        /// The project's name.
        name: String,
        /// The folder it maps.
        #[arg(long, value_name = "PATH")]
        folder: PathBuf,
        /// Make it Private: only this computer and the hosts you trust with Private read it, and
        /// nothing it saves or learns leaves its own file.
        #[arg(long)]
        private: bool,
    },
    /// Change a project's folders.
    ///
    /// Add one, remove one, or make one its Working Folder, where its Working Document lives.
    /// The first folder added is the Working Folder.
    Folder {
        /// The project's name or id.
        project: String,
        /// add, remove or working.
        #[arg(value_parser = parse_folder_change)]
        change: FolderChange,
        /// The folder.
        path: PathBuf,
        /// Add it although another project reads it, rather than drawing on that project: its
        /// documents are then mapped in both.
        #[arg(long)]
        keep: bool,
        /// With working: yes, the Working Document outside the new Working Folder stops being it.
        #[arg(long)]
        yes: bool,
    },
    /// Save a web address into a project's Working Folder.
    ///
    /// Fetched once, as an agreed download, and then mapped and cited like any file (or with
    /// --again, fetched again and replaced).
    Web {
        /// The project's name or id.
        project: String,
        /// The http or https address.
        url: String,
        /// Fetch a page saved before again, replacing its file.
        #[arg(long)]
        again: bool,
    },
    /// Rename a project; a name another project has is refused.
    Rename {
        /// The project's name or id.
        project: String,
        /// Its new name.
        name: String,
    },
    /// Show or set a project's Working Document, the Word file in its Working Folder that the
    /// person writes.
    ///
    /// Choose an existing one (with --backup or --no-backup, after the warning), copy one in
    /// from elsewhere (--copy), create one (--new, blank or --from a Word file), or clear it
    /// (--none).
    Document {
        /// The project's name or id.
        project: String,
        /// An existing Word file to make the Working Document.
        file: Option<PathBuf>,
        /// Make a backup copy in Backups beside it first, checked byte for byte.
        #[arg(long, conflicts_with = "no_backup")]
        backup: bool,
        /// Go on without a backup: you have one.
        #[arg(long)]
        no_backup: bool,
        /// Copy a file from outside the Working Folder into it, and make the copy the Working Document.
        #[arg(long, requires = "file")]
        copy: bool,
        /// Create a new Working Document in the Working Folder, under this name.
        #[arg(long, value_name = "NAME", conflicts_with = "file")]
        new: Option<String>,
        /// With --new: a copy of this Word file, rather than a blank document.
        #[arg(long, value_name = "FILE", requires = "new")]
        from: Option<PathBuf>,
        /// Clear the Working Document; the file is left as it is.
        #[arg(long, conflicts_with_all = ["file", "new"])]
        none: bool,
    },
    /// Draw on another of your projects.
    ///
    /// Its documents read as they stand, never mapped again (or with --off, stop). Drawing a
    /// Shared project on a Private one asks for --yes first.
    DrawOn {
        /// The project that draws on the other, by name or id.
        project: String,
        /// The project it draws on, by name or id.
        other: String,
        /// Stop drawing on it; past answers keep their citations.
        #[arg(long)]
        off: bool,
        /// Yes: draw on a Private project although this one is not.
        #[arg(long)]
        yes: bool,
    },
    /// Delete a project: its file, key and the saved replies only it used, at once.
    ///
    /// Says first which projects draw on it, and deletes only with --yes.
    Delete {
        /// The project's name or id.
        project: String,
        /// Yes, delete it.
        #[arg(long)]
        yes: bool,
    },
    /// Export a project to take with you.
    ///
    /// Its file encrypted again under a passphrase, read as one line of standard input, in a
    /// new folder inside the one named, with a manifest of its hash. It holds no key of this
    /// computer's; the project and its folders stay as they are.
    Export {
        /// The project's name or id.
        project: String,
        /// The folder the export's own folder is made in; not one a project reads.
        #[arg(long, value_name = "FOLDER")]
        to: PathBuf,
    },
    /// Mark a project Shared (the default) or Private, saying first what changes.
    Sharing {
        /// The project's name or id.
        project: String,
        /// shared or private.
        #[arg(value_parser = parse_sharing)]
        sharing: Sharing,
    },
    /// List the modules the app carries, and which are switched on for a project.
    Modules {
        /// The project's name or id.
        project: String,
    },
    /// List the kinds of link a project has gained from its own folder, with where each stands.
    ///
    /// Provisional, waiting for your yes, confirmed, turned down or taken back.
    Categories {
        /// The project's name or id.
        project: String,
    },
    /// Say where a project's reading stands.
    ///
    /// How much is skimmed and read, what waits, what was put off and why, and whether a
    /// decision model serves it. Counts only, never a document's words.
    Reading {
        /// The project's name or id.
        project: String,
    },
    /// List the links the decision model classified in a project.
    ///
    /// The claims kept as proposals and why each is not a link of the map, then those that
    /// became links.
    Proposals {
        /// The project's name or id.
        project: String,
    },
    /// Decide one of a project's own categories.
    ///
    /// Confirm it, turn down one that waits, or take back one in use, which puts every link it
    /// changed back as it was.
    Category {
        /// The project's name or id.
        project: String,
        /// The category's name, as `harness project categories` lists it.
        name: String,
        /// confirm, reject or take-back.
        #[arg(value_parser = ["confirm", "reject", "take-back"])]
        decision: String,
    },
    /// Switch a module on for a project (or off, with --off); the next map reads its documents again
    /// with the module's kinds of thing and link.
    Module {
        /// The project's name or id.
        project: String,
        /// The module's name, as `harness project modules` lists it.
        name: String,
        /// Switch it off instead.
        #[arg(long)]
        off: bool,
    },
    /// Switch how a project's documents are read into its graph.
    ///
    /// In one combined pass (the default), or in two, each part asked for its things and then
    /// for the links between them. The next map reads its documents again. `harness eval
    /// --pairs N --arm-b passes=two` compares the two.
    Passes {
        /// The project's name or id.
        project: String,
        /// one or two.
        #[arg(value_parser = ["one", "two"])]
        passes: String,
    },
}

/// What `harness project folder` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FolderChange {
    Add,
    Remove,
    Working,
}

fn parse_folder_change(key: &str) -> Result<FolderChange, String> {
    match key {
        "add" => Ok(FolderChange::Add),
        "remove" => Ok(FolderChange::Remove),
        "working" => Ok(FolderChange::Working),
        _ => Err(format!(
            "a folder change is add, remove or working, not `{key}`"
        )),
    }
}

/// A role by its key, for `harness host pin` and `unpin`.
fn parse_sharing(key: &str) -> Result<Sharing, String> {
    Sharing::from_key(key).ok_or_else(|| format!("a project is shared or private, not `{key}`"))
}

/// Said beside the model the drafter goes to with the planner and answerer's pin (S341).
const DRAFTS_WITH_PLANNER: &str = "writes your drafts too, as the model pinned to plan and answer";

/// A role `harness host pin` and `unpin` take (S420): a chat model's, or one of System One's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(untagged)]
enum PinRole {
    Chat(Role),
    Decision(cc_models::DecisionRole),
}

impl PinRole {
    fn words(self) -> &'static str {
        match self {
            PinRole::Chat(r) => r.words(),
            PinRole::Decision(d) => d.words(),
        }
    }
}

/// A role to pin by its key: a chat model's first, then System One's (S420).
fn parse_pin_role(key: &str) -> Result<PinRole, String> {
    if let Some(r) = Role::from_key(key) {
        return Ok(PinRole::Chat(r));
    }
    if let Some(d) = cc_models::DecisionRole::from_key(key) {
        return Ok(PinRole::Decision(d));
    }
    let keys: Vec<&str> = Role::ALL
        .iter()
        .map(|r| r.key())
        .chain(cc_models::DecisionRole::ALL.iter().map(|d| d.key()))
        .collect();
    Err(format!(
        "no role is called `{key}`; the roles are {}",
        keys.join(", ")
    ))
}

/// A thinking effort by its key, for `harness host effort`.
fn parse_effort(key: &str) -> Result<Effort, String> {
    Effort::from_key(key).ok_or_else(|| {
        let keys: Vec<&str> = Effort::ALL.iter().map(|e| e.key()).collect();
        format!(
            "no thinking effort is called `{key}`; the levels are {}",
            keys.join(", ")
        )
    })
}

/// What a run takes from outside: the keychain, and where the data lives when no folder is named.
pub struct Env<'a> {
    pub keychain: &'a dyn Keychain,
    /// The computer's hardware key, where it has one: it wraps the data key in the keychain (S106). None
    /// in a test, and in a person's run until a system one is built.
    pub hardware: Option<&'a dyn cc_keychain::HardwareKey>,
    pub default_data_dir: Option<PathBuf>,
    /// Reads a secret the person pastes or pipes in (a host's API key): one line of standard input.
    pub read_secret: &'a dyn Fn() -> std::io::Result<String>,
    /// Each mapped file read in the parser worker, this program started again in the sandbox (S042): a
    /// person's run ([`run_for_person`]); a test's program is no worker, so its files are read in process.
    pub parse_in_worker: bool,
    /// A tailnet library in place of this build's own (S130): none in the command's own run; a
    /// test's is a stand-in.
    pub tailnet: Option<TailnetEnv>,
    /// Whether a map reads every document in depth, as before arc F1 (ADR 0153): off in a person's
    /// run, where `harness eval` turns it on per arm; the command's tests were written for it.
    pub deep_map: bool,
}

/// A tailnet library given to the command, how often a join looks whether the person has signed in,
/// and how long it waits for that.
pub struct TailnetEnv {
    pub library: std::sync::Arc<dyn cc_app::TailnetLibrary>,
    pub look_every: std::time::Duration,
    pub give_up_after: std::time::Duration,
}

/// How often `harness tailnet join` looks whether the person has signed in, and how long it waits.
const SIGN_IN_LOOK: std::time::Duration = std::time::Duration::from_secs(3);
const SIGN_IN_WAIT: std::time::Duration = std::time::Duration::from_secs(300);

/// The app's own data folder, as the app finds it.
pub fn default_data_dir() -> Option<PathBuf> {
    dirs::data_dir().map(|d| d.join(APP_ID))
}

/// Why a command could not do what was asked. Each has its catalogue entry.
#[derive(Debug, thiserror::Error)]
pub enum HarnessError {
    #[error("this computer has no folder for the app's data")]
    NoDataFolder,
    #[error("there is no data in {0}")]
    NoData(PathBuf),
    #[error("no project is called {0}")]
    NoSuchProject(String),
    #[error("more than one project is called {name}")]
    AmbiguousProject { name: String, ids: Vec<String> },
    #[error("could not start the work: {0}")]
    Runtime(String),
    #[error("the key could not be read from standard input: {0}")]
    SecretNotRead(String),
    #[error("nobody signed the app in to the tailnet in time")]
    NotSignedIn,
    #[error("nobody signed the app in to the tailnet again in time")]
    NotSignedInAgain,
    #[error("nothing named to draft from")]
    NothingToDraft,
    #[error("the answer key {path} could not be read: {why}")]
    KeyUnread { path: PathBuf, why: String },
    #[error("the answer key {path} has no {what}")]
    KeyFormat { path: PathBuf, what: &'static str },
    #[error("the answer key {0} names no project")]
    NoProjectForKey(PathBuf),
    #[error("the set {path} could not be read: {why}")]
    SetUnread { path: PathBuf, why: String },
    #[error("the set {0} holds no answer keys")]
    EmptySet(PathBuf),
    #[error("{path} has key rows nothing in the project's folders holds: {}", rows.join("; "))]
    KeyRowsUnheld {
        path: PathBuf,
        set: bool,
        rows: Vec<String>,
    },
    #[error("{path} is inside the repository {repo} and is not marked public")]
    KeyInRepository {
        path: PathBuf,
        repo: PathBuf,
        /// A set's keys not marked public, by file name; none for one key.
        keys: Option<Vec<String>>,
    },
    #[error("the folder for answers {path} is inside the repository {repo}")]
    AnswersInRepository { path: PathBuf, repo: PathBuf },
    #[error("the template {path} could not be read: {why}")]
    TemplateUnread { path: PathBuf, why: String },
    #[error("the response {path} could not be read as a Word file: {why}")]
    ResponseUnread { path: PathBuf, why: String },
    #[error("the list of tools {path} could not be read: {why}")]
    ToolListUnread { path: PathBuf, why: String },
    #[error("{path} could not be written: {why}")]
    NotWritten { path: PathBuf, why: String },
    /// A key's task names a file that cannot be used for it (S095).
    #[error("the task's file {path} could not be used: {why}")]
    TaskFileUnread { path: PathBuf, why: String },
    #[error("arm B is the same as arm A ({0})")]
    ArmUnchanged(String),
    /// `--orientation both` pairs the runs itself, so it takes no other pairing (S054).
    #[error("--orientation both cannot be given with {0}")]
    OrientationBothWith(&'static str),
    /// A paired eval could not read the project as one of its arms reads it, or, with no arm, as it is
    /// set again once an arm had read it otherwise (S046).
    #[error("{project} could not be read in {passes} passes: {why}")]
    ArmNotRead {
        project: String,
        arm: Option<String>,
        passes: &'static str,
        why: String,
    },
    /// Some of a project's documents are read the other way than it is set, asked by an eval that
    /// scores it as it is set (S046): switched and not yet mapped again, or left so by an eval.
    #[error("{documents} of {project}'s documents are not read in {set} passes, as it is set")]
    ReadOtherwise {
        project: String,
        set: &'static str,
        documents: usize,
    },
    /// Arm B's `passes` names the way the project is read already, and it sets nothing else apart
    /// (S046).
    #[error("arm B reads {project} in {passes} passes, as arm A does")]
    ArmReadsAlike {
        project: String,
        passes: &'static str,
    },
    #[error("the export's passphrase could not be read from standard input: {0}")]
    PassphraseNotRead(String),
    #[error("the recovery code could not be read from standard input: {0}")]
    CodeNotRead(String),
    #[error("this computer can already unlock the data in {0}")]
    RecoveryNotNeeded(PathBuf),
    #[error("the recovery file's keys do not open the data in {0}")]
    RecoveryOtherData(PathBuf),
    /// The keychain's key works and is other data's: a recovery would replace it, so it asks first.
    #[error("recovering the data in {0} would replace the key this computer holds to other data")]
    RecoveryReplacesKey(PathBuf),
    #[error(transparent)]
    Recovery(#[from] cc_keychain::recovery::RecoveryError),
    #[error(transparent)]
    Keychain(#[from] KeychainError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Graph(#[from] cc_graph::GraphError),
    #[error(transparent)]
    App(#[from] AppError),
}

impl Catalogued for HarnessError {
    fn entry(&self) -> Entry {
        match self {
            HarnessError::NoDataFolder => Entry::new(
                "harness/no-data-folder",
                "This computer has no folder for the app's data.",
                "Name one with --data-dir.",
            ),
            HarnessError::NoData(path) => Entry::new(
                "harness/no-data",
                format!(
                    "There is no Causal Companion data in {} yet.",
                    path.display()
                ),
                "Open the app once to set it up, or name another folder with --data-dir.",
            ),
            HarnessError::NoSuchProject(name) => Entry::new(
                "harness/no-such-project",
                format!("There is no project called {name}."),
                "See the projects with `harness projects`.",
            ),
            HarnessError::AmbiguousProject { name, ids } => Entry::new(
                "harness/ambiguous-project",
                format!("More than one project is called {name}."),
                format!("Name it by its id instead: {}.", ids.join(", ")),
            ),
            HarnessError::KeyUnread { path, why } => Entry::new(
                "harness/key-unread",
                format!(
                    "The answer key {} could not be read ({why}).",
                    path.display()
                ),
                "Check the path, then try again.",
            ),
            HarnessError::KeyFormat { path, what } => Entry::new(
                "harness/key-format",
                format!("The answer key {} has no {what}.", path.display()),
                "See `harness eval --help` for the key's format.",
            ),
            HarnessError::NoProjectForKey(path) => Entry::new(
                "harness/key-no-project",
                format!("The answer key {} names no project.", path.display()),
                "Name the project before --key, or add a '## Project' section to the key naming it.",
            ),
            HarnessError::SetUnread { path, why } => Entry::new(
                "harness/set-unread",
                format!("The set {} could not be read ({why}).", path.display()),
                "Check the folder's path, then try again.",
            ),
            HarnessError::EmptySet(path) => Entry::new(
                "harness/set-empty",
                format!("The set {} holds no answer keys.", path.display()),
                "Put each task's key in the folder, in a file whose name ends .key.md.",
            ),
            HarnessError::KeyRowsUnheld { path, set, rows } => Entry::new(
                "harness/key-rows-unheld",
                format!(
                    "{} {} {} {} that nothing in the project's folders holds: {}.",
                    if *set {
                        "The keys of the set"
                    } else {
                        "The answer key"
                    },
                    path.display(),
                    if *set { "have" } else { "has" },
                    if rows.len() == 1 { "a row" } else { "rows" },
                    rows.join("; ")
                ),
                "Correct each row's file or quote to one the folder holds, then run the eval again.",
            ),
            HarnessError::KeyInRepository { path, repo, keys } => Entry::new(
                "harness/key-in-repository",
                match keys {
                    None => format!(
                        "The answer key {} is inside the repository {}, where it could be committed, and is not marked public.",
                        path.display(),
                        repo.display()
                    ),
                    Some(keys) => format!(
                        "The set {} is inside the repository {}, where it could be committed, and {} {} not marked public.",
                        path.display(),
                        repo.display(),
                        if keys.len() == 1 {
                            format!("its key {}", keys[0])
                        } else {
                            format!("its keys {}", and_list(keys))
                        },
                        if keys.len() == 1 { "is" } else { "are" }
                    ),
                },
                "Keep a private key outside every repository. A public sample, with nothing private in it, carries the line `public: true` above its first section.",
            ),
            HarnessError::AnswersInRepository { path, repo } => Entry::new(
                "harness/answers-in-repository",
                format!(
                    "The folder for answers {} is inside the repository {}, where the answers could be committed.",
                    path.display(),
                    repo.display()
                ),
                "Name a folder outside every repository for --answers; only a public sample's answers are written inside one.",
            ),
            HarnessError::NothingToDraft => Entry::new(
                "harness/nothing-to-draft",
                "Say what to draft from.",
                "Add --last-answer to draft the project's last answer.",
            ),
            HarnessError::TemplateUnread { path, why } => Entry::new(
                "harness/template-unread",
                format!("The template {} could not be read ({why}).", path.display()),
                "Check the path, or leave --template out to use the plain style.",
            ),
            HarnessError::ResponseUnread { path, why } => Entry::new(
                "harness/response-unread",
                format!(
                    "The response {} could not be read as a Word file ({why}).",
                    path.display()
                ),
                "Check the path names a .docx file, saved by Word or by the app.",
            ),
            HarnessError::ToolListUnread { path, why } => Entry::new(
                "harness/tool-list-unread",
                format!(
                    "The list of tools {} could not be read ({why}).",
                    path.display()
                ),
                "Give a file holding the server's answer to tools/list, as JSON.",
            ),
            HarnessError::NotWritten { path, why } => Entry::new(
                "harness/not-written",
                format!("{} could not be written ({why}).", path.display()),
                "Check the folder exists and you can write to it, then try again.",
            ),
            HarnessError::TaskFileUnread { path, why } => Entry::new(
                "harness/task-file-unread",
                format!(
                    "The key's task cannot use {} ({why}), so nothing was asked.",
                    path.display()
                ),
                "Check the key's '## Task' section names its file beside the key, or by its whole path, and that it is the Word or PowerPoint file the task needs.",
            ),
            HarnessError::ArmUnchanged(arm) => Entry::new(
                "harness/arm-unchanged",
                format!(
                    "Arm B sets nothing apart from arm A ({arm}), so there is nothing to pair."
                ),
                "Set a lever to another value with --arm-b, such as --arm-b follow-up=off; to measure how much the same harness varies, use --noise.",
            ),
            HarnessError::OrientationBothWith(option) => Entry::new(
                "harness/orientation-both",
                format!(
                    "--orientation both pairs each task's runs with the Wiki's index against as many without it, so it cannot be given with {option}."
                ),
                "Give --orientation both with --runs for how many runs each arm gets, or pair other levers with --pairs and --arm-b, where --arm-b orientation=off pairs the orientation too.",
            ),
            HarnessError::ArmNotRead {
                project,
                arm,
                passes,
                why,
            } => Entry::new(
                "harness/arm-not-read",
                match arm {
                    Some(arm) => format!(
                        "{project} could not be read in {} for arm {arm} ({why}), so arm {arm} was not asked.",
                        passes_words(passes)
                    ),
                    None => format!(
                        "{project} could not be read in {} again, as it is set ({why}), so documents of it are still read as arm B read them.",
                        passes_words(passes)
                    ),
                },
                match arm {
                    Some(_) => format!(
                        "Check the model hosts with harness host list, then run the eval again. The eval changed no setting of {project}."
                    ),
                    None => format!(
                        "Check the model hosts with harness host list, then read it as it is set with harness map {project}. The eval changed no setting of {project}."
                    ),
                },
            ),
            HarnessError::ReadOtherwise {
                project,
                set,
                documents,
            } => Entry::new(
                "harness/read-otherwise",
                format!(
                    "{project} is set to {}, and {} of it {} still read the other way, so its answers would be scored as a reading it does not hold.",
                    passes_words(set),
                    plural(*documents, "document", "documents"),
                    if *documents == 1 { "is" } else { "are" }
                ),
                format!(
                    "Read it as it is set with harness map {project}, then run the eval again."
                ),
            ),
            HarnessError::ArmReadsAlike { project, passes } => Entry::new(
                "harness/arm-reads-alike",
                format!(
                    "{project} is read in {} already, so arm B, which sets nothing else apart, would be arm A again.",
                    passes_words(passes)
                ),
                format!(
                    "Pair it with the other reading, --arm-b passes={}, or set another lever apart as well.",
                    if *passes == "two" { "one" } else { "two" }
                ),
            ),
            HarnessError::Runtime(why) => Entry::new(
                "harness/runtime",
                format!("The command could not start its work ({why})."),
                "Try again; if it keeps happening, restart the computer.",
            ),
            HarnessError::NotSignedIn => Entry::new(
                "harness/tailnet-not-signed-in",
                "Nobody signed the app in to the tailnet within five minutes, so it has not joined and nothing was kept.",
                "Run `harness tailnet join` again and open the link on a device already signed in to Tailscale.",
            ),
            HarnessError::NotSignedInAgain => Entry::new(
                "harness/tailnet-not-signed-in-again",
                "Nobody signed the app in to the tailnet again within five minutes. It is still joined: its keys are kept.",
                "Run `harness tailnet join` again and open the link on a device already signed in to Tailscale, or `harness tailnet leave` to delete its keys.",
            ),
            HarnessError::SecretNotRead(why) => Entry::new(
                "harness/secret-not-read",
                format!("The key could not be read from standard input ({why})."),
                "Paste the key when asked, or pipe it in: `harness host key <id> < key-file`.",
            ),
            HarnessError::PassphraseNotRead(why) => Entry::new(
                "harness/passphrase-not-read",
                format!("The export's passphrase could not be read from standard input ({why})."),
                "Type it when asked, or pipe it in: `harness project export <project> --to <folder> < passphrase-file`.",
            ),
            HarnessError::CodeNotRead(why) => Entry::new(
                "harness/code-not-read",
                format!("The recovery code could not be read from standard input ({why})."),
                "Type the code when asked, or pipe it in: `harness recover < code-file`.",
            ),
            HarnessError::RecoveryNotNeeded(_) => Entry::new(
                "harness/recovery-not-needed",
                "This computer can already unlock your data, so there is nothing to recover.",
                "Carry on; keep your recovery code for a new computer.",
            ),
            HarnessError::RecoveryOtherData(_) => Entry::new(
                "harness/recovery-other-data",
                "That code opens the recovery file, but the keys in it do not open your data: the recovery file is another data folder's, or your data is damaged.",
                "Copy the whole data folder again from your old computer or its backup, then try again.",
            ),
            HarnessError::RecoveryReplacesKey(_) => Entry::new(
                "harness/recovery-replaces-key",
                "This computer's keychain already holds a key, and it opens other data, not this data folder. A recovery replaces it: the data it opens, in the app or in another data folder, could then be opened only with that data's own recovery code. Nothing was changed.",
                "If nothing on this computer needs that key, or you have that data's recovery code, run `harness recover --yes`.",
            ),
            HarnessError::Recovery(e) => e.entry(),
            HarnessError::Keychain(e) => e.entry(),
            HarnessError::Store(e) => e.entry(),
            HarnessError::Graph(e) => e.entry(),
            // The command's own way to say yes to plain HTTP.
            HarnessError::App(AppError::Models(e @ ModelsError::PlainHttpRisk { .. })) => {
                let entry = e.entry();
                Entry::new(
                    entry.problem,
                    entry.message,
                    "Add it only if it is on a network you trust, such as Tailscale or your own LAN: run the command again with --accept-plain-http.",
                )
            }
            // The command's own way to say yes to the warning about the app's own Tailscale
            // connection (S132), asked before a host reached through it is trusted with Private projects.
            HarnessError::App(AppError::Models(e @ ModelsError::PreviewConnectionRisk { .. })) => {
                let entry = e.entry();
                Entry::new(
                    entry.problem,
                    entry.message,
                    "Say yes only if you accept that for your Private projects: run the command again with --accept-preview. A host behind HTTPS, or one reached through the Tailscale app on this computer, is not asked about.",
                )
            }
            HarnessError::App(AppError::Models(e @ ModelsError::PrivateWaitsForYes { .. })) => {
                let entry = e.entry();
                let ModelsError::PrivateWaitsForYes { id, .. } = e else {
                    return entry;
                };
                Entry::new(
                    entry.problem,
                    entry.message,
                    format!(
                        "If you accept that for your Private projects, run `harness host trust {id} --accept-preview`; or start the Tailscale app on this computer, or use a host behind HTTPS."
                    ),
                )
            }
            // The command's own way to trust a host with Private projects.
            HarnessError::App(AppError::Models(e @ ModelsError::NoTrustedHost { .. })) => {
                let entry = e.entry();
                Entry::new(
                    entry.problem,
                    entry.message,
                    "Trust a host you control with them: run `harness host trust <id>` (ids are in `harness host list`), or add one with `harness host add <address> --trust-private`.",
                )
            }
            HarnessError::App(e) => e.entry(),
        }
    }
}

/// A tool an add-on offers, with its class and when it asks (S074).
#[derive(Debug, Serialize)]
struct AddonToolLine {
    name: String,
    description: String,
    /// `b` or `c`: never below (b).
    class: &'static str,
    asks: &'static str,
    /// The hash its definition is pinned by at install, where its side file gives its input schema
    /// (S076).
    hash: Option<String>,
    /// A skill's script: off until it can run in the add-on sandbox (S077).
    script: bool,
}

/// One line of output. Plain text for people, or one JSON object with its `kind` for scripts.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Line {
    /// An entry added to an allowlist, or found there already (S069).
    AllowlistAdded {
        file: String,
        tool: String,
        host: String,
        args: String,
        /// The class it was added as, its tool's: `a` or `b`.
        class: &'static str,
        new: bool,
        entries: usize,
    },
    /// One entry of an allowlist, with its open slots (S069).
    AllowlistEntry {
        tool: String,
        host: String,
        args: String,
        slots: Vec<String>,
    },
    /// An allowlist shown, or a run started on one: its entries, and whether its signature holds (S069).
    Allowlist {
        file: String,
        entries: usize,
        holds: bool,
        /// A run with nobody present starts on it.
        running: bool,
    },
    Version {
        name: &'static str,
        version: &'static str,
    },
    Project {
        id: String,
        name: String,
        private: bool,
    },
    NoProjects,
    /// An add-on read without running it (S074): everything it holds, shown before it is installed.
    Addon {
        name: String,
        /// What it is: `mcp-server` or `skill`.
        addon: cc_app::addons::AddonKind,
        version: Option<String>,
        source: String,
        description: String,
        hosts: Vec<String>,
        tools: Vec<AddonToolLine>,
        scripts: Vec<String>,
        files: Vec<String>,
        bytes: u64,
        /// The SHA-256 of all its files: what `harness addon install --approve` takes.
        content: String,
        not_used: Vec<String>,
        /// A skill's description for the catalogue, where its own fits (S077).
        catalogue: Option<String>,
        /// Where a skill's description is too long for the catalogue, the short one offered (S077).
        offered: Option<String>,
        /// What a skill gives that is never honoured here: `allowed-tools`, each !`cmd` (S077).
        not_honoured: Vec<String>,
        /// The command that installs exactly this.
        install: String,
    },
    /// An add-on installed by copy (S074).
    AddonInstalled {
        name: String,
        version: Option<String>,
        pin: String,
        folder: String,
        files: usize,
    },
    /// One installed add-on (S074).
    AddonListed {
        name: String,
        addon: cc_app::addons::AddonKind,
        version: Option<String>,
        pin: String,
        folder: String,
        hosts: Vec<String>,
        tools: usize,
    },
    NoAddons,
    /// The skills on in a project after one was switched (S077).
    SkillsOn {
        project: String,
        skills: Vec<String>,
    },
    /// What `harness check-skill` found in a skill's folder (S077).
    SkillChecked {
        dir: String,
        name: Option<String>,
        problems: Vec<String>,
        honoured: Vec<String>,
        catalogue: Option<String>,
        offered: Option<String>,
        not_honoured: Vec<String>,
        not_used: Vec<String>,
        scripts: Vec<String>,
        references: Vec<String>,
        files: usize,
        /// The SHA-256 of its file set.
        content: Option<String>,
    },
    /// One tool an installed MCP server lists, compared with the definition approved (S076).
    AddonToolReviewed {
        addon: String,
        tool: String,
        state: cc_app::addons::AddonToolState,
        /// Whether it may be offered: only a tool listed as approved.
        on: bool,
        /// The hash of its definition as listed now (for a tool no longer listed, as approved).
        hash: Option<String>,
        /// The change: `- <pointer>: <JSON>` as approved, `+ <pointer>: <JSON>` as listed now.
        diff: Vec<String>,
        /// The command that approves this change, for a tool that is off.
        approve: Option<String>,
    },
    /// A change to a tool approved, its new hash recorded (S076).
    AddonToolApproved {
        addon: String,
        hash: String,
    },
    /// The data restored with a recovery code, and the new code that replaces it, said this once (S107).
    Recovered {
        code: String,
        /// What protects the data key on this computer now, in words.
        protection: &'static str,
    },
    /// A project another draws on (S157).
    Source {
        id: String,
        name: String,
        private: bool,
        documents: usize,
        gone: bool,
        words: String,
    },
    /// One of a project's folders (S160).
    Folder {
        path: String,
        working: bool,
        problem: Option<String>,
        words: String,
    },
    /// A project's Working Document (S162), or none; and the backup made, when one was.
    WorkingDocument {
        project: String,
        file: Option<String>,
        backup: Option<String>,
        problem: Option<String>,
    },
    /// A web page saved into the Working Folder (S169).
    WebPage {
        url: String,
        file: String,
        saved: String,
    },
    /// A project renamed.
    Renamed {
        from: String,
        to: String,
    },
    /// A project's folders changed.
    FolderChanged {
        project: String,
        path: String,
        change: &'static str,
    },
    /// A folder mapping passed over, its documents kept.
    FolderUnread {
        folder: String,
        why: String,
    },
    /// A project now draws on another, or no longer does.
    DrawingOn {
        project: String,
        other: String,
        on: bool,
    },
    /// What must be confirmed first, with how to confirm it.
    Confirm {
        words: String,
    },
    /// A project deleted.
    ProjectDeleted {
        name: String,
    },
    /// A project exported under a passphrase (S108): its folder, its file's hash, and what opens it.
    ProjectExported {
        name: String,
        folder: String,
        sha256: String,
        bytes: u64,
        words: String,
    },
    /// A project marked Shared or Private (S156): what changed, then that it was saved, and how many
    /// saved replies moved with it (S153).
    SharingChanged {
        name: String,
        sharing: Sharing,
        words: String,
        changed: bool,
        moved: u64,
        copied: u64,
    },
    /// How many model calls a command asked of a host and answered from the cache (S153), and each
    /// call asked of a host with its step and why (S394).
    CacheCalls {
        asked: u64,
        answered: u64,
        words: String,
        misses: Vec<cc_models::MissNote>,
    },
    /// The cache could not be read, said once.
    CacheProblem {
        words: String,
    },
    /// One model call the command made, with `--trace` (S398).
    Traced {
        call: cc_models::Traced,
    },
    /// Where one step of an ask spent its time, with `--trace` (S449): counts and a fixed reason.
    Span {
        span: cc_app::StepSpan,
    },
    /// The level `harness host check` routes roles at (S400).
    ChecksAt {
        level: String,
    },
    /// One role's model as `harness host check` found it (S400).
    RoleChecked {
        check: cc_app::check::RoleCheck,
    },
    /// The roles `harness eval` asks again from its second run.
    EvalFresh {
        roles: Vec<String>,
        words: String,
    },
    /// The saved model replies: how long each is kept, how many there are and their size.
    CacheStatus {
        life_days: u32,
        replies: u64,
        bytes: u64,
        words: String,
    },
    /// Saved replies removed: all of them, or one project's.
    CacheCleared {
        project: Option<String>,
        removed: u64,
    },
    /// How long each saved reply is now kept.
    CacheLifeSet {
        days: u32,
    },
    Inspect {
        name: String,
        id: String,
        file: String,
        migrations: i64,
        edges: i64,
        nodes: i64,
        dated: i64,
        unlinked: i64,
        groups: i64,
        largest_group: i64,
        edge_kinds: Vec<(String, i64)>,
        node_kinds: Vec<(String, i64)>,
    },
    /// A host answered as Ollama.
    HostFound {
        address: String,
        version: String,
        models: usize,
    },
    Measuring {
        model: String,
    },
    /// A host, added or listed.
    Host {
        id: String,
        address: String,
        transport: Transport,
        trusted_for_private: bool,
        /// Trusted, and Private projects wait for the person's yes to the warning about the app's
        /// own Tailscale connection, through which it is reached just now (S132).
        private_waits: bool,
        api_key: bool,
        version: Option<String>,
        problem: Option<String>,
    },
    /// A host's trust with Private projects, changed.
    Trust {
        id: String,
        trusted_for_private: bool,
    },
    ApiKey {
        id: String,
        set: bool,
    },
    Pinned {
        role: PinRole,
        host: String,
        model: String,
    },
    Unpinned {
        role: PinRole,
        was_pinned: bool,
    },
    EffortSet {
        host: String,
        model: String,
        effort: Effort,
    },
    Model {
        host: String,
        name: String,
        model_kind: ModelKind,
        abilities: Option<Abilities>,
        fits: Vec<Role>,
        pinned: Vec<Role>,
        /// The drafter goes here with the planner and answerer's pin, having none of its own (S341).
        drafts_with_planner: bool,
        effort: Option<Effort>,
        notes: Vec<String>,
        /// A decision model's lines: what it is to the app, its revision, what its host serves (S360).
        decision: Vec<String>,
        problem: Option<String>,
    },
    /// A host with no chat model: said, not failed.
    NoChatModel {
        host: String,
        system_one: bool,
    },
    NoHosts,
    ProjectMade {
        id: String,
        name: String,
        folder: String,
        private: bool,
    },
    /// The app's own tailnet connection (S130): its state, and while signing in its link and code.
    Tailnet {
        #[serde(flatten)]
        report: cc_app::TailnetReport,
    },
    /// The tailnet left, the connection's keys deleted.
    TailnetLeft,
    /// A host's state now (S141).
    HostState {
        id: String,
        address: String,
        state: cc_models::HostState,
    },
    StoppedAll {
        host: String,
        /// Running just before, where that was read (S172).
        running: Option<u32>,
    },
    /// A module's folder the validator accepts (S116).
    ModuleChecked {
        id: String,
        version: String,
        tier: &'static str,
        title: String,
    },
    /// One problem the validator found in a module's folder, naming its field (S116).
    ModuleProblem {
        field: String,
        words: String,
    },
    /// The count of problems that refuse a module's folder (S116).
    ModuleRefused {
        dir: String,
        problems: usize,
    },
    /// An angle file the validator accepts (S121).
    AngleChecked {
        file: String,
        id: String,
        handle: String,
        over: String,
    },
    /// A document type's folder the validator accepts (S121).
    DocumentTypeChecked {
        dir: String,
        name: String,
        fields: usize,
        template: Option<String>,
    },
    /// One problem a validator found, naming its field (S121).
    CheckProblem {
        field: String,
        words: String,
    },
    /// The count of problems that refuse what was checked: an angle, a document type or a model host
    /// (S121).
    CheckRefused {
        what: &'static str,
        path: String,
        problems: usize,
    },
    /// What the add-host check found at an address, with nothing saved (S121).
    HostChecked {
        address: String,
        version: String,
        models: usize,
    },
    /// One model a checked host holds (S121).
    HostModel {
        name: String,
        size: u64,
        digest: String,
        loaded: bool,
    },
    /// A checked host already in the pool (S121): one host, one entry.
    HostInPool {
        address: String,
        id: String,
    },
    /// A document type in the library, or one a project holds (S120).
    DocumentType {
        id: String,
        name: String,
        module: Option<String>,
        held: bool,
        update: bool,
        recognise: String,
        fields: Vec<String>,
        summary: String,
        level: Option<String>,
        sources: &'static str,
        marking: &'static str,
        template: Option<String>,
    },
    /// A type made or changed in the library, and why its template was not kept, if it was refused.
    DocumentTypeAdded {
        id: String,
        name: String,
        template_refused: Option<String>,
    },
    DocumentTypeTaken {
        project: String,
        id: String,
        name: String,
    },
    /// One document's type: System One's suggestion, the person's choice, and the type it has.
    TypeOfDocument {
        document: String,
        suggested: Option<String>,
        chosen: Option<String>,
        type_id: Option<String>,
        too_long: bool,
    },
    TypesSuggested {
        project: String,
        asked: usize,
        too_long: usize,
        cannot: Option<String>,
    },
    TypeCorrected {
        project: String,
        document: String,
        type_id: Option<String>,
    },
    /// A module the app carries, and whether a project has it on (S139).
    ModuleListed {
        name: String,
        title: String,
        about: String,
        kinds: Vec<String>,
        on: bool,
    },
    ModuleSet {
        project: String,
        name: String,
        on: bool,
    },
    /// One of a project's own categories of link, and where it stands (S365).
    CategoryListed {
        name: String,
        state: &'static str,
        parent: String,
        family: &'static str,
        definition: String,
        from: Vec<String>,
        to: Vec<String>,
        other_names: Vec<String>,
        waits: Option<String>,
        links: usize,
        example: Option<String>,
    },
    /// A link the decision model classified: a link of the map, or a claim kept apart from it (S366).
    ProposalListed {
        from: String,
        link: String,
        category: Option<String>,
        to: String,
        stance: &'static str,
        speaker: &'static str,
        written: bool,
        why: String,
        quote: Option<String>,
        path: String,
        /// The figures the policy read, for scripts; the text says them in words (S376).
        figures: serde_json::Value,
    },
    /// A project has no link classified by decision.
    NoProposals {
        project: String,
    },
    /// A project has no category of its own.
    NoCategories {
        project: String,
    },
    /// A category confirmed, turned down or taken back, in words.
    CategoryDecided {
        words: String,
    },
    /// What the map's step that classifies links by decision did (S366).
    Focus {
        words: String,
    },
    /// What the map's step that finds things by code and the decision model did (S405).
    Found {
        words: String,
    },
    /// What the map's step that finds causes by the decision model did (S426).
    Causes {
        words: String,
    },
    /// What the map's step that says who, when and where did (S427).
    Who {
        words: String,
    },
    /// How far the folders' passages have come (S410): indexed, skimmed, looked at, put off.
    Backlog {
        words: String,
    },
    /// What the map's step that finds the folder's own categories did (S365).
    Categories {
        words: String,
    },
    /// How a project's documents are read into its graph, as just set, or as it already was (S046).
    PassesSet {
        project: String,
        passes: &'static str,
        changed: bool,
    },
    /// A map of a project switched to two passes says so (S046).
    TwoPasses {
        project: String,
    },
    /// What Map again took away before mapping from scratch (S486).
    MapCleared {
        things: usize,
        links: usize,
        pages: usize,
    },
    Mapping {
        project: String,
        folder: String,
    },
    MapProgress {
        done: usize,
        total: usize,
        path: String,
    },
    /// A file read in part or not read, and why.
    FileNote {
        path: String,
        read: &'static str,
        problem: &'static str,
        why: String,
    },
    MissingFile {
        path: String,
    },
    Mapped {
        files_seen: usize,
        parsed: usize,
        unchanged: usize,
        chunks: usize,
        read_in_part: usize,
        unreadable: usize,
        missing: usize,
    },
    /// Extraction did not run: no chat model can act as the extractor.
    ExtractionSkipped,
    ExtractEstimate {
        documents: usize,
        calls: usize,
        characters: usize,
        input_tokens: usize,
        host: String,
        model: String,
        /// About how long it will take at the hosts' measured speed (S046).
        minutes: Option<u32>,
    },
    ExtractPart {
        path: String,
        done: usize,
        total: usize,
    },
    /// A model call of a map, answered (S326): for scripts only, so a slow host is told from a long
    /// reply. Plain output says nothing of it.
    MapCall {
        host: String,
        tokens_in: u32,
        tokens_out: u32,
        first_ms: Option<u64>,
        total_ms: u64,
        cached: bool,
    },
    Extracted {
        parts_done: usize,
        parts_skipped: usize,
        /// Parts mapped by code and the decision model, asked of no chat model (S406).
        parts_by_code: usize,
        /// Parts that answered empty and were asked again in halves, and those still empty (S046).
        parts_split: usize,
        parts_empty: usize,
        /// Parts whose answer outgrew its reply cap, asked again in halves (S046).
        parts_cut: usize,
        /// What earlier readings wrote that the current ones replaced, taken back (S137).
        retracted: (usize, usize, usize),
        nodes: i64,
        edges: i64,
        merged: usize,
        drops: std::collections::BTreeMap<String, usize>,
    },
    ExtractFailure {
        path: String,
        why: String,
    },
    Embedding {
        done: usize,
        total: usize,
    },
    Summaries {
        words: String,
    },
    /// The project's chapters and their digests after a map (S052).
    Chapters {
        words: String,
    },
    /// The project's living wiki, after a map or on demand (S053).
    Wiki {
        words: String,
    },
    Gate {
        words: String,
    },
    /// The same people and organisations across Shared projects, after a map (S048): said when any
    /// were judged or wait.
    PersonWide {
        words: String,
    },
    /// What one Shared project gives the person-wide graph (S048).
    PersonWideFeed {
        project: String,
        things: usize,
        links: usize,
        quotes: usize,
    },
    /// No project feeds the person-wide graph yet.
    PersonWideEmpty,
    /// Two things in two projects joined as the same, each with its project and its key there.
    PersonWideJoined {
        a: String,
        project_a: String,
        thing_a: String,
        b: String,
        project_b: String,
        thing_b: String,
        reason: String,
    },
    /// Two things that may be the same, left for the person; the probability in thousandths.
    PersonWideUnsure {
        words: String,
        project_a: String,
        thing_a: String,
        project_b: String,
        thing_b: String,
        probability: u16,
    },
    /// Pairs System One was fairly sure are different: kept, not listed, and not asked again.
    PersonWideDifferent {
        pairs: usize,
    },
    /// What the person decided of a pair: joined, or kept apart.
    PersonWideDecided {
        same: bool,
        words: String,
    },
    /// Where a project's reading stands (S369), in counts and in sentences.
    ReadingState {
        project: String,
        /// Documents read, in whole or in part, and those that could not be read.
        documents: usize,
        unreadable: usize,
        /// Each count below is in passages (S446); a passage is one of read, put off, failed and
        /// waiting, and may be embedded and skimmed besides.
        passages: usize,
        embedded: usize,
        skimmed: usize,
        read: usize,
        put_off: usize,
        failed: usize,
        waiting: usize,
        links_written: usize,
        links_held: usize,
        /// serving, away, off or none.
        decision: &'static str,
        /// On the fast map (S484): the documents with a card, and those read in depth.
        #[serde(skip_serializing_if = "Option::is_none")]
        carded: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        deep: Option<usize>,
        lines: Vec<String>,
    },
    /// How long a map took (S369).
    MapTook {
        seconds: u64,
        words: String,
    },
    /// The settings and models a map worked with (S401), as an answer says them too.
    RanWith {
        settings: cc_app::Effective,
    },
    /// The one coarse setting (S369): whether each bounded decision goes to the decision model first.
    SystemOneFirst {
        on: bool,
        words: String,
    },
    /// The line the person's labels draw over the skim's worth answers (S021). Nothing acts on it at
    /// mapping since the labelled gate was removed (S381).
    SystemOne {
        model: String,
        /// learning or calibrated.
        state: &'static str,
        kept: usize,
        set_aside: usize,
        /// In thousandths.
        line: Option<u16>,
        separation: Option<u16>,
        below: Option<usize>,
        answered: usize,
        /// Below the line and not the sample: what a line acting on them would set aside.
        would_set_aside: usize,
        sampled: usize,
        words: String,
    },
    SystemOneNotRun {
        project: String,
    },
    /// A passage to label (S021).
    ToLabel {
        key: String,
        path: String,
        chunk: String,
        /// In thousandths.
        yes: u16,
        /// Below the line and not the sample (see [`Line::SystemOne`]).
        would_set_aside: bool,
        text: String,
    },
    NothingToLabel,
    Labelled {
        key: String,
        label: &'static str,
    },
    SummaryFailed {
        path: String,
        why: String,
    },
    Embedded {
        embedded: usize,
        already: usize,
    },
    EmbeddingWaits {
        id: String,
    },
    ModelOffer {
        id: String,
        name: String,
        purpose: String,
        size: u64,
        licence: String,
        licence_limits: Option<String>,
        here: bool,
    },
    ModelProgress {
        file: String,
        done: u64,
        size: u64,
    },
    ModelReady {
        name: String,
        fetched: u64,
    },
    /// The model host stopped answering, so extraction stopped there.
    ExtractStopped {
        words: String,
    },
    /// What documents left out of the evidence took from the graph, and any it could not (S174).
    LeftOutOfGraph {
        words: String,
    },
    /// Unchanged files read again by a newer reader, and those it could not read (S149).
    /// How many of the files mapped are pages the person wrote in the Wiki's folder (S344).
    OwnPages {
        words: String,
    },
    /// What a fast map did, or how long its steps took (arc F1).
    FastPrep {
        words: String,
    },
    ReadAgain {
        words: String,
    },
    /// Why a map's files were read outside the sandbox, when they were (S042).
    ReadUnconfined {
        words: String,
    },
    /// An eval asked with the follow-up off (S035).
    FollowUpOff,
    /// What the review after an answer came to, with lesson writing on (S099): in a word (`kept`,
    /// `quarantined` for a lesson kept in quarantine (S100), `none`, `waiting`, `refused`, `stopped` or
    /// `failed`), which a private eval's log keeps, and in a sentence.
    Reviewed {
        state: &'static str,
        words: String,
    },
    /// A run's chat-model calls, one by one, and the run's whole time (S237).
    Timing {
        seconds: f64,
        calls: Vec<cc_app::timing::CallTiming>,
    },
    /// What a model is, before it is pulled (S015).
    PullOffer {
        model: String,
        size: String,
        licence: Option<String>,
        limits: Option<String>,
        host: String,
    },
    /// How far a pull has gone.
    Pulling {
        model: String,
        percent: u64,
    },
    /// A Word file revised as a tracked change, and where it was written (S087), with the projects whose
    /// work graph keeps the change (S029).
    Revised {
        paragraph: u32,
        /// Whether its formatting was changed, rather than its text replaced.
        formatted: bool,
        /// The other authors whose tracked changes hold text a formatting change left as it was.
        held_by: Vec<String>,
        to: String,
        kept_in: Vec<String>,
        not_kept: Vec<String>,
    },
    /// A deck updated, and where it was written (S088), with the projects whose work graph keeps the
    /// change (S029).
    DeckRevised {
        /// The slides added and the slides whose text was replaced, as the new file numbers them.
        added: Vec<usize>,
        changed: Vec<usize>,
        to: String,
        kept_in: Vec<String>,
        not_kept: Vec<String>,
    },
    /// What undoing a change the agent made to a file came to (S070).
    Undone {
        restored: bool,
        words: String,
    },
    /// How many changes to a file its project's work graph records (S029).
    Why {
        file: String,
        changes: usize,
    },
    /// One recorded change to the file: the action, by its node, and why.
    WhyChange {
        number: usize,
        node: String,
        words: String,
        reason: String,
    },
    /// A node the change cites: the approval it ran under, a step that led to it, or the decision a step
    /// came from.
    WhyCited {
        how: &'static str,
        node: String,
        words: String,
        /// Why it came about; left out for an approval, whose words say what was allowed.
        reason: Option<String>,
    },
    /// The walk back from a change stopped at its cap before the run's first step.
    WhyCut {
        cap: usize,
    },
    /// The turn a question made in the project's chat, and the turn it follows (S028).
    ChatTurn {
        turn: u32,
        after: Option<u32>,
    },
    /// One turn of a project's chat, as `harness chat` lists it.
    ChatListed {
        turn: u32,
        after: Option<u32>,
        question: String,
    },
    CodexWritten {
        source_pages: usize,
        extraction_pages: usize,
    },
    /// Joining the same events after extraction: `ran` or `skipped`, its words, and its counts.
    Joining {
        state: &'static str,
        words: String,
        judged: usize,
        linked: usize,
        unsure: usize,
    },
    Asking {
        project: String,
        question: String,
    },
    /// A research run's page in the project's Wiki (S082): what it searched, the pages it read and
    /// did not read with why, and what its answer took.
    ResearchPage {
        path: String,
        body: String,
    },
    /// A research run that gave no answer and whose page could not be written, with why (S082).
    ResearchPageNotKept {
        words: String,
    },
    /// What a chat turn's question taught the person's profile (S104): each thing remembered, and why
    /// something heard was not kept.
    Remembered {
        remembered: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        not_kept: Option<String>,
    },
    /// One frame of the run's step list; `model` names the model its role routed to.
    Frame {
        frame: Frame,
        model: Option<String>,
    },
    Answer {
        answer: AnswerReport,
    },
    EvalStart {
        /// The set the key is a task of, with its place there (S092).
        set: Option<String>,
        task: usize,
        tasks: usize,
        project: String,
        key: String,
        question: String,
        rows: usize,
        scoreable: usize,
        not_scoreable: Vec<String>,
        /// A document key's requirements, and those whose quote is not where the key says (S095).
        requirements: usize,
        requirements_unplaced: Vec<String>,
        /// What each run makes: an answer, or a document (S095).
        makes: eval::Task,
    },
    EvalAsking {
        run: u32,
        of: u32,
        /// The arm of a paired eval the run is asked on (S093).
        #[serde(skip_serializing_if = "Option::is_none")]
        arm: Option<String>,
    },
    /// An eval over a project read in two passes, which its arms ask as it is read (S046).
    EvalTwoPasses {
        project: String,
    },
    /// A paired eval is about to read the project as this arm reads it, before the arm's runs; or, with
    /// no arm, as it is set again (S046): what the reading asks if no call of it was made before.
    EvalReading {
        #[serde(skip_serializing_if = "Option::is_none")]
        arm: Option<String>,
        passes: &'static str,
        documents: usize,
        calls: usize,
        characters: usize,
        input_tokens: usize,
        host: String,
        model: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        minutes: Option<u32>,
    },
    /// The reading [`Line::EvalReading`] began is made (S046).
    EvalRead {
        #[serde(skip_serializing_if = "Option::is_none")]
        arm: Option<String>,
        passes: &'static str,
        /// The parts read, and those that could not be.
        parts: usize,
        failed: usize,
        /// The model calls the reading asked of a host, and those answered from the saved replies.
        asked: u64,
        answered: u64,
    },
    /// An eval that ended early could not read the project as it is set again (S046): the error's
    /// words, said beside the error the eval ended on.
    EvalNotPutBack {
        message: String,
        next_step: String,
    },
    EvalRun {
        run: u32,
        of: u32,
        /// The arm of a paired eval the run was asked on, `A` or `B` (S093).
        #[serde(skip_serializing_if = "Option::is_none")]
        arm: Option<String>,
        /// The meaning check (S135), or why it did not run.
        meaning: Result<eval::Meaning, String>,
        /// The requirement check (S095), or why it did not run; none for a key without requirements.
        requirements: Option<Result<eval::Requirements, String>>,
        figures: eval::FigureCheck,
        /// The support check fact by fact, when it ran (S038).
        support: Option<cc_app::SupportReport>,
        /// The support check ran over the answer's claims; when it did not, no claim was supported and
        /// nothing was credited (S092).
        support_checked: bool,
        traps_hit: Vec<String>,
        traps: usize,
        covered: usize,
        scoreable: usize,
        sentences_covered: usize,
        sentences: usize,
        rows: Vec<EvalRow>,
        claims: usize,
        verified: bool,
        left_out: usize,
        warnings: usize,
        seconds: u64,
        /// The wait to the answer's first word, in seconds (S452); none where no answer came.
        #[serde(skip_serializing_if = "Option::is_none")]
        first_word: Option<f64>,
        /// The chat model's calls that answered, and the tokens they were sent by the host's own
        /// count (S458): in all, and in those that wrote the answer. None where a host gave no count.
        chat_calls: usize,
        chat_in: Option<u64>,
        write_in: Option<u64>,
        names_found: Vec<String>,
        names_missing: Vec<String>,
        /// How the run ended, in a sentence. A failed run's holds the failure's own words, which may
        /// quote a host's reply or the model's, so a private eval's log leaves it out for `ending` (S094).
        outcome: String,
        /// How the run ended, in one word: `delivered`, `over_budget`, `stopped`, `failed` or
        /// `needs_approval`.
        ending: cc_core::Ending,
        delivered: bool,
        /// Claims left unsupported: left out by the verifier, withdrawn when checked against their
        /// sources, or marked as not stated by them (S092).
        unsupported: usize,
        withdrawn: usize,
        not_stated: usize,
        /// Claims the check left open (S456): not stated, and not counted as unsupported.
        open: usize,
        /// Evidence the answer invented, which must be none (S092).
        invented: eval::Invented,
        /// What the run spent on its own model calls (S092).
        spent: cc_core::Meter,
        /// Every model call of the run and its checks: asked of a host, or answered from the saved replies.
        all_calls: CallCounts,
        /// The models and hosts each role went to.
        models: Vec<eval::Route>,
        /// A document task's file, and the file's own check (S095); none for an answer.
        #[serde(skip_serializing_if = "Option::is_none")]
        document: Option<DocumentRun>,
        /// The orientation the run had, or why it had none (S054).
        oriented: cc_core::Oriented,
    },
    EvalSummary {
        /// The task's key, and its project (S092).
        key: String,
        project: String,
        /// The arm of a paired eval the runs were asked on (S093).
        #[serde(skip_serializing_if = "Option::is_none")]
        arm: Option<String>,
        runs: u32,
        scoreable: usize,
        sentences: usize,
        covered: eval::Spread,
        sentences_covered: eval::Spread,
        claims: eval::Spread,
        seconds: eval::Spread,
        /// The wait to the answer's first word (S452), over the runs that had one.
        #[serde(skip_serializing_if = "Option::is_none")]
        first_word: Option<eval::Spread>,
        /// Key lines made and stated by meaning, when the check ran on every run.
        lines: usize,
        made: Option<eval::Spread>,
        stated: Option<eval::Spread>,
        /// The share of figures a cited passage holds, and the folder holds, over runs with figures.
        figures_cited: Option<eval::Spread>,
        figures_folder: Option<eval::Spread>,
        traps_hit: eval::Spread,
        traps: usize,
        /// Requirements a supported claim answers, the score (S092), and beneath it those any claim
        /// answers, fully, and a cited claim answers (S095), when the check ran on every run.
        requirements: usize,
        answered: Option<eval::Spread>,
        fully: Option<eval::Spread>,
        requirements_cited: Option<eval::Spread>,
        requirements_supported: Option<eval::Spread>,
        /// Requirements a cited claim answers and commits to, when that was checked on every run (S154).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        requirements_committed: Option<eval::Spread>,
        /// Unsupported claims, those marked not stated, and invented evidence, a run (S092).
        unsupported: eval::Spread,
        not_stated: eval::Spread,
        invented: eval::Spread,
        /// What a run spent on its own model calls: calls, tokens, and those answered from the saved
        /// replies (S092).
        calls: eval::Spread,
        tokens: eval::Spread,
        cached_calls: eval::Spread,
        cached_tokens: eval::Spread,
        models: Vec<eval::Route>,
        /// Runs whose support check did not run, so that nothing in them was credited (S092).
        support_unchecked: u32,
        /// A document task's runs that wrote a file, and those whose file opened cleanly (S095); none for
        /// an answer task.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        written: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opened_cleanly: Option<u32>,
    },
    /// A set's result (S092): each task's means, and the set's.
    EvalSetSummary {
        set: String,
        /// The arm of a paired eval its tasks' runs were asked on (S093).
        #[serde(skip_serializing_if = "Option::is_none")]
        arm: Option<String>,
        tasks: Vec<eval::TaskScore>,
        totals: eval::SetTotals,
    },
    /// Paired runs (S093): what each arm sets, and how many runs each task gets on each.
    EvalArms {
        a: eval::Arm,
        b: eval::Arm,
        runs: u32,
    },
    /// A task's noise floor (S093): each measure's difference between two runs of the same harness, and
    /// where it was kept, or why not.
    EvalNoise {
        key: String,
        runs: Vec<eval::Measures>,
        floor: eval::Measures,
        kept: Result<String, String>,
    },
    /// A task's two arms compared (S093): each measure's difference, marked within or beyond the task's
    /// noise floor; the floor's date, or why none was read.
    EvalPairs {
        key: String,
        a: eval::Arm,
        b: eval::Arm,
        compared: Vec<eval::Compared>,
        /// What the arms' runs cost, model calls and tokens a run, compared the same way (S054).
        #[serde(default)]
        cost: Vec<eval::Compared>,
        floor: Result<String, String>,
        /// The floor's models and hosts, when they are not those the arms went to.
        #[serde(skip_serializing_if = "Option::is_none")]
        floor_models: Option<Vec<eval::Route>>,
        /// The arm the floor was measured on, when it is not arm A.
        #[serde(skip_serializing_if = "Option::is_none")]
        floor_arm: Option<eval::Arm>,
    },
    /// Where an eval's results were kept (S092); and, for a private eval, why its log holds its scores
    /// only (S094).
    EvalLog {
        path: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        scores_only: Option<String>,
    },
    /// Why an eval's results were not kept.
    EvalLogNotKept {
        words: String,
    },
    /// A response document's slots (S147).
    Slots {
        file: String,
        reading: cc_office::Reading,
        slots: Vec<cc_office::Slot>,
        /// Who called each paragraph a question or not: System One, or the rules when it was not asked.
        decided_by: String,
        /// The slots found only by System One's calls, and only by the rules', by their labels.
        system_one_only_slots: Vec<String>,
        rules_only_slots: Vec<String>,
        /// System One's calls beside the rules', or why it was not asked.
        questions: Result<slots::QuestionCheck, String>,
        /// A template's sections matched to a key's requirements, and those no section answers.
        matched: Option<Result<slots::Matched, String>>,
    },
    /// A response document about to be filled (S148): its slots, and how many will be asked.
    FillStart {
        file: String,
        reading: cc_office::Reading,
        slots: usize,
        to_ask: usize,
        decided_by: String,
    },
    /// One slot asked and answered, or not (S148).
    FillSlot {
        n: usize,
        of: usize,
        label: String,
        /// The claims to be written, and those left out with why.
        claims: usize,
        words: usize,
        left_out: Vec<String>,
        /// Why it is left empty, when it is.
        empty: Option<String>,
        seconds: u64,
    },
    /// The filled version written (S148).
    Filled {
        file: String,
        answered: usize,
        anchors: usize,
        left_empty: usize,
        kept: usize,
    },
    /// A Word response scored against the key, with nothing asked (S095).
    EvalResponse {
        file: String,
        /// The passages scored: claims the app anchored, then paragraphs.
        passages: usize,
        anchored: usize,
        /// The anchored claims whose anchors stand: the supported claims, which alone make a key line.
        supported: usize,
        meaning: Result<eval::Meaning, String>,
        requirements: Option<Result<eval::Requirements, String>>,
        /// The file's own check: read whole in the core, every anchor found (S095).
        check: eval::FileCheck,
        seconds: u64,
    },
    Drafted {
        file: String,
        title: String,
        claims: usize,
        sources: usize,
        caveats: usize,
        unanchored: usize,
    },
    Error {
        problem: &'static str,
        message: String,
        next_step: String,
    },
}

fn offer_line(m: cc_app::ModelOffer) -> Line {
    Line::ModelOffer {
        id: m.id,
        name: m.name,
        purpose: m.purpose,
        size: m.size,
        licence: m.licence,
        licence_limits: m.licence_limits,
        here: m.here,
    }
}

/// A host's server in words: Ollama's version is a bare number ("Ollama 0.40.13"); an
/// OpenAI-compatible server's already names it ("vLLM 0.29.0", "SGLang 0.5.14").
fn server_words(version: &str) -> String {
    if version.starts_with(|c: char| c.is_ascii_digit()) {
        format!("Ollama {version}")
    } else {
        version.to_string()
    }
}

/// "a", "a and b", "a, b and c".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The citation check as a line (S356): how many claims cite a passage the run was shown, in the
/// window's words. Never "checked" or "backed": whether a passage states its claim is the fact-by-fact
/// check, which the window words under its answer and this command does not print.
fn cited_words(supported: u32, unsupported: u32) -> String {
    let all = usize::try_from(supported.saturating_add(unsupported)).unwrap_or(usize::MAX);
    format!(
        "Sources cited: {supported} of {} {} a passage the run was shown.",
        plural(all, "claim", "claims"),
        if supported == 1 { "cites" } else { "cite" }
    )
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// A QR code for a terminal, from its rows (`#` a dark module): two rows of modules to a line of
/// half blocks, inside the clear margin a scanner needs. The light modules are the ones drawn, so the
/// code reads dark on light in a terminal with a dark background.
fn code_for_terminal(rows: &[String]) -> String {
    const QUIET: usize = 4;
    let width = rows.first().map_or(0, |r| r.chars().count()) + 2 * QUIET;
    let blank = vec![false; width];
    let mut dark: Vec<Vec<bool>> = vec![blank.clone(); QUIET];
    for row in rows {
        let mut line = vec![false; QUIET];
        line.extend(row.chars().map(|m| m == '#'));
        line.resize(width, false);
        dark.push(line);
    }
    dark.extend(vec![blank.clone(); QUIET]);
    let mut out = String::new();
    for pair in dark.chunks(2) {
        let (top, bottom) = (&pair[0], pair.get(1).unwrap_or(&blank));
        out.push_str("  ");
        for (t, b) in top.iter().zip(bottom) {
            out.push(match (t, b) {
                (false, false) => '█',
                (false, true) => '▀',
                (true, false) => '▄',
                (true, true) => ' ',
            });
        }
        out.push('\n');
    }
    out
}

impl Line {
    fn plain(&self) -> String {
        match self {
            Line::AllowlistAdded {
                file,
                tool,
                host,
                args,
                new,
                entries,
                ..
            } => {
                let place = cc_app::host_place(host);
                if !*new {
                    return format!("{file} already allows {tool} on {place} with {args}; nothing changed.");
                }
                format!(
                    "Added to {file}: {tool} on {place} with {args}. Signed on this computer; it holds {}.",
                    plural(*entries, "entry", "entries")
                )
            }
            Line::AllowlistEntry {
                tool,
                host,
                args,
                slots,
            } => {
                let place = cc_app::host_place(host);
                match slots.as_slice() {
                    [] => format!("  {tool} on {place} with {args}"),
                    open => format!(
                        "  {tool} on {place} with {args}  (the run fills {})",
                        open.join(", ")
                    ),
                }
            }
            Line::Allowlist {
                file,
                entries,
                holds,
                running,
            } => match (holds, running) {
                (true, true) => format!(
                    "Running with nobody present, on {file} ({}): a call outside it pauses the run.",
                    plural(*entries, "entry", "entries")
                ),
                (true, false) => format!(
                    "{file}: {}, signed on this computer. A run with nobody present may make these calls; any other pauses it.",
                    plural(*entries, "entry", "entries")
                ),
                (false, _) => format!(
                    "{file}: {}, but its signature does not hold.",
                    plural(*entries, "entry", "entries")
                ),
            },
            Line::Version { name, version } => format!("{name} {version}"),
            Line::Project { id, name, private } => {
                if *private {
                    format!("{name}  ({id})  Private")
                } else {
                    format!("{name}  ({id})")
                }
            }
            Line::SharingChanged {
                name,
                sharing,
                words,
                changed,
                moved,
                copied,
            } => {
                if !*changed {
                    return format!("{name} is already {}; nothing changed.", sharing.words());
                }
                let mut s = format!("{words}\nSaved: {name} is {} now.", sharing.words());
                match (sharing, moved, copied) {
                    (_, 0, 0) => {}
                    (Sharing::Private, m, c) => s.push_str(&format!(
                        " Its saved replies are in its own file: {} moved there, {} copied that other projects use too.",
                        m, c
                    )),
                    (Sharing::Shared, m, _) => s.push_str(&format!(
                        " {} of its saved replies moved to those your projects share.",
                        m
                    )),
                }
                s
            }
            Line::Source { name, words, .. } => format!("  Draws on {name}: {words}"),
            Line::Folder { path, words, .. } => format!("  Folder {path}: {words}"),
            Line::Renamed { from, to } => format!("{from} is now called {to}."),
            Line::WebPage { url, file, saved } => {
                format!("  Web page {url}: saved as {file}, {saved}")
            }
            Line::WorkingDocument {
                project,
                file,
                backup,
                problem,
            } => match (file, backup, problem) {
                (None, ..) => format!("  {project} has no Working Document."),
                (Some(f), _, Some(why)) => format!("  Working Document {f}: can't be opened: {why}"),
                (Some(f), Some(b), None) => {
                    format!("  Working Document {f}; its backup is {b}")
                }
                (Some(f), None, None) => format!("  Working Document {f}"),
            },
            Line::FolderChanged {
                project,
                path,
                change,
            } => match *change {
                "added" => format!(
                    "{project} now reads {path}; map it to read what is new (harness map \"{project}\")."
                ),
                "removed" => format!(
                    "{project} no longer reads {path}; the next map marks its documents gone, their text kept."
                ),
                _ => format!("{path} is now {project}'s Working Folder."),
            },
            Line::FolderUnread { folder, why } => {
                format!("  {folder}: passed over, its documents kept. {why}")
            }
            Line::DrawingOn { project, other, on } => {
                if *on {
                    format!("{project} now draws on {other}: its documents are read as they stand, never mapped again.")
                } else {
                    format!("{project} no longer draws on {other}; past answers keep their citations.")
                }
            }
            Line::Confirm { words } => words.clone(),
            Line::ProjectDeleted { name } => format!("Deleted {name}."),
            Line::ProjectExported { words, .. } => words.clone(),
            Line::CacheCalls { words, .. } => format!("{words}."),
            Line::CacheProblem { words } => words.clone(),
            Line::Traced { call } => format!("Trace: {}", call.words()),
            Line::Span { span } => format!("Span: {}", span.words()),
            Line::ChecksAt { level } => format!(
                "Each role's model, as a new {level} project's is routed, checked on its host and never from the cache:"
            ),
            Line::RoleChecked { check } => check.words(),
            Line::EvalFresh { words, .. } => words.clone(),
            Line::CacheStatus {
                life_days, words, ..
            } => format!(
                "Saved model replies: {words}, each kept {life_days} days. `harness cache clear` removes them."
            ),
            Line::CacheCleared { project, removed } => match project {
                Some(name) => format!(
                    "Removed {removed} saved replies of {name}: those in its own file and those only it used."
                ),
                None => format!("Removed every saved model reply: {removed}."),
            },
            Line::CacheLifeSet { days } => format!("Each saved model reply is now kept {days} days."),
            Line::NoProjects => "No projects yet.".into(),
            Line::Addon {
                name,
                addon,
                version,
                source,
                description,
                hosts,
                tools,
                scripts,
                files,
                bytes,
                content,
                not_used,
                catalogue,
                offered,
                not_honoured,
                install,
            } => {
                let version = version.as_ref().map(|v| format!(" {v}")).unwrap_or_default();
                let list = |items: &[String]| {
                    if items.is_empty() {
                        "none".to_string()
                    } else {
                        items.join(", ")
                    }
                };
                let mut s = format!(
                    "{name}{version}, {}, from {source}. Nothing in it was run.\n{description}\n",
                    addon.words()
                );
                s.push_str(&format!("It can reach {}: {}.\n", plural(hosts.len(), "host", "hosts"), list(hosts)));
                let tools: Vec<String> = tools
                    .iter()
                    .map(|t| {
                        let pin = match &t.hash {
                            _ if t.script => "a script, off until it can run in the add-on sandbox".into(),
                            Some(h) => format!("pinned as {h}"),
                            None => "not pinned, as its side file gives no input schema".into(),
                        };
                        format!("{} (class {}: {}; {pin})", t.name, t.class, t.asks)
                    })
                    .collect();
                s.push_str(&format!("Tools: {}.\n", list(&tools)));
                s.push_str(&format!("Scripts, which can be run: {}.\n", list(scripts)));
                s.push_str(&format!(
                    "{}, {bytes} bytes: {}.\n",
                    plural(files.len(), "file", "files"),
                    files.join(", ")
                ));
                if !not_used.is_empty() {
                    s.push_str(&format!(
                        "Not used here: {} (every call still asks as its class says).\n",
                        not_used.join(", ")
                    ));
                }
                if !not_honoured.is_empty() {
                    s.push_str(&format!(
                        "Never honoured here: {} (nothing runs on its own, and every call asks).\n",
                        not_honoured.join(", ")
                    ));
                }
                if let Some(c) = catalogue {
                    s.push_str(&format!("The model sees it as: {name}: {c}\n"));
                }
                if let Some(o) = offered {
                    s.push_str(&format!(
                        "Its description is longer than the {} characters the model sees until it is used: give a short one with --short, such as: {o}\n",
                        cc_app::addons::CATALOGUE_CHARS
                    ));
                }
                s.push_str(&format!("The SHA-256 of its files: {content}\nTo install exactly this: {install}"));
                s
            }
            Line::AddonInstalled {
                name,
                version,
                pin,
                folder,
                files,
            } => format!(
                "Installed {name}{} at {pin}: {} copied into {folder}.",
                version.as_ref().map(|v| format!(" {v}")).unwrap_or_default(),
                plural(*files, "file", "files")
            ),
            Line::AddonListed {
                name,
                addon,
                version,
                pin,
                folder,
                hosts,
                tools,
            } => format!(
                "{name}{}, {}, at {pin}: {}, reaching {}; in {folder}",
                version.as_ref().map(|v| format!(" {v}")).unwrap_or_default(),
                addon.words(),
                plural(*tools, "tool", "tools"),
                if hosts.is_empty() { "no host".to_string() } else { hosts.join(", ") }
            ),
            Line::NoAddons => "No add-ons installed.".into(),
            Line::SkillsOn { project, skills } => match skills.as_slice() {
                [] => format!("No skill is on in {project}."),
                on => format!("On in {project}: {}.", on.join(", ")),
            },
            Line::SkillChecked {
                dir,
                name,
                problems,
                honoured,
                catalogue,
                offered,
                not_honoured,
                not_used,
                scripts,
                references,
                files,
                content,
            } => {
                let list = |items: &[String]| {
                    if items.is_empty() {
                        "none".to_string()
                    } else {
                        items.join(", ")
                    }
                };
                let who = name.as_deref().unwrap_or("in this folder");
                let mut s = match problems.len() {
                    0 => format!("The skill {who} passes: the install would take it. Nothing in it was run.\n"),
                    n => format!(
                        "{} in {dir}: the install would refuse the skill {who}. Nothing in it was run.\n",
                        plural(n, "problem", "problems")
                    ),
                };
                for p in problems {
                    s.push_str(&format!("Problem: {p}\n"));
                }
                s.push_str(&format!("Fields the loader honours, given: {}.\n", list(honoured)));
                if let Some(c) = catalogue {
                    s.push_str(&format!(
                        "The model sees its name and this description until it is used ({} characters): {c}\n",
                        c.chars().count()
                    ));
                }
                if let Some(o) = offered {
                    s.push_str(&format!(
                        "Its description is longer than the {} characters the model sees until it is used: the install asks for a short one, offering: {o}\n",
                        cc_app::addons::CATALOGUE_CHARS
                    ));
                }
                s.push_str(&format!(
                    "Never honoured here without your approval: {}.\n",
                    list(not_honoured)
                ));
                if !not_used.is_empty() {
                    s.push_str(&format!("Not used here: {}.\n", not_used.join(", ")));
                }
                s.push_str(&format!(
                    "Scripts, each run only in the add-on sandbox and asking every time (class b): {}.\n",
                    list(scripts)
                ));
                if !references.is_empty() {
                    s.push_str(&format!("References: {}.\n", references.join(", ")));
                }
                match content {
                    Some(c) => s.push_str(&format!(
                        "{}; the SHA-256 of its file set: {c} (a changed file set voids an approval)",
                        plural(*files, "file", "files")
                    )),
                    None => s.push_str("Its file set could not be hashed."),
                }
                s
            }
            Line::AddonToolReviewed {
                addon,
                tool,
                state,
                diff,
                approve,
                ..
            } => {
                let mut s = format!("{addon}'s tool {tool}: {}.", state.words());
                for line in diff {
                    s.push_str(&format!("\n  {line}"));
                }
                if let Some(cmd) = approve {
                    s.push_str(&format!("\nTo approve this change: {cmd}"));
                }
                s
            }
            Line::AddonToolApproved { addon, hash } => format!(
                "Approved the change to {addon}'s tool with the hash {hash}: it is on as it is listed now."
            ),
            Line::Recovered { code, protection } => format!(
                "Your data is restored on this computer. {protection}\n\
                 Your new recovery code, shown only this once: {code}\n\
                 The code you typed no longer works. Write the new one down and keep it somewhere safe, away from this computer."
            ),
            Line::Inspect {
                name,
                id,
                file,
                migrations,
                edges,
                nodes,
                dated,
                unlinked,
                groups,
                largest_group,
                edge_kinds,
                node_kinds,
            } => {
                let n = |v: &i64| usize::try_from(*v).unwrap_or(0);
                let mut out = format!(
                    "Project     {name}\nId          {id}\nFile        {file}\nMigrations  {migrations} run\nGraph       {} among {}: {dated} dated, {unlinked} with no link; {}, the largest {}",
                    plural(n(edges), "edge", "edges"),
                    plural(n(nodes), "thing", "things"),
                    plural(n(groups), "connected group", "connected groups"),
                    plural(n(largest_group), "thing", "things"),
                );
                let list = |kinds: &[(String, i64)]| {
                    kinds
                        .iter()
                        .map(|(k, c)| format!("{k} {c}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                if !edge_kinds.is_empty() {
                    out.push_str(&format!("\nLinks       {}", list(edge_kinds)));
                }
                if !node_kinds.is_empty() {
                    out.push_str(&format!("\nThings      {}", list(node_kinds)));
                }
                out
            }
            Line::HostFound {
                address,
                version,
                models,
            } => format!(
                "{} answers at {address}, holding {}.",
                server_words(version),
                plural(*models, "model", "models")
            ),
            Line::Measuring { model } => format!("Measuring {model}: a few short calls..."),
            Line::Host {
                id,
                address,
                transport,
                trusted_for_private,
                private_waits,
                api_key,
                version,
                problem,
            } => {
                let how = match transport {
                    Transport::Https => "HTTPS",
                    Transport::ThisMachine => "on this computer",
                    Transport::PrivateNetwork => "plain HTTP on your private network",
                    Transport::PlainHttpAccepted => "plain HTTP, accepted",
                };
                let line = match (version, problem) {
                    (_, Some(p)) => format!("{id}  {address}  ({how})  not answering: {p}"),
                    (Some(v), None) => format!("{id}  {address}  ({how})  {}", server_words(v)),
                    (None, None) => format!("{id}  {address}  ({how})"),
                };
                let line = if *api_key {
                    format!("{line}  API key set")
                } else {
                    line
                };
                if *private_waits {
                    format!(
                        "{line}\n  Private projects are not sent to it yet. {}\n  `harness host trust {id} --accept-preview` to say yes",
                        cc_app::preview_warning(address)
                    )
                } else if *trusted_for_private {
                    line
                } else {
                    format!(
                        "{line}\n  not trusted with Private projects: `harness host trust {id}` to use it with them"
                    )
                }
            }
            Line::Trust {
                id,
                trusted_for_private: true,
            } => format!("{id} is trusted with Private projects."),
            Line::Trust { id, .. } => format!(
                "{id} is no longer trusted with Private projects: they will not be sent to it."
            ),
            Line::ApiKey { id, set: true } => format!("{id}'s API key is set."),
            Line::ApiKey { id, set: false } => format!("{id} has no API key now."),
            Line::Pinned { role, host, model } => format!(
                "The {} is pinned to {model} on {host}: it goes there while that host is allowed.",
                role.words()
            ),
            Line::Unpinned {
                role: PinRole::Decision(d),
                was_pinned: true,
            } => format!(
                "The {} is no longer pinned: it goes by the app's list of decision models.",
                d.words()
            ),
            Line::Unpinned {
                role,
                was_pinned: true,
            } => format!(
                "The {} is no longer pinned: it goes to the model that fits best.",
                role.words()
            ),
            Line::Unpinned { role, .. } => format!("The {} was not pinned.", role.words()),
            Line::EffortSet {
                host,
                model,
                effort,
            } => format!(
                "{model} on {host} now thinks at {} effort.",
                effort.words()
            ),
            Line::Model {
                host,
                name,
                model_kind,
                abilities,
                fits,
                pinned,
                drafts_with_planner,
                effort,
                decision,
                problem,
                ..
            } => {
                let line = match problem {
                    Some(p) => format!(
                        "  {name}  could not be measured: {p}; measure it again with `harness host measure {host}`"
                    ),
                    None if *model_kind == ModelKind::SystemOne && !decision.is_empty() => {
                        format!("  {name}  System One: {}", decision.join("; "))
                    }
                    None => format!("  {name}  {}", model_words(name, model_kind, abilities, fits)),
                };
                let line = match effort {
                    Some(e) => {
                        let mut l = format!("{line}; thinking effort: {}", e.words());
                        if let Some(taken) = abilities.as_ref().and_then(|a| a.efforts.as_ref()) {
                            l.push_str(&format!(" (the server takes {})", taken.join(", ")));
                        }
                        l
                    }
                    None => line,
                };
                let line = if pinned.is_empty() {
                    line
                } else {
                    let roles: Vec<&str> = pinned.iter().map(|r| r.words()).collect();
                    format!("{line}; pinned: {}", roles.join(", "))
                };
                if *drafts_with_planner {
                    format!("{line}; {DRAFTS_WITH_PLANNER}")
                } else {
                    line
                }
            }
            Line::NoChatModel { host, system_one } => {
                if *system_one {
                    format!(
                        "{host} holds System One decision models only, so it will not plan, read or answer. Add a host with a chat model for that."
                    )
                } else {
                    format!(
                        "{host} holds no chat model, so it will not plan, read or answer. Add a host with a chat model for that."
                    )
                }
            }
            Line::NoHosts => {
                "No model hosts yet. Add one with `harness host add <address>`.".into()
            }
            Line::ProjectMade {
                id,
                name,
                folder,
                private,
            } => {
                if *private {
                    format!(
                        "Made the Private project {name} ({id}) over {folder}: only this computer and the hosts you trust with Private will read it."
                    )
                } else {
                    format!(
                        "Made the project {name} ({id}) over {folder}, Shared; `harness project sharing \"{name}\" private` keeps it apart."
                    )
                }
            }
            Line::Tailnet { report } => {
                let mut s = report.words.clone();
                if let Some(link) = &report.link {
                    s.push_str(&format!("\n\n  {link}\n"));
                    if let Some(code) = &report.code {
                        s.push('\n');
                        s.push_str(&code_for_terminal(code));
                    }
                }
                s
            }
            Line::TailnetLeft => cc_app::tailnet::LEFT.into(),
            Line::HostState { id, address, state } => {
                let mut s = format!("{id}  {address}  {}", state.words());
                if state.can_stop_all {
                    s.push_str(&format!(
                        "; `harness host stop-all {id}` stops what it runs"
                    ));
                }
                s
            }
            Line::StoppedAll { host, running } => match running {
                Some(n) => format!(
                    "Asked {host} to stop everything it runs: {} running just before.",
                    plural(*n as usize, "request was", "requests were")
                ),
                None => format!("Asked {host} to stop everything it runs."),
            },
            Line::ModuleChecked {
                id,
                version,
                tier,
                title,
            } => format!(
                "The module {id} {version} ({title}, tier {tier}) passes the validator: the app would load it."
            ),
            Line::ModuleProblem { field, words } => format!("{field}: {words}"),
            Line::AngleChecked {
                file,
                id,
                handle,
                over,
            } => format!(
                "The angle {id} ({handle}) over {over} passes the validator: the angle library would take {file}."
            ),
            Line::DocumentTypeChecked {
                dir,
                name,
                fields,
                template,
            } => format!(
                "The document type {name} ({}, {}) passes the validator: the document type library would take {dir}.",
                plural(*fields, "field", "fields"),
                match template {
                    Some(t) => format!("written in {t}"),
                    None => "no template".to_string(),
                }
            ),
            Line::CheckProblem { field, words } => format!("{field}: {words}"),
            Line::CheckRefused {
                what,
                path,
                problems,
            } => format!(
                "{} in {path}: the app would refuse this {what}.",
                plural(*problems, "problem", "problems")
            ),
            Line::HostChecked {
                address,
                version,
                models,
            } => format!(
                "{} answers at {address}, holding {}: the app would add it. Nothing was saved or measured.",
                server_words(version),
                plural(*models, "model", "models")
            ),
            Line::HostModel {
                name,
                size,
                digest,
                loaded,
            } => {
                let digest: String = digest.chars().take(12).collect();
                let mut line = format!("  {name}  {digest}");
                if *size > 0 {
                    line.push_str(&format!("  {}", cc_app::size_words(*size)));
                }
                if *loaded {
                    line.push_str("  loaded now");
                }
                line
            }
            Line::HostInPool { address, id } => format!(
                "{address} is already in the pool, as {id}: one host, one entry. `harness host measure {id}` measures it again."
            ),
            Line::ModuleRefused { dir, problems } => format!(
                "{problems} {} in {dir}: the app would refuse this module.",
                if *problems == 1 { "problem" } else { "problems" }
            ),
            Line::DocumentType {
                id,
                name,
                module,
                held,
                update,
                recognise,
                fields,
                summary,
                level,
                sources,
                marking,
                template,
            } => {
                let mut out = format!(
                    "{id}  {name}{}{}: {recognise}",
                    match module {
                        Some(m) => format!(" (from the pack {m})"),
                        None => String::new(),
                    },
                    match (held, update) {
                        (true, true) => ", held; 1 update available: `harness types take` reviews the changes",
                        (true, false) => ", held",
                        _ => "",
                    }
                );
                if !fields.is_empty() {
                    out.push_str(&format!("\n  Fields: {}", fields.join(", ")));
                }
                if !summary.is_empty() {
                    out.push_str(&format!("\n  Summary: {summary}"));
                }
                out.push_str(&format!(
                    "\n  Level: {}. Written in {}; sources as {sources}; marking: {marking}.",
                    level.as_deref().unwrap_or("the project's"),
                    template.as_deref().unwrap_or("the default template")
                ));
                out
            }
            Line::DocumentTypeAdded {
                id,
                name,
                template_refused,
            } => match template_refused {
                Some(why) => format!("{name} ({id}) is in your library, without its template. {why}"),
                None => format!("{name} ({id}) is in your library."),
            },
            Line::DocumentTypeTaken { project, id, name } => {
                format!("{project} holds {name} ({id}), its own copy: a later change in your library waits for you to take it in.")
            }
            Line::TypeOfDocument {
                document,
                suggested,
                chosen,
                type_id,
                too_long,
            } => {
                let said = match (chosen, suggested, too_long) {
                    (Some(c), _, _) => format!("{c}, as you chose"),
                    (None, Some(s), _) if type_id.is_some() => {
                        format!("{s}, suggested sure enough to count")
                    }
                    (None, Some(s), _) => format!("suggested {s}; choose to confirm it"),
                    (None, None, true) => {
                        "too long for the decision model, so no suggestion; choose a type".into()
                    }
                    (None, None, false) => "no type".into(),
                };
                format!("{document}: {said}")
            }
            Line::TypesSuggested {
                project,
                asked,
                too_long,
                cannot,
            } => match cannot {
                Some(why) => format!("{project}: {why}"),
                None if *asked == 0 => {
                    format!("{project}: no document needed asking about.")
                }
                None => format!(
                    "{project}: System One suggested a type for {} ({too_long} too long for it).",
                    plural(*asked, "document", "documents")
                ),
            },
            Line::TypeCorrected {
                project,
                document,
                type_id,
            } => match type_id {
                Some(t) => format!("{document} in {project} is {t}, as you chose: it outranks the suggestion."),
                None => format!("{document} in {project} has your choice taken back: the suggestion stands as a suggestion."),
            },
            Line::ModuleListed {
                name,
                title,
                about,
                kinds,
                on,
            } => format!(
                "{name}  {title}{}: {about}\n  Kinds: {}",
                if *on { " (on)" } else { "" },
                kinds.join(", ")
            ),
            Line::CategoryListed {
                name,
                state,
                parent,
                family,
                definition,
                from,
                to,
                other_names,
                waits,
                links,
                example,
            } => {
                let end = |kinds: &[String]| {
                    if kinds.is_empty() {
                        "anything".to_string()
                    } else {
                        kinds.join(" or ")
                    }
                };
                let mut out = format!(
                    "{name}  {state}: {definition}\n  A kind of {parent} ({family}), from {} to {}. {}.",
                    end(from),
                    end(to),
                    plural(*links, "link carries it", "links carry it")
                );
                if let Some(why) = waits {
                    out.push_str(&format!("\n  Waits for your yes: {why}."));
                }
                if !other_names.is_empty() {
                    out.push_str(&format!("\n  Also called: {}.", other_names.join(", ")));
                }
                if let Some(quote) = example {
                    out.push_str(&format!("\n  As in: \"{quote}\""));
                }
                out
            }
            Line::ProposalListed {
                from,
                link,
                category,
                to,
                stance,
                speaker,
                written,
                why,
                quote,
                path,
                ..
            } => {
                let kind = match category {
                    Some(c) => format!("{link} ({c})"),
                    None => link.clone(),
                };
                let mut out = format!(
                    "{from}  {kind}  {to}\n  {}: {stance}, {speaker}.",
                    if *written {
                        "A link of the map".to_string()
                    } else {
                        format!("A proposal, not a link, because {why}")
                    }
                );
                if let Some(quote) = quote {
                    out.push_str(&format!("\n  In {path}: \"{quote}\""));
                }
                out
            }
            Line::ReadingState { project, lines, .. } => {
                format!("Reading of {project}:\n  {}", lines.join("\n  "))
            }
            Line::NoProposals { project } => format!(
                "{project} has no link classified by the decision model: a map classifies links where a decision model is set up."
            ),
            Line::NoCategories { project } => format!(
                "{project} has no category of its own: its links use the kinds every project has. A map adds one when the folder shows a kind of relationship none of them names."
            ),
            Line::ModuleSet { project, name, on } => {
                if *on {
                    format!("The module {name} is on for {project}: the next map reads its documents again with its kinds of thing and link.")
                } else {
                    format!("The module {name} is off for {project}: the next map reads its documents again without it.")
                }
            }
            Line::PassesSet {
                project,
                passes,
                changed,
            } => {
                let how = if *passes == "two" {
                    "in two passes: each part is asked for its things, then for the links between them"
                } else {
                    "in one combined pass"
                };
                if *changed {
                    format!("{project} is now read {how}. The next map reads its documents again.")
                } else {
                    format!("{project} is already read {how}.")
                }
            }
            Line::TwoPasses { project } => format!(
                "Reading in two passes: each part is asked for its things, then for the links between them (harness project passes {project} one goes back to one)."
            ),
            Line::MapCleared {
                things,
                links,
                pages,
            } => format!(
                "Map again: took away {}, {} and {} the map had made; your own pages and answers are kept.",
                plural(*things, "thing", "things"),
                plural(*links, "link", "links"),
                plural(*pages, "Wiki page", "Wiki pages")
            ),
            Line::Mapping { project, folder } => format!("Mapping {project} from {folder}"),
            Line::MapProgress { done, total, path } => format!("  [{done}/{total}] {path}"),
            Line::FileNote { path, why, .. } => format!("  {path}: {why}"),
            Line::MissingFile { path } => {
                format!("  {path}: gone from the folder; what was read from it is kept.")
            }
            Line::Mapped {
                files_seen,
                parsed,
                unchanged,
                chunks,
                read_in_part,
                unreadable,
                missing,
            } => {
                let mut s = format!(
                    "Mapped {}: {parsed} parsed, {unchanged} unchanged, {} indexed",
                    plural(*files_seen, "file", "files"),
                    plural(*chunks, "chunk", "chunks")
                );
                if *read_in_part > 0 {
                    s.push_str(&format!(", {read_in_part} read in part"));
                }
                if *unreadable > 0 {
                    s.push_str(&format!(", {unreadable} not read"));
                }
                if *missing > 0 {
                    s.push_str(&format!(", {missing} gone"));
                }
                s.push('.');
                s
            }
            Line::ExtractionSkipped => "Extraction: skipped, because no chat model can act as the extractor yet. Add a host with a chat model (harness host add), then update the map.".into(),
            Line::ExtractEstimate {
                documents,
                calls,
                characters,
                input_tokens,
                host,
                model,
                minutes,
            } => {
                if *calls == 0 {
                    format!("Extraction: nothing for the chat model to read (on {model} at {host}).")
                } else {
                    let time = match minutes {
                        Some(1) => ", about 1 minute".to_string(),
                        Some(m) => format!(", about {m} minutes"),
                        None => String::new(),
                    };
                    format!(
                        "Extraction: {} to read, {} on {model} at {host}: {characters} characters, about {input_tokens} tokens{time}.",
                        plural(*documents, "document", "documents"),
                        plural(*calls, "model call", "model calls")
                    )
                }
            }
            Line::ExtractPart { path, done, total } => format!("  [{done}/{total}] {path}"),
            Line::MapCall { .. } => String::new(),
            Line::Extracted {
                parts_done,
                parts_skipped,
                parts_by_code,
                parts_split,
                parts_empty,
                parts_cut,
                retracted,
                nodes,
                edges,
                merged,
                drops,
            } => {
                let mut s = format!(
                    "Extracted {}: {} and {} added, {} merged",
                    plural(*parts_done, "part", "parts"),
                    plural(usize::try_from(*nodes).unwrap_or(0), "thing", "things"),
                    plural(usize::try_from(*edges).unwrap_or(0), "link", "links"),
                    plural(*merged, "link", "links")
                );
                if *parts_by_code > 0 {
                    s.push_str(&format!(
                        ", {} mapped by code and the decision model",
                        plural(*parts_by_code, "part", "parts")
                    ));
                }
                if *parts_skipped > 0 {
                    s.push_str(&format!(", {parts_skipped} unchanged and skipped"));
                }
                if *parts_split > 0 {
                    s.push_str(&format!(
                        "; {} answered empty and {} asked again in halves, {parts_empty} still empty",
                        plural(*parts_split, "part", "parts"),
                        if *parts_split == 1 { "was" } else { "were" }
                    ));
                }
                if *parts_cut > 0 {
                    s.push_str(&format!(
                        "; {} too long to answer at once {} asked again in halves",
                        plural(*parts_cut, "part", "parts"),
                        if *parts_cut == 1 { "was" } else { "were" }
                    ));
                }
                let (links, edges, nodes) = *retracted;
                if links + edges + nodes > 0 {
                    s.push_str(&format!(
                        "; taken back what newer readings replaced: {} and {} ({})",
                        plural(nodes, "thing", "things"),
                        plural(edges, "link", "links"),
                        plural(links, "tie to a passage", "ties to passages")
                    ));
                }
                let dropped: usize = drops.values().sum();
                if dropped > 0 {
                    let why: Vec<String> = drops
                        .iter()
                        .map(|(k, v)| format!("{} ({v})", cc_app::drop_words(k)))
                        .collect();
                    s.push_str(&format!("; {dropped} left out: {}", why.join(", ")));
                }
                s.push('.');
                s
            }
            Line::ExtractFailure { path, why } => {
                format!("  {path}: not extracted ({why}); it is tried again next time.")
            }
            Line::ExtractStopped { words }
            | Line::LeftOutOfGraph { words }
            | Line::ReadAgain { words }
            | Line::OwnPages { words }
            | Line::ReadUnconfined { words }
            | Line::FastPrep { words } => words.clone(),
            Line::Revised {
                paragraph,
                formatted,
                held_by,
                to,
                kept_in,
                not_kept,
            } => {
                let mut s = if *formatted {
                    format!(
                        "The formatting of paragraph {paragraph} changed as a tracked change by Causal Companion, its other changes and comments kept: written to {to}."
                    )
                } else {
                    format!(
                        "Paragraph {paragraph} replaced as a tracked change by Causal Companion, its other changes and comments kept: written to {to}."
                    )
                };
                if !held_by.is_empty() {
                    s.push_str(&format!(
                        " Its text inside tracked changes by {} was left exactly as it was.",
                        held_by.join(", ")
                    ));
                }
                kept_words(&mut s, kept_in, not_kept);
                s
            }
            Line::DeckRevised {
                added,
                changed,
                to,
                kept_in,
                not_kept,
            } => {
                let slides = |numbers: &[usize]| {
                    let numbers: Vec<String> = numbers.iter().map(usize::to_string).collect();
                    format!(
                        "slide{} {}",
                        if numbers.len() == 1 { "" } else { "s" },
                        numbers.join(", ")
                    )
                };
                let mut did = Vec::new();
                if !added.is_empty() {
                    did.push(format!("{} added in the deck's own layout", slides(added)));
                }
                if !changed.is_empty() {
                    did.push(format!("text replaced in place on {}", slides(changed)));
                }
                let did = did.join("; ");
                let mut s = format!(
                    "{}{} by Causal Companion, each change listed in its slide's notes and the rest of the deck kept as it was: written to {to}.",
                    did.chars()
                        .next()
                        .map_or(String::new(), |c| c.to_uppercase().collect()),
                    did.chars().skip(1).collect::<String>()
                );
                kept_words(&mut s, kept_in, not_kept);
                s
            }
            Line::Undone { words, .. } => words.clone(),
            Line::Why { file, changes } => match changes {
                0 => format!("Nothing in this project's work graph changed {file}."),
                1 => format!(
                    "{file} was changed once, as this project's work graph records it; no model was asked."
                ),
                n => format!(
                    "{file} was changed {n} times, as this project's work graph records them, oldest first; no model was asked."
                ),
            },
            Line::WhyChange {
                number,
                node,
                words,
                reason,
            } => format!(
                "{number}. {node} {}, because {}",
                unstopped(words),
                closed(reason)
            ),
            Line::WhyCited {
                how,
                node,
                words,
                reason,
            } => match reason {
                Some(r) => format!(
                    "   {how} {node}: {}, because {}",
                    unstopped(words),
                    closed(r)
                ),
                None => format!("   {how} {node}: {}", closed(words)),
            },
            Line::WhyCut { cap } => format!(
                "   The walk back stopped after {cap} steps, before the run's first."
            ),
            Line::PullOffer {
                model,
                size,
                licence,
                limits,
                host,
            } => {
                let mut s = format!(
                    "{model} is {size}, under {}.",
                    licence.as_deref().unwrap_or("no licence it states")
                );
                if let Some(l) = limits {
                    s.push(' ');
                    s.push_str(l);
                }
                s.push_str(&format!(" Run harness host pull {host} {model} --yes to pull it."));
                s
            }
            Line::Pulling { model, percent } => format!("  {model}: {percent}%"),
            Line::FollowUpOff => {
                "Each run answers without following up what it finds missing (--follow-up off).".into()
            }
            Line::Reviewed { words, .. } => words.clone(),
            Line::Timing { seconds, calls } => timing_words(*seconds, calls),
            Line::ChatTurn { turn, after } => match after {
                Some(a) => format!("Kept as turn {turn} of the chat, after turn {a}."),
                None => format!("Kept as turn {turn} of the chat, the first of its line."),
            },
            Line::ChatListed {
                turn,
                after,
                question,
            } => match after {
                Some(a) => format!("{turn}. (after {a}) {question}"),
                None => format!("{turn}. {question}"),
            },
            Line::Summaries { words }
            | Line::CategoryDecided { words }
            | Line::Categories { words }
            | Line::Focus { words }
            | Line::Found { words }
            | Line::Causes { words }
            | Line::Who { words }
            | Line::Backlog { words }
            | Line::Chapters { words }
            | Line::Wiki { words }
            | Line::Gate { words }
            | Line::PersonWide { words }
            | Line::PersonWideDecided { words, .. }
            | Line::MapTook { words, .. }
            | Line::SystemOneFirst { words, .. }
            | Line::SystemOne { words, .. } => words.clone(),
            Line::PersonWideFeed {
                project,
                things,
                links,
                quotes,
            } => format!(
                "{project} gives your person-wide graph {} and {}, with {}.",
                plural(*things, "thing", "things"),
                plural(*links, "link", "links"),
                plural(*quotes, "quote", "quotes")
            ),
            Line::PersonWideDifferent { pairs } => format!(
                "System One judged {} different: {} not listed here, and not asked about again.",
                plural(*pairs, "more pair", "more pairs"),
                if *pairs == 1 { "it is" } else { "they are" }
            ),
            Line::PersonWideEmpty => {
                "Your person-wide graph is empty: a Shared project joins it when it is next mapped."
                    .to_string()
            }
            Line::PersonWideJoined {
                a,
                project_a,
                thing_a,
                b,
                project_b,
                thing_b,
                reason,
            } => format!(
                "{a} is the same as {b}: {reason}. To part them: harness person-graph different \"{project_a}\" \"{thing_a}\" \"{project_b}\" \"{thing_b}\""
            ),
            Line::PersonWideUnsure {
                words,
                project_a,
                thing_a,
                project_b,
                thing_b,
                ..
            } => format!(
                "{words} To decide: harness person-graph same \"{project_a}\" \"{thing_a}\" \"{project_b}\" \"{thing_b}\", or different with the same four."
            ),
            Line::SystemOneNotRun { project } => format!(
                "System One has not skimmed {project}'s passages yet: map it with a decision model first."
            ),
            Line::ToLabel {
                key,
                path,
                yes,
                would_set_aside,
                text,
                ..
            } => format!(
                "{key}  {}.{:03}  {path}{}: {text}",
                yes / 1000,
                yes % 1000,
                if *would_set_aside {
                    ", below the line"
                } else {
                    ""
                }
            ),
            Line::NothingToLabel => "Every passage System One answered is labelled.".to_string(),
            Line::Labelled { key, label } => format!("Labelled {key} {label}."),
            Line::SummaryFailed { path, why } => {
                format!("  {path}: not summarised ({why}); it is tried again next time.")
            }
            Line::Embedding { done, total } => {
                format!("  embedding by meaning: {done} of {total} passages")
            }
            Line::Embedded { embedded, already } => format!(
                "Embedded {} by meaning ({already} already).",
                plural(*embedded, "passage", "passages")
            ),
            Line::EmbeddingWaits { id } => format!(
                "Search by meaning waits for its model: `harness model get {id} --yes` downloads it."
            ),
            Line::ModelOffer {
                id,
                name,
                purpose,
                size,
                licence,
                licence_limits,
                here,
            } => {
                let limits = licence_limits
                    .as_deref()
                    .map_or(String::new(), |l| format!(" It limits use: {l}"));
                format!(
                    "{id}  {name}, {}: {purpose}\n  Licence: {licence}.{limits}\n  {}",
                    cc_app::size_words(*size),
                    if *here {
                        "On this computer.".to_string()
                    } else {
                        format!("Not downloaded: `harness model get {id} --yes` to download it.")
                    }
                )
            }
            Line::ModelProgress { file, done, size } => format!(
                "  {file}: {} of {}",
                cc_app::size_words(*done),
                cc_app::size_words(*size)
            ),
            Line::ModelReady { name, fetched } => match fetched {
                0 => format!("{name} was already here, every file checked."),
                n => format!("{name} is ready: {} downloaded, every file checked.", cc_app::size_words(*n)),
            },
            Line::CodexWritten {
                source_pages,
                extraction_pages,
            } => format!(
                "Documents' pages: {}, {} and the Wiki's index written.",
                plural(*source_pages, "source page", "source pages"),
                plural(*extraction_pages, "extraction page", "extraction pages")
            ),
            Line::Joining { words, .. } => words.clone(),
            Line::Asking { project, question } => format!("Asking {project}: {question}"),
            Line::ResearchPage { path, body } => format!(
                "\nKept in the project's Wiki as {path}\n\n{}",
                body.trim_end()
            ),
            Line::ResearchPageNotKept { words } => {
                format!("{words}; what the run did is in its step list above.")
            }
            Line::Remembered {
                remembered,
                not_kept,
            } => remembered
                .iter()
                .map(|words| {
                    format!(
                        "Remembered: {words}. Change or remove it in the app, under Memory, About you."
                    )
                })
                .chain(not_kept.clone())
                .collect::<Vec<_>>()
                .join("\n"),
            Line::Frame { frame, model } => frame_words(frame, model.as_deref()),
            Line::Answer { answer } => answer_words(answer),
            Line::RanWith { settings } => ran_with_words(settings),
            Line::EvalStart {
                set,
                task,
                tasks,
                project,
                key,
                question,
                rows,
                scoreable,
                not_scoreable,
                requirements,
                requirements_unplaced,
                makes,
            } => {
                let mut s = match set {
                    Some(set) => format!("Task {task} of {tasks} in the set {set}. "),
                    None => String::new(),
                };
                s.push_str(&format!("Evaluating {project} against {key}: {question}"));
                if *rows > 0 || *requirements == 0 {
                    s.push_str(&format!(
                        "\nThe key has {}; {scoreable} can be scored.",
                        plural(*rows, "row", "rows")
                    ));
                }
                if !not_scoreable.is_empty() {
                    s.push_str(&format!(" Not scored: {}.", not_scoreable.join("; ")));
                }
                if *requirements > 0 {
                    s.push_str(&format!(
                        "\nThe key has {}, {} placed in the buyer's documents.",
                        plural(*requirements, "requirement", "requirements"),
                        requirements - requirements_unplaced.len()
                    ));
                    if !requirements_unplaced.is_empty() {
                        s.push_str(&format!(
                            " Not placed, though still scored: {}.",
                            requirements_unplaced.join("; ")
                        ));
                    }
                }
                if makes.writes() {
                    s.push_str(&format!(
                        "\nEach run's task: {}; the file it writes is reopened in the core to see that it opens cleanly.",
                        makes.words()
                    ));
                }
                if matches!(makes, eval::Task::Research) {
                    s.push_str(
                        "\nEach run's task: research the question; it is planned as an inquiry, and its answer is scored as any answer's. Nobody is present, so a run that asks to search the web or read a page stops there with no answer. Each run's research page is removed once it has run, so no later run reads it.",
                    );
                }
                s
            }
            Line::EvalAsking { run, of, arm } => {
                format!("{}: asking...", run_head(*run, *of, arm.as_deref()))
            }
            Line::EvalTwoPasses { project } => {
                format!("{project} is read in two passes, and is asked as it is read.")
            }
            Line::EvalReading {
                arm,
                passes,
                documents,
                calls,
                host,
                model,
                minutes,
                ..
            } => {
                let head = match arm {
                    Some(a) => format!(
                        "Arm {a}: reading the project in {}",
                        passes_words(passes)
                    ),
                    None => format!(
                        "Reading the project in {} again, as it is set",
                        passes_words(passes)
                    ),
                };
                let time = match minutes {
                    Some(1) => ", about 1 minute if none was made before".to_string(),
                    Some(m) => format!(", about {m} minutes if none was made before"),
                    None => String::new(),
                };
                format!(
                    "{head}: {}, {} on {model} at {host}{time}; a call made before is answered from the saved replies.",
                    plural(*documents, "document", "documents"),
                    plural(*calls, "model call", "model calls")
                )
            }
            Line::EvalRead {
                arm,
                passes,
                parts,
                failed,
                asked,
                answered,
            } => {
                let mut s = match arm {
                    Some(a) => format!("Arm {a}: the project is read in {}", passes_words(passes)),
                    None => format!(
                        "The project is read in {} again, as it is set",
                        passes_words(passes)
                    ),
                };
                s.push_str(&format!(
                    ": {} read, {} asked and {answered} answered from the saved replies",
                    plural(*parts, "part", "parts"),
                    plural(*asked as usize, "model call", "model calls")
                ));
                if *failed > 0 {
                    s.push_str(&format!(
                        ", {} could not be read, and what was read from {} before stands",
                        plural(*failed, "part", "parts"),
                        if *failed == 1 { "it" } else { "them" }
                    ));
                }
                s.push('.');
                // Put back from calls that were not all kept, the graph is a new reading.
                if arm.is_none() && *asked > 0 {
                    s.push_str(
                        " Not every call of it was among the saved replies, so its graph is a new reading and may differ from the one it had before the eval.",
                    );
                }
                s
            }
            Line::EvalNotPutBack { message, next_step } => format!("{message} {next_step}"),
            Line::EvalRun {
                run,
                of,
                arm,
                meaning,
                requirements,
                figures,
                support,
                support_checked,
                traps_hit,
                traps,
                covered,
                scoreable,
                sentences_covered,
                sentences,
                rows,
                claims,
                verified,
                left_out,
                warnings,
                seconds,
                first_word,
                chat_calls,
                chat_in,
                write_in,
                names_found,
                names_missing,
                outcome,
                ending: _,
                delivered,
                unsupported,
                withdrawn,
                not_stated,
                open,
                invented,
                spent,
                all_calls,
                models: _,
                document,
                oriented,
            } => {
                let head = run_head(*run, *of, arm.as_deref());
                if !delivered {
                    return format!(
                        "{head}: no answer ({outcome}); 0 of {scoreable} rows covered, {seconds} s.{}{}\n  {}",
                        document.as_ref().map(document_words).unwrap_or_default(),
                        spent_words(spent, all_calls),
                        oriented.words()
                    );
                }
                let mut s = format!(
                    "{head}: {sentences_covered} of {sentences} sentences covered ({covered} of {scoreable} rows), {}, {}, {left_out} left out, {}, {seconds} s.",
                    plural(*claims, "claim", "claims"),
                    if *verified { "verified" } else { "not verified" },
                    plural(*warnings, "warning", "warnings")
                );
                if let Some(first) = first_word {
                    s.push_str(&format!("\n  First word after {first:.1} s."));
                }
                s.push_str(&format!("\n  {}", sent_words(*chat_calls, *chat_in, *write_in)));
                let missed: Vec<String> = rows
                    .iter()
                    .filter(|r| r.state == "not_covered")
                    .map(|r| format!("{} ({})", r.sentence, r.file))
                    .collect();
                let missed = eval::grouped(&missed);
                if !missed.is_empty() {
                    s.push_str(&format!("\n  Not covered: {}", missed.join(", ")));
                }
                s.push_str(&format!(
                    "\n  Names in the answer: {} of {}",
                    names_found.len(),
                    names_found.len() + names_missing.len()
                ));
                if !names_missing.is_empty() {
                    s.push_str(&format!("; missing: {}", names_missing.join(", ")));
                }
                s.push_str(&eval_measures_words(meaning, figures, traps_hit, *traps));
                s.push_str(&requirements_words(requirements));
                if let Some(d) = document {
                    s.push_str(&document_words(d));
                }
                match support {
                    Some(sup) => s.push_str(&format!("\n  Support: {}", sup.words())),
                    None => s.push_str("\n  Support: not checked."),
                }
                if !support_checked {
                    s.push_str(
                        " No claim counts as supported, so no row, key line or requirement is credited.",
                    );
                }
                s.push_str(&format!(
                    "\n  Unsupported claims: {unsupported} ({left_out} left out by the verifier, {withdrawn} withdrawn when checked, {not_stated} marked by the check as not stated); left open, their check not finished: {open}; invented evidence: {}",
                    invented_words(invented)
                ));
                s.push_str(&spent_words(spent, all_calls));
                s.push_str(&format!("\n  {}", oriented.words()));
                s
            }
            Line::EvalSummary {
                key: _,
                project: _,
                arm,
                runs,
                scoreable,
                sentences,
                covered,
                sentences_covered,
                claims,
                seconds,
                first_word,
                lines,
                made,
                stated,
                figures_cited,
                figures_folder,
                traps_hit,
                traps,
                requirements,
                answered,
                fully,
                requirements_cited,
                requirements_supported,
                requirements_committed,
                unsupported,
                not_stated,
                invented,
                calls,
                tokens,
                cached_calls,
                cached_tokens,
                models,
                support_unchecked,
                written,
                opened_cleanly,
            } => {
                let mut s = format!(
                "{}: sentences covered {:.1} of {sentences} on average (least {}, most {}, deviation {:.1}); rows {:.1} of {scoreable} (least {}, most {}, deviation {:.1}); claims {:.1} ({} to {}); {:.0} s a run ({} to {} s).",
                match arm {
                    Some(a) => format!("Arm {a}, across {}", plural(*runs as usize, "run", "runs")),
                    None => format!("Across {}", plural(*runs as usize, "run", "runs")),
                },
                sentences_covered.mean,
                sentences_covered.min,
                sentences_covered.max,
                sentences_covered.sd,
                covered.mean,
                covered.min,
                covered.max,
                covered.sd,
                claims.mean,
                claims.min,
                claims.max,
                seconds.mean,
                seconds.min,
                seconds.max
            );
                if let Some(f) = first_word {
                    s.push_str(&format!(
                        "\nFirst word after {:.1} s a run ({:.1} to {:.1} s).",
                        f.mean, f.min, f.max
                    ));
                }
                if let (Some(m), Some(st)) = (made, stated) {
                    s.push_str(&format!(
                        "\nBy meaning: key lines made {:.1} of {lines} on average (least {}, most {}, deviation {:.1}); stated {:.1} (least {}, most {}, deviation {:.1}).",
                        m.mean, m.min, m.max, m.sd, st.mean, st.min, st.max, st.sd
                    ));
                }
                if let (Some(c), Some(f)) = (figures_cited, figures_folder) {
                    s.push_str(&format!(
                        "\nFigures in a cited passage {:.0}% on average ({:.0}% to {:.0}%); in the folder {:.0}% ({:.0}% to {:.0}%).",
                        c.mean * 100.0,
                        c.min * 100.0,
                        c.max * 100.0,
                        f.mean * 100.0,
                        f.min * 100.0,
                        f.max * 100.0
                    ));
                }
                if *traps > 0 {
                    s.push_str(&format!(
                        "\nTraps hit {:.1} of {traps} on average ({} to {}).",
                        traps_hit.mean, traps_hit.min, traps_hit.max
                    ));
                }
                if let (Some(su), Some(a), Some(f), Some(c)) =
                    (requirements_supported, answered, fully, requirements_cited)
                {
                    let sp = |x: &eval::Spread| {
                        format!("{:.1} (least {}, most {}, deviation {:.1})", x.mean, x.min, x.max, x.sd)
                    };
                    s.push_str(&format!(
                        "\nRequirements answered by a supported claim {} of {requirements} on average; by any claim {}; fully {}; cited {}",
                        sp(su),
                        sp(a),
                        sp(f),
                        sp(c)
                    ));
                    if let Some(co) = requirements_committed {
                        s.push_str(&format!("; committed {}", sp(co)));
                    }
                    s.push('.');
                }
                s.push_str(&format!(
                    "\nUnsupported claims {:.1} a run on average ({} to {}), {:.1} of them marked by the check; invented evidence {:.1} ({} to {}).",
                    unsupported.mean,
                    unsupported.min,
                    unsupported.max,
                    not_stated.mean,
                    invented.mean,
                    invented.min,
                    invented.max
                ));
                s.push_str(&format!(
                    "\nSpent a run: {:.1} model calls ({} to {}), {:.1} of them from the saved replies; {:.0} tokens ({} to {}), {:.0} of them on saved replies.",
                    calls.mean,
                    calls.min,
                    calls.max,
                    cached_calls.mean,
                    tokens.mean,
                    tokens.min,
                    tokens.max,
                    cached_tokens.mean
                ));
                if let (Some(w), Some(c)) = (written, opened_cleanly) {
                    s.push_str(&format!(
                        "\nThe file was written in {w} of {} and opened cleanly in {c}, read whole in the core with every anchor standing.",
                        plural(*runs as usize, "run", "runs")
                    ));
                }
                if *support_unchecked > 0 {
                    s.push_str(&format!(
                        "\nThe support check did not run in {support_unchecked} of {}, so nothing in {} was credited.",
                        plural(*runs as usize, "run", "runs"),
                        if *support_unchecked == 1 { "it" } else { "them" }
                    ));
                }
                if !models.is_empty() {
                    s.push_str(&format!("\nModels: {}.", eval::routes_words(models)));
                }
                s
            }
            Line::EvalSetSummary {
                set,
                arm,
                tasks,
                totals,
            } => {
                let t = totals;
                let mut s = format!(
                    "The set {set}, {}{} over {}: sentences covered {:.1} of {} on average",
                    arm.as_ref().map_or_else(String::new, |a| format!("arm {a}, ")),
                    plural(t.tasks, "task", "tasks"),
                    plural(t.runs as usize, "run", "runs"),
                    t.sentences_covered,
                    t.sentences
                );
                if let Some(m) = t.said {
                    s.push_str(&format!(
                        "; key lines said, checked or not, {m:.1} of {}",
                        t.lines
                    ));
                }
                if let Some(m) = t.made {
                    s.push_str(&format!("; key lines made {m:.1} of {}", t.lines));
                }
                if let Some(a) = t.requirements_supported {
                    s.push_str(&format!(
                        "; requirements answered by a supported claim {a:.1} of {}",
                        t.requirements
                    ));
                }
                if t.written > 0 {
                    s.push_str(&format!(
                        "; files opening cleanly {} of {} written",
                        t.opened_cleanly, t.written
                    ));
                }
                s.push_str(&format!(
                    "; unsupported claims {:.1} and invented evidence {:.1} a run, added over the tasks.",
                    t.unsupported, t.invented
                ));
                if t.support_unchecked > 0 {
                    s.push_str(&format!(
                        "\nThe support check did not run in {} of them, so nothing in {} was credited.",
                        plural(t.support_unchecked as usize, "run", "runs"),
                        if t.support_unchecked == 1 { "it" } else { "them" }
                    ));
                }
                s.push_str(&format!(
                    "\nSpent in all: {}, {} from the saved replies; {} tokens, {} on saved replies; {} s.",
                    plural(t.spent.calls as usize, "model call", "model calls"),
                    t.spent.cached,
                    t.spent.tokens,
                    t.spent.cached_tokens,
                    t.seconds
                ));
                for task in tasks {
                    s.push_str(&format!(
                        "\n  {} ({}): sentences covered {:.1} of {}",
                        task.key, task.project, task.sentences_covered, task.sentences
                    ));
                    if let Some(m) = task.said {
                        s.push_str(&format!(", said {m:.1} of {}", task.lines));
                    }
                    if let Some(m) = task.made {
                        s.push_str(&format!(", key lines made {m:.1} of {}", task.lines));
                    }
                    if let Some(a) = task.requirements_supported {
                        s.push_str(&format!(
                            ", requirements answered by a supported claim {a:.1} of {}",
                            task.requirements
                        ));
                    }
                    s.push_str(&format!(
                        ", unsupported {:.1}, invented {:.1}, {} calls, {} tokens",
                        task.unsupported, task.invented, task.spent.calls, task.spent.tokens
                    ));
                }
                if !t.models.is_empty() {
                    s.push_str(&format!("\nModels: {}.", eval::routes_words(&t.models)));
                }
                s
            }
            Line::EvalArms { a, b, runs } => format!(
                "Paired runs: arm A ({}) against arm B ({}), {} a task on each, {}.",
                a.words(),
                b.words(),
                plural(*runs as usize, "run", "runs"),
                // An arm that names how the project is read has it read once, for all its runs (S046).
                if b.passes.is_some() {
                    "arm A's asked first, then arm B's, the project read for each as the arm reads it"
                } else {
                    "asked in turn"
                }
            ),
            Line::EvalNoise {
                key,
                runs,
                floor,
                kept,
            } => {
                let parts: Vec<String> = eval::MEASURES
                    .iter()
                    .filter_map(|(name, words)| {
                        let f = floor.get(*name)?;
                        let at = |i: usize| {
                            runs.get(i)
                                .and_then(|m| m.get(*name))
                                .map_or_else(|| "-".to_string(), |v| measure_value(name, *v))
                        };
                        Some(format!(
                            "{words} {} ({} and {})",
                            measure_value(name, *f),
                            at(0),
                            at(1)
                        ))
                    })
                    .collect();
                let mut s = format!(
                    "The noise floor of {key}, how far two runs of the same harness came apart: {}.",
                    if parts.is_empty() {
                        "no measure both runs took".to_string()
                    } else {
                        parts.join("; ")
                    }
                );
                match kept {
                    Ok(path) => s.push_str(&format!(
                        "\nIt is kept in {path}; paired runs of the task read it until its key changes."
                    )),
                    Err(why) => s.push_str(&format!("\nIt was not kept: {why}.")),
                }
                s
            }
            Line::EvalPairs {
                key,
                a,
                b,
                compared,
                cost,
                floor,
                floor_models,
                floor_arm,
            } => {
                let mut s = format!(
                    "Arm B ({}) against arm A ({}) on {key}, ",
                    b.words(),
                    a.words()
                );
                match floor {
                    Ok(date) => s.push_str(&format!(
                        "each difference read against the noise floor measured on {date}:"
                    )),
                    Err(why) => s.push_str(&format!(
                        "no difference marked: {why}; run `harness eval --noise` over the task to measure it first:"
                    )),
                }
                for c in compared.iter().chain(cost) {
                    let sp = |x: &eval::Spread| {
                        format!(
                            "{} ({} to {})",
                            measure_value(&c.measure, x.mean),
                            measure_value(&c.measure, x.min),
                            measure_value(&c.measure, x.max)
                        )
                    };
                    let diff = if eval::is_share(&c.measure) {
                        format!("{:+.0}%", c.difference * 100.0)
                    } else {
                        format!("{:+.1}", c.difference)
                    };
                    let marked = match (c.mark, c.floor) {
                        (eval::Mark::Within, Some(f)) => {
                            format!(", within the floor of {}", measure_value(&c.measure, f))
                        }
                        (eval::Mark::Beyond, Some(f)) => {
                            format!(", beyond the floor of {}", measure_value(&c.measure, f))
                        }
                        _ if floor.is_ok() => ", no floor for it".to_string(),
                        _ => String::new(),
                    };
                    s.push_str(&format!(
                        "\n  {}: A {}, B {}; difference {diff}{marked}",
                        eval::measure_words(&c.measure),
                        sp(&c.a),
                        sp(&c.b)
                    ));
                }
                if compared.is_empty() {
                    s.push_str("\n  No measure was taken on both arms.");
                }
                // Invented evidence must be none on either arm (S092, S054): an arm that invented any is
                // said in so many words, whatever its other scores.
                if let Some(c) = compared.iter().find(|c| c.measure == "invented") {
                    for (name, x) in [("A", &c.a), ("B", &c.b)] {
                        if x.max > 0.0 {
                            s.push_str(&format!(
                                "\nArm {name} invented evidence, as much as {} in a run: it must be none.",
                                measure_value("invented", x.max)
                            ));
                        }
                    }
                }
                if let Some(models) = floor_models {
                    s.push_str(&format!(
                        "\nThe floor was measured on other models: {}.",
                        eval::routes_words(models)
                    ));
                }
                if let Some(measured) = floor_arm {
                    s.push_str(&format!(
                        "\nThe floor was measured with {}, not with arm A's {}.",
                        measured.words(),
                        a.words()
                    ));
                }
                s
            }
            Line::EvalLog {
                path,
                scores_only: None,
            } => format!("The results are kept in {path}."),
            Line::EvalLog {
                path,
                scores_only: Some(why),
            } => format!(
                "The results are kept in {path}, their scores only, with no question, quote or name, since {why}."
            ),
            Line::EvalLogNotKept { words } => format!("The results were not kept: {words}."),
            Line::Slots {
                file,
                reading,
                slots,
                decided_by,
                system_one_only_slots,
                rules_only_slots,
                questions,
                matched,
            } => {
                let mut s = format!(
                    "{file}: read as {}, {}, its questions called by {decided_by}{}",
                    match reading {
                        cc_office::Reading::Form => "a form",
                        cc_office::Reading::Template => "a template, by its sections",
                    },
                    plural(slots.len(), "slot", "slots"),
                    if slots.is_empty() { "." } else { ":" }
                );
                let found: std::collections::BTreeMap<String, Vec<(String, f64)>> = match matched {
                    Some(Ok((m, _))) => m
                        .iter()
                        .map(|x| (x.section.clone(), x.requirements.clone()))
                        .collect(),
                    _ => Default::default(),
                };
                for (i, slot) in slots.iter().enumerate() {
                    let kind = match slot.kind {
                        cc_office::SlotKind::ContentControl => "content control",
                        cc_office::SlotKind::Placeholder => "placeholder",
                        cc_office::SlotKind::EmptyCell => "empty cell",
                        cc_office::SlotKind::CellAfterQuestion => "question in a cell",
                        cc_office::SlotKind::SpaceAfterQuestion => "question, then space",
                        cc_office::SlotKind::Section => "section",
                    };
                    let words = slot.existing.split_whitespace().count();
                    let label: String = slot.label.chars().take(140).collect();
                    s.push_str(&format!(
                        "\n  {}. [{kind}] {label}{}",
                        i + 1,
                        if slot.label.chars().count() > 140 { "..." } else { "" }
                    ));
                    if let Some(l) = &slot.limit {
                        s.push_str(&format!(" (limit: {l})"));
                    }
                    s.push_str(&if words == 0 {
                        "; empty".to_string()
                    } else {
                        format!("; holds {}", plural(words, "word", "words"))
                    });
                    if let Some(rs) = found.get(&slot.label) {
                        let rs: Vec<String> =
                            rs.iter().map(|(n, p)| format!("{n} ({p:.2})")).collect();
                        s.push_str(&if rs.is_empty() {
                            "; answers no requirement".to_string()
                        } else {
                            format!("; answers requirements {}", rs.join(", "))
                        });
                    }
                }
                let cut = |v: &[String]| {
                    v.iter()
                        .map(|x| format!("\"{}\"", x.chars().take(90).collect::<String>()))
                        .collect::<Vec<_>>()
                        .join("; ")
                };
                if !system_one_only_slots.is_empty() {
                    s.push_str(&format!(
                        "\nSlots the rules alone would not find: {}",
                        cut(system_one_only_slots)
                    ));
                }
                if !rules_only_slots.is_empty() {
                    s.push_str(&format!(
                        "\nSlots only the rules find: {}",
                        cut(rules_only_slots)
                    ));
                }
                if let Some(Ok((_, missing))) = matched
                    && !missing.is_empty()
                {
                    s.push_str(&format!(
                        "\nRequirements no section answers: {}.",
                        missing.join(", ")
                    ));
                }
                if let Some(Err(why)) = matched {
                    s.push_str(&format!("\nSections not matched to requirements: {why}."));
                }
                match questions {
                    Ok(q) => {
                        s.push_str(&format!(
                            "\nIs it a question to answer? {} and the rules agree on {} of {} paragraphs ({} questions, {} not).",
                            q.model,
                            q.both + q.neither,
                            q.paragraphs,
                            q.both,
                            q.neither
                        ));
                        if !q.system_one_only.is_empty() {
                            s.push_str(&format!(
                                "\n  Only System One: {}",
                                cut(&q.system_one_only)
                            ));
                        }
                        if !q.rules_only.is_empty() {
                            s.push_str(&format!("\n  Only the rules: {}", cut(&q.rules_only)));
                        }
                    }
                    Err(why) => s.push_str(&format!("\nSystem One was not asked: {why}.")),
                }
                s
            }
            Line::FillStart {
                file,
                reading,
                slots,
                to_ask,
                decided_by,
            } => format!(
                "Filling {file}: read as {}, {}, its questions called by {decided_by}; {to_ask} to ask.",
                match reading {
                    cc_office::Reading::Form => "a form",
                    cc_office::Reading::Template => "a template",
                },
                plural(*slots, "slot", "slots")
            ),
            Line::FillSlot {
                n,
                of,
                label,
                claims,
                words,
                left_out,
                empty,
                seconds,
            } => {
                let label: String = label.chars().take(90).collect();
                let mut s = match empty {
                    Some(why) => format!("Slot {n} of {of}, {label}: left empty, {why} ({seconds} s)."),
                    None => format!(
                        "Slot {n} of {of}, {label}: {}, {}, {seconds} s.",
                        plural(*claims, "claim", "claims"),
                        plural(*words, "word", "words")
                    ),
                };
                if !left_out.is_empty() {
                    s.push_str(&format!(
                        "\n  Left out: {}",
                        left_out
                            .iter()
                            .map(|x| x.chars().take(140).collect::<String>())
                            .collect::<Vec<_>>()
                            .join("; ")
                    ));
                }
                s
            }
            Line::Filled {
                file,
                answered,
                anchors,
                left_empty,
                kept,
            } => {
                let mut s = format!(
                    "Filled {} with {} anchored to their sources; written to {file}",
                    plural(*answered, "slot", "slots"),
                    plural(*anchors, "claim", "claims")
                );
                if *left_empty > 0 {
                    s.push_str(&format!(
                        "\n{} left empty, each with a comment saying what is missing.",
                        plural(*left_empty, "slot", "slots")
                    ));
                }
                if *kept > 0 {
                    s.push_str(&format!(
                        "\n{} held an answer already and were kept as they were.",
                        plural(*kept, "slot", "slots")
                    ));
                }
                s
            }
            Line::EvalResponse {
                file,
                passages,
                anchored,
                supported,
                meaning,
                requirements,
                check,
                seconds,
            } => {
                let mut s = format!(
                    "Scored {file}: {}, {} of them claims the app anchored, {supported} still standing, {seconds} s.",
                    plural(*passages, "passage", "passages"),
                    anchored
                );
                if let Ok(m) = meaning {
                    s.push_str(&format!(
                        "\n  By meaning, over its {}: {} of {} key lines made, {} stated.",
                        plural(*supported, "supported claim", "supported claims"),
                        m.made,
                        m.lines,
                        m.stated
                    ));
                }
                s.push_str(&requirements_words(requirements));
                s.push_str(&format!("\n  The file: {}.", eval::file_check_words(check)));
                s
            }
            Line::Drafted {
                file,
                title,
                claims,
                sources,
                caveats,
                unanchored,
            } => {
                let mut s = format!(
                    "Drafted \"{title}\": {}, each anchored to its sources ({}), and {}.\nWritten to {file}",
                    plural(*claims, "claim", "claims"),
                    plural(*sources, "source span", "source spans"),
                    plural(*caveats, "caveat", "caveats")
                );
                if *unanchored > 0 {
                    s.push_str(&format!(
                        "\n{} could not be anchored, because their sources are gone; they are listed as caveats.",
                        plural(*unanchored, "claim", "claims")
                    ));
                }
                s
            }
            Line::Error {
                message, next_step, ..
            } => format!("{message}\n{next_step}"),
        }
    }
}

/// The head of a run's line: "Run 2 of 4", and its arm in a paired eval (S093): "Run 2 of 4, arm B".
/// How a project is read, in the person's words: "one pass" or "two passes".
fn passes_words(passes: &str) -> &'static str {
    if passes == "two" {
        "two passes"
    } else {
        "one pass"
    }
}

fn run_head(run: u32, of: u32, arm: Option<&str>) -> String {
    match arm {
        Some(a) => format!("Run {run} of {of}, arm {a}"),
        None => format!("Run {run} of {of}"),
    }
}

/// A measure's value as said: a share of figures as a percentage, any other to one place (S093).
fn measure_value(name: &str, v: f64) -> String {
    if eval::is_share(name) {
        format!("{:.0}%", v * 100.0)
    } else {
        format!("{v:.1}")
    }
}

/// The requirement check of one response, in words (S095).
fn requirements_words(r: &Option<Result<eval::Requirements, String>>) -> String {
    match r {
        None => String::new(),
        Some(Err(why)) => format!("\n  Requirements: not checked ({why})"),
        Some(Ok(r)) => {
            // The score is the requirements a supported claim answers (S092); beneath it, those any claim
            // answers and a cited claim answers (S095).
            let mut s = match r.supported {
                Some(n) => format!(
                    "\n  Requirements answered by a supported claim: {n} of {}",
                    r.total
                ),
                None => format!(
                    "\n  Requirements answered by a supported claim: none of {}, the support check not having run",
                    r.total
                ),
            };
            s.push_str(&format!(
                "; by any claim {} ({} fully), cited {}",
                r.answered, r.fully, r.cited
            ));
            match r.committed {
                Some(n) => s.push_str(&format!(", committed {n}")),
                None => s.push_str(", committed not checked"),
            }
            if r.limited > 0 {
                s.push_str(&format!(
                    ", within the buyer's limit {} of {}",
                    r.within, r.limited
                ));
            }
            if !r.not_answered.is_empty() {
                s.push_str(&format!("; not answered: {}", r.not_answered.join(", ")));
            }
            s
        }
    }
}

/// The evidence a run invented, in words: "none", or what it was (S092).
fn invented_words(invented: &eval::Invented) -> String {
    if invented.count() == 0 {
        return "none".into();
    }
    let mut parts = Vec::new();
    if !invented.figures.is_empty() {
        parts.push(format!(
            "{} found nowhere ({})",
            plural(invented.figures.len(), "figure", "figures"),
            invented.figures.join(", ")
        ));
    }
    if !invented.sources.is_empty() {
        parts.push(format!(
            "{} the run was never shown or that is no source ({})",
            plural(invented.sources.len(), "citation", "citations"),
            invented.sources.join(", ")
        ));
    }
    format!("{}: {}", invented.count(), parts.join("; "))
}

/// What a run spent, in words (S092).
fn spent_words(spent: &cc_core::Meter, all: &CallCounts) -> String {
    format!(
        "\n  Spent: {} in the run, {} from the saved replies; {} tokens, {} on saved replies; {} s of model time. With its checks, {} asked of a host and {} answered from the saved replies.",
        plural(spent.calls as usize, "model call", "model calls"),
        spent.cached,
        spent.tokens,
        spent.cached_tokens,
        spent.millis / 1000,
        plural(all.asked as usize, "call", "calls"),
        all.answered
    )
}

/// The meaning check, the figure check and the traps of one run, in words (S135).
fn eval_measures_words(
    meaning: &Result<eval::Meaning, String>,
    figures: &eval::FigureCheck,
    traps_hit: &[String],
    traps: usize,
) -> String {
    let mut s = match meaning {
        Ok(m) => {
            let mut s = format!(
                "\n  By meaning ({}): {} of {} key lines made, {} stated",
                m.model, m.made, m.lines, m.stated
            );
            if !m.not_made.is_empty() {
                s.push_str(&format!("; not made: {}", m.not_made.join(", ")));
            }
            s
        }
        Err(why) => format!("\n  By meaning: not checked, {why}"),
    };
    if figures.figures == 0 {
        s.push_str("\n  Figures: none to check");
    } else {
        s.push_str(&format!(
            "\n  Figures: {} of {} in a cited passage, {} in the folder",
            figures.in_cited, figures.figures, figures.in_folder
        ));
        if !figures.nowhere.is_empty() {
            s.push_str(&format!(
                "; found nowhere (invented or computed): {}",
                figures.nowhere.join(", ")
            ));
        }
    }
    if traps > 0 {
        if traps_hit.is_empty() {
            s.push_str(&format!("\n  Traps: none of {traps} hit"));
        } else {
            s.push_str(&format!(
                "\n  Traps: {} of {traps} hit: {}",
                traps_hit.len(),
                traps_hit.join("; ")
            ));
        }
    }
    s
}

/// Model calls asked of a host, and answered from the saved replies (S092).
#[derive(Debug, Clone, Copy, Default, Serialize)]
struct CallCounts {
    asked: u64,
    answered: u64,
}

/// One key row's result in a run.
#[derive(Debug, Serialize)]
struct EvalRow {
    sentence: String,
    file: String,
    /// `covered`, `not_covered`, `file_not_read` or `quote_not_found`.
    state: &'static str,
}

fn frame_words(frame: &Frame, model: Option<&str>) -> String {
    match frame {
        Frame::StepStarted { role, words, .. } => match (role, model) {
            (Some(r), Some(m)) => format!("{words} ({}: {m})", pool_role(*r).words()),
            (Some(r), None) => format!("{words} ({})", pool_role(*r).words()),
            (None, _) => words.clone(),
        },
        Frame::Token { .. } | Frame::Thinking { .. } => String::new(),
        Frame::ToolCalled { name, summary, .. } => format!("  {name} {summary}"),
        // A lookup that failed (S251): the command names the call as it names every call.
        Frame::ToolFailed {
            name, summary, why, ..
        } => format!("  Couldn't look up {name}({summary}): {why}."),
        Frame::ApprovalNeeded { tool, words, .. } => format!("  {tool} needs approval: {words}"),
        Frame::Verified {
            supported,
            unsupported,
            ..
        } => cited_words(*supported, *unsupported),
        Frame::NotAsked { words, .. } => format!("  {words}."),
        Frame::FromCache { .. } => "  answered from the cache".into(),
        Frame::Moved { words, .. } | Frame::Noted { words } => format!("  {words}"),
        // A file a tool changed (S070): what happened to it, then its diff.
        Frame::Changed { change, .. } => {
            let did = match (&change.before, &change.after) {
                (None, _) => "created",
                (Some(_), None) => "deleted",
                (Some(_), Some(_)) => "changed",
            };
            let mut words = format!("  {did} {} (change {})", change.path, change.id);
            for line in change.diff.lines() {
                words.push_str("\n    ");
                words.push_str(line);
            }
            words
        }
        Frame::Ended { words, .. } => words.clone(),
    }
}

fn answer_words(a: &AnswerReport) -> String {
    let mut s = String::from("\nAnswer\n");
    for (i, c) in a.claims.iter().enumerate() {
        let marks: String = c
            .citations
            .iter()
            .map(|x| format!("[{}]", x.number))
            .collect();
        s.push_str(&format!("{}. {} {marks}\n", i + 1, c.text));
        if let Some(why) = c.support.as_ref().or(c.open.as_ref()) {
            s.push_str(&format!("   {why}\n"));
        }
    }
    // A span cited by two claims keeps one number, and is listed once.
    let mut cites: Vec<_> = a.claims.iter().flat_map(|c| c.citations.iter()).collect();
    cites.sort_by_key(|c| c.number);
    cites.dedup_by_key(|c| c.number);
    if !cites.is_empty() {
        s.push_str("\nSources\n");
        for c in cites {
            // A passage the support check found, which the run was not shown, says so (ADR 0076).
            let found = if c.handle == cc_app::FOUND_BY_CHECK {
                " (found by the support check)"
            } else {
                ""
            };
            // A workbook's cell or a PDF's page, as a person cites it; else the characters (S144).
            let place = c
                .place
                .clone()
                .unwrap_or_else(|| format!("characters {}-{}", c.start, c.end));
            s.push_str(&format!(
                "[{}] {}, {place}{found}: \"{}\"\n",
                c.number,
                c.document,
                c.snippet.split_whitespace().collect::<Vec<_>>().join(" ")
            ));
        }
    }
    if !a.caveats.is_empty() {
        s.push_str("\nCaveats\n");
        for c in &a.caveats {
            s.push_str(&format!("- {c}\n"));
        }
    }
    s.push_str(&format!("\n{}\n", a.verdict));
    if !a.warnings.is_empty() {
        s.push_str("Warnings\n");
        for w in &a.warnings {
            s.push_str(&format!("- {w}\n"));
        }
    }
    if let Some(support) = &a.support {
        s.push_str(&format!("{}\n", support.words()));
    }
    s.push_str(&a.reading);
    if let Some(settings) = &a.settings {
        s.push_str(&format!("\n\n{}", ran_with_words(settings)));
    }
    // How far the folder was read (S446): what the answer could draw on, and what it could not.
    if !a.coverage.is_empty() {
        s.push_str("\n\nHow far the folder is read");
        for line in &a.coverage {
            s.push_str(&format!("\n- {line}"));
        }
    }
    s
}

/// The settings and models a map or an answer worked with (S401), a line each.
fn ran_with_words(settings: &cc_app::Effective) -> String {
    std::iter::once("Ran with".to_string())
        .chain(settings.lines().into_iter().map(|line| format!("- {line}")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn model_words(
    name: &str,
    kind: &ModelKind,
    abilities: &Option<Abilities>,
    fits: &[Role],
) -> String {
    match kind {
        ModelKind::Chat => match abilities {
            None => "chat model, not measured yet".into(),
            Some(a) => {
                let mut s = format!(
                    "chat model: thinks {}, structured outputs {}, tool calls {}, reads {} tokens",
                    yes_no(a.think),
                    yes_no(a.format_schemas),
                    yes_no(a.tool_calls),
                    a.context_length
                );
                if let Some(ms) = a.first_token_ms {
                    s.push_str(&format!(", first output after {ms} ms"));
                }
                if let Some(t) = a.tokens_per_second {
                    s.push_str(&format!(", {t:.1} tokens a second"));
                }
                if a.parallel_slots > 1 {
                    s.push_str(&format!(", {} calls at once", a.parallel_slots));
                }
                if fits.is_empty() {
                    s.push_str("; fits no role yet");
                } else {
                    let roles: Vec<&str> = fits.iter().map(|r| r.words()).collect();
                    s.push_str(&format!("; fits: {}", roles.join(", ")));
                }
                s
            }
        },
        ModelKind::SystemOne => {
            format!(
                "System One decision model: answers choices, yes or no and scores, not chat; {}",
                cc_app::decision_words(name)
            )
        }
        ModelKind::Embedding => {
            "embedding model: the app makes its own embeddings, so it is not used".into()
        }
        ModelKind::Other(caps) if caps.is_empty() => "not a chat model".into(),
        ModelKind::Other(caps) => format!("not a chat model (it offers {})", caps.join(", ")),
    }
}

/// Runs the command as a person's own run of `harness` does, which is all the program's `main` does once
/// it is not a worker: over the app's own data folder unless `--data-dir` names another, a secret asked
/// for on standard input, and each mapped file read in the parser worker, this program started again in
/// the sandbox (S042). `keychain` is the system's there, and `hardware` its hardware key, if it has one.
pub fn run_for_person<I, T>(
    args: I,
    keychain: &dyn cc_keychain::Keychain,
    hardware: Option<&dyn cc_keychain::HardwareKey>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    // A pasted or piped secret (a host's API key, a Tailscale auth key, a recovery code, an export's
    // passphrase): one line of standard input, asked for on a terminal.
    let read_secret = || -> std::io::Result<String> {
        use std::io::{BufRead, IsTerminal};
        let stdin = std::io::stdin();
        if stdin.is_terminal() {
            eprint!("Paste the key, code or passphrase, then press Return: ");
            std::io::stderr().flush()?;
        }
        let mut line = String::new();
        stdin.lock().read_line(&mut line)?;
        Ok(line)
    };
    let env = Env {
        keychain,
        hardware,
        default_data_dir: default_data_dir(),
        read_secret: &read_secret,
        parse_in_worker: true,
        tailnet: None,
        deep_map: false,
    };
    run(args, &env, out, err)
}

/// Runs the command with `args` (the first is the program's name) and returns its exit code.
pub fn run<I, T>(args: I, env: &Env<'_>, out: &mut dyn Write, err: &mut dyn Write) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let args = match Args::try_parse_from(args) {
        Ok(a) => a,
        Err(e) => {
            // Help goes to the output and is no failure; a command not understood goes to errors.
            let text = e.render().to_string();
            if e.use_stderr() {
                let _ = write!(err, "{text}");
                return EXIT_USAGE;
            }
            let _ = write!(out, "{text}");
            return EXIT_OK;
        }
    };
    let json = args.json;
    let result = if args.version {
        emit(
            out,
            &Line::Version {
                name: "harness",
                version: env!("CARGO_PKG_VERSION"),
            },
            json,
        );
        Ok(EXIT_OK)
    } else {
        match &args.action {
            None => {
                let _ = write!(err, "{}", Args::command().render_help());
                return EXIT_USAGE;
            }
            Some(action) => perform(action, &args, env, &mut |l: Line| emit(out, &l, json)),
        }
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            let entry = e.entry();
            let line = Line::Error {
                problem: entry.problem,
                message: entry.message,
                next_step: entry.next_step,
            };
            if json {
                emit(out, &line, json);
            } else {
                emit(err, &line, json);
            }
            EXIT_FAILED
        }
    }
}

/// `harness addon` (S074): an add-on read, installed or listed, through the app as the window would.
fn addon(app: &App, action: &AddonAction, say: &mut dyn FnMut(Line)) -> Result<u8, HarnessError> {
    match action {
        AddonAction::Inspect { source } => {
            let staged = block_on(app.stage_addon(source))??;
            say(addon_shown(&staged, source));
        }
        AddonAction::Install {
            source,
            approve,
            hosts,
            short,
        } => {
            let staged = block_on(app.stage_addon(source))??;
            let approval = cc_app::addons::Approval {
                content: approve.trim().to_ascii_lowercase(),
                hosts: hosts
                    .iter()
                    .map(|h| h.trim().to_ascii_lowercase())
                    .collect(),
                short: short.clone(),
            };
            let r = app.install_addon(&staged, &approval)?;
            say(Line::AddonInstalled {
                name: r.name,
                version: r.version,
                pin: r.pin,
                folder: r.folder.display().to_string(),
                files: r.files,
            });
        }
        AddonAction::List => {
            let all = app.addons()?;
            if all.is_empty() {
                say(Line::NoAddons);
            }
            for r in all {
                say(Line::AddonListed {
                    name: r.name,
                    addon: r.kind,
                    version: r.version,
                    pin: r.pin,
                    folder: r.folder.display().to_string(),
                    hosts: r.hosts,
                    tools: r.tools.len(),
                });
            }
        }
        AddonAction::On { name, project, pin } => {
            let p = find(app, project)?;
            let on = app.set_skill_on(&p.id, name, pin.as_deref(), true)?;
            say(Line::SkillsOn {
                project: p.name,
                skills: on.into_iter().map(|s| s.name).collect(),
            });
        }
        AddonAction::Off { name, project } => {
            let p = find(app, project)?;
            let on = app.set_skill_on(&p.id, name, None, false)?;
            say(Line::SkillsOn {
                project: p.name,
                skills: on.into_iter().map(|s| s.name).collect(),
            });
        }
        AddonAction::Review {
            name,
            pin,
            tools,
            approve,
        } => {
            let unread = |why: String| HarnessError::ToolListUnread {
                path: tools.clone(),
                why,
            };
            let text = std::fs::read_to_string(tools).map_err(|e| unread(e.to_string()))?;
            let answer: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| unread(format!("it is not JSON: {e}")))?;
            for hash in approve {
                let r = app.approve_addon_tool(name, pin.as_deref(), answer.clone(), hash)?;
                say(Line::AddonToolApproved {
                    addon: r.name,
                    hash: hash.trim().to_ascii_lowercase(),
                });
            }
            let (record, listing) = app.addon_tools_listed(name, pin.as_deref(), answer)?;
            let shown = tools.display().to_string();
            for r in listing.reviews {
                let approve = (!r.on() && r.state != cc_app::addons::AddonToolState::Gone)
                    .then_some(r.hash.as_ref())
                    .flatten()
                    .map(|h| {
                        format!(
                            "harness addon review {} --pin {} --tools {} --approve {h}",
                            record.name,
                            record.pin,
                            shell_word(&shown)
                        )
                    });
                say(Line::AddonToolReviewed {
                    addon: record.name.clone(),
                    on: r.on(),
                    tool: r.name,
                    state: r.state,
                    hash: r.hash,
                    diff: r.diff,
                    approve,
                });
            }
        }
    }
    Ok(EXIT_OK)
}

/// `s` as one word of a shell command: as it is where nothing in it needs quoting, else in single quotes.
fn shell_word(s: &str) -> String {
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-:#+@".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn addon_shown(staged: &cc_app::addons::StagedAddon, given: &str) -> Line {
    let i = &staged.inspection;
    let mut install = format!(
        "harness addon install {} --approve {}",
        shell_word(given.trim()),
        i.content
    );
    for h in &i.hosts {
        install.push_str(&format!(" --host {h}"));
    }
    let skill = i.skill.as_ref();
    if let Some(o) = skill.and_then(|v| v.offered.as_ref()) {
        install.push_str(&format!(" --short {}", shell_word(o)));
    }
    Line::Addon {
        name: i.name.clone(),
        addon: i.kind,
        version: i.version.clone(),
        source: staged.source.words(),
        description: i.description.clone(),
        hosts: i.hosts.clone(),
        tools: i
            .tools
            .iter()
            .map(|t| AddonToolLine {
                name: t.name.clone(),
                description: t.description.clone(),
                class: match t.class {
                    cc_app::ApprovalClass::C => "c",
                    _ => "b",
                },
                asks: match t.class {
                    cc_app::ApprovalClass::C => "asks every time, in the app's own dialog",
                    _ => "asks every time",
                },
                hash: t.hash.clone(),
                script: i.kind == cc_app::addons::AddonKind::Skill,
            })
            .collect(),
        scripts: i.scripts.clone(),
        files: i.files.clone(),
        bytes: i.bytes,
        content: i.content.clone(),
        not_used: i.not_used.clone(),
        catalogue: skill.and_then(|v| v.short.clone()),
        offered: skill.and_then(|v| v.offered.clone()),
        not_honoured: skill.map(|v| v.not_honoured.clone()).unwrap_or_default(),
        install,
    }
}

/// Checks a skill's folder as its install does (S077): everything it found at once, and exit 1 on any
/// problem.
fn check_skill(dir: &Path, say: &mut dyn FnMut(Line)) -> u8 {
    let c = cc_app::addons::check_skill(dir);
    let code = if c.passes() { EXIT_OK } else { EXIT_FAILED };
    say(Line::SkillChecked {
        dir: dir.display().to_string(),
        name: c.name,
        problems: c.problems,
        honoured: c.honoured,
        catalogue: c.short,
        offered: c.offered,
        not_honoured: c.not_honoured,
        not_used: c.not_used,
        scripts: c.scripts,
        references: c.references,
        files: c.files,
        content: c.content,
    });
    code
}

fn emit(to: &mut dyn Write, line: &Line, json: bool) {
    let text = if json {
        // A `Line` holds only strings, numbers, plain enums and maps keyed by strings, which always
        // serialise.
        serde_json::to_string(line).unwrap_or_else(|e| unreachable!("a line serialises: {e}"))
    } else {
        line.plain()
    };
    // A frame with nothing to say in plain text (a streamed token) prints nothing.
    if text.is_empty() {
        return;
    }
    let _ = writeln!(to, "{text}");
    let _ = to.flush();
}

/// Checks a module's folder as the app checks each module it loads (S116): every problem, then their
/// count, and exit 1; or that it passes.
fn check_module(dir: &Path, say: &mut dyn FnMut(Line)) -> u8 {
    match cc_app::modules::check(dir) {
        Ok(m) => {
            say(Line::ModuleChecked {
                id: m.id,
                version: m.version,
                tier: m.tier.letter(),
                title: m.title,
            });
            EXIT_OK
        }
        Err(problems) => {
            let n = problems.len();
            for p in problems {
                say(Line::ModuleProblem {
                    field: p.field,
                    words: p.words,
                });
            }
            say(Line::ModuleRefused {
                dir: dir.display().to_string(),
                problems: n,
            });
            EXIT_FAILED
        }
    }
}

/// The modules an angle file is checked against when no folder is given (S121): those that load here,
/// the app's own and those added to the data folder, when there is one.
fn added_modules(args: &Args, env: &Env<'_>) -> cc_app::modules::Modules {
    match args
        .data_dir
        .clone()
        .or_else(|| env.default_data_dir.clone())
    {
        Some(root) => {
            cc_app::modules::Modules::new(cc_store::DataDir::new(root).added_modules(), tier_b())
        }
        None => cc_app::modules::Modules::carried().with_code(tier_b()),
    }
}

/// Every problem a validator found, then their count, and exit 1 (S121).
fn refused(
    what: &'static str,
    path: &Path,
    problems: Vec<cc_app::modules::Problem>,
    say: &mut dyn FnMut(Line),
) -> u8 {
    let n = problems.len();
    for p in problems {
        say(Line::CheckProblem {
            field: p.field,
            words: p.words,
        });
    }
    say(Line::CheckRefused {
        what,
        path: path.display().to_string(),
        problems: n,
    });
    EXIT_FAILED
}

/// Checks an angle file (S121).
fn check_angle(
    file: &Path,
    module: Option<&Path>,
    modules: &cc_app::modules::Modules,
    say: &mut dyn FnMut(Line),
) -> u8 {
    match cc_app::angles::check_file(file, module, modules) {
        Ok(a) => {
            say(Line::AngleChecked {
                file: file.display().to_string(),
                id: a.id,
                handle: a.handle,
                over: a.over,
            });
            EXIT_OK
        }
        Err(problems) => refused("angle", file, problems, say),
    }
}

/// Checks a document type's folder (S121).
fn check_document_type(dir: &Path, say: &mut dyn FnMut(Line)) -> u8 {
    match cc_app::doc_types::check_folder(dir) {
        Ok(c) => {
            say(Line::DocumentTypeChecked {
                dir: dir.display().to_string(),
                name: c.entry.name,
                fields: c.entry.fields.len(),
                template: c.template.map(|(name, _)| name),
            });
            EXIT_OK
        }
        Err(problems) => refused("document type", dir, problems, say),
    }
}

/// What the add-host check found (S121): the host and its models, or why the app would not add it.
fn say_host_check(c: &cc_models::HostCheck, say: &mut dyn FnMut(Line)) -> u8 {
    let v = &c.view;
    if let Some(id) = &c.in_pool {
        say(Line::HostInPool {
            address: v.base_url.clone(),
            id: id.clone(),
        });
        return EXIT_FAILED;
    }
    if let Some(why) = &v.problem {
        let at = Path::new(&v.base_url);
        return refused(
            "model host",
            at,
            vec![cc_app::modules::Problem {
                field: v.base_url.clone(),
                words: why.clone(),
            }],
            say,
        );
    }
    say(Line::HostChecked {
        address: v.base_url.clone(),
        version: v.version.clone().unwrap_or_default(),
        models: v.models.len(),
    });
    for m in &v.models {
        say(Line::HostModel {
            name: m.name.clone(),
            size: m.size,
            digest: m.digest.clone(),
            loaded: m.loaded,
        });
    }
    EXIT_OK
}

/// The tier B module crates this build compiles in, each registered under its module's id (S117): only
/// a composition root names one. None ships yet, so a tier B manifest is installed but off.
pub fn tier_b() -> cc_app::modules::Registry {
    cc_app::modules::Registry::new()
}

/// Runs async work on a runtime of this thread: the host registry's futures stay on one thread.
fn block_on<F: std::future::Future>(f: F) -> Result<F::Output, HarnessError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| HarnessError::Runtime(e.to_string()))?;
    Ok(rt.block_on(f))
}

/// `harness types` (S120).
fn types(app: &App, action: &TypesAction, say: &mut dyn FnMut(Line)) -> Result<(), HarnessError> {
    use cc_app::doc_types as dt;
    let line = |t: &dt::DocumentType, held: bool, update: bool| Line::DocumentType {
        id: t.id.clone(),
        name: t.name.clone(),
        module: t.module.clone(),
        held,
        update,
        recognise: t.recognise.clone(),
        fields: t
            .fields
            .iter()
            .map(|f| {
                format!(
                    "{}:{}{}",
                    f.name,
                    f.kind.word(),
                    if f.required { ":required" } else { "" }
                )
            })
            .collect(),
        summary: t.summary.clone(),
        level: t.sensitivity.map(|s| s.words().to_string()),
        sources: t.sources.key(),
        marking: t.marking.key(),
        template: t.template.as_ref().map(|tp| tp.name.clone()),
    };
    match action {
        TypesAction::List { project } => {
            let lib = dt::library(app.modules(), app.person())?;
            let Some(project) = project else {
                for t in &lib {
                    say(line(t, false, false));
                }
                return Ok(());
            };
            let p = find(app, project)?;
            let store = app.open_project(&p.id)?;
            let held = dt::project_types(app.modules(), app.person(), &store)?;
            for h in &held {
                say(line(&h.doc_type, true, h.update));
            }
            for t in lib
                .iter()
                .filter(|l| !held.iter().any(|h| h.doc_type.id == l.id))
            {
                say(line(t, false, false));
            }
            for d in dt::types_of(&store)? {
                say(Line::TypeOfDocument {
                    type_id: d.type_id().map(str::to_string),
                    document: d.document,
                    suggested: d.detected,
                    chosen: d.chosen,
                    too_long: d.too_long,
                });
            }
        }
        TypesAction::Add {
            name,
            recognise,
            fields,
            summary,
            private,
            template,
            sources,
            marking,
        } => {
            let fields = fields
                .iter()
                .map(|f| field_of(f))
                .collect::<Result<Vec<_>, _>>()?;
            let bytes = match template {
                Some(t) => Some(std::fs::read(t).map_err(|e| HarnessError::TemplateUnread {
                    path: t.clone(),
                    why: e.to_string(),
                })?),
                None => None,
            };
            let file = template.as_ref().map(|t| {
                t.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
            let added = dt::add(
                app.person(),
                &dt::NewType {
                    name: name.clone(),
                    recognise: recognise.clone(),
                    fields,
                    summary: summary.clone(),
                    sensitivity: private.then_some(cc_models::Sensitivity::Private),
                    // clap takes no other word.
                    sources: dt::SourcesAs::from_key(sources).unwrap_or_default(),
                    marking: dt::Marking::from_key(marking).unwrap_or_default(),
                },
                file.as_deref().zip(bytes.as_deref()),
            )?;
            say(Line::DocumentTypeAdded {
                id: added.doc_type.id,
                name: added.doc_type.name,
                template_refused: added.template_refused,
            });
        }
        TypesAction::Take { project, id } => {
            let p = find(app, project)?;
            let store = app.open_project(&p.id)?;
            let held = dt::take_in(app.modules(), app.person(), &store, id)?;
            let name = held
                .iter()
                .find(|h| &h.doc_type.id == id)
                .map(|h| h.doc_type.name.clone())
                .unwrap_or_default();
            say(Line::DocumentTypeTaken {
                project: p.name.clone(),
                id: id.clone(),
                name,
            });
        }
        TypesAction::Suggest { project } => {
            let p = find(app, project)?;
            let done = block_on(app.suggest_document_types(&p.id))??;
            say(Line::TypesSuggested {
                project: p.name.clone(),
                asked: done.asked,
                too_long: done.too_long,
                cannot: done.cannot,
            });
        }
        TypesAction::Correct {
            project,
            document,
            r#type,
        } => {
            let p = find(app, project)?;
            let store = app.open_project(&p.id)?;
            dt::choose(&store, document, r#type.as_deref())?;
            say(Line::TypeCorrected {
                project: p.name.clone(),
                document: document.clone(),
                type_id: r#type.clone(),
            });
        }
    }
    Ok(())
}

/// A field as `harness types add --field` takes it: `name:kind`, or `name:kind:required`.
fn field_of(f: &str) -> Result<cc_app::doc_types::TypeField, HarnessError> {
    let (rest, required) = match f.strip_suffix(":required") {
        Some(r) => (r, true),
        None => (f, false),
    };
    let kind = rest
        .split_once(':')
        .and_then(|(name, kind)| Some((name, cc_app::doc_types::FieldKind::from_word(kind)?)));
    match kind {
        Some((name, kind)) => Ok(cc_app::doc_types::TypeField {
            name: name.to_string(),
            kind,
            required,
        }),
        None => Err(HarnessError::App(AppError::Work(Entry::new(
            "harness/bad-field",
            format!("The field {f} is not name:kind."),
            "Write each field as name:kind or name:kind:required, where kind is text, number, date, flag, oneOf:a|b or entity:PERSON.",
        )))),
    }
}

fn perform(
    action: &Action,
    args: &Args,
    env: &Env<'_>,
    say: &mut dyn FnMut(Line),
) -> Result<u8, HarnessError> {
    // An allowlist needs only the keychain's key, not the data folder (S069).
    if let Action::Allowlist { action } = action {
        return allowlist(action, env, say);
    }
    // A module's folder is checked on its own, with no data folder (S116).
    if let Action::CheckModule { dir } = action {
        return Ok(check_module(dir, say));
    }
    // A skill's folder too (S077), and an angle's file and a document type's folder (S121).
    if let Action::CheckSkill { dir } = action {
        return Ok(check_skill(dir, say));
    }
    if let Action::CheckAngle { file, module } = action {
        return Ok(check_angle(
            file,
            module.as_deref(),
            &added_modules(args, env),
            say,
        ));
    }
    if let Action::CheckDocumentType { dir } = action {
        return Ok(check_document_type(dir, say));
    }
    let root = args
        .data_dir
        .clone()
        .or_else(|| env.default_data_dir.clone())
        .ok_or(HarnessError::NoDataFolder)?;
    // Adding a host or a project may be the first thing done: it sets the data folder up. Anything
    // else needs the data to be there, and says so before the keychain is asked.
    let creates = matches!(
        action,
        Action::Host {
            action: HostAction::Add { .. }
        } | Action::Project { .. }
            | Action::CheckHost { .. }
    );
    if !creates && !cc_app::has_data(&root) {
        return Err(HarnessError::NoData(root));
    }
    // A recovery is for data this computer cannot open, so it runs before anything is opened (S107).
    if let Action::Recover { yes } = action {
        return recover(&root, *yes, env, say);
    }
    let app = App::open(&root, &unlock(&root, env)?, IfMissing::Create, HOLDER)?
        .with_tier_b(tier_b())
        .with_box_skills(box_skills());
    let app = if env.parse_in_worker {
        app.parsing_in_worker()
    } else {
        app
    };
    let app = match &env.tailnet {
        Some(given) => app.with_tailnet_library(given.library.clone())?,
        None => app,
    };
    if env.deep_map {
        app.set_deep_map(true);
    }
    match action {
        Action::Projects => {
            let all = app.projects()?;
            if all.is_empty() {
                say(Line::NoProjects);
            }
            for p in all {
                say(Line::Project {
                    id: p.id,
                    name: p.name,
                    private: p.private,
                });
            }
        }
        Action::Inspect { project } => {
            let p = find(&app, project)?;
            let store = app.open_project(&p.id)?;
            let shape = cc_graph::Graph::new(&store)?.shape()?;
            say(Line::Inspect {
                file: app.data_dir().project_db(&p.id).display().to_string(),
                migrations: store.version()?,
                edges: shape.edges,
                nodes: shape.nodes,
                dated: shape.dated,
                unlinked: shape.unlinked,
                groups: shape.groups,
                largest_group: shape.largest_group,
                edge_kinds: shape.edge_kinds,
                node_kinds: shape.node_kinds,
                name: p.name.clone(),
                id: p.id.clone(),
            });
            drop(store);
            for f in app.folders(&p.id)? {
                say(Line::Folder {
                    words: f.words(),
                    path: f.path.display().to_string(),
                    working: f.working,
                    problem: f.problem,
                });
            }
            if let Some(doc) = app.working_document(&p.id)? {
                say(Line::WorkingDocument {
                    project: p.name.clone(),
                    file: Some(doc.path.display().to_string()),
                    backup: None,
                    problem: doc.problem,
                });
            }
            for w in app.web_pages(&p.id)? {
                say(Line::WebPage {
                    url: w.url,
                    file: w.file.display().to_string(),
                    saved: w.saved,
                });
            }
            for s in app.sources(&p.id)? {
                say(Line::Source {
                    words: s.words(),
                    name: s.name,
                    id: s.id,
                    private: s.private,
                    documents: s.documents,
                    gone: s.gone,
                });
            }
        }
        Action::Host {
            action:
                HostAction::Add {
                    url,
                    accept_plain_http,
                    trust_private,
                    accept_preview,
                    api_key_stdin,
                },
        } => {
            let address = cc_models::normalise_base_url(url);
            let key = if *api_key_stdin {
                Some((env.read_secret)().map_err(|e| HarnessError::SecretNotRead(e.to_string()))?)
            } else {
                None
            };
            let report = block_on(app.add_host_with_key(
                url,
                *accept_plain_http,
                key.as_deref(),
                |step| match step {
                    HostStep::Found { version, models } => say(Line::HostFound {
                        address: address.clone(),
                        version: version.to_string(),
                        models,
                    }),
                    // Each part of a measuring is the window's to show.
                    HostStep::Part { .. } => {}
                    HostStep::Measuring { model } => say(Line::Measuring {
                        model: model.to_string(),
                    }),
                },
            ))??;
            let mut report = report;
            if *trust_private && (!report.trusted_for_private || *accept_preview) {
                // The host is added by now: a host that needs the yes to the warning about the app's
                // own Tailscale connection stays added, untrusted, and the warning is the failure.
                block_on(app.set_host_trust(&report.id, true, *accept_preview))??;
                report.trusted_for_private = true;
                report.private_waits = false;
            }
            say_host(&report, say);
        }
        Action::Host {
            action: HostAction::Measure { id },
        } => {
            let address = app.hosts()?.config(id).map_err(AppError::from)?.base_url;
            let report = block_on(app.remeasure_host(id, |step| match step {
                HostStep::Found { version, models } => say(Line::HostFound {
                    address: address.clone(),
                    version: version.to_string(),
                    models,
                }),
                // Each part of a measuring is the window's to show.
                HostStep::Part { .. } => {}
                HostStep::Measuring { model } => say(Line::Measuring {
                    model: model.to_string(),
                }),
            }))??;
            say_host(&report, say);
        }
        Action::Host {
            action: HostAction::Pull { id, model, yes },
        } => {
            if !*yes {
                let offer = block_on(app.pull_offer(model))??;
                say(Line::PullOffer {
                    model: model.clone(),
                    size: cc_app::size_words(offer.size),
                    licence: offer.licence.as_deref().map(cc_models::licence_name),
                    limits: offer.limits,
                    host: id.clone(),
                });
                return Ok(EXIT_NEEDS_APPROVAL);
            }
            let mut tenth = 0;
            let report = block_on(app.pull_model(
                id,
                model,
                true,
                |done, all| {
                    let now = (done * 10).checked_div(all).unwrap_or(0);
                    if now > tenth {
                        tenth = now;
                        say(Line::Pulling {
                            model: model.clone(),
                            percent: now * 10,
                        });
                    }
                },
                &|| false,
            ))??;
            say_host(&report, say);
        }
        Action::Host {
            action: HostAction::Pin { role, id, model },
        } => {
            match role {
                PinRole::Chat(r) => app.set_role_pin(*r, id, model)?,
                PinRole::Decision(d) => app.set_decision_pin(*d, id, model)?,
            }
            say(Line::Pinned {
                role: *role,
                host: id.clone(),
                model: model.clone(),
            });
        }
        Action::Host {
            action: HostAction::Effort { id, model, effort },
        } => {
            app.set_model_effort(id, model, *effort)?;
            say(Line::EffortSet {
                host: id.clone(),
                model: model.clone(),
                effort: *effort,
            });
        }
        Action::Host {
            action: HostAction::Unpin { role },
        } => {
            let was_pinned = match role {
                PinRole::Chat(r) => app.clear_role_pin(*r)?,
                PinRole::Decision(d) => app.clear_decision_pin(*d)?,
            };
            say(Line::Unpinned {
                role: *role,
                was_pinned,
            });
        }
        Action::Host {
            action: HostAction::Key { id, clear },
        } => {
            let key = if *clear {
                None
            } else {
                Some((env.read_secret)().map_err(|e| HarnessError::SecretNotRead(e.to_string()))?)
            };
            app.set_host_key(id, key.as_deref())?;
            say(Line::ApiKey {
                id: id.clone(),
                set: !clear,
            });
        }
        Action::Host {
            action:
                HostAction::Trust {
                    id,
                    off,
                    accept_preview,
                },
        } => {
            block_on(app.set_host_trust(id, !off, *accept_preview))??;
            say(Line::Trust {
                id: id.clone(),
                trusted_for_private: !off,
            });
        }
        Action::Tailnet {
            action: TailnetAction::Status,
        } => {
            let report = block_on(app.tailnet().refresh())?.into();
            say(Line::Tailnet { report });
        }
        Action::Tailnet {
            action: TailnetAction::Join { auth_key_stdin },
        } => {
            let key = if *auth_key_stdin {
                let pasted =
                    (env.read_secret)().map_err(|e| HarnessError::SecretNotRead(e.to_string()))?;
                Some(pasted.trim().to_string()).filter(|k| !k.is_empty())
            } else {
                None
            };
            let (look_every, give_up_after) = env
                .tailnet
                .as_ref()
                .map_or((SIGN_IN_LOOK, SIGN_IN_WAIT), |t| {
                    (t.look_every, t.give_up_after)
                });
            let tailnet = app.tailnet();
            // The link is shown, then the command waits here for the person to sign in on another
            // device: a node not yet signed in keeps nothing, so it cannot be gone back to later.
            // A sign-in nobody made is given up by stopping the node, which deletes nothing: a
            // connection joined before, asked to sign in again, keeps its keys. Only
            // `harness tailnet leave` deletes them.
            let joined: Result<cc_app::TailnetReport, AppError> = block_on(async {
                let mut report = cc_app::TailnetReport::from(tailnet.join(key).await?);
                let until = std::time::Instant::now() + give_up_after;
                let mut shown = None;
                while report.state == "signing-in" && std::time::Instant::now() < until {
                    if report.link.is_some() && report.link != shown {
                        shown = report.link.clone();
                        say(Line::Tailnet {
                            report: report.clone(),
                        });
                    }
                    tokio::time::sleep(look_every).await;
                    report = tailnet.refresh().await.into();
                }
                if report.state == "signing-in" {
                    tailnet.stop().await;
                }
                Ok(report)
            })?;
            let report = joined?;
            if report.state == "signing-in" {
                return Err(if report.joined {
                    HarnessError::NotSignedInAgain
                } else {
                    HarnessError::NotSignedIn
                });
            }
            say(Line::Tailnet { report });
        }
        Action::Tailnet {
            action: TailnetAction::Leave,
        } => {
            block_on(app.tailnet().leave())?.map_err(AppError::from)?;
            say(Line::TailnetLeft);
        }
        Action::Host {
            action: HostAction::Status,
        } => {
            let states = block_on(app.host_states())??;
            if states.is_empty() {
                say(Line::NoHosts);
            }
            for (id, address, state) in states {
                say(Line::HostState { id, address, state });
            }
        }
        Action::Host {
            action: HostAction::Check,
        } => {
            let (level, checks) = block_on(app.check_models())??;
            say(Line::ChecksAt {
                level: level.words().to_string(),
            });
            let failed = checks.iter().any(|c| c.checked.is_some() && !c.passed());
            for check in checks {
                say(Line::RoleChecked { check });
            }
            if failed {
                return Ok(EXIT_FAILED);
            }
        }
        Action::Host {
            action: HostAction::StopAll { host },
        } => {
            let running = block_on(app.stop_all(host))??;
            say(Line::StoppedAll {
                host: host.clone(),
                running,
            });
        }
        Action::Host {
            action: HostAction::List,
        } => {
            let hosts = block_on(app.list_hosts())??;
            if hosts.is_empty() {
                say(Line::NoHosts);
            }
            for h in &hosts {
                say_host(h, say);
            }
        }
        Action::Model {
            action: ModelAction::List,
        } => {
            for m in app.models_offered() {
                say(offer_line(m));
            }
        }
        Action::Model {
            action: ModelAction::Get { id, yes },
        } => {
            if let Some(m) = app.models_offered().into_iter().find(|m| &m.id == id) {
                let name = m.name.clone();
                say(offer_line(m));
                // A line a tenth of the way through each file, not one a chunk.
                let mut shown: std::collections::BTreeMap<String, u64> =
                    std::collections::BTreeMap::new();
                let got = block_on(app.download_model(
                    id,
                    *yes,
                    |file, done, size| {
                        let tenth = (done * 10).checked_div(size).unwrap_or(10);
                        if shown.get(file) != Some(&tenth) {
                            shown.insert(file.to_string(), tenth);
                            say(Line::ModelProgress {
                                file: file.to_string(),
                                done,
                                size,
                            });
                        }
                    },
                    &|| false,
                ))??;
                say(Line::ModelReady {
                    name,
                    fetched: got.fetched,
                });
            } else {
                return Err(cc_app::AppError::NoSuchModel(id.clone()).into());
            }
        }
        Action::Project {
            action:
                ProjectAction::New {
                    name,
                    folder,
                    private,
                },
        } => {
            let p = app.new_project_as(name, folder, Sharing::of(*private))?;
            say(Line::ProjectMade {
                id: p.id,
                name: p.name,
                folder: p.folder.display().to_string(),
                private: p.sharing.is_private(),
            });
        }
        Action::Project {
            action:
                ProjectAction::DrawOn {
                    project,
                    other,
                    off,
                    yes,
                },
        } => {
            let p = find(&app, project)?;
            let o = find(&app, other)?;
            if *off {
                app.stop_drawing_on(&p.id, &o.id)?;
            } else {
                if let Some(words) = cc_app::private_warning(&p, &o)
                    && !*yes
                {
                    say(Line::Confirm {
                        words: format!("{words} Add --yes to draw on it anyway."),
                    });
                    return Ok(EXIT_FAILED);
                }
                app.draw_on(&p.id, &o.id)?;
            }
            say(Line::DrawingOn {
                project: p.name,
                other: o.name,
                on: !*off,
            });
        }
        Action::Project {
            action:
                ProjectAction::Folder {
                    project,
                    change,
                    path,
                    keep,
                    yes,
                },
        } => {
            let p = find(&app, project)?;
            let (f, change) = match change {
                FolderChange::Add if *keep => (app.keep_folder(&p.id, path)?, "added"),
                FolderChange::Add => (app.add_folder(&p.id, path)?, "added"),
                FolderChange::Remove => (app.remove_folder(&p.id, path)?, "removed"),
                FolderChange::Working if *yes => {
                    (app.set_working_folder_confirmed(&p.id, path)?, "working")
                }
                FolderChange::Working => (app.set_working_folder(&p.id, path)?, "working"),
            };
            say(Line::FolderChanged {
                project: p.name,
                path: f.path.display().to_string(),
                change,
            });
        }
        Action::Project {
            action:
                ProjectAction::Document {
                    project,
                    file,
                    backup,
                    no_backup,
                    copy,
                    new,
                    from,
                    none,
                },
        } => {
            let p = find(&app, project)?;
            let chosen = if *none {
                app.clear_working_document(&p.id)?;
                None
            } else if let Some(name) = new {
                Some(app.create_working_document(&p.id, name, from.as_deref())?)
            } else if let Some(file) = file {
                if *copy {
                    Some(app.copy_in_working_document(&p.id, file)?)
                } else if *backup || *no_backup {
                    let b = if *backup {
                        cc_app::Backup::Make
                    } else {
                        cc_app::Backup::Have
                    };
                    Some(app.choose_working_document(&p.id, file, b)?)
                } else {
                    let name = file
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    say(Line::Confirm {
                        words: format!(
                            "Make a backup of {name} first: the app saves into it. Add --backup to have a copy made in Backups beside it, or --no-backup if you have one."
                        ),
                    });
                    return Ok(EXIT_FAILED);
                }
            } else {
                let doc = app.working_document(&p.id)?;
                say(Line::WorkingDocument {
                    project: p.name.clone(),
                    file: doc.as_ref().map(|d| d.path.display().to_string()),
                    backup: None,
                    problem: doc.and_then(|d| d.problem),
                });
                return Ok(EXIT_OK);
            };
            say(Line::WorkingDocument {
                project: p.name.clone(),
                file: chosen
                    .as_ref()
                    .map(|c| c.document.path.display().to_string()),
                backup: chosen
                    .as_ref()
                    .and_then(|c| c.backup.as_ref())
                    .map(|b| b.display().to_string()),
                problem: None,
            });
        }
        Action::Project {
            action:
                ProjectAction::Web {
                    project,
                    url,
                    again,
                },
        } => {
            let p = find(&app, project)?;
            let page = block_on(app.add_web_address(&p.id, url, *again))??;
            say(Line::WebPage {
                url: page.url,
                file: page.file.display().to_string(),
                saved: page.saved,
            });
        }
        Action::Project {
            action: ProjectAction::Rename { project, name },
        } => {
            let p = find(&app, project)?;
            app.rename_project(&p.id, name)?;
            say(Line::Renamed {
                from: p.name,
                to: name.trim().to_string(),
            });
        }
        Action::Project {
            action: ProjectAction::Delete { project, yes },
        } => {
            let p = find(&app, project)?;
            if !*yes {
                let by: Vec<String> = app
                    .drawn_on_by(&p.id)?
                    .into_iter()
                    .map(|d| d.name)
                    .collect();
                let mut words = format!(
                    "Delete {}? Its file and key go at once, with the saved replies only it used; this cannot be undone.",
                    p.name
                );
                if !by.is_empty() {
                    words.push_str(&format!(
                        " {} {} on it: {} claims that cite it will show their source is gone.",
                        and_list(&by),
                        if by.len() == 1 { "draws" } else { "draw" },
                        if by.len() == 1 { "its" } else { "their" }
                    ));
                }
                words.push_str(" Add --yes to delete it.");
                say(Line::Confirm { words });
                return Ok(EXIT_FAILED);
            }
            app.delete_project(&p.id)?;
            say(Line::ProjectDeleted { name: p.name });
        }
        Action::Project {
            action: ProjectAction::Export { project, to },
        } => {
            let p = find(&app, project)?;
            let typed =
                (env.read_secret)().map_err(|e| HarnessError::PassphraseNotRead(e.to_string()))?;
            // The line as typed, without the Return that ended it.
            let passphrase = typed.trim_end_matches(['\n', '\r']);
            let out = app.export_project(&p.id, to, passphrase)?;
            say(Line::ProjectExported {
                name: out.project.clone(),
                folder: out.folder.display().to_string(),
                sha256: out.sha256.clone(),
                bytes: out.bytes,
                words: out.words(),
            });
        }
        Action::Project {
            action: ProjectAction::Sharing { project, sharing },
        } => {
            let p = find(&app, project)?;
            let changed = Sharing::of(p.private) != *sharing;
            let moved = if changed {
                app.set_sharing(&p.id, *sharing)?
            } else {
                cc_models::CacheMoved::default()
            };
            say(Line::SharingChanged {
                words: sharing.change_words(&p.name),
                name: p.name,
                sharing: *sharing,
                changed,
                moved: moved.moved,
                copied: moved.copied,
            });
        }
        Action::Project {
            action: ProjectAction::Modules { project },
        } => {
            let p = find(&app, project)?;
            let store = app.open_project(&p.id)?;
            let on = cc_app::modules::active(&store)?;
            for m in app.modules().available()? {
                say(Line::ModuleListed {
                    on: on.contains(&m.name),
                    name: m.name,
                    title: m.title,
                    about: m.about,
                    kinds: m.kinds,
                });
            }
        }
        Action::Project {
            action: ProjectAction::Categories { project },
        } => {
            let p = find(&app, project)?;
            let all = app.categories(&p)?;
            if all.is_empty() {
                say(Line::NoCategories {
                    project: p.name.clone(),
                });
            }
            for c in all {
                say(Line::CategoryListed {
                    name: c.name,
                    state: c.state,
                    parent: c.parent,
                    family: c.family,
                    definition: c.definition,
                    from: c.from,
                    to: c.to,
                    other_names: c.other_names,
                    waits: c.waits,
                    links: c.links,
                    example: c.example,
                });
            }
        }
        Action::Project {
            action: ProjectAction::Reading { project },
        } => {
            let p = find(&app, project)?;
            let state = block_on(async {
                let routes = app.routes(app.level(&p)).await?;
                app.reading_state(&p, &routes)
            })??;
            say(reading_line(&p.name, state));
        }
        Action::Project {
            action: ProjectAction::Proposals { project },
        } => {
            let p = find(&app, project)?;
            let all = app.proposals(&p)?;
            if all.is_empty() {
                say(Line::NoProposals {
                    project: p.name.clone(),
                });
            }
            for c in all {
                say(Line::ProposalListed {
                    from: c.from,
                    link: c.link,
                    category: c.category,
                    to: c.to,
                    stance: c.stance,
                    speaker: c.speaker,
                    written: c.written,
                    why: c.why,
                    quote: c.quote,
                    path: c.path,
                    figures: c.figures,
                });
            }
        }
        Action::Project {
            action:
                ProjectAction::Category {
                    project,
                    name,
                    decision,
                },
        } => {
            let p = find(&app, project)?;
            let words = match decision.as_str() {
                "confirm" => app.confirm_category(&p, name)?,
                "reject" => app.reject_category(&p, name)?,
                // The command takes no other word.
                _ => app.take_back_category(&p, name)?,
            };
            say(Line::CategoryDecided { words });
        }
        Action::Project {
            action: ProjectAction::Module { project, name, off },
        } => {
            let p = find(&app, project)?;
            let store = app.open_project(&p.id)?;
            app.modules().set(&store, name, !off)?;
            say(Line::ModuleSet {
                project: p.name.clone(),
                name: name.clone(),
                on: !off,
            });
        }
        Action::Project {
            action: ProjectAction::Passes { project, passes },
        } => {
            let p = find(&app, project)?;
            // clap takes no other word.
            let wanted = cc_extract::Passes::from_key(passes).unwrap_or_default();
            let changed = app.passes(&p)? != wanted;
            if changed {
                app.set_passes(&p, wanted)?;
            }
            say(Line::PassesSet {
                project: p.name.clone(),
                passes: wanted.key(),
                changed,
            });
        }
        Action::Map {
            project,
            mode,
            again,
            reader,
            parts_at_most,
        } => {
            match reader.as_deref() {
                None => {}
                Some("defer") => app.read_as(cc_app::ReaderMode::Defer),
                // The command takes no other value.
                Some(_) => app.read_as(cc_app::ReaderMode::Order),
            }
            if let Some(parts) = parts_at_most {
                app.read_within(cc_extract::reader::queue::Caps {
                    candidates: *parts,
                    ..app.reading_caps()
                });
            }
            let p = find(&app, project)?;
            let store = app.open_project(&p.id)?;
            let folders = cc_app::folders::folders(&store)?;
            if folders.is_empty() {
                return Err(AppError::NoFolder(p.name.clone()).into());
            }
            drop(store);
            if let Some(mode) = mode {
                app.set_maps_deep(&p.id, mode == "deep")?;
            }
            if *again {
                // Refused before anything goes when the project maps Deep and no model may read it.
                let routes = block_on(app.routes(app.level(&p)))??;
                let cleared = app.clear_map(&p, &routes)?;
                say(Line::MapCleared {
                    things: cleared.things,
                    links: cleared.links,
                    pages: cleared.pages,
                });
            }
            say(Line::Mapping {
                project: p.name.clone(),
                folder: folders
                    .iter()
                    .map(|f| f.path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
            });
            let read_from = std::time::Instant::now();
            let mapped = app.map(&p, |pr| {
                say(Line::MapProgress {
                    done: pr.done,
                    total: pr.total,
                    path: pr.path.to_string(),
                })
            })?;
            let read_took = read_from.elapsed();
            say_report(&mapped.report, say);
            // The person's own Wiki pages among the files, read as documents (S344).
            if let Some(words) = mapped.own_pages_words() {
                say(Line::OwnPages { words });
            }
            let mut tenth = 0;
            let embed_from = std::time::Instant::now();
            match app.embed_project(
                &p,
                |done, total| {
                    let now = (done * 10).checked_div(total).unwrap_or(10);
                    if now > tenth {
                        tenth = now;
                        say(Line::Embedding { done, total });
                    }
                },
                &|| false,
            )? {
                Some(r) => say(Line::Embedded {
                    embedded: r.embedded,
                    already: r.already,
                }),
                None => say(Line::EmbeddingWaits {
                    id: cc_app::embedding_model().0.to_string(),
                }),
            }
            let embed_took = embed_from.elapsed();
            if app.passes(&p)? == cc_extract::Passes::Two {
                say(Line::TwoPasses {
                    project: p.name.clone(),
                });
            }
            let (extraction, stands) = block_on(async {
                let routes = app.routes(app.level(&p)).await?;
                let extraction = app
                    .extract(&p, &routes, |step| match step {
                        ExtractStep::Estimated {
                            estimate,
                            model,
                            host,
                            minutes,
                        } => say(Line::ExtractEstimate {
                            documents: estimate.documents,
                            calls: estimate.calls,
                            characters: estimate.characters,
                            input_tokens: estimate.input_tokens,
                            host: host.to_string(),
                            model: model.to_string(),
                            minutes,
                        }),
                        ExtractStep::Part { path, done, total } => say(Line::ExtractPart {
                            path: path.to_string(),
                            done,
                            total,
                        }),
                        ExtractStep::Call {
                            host,
                            tokens_in,
                            tokens_out,
                            first_ms,
                            total_ms,
                            cached,
                        } => say(Line::MapCall {
                            host: host.to_string(),
                            tokens_in,
                            tokens_out,
                            first_ms,
                            total_ms,
                            cached,
                        }),
                        // The window's telling of a map (S296, S298): the command line prints each part.
                        ExtractStep::Doing(_)
                        | ExtractStep::WikiPlan(..)
                        | ExtractStep::WikiPage(_) => {}
                    })
                    .await?;
                // Where the reading stands once the map has ended (S369).
                let stands = app.reading_state(&p, &routes)?;
                Ok::<_, cc_app::AppError>((extraction, stands))
            })??;
            match extraction {
                Extraction::Fast(fast) => {
                    say(Line::FastPrep {
                        words: fast.words(),
                    });
                    say(Line::FastPrep {
                        words: format!(
                            "Steps: reading the files {:.1} s, indexing by meaning {:.1} s, {}.",
                            read_took.as_secs_f64(),
                            embed_took.as_secs_f64(),
                            fast.timings()
                        ),
                    });
                }
                Extraction::NoChatModel => say(Line::ExtractionSkipped),
                Extraction::Ran(ran) => {
                    let cc_app::ExtractionRan {
                        report,
                        source_pages,
                        extraction_pages,
                        joining,
                        categories,
                        focus,
                        found,
                        causes,
                        who,
                        backlog,
                        person_wide,
                        lost,
                        stopped,
                        summaries,
                        gate,
                        took,
                        reading,
                        folders,
                        chapters,
                        wiki,
                        settings,
                        ..
                    } = *ran;
                    let paths = doc_paths(&app, &p)?;
                    for f in &report.failures {
                        say(Line::ExtractFailure {
                            path: paths.get(&f.doc_id).cloned().unwrap_or(f.doc_id.clone()),
                            why: f.why.clone(),
                        });
                    }
                    // Said when it left work undone; a host lost while others finished its share is
                    // named once, in its part's failure above.
                    if let (true, Some(lost)) = (stopped, lost) {
                        say(Line::ExtractStopped {
                            words: format!(
                                "Extraction stopped: {} What was extracted is kept. {} Then update the map to go on.",
                                lost.message, lost.next_step
                            ),
                        });
                    }
                    for words in report
                        .left_out
                        .words()
                        .into_iter()
                        .chain(report.left_out.failed.iter().cloned())
                    {
                        say(Line::LeftOutOfGraph { words });
                    }
                    say(Line::Extracted {
                        parts_done: report.parts_done,
                        parts_skipped: report.parts_skipped,
                        parts_by_code: report.parts_by_code,
                        parts_split: report.parts_split,
                        parts_empty: report.parts_empty,
                        parts_cut: report.parts_cut,
                        retracted: (
                            report.retracted.evidence_links,
                            report.retracted.edges,
                            report.retracted.nodes,
                        ),
                        nodes: report.nodes_added,
                        edges: report.edges_added,
                        merged: report.merged,
                        drops: report
                            .drops
                            .iter()
                            .map(|(k, v)| (k.to_string(), *v))
                            .collect(),
                    });
                    for (path, why) in &summaries.failed {
                        say(Line::SummaryFailed {
                            path: path.clone(),
                            why: why.clone(),
                        });
                    }
                    say(Line::Summaries {
                        words: summaries.words(),
                    });
                    if let Some(folders) = &folders {
                        for (name, why) in &folders.failed {
                            say(Line::SummaryFailed {
                                path: name.clone(),
                                why: why.clone(),
                            });
                        }
                        say(Line::Summaries {
                            words: folders.words(),
                        });
                    }
                    say(Line::CodexWritten {
                        source_pages,
                        extraction_pages,
                    });
                    let (state, judged, linked, unsure) = match &joining {
                        cc_app::Joining::Skipped(_) => ("skipped", 0, 0, 0),
                        cc_app::Joining::Ran(j) => ("ran", j.judged, j.linked, j.unsure),
                    };
                    say(Line::Joining {
                        state,
                        words: joining.words(),
                        judged,
                        linked,
                        unsure,
                    });
                    // The folder's own categories, when the map found any to ask about (S365).
                    if let Some(words) = categories.as_ref().and_then(|c| c.words()) {
                        say(Line::Categories { words });
                    }
                    // Things found by code and the decision model (S405), then links by decision,
                    // when each step looked at anything (S366).
                    if let Some(words) = found.as_ref().and_then(|f| f.words()) {
                        say(Line::Found { words });
                    }
                    if let Some(words) = causes.as_ref().and_then(|c| c.words()) {
                        say(Line::Causes { words });
                    }
                    if let Some(words) = who.as_ref().and_then(|w| w.words()) {
                        say(Line::Who { words });
                    }
                    if let Some(words) = focus.as_ref().and_then(|f| f.words()) {
                        say(Line::Focus { words });
                    }
                    // How far the passages have come (S410), with the map inverted.
                    if let Some(b) = &backlog {
                        say(Line::Backlog { words: b.words() });
                    }
                    // The project's chapters and their digests (S052).
                    if let Some(chapters) = &chapters {
                        say(Line::Chapters {
                            words: chapters.words(),
                        });
                    }
                    // The living wiki, written from the map as it now is (S053).
                    if let Some(wiki) = &wiki {
                        say(Line::Wiki {
                            words: wiki.words(),
                        });
                    }
                    say(Line::Gate {
                        words: match &reading {
                            Some(reading) => format!("{} {}", gate.words(), reading.words()),
                            None => gate.words(),
                        },
                    });
                    if let Some(words) = person_wide.note() {
                        say(Line::PersonWide { words });
                    }
                    say(Line::MapTook {
                        seconds: took.as_secs(),
                        words: cc_app::map_took(took),
                    });
                    say(Line::RanWith { settings });
                    say(reading_line(&p.name, stands));
                }
            }
            said_cache(&app, args.trace, say);
        }
        Action::Types { action } => types(&app, action, say)?,
        Action::SystemOne { action } => match action {
            SystemOneAction::First { to } => {
                if let Some(to) = to {
                    app.set_harness_setting("system_one_first", to)?;
                }
                let on = app.harness_settings()?.system_one_first;
                say(Line::SystemOneFirst {
                    on,
                    words: cc_app::system_one_first_words(on),
                });
            }
            SystemOneAction::Status { project } => {
                let p = find(&app, project)?;
                say_gate(&p, app.system_one_gate(&p)?, say);
            }
            SystemOneAction::Review { project, limit } => {
                let p = find(&app, project)?;
                match app.system_one_gate(&p)? {
                    None => say(Line::SystemOneNotRun { project: p.name }),
                    Some(g) => {
                        let todo = g.to_review(*limit);
                        if todo.is_empty() {
                            say(Line::NothingToLabel);
                        }
                        for t in todo {
                            say(Line::ToLabel {
                                key: t.item.clone(),
                                path: t.path.clone(),
                                chunk: t.chunk.clone(),
                                yes: t.yes,
                                would_set_aside: t.way == cc_core::Way::SetAside,
                                text: excerpt(&t.text, 240),
                            });
                        }
                    }
                }
            }
            SystemOneAction::Label {
                project,
                key,
                label,
            } => {
                let p = find(&app, project)?;
                let (l, words) = if label == "kept" {
                    (cc_core::Label::Kept, "kept")
                } else {
                    (cc_core::Label::SetAside, "set aside")
                };
                let g = app.label_passage(&p, key, l)?;
                say(Line::Labelled {
                    key: key.trim().to_string(),
                    label: words,
                });
                say_gate(&p, g, say);
            }
        },
        Action::PersonGraph { action } => match action {
            None => {
                let state = app.person_wide()?;
                if state.feeds.is_empty() {
                    say(Line::PersonWideEmpty);
                }
                for f in state.feeds {
                    say(Line::PersonWideFeed {
                        project: f.project_name,
                        things: f.counts.nodes,
                        links: f.counts.edges,
                        quotes: f.counts.evidence,
                    });
                }
                for j in state.joined {
                    say(Line::PersonWideJoined {
                        a: j.a.words(),
                        b: j.b.words(),
                        project_a: j.a.project_name,
                        thing_a: j.a.id,
                        project_b: j.b.project_name,
                        thing_b: j.b.id,
                        reason: j.reason,
                    });
                }
                for u in state.unsure {
                    say(Line::PersonWideUnsure {
                        words: u.words(),
                        probability: (u.probability * 1000.0).round() as u16,
                        project_a: u.a.project_name,
                        thing_a: u.a.id,
                        project_b: u.b.project_name,
                        thing_b: u.b.id,
                    });
                }
                if state.different > 0 {
                    say(Line::PersonWideDifferent {
                        pairs: state.different,
                    });
                }
            }
            Some(PersonGraphAction::Same {
                project_a,
                thing_a,
                project_b,
                thing_b,
            }) => {
                let (pa, pb) = (find(&app, project_a)?, find(&app, project_b)?);
                let reason =
                    app.confirm_same((&pa.id, thing_a.trim()), (&pb.id, thing_b.trim()))?;
                say(Line::PersonWideDecided {
                    same: true,
                    words: format!("Joined across your projects: {reason}."),
                });
            }
            Some(PersonGraphAction::Different {
                project_a,
                thing_a,
                project_b,
                thing_b,
            }) => {
                let (pa, pb) = (find(&app, project_a)?, find(&app, project_b)?);
                let ended = app.undo_same((&pa.id, thing_a.trim()), (&pb.id, thing_b.trim()))?;
                say(Line::PersonWideDecided {
                    same: false,
                    words: if ended {
                        "They are kept apart, and will not be put forward as the same again."
                            .to_string()
                    } else {
                        "Nothing joined or listed those two; they will not be put forward as the same."
                            .to_string()
                    },
                });
            }
        },
        Action::Cache { action } => match action {
            None => {
                let size = app.cache().size().map_err(AppError::from)?;
                say(Line::CacheStatus {
                    life_days: app.cache().life_days(),
                    replies: size.replies,
                    bytes: size.bytes,
                    words: size.words(),
                });
            }
            Some(CacheAction::Clear { project }) => {
                let p = match project {
                    Some(name) => Some(find(&app, name)?),
                    None => None,
                };
                let removed = app
                    .cache()
                    .clear(p.as_ref().map(|p| p.id.as_str()))
                    .map_err(AppError::from)?;
                say(Line::CacheCleared {
                    project: p.map(|p| p.name),
                    removed,
                });
            }
            Some(CacheAction::Life { days }) => {
                app.cache().set_life_days(*days).map_err(AppError::from)?;
                say(Line::CacheLifeSet { days: *days });
            }
        },
        Action::Ask {
            project,
            question,
            chat,
            after,
            allowlist,
            files,
            commands,
            lessons,
            research,
            kind,
            open,
            selection,
            timing,
            direct,
            check,
        } => {
            // The file tools, only when asked for (S070).
            let app = match files {
                true => app.with_file_tools(),
                false => app,
            };
            // The command tool, only when asked for (S071).
            let app = match commands {
                true => app.with_command_tool(),
                false => app,
            };
            // On an allowlist the run has nobody present: refused before asking unless its signature holds.
            let app = match allowlist {
                Some(file) => {
                    // The file is read first: the keychain is asked for the approval key only for
                    // a list that is there.
                    let list = cc_app::allowlist_file(file)?.open(&approval_key(env)?)?;
                    say(Line::Allowlist {
                        file: file.display().to_string(),
                        entries: list.entries().len(),
                        holds: true,
                        running: true,
                    });
                    app.with_allowlist(list)
                }
                None => app,
            };
            // Off unless asked for: the review after the answer writes nothing (S099).
            app.set_lessons(lessons == "on");
            // A folder that fits one reading, asked as the flag says (S450); else as the default.
            match direct.as_deref() {
                Some("off") => app.set_direct(cc_core::DirectMode::Off),
                Some("thinking") => app.set_direct(cc_core::DirectMode::Thinking),
                Some("quick") => app.set_direct(cc_core::DirectMode::Quick),
                _ => {}
            }
            // The check as the flag says (S451); else as the default.
            match check.as_deref() {
                Some("full") => app.set_full_check(true),
                Some("quick") => app.set_full_check(false),
                _ => {}
            }
            let p = find(&app, project)?;
            say(Line::Asking {
                project: p.name.clone(),
                question: question.clone(),
            });
            // In the chat: after the turn named, or its newest with --chat (S028).
            let in_chat = match (after, chat) {
                (Some(a), _) => Some(Some(*a)),
                (None, true) => Some(app.chat(&p)?.latest()),
                (None, false) => None,
            };
            // As the window makes a run (S237): the kind chosen and the open file in the window's words.
            let as_window = as_window(kind.as_deref(), open.as_deref(), selection.as_deref())?;
            let code = ask(
                &app,
                &p,
                question,
                in_chat,
                *research,
                as_window,
                *timing,
                args.json && args.tokens,
                args.trace,
                say,
            )?;
            said_cache(&app, args.trace, say);
            return Ok(code);
        }
        Action::Revise {
            file,
            paragraph,
            slide,
            shape,
            add_after,
            title,
            text,
            bold,
            italic,
            underline,
            style,
            why,
            into_original,
        } => {
            let into = if *into_original {
                cc_app::UpdateInto::Original
            } else {
                cc_app::UpdateInto::NewVersion
            };
            // A deck: a slide added, or a shape's text replaced, each line of the text a paragraph.
            let Some(paragraph) = paragraph else {
                let paragraphs: Vec<cc_office::Paragraph> = text
                    .as_deref()
                    .unwrap_or("")
                    .lines()
                    .map(cc_office::Paragraph::plain)
                    .collect();
                let update = match (add_after, slide) {
                    (Some(after), _) => cc_office::DeckUpdate {
                        add: vec![cc_office::SlideAdd {
                            after: *after as usize,
                            slide: cc_office::SlideDraft {
                                title: title.clone().unwrap_or_default(),
                                bullets: paragraphs,
                                notes: None,
                            },
                            because: why.as_str().into(),
                        }],
                        replace: Vec::new(),
                    },
                    (None, Some(slide)) => cc_office::DeckUpdate {
                        add: Vec::new(),
                        replace: vec![cc_office::ShapeChange {
                            slide: *slide as usize,
                            shape: shape.clone(),
                            paragraphs,
                            because: why.as_str().into(),
                        }],
                    },
                    (None, None) => cc_office::DeckUpdate::default(),
                };
                // The builder's own command asks nothing, so the change is kept with no approval (S029).
                let updated = app.update_deck(file, &update, into, None)?;
                say(Line::DeckRevised {
                    added: updated.added,
                    changed: updated.changed,
                    to: updated.path.display().to_string(),
                    kept_in: updated.kept_in,
                    not_kept: updated.not_kept,
                });
                return Ok(EXIT_OK);
            };
            let target = cc_office::ParagraphTarget::Index(*paragraph as usize - 1);
            let on = |v: &Option<String>| v.as_deref().map(|v| v == "on");
            let formatting = cc_office::Formatting {
                bold: on(bold),
                italic: on(italic),
                underline: on(underline),
                style: style.clone(),
            };
            let change = match text {
                Some(text) => cc_app::DocumentChange::Text(text),
                None => cc_app::DocumentChange::Format(&formatting),
            };
            // The builder's own command asks nothing, so the change is kept with no approval (S029).
            let updated =
                app.update_document(file, &target, change, &why.as_str().into(), into, None)?;
            say(Line::Revised {
                paragraph: *paragraph,
                formatted: text.is_none(),
                held_by: updated.held_by,
                to: updated.path.display().to_string(),
                kept_in: updated.kept_in,
                not_kept: updated.not_kept,
            });
        }
        Action::Undo { project, change } => {
            let p = find(&app, project)?;
            let undone = app.undo_change(&p.id, *change)?;
            let restored = undone.restored;
            say(Line::Undone {
                restored,
                words: undone.words,
            });
            // A change that was not undone is no success: the file is as it was, and why was said.
            if !restored {
                return Ok(EXIT_FAILED);
            }
        }
        Action::Deepen {
            project,
            most,
            batches,
        } => {
            let p = find(&app, project)?;
            let mut n = 0;
            let mut left_before = usize::MAX;
            loop {
                if batches.is_some_and(|b| n >= b) {
                    break;
                }
                let begun = std::time::Instant::now();
                let deep = block_on(async {
                    let routes = app.routes(app.level(&p)).await?;
                    app.deepen_idle(&p, &routes, (*most).max(1), &|| false)
                        .await
                })??;
                n += 1;
                let part = match deep.partly.len() {
                    0 => String::new(),
                    k => format!(
                        "; {k} read in part, {} passages or stretches left for the next batch",
                        deep.left
                    ),
                };
                let words = match (&deep.why, deep.read.len(), deep.partly.len()) {
                    (Some(why), _, _) => format!("Reading in depth stopped: {why}."),
                    (None, 0, 0) => "Every document is read in depth.".to_string(),
                    (None, k, _) => format!(
                        "Read {k} documents in depth in {:.1} s, {} things written{part}.",
                        begun.elapsed().as_secs_f64(),
                        deep.things
                    ),
                };
                say(Line::FastPrep { words });
                // A batch that read nothing through and left as much as the one before has gone as
                // far as it can for now: its requests fail, or wait on a cap.
                let stuck = deep.read.is_empty() && deep.left >= left_before;
                if deep.why.is_some() || (deep.read.is_empty() && deep.partly.is_empty()) || stuck {
                    break;
                }
                left_before = deep.left;
            }
            said_cache(&app, args.trace, say);
        }
        Action::Wiki { project } => {
            let p = find(&app, project)?;
            let wiki = block_on(async {
                let routes = app.routes(app.level(&p)).await?;
                app.wiki(&p, &routes, &|| false).await
            })??;
            say(Line::Wiki {
                words: wiki.words(),
            });
            said_cache(&app, args.trace, say);
        }
        Action::Why { project, file } => {
            let p = find(&app, project)?;
            let why = app.why_changed(&p, file)?;
            say_why(&why, say);
        }
        // Answered before the data folder is opened, above; the same here.
        Action::Allowlist { action } => return allowlist(action, env, say),
        Action::Recover { yes } => return recover(&root, *yes, env, say),
        Action::CheckModule { dir } => return Ok(check_module(dir, say)),
        Action::CheckSkill { dir } => return Ok(check_skill(dir, say)),
        Action::CheckAngle { file, module } => {
            return Ok(check_angle(
                file,
                module.as_deref(),
                &added_modules(args, env),
                say,
            ));
        }
        Action::CheckDocumentType { dir } => return Ok(check_document_type(dir, say)),
        Action::CheckHost {
            url,
            accept_plain_http,
            api_key_stdin,
        } => {
            let key = if *api_key_stdin {
                Some((env.read_secret)().map_err(|e| HarnessError::SecretNotRead(e.to_string()))?)
            } else {
                None
            };
            let checked = block_on(app.check_host(url, *accept_plain_http, key.as_deref()))??;
            return Ok(say_host_check(&checked, say));
        }
        Action::Addon { action } => return addon(&app, action, say),
        Action::Chat { project } => {
            let p = find(&app, project)?;
            for t in &app.chat(&p)?.chat.turns {
                say(Line::ChatListed {
                    turn: t.id,
                    after: t.parent,
                    question: t.turn.task.clone(),
                });
            }
        }
        Action::Eval {
            project,
            key,
            set,
            runs,
            answers,
            response,
            fresh,
            follow_up,
            at_once,
            lessons,
            orientation,
            pairs,
            arm_b,
            noise,
            direct,
            check,
        } => {
            let shipped = eval::Arm::default();
            let arm = eval::Arm {
                follow_up: follow_up == "on",
                at_once: at_once == "on",
                lessons: lessons == "on",
                orientation: orientation != "off",
                direct: match direct.as_deref() {
                    Some("off") => cc_core::DirectMode::Off,
                    Some("thinking") => cc_core::DirectMode::Thinking,
                    Some("quick") => cc_core::DirectMode::Quick,
                    _ => shipped.direct,
                },
                full_check: match check.as_deref() {
                    Some("full") => true,
                    Some("quick") => false,
                    _ => shipped.full_check,
                },
                ..shipped
            };
            // Both: the task's runs with the Wiki's index and as many without, paired (S054).
            let both = orientation == "both";
            if both {
                let with = [
                    (pairs.is_some(), "--pairs"),
                    (arm_b.is_some(), "--arm-b"),
                    (*noise, "--noise"),
                    (response.is_some(), "--response"),
                ];
                if let Some((_, option)) = with.iter().find(|(given, _)| *given) {
                    return Err(HarnessError::OrientationBothWith(option));
                }
            }
            let (mode, runs) = match (pairs, arm_b) {
                _ if both => {
                    let b = eval::Arm {
                        orientation: false,
                        ..arm
                    };
                    (EvalMode::Pairs { b }, *runs)
                }
                (Some(n), Some(levers)) => {
                    let b = arm.with(levers);
                    if b == arm {
                        return Err(HarnessError::ArmUnchanged(arm.words()));
                    }
                    (EvalMode::Pairs { b }, *n)
                }
                _ if *noise => (EvalMode::Noise, 2),
                _ => (EvalMode::Runs, *runs),
            };
            let of = match (set, key) {
                (Some(dir), _) => EvalOf::Set(dir),
                (None, Some(key)) => EvalOf::Key {
                    project: project.as_deref(),
                    key,
                },
                // clap asks for one of them.
                (None, None) => return Ok(EXIT_USAGE),
            };
            app.set_levers(arm.levers());
            if !arm.follow_up {
                say(Line::FollowUpOff);
            }
            let opts = EvalOpts {
                runs,
                answers: answers.as_deref(),
                response: response.as_deref(),
                fresh,
                arm,
                mode,
            };
            let code = run_eval(&app, of, opts, args.json, say)?;
            said_cache(&app, args.trace, say);
            return Ok(code);
        }
        Action::Slots { file, key } => {
            return run_slots(&app, file, key.as_deref(), say);
        }
        Action::Fill {
            project,
            file,
            out,
            at_once,
            key,
        } => {
            let p = find(&app, project)?;
            let code = run_fill(
                &app,
                &p,
                file,
                out.as_deref(),
                *at_once as usize,
                key.as_deref(),
                say,
            )?;
            said_cache(&app, args.trace, say);
            return Ok(code);
        }
        Action::Draft {
            project,
            last_answer,
            out,
            template,
        } => {
            if !*last_answer {
                return Err(HarnessError::NothingToDraft);
            }
            let p = find(&app, project)?;
            let template = match template {
                Some(t) => Some(std::fs::read(t).map_err(|e| HarnessError::TemplateUnread {
                    path: t.clone(),
                    why: e.to_string(),
                })?),
                None => None,
            };
            let harness = format!("harness {}", env!("CARGO_PKG_VERSION"));
            let d = app.draft_last_answer(&p, template.as_deref(), &harness)?;
            std::fs::write(out, &d.bytes).map_err(|e| HarnessError::NotWritten {
                path: out.clone(),
                why: e.to_string(),
            })?;
            say(Line::Drafted {
                file: out.display().to_string(),
                title: d.title,
                claims: d.claims,
                sources: d.sources,
                caveats: d.caveats,
                unanchored: d.unanchored,
            });
        }
    }
    Ok(EXIT_OK)
}

/// Each recorded change to a file and what it cites, from the work graph (S029).
fn say_why(why: &cc_graph::WhyChanged, say: &mut dyn FnMut(Line)) {
    say(Line::Why {
        file: why.file.clone(),
        changes: why.changes.len(),
    });
    let cited = |how: &'static str, n: &cc_graph::WorkNode| Line::WhyCited {
        how,
        node: n.id.to_string(),
        words: n.words.clone(),
        reason: (n.kind != cc_graph::WorkKind::Approval).then(|| n.reason.as_str().to_string()),
    };
    for (i, c) in why.changes.iter().enumerate() {
        say(Line::WhyChange {
            number: i + 1,
            node: c.action.id.to_string(),
            words: c.action.words.clone(),
            reason: c.reason.as_str().to_string(),
        });
        for a in &c.approvals {
            say(cited("under", a));
        }
        for s in &c.steps {
            say(cited("after", s));
        }
        for d in &c.decisions {
            say(cited("decided by", d));
        }
        if c.stopped_at_cap {
            say(Line::WhyCut {
                cap: cc_graph::WALK_CAP,
            });
        }
    }
}

/// Words without their closing full stop, to be set in a sentence of their own.
fn unstopped(words: &str) -> &str {
    words.trim().trim_end_matches('.')
}

/// Words closing a sentence: with a full stop unless they end in one, a question or an exclamation.
fn closed(words: &str) -> String {
    let w = words.trim();
    if w.ends_with(['.', '?', '!']) {
        w.to_string()
    } else {
        format!("{w}.")
    }
}

/// The data folder's keys, unlocked here, in the composition root, and handed to the app in memory: the
/// app and the crates under it never touch the keychain or a hardware key (S106). On a first run the keys
/// are made; with data there a missing key is refused, never made, since a new key could never open the
/// existing files.
fn unlock(root: &Path, env: &Env<'_>) -> Result<cc_app::Keys, HarnessError> {
    let state = match cc_app::data_folder(root, IfMissing::Create)? {
        cc_app::DataFolder::Empty => DataDirState::Empty,
        cc_app::DataFolder::HasData => DataDirState::HasData,
    };
    let unlocked = cc_keychain::unlock(env.keychain, env.hardware, state)?;
    Ok(cc_app::Keys::new(
        *unlocked.data_key.as_bytes(),
        *unlocked.person_salt.as_bytes(),
    ))
}

/// `harness recover`: gets the data back on a computer that cannot unlock it, with the recovery code read
/// from standard input (S107). The code opens the data folder's recovery file; the keys in it are seen to
/// open the person's file, and only then are they kept in this computer's keychain, wrapped by its
/// hardware key where it has one. A new code replaces the one typed and is printed this once. A computer
/// that already unlocks the data recovers nothing, so its keys are never written over. A computer has one
/// keychain item for the data key, shared by the app and every data folder `harness` is pointed at: where
/// it holds a key that works and is other data's, the recovery would leave that data shut, so it goes
/// ahead only with `replace` (the command's --yes), and says so before the code is read.
fn recover(
    root: &Path,
    replace: bool,
    env: &Env<'_>,
    say: &mut dyn FnMut(Line),
) -> Result<u8, HarnessError> {
    use cc_keychain::recovery;
    let opens = |data_key: &[u8; 32], person_salt: &[u8; 32]| {
        cc_app::opens_with(root, &cc_app::Keys::new(*data_key, *person_salt))
    };
    let wrong_key = |e: &AppError| matches!(e, AppError::Store(StoreError::WrongKey));
    match cc_keychain::unlock(env.keychain, env.hardware, DataDirState::HasData) {
        Ok(here) => match opens(here.data_key.as_bytes(), here.person_salt.as_bytes()) {
            Ok(()) => return Err(HarnessError::RecoveryNotNeeded(root.to_path_buf())),
            // The keychain's keys are another data folder's: this one came from another computer.
            Err(e) if wrong_key(&e) && replace => {}
            Err(e) if wrong_key(&e) => {
                return Err(HarnessError::RecoveryReplacesKey(root.to_path_buf()));
            }
            Err(e) => return Err(e.into()),
        },
        // The key is not here, or cannot be used: what a recovery code mends.
        Err(
            KeychainError::Missing { .. }
            | KeychainError::Damaged { .. }
            | KeychainError::NoHardware
            | KeychainError::Hardware { .. },
        ) => {}
        // A locked keychain is opened by the person, and no code helps a computer with none.
        Err(e @ (KeychainError::Refused { .. } | KeychainError::NoKeychain)) => {
            return Err(e.into());
        }
    }
    let typed = (env.read_secret)().map_err(|e| HarnessError::CodeNotRead(e.to_string()))?;
    let recovered = recovery::open(root, &typed)?;
    opens(
        recovered.data_key.as_bytes(),
        recovered.person_salt.as_bytes(),
    )
    .map_err(|e| {
        if wrong_key(&e) {
            HarnessError::RecoveryOtherData(root.to_path_buf())
        } else {
            e.into()
        }
    })?;
    let (unlocked, code) = recovery::keep(root, &recovered, env.keychain, env.hardware)?;
    say(Line::Recovered {
        code: code.groups().to_string(),
        protection: unlocked.protection.words(),
    });
    Ok(EXIT_OK)
}

/// The key allowlists are signed under: the keychain's approval key, made on first use, read here and
/// handed to the app in memory. A new key only voids the lists signed before it, which then allow nothing.
fn approval_key(env: &Env<'_>) -> Result<cc_app::ApprovalKey, HarnessError> {
    let key = cc_keychain::approval_key(env.keychain)?;
    Ok(cc_app::ApprovalKey::new(*key.as_bytes()))
}

/// `harness allowlist`: adds an entry and signs the list again, or shows the list and whether it holds.
fn allowlist(
    action: &AllowlistAction,
    env: &Env<'_>,
    say: &mut dyn FnMut(Line),
) -> Result<u8, HarnessError> {
    let compact = |v: &serde_json::Value| v.to_string();
    match action {
        AllowlistAction::Add {
            file,
            tool,
            host,
            args,
        } => {
            // The entry is kept trimmed, its host lower-cased, as a call's host is read.
            let added = cc_app::add_to_allowlist(
                file,
                &approval_key(env)?,
                cc_app::AllowEntry {
                    tool: tool.clone(),
                    host: host.clone(),
                    args: args.clone(),
                },
            )?;
            say(Line::AllowlistAdded {
                file: file.display().to_string(),
                args: compact(&added.entry.args),
                tool: added.entry.tool,
                host: added.entry.host,
                class: match added.class {
                    cc_app::ApprovalClass::A => "a",
                    cc_app::ApprovalClass::B => "b",
                    cc_app::ApprovalClass::C => "c",
                },
                new: added.new,
                entries: added.entries,
            });
            Ok(EXIT_OK)
        }
        AllowlistAction::Show { file } => {
            // The file is read first: a missing or unreadable list is said before the keychain is
            // asked, and no approval key is made for it.
            let kept = cc_app::allowlist_file(file)?.kept(&approval_key(env)?);
            for e in &kept.entries {
                say(Line::AllowlistEntry {
                    tool: e.tool.clone(),
                    host: e.host.clone(),
                    args: compact(&e.args),
                    slots: e.slots(),
                });
            }
            say(Line::Allowlist {
                file: file.display().to_string(),
                entries: kept.entries.len(),
                holds: kept.voided.is_none(),
                running: false,
            });
            match kept.voided {
                None => Ok(EXIT_OK),
                Some(why) => Err(HarnessError::App(AppError::Work(why))),
            }
        }
    }
}

/// What a run sent the chat model, in a sentence (S458): a host that gave no count says so, never
/// a zero.
fn sent_words(calls: usize, chat: Option<u64>, write: Option<u64>) -> String {
    let count = |n: Option<u64>| match n {
        Some(n) => format!("{n} tokens"),
        None => "tokens not counted".to_string(),
    };
    match calls {
        0 => "The chat model was not asked.".to_string(),
        n => format!(
            "The chat model was sent {} in {}; the writing of the answer, {}.",
            count(chat),
            plural(n, "call", "calls"),
            count(write)
        ),
    }
}

/// A run's timing for a person (S237): each call on a line, then where the prompts' characters went.
fn timing_words(seconds: f64, calls: &[cc_app::timing::CallTiming]) -> String {
    let in_calls: f64 = calls.iter().map(|c| c.seconds).sum();
    let mut s = format!(
        "Timing: {seconds:.0} s in all; {} chat-model calls took {in_calls:.0} s between them.\n",
        calls.len()
    );
    for (i, c) in calls.iter().enumerate() {
        let tokens = match (c.tokens_in, c.tokens_out) {
            (Some(i), Some(o)) => format!("{i} tokens in, {o} out"),
            _ => "tokens not counted".to_string(),
        };
        s.push_str(&format!(
            "  {:>2}. at {:>4.0} s  {:<10} {:>5.1} s  {}{}{}  prompt {} chars ({})  on {} at {}\n",
            i + 1,
            c.at,
            c.role,
            c.seconds,
            tokens,
            if c.think { ", thinking" } else { "" },
            match (c.cached, c.finished) {
                (true, _) => ", from the cache",
                (_, false) => ", did not finish",
                _ => "",
            },
            c.prompt_chars + c.system_chars + c.schema_chars,
            c.sections
                .iter()
                .map(|(name, chars)| format!("{name} {chars}"))
                .chain([
                    format!("system {}", c.system_chars),
                    format!("schema {}", c.schema_chars),
                ])
                .collect::<Vec<_>>()
                .join(", "),
            c.model,
            c.host,
        ));
    }
    s.trim_end().to_string()
}

/// Asks, printing the step list as it streams, then the answer or why there is none. With `in_chat`, the
/// question is a turn of the project's chat after the turn it names (none for a new line). With
/// `research`, the question is researched (S082), and its page in the Wiki is printed after its answer.
/// A task as the window says it (S237): the kind chosen, if any, and the open file in a run's words.
type AsWindow = (Option<cc_core::TaskKind>, Option<String>);

/// What `--kind`, `--open` and `--selection` say of a task, as the window says it (S237): the kind by its
/// key, and the open file in the words a run is shown it. None when none was given. A kind there is not, a
/// file that cannot be read, a selection it does not hold, or an edit with no open file is refused.
fn as_window(
    kind: Option<&str>,
    open: Option<&std::path::Path>,
    selection: Option<&str>,
) -> Result<Option<AsWindow>, HarnessError> {
    let refused = |problem: &'static str, message: String, next: &str| {
        HarnessError::App(AppError::Work(Entry::new(problem, message, next)))
    };
    if kind.is_none() && open.is_none() {
        return Ok(None);
    }
    let kind = match kind {
        Some(key) => Some(cc_core::kind_from_key(key).ok_or_else(|| {
            refused(
                "harness/no-such-kind",
                format!("There is no kind of task called {key}."),
                "Give --kind as answer, research, fill, draft, edit, transform, organise or chat.",
            )
        })?),
        None => None,
    };
    let open = match open {
        Some(file) => {
            let name = file.file_name().map_or_else(
                || file.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let cannot = |why: String| {
                refused(
                    "harness/open-not-read",
                    why,
                    "Give --open a Word file, and --selection words that file holds.",
                )
            };
            let bytes = std::fs::read(file)
                .map_err(|e| cannot(format!("{} could not be read: {e}.", file.display())))?;
            let opened = cc_app::open::OpenFile::of_docx(&name, &bytes, selection.unwrap_or(""))
                .map_err(cannot)?;
            Some(opened.words())
        }
        None => None,
    };
    if kind == Some(cc_core::TaskKind::Edit) && open.is_none() {
        return Err(refused(
            "harness/edit-needs-open",
            "An edit works on the open document, and none was given.".into(),
            "Name the Word file with --open, and what is selected with --selection.",
        ));
    }
    Ok(Some((kind, open)))
}

#[allow(clippy::too_many_arguments)]
fn ask(
    app: &App,
    p: &ProjectEntry,
    question: &str,
    in_chat: Option<Option<u32>>,
    research: bool,
    as_window: Option<AsWindow>,
    timing: bool,
    tokens: bool,
    trace: bool,
    say: &mut dyn FnMut(Line),
) -> Result<u8, HarnessError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| HarnessError::Runtime(e.to_string()))?;
    let routes: Routes = rt.block_on(app.routes(app.ask_level(p)))?;
    let model_of = |role: Option<cc_core::Role>| {
        role.and_then(|r| routes.get(pool_role(r)))
            .map(|r| r.model.clone())
    };
    // The host wants a frame sink it can send across threads; the printing stays on this one.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Frame>();
    let cancel = cc_host::Cancel::new();
    let frames = move |f| {
        let _ = tx.send(f);
    };
    if timing {
        cc_app::timing::start();
    }
    let began = std::time::Instant::now();
    let asking = async {
        match (&as_window, in_chat) {
            // As the window asks (S237): a turn of the chat, after the turn named or a new line.
            (Some((kind, open)), after) => {
                let after = after.flatten();
                let asking = cc_app::Asking {
                    kind: *kind,
                    open: open.as_deref(),
                };
                app.ask_in_chat_as(p, question, &routes, after, asking, frames, &cancel)
                    .await
                    .map(|(asked, turn)| (asked, Some((turn, after)), None))
            }
            (None, in_chat) => match in_chat {
                Some(after) => app
                    .ask_in_chat(p, question, &routes, after, frames, &cancel)
                    .await
                    .map(|(asked, turn)| (asked, Some((turn, after)), None)),
                None if research => app
                    .research(p, question, &routes, frames, &cancel)
                    .await
                    .map(|r| (r.asked, None, Some(r.page))),
                // As the window asks with no kind chosen (S384): the kind open, System One's route acting.
                None => app
                    .ask_as_window(p, question, &routes, frames, &cancel)
                    .await
                    .map(|asked| (asked, None, None)),
            },
        }
    };
    let printing = async {
        while let Some(frame) = rx.recv().await {
            if !tokens && matches!(frame, Frame::Token { .. } | Frame::Thinking { .. }) {
                continue;
            }
            let model = match &frame {
                Frame::StepStarted { role, .. } => model_of(*role),
                _ => None,
            };
            say(Line::Frame { frame, model });
        }
    };
    let (asked, ()) = rt.block_on(futures_util::future::join(asking, printing));
    // The run's calls, said even when the run failed: what it spent before it did is the measure (S237).
    let timed = timing.then(|| Line::Timing {
        seconds: began.elapsed().as_secs_f64(),
        calls: cc_app::timing::take(),
    });
    let asked = match asked {
        Ok(asked) => asked,
        Err(e) => {
            if let Some(t) = timed {
                say(t);
            }
            return Err(e.into());
        }
    };
    let (mut asked, turn, page) = asked;
    let answered = asked.answer.is_some();
    // Where each step's time went, said after everything else the ask says (S449).
    let spans = std::mem::take(&mut asked.spans);
    // The review comes once the answer is said (S099), and never fails the ask. With lesson writing
    // off it asks nothing, so nothing is kept for it.
    let to_review = asked
        .answer
        .clone()
        .filter(|_| app.writes_lessons(p).unwrap_or(false));
    if let Some(answer) = asked.answer {
        say(Line::Answer { answer });
    }
    // What the question taught the person's profile, in a chat (S104): said, never written silently.
    if !asked.taught.remembered.is_empty() || asked.taught.not_kept.is_some() {
        say(Line::Remembered {
            remembered: asked
                .taught
                .remembered
                .into_iter()
                .map(|r| r.words)
                .collect(),
            not_kept: asked.taught.not_kept,
        });
    }
    // What the research searched, read and took, as its page in the Wiki says it (S082): after the
    // answer, which is said first whatever became of the page, and alone when the run gave none, as when
    // nobody was there to allow a search. A page that was not written is a caveat of the answer already;
    // with no answer it is said here.
    match page {
        Some(Ok(page)) => say(Line::ResearchPage {
            path: page.path,
            body: page.body,
        }),
        Some(Err(words)) if !answered => say(Line::ResearchPageNotKept { words }),
        _ => {}
    }
    if let Some(answer) = to_review {
        review_said(&rt, app, p, &answer, &routes, &cancel, say);
    }
    if let Some((turn, after)) = turn {
        say(Line::ChatTurn { turn, after });
    }
    if let Some(t) = timed {
        say(t);
    }
    if trace {
        for span in spans {
            say(Line::Span { span });
        }
    }
    Ok(match asked.outcome {
        Outcome::Delivered { .. } => EXIT_OK,
        Outcome::NeedsApproval { .. } => EXIT_NEEDS_APPROVAL,
        Outcome::Failed { failure } => {
            say(Line::Error {
                problem: "run/failed",
                message: failure.message,
                next_step: failure.next_step,
            });
            EXIT_FAILED
        }
        Outcome::OverBudget { .. } | Outcome::Stopped { .. } => EXIT_FAILED,
    })
}

/// Reviews a delivered answer's run and says what the review came to (S099): a lesson kept, none, a lesson
/// refused with why, or that the review did not run. A review that fails is said and nothing more: the
/// answer stands.
fn review_said(
    rt: &tokio::runtime::Runtime,
    app: &App,
    p: &ProjectEntry,
    answer: &AnswerReport,
    routes: &Routes,
    cancel: &cc_host::Cancel,
    say: &mut dyn FnMut(Line),
) {
    let (state, words) = match rt.block_on(app.review(p, answer, routes, cancel)) {
        Ok(reviewed) => (reviewed.key(), reviewed.words()),
        Err(e) => (
            "failed",
            Some(format!("The review did not run. {}", e.entry().message)),
        ),
    };
    if let Some(words) = words {
        say(Line::Reviewed { state, words });
    }
}

/// What `harness eval` scores: one key over a project, or every key of a set (S092).
enum EvalOf<'a> {
    Key {
        project: Option<&'a str>,
        key: &'a std::path::Path,
    },
    Set(&'a std::path::Path),
}

/// How `harness eval` runs: asked several times, or scoring one Word file (S095).
struct EvalOpts<'a> {
    /// The runs of each task, on each arm of a paired eval.
    runs: u32,
    answers: Option<&'a std::path::Path>,
    response: Option<&'a std::path::Path>,
    /// The roles asked again from the second run on; none for the default.
    fresh: &'a [String],
    /// Arm A: the levers as the options set them (S093).
    arm: eval::Arm,
    mode: EvalMode,
}

/// What `harness eval`'s runs measure (S093): the harness as set, two arms paired, or the noise floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EvalMode {
    Runs,
    /// Each task asked on arm A and arm B in turn, compared against its noise floor.
    Pairs {
        b: eval::Arm,
    },
    /// Each task asked twice on the same harness, the difference kept as its floor.
    Noise,
}

/// One task of an eval: a key read, its project found, and its rows placed in what the project read.
struct EvalTask {
    path: PathBuf,
    name: String,
    key: eval::Key,
    project: ProjectEntry,
    placed: Vec<eval::Placed>,
    req_placed: Vec<eval::Placed>,
    /// Every document's parsed text by id, for the figure check (S135).
    texts: std::collections::BTreeMap<String, String>,
    /// The SHA-256 of the key's file, which its noise floor is kept against (S093).
    hash: String,
    /// The file a document task reads, and its bytes, read when the key is loaded (S095).
    document: Option<(PathBuf, Vec<u8>)>,
}

/// Where a task's file is: beside its key, unless its path is absolute (S095).
fn task_file_path(key: &std::path::Path, file: &str) -> PathBuf {
    let f = std::path::Path::new(file);
    if f.is_absolute() {
        f.to_path_buf()
    } else {
        key.parent().unwrap_or(std::path::Path::new(".")).join(f)
    }
}

/// Reads a document task's file and sees that the task can use it before anything is asked (S095): a
/// response document its slots can be found in, a Word file holding the paragraph to revise, a deck
/// template the deck can be written in.
fn task_file(
    key: &std::path::Path,
    task: &eval::Task,
) -> Result<Option<(PathBuf, Vec<u8>)>, HarnessError> {
    let Some(file) = task.file() else {
        return Ok(None);
    };
    let path = task_file_path(key, file);
    let unusable = |why: String| HarnessError::TaskFileUnread {
        path: path.clone(),
        why,
    };
    let bytes = std::fs::read(&path).map_err(|e| unusable(e.to_string()))?;
    let fits = match task {
        eval::Task::Answer | eval::Task::Research => Ok(()),
        eval::Task::DraftSection { .. } => empty_slot_to_fill(&bytes),
        eval::Task::ReviseClause { paragraph, .. } => cc_office::replace_paragraph_tracked(
            &bytes,
            &cc_office::ParagraphTarget::Index(paragraph - 1),
            "-",
            &cc_office::Revision::agent("2000-01-01T00:00:00Z"),
            None,
        )
        .map(|_| ())
        .map_err(|e| e.to_string()),
        eval::Task::Deck { .. } => cc_office::write_pptx(
            &cc_office::DeckDraft {
                title: "-".into(),
                slides: Vec::new(),
                run: None,
                harness: None,
            },
            Some(&bytes),
        )
        .map(|_| ())
        .map_err(|e| e.to_string()),
    };
    fits.map_err(unusable)?;
    Ok(Some((path, bytes)))
}

/// Whether a response document has an empty slot a draft-section run could fill (S095), read as a run reads
/// it: by the rules, or with System One's calls beside them, at most every paragraph it is asked of called
/// a question. A file with none by either reading is refused, as its every run would fill nothing.
fn empty_slot_to_fill(bytes: &[u8]) -> Result<(), String> {
    let to_fill = |s: &cc_office::Slots| s.slots.iter().any(|s| s.existing.trim().is_empty());
    let by_rules = cc_office::find_slots(bytes).map_err(|e| e.to_string())?;
    if to_fill(&by_rules) {
        return Ok(());
    }
    let every: std::collections::BTreeMap<u32, bool> = cc_office::read_blocks_of(bytes)
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|b| slots::askable(&b.label()))
        .map(|b| (b.index, true))
        .collect();
    let widest = cc_office::find_slots_with(bytes, &every).map_err(|e| e.to_string())?;
    if to_fill(&widest) {
        Ok(())
    } else if by_rules.slots.is_empty() && widest.slots.is_empty() {
        Err("it has no slot to fill".into())
    } else {
        Err("every slot it has is answered already, so there is no empty slot to fill".into())
    }
}

/// Reads a key and places its rows in its project, the one named or else the key's own; with the rows
/// refused, each with why (S092).
fn load_task(
    app: &App,
    path: &std::path::Path,
    project: Option<&str>,
) -> Result<(EvalTask, Vec<String>), HarnessError> {
    let md = std::fs::read_to_string(path).map_err(|e| HarnessError::KeyUnread {
        path: path.to_path_buf(),
        why: e.to_string(),
    })?;
    let hash = cc_app::working::stamp_of(md.as_bytes());
    let key = eval::parse_key(&md).map_err(|e| HarnessError::KeyFormat {
        path: path.to_path_buf(),
        what: match e {
            eval::KeyProblem::NoQuestion => "'## Question' section with a question",
            eval::KeyProblem::NoRows => {
                "rows in its '## Supporting quotes' table or its '## Requirements' table"
            }
            eval::KeyProblem::TaskKind => {
                "task kind it knows ('## Task' kind: answer, research, draft-section, revise-clause or deck)"
            }
            eval::KeyProblem::TaskFile => {
                "file for its task ('## Task' file: the response document, or the Word file to revise)"
            }
            eval::KeyProblem::TaskParagraph => {
                "paragraph for its revise-clause task ('## Task' paragraph: counting from 1)"
            }
        },
    })?;
    let Some(wanted) = project.or(key.project.as_deref()) else {
        return Err(HarnessError::NoProjectForKey(path.to_path_buf()));
    };
    let document = task_file(path, &key.task)?;
    let p = find(app, wanted)?;
    let folders: Vec<(PathBuf, String)> = app
        .folders(&p.id)?
        .into_iter()
        .map(|f| (f.path, f.prefix))
        .collect();
    let held = |file: &str| eval::held_by(&folders, file);
    let store = app.open_project(&p.id)?;
    let mut texts = std::collections::BTreeMap::new();
    for d in cc_ingest::documents(&store).map_err(AppError::from)? {
        if let Some(parsed) = cc_ingest::parsed(&store, &d.id).map_err(AppError::from)? {
            texts.insert(d.id, parsed.text);
        }
    }
    let placed = eval::place_rows(&store, &key, &held)?;
    let req_placed = eval::place_requirements(&store, &key, &held)?;
    drop(store);
    let refused = eval::refused_rows(&key, &placed);
    Ok((
        EvalTask {
            path: path.to_path_buf(),
            name: eval::task_name(path),
            key,
            project: p,
            placed,
            req_placed,
            texts,
            hash,
            document,
        },
        refused,
    ))
}

/// Every model and host a project's roles route to, each role's spread included, then System One.
fn routes_used(routes: &Routes) -> Vec<eval::Route> {
    let mut out: Vec<eval::Route> = Vec::new();
    for role in Role::ALL {
        for r in routes.spread(role) {
            out.push(eval::Route {
                role: role.words().to_string(),
                model: r.model.clone(),
                host: r.address.clone(),
            });
        }
    }
    if let Some(r) = routes.system_one() {
        out.push(eval::Route {
            role: "System One".into(),
            model: r.model.clone(),
            host: r.address.clone(),
        });
    }
    out
}

/// Loads every key first, refusing any row nothing in its project's folders holds, then runs each task
/// with its summary, the set's summary after a set's, and keeps the results as JSON in the data folder
/// (S092).
fn run_eval(
    app: &App,
    of: EvalOf<'_>,
    opts: EvalOpts<'_>,
    json: bool,
    say: &mut dyn FnMut(Line),
) -> Result<u8, HarnessError> {
    let (target, set, paths, given) = match of {
        EvalOf::Key { project, key } => {
            (key.to_path_buf(), false, vec![key.to_path_buf()], project)
        }
        EvalOf::Set(dir) => {
            let keys = eval::set_keys(dir).map_err(|e| HarnessError::SetUnread {
                path: dir.to_path_buf(),
                why: e.to_string(),
            })?;
            if keys.is_empty() {
                return Err(HarnessError::EmptySet(dir.to_path_buf()));
            }
            (dir.to_path_buf(), true, keys, None)
        }
    };
    // A key that is not a public sample is never run from inside a repository, nor are answers written
    // into one, where they could be committed (S094).
    let marks = guard_keys(&target, set, &paths)?;
    if let Some(dir) = opts.answers
        && !marks.iter().all(|m| m.is_public())
        && let Some(repo) = eval::work_tree_of(dir)
    {
        return Err(HarnessError::AnswersInRepository {
            path: dir.to_path_buf(),
            repo,
        });
    }
    let mut tasks = Vec::new();
    let mut refused = Vec::new();
    for path in &paths {
        let (task, rows) = load_task(app, path, given)?;
        for r in rows {
            refused.push(if set {
                format!("{} row {r}", file_name(&task.path))
            } else {
                format!("row {r}")
            });
        }
        tasks.push(task);
    }
    if !refused.is_empty() {
        return Err(HarnessError::KeyRowsUnheld {
            path: target,
            set,
            rows: refused,
        });
    }
    let name = eval::task_name(&target);
    // A private eval's log keeps its scores only (S094): a key marked private, or a project asked as
    // Private, with why.
    let scores_only: Option<String> = if marks.iter().any(|m| m.private) {
        Some(if set {
            "a key of the set is marked private".into()
        } else {
            "the key is marked private".into()
        })
    } else {
        tasks
            .iter()
            .find(|t| app.ask_level(&t.project) == cc_models::Sensitivity::Private)
            .map(|t| format!("the project {} is Private", t.project.name))
    };
    // Nothing is asked of a project that would be scored as a reading it does not hold (S046).
    if opts.response.is_none() {
        for task in &tasks {
            reading_scored(app, &task.project, &opts)?;
        }
    }
    let mut log: Vec<serde_json::Value> = Vec::new();
    // A project an arm read otherwise than it is set that could not be read as set again (S046): the
    // eval ends there, and on this, once what was asked is said and kept.
    let mut not_put_back: Option<HarnessError> = None;
    // Each arm's task scores: one arm, or two in a paired eval (S093).
    let mut scores: Vec<Vec<eval::TaskScore>> = Vec::new();
    // The task the lines are of, by its place in the set, which a private log names it by.
    let task_now = std::cell::Cell::new(1usize);
    {
        let mut kept = |line: Line| {
            if !matches!(line, Line::EvalAsking { .. } | Line::ExtractPart { .. })
                && let Ok(mut v) = serde_json::to_value(&line)
            {
                if scores_only.is_some() {
                    eval::scores_only(&mut v, task_now.get());
                }
                log.push(v);
            }
            say(line);
        };
        if let EvalMode::Pairs { b } = opts.mode {
            kept(Line::EvalArms {
                a: opts.arm,
                b,
                runs: opts.runs,
            });
        }
        let of_n = tasks.len();
        for (i, task) in tasks.iter().enumerate() {
            task_now.set(i + 1);
            let place = set.then(|| (name.as_str(), i + 1, of_n));
            let asked = eval_task(app, task, &opts, place, json, &mut kept)?;
            for (n, score) in asked.scores.into_iter().enumerate() {
                if scores.len() <= n {
                    scores.push(Vec::new());
                }
                scores[n].push(score);
            }
            if asked.not_put_back.is_some() {
                not_put_back = asked.not_put_back;
                break;
            }
        }
        if set {
            let paired = scores.len() > 1;
            for (n, arm) in scores.into_iter().enumerate() {
                kept(Line::EvalSetSummary {
                    set: name.clone(),
                    arm: paired.then(|| arm_label(n).to_string()),
                    totals: eval::set_totals(&arm),
                    tasks: arm,
                });
            }
        }
    }
    let date = today();
    match eval::log_path(app.data_dir().root(), &date, &name) {
        Ok(path) => {
            // A private log names its key by its name alone, never its path (S094).
            let key = match &scores_only {
                Some(_) => name.clone(),
                None => target.display().to_string(),
            };
            let body = serde_json::json!({
                "set": set.then(|| name.clone()),
                "key": (!set).then_some(key),
                "private": scores_only.is_some(),
                "date": date,
                "lines": log,
            });
            let written = path
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| {
                    std::fs::write(
                        &path,
                        serde_json::to_string_pretty(&body).unwrap_or_default(),
                    )
                });
            written.map_err(|e| HarnessError::NotWritten {
                path: path.clone(),
                why: e.to_string(),
            })?;
            say(Line::EvalLog {
                path: path.display().to_string(),
                scores_only,
            });
        }
        Err(words) => say(Line::EvalLogNotKept { words }),
    }
    match not_put_back {
        Some(e) => Err(e),
        None => Ok(EXIT_OK),
    }
}

/// Each key's marks, read before anything else is done (S094); refused when a key not marked public lies
/// inside a git work tree, where it could be committed, naming the key, or the set and each such key. A key
/// that cannot be read is left to its loading to say so.
fn guard_keys(
    target: &std::path::Path,
    set: bool,
    paths: &[PathBuf],
) -> Result<Vec<eval::Marks>, HarnessError> {
    let mut marks = Vec::new();
    let mut repo: Option<PathBuf> = None;
    let mut unmarked = Vec::new();
    for path in paths {
        let Ok(md) = std::fs::read_to_string(path) else {
            marks.push(eval::Marks::default());
            continue;
        };
        let m = eval::marks(&md);
        if !m.is_public()
            && let Some(tree) = eval::work_tree_of(path)
        {
            repo.get_or_insert(tree);
            unmarked.push(file_name(path));
        }
        marks.push(m);
    }
    match repo {
        Some(repo) => Err(HarnessError::KeyInRepository {
            path: target.to_path_buf(),
            repo,
            keys: set.then_some(unmarked),
        }),
        None => Ok(marks),
    }
}

/// Today, `YYYY-MM-DD`, in UTC.
fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    eval::utc_date(now)
}

/// A paired eval's arms by their place: A, then B (S093).
fn arm_label(n: usize) -> &'static str {
    if n == 0 { "A" } else { "B" }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// A paired eval's readings of a project (S046), when arm B's `passes` names how it is read. The
/// project's setting is never changed: an arm that reads it otherwise has its documents read so for the
/// arm's runs, and they are read as set again when the eval ends, however it ends.
struct Readings {
    /// How the project is set.
    set: cc_extract::Passes,
    /// The hosts a reading is asked of.
    routes: Routes,
    /// How the project's documents are read now, once this eval has made sure of it.
    now: Option<cc_extract::Passes>,
    /// An arm read them, or began to, otherwise than the project is set.
    otherwise: bool,
}

/// What asking a task gave: its scores for each arm, and, when an arm read the project otherwise than
/// it is set and it could not be read as set again, why (S046).
struct TaskAsked {
    scores: Vec<eval::TaskScore>,
    not_put_back: Option<HarnessError>,
}

/// Refuses, before anything is asked, an eval that would score a project as a reading it does not hold
/// (S046). Arms that read it as it is set need every document read so: one switched and not yet mapped
/// again, or left read the other way by an eval that was stopped, is mapped first. An arm B whose
/// `passes` names the way the project is read already, and nothing else, would be arm A again.
fn reading_scored(app: &App, p: &ProjectEntry, opts: &EvalOpts<'_>) -> Result<(), HarnessError> {
    let set = app.passes(p)?;
    match opts.mode {
        // Each arm's reading is made before its runs.
        EvalMode::Pairs { b } if b.passes.is_some() => {
            if b.same_on(&opts.arm, set) {
                return Err(HarnessError::ArmReadsAlike {
                    project: p.name.clone(),
                    passes: set.key(),
                });
            }
        }
        _ => {
            let documents = app.read_otherwise(p)?;
            if documents > 0 {
                return Err(HarnessError::ReadOtherwise {
                    project: p.name.clone(),
                    set: set.key(),
                    documents,
                });
            }
        }
    }
    Ok(())
}

/// Reads a project's documents into its graph as an arm of a paired eval reads them (S046), or, with no
/// arm, as the project is set again; nothing is asked or said when they are read so already. The
/// project's setting is left as it is. What the reading will ask is said before it starts, and each part
/// as it is read; a call made before is answered from the saved replies, and the reading says how many
/// were and how many were asked. An extraction that cannot run, stops part way or reads no part is an
/// error, as the arm would not be what it is called; so is a part that cannot be read as set again, whose
/// document keeps the other reading. Parts an arm could not read among others it read are said, with what
/// stands in their place.
#[allow(clippy::too_many_arguments)]
fn read_project_as(
    app: &App,
    p: &ProjectEntry,
    rt: &tokio::runtime::Runtime,
    routes: &Routes,
    passes: cc_extract::Passes,
    arm: Option<&str>,
    json: bool,
    say: &mut dyn FnMut(Line),
) -> Result<(), HarnessError> {
    if app.unread_as(p, passes)?.calls == 0 {
        return Ok(());
    }
    let not_read = |why: String| HarnessError::ArmNotRead {
        project: p.name.clone(),
        arm: arm.map(str::to_string),
        passes: passes.key(),
        why,
    };
    let before = app.cache().counts();
    let extraction = rt.block_on(app.extract_as(p, routes, passes, |step| match step {
        ExtractStep::Estimated {
            estimate,
            model,
            host,
            minutes,
        } => say(Line::EvalReading {
            arm: arm.map(str::to_string),
            passes: passes.key(),
            documents: estimate.documents,
            calls: estimate.calls,
            characters: estimate.characters,
            input_tokens: estimate.input_tokens,
            host: host.to_string(),
            model: model.to_string(),
            minutes,
        }),
        // Progress, as a map says it; a line of output for a person, not a result.
        ExtractStep::Part { path, done, total } => {
            if !json {
                say(Line::ExtractPart {
                    path: path.to_string(),
                    done,
                    total,
                });
            }
        }
        // The window's telling of a map (S296, S298), and each call's time, a map's own to log (S326).
        ExtractStep::Doing(_)
        | ExtractStep::WikiPlan(..)
        | ExtractStep::WikiPage(_)
        | ExtractStep::Call { .. } => {}
    }))?;
    let after = app.cache().counts();
    match extraction {
        // A fast map reads nothing in depth (arc F1): the arm is the fast map's.
        Extraction::Fast(fast) if fast.stopped => {
            Err(not_read("the fast map stopped before it finished".into()))
        }
        Extraction::Fast(_) => Ok(()),
        Extraction::NoChatModel => Err(not_read("no chat model can act as the extractor".into())),
        Extraction::Ran(ran) if ran.stopped => Err(not_read(ran.lost.map_or_else(
            || "the extraction stopped before it finished".to_string(),
            |lost| lost.message,
        ))),
        // A part that fails keeps its document's earlier reading, so with none read the graph is the
        // other arm's still.
        Extraction::Ran(ran) if ran.report.parts_done == 0 && !ran.report.failures.is_empty() => {
            Err(not_read(format!(
                "none of its {} could be read: {}",
                plural(ran.report.failures.len(), "part", "parts"),
                ran.report.failures[0].why
            )))
        }
        // Read as set again, a part that fails leaves its document as the arm read it.
        Extraction::Ran(ran) if arm.is_none() && !ran.report.failures.is_empty() => {
            Err(not_read(format!(
                "{} could not be read: {}",
                plural(ran.report.failures.len(), "part", "parts"),
                ran.report.failures[0].why
            )))
        }
        Extraction::Ran(ran) => {
            say(Line::EvalRead {
                arm: arm.map(str::to_string),
                passes: passes.key(),
                parts: ran.report.parts_done,
                failed: ran.report.failures.len(),
                asked: after.asked.saturating_sub(before.asked),
                answered: after.answered.saturating_sub(before.answered),
            });
            Ok(())
        }
    }
}

/// Asks one task ([`eval_runs`]). When arm B's `passes` names how the project is read (S046), each arm's
/// runs are asked together over one reading of it, and however they end the project is read as it is set
/// again: after the task's results are said, so a reading that cannot be put back loses none of them.
fn eval_task(
    app: &App,
    task: &EvalTask,
    opts: &EvalOpts<'_>,
    place: Option<(&str, usize, usize)>,
    json: bool,
    say: &mut dyn FnMut(Line),
) -> Result<TaskAsked, HarnessError> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| HarnessError::Runtime(e.to_string()))?;
    let p = &task.project;
    let mut readings = match opts.mode {
        EvalMode::Pairs { b } if b.passes.is_some() && opts.response.is_none() => Some(Readings {
            set: app.passes(p)?,
            routes: rt.block_on(app.routes(app.level(p)))?,
            now: None,
            otherwise: false,
        }),
        _ => None,
    };
    let asked = eval_runs(app, task, opts, place, json, &rt, readings.as_mut(), say);
    let put_back = match &readings {
        Some(r) if r.otherwise => {
            // No role is asked again for it: it is put back from the saved replies where they are kept.
            app.cache().end_refresh();
            read_project_as(app, p, &rt, &r.routes, r.set, None, json, say)
        }
        _ => Ok(()),
    };
    match (asked, put_back) {
        (Ok(scores), put_back) => Ok(TaskAsked {
            scores,
            not_put_back: put_back.err(),
        }),
        (Err(e), Ok(())) => Err(e),
        // The eval ends on its own error; that the project is not as it is set is said beside it.
        (Err(e), Err(not_put_back)) => {
            let entry = not_put_back.entry();
            say(Line::EvalNotPutBack {
                message: entry.message,
                next_step: entry.next_step,
            });
            Err(e)
        }
    }
}

/// Asks one task's question `runs` times over its project as mapped and scores each answer, or scores a
/// Word file with nothing asked; the task's score for a set, one for each arm of a paired eval, and none
/// for a Word file. A noise run keeps the task's floor, and a paired one reads it (S093).
#[allow(clippy::too_many_arguments)]
fn eval_runs(
    app: &App,
    task: &EvalTask,
    opts: &EvalOpts<'_>,
    place: Option<(&str, usize, usize)>,
    json: bool,
    rt: &tokio::runtime::Runtime,
    mut readings: Option<&mut Readings>,
    say: &mut dyn FnMut(Line),
) -> Result<Vec<eval::TaskScore>, HarnessError> {
    let EvalOpts {
        runs,
        answers,
        response,
        fresh,
        arm,
        mode,
    } = *opts;
    let fresh: Vec<String> = if fresh.is_empty() {
        FRESH_ROLES.iter().map(|r| r.to_string()).collect()
    } else {
        fresh.to_vec()
    };
    let EvalTask {
        path: key_path,
        key,
        project: p,
        placed,
        req_placed,
        texts,
        ..
    } = task;
    let unplaced = |file: &str, x: &eval::Placed| match x {
        eval::Placed::At { .. } => None,
        eval::Placed::FileNotRead => Some(format!("{file}: the project did not read it")),
        eval::Placed::FileAbsent => Some(format!("{file}: no folder of the project holds it")),
        eval::Placed::QuoteNotFound => Some(format!("{file}: its text does not hold the quote")),
    };
    let requirements_unplaced: Vec<String> = key
        .requirements
        .iter()
        .zip(req_placed)
        .filter_map(|(r, x)| unplaced(&r.file, x).map(|why| format!("{} ({why})", r.n)))
        .collect();
    // In a set, each task's answers go to a folder of its own.
    let answers: Option<PathBuf> = answers.map(|dir| match place {
        Some(_) => dir.join(&task.name),
        None => dir.to_path_buf(),
    });
    if let Some(dir) = &answers {
        std::fs::create_dir_all(dir).map_err(|e| HarnessError::NotWritten {
            path: dir.clone(),
            why: e.to_string(),
        })?;
    }
    let scoreable = placed
        .iter()
        .filter(|x| matches!(x, eval::Placed::At { .. }))
        .count();
    let not_scoreable: Vec<String> = key
        .rows
        .iter()
        .zip(placed)
        .filter_map(|(r, x)| unplaced(&r.file, x).map(|why| format!("{} ({why})", r.sentence)))
        .collect();
    let not_scoreable = eval::grouped(&not_scoreable);
    say(Line::EvalStart {
        set: place.map(|(set, _, _)| set.to_string()),
        task: place.map_or(1, |(_, n, _)| n),
        tasks: place.map_or(1, |(_, _, of)| of),
        project: p.name.clone(),
        key: key_path.display().to_string(),
        question: key.question.clone(),
        rows: key.rows.len(),
        scoreable,
        not_scoreable,
        requirements: key.requirements.len(),
        requirements_unplaced,
        makes: key.task.clone(),
    });
    // Asked as it is read: a project read in two passes says so, as its map does (S046).
    if readings.is_none() && response.is_none() && app.passes(p)? == cc_extract::Passes::Two {
        say(Line::EvalTwoPasses {
            project: p.name.clone(),
        });
    }
    let routes: Routes = rt.block_on(app.routes(app.ask_level(p)))?;
    let models = routes_used(&routes);
    // The meaning check's decision model: the app's System One model (ADR 0069).
    let judge: Result<(cc_models::OllamaSystemOne, String), String> =
        if key.lines.is_empty() && key.requirements.is_empty() {
            Err("the key's expected answer has no numbered lines".into())
        } else {
            system_one(&routes, Some(p.id.clone()))
        };
    if let Some(path) = response {
        let started = std::time::Instant::now();
        let unread = |why: String| HarnessError::ResponseUnread {
            path: path.to_path_buf(),
            why,
        };
        let bytes = std::fs::read(path).map_err(|e| unread(e.to_string()))?;
        let candidates = eval::candidates_of_docx(&bytes).map_err(|e| unread(e.to_string()))?;
        // A key line is made only by a supported claim (S092): one the app anchored whose anchor stands.
        let texts = eval::supported_candidate_texts(&candidates);
        let meaning = lines_by_meaning(rt, &judge, key, &texts);
        let requirements = check_requirements(rt, &judge, key, &candidates);
        say(Line::EvalResponse {
            file: path.display().to_string(),
            passages: candidates.len(),
            anchored: candidates.iter().filter(|c| c.cited).count(),
            supported: texts.len(),
            meaning,
            requirements,
            check: eval::file_check(&bytes, false),
            seconds: started.elapsed().as_secs(),
        });
        return Ok(Vec::new());
    }
    // A paired eval's arms, asked in turn; else the one arm the options set (S093).
    let arms: Vec<(Option<&'static str>, eval::Arm)> = match mode {
        EvalMode::Pairs { b } => vec![(Some(arm_label(0)), arm), (Some(arm_label(1)), b)],
        EvalMode::Runs | EvalMode::Noise => vec![(None, arm)],
    };
    // In paired and noise runs every run is a new sample of the roles under test, the first too, so that
    // no run is a replay of an earlier one (S093).
    let sampled = mode != EvalMode::Runs;
    let total = runs * arms.len() as u32;
    let cancel = cc_host::Cancel::new();
    let mut tallies: Vec<Tally> = arms.iter().map(|_| Tally::default()).collect();
    let mut sentences_total = 0;
    let traps_total = {
        let mut t: Vec<&str> = key.traps.iter().map(|t| t.trap.as_str()).collect();
        t.dedup();
        t.len()
    };
    if total > 1 {
        let named: Vec<String> = fresh.iter().map(|r| role_words(r)).collect();
        say(Line::EvalFresh {
            roles: fresh.clone(),
            words: if sampled {
                format!(
                    "Every run asks the {} again, the first too; every other call is answered from the saved replies where it can be.",
                    and_list(&named)
                )
            } else {
                format!(
                    "From run 2, the {} are asked again; every other call is answered from the saved replies where it can be.",
                    and_list(&named)
                )
            },
        });
    }
    for run in 1..=total {
        // The arms take the runs in turn; when arm B names how the project is read (S046), each arm's
        // runs are asked together, arm A's first, so the project is read once for each and every run of
        // an arm rests on the same reading.
        let at = match &readings {
            Some(_) => ((run - 1) / runs) as usize,
            None => (run as usize - 1) % arms.len(),
        };
        let (label, levers) = arms[at];
        let label = label.map(str::to_string);
        let t = &mut tallies[at];
        app.set_levers(levers.levers());
        if let Some(r) = readings.as_deref_mut() {
            let reads = levers.reads(r.set);
            if r.now != Some(reads) {
                // A reading is no sample of the roles under test: whatever the runs ask again, its
                // calls made before are answered from the saved replies.
                app.cache().end_refresh();
                r.otherwise |= reads != r.set;
                read_project_as(app, p, rt, &r.routes, reads, label.as_deref(), json, say)?;
                r.now = Some(reads);
            }
        }
        if !json {
            say(Line::EvalAsking {
                run,
                of: total,
                arm: label.clone(),
            });
        }
        // Each run after the first is a new sample of the roles under test (S153).
        if run > 1 || sampled {
            app.cache().refresh(fresh.iter().cloned());
        }
        let before = app.cache().counts();
        let started = std::time::Instant::now();
        // When the answer's first word came (S452): the first token of the step that writes it,
        // never of a plan or a reader, or, for an answer code wrote, the moment it was verified.
        // It is the reply's first token, a moment before its first readable word.
        let mut first_word: Option<f64> = None;
        let mut writing = false;
        let mut heard = |f: Frame| match f {
            Frame::StepStarted { operation, .. } => {
                writing = operation == cc_core::Operation::Deliver;
            }
            Frame::Token { .. } if writing => {
                first_word.get_or_insert(started.elapsed().as_secs_f64());
            }
            Frame::Verified { .. } => {
                first_word.get_or_insert(started.elapsed().as_secs_f64());
            }
            _ => {}
        };
        // A draft-section task fills its response document, each empty slot asked on its own, as
        // `harness fill` fills it; every other task asks the key's question (S095).
        let (asked, fill) = match (&key.task, &task.document) {
            (eval::Task::DraftSection { .. }, Some((path, bytes))) => {
                // Only reading the file's slots fails here, and that before anything is asked.
                let mut f = fill_document(
                    app,
                    p,
                    rt,
                    &routes,
                    &judge,
                    path,
                    bytes,
                    1,
                    Some(key),
                    &mut |_| {},
                )
                .map_err(|e| HarnessError::TaskFileUnread {
                    path: path.clone(),
                    why: e.to_string(),
                })?;
                // A slot's ask that failed outright stops the eval, as the question's own ask does.
                if let Some(e) = f.failed.drain(..).next() {
                    return Err(e.into());
                }
                let asks = std::mem::take(&mut f.asked);
                // A slot whose ask gave no answer leaves the run no sample of the harness.
                let unanswered = asks
                    .iter()
                    .filter(|a| !matches!(a.outcome, Outcome::Delivered { .. }))
                    .count();
                if unanswered > 0 && asks.len() > unanswered {
                    t.unsampled.push(format!(
                        "{} in run {run} gave no answer",
                        plural(unanswered, "slot's ask", "slots' asks")
                    ));
                }
                (joined_asked(&key.question, asks, &f.empty_slots), Some(f))
            }
            // A research task researches the key's question (S082); its answer is scored as any other.
            // Its page is not left in the Wiki: a research page is shown to later runs, as any
            // Wiki page is, and the runs of a spread must not be oriented by what an earlier one took.
            (eval::Task::Research, _) => {
                let researched =
                    rt.block_on(app.research(p, &key.question, &routes, |_| {}, &cancel))?;
                if let Ok(page) = &researched.page {
                    app.forget_research_page(p, &page.path)?;
                }
                (researched.asked, None)
            }
            // An answer task asks as the window does with no kind chosen (S384), so what is measured is
            // what a person gets; every other task asks for an answer, as the code that asks it says.
            (eval::Task::Answer, _) => (
                rt.block_on(app.ask_as_window(p, &key.question, &routes, &mut heard, &cancel))?,
                None,
            ),
            _ => (
                rt.block_on(app.ask(p, &key.question, &routes, &mut heard, &cancel))?,
                None,
            ),
        };
        let done = started.elapsed().as_secs_f64();
        let seconds = started.elapsed().as_secs();
        // With lessons on for this arm, a delivered answer's run is reviewed once the answer is in hand
        // (S099), outside the run's own time and spend; what the review came to is said, and kept in
        // the eval's log, in JSON as in words. A document task's slots, each an ask of its own, are not
        // reviewed.
        if levers.lessons
            && fill.is_none()
            && asked.outcome.chat_failed().is_none()
            && let Some(answer) = &asked.answer
        {
            review_said(rt, app, p, answer, &routes, &cancel, say);
        }
        let dropped: &[cc_core::Dropped] = match &asked.outcome {
            Outcome::Delivered { dropped, .. } => dropped,
            _ => &[],
        };
        let left_out = dropped.len();
        let empty = AnswerReport {
            coverage: Vec::new(),
            settings: None,
            kind: None,
            written: None,
            open: false,
            drew_on: Default::default(),
            harness: None,
            run: String::new(),
            question: key.question.clone(),
            claims: Vec::new(),
            caveats: Vec::new(),
            verified: false,
            supported: 0,
            unsupported: 0,
            verdict: String::new(),
            warnings: Vec::new(),
            reading: String::new(),
            routing: None,
            support: None,
        };
        // A run the chat model did not write delivers the passages found, quoted (S445): an outage,
        // so no answer to measure, to credit or to write into a file.
        let unwritten = asked.outcome.chat_failed().is_some();
        let given = asked.answer.as_ref().filter(|_| !unwritten);
        let delivered = given.is_some();
        let answer = given.cloned().unwrap_or(empty);
        // Only a supported claim is credited, so nothing is when the support check did not run (S092).
        let support_checked = !delivered || eval::support_checked(&answer);
        if !support_checked {
            t.support_unchecked += 1;
            t.unsampled
                .push(format!("the support check did not run in run {run}"));
        }
        if unwritten {
            t.unsampled.push(format!(
                "run {run} was not written, as the chat model did not answer: no measure of it"
            ));
        } else if !delivered {
            t.unsampled.push(format!("run {run} gave no answer"));
        }
        // A document task's file, written and reopened in the core (S095).
        let document = match &key.task {
            eval::Task::Answer | eval::Task::Research => None,
            kind => Some(document_run(
                kind,
                task.document.as_ref().map(|(_, b)| b.as_slice()),
                given,
                fill.as_ref(),
                answers.as_deref(),
                run,
            )?),
        };
        // What earns credit: a document task's claims as its file holds them, none when nothing was
        // written; a claim left out of the file earns nothing, while its faults below are counted over
        // all the answer said (S095).
        let held = document
            .as_ref()
            .map(|d| eval::holding(&answer, &d.written));
        let credited = held.as_ref().unwrap_or(&answer);
        let hits = eval::covered(credited, placed);
        let rows: Vec<EvalRow> = key
            .rows
            .iter()
            .zip(placed)
            .zip(&hits)
            .map(|((r, x), hit)| EvalRow {
                sentence: r.sentence.clone(),
                file: r.file.clone(),
                state: match (x, hit) {
                    (eval::Placed::At { .. }, true) => "covered",
                    (eval::Placed::At { .. }, false) => "not_covered",
                    (eval::Placed::FileNotRead, _) => "file_not_read",
                    (eval::Placed::FileAbsent, _) => "file_absent",
                    (eval::Placed::QuoteNotFound, _) => "quote_not_found",
                },
            })
            .collect();
        let covered = hits.iter().filter(|h| **h).count();
        let (sentences_covered, sentences) = eval::sentences(key, placed, &hits);
        sentences_total = sentences;
        // The run's measures by name, for the noise floor and paired runs (S093).
        let mut measures = eval::Measures::new();
        let mut measure = |name: &str, v: f64| {
            measures.insert(name.to_string(), v);
        };
        if scoreable > 0 {
            measure("sentences", sentences_covered as f64);
            measure("rows", covered as f64);
        }
        t.sentences_n.push(sentences_covered as f64);
        let found = eval::names_found(credited, &key.names);
        t.covered_n.push(covered as f64);
        t.claims_n.push(answer.claims.len() as f64);
        t.secs_n.push(seconds as f64);
        // A key line is made only by a supported claim (S092).
        let meaning = lines_by_meaning(rt, &judge, key, &eval::supported_texts(credited));
        // What the answer says of the key, whatever the check made of it (S452): how near its
        // content is, apart from how much of it was confirmed.
        let every: Vec<String> = answer.claims.iter().map(|c| c.text.clone()).collect();
        let said = lines_by_meaning(rt, &judge, key, &every)
            .ok()
            .map(|m| m.made);
        let requirements = check_requirements(rt, &judge, key, &eval::candidates_of(credited));
        if let Some(Ok(r)) = &requirements {
            t.answered_n.push(r.answered as f64);
            t.fully_n.push(r.fully as f64);
            t.req_cited_n.push(r.cited as f64);
            // The score: none when the support check did not run (S092).
            t.req_supported_n.push(r.supported.unwrap_or(0) as f64);
            measure("requirements_supported", r.supported.unwrap_or(0) as f64);
            measure("answered", r.answered as f64);
            measure("fully", r.fully as f64);
            measure("requirements_cited", r.cited as f64);
            if let Some(n) = r.committed {
                t.req_committed_n.push(n as f64);
                measure("committed", n as f64);
            }
        }
        match &meaning {
            Ok(m) => {
                t.made_n.push(m.made as f64);
                t.stated_n.push(m.stated as f64);
                measure("made", m.made as f64);
                measure("stated", m.stated as f64);
            }
            Err(_) => t.meaning_missed = true,
        }
        if let Some(said) = said {
            t.said_n.push(said as f64);
            measure("said", said as f64);
        }
        let figures = eval::figure_check(&answer, texts);
        if figures.figures > 0 {
            let cited = figures.in_cited as f64 / figures.figures as f64;
            let folder = figures.in_folder as f64 / figures.figures as f64;
            t.cited_n.push(cited);
            t.folder_n.push(folder);
            measure("figures_cited", cited);
            measure("figures_folder", folder);
        }
        let traps_hit = eval::traps_hit(&answer, &key.traps);
        t.traps_n.push(traps_hit.len() as f64);
        if traps_total > 0 {
            measure("traps", traps_hit.len() as f64);
        }
        let invented = eval::invented(&figures, dropped);
        let not_stated = eval::not_stated(&answer);
        let open = eval::left_open(&answer);
        measure("open", open as f64);
        let withdrawn = answer.support.as_ref().map_or(0, |s| s.withdrawn);
        let unsupported = left_out + withdrawn + not_stated;
        measure("unsupported", unsupported as f64);
        measure("invented", invented.count() as f64);
        // What the run cost, compared beside the scores (S054).
        measure("calls", f64::from(asked.spent.calls));
        measure("tokens", asked.spent.tokens as f64);
        // What the chat model was sent (S458): no measure where a host gave no count.
        let sent = eval::sent_tokens(&asked.sent);
        if let Some(n) = sent.chat {
            measure("chat_in", n as f64);
        }
        if let Some(n) = sent.write {
            measure("write_in", n as f64);
        }
        // The waits (S452), compared beside the costs: a run with no answer has no first word.
        if let (Some(first), true) = (first_word, delivered) {
            measure("first_word", first);
            t.first_n.push(first);
        }
        measure("seconds", done);
        if let Some(d) = &document {
            if d.check.is_some() {
                t.written += 1;
                measure("opens", if d.clean() { 1.0 } else { 0.0 });
            }
            if d.clean() {
                t.clean += 1;
            }
        }
        t.measures.push(measures);
        t.unsupported_n.push(unsupported as f64);
        t.not_stated_n.push(not_stated as f64);
        t.invented_n.push(invented.count() as f64);
        let spent = asked.spent;
        t.calls_n.push(f64::from(spent.calls));
        t.tokens_n.push(spent.tokens as f64);
        t.cached_calls_n.push(f64::from(spent.cached));
        t.cached_tokens_n.push(spent.cached_tokens as f64);
        t.spent_all.add(spent);
        t.seconds_all += seconds;
        let after = app.cache().counts();
        let all_calls = CallCounts {
            asked: after.asked.saturating_sub(before.asked),
            answered: after.answered.saturating_sub(before.answered),
        };
        if let (Some(dir), true) = (&answers, delivered) {
            let file = dir.join(format!("run-{run}.txt"));
            std::fs::write(&file, answer_words(&answer)).map_err(|e| HarnessError::NotWritten {
                path: file.clone(),
                why: e.to_string(),
            })?;
        }
        say(Line::EvalRun {
            run,
            of: total,
            arm: label,
            meaning,
            requirements,
            figures,
            support: answer.support.clone(),
            support_checked,
            traps: traps_total,
            traps_hit,
            covered,
            scoreable,
            sentences_covered,
            sentences,
            rows,
            claims: answer.claims.len(),
            verified: answer.verified,
            left_out,
            warnings: answer.warnings.len(),
            seconds,
            first_word: first_word.filter(|_| delivered),
            chat_calls: sent.calls,
            chat_in: sent.chat,
            write_in: sent.write,
            names_missing: key
                .names
                .iter()
                .filter(|n| !found.contains(n))
                .cloned()
                .collect(),
            names_found: found,
            outcome: asked.outcome.words(),
            ending: asked.outcome.ending(),
            delivered,
            unsupported,
            withdrawn,
            not_stated,
            open,
            invented,
            spent,
            all_calls,
            models: models.clone(),
            document,
            oriented: asked.oriented.clone(),
        });
    }
    app.cache().end_refresh();
    app.set_levers(arm.levers());
    let every_run = |n: &[f64]| !key.requirements.is_empty() && n.len() == runs as usize;
    let mut scores = Vec::new();
    for ((label, _), t) in arms.iter().zip(&tallies) {
        let made = (!t.meaning_missed).then(|| eval::spread(&t.made_n));
        let answered = every_run(&t.answered_n).then(|| eval::spread(&t.answered_n));
        let requirements_supported =
            every_run(&t.req_supported_n).then(|| eval::spread(&t.req_supported_n));
        let sentences_covered = eval::spread(&t.sentences_n);
        let unsupported = eval::spread(&t.unsupported_n);
        let invented = eval::spread(&t.invented_n);
        say(Line::EvalSummary {
            key: task.name.clone(),
            project: p.name.clone(),
            arm: label.map(str::to_string),
            runs,
            scoreable,
            sentences: sentences_total,
            covered: eval::spread(&t.covered_n),
            sentences_covered,
            claims: eval::spread(&t.claims_n),
            seconds: eval::spread(&t.secs_n),
            first_word: (!t.first_n.is_empty()).then(|| eval::spread(&t.first_n)),
            lines: key.lines.len(),
            made,
            stated: (!t.meaning_missed).then(|| eval::spread(&t.stated_n)),
            figures_cited: (!t.cited_n.is_empty()).then(|| eval::spread(&t.cited_n)),
            figures_folder: (!t.folder_n.is_empty()).then(|| eval::spread(&t.folder_n)),
            traps_hit: eval::spread(&t.traps_n),
            traps: traps_total,
            requirements: key.requirements.len(),
            answered,
            fully: every_run(&t.fully_n).then(|| eval::spread(&t.fully_n)),
            requirements_cited: every_run(&t.req_cited_n).then(|| eval::spread(&t.req_cited_n)),
            requirements_supported,
            requirements_committed: every_run(&t.req_committed_n)
                .then(|| eval::spread(&t.req_committed_n)),
            unsupported,
            not_stated: eval::spread(&t.not_stated_n),
            invented,
            calls: eval::spread(&t.calls_n),
            tokens: eval::spread(&t.tokens_n),
            cached_calls: eval::spread(&t.cached_calls_n),
            cached_tokens: eval::spread(&t.cached_tokens_n),
            models: models.clone(),
            support_unchecked: t.support_unchecked,
            written: key.task.writes().then_some(t.written),
            opened_cleanly: key.task.writes().then_some(t.clean),
        });
        scores.push(eval::TaskScore {
            key: task.name.clone(),
            project: p.name.clone(),
            runs,
            sentences: sentences_total,
            sentences_covered: sentences_covered.mean,
            lines: key.lines.len(),
            made: made.filter(|_| !key.lines.is_empty()).map(|m| m.mean),
            said: (!key.lines.is_empty() && t.said_n.len() == runs as usize)
                .then(|| eval::spread(&t.said_n).mean),
            requirements: key.requirements.len(),
            requirements_supported: requirements_supported.map(|a| a.mean),
            support_unchecked: t.support_unchecked,
            unsupported: unsupported.mean,
            invented: invented.mean,
            spent: t.spent_all,
            seconds: t.seconds_all,
            models: models.clone(),
            written: t.written,
            opened_cleanly: t.clean,
        });
    }
    let floor_at = eval::floor_path(
        app.data_dir().root(),
        &eval::floor_set(key_path),
        &task.name,
    );
    match mode {
        EvalMode::Runs => {}
        EvalMode::Noise => {
            let t = &tallies[0];
            let floor = match (t.measures.first(), t.measures.get(1)) {
                (Some(a), Some(b)) => eval::floor_of(a, b),
                _ => eval::Measures::new(),
            };
            let kept = match (t.unsampled.first(), floor_at) {
                (Some(why), _) => Err(format!(
                    "{why}, so the two runs are not two samples of the harness"
                )),
                (None, Err(why)) => Err(why),
                (None, Ok(path)) => {
                    let stored = eval::Floor {
                        key_hash: task.hash.clone(),
                        key: key_path.display().to_string(),
                        date: today(),
                        arm,
                        models: models.clone(),
                        runs: t.measures.clone(),
                        floor: floor.clone(),
                    };
                    // A floor that cannot be written is said, and the set's other tasks and its results
                    // still go on.
                    path.parent()
                        .map_or(Ok(()), std::fs::create_dir_all)
                        .and_then(|()| {
                            std::fs::write(
                                &path,
                                serde_json::to_string_pretty(&stored).unwrap_or_default(),
                            )
                        })
                        .map(|()| path.display().to_string())
                        .map_err(|e| format!("it could not be written to {} ({e})", path.display()))
                }
            };
            say(Line::EvalNoise {
                key: task.name.clone(),
                runs: t.measures.clone(),
                floor,
                kept,
            });
        }
        EvalMode::Pairs { b } => {
            let floor = floor_at.and_then(|path| match std::fs::read_to_string(&path) {
                Ok(text) => eval::stored_floor(Some(&text), &task.hash),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    eval::stored_floor(None, &task.hash)
                }
                Err(e) => Err(format!("the task's noise floor could not be read ({e})")),
            });
            let compared = eval::compare(
                &tallies[0].measures,
                &tallies[1].measures,
                floor.as_ref().ok().map(|f| &f.floor),
            );
            let cost = eval::compare_cost(
                &tallies[0].measures,
                &tallies[1].measures,
                floor.as_ref().ok().map(|f| &f.floor),
            );
            let floor_models = floor
                .as_ref()
                .ok()
                .filter(|f| f.models != models)
                .map(|f| f.models.clone());
            let floor_arm = floor.as_ref().ok().map(|f| f.arm).filter(|a| *a != arm);
            say(Line::EvalPairs {
                key: task.name.clone(),
                a: arm,
                b,
                compared,
                cost,
                floor: floor.map(|f| f.date),
                floor_models,
                floor_arm,
            });
        }
    }
    Ok(scores)
}

/// A draft-section run's asks taken as one answer (S095): each slot's claims, caveats and warnings in
/// turn; the support check run only when it ran on every slot's answer, so that a slot it missed credits
/// nothing; delivered when any slot's ask was, with what the verifier left out of each; and what they all
/// spent. With no ask back, the run failed and says why.
fn joined_asked(question: &str, asks: Vec<cc_app::Asked>, empty: &[String]) -> cc_app::Asked {
    let mut spent = cc_core::Meter::default();
    let mut sent: Vec<cc_app::ChatSent> = Vec::new();
    let mut runs: Vec<String> = Vec::new();
    let mut answer: Option<AnswerReport> = None;
    let mut delivered: Option<Outcome> = None;
    let mut other: Option<Outcome> = None;
    let mut dropped_all: Vec<cc_core::Dropped> = Vec::new();
    // Every slot's ask is oriented alike; the first one's orientation stands for them all (S054).
    let mut oriented: Option<cc_core::Oriented> = None;
    for a in asks {
        spent.add(a.spent);
        sent.extend(a.sent);
        runs.extend(a.runs);
        oriented.get_or_insert(a.oriented);
        match a.outcome {
            Outcome::Delivered { ref dropped, .. } => {
                dropped_all.extend(dropped.iter().cloned());
                if delivered.is_none() {
                    delivered = Some(a.outcome.clone());
                }
            }
            o => {
                other.get_or_insert(o);
            }
        }
        if let Some(r) = a.answer {
            answer = Some(match answer {
                None => AnswerReport {
                    kind: None,
                    written: None,
                    open: false,
                    drew_on: Default::default(),
                    question: question.to_string(),
                    ..r
                },
                Some(mut j) => {
                    j.claims.extend(r.claims);
                    j.caveats.extend(r.caveats);
                    j.warnings.extend(r.warnings);
                    j.verified &= r.verified;
                    j.supported += r.supported;
                    j.unsupported += r.unsupported;
                    j.support = match (j.support.take(), r.support) {
                        (Some(a), Some(b)) if a.ran() && b.ran() => Some(cc_app::SupportReport {
                            claims: a.claims + b.claims,
                            stated: a.stated + b.stated,
                            repaired: a.repaired + b.repaired,
                            withdrawn: a.withdrawn + b.withdrawn,
                            recited: a.recited + b.recited,
                            recited_shown: a.recited_shown + b.recited_shown,
                            marked: a.marked + b.marked,
                            unchecked: a.unchecked + b.unchecked,
                            unconfirmed: a.unconfirmed + b.unconfirmed,
                            quick: a.quick || b.quick,
                            facts: a.facts + b.facts,
                            note: a.note.or(b.note),
                            corrected_because: a.corrected_because.or(b.corrected_because),
                        }),
                        (a, b) => Some(cc_app::SupportReport {
                            note: Some(
                                a.into_iter()
                                    .chain(b)
                                    .find(|s| !s.ran())
                                    .and_then(|s| s.note)
                                    .unwrap_or_else(|| {
                                        "the support check did not run on every slot's answer"
                                            .into()
                                    }),
                            ),
                            ..cc_app::SupportReport::default()
                        }),
                    };
                    j
                }
            });
        }
    }
    let outcome = match delivered {
        Some(Outcome::Delivered {
            delivery,
            verification,
            cut_short,
            reading,
            ..
        }) => Outcome::Delivered {
            delivery,
            verification,
            dropped: dropped_all,
            cut_short,
            reading,
        },
        _ => other.unwrap_or_else(|| Outcome::Failed {
            failure: Entry::new(
                "harness/nothing-filled",
                format!(
                    "No slot of the response document was answered: {}.",
                    if empty.is_empty() {
                        "it has no empty slot to fill".to_string()
                    } else {
                        empty.join("; ")
                    }
                ),
                "Check the response document has the empty slots the key expects, then run the eval again.",
            )
            .into(),
        }),
    };
    cc_app::Asked {
        runs,
        spans: Vec::new(),
        sent,
        outcome,
        answer,
        spent,
        taught: cc_app::Taught::default(),
        oriented: oriented.unwrap_or_else(|| cc_core::Oriented::Without {
            why: "no slot was asked".into(),
        }),
    }
}

/// What a document task's run wrote, and the file's own check (S095).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct DocumentRun {
    /// Where it was written, in the folder for answers; none without one, the file checked as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    written_to: Option<String>,
    /// Why nothing was written: no supported claim to write, or the writer refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    not_written: Option<String>,
    /// The claims written into it, each anchored to its sources (a revised paragraph's in the change's
    /// comment).
    anchored: usize,
    /// A response document's slots asked, those answered, and each left empty with why.
    #[serde(skip_serializing_if = "Option::is_none")]
    slots: Option<SlotsFilled>,
    /// The new paragraph reads back as the agent's tracked change, the old one as its tracked deletion.
    #[serde(skip_serializing_if = "Option::is_none")]
    tracked: Option<bool>,
    /// The file reopened in the core.
    #[serde(skip_serializing_if = "Option::is_none")]
    check: Option<eval::FileCheck>,
    /// The words of each claim written into it, what the run is credited for; never in the log.
    #[serde(skip)]
    written: Vec<String>,
}

impl DocumentRun {
    /// It was written, opens, and every anchor stands; a revised paragraph's change tracked too.
    fn clean(&self) -> bool {
        self.check.as_ref().is_some_and(eval::FileCheck::clean) && self.tracked != Some(false)
    }

    fn not_written(why: String) -> Self {
        DocumentRun {
            written_to: None,
            not_written: Some(why),
            anchored: 0,
            slots: None,
            tracked: None,
            check: None,
            written: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct SlotsFilled {
    asked: usize,
    answered: usize,
    empty: Vec<String>,
}

/// A document task's file for one run (S095): the filled response document as the fill wrote it; the Word
/// file with its paragraph replaced by the answer's supported claims as the agent's tracked change, their
/// sources in the change's comment; or a deck of those claims, each anchored, in the task's template. The
/// bytes, how many claims are anchored in them, and each claim's words; or why nothing was written.
fn document_bytes(
    task: &eval::Task,
    file: Option<&[u8]>,
    answer: &AnswerReport,
    fill: Option<&FillRun>,
) -> Result<(Vec<u8>, usize, Vec<String>), String> {
    let harness = format!("harness {}", env!("CARGO_PKG_VERSION"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let (claims, _) = cc_app::supported_claims(answer);
    let none_supported = || "no supported claim to write".to_string();
    let texts = |c: &[cc_office::ClaimInput]| c.iter().map(|c| c.text.clone()).collect::<Vec<_>>();
    match task {
        eval::Task::Answer | eval::Task::Research => {
            Err("an answer or a research task writes no file".into())
        }
        eval::Task::DraftSection { .. } => match fill.map(|f| (&f.filled, f)) {
            Some((Ok(filled), f)) => Ok((filled.bytes.clone(), filled.anchors, f.written.clone())),
            Some((Err(e), _)) => Err(format!(
                "the answers could not be written into the response document ({e})"
            )),
            None => Err("the response document was not filled".into()),
        },
        eval::Task::ReviseClause { paragraph, .. } => {
            if claims.is_empty() {
                return Err(none_supported());
            }
            let text: Vec<&str> = claims.iter().map(|c| c.text.as_str()).collect();
            let explanation = cc_office::Explanation {
                why: format!("Asked: {}", answer.question),
                sources: claims.iter().flat_map(|c| c.evidence.clone()).collect(),
            };
            let bytes = cc_office::replace_paragraph_tracked(
                file.unwrap_or_default(),
                &cc_office::ParagraphTarget::Index(paragraph - 1),
                &text.join(" "),
                &cc_office::Revision::agent(iso_seconds(now)),
                Some(&explanation),
            )
            .map_err(|e| e.to_string())?;
            Ok((bytes, claims.len(), texts(&claims)))
        }
        eval::Task::Deck { .. } => {
            if claims.is_empty() {
                return Err(none_supported());
            }
            const BULLETS: usize = 5;
            let parts = claims.len().div_ceil(BULLETS);
            let slides = claims
                .chunks(BULLETS)
                .enumerate()
                .map(|(i, chunk)| cc_office::SlideDraft {
                    title: if parts > 1 {
                        format!("{} ({} of {parts})", answer.question, i + 1)
                    } else {
                        answer.question.clone()
                    },
                    bullets: chunk
                        .iter()
                        .enumerate()
                        .map(|(j, c)| {
                            cc_office::Paragraph::claim(
                                c.text.clone(),
                                cc_office::Anchor {
                                    id: format!("claim-{}", i * BULLETS + j + 1),
                                    evidence: c.evidence.clone(),
                                },
                            )
                        })
                        .collect(),
                    notes: None,
                })
                .collect();
            let deck = cc_office::DeckDraft {
                title: answer.question.clone(),
                slides,
                run: Some(answer.run.clone()),
                harness: Some(harness),
            };
            let bytes = cc_office::write_pptx(&deck, file).map_err(|e| e.to_string())?;
            Ok((bytes, claims.len(), texts(&claims)))
        }
    }
}

/// Writes a document task's file for one run into the folder for answers, when there is one, and reopens
/// what was written in the core, or the bytes as written without one (S095).
fn document_run(
    task: &eval::Task,
    file: Option<&[u8]>,
    answer: Option<&AnswerReport>,
    fill: Option<&FillRun>,
    answers: Option<&std::path::Path>,
    run: u32,
) -> Result<DocumentRun, HarnessError> {
    let slots = fill.map(|f| SlotsFilled {
        asked: f.to_ask,
        answered: f.filled.as_ref().map_or(0, |x| x.answered),
        empty: f.empty_slots.clone(),
    });
    let made = match answer {
        Some(a) => document_bytes(task, file, a, fill),
        None => Err("the run gave no answer to write".into()),
    };
    let (bytes, anchored, written) = match made {
        Ok(b) => b,
        Err(why) => {
            return Ok(DocumentRun {
                slots,
                ..DocumentRun::not_written(why)
            });
        }
    };
    let deck = matches!(task, eval::Task::Deck { .. });
    let (bytes, written_to) = match answers {
        Some(dir) => {
            let to = dir.join(format!("run-{run}.{}", if deck { "pptx" } else { "docx" }));
            let not_written = |e: std::io::Error| HarnessError::NotWritten {
                path: to.clone(),
                why: e.to_string(),
            };
            std::fs::write(&to, &bytes).map_err(not_written)?;
            // What is checked is what the folder now holds.
            (
                std::fs::read(&to).map_err(not_written)?,
                Some(to.display().to_string()),
            )
        }
        None => (bytes, None),
    };
    let tracked = match task {
        eval::Task::ReviseClause { paragraph, .. } => {
            Some(cc_office::read_markup(&bytes).is_ok_and(|m| tracked_at(&m, paragraph - 1)))
        }
        _ => None,
    };
    Ok(DocumentRun {
        written_to,
        not_written: None,
        anchored,
        slots,
        tracked,
        check: Some(eval::file_check(&bytes, deck)),
        written,
    })
}

/// Whether a paragraph, counting from 0 as a revise-clause task's target counts, reads back as the agent's
/// tracked change (S095): an insertion and a deletion of Causal Companion's inside it, not elsewhere in the
/// file, where an earlier change of the agent's may stand.
fn tracked_at(m: &cc_office::Markup, index: usize) -> bool {
    let Some(at) = m.paragraphs.iter().find(|p| p.index as usize == index) else {
        return false;
    };
    let agent = cc_office::Revision::agent("").author;
    let by_agent_inside = |k: cc_office::MarkupKind| {
        m.items.iter().any(|i| {
            i.kind == k
                && i.author.as_deref() == Some(agent.as_str())
                && at.start <= i.start
                && i.end <= at.end
        })
    };
    by_agent_inside(cc_office::MarkupKind::Insertion)
        && by_agent_inside(cc_office::MarkupKind::Deletion)
}

/// A document task's run in words (S095).
fn document_words(d: &DocumentRun) -> String {
    let mut s = String::from("\n  The file: ");
    if let Some(slots) = &d.slots {
        s.push_str(&format!(
            "{} of {} empty {} answered",
            slots.answered,
            slots.asked,
            if slots.asked == 1 { "slot" } else { "slots" }
        ));
        if !slots.empty.is_empty() {
            s.push_str(&format!(" (left empty: {})", slots.empty.join("; ")));
        }
        s.push_str("; ");
    }
    if let Some(why) = &d.not_written {
        s.push_str(&format!("not written: {why}."));
        return s;
    }
    let its = if d.anchored == 1 { "its" } else { "their" };
    match d.tracked {
        None => s.push_str(&format!(
            "{} anchored to {its} sources",
            plural(d.anchored, "claim", "claims")
        )),
        Some(tracked) => s.push_str(&format!(
            "{} written in place of the paragraph, {its} sources in the change's comment, {}",
            plural(d.anchored, "claim", "claims"),
            if tracked {
                "as Causal Companion's tracked change"
            } else {
                "but the change does not read back as a tracked change"
            }
        )),
    }
    if let Some(to) = &d.written_to {
        s.push_str(&format!(", written to {to}"));
    }
    if let Some(c) = &d.check {
        s.push_str(&format!("; {}", eval::file_check_words(c)));
    }
    s.push('.');
    s
}

/// One arm's runs of a task, measure by measure (S092, S093).
#[derive(Default)]
struct Tally {
    covered_n: Vec<f64>,
    sentences_n: Vec<f64>,
    claims_n: Vec<f64>,
    secs_n: Vec<f64>,
    /// Each run's wait to the answer's first word, in seconds (S452), where it had one.
    first_n: Vec<f64>,
    made_n: Vec<f64>,
    /// Each run's key lines said, checked or not (S452).
    said_n: Vec<f64>,
    stated_n: Vec<f64>,
    /// A run whose meaning check did not run, so that no spread of lines made is given.
    meaning_missed: bool,
    traps_n: Vec<f64>,
    cited_n: Vec<f64>,
    folder_n: Vec<f64>,
    answered_n: Vec<f64>,
    fully_n: Vec<f64>,
    req_cited_n: Vec<f64>,
    req_supported_n: Vec<f64>,
    req_committed_n: Vec<f64>,
    unsupported_n: Vec<f64>,
    not_stated_n: Vec<f64>,
    invented_n: Vec<f64>,
    calls_n: Vec<f64>,
    tokens_n: Vec<f64>,
    cached_calls_n: Vec<f64>,
    cached_tokens_n: Vec<f64>,
    spent_all: cc_core::Meter,
    seconds_all: u64,
    support_unchecked: u32,
    /// Each run's measures by name (S093).
    measures: Vec<eval::Measures>,
    /// Why a run is no sample of the harness: it gave no answer, or its support check did not run.
    unsampled: Vec<String>,
    /// A document task's runs that wrote a file, and those whose file opened cleanly (S095).
    written: u32,
    clean: u32,
}

/// The meaning check over one answer (S135): for each key line, the highest probability System One
/// gives over the answer's claims that the claim makes it. A claim too long for the model counts as
/// not making it.
async fn meaning_check(
    s1: &cc_models::OllamaSystemOne,
    lines: &[(String, String)],
    claims: &[String],
) -> Result<Vec<(String, f64)>, String> {
    use cc_models::DecisionModel;
    let qs: std::collections::BTreeMap<String, cc_models::Question> = [(
        "makes".to_string(),
        cc_models::Question::Noul {
            instructions: eval::MEANING_QUESTION.to_string(),
        },
    )]
    .into_iter()
    .collect();
    let mut out = Vec::new();
    for (n, line) in lines {
        let mut best: f64 = 0.0;
        for c in claims {
            let a = s1
                .decide(&eval::meaning_state(line, c), &qs)
                .await
                .map_err(|e| format!("System One failed: {e}"))?;
            if let Some(cc_models::Answer::Noul { yes, .. }) = a.get("makes") {
                best = best.max(*yes);
            }
        }
        out.push((n.clone(), best));
    }
    Ok(out)
}

/// The requirement check's probabilities (S095): for each requirement and each candidate, System One's
/// probability that the candidate answers it, asked as the meaning check asks of a key line, the
/// requirement in the buyer's words as the key point.
async fn requirement_check(
    s1: &cc_models::OllamaSystemOne,
    requirements: &[eval::Requirement],
    candidates: &[eval::Candidate],
) -> Result<(Vec<Vec<f64>>, Option<Vec<Vec<Option<f64>>>>), String> {
    use cc_models::DecisionModel;
    let qs: std::collections::BTreeMap<String, cc_models::Question> = [(
        "makes".to_string(),
        cc_models::Question::Noul {
            instructions: eval::MEANING_QUESTION.to_string(),
        },
    )]
    .into_iter()
    .collect();
    let mut out = Vec::new();
    for r in requirements {
        let mut ps = Vec::with_capacity(candidates.len());
        for c in candidates {
            let a = s1
                .decide(&eval::meaning_state(&r.text, &c.text), &qs)
                .await
                .map_err(|e| format!("System One failed: {e}"))?;
            ps.push(match a.get("makes") {
                Some(cc_models::Answer::Noul { yes, .. }) => *yes,
                _ => 0.0,
            });
        }
        out.push(ps);
    }
    // Each line that answers a requirement is asked whether it commits to it (S154); a check that fails
    // leaves commitment not checked, and the rest of the score stands.
    let commit_q: std::collections::BTreeMap<String, cc_models::Question> = [(
        "commits".to_string(),
        cc_models::Question::Noul {
            instructions: eval::COMMIT_QUESTION.to_string(),
        },
    )]
    .into_iter()
    .collect();
    let mut commits = Vec::with_capacity(requirements.len());
    for (r, ps) in requirements.iter().zip(&out) {
        let mut row = Vec::with_capacity(candidates.len());
        for (c, p) in candidates.iter().zip(ps) {
            if *p < eval::MEANING_LINE {
                row.push(None);
                continue;
            }
            match s1
                .decide(&eval::commit_state(&r.text, &c.text), &commit_q)
                .await
            {
                Ok(a) => row.push(Some(match a.get("commits") {
                    Some(cc_models::Answer::Noul { yes, .. }) => *yes,
                    _ => 0.0,
                })),
                Err(_) => return Ok((out, None)),
            }
        }
        commits.push(row);
    }
    Ok((out, Some(commits)))
}

/// Where a project's reading stands, as a line.
fn reading_line(project: &str, state: cc_app::ReadingState) -> Line {
    Line::ReadingState {
        project: project.to_string(),
        documents: state.documents,
        unreadable: state.unreadable,
        passages: state.passages,
        embedded: state.embedded.count(),
        skimmed: state.skimmed,
        read: state.read,
        put_off: state.put_off.iter().map(|(_, n)| n).sum(),
        failed: state.failed,
        waiting: state.waiting,
        links_written: state.links_written,
        links_held: state.links_held,
        decision: match state.decision {
            cc_app::DecisionState::Serving { .. } => "serving",
            cc_app::DecisionState::Away { .. } => "away",
            cc_app::DecisionState::Off => "off",
            cc_app::DecisionState::None => "none",
        },
        carded: state.fast.map(|f| f.carded),
        deep: state.fast.map(|f| f.deep),
        lines: state.lines(),
    }
}

/// The app's System One model, on the host that serves it, for a project's response cache or none.
fn system_one(
    routes: &Routes,
    project: Option<String>,
) -> Result<(cc_models::OllamaSystemOne, String), String> {
    // Through its role, so a host of either kind serves it (S360).
    match routes
        .system_one()
        .zip(routes.decision_model(project.as_deref()))
    {
        Some((r, s1)) => Ok((s1, format!("System One {} at {}", r.model, r.address))),
        None => Err(routes.no_decision_model().to_string()),
    }
}

/// System One's yes, from 0 to 1, to one question about one state; 0 when it gives no answer.
async fn yes_to(
    s1: &cc_models::OllamaSystemOne,
    instructions: &str,
    state: &str,
) -> Result<f64, String> {
    use cc_models::DecisionModel;
    let qs: std::collections::BTreeMap<String, cc_models::Question> = [(
        "yes".to_string(),
        cc_models::Question::Noul {
            instructions: instructions.to_string(),
        },
    )]
    .into_iter()
    .collect();
    let a = s1
        .decide(state, &qs)
        .await
        .map_err(|e| format!("System One failed: {e}"))?;
    Ok(match a.get("yes") {
        Some(cc_models::Answer::Noul { yes, .. }) => *yes,
        _ => 0.0,
    })
}

/// `harness slots` (S147): the slots by rules, System One's question calls beside them, and with a key
/// a template's sections matched to its requirements.
fn run_slots(
    app: &App,
    file: &std::path::Path,
    key: Option<&std::path::Path>,
    say: &mut dyn FnMut(Line),
) -> Result<u8, HarnessError> {
    let unread = |why: String| HarnessError::ResponseUnread {
        path: file.to_path_buf(),
        why,
    };
    let bytes = std::fs::read(file).map_err(|e| unread(e.to_string()))?;
    let by_rules = cc_office::find_slots(&bytes).map_err(|e| unread(e.to_string()))?;
    let blocks = cc_office::read_blocks_of(&bytes).map_err(|e| unread(e.to_string()))?;
    let key = match key {
        Some(path) => {
            let md = std::fs::read_to_string(path).map_err(|e| HarnessError::KeyUnread {
                path: path.to_path_buf(),
                why: e.to_string(),
            })?;
            Some(eval::parse_key(&md).map_err(|_| HarnessError::KeyFormat {
                path: path.to_path_buf(),
                what: "'## Question' section, and a '## Requirements' table",
            })?)
        }
        None => None,
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| HarnessError::Runtime(e.to_string()))?;
    let routes: Routes = rt.block_on(app.routes(cc_models::Sensitivity::Private))?;
    let judge = system_one(&routes, None);
    // System One's call on each paragraph worth asking about, by its order in the file.
    let mut s1_calls: std::collections::BTreeMap<u32, bool> = Default::default();
    let questions = match &judge {
        Ok((s1, model)) => {
            let mut calls = Vec::new();
            let mut failed = None;
            for b in blocks.iter().filter(|b| slots::askable(&b.label())) {
                match rt.block_on(yes_to(s1, slots::SLOT_QUESTION, &b.label())) {
                    Ok(p) => {
                        s1_calls.insert(b.index, p >= slots::SLOT_YES);
                        calls.push((b.label(), cc_office::asks_by_rules(&b.label()), p));
                    }
                    Err(e) => {
                        failed = Some(e);
                        break;
                    }
                }
            }
            match failed {
                Some(e) => Err(e),
                None => Ok(slots::compare(model.clone(), &calls)),
            }
        }
        Err(why) => Err(why.clone()),
    };
    // System One decides when it was asked of every paragraph; the rules otherwise.
    let (found, decided_by) = match &questions {
        Ok(q) => (
            cc_office::find_slots_with(&bytes, &s1_calls).map_err(|e| unread(e.to_string()))?,
            q.model.clone(),
        ),
        Err(_) => (by_rules.clone(), "the rules".to_string()),
    };
    let labels =
        |x: &cc_office::Slots| -> Vec<String> { x.slots.iter().map(|s| s.label.clone()).collect() };
    let (mine, theirs) = (labels(&found), labels(&by_rules));
    let system_one_only_slots: Vec<String> = mine
        .iter()
        .filter(|l| questions.is_ok() && !theirs.contains(l))
        .cloned()
        .collect();
    let rules_only_slots: Vec<String> = theirs
        .iter()
        .filter(|l| questions.is_ok() && !mine.contains(l))
        .cloned()
        .collect();
    let matched = match (&key, found.reading) {
        (Some(k), cc_office::Reading::Template) if !k.requirements.is_empty() => {
            Some(match &judge {
                Ok((s1, _)) => {
                    let sections: Vec<String> =
                        found.slots.iter().map(|s| s.label.clone()).collect();
                    let mut yes = Vec::new();
                    let mut failed = None;
                    'sections: for slot in &found.slots {
                        let text = slots::section_text(slot);
                        let mut ps = Vec::new();
                        for r in &k.requirements {
                            match rt.block_on(yes_to(
                                s1,
                                eval::MEANING_QUESTION,
                                &eval::meaning_state(&r.text, &text),
                            )) {
                                Ok(p) => ps.push(p),
                                Err(e) => {
                                    failed = Some(e);
                                    break 'sections;
                                }
                            }
                        }
                        yes.push(ps);
                    }
                    match failed {
                        Some(e) => Err(e),
                        None => Ok(slots::matches(&sections, &k.requirements, &yes)),
                    }
                }
                Err(why) => Err(why.clone()),
            })
        }
        (Some(_), cc_office::Reading::Form) => Some(Err(
            "it reads as a form, whose slots are its own questions".into(),
        )),
        _ => None,
    };
    say(Line::Slots {
        file: file.display().to_string(),
        reading: found.reading,
        slots: found.slots,
        decided_by,
        system_one_only_slots,
        rules_only_slots,
        questions,
        matched,
    });
    Ok(EXIT_OK)
}

/// A response document's slots, System One's calls beside the rules' when it can be asked (S147).
fn slots_by_system_one(
    rt: &tokio::runtime::Runtime,
    judge: &Result<(cc_models::OllamaSystemOne, String), String>,
    bytes: &[u8],
) -> Result<(cc_office::Slots, String), cc_office::OfficeError> {
    if let Ok((s1, model)) = judge {
        let blocks = cc_office::read_blocks_of(bytes)?;
        let mut calls = std::collections::BTreeMap::new();
        let mut asked_all = true;
        for b in blocks.iter().filter(|b| slots::askable(&b.label())) {
            match rt.block_on(yes_to(s1, slots::SLOT_QUESTION, &b.label())) {
                Ok(p) => {
                    calls.insert(b.index, p >= slots::SLOT_YES);
                }
                Err(_) => {
                    asked_all = false;
                    break;
                }
            }
        }
        if asked_all {
            return Ok((cc_office::find_slots_with(bytes, &calls)?, model.clone()));
        }
    }
    Ok((cc_office::find_slots(bytes)?, "the rules".to_string()))
}

/// The question a slot is asked as (S148): a form's question in its own words, with its limit; a
/// template's section by its heading.
fn slot_question(slot: &cc_office::Slot) -> String {
    let limit = slot
        .limit
        .as_ref()
        .map(|l| format!(" Keep the answer within {l}."))
        .unwrap_or_default();
    match slot.kind {
        cc_office::SlotKind::Section => format!(
            "For our response to the request in this project's documents, write the section \"{}\": what it should say, from the project's documents.{limit}",
            slot.label
        ),
        _ => format!(
            "For our response to the request in this project's documents, answer this question on the response form: \"{}\".{limit}",
            slot.label
        ),
    }
}

/// Whether an ask ended because the model's reply ran past its cap (S155): the run failed on it, or
/// went on to quote the passages it found in the unwritten answer's place (S445).
fn cut_at_cap(asked: &Result<cc_app::Asked, AppError>) -> bool {
    const CUT: &str = "models/reply-cut";
    match asked {
        Err(e) => cc_catalogue::Catalogued::entry(e).problem == CUT,
        Ok(a) => match &a.outcome {
            cc_core::Outcome::Failed { failure } => failure.problem == CUT,
            delivered => delivered.chat_failed().is_some_and(|f| f.problem == CUT),
        },
    }
}

/// What a slot's asks gave, joined (S155): the claims fit to write, in the parts' order; those left out, with
/// why; why it stays empty, when no ask gave a claim; and the first run. `parts` is how many parts it was
/// asked in, none when it was asked whole.
struct Joined {
    claims: Vec<cc_office::ClaimInput>,
    left_out: Vec<String>,
    empty: Option<String>,
    run: Option<String>,
}

fn join_tries(tries: &[Result<cc_app::Asked, AppError>], parts: usize) -> Joined {
    let mut out = Joined {
        claims: Vec::new(),
        left_out: Vec::new(),
        empty: None,
        run: None,
    };
    let mut failures = Vec::new();
    for t in tries {
        match t {
            // Passages quoted where the chat model did not write (S445) are no answer to put into
            // a person's file: the slot stays empty, and says why.
            Ok(cc_app::Asked { outcome, .. }) if outcome.chat_failed().is_some() => {
                let why = outcome.chat_failed().map(|f| f.message.as_str());
                failures.push(format!(
                    "the chat model did not write an answer ({})",
                    why.unwrap_or_default().trim_end_matches('.')
                ));
            }
            Ok(cc_app::Asked {
                answer: Some(answer),
                ..
            }) => {
                out.run.get_or_insert_with(|| answer.run.clone());
                let (claims, mut left) = cc_app::supported_claims(answer);
                out.claims.extend(claims);
                out.left_out.append(&mut left);
                if out.claims.is_empty() {
                    failures.push(format!(
                        "no claim the project's sources state answers it ({})",
                        answer.verdict
                    ));
                }
            }
            Ok(cc_app::Asked { outcome, .. }) => failures.push(outcome.words()),
            Err(e) => failures.push(e.to_string()),
        }
    }
    if out.claims.is_empty() {
        let why = failures.first().cloned().unwrap_or_default();
        out.empty = Some(match parts {
            0 if tries.len() == 1 && cut_at_cap(&tries[0]) => {
                format!("too long to answer at once, with no parts of its own to ask it in ({why})")
            }
            0 => why,
            n => format!(
                "too long to answer at once, and its {n} parts were not answered either ({why})"
            ),
        });
    }
    out
}

/// Claims kept to a word limit, in order: a claim that would pass it is left out, and said.
fn within_limit(
    claims: Vec<cc_office::ClaimInput>,
    limit: Option<&str>,
    left_out: &mut Vec<String>,
) -> Vec<cc_office::ClaimInput> {
    let Some(eval::Limit::Words(max)) = limit.and_then(eval::parse_limit) else {
        return claims;
    };
    let mut words = 0;
    let mut kept = Vec::new();
    for c in claims {
        let n = c.text.split_whitespace().count();
        if words + n <= max {
            words += n;
            kept.push(c);
        } else {
            left_out.push(format!("past the limit of {max} words: {}", c.text));
        }
    }
    kept
}

/// `harness fill` (S148): each empty slot asked as a question of its own, a few at once, and the answers
/// written into a new version of the file.
fn run_fill(
    app: &App,
    p: &ProjectEntry,
    file: &std::path::Path,
    out: Option<&std::path::Path>,
    at_once: usize,
    key: Option<&std::path::Path>,
    say: &mut dyn FnMut(Line),
) -> Result<u8, HarnessError> {
    let unread = |why: String| HarnessError::ResponseUnread {
        path: file.to_path_buf(),
        why,
    };
    let bytes = std::fs::read(file).map_err(|e| unread(e.to_string()))?;
    let key = match key {
        Some(path) => {
            let md = std::fs::read_to_string(path).map_err(|e| HarnessError::KeyUnread {
                path: path.to_path_buf(),
                why: e.to_string(),
            })?;
            Some(eval::parse_key(&md).map_err(|_| HarnessError::KeyFormat {
                path: path.to_path_buf(),
                what: "'## Question' section, and a '## Requirements' table",
            })?)
        }
        None => None,
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| HarnessError::Runtime(e.to_string()))?;
    let routes: Routes = rt.block_on(app.routes(app.ask_level(p)))?;
    let judge = system_one(&routes, Some(p.id.clone()));
    let run = fill_document(
        app,
        p,
        &rt,
        &routes,
        &judge,
        file,
        &bytes,
        at_once,
        key.as_ref(),
        say,
    )
    .map_err(|e| unread(e.to_string()))?;
    let filled = run.filled.map_err(|e| unread(e.to_string()))?;
    let (slots, to_ask) = (run.slots, run.to_ask);
    let out = match out {
        Some(o) => o.to_path_buf(),
        None => {
            let stem = file
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "response".into());
            file.with_file_name(format!("{stem} - filled by Causal Companion.docx"))
        }
    };
    std::fs::write(&out, &filled.bytes).map_err(|e| HarnessError::NotWritten {
        path: out.clone(),
        why: e.to_string(),
    })?;
    say(Line::Filled {
        file: out.display().to_string(),
        answered: filled.answered,
        anchors: filled.anchors,
        left_empty: filled.left_empty,
        kept: filled.kept + (slots - to_ask),
    });
    Ok(EXIT_OK)
}

/// A response document filled from a project (S148), as `harness fill` fills it and a draft-section task's
/// runs do (S095): its slots, every ask that came back, those that failed with no reply, the slots left
/// empty with why, the claims written into it, and the new file or why the answers could not be written.
struct FillRun {
    slots: usize,
    to_ask: usize,
    asked: Vec<cc_app::Asked>,
    /// The asks that failed outright: a fill leaves their slots empty and says why; an eval stops (S095).
    failed: Vec<AppError>,
    empty_slots: Vec<String>,
    /// Each slot's claims as written, in the slots' order, its word limit kept (S095).
    written: Vec<String>,
    filled: Result<cc_office::Filled, cc_office::OfficeError>,
}

/// Fills a response document's empty slots from a project: each asked as a question of its own, a few at
/// once, said as each lands; one cut at the reply cap asked again in parts (S155), with a key's
/// requirements for a template's section. The original bytes are not touched. Fails only when the file's
/// slots cannot be read, before anything is asked.
#[allow(clippy::too_many_arguments)]
fn fill_document(
    app: &App,
    p: &ProjectEntry,
    rt: &tokio::runtime::Runtime,
    routes: &Routes,
    judge: &Result<(cc_models::OllamaSystemOne, String), String>,
    file: &std::path::Path,
    bytes: &[u8],
    at_once: usize,
    key: Option<&eval::Key>,
    say: &mut dyn FnMut(Line),
) -> Result<FillRun, cc_office::OfficeError> {
    use futures_util::StreamExt;
    let (found, decided_by) = slots_by_system_one(rt, judge, bytes)?;
    let to_ask: Vec<usize> = found
        .slots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.existing.trim().is_empty())
        .map(|(i, _)| i)
        .collect();
    say(Line::FillStart {
        file: file.display().to_string(),
        reading: found.reading,
        slots: found.slots.len(),
        to_ask: to_ask.len(),
        decided_by,
    });
    let cancel = cc_host::Cancel::new();
    let of = to_ask.len();
    let mut answers: Vec<Option<cc_office::SlotAnswer>> = vec![None; found.slots.len()];
    let mut run_id = None;
    let mut asked = Vec::new();
    let mut failed = Vec::new();
    let mut empty_slots = Vec::new();
    let mut written: Vec<(usize, Vec<String>)> = Vec::new();
    rt.block_on(async {
        let mut asking = futures_util::stream::iter(to_ask.iter().copied().map(|i| {
            let slot = &found.slots[i];
            let question = slot_question(slot);
            let cancel = &cancel;
            async move {
                let started = std::time::Instant::now();
                let asked = app.ask(p, &question, routes, |_| {}, cancel).await;
                // An answer cut at the model's reply cap is asked again in parts (S155): the question's
                // own parts, or a template section's matched requirements, each on its own, in order.
                let mut parts = Vec::new();
                let mut tries = vec![asked];
                if cut_at_cap(&tries[0]) {
                    parts = slots::question_parts(&slot.label)
                        .iter()
                        .map(|t| slots::part_question(slot, t))
                        .collect();
                    if parts.is_empty()
                        && let (Some(k), Ok((s1, _))) = (key, judge)
                    {
                        let text = slots::section_text(slot);
                        for r in &k.requirements {
                            if yes_to(
                                s1,
                                eval::MEANING_QUESTION,
                                &eval::meaning_state(&r.text, &text),
                            )
                            .await
                            .is_ok_and(|p| p >= eval::MEANING_LINE)
                            {
                                parts.push(slots::requirement_question(slot, &r.text));
                            }
                        }
                    }
                    if !parts.is_empty() {
                        tries.clear();
                        for q in &parts {
                            tries.push(app.ask(p, q, routes, |_| {}, cancel).await);
                        }
                    }
                }
                (i, tries, parts.len(), started.elapsed().as_secs())
            }
        }))
        .buffer_unordered(at_once.max(1));
        let mut n = 0;
        while let Some((i, tries, parts, seconds)) = asking.next().await {
            n += 1;
            let slot = found.slots[i].clone();
            let joined = join_tries(&tries, parts);
            for t in tries {
                match t {
                    Ok(a) => asked.push(a),
                    Err(e) => failed.push(e),
                }
            }
            if let Some(run) = &joined.run {
                run_id.get_or_insert_with(|| run.clone());
            }
            let mut left_out = joined.left_out;
            let claims = within_limit(joined.claims, slot.limit.as_deref(), &mut left_out);
            let empty = match joined.empty {
                Some(why) => Some(why),
                None => claims
                    .is_empty()
                    .then(|| "no claim the project's sources state answers it".to_string()),
            };
            say(Line::FillSlot {
                n,
                of,
                label: slot.label.clone(),
                claims: claims.len(),
                words: claims
                    .iter()
                    .map(|c| c.text.split_whitespace().count())
                    .sum(),
                left_out,
                empty: empty.clone(),
                seconds,
            });
            if let Some(why) = &empty {
                empty_slots.push(format!("{} ({why})", slot.label));
            }
            written.push((i, claims.iter().map(|c| c.text.clone()).collect()));
            answers[i] = Some(cc_office::SlotAnswer {
                missing: empty.map(|why| format!("Not answered by Causal Companion: {why}.")),
                slot,
                claims,
            });
        }
    });
    let answers: Vec<cc_office::SlotAnswer> = answers.into_iter().flatten().collect();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default();
    let filled = cc_office::fill_slots(
        bytes,
        &answers,
        &cc_office::Revision::agent(iso_seconds(now)),
        run_id,
        Some(format!("harness {}", env!("CARGO_PKG_VERSION"))),
    );
    written.sort_by_key(|(i, _)| *i);
    Ok(FillRun {
        slots: found.slots.len(),
        to_ask: to_ask.len(),
        asked,
        failed,
        empty_slots,
        written: match &filled {
            Ok(_) => written.into_iter().flat_map(|(_, w)| w).collect(),
            Err(_) => Vec::new(),
        },
        filled,
    })
}

/// Seconds since 1970 as an ISO 8601 time in UTC, as Word dates its changes.
fn iso_seconds(secs: u64) -> String {
    let days = secs / 86_400;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// The meaning check over some claims' texts, or why it could not run (S135).
fn lines_by_meaning(
    rt: &tokio::runtime::Runtime,
    judge: &Result<(cc_models::OllamaSystemOne, String), String>,
    key: &eval::Key,
    claims: &[String],
) -> Result<eval::Meaning, String> {
    if key.lines.is_empty() {
        return Err("the key's expected answer has no numbered lines".into());
    }
    match judge {
        Ok((s1, model)) => rt
            .block_on(meaning_check(s1, &key.lines, claims))
            .map(|best| eval::Meaning::from_best(model.clone(), best)),
        Err(why) => Err(why.clone()),
    }
}

/// The requirement check over some candidates, or why it could not run; `None` for a key without
/// requirements.
fn check_requirements(
    rt: &tokio::runtime::Runtime,
    judge: &Result<(cc_models::OllamaSystemOne, String), String>,
    key: &eval::Key,
    candidates: &[eval::Candidate],
) -> Option<Result<eval::Requirements, String>> {
    if key.requirements.is_empty() {
        return None;
    }
    Some(match judge {
        Ok((s1, model)) => rt
            .block_on(requirement_check(s1, &key.requirements, candidates))
            .map(|(yes, commits)| {
                eval::score_requirements(
                    model.clone(),
                    &key.requirements,
                    candidates,
                    &yes,
                    commits.as_deref(),
                )
            }),
        Err(why) => Err(why.clone()),
    })
}

fn doc_paths(
    app: &App,
    p: &ProjectEntry,
) -> Result<std::collections::BTreeMap<String, String>, HarnessError> {
    let store = app.open_project(&p.id)?;
    Ok(cc_ingest::documents(&store)
        .map_err(AppError::from)?
        .into_iter()
        .map(|d| (d.id, d.path))
        .collect())
}

/// The line the person's labels draw over System One's answers, or that it has not answered yet
/// (S021). Nothing acts on it at mapping (S381).
fn say_gate(p: &ProjectEntry, gate: Option<cc_extract::GateState>, say: &mut dyn FnMut(Line)) {
    let Some(g) = gate else {
        say(Line::SystemOneNotRun {
            project: p.name.clone(),
        });
        return;
    };
    let c = &g.calibration;
    say(Line::SystemOne {
        model: g.model.clone(),
        state: if c.line.is_ok() {
            "calibrated"
        } else {
            "learning"
        },
        kept: c.kept,
        set_aside: c.set_aside,
        line: c.line.as_ref().ok().map(cc_core::Calibrated::line),
        separation: c.separation,
        below: g.saving.map(|s| s.below),
        answered: g.passages.len(),
        would_set_aside: g.set_aside().count(),
        sampled: g.sampled(),
        words: format!(
            "System One ({}) has answered {} passages{}",
            g.model,
            g.passages.len(),
            g.words()
        ),
    });
}

/// At most `chars` characters of a passage on one line.
fn excerpt(text: &str, chars: usize) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= chars {
        one
    } else {
        format!("{}…", one.chars().take(chars).collect::<String>())
    }
}

fn say_host(h: &HostReport, say: &mut dyn FnMut(Line)) {
    say(Line::Host {
        id: h.id.clone(),
        address: h.base_url.clone(),
        transport: h.transport,
        trusted_for_private: h.trusted_for_private,
        private_waits: h.private_waits,
        api_key: h.has_api_key,
        version: h.version.clone(),
        problem: h.problem.clone(),
    });
    for m in &h.models {
        say(Line::Model {
            host: h.id.clone(),
            name: m.name.clone(),
            model_kind: m.kind.clone(),
            abilities: m.abilities.clone(),
            fits: m.fits.clone(),
            pinned: m.pinned.clone(),
            drafts_with_planner: m.drafts_with_planner,
            effort: m.effort,
            notes: m.notes.clone(),
            decision: m.decision.clone(),
            problem: m.problem.clone(),
        });
    }
    if h.problem.is_none() && !h.has_chat_model() {
        say(Line::NoChatModel {
            host: h.id.clone(),
            system_one: h.has_system_one(),
        });
    }
}

fn say_report(r: &MapReport, say: &mut dyn FnMut(Line)) {
    let note = |n: &FileNote, read: &'static str| Line::FileNote {
        path: n.path.clone(),
        read,
        problem: n.problem.entry().problem,
        why: n.why.clone(),
    };
    for n in &r.read_in_part {
        say(note(n, "in_part"));
    }
    for n in &r.unreadable {
        say(note(n, "not_read"));
    }
    for m in &r.missing {
        say(Line::MissingFile { path: m.clone() });
    }
    for f in &r.folders_unread {
        say(Line::FolderUnread {
            folder: f.folder.display().to_string(),
            why: f.why.clone(),
        });
    }
    say(Line::Mapped {
        files_seen: r.files_seen,
        parsed: r.parsed,
        unchanged: r.unchanged,
        chunks: r.chunks,
        read_in_part: r.read_in_part.len(),
        unreadable: r.unreadable.len(),
        missing: r.missing.len(),
    });
    if let Some(words) = r.read_again_words() {
        say(Line::ReadAgain { words });
    }
    for f in &r.kept_older {
        say(Line::ReadAgain {
            words: format!(
                "  {}: the newer reader could not read it ({}); its older reading is kept.",
                f.path,
                cc_catalogue::Catalogued::entry(&f.problem).message
            ),
        });
    }
    if let Some(words) = &r.unconfined {
        say(Line::ReadUnconfined {
            words: words.clone(),
        });
    }
}

/// A project by its id, or else by its name, ignoring case.
fn find(app: &App, wanted: &str) -> Result<ProjectEntry, HarnessError> {
    let all = app.projects()?;
    if let Some(p) = all.iter().find(|p| p.id == wanted) {
        return Ok(p.clone());
    }
    let lower = wanted.to_lowercase();
    let mut named: Vec<ProjectEntry> = all
        .into_iter()
        .filter(|p| p.name.to_lowercase() == lower)
        .collect();
    match named.len() {
        0 => Err(HarnessError::NoSuchProject(wanted.to_string())),
        1 => Ok(named.remove(0)),
        _ => Err(HarnessError::AmbiguousProject {
            name: wanted.to_string(),
            ids: named.into_iter().map(|p| p.id).collect(),
        }),
    }
}

#[cfg(test)]
mod tests;

/// Where the skills in the box ship (S220): in the app bundle's resources, beside the program; from the
/// repository, its own `skills/` folder.
fn box_skills() -> PathBuf {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("../Resources/skills")))
        .filter(|d| d.is_dir());
    bundled.unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills"))
}
