//! The projects a project draws on (S157, ADR 0083): added when it is made or in its settings, read live
//! and never mapped again, one level deep. A Private project added to one that is not Private is
//! added only after the person is told what changes.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Drawing-on-Projects.md (Sources).

use crate::{App, AppError, Result};
use cc_store::{PersonStore, ProjectEntry, StoreError};

/// One project a project draws on, as its Sources list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub name: String,
    pub private: bool,
    pub documents: usize,
    /// When its folder was last mapped (the newest document's), if it has been.
    pub mapped_at: Option<String>,
    /// It was deleted after it was added: shown as gone, with Remove.
    pub gone: bool,
    /// Why it cannot be read just now, in plain words, when it cannot.
    pub unavailable: Option<String>,
    /// It is the organisation's folder, which every project draws on (S288): chosen in the app's
    /// settings, never added to or removed from one project.
    pub organisation: bool,
}

impl Source {
    /// Its state in a few words, for beside its name: "Private · 412 documents · mapped 3 Nov 2026".
    pub fn words(&self) -> String {
        if self.gone {
            return "deleted: its documents can no longer be read".into();
        }
        if let Some(why) = &self.unavailable {
            return why.clone();
        }
        let level = if self.private { "Private" } else { "Shared" };
        let docs = match self.documents {
            1 => "1 document".to_string(),
            n => format!("{n} documents"),
        };
        match &self.mapped_at {
            Some(at) if self.documents > 0 => format!("{level} · {docs} · mapped {}", day(at)),
            _ => format!("{level} · not mapped yet: map it in its own project"),
        }
    }
}

/// When a project's folder was last mapped, as "3 Nov 2026": its newest document's, if it has any.
pub fn mapped_on(store: &cc_store::ProjectStore) -> Option<String> {
    store
        .db()
        .rows("SELECT max(mapped_at) FROM document", &[])
        .ok()?
        .first()?
        .opt_text(0)
        .ok()
        .flatten()
        .map(day)
}

/// `2026-11-03 10:15:00` as `3 Nov 2026`.
pub(crate) fn day(at: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let date = at.split([' ', 'T']).next().unwrap_or(at);
    let mut parts = date.split('-');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(y), Some(m), Some(d)) => match (m.parse::<usize>(), d.parse::<u32>()) {
            (Ok(m @ 1..=12), Ok(d)) => format!("{d} {} {y}", MONTHS[m - 1]),
            _ => date.to_string(),
        },
        _ => date.to_string(),
    }
}

/// What drawing on `other` changes for `this`, said before it is added: only when `other` is Private
/// and `this` is not.
pub fn private_warning(this: &ProjectEntry, other: &ProjectEntry) -> Option<String> {
    (other.private && !this.private).then(|| {
        format!(
            "{} is Private. Answers in {} that use it become Private too: only this computer and hosts you trust with Private will read them.",
            other.name, this.name
        )
    })
}

fn entry(person: &PersonStore, id: &str) -> Result<ProjectEntry> {
    Ok(person
        .projects()?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| StoreError::NoSuchProject(id.to_string()))?)
}

/// The projects `project` draws on, over `person`, opening each under `holder`'s lock: for a caller
/// holding the person's file but not the app, such as the window's reader.
pub fn sources_of(
    person: &PersonStore,
    holder: &'static str,
    project: &str,
) -> Result<Vec<Source>> {
    let all = person.projects()?;
    let added = person.sources(project)?;
    let mut out = Vec::new();
    for (id, name) in crate::organisation::drawn_in(person, project)? {
        // The organisation's, unless the person also added it to this project by hand.
        let organisation = !added.iter().any(|(theirs, _)| theirs == &id);
        let Some(p) = all.iter().find(|p| p.id == id) else {
            out.push(Source {
                id,
                name,
                private: false,
                documents: 0,
                mapped_at: None,
                gone: true,
                unavailable: None,
                organisation,
            });
            continue;
        };
        out.push(source_of(person, holder, p, organisation)?);
    }
    Ok(out)
}

/// A project as a source: its level, its documents and when it was mapped, or why it cannot be read.
pub(crate) fn source_of(
    person: &PersonStore,
    holder: &'static str,
    p: &ProjectEntry,
    organisation: bool,
) -> Result<Source> {
    let (documents, mapped_at, unavailable) = match person.open_project(&p.id, holder) {
        Ok(store) => {
            let docs = cc_ingest::documents(&store)?.len();
            let at = store
                .db()
                .rows("SELECT max(mapped_at) FROM document", &[])?
                .first()
                .and_then(|r| r.opt_text(0).ok().flatten().map(str::to_string));
            (docs, at, None)
        }
        Err(e) => (0, None, Some(cc_catalogue::Catalogued::entry(&e).message)),
    };
    Ok(Source {
        id: p.id.clone(),
        name: p.name.clone(),
        private: p.private,
        documents,
        mapped_at,
        gone: false,
        unavailable,
        organisation,
    })
}

/// What drawing on `other` would change for `project`, before it is added (see [`private_warning`]).
pub fn draw_on_warning_in(
    person: &PersonStore,
    project: &str,
    other: &str,
) -> Result<Option<String>> {
    Ok(private_warning(
        &entry(person, project)?,
        &entry(person, other)?,
    ))
}

/// Makes `project` draw on `other`, over `person`. Nothing in `other` is copied, mapped or embedded.
pub fn draw_on_in(person: &PersonStore, project: &str, other: &str) -> Result<()> {
    let this = entry(person, project)?;
    if project == other {
        return Err(AppError::DrawsOnItself(this.name));
    }
    entry(person, other)?;
    Ok(person.add_source(project, other)?)
}

impl App {
    /// The projects `project` draws on, in the order added, each with its level, documents and when
    /// it was mapped.
    pub fn sources(&self, project: &str) -> Result<Vec<Source>> {
        sources_of(&self.person, self.holder, project)
    }

    /// What drawing on `other` would change for `project`, before it is added.
    pub fn draw_on_warning(&self, project: &str, other: &str) -> Result<Option<String>> {
        draw_on_warning_in(&self.person, project, other)
    }

    /// Makes `project` draw on `other`. Nothing in `other` is copied, mapped or embedded again.
    pub fn draw_on(&self, project: &str, other: &str) -> Result<()> {
        draw_on_in(&self.person, project, other)
    }

    /// Stops `project` drawing on `other`; whether it did. Past answers keep their citations.
    pub fn stop_drawing_on(&self, project: &str, other: &str) -> Result<bool> {
        Ok(self.person.remove_source(project, other)?)
    }

    /// The projects that draw on `id`, for the words before it is deleted.
    pub fn drawn_on_by(&self, id: &str) -> Result<Vec<ProjectEntry>> {
        let by = self.person.drawn_on_by(id)?;
        Ok(self
            .projects()?
            .into_iter()
            .filter(|p| by.contains(&p.id))
            .collect())
    }
}
