//! A document the agent writes (S086): an answer written as Word in a template, into the project's outputs
//! folder in its Working Folder, with its Wiki page `outputs/<run>.md` listing each claim and its sources.
//! The file is mapped with the folder like any other, so what it says can be found again. Each document
//! written, each tracked change (S087) and each update of a deck (S088) is an action in the work graph
//! that changed its file, so "why did you change this file?" is answered from the record (S029).

use crate::work::{Drafted, answer_draft, answer_in};
use crate::{App, AppError, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_store::ProjectEntry;
use std::path::PathBuf;

/// A document written into the outputs folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    pub path: PathBuf,
    pub drafted: Drafted,
}

impl App {
    /// Writes the answer of `run` as a Word document into the Working Folder's `outputs` folder under
    /// its question's name (a name not taken), and its Wiki page. With `doc_type`, one of the
    /// project's document types, it is built from that type's copied template (S120), or from the
    /// office crate's default when the type has none; a type written in PowerPoint is refused. `approved`
    /// is what the person said yes to, in the words they were shown; the write is kept in the work graph
    /// as an action of the run, led to by its outcome, under that yes.
    /// Whether the answer of `run` was source-checked (S204): an unchecked kind's is written with no
    /// sources, and asking to write it says so.
    pub fn answer_checked(&self, project: &ProjectEntry, run: &str) -> Result<bool> {
        let store = self.open_project(&project.id)?;
        let answer =
            answer_in(&store, run)?.ok_or_else(|| AppError::NoLastAnswer(project.name.clone()))?;
        Ok(answer.checked())
    }

    pub fn create_document(
        &self,
        project: &ProjectEntry,
        run: &str,
        doc_type: Option<&str>,
        harness: &str,
        approved: Option<&str>,
    ) -> Result<Created> {
        let store = self.open_project(&project.id)?;
        let answer =
            answer_in(&store, run)?.ok_or_else(|| AppError::NoLastAnswer(project.name.clone()))?;
        let Some(folder) = crate::folders::working_folder(&store)? else {
            return Err(AppError::NoFolder(project.name.clone()));
        };
        let template = match doc_type {
            Some(id) => crate::doc_types::word_template(&store, id)?,
            None => None,
        };
        let (draft, unanchored) = answer_draft(&answer, harness);
        let bytes = cc_office::write_docx(&draft, template.as_deref())
            .map_err(|e| AppError::Work(e.entry()))?;
        let outputs = folder.join("outputs");
        std::fs::create_dir_all(&outputs).map_err(|e| couldnt(&outputs, &e))?;
        let stem: String = answer
            .question
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' {
                    c
                } else {
                    ' '
                }
            })
            .collect::<String>()
            .split_whitespace()
            .take(10)
            .collect::<Vec<_>>()
            .join(" ");
        let stem = if stem.is_empty() {
            "Answer".to_string()
        } else {
            stem
        };
        let path = (1..)
            .map(|n| {
                outputs.join(if n == 1 {
                    format!("{stem}.docx")
                } else {
                    format!("{stem} ({n}).docx")
                })
            })
            .find(|p| !p.exists())
            .unwrap_or_else(|| outputs.join(format!("{stem}.docx")));
        std::fs::write(&path, &bytes).map_err(|e| couldnt(&path, &e))?;
        // A document whose write cannot be kept in the work graph is not left behind: the file, new
        // under a name not taken, is removed, so the person told it failed finds none (S029).
        crate::work_graph::wrote(
            &store,
            &answer.run,
            &format!(
                "Wrote the answer to \"{}\" as a Word document",
                answer.question.trim()
            ),
            "the person asked for this run's checked answer as a Word document",
            &path,
            None,
            approved.map(|allowed| crate::work_graph::Approved {
                class: "b",
                allowed,
            }),
        )
        .map_err(|e| {
            let _ = std::fs::remove_file(&path);
            AppError::Work(e.entry())
        })?;
        // What the app wrote from the sources is no source of theirs (S275): it is left out of the
        // evidence, so no map reads it and no answer cites it. Only this file: a folder of the
        // person's own that is called outputs is read as any other.
        if let Some(named) = crate::working::doc_path_of(&store, &path)? {
            cc_ingest::leave_out(&store, &named)?;
        }
        // Its Wiki page: each claim, and the sources it is anchored to.
        let mut body = format!(
            "# {}\n\nWritten by run {} to `outputs/{}`.\n\n## Claims\n\n",
            answer.question,
            answer.run,
            path.file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default()
        );
        for c in &answer.claims {
            let sources: Vec<String> = c
                .citations
                .iter()
                .map(|s| format!("{}, characters {}–{}", s.document, s.start, s.end))
                .collect();
            body.push_str(&format!("- {} ({})\n", c.text, sources.join("; ")));
        }
        if !answer.caveats.is_empty() {
            body.push_str("\n## Caveats\n\n");
            for c in &answer.caveats {
                body.push_str(&format!("- {c}\n"));
            }
        }
        cc_codex::Codex::new(&store)
            .and_then(|codex| {
                codex.at(crate::utc_now_iso()).write(
                    cc_codex::Writer::Outputs,
                    &cc_codex::Page {
                        path: format!("outputs/{}.md", answer.run),
                        title: answer.question.clone(),
                        description: "A Word document the agent wrote from a checked answer."
                            .into(),
                        body_md: body,
                        written_by_run: answer.run.clone(),
                        as_of: answer.run.clone(),
                        ..cc_codex::Page::default()
                    },
                )
            })
            .map_err(|e| AppError::Work(e.entry()))?;
        // The document's page mirrored into the person's folder, never failing the document (S058).
        self.mirror_after(project, &store);
        let mut spans: Vec<usize> = answer
            .claims
            .iter()
            .flat_map(|c| c.citations.iter().map(|x| x.number))
            .collect();
        spans.sort_unstable();
        spans.dedup();
        Ok(Created {
            path,
            drafted: Drafted {
                bytes,
                title: answer.question.clone(),
                run: answer.run.clone(),
                claims: answer.claims.len() - unanchored,
                sources: spans.len(),
                caveats: answer.caveats.len() + unanchored,
                unanchored,
            },
        })
    }
}

