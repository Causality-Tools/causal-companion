//! PDFs (S143), read with `oxidize-pdf`: each page's text in its content order, a page a page. It was
//! chosen on measures over real folders' PDFs (quotes read by hand found on their page; the
//! choice and its numbers are on the wiki's Ingest page). A PDF locked with a password is "couldn't
//! open". A page with no text the app can read is a scan's: OCR reads the words in its pictures (S043,
//! ocr.rs), and a page it reads none on is named with why, never dropped.

use crate::FileProblem;
use crate::ocr::{self, Unread};
use oxidize_pdf::graphics::ImageFormat;
use oxidize_pdf::operations::{ExtractImagesOptions, ImageExtractionLimits, ImageExtractor};
use oxidize_pdf::parser::{ParseError, PdfDocument, PdfReader};
use std::io::Cursor;
use std::time::Instant;

/// How a PDF's pages with no text layer are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ocr {
    /// Not at all: the parser worker's reading, whose sandbox gives the engine nothing. The OCR worker
    /// reads the file again.
    Off,
    /// By this system's engine, until `until` when the reading has a time to end by.
    On { until: Option<Instant> },
}

/// The pictures OCR is given from one page: at most this many, each no larger than this encoded and
/// decoded, so a file cannot make the reader hold more than it says.
const PICTURES_A_PAGE: usize = 16;
const PICTURE_BYTES: usize = 64 * 1024 * 1024;
const PICTURE_PIXELS: u64 = 120_000_000;
/// A picture narrower or shorter than this holds no line of words: a rule, a logo's dot.
const PICTURE_SIDE: u32 = 24;

/// What was read from one PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PdfRead {
    /// Each page's text, up to the page cap.
    pub pages: Vec<String>,
    /// How many pages the file has.
    pub total: usize,
    /// Pages with no text the app can read, numbered from 1, each with why OCR read none on it.
    pub unread: Vec<(u32, Unread)>,
    /// Pages whose text OCR read from their pictures, numbered from 1.
    pub by_ocr: Vec<u32>,
    /// The file's own date from its properties (modified, else created), `YYYY-MM-DD`.
    pub date: Option<String>,
}

/// Reads a PDF's pages, the first `max_pages` of them, a page with no text layer by `ocr`.
pub(crate) fn read(bytes: &[u8], max_pages: usize, ocr: Ocr) -> Result<PdfRead, FileProblem> {
    let locked = || FileProblem::Locked { kind: "pdf".into() };
    let mut reader = PdfReader::new(Cursor::new(bytes)).map_err(|e| problem(&e))?;
    // The reader tries the empty password itself, as a reader of a permissions-only PDF must.
    if reader.is_encrypted() && !reader.is_unlocked() {
        return Err(locked());
    }
    // The document's properties: modified, else created (the reader's own metadata leaves dates out).
    let date = reader.info().ok().flatten().and_then(|info| {
        ["ModDate", "CreationDate"].into_iter().find_map(|key| {
            let value = info.get(key)?.as_string()?;
            pdf_date(&String::from_utf8_lossy(value.as_bytes()))
        })
    });
    let doc = PdfDocument::new(reader);
    let total = doc.page_count().map_err(|e| problem(&e))? as usize;
    if total == 0 {
        return Err(FileProblem::Damaged {
            kind: "pdf".into(),
            why: "it has no pages".into(),
        });
    }
    let mut pages = Vec::new();
    let mut no_text = Vec::new();
    for i in 0..u32::try_from(total.min(max_pages)).unwrap_or(u32::MAX) {
        // A page whose text cannot be read is one OCR would read, as a scanned page is; a page that
        // paints nothing is blank, and needs nothing.
        let text = doc
            .extract_text_from_page(i)
            .map(|t| tidy(&t.text))
            .unwrap_or_default();
        if !has_text(&text) && paints(&doc, i) {
            no_text.push(i + 1);
        }
        pages.push(text);
    }
    let (mut unread, mut by_ocr) = (Vec::new(), Vec::new());
    let mut pictures = Pictures::new(bytes);
    for number in no_text {
        match read_by_ocr(&mut pictures, number, ocr) {
            Ok(text) => {
                pages[number as usize - 1] = text;
                by_ocr.push(number);
            }
            Err(why) => unread.push((number, why)),
        }
    }
    if !pages.iter().any(|p| has_text(p)) {
        // No page with words: where none paints anything either, there is no picture to read.
        let why = if unread.is_empty() {
            Unread::NoPicture
        } else {
            Unread::shared(unread.iter().map(|(_, why)| why))
        };
        return Err(FileProblem::NeedsOcr { pages: total, why });
    }
    Ok(PdfRead {
        pages,
        total,
        unread,
        by_ocr,
        date,
    })
}

