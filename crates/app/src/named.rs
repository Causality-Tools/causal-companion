//! Whether the person's own words ask for a file to be changed (S402, ADR 0132): code binds the yes,
//! never a model. A file is changed with no ask only when the task, as the person put it, names it in a
//! clause that ties a change to it, and every sentence naming it is a plain request. Anything it cannot
//! bind asks, as any other change does, so it errs towards asking: a phrasing it does not know is put to
//! the person.
//!
//! - **A clause** runs between punctuation (`, ; : ! ?`, a full stop before a space, a new line) and the
//!   joining words ([`JOINS`]): "read A and edit B" is two.
//! - **It names the file and no other**: a clause naming two files ties the change to neither.
//! - **Its sentence is a plain request**: no negation ([`NOT`]) anywhere in it, so "don't read or
//!   change B" asks; no condition or ask for leave ([`HOLD`]), so "ask me before you change B" asks;
//!   and no question, so "who edited B?" asks. Only a change word's bare form asks for a change.
//! - **A change word governs the name** ([`CHANGES`]): directly ("edit B", "update the file B"), or
//!   through a place in it ("add a line at the end of B", "put a note in B"), "to B" only after a
//!   word that adds ("append the totals to B"). Between the word and the place, no other place or
//!   source is named ("write a reply to the note in B" is about B, not into it).
//! - **Quoted words are what is to be written**, not words of the request: a span in double quotes
//!   is read as one word ([`QUOTED`]), so the "not" or "from" in `add "do not park from noon" to B`
//!   neither withholds nor points elsewhere. A quote that names a file still names it.
//! - **Deleting is never bound**: it is no change word, and a deletion is asked on its own.

use crate::work::{file_names_in, names_for, names_it};

/// The words that tie a change to the file they govern, each with its forms.
const CHANGES: &[&str] = &[
    "edit",
    "change",
    "update",
    "fix",
    "correct",
    "amend",
    "revise",
    "rewrite",
    "replace",
    "add",
    "append",
    "insert",
    "put",
    "write",
    "save",
    "fill",
    "tidy",
    "reformat",
    "format",
    "shorten",
    "tighten",
    "expand",
    "improve",
    "adjust",
    "modify",
    "polish",
    "restructure",
    "reorder",
    "record",
    "create",
    "make",
];

/// The change words after which "to B" is the place the change goes.
const ADDS: &[&str] = &["add", "append", "insert", "save", "apply", "attach"];

/// Words that end a clause.
const JOINS: &[&str] = &[
    "and", "then", "but", "or", "also", "while", "after", "before", "once", "because", "if",
    "unless", "when", "so", "though", "although", "whereas",
];

/// Words that make a sentence a condition, a question of leave or a request to be asked: it binds
/// nothing, and the person is asked.
const HOLD: &[&str] = &[
    "if",
    "unless",
    "before",
    "after",
    "when",
    "whenever",
    "once",
    "until",
    "whether",
    "ask",
    "check",
    "confirm",
    "permission",
    "approve",
    "approval",
    "allowed",
    "may",
    "might",
    "could",
    "should",
    "would",
    "can",
    "shall",
    "maybe",
    "perhaps",
];

/// Words that open a question.
const QUESTION: &[&str] = &[
    "who", "what", "which", "where", "why", "how", "do", "does", "did", "is", "are", "was", "were",
    "has", "have", "had", "will",
];

/// Words that turn a clause's change away from its file.
const NOT: &[&str] = &[
    "not", "no", "never", "dont", "don't", "without", "nor", "avoid", "leave", "except", "keep",
    "cannot", "neither",
];

/// Words between a change word and the place it names that say the place belongs to something else:
/// another place, a source, or what is answered.
const ELSEWHERE: &[&str] = &[
    "to",
    "into",
    "in",
    "on",
    "onto",
    "from",
    "of",
    "with",
    "using",
    "by",
    "via",
    "per",
    "like",
    "than",
    "based",
    "according",
    "following",
];

