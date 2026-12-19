//! Angles (S119), shown as Perspectives: the points of view a turn answers from. The person's angle
//! library is kept in their own file, `person.db`: the built-in general angle, every angle of the
//! modules that load, and each angle they took into a project. A project holds copies of the angles it
//! uses, at most [`ANGLE_CAP`] (ADR 0012's copy-from-a-library pattern): adding a module adds its
//! default angle, then its others in the manifest's order, while there is room; the general angle
//! gives way to them unless the person chose it. Taking another in when the project holds the cap
//! asks which one goes. A copy whose module is switched off stays, greyed: "Its pack is off in this
//! project".
//!
//! A turn addresses angles by their `@handle` in its words, typed or put there by the composer's
//! perspective picker; the core is given those that are on, which always answer, with the rest of
//! the project's angles for the plan to pick from and the default angle ([`for_turn`]).

use crate::modules::{GENERAL_ANGLE, Modules, active};
use crate::{AppError, Result};
use cc_catalogue::Entry;
use cc_store::{Migrations, PersonStore, ProjectStore};

/// The most angles a project holds.
pub const ANGLE_CAP: usize = cc_core::MAX_ANGLES;

/// What a copy whose module is switched off in the project says, greyed in the picker.
pub const PACK_OFF: &str = "Its pack is off in this project";

/// The general angle's handle, name and chat framing: the default with no module.
pub const GENERAL_HANDLE: &str = "@general";
pub const GENERAL_NAME: &str = "General";
pub const GENERAL_FRAMING: &str = "Answer as a careful, even-handed reader of the project's files, with no particular point of view: say what they show, and where they leave it open.";

/// The project's angles, by the step S119 adds to its migrations: each copy with its module, its
/// place, and whether the person chose it; whether the project's angles were first filled; and every
/// angle that answered each run.
pub(crate) const STEP: &str = "CREATE TABLE project_angle (
        id TEXT PRIMARY KEY CHECK (length(trim(id)) > 0),
        handle TEXT NOT NULL UNIQUE CHECK (length(trim(handle)) > 1),
        name TEXT NOT NULL CHECK (length(trim(name)) > 0),
        module TEXT,
        framing TEXT NOT NULL,
        position INTEGER NOT NULL,
        chosen INTEGER NOT NULL DEFAULT 0 CHECK (chosen IN (0, 1))
    );
    CREATE TABLE project_angle_filled (id INTEGER PRIMARY KEY CHECK (id = 1));
    ALTER TABLE run_framing ADD COLUMN angles TEXT CHECK (angles IS NULL OR json_valid(angles));";

/// The person's angle library, in `person.db`: each angle they took into a project, kept so it can be
/// taken into another, even once its module is gone.
pub const LIBRARY_MIGRATIONS: Migrations = (
    "angles",
    &["CREATE TABLE angle_library (
        id TEXT PRIMARY KEY CHECK (length(trim(id)) > 0),
        handle TEXT NOT NULL CHECK (length(trim(handle)) > 1),
        name TEXT NOT NULL CHECK (length(trim(name)) > 0),
        module TEXT,
        framing TEXT NOT NULL,
        kept_at INTEGER NOT NULL
    );"],
);

/// An angle as a library or a project holds it: its id (`module.angle`, or `general`), its handle, its
/// name, its module (none for the general angle and the person's own) and its chat framing.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AngleCopy {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub module: Option<String>,
    pub framing: String,
}

impl AngleCopy {
    /// The built-in general angle.
    pub fn general() -> Self {
        Self {
            id: GENERAL_ANGLE.to_string(),
            handle: GENERAL_HANDLE.to_string(),
            name: GENERAL_NAME.to_string(),
            module: None,
            framing: GENERAL_FRAMING.to_string(),
        }
    }

    fn for_core(&self) -> cc_core::Angle {
        cc_core::Angle {
            id: self.id.clone(),
            handle: self.handle.clone(),
            name: self.name.clone(),
            framing: self.framing.clone(),
        }
    }
}

/// One of a project's angles, as the picker lists it: the copy, whether it is the project's default,
/// and why it is greyed, when its module is switched off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectAngle {
    pub angle: AngleCopy,
    pub default: bool,
    pub off: Option<String>,
}

