//! Modules (S139): domain packs as data, under the workspace's `modules/` folder, carried in the binary.
//! A module brings namespaced kinds of thing and link (`module.TYPE`), what each of its links may join,
//! and guidance for extraction. A project switches modules on; its ontology is the base and theirs.
//! A module may declare its harness base, H0 (S030): each path of the harness tree and the file in its
//! folder that holds its text; a run's harness is the pinned core and the base of the modules switched on.

use crate::{AppError, Result};
use cc_catalogue::Entry;
use cc_core::{Assembled, Layer, Tree};
use cc_graph::Ontology;
use cc_store::ProjectStore;
use serde::Deserialize;
use std::collections::BTreeMap;

include!(concat!(env!("OUT_DIR"), "/modules.rs"));

#[derive(Debug, Clone, Deserialize)]
struct Manifest {
    name: String,
    title: String,
    about: String,
    #[serde(default)]
    nodes: Vec<NodeType>,
    #[serde(default)]
    edges: Vec<EdgeType>,
    #[serde(default)]
    guidance: Option<String>,
    /// Its harness base, H0: each path in the harness tree, and the file in its folder holding its text.
    #[serde(default)]
    harness: BTreeMap<String, String>,
}

/// A module as the app reads it: its manifest, its guidance's text and its harness base.
pub(crate) struct Loaded {
    manifest: Manifest,
    guidance: Option<String>,
    pub(crate) harness: Tree,
}

#[derive(Debug, Clone, Deserialize)]
struct NodeType {
    #[serde(rename = "type")]
    kind: String,
    refines: String,
}

#[derive(Debug, Clone, Deserialize)]
struct EdgeType {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    from: Vec<String>,
    #[serde(default)]
    to: Vec<String>,
}

/// A module the person may switch on for a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    /// The name a project switches it on by: its namespace.
    pub name: String,
    pub title: String,
    pub about: String,
    /// Its kinds of thing and link, for the person to see.
    pub kinds: Vec<String>,
}

fn bad(module: &str, why: impl std::fmt::Display) -> AppError {
    AppError::Work(Entry::new(
        "app/module-unreadable",
        format!("The module {module} could not be read ({why})."),
        "This is a fault in the app's build; report it.",
    ))
}

/// Reads one module: its manifest and the files it names, each of which must be in its folder.
pub(crate) fn load(folder: &str, json: &str, files: &[(&str, &str)]) -> Result<Loaded> {
    let m: Manifest = serde_json::from_str(json).map_err(|e| bad(folder, e))?;
    let text = |file: &str, what: &str| {
        files
            .iter()
            .find(|(f, _)| *f == file)
            .map(|(_, text)| (*text).to_string())
            .ok_or_else(|| bad(folder, format!("its {what} {file} is missing")))
    };
    let guidance = match &m.guidance {
        Some(file) => Some(text(file, "guidance")?),
        None => None,
    };
    let harness = m
        .harness
        .iter()
        .map(|(path, file)| Ok((path.clone(), text(file, "harness file")?)))
        .collect::<Result<Tree>>()?;
    Ok(Loaded {
        manifest: m,
        guidance,
        harness,
    })
}

fn manifests() -> Result<Vec<(Manifest, Option<String>)>> {
    Ok(loaded()?
        .into_iter()
        .map(|l| (l.manifest, l.guidance))
        .collect())
}

fn loaded() -> Result<Vec<Loaded>> {
    MODULES
        .iter()
        .map(|(folder, json, files)| load(folder, json, files))
        .collect()
}

/// The module base, H0, of the modules switched on: each one's harness files, none when none declares
/// one. Two modules giving the same path are refused, naming both, rather than one silently winning.
pub(crate) fn base_of(modules: &[Loaded], active: &[String]) -> Result<Tree> {
    let mut base: BTreeMap<String, (String, String)> = BTreeMap::new();
    for l in modules.iter().filter(|l| active.contains(&l.manifest.name)) {
        for (path, text) in l.harness.files() {
            if let Some((other, _)) = base.get(path) {
                return Err(AppError::Work(Entry::new(
                    "app/module-harness-clash",
                    format!(
                        "The modules {other} and {} both give the harness's {path}.",
                        l.manifest.name
                    ),
                    "Switch one of them off for this project.",
                )));
            }
            base.insert(path.clone(), (l.manifest.name.clone(), text.clone()));
        }
    }
    Ok(base.into_iter().map(|(p, (_, t))| (p, t)).collect())
}

