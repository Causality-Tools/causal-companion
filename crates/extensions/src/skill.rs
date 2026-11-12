//! A skill (S077): an agentskills.io-shaped folder with a `SKILL.md`, as Claude, Codex, goose and Hermes
//! Agent write them. The loader honours `name`, `description`, `disable-model-invocation`, `paths` and
//! `argument-hint`; it reports `allowed-tools` and every `` !`cmd` `` in the body as never honoured, and
//! refuses what no approval can give. The model sees a skill's name and a description of at most
//! [`CATALOGUE_CHARS`] characters until it is used; its body loads only then. Each script is a tool at
//! class (b), off until it can run in the add-on sandbox. [`check_skill`] is `harness check-skill`: the
//! install's own check, reporting every problem at once.

use crate::ExtensionError;
use crate::frontmatter::{self, FrontMatter, Value};
use crate::inspect::{Kind, MCP_MANIFEST, SKILL_FILE, ToolView, inspect};
use crate::install::Record;
use crate::tree;
use cc_approvals::ApprovalClass;
use cc_sandbox::{Policy, Sandbox};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The most characters of a skill's description the catalogue carries.
pub const CATALOGUE_CHARS: usize = 60;

/// The most characters a skill's whole description may hold, as the agentskills.io core says.
pub(crate) const DESCRIPTION_CHARS: usize = 1024;

/// The front matter fields the loader honours.
pub const HONOURED: [&str; 7] = [
    "name",
    "description",
    "disable-model-invocation",
    "paths",
    "argument-hint",
    "kind",
    "checklist",
];

/// Front matter that would widen what a skill may do without asking: never honoured, reported.
pub const NOT_HONOURED: [&str; 1] = ["allowed-tools"];

/// What the honoured fields beyond its name and description say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillFields {
    /// `disable-model-invocation: true`: only the person uses it, so the model is never shown it.
    #[serde(default)]
    pub person_only: bool,
    /// `paths`: the files it is for, as globs, shown beside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// `argument-hint`: what it takes, shown to the person and the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
    /// `kind`: the kind of task starting it sets, by its key, one of the eight (S220, `assumption`: a
    /// skill names one kind, and starting it sets the turn's kind, which the person can change).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// `checklist`: what an item of the work is and where the items are found (S220, `assumption`): the
    /// skill's first use in a project draws its checklist from the project's documents by it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checklist: Option<String>,
}

/// What reading a skill shows beyond what any add-on shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillView {
    pub fields: SkillFields,
    /// The honoured fields it gives, by name.
    pub honoured: Vec<String>,
    /// Its description for the catalogue: the description itself where it fits, else none until the
    /// person gives one at install.
    pub short: Option<String>,
    /// Where its description is longer than the catalogue carries, the short form the install offers:
    /// its first sentence, trimmed to fit (`assumption`).
    pub offered: Option<String>,
    /// What is never honoured here: `allowed-tools`, and each `` !`cmd` `` in its body by its line.
    pub not_honoured: Vec<String>,
    /// Its files under `references/`, which the body may point at.
    pub references: Vec<String>,
}

/// What an installed skill's record keeps beyond any add-on's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRecord {
    pub fields: SkillFields,
    /// The description the catalogue carries, at most [`CATALOGUE_CHARS`] characters.
    pub short: String,
}

