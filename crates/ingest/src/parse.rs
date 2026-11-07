//! The parsers, in process (the sandboxed parser worker is deferred): text and Markdown with the
//! standard library, Word with `cc_office::docx_text`, email with `mail-parser`, PDF with `oxidize-pdf`
//! (the `pdf` module), a span a page.
//! Each returns the parsed text with its page spans, and the document's own date when it states one.

use crate::{Caps, FileProblem, PageKind, PageSpan};
use cc_catalogue::Catalogued;
use std::sync::mpsc;
use std::time::Duration;

/// What a parser made of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParseOut {
    pub text: String,
    pub pages: Vec<PageSpan>,
    /// The document's own date, `YYYY-MM-DD`: an email's `Date:` header, else a date field in its
    /// text, else an Office file's properties.
    pub date: Option<String>,
    /// Why only part was read, when a cap cut it short.
    pub in_part: Option<FileProblem>,
}

/// The formats read tonight, by extension.
pub(crate) fn reads(kind: &str) -> bool {
    matches!(
        kind,
        "txt"
            | "text"
            | "md"
            | "markdown"
            | "log"
            | "docx"
            | "eml"
            | "pdf"
            | "xlsx"
            | "xlsm"
            | "pptx"
    )
}

/// Parses on a worker thread under the time cap. A parser that panics or overruns is reported, never
/// fatal. (An overrunning thread cannot be stopped in process; it is abandoned. The parser worker fixes
/// that by killing the process.)
pub(crate) fn parse_with_limit(
    kind: &str,
    bytes: Vec<u8>,
    caps: &Caps,
) -> Result<ParseOut, FileProblem> {
    let (tx, rx) = mpsc::channel();
    let (k, c) = (kind.to_string(), caps.clone());
    let spawned = std::thread::Builder::new()
        .name(format!("parse-{kind}"))
        .spawn(move || {
            let out =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parse(&k, &bytes, &c)));
            let _ = tx.send(out);
        });
    if spawned.is_err() {
        return Err(FileProblem::Damaged {
            kind: kind.to_string(),
            why: "no thread was free to read it".into(),
        });
    }
    match rx.recv_timeout(Duration::from_secs(caps.parse_seconds)) {
        Ok(Ok(out)) => out,
        Ok(Err(_)) => Err(FileProblem::Damaged {
            kind: kind.to_string(),
            why: "the reader stopped on something in the file it could not handle".into(),
        }),
        Err(_) => Err(FileProblem::TooSlow {
            seconds: caps.parse_seconds,
        }),
    }
}

