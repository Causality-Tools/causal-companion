//! The file tools (Product/Tools/Built-in-Tools.md, "Files, the shell and code"; S070): `read_file`
//! reads a file of the project's folder a page at a time, and `write_file` creates, changes or deletes
//! one. Both take a path inside that folder and nothing else: an absolute path, one that climbs out
//! with `..`, and one a link leads out by are each refused before anything is read or written.
//!
//! `read_file` is class (a). `write_file` is class (b), fixed here, and a call is raised to class (c)
//! when it would overwrite or delete a file that is there and is not the agent's own
//! ([`PlannedWrite::class`]): the person's. A class is only ever raised.
//!
//! A write is planned before it is made ([`plan_write`]): the plan holds the file's bytes before and
//! after, their SHA-256 hashes and a unified line diff, so the caller can ask, keep what undoing it
//! needs, and only then write ([`PlannedWrite::apply`]). A file is written beside itself and moved
//! into place ([`put_file`]): under a name nothing holds, so no other file is replaced and no link is
//! followed, and with the permissions the file it replaces had.

use crate::{ApprovalClass, Meter, PAGE_LINES, ToolCall, ToolError, ToolResult, ToolSet, ToolSpec};
use cc_catalogue::Entry;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

/// The file reading tool's name.
pub const READ_FILE: &str = "read_file";

/// The file writing tool's name.
pub const WRITE_FILE: &str = "write_file";
/// The tool that changes a file by finding a piece of its text and putting other text in its place (S346).
pub const CHANGE_FILE: &str = "change_file";

/// The tool a task states its list of changes to files with (S190).
pub const STATE_CHANGES: &str = "state_changes";

/// The most changes one list states.
pub const STATED_CHANGES_MAX: usize = 50;

/// The longest path a file tool takes, in characters.
pub const FILE_PATH_MAX: usize = 1000;

/// The most text one `write_file` call writes, in characters.
pub const FILE_CONTENT_MAX: usize = 200_000;

/// The largest file `read_file` reads, and the largest `write_file` overwrites or deletes, in bytes:
/// what it replaces is kept whole so the change can be undone.
pub const FILE_BYTES_MAX: u64 = 8 * 1024 * 1024;

/// The longest file `read_file` shows whole in one reply, in characters (S338, `assumption`): a page of
/// Markdown many times over, and well inside what a model reads at once. A longer file is read a page
/// at a time.
pub const WHOLE_FILE_CHARS: usize = 60_000;

/// The most lines of a diff that are kept and shown; the rest are counted.
pub const DIFF_LINES_MAX: usize = 400;

