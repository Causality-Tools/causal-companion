//! The harness tree (S030): what a run is told to work by, as relative paths to text. It is
//! content-hashed, and the hash is its version, so every run records the harness it ran on.
//!
//! A surface spec says which paths exist, what each may hold and who may change it; [`apply_edit`]
//! answers with the new tree and its hash, or with refusals in words, never both, so nothing it refuses
//! is ever half-applied. The pinned core sits outside the surface: its text is shipped under
//! `crates/core/prompts/core/`, a change under `core/` is refused to every author, and a tree whose
//! pinned hash is not [`PINNED_HASH`] is refused whole.
//!
//! A run's harness is [`assemble`]d from four layers: the pinned core, the module's base (H0), the
//! person's learned harness and the project's adopted one. The more specific layer wins where two give
//! the same path, and the pinned core wins over all. A learned or adopted layer built on another H0 than
//! the one assembled is suspended, saying so, until it is measured again.
//!
//! Specified on the Causal Companion wiki: Product/Harness/Harness-Tree.md.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::effect::Role;
use crate::run::{TaskKind, kind_key};

/// The answering model's system prompt.
pub(crate) const ANSWER: &str = include_str!("../prompts/core/answer.md");
/// The brief's system prompt (S241): what the lookups found, chosen for the writer.
pub(crate) const BRIEF: &str = include_str!("../prompts/core/brief.md");
/// The changing model's system prompt (S073).
pub(crate) const CHANGE: &str = include_str!("../prompts/core/change.md");
/// The drafting model's system prompt.
pub(crate) const DRAFT: &str = include_str!("../prompts/core/draft.md");
/// A part reader's system prompt.
pub(crate) const PART_READER: &str = include_str!("../prompts/core/part_reader.md");
/// The plan step's system prompt.
pub(crate) const PLAN: &str = include_str!("../prompts/core/plan.md");
/// What the repair round is told.
pub(crate) const REPAIR: &str = include_str!("../prompts/core/repair.md");
/// What a research task's steps are told after [`ANSWER`]: how an inquiry over the project's files and
/// the web goes (S082).
pub(crate) const RESEARCH: &str = include_str!("../prompts/core/research.md");
/// What a research task's plan step is told after [`PLAN`]: the seed queries and the sources that
/// bear (S082).
pub(crate) const RESEARCH_PLAN: &str = include_str!("../prompts/core/research_plan.md");
/// The summariser's system prompt.
pub(crate) const SUMMARISER: &str = include_str!("../prompts/core/summariser.md");
/// The writing model's system prompt for the unchecked kinds that end in a document: a draft, an edit
/// or a transformation (S182).
pub(crate) const WRITE: &str = include_str!("../prompts/core/write.md");
/// The system prompt for the unchecked kinds that end in `final_result`: a chat, or file work (S183).
pub(crate) const RESULT: &str = include_str!("../prompts/core/result.md");

/// The folder the pinned core sits under. Nothing under it is on the surface.
pub const CORE: &str = "core/";

/// The pinned core's files, by their path in the tree.
const PINNED: [(&str, &str); 12] = [
    ("core/answer.md", ANSWER),
    ("core/brief.md", BRIEF),
    ("core/change.md", CHANGE),
    ("core/draft.md", DRAFT),
    ("core/part_reader.md", PART_READER),
    ("core/plan.md", PLAN),
    ("core/repair.md", REPAIR),
    ("core/research.md", RESEARCH),
    ("core/research_plan.md", RESEARCH_PLAN),
    ("core/result.md", RESULT),
    ("core/summariser.md", SUMMARISER),
    ("core/write.md", WRITE),
];

/// The hash of the pinned core as this version ships it. A test holds it to the text, so a change to
/// the pinned text changes this line too, where review sees it.
pub const PINNED_HASH: &str = "280336fd0b376a4cf41ea22b705523a3a7d27d37fcce6e2bede9638b5e7c5eb2";

/// The roles a run cannot work without: their `agents/<role>.md` cannot be removed.
const REQUIRED_ROLES: [Role; 3] = [Role::Planner, Role::PartReader, Role::Summariser];

/// The most characters a skill's description may hold, as the always-on text lists it.
pub const SKILL_DESCRIPTION_CHARS: usize = 60;

/// A harness: relative path to text. Its [`Tree::hash`] is its version.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tree(BTreeMap<String, String>);

impl FromIterator<(String, String)> for Tree {
    fn from_iter<I: IntoIterator<Item = (String, String)>>(iter: I) -> Self {
        Tree(iter.into_iter().collect())
    }
}