fn parse(kind: &str, bytes: &[u8], caps: &Caps) -> Result<ParseOut, FileProblem> {
    // An email's header is its date; an Office file's or a PDF's properties are only when its text
    // states none. A PDF or a workbook reads only the pages under the cap, and counts them all; a
    // workbook's pages are its sheets, by name, and a deck's its slides.
    let mut kinds: Vec<PageKind> = Vec::new();
    let (pages, total_pages, date_hint, properties, mut in_part) = match kind {
        "docx" => (
            vec![docx(bytes)?],
            1,
            None,
            cc_office::office_date(bytes),
            None,
        ),
        "eml" => {
            let (text, date) = eml(bytes)?;
            (vec![text], 1, date, None, None)
        }
        "pdf" => {
            let pdf = crate::pdf::read(bytes, caps.max_pages)?;
            let no_text = (!pdf.no_text.is_empty())
                .then_some(FileProblem::PagesNeedOcr { pages: pdf.no_text });
            (pdf.pages, pdf.total, None, pdf.date, no_text)
        }
        "xlsx" | "xlsm" => {
            let (sheets, total) = crate::sheet::read(bytes, caps.max_pages)?;
            let (sheet_kinds, texts): (Vec<_>, Vec<_>) = sheets
                .into_iter()
                .map(|s| (PageKind::Sheet(s.name), s.text))
                .unzip();
            kinds = sheet_kinds;
            (texts, total, None, cc_office::office_date(bytes), None)
        }
        "pptx" => {
            let slides = deck(bytes)?;
            kinds = vec![PageKind::Slide; slides.len()];
            let total = slides.len();
            (slides, total, None, cc_office::office_date(bytes), None)
        }
        _ => {
            let text = std::str::from_utf8(bytes).map_err(|_| FileProblem::NotText)?;
            (
                vec![text.strip_prefix('\u{feff}').unwrap_or(text).to_string()],
                1,
                None,
                None,
                None,
            )
        }
    };
    let pages: Vec<String> = if total_pages > caps.max_pages {
        in_part = Some(FileProblem::TooManyPages {
            pages: total_pages,
            cap: caps.max_pages,
        });
        pages.into_iter().take(caps.max_pages).collect()
    } else {
        pages
    };
    // Pages join with a blank line; each page's span is recorded in characters.
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut at = 0;
    for (i, page) in pages.iter().enumerate() {
        let page = page.replace("\r\n", "\n");
        if i > 0 {
            text.push_str("\n\n");
            at += 2;
        }
        let n = page.chars().count();
        spans.push(PageSpan {
            number: u32::try_from(i + 1).unwrap_or(u32::MAX),
            start: at,
            end: at + n,
            kind: kinds.get(i).cloned().unwrap_or(PageKind::Page),
        });
        text.push_str(&page);
        at += n;
    }
    if at > caps.max_chars {
        text = text.chars().take(caps.max_chars).collect();
        spans.retain(|p| p.start < caps.max_chars);
        if let Some(last) = spans.last_mut() {
            last.end = last.end.min(caps.max_chars);
        }
        in_part = Some(FileProblem::TooLong {
            chars: at,
            cap: caps.max_chars,
        });
    }
    let date = date_hint.or_else(|| date_line(&text)).or(properties);
    Ok(ParseOut {
        text,
        pages: spans,
        date,
        in_part,
    })
}

/// A deck's slides as text, in its order, as cc-office reads them. An encrypted deck is an OLE file,
/// not a zip, so it is named locked.
fn deck(bytes: &[u8]) -> Result<Vec<String>, FileProblem> {
    const OLE: [u8; 4] = [0xD0, 0xCF, 0x11, 0xE0];
    if bytes.starts_with(&OLE) {
        return Err(FileProblem::Locked {
            kind: "pptx".into(),
        });
    }
    let slides = cc_office::deck_text(bytes).map_err(|e| FileProblem::Damaged {
        kind: "pptx".into(),
        why: match e {
            cc_office::OfficeError::NotAPowerPointFile => {
                "it is not a deck the app can read".to_string()
            }
            other => other.entry().message.trim_end_matches('.').to_string(),
        },
    })?;
    if slides.is_empty() {
        return Err(FileProblem::Damaged {
            kind: "pptx".into(),
            why: "it has no slides".into(),
        });
    }
    Ok(slides.into_iter().map(|s| s.text).collect())
}

/// A Word file's text, as cc-office reads it: the same text its tracked changes and comments are
/// placed in, so offsets agree across the two crates.
fn docx(bytes: &[u8]) -> Result<String, FileProblem> {
    cc_office::docx_text(bytes).map_err(|e| FileProblem::Damaged {
        kind: "docx".into(),
        why: e.entry().message.trim_end_matches('.').to_string(),
    })
}