/// `read_file`: a file of the project's folder, its text a page at a time, or a folder's entries.
/// Class (a): it reads only inside the project, and nothing leaves this computer.
pub fn read_file_tool() -> ToolSpec {
    ToolSpec {
        name: READ_FILE.into(),
        schema: json!({
            "type": "object",
            "description": "Read a file in the project's folder: its text 20 lines a page, each line \
                            after its number, or the whole file at once with whole. Give a folder's \
                            path, or \".\", to list what it holds. What it shows cannot be cited: to \
                            cite a document, read it with read_document.",
            "properties": {
                "path": {
                    "type": "string", "minLength": 1, "maxLength": FILE_PATH_MAX,
                    "description": "The file's path inside the project's folder, such as \
                                    notes/plan.md. Never an absolute path, and never one with \"..\"."
                },
                "page": {
                    "type": "integer", "minimum": 1, "maximum": 100_000,
                    "description": "Which page, from 1 (the first, if not given)."
                },
                "whole": {
                    "type": "boolean",
                    "description": "True for the whole file's text in one reply, exactly as it is, \
                                    with no line numbers. Read a file whole before you change it: \
                                    write_file takes the file's whole new text."
                }
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        class: ApprovalClass::A,
        outward: false,
    }
}

/// `write_file`: create or change a file of the project's folder, or delete one. Class (b); a call
/// that overwrites or deletes a file of the person's is asked as class (c).
pub fn write_file_tool() -> ToolSpec {
    ToolSpec {
        name: WRITE_FILE.into(),
        schema: json!({
            "type": "object",
            "description": "Create or change a text file in the project's folder, or delete one, \
                            only when the person asked for a file to be made or changed: an \
                            answer, a draft, notes or a summary are your result, never a file \
                            nobody asked for, and never written over a document you were given to \
                            read. A file the person's request names is made or changed without \
                            asking: write it directly. For any other file, state the files you \
                            will create or change with state_changes first: the person allows \
                            that list once. A write off the list is asked on its own, and \
                            deleting a file is always asked in a dialog. A file you created \
                            yourself is changed without asking. Give the file's whole new text as \
                            content, or delete as true, never both. For a small change to a file \
                            that is there, such as a row added or a sentence corrected, use \
                            change_file instead: it leaves the rest of the file untouched.",
            "properties": {
                "path": {
                    "type": "string", "minLength": 1, "maxLength": FILE_PATH_MAX,
                    "description": "The file's path inside the project's folder, such as \
                                    notes/plan.md. Never an absolute path, and never one with \"..\"."
                },
                "content": {
                    "type": "string", "maxLength": FILE_CONTENT_MAX,
                    "description": "The file's whole text after the write."
                },
                "delete": {
                    "type": "boolean",
                    "description": "True to delete the file."
                }
            },
            "required": ["path"],
            "additionalProperties": false
        }),
        class: ApprovalClass::B,
        outward: false,
    }
}

/// `change_file`: a small change to a text file that is there, made by finding a piece of its text
/// and putting other text in its place (S346). Class (b), asked and covered exactly as a `write_file`
/// that changes the file is: on the list the person allowed, or on its own.
pub fn change_file_tool() -> ToolSpec {
    ToolSpec {
        name: CHANGE_FILE.into(),
        schema: json!({
            "type": "object",
            "description": "Change a text file that is there by finding a piece of its text and \
                            putting other text in its place: for a small change, such as a row \
                            added to a table, an entry put in its place in a list, or a sentence \
                            corrected. The rest of the file is untouched. Give in find the words \
                            exactly as the file holds them, enough of them to be found once; give \
                            in replace what takes their place. To add a line, find the line before \
                            or after it and give both lines in replace. A file the person's request \
                            names is changed without asking: change it directly. State any other \
                            file with state_changes first, as for write_file. Only when the person \
                            asked for the file to be changed.",
            "properties": {
                "path": {
                    "type": "string", "minLength": 1, "maxLength": FILE_PATH_MAX,
                    "description": "The file's path inside the project's folder, such as \
                                    notes/plan.md. Never an absolute path, and never one with \"..\"."
                },
                "find": {
                    "type": "string", "minLength": 1, "maxLength": FILE_CONTENT_MAX,
                    "description": "The text to find, as the file holds it: found once, or nothing is changed."
                },
                "replace": {
                    "type": "string", "maxLength": FILE_CONTENT_MAX,
                    "description": "The text that takes its place; empty to take the found text out."
                }
            },
            "required": ["path", "find", "replace"],
            "additionalProperties": false
        }),
        class: ApprovalClass::B,
        outward: false,
    }
}

/// Whether `tool` writes a file of the project's folder: the whole-file write or the change by finding
/// and replacing.
pub fn writes_a_file(tool: &str) -> bool {
    tool == WRITE_FILE || tool == CHANGE_FILE
}

/// What a call to either tool that writes a file would do ([`plan_write`], [`plan_change`]).
pub fn plan_file_write(root: &Path, call: &ToolCall) -> Result<PlannedWrite, ToolError> {
    match call.name == CHANGE_FILE {
        true => plan_change(root, call),
        false => plan_write(root, call),
    }
}

/// Where `find` is in `text`, as byte spans, each found once and none overlapping: as it is written;
/// and, when it is not there so, with every run of spaces, tabs and line ends in either read as one
/// (`assumption`), since a model seldom gives a file's line breaks and spacing back exactly. The second
/// is told by `true`.
fn found(text: &str, find: &str) -> (Vec<(usize, usize)>, bool) {
    let exact: Vec<(usize, usize)> = text
        .match_indices(find)
        .map(|(at, m)| (at, at + m.len()))
        .collect();
    if !exact.is_empty() {
        return (exact, false);
    }
    let words: Vec<&str> = find.split_whitespace().collect();
    let Some(first) = words.first() else {
        return (Vec::new(), false);
    };
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(first).map(|i| from + i) {
        let mut end = at + first.len();
        // Read loosely, the words still start where a word starts: "in" is not found in "within".
        let starts_a_word = !first.starts_with(char::is_alphanumeric)
            || text[..at]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
        let whole = starts_a_word
            && words[1..].iter().all(|word| {
                let rest = &text[end..];
                let gap = rest.len() - rest.trim_start().len();
                let fits = gap > 0 && rest[gap..].starts_with(word);
                if fits {
                    end += gap + word.len();
                }
                fits
            });
        match whole {
            true => {
                spans.push((at, end));
                from = end;
            }
            false => from = at + first.chars().next().map_or(1, char::len_utf8),
        }
    }
    (spans, true)
}

/// What `call`, a `change_file`, would do in the project's folder `root`: the file with the one place
/// its `find` is in replaced. Refused, in words the model can act on, when the file is not there, is
/// not text or is too large to keep, and when the text is not found or is found more than once.
pub fn plan_change(root: &Path, call: &ToolCall) -> Result<PlannedWrite, ToolError> {
    checked(call, change_file_tool())?;
    let tool = call.name.as_str();
    let at = confined(root, path_of(call)?, tool)?;
    if at.shown.is_empty() {
        return Err(bad(tool, "path must name a file, not the project's folder"));
    }
    if let Some(what) = not_text(&at.shown) {
        return Err(bad(tool, no_text_into(&at.shown, what)));
    }
    let find = call.args["find"].as_str().unwrap_or_default();
    let replace = call.args["replace"].as_str().unwrap_or_default();
    if find.trim().is_empty() {
        return Err(bad(tool, "find must hold the words to look for"));
    }
    let meta = match std::fs::metadata(&at.file) {
        Ok(meta) if meta.is_dir() => {
            return Err(bad(tool, format!("{} is a folder, not a file", at.shown)));
        }
        Ok(meta) if meta.len() > FILE_BYTES_MAX => {
            return Err(bad(
                tool,
                format!(
                    "{} is too large to change here ({} bytes): what it holds could not be kept to undo the change",
                    at.shown,
                    meta.len()
                ),
            ));
        }
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(bad(
                tool,
                format!(
                    "there is no file at {} to change: write_file makes a new one",
                    at.shown
                ),
            ));
        }
        Err(e) => return Err(not_read(tool, &at.shown, &e)),
    };
    let before = std::fs::read(&at.file).map_err(|e| not_read(tool, &at.shown, &e))?;
    let Ok(text) = std::str::from_utf8(&before) else {
        return Err(bad(tool, no_text_into(&at.shown, "not text")));
    };
    let (spans, loosely) = found(text, find);
    let (start, end) = match spans.as_slice() {
        [one] => *one,
        [] => {
            return Err(bad(
                tool,
                format!(
                    "the text to find is not in {} as you gave it, so nothing was changed. Read the file again with read_file and give its words exactly",
                    at.shown
                ),
            ));
        }
        many => {
            return Err(bad(
                tool,
                format!(
                    "the text to find is in {} {} times, so nothing was changed. Give more of the words around the place, enough to be found once",
                    at.shown,
                    many.len()
                ),
            ));
        }
    };
    // Found with its spacing read loosely, the words alone were matched: what takes their place is
    // given without the spacing around it, so the file's own stays.
    let put = match loosely {
        true => replace.trim(),
        false => replace,
    };
    let after = format!("{}{put}{}", &text[..start], &text[end..]);
    Ok(PlannedWrite {
        shown: at.shown,
        file: at.file,
        mode: file_mode(&meta),
        before: Some(before),
        after: Some(after.into_bytes()),
    })
}

/// `state_changes`: the list of files a task will create or change, stated before it changes them
/// (S190, ADR 0108). Class (b): the person is asked once, on one card that lists them, and the yes
/// covers exactly that list for the task. Stating it writes nothing.
pub fn state_changes_tool() -> ToolSpec {
    ToolSpec {
        name: STATE_CHANGES.into(),
        schema: json!({
            "type": "object",
            "description": "Before you create or change files the person's request does not \
                            name, state every one you will create or change, once, in one call. \
                            The person is asked once for the whole list; each write on it then \
                            needs no further ask, and a write off it is asked on its own. A file \
                            the person's request names needs no list: write or change it \
                            directly. A deletion cannot be listed: it is always asked on its own. \
                            Changing a file you created yourself needs no list.",
            "properties": {
                "changes": {
                    "type": "array", "minItems": 1, "maxItems": STATED_CHANGES_MAX,
                    "description": "Each file and what will be done to it.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "path": {
                                "type": "string", "minLength": 1, "maxLength": FILE_PATH_MAX,
                                "description": "The file's path inside the project's folder, such as                                                 notes/plan.md. Never an absolute path, and never one                                                 with \"..\"."
                            },
                            "does": {
                                "type": "string", "enum": ["create", "change"],
                                "description": "create for a file that is not there yet; change for                                                 one that is, whose text the write replaces."
                            }
                        },
                        "required": ["path", "does"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["changes"],
            "additionalProperties": false
        }),
        class: ApprovalClass::B,
        outward: false,
    }
}

/// The file tools: `read_file`, `write_file`, and `state_changes`, the list a task's writes are
/// allowed on at once.
pub fn file_tools() -> Vec<ToolSpec> {
    vec![
        read_file_tool(),
        write_file_tool(),
        change_file_tool(),
        state_changes_tool(),
    ]
}

/// What a stated change does to its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Does {
    /// A file that is not there is made.
    Create,
    /// A file that is there has its text replaced.
    Change,
}

impl Does {
    /// The word a list is stated in.
    pub fn key(self) -> &'static str {
        match self {
            Does::Create => "create",
            Does::Change => "change",
        }
    }

    /// What was done, in a word, as a card and a step say it.
    pub fn done(self) -> &'static str {
        match self {
            Does::Create => "created",
            Does::Change => "changed",
        }
    }
}