/// The pictures of a PDF's pages, the file opened for them only when a page needs them.
struct Pictures<'a> {
    bytes: &'a [u8],
    extractor: Option<ImageExtractor<Cursor<&'a [u8]>>>,
}

impl<'a> Pictures<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            extractor: None,
        }
    }

    /// The pictures page `number` (from 1) paints that the engine can open, a JPEG's or a PNG's bytes each,
    /// the largest first: a page's scan before a stamp on it. A page scanned in strips comes in no
    /// promised order.
    fn of(&mut self, number: u32) -> Vec<Vec<u8>> {
        if self.extractor.is_none() {
            let Ok(reader) = PdfReader::new(Cursor::new(self.bytes)) else {
                return Vec::new();
            };
            let options = ExtractImagesOptions {
                min_size: Some(PICTURE_SIDE),
                create_dir: false,
                ..ExtractImagesOptions::default()
            };
            self.extractor = Some(ImageExtractor::new(PdfDocument::new(reader), options));
        }
        let Some(extractor) = self.extractor.as_mut() else {
            return Vec::new();
        };
        let limits = ImageExtractionLimits {
            max_images: PICTURES_A_PAGE,
            max_encoded_bytes_per_image: PICTURE_BYTES,
            max_total_encoded_bytes: PICTURE_BYTES,
            max_decoded_pixels_per_image: PICTURE_PIXELS,
        };
        let mut found = extractor
            .extract_from_page_in_memory(number as usize - 1, limits)
            .unwrap_or_default();
        found.retain(|p| matches!(p.format, ImageFormat::Jpeg | ImageFormat::Png));
        found.sort_by(|a, b| {
            let area = |p: &oxidize_pdf::operations::ExtractedImageData| {
                u64::from(p.width) * u64::from(p.height)
            };
            area(b).cmp(&area(a)).then_with(|| a.data.cmp(&b.data))
        });
        found.into_iter().map(|p| p.data).collect()
    }
}

/// The words OCR reads in page `number`'s pictures, or why it reads none.
fn read_by_ocr(pictures: &mut Pictures<'_>, number: u32, ocr: Ocr) -> Result<String, Unread> {
    let until = match ocr {
        Ocr::Off => return Err(Unread::NotRun(String::new())),
        Ocr::On { until } => until,
    };
    if !ocr::has_engine() {
        return Err(Unread::NoEngine);
    }
    if until.is_some_and(|t| Instant::now() >= t) {
        return Err(Unread::NoTime);
    }
    let found = pictures.of(number);
    if found.is_empty() {
        return Err(Unread::NoPicture);
    }
    let mut texts = Vec::new();
    let mut why = Unread::NoWords;
    for picture in &found {
        match ocr::words_in(picture) {
            Ok(text) => texts.push(text),
            // The engine stopping on one picture is said only when no other gave words.
            Err(Unread::NoWords) => {}
            Err(other) => why = other,
        }
    }
    let text = tidy(&texts.join("\n"));
    if has_text(&text) { Ok(text) } else { Err(why) }
}

