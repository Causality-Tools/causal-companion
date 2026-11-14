//! The writer's markdown read as what a document holds (S264): a heading, or a paragraph of runs, each
//! plain, bold or italic. A model that writes for an unchecked kind often marks its text up; no mark of
//! it may reach the person's page or the chat, so every mark is either turned into formatting or left
//! out. What is not markup is kept as written, a gap's `[missing: …]` among it.
//!
//! Specified on the Causal Companion wiki: Product/Work/The-Open-Document.md ("How a change arrives").

use serde::{Deserialize, Serialize};

/// A piece of a paragraph with one look.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bold: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub italic: bool,
}

impl Run {
    fn plain(&self) -> bool {
        !self.bold && !self.italic
    }
}

/// One line of what was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    Heading(String),
    Text(Vec<Run>),
}

/// The runs' words, with no look.
pub fn plain(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}

/// Whether any of the runs is bold or italic.
pub fn formatted(runs: &[Run]) -> bool {
    runs.iter().any(|r| !r.plain())
}

/// A heading's words: its hashes and any emphasis around it taken off.
pub fn heading(text: &str) -> String {
    let t = text.trim();
    let t = t
        .trim_start_matches('#')
        .trim()
        .trim_end_matches('#')
        .trim();
    plain(&inline(t)).trim().to_string()
}

/// The lines of a paragraph as the writer gave it: each line of text its own paragraph, a markdown
/// heading a heading, a list item a line starting with a bullet or its number, a rule left out.
pub fn lines(text: &str) -> Vec<Line> {
    let mut out = Vec::new();
    for raw in text.split('\n') {
        let line = raw.trim();
        if line.is_empty() || is_rule(line) {
            continue;
        }
        if let Some(rest) = hashes(line) {
            let h = heading(rest);
            if !h.is_empty() {
                out.push(Line::Heading(h));
            }
            continue;
        }
        let line = line.strip_prefix('>').map_or(line, str::trim_start);
        let (mark, rest) = match bullet(line) {
            Some(rest) => ("\u{2022} ", rest),
            None => ("", line),
        };
        let mut runs = inline(rest);
        if runs.is_empty() {
            continue;
        }
        if !mark.is_empty() {
            runs.insert(
                0,
                Run {
                    text: mark.to_string(),
                    ..Run::default()
                },
            );
        }
        out.push(Line::Text(merged(runs)));
    }
    out
}

/// A line of three or more of one rule mark and nothing else.
fn is_rule(line: &str) -> bool {
    let marks: Vec<char> = line.chars().filter(|c| !c.is_whitespace()).collect();
    marks.len() >= 3 && ['-', '*', '_'].iter().any(|m| marks.iter().all(|c| c == m))
}

