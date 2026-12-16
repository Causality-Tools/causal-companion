//! The statements of a text, cut by code (S426): what the causes step asks System One about.
//!
//! - **A statement says one thing**: a sentence, or a clause of one where a word that joins two
//!   ("because", "so", "which led to", a semicolon, "and" before a clause of its own) parts them. A
//!   piece of one or two words stays with what it was cut from.
//! - **A table's row is one statement**, its figures read with the names of their columns, as a cell
//!   alone means nothing; a log's row is its one long entry.
//! - **The phrases of a statement** are the runs of words a cause or its result may be named by, for
//!   a statement that says both ("the strike delayed the deliveries").
//!
//! Pure, with no word of any model. The rules were proven on invented documents, and the golden test
//! holds this port to the output they were proven with: a change to a rule is a change to what the
//! decision model is asked, so it is measured, not only tested.

use std::ops::Range;

/// A statement: where its words lie, in characters of the text, and the words it is asked with. The
/// two differ only for a table's row, whose words name its columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub start: usize,
    pub end: usize,
    pub words: String,
}

/// The fewest words either side of a join for it to part two statements.
const SIDE_WORDS_LEAST: usize = 3;
/// The fewest words of a statement.
const WORDS_LEAST: usize = 2;
/// The words from which a table's cell is an entry, not a figure or a name.
const ENTRY_WORDS: usize = 5;
/// The most phrases of one statement: with none, they fit one choice of 255 options.
pub const PHRASES_MOST: usize = 250;
/// Up to this many words every run of them is a phrase; past it, only those cut at a small word.
const EVERY_RUN_WORDS: usize = 20;
/// The most words of a phrase.
const PHRASE_WORDS: usize = 16;

/// Words that part two statements, after an optional comma: the longest first.
const JOINS: &[&str] = &[
    "because of",
    "because",
    "which led to",
    "which meant that",
    "which meant",
    "which is why",
    "as a result of",
    "owing to",
    "due to",
    "so that",
];
/// Words before "due to" that make it part of what is said ("was due to frost").
const NOT_BEFORE_DUE: &[&str] = &["was ", "is ", "are ", "were "];
/// Words that part two statements only straight after a comma or a semicolon.
const JOINS_AFTER_A_BREAK: &[&str] = &[
    "so",
    "therefore",
    "consequently",
    "hence",
    "thus",
    "and so",
    "but",
];
/// "and" before one of these and a word more opens a clause of its own.
const WHO: &[&str] = &[
    "we", "she", "he", "they", "it", "I", "you", "nobody", "no one", "everyone",
];
/// "and" before one of these, a few words and one of [`DOES`] does too.
const WHAT: &[&str] = &[
    "the", "a", "an", "my", "our", "his", "her", "their", "its", "your", "this", "that", "no",
];
const DOES: &[&str] = &[
    "was", "were", "is", "are", "had", "has", "have", "did", "does", "will", "would", "could",
    "cannot", "can", "went", "got", "came", "lost", "failed", "fell", "rose", "left", "ran",
    "stopped", "started", "closed", "broke",
];
/// How many words may stand between a clause's first word and what it does.
const BEFORE_DOES: usize = 4;

/// The names of a letter's and a page's head lines: they say nothing that happened.
const HEADS: &[&str] = &[
    "from",
    "to",
    "cc",
    "date",
    "subject",
    "message-id",
    "mime-version",
    "in-reply-to",
    "reference",
    "editor",
    "site",
    "signed",
    "present",
    "apologies",
    "attendees",
];

/// Words whose full stop ends no sentence.
const SHORTENED: &[&str] = &["Mr", "Mrs", "Ms", "Dr", "Ltd", "No", "St"];

