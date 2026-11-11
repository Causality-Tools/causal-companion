//! OCR (S043, the wiki's Product/Knowledge/Ingest.md, OCR order): the words in a page's picture, read by
//! the operating system's own text recogniser. On macOS that is Apple Vision, through the `apple-vision`
//! crate. Linux's engine (Tesseract or `ocrs`) and Windows' are not built.
//!
//! The engine is built only with the crate's `ocr` feature, which is off (ADR 0097, ADR 0098): a hostile
//! scan would have Apple's picture reader and the graphics drivers in reach. Without it no engine reads on
//! any system, and a page with no text layer is named as one the app does not read yet.
//!
//! Vision opens a picture from a file, so a picture is written to the temporary folder, read, and removed
//! at once. It keeps its models compiled for the app in the person's `Library/Caches`, and compiles them
//! the first time an app reads a picture, which takes about half a minute and needs more of the system
//! than a sandbox gives: [`check`] reads a picture of the app's own in the app itself, so the OCR worker
//! (worker.rs) finds them compiled.
//!
//! A test program that reads with the engine is an app to Vision too: each keeps compiled models of its
//! own under `Library/Caches/<test program's name>` (about 136 KB, one folder a test program, kept
//! from run to run so only its first run waits for them). That folder is the system's, outside any
//! temporary folder, and the tests do not remove it. What the engine reads is asserted by the words that
//! matter, never as whole lines: a recogniser's reading can differ by a letter between systems.

use serde::{Deserialize, Serialize};

/// Why a page with no text layer has no text from OCR either.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unread {
    /// No OCR engine reads: the `ocr` feature is off, as it is by default (ADR 0098), or the system has
    /// none built yet.
    NoEngine,
    /// OCR was not run on the page; why, in words, when something stopped it.
    NotRun(String),
    /// The page paints no picture the engine can be given: shapes drawn on it, or pictures too small to
    /// hold a line of words.
    NoPicture,
    /// The page paints a picture, and it is kept in a way the app does not open yet (pdf.rs says which
    /// ways): the engine was given none, or none as large as the one it could not be given.
    Stored,
    /// The engine found no words in the page's picture.
    NoWords,
    /// The engine stopped on the page's picture.
    Failed,
    /// The time OCR may take on one file ran out before the page's turn.
    NoTime,
    /// Several pages, for different reasons.
    Mixed,
}

impl Unread {
    /// What became of OCR on `pages` pages, as the words after "and".
    pub(crate) fn words(&self, pages: usize) -> String {
        let (it, holds) = if pages == 1 {
            ("it", "it holds")
        } else {
            ("them", "they hold")
        };
        match self {
            Self::NoEngine => "the app does not read scans yet".to_string(),
            Self::NotRun(why) if why.is_empty() => format!("OCR was not run on {it}"),
            Self::NotRun(why) => format!("OCR could not be run on {it} ({why})"),
            Self::NoPicture => format!("{holds} no picture OCR can read"),
            Self::Stored if pages == 1 => {
                "its picture is kept in a way the app does not read yet".to_string()
            }
            Self::Stored => {
                "their pictures are kept in a way the app does not read yet".to_string()
            }
            Self::NoWords => format!("OCR found no words on {it}"),
            Self::Failed => format!("OCR stopped on {it}"),
            Self::NoTime => format!("there was no time left for OCR to read {it}"),
            Self::Mixed => format!("OCR could not read {it}"),
        }
    }

    /// Whether the map leaves a file whose pages were not read for this reason as it is, until the file
    /// changes or the person asks: the engine had its turn, or there was nothing it could be given, so
    /// another reading would come to the same and take the engine's time again. A page OCR was never run
    /// on is read again at the next map.
    pub(crate) fn settled(&self) -> bool {
        !matches!(self, Self::NoEngine | Self::NotRun(_))
    }

    /// The one reason the pages share, or [`Unread::Mixed`].
    pub(crate) fn shared<'a>(mut reasons: impl Iterator<Item = &'a Unread>) -> Unread {
        let Some(first) = reasons.next() else {
            return Unread::Mixed;
        };
        if reasons.all(|r| r == first) {
            first.clone()
        } else {
            Unread::Mixed
        }
    }
}

/// Whether the app has an OCR engine: only with the `ocr` feature, on macOS (ADR 0098).
pub(crate) const fn has_engine() -> bool {
    cfg!(all(feature = "ocr", target_os = "macos"))
}

/// The words in `picture`, a JPEG's or a PNG's bytes as its file holds them: a line of text a line, top
/// down, as the engine orders them. Why none, when it reads none.
pub(crate) fn words_in(picture: &[u8]) -> Result<String, Unread> {
    read_in(picture, &std::env::temp_dir())
}

