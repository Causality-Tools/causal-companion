//! The organisation's folder (S288, ADR 0114): one folder the person chooses once, in the app's
//! settings, that every project draws on.
//!
//! It is a project like any other, made over the folder (or the project that already reads it), read
//! as an organisation's own knowledge, and named in the person's settings. Every other project's
//! turns read it beside the projects added to that project by hand, by the rules of drawing on a
//! project (S157, S158): live, never mapped again, one level deep, and a turn that reads a Private
//! one is Private.

use crate::{App, AppError, Result};
use cc_store::{PersonStore, ProjectEntry, StoreError};
use std::path::Path;

/// The person's setting that names the organisation's project, by its id.
const ORGANISATION: &str = "organisation.project";

/// The module an organisation's folder is read with, switched on for its project when it loads.
pub const ORGANISATION_MODULE: &str = "own-knowledge";

/// The organisation's project, when one is chosen and still there.
pub fn organisation_in(person: &PersonStore) -> Result<Option<ProjectEntry>> {
    let Some(id) = person.setting(ORGANISATION)? else {
        return Ok(None);
    };
    Ok(person.projects()?.into_iter().find(|p| p.id == id))
}

/// The projects `project` draws on, each one's id and name: those added to it, in the order added,
/// then the organisation's, which every project but itself draws on.
pub fn drawn_in(person: &PersonStore, project: &str) -> Result<Vec<(String, String)>> {
    let mut drawn = person.sources(project)?;
    if let Some(org) = organisation_in(person)?
        && org.id != project
        && !drawn.iter().any(|(id, _)| id == &org.id)
    {
        drawn.push((org.id, org.name));
    }
    Ok(drawn)
}

/// The organisation's project as the app's settings show it: its name, and in a sentence or two its
/// level, its documents and when it was mapped, that it is not mapped yet, or why it cannot be read.
/// None when none is chosen.
pub fn organisation_words_in(
    person: &PersonStore,
    holder: &'static str,
) -> Result<Option<(String, String)>> {
    let Some(org) = organisation_in(person)? else {
        return Ok(None);
    };
    let source = crate::sources::source_of(person, holder, &org, true)?;
    let mapped = source.documents > 0 && source.mapped_at.is_some();
    let words = if source.unavailable.is_none() && !mapped {
        "Not mapped yet: open it from your projects to map it. Every project draws on it once it is."
            .to_string()
    } else {
        format!(
            "{}. Every project draws on it.",
            source.words().trim_end_matches('.')
        )
    };
    Ok(Some((org.name, words)))
}

impl App {
    /// The organisation's project, when one is chosen and still there.
    pub fn organisation(&self) -> Result<Option<ProjectEntry>> {
        organisation_in(self.person())
    }

    /// Makes `folder` the organisation's: the project that already reads it, or a new Shared one made
    /// over it and named after it. The project is read as an organisation's own knowledge where that
    /// module loads, and every other project draws on it from its next turn. Nothing is mapped here.
    pub fn set_organisation(&self, folder: &Path) -> Result<ProjectEntry> {
        let folder = crate::folders::checked(folder)?;
        let entry = match crate::folders::project_reading(self.person(), &folder)? {
            Some(entry) => entry,
            None => {
                let name = self.free_name(&crate::folders::folder_name(&folder))?;
                let made = self.new_project(&name, &folder)?;
                self.projects()?
                    .into_iter()
                    .find(|p| p.id == made.id)
                    .ok_or(StoreError::NoSuchProject(made.id))?
            }
        };
        if self
            .modules()
            .available()?
            .iter()
            .any(|m| m.name == ORGANISATION_MODULE)
        {
            let store = self.open_project(&entry.id)?;
            self.modules().set(&store, ORGANISATION_MODULE, true)?;
        }
        self.person().set_setting(ORGANISATION, &entry.id)?;
        Ok(entry)
    }

    /// Stops every project drawing on the organisation's folder; whether one was chosen. Its project
    /// stays, with its map.
    pub fn clear_organisation(&self) -> Result<bool> {
        Ok(self.person().remove_setting(ORGANISATION)?)
    }

    /// `name`, or `name` said to be the organisation's when a project already has it.
    fn free_name(&self, name: &str) -> Result<String> {
        let taken = |name: &str, all: &[ProjectEntry]| {
            let lower = name.to_lowercase();
            all.iter().any(|p| p.name.to_lowercase() == lower)
        };
        let all = self.projects()?;
        if !taken(name, &all) {
            return Ok(name.to_string());
        }
        let ours = format!("{name} (organisation)");
        if taken(&ours, &all) {
            return Err(AppError::ProjectExists(ours));
        }
        Ok(ours)
    }
}
