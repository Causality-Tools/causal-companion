//! Scholarly references, checked (S083). [`find`] finds the references a text writes out: a DOI, or
//! authors and a year in brackets, with the title that follows where one does. Names and a year with
//! nothing else (`Tarn and Voss (2019)`, `(Tarn, 2019)`) read the same as a month, a place or a report's
//! name before a year, so they are kept apart as possible citations: one counts only where the same
//! answer gives the work in full ([`Reference::cites`]). [`check`] looks a reference up at Crossref, then
//! OpenAlex, through a [`Lookup`], and calls it verified only when a work there agrees with everything
//! the reference gives: its DOI, its title, its authors and its year. Anything else, a source that has no
//! such work, lists it differently, could not be asked or could not be read, is not verified, with why;
//! no reference found here ever reads as clean by default.
//!
//! Finding a reference, building a lookup and reading its answer are pure; the call itself is the
//! [`Lookup`]'s, and [`GatewayLookup`] makes it through the egress gateway as a search.
//!
//! Specified on the Causal Companion wiki: Product/Experience/Research-and-Web.md.

use crate::engines::{address, get, plain};
use cc_catalogue::Catalogued;
use cc_egress::Gateway;
use serde_json::Value;
use std::future::Future;

/// The words every unverified reference is shown with.
pub const NOT_VERIFIED: &str = "Reference not verified";

/// The most candidates a source is asked for when a reference has no DOI to look up by.
const CANDIDATES: usize = 5;
/// A reference as shown is cut at about this many characters.
const WRITTEN_MAX: usize = 200;
/// How far before a year's bracket an author list is looked for, in bytes.
const AUTHORS_WINDOW: usize = 400;
/// How far after a reference a DOI still belongs to it, in bytes: one with a title, and one without.
const DOI_AFTER_TITLED: usize = 300;
const DOI_AFTER_UNTITLED: usize = 40;

/// A scholarly reference as a text writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// The reference as written, white space made one space, cut when long.
    pub written: String,
    /// The authors' surnames, in the order written.
    pub authors: Vec<String>,
    /// The authors are written surname first with initials (`Tarn, J., & Voss, K.`), as a reference
    /// written out gives them: every one of them is then held against the work, not the first alone.
    pub initials: bool,
    pub year: Option<u16>,
    pub title: Option<String>,
    /// The DOI in lower case, with no `doi:` or address before it.
    pub doi: Option<String>,
}

impl Reference {
    /// Whether it gives anything a source can be asked for: a DOI or a title.
    pub fn can_be_looked_up(&self) -> bool {
        self.doi.is_some() || self.title.is_some()
    }

    /// What a lookup of it sends, in words: the DOI, or the title with the first author and the year.
    pub fn sent(&self) -> Option<String> {
        if let Some(doi) = &self.doi {
            return Some(format!("DOI {doi}"));
        }
        self.title.as_ref().map(|_| self.query())
    }

    /// The reference as a bibliographic query: its title, then its first author and its year.
    fn query(&self) -> String {
        let mut parts = vec![self.title.clone().unwrap_or_default()];
        parts.extend(self.authors.first().cloned());
        parts.extend(self.year.map(|y| y.to_string()));
        parts.join(" ").trim().to_string()
    }

    /// The same reference wherever it is written: all it gives, as it is compared.
    pub fn key(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.doi.as_deref().unwrap_or_default(),
            self.title
                .as_deref()
                .map(|t| words(t).join(" "))
                .unwrap_or_default(),
            self.authors
                .iter()
                .map(|a| words(a).join(" "))
                .collect::<Vec<_>>()
                .join(","),
            self.year.map(|y| y.to_string()).unwrap_or_default()
        )
    }

    /// Whether this, a citation in passing with nothing to look up, cites `full`, a reference the same
    /// answer writes out: `full`'s year, and the surnames written here are `full`'s first ones, in
    /// order. So `Tarn et al. (2019)`, `Tarn and Voss (2019)` and `(Tarn, 2019)` each cite
    /// `Tarn, J., & Voss, K. (2019). Title.`, and `Tarn and Marl (2019)` does not: it is another work.
    pub fn cites(&self, full: &Reference) -> bool {
        !self.can_be_looked_up()
            && full.can_be_looked_up()
            && self.year.is_some()
            && self.year == full.year
            && !self.authors.is_empty()
            && self.authors.len() <= full.authors.len()
            && self
                .authors
                .iter()
                .zip(&full.authors)
                .all(|(ours, theirs)| words(ours) == words(theirs))
    }
}

