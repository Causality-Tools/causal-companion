//! The signed allowlist a run with nobody present answers its asks from (S069, Approvals and sandboxing,
//! "Unattended runs"): kept in a file the person names, signed under the keychain's approval key, so a
//! list edited by hand, or signed on another computer, allows nothing. The key is handed in, in memory:
//! the composition root reads it from the keychain, which nothing here touches. Adding to a list re-signs it only
//! when its signature still holds, so an edit is never made good by the next entry.
//!
//! An app given a list ([`crate::App::with_allowlist`]) runs unattended: the list answers every ask, and
//! no dialog is opened.

use cc_approvals::{
    AllowEntry, Allowlist, AllowlistError, ApprovalClass, Approvals, SignedAllowlist, SigningKey,
    TurnLevel, Unattended, Verdict,
};
use cc_catalogue::{Catalogued, Entry};
use cc_host::{AskRequest, Asked};
use std::path::Path;

use crate::{AppError, Result};

/// An allowlist as its file holds it: its entries, and whether its signature holds on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptAllowlist {
    pub entries: Vec<AllowEntry>,
    /// Why it allows nothing, when its signature does not hold.
    pub voided: Option<Entry>,
}

/// What adding an entry did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedEntry {
    pub entry: AllowEntry,
    /// The class it was added as: its tool's, fixed in code.
    pub class: ApprovalClass,
    /// False when the list already held it.
    pub new: bool,
    /// The entries the list now holds.
    pub entries: usize,
}

/// The class of `tool`, one of the app's own tools, whose class is fixed in code; none for any other,
/// whose class cannot be checked, so no entry for it is added. A call is judged again on the class it is
/// asked as, so one raised to (c) at its turn's level is never allowed from a list. The research tools
/// are looked up here too (S079), and so are the file tools (S070): `write_file` is class (b), and a
/// call of it that would overwrite or delete a file of the person's is asked as class (c), which no
/// list allows. `run_command` (S071) is class (b): an entry fixes the command it allows, and a command
/// known only to read needs none, since it never asks. A tool set the app gains (E13) joins them, so
/// its class (c) tools are refused as they come.
pub fn tool_class(tool: &str) -> Option<ApprovalClass> {
    let mut tools = cc_tools::file_tools();
    tools.extend(cc_tools::command_tools());
    cc_tools::with_tools(&cc_tools::with_web_tools(&cc_tools::read_tool_set()), tools)
        .specs()
        .iter()
        .find(|s| s.name == tool.trim())
        .map(|s| s.class)
}

/// A list as its file holds it, read before its signature is checked: a file that is missing or cannot
/// be read is refused by [`allowlist_file`], so a composition root asks the keychain for the approval
/// key only for a list that is there.
#[derive(Debug, Clone)]
pub struct AllowlistFile(SignedAllowlist);

/// The list in `path`, as its file holds it: refused when there is none, or it cannot be read.
pub fn allowlist_file(path: &Path) -> Result<AllowlistFile> {
    read_file(path)?
        .map(AllowlistFile)
        .ok_or_else(|| missing(path))
}

impl AllowlistFile {
    /// The list's entries, and whether its signature holds under `key`: the keychain's approval key,
    /// made on first use. A new key only voids the lists signed before it, which then allow nothing.
    pub fn kept(self, key: &SigningKey) -> KeptAllowlist {
        let voided = Allowlist::open(&self.0, key).err().map(|e| e.entry());
        KeptAllowlist {
            entries: self.0.entries,
            voided,
        }
    }

    /// The list, for a run with nobody present: refused unless its signature holds under `key`.
    pub fn open(self, key: &SigningKey) -> Result<Allowlist> {
        Allowlist::open(&self.0, key).map_err(listed)
    }
}

/// The list in `path`, and whether its signature holds under `key` ([`AllowlistFile::kept`]).
pub fn read_allowlist(path: &Path, key: &SigningKey) -> Result<KeptAllowlist> {
    Ok(allowlist_file(path)?.kept(key))
}

/// The list in `path`, for a run with nobody present: refused unless its signature holds.
pub fn open_allowlist(path: &Path, key: &SigningKey) -> Result<Allowlist> {
    allowlist_file(path)?.open(key)
}

