//! Excel workbooks (S144), read with `calamine`: each worksheet a page named by the sheet, its cells a
//! Markdown table whose header row is the column letters and whose first column is the row number, so
//! a span names its cell (`Costs!C14`) from the text alone. Empty rows and columns are left out;
//! formulas read as the values the file saved; a hidden sheet is read and says so.

use crate::FileProblem;
use calamine::{Data, Reader, SheetType, SheetVisible, Xlsx};
use std::io::Cursor;

/// One sheet read: its name and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SheetPage {
    pub name: String,
    pub text: String,
}

/// An encrypted Office file is an OLE compound file, not a zip.
const OLE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Reads a workbook's worksheets, the first `max_pages` with cells; returns them and how many have cells.
pub(crate) fn read(bytes: &[u8], max_pages: usize) -> Result<(Vec<SheetPage>, usize), FileProblem> {
    if bytes.starts_with(&OLE) {
        return Err(FileProblem::Locked {
            kind: "xlsx".into(),
        });
    }
    let damaged = |why: &str| FileProblem::Damaged {
        kind: "xlsx".into(),
        why: why.into(),
    };
    let mut book = Xlsx::new(Cursor::new(bytes))
        .map_err(|_| damaged("it is not a workbook the app can read"))?;
    let sheets: Vec<(String, bool)> = book
        .sheets_metadata()
        .iter()
        .filter(|s| s.typ == SheetType::WorkSheet)
        .map(|s| (s.name.clone(), s.visible != SheetVisible::Visible))
        .collect();
    let mut pages = Vec::new();
    let mut with_cells = 0;
    for (name, hidden) in sheets {
        let range = book
            .worksheet_range(&name)
            .map_err(|_| damaged(&format!("its sheet {name} could not be read")))?;
        let Some(table) = table(&range) else {
            continue;
        };
        with_cells += 1;
        if pages.len() < max_pages {
            let heading = if hidden {
                format!("## {name} (a hidden sheet)")
            } else {
                format!("## {name}")
            };
            pages.push(SheetPage {
                name,
                text: format!("{heading}\n\n{table}"),
            });
        }
    }
    if with_cells == 0 {
        return Err(damaged("none of its sheets has a value in it"));
    }
    Ok((pages, with_cells))
}

/// A sheet's cells as a Markdown table, or `None` when it has none. Rows and columns with no value are
/// left out; the rest keep their own numbers and letters.
fn table(range: &calamine::Range<Data>) -> Option<String> {
    let (top, left) = range.start()?;
    let rows: Vec<&[Data]> = range.rows().collect();
    let width = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let used_cols: Vec<usize> = (0..width)
        .filter(|&c| {
            rows.iter()
                .any(|r| r.get(c).is_some_and(|d| !value(d).is_empty()))
        })
        .collect();
    if used_cols.is_empty() {
        return None;
    }
    let mut out = String::from("|   |");
    for &c in &used_cols {
        out.push_str(&format!(" {} |", column_letters(left as usize + c)));
    }
    out.push_str("\n|---|");
    out.push_str(&"---|".repeat(used_cols.len()));
    for (i, row) in rows.iter().enumerate() {
        let cells: Vec<String> = used_cols
            .iter()
            .map(|&c| row.get(c).map(value).unwrap_or_default())
            .collect();
        if cells.iter().all(String::is_empty) {
            continue;
        }
        out.push_str(&format!("\n| {} |", top as usize + i + 1));
        for cell in cells {
            out.push_str(&format!(" {cell} |"));
        }
    }
    Some(out)
}

/// A cell's value as the file saved it, on one line, a `|` escaped so the table holds.
fn value(d: &Data) -> String {
    let s = match d {
        Data::Empty => return String::new(),
        Data::String(s) | Data::DateTimeIso(s) | Data::DurationIso(s) => s.trim().to_string(),
        Data::Int(n) => n.to_string(),
        Data::Float(f) => number(*f),
        Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Data::Error(e) => e.to_string(),
        Data::DateTime(dt) => {
            let (y, mo, day, h, mi, s, _) = dt.to_ymd_hms_milli();
            if dt.is_duration() {
                let total = (dt.as_f64() * 86_400.0).round() as i64;
                format!(
                    "{}:{:02}:{:02}",
                    total / 3600,
                    total % 3600 / 60,
                    total % 60
                )
            } else if (h, mi, s) == (0, 0, 0) {
                format!("{y:04}-{mo:02}-{day:02}")
            } else {
                format!("{y:04}-{mo:02}-{day:02} {h:02}:{mi:02}")
            }
        }
    };
    s.replace(['\r', '\n'], " ").replace('|', "\\|")
}

/// A number as a person writes it: whole numbers without a point, others to ten places at most.
fn number(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 {
        return format!("{}", f as i64);
    }
    let fixed = format!("{f:.10}");
    let fixed = fixed.trim_end_matches('0').trim_end_matches('.');
    if fixed == "0" || fixed == "-0" {
        format!("{f}")
    } else {
        fixed.to_string()
    }
}

/// `A` for the first column, `Z`, then `AA`.
fn column_letters(mut index: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push(char::from(b'A' + (index % 26) as u8));
        if index < 26 {
            break;
        }
        index = index / 26 - 1;
    }
    out.iter().rev().collect()
}

