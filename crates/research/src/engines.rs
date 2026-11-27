//! The search engines: which there are, which the person switched on, the request each is sent and how
//! its answer is read into [`SearchResult`]s. Building a request and reading an answer are pure; the
//! call itself is [`crate::Search`]'s, through the gateway.

use crate::ResearchError;
use cc_egress::{HostPort, OutboundRequest, Purpose};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How a scraped engine is labelled wherever it is listed (ADR 0018).
pub const AT_YOUR_OWN_RISK: &str = "at your own risk";

/// The most results one engine is asked for: the main web search and a SearXNG instance.
const WEB_RESULTS: usize = 10;
/// The most results an encyclopaedia or a knowledge base is asked for.
const REFERENCE_RESULTS: usize = 5;
/// A snippet is cut at about this many characters.
const SNIPPET_MAX: usize = 300;

/// A search engine the app knows of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Engine {
    Brave,
    Searxng,
    Wikipedia,
    Wikidata,
    Bing,
    DuckDuckGo,
    GoogleHtml,
}

impl Engine {
    /// The engines with an API or an open endpoint, in the order they are asked and their results taken.
    pub const API: [Engine; 4] = [
        Engine::Brave,
        Engine::Searxng,
        Engine::Wikipedia,
        Engine::Wikidata,
    ];
    /// The scraped engines: listed, off and labelled [`AT_YOUR_OWN_RISK`]; nothing here runs one.
    pub const SCRAPED: [Engine; 3] = [Engine::Bing, Engine::DuckDuckGo, Engine::GoogleHtml];

    /// The engine's name as the person reads it.
    pub fn name(self) -> &'static str {
        match self {
            Engine::Brave => "Brave Search",
            Engine::Searxng => "SearXNG",
            Engine::Wikipedia => "Wikipedia",
            Engine::Wikidata => "Wikidata",
            Engine::Bing => "Bing",
            Engine::DuckDuckGo => "DuckDuckGo",
            Engine::GoogleHtml => "Google",
        }
    }

    /// Whether its results would be scraped from pages made for people, with no API.
    pub fn is_scraped(self) -> bool {
        Engine::SCRAPED.contains(&self)
    }
}

/// One result of a search: a lead to read, never a source to cite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub engine: Engine,
}

/// The engines the person chose. Brave is the main web search once its key is in the keychain;
/// Wikipedia and Wikidata are open endpoints, on; a SearXNG instance is off until its address is given.
/// A scraped engine has no switch here: it is off. A kept choice that names only some of them keeps
/// those, the rest as they start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Engines {
    pub brave: bool,
    pub wikipedia: bool,
    pub wikidata: bool,
    /// The address of a SearXNG instance the person runs, as [`Engines::searxng_at`] keeps it.
    pub searxng: Option<String>,
}

impl Default for Engines {
    fn default() -> Self {
        Engines {
            brave: true,
            wikipedia: true,
            wikidata: true,
            searxng: None,
        }
    }
}

/// One engine as a list of them shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub engine: Engine,
    /// Switched on. A scraped engine never is.
    pub on: bool,
    /// On, and with what it needs to be asked: Brave its key, SearXNG its address.
    pub runs: bool,
    /// Its state in the person's words.
    pub words: String,
}

impl Engines {
    /// Every engine off: what a kept choice that cannot be read comes to, so nothing the person switched
    /// off is asked again.
    pub fn none() -> Self {
        Engines {
            brave: false,
            wikipedia: false,
            wikidata: false,
            searxng: None,
        }
    }

