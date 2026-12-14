//! The call-site ledger's check (S403): the wiki's page has one row for each chat purpose the code
//! lists (`cc_models::ChatPurpose`, by its `name`), and none other. A purpose added in code with no row
//! fails, named; so does a row for a purpose the code no longer has, and a purpose with two rows.

use std::path::{Path, PathBuf};

/// Where the purposes are named in code.
const PURPOSES: &str = "crates/models/src/purpose.rs";

/// The ledger's page in the wiki's clone beside the code's.
pub(crate) fn beside(root: &Path) -> PathBuf {
    root.join("../causal-companion.wiki/Call-Site-Ledger.md")
}

/// Compares the code's purposes with the rows of `page`, or of the page beside the code.
pub(crate) fn check(root: &Path, page: Option<PathBuf>) -> Result<(), String> {
    let page = page.unwrap_or_else(|| beside(root));
    let code = std::fs::read_to_string(root.join(PURPOSES))
        .map_err(|e| format!("{PURPOSES} could not be read: {e}"))?;
    let text = std::fs::read_to_string(&page).map_err(|e| {
        format!(
            "the ledger's page {} could not be read: {e}",
            page.display()
        )
    })?;
    let purposes = purposes_in(&code);
    if purposes.is_empty() {
        return Err(format!(
            "{PURPOSES} names no purpose: its `name` was not found"
        ));
    }
    match problems(&purposes, &rows_in(&text)) {
        p if p.is_empty() => {
            println!(
                "ledger: {} chat purposes, each with its row",
                purposes.len()
            );
            Ok(())
        }
        p => Err(format!("the call-site ledger:\n  {}", p.join("\n  "))),
    }
}

/// The purposes `ChatPurpose::name` gives, in its order: each arm `ChatPurpose::X => "name",`.
pub(crate) fn purposes_in(code: &str) -> Vec<String> {
    let Some(start) = code.find("pub fn name(self)") else {
        return Vec::new();
    };
    let body = &code[start..];
    let body = &body[..body[1..].find("pub fn ").map_or(body.len(), |e| e + 1)];
    body.lines()
        .filter_map(|line| {
            let (_, name) = line.trim().split_once("=> \"")?;
            Some(name.split_once('"')?.0.to_string())
        })
        .collect()
}

/// The purpose each row of the page's tables is for: a row whose first cell is a name in backticks.
pub(crate) fn rows_in(page: &str) -> Vec<String> {
    page.lines()
        .filter_map(|line| {
            let cell = line.strip_prefix("| `")?;
            Some(cell.split_once('`')?.0.to_string())
        })
        .collect()
}

/// What is wrong between the code's purposes and the page's rows, a line each.
pub(crate) fn problems(purposes: &[String], rows: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for p in purposes {
        match rows.iter().filter(|r| *r == p).count() {
            0 => out.push(format!(
                "{p}: a chat purpose in code with no row on the page"
            )),
            1 => {}
            n => out.push(format!("{p}: {n} rows on the page, where one is kept")),
        }
    }
    for r in rows {
        if !purposes.contains(r) && !out.iter().any(|o| o.starts_with(&format!("{r}:"))) {
            out.push(format!(
                "{r}: a row on the page for a purpose the code does not list"
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(of: &[&str]) -> Vec<String> {
        of.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_purposes_are_read_from_their_names_in_code() {
        let code = r#"
impl ChatPurpose {
    pub fn name(self) -> &'static str {
        match self {
            ChatPurpose::ExtractPart => "extract-part",
            ChatPurpose::Write => "write",
        }
    }

    pub fn why(self) -> &'static str {
        match self {
            ChatPurpose::Write => "the answer is prose",
        }
    }
}"#;
        assert_eq!(purposes_in(code), names(&["extract-part", "write"]));
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let real = std::fs::read_to_string(workspace.join(PURPOSES)).expect("purposes");
        let listed = purposes_in(&real);
        assert!(
            listed.contains(&"extract-part".to_string()) && listed.len() >= 20,
            "{listed:?}"
        );
    }

    #[test]
    fn a_row_is_a_table_line_that_starts_with_a_name_in_backticks() {
        let page = "Intro naming `write`.\n\n| Purpose | Symbol |\n|---|---|\n| `write` | `Run::model_step` |\n| `plan` | `Run::plan_step` |\n";
        assert_eq!(rows_in(page), names(&["write", "plan"]));
    }

    #[test]
    fn a_purpose_with_no_row_a_row_with_no_purpose_and_a_second_row_are_each_named() {
        let purposes = names(&["write", "plan", "measure"]);
        assert!(problems(&purposes, &names(&["measure", "plan", "write"])).is_empty());
        assert_eq!(
            problems(&purposes, &names(&["write", "plan", "plan", "brief"])),
            vec![
                "plan: 2 rows on the page, where one is kept",
                "measure: a chat purpose in code with no row on the page",
                "brief: a row on the page for a purpose the code does not list",
            ]
        );
    }
}