/// What a text writes that is, or may be, a scholarly reference.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Found {
    /// The references it unmistakably writes, in the order written.
    pub references: Vec<Reference>,
    /// Names and a year with nothing else, in the order written: a citation in passing only where the
    /// same answer gives that work in full ([`Reference::cites`]), and otherwise no reference at all.
    pub possible: Vec<Reference>,
}

/// The two sources a reference is checked against, in the order they are asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    Crossref,
    OpenAlex,
}

impl Source {
    /// Crossref first, then OpenAlex.
    pub const ORDER: [Source; 2] = [Source::Crossref, Source::OpenAlex];

    pub fn name(self) -> &'static str {
        match self {
            Source::Crossref => "Crossref",
            Source::OpenAlex => "OpenAlex",
        }
    }
}

/// Where each source is reached. A test points them at its stub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceEndpoints {
    pub crossref: String,
    pub openalex: String,
}

impl Default for ReferenceEndpoints {
    fn default() -> Self {
        ReferenceEndpoints {
            crossref: "https://api.crossref.org".into(),
            openalex: "https://api.openalex.org".into(),
        }
    }
}

impl ReferenceEndpoints {
    /// The address `reference` is looked up at on `source`: by its DOI where it gives one, else as a
    /// search for its title. None when it gives neither.
    pub fn lookup(&self, source: Source, reference: &Reference) -> Option<String> {
        let rows = CANDIDATES.to_string();
        Some(match (source, &reference.doi) {
            (Source::Crossref, Some(doi)) => match url::Url::parse(&self.crossref) {
                Ok(mut url) => {
                    // The DOI as one segment of the path, its own slash encoded.
                    url.path_segments_mut()
                        .ok()?
                        .pop_if_empty()
                        .extend(["works", doi]);
                    url.into()
                }
                Err(_) => format!("{}/works/{doi}", self.crossref),
            },
            (Source::OpenAlex, Some(doi)) => address(
                &self.openalex,
                "/works",
                &[
                    ("filter", &format!("doi:{doi}")),
                    ("per-page", "1"),
                    ("select", OPENALEX_FIELDS),
                ],
            ),
            (Source::Crossref, None) => {
                reference.title.as_ref()?;
                address(
                    &self.crossref,
                    "/works",
                    &[
                        ("query.bibliographic", &reference.query()),
                        ("rows", &rows),
                        ("select", CROSSREF_FIELDS),
                    ],
                )
            }
            (Source::OpenAlex, None) => address(
                &self.openalex,
                "/works",
                &[
                    ("search", reference.title.as_deref()?),
                    ("per-page", &rows),
                    ("select", OPENALEX_FIELDS),
                ],
            ),
        })
    }
}

const CROSSREF_FIELDS: &str =
    "DOI,title,subtitle,author,issued,published,published-print,published-online";
const OPENALEX_FIELDS: &str = "doi,title,display_name,publication_year,authorships";

/// What a source gave for one lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fetched {
    /// Its answer, as it sent it.
    Found(Vec<u8>),
    /// It has nothing at that address.
    NotThere,
    /// It could not be asked, or refused; why, in plain words.
    Failed(String),
}

/// What looks a reference up: one call to a source, at an address [`ReferenceEndpoints::lookup`] built.
pub trait Lookup: Sync {
    fn fetch(&self, source: Source, url: String) -> impl Future<Output = Fetched> + Send;
}

/// The lookup the app makes: each call through the egress gateway as a search, so it goes out only under
/// "Web search on" and is in the outbound log by its host.
pub struct GatewayLookup<'a> {
    pub gateway: &'a Gateway,
    /// The project the lookups are recorded against.
    pub project: Option<&'a str>,
}

impl Lookup for GatewayLookup<'_> {
    async fn fetch(&self, _source: Source, url: String) -> Fetched {
        let request = get(url).for_project(self.project.map(str::to_string));
        match self.gateway.send(request).await {
            Err(e) => Fetched::Failed(e.entry().message.trim_end_matches('.').to_string()),
            Ok(resp) if resp.status == 404 => Fetched::NotThere,
            Ok(resp) if !resp.is_success() => {
                Fetched::Failed(format!("it answered {}", resp.status))
            }
            Ok(resp) => Fetched::Found(resp.body.to_vec()),
        }
    }
}