/// An email's headers people read (From, To, Date, Subject), then its plain-text body.
fn eml(bytes: &[u8]) -> Result<(String, Option<String>), FileProblem> {
    let msg = mail_parser::MessageParser::default()
        .parse(bytes)
        .ok_or_else(|| FileProblem::Damaged {
            kind: "eml".into(),
            why: "it is not an email message".into(),
        })?;
    let people = |list: Option<mail_parser::AddressList<'_>>| {
        list.map(|l| {
            l.mailboxes()
                .map(|m| match (m.name(), m.address()) {
                    (Some(n), Some(a)) => format!("{n} <{a}>"),
                    (None, Some(a)) => a.to_string(),
                    (Some(n), None) => n.to_string(),
                    (None, None) => String::new(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
    };
    let mut text = String::new();
    if let Some(f) = people(msg.from()) {
        text.push_str(&format!("From: {f}\n"));
    }
    if let Some(t) = people(msg.to()) {
        text.push_str(&format!("To: {t}\n"));
    }
    let date = msg.date();
    if let Some(d) = &date {
        text.push_str(&format!("Date: {}\n", d.to_rfc822()));
    }
    if let Some(s) = msg.subject() {
        text.push_str(&format!("Subject: {s}\n"));
    }
    text.push('\n');
    if let Some(body) = msg.body_text(0) {
        text.push_str(body.trim_end());
    }
    let iso = date.map(|d| format!("{:04}-{:02}-{:02}", d.year, d.month, d.day));
    Ok((text, iso))
}

/// Each `label: value` field in a text's first `lines` lines, a line's fields split at `·`: the label
/// lower case without Markdown's marks, the value trimmed. A label in code marks or quotes is not a
/// field (`status: "published"` in a page about a site's code).
fn fields(text: &str, lines: usize) -> impl Iterator<Item = (String, String)> + '_ {
    text.lines().take(lines).flat_map(|line| {
        line.split('·')
            .filter_map(|f| {
                let (label, value) = f.split_once(':')?;
                if label.contains(['`', '"']) {
                    return None;
                }
                let label = label
                    .trim()
                    .trim_matches(['#', '*', '_', ' '])
                    .to_lowercase();
                (label.len() <= 30).then(|| (label, value.trim().to_string()))
            })
            .collect::<Vec<_>>()
    })
}

/// The document's own date from a `Date: …`, `Date of …: …` or `Last updated: …` field near its top.
pub(crate) fn date_line(text: &str) -> Option<String> {
    fields(text, 40).find_map(|(label, value)| {
        label
            .split_whitespace()
            .any(|w| matches!(w, "date" | "updated" | "modified"))
            .then(|| parse_date(&value))
            .flatten()
    })
}

/// What the document says it is, from a `Status: …` field in its first lines: "draft for leadership
/// decision", without Markdown's marks; none when the value is longer than a status (S125).
pub(crate) fn status_line(text: &str) -> Option<String> {
    fields(text, 12).find_map(|(label, value)| {
        let value = value
            .trim_matches(['*', '_', '`', ' ', '.'])
            .replace(['*', '`'], "");
        (label == "status" && !value.is_empty() && value.chars().count() <= 60).then_some(value)
    })
}

/// `24 February 2026`, `Tuesday 24 February 2026`, `Feb 24, 2026` or `2026-02-24` as `2026-02-24`.
pub fn parse_date(s: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let s = s.trim();
    if s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        let (y, m, d) = (&s[..4], &s[5..7], &s[8..10]);
        if [y, m, d]
            .iter()
            .all(|p| p.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(format!("{y}-{m}-{d}"));
        }
    }
    let (mut day, mut month, mut year) = (None, None, None);
    for w in s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let lower = w.to_lowercase();
        if let Ok(n) = w.parse::<u32>() {
            if (1900..=2200).contains(&n) && year.is_none() {
                year = Some(n);
            } else if (1..=31).contains(&n) && day.is_none() {
                day = Some(n);
            }
        } else if month.is_none() && lower.len() >= 3 {
            month = MONTHS
                .iter()
                .position(|m| lower.starts_with(m))
                .map(|i| i + 1);
        }
    }
    match (year, month, day) {
        (Some(y), Some(m), Some(d)) => Some(format!("{y:04}-{m:02}-{d:02}")),
        _ => None,
    }
}