/// One change on a task's list: the file, as the person reads its path, and what is done to it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StatedChange {
    pub shown: String,
    pub does: Does,
}

/// What the model is told once the person allowed its list (S190): each change, and that each now
/// runs with no further ask.
pub fn stated_result(changes: &[StatedChange]) -> ToolResult {
    let listed: Vec<String> = changes
        .iter()
        .map(|c| format!("{} {}", c.does.key(), c.shown))
        .collect();
    said(format!(
        "The person allowed this list: {}. Make each now, with change_file for a small change or write_file for a whole text: it needs no further ask. \
         A write that is not on the list, or does something else to its file, is asked on its own.",
        listed.join("; ")
    ))
}

/// The changes a `state_changes` call states, each path inside the project's folder and named once.
/// A path that leaves the folder, the folder itself and a file named twice are the model's to correct.
pub fn stated_changes(root: &Path, call: &ToolCall) -> Result<Vec<StatedChange>, ToolError> {
    checked(call, state_changes_tool())?;
    let tool = call.name.as_str();
    let mut out: Vec<StatedChange> = Vec::new();
    for change in call.args["changes"].as_array().into_iter().flatten() {
        let path = match change["path"].as_str().map(str::trim) {
            Some(path) if !path.is_empty() => path,
            _ => return Err(bad(tool, "path must not be empty")),
        };
        let at = confined(root, path, tool)?;
        if at.shown.is_empty() {
            return Err(bad(tool, "path must name a file, not the project's folder"));
        }
        let does = match change["does"].as_str() {
            Some("create") => Does::Create,
            Some("change") => Does::Change,
            _ => {
                return Err(bad(
                    tool,
                    "does must be create or change: a deletion is never listed, it is asked on its own",
                ));
            }
        };
        if out.iter().any(|c| c.shown == at.shown) {
            return Err(bad(tool, format!("{} is listed twice", at.shown)));
        }
        // A file that is not text is never on a list: write_file would write text over it (S343).
        if let Some(what) = not_text(&at.shown) {
            return Err(bad(tool, no_text_into(&at.shown, what)));
        }
        out.push(StatedChange {
            shown: at.shown,
            does,
        });
    }
    Ok(out)
}

