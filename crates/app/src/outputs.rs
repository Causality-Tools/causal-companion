//! A document the agent writes (S086): an answer written as Word in a template, into the project's outputs
//! folder in its Working Folder, with its casebook page `outputs/<run>.md` listing each claim and its sources.
//! The file is mapped with the folder like any other, so what it says can be found again.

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
    /// Writes the answer of `run` as a Word document, on `template` when one is given, into the Working
    /// Folder's `outputs` folder under its question's name (a name not taken), and its casebook page.
    pub fn create_document(
        &self,
        project: &ProjectEntry,
        run: &str,
        template: Option<&[u8]>,
        harness: &str,
    ) -> Result<Created> {
        let store = self.open_project(&project.id)?;
        let answer =
            answer_in(&store, run)?.ok_or_else(|| AppError::NoLastAnswer(project.name.clone()))?;
        let Some(folder) = crate::folders::working_folder(&store)? else {
            return Err(AppError::NoFolder(project.name.clone()));
        };
        let (draft, unanchored) = answer_draft(&answer, harness);
        let bytes =
            cc_office::write_docx(&draft, template).map_err(|e| AppError::Work(e.entry()))?;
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
        // Its casebook page: each claim, and the sources it is anchored to.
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
/// original itself only on the person's yes in the native dialog (class c), which the caller has asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateInto {
    NewVersion,
    /// The person said yes to writing into the original.
    Original,
}

impl App {
    /// Replaces one paragraph of a Word file as a tracked deletion and insertion by the agent, now, with a
    /// comment giving why; the other side's tracked changes and comments are kept, none accepted or
    /// rejected. Written as `<name> (agent).docx` beside the original (a name not taken), or into the
    /// original with [`UpdateInto::Original`]. Gives where it was written.
    pub fn update_document(
        &self,
        path: &std::path::Path,
        target: &cc_office::ParagraphTarget,
        text: &str,
        why: &str,
        into: UpdateInto,
    ) -> Result<PathBuf> {
        let bytes = std::fs::read(path).map_err(|_| AppError::DocumentGone(path.to_path_buf()))?;
        let explanation = (!why.trim().is_empty()).then(|| cc_office::Explanation {
            why: why.trim().to_string(),
            sources: Vec::new(),
        });
        let revised = cc_office::replace_paragraph_tracked(
            &bytes,
            target,
            text,
            &cc_office::Revision::agent(crate::utc_now_iso()),
            explanation.as_ref(),
        )
        .map_err(|e| AppError::Work(e.entry()))?;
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
                            format!("{stem} (agent).docx")
                        } else {
                            format!("{stem} (agent {n}).docx")
                        })
                    })
                    .find(|p| !p.exists())
                    .unwrap_or_else(|| dir.join(format!("{stem} (agent).docx")))
            }
        };
        std::fs::write(&to, &revised).map_err(|e| couldnt(&to, &e))?;
        Ok(to)
    }
}
