//! The gate: `cargo xtask gate` runs every check in order and stops at the first failure, naming it.
//!
//! - `cargo xtask gate`   the build folder kept small, then format, lints, dependency owners,
//!   licences, scans, tests, a build without the `tailnet` feature, the window's checks
//! - `cargo xtask sweep`  the gate's first step alone: old object files leave the development build
//!   folder (`sweep.rs`, S328)
//! - `cargo xtask deps`   dependency owners and licences, from `cargo metadata`
//! - `cargo xtask scan`   domain-blindness, the source rules, and the core's no-I/O rule
//! - `cargo xtask supply` RustSec advisories and crate sources (`cargo deny check advisories
//!   sources`, configured in `deny.toml`), then `cargo vet` (the store in `supply-chain/`)
//! - `cargo xtask sbom`   the release's bill of materials, from the locked crates and the window's
//!   lockfiles (`sbom.rs`); not a gate step: a release writes it beside its package
//!
//! Specified on the wiki: Architecture.md (The gate, Dependency direction),
//! Privacy-and-Security.md, ADR 0060. `deps` checks owners and licences itself.
//!
//! **Adding a crate.** `cargo vet` fails the gate for any crate no audit covers, and the gate prints
//! the exact commands. First run `cargo vet` (with the network: it fetches the imported audit sets
//! and may already cover the crate, updating `supply-chain/imports.lock`); then, for each crate still
//! listed, `cargo vet add-exemption <crate> <version>`. Commit `supply-chain/` with the change, and
//! name a native or pre-1.0 crate on Privacy-and-Security.md. Advisories: when the network is down, the
//! cached RustSec database is used and the gate says so; with no cached copy it fails.

use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