/// A path inside the project's folder: as the person reads it, and the file it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confined {
    /// The path within the folder, its parts joined by `/`; empty for the folder itself.
    pub shown: String,
    /// The file or folder it names, links resolved as far as it exists.
    pub file: PathBuf,
}

/// The words in every refusal to write text into a file that is not text: a refusal of the change, where
/// any other call the file tools cannot take is the model's to correct.
pub const NOT_A_TEXT_FILE: &str = "not a text file";

/// Why a `write_file` call that gives neither a text nor a deletion is not taken: the model's to
/// correct, never a refusal of the change.
pub const NEITHER_TEXT_NOR_DELETION: &str =
    "give the file's whole text as content, or delete as true";

/// What a file is when its name says it is not text: a document, a workbook, a deck, a PDF, a
/// picture or an archive. `write_file` writes text, and a text written into one of these leaves a
/// file that no longer opens (S343).
fn not_text(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (_, ext) = name.rsplit_once('.')?;
    Some(match ext.to_ascii_lowercase().as_str() {
        "docx" | "docm" | "dotx" | "dotm" | "doc" | "rtf" | "odt" | "pages" => "a Word document",
        "xlsx" | "xlsm" | "xltx" | "xls" | "ods" | "numbers" => "a workbook",
        "pptx" | "pptm" | "potx" | "ppt" | "odp" | "key" => "a presentation",
        "pdf" => "a PDF",
        "png" | "jpg" | "jpeg" | "gif" | "tif" | "tiff" | "heic" | "webp" | "bmp" => "a picture",
        "zip" | "gz" | "tar" | "7z" => "an archive",
        _ => return None,
    })
}

/// Why a text is not written into a file that is not text, and what to do instead.
fn no_text_into(shown: &str, what: &str) -> String {
    format!(
        "{shown} is {what}, {NOT_A_TEXT_FILE}: text written into it would leave a file that no longer opens. Give the new text as your reply instead; it is put into the open document for the person to accept"
    )
}

fn bad(tool: &str, why: impl Into<String>) -> ToolError {
    ToolError::BadArguments {
        name: tool.to_string(),
        why: why.into(),
    }
}

fn failed(tool: &str, problem: &'static str, message: String, next: &str) -> ToolError {
    ToolError::Failed {
        name: tool.to_string(),
        entry: Entry::new(problem, message, next),
    }
}

/// The file `given` names inside `root`, for `tool`: refused when it is absolute, climbs with `..`, or
/// is led out of the folder by a link at any part. Nothing outside `root` is read to decide it beyond
/// where a link points.
pub fn confined(root: &Path, given: &str, tool: &str) -> Result<Confined, ToolError> {
    let given = given.trim();
    if given.starts_with('~') {
        return Err(bad(
            tool,
            "path must be inside the project's folder, not a home folder's",
        ));
    }
    let mut parts: Vec<&std::ffi::OsStr> = Vec::new();
    for part in Path::new(given).components() {
        match part {
            Component::Normal(name) => parts.push(name),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(bad(
                    tool,
                    "path must stay inside the project's folder: \"..\" is not allowed",
                ));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(bad(
                    tool,
                    "path must be inside the project's folder, not an absolute path",
                ));
            }
        }
    }
    let home = root.canonicalize().map_err(|e| {
        failed(
            tool,
            "tools/no-project-folder",
            format!("The project's folder could not be opened ({e})."),
            "Check the project's Working Folder is still there, then try again.",
        )
    })?;
    let mut at = home.clone();
    let mut rest = parts.iter();
    for part in rest.by_ref() {
        at.push(part);
        match std::fs::symlink_metadata(&at) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let leads_out = || bad(tool, "path follows a link out of the project's folder");
                let real = at.canonicalize().map_err(|_| leads_out())?;
                if !real.starts_with(&home) {
                    return Err(leads_out());
                }
                at = real;
            }
            Ok(_) => {}
            // Nothing is there yet: what follows is new, and a new name is no link.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => {
                return Err(failed(
                    tool,
                    "tools/file-not-read",
                    format!("{given} could not be looked at ({e})."),
                    "Check the file can be read, then try again.",
                ));
            }
        }
    }
    for part in rest {
        at.push(part);
    }
    let shown = parts
        .iter()
        .map(|p| p.to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    Ok(Confined { shown, file: at })
}

