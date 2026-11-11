//! A `SKILL.md`'s front matter, read by hand: flat `key: value` lines, a quoted value, a `|` or `>` block,
//! a list (`[a, b]` or `- a` lines) and one level of keys under a key. Anything else (anchors, tags,
//! inline maps, deeper nesting) is refused with its line, not guessed at.

/// One value of the front matter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Text(String),
    List(Vec<String>),
    Map(Vec<(String, String)>),
}

impl Value {
    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }
}

/// The front matter's keys in order, and the body after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FrontMatter {
    pub fields: Vec<(String, Value)>,
    /// The keys found at any depth, with their raw values, for the risk check.
    pub every_key: Keys,
}

impl FrontMatter {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.fields.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

/// Every key at any depth, with its raw value.
pub(crate) type Keys = Vec<(String, String)>;

/// Splits `text` into its front matter, between `---` lines at its very top. Its keys are listed first,
/// so a risky key is found even where its value could not be read.
pub(crate) fn keys_and_lines(text: &str) -> Result<(Keys, Vec<&str>), String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return Err("does not start with front matter between --- lines".into());
    }
    let mut body = Vec::new();
    let mut closed = false;
    for line in lines {
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        body.push(line);
    }
    if !closed {
        return Err("has front matter that is never closed with ---".into());
    }
    let mut keys = Vec::new();
    for line in &body {
        let t = line.trim_start();
        if t.starts_with('#') || t.starts_with('-') {
            continue;
        }
        if let Some((k, v)) = t.split_once(':')
            && is_key(k)
        {
            keys.push((k.to_string(), v.trim().to_string()));
        }
    }
    Ok((keys, body))
}

/// The body of a `SKILL.md`: everything after the line that closes its front matter, or none where it
/// has no front matter closed with `---` (S077).
pub(crate) fn body(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut at = 0;
    let mut opened = false;
    for line in text.split_inclusive('\n') {
        at += line.len();
        let bare = line.trim_end();
        if !opened {
            if bare != "---" {
                return None;
            }
            opened = true;
        } else if bare == "---" {
            return Some(&text[at..]);
        }
    }
    None
}

/// Reads the front matter of a `SKILL.md`.
pub(crate) fn read(text: &str) -> Result<FrontMatter, String> {
    let (every_key, lines) = keys_and_lines(text)?;
    let mut fields: Vec<(String, Value)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let n = i + 2; // The line's number in the file: the opening --- is line 1.
        let line = lines[i];
        i += 1;
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            return Err(format!(
                "line {n} is indented where no key above it takes a block"
            ));
        }
        let Some((key, rest)) = line.split_once(':') else {
            return Err(format!("line {n} is not a key: value line"));
        };
        if !is_key(key) {
            return Err(format!("line {n} has a key {key:?} that cannot be read"));
        }
        if fields.iter().any(|(k, _)| k == key) {
            return Err(format!("line {n} gives {key} a second time"));
        }
        let rest = strip_comment(rest.trim());
        // The indented lines that follow belong to this key.
        let start = i;
        while i < lines.len() && (lines[i].trim().is_empty() || lines[i].starts_with([' ', '\t'])) {
            i += 1;
        }
        let block = &lines[start..i];
        let value = if rest.is_empty() {
            nested(block, n)?
        } else if let Some(fold) = block_mark(rest) {
            Value::Text(block_text(block, fold))
        } else {
            if block.iter().any(|l| !l.trim().is_empty()) {
                return Err(format!(
                    "line {n}'s value runs on to indented lines, which cannot be read"
                ));
            }
            inline(rest, n)?
        };
        fields.push((key.to_string(), value));
    }
    Ok(FrontMatter { fields, every_key })
}

