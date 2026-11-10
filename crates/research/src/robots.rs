//! What a host's `robots.txt` asks of an automated reader, as the Robots Exclusion Protocol (RFC 9309)
//! reads it: the groups that name this app's client, else the groups for every client (`*`); within
//! them the longest `Allow` or `Disallow` that matches the address's path decides, an `Allow` winning a
//! tie; `*` in a rule stands for any run of characters and a closing `$` for the path's end. Reading the
//! file is pure; fetching it is the page reader's ([`crate::PageRead`]).

/// The rules of one `robots.txt` that apply to this app's client.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Robots {
    /// Each rule that applies: whether it allows, and its path pattern as written, normalised.
    rules: Vec<(bool, String)>,
}

/// One group as the file gives it: the clients it names, then its rules.
#[derive(Default)]
struct Group {
    agents: Vec<String>,
    rules: Vec<(bool, String)>,
}

impl Robots {
    /// The rules for the client that names itself `product`, read from a `robots.txt`'s text. A file
    /// with no group for it or for every client asks nothing.
    pub fn read(text: &str, product: &str) -> Self {
        // A byte-order mark at the file's start is no part of its first line.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut groups: Vec<Group> = Vec::new();
        // A run of `User-agent` lines opens one group; the first rule closes the run.
        let mut naming = false;
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            match key.as_str() {
                "user-agent" => {
                    if !naming {
                        groups.push(Group::default());
                    }
                    naming = true;
                    if let Some(g) = groups.last_mut() {
                        g.agents.push(agent_token(value));
                    }
                }
                "allow" | "disallow" => {
                    naming = false;
                    // A rule before any group belongs to none; an empty one asks nothing.
                    if let Some(g) = groups.last_mut()
                        && !value.is_empty()
                    {
                        g.rules.push((key == "allow", normalised(value)));
                    }
                }
                // Anything else (a sitemap, a crawl delay) is no rule and ends no group.
                _ => {}
            }
        }
        let product = product.to_ascii_lowercase();
        let named = |g: &&Group| g.agents.contains(&product);
        let every = |g: &&Group| g.agents.iter().any(|a| a == "*");
        let own: Vec<&Group> = groups.iter().filter(named).collect();
        let chosen = if own.is_empty() {
            groups.iter().filter(every).collect()
        } else {
            own
        };
        Robots {
            rules: chosen.into_iter().flat_map(|g| g.rules.clone()).collect(),
        }
    }

    /// Whether the path (with its query, as `/a/b?c=d`) may be read: the longest rule that matches it
    /// decides, an `Allow` winning a tie; with none, it may. `/robots.txt` itself always may.
    pub fn allows(&self, path_and_query: &str) -> bool {
        let path = normalised(path_and_query);
        if path == "/robots.txt" {
            return true;
        }
        self.rules
            .iter()
            .filter(|(_, pattern)| matches(pattern.as_bytes(), path.as_bytes()))
            .max_by_key(|(allow, pattern)| (pattern.len(), *allow))
            .is_none_or(|(allow, _)| *allow)
    }
}

/// A `User-agent` line's client: `*`, or the name at its start (letters, `-` and `_`), lower-cased, so
/// `Causal-Companion/1.0` names the same client as `causal-companion`.
fn agent_token(value: &str) -> String {
    if value.starts_with('*') {
        return "*".into();
    }
    value
        .chars()
        .take_while(|c| c.is_ascii_alphabetic() || matches!(c, '-' | '_'))
        .collect::<String>()
        .to_ascii_lowercase()
}

/// A path or a rule as the two are compared: every byte outside ASCII percent-encoded, each escape's
/// digits in capitals, and an escaped letter, digit, `-`, `.`, `_` or `~` written as itself.
fn normalised(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let hex = |b: u8| (b as char).to_digit(16);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            let byte = u8::try_from(h * 16 + l).unwrap_or(b'%');
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
            i += 3;
        } else if b.is_ascii() {
            out.push(b as char);
            i += 1;
        } else {
            out.push_str(&format!("%{b:02X}"));
            i += 1;
        }
    }
    out
}

