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
/// `k`, `m`, `bn`, `million` or `billion` after.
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
            if ["k", "m", "bn", "million", "billion"].contains(&w.as_str()) {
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
            "k" => 1e3,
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

/// Whether a text holds a figure of the same value and kind.
pub fn holds(f: &Figure, text: &str) -> bool {
    figures(text)
        .iter()
        .any(|g| (g.value - f.value).abs() < 1e-6 && g.percent == f.percent)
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

/// The first date `fact` gives that `passages` surely do not (S441): none of their dates can be the
/// same day, and either they never name its month, or one of their dates is this one with its day,
/// its month or its year changed. A date the passages may give in a form not read here, or leave
/// part of unsaid, is left for System One: code rules out only what it is sure of.
pub fn date_not_given(fact: &str, passages: &str) -> Option<String> {
    let theirs = dates(passages);
    let months: Vec<u32> = passages
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(month_of)
        .collect();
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
            let unnamed =
                !months.contains(m) && !theirs.iter().flat_map(|t| &t.readings).any(|t| t.1 == *m);
            // One part changed, the others as the fact gives them.
            let changed = theirs.iter().flat_map(|t| &t.readings).any(|(ty, tm, td)| {
                let (year, month, day) = (
                    y.is_some() && ty.is_some() && y == ty,
                    m == tm,
                    d.is_some() && td.is_some() && d == td,
                );
                [year, month, day].iter().filter(|x| **x).count() == 2
                    && y.is_some() == ty.is_some()
                    && d.is_some() == td.is_some()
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
            return Some((name, chars[from..end].iter().collect()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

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