/// What a check of one reference came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checked {
    /// A work at `source` agrees with everything the reference gives.
    Verified { source: Source },
    /// No such work was found, or the check could not be made; why, in plain words with no full stop.
    NotVerified { why: String },
}

impl Checked {
    /// A reference that was not looked up at all, and why.
    pub fn not_looked_up(why: impl Into<String>) -> Self {
        Checked::NotVerified { why: why.into() }
    }

    pub fn is_verified(&self) -> bool {
        matches!(self, Checked::Verified { .. })
    }

    /// What is shown beside an unverified reference; nothing beside a verified one.
    pub fn mark(&self, reference: &Reference) -> Option<String> {
        match self {
            Checked::Verified { .. } => None,
            Checked::NotVerified { why } => Some(format!(
                "{NOT_VERIFIED}: \"{}\": {}.",
                reference.written,
                why.trim().trim_end_matches('.')
            )),
        }
    }
}

/// Checks one reference: Crossref, then OpenAlex, stopping at the first that has a work agreeing with
/// all the reference gives. One with neither a title nor a DOI is not verified, and nothing is asked.
pub async fn check<L: Lookup>(
    lookup: &L,
    at: &ReferenceEndpoints,
    reference: &Reference,
) -> Checked {
    let mut whys = Vec::new();
    for source in Source::ORDER {
        let name = source.name();
        let Some(url) = at.lookup(source, reference) else {
            return Checked::not_looked_up("it gives no title or DOI to look up");
        };
        let by_doi = reference.doi.is_some();
        let nothing = || match by_doi {
            true => format!("{name} has no work with that DOI"),
            false => format!("{name} has no work with that title"),
        };
        let body = match lookup.fetch(source, url).await {
            Fetched::Found(body) => body,
            Fetched::NotThere => {
                whys.push(nothing());
                continue;
            }
            Fetched::Failed(why) => {
                whys.push(format!("{name} could not be asked ({why})"));
                continue;
            }
        };
        let Ok(works) = works(source, by_doi, &body) else {
            whys.push(format!("{name}'s answer could not be read"));
            continue;
        };
        if works.iter().any(|w| differs(reference, w).is_empty()) {
            return Checked::Verified { source };
        }
        // The nearest it has: the work with that DOI, or one with that title, and what it has otherwise.
        let near = works.iter().find(|w| match by_doi {
            true => w.doi == reference.doi,
            false => !differs(reference, w).contains(&"title"),
        });
        whys.push(match near {
            Some(w) => format!(
                "{name} lists that {} with a different {}",
                if by_doi { "DOI" } else { "title" },
                and(&differs(reference, w))
            ),
            None => nothing(),
        });
    }
    Checked::NotVerified {
        why: whys.join("; "),
    }
}

fn and(parts: &[&str]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// An author as a source gives one: a family name, or a whole name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Author {
    Family(String),
    Whole(String),
}

/// A work as a source lists it: what a reference is held against.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Work {
    doi: Option<String>,
    titles: Vec<String>,
    authors: Vec<Author>,
    years: Vec<u16>,
}

/// What `reference` gives that `work` does not agree with; empty when the work is the reference's. A
/// field the work lacks agrees with nothing.
fn differs(reference: &Reference, work: &Work) -> Vec<&'static str> {
    let mut out = Vec::new();
    if reference.doi.is_some() && reference.doi != work.doi {
        out.push("DOI");
    }
    if let Some(title) = &reference.title {
        let title = words(title);
        if !work.titles.iter().any(|t| same_title(&title, t)) {
            out.push("title");
        }
    }
    if let Some(first) = reference.authors.first() {
        if !work.authors.first().is_some_and(|a| same_author(first, a)) {
            out.push("first author");
        } else if reference.initials
            && !reference.authors[1..]
                .iter()
                .all(|ours| work.authors.iter().any(|a| same_author(ours, a)))
        {
            // Authors written out in full are each the work's; a citation's are not all written.
            out.push("co-author");
        }
    }
    if let Some(year) = reference.year
        && !work.years.contains(&year)
    {
        out.push("year");
    }
    out
}

/// Whether a reference's title, as its words, is the work's: the same words, or the work's up to a
/// question or exclamation mark in it, where a reference written out stops its title and the work's
/// goes on to a subtitle.
fn same_title(ours: &[String], theirs: &str) -> bool {
    if words(theirs) == ours {
        return true;
    }
    let theirs = plain(theirs);
    theirs
        .char_indices()
        .filter(|(_, c)| matches!(c, '?' | '!'))
        .any(|(i, _)| words(&theirs[..i]) == ours)
}

