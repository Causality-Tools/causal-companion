//! The project's harness page, `harness/index.md` (S098): how the harness has worked here, written
//! from rows alone. The caller gathers the rows from the project's work graph; nothing here reads a
//! model's output or a clock, and every list is sorted or in the order its rows were written, so the
//! same rows give the same bytes.
//!
//! It is the harness's own record, for the person: the Wiki's index does not list it and no run is
//! shown it (the `codex` tool, and what a run starts from out of a project it draws on, pass over
//! `harness/`: [`crate::shown_to_runs`]), so what a run dropped never comes back to a model as
//! orientation.

use std::collections::BTreeMap;

use crate::{Basis, Codex, Page, Result, SECTION_BUDGET, Writer};

/// The harness page's path.
pub const HARNESS_PATH: &str = "harness/index.md";

/// The most characters of a claim, a call's arguments or a reason the page shows before it says the
/// rest is cut.
const TEXT_BUDGET: usize = 240;

/// The rows the harness page is written from: the project's runs by kind and ending, what chose how
/// to work, each tool's lookups and how many ended behind a supported claim, the names that did not
/// resolve, the names no cited source mentions, and the claims the verifier dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HarnessRows {
    /// Runs by the kind of task given, each with its runs by how they ended.
    pub tasks: BTreeMap<String, BTreeMap<String, usize>>,
    /// Runs whose ending was never recorded: stopped with the app, or still running.
    pub unfinished: usize,
    /// What read the task or chose how to work, in a sentence, with how many runs it did so for.
    pub routed: BTreeMap<String, usize>,
    /// Each tool's lookups.
    pub reads: BTreeMap<String, ToolReads>,
    /// Things supported claims cite that no lookup showed: the run was shown them at its start.
    pub cited_from_start: usize,
    /// Runs whose steps do not say which lookup showed what, so none of their reads is counted.
    pub reads_not_kept: usize,
    /// The lookups that showed something a supported claim cites, in the order they ran.
    pub behind: Vec<ReadBehind>,
    /// Names a run looked up in the map that matched nothing, with the runs each was looked up in.
    pub unresolved: BTreeMap<String, usize>,
    /// Names a claim used that none of the sources it cites mentions, with the runs each was used in.
    pub unmentioned: BTreeMap<String, usize>,
    /// The claims the verifier dropped, in the order they were dropped.
    pub dropped: Vec<DroppedClaim>,
}

/// One tool's lookups across the project's runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ToolReads {
    /// How many times it was called.
    pub lookups: usize,
    /// How many of those showed something a supported claim cites.
    pub behind: usize,
    /// How many things those showed that a supported claim cites.
    pub cited: usize,
}

/// A lookup that showed something a supported claim cites.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadBehind {
    pub run: String,
    pub step: u32,
    pub tool: String,
    /// The call's arguments, as written.
    pub args: String,
    /// Why the run made the call, in its own words.
    pub why: String,
    /// How many things it showed, and how many of them a supported claim cites.
    pub showed: usize,
    pub cited: usize,
}

/// A claim the verifier dropped, with why.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DroppedClaim {
    pub run: String,
    pub claim: String,
    pub why: String,
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn runs(n: usize) -> String {
    count(n, "run", "runs")
}

/// Free text on one line, within the page's budget; a cut is shown, never silent.
fn flat(text: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= TEXT_BUDGET {
        return one;
    }
    let cut: String = one.chars().take(TEXT_BUDGET).collect();
    format!("{} …", cut.trim_end())
}

/// A list within the section budget, saying how many lines it left out.
fn listed(out: &mut String, lines: &[String]) {
    for l in lines.iter().take(SECTION_BUDGET) {
        out.push_str(&format!("- {l}\n"));
    }
    if lines.len() > SECTION_BUDGET {
        out.push_str(&format!(
            "- … and {} more, not shown.\n",
            lines.len() - SECTION_BUDGET
        ));
    }
}

/// Names by how many runs each was in, or that there are none.
fn names(out: &mut String, by_runs: &BTreeMap<String, usize>) {
    if by_runs.is_empty() {
        out.push_str("None.\n");
    }
    let lines: Vec<String> = by_runs
        .iter()
        .map(|(name, n)| format!("{}: {}.", flat(name), runs(*n)))
        .collect();
    listed(out, &lines);
}

