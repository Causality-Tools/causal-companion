//! Figures in text (S135, S038): digits with an optional currency before and a unit after, read as
//! values so a claim's figure can be looked for in its sources whatever its form (£975k, £975,000).
//! A percentage spelt out ("30 percent", "3 per cent") is the sign, and the short end of a span of
//! years ("2025/26") is part of a year, never a figure a passage must hold (S333).

/// One figure in a text: its words, its value (with k, m and bn applied) and whether it is a share.
#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    pub raw: String,
    pub value: f64,
    pub percent: bool,
    /// It carried a currency or a unit, so a bare year or small count is not mistaken for it.
    pub marked: bool,
}

/// Every figure in a text: digits, with an optional currency before and `%`, `percent`, `per cent`,
/// `k`, `m`, `bn`, `thousand`, `million` or `billion` after.
pub fn figures(text: &str) -> Vec<Figure> {
    let c: Vec<char> = text.chars().collect();
    let word = |x: char| x.is_alphanumeric() || x == '_';
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let currency =
            matches!(c[i], '£' | '$' | '€') && c.get(i + 1).is_some_and(char::is_ascii_digit);
        let starts =
            (currency || c[i].is_ascii_digit()) && (i == 0 || !(word(c[i - 1]) || c[i - 1] == '.'));
        if !starts {
            i += 1;
            continue;
        }
        let begin = i;
        if currency {
            i += 1;
        }
        let mut digits = String::new();
        while i < c.len() && (c[i].is_ascii_digit() || c[i] == ',') {
            if c[i] != ',' {
                digits.push(c[i]);
            }
            i += 1;
        }
        if i + 1 < c.len() && c[i] == '.' && c[i + 1].is_ascii_digit() {
            digits.push('.');
            i += 1;
            while i < c.len() && c[i].is_ascii_digit() {
                digits.push(c[i]);
                i += 1;
            }
        }
        // A unit right after the digits, or after one space.
        let mut unit = String::new();
        let mut j = if c.get(i).is_some_and(|x| x.is_whitespace()) {
            i + 1
        } else {
            i
        };
        if c.get(j) == Some(&'%') {
            unit.push('%');
            j += 1;
        } else {
            let mut w = String::new();
            let mut k = j;
            while k < c.len() && c[k].is_alphabetic() {
                w.push(c[k].to_ascii_lowercase());
                k += 1;
            }
            if ["k", "m", "bn", "thousand", "million", "billion"].contains(&w.as_str()) {
                unit = w;
                j = k;
            } else if w == "percent" {
                // "30 percent" is "30%": a writer spells out what its source wrote as a sign.
                unit.push('%');
                j = k;
            } else if w == "per" {
                let rest: String = c[k..].iter().take(5).collect();
                if rest.to_lowercase().starts_with(" cent")
                    && !c.get(k + 5).is_some_and(|x| x.is_alphanumeric())
                {
                    unit.push('%');
                    j = k + 5;
                }
            }
        }
        if !unit.is_empty() {
            i = j;
        }
        let Ok(mut value) = digits.parse::<f64>() else {
            continue;
        };
        value *= match unit.as_str() {
            "k" | "thousand" => 1e3,
            "m" | "million" => 1e6,
            "bn" | "billion" => 1e9,
            _ => 1.0,
        };
        out.push(Figure {
            raw: c[begin..i].iter().collect::<String>().trim().to_string(),
            value,
            percent: unit == "%",
            marked: currency || !unit.is_empty(),
        });
    }
    out
}