fn full(held: &[ProjectAngle]) -> AppError {
    let names: Vec<&str> = held.iter().map(|a| a.angle.name.as_str()).collect();
    AppError::Work(Entry::new(
        "app/angles-full",
        format!(
            "This project already holds {ANGLE_CAP} perspectives: {}.",
            names.join(", ")
        ),
        "Choose which one to swap out for it.",
    ))
}

fn copies(store: &ProjectStore) -> Result<Vec<(AngleCopy, bool)>> {
    store
        .db()
        .rows(
            "SELECT id, handle, name, module, framing, chosen FROM project_angle ORDER BY position",
            &[],
        )?
        .iter()
        .map(|r| {
            Ok((
                AngleCopy {
                    id: r.text(0)?.to_string(),
                    handle: r.text(1)?.to_string(),
                    name: r.text(2)?.to_string(),
                    module: r.opt_text(3)?.map(str::to_string),
                    framing: r.text(4)?.to_string(),
                },
                r.int(5)? == 1,
            ))
        })
        .collect()
}

fn insert(store: &ProjectStore, a: &AngleCopy, chosen: bool, position: Option<i64>) -> Result<()> {
    let at: i64 = match position {
        Some(p) => p,
        None => store
            .db()
            .rows(
                "SELECT coalesce(max(position), -1) + 1 FROM project_angle",
                &[],
            )?
            .first()
            .map(|r| r.int(0))
            .transpose()?
            .unwrap_or(0),
    };
    store.db().exec(
        "INSERT INTO project_angle (id, handle, name, module, framing, position, chosen)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        &[
            a.id.clone().into(),
            a.handle.clone().into(),
            a.name.clone().into(),
            a.module.clone().map_or(cc_store::Val::Null, Into::into),
            a.framing.clone().into(),
            at.into(),
            chosen.into(),
        ],
    )?;
    Ok(())
}

/// Fills a project's angles the first time they are read (S119): the general angle, then each
/// module it already uses, its primary first, as [`fill`] adds them.
fn ensure(modules: &Modules, store: &ProjectStore) -> Result<()> {
    store.migrate(crate::MIGRATIONS)?;
    let filled = !store
        .db()
        .rows("SELECT 1 FROM project_angle_filled", &[])?
        .is_empty();
    if filled {
        return Ok(());
    }
    store
        .db()
        .exec("INSERT INTO project_angle_filled (id) VALUES (1)", &[])?;
    if copies(store)?.is_empty() {
        insert(store, &AngleCopy::general(), false, None)?;
    }
    let loaded = modules.loaded_modules();
    for (name, _) in crate::modules::roles(store)? {
        if let Some(l) = loaded.iter().find(|l| l.manifest().id == name) {
            add_all(store, &l.angles())?;
        }
    }
    Ok(())
}

/// A module's angles joining a project as it is switched on (S119): its default, then its others in
/// order, each while the project holds fewer than [`ANGLE_CAP`]; the general angle gives way unless
/// the person chose it. One already held, or whose handle another holds, is passed over.
pub(crate) fn fill(modules: &Modules, store: &ProjectStore, angles: &[AngleCopy]) -> Result<()> {
    ensure(modules, store)?;
    add_all(store, angles)
}

fn add_all(store: &ProjectStore, angles: &[AngleCopy]) -> Result<()> {
    for a in angles {
        let held = copies(store)?;
        if held
            .iter()
            .any(|(h, _)| h.id == a.id || h.handle.eq_ignore_ascii_case(&a.handle))
        {
            continue;
        }
        if held.len() >= ANGLE_CAP {
            let general = held
                .iter()
                .find(|(h, chosen)| h.id == GENERAL_ANGLE && !chosen);
            let Some((g, _)) = general else {
                break;
            };
            store.db().exec(
                "DELETE FROM project_angle WHERE id = ?1",
                &[g.id.clone().into()],
            )?;
        }
        insert(store, a, false, None)?;
    }
    Ok(())
}