/// Whether a surname as written is the author's: the family name's last words, so a particle before it
/// (`van der`) may be written or not; of a whole name its last words, or its first when the family name
/// leads (`Family, Given`).
fn same_author(surname: &str, author: &Author) -> bool {
    let ours = words(surname);
    if ours.is_empty() {
        return false;
    }
    match author {
        Author::Family(family) => {
            let theirs = words(family);
            !theirs.is_empty() && (theirs.ends_with(&ours) || ours.ends_with(&theirs))
        }
        Author::Whole(name) => {
            let theirs = words(name);
            theirs.ends_with(&ours) || (name.contains(',') && theirs.starts_with(&ours))
        }
    }
}

/// A letter without its accent, in lower case, so a name or a title written either way is the same.
fn fold(c: char, out: &mut String) {
    for c in c.to_lowercase() {
        let plain = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
            'ç' | 'ć' | 'č' | 'ĉ' => "c",
            'ď' | 'đ' => "d",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => "e",
            'ğ' => "g",
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => "i",
            'ł' | 'ľ' => "l",
            'ñ' | 'ń' | 'ň' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => "o",
            'ř' => "r",
            'ś' | 'š' | 'ş' | 'ș' => "s",
            'ť' | 'ţ' | 'ț' => "t",
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'ų' => "u",
            'ý' | 'ÿ' => "y",
            'ź' | 'ż' | 'ž' => "z",
            'ß' => "ss",
            'æ' => "ae",
            'œ' => "oe",
            other => {
                out.push(other);
                continue;
            }
        };
        out.push_str(plain);
    }
}