/// A text with the short end of each span of years taken out: "2025/26" and "2025-26" read as 2025. A
/// period's label is a year, which is never checked by value, and its "26" is no figure of its own.
fn without_year_spans(text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let digit = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < c.len() {
        let year = (i == 0 || !c[i - 1].is_alphanumeric())
            && (0..4).all(|k| digit(i + k))
            && matches!((c[i], c[i + 1]), ('1', '9') | ('2', '0'));
        if year
            && matches!(c.get(i + 4), Some('/' | '-' | '\u{2013}'))
            && digit(i + 5)
            && digit(i + 6)
            && !digit(i + 7)
        {
            out.extend(&c[i..i + 4]);
            i += 7;
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// The figures a claim states that can be checked by value: years and bare numbers under 10 are left
/// out, and so is a leading "Line N" label.
pub fn claim_figures(text: &str) -> Vec<Figure> {
    let text = without_markers(text);
    let t = text.trim_start();
    let t = t
        .strip_prefix("Line ")
        .map(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()))
        .unwrap_or(t);
    figures(&without_year_spans(t))
        .into_iter()
        .filter(|f| {
            let year = f.raw.len() == 4
                && (f.raw.starts_with("19") || f.raw.starts_with("20"))
                && f.raw.chars().all(|c| c.is_ascii_digit());
            f.marked || !(year || f.value < 10.0)
        })
        .collect()
}

/// A text without its citation markers ("[12]"), which are not figures, and with the spaces they leave
/// closed up.
pub fn without_markers(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            let digits = chars[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
            if digits > 0 && chars.get(i + 1 + digits) == Some(&']') {
                i += digits + 2;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    let mut joined = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for p in [" .", " ,", " ;", " :"] {
        joined = joined.replace(p, &p[1..]);
    }
    joined
}

/// Whether a text holds a figure of the same kind that is `f` as `f` is written: a claim may round
/// what its source states ("£975k" of £974,612, "40%" of 39.6%, "nearly £1m" of £974,612), never
/// change it ("£957k" of £975,000, "£1m" of £500k) or state it more exactly than its source does.
/// Whether the source states the fact is then for the model to judge.
pub fn holds(f: &Figure, text: &str) -> bool {
    let rounding = written_to(f);
    figures(text).iter().any(|g| {
        g.percent == f.percent
            && match rounding {
                Rounding::To(step) => {
                    ((g.value / step).round() * step - f.value).abs() <= step * 1e-9 + 1e-9
                }
                Rounding::Within(part) => (g.value - f.value).abs() <= f.value.abs() * part,
            }
    })
}

/// How a figure is written.
enum Rounding {
    /// To this place, in its value's units.
    To(f64),
    /// To one significant digit: within this part of itself.
    Within(f64),
}

/// How far a figure written with one significant digit may be from what it rounds.
const ONE_DIGIT_WITHIN: f64 = 0.05;

/// How a figure is written: to its last decimal; under a thousand and with no unit, to the one, so
/// "100%" is not 96% and "17 staff" not 16; written with one significant digit ("£1m", "£5m",
/// "£10,000"), within 5% of itself; else to its last digit that is not a trailing nought, never
/// coarser than its second significant digit, times its unit ("£975k" to the thousand, "£975,000"
/// to the thousand, "£12m" to the million).
fn written_to(f: &Figure) -> Rounding {
    let number: String = f
        .raw
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == ',' || *c == '.')
        .filter(|c| *c != ',')
        .collect();
    let number = number.trim_end_matches('.');
    let Ok(written) = number.parse::<f64>() else {
        return Rounding::To(1.0);
    };
    if written == 0.0 {
        return Rounding::To(1.0);
    }
    let unit = f.value / written;
    if let Some((_, decimals)) = number.split_once('.') {
        return Rounding::To(10f64.powi(-i32::try_from(decimals.len()).unwrap_or(0)) * unit);
    }
    if written < 1000.0 && (unit - 1.0).abs() < 1e-9 {
        return Rounding::To(1.0);
    }
    let digits = number.trim_start_matches('0');
    let noughts = digits.chars().rev().take_while(|c| *c == '0').count();
    if digits.len() - noughts == 1 {
        return Rounding::Within(ONE_DIGIT_WITHIN);
    }
    let at = noughts.min(digits.len().saturating_sub(2));
    Rounding::To(10f64.powi(i32::try_from(at).unwrap_or(0)) * unit)
}

/// A date a text gives (S441): its month, with its day, its year or both. A date written in numbers
/// alone ("3/4/2026") is read both ways round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Date {
    pub raw: String,
    /// Each way it may be read: its year, its month and its day.
    pub readings: Vec<(Option<u32>, u32, Option<u32>)>,
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

/// Days written as words, as a deed or a set of minutes writes them.
const DAYS: [&str; 31] = [
    "first",
    "second",
    "third",
    "fourth",
    "fifth",
    "sixth",
    "seventh",
    "eighth",
    "ninth",
    "tenth",
    "eleventh",
    "twelfth",
    "thirteenth",
    "fourteenth",
    "fifteenth",
    "sixteenth",
    "seventeenth",
    "eighteenth",
    "nineteenth",
    "twentieth",
    "twenty-first",
    "twenty-second",
    "twenty-third",
    "twenty-fourth",
    "twenty-fifth",
    "twenty-sixth",
    "twenty-seventh",
    "twenty-eighth",
    "twenty-ninth",
    "thirtieth",
    "thirty-first",
];

/// The month a word names, by its name or its first three letters ("Sept" too): 1 to 12. "may" in
/// small letters is the verb.
fn month_of(word: &str) -> Option<u32> {
    if word == "may" {
        return None;
    }
    let w = word.to_lowercase();
    let w = w.trim_end_matches('.');
    MONTHS
        .iter()
        .position(|m| {
            *m == w || (w.len() == 3 && m.starts_with(w)) || (w == "sept" && *m == "september")
        })
        .and_then(|i| u32::try_from(i + 1).ok())
}

/// The day of a month a word gives: "16", "16th" or "sixteenth".
fn day_of(word: &str) -> Option<u32> {
    let w = word.to_lowercase();
    if let Some(i) = DAYS.iter().position(|d| *d == w) {
        return u32::try_from(i + 1).ok();
    }
    let digits = w
        .strip_suffix("st")
        .or_else(|| w.strip_suffix("nd"))
        .or_else(|| w.strip_suffix("rd"))
        .or_else(|| w.strip_suffix("th"))
        .unwrap_or(&w);
    if digits.is_empty() || digits.len() > 2 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|d| (1..=31).contains(d))
}

/// The year a word gives: four digits, 1000 to 2999.
fn year_of(word: &str) -> Option<u32> {
    (word.len() == 4 && word.chars().all(|c| c.is_ascii_digit()))
        .then(|| word.parse().ok())
        .flatten()
        .filter(|y| (1000..3000).contains(y))
}

/// Every date a text gives: "16 May 2026", "16th of May", "May 16, 2026", "May 2026", "the sixteenth
/// of May", "2026-05-16" and "16/05/2026" or "16.5.2026". A month alone is no date.
pub fn dates(text: &str) -> Vec<Date> {
    // Words, with what stands between each and the next: a date's parts are a space, a comma or a
    // full stop apart, a numeric date's one mark.
    let chars: Vec<char> = text.chars().collect();
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_alphanumeric() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric()
                    || (chars[i] == '-'
                        && chars.get(i + 1).is_some_and(|c| c.is_alphabetic())
                        && chars[i - 1].is_alphabetic()))
            {
                i += 1;
            }
            words.push((start, i));
        } else {
            i += 1;
        }
    }
    let word = |k: usize| -> String { chars[words[k].0..words[k].1].iter().collect() };
    let between = |a: usize, b: usize| -> String { chars[words[a].1..words[b].0].iter().collect() };
    let near = |a: usize, b: usize| {
        between(a, b)
            .chars()
            .all(|c| c == ' ' || c == ',' || c == '.')
    };
    let raw = |a: usize, b: usize| -> String { chars[words[a].0..words[b].1].iter().collect() };
    let mut out: Vec<Date> = Vec::new();
    let mut taken = 0;
    for k in 0..words.len() {
        if k < taken {
            continue;
        }
        let w = word(k);
        // In numbers alone: a year first is year, month, day; a year last is read both ways round.
        if k + 2 < words.len() {
            let (a, b, c) = (word(k), word(k + 1), word(k + 2));
            let mark = between(k, k + 1);
            let small = |s: &str| {
                (s.len() <= 2 && s.chars().all(|c| c.is_ascii_digit()))
                    .then(|| s.parse::<u32>().ok())
                    .flatten()
            };
            if ["-", "/", "."].contains(&mark.as_str()) && between(k + 1, k + 2) == mark {
                let mut readings = Vec::new();
                if let (Some(y), Some(m), Some(d)) = (year_of(&a), small(&b), small(&c)) {
                    if (1..=12).contains(&m) && (1..=31).contains(&d) {
                        readings.push((Some(y), m, Some(d)));
                    }
                } else if let (Some(x), Some(z), Some(y)) = (small(&a), small(&b), year_of(&c)) {
                    for (d, m) in [(x, z), (z, x)] {
                        if (1..=12).contains(&m)
                            && (1..=31).contains(&d)
                            && !readings.contains(&(Some(y), m, Some(d)))
                        {
                            readings.push((Some(y), m, Some(d)));
                        }
                    }
                }
                if !readings.is_empty() {
                    out.push(Date {
                        raw: raw(k, k + 2),
                        readings,
                    });
                    taken = k + 3;
                    continue;
                }
            }
        }
        let Some(month) = month_of(&w) else {
            continue;
        };
        let mut first = k;
        let mut last = k;
        let mut day = None;
        // The day before the month: "16 May", "16th of May".
        // Never a word an earlier date took.
        if k > taken && near(k - 1, k) {
            if let Some(d) = day_of(&word(k - 1)) {
                day = Some(d);
                first = k - 1;
            } else if word(k - 1) == "of"
                && k >= taken + 2
                && near(k - 2, k - 1)
                && let Some(d) = day_of(&word(k - 2))
            {
                day = Some(d);
                first = k - 2;
            }
        }
        let mut year = None;
        if k + 1 < words.len() && near(k, k + 1) {
            if let Some(y) = year_of(&word(k + 1)) {
                year = Some(y);
                last = k + 1;
            } else if day.is_none()
                && let Some(d) = day_of(&word(k + 1))
            {
                // The day after the month: "May 16", "May 16, 2026".
                day = Some(d);
                last = k + 1;
                if k + 2 < words.len()
                    && near(k + 1, k + 2)
                    && let Some(y) = year_of(&word(k + 2))
                {
                    year = Some(y);
                    last = k + 2;
                }
            }
        }
        if day.is_some() || year.is_some() {
            out.push(Date {
                raw: raw(first, last),
                readings: vec![(year, month, day)],
            });
            taken = last + 1;
        }
    }
    out
}