impl Tree {
    /// The pinned core alone, as shipped.
    pub fn pinned() -> Tree {
        PINNED
            .iter()
            .map(|(p, t)| ((*p).to_string(), (*t).to_string()))
            .collect()
    }

    /// The text at `path`, if the tree holds it.
    pub fn get(&self, path: &str) -> Option<&str> {
        self.0.get(path).map(String::as_str)
    }

    /// Every path and its text, in path order.
    pub fn files(&self) -> &BTreeMap<String, String> {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// SHA-256 over the sorted paths and their texts, each length-prefixed so no two trees share an
    /// input, in lowercase hex.
    pub fn hash(&self) -> String {
        let mut h = Sha256::new();
        for (path, text) in &self.0 {
            h.update((path.len() as u64).to_be_bytes());
            h.update(path.as_bytes());
            h.update((text.len() as u64).to_be_bytes());
            h.update(text.as_bytes());
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The hash of the tree's paths under `core/` alone: the shipped tree's is [`PINNED_HASH`].
    pub fn pinned_hash(&self) -> String {
        self.0
            .iter()
            .filter(|(p, _)| under_core(p))
            .map(|(p, t)| (p.clone(), t.clone()))
            .collect::<Tree>()
            .hash()
    }
}

fn under_core(path: &str) -> bool {
    path == "core" || path.starts_with(CORE)
}

/// Who proposes an edit. A lesson comes only from a loop; nobody may change the pinned core.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    /// A learning loop (Learning.md), applying what its editors proposed.
    Loop,
    /// An editor: a structured call with no tools.
    Editor,
    /// A module's `harness` declaration, rendering its base H0.
    Module,
    /// The person.
    Person,
}

impl Author {
    fn words(self) -> &'static str {
        match self {
            Author::Loop => "a learning loop",
            Author::Editor => "an editor",
            Author::Module => "a module",
            Author::Person => "the person",
        }
    }
}

/// An edit: each path it changes, with its new text or none to remove it. Whatever it omits is
/// inherited.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub changes: BTreeMap<String, Option<String>>,
}

impl Edit {
    pub fn new() -> Edit {
        Edit::default()
    }

    /// Sets `path` to `text`.
    pub fn set(mut self, path: &str, text: &str) -> Edit {
        self.changes
            .insert(path.to_string(), Some(text.to_string()));
        self
    }

    /// Removes `path`.
    pub fn remove(mut self, path: &str) -> Edit {
        self.changes.insert(path.to_string(), None);
        self
    }

    /// An edit that sets every path of `tree` to its text.
    pub fn setting(tree: &Tree) -> Edit {
        Edit {
            changes: tree
                .files()
                .iter()
                .map(|(p, t)| (p.clone(), Some(t.clone())))
                .collect(),
        }
    }
}

/// Why the validator refused a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "refused", rename_all = "snake_case")]
pub enum Why {
    /// The path is not on the surface spec.
    OffTheSpec,
    /// It names a task kind there is none of.
    NoSuchKind { kind: String },
    /// It names a role there is none of.
    NoSuchRole { role: String },
    /// Its text is empty.
    Empty,
    /// Its text is longer than its place's cap.
    OverCap { cap: usize, chars: usize },
    /// A skill without a name, or named otherwise than its kind.
    SkillUnnamed,
    /// A skill without a description of at most [`SKILL_DESCRIPTION_CHARS`] characters.
    SkillUndescribed,
    /// A `checks.md` that removes a line: checks change only by adding.
    CheckRemoved { line: String },
    /// A required role's file removed.
    RequiredRole { role: String },
    /// A lesson from anyone but a loop.
    LessonNotFromLoop,
    /// A change under `core/`.
    PinnedCore,
    /// The tree's pinned core is not the one this version ships: the whole tree is refused.
    WrongPinnedHash { hash: String },
    /// The edit removes a path the tree does not hold.
    NothingToRemove,
}

/// One refusal: the path refused (empty when the whole tree is), why, and in words for whoever
/// proposed the edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    pub path: String,
    pub why: Why,
    pub words: String,
}