const DAYS_AND_MONTHS: &[&str] = &[
    "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun", "Jan", "Feb", "Mar", "Apr", "May", "Jun",
    "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// How many runs of letters and digits there are.
fn word_count(s: &[char]) -> usize {
    let mut n = 0;
    let mut inside = false;
    for c in s {
        let w = word_char(*c);
        n += usize::from(w && !inside);
        inside = w;
    }
    n
}

fn trimmed(s: &[char], r: Range<usize>, out: impl Fn(char) -> bool) -> Range<usize> {
    let (mut a, mut b) = (r.start, r.end);
    while a < b && out(s[a]) {
        a += 1;
    }
    while b > a && out(s[b - 1]) {
        b -= 1;
    }
    a..b
}

fn string(s: &[char]) -> String {
    s.iter().collect()
}

/// The end of the run of space at `at`; `at` itself where there is none.
fn past_space(s: &[char], mut at: usize) -> usize {
    while s.get(at).is_some_and(|c| c.is_whitespace()) {
        at += 1;
    }
    at
}

/// The end of the run of letters and digits at `at`.
fn past_word(s: &[char], mut at: usize) -> usize {
    while s.get(at).is_some_and(|c| word_char(*c)) {
        at += 1;
    }
    at
}

/// Whether `words` stand at `at`, in any case or only as written.
fn stands(s: &[char], at: usize, words: &str, any_case: bool) -> bool {
    let mut i = at;
    for w in words.chars() {
        match s.get(i) {
            Some(c) if *c == w || (any_case && c.eq_ignore_ascii_case(&w)) => i += 1,
            _ => return false,
        }
    }
    true
}

/// `words` at `at` and space after them: where that space ends.
fn then_space(s: &[char], at: usize, words: &str) -> Option<usize> {
    if !stands(s, at, words, true) {
        return None;
    }
    let end = at + words.chars().count();
    let past = past_space(s, end);
    (past > end).then_some(past)
}

/// The statements of `text`, in order.
pub fn statements(text: &str) -> Vec<Statement> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut columns: Option<Vec<String>> = None;
    let mut from = 0;
    for line in chars.split(|c| *c == '\n') {
        let at = trimmed(line, 0..line.len(), char::is_whitespace);
        let (off, s) = (from + at.start, &line[at.clone()]);
        from += line.len() + 1;
        if s.is_empty() {
            columns = None;
            continue;
        }
        let ruled = s
            .iter()
            .all(|c| matches!(c, '|' | '-' | ':') || c.is_whitespace());
        if ruled || heads(s) {
            continue;
        }
        if s[0] != '|' {
            sentence_statements(s, off, &mut out);
            continue;
        }
        let cells = cells(s);
        let said: Vec<String> = cells
            .iter()
            .map(|c| string(&s[trimmed(s, c.clone(), char::is_whitespace)]))
            .collect();
        let Some(names) = &columns else {
            columns = Some(said);
            continue;
        };
        if let Some(i) = entry_of(&said) {
            let c = cells[i].clone();
            sentence_statements(&s[c.clone()], off + c.start, &mut out);
        } else if let (Some(first), Some(last)) = (cells.first(), cells.last()) {
            let words = if names.len() == said.len() {
                let named = names
                    .iter()
                    .zip(&said)
                    .skip(1)
                    .map(|(n, x)| format!("{n}: {x}"));
                std::iter::once(said[0].clone())
                    .chain(named)
                    .collect::<Vec<String>>()
            } else {
                said
            };
            let row = trimmed(s, first.start..last.end, char::is_whitespace);
            out.push(Statement {
                start: off + row.start,
                end: off + row.end,
                words: words.join("; "),
            });
        }
    }
    out
}

/// Whether a line is one of a letter's or a page's head lines.
fn heads(s: &[char]) -> bool {
    let Some(colon) = s.iter().position(|c| *c == ':') else {
        return false;
    };
    let name = string(&s[..colon]).to_lowercase();
    HEADS.contains(&name.as_str())
        || name
            .strip_prefix("content-")
            .is_some_and(|r| !r.is_empty() && r.chars().all(|c| word_char(c) || c == '-'))
}

