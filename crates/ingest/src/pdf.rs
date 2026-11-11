//! PDFs (S143), read with `oxidize-pdf`: each page's text in its content order, a page a page. It was
//! chosen on measures over real folders' PDFs (quotes read by hand found on their page; the
//! choice and its numbers are on the wiki's Ingest page). A PDF locked with a password is "couldn't
//! open". A page with no text the app can read is a scan's: OCR reads the words in its pictures (S043,
//! ocr.rs), and a page it reads none on is named with why, never dropped.

use crate::FileProblem;
use crate::ocr::{self, Unread};
use oxidize_pdf::graphics::ImageFormat;
use oxidize_pdf::operations::{ExtractImagesOptions, ImageExtractionLimits, ImageExtractor};
use oxidize_pdf::parser::{
    ParseError, PdfDictionary, PdfDocument, PdfObject, PdfReader, PdfStream,
};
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
/// decoded, so a file cannot make the reader hold more than it says. A page that paints more is not
/// read from some of them: it is named as one whose pictures the app does not read yet.
const PICTURES_A_PAGE: usize = 16;
/// How many forms deep a page's pictures are followed: a form painted by a form painted by the page.
const FORM_DEPTH: usize = 4;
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
        match read_by_ocr(&doc, &mut pictures, number, ocr) {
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

/// A picture a page paints, as the engine is given it: a JPEG's or a PNG's bytes.
struct Picture {
    width: u32,
    height: u32,
    data: Vec<u8>,
    /// Its place in the order the page paints its pictures, where that is known.
    order: usize,
}

impl Picture {
    fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

/// What one page paints of pictures, found from the `Do` operators of its own content and of the forms
/// it paints: never from the list of pictures its resources hold, which pages may share.
#[derive(Default)]
struct Painted {
    /// The pictures kept as JPEGs, each its file's own bytes, in the order painted.
    jpegs: Vec<Picture>,
    /// The size of each picture kept as samples that the page's own content paints, which the PDF
    /// library turns into a PNG.
    samples: Vec<(u32, u32)>,
    /// The objects painted, each once however often it is painted.
    seen: std::collections::HashSet<(u32, u16)>,
    /// The area of the largest picture painted that OCR cannot be given, when there is one.
    missed: Option<u64>,
}

impl Painted {
    fn miss(&mut self, area: u64) {
        self.missed = Some(self.missed.map_or(area, |m| m.max(area)));
    }

    /// Follows what `content` paints, looking its names up in `resources`: the page's own content at
    /// `depth` 0, a form's one deeper, [`FORM_DEPTH`] forms deep at most.
    fn follow<R: std::io::Read + std::io::Seek>(
        &mut self,
        doc: &PdfDocument<R>,
        content: &[u8],
        resources: Option<&PdfDictionary>,
        depth: usize,
    ) {
        use oxidize_pdf::parser::{ContentOperation as Op, ContentParser};
        let Ok(ops) = ContentParser::parse(content) else {
            // What it paints cannot be told.
            return self.miss(u64::MAX);
        };
        let named = resources
            .and_then(|r| r.get("XObject"))
            .and_then(|x| doc.resolve(x).ok());
        let named = named.as_ref().and_then(PdfObject::as_dict);
        for op in ops {
            match op {
                Op::PaintXObject(name) => {
                    let Some(at) = named
                        .and_then(|x| x.get(&name))
                        .and_then(PdfObject::as_reference)
                    else {
                        continue;
                    };
                    if !self.seen.insert(at) {
                        continue;
                    }
                    let Ok(PdfObject::Stream(stream)) = doc.get_object(at.0, at.1) else {
                        continue;
                    };
                    match stream.dict.get("Subtype").and_then(PdfObject::as_name) {
                        Some(kind) if kind.0 == "Image" => self.picture(stream, depth == 0),
                        Some(kind) if kind.0 == "Form" && depth < FORM_DEPTH => {
                            let Ok(inner) = doc.decode_stream(&stream) else {
                                self.miss(u64::MAX);
                                continue;
                            };
                            // A form with no resources of its own draws on those of what paints it.
                            let own = stream
                                .dict
                                .get("Resources")
                                .and_then(|r| doc.resolve(r).ok());
                            let own = own.as_ref().and_then(PdfObject::as_dict).or(resources);
                            self.follow(doc, &inner, own, depth + 1);
                        }
                        Some(kind) if kind.0 == "Form" => self.miss(u64::MAX),
                        _ => {}
                    }
                }
                Op::InlineImage { params, .. } => {
                    let side = |key: &str| {
                        params
                            .get(key)
                            .and_then(oxidize_pdf::objects::Object::as_integer)
                            .and_then(|n| u32::try_from(n).ok())
                    };
                    let (Some(w), Some(h)) = (side("Width"), side("Height")) else {
                        continue;
                    };
                    if w < PICTURE_SIDE || h < PICTURE_SIDE {
                        continue;
                    }
                    // The library reads a picture written into the page's own content, not a form's.
                    if depth == 0 {
                        self.samples.push((w, h));
                    } else {
                        self.miss(u64::from(w) * u64::from(h));
                    }
                }
                _ => {}
            }
        }
    }

    /// One picture the content paints: a JPEG is taken as it is kept; one kept as samples is left for the
    /// library, which finds it only among the page's own (`of_page`).
    fn picture(&mut self, stream: PdfStream, of_page: bool) {
        let side = |key: &str| {
            stream
                .dict
                .get(key)
                .and_then(PdfObject::as_integer)
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
        };
        let (Some(width), Some(height)) = (side("Width"), side("Height")) else {
            return;
        };
        if width < PICTURE_SIDE || height < PICTURE_SIDE {
            return;
        }
        let area = u64::from(width) * u64::from(height);
        if area > PICTURE_PIXELS {
            return self.miss(area);
        }
        let filter = match stream.dict.get("Filter") {
            Some(PdfObject::Array(filters)) => filters.0.first().and_then(PdfObject::as_name),
            Some(other) => other.as_name(),
            None => None,
        };
        match filter.map(|f| f.0.as_str()) {
            Some("DCTDecode") if stream.data.len() <= PICTURE_BYTES => {
                let order = self.jpegs.len();
                self.jpegs.push(Picture {
                    width,
                    height,
                    data: stream.data,
                    order,
                });
            }
            Some("DCTDecode") => self.miss(area),
            _ if of_page => self.samples.push((width, height)),
            _ => self.miss(area),
        }
    }
}

/// The pictures of a PDF's pages. A JPEG is taken from the file as it is kept. A picture kept as samples
/// (plain, LZW or fax-coded) is turned into a PNG by the PDF library, which opens the file a second time
/// for it, and only when a page needs one.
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

    /// The pictures page `number` (from 1) paints, the largest first: a page's scan before a stamp on it;
    /// pictures of one size in the order painted, where that is known. Why none, when OCR can be given
    /// none: the page paints none ([`Unread::NoPicture`]), or what it paints is kept in a way the app
    /// does not open ([`Unread::Stored`]):
    ///
    /// - more than [`PICTURES_A_PAGE`] pictures on the page, as a page scanned in many strips has;
    /// - a picture over the size caps, or in a format neither the engine nor the library opens;
    /// - a picture kept as samples that is painted through a form, or on a page whose resources list
    ///   pictures it does not paint (pages that share one list): the library reads a page's pictures
    ///   from that list, so whose they are could not be told.
    ///
    /// A page is read from the pictures it can be given only when none it could not be given is as
    /// large as the largest of them: a stamp is never read as the page.
    fn of<R: std::io::Read + std::io::Seek>(
        &mut self,
        doc: &PdfDocument<R>,
        number: u32,
    ) -> Result<Vec<Vec<u8>>, Unread> {
        let index = number - 1;
        let page = doc.get_page(index).map_err(|_| Unread::Stored)?;
        let resources = doc.get_page_resources(&page).ok().flatten();
        let mut painted = Painted::default();
        match doc.get_page_content_streams(&page) {
            Ok(streams) => {
                use oxidize_pdf::parser::ContentParser;
                let content = ContentParser::combine_streams(&streams);
                painted.follow(doc, &content, resources, 0);
            }
            Err(_) => painted.miss(u64::MAX),
        }
        if painted.jpegs.len() + painted.samples.len() > PICTURES_A_PAGE {
            return Err(Unread::Stored);
        }
        let mut found = std::mem::take(&mut painted.jpegs);
        if !painted.samples.is_empty() {
            let pngs = if lists_only_what_it_paints(doc, resources, &painted.seen) {
                self.as_pngs(index)
            } else {
                Vec::new()
            };
            // Each picture expected and not given: by its size, the only thing known of both.
            let mut given: Vec<(u32, u32)> = pngs.iter().map(|p| (p.width, p.height)).collect();
            for (w, h) in std::mem::take(&mut painted.samples) {
                match given.iter().position(|g| *g == (w, h)) {
                    Some(at) => {
                        given.swap_remove(at);
                    }
                    None => painted.miss(u64::from(w) * u64::from(h)),
                }
            }
            found.extend(pngs);
        }
        let largest = found.iter().map(Picture::area).max();
        match (largest, painted.missed) {
            (None, None) => return Err(Unread::NoPicture),
            (None, Some(_)) => return Err(Unread::Stored),
            (Some(largest), Some(missed)) if missed >= largest => return Err(Unread::Stored),
            _ => {}
        }
        found.sort_by(|a, b| {
            (b.area().cmp(&a.area()))
                .then_with(|| a.order.cmp(&b.order))
                .then_with(|| a.data.cmp(&b.data))
        });
        Ok(found.into_iter().map(|p| p.data).collect())
    }

    /// The pictures of page `index` (from 0) kept as samples, each as a PNG, as the PDF library reads them
    /// from the page's resources and its content; none when it stops on any of them.
    fn as_pngs(&mut self, index: u32) -> Vec<Picture> {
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
        // The library gives the page's JPEGs again beside its PNGs: room for both.
        let limits = ImageExtractionLimits {
            max_images: 2 * PICTURES_A_PAGE,
            max_encoded_bytes_per_image: PICTURE_BYTES,
            max_total_encoded_bytes: 2 * PICTURE_BYTES,
            max_decoded_pixels_per_image: PICTURE_PIXELS,
        };
        extractor
            .extract_from_page_in_memory(index as usize, limits)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.format == ImageFormat::Png)
            .map(|p| Picture {
                width: p.width,
                height: p.height,
                data: p.data,
                order: usize::MAX,
            })
            .collect()
    }
}

