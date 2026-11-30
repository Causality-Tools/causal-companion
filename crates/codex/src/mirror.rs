//! The workspace folder (S058): the Wiki's pages written out as plain files the person can open in
//! other tools. Rows are the truth and the folder a one-way mirror of them: each page is written as
//! `<root>/<project's folder>/<path>` with its description, as-of mark and run in YAML front matter,
//! through a file beside it renamed into place, and the SHA-256 of what was written is kept. A file
//! whose bytes differ from what was kept was edited by hand: it is named, left as the person made it,
//! and never read back, and a page whose file was deleted is written again. Only `codex_page` rows go
//! out, so neither a chapter's text nor a passage the map quotes reaches the folder by this route.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Codex.md (the workspace folder).

use crate::{Codex, CodexError, Result, check_path, iso_8601};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What one mirror of a project's pages did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mirrored {
    /// The project's folder in the mirror.
    pub dir: PathBuf,
    /// Files written, new or changed.
    pub written: usize,
    /// Files already as their page is.
    pub unchanged: usize,
    /// Files taken out because their page is gone.
    pub removed: usize,
    /// Pages whose file was edited by hand, by the page's path: left as the person made it, never read.
    pub edited: Vec<String>,
}

/// A name a folder can take on any file system: the characters a path or a dialog refuses become `-`.
pub fn folder_name(name: &str, id: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim().trim_start_matches('.').trim();
    if clean.is_empty() {
        id.to_string()
    } else {
        format!("{clean} ({id})")
    }
}

/// A value as a YAML double-quoted scalar.
fn yaml(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// A file's hash, or `None` when there is no file.
fn hash_of(file: &Path) -> std::io::Result<Option<String>> {
    match std::fs::read(file) {
        Ok(bytes) => Ok(Some(sha256(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Writes `bytes` to `file` through a file beside it renamed into place, so a reader never meets half.
pub(crate) fn write_whole(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let beside = file.with_file_name(format!(".{name}.writing"));
    std::fs::write(&beside, bytes)?;
    std::fs::rename(&beside, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&beside);
    })
}

impl Codex<'_> {
    /// Mirrors this project's pages into `<root>/<dir_name>`, one way. The root must already be there,
    /// a folder the person chose: a mirror never makes it. Each page is written only when its file
    /// differs from it; a file edited by hand is left as it is and named in [`Mirrored::edited`]; a page
    /// gone takes its file with it, unless that file was edited. An error names the folder.
    pub fn mirror_to(&self, root: &Path, dir_name: &str) -> Result<Mirrored> {
        let failed = |why: String| CodexError::Mirror {
            folder: root.display().to_string(),
            why,
        };
        let io = |e: std::io::Error| failed(e.to_string());
        if !root.is_dir() {
            return Err(failed("it is not there".into()));
        }
        let dir = root.join(dir_name);
        let mut done = Mirrored {
            dir: dir.clone(),
            ..Mirrored::default()
        };
        let pages = self.store.db().rows(
            "SELECT path, title, description, body_md, written_by_run, as_of, written_at
             FROM codex_page ORDER BY path",
            &[],
        )?;
        let mut current = BTreeSet::new();
        for r in &pages {
            let path = r.text(0)?;
            if check_path(path).is_err() {
                continue;
            }
            let file = dir.join(path);
            current.insert(file.display().to_string());
            let bytes = format!(
                "---\ntitle: {}\ndescription: {}\nas_of: {}\nwritten_by_run: {}\nwritten_at: {}\nmirror: {}\n---\n\n{}",
                yaml(r.text(1)?),
                yaml(r.text(2)?),
                yaml(r.text(5)?),
                yaml(r.text(4)?),
                yaml(&iso_8601(r.text(6)?)),
                yaml("A copy of the Wiki's page. Edits here are never read back."),
                r.text(3)?
            )
            .into_bytes();
            let want = sha256(&bytes);
            let kept = self.kept_hash(&file)?;
            match hash_of(&file).map_err(io)? {
                Some(now) if now == want => {
                    if kept.as_deref() != Some(want.as_str()) {
                        self.keep_hash(&file, &want)?;
                    }
                    done.unchanged += 1;
                }
                // Not as the mirror left it, or never the mirror's: the person's, so it is not touched.
                Some(now) if kept.as_deref() != Some(now.as_str()) => {
                    done.edited.push(path.to_string());
                }
                _ => {
                    write_whole(&file, &bytes).map_err(io)?;
                    self.keep_hash(&file, &want)?;
                    done.written += 1;
                }
            }
        }
        // Files of pages gone, in this project's folder of this mirror.
        let under = self
            .store
            .db()
            .rows("SELECT file, sha256 FROM codex_mirror ORDER BY file", &[])?;
        for r in &under {
            let name = r.text(0)?;
            let file = PathBuf::from(name);
            if !file.starts_with(&dir) || current.contains(name) {
                continue;
            }
            match hash_of(&file).map_err(io)? {
                Some(now) if now == r.text(1)? => {
                    std::fs::remove_file(&file).map_err(io)?;
                    done.removed += 1;
                }
                Some(_) => {
                    // Edited by hand after its page went: said once, then the person's alone.
                    done.edited.push(
                        file.strip_prefix(&dir)
                            .unwrap_or(&file)
                            .display()
                            .to_string(),
                    );
                }
                None => {}
            }
            self.store
                .db()
                .exec("DELETE FROM codex_mirror WHERE file = ?", &[name.into()])?;
        }
        Ok(done)
    }

    fn kept_hash(&self, file: &Path) -> Result<Option<String>> {
        let rows = self.store.db().rows(
            "SELECT sha256 FROM codex_mirror WHERE file = ?",
            &[file.display().to_string().into()],
        )?;
        Ok(match rows.first() {
            Some(r) => Some(r.text(0)?.to_string()),
            None => None,
        })
    }

    fn keep_hash(&self, file: &Path, sha: &str) -> Result<()> {
        self.store.db().exec(
            "INSERT INTO codex_mirror (file, sha256) VALUES (?, ?)
             ON CONFLICT (file) DO UPDATE SET sha256 = excluded.sha256",
            &[file.display().to_string().into(), sha.into()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
