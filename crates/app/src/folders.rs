//! A project's folders (S160, ADR 0085): it reads one or more, exactly one of them the Working Folder,
//! where the person's work lives; the first added is it by default. A folder that is already another
//! project's is refused as a folder and offered as drawing on that project, so nothing is mapped twice.
//!
//! Each folder's documents are named under it: the project's first folder keeps its paths as they
//! were ("brief.pdf"), and each folder added after names its documents with its own name first
//! ("Company › policies/leave.md"), so two folders' files never share a path and a project made before
//! keeps every document it mapped.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Drawing-on-Projects.md (Sources).

use crate::{App, AppError, Result};
use cc_ingest::{IngestError, Root};
use cc_store::{PersonStore, ProjectEntry, ProjectStore, Val};
use std::path::{Path, PathBuf};

/// One of a project's folders, as Sources shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub path: PathBuf,
    /// What its documents' paths begin with: empty for the project's first folder.
    pub prefix: String,
    /// The Working Folder, where the Working Document lives.
    pub working: bool,
    /// Why it can't be read just now, in plain words, when it can't.
    pub problem: Option<String>,
}

impl Folder {
    /// Its name as a person says it: the last part of its path.
    pub fn name(&self) -> String {
        folder_name(&self.path)
    }

    /// Its state in a few words, for beside its name.
    pub fn words(&self) -> String {
        match (&self.problem, self.working) {
            (Some(why), _) => format!("can't be read: {why}"),
            (None, true) => "Working Folder".into(),
            (None, false) => "read".into(),
        }
    }

    pub(crate) fn root(&self) -> Root {
        Root {
            path: self.path.clone(),
            prefix: self.prefix.clone(),
            skip: Vec::new(),
            links: false,
            keep: Vec::new(),
        }
    }
}

/// What separates a folder's name from its document's path ("Company › policies/leave.md"), as a
/// project drawn on is named before its documents.
pub const SEP: &str = " › ";

pub(crate) fn folder_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Why a folder could not be read just now, when it can't.
fn problem(path: &Path) -> Option<String> {
    use cc_catalogue::Catalogued;
    let e = if !path.exists() {
        IngestError::NoSuchFolder(path.to_path_buf())
    } else if !path.is_dir() {
        IngestError::NotAFolder(path.to_path_buf())
    } else {
        match std::fs::read_dir(path) {
            Ok(_) => return None,
            Err(e) => IngestError::Io(e),
        }
    };
    Some(e.entry().message)
}

/// A project's folders, in the order added, each with whether it can be read.
pub fn folders(store: &ProjectStore) -> Result<Vec<Folder>> {
    store.migrate(crate::MIGRATIONS)?;
    read_folders(store)
}

/// The folders of a project opened only to read, which is never migrated: a file not yet moved to
/// several folders gives its one folder, as its Working Folder.
pub(crate) fn read_folders(store: &ProjectStore) -> Result<Vec<Folder>> {
    let db = store.db();
    let rows = match db.rows(
        "SELECT path, prefix, working FROM project_folder ORDER BY id",
        &[],
    ) {
        Ok(rows) => rows,
        Err(_) => {
            return Ok(db
                .rows("SELECT path FROM source_folder WHERE id = 1", &[])
                .unwrap_or_default()
                .iter()
                .filter_map(|r| r.text(0).ok())
                .map(|p| {
                    let path = PathBuf::from(p);
                    Folder {
                        problem: problem(&path),
                        path,
                        prefix: String::new(),
                        working: true,
                    }
                })
                .collect());
        }
    };
    rows.iter()
        .map(|r| {
            let path = PathBuf::from(r.text(0)?);
            Ok(Folder {
                problem: problem(&path),
                path,
                prefix: r.text(1)?.to_string(),
                working: r.int(2)? == 1,
            })
        })
        .collect()
}

/// The project's folders as a map reads them. The Working Folder of a project that keeps its Wiki as
/// a folder there (ADR 0121) is read without that folder: a Wiki page orients and is never evidence.
/// Its links are followed one level; the other folders' links are passed over.
pub(crate) fn roots(store: &ProjectStore) -> Result<Vec<Root>> {
    folders(store)?
        .iter()
        .map(|f| {
            let mut root = f.root();
            // A link in the Working Folder is followed, one level (S339): a reference file or folder
            // the person keeps elsewhere and linked in is read with the folder's own.
            root.links = f.working;
            if f.working
                && let Some(name) = crate::wiki_folder::passed_over(store, &f.path)?
            {
                // The pages the person wrote there are documents too, read with the folder's own
                // (ADR 0123, S344); the app's pages are passed over, as the folder was.
                root.keep = crate::wiki_folder::the_persons_own(store)?
                    .into_iter()
                    .map(|page| format!("{name}/{page}"))
                    .collect();
                root.skip.push(name);
            }
            Ok(root)
        })
        .collect()
}