/// A title or a name as it is compared: markup out, accents folded, lower case, its words alone.
fn words(text: &str) -> Vec<String> {
    let mut folded = String::new();
    for c in plain(text).chars() {
        match c {
            // An apostrophe joins a word, as a hyphen parts one: O'Neil and ONeil are the same.
            '\'' | '’' => {}
            c if c.is_alphanumeric() => fold(c, &mut folded),
            _ => folded.push(' '),
        }
    }
    folded.split_whitespace().map(str::to_string).collect()
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::String(s) => vec![s.clone()],
        Value::Array(all) => all
            .iter()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

fn bare_doi(text: &str) -> Option<String> {
    let lower = text.trim().to_lowercase();
    let at = lower.find("10.")?;
    Some(lower[at..].to_string()).filter(|d| d.contains('/'))
}

fn crossref_work(m: &Value) -> Work {
    let titles = strings(&m["title"]);
    let subtitles = strings(&m["subtitle"]);
    let with_subtitles = titles
        .iter()
        .flat_map(|t| subtitles.iter().map(move |s| format!("{t} {s}")))
        .collect::<Vec<_>>();
    Work {
        doi: m["DOI"].as_str().and_then(bare_doi),
        authors: m["author"]
            .as_array()
            .map(|all| {
                all.iter()
                    .filter_map(|a| a["family"].as_str().or_else(|| a["name"].as_str()))
                    .map(|f| Author::Family(f.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
        years: ["issued", "published", "published-print", "published-online"]
            .iter()
            .filter_map(|k| m[*k]["date-parts"][0][0].as_u64())
            .filter_map(|y| u16::try_from(y).ok())
            .collect(),
        titles: titles.into_iter().chain(with_subtitles).collect(),
    }
}

fn openalex_work(w: &Value) -> Work {
    Work {
        doi: w["doi"].as_str().and_then(bare_doi),
        titles: [&w["title"], &w["display_name"]]
            .into_iter()
            .flat_map(strings)
            .collect(),
        authors: w["authorships"]
            .as_array()
            .map(|all| {
                all.iter()
                    .filter_map(|a| {
                        a["author"]["display_name"]
                            .as_str()
                            .or_else(|| a["raw_author_name"].as_str())
                    })
                    .map(|n| Author::Whole(n.to_string()))
                    .collect()
            })
            .unwrap_or_default(),
        years: w["publication_year"]
            .as_u64()
            .and_then(|y| u16::try_from(y).ok())
            .into_iter()
            .collect(),
    }
}

/// The works in a source's answer: Crossref's one work by DOI (`message`) or its list (`message.items`),
/// OpenAlex's list (`results`). An answer of another shape is not read as "no such work".
fn works(source: Source, by_doi: bool, body: &[u8]) -> Result<Vec<Work>, ()> {
    let v: Value = serde_json::from_slice(body).map_err(|_| ())?;
    match (source, by_doi) {
        (Source::Crossref, true) => match &v["message"] {
            m @ Value::Object(_) => Ok(vec![crossref_work(m)]),
            _ => Err(()),
        },
        (Source::Crossref, false) => v["message"]["items"]
            .as_array()
            .map(|all| all.iter().map(crossref_work).collect())
            .ok_or(()),
        (Source::OpenAlex, _) => v["results"]
            .as_array()
            .map(|all| all.iter().map(openalex_work).collect())
            .ok_or(()),
    }
}

/// Words that open a sentence or lead to a citation, and are no author's name.
const NOT_AUTHORS: &[&str] = &[
    "the",
    "a",
    "an",
    "this",
    "that",
    "these",
    "those",
    "in",
    "on",
    "at",
    "by",
    "for",
    "of",
    "to",
    "from",
    "with",
    "as",
    "but",
    "or",
    "nor",
    "so",
    "yet",
    "if",
    "it",
    "when",
    "while",
    "after",
    "before",
    "because",
    "although",
    "since",
    "whereas",
    "however",
    "moreover",
    "furthermore",
    "similarly",
    "instead",
    "thus",
    "hence",
    "also",
    "later",
    "earlier",
    "here",
    "there",
    "then",
    "first",
    "second",
    "third",
    "finally",
    "indeed",
    "recently",
    "both",
    "see",
    "according",
    "following",
    "unlike",
    "like",
    "per",
    "compare",
    "meanwhile",
    "notably",
    "specifically",
    "additionally",
    "conversely",
    "likewise",
    "overall",
];

/// Words written small before a family name and part of it.
const PARTICLES: &[&str] = &[
    "van", "von", "de", "der", "den", "del", "della", "di", "da", "dos", "du", "la", "le", "ten",
    "ter", "bin", "ibn",
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Name(String),
    Initials,
    Joiner,
    Et,
    Al,
    Particle,
    Other,
}

/// One word of an author list, and whether a comma closes it.
fn token(word: &str) -> (Token, bool) {
    let comma = word.ends_with(',');
    let w = word.trim_end_matches([',', ';']);
    let w = w
        .strip_suffix("'s")
        .or_else(|| w.strip_suffix("’s"))
        .unwrap_or(w);
    let lower = w.to_lowercase();
    let kind = match lower.as_str() {
        "and" | "&" => Token::Joiner,
        "et" => Token::Et,
        "al." | "al" => Token::Al,
        l if PARTICLES.contains(&l) && w == lower => Token::Particle,
        l if NOT_AUTHORS.contains(&l) => Token::Other,
        _ if is_initials(w) => Token::Initials,
        _ if is_name(w) => Token::Name(w.to_string()),
        _ => Token::Other,
    };
    (kind, comma)
}

/// `J.`, `J.K.` or `J.-P.`: capitals, each closed by a full stop.
fn is_initials(w: &str) -> bool {
    let mut letters = 0;
    let mut chars = w.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '-' if letters > 0 && chars.peek().is_some() => {}
            c if c.is_uppercase() && chars.next() == Some('.') => letters += 1,
            _ => return false,
        }
    }
    letters > 0
}

/// A word that can be a person's name: a capital, then letters, hyphens or apostrophes, some small.
fn is_name(w: &str) -> bool {
    let mut chars = w.chars();
    chars.next().is_some_and(char::is_uppercase)
        && w.chars().count() >= 2
        && w.chars()
            .all(|c| c.is_alphabetic() || matches!(c, '-' | '\'' | '’'))
        && w.chars().any(char::is_lowercase)
}

/// How an author list is written, from the surest that it is one to the least.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Surname first, closed by initials (`Tarn, J., & Voss, K.`): a reference written out.
    WrittenOut,
    /// Closed by `et al.`: a citation in passing, and nothing else.
    EtAl,
    /// Names joined by `and` or `&`: a citation in passing, or two months, places or people.
    Joined,
    /// One name: a citation in passing, or any capitalised word.
    Lone,
}

/// An author list read backwards from where it ends.
struct Authors {
    /// Where the list starts in the text.
    start: usize,
    surnames: Vec<String>,
    form: Form,
}

/// The author list that ends at `end`, looked for no earlier than `floor`: surnames, with initials or
/// given names, joined by commas, `and` or `&`, or closed by `et al.`, and how it is written.
fn authors_before(text: &str, floor: usize, end: usize) -> Option<Authors> {
    let mut from = floor.max(end.saturating_sub(AUTHORS_WINDOW));
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let window = text.get(from..end)?;
    let mut list: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for word in window.split_whitespace() {
        let off = at + window[at..].find(word)?;
        list.push((from + off, word));
        at = off + word.len();
    }
    #[derive(PartialEq)]
    enum Later {
        Nothing,
        Surname,
        Given,
        Other,
    }
    let (mut surnames, mut start) = (Vec::new(), None);
    let (mut et_al, mut pair, mut closed_by_initials, mut joined) = (false, false, false, false);
    let mut later = Later::Nothing;
    let mut k = list.len();
    while k > 0 {
        let (off, word) = list[k - 1];
        let (kind, comma) = token(word);
        match kind {
            Token::Al if k >= 2 && token(list[k - 2].1).0 == Token::Et && surnames.is_empty() => {
                et_al = true;
                later = Later::Other;
                k -= 2;
                continue;
            }
            Token::Joiner if later != Later::Nothing && !joined => {
                joined = true;
                later = Later::Other;
            }
            Token::Initials => {
                // Initials after the last surname (`Tarn, J.`, `Tarn, J., et al.`) close a list written
                // out; those before one (`J. Tarn`) are how any person is named in passing.
                closed_by_initials |= surnames.is_empty();
                start = Some(off);
                later = Later::Other;
            }
            Token::Particle if later == Later::Surname => {
                start = Some(off);
            }
            // A name straight before a surname, no comma between, is its given name: once.
            Token::Name(_) if later == Later::Surname && !comma => {
                start = Some(off);
                later = Later::Given;
            }
            Token::Name(_) if later == Later::Given && !comma => break,
            Token::Name(name) => {
                if joined && !surnames.is_empty() {
                    pair = true;
                }
                joined = false;
                surnames.push(name);
                start = Some(off);
                later = Later::Surname;
            }
            _ => break,
        }
        k -= 1;
    }
    surnames.reverse();
    let start = start?;
    let form = match (closed_by_initials, et_al, pair) {
        (true, _, _) => Form::WrittenOut,
        (false, true, _) => Form::EtAl,
        (false, false, true) => Form::Joined,
        (false, false, false) => Form::Lone,
    };
    (!surnames.is_empty()).then_some(Authors {
        start,
        surnames,
        form,
    })
}

/// Words a full stop closes without ending a sentence, in lower case with the stop left off.
const ABBREVIATIONS: &[&str] = &[
    "vs", "cf", "st", "dr", "mr", "mrs", "ms", "prof", "vol", "fig", "approx", "ca", "inc", "ltd",
    "jr", "sr",
];

/// Whether the full stop after `before` closes an abbreviation, not a title: one of
/// [`ABBREVIATIONS`], or single letters each with its stop (`U.S.`, `e.g.`).
fn abbreviated(before: &str) -> bool {
    let word = before
        .rsplit(char::is_whitespace)
        .next()
        .unwrap_or_default()
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    let letters = word.split('.').collect::<Vec<_>>();
    ABBREVIATIONS.contains(&word.as_str())
        || (letters.len() >= 2
            && letters
                .iter()
                .all(|l| l.chars().count() == 1 && l.chars().all(char::is_alphabetic)))
}

/// Whether what lies between a citation with no title and a DOI only leads to the DOI: punctuation,
/// and `doi:` or its address. Any other word between them, and the DOI is not the citation's.
fn only_leads_to_a_doi(gap: &str) -> bool {
    let gap = gap.to_lowercase();
    let mut rest = gap.trim_end();
    for lead in [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi.org/",
        "doi:",
        "doi",
    ] {
        if let Some(before) = rest.strip_suffix(lead) {
            rest = before;
            break;
        }
    }
    !rest.chars().any(char::is_alphanumeric)
}

/// A year as a reference gives one: four digits standing alone, a letter after them allowed (`2019a`).
/// Its place, where it ends, and the year.
fn years(text: &str) -> Vec<(usize, usize, u16)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let digits = bytes[i..i + 4].iter().all(u8::is_ascii_digit);
        let before = i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'.');
        if !(digits && before) {
            i += 1;
            continue;
        }
        let mut end = i + 4;
        if bytes.get(end).is_some_and(u8::is_ascii_lowercase)
            && !bytes.get(end + 1).is_some_and(u8::is_ascii_alphanumeric)
        {
            end += 1;
        }
        let after = !bytes.get(end).is_some_and(u8::is_ascii_alphanumeric);
        match text[i..i + 4].parse::<u16>() {
            Ok(year) if after && (1500..2100).contains(&year) => {
                out.push((i, end, year));
                i = end;
            }
            _ => i += 4,
        }
    }
    out
}