/// A project's angles, at most [`ANGLE_CAP`]: its default first, then the rest in the order they
/// joined, the general angle last; each greyed with [`PACK_OFF`] when its module is switched off.
pub fn project_angles(modules: &Modules, store: &ProjectStore) -> Result<Vec<ProjectAngle>> {
    ensure(modules, store)?;
    let default = modules.framing(store)?.angle;
    let on = active(store)?;
    let mut held: Vec<ProjectAngle> = copies(store)?
        .into_iter()
        .map(|(a, _)| {
            let off = a
                .module
                .as_ref()
                .filter(|m| !on.contains(m))
                .map(|_| PACK_OFF.to_string());
            ProjectAngle {
                default: a.id == default,
                angle: a,
                off,
            }
        })
        .collect();
    held.sort_by_key(|a| (!a.default, a.angle.id == GENERAL_ANGLE));
    Ok(held)
}

/// The person's angle library (S119): the general angle, each angle of the modules that load, then
/// the angles they kept from a project that no module brings now.
pub fn library(modules: &Modules, person: &PersonStore) -> Result<Vec<AngleCopy>> {
    person.migrate(LIBRARY_MIGRATIONS)?;
    let mut list = vec![AngleCopy::general()];
    for l in modules.loaded_modules() {
        list.extend(l.angles());
    }
    for r in person.db().rows(
        "SELECT id, handle, name, module, framing FROM angle_library ORDER BY kept_at, id",
        &[],
    )? {
        let a = AngleCopy {
            id: r.text(0)?.to_string(),
            handle: r.text(1)?.to_string(),
            name: r.text(2)?.to_string(),
            module: r.opt_text(3)?.map(str::to_string),
            framing: r.text(4)?.to_string(),
        };
        if !list.iter().any(|l| l.id == a.id) {
            list.push(a);
        }
    }
    Ok(list)
}

/// Takes the library's angle `id` into the project, chosen by the person (S119). With the project at
/// [`ANGLE_CAP`] and no `out` named, it is refused, naming the angles held, so the person is asked
/// which one goes; `out` named, that one goes and the new one takes its place. The angle is kept in
/// the person's library.
pub fn swap_in(
    modules: &Modules,
    person: &PersonStore,
    store: &ProjectStore,
    id: &str,
    out: Option<&str>,
) -> Result<Vec<ProjectAngle>> {
    let Some(angle) = library(modules, person)?.into_iter().find(|a| a.id == id) else {
        return Err(AppError::Work(Entry::new(
            "app/no-such-angle",
            format!("There is no perspective {id} in your library."),
            "Choose one the library lists.",
        )));
    };
    let held = project_angles(modules, store)?;
    if held.iter().any(|h| h.angle.id == id) {
        return Ok(held);
    }
    let going = match out {
        Some(out) => match held.iter().find(|h| h.angle.id == out) {
            Some(h) => Some(h.angle.id.clone()),
            None => {
                return Err(AppError::Work(Entry::new(
                    "app/no-such-angle",
                    format!("This project holds no perspective {out} to swap out."),
                    "Choose one of the project's perspectives.",
                )));
            }
        },
        None if held.len() >= ANGLE_CAP => return Err(full(&held)),
        None => None,
    };
    if let Some(clash) = held.iter().find(|h| {
        Some(&h.angle.id) != going.as_ref() && h.angle.handle.eq_ignore_ascii_case(&angle.handle)
    }) {
        return Err(AppError::Work(Entry::new(
            "app/angle-handle-taken",
            format!(
                "This project's perspective {} is already addressed as {}.",
                clash.angle.name, angle.handle
            ),
            format!("Swap {} out for it.", clash.angle.name),
        )));
    }
    let mut at: Option<i64> = None;
    if let Some(going) = &going {
        at = store
            .db()
            .rows(
                "SELECT position FROM project_angle WHERE id = ?1",
                &[going.clone().into()],
            )?
            .first()
            .map(|r| r.int(0))
            .transpose()?;
        store.db().exec(
            "DELETE FROM project_angle WHERE id = ?1",
            &[going.clone().into()],
        )?;
    }
    insert(store, &angle, true, at)?;
    person.migrate(LIBRARY_MIGRATIONS)?;
    person.db().exec(
        "INSERT INTO angle_library (id, handle, name, module, framing, kept_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(id) DO UPDATE SET handle = excluded.handle, name = excluded.name,
           module = excluded.module, framing = excluded.framing",
        &[
            angle.id.clone().into(),
            angle.handle.clone().into(),
            angle.name.clone().into(),
            angle.module.clone().map_or(cc_store::Val::Null, Into::into),
            angle.framing.clone().into(),
            crate::work::now_i64().into(),
        ],
    )?;
    project_angles(modules, store)
}