mod ledger;
mod sbom;
mod sweep;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = workspace_root();
    let result = match args.first().map(String::as_str) {
        Some("gate") => gate(&root),
        Some("deps") => deps(&root),
        Some("scan") => scan(&root),
        Some("supply") => supply(&root),
        Some("sweep") => sweep::build_folder(&root),
        Some("sbom") => sbom::sbom(&root, &args[1..]),
        Some("ledger") => ledger::check(&root, args.get(1).map(PathBuf::from)),
        _ => {
            eprintln!("usage: cargo xtask <gate|deps|scan|supply|sweep|sbom|ledger [page]>");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("\nFAIL: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The workspace the gate checks, found when it runs, never baked in at build time: a build cache
/// copied or moved to another checkout (a git worktree) keeps a compiled `env!` path, and the gate
/// would then check the other checkout. `cargo run` sets `CARGO_MANIFEST_DIR` for the run; failing
/// that, the nearest folder above the current one whose `Cargo.toml` declares `[workspace]`.
fn workspace_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("CARGO_MANIFEST_DIR") {
        let here = PathBuf::from(dir);
        if let Some(parent) = here.parent() {
            return parent.to_path_buf();
        }
    }
    let start = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    start
        .ancestors()
        .find(|d| {
            std::fs::read_to_string(d.join("Cargo.toml"))
                .map(|t| t.contains("[workspace]"))
                .unwrap_or(false)
        })
        .map(Path::to_path_buf)
        .unwrap_or(start)
}

fn gate(root: &Path) -> Result<(), String> {
    let total = Instant::now();
    step("the build folder kept small", || sweep::build_folder(root))?;
    step("format", || {
        run(root, "cargo", &["fmt", "--all", "--", "--check"], false)
    })?;
    step("lints", || {
        let args = [
            "clippy",
            "--workspace",
            "--all-targets",
            "--quiet",
            "--",
            "-D",
            "warnings",
        ];
        run(root, "cargo", &args, false)
    })?;
    step("dependency owners and licences", || deps(root))?;
    step(
        "supply chain: cargo-deny advisories and sources, cargo-vet",
        || supply(root),
    )?;
    step("domain-blindness and source rules", || scan(root))?;
    // The call-site ledger (S403), where the wiki's clone sits beside the code's, as it does in the
    // workspace: a chat purpose with no row on its page fails here, by name.
    if ledger::beside(root).exists() {
        step("the call-site ledger: a row for each chat purpose", || {
            ledger::check(root, None)
        })?;
    }
    // The tests write the trace to a file, each line naming its test: a test that hangs or fails is
    // followed there. It holds the last gate's tests only.
    let trace = root.join("target/gate-trace.log");
    step("tests", || {
        let _ = std::fs::remove_file(&trace);
        let _ = std::fs::create_dir_all(root.join("target"));
        let traced = [("CC_TRACE", trace.as_os_str())];
        run_with(
            root,
            "cargo",
            &["test", "--workspace", "--quiet"],
            true,
            &traced,
        )
        .map_err(|e| format!("{e}; each test's trace is in {}", trace.display()))
    })?;
    // Patched copies of upstream crates sit outside the workspace, so their tests build on their own,
    // into their own folder (S347).
    step("the patched tailscale-rs runtime's tests", || {
        run(
            &root.join("third_party/ts_runtime"),
            "cargo",
            &["test", "--lib", "--quiet"],
            true,
        )
    })?;
    // The app's own tailnet connection (S130) is in every build (ADR 0112): the app and `harness`
    // switch the `tailnet` feature on, so the steps above lint and test it with the library. A build
    // without the feature must still hold, offering nothing of the connection: the egress crate is
    // linted and its tailnet tests run without it here, and `harness` says it cannot join.
    step(
        "a build without the tailnet feature: lints and tests",
        || {
            run(root, "cargo", NO_TAILNET_LINTS, false)?;
            run(root, "cargo", NO_TAILNET_TESTS, true)?;
            run(root, "cargo", NO_TAILNET_HARNESS, true)
        },
    )?;
    let ui = root.join("apps/ui");
    if ui.join("package.json").exists() {
        // The Word editor from our fork, built again and checked against what the window installed (ADR 0087).
        step("the Word editor built from our fork", || {
            run(root, "node", &["scripts/editor-build.mjs", "--check"], true)
        })?;
        if !ui.join("node_modules").exists() {
            return Err("apps/ui has no node_modules: run `npm ci` in apps/ui first".into());
        }
        step("the window's typecheck, lint and tests", || {
            run(&ui, "npm", &["run", "--silent", "check"], true)
        })?;
    }
    println!("\ngate: PASS in {:.1}s", total.elapsed().as_secs_f64());
    Ok(())
}

const NO_TAILNET_LINTS: &[&str] = &[
    "clippy",
    "--package",
    "cc-egress",
    "--all-targets",
    "--quiet",
    "--",
    "-D",
    "warnings",
];
const NO_TAILNET_TESTS: &[&str] = &["test", "--package", "cc-egress", "--quiet", "tailnet"];
const NO_TAILNET_HARNESS: &[&str] = &[
    "test",
    "--package",
    "cc-cli",
    "--no-default-features",
    "--quiet",
    "a_build_without_the_feature",
];

fn step(name: &str, f: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    let start = Instant::now();
    println!("== {name}");
    let out = f().map_err(|e| format!("{name}: {e}"));
    let verdict = if out.is_ok() { "pass" } else { "FAIL" };
    println!("   {verdict} in {:.1}s", start.elapsed().as_secs_f64());
    out
}

/// Runs a command. With `quiet`, its output is shown only when it fails.
fn run(dir: &Path, cmd: &str, args: &[&str], quiet: bool) -> Result<(), String> {
    run_with(dir, cmd, args, quiet, &[])
}

/// The same, with these variables set in the command's environment.
fn run_with(
    dir: &Path,
    cmd: &str,
    args: &[&str],
    quiet: bool,
    env: &[(&str, &std::ffi::OsStr)],
) -> Result<(), String> {
    let mut c = Command::new(cmd);
    c.args(args).current_dir(dir).envs(env.iter().copied());
    let ok = if quiet {
        let out = c
            .output()
            .map_err(|e| format!("could not start `{cmd}`: {e}"))?;
        if !out.status.success() {
            eprintln!("{}", String::from_utf8_lossy(&out.stdout));
            eprintln!("{}", String::from_utf8_lossy(&out.stderr));
        }
        out.status.success()
    } else {
        c.status()
            .map_err(|e| format!("could not start `{cmd}`: {e}"))?
            .success()
    };
    if ok {
        Ok(())
    } else {
        Err(format!("`{cmd} {}` failed", args.join(" ")))
    }
}

// ---------------------------------------------------------------------------------------------
// Dependency owners and licences
// ---------------------------------------------------------------------------------------------

/// Crates only their owner may depend on directly (Architecture.md, Dependency direction).
const OWNED: &[(&str, &[&str])] = &[
    ("rusqlite", &["cc-store"]),
    ("libsqlite3-sys", &["cc-store"]),
    ("sqlite-vec", &["cc-store"]),
    ("reqwest", &["cc-egress"]),
    ("hyper", &["cc-egress"]),
    ("hyper-util", &["cc-egress"]),
    ("ureq", &["cc-egress"]),
    ("isahc", &["cc-egress"]),
    ("llama-cpp-2", &["cc-local-models"]),
    ("ort", &["cc-local-models"]),
    ("tokenizers", &["cc-local-models"]),
    ("rmcp", &["cc-extensions"]),
    ("keyring", &["cc-keychain"]),
    ("security-framework", &["cc-keychain"]),
    // Only a composition root touches the keychain or a hardware key (S106): the app's shell and the
    // `harness` command unlock the keys and hand them to the crates in memory.
    ("cc-keychain", &["causal-companion", "cc-cli"]),
    ("tauri", &["causal-companion"]),
    ("tauri-specta", &["causal-companion"]),
];

/// `core` may depend only on these: it does no I/O.
const CORE_ALLOWED: &[&str] = &[
    "serde",
    "serde_json",
    "sha2",
    "hex",
    "thiserror",
    "cc-catalogue",
];

/// Licences that fit distributing under Apache-2.0. Anything else needs a named exception.
const LICENCES_OK: &[&str] = &[
    "Apache-2.0",
    "MIT",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "Unicode-3.0",
    "Unicode-DFS-2016",
    "CC0-1.0",
    "0BSD",
    "Unlicense",
    "BSL-1.0",
    "Apache-2.0 WITH LLVM-exception",
    "MIT-0",
    "CDLA-Permissive-2.0",
];
/// File-level copyleft: allowed, and reported so it stays visible.
const LICENCES_NOTED: &[&str] = &["MPL-2.0"];
/// Named exceptions (Privacy-and-Security.md): package name and why.
const LICENCE_EXCEPTIONS: &[(&str, &str)] = &[(
    "sqlcipher-src",
    "SQLCipher (BSD-3-Clause) with SQLite (public-domain blessing) and libtomcrypt (WTFPL): all permissive; \
     a named exception on Supply-Chain",
)];

fn metadata(root: &Path) -> Result<Value, String> {
    // Every feature: a crate behind a switch, whether or not a build has it on, is held to
    // the owner and licence rules as any other, as `deny.toml` holds it to the advisories.
    let out = Command::new("cargo")
        .args(["metadata", "--all-features", "--format-version", "1"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata output: {e}"))
}

fn deps(root: &Path) -> Result<(), String> {
    let md = metadata(root)?;
    let mut problems = owner_problems(&md);
    problems.extend(tier_b_problems(&md));
    problems.extend(test_support_problems(&md));
    let (licence_problems, noted) = licence_problems(&md);
    problems.extend(licence_problems);
    problems.extend(pro_licence_problems(root));
    for (n, l) in &noted {
        println!("   noted: {n} is {l} (file-level copyleft)");
    }
    if problems.is_empty() {
        let n = md["packages"].as_array().map_or(0, Vec::len);
        println!("   {n} packages checked");
        Ok(())
    } else {
        Err(problems.join("\n  "))
    }
}

/// The licence eigenpal keeps its Pro packages under, which forbids distributing or publishing them.
const PRO_LICENCE: &str = "EigenPal Pro Evaluation License";
/// The fork's own files that name the Pro licence only to say what it does not hold.
const PRO_LICENCE_NAMED_ONLY: &[&str] = &[
    "third_party/eigenpal-base/LICENSE",
    "third_party/eigenpal-base/README.md",
    "third_party/eigenpal-base/CAUSAL.md",
];
/// How much of a file's start is its header.
const HEADER_BYTES: u64 = 2048;

/// Every file under `third_party/` whose header puts it under eigenpal's Pro licence. None may be in
/// the tree: the code is to be published (S318, ADR 0119), and a new upstream release brings such files in
/// outside the Pro packages, as 2.36.0 did with a script.
fn pro_licence_problems(root: &Path) -> Vec<String> {
    use std::io::Read;
    let mut files = Vec::new();
    collect(&root.join("third_party"), &mut files);
    let mut problems = Vec::new();
    for f in &files {
        let rel = f
            .strip_prefix(root)
            .unwrap_or(f)
            .to_string_lossy()
            .replace('\\', "/");
        let mut head = Vec::new();
        let read =
            std::fs::File::open(f).and_then(|file| file.take(HEADER_BYTES).read_to_end(&mut head));
        if read.is_ok() && pro_licensed(&rel, &head) {
            problems.push(format!(
                "{rel}: under the {PRO_LICENCE}, which forbids publishing it; delete it (ADR 0119)"
            ));
        }
    }
    problems
}

/// Whether a file's header names eigenpal's Pro licence, outside the fork's files that only say it is
/// not held.
fn pro_licensed(rel: &str, head: &[u8]) -> bool {
    let head = &head[..head.len().min(HEADER_BYTES as usize)];
    !PRO_LICENCE_NAMED_ONLY.contains(&rel) && String::from_utf8_lossy(head).contains(PRO_LICENCE)
}

fn members(md: &Value) -> BTreeSet<&str> {
    md["workspace_members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The feature a crate keeps its test support under: stand-in hosts the egress gateway takes as public
/// ones, temporary stores. In the app as it is built no crate has it.
const TEST_SUPPORT: &str = "test-support";

/// Every way a workspace crate would carry test support into the app as it is built: a dependency
/// that is not a dev-dependency enabling it, or a feature of the crate's own, other than its own test
/// support, switching it on.
fn test_support_problems(md: &Value) -> Vec<String> {
    let members = members(md);
    let mut problems = Vec::new();
    for p in md["packages"].as_array().into_iter().flatten() {
        if !p["id"].as_str().is_some_and(|id| members.contains(id)) {
            continue;
        }
        let name = p["name"].as_str().unwrap_or("?");
        for d in p["dependencies"].as_array().into_iter().flatten() {
            let enables = d["features"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|f| f.as_str() == Some(TEST_SUPPORT));
            if enables && d["kind"].as_str() != Some("dev") {
                problems.push(format!(
                    "{name} enables `{TEST_SUPPORT}` of {} outside its dev-dependencies; test support is for tests alone",
                    d["name"].as_str().unwrap_or("?")
                ));
            }
        }
        for (feature, switches) in p["features"].as_object().into_iter().flatten() {
            if feature == TEST_SUPPORT {
                continue;
            }
            let on = switches.as_array().into_iter().flatten().any(|s| {
                s.as_str()
                    .is_some_and(|s| s == TEST_SUPPORT || s.ends_with("/test-support"))
            });
            if on {
                problems.push(format!(
                    "{name}'s feature `{feature}` switches `{TEST_SUPPORT}` on; test support is for tests alone"
                ));
            }
        }
    }
    problems
}

/// Every direct dependency that breaks an owner rule or the core's allowlist.
fn owner_problems(md: &Value) -> Vec<String> {
    let members = members(md);
    let mut problems = Vec::new();
    for p in md["packages"].as_array().into_iter().flatten() {
        if !p["id"].as_str().is_some_and(|id| members.contains(id)) {
            continue;
        }
        let name = p["name"].as_str().unwrap_or("?");
        if name == "xtask" {
            continue;
        }
        for d in p["dependencies"].as_array().into_iter().flatten() {
            if d["kind"].as_str() == Some("dev") {
                continue;
            }
            let dep = d["name"].as_str().unwrap_or("?");
            if let Some((_, owners)) = OWNED.iter().find(|(c, _)| *c == dep)
                && !owners.contains(&name)
            {
                problems.push(format!(
                    "{name} depends on {dep}, which only {} may use",
                    owners.join(", ")
                ));
            }
            if name == "cc-core" && !CORE_ALLOWED.contains(&dep) {
                problems.push(format!(
                    "cc-core depends on {dep}; the core may depend only on {}",
                    CORE_ALLOWED.join(", ")
                ));
            }
        }
    }
    problems
}

/// The composition roots (S117): the only crates that may name a module, and so the only ones that may
/// depend on a tier B module's crate, to compile it in and register it under its id.
const COMPOSITION_ROOTS: &[&str] = &["causal-companion", "cc-cli"];
/// What a tier B module's crate may depend on: the `sdk` crate alone.
const TIER_B_ALLOWED: &[&str] = &["cc-sdk"];

/// The workspace's tier B module crates (S117): each member whose `Cargo.toml` is in a module's folder,
/// `modules/<id>/`.
fn tier_b_crates(md: &Value) -> BTreeSet<&str> {
    let members = members(md);
    let modules = md["workspace_root"]
        .as_str()
        .map(|r| Path::new(r).join("modules"));
    md["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["id"].as_str().is_some_and(|id| members.contains(id)))
        .filter(|p| {
            let at = p["manifest_path"].as_str().map(Path::new);
            matches!((&modules, at), (Some(m), Some(at)) if at.starts_with(m))
        })
        .filter_map(|p| p["name"].as_str())
        .collect()
}

/// Every dependency that breaks a tier B rule (S117): a crate other than a composition root that depends
/// on a tier B module's crate, and a tier B crate that depends on anything but `sdk`. Dev-dependencies
/// are a crate's tests' own.
fn tier_b_problems(md: &Value) -> Vec<String> {
    let tier_b = tier_b_crates(md);
    let members = members(md);
    let mut problems = Vec::new();
    for p in md["packages"].as_array().into_iter().flatten() {
        if !p["id"].as_str().is_some_and(|id| members.contains(id)) {
            continue;
        }
        let name = p["name"].as_str().unwrap_or("?");
        for d in p["dependencies"].as_array().into_iter().flatten() {
            if d["kind"].as_str() == Some("dev") {
                continue;
            }
            let dep = d["name"].as_str().unwrap_or("?");
            if tier_b.contains(dep) && !COMPOSITION_ROOTS.contains(&name) {
                problems.push(format!(
                    "{name} depends on {dep}, a tier B module's crate, which only the composition roots {} may compile in",
                    COMPOSITION_ROOTS.join(", ")
                ));
            }
            if tier_b.contains(name) && !TIER_B_ALLOWED.contains(&dep) {
                problems.push(format!(
                    "{name}, a tier B module's crate, depends on {dep}; a tier B crate depends on {} only",
                    TIER_B_ALLOWED.join(", ")
                ));
            }
        }
    }
    problems
}

/// Licence problems, and the packages noted as file-level copyleft.
fn licence_problems(md: &Value) -> (Vec<String>, BTreeMap<String, String>) {
    let members = members(md);
    let mut problems = Vec::new();
    let mut noted = BTreeMap::new();
    for p in md["packages"].as_array().into_iter().flatten() {
        let name = p["name"].as_str().unwrap_or("?");
        let id = p["id"].as_str().unwrap_or("");
        if members.contains(id) || LICENCE_EXCEPTIONS.iter().any(|(n, _)| *n == name) {
            continue;
        }
        let version = p["version"].as_str().unwrap_or("");
        match p["license"].as_str() {
            None => problems.push(format!("{name} {version} states no licence")),
            Some(expr) => match licence_fits(expr) {
                Fit::Ok => {}
                Fit::Noted => {
                    noted.insert(name.to_string(), expr.to_string());
                }
                Fit::No => problems.push(format!(
                    "{name} {version}: licence `{expr}` does not fit Apache-2.0; name it as an exception or replace it"
                )),
            },
        }
    }
    (problems, noted)
}

#[derive(Debug, PartialEq)]
enum Fit {
    Ok,
    Noted,
    No,
}

/// An SPDX expression fits when one OR-alternative is made only of acceptable licences.
fn licence_fits(expr: &str) -> Fit {
    let normalised = expr.replace('/', " OR ").replace(['(', ')'], " ");
    let alternatives: Vec<&str> = normalised
        .split(" OR ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let all_in = |s: &str, lists: &[&[&str]]| {
        s.split(" AND ")
            .all(|part| lists.iter().any(|l| l.contains(&part.trim())))
    };
    if alternatives.iter().any(|a| all_in(a, &[LICENCES_OK])) {
        Fit::Ok
    } else if alternatives
        .iter()
        .any(|a| all_in(a, &[LICENCES_OK, LICENCES_NOTED]))
    {
        Fit::Noted
    } else {
        Fit::No
    }
}

// ---------------------------------------------------------------------------------------------
// Supply chain: cargo-deny (advisories, sources) and cargo-vet
// ---------------------------------------------------------------------------------------------

fn supply(root: &Path) -> Result<(), String> {
    deny(root).map_err(|e| format!("cargo-deny: {e}"))?;
    vet(root).map_err(|e| format!("cargo-vet: {e}"))
}

/// Captures a command's output; `Err` only when it cannot be started.
fn capture(dir: &Path, cmd: &str, args: &[&str]) -> Result<std::process::Output, String> {
    Command::new(cmd)
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("could not start `{cmd} {}`: {e}", args.join(" ")))
}

/// Fails with how to install a cargo subcommand when it is missing.
fn require_tool(root: &Path, tool: &str) -> Result<(), String> {
    let installed = capture(root, "cargo", &[tool, "--version"]).is_ok_and(|o| o.status.success());
    if installed {
        Ok(())
    } else {
        Err(format!(
            "`cargo {tool}` is not installed: install it with `cargo install --locked cargo-{tool}`"
        ))
    }
}

fn print_output(out: &std::process::Output) {
    eprintln!("{}", String::from_utf8_lossy(&out.stdout));
    eprintln!("{}", String::from_utf8_lossy(&out.stderr));
}

const DENY_CHECK: &[&str] = &["deny", "check", "advisories", "sources"];
const DENY_CHECK_OFFLINE: &[&str] = &["deny", "--offline", "check", "advisories", "sources"];

fn deny(root: &Path) -> Result<(), String> {
    require_tool(root, "deny")?;
    let out = capture(root, "cargo", DENY_CHECK)?;
    if out.status.success() {
        return Ok(());
    }
    // A failure is either a finding or a database that could not be fetched. Fetching on its
    // own tells them apart.
    let fetched = capture(root, "cargo", &["deny", "fetch", "db"])?;
    if fetched.status.success() {
        print_output(&out);
        return Err(format!(
            "`cargo {}` found a problem (above): upgrade or replace the crate, or ignore the advisory in deny.toml with its id and a reason",
            DENY_CHECK.join(" ")
        ));
    }
    if !advisory_db_cached() {
        print_output(&fetched);
        return Err(
            "the RustSec advisory database could not be fetched and no copy is cached: \
                    connect to the network once and run the gate again"
                .into(),
        );
    }
    println!(
        "   note: the advisory database could not be updated (offline?); using the cached copy"
    );
    let offline = capture(root, "cargo", DENY_CHECK_OFFLINE)?;
    if offline.status.success() {
        Ok(())
    } else {
        print_output(&offline);
        Err(format!(
            "`cargo {}` found a problem (above)",
            DENY_CHECK_OFFLINE.join(" ")
        ))
    }
}

/// Whether cargo-deny has a RustSec database cached (`$CARGO_HOME/advisory-dbs`).
fn advisory_db_cached() -> bool {
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cargo")));
    let Some(dir) = cargo_home.map(|h| h.join("advisory-dbs")) else {
        return false;
    };
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("advisory-db"))
    })
}

const VET_CHECK: &[&str] = &["vet", "--locked", "--frozen", "--output-format", "json"];

/// `cargo vet` against the committed store, without the network.
fn vet(root: &Path) -> Result<(), String> {
    require_tool(root, "vet")?;
    let out = capture(root, "cargo", VET_CHECK)?;
    let report: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    if out.status.success() && report["conclusion"] == "success" {
        let count = |k: &str| report[k].as_array().map_or(0, Vec::len);
        println!(
            "   {} crates audited, {} partly, {} exempted",
            count("vetted_fully"),
            count("vetted_partially"),
            count("vetted_with_exemptions")
        );
        return Ok(());
    }
    // The JSON report lists every crate; the words below name the ones that matter.
    if report["failures"].as_array().is_none_or(Vec::is_empty) {
        print_output(&out);
    } else {
        eprintln!("{}", String::from_utf8_lossy(&out.stderr));
    }
    Err(vet_failure_words(&report))
}

/// What to do about a failed `cargo vet`, with the exact commands for each unvetted crate.
fn vet_failure_words(report: &Value) -> String {
    let failures: Vec<(&str, &str)> = report["failures"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| Some((f["name"].as_str()?, f["version"].as_str()?)))
        .collect();
    if failures.is_empty() {
        let message = report["error"]["message"]
            .as_str()
            .or_else(|| report["conclusion"].as_str())
            .unwrap_or("it failed without a report");
        return format!(
            "`cargo {}` failed: {message} (details above; `cargo vet fmt` fixes a store that is not formatted)",
            VET_CHECK.join(" ")
        );
    }
    let mut words = format!(
        "{} crate(s) not vetted. First run `cargo vet` with the network: imported audits may already \
         cover them (it updates supply-chain/imports.lock). For each crate still listed, record it with:",
        failures.len()
    );
    for (name, version) in failures {
        words.push_str(&format!("\n    cargo vet add-exemption {name} {version}"));
    }
    words.push_str(
        "\n  then commit supply-chain/, and name a native or pre-1.0 crate on Privacy-and-Security.md.",
    );
    words
}

// ---------------------------------------------------------------------------------------------
// Source scans
// ---------------------------------------------------------------------------------------------

/// A pattern only its owners' sources may contain.
struct Rule {
    what: &'static str,
    needles: &'static [&'static str],
    owners: &'static [&'static str],
}

const RULES: &[Rule] = &[
    Rule {
        what: "opens a network connection",
        needles: &[
            "std::net",
            "tokio::net",
            "TcpStream",
            "TcpListener",
            "UdpSocket",
        ],
        owners: &["crates/egress"],
    },
    Rule {
        what: "starts a process",
        needles: &["process::Command", "tokio::process", "Command::new"],
        owners: &["crates/sandbox"],
    },
    Rule {
        what: "names SQLite",
        needles: &["rusqlite", "libsqlite3"],
        owners: &["crates/store"],
    },
];

/// What a tier B module's crate may never do (S117): call a model, touch storage, open a socket or start
/// a process. It is handed a typed view and returns findings; the host does the rest.
const TIER_B_FORBIDDEN: &[&str] = &[
    "std::fs",
    "std::net",
    "std::process",
    "std::env",
    "tokio",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "Command::new",
    "rusqlite",
    "libsqlite3",
    "reqwest",
    "cc_models",
    "cc_local_models",
    "cc_store",
    "cc_graph",
    "cc_egress",
    "cc_sandbox",
    "cc_app",
    "File::",
    "OpenOptions",
];

/// What the core may never touch: it does no I/O.
const CORE_FORBIDDEN: &[&str] = &[
    "std::fs",
    "std::env",
    "std::net",
    "std::process",
    "std::thread",
    "SystemTime",
    "Instant",
    "rand::",
    "tokio",
    "std::io::stdin",
];

fn scan(root: &Path) -> Result<(), String> {
    let words = domain_words(root);
    let (count, mut problems) = scan_tree(root, &words);
    let (more, tier_b) = scan_modules(root);
    problems.extend(tier_b);
    problems.extend(old_spec_paths(root));
    let count = count + more;
    if problems.is_empty() {
        println!(
            "   {count} files scanned against {} domain words",
            words.len()
        );
        Ok(())
    } else {
        Err(problems.join("\n  "))
    }
}

/// Scans `crates/` and `apps/` under `root`; returns the files read and every problem found. A crate's
/// Rust that names a module's id is refused too: only the composition roots name a module (S117).
fn scan_tree(root: &Path, words: &[String]) -> (usize, Vec<String>) {
    let ids = module_ids(root);
    let mut files = Vec::new();
    for dir in ["crates", "apps"] {
        collect(&root.join(dir), &mut files);
    }
    let mut problems = Vec::new();
    let mut count = 0;
    for f in &files {
        let rel = f
            .strip_prefix(root)
            .unwrap_or(f)
            .to_string_lossy()
            .replace('\\', "/");
        let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("");
        let is_rust = ext == "rs";
        let is_prompt = rel.contains("/prompts/") && ext == "md";
        let is_ui = rel.starts_with("apps/ui/src/") && matches!(ext, "ts" | "tsx");
        if !(is_rust || is_prompt || is_ui) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        count += 1;
        problems.extend(scan_text(&rel, &text, is_rust, words));
        if is_rust && rel.starts_with("crates/") {
            problems.extend(module_id_problems(&rel, &text, &ids));
        }
    }
    (count, problems)
}

/// The id of every module in the workspace's `modules/`, from each folder's `module.json`.
fn module_ids(root: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(root.join("modules"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("module.json")).ok())
        .filter_map(|t| serde_json::from_str::<Value>(&t).ok())
        .filter_map(|v| v["id"].as_str().map(str::to_string))
        .filter(|id| !id.is_empty())
        .collect();
    ids.sort();
    ids
}

/// Each line of a crate's Rust that names a module by its id, as a string (`"id"`) or one of its kinds
/// (`"id.TYPE"`): only the composition roots, `apps/desktop` and `apps/cli`, name a module (S117).
fn module_id_problems(rel: &str, text: &str, ids: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let code = strip_line_comment(line);
        for id in ids {
            if code.contains(&format!("\"{id}\"")) || code.contains(&format!("\"{id}.")) {
                problems.push(format!(
                    "{rel}:{}: names the module {id}; only the composition roots (apps/desktop, apps/cli) name a module",
                    i + 1
                ));
            }
        }
    }
    problems
}