/// The title after a year's closing bracket: one in quotation marks, or, after a full stop and an
/// author list with initials, the sentence that follows, which a full stop closing an abbreviation
/// (`vs.`, `U.S.`) does not end. Its text and where it ends.
fn title_after(text: &str, close: usize, initials: bool) -> Option<(String, usize)> {
    let rest = &text[close + 1..];
    let after = rest.trim_start();
    let stopped = after.starts_with('.');
    let lead = after.trim_start_matches(['.', ',', ':']).trim_start();
    let at = close + 1 + (rest.len() - lead.len());
    let closer = match lead.chars().next()? {
        '"' => Some('"'),
        '“' => Some('”'),
        '‘' => Some('’'),
        _ => None,
    };
    let (title, end) = match closer {
        Some(closer) => {
            let open = lead.chars().next()?.len_utf8();
            let len = lead[open..].find(closer)?;
            (&lead[open..open + len], at + open + len + closer.len_utf8())
        }
        None if stopped && initials => {
            let len = lead
                .char_indices()
                .find(|(i, c)| {
                    matches!(c, '.' | '?' | '!')
                        && lead[i + c.len_utf8()..]
                            .chars()
                            .next()
                            .is_none_or(char::is_whitespace)
                        && !(*c == '.' && abbreviated(&lead[..*i]))
                })
                .map(|(i, c)| if c == '.' { i } else { i + c.len_utf8() })
                .unwrap_or(lead.len());
            (&lead[..len], at + len)
        }
        None => return None,
    };
    let title = title
        .trim()
        .trim_end_matches(['.', ','])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (title.split(' ').count() >= 2 && title.chars().count() >= 8).then_some((title, end))
}