/// What follows one to six hashes and a space.
fn hashes(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches('#');
    let n = line.len() - rest.len();
    ((1..=6).contains(&n) && rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// What follows a list mark and a space.
fn bullet(line: &str) -> Option<&str> {
    let mut chars = line.chars();
    let first = chars.next()?;
    let rest = chars.as_str();
    (matches!(first, '-' | '*' | '+') && rest.starts_with(char::is_whitespace))
        .then(|| rest.trim_start())
}

/// The runs of a line: `**bold**`, `__bold__`, `*italic*`, `_italic_`, `` `code` `` as its words and a link
/// as its words with its address after them. A mark with no partner is text.
pub fn inline(text: &str) -> Vec<Run> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    read(&chars, false, false, &mut out);
    merged(out)
}

fn push(out: &mut Vec<Run>, text: &str, bold: bool, italic: bool) {
    if !text.is_empty() {
        out.push(Run {
            text: text.to_string(),
            bold,
            italic,
        });
    }
}

fn merged(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for r in runs {
        match out.last_mut() {
            Some(last) if last.bold == r.bold && last.italic == r.italic => {
                last.text.push_str(&r.text)
            }
            _ => out.push(r),
        }
    }
    out
}

/// Where `mark` closes after `from`, with something between that does not start or end with a space.
fn closes(chars: &[char], from: usize, mark: &[char]) -> Option<usize> {
    let first = *chars.get(from)?;
    if first.is_whitespace() {
        return None;
    }
    let mut i = from + 1;
    while i + mark.len() <= chars.len() {
        if chars[i..i + mark.len()] == *mark && !chars[i - 1].is_whitespace() {
            // A single mark that is half of a double one is not this mark's close.
            let doubled =
                mark.len() == 1 && (chars.get(i + 1) == Some(&mark[0]) || chars[i - 1] == mark[0]);
            if !doubled {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn word(c: Option<&char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric())
}

fn read(chars: &[char], bold: bool, italic: bool, out: &mut Vec<Run>) {
    let mut text = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // An escaped mark is the mark itself.
        if c == '\\' && chars.get(i + 1).is_some_and(|n| "*_`[]#\\".contains(*n)) {
            text.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '`'
            && let Some(end) = chars[i + 1..]
                .iter()
                .position(|c| *c == '`')
                .filter(|n| *n > 0)
        {
            text.extend(&chars[i + 1..i + 1 + end]);
            i += end + 2;
            continue;
        }
        if c == '['
            && let Some((words, address, next)) = link(chars, i)
        {
            push(out, &std::mem::take(&mut text), bold, italic);
            read(&words, bold, italic, out);
            let shown: String = words.iter().collect();
            if !address.is_empty() && address != shown {
                push(out, &format!(" ({address})"), bold, italic);
            }
            i = next;
            continue;
        }
        if c == '*' || c == '_' {
            // One mark is italic, two bold, three both.
            let n = chars[i..].iter().take_while(|x| **x == c).count().min(3);
            // An underscore inside a word is part of the word.
            let inside = c == '_' && i > 0 && word(chars.get(i - 1));
            let mark = vec![c; n];
            let close = (!inside).then(|| closes(chars, i + n, &mark)).flatten();
            let close = close.filter(|end| !(c == '_' && word(chars.get(end + n))));
            if let Some(end) = close {
                push(out, &std::mem::take(&mut text), bold, italic);
                read(&chars[i + n..end], bold || n >= 2, italic || n != 2, out);
                i = end + n;
                continue;
            }
        }
        text.push(c);
        i += 1;
    }
    push(out, &text, bold, italic);
}

/// A link at `at`: its words, its address and where the text goes on.
fn link(chars: &[char], at: usize) -> Option<(Vec<char>, String, usize)> {
    let close = at + 1 + chars[at + 1..].iter().position(|c| *c == ']')?;
    if chars.get(close + 1) != Some(&'(') || close == at + 1 {
        return None;
    }
    let end = close + 2 + chars[close + 2..].iter().position(|c| *c == ')')?;
    let address: String = chars[close + 2..end].iter().collect();
    Some((
        chars[at + 1..close].to_vec(),
        address.trim().to_string(),
        end + 1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, bold: bool, italic: bool) -> Run {
        Run {
            text: text.into(),
            bold,
            italic,
        }
    }

    #[test]
    fn bold_and_italic_become_runs_and_no_mark_is_left() {
        let runs =
            inline("**Display cases (Brackwater Cases Ltd).** Neil *rescheduled* the _six_ cases.");
        assert_eq!(
            runs,
            vec![
                run("Display cases (Brackwater Cases Ltd).", true, false),
                run(" Neil ", false, false),
                run("rescheduled", false, true),
                run(" the ", false, false),
                run("six", false, true),
                run(" cases.", false, false),
            ]
        );
        assert_eq!(
            plain(&runs),
            "Display cases (Brackwater Cases Ltd). Neil rescheduled the six cases."
        );
        assert_eq!(
            inline("__Both__ and ***all three***"),
            vec![
                run("Both", true, false),
                run(" and ", false, false),
                run("all three", true, true),
            ]
        );
    }

    #[test]
    fn a_mark_with_no_partner_and_a_name_with_underscores_are_text() {
        for kept in [
            "5 * 3 is 15, and 2 * 2 is 4",
            "the file read_me_first.txt",
            "a footnote* here",
            "[missing: the conservator's name]",
            "costs rose 4% [see the log]",
        ] {
            assert_eq!(inline(kept), vec![run(kept, false, false)], "{kept}");
        }
        assert_eq!(plain(&inline(r"a literal \*star\*")), "a literal *star*");
    }

    #[test]
    fn code_and_links_keep_their_words() {
        assert_eq!(plain(&inline("run `cargo test` now")), "run cargo test now");
        assert_eq!(
            plain(&inline("see [the plan](https://example.org/plan) today")),
            "see the plan (https://example.org/plan) today"
        );
        assert_eq!(
            plain(&inline("[https://example.org](https://example.org)")),
            "https://example.org"
        );
    }

    #[test]
    fn a_paragraph_is_read_line_by_line_headings_lists_and_rules_among_them() {
        let read = lines(
            "## What happens next\n\nThe **cases** arrive.\n- first\n* second\n1. numbered\n---\n> quoted",
        );
        assert_eq!(
            read,
            vec![
                Line::Heading("What happens next".into()),
                Line::Text(vec![
                    run("The ", false, false),
                    run("cases", true, false),
                    run(" arrive.", false, false)
                ]),
                Line::Text(vec![run("\u{2022} first", false, false)]),
                Line::Text(vec![run("\u{2022} second", false, false)]),
                Line::Text(vec![run("1. numbered", false, false)]),
                Line::Text(vec![run("quoted", false, false)]),
            ]
        );
        assert_eq!(heading("### **Delivery risks** ##"), "Delivery risks");
        assert!(lines("  \n***\n").is_empty());
        // A line that only looks like a heading or a list is text.
        assert_eq!(
            lines("#1 priority"),
            vec![Line::Text(vec![run("#1 priority", false, false)])]
        );
        assert_eq!(
            lines("-5 degrees"),
            vec![Line::Text(vec![run("-5 degrees", false, false)])]
        );
    }
}