/// Free text with its braces doubled, so the core reads them as literal braces.
fn escaped(s: &str) -> String {
    s.replace('{', "{{").replace('}', "}}")
}

fn said(text: String) -> ToolResult {
    ToolResult {
        text: escaped(&text),
        shown: Vec::new(),
        meter: Meter::default(),
    }
}

fn page_of(call: &ToolCall) -> usize {
    call.args["page"]
        .as_u64()
        .and_then(|p| usize::try_from(p).ok())
        .unwrap_or(1)
        .max(1)
}

fn path_of(call: &ToolCall) -> Result<&str, ToolError> {
    match call.args["path"].as_str().map(str::trim) {
        Some(path) if !path.is_empty() => Ok(path),
        _ => Err(bad(&call.name, "path must not be empty")),
    }
}

/// Checks `call` against its own tool's schema, as the run's set would.
fn checked(call: &ToolCall, spec: ToolSpec) -> Result<(), ToolError> {
    ToolSet::new(vec![spec]).check(call).map(|_| ())
}

/// One page of `lines`, under `header` and over a footer naming the next page.
fn paged(what: &str, lines: &[String], page: usize, noun: &str) -> ToolResult {
    let pages = lines.len().div_ceil(PAGE_LINES).max(1);
    if page > pages {
        return said(format!(
            "{what} has {pages} page{} here; page {page} is past its end.",
            if pages == 1 { "" } else { "s" }
        ));
    }
    let first = (page - 1) * PAGE_LINES;
    let last = (first + PAGE_LINES).min(lines.len());
    let mut text = format!("{what}, {noun} {}–{last} of {}:", first + 1, lines.len());
    for line in &lines[first..last] {
        text.push('\n');
        text.push_str(line);
    }
    if page < pages {
        text.push_str(&format!(
            "\nPage {page} of {pages}; ask for page {} for more.",
            page + 1
        ));
    }
    said(text)
}

/// `read_file` over the project's folder `root`: a file's text, the page asked for, each line after
/// its number, or the whole of it as it is when asked for whole (S338); a folder's entries; or, in words, why there is nothing to show (no such file, not
/// text, too large). It shows no handle: what it reads is not evidence an answer can cite.
pub fn read_file(root: &Path, call: &ToolCall) -> Result<ToolResult, ToolError> {
    checked(call, read_file_tool())?;
    let at = confined(root, path_of(call)?, &call.name)?;
    let name = if at.shown.is_empty() {
        "the project's folder".to_string()
    } else {
        at.shown.clone()
    };
    let meta = match std::fs::metadata(&at.file) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(said(format!(
                "No file at {name:?} in the project's folder; give a folder's path, or \".\", to list what it holds."
            )));
        }
        Err(e) => return Err(not_read(&call.name, &name, &e)),
    };
    if meta.is_dir() {
        let mut entries: Vec<String> = std::fs::read_dir(&at.file)
            .map_err(|e| not_read(&call.name, &name, &e))?
            .filter_map(|entry| entry.ok())
            .map(|entry| {
                let folder = entry.file_type().is_ok_and(|t| t.is_dir());
                let mut line = entry.file_name().to_string_lossy().into_owned();
                if folder {
                    line.push('/');
                }
                line
            })
            .collect();
        entries.sort();
        if entries.is_empty() {
            return Ok(said(format!("{name} is an empty folder.")));
        }
        return Ok(paged(
            &format!("{name} (a folder)"),
            &entries,
            page_of(call),
            "entries",
        ));
    }
    if meta.len() > FILE_BYTES_MAX {
        return Ok(said(format!(
            "{name} is too large to read here ({} bytes).",
            meta.len()
        )));
    }
    let bytes = std::fs::read(&at.file).map_err(|e| not_read(&call.name, &name, &e))?;
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(said(format!(
            "{name} is not text ({} bytes), so it cannot be shown here; a document is read with read_document.",
            meta.len()
        )));
    };
    if text.lines().next().is_none() {
        return Ok(said(format!("{name} is empty.")));
    }
    // The whole file as it is (S338): what a change to it must start from, since a write gives the
    // file's whole new text. One too long for that is said so, and read a page at a time.
    if call.args["whole"].as_bool() == Some(true) {
        let chars = text.chars().count();
        return Ok(said(if chars > WHOLE_FILE_CHARS {
            format!(
                "{name} is {chars} characters, more than the {WHOLE_FILE_CHARS} shown whole; read it a page at a time."
            )
        } else {
            format!(
                "{name}, the whole file, {} lines, between the two marks:\n<<<\n{text}\n>>>",
                text.lines().count()
            )
        }));
    }
    let lines: Vec<String> = text
        .lines()
        .enumerate()
        .map(|(i, line)| format!("{}: {line}", i + 1))
        .collect();
    Ok(paged(&name, &lines, page_of(call), "lines"))
}

fn not_read(tool: &str, name: &str, e: &std::io::Error) -> ToolError {
    failed(
        tool,
        "tools/file-not-read",
        format!("{name} could not be read ({e})."),
        "Check the file can be read, then try again.",
    )
}

