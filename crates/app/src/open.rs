//! The file open in front of the person, as a run is shown it (S194): one wording for the window, which
//! reads it from its editor, and for `harness ask --open`, which reads it from the Word file (S237), so a
//! run made either way gets the same prompt.

/// The most characters of the open file a run is shown whole (S194): past it, its outline and the
/// section at the cursor (`assumption`).
pub const OPEN_WHOLE_CHARS: usize = 12_000;

/// What a run is told once something is selected (S265): an edit gives new words for the selection alone.
pub const EDIT_ONLY_THE_SELECTION: &str = "An edit of \"this\" gives the new words for the selection alone: the rest of the file is context, never to be written again.\n";

/// What opens the line that names the open file, and the line that gives what is selected.
const FILE_OPENS: &str = "File: ";
const SELECTED_OPENS: &str = "Selected, what \"this\" means: ";
const NOTHING_SELECTED: &str = "Nothing is selected.";

/// What a run's words for the open file say of it, read back from them (S345): its name, and whether
/// something is selected. The app is handed the words alone, in the one wording [`OpenFile::words`]
/// writes, so the two are kept together here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub file: String,
    pub selected: bool,
}

impl Said {
    /// Whether the open file is a Word document, by its name.
    pub fn word(&self) -> bool {
        let name = self.file.to_ascii_lowercase();
        name.ends_with(".docx") || name.ends_with(".docm")
    }
}

/// What `words`, as [`OpenFile::words`] wrote them, say of the open file; none when they name no file.
pub fn said(words: &str) -> Option<Said> {
    let file = words.lines().next()?.strip_prefix(FILE_OPENS)?.trim();
    (!file.is_empty()).then(|| Said {
        file: file.to_string(),
        // The first line that speaks of the selection decides: the file's own text comes after it, and
        // may hold the same words.
        selected: words
            .lines()
            .find(|l| *l == NOTHING_SELECTED || l.starts_with(SELECTED_OPENS))
            .is_some_and(|l| l.starts_with(SELECTED_OPENS)),
    })
}

/// The open file: its name, its headings, what is selected, the section the cursor or the selection is in,
/// its whole text and that section's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenFile {
    pub file: String,
    pub outline: Vec<String>,
    pub selection: String,
    pub section: Option<String>,
    pub text: String,
    pub section_text: String,
}

impl OpenFile {
    /// The open file as a run is shown it: its name and outline, the selection or that there is none,
    /// the section the cursor is in, and the whole text when short, otherwise that section's text.
    pub fn words(&self) -> String {
        let mut w = format!("{FILE_OPENS}{}\n", self.file);
        if !self.outline.is_empty() {
            w.push_str(&format!("Outline: {}\n", self.outline.join("; ")));
        }
        if let Some(section) = self.section.as_deref().filter(|s| !s.trim().is_empty()) {
            w.push_str(&format!("The cursor is in the section: {section}\n"));
        }
        if self.selection.trim().is_empty() {
            w.push_str(&format!("{NOTHING_SELECTED}\n"));
        } else {
            w.push_str(&format!("{SELECTED_OPENS}{}\n", self.selection.trim()));
            // An edit rewrites the selection and nothing else (S265).
            w.push_str(EDIT_ONLY_THE_SELECTION);
        }
        if self.text.chars().count() <= OPEN_WHOLE_CHARS {
            if !self.text.trim().is_empty() {
                w.push_str(&format!("Its whole text:\n{}\n", self.text.trim()));
            }
        } else if !self.section_text.trim().is_empty() {
            w.push_str(&format!(
                "It is too long to show whole; the section the cursor is in:\n{}\n",
                self.section_text.trim()
            ));
        }
        w
    }