fn is_key(k: &str) -> bool {
    !k.is_empty()
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A plain value's ` # comment` is not part of it.
fn strip_comment(v: &str) -> &str {
    if let Some(q) = v.chars().next().filter(|c| *c == '"' || *c == '\'') {
        // A comment after the closing quote goes; anything else after it is left, to be refused.
        return match v.rfind(q) {
            Some(end) if end > 0 && v[end + 1..].trim_start().starts_with('#') => &v[..=end],
            _ => v,
        };
    }
    match v.find(" #") {
        Some(i) => v[..i].trim_end(),
        None => v,
    }
}

/// `|` keeps a block's lines; `>` folds them into one. Returns whether it folds.
fn block_mark(v: &str) -> Option<bool> {
    match v {
        "|" | "|-" | "|+" => Some(false),
        ">" | ">-" | ">+" => Some(true),
        _ => None,
    }
}

fn block_text(block: &[&str], fold: bool) -> String {
    let indent = block
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let lines: Vec<&str> = block
        .iter()
        .map(|l| if l.len() >= indent { &l[indent..] } else { "" })
        .collect();
    let joined = if fold {
        lines
            .iter()
            .map(|l| l.trim_end())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        lines.join("\n")
    };
    joined.trim_end().to_string()
}

/// The indented lines under a key with no value: a list of `- item` lines, or `key: value` lines.
fn nested(block: &[&str], n: usize) -> Result<Value, String> {
    let lines: Vec<&str> = block
        .iter()
        .copied()
        .filter(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
        .collect();
    if lines.is_empty() {
        return Ok(Value::Text(String::new()));
    }
    let indent = lines[0].len() - lines[0].trim_start().len();
    if lines
        .iter()
        .any(|l| l.len() - l.trim_start().len() != indent)
    {
        return Err(format!(
            "the block under line {n} is nested deeper than one level"
        ));
    }
    if lines.iter().all(|l| l.trim_start().starts_with("- ")) {
        let items = lines
            .iter()
            .map(|l| inline_scalar(l.trim_start()[2..].trim(), n))
            .collect::<Result<_, _>>()?;
        return Ok(Value::List(items));
    }
    let mut map = Vec::new();
    for l in lines {
        let Some((k, v)) = l.trim_start().split_once(':') else {
            return Err(format!(
                "the block under line {n} is neither a list nor key: value lines"
            ));
        };
        let v = strip_comment(v.trim());
        if !is_key(k) || v.is_empty() || block_mark(v).is_some() {
            return Err(format!(
                "the block under line {n} has a line that cannot be read"
            ));
        }
        map.push((k.to_string(), inline_scalar(v, n)?));
    }
    Ok(Value::Map(map))
}

fn inline(v: &str, n: usize) -> Result<Value, String> {
    if let Some(inner) = v.strip_prefix('[') {
        let Some(inner) = inner.strip_suffix(']') else {
            return Err(format!("line {n} opens a list it does not close"));
        };
        if inner.contains(['[', ']', '{', '"', '\'']) {
            return Err(format!("line {n} has a list that cannot be read"));
        }
        let items = inner
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        return Ok(Value::List(items));
    }
    inline_scalar(v, n).map(Value::Text)
}

fn inline_scalar(v: &str, n: usize) -> Result<String, String> {
    if v.starts_with(['{', '&', '*', '!', '%', '@', '`']) {
        return Err(format!(
            "line {n}'s value starts with {:?}, which the reader does not take",
            &v[..1]
        ));
    }
    if let Some(inner) = v.strip_prefix('"') {
        let Some(inner) = inner.strip_suffix('"') else {
            return Err(format!("line {n} opens a quote it does not close"));
        };
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '"' {
                return Err(format!("line {n} has a quote inside its quoted value"));
            }
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                _ => return Err(format!("line {n} has an escape the reader does not take")),
            }
        }
        return Ok(out);
    }
    if let Some(inner) = v.strip_prefix('\'') {
        let Some(inner) = inner.strip_suffix('\'') else {
            return Err(format!("line {n} opens a quote it does not close"));
        };
        if inner.replace("''", "").contains('\'') {
            return Err(format!("line {n} has a quote inside its quoted value"));
        }
        return Ok(inner.replace("''", "'"));
    }
    Ok(v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(fm: &FrontMatter, key: &str) -> String {
        fm.get(key).and_then(Value::text).unwrap_or_default().into()
    }

    #[test]
    fn flat_keys_quotes_blocks_lists_and_one_level_of_keys_are_read() {
        let fm = read(
            "---\nname: tidy-notes\ndescription: \"Tidies notes: \\\"all\\\" of them\"\nlicense: 'Apache-2.0' # a comment\n\
             allowed-tools: [Read, Grep]\nsteps:\n  - one\n  - 'two'\nmetadata:\n  author: someone\n  version: \"1.0\"\n\
             long: >\n  folded over\n  two lines\nkept: |\n  line one\n  line two\n---\n# Body\n",
        )
        .unwrap();
        assert_eq!(text(&fm, "name"), "tidy-notes");
        assert_eq!(text(&fm, "description"), "Tidies notes: \"all\" of them");
        assert_eq!(text(&fm, "license"), "Apache-2.0");
        assert_eq!(
            fm.get("allowed-tools"),
            Some(&Value::List(vec!["Read".into(), "Grep".into()]))
        );
        assert_eq!(
            fm.get("steps"),
            Some(&Value::List(vec!["one".into(), "two".into()]))
        );
        assert_eq!(
            fm.get("metadata"),
            Some(&Value::Map(vec![
                ("author".into(), "someone".into()),
                ("version".into(), "1.0".into())
            ]))
        );
        assert_eq!(text(&fm, "long"), "folded over two lines");
        assert_eq!(text(&fm, "kept"), "line one\nline two");
    }

    #[test]
    fn what_cannot_be_read_is_refused_with_its_line() {
        for (fm, says) in [
            ("name: a\n", "front matter"),
            ("---\nname: a\n", "never closed"),
            ("---\nname: &x a\n---\n", "line 2"),
            ("---\nname: a\nname: b\n---\n", "second time"),
            ("---\nmeta:\n  a:\n    b: c\n---\n", "deeper"),
            ("---\nname: {a: b}\n---\n", "line 2"),
            ("---\nname: \"open\n---\n", "close"),
            ("---\n  stray: x\n---\n", "indented"),
            ("---\njust words\n---\n", "not a key"),
            ("---\nname: a\n  more\n---\n", "runs on"),
        ] {
            let why = read(fm).expect_err(fm);
            assert!(why.contains(says), "{fm:?}: {why}");
        }
    }

    #[test]
    fn the_body_is_what_follows_the_closing_line() {
        assert_eq!(
            body("---\nname: a\n---\n# Steps\n1. One.\n"),
            Some("# Steps\n1. One.\n")
        );
        assert_eq!(body("\u{feff}---\r\nname: a\r\n---\r\nBody"), Some("Body"));
        assert_eq!(body("---\nname: a\n---"), Some(""));
        assert_eq!(body("name: a\n---\nBody\n"), None);
        assert_eq!(body("---\nname: a\n"), None);
    }

    #[test]
    fn every_key_is_listed_even_where_its_value_cannot_be_read() {
        let (keys, _) =
            keys_and_lines("---\nname: a\nhooks:\n  PreToolUse:\n    - x: {y: z}\n---\n").unwrap();
        let names: Vec<&str> = keys.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(names, ["name", "hooks", "PreToolUse"]);
    }
}