/// The harness page's body, from its rows alone.
pub fn harness_body(rows: &HarnessRows) -> String {
    let mut out = String::from(
        "# How the harness has worked here\n\n_Built from the steps this project's runs recorded. It is the \
         harness's own record, not evidence, and no run is shown it._\n\n## Tasks by kind\n\n",
    );
    if rows.tasks.is_empty() && rows.unfinished == 0 {
        out.push_str("No run has been recorded yet.\n");
    }
    let tasks: Vec<String> = rows
        .tasks
        .iter()
        .map(|(kind, endings)| {
            let ended: Vec<String> = endings
                .iter()
                .map(|(ending, n)| format!("{n} {}", ending.replace('_', " ")))
                .collect();
            format!(
                "{}: {} ({}).",
                kind.replace('_', " "),
                runs(endings.values().sum()),
                ended.join(", ")
            )
        })
        .collect();
    listed(&mut out, &tasks);
    if rows.unfinished > 0 {
        out.push_str(&format!(
            "- No ending was recorded for {}: stopped with the app, or still running.\n",
            runs(rows.unfinished)
        ));
    }
    out.push_str("\n### What chose how to work\n\n");
    if rows.routed.is_empty() {
        out.push_str("Nothing chose: each run worked as the kind it was given.\n");
    }
    let routed: Vec<String> = rows
        .routed
        .iter()
        .map(|(words, n)| format!("{}: {}.", flat(words), runs(*n)))
        .collect();
    listed(&mut out, &routed);

    out.push_str(
        "\n## Reads behind supported claims\n\nA lookup is behind a supported claim when a claim that stood \
         cites something it showed.\n\n",
    );
    if rows.reads.is_empty() {
        out.push_str("No run has looked anything up yet.\n");
    }
    let reads: Vec<String> = rows
        .reads
        .iter()
        .map(|(tool, r)| {
            let of = format!(
                "{tool}: {} of {} behind a supported claim",
                r.behind,
                count(r.lookups, "lookup", "lookups")
            );
            match r.cited {
                0 => format!("{of}."),
                1 => format!("{of}; 1 thing shown is cited."),
                n => format!("{of}; {n} things shown are cited."),
            }
        })
        .collect();
    listed(&mut out, &reads);
    out.push_str(&format!(
        "- Cited from what a run was shown at its start, by no lookup: {}.\n",
        count(rows.cited_from_start, "thing", "things")
    ));
    if rows.reads_not_kept > 0 {
        out.push_str(&format!(
            "- Not counted here: {}, whose steps do not say which lookup showed what.\n",
            runs(rows.reads_not_kept)
        ));
    }
    out.push_str("\n### The lookups behind them, newest first\n\n");
    if rows.behind.is_empty() {
        out.push_str("No lookup has shown something a supported claim cites.\n");
    }
    let behind: Vec<String> = rows
        .behind
        .iter()
        .rev()
        .map(|b| {
            format!(
                "`{}` step {}, {} {}: {} of the {} it showed {} cited. Why: {}.",
                b.run,
                b.step,
                b.tool,
                flat(&b.args),
                b.cited,
                count(b.showed, "thing", "things"),
                if b.cited == 1 { "is" } else { "are" },
                flat(&b.why).trim_end_matches('.')
            )
        })
        .collect();
    listed(&mut out, &behind);

    out.push_str(
        "\n## Unresolved names\n\nNames a run looked up in the map that matched nothing there.\n\n",
    );
    names(&mut out, &rows.unresolved);
    out.push_str(
        "\n## Names no cited source mentions\n\nNames a claim that stood used, though none of the sources \
         it cites mentions them.\n\n",
    );
    names(&mut out, &rows.unmentioned);

    out.push_str(
        "\n## Dropped claims\n\nClaims the verifier left out because nothing the run read backs them, newest \
         first.\n\n",
    );
    if rows.dropped.is_empty() {
        out.push_str("None.\n");
    }
    let dropped: Vec<String> = rows
        .dropped
        .iter()
        .rev()
        .map(|d| format!("`{}`: {} ({}).", d.run, flat(&d.claim), flat(&d.why)))
        .collect();
    listed(&mut out, &dropped);
    out
}

impl Codex<'_> {
    /// Builds the harness page from its rows and writes it as `harness/index.md`, as the harness
    /// writer. When the same rows give the same bytes the page is left as it was.
    pub fn write_harness(&self, rows: &HarnessRows, run: &str) -> Result<Page> {
        let body = harness_body(rows);
        if let Some(old) = self.page(HARNESS_PATH)?
            && old.body_md == body
        {
            return Ok(old);
        }
        let page = Page {
            path: HARNESS_PATH.into(),
            title: "How the harness has worked here".into(),
            description:
                "Tasks by kind, the reads behind supported claims, unresolved names and dropped claims, built from the runs' own steps."
                    .into(),
            body_md: body,
            written_by_run: run.into(),
            as_of: run.into(),
            basis: Basis::None,
            written_at: self.written_at.clone().unwrap_or_default(),
            stale: None,
            annotations: Vec::new(),
        };
        self.write(Writer::Harness, &page)?;
        Ok(page)
    }
}