/// The DOIs a text writes, each with its place and where it ends: `10.`, four to nine digits, a slash and
/// what follows up to white space, the punctuation that closes a sentence or a bracket left off.
fn dois(text: &str) -> Vec<(usize, usize, String)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find("10.") {
        let start = from + found;
        from = start + 3;
        let before =
            start == 0 || (!bytes[start - 1].is_ascii_alphanumeric() && bytes[start - 1] != b'.');
        let digits = bytes[start + 3..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let slash = start + 3 + digits;
        if !before || !(4..=9).contains(&digits) || bytes.get(slash) != Some(&b'/') {
            continue;
        }
        let tail = &text[slash + 1..];
        let len = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '<' | '>' | '“' | '”'))
            .unwrap_or(tail.len());
        let mut suffix = &tail[..len];
        loop {
            let opens = |open: char| suffix.matches(open).count();
            let cut = match suffix.chars().last() {
                Some('.' | ',' | ';' | ':' | '\'' | '’') => true,
                Some(')') => opens('(') < opens(')'),
                Some(']') => opens('[') < opens(']'),
                _ => false,
            };
            if !cut {
                break;
            }
            suffix = &suffix[..suffix.len() - suffix.chars().last().map_or(0, char::len_utf8)];
        }
        if suffix.is_empty() {
            continue;
        }
        let end = slash + 1 + suffix.len();
        out.push((start, end, text[start..end].to_lowercase()));
        from = end;
    }
    out
}

fn written(text: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= WRITTEN_MAX {
        return one;
    }
    let cut: String = one.chars().take(WRITTEN_MAX).collect();
    format!("{}…", cut.trim_end())
}

