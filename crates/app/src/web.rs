//! A web address saved into the Working Folder (S169, ADR 0085): fetched once, when the person adds it,
//! through the egress gateway as an agreed download, and kept as a file, a document as itself and a web
//! page as its HTML, named from its title. The address and when it was saved are kept in the project;
//! the file is then mapped and cited like any other, and stays if the page changes or goes.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Drawing-on-Projects.md (Sources).

use crate::{App, AppError, Result};
use cc_egress::{Mode, OutboundRequest, Purpose};
use cc_store::{ProjectStore, Val};
use std::path::{Path, PathBuf};

/// The largest file a web address is saved as.
pub const MAX_BYTES: u64 = 200 * 1024 * 1024;

/// The table this module owns in a project's file.
pub(crate) const STEP: &str = "CREATE TABLE web_page (
    url TEXT PRIMARY KEY CHECK (length(trim(url)) > 0),
    file TEXT NOT NULL CHECK (length(trim(file)) > 0),
    saved_at TEXT NOT NULL DEFAULT (datetime('now'))
);";

/// What a fetch brought back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub status: u16,
    pub content_type: Option<String>,
    pub body: Vec<u8>,
}

/// A web page saved into the Working Folder, as Sources lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebPage {
    pub url: String,
    pub file: PathBuf,
    /// When it was saved, as "3 Nov 2026".
    pub saved: String,
}

/// A checked address: http or https only.
fn address(url: &str) -> Result<url::Url> {
    let parsed =
        url::Url::parse(url.trim()).map_err(|_| AppError::NotAWebAddress(url.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(AppError::NotAWebAddress(url.to_string()));
    }
    Ok(parsed)
}

/// The page's title, from its HTML.
fn title_of(html: &str) -> Option<String> {
    let lower = html.to_lowercase();
    let start = lower.find("<title")?;
    let open = lower[start..].find('>')? + start + 1;
    let end = lower[open..].find("</title>")? + open;
    let t = html[open..end]
        .replace("&amp;", "&")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!t.is_empty()).then_some(t)
}

/// A name safe as a file name: no path separators or colons, no leading dot, at most 80 characters.
fn safe_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '\0') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    let short: String = trimmed.chars().take(80).collect();
    if short.is_empty() {
        "Web page".into()
    } else {
        short
    }
}

/// The kind of file the fetch is, by its content type, else the address's extension; and its file name.
fn file_name(url: &url::Url, fetched: &Fetched) -> Result<String> {
    let ct = fetched
        .content_type
        .as_deref()
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let last = url
        .path_segments()
        .and_then(|mut s| s.next_back().map(str::to_string))
        .filter(|s| !s.is_empty())
        .map(|s| percent_decode(&s));
    let ext_of = |name: &str| {
        Path::new(name)
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
    };
    let kind = match ct.as_str() {
        "text/html" | "application/xhtml+xml" => "html".to_string(),
        "application/pdf" => "pdf".into(),
        "text/plain" => "txt".into(),
        "text/markdown" => "md".into(),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx".into(),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx".into(),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => {
            "pptx".into()
        }
        _ => last
            .as_deref()
            .and_then(ext_of)
            .filter(|e| cc_ingest::reads_kind(e))
            .ok_or_else(|| AppError::WebTypeUnread {
                url: url.to_string(),
                kind: if ct.is_empty() {
                    "unknown".into()
                } else {
                    ct.clone()
                },
            })?,
    };
    if !cc_ingest::reads_kind(&kind) {
        return Err(AppError::WebTypeUnread {
            url: url.to_string(),
            kind,
        });
    }
    let stem = if kind == "html" {
        title_of(&String::from_utf8_lossy(&fetched.body))
    } else {
        None
    }
    .or_else(|| {
        last.as_deref().map(|l| {
            Path::new(l)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| l.to_string())
        })
    })
    .unwrap_or_else(|| url.host_str().unwrap_or("Web page").to_string());
    Ok(format!("{}.{kind}", safe_name(&stem)))
}

