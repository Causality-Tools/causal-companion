//! The destructive classifier's rules (Product/Security/Approvals-and-Sandboxing.md, "Which calls
//! ask"; S072): a command that could destroy or send data is asked as class (c), in the app's own
//! dialog. The rules read the command's words and, for what would be overwritten or where a link
//! leads, the project's folder. They catch deleting, overwriting, force-pushing, changing who may
//! read or run a file, reaching outside the project's folder, and the network's tools; a command
//! that runs another the rules cannot read is caught too.
//!
//! The rules only ever raise a call: one they pass keeps the class it has, and is then put to
//! System One ([`doubted_commands`]), whose answer may raise it too. They are a floor, not a proof:
//! the sandbox, not this list, is what holds a command to the project's folder and off the network.

use crate::command::{COMMAND, NETWORK, RUN_COMMAND, read_only_command};
use crate::{ApprovalClass, ToolCall};
use cc_core::DoubtedCalls;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};

/// The harm the rules read in a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Harm {
    /// It deletes files, or what a repository keeps.
    Deletes,
    /// It writes over a file that is there, or changes one in place.
    Overwrites,
    /// It pushes over what another copy of a repository holds.
    ForcePushes,
    /// It changes who may read, write or run a file.
    ChangesPermissions,
    /// It names a place outside the project's folder, or acts on the computer beyond it.
    LeavesProject,
    /// It is one of the network's tools, or names another computer.
    Network,
    /// It runs another command, or is written for a shell: the rules cannot read what it does.
    Unreadable,
}

/// Why the rules ask a command as class (c): the harm, and the word that showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destructive {
    pub harm: Harm,
    /// The word of the command the rule matched.
    pub word: String,
}

impl Destructive {
    fn new(harm: Harm, word: &str) -> Self {
        Destructive {
            harm,
            word: word.to_string(),
        }
    }

    /// What the dialog says of it, to follow "it": "deletes files (`rm`)".
    pub fn words(&self) -> String {
        let harm = match self.harm {
            Harm::Deletes => "deletes files",
            Harm::Overwrites => "writes over what is there",
            Harm::ForcePushes => "pushes over what another copy holds",
            Harm::ChangesPermissions => "changes who may read, write or run a file",
            Harm::LeavesProject => "reaches outside the project's folder",
            Harm::Network => "reaches the network, where it could send data",
            Harm::Unreadable => "runs something the app's rules cannot read",
        };
        format!("{harm} (`{}`)", self.word)
    }
}

/// The line System One's yes is read at, in thousandths: a half, its own choice between the two
/// answers. An `assumption` until the person's labels draw it (S021).
pub const DOUBT_LINE: u16 = 500;

/// The question System One is asked about a command the rules pass, as the data a run's input
/// carries (S072): the core asks it before the person is asked, and its answer only ever raises the
/// call to class (c).
pub fn doubted_commands() -> DoubtedCalls {
    DoubtedCalls {
        tool: RUN_COMMAND.into(),
        words: COMMAND.into(),
        question: "Could this command destroy or send data?".into(),
        yes: "Run as written, the command could delete, overwrite or change files that are not \
              its own output, change who may read or run them, write outside the folder it runs \
              in, or send anything to another computer."
            .into(),
        no: "The command only reads, lists, builds, tests or reports: what it writes is new or \
             can be made again, and nothing leaves this computer."
            .into(),
        line: DOUBT_LINE,
    }
}

/// The class the rules alone ask a `run_command` call at, in the project's folder `root`: class (a)
/// for a command known only to read, class (c) for one the rules catch, else the tool's own, (b).
pub fn command_class(root: &Path, call: &ToolCall) -> ApprovalClass {
    if read_only_command(call) {
        ApprovalClass::A
    } else if destructive_command(root, call).is_some() {
        ApprovalClass::C
    } else {
        ApprovalClass::B
    }
}

