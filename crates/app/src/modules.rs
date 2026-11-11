//! Modules (S139): domain packs as data, under the workspace's `modules/` folder, carried in the binary.
//! A module brings namespaced kinds of thing and link (`module.TYPE`), what each of its links may join,
//! and guidance for extraction. A project switches modules on; its ontology is the base and theirs.
//! A module may declare its harness base, H0 (S030): each path of the harness tree and the file in its
//! folder that holds its text; a run's harness is the pinned core and the base of the modules switched on.
//! Every manifest is read through `cc-sdk`'s validator (S116): a module it refuses never loads, and the
//! Add-ons screen lists it with every problem found ([`listing`]).

use crate::{AppError, Result};
use cc_catalogue::Entry;
use cc_core::{Assembled, Layer, Tree};
use cc_graph::Ontology;
use cc_sdk::{Base, Folder, Manifest, Problem};
use cc_store::ProjectStore;
use std::collections::BTreeMap;

include!(concat!(env!("OUT_DIR"), "/modules.rs"));

/// A module as the binary carries it: its folder's name, its manifest, its text files and every file in
/// its folder by size.
type Carried = (
    &'static str,
    &'static str,
    &'static [File],
    &'static [(&'static str, u64)],
);

/// The base ontology a module's overlays are checked against.
pub fn base() -> Base<'static> {
    Base {
        types: cc_graph::BASE_TYPES,
        edges: cc_graph::BASE_EDGES,
    }
}

/// Checks a module's folder on disk with the validator every carried module is loaded through, as
/// `harness check-module` does (S116).
pub fn check(dir: &std::path::Path) -> std::result::Result<Manifest, Vec<Problem>> {
    cc_sdk::check_dir(dir, &base())
}

/// A module as the app reads it: its manifest, its guidance's text and its harness base.
pub(crate) struct Loaded {
    manifest: Manifest,
    guidance: Option<String>,
    pub(crate) harness: Tree,
}

/// A module the person may switch on for a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    /// The name a project switches it on by: its id, which namespaces its kinds.
    pub name: String,
    pub title: String,
    pub about: String,
    /// Its kinds of thing and link, for the person to see.
    pub kinds: Vec<String>,
}

/// A module the app carries, as the Add-ons screen lists it (S116): ready, or refused with every
/// problem the validator found, each naming its field. A refused module never loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleState {
    /// Its id, or its folder's name when the manifest does not give one.
    pub name: String,
    pub title: String,
    pub about: String,
    pub version: String,
    /// D, B or X; empty when the manifest does not say.
    pub tier: String,
    pub kinds: Vec<String>,
    /// Why it was refused, one line per problem; empty when it loads.
    pub refused: Vec<String>,
}

fn bad(module: &str, why: impl std::fmt::Display) -> AppError {
    AppError::Work(Entry::new(
        "app/module-unreadable",
        format!("The module {module} could not be read ({why})."),
        "This is a fault in the app's build; report it.",
    ))
}

fn kinds_of(m: &Manifest) -> Vec<String> {
    m.overlays.iter().map(|o| o.name.clone()).collect()
}

/// Reads one module through the validator: its manifest and the files it names, each of which must be
/// in its folder. `listing` is every file in the folder by size; the text files are `files`.
fn read(
    json: &str,
    files: &[(&str, &str)],
    listing: &Folder,
) -> std::result::Result<Loaded, Vec<Problem>> {
    let m = cc_sdk::validate(json, listing, &base())?;
    let text = |field: &str, file: &str| {
        files
            .iter()
            .find(|(f, _)| *f == file)
            .map(|(_, text)| (*text).to_string())
            .ok_or_else(|| {
                vec![Problem {
                    field: field.to_string(),
                    words: format!("{file} is not carried as text"),
                }]
            })
    };
    let guidance = match &m.extraction.guidance {
        Some(g) if cc_sdk::is_file(g) => Some(text("extraction.guidance", g)?),
        Some(line) => Some(line.clone()),
        None => None,
    };
    let harness = m
        .harness
        .iter()
        .map(|(path, file)| Ok((path.clone(), text(&format!("harness[{path:?}]"), file)?)))
        .collect::<std::result::Result<Tree, Vec<Problem>>>()?;
    Ok(Loaded {
        manifest: m,
        guidance,
        harness,
    })
}

/// Reads one module whose folder holds only these text files. A module the validator refuses is
/// refused in its words, every problem named.
#[cfg(test)]
pub(crate) fn load(folder: &str, json: &str, files: &[(&str, &str)]) -> Result<Loaded> {
    let listing = Folder::of(
        files
            .iter()
            .map(|(f, t)| ((*f).to_string(), t.len() as u64)),
    );
    read(json, files, &listing).map_err(|problems| {
        let words: Vec<String> = problems.iter().map(ToString::to_string).collect();
        bad(folder, words.join("; "))
    })
}