fn couldnt(path: &std::path::Path, e: &std::io::Error) -> AppError {
    AppError::Work(Entry::new(
        "app/could-not-write-output",
        format!("{} could not be written ({e}).", path.display()),
        "Check the Working Folder can be written to, then create the document again.",
    ))
}

/// Where an updated document goes (S087): a new version beside the original by default (class b); the
/// original itself (class c) only when the person asked for it, on their yes in the native dialog or by
/// their own command (`harness revise --into-original`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateInto {
    NewVersion,
    /// Into the original itself, as the person asked.
    Original,
}

impl UpdateInto {
    /// The class of the write: a new file (b), or a change to a file the person already has (c).
    fn class(self) -> &'static str {
        match self {
            UpdateInto::NewVersion => "b",
            UpdateInto::Original => "c",
        }
    }
}

/// Writes a revised file: as `<name> (agent).<ext>` beside the original, under a name not taken, or into
/// the original itself. Gives where it was written and, for the original, its hash before.
fn write_revised(
    path: &std::path::Path,
    revised: &[u8],
    ext: &str,
    into: UpdateInto,
) -> Result<(PathBuf, Option<String>)> {
    let to = match into {
        UpdateInto::Original => path.to_path_buf(),
        UpdateInto::NewVersion => {
            let dir = path.parent().unwrap_or(std::path::Path::new("."));
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "document".into());
            (1..)
                .map(|n| {
                    dir.join(if n == 1 {
                        format!("{stem} (agent).{ext}")
                    } else {
                        format!("{stem} (agent {n}).{ext}")
                    })
                })
                .find(|p| !p.exists())
                .unwrap_or_else(|| dir.join(format!("{stem} (agent).{ext}")))
        }
    };
    let before = match into {
        UpdateInto::Original => crate::work_graph::hash_of(&to),
        UpdateInto::NewVersion => None,
    };
    std::fs::write(&to, revised).map_err(|e| couldnt(&to, &e))?;
    Ok((to, before))
}