/// Scans the Rust of every tier B module's crate (a module folder holding a `Cargo.toml`) for a model,
/// storage, socket or process call; returns the files read and every problem found. A module's domain
/// words belong there, so they are not scanned for.
fn scan_modules(root: &Path) -> (usize, Vec<String>) {
    let mut files = Vec::new();
    for e in std::fs::read_dir(root.join("modules"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if e.path().join("Cargo.toml").is_file() {
            collect(&e.path(), &mut files);
        }
    }
    let mut problems = Vec::new();
    let mut count = 0;
    for f in files
        .iter()
        .filter(|f| f.extension().is_some_and(|e| e == "rs"))
    {
        let rel = f
            .strip_prefix(root)
            .unwrap_or(f)
            .to_string_lossy()
            .replace('\\', "/");
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        count += 1;
        problems.extend(tier_b_text_problems(&rel, &text));
    }
    (count, problems)
}

/// Each line of a tier B crate's Rust that would call a model, touch storage, open a socket or start a
/// process.
fn tier_b_text_problems(rel: &str, text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let code = strip_line_comment(line);
        if let Some(needle) = TIER_B_FORBIDDEN.iter().find(|x| code.contains(**x)) {
            problems.push(format!(
                "{rel}:{}: `{needle}` in a tier B module's crate, which calls no model and touches no storage, socket or process",
                i + 1
            ));
        }
    }
    problems
}