/// A row's cells that say anything, between its bars.
fn cells(s: &[char]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut a = 0;
    while a < s.len() {
        let b = s[a..]
            .iter()
            .position(|c| *c == '|')
            .map_or(s.len(), |n| a + n);
        if s[a..b].iter().any(|c| !c.is_whitespace()) {
            out.push(a..b);
        }
        a = b + 1;
    }
    out
}

/// The one long entry of a log's row, where its other cells hold no figure but a date or a time of
/// day beside a day: the row's entry then says it all.
fn entry_of(cells: &[String]) -> Option<usize> {
    let chars: Vec<Vec<char>> = cells.iter().map(|c| c.chars().collect()).collect();
    let mut long = (0..cells.len()).filter(|i| word_count(&chars[*i]) >= ENTRY_WORDS);
    let one = long.next().filter(|_| long.next().is_none())?;
    let others = |i: &usize| *i != one;
    let figure = (0..cells.len())
        .filter(others)
        .any(|i| cells[i].chars().any(char::is_numeric) && !dated(&chars[i]));
    (!figure).then_some(one)
}

fn dated(s: &[char]) -> bool {
    (0..s.len()).any(|i| {
        let year = stands(s, i, "20", false)
            && s.len() >= i + 4
            && s[i + 2..i + 4].iter().all(|c| c.is_numeric());
        let opens = i == 0 || !word_char(s[i - 1]);
        year || (opens && DAYS_AND_MONTHS.iter().any(|d| stands(s, i, d, false)))
    })
}

/// The statements of one line or one cell, whose first character is at `off` of the text.
fn sentence_statements(s: &[char], off: usize, out: &mut Vec<Statement>) {
    let mut a = 0;
    while a < s.len() {
        let b = sentence_end(s, a);
        let t = &s[a..b];
        for (x, y) in clauses(t) {
            let marks = |c: char| matches!(c, ' ' | '#' | '|' | '-' | '*' | '•');
            let mut r = trimmed(t, x..y, marks);
            r.start = past_number(t, r.clone());
            while r.end > r.start && matches!(t[r.end - 1], ' ' | '.') {
                r.end -= 1;
            }
            let u = &t[r.clone()];
            let letters = u
                .windows(2)
                .any(|w| w.iter().all(char::is_ascii_alphabetic));
            if word_count(u) < WORDS_LEAST || !letters {
                continue;
            }
            out.push(Statement {
                start: off + a + r.start,
                end: off + a + r.end,
                words: string(u),
            });
        }
        a = b;
    }
}

/// Past a list's number at the start of `r` ("3. ", "(2) "), or its start where there is none.
fn past_number(t: &[char], r: Range<usize>) -> usize {
    let mut i = r.start + usize::from(t.get(r.start) == Some(&'('));
    let digits = i;
    while i < r.end && t[i].is_numeric() {
        i += 1;
    }
    if i == digits || i >= r.end || !matches!(t[i], '.' | ')') {
        return r.start;
    }
    let past = past_space(&t[..r.end], i + 1);
    if past > i + 1 { past } else { r.start }
}

/// Where the sentence that starts at `a` ends: at a full stop, "!" or "?" before a word in capitals
/// or the line's end, never at a shortened word's stop.
fn sentence_end(s: &[char], a: usize) -> usize {
    for p in a + 1..s.len() {
        if !matches!(s[p], '.' | '!' | '?') || shortened(&s[..p]) {
            continue;
        }
        let next = past_space(s, p + 1);
        let opens = next > p + 1
            && (s.get(next)).is_some_and(|c| c.is_ascii_uppercase() || matches!(c, '#' | '|'));
        if next == s.len() || opens {
            return p + 1;
        }
    }
    s.len()
}

