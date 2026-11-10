//! The review of a delivered run (S099): one structured call reads the run's steps and answers with a
//! lesson or with none, the default. What it answers is checked here, with no model, before anything
//! keeps it:
//!
//! - a lesson citing no step, or a step the run did not take, is refused, as an uncited claim is;
//! - so is one using a name or a number no cited step shows: a lesson steers how a question is gone
//!   about, and never carries a finding in;
//! - the same lesson twice, and a second lesson for one run, are refused;
//! - one that would pass the cap is not kept by cutting another: it waits.
//!
//! It does no I/O: the caller makes the call and writes what [`judge`] gives.

use crate::lesson::{Confidence, LESSONS_CAP, Lesson, lesson_id, line_of, usage_words, used};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The reviewer's system prompt.
pub const REVIEW: &str = include_str!("../prompts/review.md");

/// The most characters a lesson's cue may hold.
pub const CUE_CHARS: usize = 200;
/// The most characters a lesson's rule may hold: a rule and one clause of why.
pub const LESSON_CHARS: usize = 400;

/// Words a lesson may use though no step shows them: the product's own.
const OWN_WORDS: [&str; 5] = ["i", "codex", "harness", "system", "one"];
/// Names a lesson may use though no step shows them.
const OWN_NAMES: [&str; 1] = ["system one"];

/// A lookup a step made: a tool call from the run's set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup {
    pub tool: String,
    /// Its arguments, as the run wrote them.
    pub args: String,
    pub ran: bool,
    /// How many things it showed the run.
    pub showed: usize,
    /// Of those, how many a claim that stood cites.
    pub cited: usize,
}

/// One step of a run, as its review reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The id its row carries, such as `w12`: what a lesson cites.
    pub id: String,
    /// What it was, as the step list says it: "Looking into it (step 3)".
    pub words: String,
    /// Why, as the run gave it.
    pub why: String,
    pub lookup: Option<Lookup>,
}

impl Step {
    /// What the step shows: what it was, the lookup it made with what that showed, and why. A lesson
    /// that cites the step may use the names and numbers in these words, and no others. Its id is the
    /// row's own and shows nothing: a lesson may write the ids it cites, and that is all.
    pub fn shows(&self) -> String {
        let things = |n: usize| if n == 1 { "thing" } else { "things" };
        let what = match &self.lookup {
            None => self.words.clone(),
            Some(l) if !l.ran => format!("{}: {} {} did not run", self.words, l.tool, l.args),
            Some(l) if l.showed == 0 => format!(
                "{}: {} {} ran and showed nothing",
                self.words, l.tool, l.args
            ),
            Some(l) => format!(
                "{}: {} {} showed {} {}, {} of them cited by a claim that stood",
                self.words,
                l.tool,
                l.args,
                l.showed,
                things(l.showed),
                l.cited
            ),
        };
        format!("{what}. Why: {}", self.why.trim().trim_end_matches('.'))
    }

    /// The step's line in the review's prompt: its id, then what it shows.
    pub fn line(&self) -> String {
        format!("{} {}", self.id, self.shows())
    }
}

/// A delivered run as its review reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trail {
    pub run: String,
    /// The person's question.
    pub question: String,
    /// How the run went, in a sentence: its ending and what its check found.
    pub went: String,
    /// The steps it took, in the order taken.
    pub steps: Vec<Step>,
}

/// What the review is asked: the question, how the run went, its steps by id, and the lessons the
/// project already keeps with their use of the cap.
pub fn prompt(trail: &Trail, kept: &[Lesson]) -> String {
    let steps: Vec<String> = trail.steps.iter().map(Step::line).collect();
    let lessons = if kept.is_empty() {
        "(none yet)".to_string()
    } else {
        kept.iter().map(Lesson::line).collect::<Vec<_>>().join("\n")
    };
    format!(
        "The question: \"{}\"\nHow it went: {}\n\nThe steps (cite them by id):\n{}\n\n\
         Lessons already kept for this project ({}):\n{}\n\n\
         Answer none unless these steps show a rule worth keeping for the next question asked of this project.",
        trail.question.trim(),
        trail.went.trim(),
        steps.join("\n"),
        usage_words(used(kept)),
        lessons
    )
}

/// The shape the review answers in: none, or one lesson with the steps behind it.
pub fn schema() -> Value {
    json!({
        "type": "object",
        "required": ["entry"],
        "additionalProperties": false,
        "properties": {
            "entry": {"type": "string", "enum": ["none", "lesson"]},
            "cue": {"type": "string"},
            "lesson": {"type": "string"},
            "evidence": {"type": "array", "items": {"type": "string"}},
            "confidence": {"type": "string", "enum": ["low", "medium", "high"]}
        }
    })
}

/// What a review's answer came to, once checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// It answered none, the default: nothing is written.
    None,
    /// A lesson that passed every check and fits the cap.
    Kept(Lesson),
    /// A lesson that passed every check but would take the project's lessons past the cap, to
    /// `wanted` characters: it waits, and nothing is cut.
    Waiting { lesson: Lesson, wanted: usize },
    /// It was refused, with why in words: nothing is written.
    Refused(String),
}