/// The harness a run works by with these modules switched on (S030): the pinned core and their base,
/// H0, with nothing learned or adopted over it. A base the harness's validator refuses is refused in
/// its words.
pub(crate) fn harness_from(modules: &[Loaded], active: &[String]) -> Result<Assembled> {
    assembled(
        &base_of(modules, active)?,
        &Layer::default(),
        &Layer::default(),
    )
}

/// The harness of the pinned core, the module base `h0`, the person's `learned` layer and the
/// project's `adopted` one (S030, S102). A base the validator refuses is refused in its words; a
/// learned or adopted layer it refuses, or one built on another base, is left out and said to be.
pub(crate) fn assembled(h0: &Tree, learned: &Layer, adopted: &Layer) -> Result<Assembled> {
    cc_core::assemble(&Tree::pinned(), h0, learned, adopted).map_err(|refusals| {
        let words: Vec<&str> = refusals.iter().map(|r| r.words.as_str()).collect();
        AppError::Work(Entry::new(
            "app/module-harness-refused",
            format!(
                "The harness of the modules switched on here was refused: {}",
                words.join(" ")
            ),
            "Switch the module off for this project, and report it.",
        ))
    })
}

/// The module base, H0, of the modules this project has switched on.
pub(crate) fn base_in(store: &ProjectStore) -> Result<Tree> {
    base_of(&loaded()?, &active(store)?)
}

/// The harness of this project's switched-on modules alone: the pinned core and their base, with
/// nothing learned or adopted over it. A run's harness is [`crate::App::harness_of`].
pub fn base_harness_of(store: &ProjectStore) -> Result<Assembled> {
    harness_from(&loaded()?, &active(store)?)
}

/// Every module the app carries.
pub fn available() -> Result<Vec<ModuleInfo>> {
    Ok(manifests()?
        .into_iter()
        .map(|(m, _)| ModuleInfo {
            kinds: m
                .nodes
                .iter()
                .map(|n| n.kind.clone())
                .chain(m.edges.iter().map(|e| e.kind.clone()))
                .collect(),
            name: m.name,
            title: m.title,
            about: m.about,
        })
        .collect())
}

/// The ontology of a project with these modules switched on: the base and theirs.
pub fn ontology_with(active: &[String]) -> Result<Ontology> {
    let mut o = Ontology::base();
    for (m, guidance) in manifests()? {
        if !active.contains(&m.name) {
            continue;
        }
        for n in &m.nodes {
            o = o
                .with_node_overlay(&n.kind, &n.refines)
                .map_err(|e| bad(&m.name, format!("{e:?}")))?;
        }
        for e in &m.edges {
            o = o
                .with_edge_overlay(&e.kind)
                .map_err(|x| bad(&m.name, format!("{x:?}")))?;
            let (from, to): (Vec<&str>, Vec<&str>) = (
                e.from.iter().map(String::as_str).collect(),
                e.to.iter().map(String::as_str).collect(),
            );
            o = o.with_ends(&e.kind, &from, &to);
        }
        if let Some(g) = &guidance {
            o = o.with_guidance(g);
        }
    }
    Ok(o)
}

/// The modules a project has switched on, by name.
pub fn active(store: &ProjectStore) -> Result<Vec<String>> {
    store.migrate(crate::MIGRATIONS)?;
    Ok(store
        .db()
        .rows("SELECT name FROM project_module ORDER BY name", &[])?
        .iter()
        .map(|r| r.text(0).map(str::to_string))
        .collect::<std::result::Result<_, _>>()?)
}

/// A project's ontology: the base and its switched-on modules'.
pub fn ontology_of(store: &ProjectStore) -> Result<Ontology> {
    ontology_with(&active(store)?)
}

/// Switches a module on or off for a project. A module the app does not carry is refused, in words
/// naming those it does.
pub fn set(store: &ProjectStore, name: &str, on: bool) -> Result<()> {
    let known = available()?;
    if !known.iter().any(|m| m.name == name) {
        let names: Vec<String> = known.iter().map(|m| m.name.clone()).collect();
        return Err(AppError::Work(Entry::new(
            "app/no-such-module",
            format!("There is no module called {name}."),
            format!("The modules are: {}.", names.join(", ")),
        )));
    }
    store.migrate(crate::MIGRATIONS)?;
    if on {
        store.db().exec(
            "INSERT OR IGNORE INTO project_module (name) VALUES (?)",
            &[name.into()],
        )?;
    } else {
        store
            .db()
            .exec("DELETE FROM project_module WHERE name = ?", &[name.into()])?;
    }
    Ok(())
}