/// A deck updated (S088): where it was written, the slides added and changed as the new file numbers
/// them, and the work graphs that keep the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckRevised {
    pub path: PathBuf,
    pub added: Vec<usize>,
    pub changed: Vec<usize>,
    /// The projects whose folders hold the file written, each keeping the change in its work graph (S029).
    pub kept_in: Vec<String>,
    /// Each project holding the file that could not keep it, with why, such as being open elsewhere.
    pub not_kept: Vec<String>,
}

/// What an update changes in a paragraph (S087).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentChange<'a> {
    /// Its text, replaced: a tracked deletion of what it says and a tracked insertion of this.
    Text(&'a str),
    /// Its formatting: a tracked formatting change on each run it changes, and on the paragraph for its
    /// style, one of the document's own.
    Format(&'a cc_office::Formatting),
}

/// A Word file revised as a tracked change: where it was written, and the work graphs that keep the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updated {
    pub path: PathBuf,
    /// The other authors whose tracked changes hold text a formatting change left exactly as it was.
    pub held_by: Vec<String>,
    /// The projects whose folders hold the file written, each keeping the change in its work graph (S029).
    pub kept_in: Vec<String>,
    /// Each project holding the file that could not keep it, with why, such as being open elsewhere.
    pub not_kept: Vec<String>,
}

impl App {
    /// Changes one paragraph of a Word file as the agent's tracked change, now, with a comment giving why
    /// and the sources it stands on, as `because` has them (no comment with neither given): its text replaced as a tracked
    /// deletion and insertion, or its formatting changed as tracked formatting changes. The other side's
    /// tracked changes and comments are kept, none accepted or rejected. Written as `<name> (agent).docx` beside the original (a name not taken), or into the
    /// original with [`UpdateInto::Original`]. Gives where it was written, and the projects whose folders
    /// hold that file, each keeping the change in its work graph (S029). `approved` is what the person
    /// said yes to, in the words they were shown, kept as the change's approval (class b, or c into the
    /// original); with nothing asked it is `None`, and the change is kept with no approval at all.
    pub fn update_document(
        &self,
        path: &std::path::Path,
        target: &cc_office::ParagraphTarget,
        change: DocumentChange<'_>,
        because: &cc_office::Explanation,
        into: UpdateInto,
        approved: Option<&str>,
    ) -> Result<Updated> {
        let bytes = std::fs::read(path).map_err(|_| AppError::DocumentGone(path.to_path_buf()))?;
        let why = because.why.trim();
        let explanation =
            (!why.is_empty() || !because.sources.is_empty()).then(|| cc_office::Explanation {
                why: why.to_string(),
                sources: because.sources.clone(),
            });
        let revision = cc_office::Revision::agent(crate::utc_now_iso());
        let (revised, held_by) = match change {
            DocumentChange::Text(text) => (
                cc_office::replace_paragraph_tracked(
                    &bytes,
                    target,
                    text,
                    &revision,
                    explanation.as_ref(),
                )
                .map_err(|e| AppError::Work(e.entry()))?,
                Vec::new(),
            ),
            DocumentChange::Format(formatting) => {
                let done = cc_office::format_paragraph_tracked(
                    &bytes,
                    target,
                    formatting,
                    &revision,
                    explanation.as_ref(),
                )
                .map_err(|e| AppError::Work(e.entry()))?;
                (done.bytes, done.held_by)
            }
        };
        let (to, before) = write_revised(path, &revised, "docx", into)?;
        let name = |p: &std::path::Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let class = into.class();
        let (kept_in, not_kept) = self.keep_change(
            &to,
            &match change {
                DocumentChange::Text(_) => {
                    format!("Replaced {target} of {} as a tracked change", name(path))
                }
                DocumentChange::Format(_) => format!(
                    "Changed the formatting of {target} of {} as a tracked change",
                    name(path)
                ),
            },
            why,
            before,
            approved.map(|allowed| crate::work_graph::Approved { class, allowed }),
        );
        Ok(Updated {
            path: to,
            held_by,
            kept_in,
            not_kept,
        })
    }

