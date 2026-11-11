//! The policies a child process runs under (S063, the wiki's Product/Security/Approvals-and-Sandboxing.md,
//! Policies), each a Seatbelt profile generated for the run. Every profile refuses by default: the system's
//! own libraries and tools are read, the policy's folders are read, only the scratch folder is written
//! (the project folder too when the approval says so), and the network is refused, or allowed only to the
//! egress gateway's proxy on its local port. The home folder and the app's data folder are refused before
//! the policy's own folders are allowed, so a project inside the home folder is read and nothing else there.
//! A refusal answers the child with an error and lets it run on; only the parser and the OCR worker, whose
//! file may be hostile, are ended by the system the moment they reach for the network (S042, S043). The OCR
//! worker's policy exists only with the `ocr` feature, which is off (ADR 0098): no policy the app gives
//! reaches the neural engine or the graphics processor.
//! No child may leave its process group by `setsid` or `setpgid`; one started into a group of its own by
//! `posix_spawn`'s own flags, which the system does not let a profile refuse, is ended by the trampoline's
//! sweeper when the run ends (launch.rs).

use std::path::{Path, PathBuf};

/// What a child may reach, by what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Policy {
    /// The parser worker (S042, cc-ingest's): reads the one file it is given, writes nothing, no network;
    /// the system ends it the moment it reaches for one ([`Policy::ends_on_network`]).
    Parser { file: PathBuf },
    /// The OCR worker (S043, cc-ingest's): the parser's policy, and what the system's text recogniser
    /// needs to read a page's picture, nothing more: its scratch folder, where the picture is written for
    /// the recogniser to open; the models the system keeps compiled for an app, in the folders it names
    /// for that under `caches` (the person's `Library/Caches`), read and never written; the folder the
    /// program is in, looked at, since the system's picture reader stops a program it cannot place; and
    /// the system's neural engine. No network: the system ends it the moment it reaches for one. Only
    /// with the `ocr` feature, left off (ADR 0098).
    #[cfg(feature = "ocr")]
    Ocr { file: PathBuf, caches: PathBuf },
    /// The model worker as the launcher would run it: reads the model files, writes nothing, no network.
    /// The app's model worker (S017) is not started this way yet: it confines itself with confine.rs's own
    /// profile, which allows by default and refuses only the network, writes, starting others and the
    /// person's folders.
    ModelWorker { models: PathBuf },
    /// A known read-only command (`ls`, `cat`, `grep`, `git status`): reads the project folder and its
    /// scratch folder, writes nothing, no network.
    ReadOnlyCommand { project: PathBuf },
    /// A command that writes: reads the project folder and its scratch folder, writes the scratch folder
    /// (and the project folder when `writes_project`, the approval saying so); no network, or the gateway's
    /// proxy on `proxy` when approved.
    ProjectCommand {
        project: PathBuf,
        writes_project: bool,
        proxy: Option<u16>,
    },
    /// An MCP server, a skill's script or a tier X module: reads its own code and runtime under `code` and
    /// its scratch folder, writes its scratch folder, reaches only the gateway's proxy on `proxy`.
    AddOn {
        code: Vec<PathBuf>,
        proxy: Option<u16>,
    },
}