/// The `@handle`s in a turn's words, lowercased, in order, each once: an `@` that starts a word,
/// followed by letters, digits and dashes. One inside a word, as in an address, is not one.
pub fn handles_in(words: &str) -> Vec<String> {
    let chars: Vec<char> = words.chars().collect();
    let mut out: Vec<String> = Vec::new();
    for (i, c) in chars.iter().enumerate() {
        if *c != '@' {
            continue;
        }
        if i > 0 {
            let before = chars[i - 1];
            if before.is_alphanumeric() || matches!(before, '.' | '_' | '-' | '@') {
                continue;
            }
        }
        let h: String = chars[i + 1..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || **c == '-')
            .collect::<String>()
            .trim_end_matches('-')
            .to_ascii_lowercase();
        if h.is_empty() {
            continue;
        }
        let h = format!("@{h}");
        if !out.contains(&h) {
            out.push(h);
        }
    }
    out
}

/// What a turn is given of the project's angles (S119), with the words said beside its answer: the
/// project's angles that are on, for the plan to pick from; those its words address, which answer,
/// at most [`ANGLE_CAP`]; and the default. An addressed angle whose module is off is not used, and
/// that is said.
pub(crate) fn for_turn(
    modules: &Modules,
    store: &ProjectStore,
    question: &str,
) -> Result<(cc_core::Angles, Vec<String>)> {
    let held = project_angles(modules, store)?;
    let mut said = Vec::new();
    let mut addressed = Vec::new();
    for h in handles_in(question) {
        let Some(a) = held
            .iter()
            .find(|a| a.angle.handle.eq_ignore_ascii_case(&h))
        else {
            continue;
        };
        match &a.off {
            Some(why) => said.push(format!(
                "{} ({h}) did not answer: {}.",
                a.angle.name,
                why.to_lowercase()
            )),
            None => addressed.push(a.angle.id.clone()),
        }
    }
    let default_id = modules.framing(store)?.angle;
    let default = held
        .iter()
        .find(|a| a.angle.id == default_id && a.off.is_none())
        .map(|a| a.angle.clone())
        .or_else(|| {
            modules
                .loaded_modules()
                .iter()
                .flat_map(|l| l.angles())
                .find(|a| a.id == default_id)
        })
        .unwrap_or_else(AngleCopy::general);
    Ok((
        cc_core::Angles {
            offered: held
                .iter()
                .filter(|a| a.off.is_none())
                .map(|a| a.angle.for_core())
                .collect(),
            addressed,
            default: Some(default.for_core()),
            picked: None,
        },
        said,
    ))
}

/// Checks an angle file, `angle.json` (S121), with the `sdk` crate's validator against the module it
/// sits over: read from `module` when given (a module's folder, checked first by the validator every
/// module loads through), or else found among the modules that load. Every problem at once, each naming
/// its field; a module that is itself refused is named. The library has no "Add from a file" yet; when
/// it has, this is its check.
pub fn check_file(
    file: &std::path::Path,
    module: Option<&std::path::Path>,
    modules: &Modules,
) -> std::result::Result<cc_sdk::AngleEntry, Vec<cc_sdk::Problem>> {
    let problem = |field: &str, words: String| cc_sdk::Problem {
        field: field.to_string(),
        words,
    };
    let json = std::fs::read_to_string(file).map_err(|e| {
        vec![problem(
            cc_sdk::ANGLE_FILE,
            format!("{} could not be read ({e})", file.display()),
        )]
    })?;
    let manifest = match module {
        Some(dir) => Some(crate::modules::check(dir).map_err(|found| {
            found
                .into_iter()
                .map(|p| {
                    problem(
                        "over",
                        format!(
                            "the module in {} is refused, at {}: {}",
                            dir.display(),
                            p.field,
                            p.words
                        ),
                    )
                })
                .collect::<Vec<_>>()
        })?),
        None => serde_json::from_str::<serde_json::Value>(&json)
            .ok()
            .and_then(|v| v["over"].as_str().map(str::to_string))
            .and_then(|over| modules.manifest_of(&over)),
    };
    cc_sdk::validate_angle(&json, manifest.as_ref(), &crate::modules::base())
}