/// Words that may stand between a change word and the file it governs directly.
const ARTICLES: &[&str] = &[
    "the", "my", "our", "your", "this", "that", "file", "document", "sheet", "workbook", "deck",
];

/// The places within a file a change can go: "in B", "into B", "at the end of B".
const IN: &[&str] = &["in", "into", "inside", "within", "at"];
const PARTS: &[&str] = &[
    "end",
    "start",
    "top",
    "bottom",
    "beginning",
    "foot",
    "head",
    "body",
    "text",
    "middle",
];

/// Whether `word`, lower case, is `stem` or one of its forms.
/// Only the bare word asks for a change: "edited", "updates" and "changing" tell of one.
fn is_form(word: &str, stem: &str) -> bool {
    word == stem
}

fn is_change(word: &str) -> bool {
    CHANGES.iter().any(|s| is_form(word, s))
}

fn adds(word: &str) -> bool {
    ADDS.iter().any(|s| is_form(word, s))
}

fn denies(word: &str) -> bool {
    NOT.contains(&word) || word.ends_with("n't")
}

/// The word a quoted span is read as: in no list, so it neither changes, joins, holds nor points.
const QUOTED: &str = "quoted";

/// `task` with each span in double quotes (straight or curly) read as the one word [`QUOTED`]: the
/// words to be written, which say nothing of the request. A quote naming a file is kept, as is an
/// unclosed one. Single quotes are left, as they are also apostrophes.
fn quotes_as_content(task: &str) -> String {
    let mut out = String::new();
    let mut rest = task;
    // Byte offsets, each quote mark stepped over by its own length: a curly one is three bytes.
    while let Some(open) = rest.find(['"', '“']) {
        let start = open + rest[open..].chars().next().map_or(1, char::len_utf8);
        let Some(len) = rest[start..].find(['"', '”']) else {
            break;
        };
        let shut = start + len;
        let end = shut + rest[shut..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&rest[..open]);
        if file_names_in(&rest[start..shut]).is_empty() {
            out.push_str(QUOTED);
        } else {
            out.push_str(&rest[open..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// The task's clauses, in lower case, curly quotes made straight.
fn clauses(task: &str) -> Vec<String> {
    let task = task.to_lowercase().replace(['’', '‘'], "'");
    let mut out = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    let mut end = |words: &mut Vec<&str>| {
        if !words.is_empty() {
            out.push(words.join(" "));
            words.clear();
        }
    };
    for line in task.lines() {
        for raw in line.split_whitespace() {
            // A full stop ends a clause only at a word's end: "plan.md" stays one word.
            let ends = raw.ends_with([',', ';', ':', '!', '?', '.']);
            let word = raw.trim_end_matches([',', ';', ':', '!', '?', '.']);
            let bare = word.trim_matches(|c: char| "\"'“”()[]".contains(c));
            if JOINS.contains(&bare) {
                end(&mut words);
                continue;
            }
            if !word.is_empty() {
                words.push(word);
            }
            if ends {
                end(&mut words);
            }
        }
        end(&mut words);
    }
    out
}

/// The task's sentences, in lower case, each with whether it ends in a question mark: they end at
/// `. ! ? ;` before a space or the end, and at a new line.
fn sentences(task: &str) -> Vec<(String, bool)> {
    let task = task.to_lowercase().replace(['’', '‘'], "'");
    let mut out = Vec::new();
    for line in task.lines() {
        let mut current: Vec<&str> = Vec::new();
        for word in line.split_whitespace() {
            current.push(word);
            if word.ends_with(['.', '!', '?', ';']) {
                out.push((current.join(" "), word.ends_with('?')));
                current.clear();
            }
        }
        if !current.is_empty() {
            out.push((current.join(" "), false));
        }
    }
    out
}

/// Whether a sentence is a plain request: no negation, no condition or question of leave, and no
/// question.
fn plain(sentence: &str, asked: bool) -> bool {
    let words: Vec<&str> = sentence
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !(c.is_alphanumeric() || c == '\'')))
        .collect();
    !asked
        && !words.first().is_some_and(|w| QUESTION.contains(w))
        && !words.iter().any(|w| denies(w) || HOLD.contains(w))
}

/// Whether `task`, the person's own words, ties a change to the file at `shown` (ADR 0132): every
/// sentence that names it is a plain request, and in one of them a clause names it and no other
/// file, and a change word in it governs the name.
pub(crate) fn bound(task: &str, shown: &str) -> bool {
    let task = quotes_as_content(task);
    let task = task.as_str();
    let shown_l = shown.trim_start_matches("./").to_lowercase();
    let said: Vec<(String, bool)> = sentences(task)
        .into_iter()
        .filter(|(s, _)| !names_for(s, shown).is_empty())
        .collect();
    if said.is_empty() || said.iter().any(|(s, asked)| !plain(s, *asked)) {
        return false;
    }
    let naming: Vec<Vec<String>> = said
        .iter()
        .flat_map(|(s, _)| clauses(s))
        .filter(|clause| !names_for(clause, shown).is_empty())
        .map(|clause| {
            clause
                .split_whitespace()
                .map(|w| {
                    w.trim_matches(|c: char| "\"'“”()[]".contains(c))
                        .to_string()
                })
                .collect()
        })
        .collect();
    let alone = |words: &[String]| {
        !words.iter().any(|w| {
            file_names_in(w)
                .iter()
                .any(|n| !names_it(&n.trim_start_matches("./").to_lowercase(), &shown_l))
        })
    };
    !naming.iter().any(|words| words.iter().any(|w| denies(w)))
        && naming
            .iter()
            .any(|words| alone(words) && governed(words, &shown_l))
}

/// Whether a change word governs the file at `shown` among `words`, one clause's.
fn governed(words: &[String], shown: &str) -> bool {
    let Some(at) = place_of(words, shown) else {
        return false;
    };
    (0..at).filter(|&v| is_change(&words[v])).any(|v| {
        let between = &words[v + 1..at];
        // Directly: "edit B", "update the file B".
        if between.iter().all(|w| ARTICLES.contains(&w.as_str())) {
            return true;
        }
        // Through a place in it: the last words before the name say where, and nothing before them
        // names another place or a source.
        let mut k = between.len();
        while k > 0 && ARTICLES.contains(&between[k - 1].as_str()) {
            k -= 1;
        }
        let place = match k {
            0 => return false,
            _ => &between[..k],
        };
        let last = place[place.len() - 1].as_str();
        let starts = if IN.contains(&last) || (last == "to" || last == "onto") && adds(&words[v]) {
            place.len() - 1
        } else if last == "of"
            && place.len() >= 2
            && PARTS.contains(&place[place.len() - 2].as_str())
        {
            // "at the end of B": back to the word that opens the place.
            let mut s = place.len() - 2;
            while s > 0 && ARTICLES.contains(&place[s - 1].as_str()) {
                s -= 1;
            }
            if s > 0 && IN.contains(&place[s - 1].as_str()) {
                s -= 1;
            }
            s
        } else {
            return false;
        };
        !place[..starts]
            .iter()
            .any(|w| ELSEWHERE.contains(&w.as_str()))
    })
}

/// The index among `words` of the word that starts the name of the file at `shown`.
fn place_of(words: &[String], shown: &str) -> Option<usize> {
    if let Some(at) = words.iter().position(|w| {
        names_it(
            &w.trim_end_matches('.')
                .trim_start_matches("./")
                .to_lowercase(),
            shown,
        )
    }) {
        return Some(at);
    }
    // A name with spaces in it: the words before where it starts.
    let last = shown.rsplit('/').next().unwrap_or(shown);
    let clause = words.join(" ");
    let found = clause.find(last)?;
    Some(clause[..found].split_whitespace().count())
}