fn scan_text(rel: &str, text: &str, is_rust: bool, words: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let code = strip_line_comment(line);
        if is_rust {
            for r in RULES
                .iter()
                .filter(|r| !r.owners.iter().any(|o| rel.starts_with(o)))
            {
                if let Some(needle) = r.needles.iter().find(|x| code.contains(**x)) {
                    problems.push(format!(
                        "{rel}:{n}: `{needle}` {}: only {} may",
                        r.what,
                        r.owners.join(", ")
                    ));
                }
            }
            if rel.starts_with("crates/core/")
                && let Some(needle) = CORE_FORBIDDEN.iter().find(|x| code.contains(**x))
            {
                problems.push(format!(
                    "{rel}:{n}: `{needle}` in the core, which does no I/O"
                ));
            }
        }
        // Domain words count in comments too: they shape what a reader assumes the core is for.
        let lower = line.to_lowercase();
        for w in words.iter().filter(|w| contains_word(&lower, w)) {
            problems.push(format!(
                "{rel}:{n}: domain word `{w}`; domain words live in modules/"
            ));
        }
    }
    problems
}

/// The spec's pages before it moved to the project's wiki (S404), by name: a comment cites a wiki page
/// now (`Architecture.md`, `Asking.md`), and an epic by the Backlog (`the Backlog's E15`).
const OLD_PAGES: &[&str] = &[
    "Learning",
    "Agent-Loop",
    "Supply-Chain",
    "Harness-Tree",
    "Code-Layout",
    "Model-Hosts",
    "System-One",
];

