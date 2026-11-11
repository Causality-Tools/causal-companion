//! Every way installing an add-on fails, each with its catalogue entry.

use cc_catalogue::{Catalogued, Entry};
use cc_egress::EgressError;
use std::path::PathBuf;

/// Why an add-on was not read or not installed.
#[derive(Debug, thiserror::Error)]
pub enum ExtensionError {
    /// The source names nothing an add-on installs from.
    #[error("{given:?} is not a pinned source: {why}")]
    NotASource { given: String, why: String },
    #[error("{0} does not exist")]
    NoSuchSource(PathBuf),
    /// A git URL pinned to a commit, which cannot be fetched yet.
    #[error("{url} at {commit} cannot be fetched yet")]
    GitNotYet { url: String, commit: String },
    /// An archive at a web address with no gateway to download it through.
    #[error("{0} cannot be downloaded here")]
    NoGateway(String),
    #[error("the download of {url} failed with HTTP {status}")]
    DownloadFailed { url: String, status: u16 },
    #[error(transparent)]
    Egress(#[from] EgressError),
    /// The archive's SHA-256 is not the one the person gave.
    #[error("the archive's SHA-256 is {found}, not {expected}")]
    PinMismatch { expected: String, found: String },
    #[error("{what} is not a zip archive that can be read: {why}")]
    NotAnArchive { what: String, why: String },
    /// An archive entry that would land outside its folder, a link, or a name given twice.
    #[error("the archive's entry {entry:?} {why}")]
    UnsafeEntry { entry: String, why: String },
    #[error("the add-on {why}")]
    TooLarge { why: String },
    /// A symbolic link inside the add-on: it is never followed.
    #[error("{0} is a link")]
    Link(String),
    #[error("the add-on has neither mcp-server.json nor SKILL.md at its top")]
    NoManifest,
    #[error("the add-on has both mcp-server.json and SKILL.md at its top")]
    TwoManifests,
    #[error("{file} cannot be read: {why}")]
    BadManifest { file: String, why: String },
    /// Front matter or a manifest asking for something no add-on is given.
    #[error("{file} asks for {key}: {why}")]
    Risky {
        file: String,
        key: String,
        why: String,
    },
    #[error("its command {0:?} is not a file inside the add-on")]
    CommandOutside(String),
    #[error("{host:?} is not a host it can be allowed to reach: {why}")]
    BadHost { host: String, why: String },
    /// A skill installs from a folder or a git commit only (ADR 0037, D286).
    #[error("a skill does not install from an archive")]
    SkillFromArchive,
    /// The add-on is not what the person was shown.
    #[error("the add-on is not the one you approved")]
    NotApproved,
    #[error("the host {0} was not approved")]
    HostNotApproved(String),
    #[error("{name} at {pin} is already installed")]
    AlreadyInstalled { name: String, pin: String },
    #[error("{what}: {why}")]
    Io { what: String, why: String },
    /// A server's answer to `tools/list` that is not a list of tools (S075).
    #[error("the server's list of tools {why}")]
    BadToolList { why: String },
    /// What a call of a server's tool returned does not have a result's shape (S075).
    #[error("what {tool} returned {why}")]
    BadResult { tool: String, why: String },
    /// A server's tool returned a result it marks as an error (S075).
    #[error("{tool} failed: {message}")]
    ToolFailed { tool: String, message: String },
    /// An installed add-on that is not an MCP server, asked to start as one.
    #[error("{0} is not an MCP server")]
    NotAServer(String),
    /// An MCP server that cannot be started on this computer yet: installed but off (S075).
    #[error("{name} cannot run here yet: {why}")]
    CannotRunYet { name: String, why: String },
    /// No add-on of that name, or at that pin, is installed (S076).
    #[error("{name} is not installed")]
    NotInstalled { name: String, pin: Option<String> },
    /// Several versions of an add-on are installed and none was named (S076).
    #[error("{name} is installed at {pins:?}")]
    WhichVersion { name: String, pins: Vec<String> },
    /// A change to a tool approved by a hash that is not the one of what the server lists now (S076).
    #[error("{tool} is not listed now with the hash {hash}")]
    ChangeNotShown { tool: String, hash: String },
    /// A change approved by a hash no tool the server lists now has (S076).
    #[error("no tool listed has the hash {0}")]
    NoToolWithHash(String),
    /// A skill whose description the catalogue cannot carry, with no short one that it can (S077).
    #[error("{name} {why}")]
    ShortDescription {
        name: String,
        why: String,
        /// The short form the install offers.
        offered: String,
    },
    /// An installed add-on that is not a skill, asked for as one (S077).
    #[error("{0} is not a skill")]
    NotASkill(String),
    /// A script asked for that the skill does not hold (S077).
    #[error("{name} has no script {script}")]
    NoSuchScript { name: String, script: String },
    /// A name the catalogue already holds, or a meta-tool's, given to another add-on tool or skill (S078).
    #[error("{0} is already a name in the catalogue")]
    NameTaken(String),
    /// A tool or skill asked for by a name the catalogue does not hold (S078).
    #[error("{0} is not in the catalogue")]
    NotInCatalogue(String),
}

impl ExtensionError {
    pub(crate) fn io(what: impl Into<String>, why: impl std::fmt::Display) -> Self {
        ExtensionError::Io {
            what: what.into(),
            why: why.to_string(),
        }
    }
}

impl Catalogued for ExtensionError {
    fn entry(&self) -> Entry {
        let pinned = "Give a folder, a git URL with its commit (git+https://…#<commit>), or a .zip archive with its SHA-256 (<file or address>#sha256:<64 hex>).";
        match self {
            ExtensionError::NotASource { given, why } => Entry::new(
                "extensions/not-a-source",
                format!("{given} is not something an add-on installs from: {why}."),
                pinned,
            ),
            ExtensionError::NoSuchSource(path) => Entry::new(
                "extensions/no-such-source",
                format!("{} does not exist.", path.display()),
                pinned,
            ),
            ExtensionError::GitNotYet { url, commit } => Entry::new(
                "extensions/git-not-yet",
                format!(
                    "{url} at commit {commit} was not fetched: the app cannot yet fetch a repository through its gateway."
                ),
                "Download that commit as a .zip archive and give its SHA-256, or give a folder holding it.",
            ),
            ExtensionError::NoGateway(url) => Entry::new(
                "extensions/no-gateway",
                format!("{url} was not downloaded: nothing here may reach the network."),
                "Download the archive yourself and give its file with its SHA-256.",
            ),
            ExtensionError::DownloadFailed { url, status } => Entry::new(
                "extensions/download-failed",
                format!("{url} could not be downloaded: its host answered HTTP {status}."),
                "Check the address, or download the archive yourself and give its file.",
            ),
            ExtensionError::Egress(e) => e.entry(),
            ExtensionError::PinMismatch { expected, found } => Entry::new(
                "extensions/pin-mismatch",
                format!(
                    "This is not the version you chose; it was not installed. Its SHA-256 is {found}, not {expected}."
                ),
                "Check where the archive came from, and the SHA-256 you were given for it.",
            ),
            ExtensionError::NotAnArchive { what, why } => Entry::new(
                "extensions/not-an-archive",
                format!("{what} is not a .zip archive that can be read ({why})."),
                "Give a .zip archive, or the folder it holds.",
            ),
            ExtensionError::UnsafeEntry { entry, why } => Entry::new(
                "extensions/unsafe-entry",
                format!("The archive was not installed: its entry {entry} {why}."),
                "Ask whoever made it for an archive of plain files inside one folder.",
            ),
            ExtensionError::TooLarge { why } => Entry::new(
                "extensions/too-large",
                format!("The add-on was not read: it {why}."),
                "Check it is the add-on you meant; one this large is not read.",
            ),
            ExtensionError::Link(path) => Entry::new(
                "extensions/link",
                format!(
                    "The add-on was not read: {path} is a link, which could reach outside it, and links are never followed."
                ),
                "Replace the link with the file it points to, then give the add-on again.",
            ),
            ExtensionError::NoManifest => Entry::new(
                "extensions/no-manifest",
                "This is not an add-on: it has neither an mcp-server.json nor a SKILL.md at its top.",
                "Give the folder that holds one of them.",
            ),
            ExtensionError::TwoManifests => Entry::new(
                "extensions/two-manifests",
                "The add-on was not read: it has both an mcp-server.json and a SKILL.md at its top, so what it is cannot be told.",
                "Give the server and the skill as separate add-ons.",
            ),
            ExtensionError::BadManifest { file, why } => Entry::new(
                "extensions/bad-manifest",
                format!("The add-on was not read: its {file} {why}."),
                "Ask whoever made it for a corrected one; nothing it holds was run.",
            ),
            ExtensionError::Risky { file, key, why } => Entry::new(
                "extensions/risky",
                format!("The add-on was refused: its {file} asks for {key}, and {why}."),
                "Remove that from it if you trust the rest, or do not install it.",
            ),
            ExtensionError::CommandOutside(command) => Entry::new(
                "extensions/command-outside",
                format!(
                    "The add-on was refused: the program it starts, {command}, is not a file inside it, so what would run cannot be shown."
                ),
                "Ask whoever made it for a server that ships its program inside its folder.",
            ),
            ExtensionError::BadHost { host, why } => Entry::new(
                "extensions/bad-host",
                format!("The add-on was refused: it would reach {host}, which {why}."),
                "Each host an add-on reaches is named exactly, as a name such as api.example.org.",
            ),
            ExtensionError::SkillFromArchive => Entry::new(
                "extensions/skill-from-archive",
                "The skill was not installed: a skill installs only from a folder or a git commit.",
                "Unpack the archive, check it, and give its folder.",
            ),
            ExtensionError::NotApproved => Entry::new(
                "extensions/not-approved",
                "The add-on was not installed: what it holds now is not what you approved.",
                "Look at it again and approve what it holds now.",
            ),
            ExtensionError::HostNotApproved(host) => Entry::new(
                "extensions/host-not-approved",
                format!("The add-on was not installed: you have not approved its host {host}."),
                "Approve every host it reaches, or do not install it.",
            ),
            ExtensionError::AlreadyInstalled { name, pin } => Entry::new(
                "extensions/already-installed",
                format!("{name} at {pin} is already installed."),
                "An update is a new version: give its new pin.",
            ),
            ExtensionError::BadToolList { why } => Entry::new(
                "extensions/bad-tool-list",
                format!("The server's tools were not read: its list of them {why}."),
                "Ask whoever made the server for a corrected one; none of its tools is offered.",
            ),
            ExtensionError::BadResult { tool, why } => Entry::new(
                "extensions/bad-result",
                format!("What {tool} returned was not passed on: it {why}."),
                "Try the call again; if it keeps happening, ask whoever made the server.",
            ),
            ExtensionError::ToolFailed { tool, message } => Entry::new(
                "extensions/tool-failed",
                format!("{tool} failed: {message}"),
                "Read what it said, then change the call or try another way.",
            ),
            ExtensionError::NotAServer(name) => Entry::new(
                "extensions/not-a-server",
                format!("{name} is not an MCP server, so it is not started as one."),
                "Use it as what it is; only an MCP server is started.",
            ),
            ExtensionError::ShortDescription { name, why, offered } => Entry::new(
                "extensions/short-description",
                format!("{name} was not installed: {why}."),
                if offered.is_empty() {
                    "Give a short description of at most 60 characters for the catalogue."
                        .to_string()
                } else {
                    format!(
                        "Give a short description of at most 60 characters for the catalogue, such as: {offered}"
                    )
                },
            ),
            ExtensionError::NotASkill(name) => Entry::new(
                "extensions/not-a-skill",
                format!("{name} is not a skill, so it is not used as one."),
                "Use it as what it is; only a skill is switched on for a project's questions.",
            ),
            ExtensionError::NoSuchScript { name, script } => Entry::new(
                "extensions/no-such-script",
                format!("{name} has no script {script}."),
                "Name one of the scripts its install showed.",
            ),
            ExtensionError::CannotRunYet { name, why } => Entry::new(
                "extensions/cannot-run-yet",
                format!("Can't run on this computer yet: {name} is installed but off, as {why}."),
                "It turns on once it can; nothing it holds has run.",
            ),
            ExtensionError::NotInstalled { name, pin } => Entry::new(
                "extensions/not-installed",
                match pin {
                    Some(pin) => format!("{name} is not installed at {pin}."),
                    None => format!("No add-on called {name} is installed."),
                },
                "List the add-ons installed, and give the name one of them has.",
            ),
            ExtensionError::WhichVersion { name, pins } => Entry::new(
                "extensions/which-version",
                format!(
                    "{name} is installed in {} versions, at {}, and which one was not said.",
                    pins.len(),
                    pins.join(", ")
                ),
                "Name the version by its pin.",
            ),
            ExtensionError::ChangeNotShown { tool, hash } => Entry::new(
                "extensions/change-not-shown",
                format!(
                    "The change to {tool} was not approved: what the server lists now does not have the hash {hash} you approved."
                ),
                "Review the change again and approve the hash it shows now.",
            ),
            ExtensionError::NoToolWithHash(hash) => Entry::new(
                "extensions/no-tool-with-hash",
                format!("Nothing was approved: no tool the server lists now has the hash {hash}."),
                "Review the changes again and approve a hash they show.",
            ),
            ExtensionError::NameTaken(name) => Entry::new(
                "extensions/name-taken",
                format!(
                    "{name} was left out of the catalogue: another add-on tool or skill, or one of the catalogue's own tools, has that name."
                ),
                "Switch off one of the two, or ask whoever made it for one named otherwise.",
            ),
            ExtensionError::NotInCatalogue(name) => Entry::new(
                "extensions/not-in-catalogue",
                format!("No add-on tool or skill called {name} is switched on for this project."),
                "Search the catalogue with search_extensions and use a name it gives.",
            ),
            ExtensionError::Io { what, why } => Entry::new(
                "extensions/io",
                format!("{what} could not be done ({why})."),
                "Check the folder can be read and written, and that there is space, then try again.",
            ),
        }
    }
}