fn shortened(before: &[char]) -> bool {
    SHORTENED.iter().any(|w| {
        let n = w.len();
        before.len() >= n
            && stands(before, before.len() - n, w, false)
            && (before.len() == n || !word_char(before[before.len() - n - 1]))
    })
}

/// The clauses of a sentence, as they are parted.
fn clauses(t: &[char]) -> Vec<(usize, usize)> {
    let mut joins = every(t, join_at);
    joins.extend(every(t, and_at));
    joins.sort_by_key(|(a, _)| *a);
    let mut out = Vec::new();
    let mut from = 0;
    for (a, b) in joins {
        if a < from
            || word_count(&t[from..a]) < SIDE_WORDS_LEAST
            || word_count(&t[b..]) < SIDE_WORDS_LEAST
        {
            continue;
        }
        out.push((from, a));
        from = b;
    }
    out.push((from, t.len()));
    out
}

/// Every join `at` finds, left to right, none inside another.
fn every(t: &[char], at: impl Fn(&[char], usize) -> Option<usize>) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        match at(t, i) {
            Some(b) => {
                out.push((i, b));
                i = b;
            }
            None => i += 1,
        }
    }
    out
}

/// A join that starts at `i`: where it ends.
fn join_at(t: &[char], i: usize) -> Option<usize> {
    let comma = t[i] == ',';
    let spaced = past_space(t, i + usize::from(comma));
    if spaced > i + usize::from(comma) {
        for j in JOINS {
            let told = *j == "due to"
                && NOT_BEFORE_DUE
                    .iter()
                    .any(|w| spaced >= w.len() && stands(t, spaced - w.len(), w, true));
            if !told && let Some(b) = then_space(t, spaced, j) {
                return Some(b);
            }
        }
    }
    let after = past_space(t, i + 1);
    if after == i + 1 {
        return None;
    }
    if matches!(t[i], ',' | ';') {
        for j in JOINS_AFTER_A_BREAK {
            if let Some(b) = then_space(t, after, j) {
                return Some(b);
            }
        }
    }
    match t[i] {
        ';' => Some(then_space(t, after, "and").unwrap_or(after)),
        ':' if t.get(after).is_some_and(char::is_ascii_alphabetic) => Some(after),
        ',' => {
            let b = then_space(t, after, "and")?;
            let word = &t[b..past_word(t, b)];
            let first = word.first()?;
            let clause = first.is_ascii_alphabetic()
                && (word.len() > 1 || matches!(first.to_ascii_lowercase(), 'a' | 'i'));
            clause.then_some(b)
        }
        _ => None,
    }
}

/// A plain "and" at `i` that opens a clause of its own: where it ends.
fn and_at(t: &[char], i: usize) -> Option<usize> {
    let a = past_space(t, i);
    if a == i || !stands(t, a, "and", false) {
        return None;
    }
    let b = past_space(t, a + 3);
    if b == a + 3 {
        return None;
    }
    let spaced = |end: usize| Some(past_space(t, end)).filter(|p| *p > end);
    let who = WHO.iter().any(|w| {
        stands(t, b, w, false)
            && spaced(b + w.chars().count())
                .is_some_and(|p| t.get(p).is_some_and(|c| word_char(*c)))
    });
    if who {
        return Some(b);
    }
    let end = past_word(t, b);
    let word = string(&t[b..end]);
    let named = t.get(b).is_some_and(char::is_ascii_uppercase) && end > b + 1;
    if !named && !WHAT.contains(&word.as_str()) {
        return None;
    }
    let mut at = spaced(end)?;
    for _ in 0..=BEFORE_DOES {
        if DOES.contains(&string(&t[at..past_word(t, at)]).as_str()) {
            return Some(b);
        }
        let mut e = at;
        while t
            .get(e)
            .is_some_and(|c| word_char(*c) || matches!(c, '\'' | '’' | '-'))
        {
            e += 1;
        }
        if e == at {
            return None;
        }
        at = spaced(e)?;
    }
    None
}