/// Reads the honoured fields from a skill's front matter, refusing a value of the wrong shape.
pub(crate) fn fields(fm: &FrontMatter) -> Result<(SkillFields, Vec<String>), String> {
    let honoured = HONOURED
        .iter()
        .filter(|k| fm.get(k).is_some())
        .map(|k| (*k).to_string())
        .collect();
    let person_only = match fm.get("disable-model-invocation") {
        None => false,
        Some(Value::Text(t)) => match t.trim() {
            "true" => true,
            "false" | "" => false,
            other => {
                return Err(format!(
                    "gives disable-model-invocation as {other:?}, which is neither true nor false"
                ));
            }
        },
        Some(_) => return Err("gives disable-model-invocation as other than true or false".into()),
    };
    let paths = match fm.get("paths") {
        None => Vec::new(),
        Some(Value::Text(t)) => t
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::List(items)) => items
            .iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        Some(Value::Map(_)) => return Err("gives paths as keys, not as a list of globs".into()),
    };
    let argument_hint = match fm.get("argument-hint") {
        None => None,
        Some(Value::Text(t)) => Some(t.trim().to_string()).filter(|t| !t.is_empty()),
        // `argument-hint: [issue]`, as Claude Code writes it, reads as a list: kept as written.
        Some(Value::List(items)) => Some(
            items
                .iter()
                .map(|i| format!("[{i}]"))
                .collect::<Vec<_>>()
                .join(" "),
        ),
        Some(Value::Map(_)) => return Err("gives argument-hint as keys, not as words".into()),
    };
    if argument_hint
        .as_deref()
        .is_some_and(|h| h.chars().count() > 200)
    {
        return Err("gives an argument-hint longer than 200 characters".into());
    }
    // A kind of task that does not exist is refused (S220): one of the eight, by its key.
    let kind = match fm.get("kind") {
        None => None,
        Some(Value::Text(t)) => {
            let key = t.trim();
            if key.is_empty() {
                None
            } else if cc_core::TaskKind::ALL
                .iter()
                .any(|k| cc_core::kind_key(*k) == key)
            {
                Some(key.to_string())
            } else {
                let kinds: Vec<&str> = cc_core::TaskKind::ALL
                    .iter()
                    .map(|k| cc_core::kind_key(*k))
                    .collect();
                return Err(format!(
                    "gives kind as {key:?}, which is not a kind of task: one of {}",
                    kinds.join(", ")
                ));
            }
        }
        Some(_) => return Err("gives kind as other than one word".into()),
    };
    let checklist = match fm.get("checklist") {
        None => None,
        Some(Value::Text(t)) => Some(t.trim().to_string()).filter(|t| !t.is_empty()),
        Some(_) => return Err("gives checklist as other than a line of words".into()),
    };
    if checklist
        .as_deref()
        .is_some_and(|c| c.chars().count() > 300)
    {
        return Err("gives a checklist longer than 300 characters".into());
    }
    Ok((
        SkillFields {
            person_only,
            paths,
            argument_hint,
            kind,
            checklist,
        },
        honoured,
    ))
}

