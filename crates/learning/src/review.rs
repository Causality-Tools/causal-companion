//! The review of a delivered run (S099): one structured call reads the run's steps and answers with a
//! lesson or with none, the default. What it answers is checked here, with no model, before anything
//! keeps it:
//!
//! - a lesson citing no step, or a step the run did not take, is refused, as an uncited claim is;
//! - so is one using a name or a number no cited step shows: a lesson steers how a question is gone
//!   about, and never carries a finding in. A name is shown only whole, as a number is: its words
//!   together among a cited step's words, never as part of a longer word. A word that opens a sentence
//!   with a capital is a name too, unless the lesson, a step's reason or the product's own words of a
//!   step write it in lower case and the run nowhere gives it a capital of its own ([`names_in`]);
//! - the same lesson twice, and a second lesson for one run, are refused. A run is known by the row it
//!   ended in, so two runs recorded under one id each have their own;
//! - one that would pass the cap is not kept by cutting another: it waits;
//! - one whose run had untrusted text in its context is kept in quarantine (S100): a project document,
//!   a web page or a tool's output may carry a planted instruction, and what the review reads, the
//!   steps' reasons, was written by a model that had read it. The review is never shown a quarantined
//!   lesson, so one cannot come back as a lesson learned from the person's words.
//!
//! It does no I/O: the caller makes the call and writes what [`judge`] gives.