impl Refusal {
    fn new(path: &str, why: Why, by: Author) -> Refusal {
        let words = match &why {
            Why::OffTheSpec => format!(
                "{path} is not on the harness's surface: the paths are {}.",
                SURFACE
                    .iter()
                    .map(|p| p.pattern)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Why::NoSuchKind { kind } => {
                format!("{path} names the kind {kind}, and there is no task of that kind.")
            }
            Why::NoSuchRole { role } => {
                format!("{path} names the role {role}, and there is no such role.")
            }
            Why::Empty => format!("{path} is empty; to take it out, remove it instead."),
            Why::OverCap { cap, chars } => {
                format!("{path} holds {chars} characters, over its cap of {cap}.")
            }
            Why::SkillUnnamed => {
                format!("{path} needs a name in its front matter, the same as its folder's kind.")
            }
            Why::SkillUndescribed => format!(
                "{path} needs a description in its front matter of at most {SKILL_DESCRIPTION_CHARS} characters."
            ),
            Why::CheckRemoved { line } => {
                format!("{path} would remove the check \"{line}\"; checks change only by adding.")
            }
            Why::RequiredRole { role } => {
                format!("{path} is the {role} role, which a run needs, so it cannot be removed.")
            }
            Why::LessonNotFromLoop => format!(
                "{path} is a lesson, and lessons come only from a learning loop, not {}.",
                by.words()
            ),
            Why::PinnedCore => format!(
                "{path} is in the pinned core, which nobody may change, {} included.",
                by.words()
            ),
            Why::WrongPinnedHash { hash } => format!(
                "This harness's pinned core is not the one this version ships (its hash is {hash}, not {PINNED_HASH}), so the whole harness is refused."
            ),
            Why::NothingToRemove => {
                format!("{path} is not in the harness, so there is nothing to remove.")
            }
        };
        Refusal {
            path: path.to_string(),
            why,
            words,
        }
    }
}

/// How a place on the surface may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Yes,
    /// Only by adding lines.
    OnlyByAdding,
    /// By the learning loops only.
    LoopsOnly,
}

/// A place on the surface: its path pattern, its cap in characters (`assumption`) and how it changes.
#[derive(Debug, Clone, Copy)]
struct Place {
    pattern: &'static str,
    cap: usize,
    change: Change,
}

/// The surface spec (Harness-Tree.md, "The surfaces").
const SURFACE: [Place; 8] = [
    Place {
        pattern: "approach.md",
        cap: 2_000,
        change: Change::Yes,
    },
    Place {
        pattern: "checks.md",
        cap: 2_000,
        change: Change::OnlyByAdding,
    },
    Place {
        pattern: "lessons/<slug>.md",
        cap: 700,
        change: Change::LoopsOnly,
    },
    Place {
        pattern: "tools.md",
        cap: 4_000,
        change: Change::Yes,
    },
    Place {
        pattern: "agents/<role>.md",
        cap: 4_000,
        change: Change::Yes,
    },
    Place {
        pattern: "skills/<kind>/SKILL.md",
        cap: 4_000,
        change: Change::Yes,
    },
    Place {
        pattern: "recipes/<kind>.md",
        cap: 3_000,
        change: Change::Yes,
    },
    Place {
        pattern: "hooks.md",
        cap: 2_000,
        change: Change::Yes,
    },
];

/// What a path matched on the surface: its place and the name in its placeholder, if any.
struct Found {
    place: Place,
    name: Option<String>,
}

/// The place `path` is on, matching each segment; a placeholder takes one segment, and `<slug>.md`
/// a segment ending `.md`.
fn place_of(path: &str) -> Option<Found> {
    let segments: Vec<&str> = path.split('/').collect();
    SURFACE.iter().find_map(|place| {
        let pattern: Vec<&str> = place.pattern.split('/').collect();
        if pattern.len() != segments.len() {
            return None;
        }
        let mut name = None;
        for (want, got) in pattern.iter().zip(&segments) {
            if let Some(inner) = want.strip_prefix('<') {
                let (_, suffix) = inner.split_once('>')?;
                let stem = got.strip_suffix(suffix)?;
                if stem.is_empty() {
                    return None;
                }
                name = Some(stem.to_string());
            } else if want != got {
                return None;
            }
        }
        Some(Found {
            place: *place,
            name,
        })
    })
}

/// A slug: lowercase letters, digits and hyphens.
fn is_slug(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The front matter's `key: value` lines, when the text opens with a `---` block.
fn front_matter(text: &str) -> Option<BTreeMap<String, String>> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let end = rest.find("\n---")?;
    Some(
        rest[..end]
            .lines()
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| {
                let v = v.trim();
                let v = v
                    .strip_prefix('"')
                    .and_then(|x| x.strip_suffix('"'))
                    .unwrap_or(v);
                (k.trim().to_string(), v.to_string())
            })
            .collect(),
    )
}

/// The non-blank lines of a text, trimmed.
fn lines(text: &str) -> BTreeSet<&str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect()
}

/// What the surface admits: the task kinds a skill or recipe may be for, and the roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Surface {
    kinds: BTreeSet<String>,
    roles: BTreeSet<String>,
    required: BTreeSet<String>,
}