/// A text's words of letters and digits, each with what stands between it and the word before.
fn words_apart(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let (mut word, mut gap) = (String::new(), String::new());
    for c in text.chars() {
        if c.is_alphanumeric() {
            word.push(c);
        } else {
            if !word.is_empty() {
                out.push((std::mem::take(&mut word), std::mem::take(&mut gap)));
            }
            gap.push(c);
        }
    }
    if !word.is_empty() {
        out.push((word, gap));
    }
    out
}

/// The first date `fact` gives that `passages` surely do not (S441): none of their dates can be the
/// same day, and either they never name its month, or one of their dates is this one with its day
/// or its year changed and they give that day or year nowhere. A date the passages may give in a
/// form not read here, or leave part of unsaid, is left for System One: code rules out only what
/// it is sure of. So "16 March" is not ruled out by "16-18 March" or "16 and 18 March", whose
/// first day is not read as a date's, nor "17 March" by either, nor "16 May 2026" by "16/05/26" or
/// "2026-05".
pub fn date_not_given(fact: &str, passages: &str) -> Option<String> {
    let theirs = dates(passages);
    let apart = words_apart(passages);
    let months: Vec<u32> = apart.iter().filter_map(|(w, _)| month_of(w)).collect();
    let number = |w: &str| -> Option<u32> {
        (w.len() <= 4 && w.chars().all(|c| c.is_ascii_digit()))
            .then(|| w.parse().ok())
            .flatten()
    };
    let joined = |gap: &str| ["/", "-", ".", "\u{2013}"].contains(&gap);
    // A month given by its number: one of two numbers a date's mark apart, in a form not read.
    let numbered = |m: u32| {
        apart.windows(2).any(|w| {
            joined(&w[1].1)
                && matches!((number(&w[0].0), number(&w[1].0)), (Some(a), Some(b)) if a == m || b == m)
        })
    };
    // A day given by itself, or inside a span of days: "16-18", "the 16th to the 18th", "16 and 18".
    let linking = ["to", "and", "the", "until", "till", "through", "or"];
    let spans: Vec<(u32, u32)> = (0..apart.len())
        .filter_map(|i| {
            let from = day_of(&apart[i].0)?;
            let to = apart[i + 1..]
                .iter()
                .take(3)
                .find(|(w, _)| !linking.contains(&w.to_lowercase().as_str()))
                .and_then(|(w, _)| day_of(w))?;
            Some((from.min(to), from.max(to)))
        })
        .collect();
    let day_given = |d: u32| {
        apart.iter().any(|(w, _)| day_of(w) == Some(d))
            || spans.iter().any(|(from, to)| (*from..=*to).contains(&d))
    };
    // A year in full, or its last two digits after a year and a mark: "2025/26".
    let year_given = |y: u32| {
        apart.iter().any(|(w, _)| year_of(w) == Some(y))
            || apart.windows(2).any(|w| {
                year_of(&w[0].0).is_some()
                    && joined(&w[1].1)
                    && w[1].0.len() == 2
                    && number(&w[1].0) == Some(y % 100)
            })
    };
    let same = |a: Option<u32>, b: Option<u32>| a.is_none() || b.is_none() || a == b;
    for date in dates(&without_markers(fact)) {
        let fits = date.readings.iter().any(|(y, m, d)| {
            theirs
                .iter()
                .flat_map(|t| &t.readings)
                .any(|(ty, tm, td)| m == tm && same(*y, *ty) && same(*d, *td))
        });
        if fits {
            continue;
        }
        let surely = date.readings.iter().all(|(y, m, d)| {
            let unnamed = !months.contains(m)
                && !theirs.iter().flat_map(|t| &t.readings).any(|t| t.1 == *m)
                && !numbered(*m);
            // The month and one other part as the fact gives them, and the third given nowhere.
            let changed = theirs.iter().flat_map(|t| &t.readings).any(|(ty, tm, td)| {
                let (year, day) = (
                    y.is_some() && ty.is_some() && y == ty,
                    d.is_some() && td.is_some() && d == td,
                );
                m == tm
                    && y.is_some() == ty.is_some()
                    && d.is_some() == td.is_some()
                    && match (year, day) {
                        (true, false) => d.is_some_and(|d| !day_given(d)),
                        (false, true) => y.is_some_and(|y| !year_given(y)),
                        _ => false,
                    }
            });
            unnamed || changed
        });
        if surely {
            return Some(date.raw);
        }
    }
    None
}