impl Policy {
    /// The policy's name in words, for what the person is told.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Parser { .. } => "parser",
            #[cfg(feature = "ocr")]
            Self::Ocr { .. } => "OCR worker",
            Self::ModelWorker { .. } => "model worker",
            Self::ReadOnlyCommand { .. } => "read-only command",
            Self::ProjectCommand { .. } => "project command",
            Self::AddOn { .. } => "add-on",
        }
    }

    /// Whether the policy's children may run only in the sandbox: commands and add-ons stay off without it,
    /// where the app's own workers run as plain children and say so (the spike's fallback).
    pub fn needs_sandbox(&self) -> bool {
        !matches!(self, Self::Parser { .. } | Self::ModelWorker { .. }) && !self.is_ocr()
    }

    /// Whether this is the OCR worker's policy (S043).
    #[cfg(feature = "ocr")]
    fn is_ocr(&self) -> bool {
        matches!(self, Self::Ocr { .. })
    }

    /// Without the `ocr` feature there is no OCR worker's policy (ADR 0098).
    #[cfg(not(feature = "ocr"))]
    fn is_ocr(&self) -> bool {
        false
    }

    /// The folders and files the child reads, beside the system's own; `scratch` where the policy reads it.
    pub(crate) fn reads(&self, scratch: &Path) -> Vec<PathBuf> {
        match self {
            Self::Parser { file } => vec![file.clone()],
            #[cfg(feature = "ocr")]
            Self::Ocr { file, .. } => vec![file.clone(), scratch.to_path_buf()],
            Self::ModelWorker { models } => vec![models.clone()],
            Self::ReadOnlyCommand { project } | Self::ProjectCommand { project, .. } => {
                vec![project.clone(), scratch.to_path_buf()]
            }
            Self::AddOn { code, .. } => {
                let mut r = code.clone();
                r.push(scratch.to_path_buf());
                r
            }
        }
    }

    /// Whether the system ends the child, by its own signal, the moment it reaches for the network: only
    /// the parser's and the OCR worker's. What they read comes from a file that may be hostile, and a
    /// parser turned by its file writes its own error output, so the launcher learns of the reach from the
    /// system, never from the child's report (S042). Their other reaches (a file not given, a write,
    /// another program) are refused without ending them: the system's own libraries make some of those as
    /// a program starts.
    pub fn ends_on_network(&self) -> bool {
        matches!(self, Self::Parser { .. }) || self.is_ocr()
    }

    /// The folders the child writes.
    pub(crate) fn writes(&self, scratch: &Path) -> Vec<PathBuf> {
        match self {
            Self::Parser { .. } | Self::ModelWorker { .. } | Self::ReadOnlyCommand { .. } => {
                Vec::new()
            }
            #[cfg(feature = "ocr")]
            Self::Ocr { .. } => vec![scratch.to_path_buf()],
            Self::ProjectCommand {
                project,
                writes_project,
                ..
            } => {
                let mut w = vec![scratch.to_path_buf()];
                if *writes_project {
                    w.push(project.clone());
                }
                w
            }
            Self::AddOn { .. } => vec![scratch.to_path_buf()],
        }
    }

    /// The gateway proxy's local port the child may reach; none means no network at all.
    pub(crate) fn proxy(&self) -> Option<u16> {
        match self {
            Self::ProjectCommand { proxy, .. } | Self::AddOn { proxy, .. } => *proxy,
            _ => None,
        }
    }

    /// Whether the child is given a scratch folder, as its home and its temporary folder; the parser and
    /// the model worker, which read none, are given none.
    pub(crate) fn has_scratch(&self) -> bool {
        self.needs_sandbox() || self.is_ocr()
    }

    /// The folder the child starts in: a command in its project folder, the working tree (S071), so a
    /// path it is given is read from there; an add-on and the OCR worker in their scratch folder; the
    /// parser and the model worker, which have none, in `/`.
    pub(crate) fn starts_in(&self, scratch: &Path) -> PathBuf {
        match self {
            Self::ReadOnlyCommand { project } | Self::ProjectCommand { project, .. } => {
                project.clone()
            }
            _ if self.has_scratch() => scratch.to_path_buf(),
            _ => PathBuf::from("/"),
        }
    }

    /// The same policy with each path as the system resolves it (`/private/var`, not `/var`), as a profile
    /// must name it.
    pub(crate) fn resolved(&self) -> Self {
        let r = |p: &PathBuf| resolved(p);
        match self {
            Self::Parser { file } => Self::Parser { file: r(file) },
            #[cfg(feature = "ocr")]
            Self::Ocr { file, caches } => Self::Ocr {
                file: r(file),
                caches: r(caches),
            },
            Self::ModelWorker { models } => Self::ModelWorker { models: r(models) },
            Self::ReadOnlyCommand { project } => Self::ReadOnlyCommand {
                project: r(project),
            },
            Self::ProjectCommand {
                project,
                writes_project,
                proxy,
            } => Self::ProjectCommand {
                project: r(project),
                writes_project: *writes_project,
                proxy: *proxy,
            },
            Self::AddOn { code, proxy } => Self::AddOn {
                code: code.iter().map(r).collect(),
                proxy: *proxy,
            },
        }
    }
}

/// The rule that lets a child start others: the trampoline starts its sweeper only under a profile that
/// holds it, since the workers' profiles let nothing start.
pub(crate) const STARTS_OTHERS: &str = "(allow process-fork)";