/// Every `` !`cmd` `` in a skill's text after its front matter, each with its line in the file: a command
/// another agent would run before the model reads the body. It is never run here.
pub(crate) fn commands(text: &str) -> Vec<String> {
    let Some(body) = frontmatter::body(text) else {
        return Vec::new();
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let first = text[..text.len() - body.len()].lines().count() + 1;
    let mut out = Vec::new();
    for (i, line) in body.lines().enumerate() {
        let mut rest = line;
        while let Some(at) = rest.find("!`") {
            let after = &rest[at + 2..];
            let Some(end) = after.find('`') else { break };
            let cmd = &after[..end];
            if !cmd.trim().is_empty() {
                out.push(format!("line {}: !`{cmd}`", first + i));
            }
            rest = &after[end + 1..];
        }
    }
    out
}

/// The short description the install offers for a description longer than the catalogue carries: its
/// first sentence, cut at a word to fit with an ellipsis where it is still too long (`assumption`).
pub fn short_offer(description: &str) -> String {
    let flat = description.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut first = flat.as_str();
    for (i, c) in flat.char_indices() {
        if matches!(c, '.' | '!' | '?') {
            let next = flat[i + c.len_utf8()..].chars().next();
            if next.is_none_or(char::is_whitespace) {
                first = &flat[..i + c.len_utf8()];
                break;
            }
        }
    }
    if first.chars().count() <= CATALOGUE_CHARS {
        return first.to_string();
    }
    // Room for the ellipsis: whole words up to 59 characters.
    let mut cut = String::new();
    for word in first.split(' ') {
        let len = cut.chars().count() + usize::from(!cut.is_empty()) + word.chars().count();
        if len > CATALOGUE_CHARS - 1 {
            break;
        }
        if !cut.is_empty() {
            cut.push(' ');
        }
        cut.push_str(word);
    }
    if cut.is_empty() {
        cut = first.chars().take(CATALOGUE_CHARS - 1).collect();
    }
    let cut = cut.trim_end_matches([',', ';', ':', ' ']);
    format!("{cut}…")
}

/// A short description the person gave: one line of at most [`CATALOGUE_CHARS`] characters.
pub(crate) fn check_short(given: &str) -> Result<String, String> {
    let s = given.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.is_empty() {
        return Err("its short description is empty".into());
    }
    let n = s.chars().count();
    if n > CATALOGUE_CHARS {
        return Err(format!(
            "its short description is {n} characters, and the catalogue carries {CATALOGUE_CHARS} at most"
        ));
    }
    Ok(s)
}

/// What a skill's read shows, from its front matter, its text and its files.
pub(crate) fn view(
    fm: &FrontMatter,
    text: &str,
    description: &str,
    files: &[String],
) -> Result<SkillView, String> {
    let (fields, honoured) = fields(fm)?;
    let fits = description.chars().count() <= CATALOGUE_CHARS;
    let mut not_honoured: Vec<String> = NOT_HONOURED
        .iter()
        .filter(|k| fm.get(k).is_some())
        .map(|k| (*k).to_string())
        .collect();
    not_honoured.extend(commands(text));
    Ok(SkillView {
        fields,
        honoured,
        short: fits.then(|| description.to_string()),
        offered: (!fits).then(|| short_offer(description)),
        not_honoured,
        references: files
            .iter()
            .filter(|f| f.starts_with("references/"))
            .cloned()
            .collect(),
    })
}

/// Each script of a skill as the tool it would be: at class (b), and never pinned by a schema, since a
/// script takes documents as its arguments. How the model calls one is not settled (`assumption`).
pub(crate) fn script_tools(scripts: &[String]) -> Vec<ToolView> {
    scripts
        .iter()
        .map(|s| ToolView {
            name: s.clone(),
            description: format!("Runs {s} in the add-on sandbox, with documents as arguments."),
            class: ApprovalClass::B,
            input_schema: None,
            hash: None,
        })
        .collect()
}

/// What the record of a skill installed as the person approved it keeps: its description for the
/// catalogue is its own where it fits, else the one the person gave, which must fit.
pub(crate) fn record(
    name: &str,
    view: &SkillView,
    given: Option<&str>,
) -> Result<SkillRecord, ExtensionError> {
    let refuse = |why: String| ExtensionError::ShortDescription {
        name: name.to_string(),
        why,
        offered: view
            .offered
            .clone()
            .or_else(|| view.short.clone())
            .unwrap_or_default(),
    };
    let short = match (given.map(str::trim).filter(|g| !g.is_empty()), &view.short) {
        (Some(g), _) => check_short(g).map_err(refuse)?,
        (None, Some(own)) => own.clone(),
        (None, None) => {
            return Err(refuse(format!(
                "its description is longer than the {CATALOGUE_CHARS} characters the catalogue carries, and no short one was given"
            )));
        }
    };
    Ok(SkillRecord {
        fields: view.fields.clone(),
        short,
    })
}

/// A skill installed, read again from its folder and checked against what was approved: what the
/// catalogue shows of it, its body on use, and its scripts, off until they can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    /// Its description in the catalogue, at most [`CATALOGUE_CHARS`] characters.
    pub short: String,
    pub fields: SkillFields,
    pub scripts: Vec<String>,
    pub folder: PathBuf,
}

impl Skill {
    /// The installed skill `record` names. One whose files have changed since they were approved is
    /// refused, so what was approved is what loads.
    pub fn of(record: &Record) -> Result<Skill, ExtensionError> {
        if record.kind != Kind::Skill {
            return Err(ExtensionError::NotASkill(record.name.clone()));
        }
        let now = inspect(&record.folder)?;
        if now.content != record.content {
            return Err(ExtensionError::NotApproved);
        }
        let view = now
            .skill
            .ok_or_else(|| ExtensionError::NotASkill(record.name.clone()))?;
        // A record from before short descriptions were kept carries none: the offered one stands in.
        let (fields, short) = match &record.skill {
            Some(kept) => (kept.fields.clone(), kept.short.clone()),
            None => {
                let short = view
                    .short
                    .clone()
                    .or(view.offered.clone())
                    .unwrap_or_default();
                (view.fields, short)
            }
        };
        Ok(Skill {
            name: record.name.clone(),
            short,
            fields,
            scripts: record.scripts.clone(),
            folder: record.folder.clone(),
        })
    }