    /// A SearXNG address as it is kept: an `http` or `https` address with a host, with no query, fragment
    /// or trailing slash. Anything else is refused, in words.
    pub fn searxng_at(address: &str) -> Result<String, ResearchError> {
        let bad = || ResearchError::BadAddress {
            address: crate::pages::without_sign_in(address),
        };
        let mut url = url::Url::parse(address.trim()).map_err(|_| bad())?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
            return Err(bad());
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(bad());
        }
        url.set_query(None);
        url.set_fragment(None);
        Ok(url.as_str().trim_end_matches('/').to_string())
    }

    /// The exact host and port of the SearXNG instance, as the gateway admits it for a search.
    pub fn searxng_host(&self) -> Option<HostPort> {
        self.searxng
            .as_deref()
            .and_then(|a| HostPort::parse(a).ok())
    }

    /// Whether `engine` is switched on. A scraped engine never is.
    pub fn is_on(&self, engine: Engine) -> bool {
        match engine {
            Engine::Brave => self.brave,
            Engine::Searxng => self.searxng.is_some(),
            Engine::Wikipedia => self.wikipedia,
            Engine::Wikidata => self.wikidata,
            Engine::Bing | Engine::DuckDuckGo | Engine::GoogleHtml => false,
        }
    }

    /// The engines a search would ask, given whether the keychain holds Brave's key.
    pub fn asked(&self, has_brave_key: bool) -> Vec<Engine> {
        Engine::API
            .into_iter()
            .filter(|e| self.is_on(*e) && (*e != Engine::Brave || has_brave_key))
            .collect()
    }

    /// Every engine the app knows of, those with an API first, each with its state in words.
    pub fn listed(&self, has_brave_key: bool) -> Vec<Listed> {
        let api = Engine::API.into_iter().map(|engine| {
            let on = self.is_on(engine);
            let runs = on && (engine != Engine::Brave || has_brave_key);
            let words = match (engine, on) {
                (Engine::Brave, true) if has_brave_key => {
                    "On: the main web search, with your API key from the keychain.".to_string()
                }
                (Engine::Brave, true) => {
                    "Waiting for your Brave Search API key: it is used once you add one.".into()
                }
                (Engine::Searxng, true) => format!(
                    "On: the instance you run at {}.",
                    self.searxng.as_deref().unwrap_or_default()
                ),
                (Engine::Searxng, false) => {
                    "Off until you give the address of an instance you run.".into()
                }
                (_, true) => "On: an open endpoint, with no key.".into(),
                (_, false) => "Off.".into(),
            };
            Listed {
                engine,
                on,
                runs,
                words,
            }
        });
        let scraped = Engine::SCRAPED.into_iter().map(|engine| Listed {
            engine,
            on: false,
            runs: false,
            words: format!("Off: a scraped engine, {AT_YOUR_OWN_RISK}. This app does not run it."),
        });
        api.chain(scraped).collect()
    }
}

/// Where each public engine is reached. A test points them at its stub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub brave: String,
    /// English Wikipedia (an `assumption`: the language is not yet the person's choice).
    pub wikipedia: String,
    pub wikidata: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Endpoints {
            brave: "https://api.search.brave.com".into(),
            wikipedia: "https://en.wikipedia.org".into(),
            wikidata: "https://www.wikidata.org".into(),
        }
    }
}

/// `base` with `path` after it and `pairs` as its query, each value encoded.
pub(crate) fn address(base: &str, path: &str, pairs: &[(&str, &str)]) -> String {
    let joined = format!("{}{path}", base.trim_end_matches('/'));
    match url::Url::parse(&joined) {
        Ok(mut url) => {
            url.query_pairs_mut().extend_pairs(pairs);
            url.into()
        }
        // An address that cannot be read goes to the gateway as it is, which refuses it in words.
        Err(_) => joined,
    }
}

pub(crate) fn get(url: String) -> OutboundRequest {
    let mut req = OutboundRequest::get(url, Purpose::Search);
    req.headers
        .push(("accept".into(), "application/json".into()));
    req
}

/// Brave's web search: `GET /res/v1/web/search`, the key in `X-Subscription-Token`.
pub(crate) fn brave_request(base: &str, query: &str, key: &str) -> OutboundRequest {
    let count = WEB_RESULTS.to_string();
    let mut req = get(address(
        base,
        "/res/v1/web/search",
        &[("q", query), ("count", &count)],
    ));
    req.headers
        .push(("x-subscription-token".into(), key.to_string()));
    req
}

/// A SearXNG instance's search as JSON: `GET /search?format=json`.
pub(crate) fn searxng_request(base: &str, query: &str) -> OutboundRequest {
    get(address(
        base,
        "/search",
        &[("q", query), ("format", "json")],
    ))
}

/// Wikipedia's full-text search: MediaWiki's `action=query&list=search`.
pub(crate) fn wikipedia_request(base: &str, query: &str) -> OutboundRequest {
    let limit = REFERENCE_RESULTS.to_string();
    get(address(
        base,
        "/w/api.php",
        &[
            ("action", "query"),
            ("list", "search"),
            ("srsearch", query),
            ("srlimit", &limit),
            ("format", "json"),
            ("utf8", "1"),
        ],
    ))
}

/// Wikidata's entity search: `action=wbsearchentities`.
pub(crate) fn wikidata_request(base: &str, query: &str) -> OutboundRequest {
    let limit = REFERENCE_RESULTS.to_string();
    get(address(
        base,
        "/w/api.php",
        &[
            ("action", "wbsearchentities"),
            ("search", query),
            ("language", "en"),
            ("uselang", "en"),
            ("type", "item"),
            ("limit", &limit),
            ("format", "json"),
        ],
    ))
}

