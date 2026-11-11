//! The command tool (Product/Tools/Built-in-Tools.md, "Files, the shell and code"; S071):
//! `run_command` runs one program with its arguments in the project's folder and returns what it wrote
//! and how it ended. The command is a list of words, the program first, never a line for a shell to
//! read: nothing in it is expanded, joined or redirected.
//!
//! This crate starts no process. It says what a call is ([`plan_command`]): the program it names, found
//! among the system's own tools, in `/usr/local/bin` or inside the project's folder; whether it is a
//! command known only to read ([`read_only_commands`]), which runs without asking, as class (a), where
//! every other call asks, as class (b), the tool's own; whether the rules read it as one that could
//! destroy or send data ([`destructive`], S072), which is asked as class (c); and whether its
//! approval lets it write the project's folder. Whoever runs it does so in the sandbox, a command known only to read under the
//! policy that writes nothing, and hands back what it left ([`CommandRan`]) to be laid out for the
//! model ([`PlannedCommand::output`]) and, when it did not end well, for the step
//! ([`PlannedCommand::note`]).

mod destructive;

pub use destructive::{
    DOUBT_LINE, Destructive, Harm, command_class, destructive, destructive_command,
    doubted_commands,
};

use crate::files::{confined, content_hash};
use crate::{ApprovalClass, ToolCall, ToolError, ToolResult, ToolSet, ToolSpec};
use cc_catalogue::Entry;
use cc_core::{HandleKind, KnownCommand, Meter, ReadOnlyCalls, Shown};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The command tool's name.
pub const RUN_COMMAND: &str = "run_command";

/// The most words a command has, the program among them.
pub const COMMAND_WORDS_MAX: usize = 64;

/// The longest word of a command, in characters.
pub const COMMAND_WORD_MAX: usize = 4000;

/// How many lines of what a command wrote are kept at each end; the lines between are counted.
pub const OUTPUT_LINES: usize = 200;

/// The most characters of one line that are kept; the rest of the line is counted.
pub const OUTPUT_LINE_MAX: usize = 2000;

/// How many of a command's last lines the step shows when it did not end well.
pub const TAIL_LINES: usize = 10;

/// How long a command is given, in seconds, before it is stopped.
pub const COMMAND_SECONDS: u64 = 300;

/// How long a command known only to read is given, in seconds: it runs unasked, so one that never
/// ends (`tail -f`) holds its run no longer than this.
pub const READ_ONLY_SECONDS: u64 = 60;

/// How much a command may write to its output and error output together, in bytes, before it is
/// stopped.
pub const COMMAND_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// Where a program named without a path is looked for, in this order: the system's own tools, then
/// `/usr/local/bin`, where an official package (Node.js) puts the tools the person installed. The
/// system's come first, so nothing there stands in for one of them. It is the path every sandboxed
/// child is given (cc-sandbox's `TOOL_FOLDERS`; a test in the app crate holds the two equal), so a
/// program found here finds the others it starts. A tool kept anywhere else (the home folder, as
/// `cargo` is, or a package manager's own folder) is not found, and the sandbox would not read it.
pub const PROGRAM_FOLDERS: &[&str] = &["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/usr/local/bin"];

/// Where the Command Line Tools keep the developer tools (`git`, `make`, `python3`) that the
/// system's stand-ins in `/usr/bin` start. A stand-in keeps a lookup of what it stands for in a
/// temporary folder, and a command known only to read is given nowhere to write: there it complains
/// on its error output, in the words of a refusal, of a command that then ends well. So a command
/// known only to read is looked for here first (`git status` runs the tool itself); every other
/// command runs the stand-in, which gives a compiler the settings it needs.
pub const DEVELOPER_TOOLS: &str = "/Library/Developer/CommandLineTools/usr/bin";

pub(crate) const COMMAND: &str = "command";
const WRITE_PROJECT: &str = "write_project";
pub(crate) const NETWORK: &str = "network";

