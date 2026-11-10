//! The parsers: text and Markdown with the standard library, Word with `cc_office::docx_text`, email with `mail-parser`, PDF with `oxidize-pdf`
//! (the `pdf` module), a span a page; a WebVTT transcript one page, each cue's time kept (the `vtt` module).
//! Each returns the parsed text with its page spans, and the document's own date when it states one. The app
//! runs them in the parser worker (worker.rs), a process of its own in the sandbox; tests and tools that map
//! a folder of their own run them in process, on a thread under the time cap.

use crate::{Caps, FileProblem, PageKind, PageSpan};
use cc_catalogue::Catalogued;
use serde::{Deserialize, Serialize};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// What a parser made of one file: what the parser worker answers, as JSON (S042).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseOut {
    pub text: String,
    pub pages: Vec<PageSpan>,
    /// The document's own date, `YYYY-MM-DD`: an email's `Date:` header, else a date field in its
    /// text, else an Office file's properties.
    pub date: Option<String>,
    /// Why only part was read, when a cap cut it short.
    pub in_part: Option<FileProblem>,
    /// Something about how it was read that its source page says, in plain words (S152).
    pub note: Option<String>,
}

/// Each format's reader's version (S149): a document read by an older one is read again on the next map,
/// though its bytes are unchanged. A reading stored before versions were kept counts as version 1. Raise a
/// format's number when its reader reads more of a file than before.
pub fn reader_version(kind: &str) -> i64 {
    match kind {
        // Word with its tracked changes and comments as evidence (S085), a table inside a cell read as a table
        // (S152), its structure (S146), and its tracked formatting changes as evidence, each paragraph in the
        // style it has now (S087).
        "docx" => 5,
        // PDF by oxidize-pdf (S143), its pages with no text layer read by OCR (S043).
        "pdf" => 3,
        // Excel with its cells cited (S144).
        "xlsx" | "xlsm" => 2,
        _ => 1,
    }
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
            | "html"
            | "htm"
            | "vtt"
    )
}

/// A web page's text, as a saved web address is read (S169): scripts, styles and comments dropped, each
/// block-level tag a line break, every other tag dropped, and the common entities written out. No page is
/// run or fetched from: it is only read.
pub(crate) fn html_text(html: &str) -> String {
    let lower = html.to_lowercase();
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rest = &lower[i..];
            let skip_to = |close: &str| rest.find(close).map(|n| i + n + close.len());
            let end = if rest.starts_with("<!--") {
                skip_to("-->")
            } else if rest.starts_with("<script") {
                skip_to("</script>")
            } else if rest.starts_with("<style") {
                skip_to("</style>")
            } else {
                rest.find('>').map(|n| i + n + 1)
            };
            let Some(end) = end else { break };
            let tag = rest[1..].trim_start_matches('/');
            const BLOCKS: [&str; 18] = [
                "p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "section",
                "article", "header", "footer", "table", "ul", "ol",
            ];
            if BLOCKS.iter().any(|b| {
                tag.starts_with(b) && tag[b.len()..].starts_with(['>', ' ', '/', '\n', '\t'])
            }) {
                out.push('\n');
            }
            i = end;
        } else {
            let next = html[i..].find('<').map_or(html.len(), |n| i + n);
            out.push_str(&html[i..next]);
            i = next;
        }
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&rsquo;", "\u{2019}")
        .replace("&lsquo;", "\u{2018}")
        .replace("&ndash;", "\u{2013}")
        .replace("&mdash;", "\u{2014}")
        .replace("&amp;", "&");
    let lines: Vec<String> = decoded
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n")
}

/// Parses on a thread under the time cap, in process. A parser that panics or overruns is reported, never
/// fatal. An overrunning thread cannot be stopped in process, so it is abandoned; the parser worker's is
/// ended with its process.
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
        Ok(Err(_)) => Err(stopped_on(kind)),
        Err(_) => Err(FileProblem::TooSlow {
            seconds: caps.parse_seconds,
        }),
    }
}

/// What a reader that panicked on a file of `kind` is said to have done, in process or in the worker.
pub(crate) fn stopped_on(kind: &str) -> FileProblem {
    FileProblem::Damaged {
        kind: kind.to_string(),
        why: "the reader stopped on something in the file it could not handle".into(),
    }
}