/// Every place the repo's own text cites a page of the old spec: a `Product/` path, an epic's page
/// (`E15-…`), or an old page by name. The folders and files of the repo's own text are read; the
/// build folder, packages and third-party code are not.
fn old_spec_paths(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for dir in [
        "crates",
        "apps",
        "xtask",
        "modules",
        "skills",
        "templates",
        "scripts",
        "samples",
        "supply-chain",
    ] {
        collect(&root.join(dir), &mut files);
    }
    for f in [
        "README.md",
        "CONTRIBUTING.md",
        "SECURITY.md",
        "deny.toml",
        "Cargo.toml",
        "package.json",
    ] {
        files.push(root.join(f));
    }
    let mut problems = Vec::new();
    for f in files {
        let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !matches!(
            ext,
            "rs" | "md" | "ts" | "tsx" | "json" | "toml" | "mjs" | "js"
        ) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        let rel = f
            .strip_prefix(root)
            .unwrap_or(&f)
            .to_string_lossy()
            .replace('\\', "/");
        for (i, line) in text.lines().enumerate() {
            if let Some(cited) = old_spec_path_in(line) {
                problems.push(format!(
                    "{rel}:{}: `{cited}` is a page of the old spec; cite the wiki's page",
                    i + 1
                ));
            }
        }
    }
    problems
}