/// The Working Folder, if the project has a folder.
pub fn working_folder(store: &ProjectStore) -> Result<Option<PathBuf>> {
    Ok(folders(store)?
        .into_iter()
        .find(|f| f.working)
        .map(|f| f.path))
}

/// The file behind one of the project's own documents, by its path in the project: under the folder
/// whose name it begins with, or under the first folder.
pub fn file_for(store: &ProjectStore, doc_path: &str) -> Result<Option<PathBuf>> {
    store.migrate(crate::MIGRATIONS)?;
    file_in(store, doc_path)
}

/// [`file_for`] in a project opened only to read, such as one drawn on.
pub fn file_in(store: &ProjectStore, doc_path: &str) -> Result<Option<PathBuf>> {
    let all = read_folders(store)?;
    let roots: Vec<Root> = all.iter().map(Folder::root).collect();
    Ok(all
        .iter()
        .find(|f| f.root().holds(doc_path, &roots))
        .map(|f| f.path.join(&doc_path[f.prefix.len()..])))
}

/// A document's path as a citation shows it: named under its folder when the project has more than
/// one. A document of a folder added later already is; one of the first folder gains its name.
pub fn shown_path(all: &[Folder], doc_path: &str) -> String {
    if all.len() < 2 {
        return doc_path.to_string();
    }
    match all.iter().find(|f| f.prefix.is_empty()) {
        Some(first)
            if !all
                .iter()
                .any(|f| !f.prefix.is_empty() && doc_path.starts_with(&f.prefix)) =>
        {
            format!("{}{SEP}{doc_path}", first.name())
        }
        _ => doc_path.to_string(),
    }
}

/// Whether `a` and `b` are the same folder or one holds the other.
fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// The folder as the project keeps it: existing, a folder, and made absolute.
pub(crate) fn checked(path: &Path) -> Result<PathBuf> {
    if !path.exists() {
        return Err(AppError::NoSuchFolder(path.to_path_buf()));
    }
    if !path.is_dir() {
        return Err(AppError::NotAFolder(path.to_path_buf()));
    }
    Ok(path.canonicalize().map_err(IngestError::Io)?)
}

/// The project that already reads `path` (or a folder holding or inside it), other than `project`.
fn other_projects_folder(
    person: &PersonStore,
    project: &str,
    path: &Path,
) -> Result<Option<(String, PathBuf)>> {
    for p in person.projects()? {
        if p.id == project {
            continue;
        }
        let Ok(store) = person.open_project_to_read(&p.id) else {
            continue;
        };
        if let Some(f) = read_folders(&store)?
            .into_iter()
            .find(|f| overlaps(&f.path, path))
        {
            return Ok(Some((p.name, f.path)));
        }
    }
    Ok(None)
}

/// The project that already reads `path`, or a folder holding or inside it, if one does.
pub(crate) fn project_reading(person: &PersonStore, path: &Path) -> Result<Option<ProjectEntry>> {
    let Some((name, _)) = other_projects_folder(person, "", path)? else {
        return Ok(None);
    };
    Ok(person.projects()?.into_iter().find(|p| p.name == name))
}

/// The checks a folder for a new project passes before anything is made: it exists, is a folder, and
/// is no other project's.
pub(crate) fn precheck(person: &PersonStore, path: &Path) -> Result<()> {
    let path = checked(path)?;
    if let Some((name, folder)) = other_projects_folder(person, "", &path)? {
        return Err(AppError::FolderIsProject {
            folder: path,
            project: name,
            its: folder,
        });
    }
    Ok(())
}

/// Adds a folder to a project's store, after every check. The first is the Working Folder. With
/// `keep`, a folder another project reads is added anyway, the person having been offered that project.
pub(crate) fn add_to(
    person: &PersonStore,
    project: &str,
    store: &ProjectStore,
    path: &Path,
    keep: bool,
) -> Result<Folder> {
    let path = checked(path)?;
    let all = folders(store)?;
    if let Some(f) = all.iter().find(|f| f.path == path) {
        return Err(AppError::FolderTwice(f.path.clone()));
    }
    if let Some(f) = all.iter().find(|f| overlaps(&f.path, &path)) {
        return Err(AppError::FolderOverlaps {
            folder: path,
            other: f.path.clone(),
        });
    }
    if !keep && let Some((name, folder)) = other_projects_folder(person, project, &path)? {
        return Err(AppError::FolderIsProject {
            folder: path,
            project: name,
            its: folder,
        });
    }
    let prefix = if all.iter().any(|f| f.prefix.is_empty()) {
        let name = folder_name(&path);
        let taken = |p: &str| all.iter().any(|f| f.prefix == p);
        let mut n = 1;
        loop {
            let p = match n {
                1 => format!("{name}{SEP}"),
                n => format!("{name} ({n}){SEP}"),
            };
            if !taken(&p) {
                break p;
            }
            n += 1;
        }
    } else {
        String::new()
    };
    let working = all.is_empty();
    store.db().exec(
        "INSERT INTO project_folder (path, prefix, working) VALUES (?1, ?2, ?3)",
        &[
            Val::from(path.to_string_lossy().into_owned()),
            Val::from(prefix.clone()),
            Val::from(i64::from(working)),
        ],
    )?;
    Ok(Folder {
        problem: problem(&path),
        path,
        prefix,
        working,
    })
}