/// The rules that end a child the moment it reaches for the network, by the system's own signal, which no
/// child can catch: it answers nothing after. They come before every rule that allows, and the profile of
/// a child given them allows no network. The system's libraries write to its log's socket as a program
/// starts, the app's own in parser mode among them: that one reach stays refused without ending it, or the
/// parser would be ended before it read anything.
pub(crate) const ENDS_ON_NETWORK: &str = "(deny network* (with send-signal SIGKILL))\n\
     (deny network-outbound (literal \"/private/var/run/syslog\"))\n";

/// What the system's text recogniser needs beyond the parser's policy (S043), found on an Apple silicon
/// Mac by refusing each in turn and holding it to the words it read: the neural engine's service and its
/// device clients, the graphics processor's, and the device client its pictures are handed over through.
/// Without the service, the surface client or the neural engine it answers that it could not read;
/// without the graphics processor it reads no words in a picture that has them. Nothing else it reaches
/// for is given. These, and the rules below, exist only with the `ocr` feature (ADR 0098).
#[cfg(feature = "ocr")]
const RECOGNISER_SERVICE: &str = "com.apple.appleneuralengine";
#[cfg(feature = "ocr")]
const RECOGNISER_DEVICES: &[&str] = &[
    "H11ANEInDirectPathClient",
    "H1xANELoadBalancerDirectPathClient",
    "AGXDeviceUserClient",
    "IOGPUDeviceUserClient",
    "IOSurfaceRootUserClient",
];
/// The folder the system keeps an app's compiled models in, inside that app's own folder of the person's
/// `Library/Caches`.
#[cfg(feature = "ocr")]
const COMPILED_MODELS: &str = "com.apple.e5rt.e5bundlecache";

/// The rules the OCR worker's profile adds for the recogniser: the engine, the folder `program` is in
/// (looked at and listed, never its files), and the compiled models under `caches`, read only. They come
/// after the person's folders are refused, so the models are read and nothing beside them.
#[cfg(feature = "ocr")]
fn recogniser_rules(program: &Path, caches: &Path) -> String {
    let mut p = format!("(allow mach-lookup (global-name \"{RECOGNISER_SERVICE}\"))\n");
    let devices: Vec<String> = RECOGNISER_DEVICES
        .iter()
        .map(|d| format!("\"{d}\""))
        .collect();
    p.push_str(&format!(
        "(allow iokit-open (iokit-user-client-class {}))\n",
        devices.join(" ")
    ));
    if let Some(folder) = program.parent() {
        p.push_str(&format!(
            "(allow file-read* (literal {}))\n",
            quoted(folder)
        ));
    }
    // A path that could end the pattern's string is given nothing: the recogniser then reads no page.
    if let Some(caches) = pattern(caches) {
        p.push_str(&format!(
            "(allow file-read* (regex #\"^{caches}/[^/]+/{}(/.*)?$\"))\n",
            COMPILED_MODELS.replace('.', "\\.")
        ));
    }
    p
}

/// A path as a pattern that matches it alone, each character that means something in a pattern escaped;
/// none when it holds a quote, which could end the pattern's string.
#[cfg(feature = "ocr")]
fn pattern(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    if s.contains('"') {
        return None;
    }
    Some(
        s.trim_end_matches('/')
            .chars()
            .flat_map(|c| {
                let plain = c.is_alphanumeric() || matches!(c, '/' | '_' | '-' | ' ');
                (!plain).then_some('\\').into_iter().chain([c])
            })
            .collect(),
    )
}

/// The system's own folders every child reads and maps code from: its libraries, its tools and the
/// dynamic loader's cache. Nothing here is the person's.
const SYSTEM_READS: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/System",
    "/Library/Apple",
    "/private/var/db/dyld",
    "/private/var/db/timezone",
    // `sh` and the developer tools' shims read which program they stand for.
    "/private/var/select",
    "/Library/Developer/CommandLineTools",
];

/// The system's own files every child reads.
const SYSTEM_FILES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/random",
    "/dev/urandom",
    "/private/etc/localtime",
    "/private/var/db/xcode_select_link",
];