fn role_key(r: Role) -> String {
    serde_json::to_value(r)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

impl Surface {
    /// The surface as this version ships it: the core's task kinds and roles.
    pub fn shipped() -> Surface {
        let kinds = [
            TaskKind::Answer,
            TaskKind::Research,
            TaskKind::Fill,
            TaskKind::Draft,
            TaskKind::Edit,
            TaskKind::Transform,
            TaskKind::Organise,
            TaskKind::Chat,
            TaskKind::General,
            TaskKind::Change,
        ];
        let roles = [
            Role::Planner,
            Role::PartReader,
            Role::Extractor,
            Role::Summariser,
            Role::Checker,
            Role::Drafter,
        ];
        Surface {
            kinds: kinds.iter().map(|k| kind_key(*k).to_string()).collect(),
            roles: roles.iter().map(|r| role_key(*r)).collect(),
            required: REQUIRED_ROLES.iter().map(|r| role_key(*r)).collect(),
        }
    }

    /// Validates `edit` on `tree` by `by`: the new tree and its hash, or every refusal, never both.
    pub fn apply(&self, tree: &Tree, edit: &Edit, by: Author) -> Result<Applied, Vec<Refusal>> {
        let pinned = tree.pinned_hash();
        if pinned != PINNED_HASH {
            return Err(vec![Refusal::new(
                "",
                Why::WrongPinnedHash { hash: pinned },
                by,
            )]);
        }
        let mut refusals = Vec::new();
        // An inherited path must be on the surface too, so a tree off the spec never passes.
        for path in tree.files().keys() {
            if !under_core(path)
                && !edit.changes.contains_key(path)
                && let Some(why) = self.off_spec(path)
            {
                refusals.push(Refusal::new(path, why, by));
            }
        }
        for (path, text) in &edit.changes {
            if let Some(why) = self.refused(tree, path, text.as_deref(), by) {
                refusals.push(Refusal::new(path, why, by));
            }
        }
        if !refusals.is_empty() {
            return Err(refusals);
        }
        let mut files = tree.files().clone();
        for (path, text) in &edit.changes {
            match text {
                Some(t) => files.insert(path.clone(), t.clone()),
                None => files.remove(path),
            };
        }
        let tree = Tree(files);
        let hash = tree.hash();
        Ok(Applied { tree, hash })
    }

    /// Why a path is not on the surface, if it is not.
    fn off_spec(&self, path: &str) -> Option<Why> {
        if under_core(path) {
            return Some(Why::PinnedCore);
        }
        let Some(found) = place_of(path) else {
            return Some(Why::OffTheSpec);
        };
        let name = found.name.unwrap_or_default();
        match found.place.pattern {
            "lessons/<slug>.md" if !is_slug(&name) => Some(Why::OffTheSpec),
            "agents/<role>.md" if !self.roles.contains(&name) => {
                Some(Why::NoSuchRole { role: name })
            }
            "skills/<kind>/SKILL.md" | "recipes/<kind>.md" if !self.kinds.contains(&name) => {
                Some(Why::NoSuchKind { kind: name })
            }
            _ => None,
        }
    }

    /// Why one change is refused, if it is.
    fn refused(&self, tree: &Tree, path: &str, text: Option<&str>, by: Author) -> Option<Why> {
        if let Some(why) = self.off_spec(path) {
            return Some(why);
        }
        let found = place_of(path)?;
        let name = found.name.unwrap_or_default();
        if found.place.change == Change::LoopsOnly && by != Author::Loop {
            return Some(Why::LessonNotFromLoop);
        }
        let old = tree.get(path);
        let Some(text) = text else {
            if old.is_none() {
                return Some(Why::NothingToRemove);
            }
            if found.place.pattern == "agents/<role>.md" && self.required.contains(&name) {
                return Some(Why::RequiredRole { role: name });
            }
            if found.place.change == Change::OnlyByAdding
                && let Some(line) = old.and_then(|o| lines(o).into_iter().next())
            {
                return Some(Why::CheckRemoved {
                    line: line.to_string(),
                });
            }
            return None;
        };
        if text.trim().is_empty() {
            return Some(Why::Empty);
        }
        let chars = text.chars().count();
        if chars > found.place.cap {
            return Some(Why::OverCap {
                cap: found.place.cap,
                chars,
            });
        }
        if found.place.change == Change::OnlyByAdding
            && let Some(old) = old
        {
            let new = lines(text);
            if let Some(line) = lines(old).into_iter().find(|l| !new.contains(l)) {
                return Some(Why::CheckRemoved {
                    line: line.to_string(),
                });
            }
        }
        if found.place.pattern == "skills/<kind>/SKILL.md" {
            let front = front_matter(text).unwrap_or_default();
            if front.get("name").map(|n| n.trim()) != Some(name.as_str()) {
                return Some(Why::SkillUnnamed);
            }
            let description = front.get("description").map(|d| d.trim()).unwrap_or("");
            if description.is_empty() || description.chars().count() > SKILL_DESCRIPTION_CHARS {
                return Some(Why::SkillUndescribed);
            }
        }
        None
    }
}

/// What a valid edit gives: the new tree and its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub tree: Tree,
    pub hash: String,
}