/// What a `write_file` call would do, read from the folder before anything is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedWrite {
    /// The path within the project's folder, as the person reads it.
    pub shown: String,
    /// The file itself.
    pub file: PathBuf,
    /// The file's bytes now; none when no file is there.
    pub before: Option<Vec<u8>>,
    /// The file's bytes after the write; none when it deletes the file.
    pub after: Option<Vec<u8>>,
    /// The permissions of the file as it is now ([`file_mode`]), which a write over it keeps and
    /// undoing the write puts back; none when no file is there.
    pub mode: Option<u32>,
}

/// A file's permissions, as Unix keeps them (who may read, write and run it); none where the system
/// keeps none of that kind.
pub fn file_mode(meta: &std::fs::Metadata) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode() & 0o7777)
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

/// How many names beside a file are tried for the copy written there before giving up.
const BESIDE_TRIES: u32 = 100;

/// A new, empty file beside `file` for its next bytes: `<file>.<marker>`, or `<file>.<n>.<marker>`
/// when that name is taken. It is only ever made new: a file already at the name is left as it is,
/// and a link there is not followed.
fn new_beside(file: &Path, marker: &str) -> std::io::Result<(PathBuf, std::fs::File)> {
    for n in 0..BESIDE_TRIES {
        let mut name = file.as_os_str().to_owned();
        if n > 0 {
            name.push(format!(".{n}"));
        }
        name.push(format!(".{marker}"));
        let beside = PathBuf::from(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&beside)
        {
            Ok(made) => return Ok((beside, made)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free name beside the file to write it under",
    ))
}

/// Puts `bytes` at `file`, with the permissions `mode` when given ([`file_mode`]): the folders it
/// needs are made, the bytes are written to a new file beside it (named with `marker`) and moved
/// into place, so a write that fails leaves the file as it was. The file beside it is one this call
/// made: nothing already in the folder is written over on the way, and no link is followed.
pub fn put_file(file: &Path, bytes: &[u8], mode: Option<u32>, marker: &str) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let (beside, mut made) = new_beside(file, marker)?;
    let put = (|| {
        made.write_all(bytes)?;
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            made.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        drop(made);
        std::fs::rename(&beside, file)
    })();
    if put.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    put
}

