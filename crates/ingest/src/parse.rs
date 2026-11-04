//! The parsers, in process tonight (the sandboxed parser worker is deferred): text and Markdown with the
//! standard library, Word with `zip` and `quick-xml`, email with `mail-parser`. PDF waits on a
//! supply-chain decision (its pure-Rust parser needs an unmaintained font crate): it is listed as not
//! read yet, never dropped.
//! Each returns the parsed text with its page spans, and the document's own date when it states one.

use crate::{Caps, FileProblem, PageSpan};
use quick_xml::events::Event;
use std::io::Read;
use std::sync::mpsc;
use std::time::Duration;

/// What a parser made of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParseOut {
    pub text: String,
    pub pages: Vec<PageSpan>,
    /// The document's own date, `YYYY-MM-DD`, from an email's `Date:` header or a `Date…:` line.
    pub date: Option<String>,
    /// Why only part was read, when a cap cut it short.
    pub in_part: Option<FileProblem>,
}

/// The formats read tonight, by extension.
pub(crate) fn reads(kind: &str) -> bool {
    matches!(
        kind,
        "txt" | "text" | "md" | "markdown" | "log" | "docx" | "eml"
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
    let (pages, date_hint) = match kind {
        "docx" => (vec![docx(bytes)?], None),
        "eml" => {
            let (text, date) = eml(bytes)?;
            (vec![text], date)
        }
        _ => {
            let text = std::str::from_utf8(bytes).map_err(|_| FileProblem::NotText)?;
            (
                vec![text.strip_prefix('\u{feff}').unwrap_or(text).to_string()],
                None,
            )
        }
    };
    let mut in_part = None;
    let total_pages = pages.len();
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
    let date = date_hint.or_else(|| date_line(&text));
    Ok(ParseOut {
        text,
        pages: spans,
        date,
        in_part,
    })
}

/// A Word file's text: each paragraph on its own line, table cells separated by tabs.
fn docx(bytes: &[u8]) -> Result<String, FileProblem> {
    let damaged = |why: String| FileProblem::Damaged {
        kind: "docx".into(),
        why,
    };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| damaged(format!("it is not a Word package ({e})")))?;
    let mut xml = String::new();
    zip.by_name("word/document.xml")
        .map_err(|_| damaged("it has no document part".into()))?
        .read_to_string(&mut xml)
        .map_err(|e| damaged(format!("its document part could not be read ({e})")))?;
    let mut reader = quick_xml::Reader::from_str(&xml);
    let mut out = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => match e.local_name().as_ref() {
                "t" => in_text = true,
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                _ => {}
            },
            Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                _ => {}
            },
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "t" => in_text = false,
                "p" => out.push('\n'),
                "tc" => {
                    if out.ends_with('\n') {
                        out.pop();
                    }
                    out.push('\t');
                }
                "tr" => {
                    if out.ends_with('\t') {
                        out.pop();
                    }
                    out.push('\n');
                }
                _ => {}
            },
            Ok(Event::Text(t)) if in_text => out.push_str(&t),
            Ok(Event::GeneralRef(r)) if in_text => match r.resolve_char_ref() {
                Ok(Some(c)) => out.push(c),
                _ => out.push_str(match &*r {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" => "'",
                    _ => "",
                }),
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(damaged(format!("its XML is broken ({e})"))),
            _ => {}
        }
    }
    Ok(out.trim_end().to_string())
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

/// The document's own date from a `Date: …` or `Date of …: …` line near its top.
pub(crate) fn date_line(text: &str) -> Option<String> {
    text.lines().take(40).find_map(|line| {
        let (label, value) = line.split_once(':')?;
        let label = label
            .trim()
            .trim_start_matches(['#', '*', ' '])
            .to_lowercase();
        if label.len() > 30 || !label.split_whitespace().any(|w| w == "date") {
            return None;
        }
        parse_date(value)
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