fn percent_decode(s: &str) -> String {
    url::form_urlencoded::parse(s.replace('+', "%2B").as_bytes())
        .map(|(k, v)| {
            if v.is_empty() {
                k.into_owned()
            } else {
                format!("{k}={v}")
            }
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Saves what a fetch brought back into the Working Folder and records its address (S169). A page saved
/// before under the same address is replaced only with `again`.
pub fn save_in(store: &ProjectStore, url: &str, fetched: &Fetched, again: bool) -> Result<WebPage> {
    store.migrate(crate::MIGRATIONS)?;
    let parsed = address(url)?;
    if !(200..300).contains(&fetched.status) {
        return Err(AppError::WebRefused {
            url: url.to_string(),
            status: fetched.status,
            said: String::from_utf8_lossy(&fetched.body)
                .chars()
                .take(200)
                .collect::<String>()
                .trim()
                .to_string(),
        });
    }
    if fetched.body.len() as u64 > MAX_BYTES {
        return Err(AppError::WebTooLarge(url.to_string()));
    }
    let working = crate::folders::folders(store)?
        .into_iter()
        .find(|f| f.working)
        .ok_or(AppError::NoWorkingFolder)?;
    let before = pages_in(store)?
        .into_iter()
        .find(|p| p.url == parsed.as_str());
    if before.is_some() && !again {
        return Err(AppError::WebSavedBefore(parsed.to_string()));
    }
    let to = match &before {
        Some(p) => p.file.clone(),
        None => {
            let name = file_name(&parsed, fetched)?;
            let mut to = working.path.join(&name);
            let mut n = 2;
            while to.exists() {
                let p = Path::new(&name);
                let stem = p
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let ext = p
                    .extension()
                    .map(|e| e.to_string_lossy().into_owned())
                    .unwrap_or_default();
                to = working.path.join(format!("{stem} ({n}).{ext}"));
                n += 1;
            }
            to
        }
    };
    let tmp = to.with_file_name(format!(
        ".{}.saving",
        to.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    let written = std::fs::write(&tmp, &fetched.body).and_then(|()| std::fs::rename(&tmp, &to));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::DocumentNotWritten {
            to,
            why: e.to_string(),
        });
    }
    store.db().exec(
        "INSERT INTO web_page (url, file) VALUES (?1, ?2)
         ON CONFLICT (url) DO UPDATE SET file = excluded.file, saved_at = datetime('now')",
        &[
            Val::from(parsed.to_string()),
            Val::from(to.to_string_lossy().into_owned()),
        ],
    )?;
    Ok(pages_in(store)?
        .into_iter()
        .find(|p| p.url == parsed.as_str())
        .unwrap_or(WebPage {
            url: parsed.to_string(),
            file: to,
            saved: "today".into(),
        }))
}

/// The web pages saved into the project, in the order saved.
pub fn pages_in(store: &ProjectStore) -> Result<Vec<WebPage>> {
    store.migrate(crate::MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT url, file, saved_at FROM web_page ORDER BY rowid",
            &[],
        )?
        .iter()
        .map(|r| {
            Ok(WebPage {
                url: r.text(0)?.to_string(),
                file: PathBuf::from(r.text(1)?),
                saved: crate::sources::day(r.text(2)?),
            })
        })
        .collect()
}

/// Stops listing a web page as a source; its saved file stays in the Working Folder.
pub fn remove_in(store: &ProjectStore, url: &str) -> Result<bool> {
    store.migrate(crate::MIGRATIONS)?;
    Ok(store.db().exec(
        "DELETE FROM web_page WHERE url = ?",
        &[Val::from(url.to_string())],
    )? > 0)
}

impl App {
    /// Fetches a web address once, through the gateway as an agreed download, and saves it into the
    /// Working Folder (S169); with `again`, a page saved before is fetched again and replaced.
    pub async fn add_web_address(&self, project: &str, url: &str, again: bool) -> Result<WebPage> {
        let parsed = address(url)?;
        if self.gateway().config().mode == Mode::Offline {
            return Err(AppError::WebOffline(parsed.to_string()));
        }
        {
            let store = self.open_project(project)?;
            if !again && pages_in(&store)?.iter().any(|p| p.url == parsed.as_str()) {
                return Err(AppError::WebSavedBefore(parsed.to_string()));
            }
        }
        let req = OutboundRequest::get(parsed.to_string(), Purpose::Download)
            .for_project(Some(project.to_string()));
        let resp = self.gateway().stream(req).await?;
        let content_type = resp
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("content-type"))
            .map(|(_, v)| v.clone());
        let status = resp.status;
        let mut body = Vec::new();
        let mut stream = resp;
        use futures_util::StreamExt;
        while let Some(chunk) = stream.next().await {
            body.extend_from_slice(&chunk?);
            if body.len() as u64 > MAX_BYTES {
                return Err(AppError::WebTooLarge(parsed.to_string()));
            }
        }
        let fetched = Fetched {
            status,
            content_type,
            body,
        };
        save_in(
            &self.open_project(project)?,
            parsed.as_str(),
            &fetched,
            again,
        )
    }

    /// The web pages saved into a project.
    pub fn web_pages(&self, project: &str) -> Result<Vec<WebPage>> {
        pages_in(&self.open_project(project)?)
    }
}

#[cfg(test)]
mod tests;