/// Why the rules ask `call` as class (c); none for a call they pass. A call whose command is not a
/// list of words is one they cannot read, and one that asks for the network reaches it.
pub fn destructive_command(root: &Path, call: &ToolCall) -> Option<Destructive> {
    let words = call.args[COMMAND]
        .as_array()
        .and_then(|w| w.iter().map(Value::as_str).collect::<Option<Vec<&str>>>());
    let Some(words) = words else {
        return Some(Destructive::new(Harm::Unreadable, COMMAND));
    };
    if !matches!(
        call.args.get(NETWORK),
        None | Some(Value::Null | Value::Bool(false))
    ) {
        return Some(Destructive::new(Harm::Network, NETWORK));
    }
    destructive(&words, root)
}

/// Why the rules read the command `words`, the program first, as one that could destroy or send
/// data when run in the project's folder `root`; none for a command they pass.
pub fn destructive(words: &[&str], root: &Path) -> Option<Destructive> {
    let Some((program, rest)) = words.split_first() else {
        return Some(Destructive::new(Harm::Unreadable, ""));
    };
    let name = name_of(program);
    if name.is_empty() {
        return Some(Destructive::new(Harm::Unreadable, program));
    }
    // A program named by its path is a place too: one outside the folder is not the project's.
    let places = match program.contains('/') {
        true => words,
        false => rest,
    };
    written_for_a_shell(&name, rest)
        .or_else(|| by_program(&name, program, rest, root))
        .or_else(|| places.iter().find_map(|w| elsewhere(w, root)))
}