/// Adds `entry` to the list in `path`, making the file if there is none, and signs it again: refused for
/// a list whose signature no longer holds, a tool that is not one of the app's own ([`tool_class`]), a
/// class (c) tool, or a template or host that is not one.
pub fn add_to_allowlist(path: &Path, key: &SigningKey, entry: AllowEntry) -> Result<AddedEntry> {
    let class = tool_class(&entry.tool);
    add_as(path, key, entry, class)
}

/// [`add_to_allowlist`] for a tool of `class`, none when its class is not known.
pub(crate) fn add_as(
    path: &Path,
    key: &SigningKey,
    entry: AllowEntry,
    class: Option<ApprovalClass>,
) -> Result<AddedEntry> {
    let mut list = match read_file(path)? {
        Some(signed) => Allowlist::open(&signed, key).map_err(listed)?,
        None => Allowlist::new(),
    };
    let entry = entry.normalised();
    let class = class.ok_or_else(|| unknown_tool(&entry.tool))?;
    let new = list.add(entry.clone(), class).map_err(listed)?;
    if new {
        write_file(path, &list.sign(key))?;
    }
    Ok(AddedEntry {
        entry,
        class,
        new,
        entries: list.entries().len(),
    })
}

/// The list's answer to an ask in `run` at the turn's `level` (S069): its yes, signed by `approvals` for
/// exactly this call, a pause or a block. The host the call reaches is the one its arguments name.
pub(crate) fn answer(
    list: &Allowlist,
    level: TurnLevel,
    request: &AskRequest,
    run: &str,
    approvals: &std::sync::Mutex<Approvals>,
) -> Asked {
    let host = cc_tools::ToolCall {
        id: request.id,
        name: request.tool.clone(),
        args: request.args.clone(),
    }
    .host();
    let call = Unattended {
        tool: &request.tool,
        args: &request.args,
        class: request.class,
        host: &host,
        level,
    };
    let mut approvals = approvals.lock().unwrap_or_else(|p| p.into_inner());
    match list.check(
        &call,
        &mut approvals,
        run,
        &request.call,
        crate::now_millis(),
    ) {
        Verdict::Allowed(yes) => Asked::Listed(yes),
        Verdict::Paused(why) => Asked::Paused(why),
        Verdict::Blocked(why) => Asked::Blocked(why),
    }
}

fn listed(e: AllowlistError) -> AppError {
    AppError::Work(e.entry())
}

fn unknown_tool(tool: &str) -> AppError {
    AppError::Work(Entry::new(
        "allowlist/unknown-tool",
        format!(
            "{tool} was not added: it is not one of the app's own tools, so whether it can be undone cannot be checked, and no allowlist covers it."
        ),
        "Name one of the app's own tools, such as search_project. A tool the app gains can be listed once the app knows its class.",
    ))
}

fn missing(path: &Path) -> AppError {
    AppError::Work(Entry::new(
        "allowlist/missing",
        format!("There is no allowlist at {}.", path.display()),
        "Check the path, or add an entry to make one there.",
    ))
}

fn read_file(path: &Path) -> Result<Option<SignedAllowlist>> {
    let text = match std::fs::read(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(unreadable(path, &e.to_string())),
    };
    serde_json::from_slice(&text)
        .map(Some)
        .map_err(|e| unreadable(path, &e.to_string()))
}

fn unreadable(path: &Path, why: &str) -> AppError {
    AppError::Work(Entry::new(
        "allowlist/unreadable",
        format!(
            "The allowlist {} could not be read ({why}), so it allows nothing.",
            path.display()
        ),
        "Make a new allowlist and add its entries again: each one added is signed.",
    ))
}

/// Writes the list beside itself first, then into place, so a failed write leaves the old one whole.
fn write_file(path: &Path, signed: &SignedAllowlist) -> Result<()> {
    let not_written = |why: String| {
        AppError::Work(Entry::new(
            "allowlist/not-written",
            format!(
                "The allowlist {} could not be written ({why}), so it is as it was.",
                path.display()
            ),
            "Check the folder exists and can be written, then try again.",
        ))
    };
    let mut text = serde_json::to_string_pretty(signed).map_err(|e| not_written(e.to_string()))?;
    text.push('\n');
    let mut beside = path.as_os_str().to_owned();
    beside.push(".writing");
    let beside = std::path::PathBuf::from(beside);
    std::fs::write(&beside, text).map_err(|e| not_written(e.to_string()))?;
    std::fs::rename(&beside, path).map_err(|e| {
        let _ = std::fs::remove_file(&beside);
        not_written(e.to_string())
    })
}