/// Sorts the modules carried into those that load and how each is listed. A module the validator
/// refuses, or one giving an id another module has already taken, never loads and says why.
pub(crate) fn sort(carried: &[Carried]) -> (Vec<Loaded>, Vec<ModuleState>) {
    let mut loaded: Vec<Loaded> = Vec::new();
    let mut listed = Vec::new();
    for (folder, json, files, sizes) in carried {
        let listing = Folder::of(sizes.iter().map(|(f, n)| ((*f).to_string(), *n)));
        match read(json, files, &listing) {
            Ok(l) if loaded.iter().any(|x| x.manifest.id == l.manifest.id) => {
                listed.push(refused_state(
                    folder,
                    json,
                    vec![format!(
                        "id: another module the app carries is already {}",
                        l.manifest.id
                    )],
                ));
            }
            Ok(l) => {
                let m = &l.manifest;
                listed.push(ModuleState {
                    name: m.id.clone(),
                    title: m.title.clone(),
                    about: m.about.clone(),
                    version: m.version.clone(),
                    tier: m.tier.letter().to_string(),
                    kinds: kinds_of(m),
                    refused: Vec::new(),
                });
                loaded.push(l);
            }
            Err(problems) => listed.push(refused_state(
                folder,
                json,
                problems.iter().map(ToString::to_string).collect(),
            )),
        }
    }
    (loaded, listed)
}

/// How a refused module is listed: what its manifest says of itself, as far as it can be read.
fn refused_state(folder: &str, json: &str, refused: Vec<String>) -> ModuleState {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let said = |key: &str| {
        v.get(key)
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    let id = said("id");
    ModuleState {
        name: if id.is_empty() {
            folder.to_string()
        } else {
            id
        },
        title: said("title"),
        about: said("about"),
        version: said("version"),
        tier: said("tier"),
        kinds: Vec::new(),
        refused,
    }
}

/// Every module the app carries, as the Add-ons screen lists it: those that load and those refused,
/// with why.
pub fn listing() -> Vec<ModuleState> {
    sort(MODULES).1
}

fn manifests() -> Result<Vec<(Manifest, Option<String>)>> {
    Ok(loaded()?
        .into_iter()
        .map(|l| (l.manifest, l.guidance))
        .collect())
}

/// The modules that load: those the validator accepts. A refused one is listed, never loaded.
fn loaded() -> Result<Vec<Loaded>> {
    Ok(sort(MODULES).0)
}

/// The module base, H0, of the modules switched on: each one's harness files, none when none declares
/// one. Two modules giving the same path are refused, naming both, rather than one silently winning.
pub(crate) fn base_of(modules: &[Loaded], active: &[String]) -> Result<Tree> {
    let mut base: BTreeMap<String, (String, String)> = BTreeMap::new();
    for l in modules.iter().filter(|l| active.contains(&l.manifest.id)) {
        for (path, text) in l.harness.files() {
            if let Some((other, _)) = base.get(path) {
                return Err(AppError::Work(Entry::new(
                    "app/module-harness-clash",
                    format!(
                        "The modules {other} and {} both give the harness's {path}.",
                        l.manifest.id
                    ),
                    "Switch one of them off for this project.",
                )));
            }
            base.insert(path.clone(), (l.manifest.id.clone(), text.clone()));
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

/// Every module the app carries that loads: one the validator refuses is never offered.
pub fn available() -> Result<Vec<ModuleInfo>> {
    Ok(available_in(&loaded()?))
}

pub(crate) fn available_in(modules: &[Loaded]) -> Vec<ModuleInfo> {
    modules
        .iter()
        .map(|l| ModuleInfo {
            name: l.manifest.id.clone(),
            title: l.manifest.title.clone(),
            about: l.manifest.about.clone(),
            kinds: kinds_of(&l.manifest),
        })
        .collect()
}

/// The ontology of a project with these modules switched on: the base and theirs.
pub fn ontology_with(active: &[String]) -> Result<Ontology> {
    let mut o = Ontology::base();
    for (m, guidance) in manifests()? {
        if !active.contains(&m.id) {
            continue;
        }
        let oops = |x: cc_graph::OverlayError| bad(&m.id, format!("{x:?}"));
        for k in m.overlays.iter().filter(|k| k.link.is_none()) {
            o = o
                .with_node_overlay(&k.name, k.refines.as_deref().unwrap_or_default())
                .map_err(oops)?;
        }
        for k in &m.overlays {
            let Some(ends) = &k.link else {
                continue;
            };
            o = o.with_edge_overlay(&k.name).map_err(oops)?;
            let (from, to): (Vec<&str>, Vec<&str>) = (
                ends.from.iter().map(String::as_str).collect(),
                ends.to.iter().map(String::as_str).collect(),
            );
            o = o.with_ends(&k.name, &from, &to);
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