/// Whether a page paints anything but text: an image, a shape or a shading, which may be words OCR would
/// read. A page with no text that paints nothing is blank, or holds only a header the reader leaves out
/// (a browser's print of a page's address). A page whose content cannot be read is taken to paint.
fn paints<R: std::io::Read + std::io::Seek>(doc: &PdfDocument<R>, index: u32) -> bool {
    use oxidize_pdf::parser::{ContentOperation as Op, ContentParser};
    let Ok(page) = doc.get_page(index) else {
        return true;
    };
    let Ok(streams) = doc.get_page_content_streams(&page) else {
        return true;
    };
    streams.iter().any(|s| {
        ContentParser::parse(s).map_or(true, |ops| {
            ops.iter().any(|op| {
                matches!(
                    op,
                    Op::Stroke
                        | Op::CloseStroke
                        | Op::Fill
                        | Op::FillEvenOdd
                        | Op::FillStroke
                        | Op::FillStrokeEvenOdd
                        | Op::CloseFillStroke
                        | Op::CloseFillStrokeEvenOdd
                        | Op::ShadingFill(_)
                        | Op::BeginInlineImage
                        | Op::InlineImage { .. }
                        | Op::PaintXObject(_)
                )
            })
        })
    })
}

/// The reader's error in the person's words.
fn problem(e: &ParseError) -> FileProblem {
    let why = match e {
        ParseError::EncryptionNotSupported | ParseError::WrongPassword | ParseError::PdfLocked => {
            return FileProblem::Locked { kind: "pdf".into() };
        }
        ParseError::EmptyFile => "it is empty",
        ParseError::InvalidHeader => "it does not start as a PDF does",
        _ => "it is damaged, or written in a way the app cannot read",
    };
    FileProblem::Damaged {
        kind: "pdf".into(),
        why: why.into(),
    }
}

/// Whether a page's text has words in it: a letter or a digit, and not mostly characters the reader could
/// not map (a font with no Unicode table reads as replacement marks).
fn has_text(text: &str) -> bool {
    let (words, unmapped) = text.chars().fold((0, 0), |(w, u), c| match c {
        '\u{FFFD}' => (w, u + 1),
        c if c.is_alphanumeric() => (w + 1, u),
        _ => (w, u),
    });
    words > 0 && unmapped * 2 < words + unmapped
}

/// A page's text with each line's trailing spaces gone, blank lines empty, and letter-spaced lines joined.
fn tidy(page: &str) -> String {
    let lines: Vec<String> = page
        .replace("\r\n", "\n")
        .lines()
        .map(|l| join_spaced_letters(l).unwrap_or_else(|| l.trim_end().to_string()))
        .collect();
    lines.join("\n").trim_matches('\n').to_string()
}

/// A line set with wide letter spacing comes out a letter at a time, its words two spaces apart
/// (`W H E R E  T H E  P A I N`): its letters are joined into words (`WHERE THE PAIN`). Only a whole line
/// of single letters is joined, words two or more spaces apart, or one word of four capitals or more, so
/// `a b c` and a row of digits stay as they are.
fn join_spaced_letters(line: &str) -> Option<String> {
    let words: Vec<&str> = line
        .trim()
        .split("  ")
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .collect();
    let mut joined = Vec::new();
    for w in &words {
        let letters: Vec<&str> = w.split(' ').collect();
        let single = |l: &&str| {
            let mut cs = l.chars();
            matches!((cs.next(), cs.next()), (Some(c), None) if c.is_alphabetic() || "&'-".contains(c))
        };
        if letters.len() < 2 || !letters.iter().all(single) {
            return None;
        }
        joined.push(letters.concat());
    }
    let one_long_capital_word =
        || joined.len() == 1 && joined[0].chars().filter(|c| c.is_uppercase()).count() >= 4;
    (joined.len() >= 2 || one_long_capital_word()).then(|| joined.join(" "))
}