/// Reads `bytes` as a file of `kind` under the page and character caps.
pub(crate) fn parse(kind: &str, bytes: &[u8], caps: &Caps) -> Result<ParseOut, FileProblem> {
    // An email's header is its date; an Office file's or a PDF's properties are only when its text
    // states none. A PDF or a workbook reads only the pages under the cap, and counts them all; a
    // workbook's pages are its sheets, by name, and a deck's its slides.
    let mut kinds: Vec<PageKind> = Vec::new();
    let mut note = None;
    let (pages, total_pages, date_hint, properties, mut in_part) = match kind {
        "docx" => {
            let (text, deep_tables) = docx(bytes)?;
            note = deep_tables_note(deep_tables);
            (vec![text], 1, None, cc_office::office_date(bytes), None)
        }
        "eml" => {
            let (text, date) = eml(bytes)?;
            (vec![text], 1, date, None, None)
        }
        "pdf" => {
            let ocr = match caps.ocr_seconds {
                None => crate::pdf::Ocr::Off,
                Some(seconds) => crate::pdf::Ocr::On {
                    until: Instant::now().checked_add(Duration::from_secs(seconds)),
                },
            };
            let pdf = crate::pdf::read(bytes, caps.max_pages, ocr)?;
            kinds = (1..=pdf.pages.len())
                .map(|n| {
                    let by_ocr = u32::try_from(n).is_ok_and(|n| pdf.by_ocr.contains(&n));
                    if by_ocr {
                        PageKind::Scan
                    } else {
                        PageKind::Page
                    }
                })
                .collect();
            note = by_ocr_note(&pdf.by_ocr);
            let unread = (!pdf.unread.is_empty()).then(|| FileProblem::PagesNeedOcr {
                why: crate::ocr::Unread::shared(pdf.unread.iter().map(|(_, why)| why)),
                pages: pdf.unread.iter().map(|(n, _)| *n).collect(),
                cut: None,
            });
            (pdf.pages, pdf.total, None, pdf.date, unread)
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
        "html" | "htm" => {
            let text = String::from_utf8_lossy(bytes);
            (vec![html_text(&text)], 1, None, None, None)
        }
        "vtt" => {
            let text = std::str::from_utf8(bytes).map_err(|_| FileProblem::NotText)?;
            let transcript = crate::vtt::read(text)?;
            kinds = vec![PageKind::Transcript(transcript.cues)];
            (vec![transcript.text], 1, None, None, None)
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
    // A cap that cuts the reading short is said beside the pages OCR did not read, never instead of them
    // (S043): they are still read by OCR, listed, and read again when asked.
    let pages: Vec<String> = if total_pages > caps.max_pages {
        in_part = Some(FileProblem::cut_short(
            in_part,
            FileProblem::TooManyPages {
                pages: total_pages,
                cap: caps.max_pages,
            },
        ));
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
        in_part = Some(FileProblem::cut_short(
            in_part,
            FileProblem::TooLong {
                chars: at,
                cap: caps.max_chars,
            },
        ));
    }
    let date = date_hint.or_else(|| date_line(&text)).or(properties);
    Ok(ParseOut {
        text,
        pages: spans,
        date,
        in_part,
        note,
    })
}

/// What a PDF's source page says of the pages OCR read: "Page 2 was read by OCR." (S043)
fn by_ocr_note(pages: &[u32]) -> Option<String> {
    let named = crate::pages_named(pages);
    match pages {
        [] => None,
        [_] => Some(format!("P{} was read by OCR.", &named[1..])),
        _ => Some(format!("P{} were read by OCR.", &named[1..])),
    }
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
/// placed in, so offsets agree across the two crates; and how many of its tables are nested more than two
/// deep, and so read flattened into their cells.
fn docx(bytes: &[u8]) -> Result<(String, u32), FileProblem> {
    cc_office::read_markup(bytes)
        .map(|m| (with_markup(&m), m.deep_tables))
        .map_err(|e| FileProblem::Damaged {
            kind: "docx".into(),
            why: e.entry().message.trim_end_matches('.').to_string(),
        })
}

/// A Word file's text, then its tracked changes and comments, each a line naming who made it and when, so
/// each can be found and cited as evidence like any passage (S085). The body's own offsets are unchanged.
fn with_markup(m: &cc_office::Markup) -> String {
    if m.items.is_empty() {
        return m.text.clone();
    }
    let chars: Vec<char> = m.text.chars().collect();
    let who = |i: &cc_office::MarkupItem| {
        let author = i.author.as_deref().unwrap_or("someone unnamed");
        match i.date.as_deref().map(|d| d.get(..10).unwrap_or(d)) {
            Some(d) => format!("{author}, {d}"),
            None => author.to_string(),
        }
    };
    let quoted = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = format!("{}\n\n## Tracked changes and comments\n", m.text);
    for i in &m.items {
        let line = match i.kind {
            cc_office::MarkupKind::Insertion => {
                format!("- Inserted by {}: \"{}\"", who(i), quoted(&i.text))
            }
            cc_office::MarkupKind::Deletion => {
                format!("- Deleted by {}: \"{}\"", who(i), quoted(&i.text))
            }
            cc_office::MarkupKind::Formatting => {
                format!(
                    "- Formatting changed by {}: \"{}\"",
                    who(i),
                    quoted(&i.text)
                )
            }
            cc_office::MarkupKind::Comment => {
                let on: String = chars
                    .get(i.start as usize..(i.end as usize).min(chars.len()))
                    .map(|c| c.iter().collect())
                    .unwrap_or_default();
                format!(
                    "- Comment by {} on \"{}\": \"{}\"",
                    who(i),
                    quoted(&on),
                    quoted(&i.text)
                )
            }
        };
        out.push_str(&line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

/// What a source page says of the tables nested more than two deep (S152).
fn deep_tables_note(n: u32) -> Option<String> {
    match n {
        0 => None,
        1 => Some("1 table nested more than two deep is read flattened into its cell".into()),
        n => Some(format!(
            "{n} tables nested more than two deep are read flattened into their cells"
        )),
    }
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

#[cfg(test)]
mod html_tests {
    use super::html_text;

    #[test]
    fn a_web_page_is_read_as_its_text_never_its_scripts_or_styles() {
        let page = "<html><head><title>Notice</title><style>p{color:red}</style><script>alert(1)</script></head>\
            <body><!-- hidden --><h1>Lanterns &amp; lamps</h1><p>Delivered by&nbsp;May.</p><ul><li>One</li><li>Two</li></ul></body></html>";
        assert_eq!(
            html_text(page),
            "Notice\nLanterns & lamps\nDelivered by May.\nOne\nTwo"
        );
    }
}