    /// Updates a deck (S088): slides added in the deck's own layout and shapes' text replaced in place,
    /// every other part of the file kept as it is, each change listed in its slide's notes under the
    /// agent's name and the time, with why and the sources it stands on. Written as `<name> (agent).pptx`
    /// beside the original (a name not taken), or into the original with [`UpdateInto::Original`]. Gives
    /// where it was written, the slides added and changed as the new file numbers them, and the projects
    /// whose folders hold that file, each keeping the change in its work graph (S029). `approved` is what
    /// the person said yes to, kept as the change's approval (class b, or c into the original).
    pub fn update_deck(
        &self,
        path: &std::path::Path,
        update: &cc_office::DeckUpdate,
        into: UpdateInto,
        approved: Option<&str>,
    ) -> Result<DeckRevised> {
        if update.add.is_empty() && update.replace.is_empty() {
            return Err(AppError::Work(Entry::new(
                "app/no-deck-change",
                "No change to the deck was asked for, so nothing was written.",
                "Say which slide to add, or which shape's text to replace.",
            )));
        }
        let bytes = std::fs::read(path).map_err(|_| AppError::DocumentGone(path.to_path_buf()))?;
        let revision = cc_office::Revision::agent(crate::utc_now_iso());
        let done = cc_office::update_pptx(&bytes, update, &revision)
            .map_err(|e| AppError::Work(e.entry()))?;
        let (to, before) = write_revised(path, &done.bytes, "pptx", into)?;
        let slides = |numbers: &[usize]| {
            let numbers: Vec<String> = numbers.iter().map(usize::to_string).collect();
            format!(
                "slide{} {}",
                if numbers.len() == 1 { "" } else { "s" },
                numbers.join(", ")
            )
        };
        let mut did = Vec::new();
        if !done.added.is_empty() {
            did.push(format!("added {}", slides(&done.added)));
        }
        if !done.changed.is_empty() {
            did.push(format!("replaced text on {}", slides(&done.changed)));
        }
        let mut whys: Vec<&str> = update
            .add
            .iter()
            .map(|a| a.because.why.trim())
            .chain(update.replace.iter().map(|c| c.because.why.trim()))
            .filter(|w| !w.is_empty())
            .collect();
        whys.dedup();
        let (kept_in, not_kept) = self.keep_change(
            &to,
            &format!(
                "Updated the deck {}: {}",
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                did.join("; ")
            ),
            &whys.join("; "),
            before,
            approved.map(|allowed| crate::work_graph::Approved {
                class: into.class(),
                allowed,
            }),
        );
        Ok(DeckRevised {
            path: to,
            added: done.added,
            changed: done.changed,
            kept_in,
            not_kept,
        })
    }

    /// Keeps a change the app wrote to `file` in the work graph of each project whose folders hold it, as
    /// an action of its own, under the person's yes when one was asked; gives the projects that kept it
    /// and, with why, those that could not.
    fn keep_change(
        &self,
        file: &std::path::Path,
        words: &str,
        why: &str,
        before: Option<String>,
        approved: Option<crate::work_graph::Approved<'_>>,
    ) -> (Vec<String>, Vec<String>) {
        let full = PathBuf::from(crate::work_graph::file_key(file));
        let run = format!("revise-{}", crate::now_millis());
        let (mut kept, mut not_kept) = (Vec::new(), Vec::new());
        for p in self.projects().unwrap_or_default() {
            let holds = self
                .person()
                .open_project_to_read(&p.id)
                .ok()
                .and_then(|s| crate::folders::read_folders(&s).ok())
                .is_some_and(|all| all.iter().any(|f| full.starts_with(&f.path)));
            if !holds {
                continue;
            }
            let written = self.open_project(&p.id).and_then(|store| {
                crate::work_graph::wrote(
                    &store,
                    &run,
                    words,
                    why,
                    file,
                    before.clone(),
                    approved.as_ref().map(|a| crate::work_graph::Approved {
                        class: a.class,
                        allowed: a.allowed,
                    }),
                )
                .map_err(|e| AppError::Work(e.entry()))
            });
            match written {
                Ok(_) => kept.push(p.name),
                Err(e) => not_kept.push(format!("{}: {}", p.name, e.entry().message)),
            }
        }
        (kept, not_kept)
    }
}