/// The Seatbelt profile for `policy` running `program`, its scratch folder `scratch`, with `never_read`
/// (the home folder and the app's data folder) refused even where the policy's folders sit inside them.
/// Every path is given as the system resolves it. The last rule that matches wins.
pub fn profile(policy: &Policy, program: &Path, scratch: &Path, never_read: &[PathBuf]) -> String {
    let mut p = String::from("(version 1)\n(deny default)\n");
    if policy.ends_on_network() {
        p.push_str(ENDS_ON_NETWORK);
    }
    p.push_str(
        "(allow sysctl-read)\n\
         (allow signal (target same-sandbox))\n\
         (allow process-info* (target same-sandbox))\n\
         (allow mach-lookup (global-name \"com.apple.system.opendirectoryd.libinfo\"))\n\
         (allow file-read-data (literal \"/\"))\n\
         (allow file-read-metadata (literal \"/var\") (literal \"/tmp\") (literal \"/etc\"))\n\
         (allow file-write-data (literal \"/dev/null\"))\n\
         (deny syscall-unix (syscall-number SYS_setsid SYS_setpgid))\n",
    );
    let system: Vec<String> = SYSTEM_READS
        .iter()
        .map(|s| format!("(subpath {})", quoted(Path::new(s))))
        .chain(
            SYSTEM_FILES
                .iter()
                .map(|s| format!("(literal {})", quoted(Path::new(s)))),
        )
        .collect();
    p.push_str(&format!(
        "(allow file-read* file-map-executable {})\n",
        system.join(" ")
    ));
    if policy.needs_sandbox() {
        // Commands and add-ons start their own tools; the workers start nothing past their program.
        p.push_str(STARTS_OTHERS);
        p.push_str("\n(allow process-exec)\n");
    }
    if matches!(policy, Policy::AddOn { .. }) {
        // Runtimes (Python's multiprocessing, Node's settings) need these; none reaches a file.
        p.push_str("(allow ipc-posix-sem)\n(allow user-preference-read)\n");
    }
    for never in never_read {
        p.push_str(&format!("(deny file-read* (subpath {}))\n", quoted(never)));
    }
    p.push_str(&format!(
        "(allow process-exec file-read* file-map-executable (literal {}))\n",
        quoted(program)
    ));
    #[cfg(feature = "ocr")]
    if let Policy::Ocr { caches, .. } = policy {
        p.push_str(&recogniser_rules(program, caches));
    }
    let reads = policy.reads(scratch);
    let writes = policy.writes(scratch);
    for read in &reads {
        let code = if policy.needs_sandbox() {
            " file-map-executable"
        } else {
            ""
        };
        p.push_str(&format!(
            "(allow file-read*{code} (subpath {}))\n",
            quoted(read)
        ));
    }
    for write in &writes {
        p.push_str(&format!(
            "(allow file-write* (subpath {}))\n",
            quoted(write)
        ));
    }
    // The folders above each one granted, the system's among them, may be looked at, so their paths
    // resolve, but not listed or read: a developer tool finds its own folder by resolving its path
    // (`python3` ends at once where `/Library/Developer` cannot be looked at).
    let mut above: Vec<&Path> = reads
        .iter()
        .chain(&writes)
        .map(PathBuf::as_path)
        .chain([program])
        .chain(SYSTEM_READS.iter().map(Path::new))
        .flat_map(|p| p.ancestors().skip(1))
        .collect();
    above.sort();
    above.dedup();
    for a in above {
        p.push_str(&format!(
            "(allow file-read-metadata (literal {}))\n",
            quoted(a)
        ));
    }
    if let Some(port) = policy.proxy() {
        p.push_str(&format!(
            "(allow network-outbound (remote ip \"localhost:{port}\"))\n"
        ));
    }
    p
}

/// Why `policy` cannot be given, when one of its folders is a folder no child may read or holds one: a
/// project folder that is the home folder would hand the child everything in it.
pub(crate) fn unsafe_grant(
    policy: &Policy,
    scratch: &Path,
    never_read: &[PathBuf],
) -> Option<String> {
    let mut granted = policy.reads(scratch);
    granted.extend(policy.writes(scratch));
    granted.push(scratch.to_path_buf());
    granted.iter().find_map(|g| {
        never_read.iter().find(|n| n.starts_with(g)).map(|n| {
            format!(
                "{} holds {}, which no child may read",
                g.display(),
                n.display()
            )
        })
    })
}

/// A path as a profile's string.
pub(crate) fn quoted(path: &Path) -> String {
    let s = path.to_string_lossy();
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A path as the system resolves it, or as given when it is not there.
pub(crate) fn resolved(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| std::path::absolute(path).unwrap_or(path.into()))
}

#[cfg(test)]
mod tests;