    /// A skill in the box (S220): read, validated and loaded from its folder exactly as an added skill's
    /// files are, with no install, since it ships with the app. Refused where an added one would be.
    pub fn in_the_box(folder: &Path) -> Result<Skill, ExtensionError> {
        let view = inspect(folder)?;
        if view.kind != Kind::Skill {
            return Err(ExtensionError::NotASkill(view.name.clone()));
        }
        let skill = view
            .skill
            .clone()
            .ok_or_else(|| ExtensionError::NotASkill(view.name.clone()))?;
        let short = skill
            .short
            .clone()
            .or(skill.offered.clone())
            .unwrap_or_default();
        Ok(Skill {
            name: view.name,
            short,
            fields: skill.fields,
            scripts: view.scripts,
            folder: folder.to_path_buf(),
        })
    }

    /// Its body, the prompt text it gives once used, read from its installed folder.
    pub fn body(&self) -> Result<String, ExtensionError> {
        let path = self.folder.join(SKILL_FILE);
        let text = std::fs::read_to_string(&path)
            .map_err(|e| ExtensionError::io(format!("Reading {}", path.display()), e))?;
        Ok(frontmatter::body(&text)
            .unwrap_or_default()
            .trim()
            .to_string())
    }

    /// The policy a script of it would run under: the add-on's, reading only its own folder.
    pub fn policy(&self) -> Policy {
        Policy::AddOn {
            code: vec![self.folder.clone()],
            proxy: None,
        }
    }

    /// Runs `script`, one of its scripts, in `sandbox`. A script runs only in the add-on sandbox, so where
    /// that fails its self-check the script is off and says why; where it holds the script is still off,
    /// since how the model calls a skill's script is not settled. Nothing it holds runs.
    pub fn run_script(
        &self,
        script: &str,
        sandbox: &Sandbox,
    ) -> Result<std::convert::Infallible, ExtensionError> {
        if !self.scripts.iter().any(|s| s == script) {
            return Err(ExtensionError::NoSuchScript {
                name: self.name.clone(),
                script: script.to_string(),
            });
        }
        let held = if self.policy().needs_sandbox() {
            sandbox.self_check().err()
        } else {
            None
        };
        Err(ExtensionError::CannotRunYet {
            name: format!("{}'s script {script}", self.name),
            why: script_off_why(held),
        })
    }
}

/// Why a skill's script is off, given why the sandbox fails its self-check, if it does.
pub(crate) fn script_off_why(sandbox_fails: Option<String>) -> String {
    match sandbox_fails {
        Some(why) => format!(
            "a skill's script runs only in the add-on sandbox, which does not hold here ({why})"
        ),
        None => "a skill's script runs only in the add-on sandbox, and the app cannot call one yet"
            .into(),
    }
}

/// What `harness check-skill` found in a skill's folder: every problem at once, what it reports, and the
/// hash of its file set, since a changed file set voids an approval.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCheck {
    pub name: Option<String>,
    /// What the install would refuse, each naming its field or file.
    pub problems: Vec<String>,
    /// The honoured fields it gives.
    pub honoured: Vec<String>,
    /// Its description where the catalogue carries it whole.
    pub short: Option<String>,
    /// Where its description is longer than the catalogue carries, the short form the install offers.
    pub offered: Option<String>,
    /// What it gives that is never honoured here: `allowed-tools` and each `` !`cmd` ``.
    pub not_honoured: Vec<String>,
    /// Front matter keys nothing here acts on.
    pub not_used: Vec<String>,
    /// Every script, each run only in the add-on sandbox and asking at class (b).
    pub scripts: Vec<String>,
    pub references: Vec<String>,
    pub files: usize,
    /// The SHA-256 over its whole file set, where its files could be read.
    pub content: Option<String>,
}