/// What `text` writes that is, or may be, a scholarly reference, each list in the order written.
///
/// A reference, unmistakably:
///
/// - authors and a year in brackets, where the authors are written out surname first with initials
///   (`Tarn, J., & Voss, K. (2019). Title.`), are closed by `et al.` (`Tarn et al. (2019)`,
///   `(Tarn et al., 2019)`), or are followed by a title in quotation marks or a DOI
///   (`Tarn and Voss (2019), "Title"`). The title is the one in quotation marks, or the sentence after a
///   full stop that follows authors written out;
/// - a DOI, alone or closing such a reference: straight after one with no title, or within a few lines
///   of one with a title, where the journal and its pages lie between.
///
/// A possible citation: names joined by `and` or `&`, or one name, and a year, with nothing else
/// (`Tarn and Voss (2019)`, `(Tarn, 2019)`). Nothing in the words tells these from
/// `Europe and Asia (2023)` or `In March (2020)`.
pub fn find(text: &str) -> Found {
    struct Placed {
        start: usize,
        end: usize,
        /// Its authors or its title say it is a reference, whether or not a DOI follows.
        sure: bool,
        reference: Reference,
    }
    let mut found: Vec<Placed> = Vec::new();
    let mut lone: Vec<Reference> = Vec::new();
    for (at, year_end, year) in years(text) {
        let Some(open) = text[..at]
            .rfind('(')
            .filter(|o| !text[*o..at].contains(')'))
        else {
            continue;
        };
        let Some(close) = text[year_end..]
            .find(')')
            .map(|c| year_end + c)
            .filter(|c| !text[year_end..*c].contains('(') && c - year_end <= 40)
        else {
            continue;
        };
        let inside = text[open + 1..at].trim_end();
        // The year alone in its brackets has its authors before them; else they are inside, after the
        // bracket or the last semicolon.
        let (authors, title) = if inside.is_empty() {
            let Some(authors) = authors_before(text, 0, open) else {
                continue;
            };
            // One name before a year is never given a title: `the Budget (2024) "sets out"` is no work.
            let title = match authors.form {
                Form::Lone => None,
                form => title_after(text, close, form == Form::WrittenOut),
            };
            (authors, title)
        } else {
            let floor = open + 1 + inside.rfind(';').map_or(0, |s| s + 1);
            let Some(authors) = authors_before(text, floor, at) else {
                continue;
            };
            (authors, None)
        };
        if found.last().is_some_and(|f| f.end > authors.start) {
            continue;
        }
        // Authors inside the brackets end at their year: another citation may follow in the same ones.
        let end = match (&title, inside.is_empty()) {
            (Some((_, end)), _) => *end,
            (None, true) => close + 1,
            (None, false) => year_end,
        };
        let sure = matches!(authors.form, Form::WrittenOut | Form::EtAl) || title.is_some();
        let reference = Reference {
            written: written(&text[authors.start..end]),
            authors: authors.surnames,
            initials: authors.form == Form::WrittenOut,
            year: Some(year),
            title: title.map(|(t, _)| t),
            doi: None,
        };
        // One name and a year stands apart: it owns no DOI and is in no other reference's way.
        match authors.form {
            Form::Lone => lone.push(reference),
            _ => found.push(Placed {
                start: authors.start,
                end,
                sure,
                reference,
            }),
        }
    }
    for (start, end, doi) in dois(text) {
        // A DOI closes the reference written just before it; any other stands alone.
        let owner = found.iter().rposition(|f| f.start <= start).filter(|i| {
            let f = &found[*i];
            let near = match f.reference.title {
                Some(_) => start.saturating_sub(f.end) <= DOI_AFTER_TITLED,
                None => {
                    start.saturating_sub(f.end) <= DOI_AFTER_UNTITLED
                        && text.get(f.end..start).is_some_and(only_leads_to_a_doi)
                }
            };
            f.reference.doi.is_none() && near
        });
        match owner {
            Some(i) => {
                found[i].reference.doi = Some(doi);
                found[i].end = found[i].end.max(end);
                found[i].sure = true;
                found[i].reference.written = written(&text[found[i].start..found[i].end]);
            }
            None => {
                let i = found.partition_point(|f| f.start <= start);
                found.insert(
                    i,
                    Placed {
                        start,
                        end,
                        sure: true,
                        reference: Reference {
                            written: written(&text[start..end]),
                            authors: Vec::new(),
                            initials: false,
                            year: None,
                            title: None,
                            doi: Some(doi),
                        },
                    },
                );
            }
        }
    }
    let (sure, joined): (Vec<Placed>, Vec<Placed>) = found.into_iter().partition(|f| f.sure);
    Found {
        references: sure.into_iter().map(|f| f.reference).collect(),
        possible: joined
            .into_iter()
            .map(|f| f.reference)
            .chain(lone)
            .collect(),
    }
}

/// The scholarly references `text` unmistakably writes out, in the order written: [`find`]'s, without
/// its possible citations.
pub fn references_in(text: &str) -> Vec<Reference> {
    find(text).references
}

#[cfg(test)]
mod tests;