/// [`words_in`], the picture written in `folder` for the engine to open.
#[cfg(all(feature = "ocr", target_os = "macos"))]
fn read_in(picture: &[u8], folder: &std::path::Path) -> Result<String, Unread> {
    use std::io::Write;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static PICTURES: AtomicUsize = AtomicUsize::new(0);
    let file = folder.join(format!(
        "cc-ocr-{}-{}.picture",
        std::process::id(),
        PICTURES.fetch_add(1, Ordering::Relaxed)
    ));
    // A new file only: one already there under this name is not the app's, and is never written through.
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .and_then(|mut f| f.write_all(picture).and_then(|()| f.flush()));
    if written.is_err() {
        let _ = std::fs::remove_file(&file);
        return Err(Unread::NotRun(
            "the page's picture could not be written for it".into(),
        ));
    }
    let read = apple_vision::recognize_text::TextRecognizer::new().recognize_in_path(&file);
    let _ = std::fs::remove_file(&file);
    let lines: Vec<String> = read
        .map_err(|_| Unread::Failed)?
        .iter()
        .map(|l| l.text.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let text = lines.join("\n");
    // Words: a letter or a digit among what it read.
    if text.chars().any(char::is_alphanumeric) {
        Ok(text)
    } else {
        Err(Unread::NoWords)
    }
}

/// No engine: the `ocr` feature is off, or this system has none built yet.
#[cfg(not(all(feature = "ocr", target_os = "macos")))]
fn read_in(_picture: &[u8], _folder: &std::path::Path) -> Result<String, Unread> {
    Err(Unread::NoEngine)
}

/// A picture of the app's own, with one line of words (made by `samples/pdf.sources/make-pdfs.swift`).
const CHECK_PICTURE: &[u8] = include_bytes!("ocr/check.png");
/// A word of that line, which the engine must read back.
const CHECK_WORD: &str = "check";

/// Whether the engine reads, on a picture of the app's own, read here in the app: why not, in words. The
/// first reading an app ever makes compiles the engine's models and takes about half a minute; they are
/// kept, so the OCR worker, whose sandbox lets nothing be compiled, reads with them.
pub(crate) fn check() -> Result<(), String> {
    match words_in(CHECK_PICTURE) {
        Ok(text) if text.to_lowercase().contains(CHECK_WORD) => Ok(()),
        Ok(_) => Err("it read its own check picture wrongly".into()),
        Err(why) => Err(format!(
            "on its own check picture, {}",
            why.words(1).replace(" on it", "")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_said_for_one_page_and_for_several() {
        for (why, one, several) in [
            (
                Unread::NoEngine,
                "the app does not read scans yet",
                "the app does not read scans yet",
            ),
            (
                Unread::NotRun(String::new()),
                "OCR was not run on it",
                "OCR was not run on them",
            ),
            (
                Unread::NotRun("its worker was stopped".into()),
                "OCR could not be run on it (its worker was stopped)",
                "OCR could not be run on them (its worker was stopped)",
            ),
            (
                Unread::NoPicture,
                "it holds no picture OCR can read",
                "they hold no picture OCR can read",
            ),
            (
                Unread::Stored,
                "its picture is kept in a way the app does not read yet",
                "their pictures are kept in a way the app does not read yet",
            ),
            (
                Unread::NoWords,
                "OCR found no words on it",
                "OCR found no words on them",
            ),
            (Unread::Failed, "OCR stopped on it", "OCR stopped on them"),
            (
                Unread::NoTime,
                "there was no time left for OCR to read it",
                "there was no time left for OCR to read them",
            ),
            (
                Unread::Mixed,
                "OCR could not read it",
                "OCR could not read them",
            ),
        ] {
            assert_eq!(why.words(1), one);
            assert_eq!(why.words(3), several);
        }
    }

    #[test]
    fn pages_share_a_reason_or_are_said_together() {
        let same = [Unread::NoWords, Unread::NoWords];
        assert_eq!(Unread::shared(same.iter()), Unread::NoWords);
        let mixed = [Unread::NoWords, Unread::NoPicture];
        assert_eq!(Unread::shared(mixed.iter()), Unread::Mixed);
    }

    /// A page the engine had its turn on waits for the person; one it was never run on does not.
    #[test]
    fn only_a_page_ocr_was_never_run_on_is_read_again_by_the_next_map() {
        for settled in [
            Unread::NoPicture,
            Unread::Stored,
            Unread::NoWords,
            Unread::Failed,
            Unread::NoTime,
            Unread::Mixed,
        ] {
            assert!(settled.settled(), "{settled:?}");
        }
        for open in [
            Unread::NoEngine,
            Unread::NotRun("its reader stopped".into()),
        ] {
            assert!(!open.settled(), "{open:?}");
        }
    }

    /// The engine reads the app's own check picture, and what is not a picture is no words, never a crash.
    #[cfg(all(feature = "ocr", target_os = "macos"))]
    #[test]
    fn the_engine_reads_its_check_picture_and_stops_on_what_is_no_picture() {
        assert_eq!(check(), Ok(()));
        // The engine's reading is its own, and may differ by a letter from one system to the next: the
        // words that matter are looked for, never the whole line.
        let read = words_in(CHECK_PICTURE).expect("words").to_lowercase();
        assert!(read.contains("reader") && read.contains("read"), "{read}");
        // What is no picture stops the engine, and nothing of either is left where it was written.
        let folder = std::env::temp_dir().join(format!("cc-ocr-test-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        assert_eq!(read_in(b"not a picture", &folder), Err(Unread::Failed));
        assert!(read_in(CHECK_PICTURE, &folder).is_ok());
        let left = std::fs::read_dir(&folder).expect("folder").count();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(left, 0);
        // A folder that cannot be written is said, not a crash.
        assert!(matches!(
            read_in(CHECK_PICTURE, std::path::Path::new("/nowhere/at/all")),
            Err(Unread::NotRun(_))
        ));
    }

    /// Without the `ocr` feature (the default, on macOS too) or off macOS, no engine reads anything.
    #[cfg(not(all(feature = "ocr", target_os = "macos")))]
    #[test]
    fn there_is_no_engine_without_the_ocr_feature_or_off_macos() {
        assert!(!has_engine());
        assert_eq!(words_in(CHECK_PICTURE), Err(Unread::NoEngine));
        assert_eq!(
            read_in(CHECK_PICTURE, &std::env::temp_dir()),
            Err(Unread::NoEngine)
        );
        assert!(check().is_err());
    }
}