impl SkillCheck {
    /// Whether the install would take it.
    pub fn passes(&self) -> bool {
        self.problems.is_empty()
    }
}

/// Checks the skill whose folder is `dir`, as the install does, and reports every problem at once rather
/// than the first. Nothing in it is run.
pub fn check_skill(dir: &Path) -> SkillCheck {
    let mut c = SkillCheck::default();
    match tree::walk(dir) {
        Ok(t) => {
            if t.has(MCP_MANIFEST) {
                c.problems.push(format!(
                    "{MCP_MANIFEST}: it is an MCP server's, and a skill has none"
                ));
            }
            c.files = t.files.len();
            c.references = t
                .files
                .iter()
                .filter(|f| f.rel.starts_with("references/"))
                .map(|f| f.rel.clone())
                .collect();
            c.scripts = crate::inspect::scripts_of(&t, None);
            c.content = Some(t.content);
        }
        Err(e) => c.problems.push(format!("its files: {e}")),
    }
    let text = match std::fs::read_to_string(dir.join(SKILL_FILE)) {
        Ok(t) => t,
        Err(e) => {
            c.problems
                .push(format!("{SKILL_FILE}: cannot be read as text ({e})"));
            return c;
        }
    };
    let keys = match frontmatter::keys_and_lines(&text) {
        Ok((keys, _)) => keys,
        Err(why) => {
            c.problems.push(format!("{SKILL_FILE}: {why}"));
            return c;
        }
    };
    for (key, value) in &keys {
        if let Some(why) = crate::inspect::risky(key, value) {
            c.problems.push(format!("{key}: refused, as {why}"));
        }
    }
    c.not_honoured.extend(commands(&text));
    let fm = match frontmatter::read(&text) {
        Ok(fm) => fm,
        Err(why) => {
            c.problems.push(format!("{SKILL_FILE}: {why}"));
            return c;
        }
    };
    let folder = dir
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    match fm.get("name").and_then(Value::text).map(str::trim) {
        None | Some("") => c.problems.push("name: missing".into()),
        Some(name) => {
            if let Err(e) = crate::inspect::check_name(name, SKILL_FILE) {
                c.problems.push(format!("name: {}", why_of(&e)));
            } else if name != folder {
                c.problems.push(format!(
                    "name: {name:?} is not its folder's name, {folder:?}, as the agentskills.io core requires"
                ));
            }
            c.name = Some(name.to_string());
        }
    }
    match fm.get("description").and_then(Value::text).map(str::trim) {
        None | Some("") => c.problems.push("description: missing".into()),
        Some(d) if d.chars().count() > DESCRIPTION_CHARS => c.problems.push(format!(
            "description: longer than the {DESCRIPTION_CHARS} characters a skill's description may hold"
        )),
        Some(d) if d.chars().count() > CATALOGUE_CHARS => c.offered = Some(short_offer(d)),
        Some(d) => c.short = Some(d.to_string()),
    }
    match fields(&fm) {
        Ok((_, honoured)) => c.honoured = honoured,
        Err(why) => c.problems.push(format!("{SKILL_FILE}: {why}")),
    }
    if let Some(Value::Map(m)) = fm.get("metadata")
        && let Some((_, v)) = m.iter().find(|(k, _)| k == "version")
        && let Err(e) = crate::inspect::check_version(v)
    {
        c.problems.push(format!("metadata.version: {}", why_of(&e)));
    }
    for (k, _) in &fm.fields {
        if NOT_HONOURED.contains(&k.as_str()) {
            c.not_honoured.insert(0, k.clone());
        } else if !HONOURED.contains(&k.as_str())
            && !crate::inspect::SKILL_KEYS.contains(&k.as_str())
        {
            c.not_used.push(k.clone());
        }
    }
    c
}

fn why_of(e: &ExtensionError) -> String {
    match e {
        ExtensionError::BadManifest { why, .. } => why.clone(),
        other => other.to_string(),
    }
}