/// The first page of the old spec `line` cites, if any.
fn old_spec_path_in(line: &str) -> Option<String> {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    // Each place a name ending in `.md` ends, with the name before it.
    for (at, _) in line.match_indices(".md") {
        let before = &line[..at];
        let start = before
            .char_indices()
            .rev()
            .find(|(_, c)| !(part(*c) || *c == '/'))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let path = &before[start..];
        let name = path.rsplit('/').next().unwrap_or(path);
        let epic = name.len() > 4
            && name.starts_with('E')
            && name[1..3].chars().all(|c| c.is_ascii_digit())
            && name.as_bytes()[3] == b'-';
        if path.starts_with("Product/") || epic || (path == name && OLD_PAGES.contains(&name)) {
            return Some(format!("{path}.md"));
        }
    }
    None
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let skip = ["target", "node_modules", "dist", "gen"];
        if name.starts_with('.') || skip.contains(&name.as_str()) {
            continue;
        }
        if p.is_dir() {
            collect(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn strip_line_comment(line: &str) -> &str {
    line.find("//").map_or(line, |i| &line[..i])
}

fn domain_words(root: &Path) -> Vec<String> {
    std::fs::read_to_string(root.join("xtask/domain-words.txt"))
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_lowercase())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(pos) = haystack[from..].find(word) {
        let start = from + pos;
        let end = start + word.len();
        let before = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let after = end >= bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if before && after {
            return true;
        }
        from = end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_file_under_eigenpals_pro_licence_is_refused_and_the_forks_own_notes_are_not() {
        let header = b"/*\nCopyright (c) 2026 Eigenpal, Inc. All rights reserved.\n\
            Licensed under the EigenPal Pro Evaluation License 1.0\n*/\n";
        assert!(pro_licensed(
            "third_party/eigenpal-base/scripts/x.ts",
            header
        ));
        assert!(!pro_licensed("third_party/eigenpal-base/CAUSAL.md", header));
        assert!(!pro_licensed("third_party/eigenpal-base/LICENSE", header));
        let apache = b"// Licensed under the Apache License, Version 2.0\n";
        assert!(!pro_licensed(
            "third_party/eigenpal-base/packages/core/src/a.ts",
            apache
        ));
        let late = [vec![b' '; 4096], PRO_LICENCE.as_bytes().to_vec()].concat();
        assert!(
            !pro_licensed("third_party/x.md", &late),
            "only a file's header counts"
        );
    }

    #[test]
    fn the_tree_holds_no_file_under_eigenpals_pro_licence() {
        let root = workspace_root();
        assert!(
            root.join("third_party/eigenpal-base/LICENSE").is_file(),
            "the fork is where it was"
        );
        assert_eq!(pro_licence_problems(&root), Vec::<String>::new());
    }

    fn words() -> Vec<String> {
        vec!["tender".to_string()]
    }

    #[test]
    fn a_vet_failure_names_the_exact_command_for_each_crate() {
        let report = json!({
            "conclusion": "fail (vetting)",
            "failures": [
                {"name": "new-crate", "version": "1.2.3", "missing_criteria": ["safe-to-deploy"]}
            ]
        });
        let words = vet_failure_words(&report);
        assert!(
            words.contains("cargo vet add-exemption new-crate 1.2.3"),
            "{words}"
        );
        assert!(words.starts_with("1 crate(s) not vetted"), "{words}");
        let broken = json!({"error": {"message": "the store has consistency errors"}});
        assert!(vet_failure_words(&broken).contains("the store has consistency errors"));
    }

    #[test]
    fn licence_expressions() {
        assert_eq!(licence_fits("MIT OR Apache-2.0"), Fit::Ok);
        assert_eq!(licence_fits("(MIT OR Apache-2.0) AND Unicode-3.0"), Fit::Ok);
        assert_eq!(licence_fits("MIT/Apache-2.0"), Fit::Ok);
        assert_eq!(licence_fits("MPL-2.0"), Fit::Noted);
        assert_eq!(licence_fits("GPL-3.0-only"), Fit::No);
        assert_eq!(licence_fits("AGPL-3.0-or-later OR GPL-2.0"), Fit::No);
    }

    #[test]
    fn whole_words_only() {
        assert!(contains_word("a tender notice", "tender"));
        assert!(!contains_word("tenderness", "tender"));
        assert!(!contains_word("rendering", "tender"));
    }

    #[test]
    fn a_socket_outside_egress_is_refused() {
        let p = scan_text(
            "crates/tools/src/lib.rs",
            "use std::net::TcpStream;",
            true,
            &[],
        );
        assert!(
            p.iter()
                .any(|m| m.contains("opens a network connection: only crates/egress may"))
        );
        assert!(
            scan_text(
                "crates/egress/src/lib.rs",
                "use std::net::TcpStream;",
                true,
                &[]
            )
            .is_empty()
        );
    }

    #[test]
    fn a_process_outside_sandbox_is_refused() {
        let p = scan_text(
            "crates/host/src/lib.rs",
            "let c = Command::new(\"sh\");",
            true,
            &[],
        );
        assert!(
            p.iter()
                .any(|m| m.contains("starts a process: only crates/sandbox may"))
        );
    }

    #[test]
    fn sqlite_outside_store_is_refused() {
        let p = scan_text(
            "crates/graph/src/lib.rs",
            "use rusqlite::Connection;",
            true,
            &[],
        );
        assert!(
            p.iter()
                .any(|m| m.contains("names SQLite: only crates/store may"))
        );
    }

    #[test]
    fn the_core_may_not_read_a_clock_a_file_or_randomness() {
        for line in [
            "let t = std::time::Instant::now();",
            "std::fs::read(\"x\")",
            "let r = rand::random::<u8>();",
        ] {
            let p = scan_text("crates/core/src/lib.rs", line, true, &[]);
            assert!(
                p.iter()
                    .any(|m| m.contains("in the core, which does no I/O")),
                "{line}"
            );
        }
    }

    #[test]
    fn a_page_of_the_old_spec_is_refused_and_a_wiki_page_is_not() {
        let md = ".md";
        for line in [
            format!("//! The layout (Product/Code-Layout{md})."),
            format!("//! Story S101 (E15-Learning{md}): the improve box."),
            format!("/// A loop (Learning{md}, Loop B)."),
        ] {
            assert!(old_spec_path_in(&line).is_some(), "{line}");
        }
        for line in [
            format!("//! The layout (Architecture{md}, System-One-First{md})."),
            "//! Story S101 (the Backlog's E15): the improve box.".to_string(),
            format!("    path: \"wiki/House-style{md}\","),
            format!("skills/research/SKILL{md}"),
        ] {
            assert_eq!(old_spec_path_in(&line), None, "{line}");
        }
    }

    #[test]
    fn the_repos_text_cites_no_page_of_the_old_spec() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let left = old_spec_paths(&root);
        assert!(left.is_empty(), "{}", left.join("\n"));
    }

    #[test]
    fn a_domain_word_in_a_crate_is_refused_and_in_a_module_it_is_not() {
        let p = scan_text(
            "crates/graph/src/lib.rs",
            "// find every tender",
            true,
            &words(),
        );
        assert!(p.iter().any(|m| m.contains("domain word `tender`")));
        // modules/ is not scanned at all: scan_tree only reads crates/ and apps/.
        let tmp = std::env::temp_dir().join(format!("xtask-scan-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("modules/m/src")).unwrap();
        std::fs::write(tmp.join("modules/m/src/lib.rs"), "// every tender").unwrap();
        let (_, problems) = scan_tree(&tmp, &words());
        std::fs::remove_dir_all(&tmp).ok();
        assert!(problems.is_empty());
    }

    #[test]
    fn owner_rules_refuse_a_dependency_outside_its_owner() {
        let md = json!({
            "workspace_members": ["a", "b", "c"],
            "packages": [
                {"id": "a", "name": "cc-graph", "dependencies": [{"name": "rusqlite", "kind": null}]},
                {"id": "b", "name": "cc-store", "dependencies": [{"name": "rusqlite", "kind": null}]},
                {"id": "c", "name": "cc-core", "dependencies": [{"name": "tokio", "kind": null}]}
            ]
        });
        let p = owner_problems(&md);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].contains("cc-graph depends on rusqlite, which only cc-store may use"));
        assert!(p[1].contains("cc-core depends on tokio"));
    }

    /// S106: only the two composition roots may depend on the keychain crate; a crate that needs a
    /// key is handed it in memory. A test's stand-in keychain is a dev-dependency, which is allowed.
    #[test]
    fn only_a_composition_root_may_depend_on_the_keychain() {
        let md = json!({
            "workspace_members": ["a", "b", "c", "d", "e"],
            "packages": [
                {"id": "a", "name": "causal-companion", "dependencies": [{"name": "cc-keychain", "kind": null}]},
                {"id": "b", "name": "cc-cli", "dependencies": [{"name": "cc-keychain", "kind": null}]},
                {"id": "c", "name": "cc-app", "dependencies": [{"name": "cc-keychain", "kind": null}]},
                {"id": "d", "name": "cc-research", "dependencies": [{"name": "cc-keychain", "kind": "dev"}]},
                {"id": "e", "name": "cc-store", "dependencies": [{"name": "security-framework", "kind": null}]}
            ]
        });
        let p = owner_problems(&md);
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!(
            p[0],
            "cc-app depends on cc-keychain, which only causal-companion, cc-cli may use"
        );
        assert_eq!(
            p[1],
            "cc-store depends on security-framework, which only cc-keychain may use"
        );
    }

    /// S106: the workspace as it is keeps the rule: no crate but the two roots depends on the keychain.
    #[test]
    fn the_workspace_keeps_the_keychain_to_its_composition_roots() {
        let md = metadata(&workspace_root()).expect("cargo metadata");
        let p: Vec<String> = owner_problems(&md)
            .into_iter()
            .filter(|p| p.contains("cc-keychain"))
            .collect();
        assert!(p.is_empty(), "{p:?}");
    }

    /// S117: only the composition roots may depend on a tier B module's crate, and that crate depends on
    /// `sdk` alone; a test's dev-dependency is its own.
    #[test]
    fn a_tier_b_crate_is_compiled_in_by_the_roots_alone_and_depends_on_sdk_only() {
        let md = json!({
            "workspace_root": "/w",
            "workspace_members": ["j", "a", "b", "c", "d"],
            "packages": [
                {"id": "j", "name": "jots-checks", "manifest_path": "/w/modules/jots/Cargo.toml",
                 "dependencies": [{"name": "cc-sdk", "kind": null}, {"name": "cc-store", "kind": null},
                                  {"name": "serde_json", "kind": "dev"}]},
                {"id": "a", "name": "causal-companion", "manifest_path": "/w/apps/desktop/Cargo.toml",
                 "dependencies": [{"name": "jots-checks", "kind": null}]},
                {"id": "b", "name": "cc-cli", "manifest_path": "/w/apps/cli/Cargo.toml",
                 "dependencies": [{"name": "jots-checks", "kind": null}]},
                {"id": "c", "name": "cc-app", "manifest_path": "/w/crates/app/Cargo.toml",
                 "dependencies": [{"name": "jots-checks", "kind": null}]},
                {"id": "d", "name": "cc-research", "manifest_path": "/w/crates/research/Cargo.toml",
                 "dependencies": [{"name": "jots-checks", "kind": "dev"}]}
            ]
        });
        assert_eq!(tier_b_crates(&md), BTreeSet::from(["jots-checks"]));
        let p = tier_b_problems(&md);
        assert_eq!(p.len(), 2, "{p:?}");
        assert_eq!(
            p[0],
            "jots-checks, a tier B module's crate, depends on cc-store; a tier B crate depends on cc-sdk only"
        );
        assert!(
            p[1].starts_with("cc-app depends on jots-checks, a tier B module's crate"),
            "{}",
            p[1]
        );
    }

    /// S117: a crate's Rust that names a module, by its id or one of its kinds, is refused; a comment, or
    /// a word that only begins with the id, is not.
    #[test]
    fn a_crate_that_names_a_module_is_refused() {
        let ids = ["jots".to_string()];
        let text =
            "let m = \"jots\";\nlet k = \"jots.ITEM\";\n// the jots module\nlet w = \"jotsy\";";
        let p = module_id_problems("crates/app/src/lib.rs", text, &ids);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(p[0].starts_with("crates/app/src/lib.rs:1: names the module jots"));
        assert!(p[1].starts_with("crates/app/src/lib.rs:2:"));
    }

    /// S117: a tier B crate's Rust is scanned for a model, storage, socket or process call, and a
    /// module's domain words stay allowed; a module folder with no crate holds no Rust to scan.
    #[test]
    fn a_tier_b_crate_may_not_touch_storage_sockets_processes_or_models() {
        let tmp = std::env::temp_dir().join(format!("xtask-tier-b-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("modules/jots/src")).unwrap();
        std::fs::create_dir_all(tmp.join("modules/plain/src")).unwrap();
        std::fs::write(tmp.join("modules/jots/Cargo.toml"), "[package]").unwrap();
        std::fs::write(
            tmp.join("modules/jots/module.json"),
            r#"{"id":"jots","tier":"B"}"#,
        )
        .unwrap();
        std::fs::write(
            tmp.join("modules/jots/src/lib.rs"),
            "// every tender\nlet t = std::fs::read(\"x\");\nlet s = std::net::TcpStream::connect(\"a\");\nlet c = cc_models::chat();\nlet v = view.things.len();",
        )
        .unwrap();
        std::fs::write(
            tmp.join("modules/plain/src/lib.rs"),
            "std::fs::read(\"x\");",
        )
        .unwrap();
        let (count, p) = scan_modules(&tmp);
        let ids = module_ids(&tmp);
        std::fs::remove_dir_all(&tmp).ok();
        assert_eq!(count, 1, "only the module with a crate");
        assert_eq!(p.len(), 3, "{p:?}");
        assert!(
            p[0].starts_with("modules/jots/src/lib.rs:2: `std::fs` in a tier B module's crate")
        );
        assert!(p[1].contains("`std::net`"));
        assert!(p[2].contains("`cc_models`"));
        assert_eq!(ids, ["jots"]);
    }

    /// S117: the workspace as it is keeps the rule: no crate names a module the workspace carries.
    #[test]
    fn the_workspace_s_crates_name_no_module() {
        let root = workspace_root();
        assert!(
            !module_ids(&root).is_empty(),
            "the workspace carries a module"
        );
        let (_, problems) = scan_tree(&root, &[]);
        let named: Vec<&String> = problems
            .iter()
            .filter(|p| p.contains("names the module"))
            .collect();
        assert!(named.is_empty(), "{named:?}");
    }

    #[test]
    fn test_support_is_refused_outside_dev_dependencies() {
        let md = json!({
            "workspace_members": ["a", "b", "c", "d"],
            "packages": [
                {"id": "a", "name": "cc-research", "features": {},
                 "dependencies": [{"name": "cc-egress", "kind": "dev", "features": ["test-support"]}]},
                {"id": "b", "name": "causal-companion", "features": {},
                 "dependencies": [{"name": "cc-egress", "kind": null, "features": ["test-support"]}]},
                {"id": "c", "name": "cc-app",
                 "features": {"default": ["test-support"], "test-support": ["cc-egress/test-support"]},
                 "dependencies": [{"name": "cc-egress", "kind": null, "features": []}]},
                {"id": "d", "name": "cc-cli", "features": {"extras": ["cc-egress/test-support"]},
                 "dependencies": []},
                {"id": "e", "name": "elsewhere", "features": {"default": ["test-support"]},
                 "dependencies": [{"name": "other", "kind": null, "features": ["test-support"]}]}
            ]
        });
        let p = test_support_problems(&md);
        assert_eq!(p.len(), 3, "{p:?}");
        assert!(p[0].contains(
            "causal-companion enables `test-support` of cc-egress outside its dev-dependencies"
        ));
        assert!(p[1].contains("cc-app's feature `default` switches `test-support` on"));
        assert!(p[2].contains("cc-cli's feature `extras` switches `test-support` on"));
    }

    #[test]
    fn a_licence_that_does_not_fit_is_refused() {
        let md = json!({
            "workspace_members": [],
            "packages": [
                {"id": "x", "name": "copyleft", "version": "1.0.0", "license": "GPL-3.0-only"},
                {"id": "y", "name": "fine", "version": "1.0.0", "license": "MIT"},
                {"id": "z", "name": "silent", "version": "1.0.0", "license": null}
            ]
        });
        let (p, _) = licence_problems(&md);
        assert_eq!(p.len(), 2, "{p:?}");
    }
}