use crate::lesson::{
    Confidence, LESSONS_CAP, Lesson, Untrusted, lesson_id, line_of, usage_words, used,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The reviewer's system prompt.
pub const REVIEW: &str = include_str!("../prompts/review.md");

/// The most characters a lesson's cue may hold.
pub const CUE_CHARS: usize = 200;
/// The most characters a lesson's rule may hold: a rule and one clause of why.
pub const LESSON_CHARS: usize = 400;

/// Words a lesson may use though no step shows them: the product's own.
const OWN_WORDS: [&str; 6] = ["i", "codex", "wiki", "harness", "system", "one"];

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
        self.told(true)
    }

    /// What the step did, with nothing of how the answer fared: what it was, the lookup it made with
    /// how many things that showed, and why. How many of those a claim that stood cites is the check's
    /// finding, a score by the lookup, and is left out: an improve pass's editors and its selector
    /// read this (S101).
    pub fn took(&self) -> String {
        self.told(false)
    }

    fn told(&self, stood: bool) -> String {
        let things = |n: usize| if n == 1 { "thing" } else { "things" };
        let what = match &self.lookup {
            None => self.words.clone(),
            Some(l) if !l.ran => format!("{}: {} {} did not run", self.words, l.tool, l.args),
            Some(l) if l.showed == 0 => format!(
                "{}: {} {} ran and showed nothing",
                self.words, l.tool, l.args
            ),
            Some(l) if stood => format!(
                "{}: {} {} showed {} {}, {} of them cited by a claim that stood",
                self.words,
                l.tool,
                l.args,
                l.showed,
                things(l.showed),
                l.cited
            ),
            Some(l) => format!(
                "{}: {} {} showed {} {}",
                self.words,
                l.tool,
                l.args,
                l.showed,
                things(l.showed)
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
    /// The id of the row the run ended in, its outcome's, such as `w57`: what tells this run from
    /// another recorded under the same id.
    pub outcome: String,
    /// The person's question.
    pub question: String,
    /// How the run went, in a sentence: its ending and what its check found.
    pub went: String,
    /// The steps it took, in the order taken.
    pub steps: Vec<Step>,
    /// The untrusted text the run had in its context, each kind once, in order (S100). Empty: it read
    /// only the person's own words, and its lesson is not quarantined.
    pub beside: Vec<Untrusted>,
}

/// What the review is asked: the question, how the run went, its steps by id, and the lessons the
/// project already keeps with their use of the cap. A lesson in quarantine is counted in that use and
/// never shown: it reaches no model until the person keeps it.
pub fn prompt(trail: &Trail, kept: &[Lesson]) -> String {
    let steps: Vec<String> = trail.steps.iter().map(Step::line).collect();
    let shown: Vec<String> = kept
        .iter()
        .filter(|l| !l.quarantined)
        .map(Lesson::line)
        .collect();
    let mut lessons = match shown.is_empty() {
        true => "(none yet)".to_string(),
        false => shown.join("\n"),
    };
    match kept.len() - shown.len() {
        0 => {}
        1 => lessons.push_str("\n(1 more waits for the person's review and is not shown.)"),
        n => lessons.push_str(&format!(
            "\n({n} more wait for the person's review and are not shown.)"
        )),
    }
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

/// Checks a review's answer for `trail` against the steps it cites and the lessons the project holds:
/// `kept`, those the cap counts, and `waiting`, the rest (past the cap, or archived at the person's
/// review). No model is asked. A lesson that stands is in quarantine when the run had untrusted text in
/// its context.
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

    // A name or a number is the run's finding unless a cited step shows it, whole: a name's words
    // together among the step's words, a number as written. The ids of the steps cited are the lesson's
    // to write, and no step's id counts as a number it shows.
    let shown: Vec<String> = steps.iter().map(|s| s.shows()).collect();
    let shown_words: Vec<Vec<String>> = shown.iter().map(|s| lower_words(s)).collect();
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
    let written = Written::of(trail, &said);
    let mut unshown: Vec<String> = names_in(&said, |word| written.ordinary(word))
        .into_iter()
        .filter(|n| !shown_words.iter().any(|step| holds(step, n)))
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
        outcome: trail.outcome.clone(),
        beside: trail.beside.clone(),
        quarantined: !trail.beside.is_empty(),
        unrecorded: false,
    };
    let held = || kept.iter().chain(waiting);
    if held().any(|l| l.outcome == lesson.outcome) {
        return refused("this run already has its lesson; a run writes at most one".into());
    }
    if kept.iter().any(|l| l.id == lesson.id) {
        return refused("that lesson is already kept".into());
    }
    if waiting.iter().any(|l| l.id == lesson.id) {
        return refused(
            "the project already holds that lesson, waiting or discarded at review".into(),
        );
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

/// A text's words: its runs of letters and digits, as written.
fn words_of(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

fn lower_words(text: &str) -> Vec<String> {
    words_of(text).map(str::to_lowercase).collect()
}

/// Whether `words`, a step's in lower case, hold `name` whole: its words together and in order, none
/// of them part of a longer word.
fn holds(words: &[String], name: &str) -> bool {
    let name = lower_words(name);
    name.is_empty() || words.windows(name.len()).any(|w| w == name.as_slice())
}

/// A text's words between its spaces, in turn: each as written, then without the marks around it or
/// its possessive, and whether it opens a sentence (the text's first word, or the first after `.`,
/// `!`, `?`, `;` or `:`).
fn sentence_words(text: &str) -> Vec<(&str, &str, bool)> {
    let mut opens = true;
    text.split_whitespace()
        .map(|raw| {
            let word = raw
                .trim_matches(|c: char| !c.is_alphanumeric())
                .trim_end_matches("'s")
                .trim_end_matches("\u{2019}s");
            let opened = opens;
            opens = raw.ends_with(['.', '!', '?', ';', ':']) || (opens && word.is_empty());
            (raw, word, opened)
        })
        .collect()
}

fn has_capital(word: &str) -> bool {
    word.chars().any(char::is_uppercase)
}

/// How a run and a lesson write their words: what tells a word that has its capital only for opening
/// a sentence from a name that opens one.
struct Written {
    /// The words written wholly in lower case by the lesson itself, by the steps' reasons, or in what
    /// the product says of the run and its steps. The question and the lookups' arguments are not
    /// read for them: a person, or a search, may write a name without its capital.
    lower: BTreeSet<String>,
    /// The words the run writes with a capital that no sentence's opening gave them, in lower case:
    /// any in a lookup's arguments, and in the question and the steps' reasons any past a sentence's
    /// first. The names of the steps themselves ("Planning") are the product's, and are not among
    /// them.
    capital: BTreeSet<String>,
}

impl Written {
    /// What `trail`, every step of it, and the lesson's own words `said` write.
    fn of(trail: &Trail, said: &str) -> Self {
        let mut lower: BTreeSet<String> = BTreeSet::new();
        let mut capital: BTreeSet<String> = BTreeSet::new();
        let mut plain = |text: &str| {
            lower.extend(
                words_of(text)
                    .filter(|w| !has_capital(w))
                    .map(str::to_string),
            );
        };
        plain(said);
        plain(&trail.went);
        for step in &trail.steps {
            // What the step shows, its lookup's arguments apart.
            let mut step = step.clone();
            if let Some(lookup) = &mut step.lookup {
                capital.extend(
                    words_of(&lookup.args)
                        .filter(|w| has_capital(w))
                        .map(str::to_lowercase),
                );
                lookup.args.clear();
            }
            plain(&step.shows());
        }
        for text in std::iter::once(trail.question.as_str())
            .chain(trail.steps.iter().map(|s| s.why.as_str()))
        {
            for (_, word, opens) in sentence_words(text) {
                capital.extend(
                    words_of(word)
                        .skip(usize::from(opens))
                        .filter(|w| has_capital(w))
                        .map(str::to_lowercase),
                );
            }
        }
        Self { lower, capital }
    }

    /// Whether `word`, which opens a sentence with a capital, is an ordinary word there: only its
    /// first letter is a capital, it is written in lower case too (by the lesson, a step's reason or
    /// the product's own words of a step), and the run nowhere gives it a capital of its own. Any
    /// other is taken as a name.
    fn ordinary(&self, word: &str) -> bool {
        let mut parts = words_of(word);
        let Some(first) = parts.next() else {
            return true;
        };
        let lower = first.to_lowercase();
        !first.chars().skip(1).any(char::is_uppercase)
            && self.lower.contains(&lower)
            && !self.capital.contains(&lower)
            && parts.all(|p| !has_capital(p))
    }
}

/// The names a text carries: quoted phrases, runs of words with a capital, and any word with a
/// capital. A word that opens a sentence may have its capital for that alone: it is a name unless
/// `ordinary` says it is such a word. The product's own words are not names.
pub fn names_in(text: &str, ordinary: impl Fn(&str) -> bool) -> Vec<String> {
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
    // Words with a capital, and the runs of them: a run ends where a phrase does.
    let mut runs: Vec<String> = Vec::new();
    let mut singles: Vec<&str> = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    let mut end_run = |run: &mut Vec<&str>| {
        if run.len() > 1 {
            runs.push(run.join(" "));
        }
        run.clear();
    };
    for (raw, word, opens) in sentence_words(text) {
        if has_capital(word)
            && !OWN_WORDS.contains(&word.to_lowercase().as_str())
            && !(opens && ordinary(word))
        {
            singles.push(word);
            run.push(word);
        } else {
            end_run(&mut run);
        }
        if raw.ends_with([',', '.', ';', ':', '!', '?', ')']) {
            end_run(&mut run);
        }
    }
    end_run(&mut run);
    for name in runs {
        push(name);
    }
    for name in singles {
        push(name.to_string());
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