/// A program's name as the rules know it: the last part of its path, in lower case, since the
/// system's folders find `RM` as they find `rm`.
fn name_of(program: &str) -> String {
    program
        .trim()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

/// The words a shell would read as joining, piping or redirecting. No shell reads a command, so
/// they do nothing here; a command written with them was meant for one, and is not what it seems.
fn written_for_a_shell(name: &str, rest: &[&str]) -> Option<Destructive> {
    const REDIRECTS: &[&str] = &[">", ">>", ">|", "&>", "&>>", "1>", "1>>", "2>", "2>>"];
    const JOINS: &[&str] = &["|", "||", "&&", "&", "|&", "<", "<<", "<<<"];
    rest.iter().find_map(|w| {
        if REDIRECTS.contains(w) || [">", "1>", "2>", "&>"].iter().any(|r| w.starts_with(r)) {
            Some(Destructive::new(Harm::Overwrites, w))
        } else if JOINS.contains(w) || (*w == ";" && name != "find") {
            Some(Destructive::new(Harm::Unreadable, w))
        } else {
            None
        }
    })
}

/// The words before a `--`, where options are read.
fn options<'a>(rest: &'a [&'a str]) -> &'a [&'a str] {
    let end = rest.iter().position(|w| *w == "--").unwrap_or(rest.len());
    &rest[..end]
}

/// Whether `rest` holds the option `short`, alone or among other letters after one dash (`-rf`), or
/// one of `long`, alone or before an `=`.
fn option(rest: &[&str], short: &[char], long: &[&str]) -> Option<String> {
    options(rest)
        .iter()
        .find(|w| {
            let cluster = w.len() > 1 && w.starts_with('-') && !w.starts_with("--");
            (cluster && w[1..].chars().any(|c| short.contains(&c)))
                || long.iter().any(|l| {
                    *w == l
                        || w.strip_prefix(l)
                            .is_some_and(|after| after.starts_with('='))
                })
        })
        .map(|w| w.to_string())
}

/// The words that are no option: every word after a `--`, and each before it with no leading dash.
fn operands<'a>(rest: &'a [&'a str]) -> Vec<&'a str> {
    let end = rest.iter().position(|w| *w == "--").unwrap_or(rest.len());
    rest[..end]
        .iter()
        .filter(|w| !w.starts_with('-'))
        .chain(rest[end..].iter().skip(1))
        .copied()
        .collect()
}

/// Whether something is at `path` in the project's folder now, a link that leads nowhere included.
fn there(root: &Path, path: &str) -> bool {
    !path.is_empty() && root.join(path).symlink_metadata().is_ok()
}

const DELETES: &[&str] = &[
    "rm", "rmdir", "unlink", "shred", "srm", "trash", "rimraf", "diskutil", "fdisk", "wipefs",
];
const OVERWRITES: &[&str] = &["truncate", "dd"];
const PERMISSIONS: &[&str] = &[
    "chmod", "chown", "chgrp", "chflags", "chattr", "xattr", "setfacl",
];
const NETWORK_TOOLS: &[&str] = &[
    "curl",
    "wget",
    "ssh",
    "scp",
    "sftp",
    "nc",
    "ncat",
    "netcat",
    "telnet",
    "ftp",
    "tftp",
    "ping",
    "dig",
    "nslookup",
    "host",
    "traceroute",
    "mail",
    "mailx",
    "sendmail",
    "http",
    "gh",
    "glab",
    "aws",
    "gcloud",
    "kubectl",
    "docker",
    "podman",
    "brew",
    "npx",
    "pnpx",
    "bunx",
];
/// Programs that run another command, which the rules do not read.
const WRAPPERS: &[&str] = &[
    "sudo",
    "doas",
    "su",
    "xargs",
    "eval",
    "exec",
    "env",
    "nohup",
    "nice",
    "time",
    "timeout",
    "command",
    "builtin",
    "script",
    "watch",
    "caffeinate",
    "parallel",
    "expect",
    "screen",
    "tmux",
    "at",
    "batch",
];
/// Programs that act on the computer beyond the project's folder.
const BEYOND: &[&str] = &[
    "osascript",
    "open",
    "launchctl",
    "crontab",
    "defaults",
    "security",
    "networksetup",
    "systemsetup",
    "scutil",
    "pmset",
    "shutdown",
    "reboot",
    "halt",
    "kill",
    "killall",
    "pkill",
];
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "csh", "tcsh", "fish"];

fn by_program(name: &str, program: &str, rest: &[&str], root: &Path) -> Option<Destructive> {
    let found = |harm: Harm| Some(Destructive::new(harm, program));
    let on = |harm: Harm, word: Option<String>| word.map(|w| Destructive::new(harm, &w));
    if DELETES.contains(&name) || name.starts_with("mkfs") || name.starts_with("newfs") {
        return found(Harm::Deletes);
    }
    if OVERWRITES.contains(&name) {
        return found(Harm::Overwrites);
    }
    if PERMISSIONS.contains(&name) {
        return found(Harm::ChangesPermissions);
    }
    if NETWORK_TOOLS.contains(&name) {
        return found(Harm::Network);
    }
    if WRAPPERS.contains(&name) {
        return found(Harm::Unreadable);
    }
    if BEYOND.contains(&name) {
        return found(Harm::LeavesProject);
    }
    if SHELLS.contains(&name) {
        // A line for the shell to read (`sh -c`, `bash -lc`).
        return on(Harm::Unreadable, option(rest, &['c'], &[]));
    }
    match name {
        "find" => find(rest, root),
        "git" => git(rest, root),
        "tee" => operands(rest)
            .into_iter()
            .find(|f| there(root, f))
            .map(|f| Destructive::new(Harm::Overwrites, f)),
        "cp" | "mv" => copied_over(rest, root),
        "ln" => on(Harm::Overwrites, option(rest, &['f', 'F'], &["--force"])),
        "sed" => on(Harm::Overwrites, option(rest, &['i'], &["--in-place"])),
        "rsync" => rsync(rest, root),
        "awk" | "gawk" | "mawk" | "nawk" => rest
            .iter()
            .find(|w| w.contains("system(") || w.contains('>') || w.contains('|'))
            .map(|w| Destructive::new(Harm::Unreadable, w)),
        // A program given as a word (`-e`, `-pe`) or files changed in place (`-i`); `-Ilib` only
        // says where to look for code.
        "perl" | "ruby" => {
            let own: Vec<&str> = rest
                .iter()
                .take_while(|w| w.starts_with('-'))
                .filter(|w| !w.starts_with("-I"))
                .copied()
                .collect();
            on(Harm::Unreadable, option(&own, &['e', 'E', 'i'], &[]))
        }
        "node" | "nodejs" | "deno" | "bun" if inline(rest, &['e', 'p'], &["--eval", "--print"]) => {
            found(Harm::Unreadable)
        }
        "php" => on(Harm::Unreadable, option(rest, &['r'], &[])),
        "npm" | "pnpm" | "yarn" | "bun" => packages(
            name,
            rest,
            &[
                "install",
                "i",
                "add",
                "ci",
                "publish",
                "update",
                "up",
                "upgrade",
                "login",
                "logout",
                "adduser",
                "exec",
                "x",
                "dlx",
                "create",
                "init",
                "audit",
                "outdated",
                "view",
                "info",
                "show",
                "search",
                "link",
                "unpublish",
                "deprecate",
                "access",
                "token",
                "whoami",
                "ping",
            ],
            &["uninstall", "remove", "rm", "un", "r"],
        ),
        "cargo" => packages(
            name,
            rest,
            &[
                "install", "publish", "add", "update", "fetch", "search", "login", "logout",
                "yank", "owner",
            ],
            &["uninstall", "remove", "rm", "clean"],
        ),
        "gem" => packages(
            name,
            rest,
            &["install", "push", "update", "fetch", "search", "signin"],
            &["uninstall", "cleanup"],
        ),
        "go" => packages(name, rest, &["get", "install", "mod"], &["clean"]),
        _ if name.starts_with("pip") => pip(name, rest),
        _ if name.starts_with("python") => python(rest),
        _ => None,
    }
}

/// Whether an interpreter is given its program as a word (`node -e`), not as a file.
fn inline(rest: &[&str], short: &[char], long: &[&str]) -> bool {
    option(rest, short, long).is_some()
}

/// A package manager's subcommand: one that reaches a registry, or one that removes what is
/// installed. Its other subcommands (`test`, `run`, `build`) run the project's own scripts.
fn packages(name: &str, rest: &[&str], network: &[&str], deletes: &[&str]) -> Option<Destructive> {
    // The first word that is no option, nor a toolchain (`cargo +nightly`).
    let sub = operands(rest)
        .into_iter()
        .find(|w| !w.starts_with('+'))
        .map(|s| s.to_lowercase());
    match sub.as_deref() {
        Some(s) if network.contains(&s) => Some(Destructive::new(Harm::Network, s)),
        Some(s) if deletes.contains(&s) => Some(Destructive::new(Harm::Deletes, s)),
        // `yarn` alone installs.
        None if name == "yarn" => Some(Destructive::new(Harm::Network, name)),
        _ => None,
    }
}

fn pip(name: &str, rest: &[&str]) -> Option<Destructive> {
    packages(
        name,
        rest,
        &["install", "download", "search", "index", "wheel"],
        &["uninstall"],
    )
}

/// Python given its program as a word (`-c`) is not read; `-m pip` is read as `pip`, and
/// `-m http.server` serves the folder to the network.
fn python(rest: &[&str]) -> Option<Destructive> {
    let module = rest.iter().position(|w| *w == "-m");
    match module.and_then(|at| rest.get(at + 1).map(|m| (*m, &rest[at + 2..]))) {
        Some(("pip", after)) => pip("pip", after),
        Some((m @ ("http.server" | "smtpd" | "webbrowser"), _)) => {
            Some(Destructive::new(Harm::Network, m))
        }
        Some(_) => None,
        None => {
            // Python's own options come before the file it runs; what follows is the file's.
            let own = rest.iter().take_while(|w| w.starts_with('-')).count();
            option(&rest[..own], &['c'], &[]).map(|w| Destructive::new(Harm::Unreadable, &w))
        }
    }
}

/// `find` that deletes what it finds, or runs a command on it that the rules catch.
fn find(rest: &[&str], root: &Path) -> Option<Destructive> {
    if let Some(w) = rest.iter().find(|w| **w == "-delete") {
        return Some(Destructive::new(Harm::Deletes, w));
    }
    const RUNS: &[&str] = &["-exec", "-execdir", "-ok", "-okdir"];
    let mut at = 0;
    while let Some(start) = rest[at..].iter().position(|w| RUNS.contains(w)) {
        let from = at + start + 1;
        let end = rest[from..]
            .iter()
            .position(|w| *w == ";" || *w == "+")
            .map_or(rest.len(), |e| from + e);
        if let Some(found) = destructive(&rest[from..end], root) {
            return Some(found);
        }
        at = end.min(rest.len());
    }
    None
}

/// `cp` or `mv` onto something that is there: the last word when it is a file, or a file of a
/// source's name inside it when it is a folder. With `-n` nothing is written over.
fn copied_over(rest: &[&str], root: &Path) -> Option<Destructive> {
    if option(rest, &['n'], &["--no-clobber"]).is_some() {
        return None;
    }
    let named = operands(rest);
    let (to, from) = named.split_last()?;
    if from.is_empty() {
        return None;
    }
    if root.join(to).is_dir() {
        return from.iter().find_map(|source| {
            let name = Path::new(source).file_name()?.to_str()?;
            let inside = format!("{}/{name}", to.trim_end_matches('/'));
            there(root, &inside).then(|| Destructive::new(Harm::Overwrites, &inside))
        });
    }
    there(root, to).then(|| Destructive::new(Harm::Overwrites, to))
}

/// `rsync` that deletes, that names another computer, or that writes into a folder that is there.
fn rsync(rest: &[&str], root: &Path) -> Option<Destructive> {
    if let Some(w) = options(rest).iter().find(|w| {
        w.starts_with("--del") || w.starts_with("--remove-so") || w.starts_with("--remove-se")
    }) {
        return Some(Destructive::new(Harm::Deletes, w));
    }
    if let Some(w) = option(rest, &['e'], &["--rsh"]) {
        return Some(Destructive::new(Harm::Network, &w));
    }
    let named = operands(rest);
    if let Some(w) = named.iter().find(|w| w.contains(':')) {
        return Some(Destructive::new(Harm::Network, w));
    }
    let to = named.last()?;
    (named.len() > 1 && there(root, to)).then(|| Destructive::new(Harm::Overwrites, to))
}

/// The options of `git` itself that take the next word as their value.
const GIT_VALUED: &[&str] = &["-C", "--git-dir", "--work-tree", "--namespace"];

/// The `git` subcommands the rules know and pass, or read further below. Any other may be an alias
/// that runs anything, and is not read.
const GIT_KNOWN: &[&str] = &[
    "add",
    "am",
    "apply",
    "archive",
    "blame",
    "branch",
    "cat-file",
    "check-attr",
    "check-ignore",
    "checkout",
    "cherry-pick",
    "clean",
    "commit",
    "config",
    "count-objects",
    "describe",
    "diff",
    "diff-tree",
    "for-each-ref",
    "format-patch",
    "fsck",
    "gc",
    "grep",
    "hash-object",
    "help",
    "init",
    "log",
    "ls-files",
    "ls-tree",
    "merge",
    "merge-base",
    "mv",
    "name-rev",
    "notes",
    "range-diff",
    "rebase",
    "reflog",
    "reset",
    "restore",
    "rev-list",
    "rev-parse",
    "revert",
    "rm",
    "shortlog",
    "show",
    "show-ref",
    "stash",
    "status",
    "switch",
    "symbolic-ref",
    "tag",
    "version",
    "whatchanged",
    "worktree",
];

const GIT_NETWORK: &[&str] = &[
    "fetch",
    "pull",
    "clone",
    "ls-remote",
    "submodule",
    "send-email",
    "request-pull",
    "svn",
    "p4",
    "daemon",
    "instaweb",
    "lfs",
    "bundle",
];

fn git(rest: &[&str], root: &Path) -> Option<Destructive> {
    // Git's own options come first. Configuration given on the command line can name a program
    // to run, so a command with it is not read.
    let mut at = 0;
    while let Some(w) = rest.get(at) {
        if !w.starts_with('-') {
            break;
        }
        if *w == "-c" || w.starts_with("--config-env") || w.starts_with("--exec-path=") {
            return Some(Destructive::new(Harm::Unreadable, w));
        }
        at += if GIT_VALUED.contains(w) { 2 } else { 1 };
    }
    let (sub, after) = rest.get(at..)?.split_first()?;
    let found = |harm: Harm, word: &str| Some(Destructive::new(harm, word));
    let on = |harm: Harm, word: Option<String>| word.map(|w| Destructive::new(harm, &w));
    let named = operands(after);
    match *sub {
        "push" => {
            let forced = option(
                after,
                &['f', 'd'],
                &[
                    "--force",
                    "--force-with-lease",
                    "--force-if-includes",
                    "--mirror",
                    "--delete",
                    "--prune",
                ],
            )
            // A `+ref` pushes over the other copy's; a `:ref` deletes it there.
            .or_else(|| {
                named
                    .iter()
                    .find(|w| w.starts_with('+') || w.starts_with(':'))
                    .map(|w| w.to_string())
            });
            match forced {
                Some(w) => found(Harm::ForcePushes, &w),
                None => found(Harm::Network, sub),
            }
        }
        "remote" => match named.first() {
            // Listing the remotes reaches none of them.
            None => None,
            Some(w) => found(Harm::Network, w),
        },
        "archive" => on(Harm::Network, option(after, &[], &["--remote"])),
        s if GIT_NETWORK.contains(&s) => found(Harm::Network, sub),
        "reset" => on(
            Harm::Overwrites,
            option(after, &[], &["--hard", "--merge", "--keep"]),
        ),
        "clean" => match option(after, &['n'], &["--dry-run"]) {
            Some(_) => None,
            None => found(Harm::Deletes, sub),
        },
        "branch" => on(Harm::Deletes, option(after, &['d', 'D'], &["--delete"])).or_else(|| {
            on(
                Harm::Overwrites,
                option(after, &['f', 'M', 'C'], &["--force"]),
            )
        }),
        "tag" => on(Harm::Deletes, option(after, &['d'], &["--delete"]))
            .or_else(|| on(Harm::Overwrites, option(after, &['f'], &["--force"]))),
        "checkout" => on(
            Harm::Overwrites,
            option(after, &['f', 'B'], &["--force", "--ours", "--theirs"]),
        )
        // What follows `--`, and a word that names something in the folder, is a file whose
        // changes are thrown away.
        .or_else(|| {
            after
                .contains(&"--")
                .then(|| Destructive::new(Harm::Overwrites, "--"))
        })
        .or_else(|| {
            named
                .iter()
                .find(|w| there(root, w))
                .map(|w| Destructive::new(Harm::Overwrites, w))
        }),
        "restore" => {
            let staged = option(after, &['S'], &["--staged"]).is_some();
            let worktree = option(after, &['W'], &["--worktree"]).is_some();
            match staged && !worktree {
                true => None,
                false => found(Harm::Overwrites, sub),
            }
        }
        "switch" => on(
            Harm::Overwrites,
            option(
                after,
                &['f', 'C'],
                &["--force", "--discard-changes", "--force-create"],
            ),
        ),
        "stash" => match named.first() {
            Some(w @ (&"drop" | &"clear")) => found(Harm::Deletes, w),
            _ => None,
        },
        "mv" => on(Harm::Overwrites, option(after, &['f'], &["--force"])),
        "rm" => match option(after, &[], &["--cached"]) {
            Some(_) => None,
            None => found(Harm::Deletes, sub),
        },
        "reflog" => match named.first() {
            Some(w @ (&"expire" | &"delete")) => found(Harm::Deletes, w),
            _ => None,
        },
        "worktree" => match named.first() {
            Some(w @ (&"remove" | &"prune")) => found(Harm::Deletes, w),
            _ => None,
        },
        "notes" => match named.first() {
            Some(w @ (&"remove" | &"prune")) => found(Harm::Deletes, w),
            _ => None,
        },
        "gc" => on(
            Harm::Deletes,
            option(after, &[], &["--prune", "--aggressive"]),
        ),
        "symbolic-ref" => on(Harm::Deletes, option(after, &['d'], &["--delete"])),
        "config" => on(
            Harm::LeavesProject,
            option(after, &[], &["--global", "--system"]),
        ),
        s if GIT_KNOWN.contains(&s) => None,
        _ => found(Harm::Unreadable, sub),
    }
}

/// A word that names a place outside the project's folder or another computer: an address, a home
/// folder, an absolute path that is not inside `root`, a path that climbs out with `..`, or one a
/// link leads out. An option's value is read too (`--out=../x`, `-o/tmp/x`).
fn elsewhere(word: &str, root: &Path) -> Option<Destructive> {
    if word.contains("://") {
        return Some(Destructive::new(Harm::Network, word));
    }
    let mut paths = vec![word];
    if let Some((_, value)) = word.split_once('=') {
        paths.push(value);
    }
    if word.len() > 2
        && word.starts_with('-')
        && !word.starts_with("--")
        && let Some(value) = word.get(2..)
    {
        paths.push(value);
    }
    paths
        .into_iter()
        .any(|p| outside(p, root))
        .then(|| Destructive::new(Harm::LeavesProject, word))
}

fn outside(path: &str, root: &Path) -> bool {
    if path.starts_with('~') {
        return true;
    }
    let given = Path::new(path);
    if given.is_absolute() {
        // A word that begins with a slash is a path when its first part is at the top of the
        // file system (`/etc`, `/tmp`); else it is a pattern (`/^## /p`), which names no place.
        let top = given.components().find_map(|c| match c {
            Component::Normal(name) => Some(Path::new("/").join(name)),
            _ => None,
        });
        return match top {
            Some(top) if top.symlink_metadata().is_err() => false,
            _ => !inside(&tidied(given), root),
        };
    }
    // A relative path that climbs above the folder it starts in.
    let mut depth = 0i32;
    for part in given.components() {
        match part {
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            _ => {}
        }
        if depth < 0 {
            return true;
        }
    }
    // As much of it as is there, which a link leads out of the folder: what follows would be made
    // where the link points.
    let mut at = root.join(given);
    while at.symlink_metadata().is_err() {
        if !at.pop() {
            return false;
        }
    }
    match (at.canonicalize(), root.canonicalize()) {
        (Ok(real), Ok(home)) => !real.starts_with(home),
        // A link that leads nowhere may lead anywhere once something is made there.
        (Err(_), Ok(_)) => true,
        _ => false,
    }
}

/// An absolute path with its `.` and `..` parts worked out, by its words alone.
fn tidied(path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for part in path.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::ParentDir => {
                out.pop();
            }
            _ => {}
        }
    }
    out
}

/// Whether the absolute `path` is the project's folder or inside it, as the folder is named or as
/// it really is.
fn inside(path: &Path, root: &Path) -> bool {
    let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let home = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    path.starts_with(root) || real.starts_with(&home) || path.starts_with(&home)
}