/// A file's content hash: SHA-256, as hex.
pub fn content_hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// What `call`, a `write_file`, would do in the project's folder `root`: refused, in words the model
/// can act on, when its path is not inside the folder, it gives neither or both of `content` and
/// `delete`, it names a folder, it deletes nothing, or the file it would replace is too large to keep.
pub fn plan_write(root: &Path, call: &ToolCall) -> Result<PlannedWrite, ToolError> {
    checked(call, write_file_tool())?;
    let tool = call.name.as_str();
    let at = confined(root, path_of(call)?, tool)?;
    if at.shown.is_empty() {
        return Err(bad(tool, "path must name a file, not the project's folder"));
    }
    let content = call.args["content"].as_str();
    let delete = call.args["delete"].as_bool().unwrap_or(false);
    let after = match (content, delete) {
        (Some(_), true) => return Err(bad(tool, "give content or delete, not both")),
        (None, false) => return Err(bad(tool, NEITHER_TEXT_NOR_DELETION)),
        (Some(text), false) => Some(text.as_bytes().to_vec()),
        (None, true) => None,
    };
    let mut mode = None;
    let before = match std::fs::metadata(&at.file) {
        Ok(meta) if meta.is_dir() => {
            return Err(bad(tool, format!("{} is a folder, not a file", at.shown)));
        }
        Ok(meta) if meta.len() > FILE_BYTES_MAX => {
            return Err(bad(
                tool,
                format!(
                    "{} is too large to change here ({} bytes): what it holds could not be kept to undo the change",
                    at.shown,
                    meta.len()
                ),
            ));
        }
        Ok(meta) => {
            mode = file_mode(&meta);
            Some(std::fs::read(&at.file).map_err(|e| not_read(tool, &at.shown, &e))?)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(not_read(tool, &at.shown, &e)),
    };
    if before.is_none() && after.is_none() {
        return Err(bad(
            tool,
            format!("there is no file at {} to delete", at.shown),
        ));
    }
    // A text is never written into a file that is not text, by its name or by what it holds (S343):
    // a Word document so written no longer opens. Deleting one is still asked, as any deletion is.
    if after.is_some() {
        if let Some(what) = not_text(&at.shown) {
            return Err(bad(tool, no_text_into(&at.shown, what)));
        }
        if before
            .as_deref()
            .is_some_and(|held| std::str::from_utf8(held).is_err())
        {
            return Err(bad(tool, no_text_into(&at.shown, "not text")));
        }
    }
    Ok(PlannedWrite {
        shown: at.shown,
        file: at.file,
        before,
        after,
        mode,
    })
}

impl PlannedWrite {
    /// The class the call is asked as. `own` says the file as it is now is the agent's own: one the
    /// agent created, holding exactly what the agent's writes since left, with no hand of the
    /// person's in it. Class (b), `write_file`'s own, to create a file or change one of the agent's
    /// own; raised to class (c) to overwrite any other file that is there, which is the person's, and
    /// stays theirs after a write of the agent's they allowed, and to delete any file that is there,
    /// the agent's own among them (S190). Never lower than the tool's class.
    pub fn class(&self, own: bool) -> ApprovalClass {
        let raised = if self.deletes() || (self.before.is_some() && !own) {
            ApprovalClass::C
        } else {
            ApprovalClass::B
        };
        write_file_tool().class.at_least(raised)
    }

    /// The call as a task's list states it (S190): creating a file that is not there, or changing
    /// one that is; none for a deletion, which no list covers.
    pub fn stated(&self) -> Option<StatedChange> {
        let does = match (&self.before, &self.after) {
            (None, Some(_)) => Does::Create,
            (Some(_), Some(_)) => Does::Change,
            (_, None) => return None,
        };
        Some(StatedChange {
            shown: self.shown.clone(),
            does,
        })
    }

    /// Whether the call deletes a file that is there: asked in the native dialog every time, whoever
    /// made the file (S190, ADR 0108).
    pub fn deletes(&self) -> bool {
        self.before.is_some() && self.after.is_none()
    }

    /// Whether the call changes a file that is the agent's own, `own` as [`PlannedWrite::class`] takes
    /// it: with someone present it needs no ask (S190). It is still kept with what it replaced.
    pub fn changes_own(&self, own: bool) -> bool {
        own && self.before.is_some() && self.after.is_some()
    }

    /// The hash of the file as it is now; none when no file is there.
    pub fn before_hash(&self) -> Option<String> {
        self.before.as_deref().map(content_hash)
    }

    /// The hash of the file after the write; none when it deletes the file.
    pub fn after_hash(&self) -> Option<String> {
        self.after.as_deref().map(content_hash)
    }

    /// Whether the write changes anything: false when the file already holds exactly this text.
    pub fn changes(&self) -> bool {
        self.before != self.after
    }

    /// What the call does to a file that is there, in a word: "overwrites" or "deletes".
    pub fn does(&self) -> &'static str {
        match self.after {
            Some(_) => "overwrites",
            None => "deletes",
        }
    }

    /// The change as a unified line diff, at most [`DIFF_LINES_MAX`] lines of it. A file that is not
    /// text is said to have changed, with its sizes.
    pub fn diff(&self) -> String {
        let text = |bytes: &Option<Vec<u8>>| match bytes {
            Some(b) => std::str::from_utf8(b).ok().map(str::to_string),
            None => Some(String::new()),
        };
        let size = |bytes: &Option<Vec<u8>>| bytes.as_ref().map_or(0, Vec::len);
        match (text(&self.before), text(&self.after)) {
            (Some(before), Some(after)) => {
                let from = self.before.as_ref().map(|_| self.shown.as_str());
                let to = self.after.as_ref().map(|_| self.shown.as_str());
                unified_diff(from, to, &before, &after, DIFF_LINES_MAX)
            }
            _ => format!(
                "{} is not text: {} bytes before, {} after.\n",
                self.shown,
                size(&self.before),
                size(&self.after)
            ),
        }
    }

    /// Makes the write: the file's folders are made as needed, its text is written beside it and
    /// moved into place ([`put_file`]), so a write that fails leaves the file as it was, and a file
    /// written over keeps its permissions; a delete removes it.
    pub fn apply(&self) -> Result<(), ToolError> {
        let not_written = |e: std::io::Error| {
            failed(
                WRITE_FILE,
                "tools/file-not-written",
                format!(
                    "{} could not be written ({e}), so it is as it was.",
                    self.shown
                ),
                "Check the project's folder can be written, then try again.",
            )
        };
        let Some(after) = &self.after else {
            return std::fs::remove_file(&self.file).map_err(not_written);
        };
        put_file(&self.file, after, self.mode, "writing").map_err(not_written)
    }

    /// What the model is told once the write is made.
    pub fn output(&self) -> ToolResult {
        let lines = |bytes: &Option<Vec<u8>>| {
            bytes
                .as_deref()
                .map_or(0, |b| String::from_utf8_lossy(b).lines().count())
        };
        let n = |count: usize| match count {
            1 => "1 line".to_string(),
            n => format!("{n} lines"),
        };
        said(match (&self.before, &self.after) {
            _ if !self.changes() => format!(
                "{} already holds exactly that text; nothing was written.",
                self.shown
            ),
            (None, _) => format!("Created {} ({}).", self.shown, n(lines(&self.after))),
            (Some(_), None) => format!("Deleted {}.", self.shown),
            (Some(_), Some(_)) => format!(
                "Changed {} ({} before, {} now).",
                self.shown,
                n(lines(&self.before)),
                n(lines(&self.after))
            ),
        })
    }
}

/// One line of a diff: kept, removed or added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Keep,
    Remove,
    Add,
}

/// The most cells the line comparison's table may hold; past it, the lines between what the two
/// texts share at their start and end are shown as all removed, then all added.
const DIFF_CELLS_MAX: usize = 4_000_000;

/// The lines around a change a diff shows.
const CONTEXT: usize = 3;