/// `run_command`: one program run in the project's folder, inside the sandbox. Class (b); a command
/// known only to read runs without asking ([`read_only_commands`]).
pub fn run_command_tool() -> ToolSpec {
    ToolSpec {
        name: RUN_COMMAND.into(),
        schema: json!({
            "type": "object",
            "description": "Run one program in the project's folder and read what it wrote and its \
                            exit code. Give the command as a list of words, the program first, such \
                            as [\"git\", \"status\"]: no shell reads it, so pipes, redirects, \
                            wildcards and && do nothing. It runs in a sandbox: it reads the project's \
                            folder, reaches no network, and writes only a scratch folder unless \
                            write_project is true. ls, cat, head, tail, wc, grep, find and git \
                            status, diff, log and show run without asking; the person is asked \
                            before any other command.",
            "properties": {
                "command": {
                    "type": "array", "minItems": 1, "maxItems": COMMAND_WORDS_MAX,
                    "items": { "type": "string", "maxLength": COMMAND_WORD_MAX },
                    "description": "The program, by its name (a tool of the system's own, or one \
                                    installed in /usr/local/bin) or by its path inside the project's \
                                    folder, then each of its arguments as its own word."
                },
                "write_project": {
                    "type": "boolean",
                    "description": "True when the command must create or change files in the \
                                    project's folder; the person is asked to allow exactly that."
                },
                "network": {
                    "type": "boolean",
                    "description": "True when the command must reach the network. Not available \
                                    yet: such a call is not run."
                }
            },
            "required": ["command"],
            "additionalProperties": false
        }),
        class: ApprovalClass::B,
        outward: false,
    }
}

/// The command tool, as a run's set takes it.
pub fn command_tools() -> Vec<ToolSpec> {
    vec![run_command_tool()]
}

/// The commands known only to read, as the data a run's input carries (S071): each runs without
/// asking, as class (a), in the sandbox's read-only policy, which lets it write nothing and reach no
/// network whatever its words turn out to do. That policy is what holds: the list names what is
/// useful to run unasked and leaves out the words that plainly write or start another program. A
/// call that asks to write the project's folder or to reach the network is never one of them.
pub fn read_only_commands() -> ReadOnlyCalls {
    let plain = |program: &str| KnownCommand {
        program: program.into(),
        ..KnownCommand::default()
    };
    let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut commands: Vec<KnownCommand> = ["ls", "cat", "head", "tail", "wc", "grep"]
        .into_iter()
        .map(plain)
        .collect();
    commands.push(KnownCommand {
        program: "find".into(),
        then: Vec::new(),
        never: words(&[
            "-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprint0", "-fprintf",
            "-fls",
        ]),
    });
    commands.push(KnownCommand {
        program: "git".into(),
        then: words(&["status", "diff", "log", "show"]),
        never: words(&["--output", "--ext-diff"]),
    });
    ReadOnlyCalls {
        tool: RUN_COMMAND.into(),
        words: COMMAND.into(),
        unset: words(&[WRITE_PROJECT, NETWORK]),
        commands,
    }
}

/// Whether `call` is a `run_command` call of a command known only to read: class (a), never asked.
pub fn read_only_command(call: &ToolCall) -> bool {
    call.name == RUN_COMMAND && read_only_commands().covers(&call.args)
}

fn bad(why: impl Into<String>) -> ToolError {
    ToolError::BadArguments {
        name: RUN_COMMAND.to_string(),
        why: why.into(),
    }
}

/// One `run_command` call, read and checked before anything runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCommand {
    /// The program's file: a tool of the system's own, or a file inside the project's folder.
    pub program: PathBuf,
    /// The words after the program, as given.
    pub args: Vec<String>,
    /// The command as the person reads it, each word that needs it in quotes.
    pub shown: String,
    /// It is a command known only to read: class (a), run under the read-only policy.
    pub read_only: bool,
    /// Its approval lets it write the project's folder, beside its scratch folder.
    pub writes_project: bool,
    /// Why the rules ask it as class (c), in the app's own dialog (S072); none for a command they
    /// pass, and for one known only to read, which is never asked.
    pub destructive: Option<Destructive>,
}