/// The project's folder at `path`, matched as kept or once made absolute.
fn find(store: &ProjectStore, path: &Path) -> Result<Folder> {
    let all = folders(store)?;
    let absolute = path.canonicalize().ok();
    all.into_iter()
        .find(|f| f.path == path || absolute.as_deref() == Some(f.path.as_path()))
        .ok_or_else(|| AppError::NotTheProjectsFolder(path.to_path_buf()))
}

/// Removes a folder from a project's store; the next map marks its documents gone, their text kept.
/// The Working Folder is refused until another is named.
pub fn remove_in(store: &ProjectStore, path: &Path) -> Result<Folder> {
    let f = find(store, path)?;
    if f.working {
        return Err(AppError::RemovingWorkingFolder(f.path));
    }
    store.db().exec(
        "DELETE FROM project_folder WHERE path = ?",
        &[Val::from(f.path.to_string_lossy().into_owned())],
    )?;
    Ok(f)
}

/// Makes one of the folders in a project's store its Working Folder. A Working Document outside the
/// new Working Folder is refused until `confirmed`: the document then stays where it is and stops being
/// the Working Document (S167).
pub fn set_working_in(store: &ProjectStore, path: &Path, confirmed: bool) -> Result<Folder> {
    let f = find(store, path)?;
    if let Some(doc) = crate::working::working_document(store)?
        && !doc.path.starts_with(&f.path)
    {
        if !confirmed {
            return Err(AppError::WorkingDocumentLeft {
                document: doc.path,
                folder: f.path,
            });
        }
        crate::working::clear_in(store)?;
    }
    store.db().exec(
        "UPDATE project_folder SET working = (path = ?1)",
        &[Val::from(f.path.to_string_lossy().into_owned())],
    )?;
    // A project that keeps its Wiki as a folder keeps it in its Working Folder, wherever that now is.
    crate::wiki_folder::follow(store)?;
    Ok(Folder { working: true, ..f })
}

/// Renames `project` over `person`: for a caller holding the person's file but not the app.
pub fn rename_in(person: &PersonStore, project: &str, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::EmptyName);
    }
    if person
        .projects()?
        .iter()
        .any(|p| p.id != project && p.name.to_lowercase() == name.to_lowercase())
    {
        return Err(AppError::ProjectExists(name.to_string()));
    }
    Ok(person.rename_project(project, name)?)
}

/// Adds a folder to `project`, over `person` and the project's open store: for a caller holding the
/// person's file but not the app, such as the window's reader. See [`App::add_folder`].
pub fn add_in(
    person: &PersonStore,
    project: &str,
    store: &ProjectStore,
    path: &Path,
    keep: bool,
) -> Result<Folder> {
    add_to(person, project, store, path, keep)
}

impl App {
    /// A project's folders, in the order added.
    pub fn folders(&self, project: &str) -> Result<Vec<Folder>> {
        folders(&self.open_project(project)?)
    }

    /// Adds a folder to a project; the first is its Working Folder. The same folder twice, a folder
    /// inside or holding one of its folders, and another project's folder are refused, each naming it.
    pub fn add_folder(&self, project: &str, path: &Path) -> Result<Folder> {
        add_to(
            &self.person,
            project,
            &self.open_project(project)?,
            path,
            false,
        )
    }

    /// [`App::add_folder`], keeping a folder another project reads as a folder of this one too: its
    /// documents are then mapped in both.
    pub fn keep_folder(&self, project: &str, path: &Path) -> Result<Folder> {
        add_to(
            &self.person,
            project,
            &self.open_project(project)?,
            path,
            true,
        )
    }

    /// Removes a folder ([`remove_in`]).
    pub fn remove_folder(&self, project: &str, path: &Path) -> Result<Folder> {
        remove_in(&self.open_project(project)?, path)
    }

    /// Makes one of the project's folders its Working Folder; one away from the Working Document is
    /// refused until `confirmed` ([`set_working_in`]).
    pub fn set_working_folder(&self, project: &str, path: &Path) -> Result<Folder> {
        set_working_in(&self.open_project(project)?, path, false)
    }

    /// [`App::set_working_folder`], the person having said yes to the Working Document being left.
    pub fn set_working_folder_confirmed(&self, project: &str, path: &Path) -> Result<Folder> {
        set_working_in(&self.open_project(project)?, path, true)
    }

    /// Renames a project; a name another project has (ignoring case) is refused.
    pub fn rename_project(&self, project: &str, name: &str) -> Result<()> {
        rename_in(&self.person, project, name)
    }
}

#[cfg(test)]
mod tests;
