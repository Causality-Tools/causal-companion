//! Figures in text (S135, S038): digits with an optional currency before and a unit after, read as
//! values so a claim's figure can be looked for in its sources whatever its form (£975k, £975,000).

/// One figure in a text: its words, its value (with k, m and bn applied) and whether it is a share.
#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    pub raw: String,
    pub value: f64,
    pub percent: bool,
    /// It carried a currency or a unit, so a bare year or small count is not mistaken for it.
    pub marked: bool,
}

/// Every figure in a text: digits, with an optional currency before and `%`, `k`, `m`, `bn`,
/// `million` or `billion` after.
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

/// The figures a claim states that can be checked by value: years and bare numbers under 10 are left
/// out, and so is a leading "Line N" label.
pub fn claim_figures(text: &str) -> Vec<Figure> {
    let text = without_markers(text);
    let t = text.trim_start();
    let t = t
        .strip_prefix("Line ")
        .map(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()))
        .unwrap_or(t);
    figures(t)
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