/// What `call` would run in the project's folder `root`. Refused, each in a line the model can act
/// on: a command that is no list of words, a word holding a NUL, a program that is not among the
/// system's own tools, in `/usr/local/bin` nor a file inside the project's folder, and a call that
/// asks for the network, which no command is given yet.
pub fn plan_command(root: &Path, call: &ToolCall) -> Result<PlannedCommand, ToolError> {
    ToolSet::new(command_tools()).check(call)?;
    let words: Vec<&str> = call.args[COMMAND]
        .as_array()
        .map(|w| w.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let Some((program, rest)) = words.split_first() else {
        return Err(bad("command must list at least 1"));
    };
    if words.iter().any(|w| w.contains('\0')) {
        return Err(bad("a word of command holds a NUL character"));
    }
    if program.trim().is_empty() {
        return Err(bad("command's first word, the program, must not be empty"));
    }
    if call.args[NETWORK].as_bool() == Some(true) {
        return Err(ToolError::Failed {
            name: RUN_COMMAND.to_string(),
            entry: Entry::new(
                "tools/command-network-off",
                "Commands reach no network yet, so the command was not run.",
                "Run it without the network, or fetch what it needs another way.",
            ),
        });
    }
    let read_only = read_only_command(call);
    let file = if program.contains('/') {
        let at = confined(root, program, RUN_COMMAND).map_err(|e| match e {
            ToolError::BadArguments { why, .. } => {
                bad(why.replacen("path must", "a program named by its path must", 1))
            }
            other => other,
        })?;
        if !at.file.is_file() {
            return Err(bad(format!(
                "there is no program at {} in the project's folder",
                at.shown
            )));
        }
        at.file
    } else {
        // A command known only to read runs the developer tool itself, not its stand-in.
        let first = read_only.then_some(DEVELOPER_TOOLS);
        program_in(
            program,
            first.into_iter().chain(PROGRAM_FOLDERS.iter().copied()),
        )
        .ok_or_else(|| {
            bad(format!(
                "there is no program named {program} among the system's own tools or in \
                 /usr/local/bin; name one of those, or a program by its path inside the project's \
                 folder"
            ))
        })?
    };
    Ok(PlannedCommand {
        program: file,
        args: rest.iter().map(|w| w.to_string()).collect(),
        shown: shown(&words),
        read_only,
        writes_project: call.args[WRITE_PROJECT].as_bool() == Some(true),
        destructive: match read_only {
            true => None,
            false => destructive(&words, root),
        },
    })
}

/// The file of the program named `name` in the first of `folders` that holds one.
pub(crate) fn program_in<'a>(
    name: &str,
    folders: impl IntoIterator<Item = &'a str>,
) -> Option<PathBuf> {
    folders
        .into_iter()
        .map(|folder| Path::new(folder).join(name))
        .find(|file| file.is_file())
}