/// The lines of the two texts, each kept, removed or added: what the texts share at their start and
/// end is kept, and between them the longest run of lines they share in order.
fn line_ops<'t>(before: &[&'t str], after: &[&'t str]) -> Vec<(Op, &'t str)> {
    let mut head = 0;
    while head < before.len() && head < after.len() && before[head] == after[head] {
        head += 1;
    }
    let mut tail = 0;
    while tail < before.len() - head
        && tail < after.len() - head
        && before[before.len() - 1 - tail] == after[after.len() - 1 - tail]
    {
        tail += 1;
    }
    let a = &before[head..before.len() - tail];
    let b = &after[head..after.len() - tail];
    let mut ops: Vec<(Op, &str)> = before[..head].iter().map(|l| (Op::Keep, *l)).collect();
    if a.len().saturating_mul(b.len()) > DIFF_CELLS_MAX {
        ops.extend(a.iter().map(|l| (Op::Remove, *l)));
        ops.extend(b.iter().map(|l| (Op::Add, *l)));
    } else {
        // shared[i][j]: the longest run of lines a[i..] and b[j..] share in order.
        let width = b.len() + 1;
        let mut shared = vec![0u32; (a.len() + 1) * width];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                shared[i * width + j] = if a[i] == b[j] {
                    shared[(i + 1) * width + j + 1] + 1
                } else {
                    shared[(i + 1) * width + j].max(shared[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                ops.push((Op::Keep, a[i]));
                i += 1;
                j += 1;
            } else if shared[(i + 1) * width + j] >= shared[i * width + j + 1] {
                ops.push((Op::Remove, a[i]));
                i += 1;
            } else {
                ops.push((Op::Add, b[j]));
                j += 1;
            }
        }
        ops.extend(a[i..].iter().map(|l| (Op::Remove, *l)));
        ops.extend(b[j..].iter().map(|l| (Op::Add, *l)));
    }
    ops.extend(before[before.len() - tail..].iter().map(|l| (Op::Keep, *l)));
    ops
}

/// A unified line diff of `before` and `after`, three lines around each change, as `diff -u` writes
/// it: `from` and `to` name the file on each side, none for a side with no file (`/dev/null`). At most
/// `max_lines` lines of it are given, the rest counted in a last line. Two equal texts give nothing.
pub fn unified_diff(
    from: Option<&str>,
    to: Option<&str>,
    before: &str,
    after: &str,
    max_lines: usize,
) -> String {
    let a: Vec<&str> = before.split_inclusive('\n').collect();
    let b: Vec<&str> = after.split_inclusive('\n').collect();
    let ops = line_ops(&a, &b);
    if ops.iter().all(|(op, _)| *op == Op::Keep) && from.is_some() == to.is_some() {
        return String::new();
    }
    let side = |name: Option<&str>, mark: char| match name {
        Some(name) => format!("{mark}/{name}"),
        None => "/dev/null".to_string(),
    };
    let mut out = vec![
        format!("--- {}", side(from, 'a')),
        format!("+++ {}", side(to, 'b')),
    ];
    // The line each op stands at on each side, counted from 1.
    let mut at = Vec::with_capacity(ops.len());
    let (mut la, mut lb) = (1usize, 1usize);
    for (op, _) in &ops {
        at.push((la, lb));
        match op {
            Op::Keep => {
                la += 1;
                lb += 1;
            }
            Op::Remove => la += 1,
            Op::Add => lb += 1,
        }
    }
    let changed: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, (op, _))| *op != Op::Keep)
        .map(|(i, _)| i)
        .collect();
    let mut k = 0;
    while k < changed.len() {
        let start = changed[k].saturating_sub(CONTEXT);
        let mut end = changed[k];
        // Changes whose surroundings touch share a hunk.
        while k + 1 < changed.len() && changed[k + 1] <= end + 2 * CONTEXT + 1 {
            k += 1;
            end = changed[k];
        }
        k += 1;
        let end = (end + CONTEXT + 1).min(ops.len());
        let hunk = &ops[start..end];
        let count = |skip: Op| hunk.iter().filter(|(op, _)| *op != skip).count();
        // The hunk's lines on each side: all but those added, and all but those removed.
        let (len_a, len_b) = (count(Op::Add), count(Op::Remove));
        let (mut first_a, mut first_b) = at[start];
        // A side with no lines in the hunk is named by the line before it, as `diff -u` does.
        if len_a == 0 {
            first_a -= 1;
        }
        if len_b == 0 {
            first_b -= 1;
        }
        out.push(format!("@@ -{first_a},{len_a} +{first_b},{len_b} @@"));
        for (op, line) in hunk {
            let mark = match op {
                Op::Keep => ' ',
                Op::Remove => '-',
                Op::Add => '+',
            };
            match line.strip_suffix('\n') {
                Some(text) => out.push(format!("{mark}{text}")),
                None => {
                    out.push(format!("{mark}{line}"));
                    out.push("\\ No newline at end of file".to_string());
                }
            }
        }
    }
    if out.len() > max_lines {
        let more = out.len() - max_lines;
        out.truncate(max_lines);
        out.push(format!(
            "… and {more} more line{} of this diff.",
            if more == 1 { "" } else { "s" }
        ));
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests;