/// Checks a review's answer for `trail` against the steps it cites and the lessons the project holds,
/// `kept` and `waiting`. No model is asked.
pub fn judge(reply: &Value, trail: &Trail, kept: &[Lesson], waiting: &[Lesson]) -> Verdict {
    let refused = |why: String| Verdict::Refused(why);
    match reply.get("entry").and_then(Value::as_str) {
        Some("none") => return Verdict::None,
        Some("lesson") => {}
        _ => return refused("the review did not answer in its form".into()),
    }
    let text_of = |key: &str| {
        reply
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let (cue, rule) = (text_of("cue"), text_of("lesson"));
    if cue.is_empty() || rule.is_empty() {
        return refused("a lesson needs a cue and a rule".into());
    }
    if cue.chars().count() > CUE_CHARS || rule.chars().count() > LESSON_CHARS {
        return refused("a lesson is a rule and one clause of why; this one is longer".into());
    }

    // The steps it cites, each once, in the order cited.
    let mut cited: Vec<&str> = Vec::new();
    for id in reply
        .get("evidence")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        if !cited.iter().any(|c| c.eq_ignore_ascii_case(id)) {
            cited.push(id);
        }
    }
    if cited.is_empty() {
        return refused("it cites no step; a lesson that cites no step is not kept".into());
    }
    let step_of = |id: &str| trail.steps.iter().find(|s| s.id.eq_ignore_ascii_case(id));
    let not_taken: Vec<&str> = cited
        .iter()
        .copied()
        .filter(|id| step_of(id).is_none())
        .collect();
    if !not_taken.is_empty() {
        return refused(format!(
            "it cites {}, which this run did not take",
            not_taken.join(", ")
        ));
    }
    let steps: Vec<&Step> = cited.iter().filter_map(|id| step_of(id)).collect();

    // A name or a number is the run's finding unless a cited step shows it. The ids of the steps cited
    // are the lesson's to write, and no step's id counts as a number it shows.
    let shown: Vec<String> = steps.iter().map(|s| s.shows()).collect();
    let shown_lower = shown.join("\n").to_lowercase();
    let shown_numbers: BTreeSet<String> = shown.iter().flat_map(|s| numbers_in(s)).collect();
    let own_id = |word: &str| {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        steps.iter().any(|s| s.id.eq_ignore_ascii_case(word))
    };
    let said = format!("{cue}. {rule}")
        .split_whitespace()
        .map(|w| if own_id(w) { "it" } else { w })
        .collect::<Vec<_>>()
        .join(" ");
    let mut unshown: Vec<String> = names_in(&said)
        .into_iter()
        .filter(|n| !shown_lower.contains(&n.to_lowercase()))
        .collect();
    unshown.extend(
        numbers_in(&said)
            .into_iter()
            .filter(|n| !shown_numbers.contains(n)),
    );
    if !unshown.is_empty() {
        let list: Vec<String> = unshown.iter().map(|n| format!("\"{n}\"")).collect();
        return refused(format!(
            "it uses {}, which no cited step shows",
            list.join(", ")
        ));
    }

    let lesson = Lesson {
        id: lesson_id(&cue, &rule),
        cue,
        lesson: rule,
        evidence: steps.iter().map(|s| s.id.clone()).collect(),
        confidence: reply
            .get("confidence")
            .and_then(Value::as_str)
            .and_then(Confidence::of)
            .unwrap_or_default(),
        run: trail.run.clone(),
    };
    let held = || kept.iter().chain(waiting);
    if held().any(|l| l.run == lesson.run) {
        return refused("this run already has its lesson; a run writes at most one".into());
    }
    if held().any(|l| l.id == lesson.id) {
        return refused("that lesson is already kept".into());
    }
    let line = line_of(&lesson.cue, &lesson.lesson).chars().count();
    let wanted = match used(kept) {
        0 => line,
        n => n + 1 + line,
    };
    if wanted > LESSONS_CAP {
        return Verdict::Waiting { lesson, wanted };
    }
    Verdict::Kept(lesson)
}

/// The names a text carries: quoted phrases, runs of capitalised words, and any word with a capital
/// past its sentence's first. The product's own words are not names.
pub fn names_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |name: String| {
        if !name.is_empty() && !out.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            out.push(name);
        }
    };
    // Quoted phrases, in straight or curly quotes.
    let mut quoted: Option<String> = None;
    for c in text.chars() {
        match (&mut quoted, c) {
            (None, '"' | '\u{201c}') => quoted = Some(String::new()),
            (Some(q), '"' | '\u{201d}') => {
                let phrase = q.trim();
                if (2..=80).contains(&phrase.chars().count()) {
                    push(phrase.to_string());
                }
                quoted = None;
            }
            (Some(q), c) => q.push(c),
            (None, _) => {}
        }
    }
    for name in cc_core::names_in(text) {
        if !OWN_NAMES.contains(&name.to_lowercase().as_str()) {
            push(name);
        }
    }
    let mut first = true;
    for raw in text.split_whitespace() {
        let word = raw
            .trim_matches(|c: char| !c.is_alphanumeric())
            .trim_end_matches("'s")
            .trim_end_matches("\u{2019}s");
        if !first
            && word.chars().any(char::is_uppercase)
            && !OWN_WORDS.contains(&word.to_lowercase().as_str())
        {
            push(word.to_string());
        }
        first = raw.ends_with(['.', '!', '?', ';', ':']);
    }
    out
}

/// The numbers a text carries, each as written: digits, with any commas or points between them.
pub fn numbers_in(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len()
            && (chars[i].is_ascii_digit()
                || (matches!(chars[i], ',' | '.')
                    && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
        {
            i += 1;
        }
        let number: String = chars[start..i].iter().collect();
        if !out.contains(&number) {
            out.push(number);
        }
    }
    out
}