/// A command as the person reads it: its words in a line, a word with anything but plain characters
/// in single quotes. For reading only: no shell is ever given it.
fn shown(words: &[&str]) -> String {
    let plain = |w: &str| {
        !w.is_empty()
            && w.chars()
                .all(|c| c.is_alphanumeric() || "-_./=:,+@%".contains(c))
    };
    words
        .iter()
        .map(|w| match plain(w) {
            true => w.to_string(),
            false => format!("'{}'", w.replace('\'', "'\\''")),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// What a command left, as whoever ran it saw it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CommandRan {
    /// Its exit code; none when it was stopped or ended by a signal.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// The limit it was stopped at, in words ("stopped at its limit of 300 seconds"); none when it
    /// ended by itself.
    pub stopped: Option<String>,
    /// What the sandbox refused it, each in words; the command's own report of it.
    pub refused: Vec<String>,
}

/// `text` with at most [`OUTPUT_LINES`] lines kept at each end, the lines left out between them
/// counted with their bytes, and no line longer than [`OUTPUT_LINE_MAX`] characters; beside it, how
/// many lines `text` has.
pub fn cap_output(text: &str) -> (String, usize) {
    let lines: Vec<&str> = text.lines().collect();
    let line = |l: &str| {
        let chars = l.chars().count();
        if chars <= OUTPUT_LINE_MAX {
            return l.to_string();
        }
        let kept: String = l.chars().take(OUTPUT_LINE_MAX).collect();
        format!("{kept} [{} characters left out]", chars - OUTPUT_LINE_MAX)
    };
    let mut out: Vec<String> = Vec::new();
    if lines.len() <= 2 * OUTPUT_LINES {
        out.extend(lines.iter().map(|l| line(l)));
    } else {
        let (first, rest) = lines.split_at(OUTPUT_LINES);
        let (between, last) = rest.split_at(rest.len() - OUTPUT_LINES);
        // Each line left out with the line end it had.
        let bytes: usize = between.iter().map(|l| l.len() + 1).sum();
        out.extend(first.iter().map(|l| line(l)));
        out.push(format!(
            "[{} lines ({bytes} bytes) left out]",
            between.len()
        ));
        out.extend(last.iter().map(|l| line(l)));
    }
    (out.join("\n"), lines.len())
}

/// Free text with its braces doubled, so the core reads them as literal braces.
fn escaped(s: &str) -> String {
    s.replace('{', "{{").replace('}', "}}")
}

fn count(n: usize) -> String {
    match n {
        1 => "1 line".to_string(),
        n => format!("{n} lines"),
    }
}

impl PlannedCommand {
    /// How the command ended, in a sentence: its exit code, or the limit it was stopped at.
    fn ended(&self, ran: &CommandRan) -> String {
        match (&ran.stopped, ran.code) {
            (Some(stopped), _) => format!("`{}` was {stopped}.", self.shown),
            (None, Some(code)) => format!("`{}` ended with exit code {code}.", self.shown),
            (None, None) => format!("`{}` was ended by a signal.", self.shown),
        }
    }

    /// What the sandbox refused the command, in a sentence; none when it reported nothing refused.
    fn refused(&self, ran: &CommandRan) -> Option<String> {
        (!ran.refused.is_empty()).then(|| {
            format!(
                "The sandbox refused it, by its own report: it {}.",
                ran.refused.join("; it ")
            )
        })
    }

    /// What the model is told: how the command ended, with its exit code; what it wrote to its
    /// output and to its error output, each capped ([`cap_output`]); and what the sandbox refused it.
    /// It opens with the output's handle (`out_1`, S073), which a change cites to show it worked and
    /// which is never a source for an answer. Its key is the command and a hash of what it told, so
    /// the same command run again to a different end has a handle of its own.
    pub fn output(&self, ran: &CommandRan) -> ToolResult {
        let mut text = self.ended(ran);
        for (name, bytes) in [("Output", &ran.stdout), ("Error output", &ran.stderr)] {
            let (kept, lines) = cap_output(&String::from_utf8_lossy(bytes));
            if lines > 0 {
                text.push_str(&format!("\n{name} ({}):\n{kept}", count(lines)));
            }
        }
        if ran.stdout.is_empty() && ran.stderr.is_empty() {
            text.push_str("\nIt wrote nothing.");
        }
        if let Some(refused) = self.refused(ran) {
            text.push('\n');
            text.push_str(&refused);
        }
        let hash = content_hash(text.as_bytes());
        ToolResult {
            text: format!("{{0}}: {}", escaped(&text)),
            shown: vec![Shown {
                kind: HandleKind::Output,
                key: format!("{} #{}", self.shown, &hash[..16]),
            }],
            meter: Meter::default(),
        }
    }

    /// What the step shows of a command that did not end well: its exit code, or the limit it was
    /// stopped at, with its last [`TAIL_LINES`] lines (its error output's, or its output's when it
    /// wrote no error output), and what the sandbox refused it. None for a command that ended with
    /// exit code 0 and was refused nothing.
    pub fn note(&self, ran: &CommandRan) -> Option<String> {
        let well = ran.stopped.is_none() && ran.code == Some(0);
        if well && ran.refused.is_empty() {
            return None;
        }
        let mut words = self.ended(ran);
        if !well {
            let said = match ran.stderr.iter().any(|b| !b.is_ascii_whitespace()) {
                true => &ran.stderr,
                false => &ran.stdout,
            };
            let said = String::from_utf8_lossy(said);
            let lines: Vec<&str> = said.lines().collect();
            let tail = &lines[lines.len().saturating_sub(TAIL_LINES)..];
            if !tail.is_empty() {
                let (kept, _) = cap_output(&tail.join("\n"));
                words.push_str(&format!(" Its last {}:\n{kept}", count(tail.len())));
            }
        }
        if let Some(refused) = self.refused(ran) {
            words.push_str(if words.ends_with('.') { " " } else { "\n" });
            words.push_str(&refused);
        }
        Some(words)
    }
}

#[cfg(test)]
mod tests;