    /// A Word file as if it were open with `selection` selected: its paragraphs as its text, its headings
    /// as its outline, and the section the selection starts in, from that section's heading to the next
    /// heading at its level or above. A selection the file does not hold is refused, saying so.
    pub fn of_docx(name: &str, docx: &[u8], selection: &str) -> Result<OpenFile, String> {
        let blocks = cc_office::read_blocks_of(docx)
            .map_err(|e| format!("{name} could not be read as a Word file: {e}"))?;
        let selection = selection.trim();
        let outline = blocks
            .iter()
            .filter(|b| b.heading.is_some() && !b.text.trim().is_empty())
            .map(|b| b.text.trim().to_string())
            .collect();
        let text = blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let mut open = OpenFile {
            file: name.to_string(),
            outline,
            selection: selection.to_string(),
            text,
            ..OpenFile::default()
        };
        if selection.is_empty() {
            return Ok(open);
        }
        // The paragraph the selection starts in: the first that holds its opening words.
        let opening: String = selection.lines().next().unwrap_or(selection).to_string();
        let Some(at) = blocks.iter().position(|b| b.text.contains(&opening)) else {
            return Err(format!("{name} does not hold the selection given."));
        };
        if let Some(start) = blocks[..=at].iter().rposition(|b| b.heading.is_some()) {
            let level = blocks[start].heading.unwrap_or(1);
            let end = blocks[start + 1..]
                .iter()
                .position(|b| b.heading.is_some_and(|l| l <= level))
                .map_or(blocks.len(), |i| start + 1 + i);
            open.section = Some(blocks[start].text.trim().to_string());
            open.section_text = blocks[start..end]
                .iter()
                .map(|b| b.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
        }
        Ok(open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_office::{DocumentDraft, Paragraph, Section, write_docx};

    fn report() -> Vec<u8> {
        let section = |heading: &str, lines: &[&str]| Section {
            heading: heading.into(),
            paragraphs: lines.iter().map(|l| Paragraph::plain(*l)).collect(),
        };
        write_docx(
            &DocumentDraft {
                title: String::new(),
                sections: vec![
                    section("Background", &["The gallery was due to open in March."]),
                    section(
                        "Risks",
                        &["The cases may be late.", "The storm did damage."],
                    ),
                ],
                run: None,
                harness: None,
            },
            None,
        )
        .expect("writes")
    }

    #[test]
    fn a_word_file_reads_as_the_open_file_with_its_outline_and_the_selections_section() {
        let open = OpenFile::of_docx("Report.docx", &report(), "The cases may be late.").unwrap();
        assert_eq!(open.outline, ["Background", "Risks"]);
        assert_eq!(open.section.as_deref(), Some("Risks"));
        assert_eq!(
            open.section_text,
            "Risks\nThe cases may be late.\nThe storm did damage."
        );
        let words = open.words();
        assert!(words.starts_with("File: Report.docx\nOutline: Background; Risks\n"));
        assert!(words.contains("The cursor is in the section: Risks\n"));
        assert!(words.contains("Selected, what \"this\" means: The cases may be late.\nAn edit of \"this\" gives the new words for the selection alone: the rest of the file is context, never to be written again.\n"));
        assert!(
            words.contains("Its whole text:\nBackground\nThe gallery was due to open in March.")
        );
    }

    /// S345: the words written for the open file are read back as its name and whether something is
    /// selected, whatever its text holds.
    #[test]
    fn the_open_files_words_are_read_back_as_its_name_and_whether_something_is_selected() {
        let open = OpenFile {
            file: "Response.docx".into(),
            outline: vec!["Method".into()],
            text: "Selected, what \"this\" means: a line of the text itself.".into(),
            ..OpenFile::default()
        };
        let none = said(&open.words()).expect("names a file");
        assert_eq!(
            (none.file.as_str(), none.selected, none.word()),
            ("Response.docx", false, true)
        );
        let with = OpenFile {
            selection: "Thank you all.".into(),
            file: "notes.md".into(),
            ..open
        };
        let some = said(&with.words()).expect("names a file");
        assert_eq!(
            (some.file.as_str(), some.selected, some.word()),
            ("notes.md", true, false)
        );
        assert_eq!(said("No file is open."), None);
    }

    #[test]
    fn nothing_selected_says_so_and_a_selection_the_file_lacks_is_refused() {
        let open = OpenFile::of_docx("Report.docx", &report(), "").unwrap();
        assert!(open.words().contains("Nothing is selected.\n"));
        assert!(!open.words().contains(EDIT_ONLY_THE_SELECTION));
        assert_eq!(open.section, None);
        assert_eq!(
            OpenFile::of_docx("Report.docx", &report(), "Not in the file"),
            Err("Report.docx does not hold the selection given.".to_string())
        );
    }
}
