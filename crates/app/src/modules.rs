//! Modules (S139): domain packs as data, under the workspace's `modules/` folder, carried in the binary.
//! A module brings namespaced kinds of thing and link (`module.TYPE`), what each of its links may join,
//! and guidance for extraction. A project switches modules on; its ontology is the base and theirs.

use crate::{AppError, Result};
use cc_catalogue::Entry;
use cc_graph::Ontology;
use cc_store::ProjectStore;
use serde::Deserialize;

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

fn manifests() -> Result<Vec<(Manifest, Option<String>)>> {
    MODULES
        .iter()
        .map(|(folder, json, files)| {
            let m: Manifest = serde_json::from_str(json).map_err(|e| bad(folder, e))?;
            let guidance = match &m.guidance {
                Some(file) => Some(
                    files
                        .iter()
                        .find(|(f, _)| f == file)
                        .map(|(_, text)| (*text).to_string())
                        .ok_or_else(|| bad(folder, format!("its guidance {file} is missing")))?,
                ),
                None => None,
            };
            Ok((m, guidance))
        })
        .collect()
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