/// Whether `pattern` matches `path` from its start: `*` is any run of bytes, a closing `$` the path's
/// end; without it the rest of the path is free.
fn matches(pattern: &[u8], path: &[u8]) -> bool {
    let (pattern, anchored) = match pattern.split_last() {
        Some((b'$', rest)) => (rest, true),
        _ => (pattern, false),
    };
    // The places in the path the pattern read so far can end at.
    let mut ends: Vec<usize> = vec![0];
    for &p in pattern {
        if p == b'*' {
            let Some(&first) = ends.first() else {
                return false;
            };
            ends = (first..=path.len()).collect();
        } else {
            ends = ends
                .into_iter()
                .filter(|&at| path.get(at) == Some(&p))
                .map(|at| at + 1)
                .collect();
        }
        if ends.is_empty() {
            return false;
        }
    }
    !anchored || ends.contains(&path.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "causal-companion";

    /// The longest rule that matches decides, an `Allow` winning a tie; a path no rule matches may be
    /// read, and so may `/robots.txt` whatever the rules.
    #[test]
    fn the_longest_matching_rule_decides_and_allow_wins_a_tie() {
        let r = Robots::read(
            "User-agent: *\nDisallow: /private\nAllow: /private/open\nDisallow: /tie\nAllow: /tie\nDisallow: /robots.txt\n",
            NAME,
        );
        assert!(r.allows("/"));
        assert!(r.allows("/public/page.html"));
        assert!(!r.allows("/private"));
        assert!(!r.allows("/private/notes?page=2"));
        assert!(r.allows("/private/open/day.html"));
        assert!(r.allows("/tie/page"));
        assert!(r.allows("/robots.txt"));
    }

    /// `*` is any run of characters and a closing `$` the path's end.
    #[test]
    fn a_star_is_any_run_and_a_closing_dollar_the_end() {
        let r = Robots::read(
            "User-agent: *\nDisallow: /*.pdf$\nDisallow: /search*sort=\nDisallow: /drafts/*/notes\n",
            NAME,
        );
        assert!(!r.allows("/files/report.pdf"));
        assert!(r.allows("/files/report.pdf?download=1"));
        assert!(r.allows("/files/report.pdfx"));
        assert!(!r.allows("/search?q=tides&sort=new"));
        assert!(r.allows("/search?q=tides"));
        assert!(!r.allows("/drafts/2026/notes/a"));
        assert!(r.allows("/drafts/notes"));
    }

    /// A group that names this app's client is the app's own, in any case and with a version; the
    /// groups for every client then do not apply. Without one, the groups for every client do, each
    /// of them; with neither, the file asks nothing.
    #[test]
    fn the_groups_that_name_the_client_apply_before_those_for_every_client() {
        let text = "\
# Readers
User-agent: *
Disallow: /

User-agent: OtherReader
User-agent: Causal-Companion/1.0
Disallow: /members   # signed-in pages
Sitemap: https://example.org/sitemap.xml
Allow: /members/join

User-agent: *
Disallow: /later
";
        let own = Robots::read(text, NAME);
        assert!(own.allows("/"), "the group for every client is not ours");
        assert!(!own.allows("/members/list"));
        assert!(own.allows("/members/join"));
        assert!(own.allows("/later"));

        let other = Robots::read(text, "some-reader");
        assert!(!other.allows("/"), "both groups for every client apply");
        assert!(!other.allows("/later/page"));

        let none = Robots::read("User-agent: OtherReader\nDisallow: /\n", NAME);
        assert!(none.allows("/anything"));
    }

    /// An empty `Disallow` asks nothing, a rule before any group belongs to none, keys are read in
    /// any case, and a line that is no rule is passed over.
    #[test]
    fn an_empty_rule_asks_nothing_and_a_rule_outside_a_group_is_no_ones() {
        let r = Robots::read(
            "Disallow: /early\nUSER-AGENT: *\nDISALLOW:\ndisallow: /Closed\nnot a rule at all\nCrawl-delay: 5\n",
            NAME,
        );
        assert!(r.allows("/early"));
        assert!(r.allows("/open"));
        assert!(!r.allows("/Closed/door"));
        assert!(r.allows("/closed/door"), "a path is matched as written");
        assert_eq!(Robots::read("", NAME), Robots::default());
    }

    /// A file that starts with a byte-order mark is read as the same file without it: its first line
    /// opens its first group, whose rules apply.
    #[test]
    fn a_byte_order_mark_at_the_files_start_is_no_part_of_its_first_line() {
        let closed = Robots::read("\u{feff}User-agent: *\nDisallow: /\n", NAME);
        assert!(!closed.allows("/"));
        assert!(!closed.allows("/any/page"));
        let own = Robots::read(
            "\u{feff}User-agent: causal-companion\nDisallow: /members\n\nUser-agent: *\nDisallow: /\n",
            NAME,
        );
        assert!(!own.allows("/members/list"));
        assert!(own.allows("/open"), "the app's own group is the one read");
        assert_eq!(
            Robots::read("\u{feff}User-agent: *\nDisallow: /\n", NAME),
            Robots::read("User-agent: *\nDisallow: /\n", NAME)
        );
    }

    /// A path and a rule are compared with the same escapes: a letter written as an escape is the
    /// letter, and a character outside ASCII is its escape.
    #[test]
    fn a_path_and_a_rule_are_compared_with_the_same_escapes() {
        let r = Robots::read(
            "User-agent: *\nDisallow: /caf\u{e9}\nDisallow: /a%2fb\nDisallow: /%7Euser\n",
            NAME,
        );
        assert!(!r.allows("/caf%C3%A9/menu"));
        assert!(!r.allows("/caf%c3%a9"));
        assert!(!r.allows("/a%2Fb"));
        assert!(r.allows("/a/b"), "an escaped slash is not a slash");
        assert!(!r.allows("/~user/page"));
    }
}