/// A PDF date (`D:20260527103000+01'00'`) as `2026-05-27`.
fn pdf_date(s: &str) -> Option<String> {
    let d = s.trim().strip_prefix("D:").unwrap_or(s.trim());
    let digits = d
        .get(..8)
        .filter(|p| p.bytes().all(|b| b.is_ascii_digit()))?;
    let (y, m, day) = (&digits[..4], &digits[4..6], &digits[6..8]);
    let ok = |v: &str, hi: u32| v.parse::<u32>().is_ok_and(|n| (1..=hi).contains(&n));
    (ok(m, 12) && ok(day, 31)).then(|| format!("{y}-{m}-{day}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// OCR with no time to end by, as a test reads.
    const ON: Ocr = Ocr::On { until: None };

    fn sample(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/pdf")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    #[test]
    fn each_page_is_read_in_its_order() {
        let read = read(&sample("terms.pdf"), 200, ON).expect("read");
        assert_eq!(read.total, 3);
        assert_eq!(
            read.pages,
            [
                "Planning notes\n1.1 The new tool is due by 30 July 2021.",
                "2. Budget\n2.1 The budget is 40,000 pounds, travel included.",
                "3. Timeline\n3.1 The review closes on 12 March 2026."
            ]
        );
        assert!(read.unread.is_empty() && read.by_ocr.is_empty());
        assert!(
            read.date.as_ref().is_some_and(|d| d.len() == 10),
            "{:?}",
            read.date
        );
    }

    #[test]
    fn the_page_cap_reads_the_first_pages_and_counts_them_all() {
        let read = read(&sample("terms.pdf"), 2, ON).expect("read");
        assert_eq!((read.pages.len(), read.total), (2, 3));
    }

    #[test]
    fn a_pdf_locked_with_a_password_is_named_locked() {
        let problem = read(&sample("locked.pdf"), 200, ON).expect_err("locked");
        assert_eq!(problem, FileProblem::Locked { kind: "pdf".into() });
        use cc_catalogue::Catalogued;
        assert_eq!(
            problem.entry().message,
            "Couldn't open this .pdf file: it is locked with a password."
        );
    }

    /// A scan whose pages paint shapes and no picture: there is nothing OCR can be given, with or
    /// without an engine, and it is named with why.
    #[test]
    fn a_scan_with_no_picture_on_its_pages_is_not_read_and_says_why() {
        let problem = read(&sample("scan.pdf"), 200, ON).expect_err("a scan");
        let why = if cfg!(target_os = "macos") {
            Unread::NoPicture
        } else {
            Unread::NoEngine
        };
        assert_eq!(problem, FileProblem::NeedsOcr { pages: 2, why });
        use cc_catalogue::Catalogued;
        #[cfg(target_os = "macos")]
        assert_eq!(
            (problem.entry().message, problem.entry().next_step),
            (
                "Couldn't read this file: none of its 2 pages has text the app can read, and they hold no picture OCR can read (it may be a scan).".to_string(),
                "It is kept on the list. Try again reads it once more.".to_string()
            )
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            (problem.entry().message, problem.entry().next_step),
            (
                "Couldn't read this file: none of its 2 pages has text the app can read, and the app does not read scans on this system yet (it may be a scan).".to_string(),
                "It is kept on the list, and will be read once the app reads scans on this system.".to_string()
            )
        );
    }

    #[test]
    fn a_page_with_no_text_layer_is_named_and_the_rest_read() {
        let read = read(&sample("part-scan.pdf"), 200, ON).expect("read");
        assert_eq!(
            read.pages[0],
            "Signed statement\nThe undersigned agrees to the terms."
        );
        // Page 2 paints a scan's block; page 3 paints nothing, so it is blank, not one for OCR.
        assert_eq!(
            (read.total, read.unread.iter().map(|(n, _)| *n).collect()),
            (3, vec![2])
        );
    }

    /// S043: a scanned PDF, each page a picture of words and no text layer (one stored as plain samples, one
    /// as a JPEG, as scanners write them), yields its words on macOS, each page marked as read by OCR.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_scans_pages_are_read_by_ocr_from_their_pictures() {
        let read = read(&sample("scanned.pdf"), 200, ON).expect("read by OCR");
        assert_eq!((read.total, read.by_ocr.as_slice()), (2, &[1, 2][..]));
        assert!(read.unread.is_empty(), "{:?}", read.unread);
        assert!(
            read.pages[0].contains("The roof was inspected on 4 June 2024."),
            "{:?}",
            read.pages[0]
        );
        assert_eq!(
            read.pages[1],
            "Findings\nTwo slates were replaced and the gutter was cleared."
        );
    }

    /// S043: a page whose picture holds no words stays unread, with why, and the pages beside it are read:
    /// one by its text layer, one by OCR.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_picture_with_no_words_stays_unread_and_the_rest_is_read() {
        let read = read(&sample("part-read.pdf"), 200, ON).expect("read in part");
        assert_eq!(
            read.pages,
            [
                "Cover note\nThe survey follows on the next page.",
                "Survey\nThe north wall is sound and needs no repair.",
                ""
            ]
        );
        assert_eq!(read.by_ocr, [2]);
        assert_eq!(read.unread, [(3, Unread::NoWords)]);
    }

    /// With OCR off, as in the parser worker, and once its time is up, no picture is read: each page says
    /// which, so the OCR worker reads the file again and a page not reached is named.
    #[test]
    fn pages_are_left_for_the_ocr_worker_or_named_when_time_is_up() {
        let off = read(&sample("scanned.pdf"), 200, Ocr::Off).expect_err("not read");
        assert_eq!(
            off,
            FileProblem::NeedsOcr {
                pages: 2,
                why: Unread::NotRun(String::new())
            }
        );
        let part = read(&sample("part-read.pdf"), 200, Ocr::Off).expect("read in part");
        assert_eq!(
            part.unread,
            [
                (2, Unread::NotRun(String::new())),
                (3, Unread::NotRun(String::new()))
            ]
        );
        #[cfg(target_os = "macos")]
        {
            let late = Ocr::On {
                until: Some(Instant::now()),
            };
            assert_eq!(
                read(&sample("scanned.pdf"), 200, late),
                Err(FileProblem::NeedsOcr {
                    pages: 2,
                    why: Unread::NoTime
                })
            );
        }
    }

    #[test]
    fn what_is_not_a_pdf_is_damaged_in_plain_words() {
        for (bytes, why) in [
            (&b""[..], "it is empty"),
            (
                b"%PDF-1.7 not really",
                "it is damaged, or written in a way the app cannot read",
            ),
            (b"PK zip", "it does not start as a PDF does"),
        ] {
            assert_eq!(
                read(bytes, 200, ON),
                Err(FileProblem::Damaged {
                    kind: "pdf".into(),
                    why: why.into()
                }),
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn letter_spaced_lines_are_joined_into_words() {
        for (line, joined) in [
            ("W H E R E  T H E  P A I N", Some("WHERE THE PAIN")),
            ("B Y  D E P A R T M E N T ", Some("BY DEPARTMENT")),
            ("S U M M A R Y", Some("SUMMARY")),
            ("a b c", None),
            ("1 2 3 4", None),
            ("Bubble size = how much it hurts", None),
            ("Hello  world", None),
            ("A B", None),
        ] {
            assert_eq!(join_spaced_letters(line).as_deref(), joined, "{line:?}");
        }
    }

    #[test]
    fn a_page_of_unmapped_glyphs_has_no_text() {
        assert!(has_text("Terms of reference"));
        assert!(!has_text("  \n \n"));
        assert!(!has_text("\u{FFFD}\u{FFFD}\u{FFFD} a"));
        assert!(has_text("Fees \u{FFFD} 40,000"));
    }

    #[test]
    fn a_pdf_date_reads_as_a_day() {
        assert_eq!(
            pdf_date("D:20260527103000+01'00'").as_deref(),
            Some("2026-05-27")
        );
        assert_eq!(pdf_date("20210430").as_deref(), Some("2021-04-30"));
        assert_eq!(pdf_date("D:2026"), None);
        assert_eq!(pdf_date("D:20261399"), None);
    }
}