/// The cell a character of a sheet's page is in, as `C14`: found from the table's own row numbers and
/// column letters. The row's number (or the pipe before it) stands for the row's first cell, so a quote
/// of a whole row names the row. `None` outside the table's data rows: the heading, the letters.
pub(crate) fn cell_at(page: &str, offset: usize) -> Option<String> {
    let mut letters: Option<Vec<String>> = None;
    let mut at = 0;
    for line in page.split('\n') {
        let len = line.chars().count();
        let cells = split_cells(line);
        if letters.is_none() && line.starts_with("|   |") {
            letters = Some(cells.iter().skip(1).map(|(_, _, t)| t.clone()).collect());
        } else if (at..=at + len).contains(&offset)
            && let Some(letters) = &letters
            && let Some((_, _, row)) = cells.first()
            && row.parse::<u32>().is_ok()
        {
            let within = offset - at;
            let index = if within == 0 {
                0
            } else {
                cells
                    .iter()
                    .position(|(start, end, _)| (*start..=*end).contains(&within))?
            };
            return letters
                .get(index.saturating_sub(1))
                .map(|l| format!("{l}{row}"));
        }
        at += len + 1;
    }
    None
}

/// A table line's cells: each one's place between its pipes (in characters within the line) and its
/// trimmed text. An escaped `\|` stays inside its cell.
fn split_cells(line: &str) -> Vec<(usize, usize, String)> {
    let chars: Vec<char> = line.chars().collect();
    if chars.first() != Some(&'|') {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut start = 1;
    for i in 1..chars.len() {
        if chars[i] == '|' && chars[i - 1] != '\\' {
            let text: String = chars[start..i].iter().collect();
            out.push((start, i, text.trim().to_string()));
            start = i + 1;
        }
    }
    out
}

/// A sheet's name as a cell reference writes it: quoted when it holds anything but letters, digits and
/// underscores (`'Cost model'!C14`).
pub(crate) fn sheet_ref(name: &str) -> String {
    if name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/xlsx")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    #[test]
    fn each_sheet_is_a_table_of_its_saved_values_with_letters_and_row_numbers() {
        let (pages, with_cells) = read(&sample("costs.xlsx"), 200).expect("read");
        assert_eq!(with_cells, 2, "the empty sheet is not a page");
        assert_eq!(pages[0].name, "Cost model");
        assert_eq!(
            pages[0].text,
            "## Cost model\n\n\
             |   | A | B | C | E |\n\
             |---|---|---|---|---|\n\
             | 1 | Item | Qty | Cost | Note |\n\
             | 3 | Travel | 2 | 1440 | Rail \\| coach |\n\
             | 4 | Hotel | 1 | 85.5 |  |\n\
             | 5 | Total |  | 1525.5 |  |\n\
             | 6 | Start | 2026-03-12 |  |  |"
        );
        assert_eq!(pages[1].name, "Rates");
        assert_eq!(
            pages[1].text,
            "## Rates (a hidden sheet)\n\n|   | A | B |\n|---|---|---|\n| 1 | Day rate | 950 |"
        );
    }

    #[test]
    fn a_span_names_its_cell_from_the_text_alone() {
        let (pages, _) = read(&sample("costs.xlsx"), 200).expect("read");
        let page = &pages[0].text;
        let at = |needle: &str| page[..page.find(needle).expect(needle)].chars().count();
        assert_eq!(cell_at(page, at("1525.5")).as_deref(), Some("C5"));
        assert_eq!(cell_at(page, at("Rail")).as_deref(), Some("E3"));
        assert_eq!(cell_at(page, at("Hotel")).as_deref(), Some("A4"));
        assert_eq!(cell_at(page, at("2026-03-12")).as_deref(), Some("B6"));
        assert_eq!(
            cell_at(page, at("Cost model")),
            None,
            "the heading is no cell"
        );
        assert_eq!(
            cell_at(page, at("| 3 |") + 2).as_deref(),
            Some("A3"),
            "the row number stands for the row's first cell"
        );
        assert_eq!(cell_at(page, at("| 3 |")).as_deref(), Some("A3"));
        assert_eq!(cell_at(page, at("| A |")), None, "the letters are no cell");
    }

    #[test]
    fn the_page_cap_keeps_the_first_sheets_and_counts_them_all() {
        let (pages, with_cells) = read(&sample("costs.xlsx"), 1).expect("read");
        assert_eq!((pages.len(), with_cells), (1, 2));
    }

    #[test]
    fn an_encrypted_workbook_is_locked_and_a_broken_one_damaged() {
        let mut ole = OLE.to_vec();
        ole.extend_from_slice(&[0; 504]);
        assert_eq!(
            read(&ole, 200),
            Err(FileProblem::Locked {
                kind: "xlsx".into()
            })
        );
        assert_eq!(
            read(b"PK not a workbook", 200),
            Err(FileProblem::Damaged {
                kind: "xlsx".into(),
                why: "it is not a workbook the app can read".into()
            })
        );
    }

    #[test]
    fn numbers_columns_and_sheet_names_read_as_a_person_writes_them() {
        assert_eq!(number(1440.0), "1440");
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(-2.5), "-2.5");
        assert_eq!(number(1e-12), "0.000000000001");
        assert_eq!(column_letters(0), "A");
        assert_eq!(column_letters(25), "Z");
        assert_eq!(column_letters(26), "AA");
        assert_eq!(column_letters(701), "ZZ");
        assert_eq!(column_letters(702), "AAA");
        assert_eq!(sheet_ref("Costs"), "Costs");
        assert_eq!(sheet_ref("Cost model"), "'Cost model'");
        assert_eq!(sheet_ref("Bob's"), "'Bob''s'");
    }
}