/// Whether every picture the page's resources list is one it paints (`painted`): the PDF library reads a
/// page's pictures from that list, so only then are the pictures it gives the page's own. Pages that
/// share one list of pictures, as some scanners write them, each list every page's.
fn lists_only_what_it_paints<R: std::io::Read + std::io::Seek>(
    doc: &PdfDocument<R>,
    resources: Option<&PdfDictionary>,
    painted: &std::collections::HashSet<(u32, u16)>,
) -> bool {
    // The library reads the list only where it is written into the resources themselves.
    let Some(PdfObject::Dictionary(listed)) = resources.and_then(|r| r.get("XObject")) else {
        return true;
    };
    !listed
        .0
        .values()
        .filter_map(PdfObject::as_reference)
        .filter(|at| !painted.contains(at))
        .any(|at| {
            matches!(
                doc.get_object(at.0, at.1),
                Ok(PdfObject::Stream(s))
                    if s.dict.get("Subtype").and_then(PdfObject::as_name).is_some_and(|n| n.0 == "Image")
            )
        })
}

/// The words OCR reads in page `number`'s pictures, or why it reads none.
fn read_by_ocr<R: std::io::Read + std::io::Seek>(
    doc: &PdfDocument<R>,
    pictures: &mut Pictures<'_>,
    number: u32,
    ocr: Ocr,
) -> Result<String, Unread> {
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
    let found = pictures.of(doc, number)?;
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
        let why = if cfg!(all(feature = "ocr", target_os = "macos")) {
            Unread::NoPicture
        } else {
            Unread::NoEngine
        };
        assert_eq!(problem, FileProblem::NeedsOcr { pages: 2, why });
        use cc_catalogue::Catalogued;
        #[cfg(all(feature = "ocr", target_os = "macos"))]
        assert_eq!(
            (problem.entry().message, problem.entry().next_step),
            (
                "Couldn't read this file: none of its 2 pages has text the app can read, and they hold no picture OCR can read (it may be a scan).".to_string(),
                "It is kept on the list. Try again reads it once more.".to_string()
            )
        );
        #[cfg(not(all(feature = "ocr", target_os = "macos")))]
        assert_eq!(
            (problem.entry().message, problem.entry().next_step),
            (
                "Couldn't read this file: none of its 2 pages has text the app can read, and the app does not read scans yet (it may be a scan).".to_string(),
                "It is kept on the list, and will be read once the app reads scans.".to_string()
            )
        );
    }

    /// ADR 0098: without the `ocr` feature (the default, on macOS too), a scan's pictures of words are not
    /// read: every page says the app does not read scans yet.
    #[cfg(not(all(feature = "ocr", target_os = "macos")))]
    #[test]
    fn without_an_engine_a_scans_pictures_are_not_read() {
        assert_eq!(
            read(&sample("scanned.pdf"), 200, ON),
            Err(FileProblem::NeedsOcr {
                pages: 2,
                why: Unread::NoEngine
            })
        );
        let part = read(&sample("part-read.pdf"), 200, ON).expect("read in part");
        assert!(part.by_ocr.is_empty());
        assert_eq!(part.unread, [(2, Unread::NoEngine), (3, Unread::NoEngine)]);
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
    #[cfg(all(feature = "ocr", target_os = "macos"))]
    #[test]
    fn a_scans_pages_are_read_by_ocr_from_their_pictures() {
        let read = read(&sample("scanned.pdf"), 200, ON).expect("read by OCR");
        assert_eq!((read.total, read.by_ocr.as_slice()), (2, &[1, 2][..]));
        assert!(read.unread.is_empty(), "{:?}", read.unread);
        // The engine's reading is its own, and may differ by a letter from one system to the next: the
        // words that matter are looked for on their page, never a whole line.
        assert!(says(&read.pages[0], &["roof", "inspected", "June 2024"]));
        assert!(says(&read.pages[1], &["Findings", "slates", "gutter"]));
        assert!(!says(&read.pages[0], &["slates"]) && !says(&read.pages[1], &["roof"]));
    }

    /// S043: a page whose picture holds no words stays unread, with why, and the pages beside it are read:
    /// one by its text layer, one by OCR.
    #[cfg(all(feature = "ocr", target_os = "macos"))]
    #[test]
    fn a_picture_with_no_words_stays_unread_and_the_rest_is_read() {
        let read = read(&sample("part-read.pdf"), 200, ON).expect("read in part");
        assert_eq!(
            read.pages[0],
            "Cover note\nThe survey follows on the next page."
        );
        assert!(says(&read.pages[1], &["Survey", "north wall", "repair"]));
        assert_eq!(read.pages[2], "");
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
        #[cfg(all(feature = "ocr", target_os = "macos"))]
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

    /// Whether `text` holds each of `words`, whatever their case.
    #[cfg(all(feature = "ocr", target_os = "macos"))]
    fn says(text: &str, words: &[&str]) -> bool {
        let text = text.to_lowercase();
        words.iter().all(|w| text.contains(&w.to_lowercase()))
    }

    /// The first picture a sample's page lists, as the file keeps it: its filter and its bytes. Each is
    /// 1240 by 1754, grey, eight bits a sample.
    fn kept(name: &str, page: u32) -> (String, Vec<u8>) {
        let bytes = sample(name);
        let doc = PdfDocument::new(PdfReader::new(Cursor::new(&bytes[..])).expect("opens"));
        let page = doc.get_page(page - 1).expect("page");
        let listed = doc
            .get_page_resources(&page)
            .expect("resources")
            .and_then(|r| r.get("XObject"))
            .and_then(PdfObject::as_dict)
            .expect("pictures");
        let at = listed
            .0
            .values()
            .find_map(PdfObject::as_reference)
            .expect("a picture");
        let Ok(PdfObject::Stream(stream)) = doc.get_object(at.0, at.1) else {
            panic!("no picture at {at:?}");
        };
        let filter = stream
            .dict
            .get("Filter")
            .and_then(PdfObject::as_name)
            .expect("filter");
        (filter.0.clone(), stream.data)
    }

    /// A stream object: its dictionary's entries, then its bytes.
    fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
        let mut out = format!("<< {entries} /Length {} >>\nstream\n", data.len()).into_bytes();
        out.extend_from_slice(data);
        out.extend_from_slice(b"\nendstream");
        out
    }

    /// A picture object of `width` by `height`, kept by `filter`.
    fn picture(filter: &str, width: u32, height: u32, data: &[u8]) -> Vec<u8> {
        stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /{filter}"
            ),
            data,
        )
    }

    /// A PDF written by hand. `objects` are its objects 1 onwards; `resources` is the one resources
    /// dictionary all its pages share, kept in the page tree as some scanners keep it; each of `pages` is
    /// one page's content.
    fn by_hand(objects: &[Vec<u8>], resources: &str, pages: &[&str]) -> Vec<u8> {
        let first = objects.len() + 1;
        let (root, tree) = (first, first + 1);
        let page = |i: usize| tree + 1 + i;
        let content = |i: usize| tree + 1 + pages.len() + i;
        let mut all: Vec<Vec<u8>> = objects.to_vec();
        all.push(format!("<< /Type /Catalog /Pages {tree} 0 R >>").into_bytes());
        let kids: Vec<String> = (0..pages.len())
            .map(|i| format!("{} 0 R", page(i)))
            .collect();
        all.push(
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} /MediaBox [0 0 595 842] /Resources {resources} >>",
                kids.join(" "),
                pages.len()
            )
            .into_bytes(),
        );
        for i in 0..pages.len() {
            all.push(
                format!(
                    "<< /Type /Page /Parent {tree} 0 R /Contents {} 0 R >>",
                    content(i)
                )
                .into_bytes(),
            );
        }
        for text in pages {
            all.push(stream("", text.as_bytes()));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut starts = Vec::new();
        for (i, body) in all.iter().enumerate() {
            starts.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", all.len() + 1).as_bytes(),
        );
        for start in starts {
            out.extend_from_slice(format!("{start:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root {root} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                all.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    /// The pictures OCR would be given from page `number` of `bytes`.
    fn pictures_of(bytes: &[u8], number: u32) -> Result<Vec<Vec<u8>>, Unread> {
        let doc = PdfDocument::new(PdfReader::new(Cursor::new(bytes)).expect("opens"));
        Pictures::new(bytes).of(&doc, number)
    }

    /// Paints the picture or form named `name` over the page.
    fn paint(name: &str) -> String {
        format!("q 595 0 0 842 0 0 cm /{name} Do Q")
    }

    /// Pages that share one list of pictures, as some scanners write them: each page is given the picture
    /// it paints and no other page's, so no page is cited for another's words. Kept as samples, whose they
    /// are cannot be told, and the page is named as one the app does not read yet, never read wrongly.
    #[test]
    fn pages_that_share_their_pictures_are_each_given_only_what_they_paint() {
        let (_, findings) = kept("scanned.pdf", 2);
        let (_, survey) = kept("part-read.pdf", 2);
        assert_ne!(findings, survey);
        let shared = by_hand(
            &[
                picture("DCTDecode", 1240, 1754, &findings),
                picture("DCTDecode", 1240, 1754, &survey),
            ],
            "<< /XObject << /Im1 1 0 R /Im2 2 0 R >> >>",
            &[&paint("Im1"), &paint("Im2")],
        );
        assert_eq!(pictures_of(&shared, 1), Ok(vec![findings.clone()]));
        assert_eq!(pictures_of(&shared, 2), Ok(vec![survey.clone()]));

        let (filter, record) = kept("scanned.pdf", 1);
        assert_eq!(filter, "FlateDecode");
        let (_, blank) = kept("part-read.pdf", 3);
        let samples = by_hand(
            &[
                picture("FlateDecode", 1240, 1754, &record),
                picture("FlateDecode", 1240, 1754, &blank),
            ],
            "<< /XObject << /Im1 1 0 R /Im2 2 0 R >> >>",
            &[&paint("Im1"), &paint("Im2")],
        );
        assert_eq!(pictures_of(&samples, 1), Err(Unread::Stored));
        assert_eq!(pictures_of(&samples, 2), Err(Unread::Stored));
        // A page that paints all its list holds is read: here one page, painting both.
        let both = format!("{} {}", paint("Im1"), paint("Im2"));
        let own = by_hand(
            &[
                picture("FlateDecode", 1240, 1754, &record),
                picture("FlateDecode", 1240, 1754, &blank),
            ],
            "<< /XObject << /Im1 1 0 R /Im2 2 0 R >> >>",
            &[&both],
        );
        let given = pictures_of(&own, 1).expect("pictures");
        assert_eq!(given.len(), 2);
        assert!(given.iter().all(|p| p.starts_with(b"\x89PNG")));

        // And read through: each page's words are its own.
        #[cfg(all(feature = "ocr", target_os = "macos"))]
        {
            let read = read(&shared, 200, ON).expect("read by OCR");
            assert_eq!(read.by_ocr, [1, 2]);
            assert!(says(&read.pages[0], &["slates"]) && !says(&read.pages[0], &["north wall"]));
            assert!(says(&read.pages[1], &["north wall"]) && !says(&read.pages[1], &["slates"]));
            let unread = super::read(&samples, 200, ON).expect_err("not read");
            assert_eq!(
                unread,
                FileProblem::NeedsOcr {
                    pages: 2,
                    why: Unread::Stored
                }
            );
        }
    }

    /// A page of up to sixteen pictures is given them all, the largest first and pictures of one size in
    /// the order painted; a page of more is named as one the app does not read yet, never as a page with
    /// no picture, and never read from some of them.
    #[test]
    fn a_page_of_many_pictures_is_given_them_all_or_named() {
        let (_, findings) = kept("scanned.pdf", 2);
        let (_, survey) = kept("part-read.pdf", 2);
        let many = |n: usize| {
            let objects: Vec<Vec<u8>> = (0..n)
                .map(|i| {
                    // A strip each, the last a shorter one, as a page scanned in strips ends.
                    let (height, data) = if i + 1 == n {
                        (600, &survey)
                    } else {
                        (1754, &findings)
                    };
                    picture("DCTDecode", 1240, height, data)
                })
                .collect();
            let listed: Vec<String> = (0..n).map(|i| format!("/Im{i} {} 0 R", i + 1)).collect();
            // Painted last first: the order kept is the order painted, not the list's.
            let painted: Vec<String> = (0..n).rev().map(|i| paint(&format!("Im{i}"))).collect();
            by_hand(
                &objects,
                &format!("<< /XObject << {} >> >>", listed.join(" ")),
                &[&painted.join("\n")],
            )
        };
        let given = pictures_of(&many(16), 1).expect("pictures");
        assert_eq!(given.len(), 16);
        assert!(given[..15].iter().all(|p| p == &findings));
        assert_eq!(given[15], survey, "the shorter strip is last");
        assert_eq!(pictures_of(&many(17), 1), Err(Unread::Stored));
        // One picture painted twice is one picture.
        let twice = by_hand(
            &[picture("DCTDecode", 1240, 1754, &findings)],
            "<< /XObject << /Im1 1 0 R >> >>",
            &[&format!("{} {}", paint("Im1"), paint("Im1"))],
        );
        assert_eq!(pictures_of(&twice, 1), Ok(vec![findings.clone()]));
    }

    /// A picture painted through a form, or listed by a dictionary kept apart from the resources, is
    /// found from what the page paints. One kept as samples inside a form is named as not read yet.
    #[test]
    fn a_picture_painted_through_a_form_is_found_or_named() {
        let (_, findings) = kept("scanned.pdf", 2);
        let (_, record) = kept("scanned.pdf", 1);
        let form = |picture_at: usize| {
            stream(
                &format!(
                    "/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << /XObject << /Im1 {picture_at} 0 R >> >>"
                ),
                b"/Im1 Do",
            )
        };
        let through = by_hand(
            &[picture("DCTDecode", 1240, 1754, &findings), form(1)],
            "<< /XObject << /Fm1 2 0 R >> >>",
            &[&paint("Fm1")],
        );
        assert_eq!(pictures_of(&through, 1), Ok(vec![findings.clone()]));
        let samples = by_hand(
            &[picture("FlateDecode", 1240, 1754, &record), form(1)],
            "<< /XObject << /Fm1 2 0 R >> >>",
            &[&paint("Fm1")],
        );
        assert_eq!(pictures_of(&samples, 1), Err(Unread::Stored));
        // A form that paints itself is followed once.
        let itself = by_hand(
            &[stream(
                "/Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources << /XObject << /Fm1 1 0 R >> >>",
                b"/Fm1 Do",
            )],
            "<< /XObject << /Fm1 1 0 R >> >>",
            &[&paint("Fm1")],
        );
        assert_eq!(pictures_of(&itself, 1), Err(Unread::NoPicture));
        // The list of pictures kept as an object of its own.
        let apart = by_hand(
            &[
                picture("DCTDecode", 1240, 1754, &findings),
                b"<< /Im1 1 0 R >>".to_vec(),
            ],
            "<< /XObject 2 0 R >>",
            &[&paint("Im1")],
        );
        assert_eq!(pictures_of(&apart, 1), Ok(vec![findings.clone()]));
    }

    /// A page is read from the pictures OCR can be given only when none it cannot be given is as large:
    /// a stamp beside a scan the app does not open is not read as the page.
    #[test]
    fn a_page_is_not_read_from_a_stamp_beside_a_scan_the_app_does_not_open() {
        let (_, findings) = kept("scanned.pdf", 2);
        let beside = |width: u32, height: u32| {
            by_hand(
                &[
                    picture("DCTDecode", 1240, 1754, &findings),
                    // A format neither the engine nor the library opens.
                    picture("JPXDecode", width, height, b"not opened"),
                ],
                "<< /XObject << /Im1 1 0 R /Im2 2 0 R >> >>",
                &[&format!("{} {}", paint("Im1"), paint("Im2"))],
            )
        };
        assert_eq!(
            pictures_of(&beside(200, 100), 1),
            Ok(vec![findings.clone()])
        );
        assert_eq!(pictures_of(&beside(2480, 3508), 1), Err(Unread::Stored));
        // Too small to hold a line of words: no picture at all.
        let dot = by_hand(
            &[picture("DCTDecode", 8, 8, &findings)],
            "<< /XObject << /Im1 1 0 R >> >>",
            &[&paint("Im1")],
        );
        assert_eq!(pictures_of(&dot, 1), Err(Unread::NoPicture));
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