/// Words a phrase may be cut at.
const SMALL: &[&str] = &[
    "and", "or", "but", "by", "of", "in", "on", "at", "to", "for", "from", "with", "that", "which",
    "who", "before", "after", "until", "because", "so", "as", "if", "when", "while", "into",
    "around", "above", "down", "was", "were", "is", "are", "has", "have", "had", "will", "would",
    "cannot", "could", "be", "been", "being", "not", "must", "may", "still", "now",
];
/// Words no phrase starts with.
const NEVER_FIRST: &[&str] = &[
    "of", "in", "on", "at", "to", "for", "with", "from", "and", "or", "but", "by", "that", "which",
    "who", "so", "as", "if", "when", "while", "to", "be", "been", "into",
];
/// Words no phrase ends with.
const NEVER_LAST: &[&str] = &[
    "and", "or", "but", "by", "of", "in", "on", "at", "to", "for", "from", "with", "that", "which",
    "who", "before", "after", "until", "because", "so", "as", "if", "when", "while", "into",
    "around", "above", "down", "was", "were", "is", "are", "has", "have", "had", "will", "would",
    "could", "be", "been", "being", "the", "a", "an", "its", "his", "her", "their", "must", "may",
    "not", "cannot",
];

/// The phrases of a statement a cause or its result may be named by, the shortest first.
pub fn phrases(statement: &str) -> Vec<String> {
    let s: Vec<char> = statement.chars().collect();
    let ws = phrase_words(&s);
    let Some(last) = ws.len().checked_sub(1) else {
        return Vec::new();
    };
    let low: Vec<String> = ws
        .iter()
        .map(|w| string(&s[w.clone()]).to_lowercase())
        .collect();
    let small = |i: usize| SMALL.contains(&low[i].as_str());
    let cut = |i: &usize| {
        *i == 0
            || small(*i)
            || small(*i - 1)
            || s[ws[*i - 1].end..ws[*i].start]
                .iter()
                .any(|c| matches!(c, ',' | ';' | ':' | '(' | ')'))
    };
    let every = ws.len() <= EVERY_RUN_WORDS;
    let first: Vec<usize> = (0..ws.len())
        .filter(|i| (every || cut(i)) && !NEVER_FIRST.contains(&low[*i].as_str()))
        .collect();
    let ends: Vec<usize> = (0..ws.len())
        .filter(|i| every || *i == last || cut(&(i + 1)))
        .collect();
    let mut out: Vec<(usize, String)> = Vec::new();
    for i in first {
        for j in ends
            .iter()
            .copied()
            .filter(|j| *j >= i && *j - i < PHRASE_WORDS)
        {
            let one_small_word = i == j && (small(i) || low[i].chars().count() < 5);
            if NEVER_LAST.contains(&low[j].as_str()) || one_small_word {
                continue;
            }
            let n = ws[j].end - ws[i].start;
            let t = string(&s[ws[i].start..ws[j].end]);
            // Nearly the whole statement names neither end of what it says.
            if n * 100 < s.len() * 92 && !out.iter().any(|(_, o)| *o == t) {
                out.push((n, t));
            }
        }
    }
    out.sort_by_key(|(n, _)| *n);
    out.truncate(PHRASES_MOST);
    out.into_iter().map(|(_, t)| t).collect()
}

/// The words of a statement with the marks inside them ("£1,200" in two, "re-open", "40%").
fn phrase_words(s: &[char]) -> Vec<Range<usize>> {
    let mark = |c: char| matches!(c, '£' | '$' | '\'' | '’' | '.' | '-');
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let mut e = i;
        while e < s.len() && (word_char(s[e]) || s[e] == '%' || mark(s[e])) {
            e += 1;
        }
        let run = e;
        while e > i && mark(s[e - 1]) {
            e -= 1;
        }
        if e > i {
            out.push(i..e);
        }
        i = run.max(i + 1);
    }
    out
}

#[cfg(test)]
mod tests;