/// A letter without its accent, in small letters, and nothing for a mark that only changes how the
/// letter before it is shown: what two spellings of one name share.
fn plain(c: char) -> Option<char> {
    let c = c.to_lowercase().next().unwrap_or(c);
    Some(match c {
        '\u{300}'..='\u{36f}' | '\u{fe00}'..='\u{fe0f}' | '\u{200d}' => return None,
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' | 'ģ' | 'ĝ' | 'ġ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
        'ķ' => 'k',
        'ł' | 'ľ' | 'ļ' | 'ĺ' => 'l',
        'ñ' | 'ń' | 'ň' | 'ņ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' | 'ŕ' => 'r',
        'ś' | 'š' | 'ş' | 'ș' | 'ŝ' => 's',
        'ť' | 'ţ' | 'ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    })
}

/// Whether two spellings may be one: letter for letter the same, where a letter stored with its
/// accent apart (as text drawn from a PDF often is) is taken as any accented form of that letter,
/// since which accent it is cannot be told here.
fn same_spelling(a: &str, b: &str) -> bool {
    // Each letter as written, without its accent, and whether marks follow it.
    let letters = |s: &str| -> Vec<(char, char, bool)> {
        let mut out: Vec<(char, char, bool)> = Vec::new();
        for c in s.chars() {
            match plain(c) {
                Some(p) => out.push((c.to_lowercase().next().unwrap_or(c), p, false)),
                None => {
                    if let Some(last) = out.last_mut() {
                        last.2 = true;
                    }
                }
            }
        }
        out
    };
    let (a, b) = (letters(a), letters(b));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(x, y)| match x.2 || y.2 {
            false => x.0 == y.0,
            true => x.1 == y.1 && (x.2 || x.0 != x.1) && (y.2 || y.0 != y.1),
        })
}

/// A name `fact` gives that `passages` write another way (S441): the same letters with an accent
/// more or fewer, and nowhere as the fact writes it, compared character by character. Gives the name
/// and how the passages write it. A name the passages do not give at all is left for System One, as
/// a passage may say "we" of the organisation a fact names.
pub fn name_written_otherwise(fact: &str, passages: &str) -> Option<(String, String)> {
    let lower = passages.to_lowercase();
    // The passages' characters without their accents, each with the place of the character it was.
    let folded: Vec<(char, usize)> = passages
        .chars()
        .enumerate()
        .filter_map(|(i, c)| plain(c).map(|p| (p, i)))
        .collect();
    let chars: Vec<char> = passages.chars().collect();
    for name in cc_core::names_in(&without_markers(fact)) {
        if lower.contains(&name.to_lowercase()) {
            continue;
        }
        let want: Vec<char> = name.chars().filter_map(plain).collect();
        if want.is_empty() || want.len() > folded.len() {
            continue;
        }
        let found = (0..=folded.len() - want.len()).find(|at| {
            folded[*at..*at + want.len()]
                .iter()
                .map(|(c, _)| c)
                .eq(want.iter())
        });
        if let Some(at) = found {
            let (from, to) = (folded[at].1, folded[at + want.len() - 1].1);
            // With the marks that follow its last letter.
            let mut end = to + 1;
            while chars.get(end).is_some_and(|c| plain(*c).is_none()) {
                end += 1;
            }
            let theirs: String = chars[from..end].iter().collect();
            // One name in two ways of storing an accent is one spelling: left alone.
            if same_spelling(&name, &theirs) {
                continue;
            }
            return Some((name, theirs));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Arc F2's review: a claim's figure is found where its source states it, rounded to the place
    /// the claim writes it to; a figure changed, or written more exactly than its source, is not.
    #[test]
    fn a_figure_rounded_as_its_claim_writes_it_is_found_and_a_changed_one_is_not() {
        let found = |claim: &str, passage: &str| {
            let f = claim_figures(claim);
            assert_eq!(f.len(), 1, "{claim}");
            holds(&f[0], passage)
        };
        assert!(found("It cost £975k.", "It cost £974,612."));
        assert!(found("It cost £975,000.", "It cost £974,612."));
        assert!(found("It cost £975 thousand.", "It cost £974,612."));
        assert!(found("It cost £1.2m.", "It cost £1,234,000."));
        assert!(found("Turnout was 40%.", "Turnout was 39.6%."));
        assert!(found("Turnout was 39.6%.", "Turnout was 39.6 per cent."));
        assert!(found("It cost £974,612.", "It cost £974,612."));
        assert!(!found("It cost £957k.", "It cost £974,612."));
        assert!(!found("It cost £974,612.", "It cost £975k."));
        assert!(!found("Turnout was 44%.", "Turnout was 39.6%."));
        assert!(!found("Turnout was 40%.", "It cost £40."));
        assert!(!found("There were 17 staff.", "There were 16 staff."));
        // A figure of one significant digit is a rounding of no more than 5%; one under a thousand
        // with no unit is exact.
        assert!(found("It cost £5m.", "It cost £4.8m."));
        assert!(found("Turnout was 9%.", "Turnout was 8.6%."));
        assert!(!found(
            "All staff, 100%, signed.",
            "Of the staff, 96% signed."
        ));
        assert!(!found("There were 250 staff.", "There were 247 staff."));
        assert!(found("It cost £12m.", "It cost £12.3m."));
        assert!(found("It cost nearly £1m.", "It cost £974,612."));
        assert!(found("It cost £10,000.", "It cost £9,650."));
        assert!(!found("It cost £10,000.", "It cost £5,000."));
        assert!(!found("It cost £1m.", "It cost £500k."));
        assert!(!found("It cost £2m.", "It cost £1.5m."));
        assert!(!found("There were 3,000 staff.", "There were 2,500 staff."));
        assert!(!found("It cost £500,000.", "It cost £450,000."));
        assert!(!found("It cost £500k.", "It cost £450k."));
    }

    /// S441 (F12): a date is read in the forms documents write it, and one the passages surely do
    /// not give is found: its day, month or year changed, or its month never named. What they may
    /// give another way is left alone.
    #[test]
    fn a_date_the_passages_surely_do_not_give_is_found_and_no_other() {
        let read = |text: &str| -> Vec<(Option<u32>, u32, Option<u32>)> {
            dates(text).into_iter().flat_map(|d| d.readings).collect()
        };
        assert_eq!(
            read("It opens on 16 May 2026."),
            [(Some(2026), 5, Some(16))]
        );
        assert_eq!(
            read("On the 16th of May, and in Sept. 2025."),
            [(None, 5, Some(16)), (Some(2025), 9, None)]
        );
        assert_eq!(
            read("May 16, 2026 and the sixteenth of May"),
            [(Some(2026), 5, Some(16)), (None, 5, Some(16))]
        );
        assert_eq!(read("Dated 2026-05-16."), [(Some(2026), 5, Some(16))]);
        assert_eq!(
            read("Dated 3/4/2026."),
            [(Some(2026), 4, Some(3)), (Some(2026), 3, Some(4))]
        );
        assert_eq!(read("It may 16 times be so; in May they met."), []);
        let passage = "The opening moved to 16 March 2026, the director said.";
        let missing = |fact: &str| date_not_given(fact, passage);
        assert_eq!(missing("The opening moved to 16 March 2026."), None);
        assert_eq!(missing("The opening moved in March 2026 [1]."), None);
        assert_eq!(missing("The opening moved to 16/03/2026."), None);
        assert_eq!(
            missing("The opening moved to 16 May 2026.").as_deref(),
            Some("16 May 2026")
        );
        assert_eq!(
            missing("The opening moved to 17 March 2026.").as_deref(),
            Some("17 March 2026")
        );
        assert_eq!(
            missing("The opening moved to 16 March 2025.").as_deref(),
            Some("16 March 2025")
        );
        // Left for System One: a year the passage leaves unsaid, a day it writes in words not read
        // here, and a passage with no date at all that names the month.
        assert_eq!(
            date_not_given("It opens on 16 May 2026.", "It opens on 16 May."),
            None
        );
        assert_eq!(
            date_not_given("It opens on 16 May.", "It opens mid May, on the Saturday."),
            None
        );
        assert_eq!(
            date_not_given(
                "It opens on 16 May.",
                "It opens on the sixteenth day of May."
            ),
            None
        );
        assert_eq!(
            date_not_given("It opens on 16 May.", "It opens in spring.").as_deref(),
            Some("16 May")
        );
        // A day in a span or a list is given, though only the last is read as a date's.
        for passage in [
            "The fair runs 16-18 March 2026.",
            "The fair runs 16\u{2013}18 March 2026.",
            "The fair runs on 16 and 18 March 2026.",
            "The fair runs from the 16th to the 18th of March 2026.",
        ] {
            assert_eq!(
                date_not_given("The fair opens on 16 March 2026.", passage),
                None,
                "{passage}"
            );
            // A day inside the span is given too; one outside it is not.
            assert_eq!(
                date_not_given("The fair is open on 17 March 2026.", passage),
                None,
                "{passage}"
            );
            assert_eq!(
                date_not_given("The fair opens on 19 March 2026.", passage).as_deref(),
                Some("19 March 2026"),
                "{passage}"
            );
        }
        // A year given beside another: "2025/26", or two years after one day.
        assert_eq!(
            date_not_given("Due on 31 March 2026.", "Due on 31 March 2025/26."),
            None
        );
        assert_eq!(
            date_not_given("Due on 31 March 2027.", "Due on 31 March 2025/26.").as_deref(),
            Some("31 March 2027")
        );
        // A month given by its number in a form not read here is not a month never named.
        for passage in [
            "The letter is dated 16/05/26.",
            "The letter of 05/2026.",
            "Sent in 2026-05.",
            "The letter is dated 16/5.",
        ] {
            assert_eq!(
                date_not_given("It was dated 16 May 2026.", passage),
                None,
                "{passage}"
            );
        }
        assert_eq!(
            date_not_given(
                "It was dated 16 June 2026.",
                "The letter is dated 16/05/26."
            )
            .as_deref(),
            Some("16 June 2026")
        );
    }

    /// S441 (F12): a name is compared character by character, accents included: one the passages
    /// write with another accent is found, with how they write it; one they do not give is not.
    #[test]
    fn a_name_the_passages_write_another_way_is_found_by_its_characters() {
        let passage = "Signed by Zoë Brandt 🌟 for Café Lumière, with Jose\u{301} Nuñez.";
        assert_eq!(
            name_written_otherwise("Zoë Brandt signed for Café Lumière.", passage),
            None
        );
        assert_eq!(
            name_written_otherwise("Zoe Brandt signed it.", passage),
            Some(("Zoe Brandt".into(), "Zoë Brandt".into()))
        );
        assert_eq!(
            name_written_otherwise("It was for Cafe Lumiere [2].", passage),
            Some(("Cafe Lumiere".into(), "Café Lumière".into()))
        );
        // A combining accent is an accent like any other.
        assert_eq!(
            name_written_otherwise("José Nunez was there.", passage),
            Some(("José Nunez".into(), "Jose\u{301} Nuñez".into()))
        );
        assert_eq!(
            name_written_otherwise("Harbour Glass signed it.", passage),
            None
        );
        // One name with its accents stored apart, as a PDF's text often is, is the same name.
        let apart = "Signed by Jose\u{301} Nun\u{303}ez and Zoe\u{308} Brandt.";
        assert_eq!(name_written_otherwise("José Nuñez signed it.", apart), None);
        assert_eq!(name_written_otherwise("Zoë Brandt signed it.", apart), None);
        assert_eq!(
            name_written_otherwise("Jose Nunez signed it.", apart),
            Some(("Jose Nunez".into(), "Jose\u{301} Nun\u{303}ez".into()))
        );
    }

    /// A percentage a writer spells out is the sign its source wrote, and the short end of a span of
    /// years is part of a year, never a figure the passage must hold.
    #[test]
    fn a_percentage_spelt_out_is_the_sign_and_a_span_of_years_is_a_year() {
        let said = claim_figures("Late deliveries fell from about 40 percent to under 5 per cent.");
        assert_eq!(
            said.iter()
                .map(|f| (f.value, f.percent))
                .collect::<Vec<_>>(),
            [(40.0, true), (5.0, true)]
        );
        assert!(
            said.iter()
                .all(|f| holds(f, "late deliveries from about 40% to under 5%"))
        );
        let values =
            |text: &str| -> Vec<f64> { claim_figures(text).iter().map(|f| f.value).collect() };
        assert_eq!(
            values("The 2021/22 season follows the 2020-21 one, from 14 March 2022."),
            [14.0]
        );
        // A number after a year that is no span of years is still a figure, and so is one after a slash.
        assert_eq!(
            values("In 2021 some 26 volunteers took part; 12/40 passed."),
            [26.0, 12.0, 40.0]
        );
        // "per centre" is no percentage.
        let per = claim_figures("About 40 per centre were kept.");
        assert_eq!((per[0].value, per[0].percent), (40.0, false));
    }
}