/// Validates `edit` on `tree` by `by` against the shipped surface: the new tree and its hash, or the
/// refusals in words, never both.
pub fn apply_edit(tree: &Tree, edit: &Edit, by: Author) -> Result<Applied, Vec<Refusal>> {
    Surface::shipped().apply(tree, edit, by)
}

/// A layer above the module's base: its files, and the hash of the base (H0) it was built and measured
/// on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    pub tree: Tree,
    #[serde(default)]
    pub base: Option<String>,
}

/// Which layer of a run's harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerName {
    /// The person's learned harness: what measured wins across their projects promoted.
    Learned,
    /// The project's adopted harness: what won in this project.
    Adopted,
}

impl LayerName {
    fn words(self) -> &'static str {
        match self {
            LayerName::Learned => "The harness learned across your projects",
            LayerName::Adopted => "This project's adopted harness",
        }
    }
}

/// A layer left out of a run's harness, and why, in the person's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suspended {
    pub layer: LayerName,
    pub words: String,
}

/// A run's harness: the assembled tree, its hash, and the layers left out of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assembled {
    pub tree: Tree,
    pub hash: String,
    #[serde(default)]
    pub suspended: Vec<Suspended>,
}

impl Default for Assembled {
    /// The pinned core alone: what a run works by while there is no module base and nothing learned.
    fn default() -> Self {
        let tree = Tree::pinned();
        Assembled {
            hash: tree.hash(),
            tree,
            suspended: Vec::new(),
        }
    }
}

impl Assembled {
    /// Why a run must not start on this harness, in words: a pinned core that is not the shipped one,
    /// a hash that is not its tree's, or a path off the surface.
    pub fn refused(&self) -> Option<String> {
        let refusals = match apply_edit(&self.tree, &Edit::new(), Author::Loop) {
            Err(r) => r,
            Ok(a) if a.hash != self.hash => {
                return Some(format!(
                    "This harness's hash is recorded as {}, but its tree hashes to {}, so it is refused.",
                    self.hash, a.hash
                ));
            }
            Ok(_) => return None,
        };
        Some(
            refusals
                .iter()
                .map(|r| r.words.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

/// Assembles a run's harness from its four layers: the pinned core, the module's base `h0`, the
/// person's `learned` layer and the project's `adopted` one, each applied over the one before, so the
/// more specific wins, and none may touch the pinned core. A pinned core that is not the shipped one,
/// or a base the validator refuses, refuses the whole harness. A learned or adopted layer built on
/// another base than `h0`, or one the validator refuses, is left out whole and suspended, saying so.
pub fn assemble(
    pinned: &Tree,
    h0: &Tree,
    learned: &Layer,
    adopted: &Layer,
) -> Result<Assembled, Vec<Refusal>> {
    let surface = Surface::shipped();
    // The pinned layer is the shipped core and nothing else.
    let hash = pinned.hash();
    if hash != PINNED_HASH {
        return Err(vec![Refusal::new(
            "",
            Why::WrongPinnedHash { hash },
            Author::Module,
        )]);
    }
    let mut tree = surface
        .apply(pinned, &Edit::setting(h0), Author::Module)?
        .tree;
    let base = h0.hash();
    let mut suspended = Vec::new();
    for (name, layer) in [(LayerName::Learned, learned), (LayerName::Adopted, adopted)] {
        if layer.tree.is_empty() {
            continue;
        }
        if layer.base.as_deref() != Some(base.as_str()) {
            suspended.push(Suspended {
                layer: name,
                words: format!(
                    "{} was built on an older module base, so it is suspended until it is measured again.",
                    name.words()
                ),
            });
            continue;
        }
        match surface.apply(&tree, &Edit::setting(&layer.tree), Author::Loop) {
            Ok(a) => tree = a.tree,
            Err(refusals) => suspended.push(Suspended {
                layer: name,
                words: format!(
                    "{} is left out of this run: {}",
                    name.words(),
                    refusals
                        .iter()
                        .map(|r| r.words.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                ),
            }),
        }
    }
    let hash = tree.hash();
    Ok(Assembled {
        tree,
        hash,
        suspended,
    })
}