/// Text as a result shows it: markup taken out (engines mark the matched words), the common entities
/// read, runs of white space made one space. Markup is a `<` followed at once by a letter, `/` or `!`
/// and closed by a `>`; any other `<` is the text's own (`a < b`, `<5 mm`) and is kept with what follows.
pub(crate) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let opens = after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
        match after.find('>') {
            Some(end) if opens => rest = &after[end + 1..],
            _ => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    let read = out
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#039;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");
    read.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn snippet(text: &str) -> String {
    let text = plain(text);
    if text.chars().count() <= SNIPPET_MAX {
        return text;
    }
    let cut: String = text.chars().take(SNIPPET_MAX).collect();
    format!("{}…", cut.trim_end())
}

/// A result, when it has a web address to read: one with none, or another kind of address, is no lead.
fn result(title: &str, url: &str, text: &str, engine: Engine) -> Option<SearchResult> {
    let url = url.trim();
    let parsed = url::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    let title = plain(title);
    Some(SearchResult {
        title: if title.is_empty() {
            url.to_string()
        } else {
            title
        },
        url: url.to_string(),
        snippet: snippet(text),
        engine,
    })
}

fn json(body: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(body).map_err(|_| "it is not JSON".to_string())
}

fn list<'a>(v: &'a Value, what: &str) -> Result<&'a Vec<Value>, String> {
    v.as_array().ok_or_else(|| format!("it holds no {what}"))
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

/// Brave's answer: `web.results`, each a title, an address and a description. An answer with no web
/// results at all (a query nothing matched) is no results, not a failure.
pub(crate) fn parse_brave(body: &[u8]) -> Result<Vec<SearchResult>, String> {
    let v = json(body)?;
    if !v.is_object() {
        return Err("it is not a search answer".into());
    }
    if v["web"].is_null() {
        return Ok(Vec::new());
    }
    Ok(list(&v["web"]["results"], "list of web results")?
        .iter()
        .filter_map(|r| {
            result(
                text(r, "title"),
                text(r, "url"),
                text(r, "description"),
                Engine::Brave,
            )
        })
        .collect())
}

/// A SearXNG answer: `results`, each a title, an address and its content. The first [`WEB_RESULTS`].
pub(crate) fn parse_searxng(body: &[u8]) -> Result<Vec<SearchResult>, String> {
    let v = json(body)?;
    Ok(list(&v["results"], "list of results")?
        .iter()
        .filter_map(|r| {
            result(
                text(r, "title"),
                text(r, "url"),
                text(r, "content"),
                Engine::Searxng,
            )
        })
        .take(WEB_RESULTS)
        .collect())
}

/// Wikipedia's answer: `query.search`, each a title and a snippet; its address is the article's, under
/// `base`.
pub(crate) fn parse_wikipedia(base: &str, body: &[u8]) -> Result<Vec<SearchResult>, String> {
    let v = json(body)?;
    Ok(list(&v["query"]["search"], "list of articles")?
        .iter()
        .filter_map(|r| {
            let title = text(r, "title");
            let mut url = url::Url::parse(base).ok()?;
            url.path_segments_mut()
                .ok()?
                .pop_if_empty()
                .extend(["wiki", &title.replace(' ', "_")]);
            result(title, url.as_str(), text(r, "snippet"), Engine::Wikipedia)
        })
        .collect())
}

/// Wikidata's answer: `search`, each an entity with its label, description and address.
pub(crate) fn parse_wikidata(base: &str, body: &[u8]) -> Result<Vec<SearchResult>, String> {
    let v = json(body)?;
    Ok(list(&v["search"], "list of entities")?
        .iter()
        .filter_map(|r| {
            let id = text(r, "id");
            let label = text(r, "label");
            let title = match (label.is_empty(), id.is_empty()) {
                (true, _) => id.to_string(),
                (false, true) => label.to_string(),
                (false, false) => format!("{label} ({id})"),
            };
            let url = match text(r, "url") {
                "" if !text(r, "concepturi").is_empty() => text(r, "concepturi").to_string(),
                "" => format!("{}/wiki/{id}", base.trim_end_matches('/')),
                relative if relative.starts_with("//") => format!("https:{relative}"),
                whole => whole.to_string(),
            };
            result(&title, &url, text(r, "description"), Engine::Wikidata)
        })
        .collect())
}
