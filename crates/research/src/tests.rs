//! Story S079: search the web (E11-Web-Research.md). Every engine is a stub on this machine, reached
//! through the gateway as a configured search host; the keychain is a mock. No test reaches the internet.

use crate::engines::{
    brave_request, parse_brave, parse_searxng, parse_wikidata, parse_wikipedia, searxng_request,
};
use crate::*;
use cc_catalogue::Catalogued;
use cc_egress::testing::StubServer;
use cc_egress::{
    Decision, EgressConfig, EgressError, Gateway, MemorySink, Mode, OutboundLog, Purpose,
};
use cc_models::{Answer, Answers, DecisionModel, ModelsError, Question};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// An invented key, as one is pasted.
const KEY: &str = "BSA-invented-key-0123456789";

/// The four engines as stubs, each answering one search, and a gateway that may reach them to search.
struct Engined {
    brave: StubServer,
    searxng: StubServer,
    wikipedia: StubServer,
    wikidata: StubServer,
    gateway: Gateway,
    sink: MemorySink,
    engines: Engines,
    endpoints: Endpoints,
}

async fn engined(mode: Mode) -> Engined {
    let brave = StubServer::start().await.expect("brave");
    let searxng = StubServer::start().await.expect("searxng");
    let wikipedia = StubServer::start().await.expect("wikipedia");
    let wikidata = StubServer::start().await.expect("wikidata");
    brave.respond_json(
        "/res/v1/web/search",
        200,
        &json!({"type": "search", "web": {"results": [
            {"title": "Harbour <strong>lighting</strong> standards", "url": "https://ports.example.org/lighting",
             "description": "Lanterns &amp; beacons: the <strong>standard</strong> for small harbours."},
            {"title": "Tide tables", "url": "https://tides.example.org/tables", "description": "High and low water."},
            {"title": "No address", "url": "", "description": "Dropped: nothing to read."}
        ]}}),
    );
    searxng.respond_json(
        "/search",
        200,
        &json!({"query": "harbour lighting", "number_of_results": 2, "results": [
            {"title": "Harbour lighting standards", "url": "https://ports.example.org/lighting/",
             "content": "The same page, found again.", "engine": "mojeek"},
            {"title": "A lamplighter's notes", "url": "https://notes.example.org/lamps", "content": "Oil, then gas.", "engine": "mojeek"}
        ]}),
    );
    wikipedia.respond_json(
        "/w/api.php",
        200,
        &json!({"batchcomplete": "", "query": {"searchinfo": {"totalhits": 1}, "search": [
            {"ns": 0, "title": "Leading lights", "pageid": 7,
             "snippet": "A pair of <span class=\"searchmatch\">lights</span> that mark a channel"}
        ]}}),
    );
    wikidata.respond_json(
        "/w/api.php",
        200,
        &json!({"searchinfo": {"search": "harbour lighting"}, "search": [
            {"id": "Q7", "label": "lighthouse", "description": "tower that emits light to guide ships",
             "concepturi": "http://www.wikidata.org/entity/Q7", "url": "//www.wikidata.org/wiki/Q7"}
        ], "success": 1}),
    );
    let (log, sink) = OutboundLog::memory();
    let gateway = Gateway::new(
        EgressConfig {
            mode,
            model_hosts: Vec::new(),
        },
        log,
    )
    .expect("gateway");
    gateway.set_search_hosts(vec![
        brave.host_port(),
        searxng.host_port(),
        wikipedia.host_port(),
        wikidata.host_port(),
    ]);
    let engines = Engines {
        searxng: Some(Engines::searxng_at(&searxng.url()).expect("address")),
        ..Engines::default()
    };
    let endpoints = Endpoints {
        brave: brave.url(),
        wikipedia: wikipedia.url(),
        wikidata: wikidata.url(),
    };
    Engined {
        brave,
        searxng,
        wikipedia,
        wikidata,
        gateway,
        sink,
        engines,
        endpoints,
    }
}

impl Engined {
    fn search<'a>(&'a self, keychain: Option<&'a dyn KeyStore>) -> Search<'a> {
        Search {
            gateway: &self.gateway,
            keychain,
            engines: &self.engines,
            endpoints: &self.endpoints,
            project: Some("p-1"),
        }
    }

    fn asked(&self) -> [usize; 4] {
        [
            self.brave.requests().len(),
            self.searxng.requests().len(),
            self.wikipedia.requests().len(),
            self.wikidata.requests().len(),
        ]
    }
}

fn keyed() -> MemoryKeys {
    let kc = MemoryKeys::new();
    set_brave_key(&kc, Some(KEY)).expect("kept");
    kc
}

/// Each engine is asked its own way, Brave with the key from the keychain in its header, and every
/// answer is read into titles, addresses and snippets; the results are merged, an address given twice
/// kept once; and each query is in the outbound log as a search for the project.
#[tokio::test]
async fn every_engine_is_asked_its_own_way_and_each_query_is_logged_as_a_search() {
    let e = engined(Mode::WebOn).await;
    let kc = keyed();
    let found = e
        .search(Some(&kc))
        .run("  harbour lighting ")
        .await
        .expect("searched");

    assert_eq!(found.answered, Engine::API.to_vec());
    assert_eq!(found.notes, Vec::<String>::new());
    let shown: Vec<(&str, &str, Engine)> = found
        .results
        .iter()
        .map(|r| (r.title.as_str(), r.url.as_str(), r.engine))
        .collect();
    assert_eq!(
        shown,
        vec![
            // Each engine's first, in the engines' order; SearXNG's first is Brave's page again.
            (
                "Harbour lighting standards",
                "https://ports.example.org/lighting",
                Engine::Brave
            ),
            (
                "Leading lights",
                &*format!("{}/wiki/Leading_lights", e.wikipedia.url()),
                Engine::Wikipedia
            ),
            (
                "lighthouse (Q7)",
                "https://www.wikidata.org/wiki/Q7",
                Engine::Wikidata
            ),
            // Then each engine's second.
            (
                "Tide tables",
                "https://tides.example.org/tables",
                Engine::Brave
            ),
            (
                "A lamplighter's notes",
                "https://notes.example.org/lamps",
                Engine::Searxng
            ),
        ]
    );
    assert_eq!(
        found.results[0].snippet,
        "Lanterns & beacons: the standard for small harbours."
    );
    assert_eq!(
        found.results[1].snippet,
        "A pair of lights that mark a channel"
    );

    // Brave: its own path, the trimmed query, and the key from the keychain in its own header.
    let brave = &e.brave.requests()[0];
    assert_eq!(
        (brave.method.as_str(), brave.path.as_str()),
        ("GET", "/res/v1/web/search")
    );
    assert_eq!(brave.param("q").as_deref(), Some("harbour lighting"));
    assert_eq!(brave.header("x-subscription-token"), Some(KEY));
    // SearXNG: JSON asked for, and no key.
    let searxng = &e.searxng.requests()[0];
    assert_eq!(searxng.path, "/search");
    assert_eq!(searxng.param("q").as_deref(), Some("harbour lighting"));
    assert_eq!(searxng.param("format").as_deref(), Some("json"));
    // Wikipedia and Wikidata: the MediaWiki API's two searches.
    let wikipedia = &e.wikipedia.requests()[0];
    assert_eq!(wikipedia.path, "/w/api.php");
    assert_eq!(wikipedia.param("action").as_deref(), Some("query"));
    assert_eq!(wikipedia.param("list").as_deref(), Some("search"));
    assert_eq!(
        wikipedia.param("srsearch").as_deref(),
        Some("harbour lighting")
    );
    let wikidata = &e.wikidata.requests()[0];
    assert_eq!(
        wikidata.param("action").as_deref(),
        Some("wbsearchentities")
    );
    assert_eq!(
        wikidata.param("search").as_deref(),
        Some("harbour lighting")
    );
    assert_eq!(wikidata.param("language").as_deref(), Some("en"));
    for other in [searxng, wikipedia, wikidata] {
        assert_eq!(other.header("x-subscription-token"), None, "{}", other.path);
    }

    // One entry a query, each a search for the project, none holding the query or the key.
    let entries = e.sink.entries();
    assert_eq!(entries.len(), 4);
    for entry in &entries {
        assert_eq!(entry.purpose, Purpose::Search);
        assert_eq!(entry.decision, Decision::Allowed);
        assert_eq!(entry.project.as_deref(), Some("p-1"));
        let line = serde_json::to_string(entry).expect("json");
        assert!(!line.contains("harbour") && !line.contains(KEY), "{line}");
    }
    let mut hosts: Vec<String> = entries.iter().map(|x| x.host.clone()).collect();
    hosts.sort();
    let mut stubs: Vec<String> = [&e.brave, &e.searxng, &e.wikipedia, &e.wikidata]
        .iter()
        .map(|s| s.host_port().to_string())
        .collect();
    stubs.sort();
    assert_eq!(hosts, stubs);
}

/// With no key in the keychain Brave is skipped, and said, and the others' results are kept; a keychain
/// that refuses, or none at all, skips it the same way. Nothing reaches Brave without its key.
#[tokio::test]
async fn a_missing_key_skips_brave_and_says_so() {
    let e = engined(Mode::WebOn).await;
    let found = e
        .search(Some(&MemoryKeys::new()))
        .run("harbour lighting")
        .await
        .expect("searched");
    assert_eq!(
        found.answered,
        vec![Engine::Searxng, Engine::Wikipedia, Engine::Wikidata]
    );
    assert_eq!(
        found.notes,
        vec![
            "Brave Search was skipped: no API key for it is in the keychain. Add your Brave Search API key to use it."
        ]
    );
    assert_eq!(found.results.len(), 4);
    assert!(found.results.iter().all(|r| r.engine != Engine::Brave));

    let locked = MemoryKeys::refusing("the keychain is locked");
    let found = e
        .search(Some(&locked))
        .run("harbour lighting")
        .await
        .expect("searched");
    assert_eq!(
        found.notes,
        vec![
            "Brave Search was skipped: The search engine's API key could not be reached in the keychain (the keychain is locked)."
        ]
    );
    let found = e
        .search(None)
        .run("harbour lighting")
        .await
        .expect("searched");
    assert_eq!(
        found.notes,
        vec!["Brave Search was skipped: there is no keychain here to read its API key from."]
    );
    assert_eq!(e.asked(), [0, 3, 3, 3], "Brave was never asked");
    assert_eq!(
        e.search(Some(&MemoryKeys::new())).engines_ready().0,
        vec![Engine::Searxng, Engine::Wikipedia, Engine::Wikidata]
    );
    assert_eq!(
        e.search(Some(&keyed())).engines_ready(),
        (Engine::API.to_vec(), Vec::new())
    );
}

/// Under Standard, or Offline, the search is refused in the gateway's words, nothing reaches an engine,
/// and each refusal is in the log as a blocked search.
#[tokio::test]
async fn without_web_search_on_the_search_is_refused_and_the_refusal_logged() {
    for mode in [Mode::Standard, Mode::Offline] {
        let e = engined(mode).await;
        let kc = keyed();
        let err = e
            .search(Some(&kc))
            .run("harbour lighting")
            .await
            .expect_err("refused");
        assert!(
            matches!(
                err,
                ResearchError::Refused(EgressError::BlockedByMode { mode: m, purpose: Purpose::Search, .. }) if m == mode
            ),
            "{err:?}"
        );
        assert_eq!(err.entry().problem, "egress/blocked-by-mode");
        assert!(
            err.entry().message.starts_with("Blocked: a web search to "),
            "{}",
            err.entry().message
        );
        assert_eq!(e.asked(), [0, 0, 0, 0], "nothing went out");
        let entries = e.sink.entries();
        assert!(!entries.is_empty());
        for entry in &entries {
            assert_eq!(entry.purpose, Purpose::Search);
            assert_eq!(entry.decision, Decision::Blocked);
            assert_eq!(entry.reason, "egress/blocked-by-mode");
        }
    }
}

/// An engine that refuses, or whose answer cannot be read, is said and the others' results kept; when
/// none answers, the search fails with each reason; with none switched on, it says what to add.
#[tokio::test]
async fn an_engine_that_fails_is_said_and_the_others_kept() {
    let e = engined(Mode::WebOn).await;
    let kc = keyed();
    e.brave
        .respond_json("/res/v1/web/search", 401, &json!({"error": "bad token"}));
    e.wikipedia
        .respond("/w/api.php", 200, "text/html", "<html>busy</html>");
    let found = e
        .search(Some(&kc))
        .run("harbour lighting")
        .await
        .expect("searched");
    assert_eq!(found.answered, vec![Engine::Searxng, Engine::Wikidata]);
    assert_eq!(
        found.notes,
        vec![
            "Brave Search refused the API key it was given (it answered 401). Check the key and add it again.",
            "Wikipedia's answer could not be read: it is not JSON.",
        ]
    );
    assert_eq!(found.results.len(), 3);
    assert!(!format!("{found:?}").contains(KEY));

    e.searxng.respond("/search", 403, "text/plain", "Forbidden");
    e.wikidata.respond_json("/w/api.php", 429, &json!({}));
    let err = e
        .search(Some(&kc))
        .run("harbour lighting")
        .await
        .expect_err("none answered");
    assert_eq!(err.entry().problem, "research/no-answer");
    assert_eq!(
        err.entry().message,
        "No search engine answered. Brave Search refused the API key it was given (it answered 401). Check the key and add it again. \
         SearXNG refused the search (it answered 403): the instance's settings must list json among its formats. \
         Wikipedia's answer could not be read: it is not JSON. \
         Wikidata is taking no more searches just now (it answered 429)."
    );
    assert!(!format!("{err:?}").contains(KEY));

    // None switched on, or only Brave with no key: what to add, and nothing asked.
    let before = e.asked();
    let mut none = e.search(Some(&kc));
    let off = Engines {
        brave: false,
        wikipedia: false,
        wikidata: false,
        searxng: None,
    };
    none.engines = &off;
    let err = none.run("harbour lighting").await.expect_err("no engine");
    assert_eq!(
        err.entry().words(),
        "Add a search engine to research the web. Switch on Wikipedia or Wikidata, add a Brave Search API key, \
         or give the address of a SearXNG instance you run."
    );
    let only_brave = Engines {
        brave: true,
        ..off.clone()
    };
    let unkeyed = MemoryKeys::new();
    let mut waiting = e.search(Some(&unkeyed));
    waiting.engines = &only_brave;
    let err = waiting
        .run("harbour lighting")
        .await
        .expect_err("no engine");
    assert_eq!(
        err.entry().message,
        "Add a search engine to research the web. Brave Search was skipped: no API key for it is in the keychain. \
         Add your Brave Search API key to use it."
    );
    assert_eq!(e.asked(), before);
}

/// Brave's key is kept in the keychain under its own name and nowhere else; a key that is not one is
/// refused before the keychain is asked, in words that never hold it; removing it is no error twice.
#[test]
fn braves_key_is_kept_in_the_keychain_and_never_printed() {
    let kc = MemoryKeys::new();
    assert_eq!(has_brave_key(&kc), Ok(false));
    set_brave_key(&kc, Some(&format!("  {KEY}\n"))).expect("kept, trimmed");
    assert!(kc.contains(BRAVE_KEY));
    assert_eq!(
        kc.get(BRAVE_KEY).expect("get").expect("held").as_slice(),
        KEY.as_bytes()
    );
    assert_eq!(has_brave_key(&kc), Ok(true));

    for (bad, why) in [
        ("   ", "it is empty"),
        (
            "two words",
            "it holds a space, a line break or a character no key has",
        ),
        (
            "kéy",
            "it holds a space, a line break or a character no key has",
        ),
    ] {
        let err = set_brave_key(&kc, Some(bad)).expect_err("refused");
        assert_eq!(err, ResearchError::BadKey { why });
        assert_eq!(err.entry().problem, "research/bad-key");
        assert!(!err.to_string().contains(bad.trim()) || bad.trim().is_empty());
    }
    let long = "k".repeat(600);
    assert_eq!(
        set_brave_key(&kc, Some(&long)),
        Err(ResearchError::BadKey {
            why: "it is far longer than a key"
        })
    );
    assert_eq!(
        kc.get(BRAVE_KEY).expect("get").expect("held").as_slice(),
        KEY.as_bytes(),
        "a refused key leaves the one kept"
    );

    // The request that carries it hides it from a debug print.
    let req = brave_request("https://search.example.org", "tides", KEY);
    assert!(!format!("{req:?}").contains(KEY));
    assert_eq!(req.purpose, Purpose::Search);

    set_brave_key(&kc, None).expect("removed");
    set_brave_key(&kc, None).expect("removing none is no error");
    assert_eq!(has_brave_key(&kc), Ok(false));

    let locked = MemoryKeys::refusing("the keychain is locked");
    let err = set_brave_key(&locked, Some(KEY)).expect_err("refused");
    assert_eq!(
        err.entry().words(),
        "The search engine's API key could not be reached in the keychain (the keychain is locked). \
         Unlock your keychain and allow the app when asked, then try again."
    );
    assert!(!format!("{err:?}").contains(KEY));
}

/// The scraped engines are listed, off and labelled "at your own risk"; they have no switch, and no
/// search asks one. The engines with an API are on as the page says: Brave once it has its key, SearXNG
/// once it has its address, Wikipedia and Wikidata from the start.
#[test]
fn scraped_engines_are_listed_off_and_labelled_and_never_asked() {
    let engines = Engines::default();
    assert_eq!(
        Engine::SCRAPED,
        [Engine::Bing, Engine::DuckDuckGo, Engine::GoogleHtml]
    );
    let listed = engines.listed(false);
    assert_eq!(listed.len(), 7);
    for l in &listed[4..] {
        assert!(l.engine.is_scraped());
        assert!(!l.on && !l.runs, "{l:?}");
        assert_eq!(
            l.words,
            "Off: a scraped engine, at your own risk. This app does not run it."
        );
        assert!(!engines.is_on(l.engine));
    }
    assert!(listed[..4].iter().all(|l| !l.engine.is_scraped()));
    assert_eq!(
        listed.iter().map(|l| l.engine.name()).collect::<Vec<_>>(),
        [
            "Brave Search",
            "SearXNG",
            "Wikipedia",
            "Wikidata",
            "Bing",
            "DuckDuckGo",
            "Google"
        ]
    );
    // The settings hold no switch a scraped engine could be turned on by.
    let kept = serde_json::to_value(&engines).expect("json");
    assert_eq!(
        kept,
        json!({"brave": true, "wikipedia": true, "wikidata": true, "searxng": null})
    );

    // Brave waits for its key; SearXNG for its address.
    assert_eq!(
        engines.asked(false),
        vec![Engine::Wikipedia, Engine::Wikidata]
    );
    assert_eq!(
        engines.asked(true),
        vec![Engine::Brave, Engine::Wikipedia, Engine::Wikidata]
    );
    assert_eq!(
        listed[0].words,
        "Waiting for your Brave Search API key: it is used once you add one."
    );
    assert!(listed[0].on && !listed[0].runs);
    assert_eq!(
        listed[1].words,
        "Off until you give the address of an instance you run."
    );
    let with = Engines {
        searxng: Some(Engines::searxng_at(" http://Search.Local:8080/ ").expect("address")),
        ..Engines::default()
    };
    assert_eq!(with.searxng.as_deref(), Some("http://search.local:8080"));
    assert_eq!(
        with.searxng_host(),
        Some(cc_egress::HostPort::new("search.local", 8080))
    );
    assert_eq!(with.asked(true), Engine::API.to_vec());
    assert_eq!(
        with.listed(true)[1].words,
        "On: the instance you run at http://search.local:8080."
    );
    for bad in ["search.local:8080", "ftp://search.local", "not an address"] {
        let err = Engines::searxng_at(bad).expect_err(bad);
        assert_eq!(err.entry().problem, "research/bad-address");
    }
    let err = Engines::searxng_at("http://me:s3cret@search.local").expect_err("sign-in");
    assert_eq!(err.entry().problem, "research/sign-in-in-address");
    assert!(!err.to_string().contains("s3cret"), "{err}");
    assert!(err.to_string().contains("search.local"), "{err}");
    let err = Engines::searxng_at("not an address").expect_err("not an address");
    assert_eq!(
        err.entry().message,
        "The address given is not one a SearXNG instance can be reached at, so it was not kept."
    );
    // A path the instance is served under is kept; a query is not.
    assert_eq!(
        Engines::searxng_at("https://home.example.org/searxng/?q=x").as_deref(),
        Ok("https://home.example.org/searxng")
    );
    let req = searxng_request("https://home.example.org/searxng", "a b&c");
    assert_eq!(
        req.url,
        "https://home.example.org/searxng/search?q=a+b%26c&format=json"
    );
}

/// An address typed with a sign-in in it, however it is written, is refused as a SearXNG instance's
/// and as a page's, and no part of its password is said back: a refusal names the address the url
/// crate reads in it with its sign-in cleared, or, when it reads no host in it, no address at all.
#[test]
fn a_sign_in_typed_any_way_is_refused_and_its_password_never_said_back() {
    for &(typed, host) in cc_egress::testing::SIGNED_IN_ADDRESSES {
        let searxng = Engines::searxng_at(typed).expect_err(typed);
        let page = page_address(typed).expect_err(typed);
        for (not, err) in [
            ("research/bad-address", searxng),
            ("research/not-a-page", page),
        ] {
            let (entry, words) = (err.entry(), err.to_string());
            assert!(!words.contains("cret"), "{typed}: {words}");
            match host {
                Some(host) => {
                    assert_eq!(entry.problem, "research/sign-in-in-address", "{typed}");
                    assert!(entry.message.contains(host), "{typed}: {words}");
                    assert!(
                        entry.next_step.contains("without a user name or password"),
                        "{typed}: {words}"
                    );
                }
                None => {
                    assert_eq!(entry.problem, not, "{typed}");
                    assert!(
                        entry.message.starts_with("The address given is not "),
                        "{typed}: {words}"
                    );
                }
            }
        }
    }
}

/// A sign-in the standard reads as a host and a path, leaving an `@` after the host, is refused as a
/// SearXNG instance's address and none of it said back; a page's address is read as the standard
/// reads it, an `@` in its path and all.
#[test]
fn a_sign_in_read_as_a_path_is_refused_in_a_searxng_address_and_none_of_it_said_back() {
    for &typed in cc_egress::testing::SIGNED_IN_PAST_HOST {
        let err = Engines::searxng_at(typed).expect_err(typed);
        let entry = err.entry();
        assert_eq!(entry.problem, "research/sign-in-in-address", "{typed}");
        assert!(
            entry.message.starts_with("The address given may have "),
            "{typed}: {err}"
        );
        assert!(!err.to_string().contains("cret"), "{typed}: {err}");
        assert!(page_address(typed).is_ok(), "{typed}");
    }
    assert_eq!(
        page_address("https://mastodon.social/@me").as_deref(),
        Ok("https://mastodon.social/@me")
    );
}

/// No refusal of a typed address, as a SearXNG instance's or a page's, says any of its password or
/// names an address with an `@` after its host; one that may have a sign-in in it and says none of it
/// back says how to write an `@` its path needs. A page's address is still read as the standard reads
/// it, an `@` in its path and all.
#[test]
fn no_refusal_names_an_address_with_an_at_after_its_host() {
    for typed in cc_egress::testing::typed_addresses() {
        for refused in [Engines::searxng_at(typed), page_address(typed)] {
            if let Err(e) = refused {
                cc_egress::testing::assert_said_back_safely(typed, &e.to_string());
                if let ResearchError::SignInInAddress { address: None } = e {
                    assert!(e.entry().next_step.contains("%40"), "{typed}: {e}");
                }
            }
        }
    }
    for &typed in cc_egress::testing::PASSWORD_PAST_HOST {
        assert!(Engines::searxng_at(typed).is_err(), "{typed}");
        assert!(page_address(typed).is_err(), "{typed}");
    }
    assert_eq!(
        page_address("https://mastodon.social/@me").as_deref(),
        Ok("https://mastodon.social/@me")
    );
}

/// Each engine's answer read on its own: what is not a list of results is said, not guessed at.
#[test]
fn an_answer_that_is_not_the_engines_is_refused_in_words() {
    assert_eq!(parse_brave(b"<html>"), Err("it is not JSON".into()));
    assert_eq!(
        parse_brave(br#"{"type":"search","query":{}}"#),
        Ok(Vec::new())
    );
    assert_eq!(
        parse_brave(br#"{"web":{"results":"none"}}"#),
        Err("it holds no list of web results".into())
    );
    assert_eq!(
        parse_searxng(br#"{"error":"format not allowed"}"#),
        Err("it holds no list of results".into())
    );
    assert_eq!(
        parse_wikipedia("https://en.wikipedia.org", br#"{"error":{"code":"x"}}"#),
        Err("it holds no list of articles".into())
    );
    assert_eq!(
        parse_wikidata("https://www.wikidata.org", br#"{"success":0}"#),
        Err("it holds no list of entities".into())
    );
    // A title with a slash or a question mark still makes one article's address.
    let found = parse_wikipedia(
        "https://en.wikipedia.org/",
        br#"{"query":{"search":[{"title":"Who? What/Where","snippet":""}]}}"#,
    )
    .expect("read");
    assert_eq!(
        found[0].url,
        "https://en.wikipedia.org/wiki/Who%3F_What%2FWhere"
    );
    // An entity with no address of its own is reached under the base, by its id.
    let found = parse_wikidata(
        "https://www.wikidata.org",
        br#"{"search":[{"id":"Q9","label":"","description":"a thing"}]}"#,
    )
    .expect("read");
    assert_eq!(
        (found[0].title.as_str(), found[0].url.as_str()),
        ("Q9", "https://www.wikidata.org/wiki/Q9")
    );
    // A long snippet is cut, and a result whose address is not a web address is no lead.
    let long = "word ".repeat(200);
    let body = json!({"results": [
        {"title": "Long", "url": "https://a.example.org/", "content": long},
        {"title": "Script", "url": "javascript:alert(1)", "content": ""}
    ]});
    let found = parse_searxng(body.to_string().as_bytes()).expect("read");
    assert_eq!(found.len(), 1);
    assert!(found[0].snippet.chars().count() <= 301 && found[0].snippet.ends_with('…'));
}

/// Markup is taken out of a title and a snippet; a `<` that opens none is the text's own, and what
/// follows it is kept.
#[test]
fn a_less_than_sign_that_opens_no_markup_keeps_the_text_after_it() {
    let body = json!({"results": [
        {"title": "Beams <b>under</b> 5 m: when width < depth", "url": "https://a.example.org/beams",
         "content": "Use where span <5 m and load > 2 kN. <em>Checked</em> yearly &lt;by hand&gt;."},
        {"title": "Open <b", "url": "https://a.example.org/open", "content": "a <!-- note --> b </p> c < d"}
    ]});
    let found = parse_searxng(body.to_string().as_bytes()).expect("read");
    assert_eq!(found[0].title, "Beams under 5 m: when width < depth");
    assert_eq!(
        found[0].snippet,
        "Use where span <5 m and load > 2 kN. Checked yearly <by hand>."
    );
    assert_eq!(found[1].title, "Open <b");
    assert_eq!(found[1].snippet, "a b c < d");
}

/// A query of white space alone is no search: no engine is asked and nothing is logged.
#[tokio::test]
async fn a_query_of_spaces_alone_asks_no_engine() {
    let e = engined(Mode::WebOn).await;
    let kc = keyed();
    for blank in ["", "   ", " \n\t "] {
        let err = e.search(Some(&kc)).run(blank).await.unwrap_err();
        assert_eq!(err, ResearchError::NoQuery);
    }
    assert_eq!(
        ResearchError::NoQuery.entry().words(),
        "The search had no words to search for, so no search engine was asked. Search again with a few words."
    );
    assert_eq!(e.asked(), [0, 0, 0, 0]);
    assert!(e.sink.entries().is_empty(), "nothing was logged as sent");
}

/// The kept choice of engines: one that names only some keeps those, the rest as they start; every
/// engine off is what a choice that cannot be read comes to.
#[test]
fn a_kept_choice_that_names_some_engines_keeps_those() {
    let kept: Engines =
        serde_json::from_str(r#"{"brave":false,"searxng":"http://127.0.0.1:8899"}"#).expect("read");
    assert_eq!(
        kept,
        Engines {
            brave: false,
            wikipedia: true,
            wikidata: true,
            searxng: Some("http://127.0.0.1:8899".into()),
        }
    );
    let round: Engines =
        serde_json::from_str(&serde_json::to_string(&kept).expect("written")).expect("read");
    assert_eq!(round, kept);
    assert!(Engine::API.into_iter().all(|e| !Engines::none().is_on(e)));
    assert!(Engines::none().asked(true).is_empty());
}

/// A decision model that scores each result by `score`, read from the question it is asked, and keeps
/// what it was asked.
struct Scoring<F: Fn(&str) -> Option<f64> + Send + Sync> {
    score: F,
    asked: Mutex<Vec<(String, Vec<String>)>>,
    fails: bool,
    /// The most questions it reads in one request: more are too long for it, every one.
    reads: usize,
}

impl<F: Fn(&str) -> Option<f64> + Send + Sync> Scoring<F> {
    fn by(score: F) -> Self {
        Scoring {
            score,
            asked: Mutex::default(),
            fails: false,
            reads: cc_models::MAX_QUESTIONS,
        }
    }

    fn asked(&self) -> Vec<(String, Vec<String>)> {
        self.asked.lock().expect("asked").clone()
    }
}

impl<F: Fn(&str) -> Option<f64> + Send + Sync> DecisionModel for Scoring<F> {
    async fn decide(
        &self,
        state: &str,
        questions: &BTreeMap<String, Question>,
    ) -> Result<Answers, ModelsError> {
        self.asked
            .lock()
            .expect("asked")
            .push((state.to_string(), questions.keys().cloned().collect()));
        if self.fails {
            return Err(ModelsError::BadAnswer {
                host: "the stub".into(),
                detail: "no usable answer".into(),
            });
        }
        assert!(questions.len() <= cc_models::MAX_QUESTIONS);
        Ok(questions
            .iter()
            .map(|(name, q)| {
                let Question::Score {
                    instructions,
                    levels,
                } = q
                else {
                    panic!("a score question a result");
                };
                assert_eq!(levels.len(), LEVELS.len());
                let answer = match (self.score)(instructions) {
                    Some(score) if questions.len() <= self.reads => Answer::Score {
                        score,
                        probabilities: BTreeMap::new(),
                        confidence: 1.0,
                    },
                    _ => Answer::TooLong,
                };
                (name.clone(), answer)
            })
            .collect())
    }
}

fn results(n: usize) -> Vec<SearchResult> {
    (0..n)
        .map(|i| SearchResult {
            title: format!("Result {i}"),
            url: format!("https://r{i}.example.org/"),
            snippet: format!("weight={i};"),
            engine: Engine::API[i % 4],
        })
        .collect()
}

/// The `weight=` a result's snippet carries, as the fake model scores it.
fn weight(instructions: &str) -> f64 {
    instructions
        .split("weight=")
        .nth(1)
        .and_then(|rest| rest.split(';').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0.0)
}

fn sorted(mut r: Vec<SearchResult>) -> Vec<SearchResult> {
    r.sort_by(|a, b| a.url.cmp(&b.url));
    r
}

/// System One reorders the results by its score against the task, one score question a result in one
/// request, and drops none: the same results come back, best first, equal scores in the engines' order.
#[tokio::test]
async fn system_one_reorders_the_results_and_drops_none() {
    let given = results(6);
    // Odd results score high, by their weight; even ones all the same.
    let model = Scoring::by(|q| {
        let w = weight(q);
        Some(if (w as usize) % 2 == 1 { w } else { 0.0 })
    });
    let (ordered, how) = order(
        Some(&model),
        " Which lights mark the channel? ",
        given.clone(),
    )
    .await;
    assert_eq!(how, Ordered::ByRelevance);
    assert_eq!(how.note(), None);
    let titles: Vec<&str> = ordered.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Result 5", "Result 3", "Result 1", "Result 0", "Result 2", "Result 4"
        ]
    );
    assert_eq!(
        sorted(ordered),
        sorted(given),
        "every result kept, unchanged"
    );
    let asked = model.asked();
    assert_eq!(asked.len(), 1, "one request");
    assert_eq!(asked[0].0, "Task: Which lights mark the channel?");
    assert_eq!(asked[0].1.len(), 6, "one question a result");
}

/// With no System One, or when it cannot be asked or scores nothing, the engines' order is kept and said.
#[tokio::test]
async fn without_system_one_the_engines_order_is_kept_and_said() {
    let given = results(5);
    let (ordered, how) = order(
        None::<&Scoring<fn(&str) -> Option<f64>>>,
        "task",
        given.clone(),
    )
    .await;
    assert_eq!(ordered, given);
    assert_eq!(
        how.note(),
        Some("In the search engines' own order: there is no System One model to score them.")
    );

    let mut failing = Scoring::by(|q| Some(weight(q)));
    failing.fails = true;
    let (ordered, how) = order(Some(&failing), "task", given.clone()).await;
    assert_eq!(ordered, given);
    assert_eq!(
        how.note(),
        Some(
            "In the search engines' own order: System One could not be asked (The answer from the stub could not be read (no usable answer))."
        )
    );

    // Every result too long for it, even one at a time: asked in halves down to each alone, then said.
    let silent = Scoring::by(|_| None);
    let (ordered, how) = order(Some(&silent), "task", given.clone()).await;
    assert_eq!(ordered, given);
    assert_eq!(
        how.note(),
        Some("In the search engines' own order: System One gave no score for any of them.")
    );
    assert!(silent.asked().iter().any(|(_, names)| names.len() == 1));

    // One result, or none, is in order as it is: nothing is asked.
    let model = Scoring::by(|q| Some(weight(q)));
    let (one, how) = order(Some(&model), "task", results(1)).await;
    assert_eq!((one.len(), how), (1, Ordered::ByRelevance));
    assert!(model.asked().is_empty());
}

/// At most 64 results are scored, in one request; any past them follow in the engines' order. A request
/// the model finds too long is asked again in halves, and a result too long on its own goes last of
/// those scored, never dropped.
#[tokio::test]
async fn at_most_64_are_scored_and_a_request_too_long_is_halved() {
    let given = results(70);
    let model = Scoring::by(|q| Some(weight(q)));
    let (ordered, how) = order(Some(&model), "task", given.clone()).await;
    assert_eq!(how, Ordered::ByRelevance);
    assert_eq!(ordered.len(), 70);
    assert_eq!(ordered[0].title, "Result 63", "the best of the first 64");
    assert_eq!(ordered[63].title, "Result 0");
    let tail: Vec<&str> = ordered[64..].iter().map(|r| r.title.as_str()).collect();
    assert_eq!(
        tail,
        [
            "Result 64",
            "Result 65",
            "Result 66",
            "Result 67",
            "Result 68",
            "Result 69"
        ]
    );
    assert_eq!(sorted(ordered), sorted(given));
    assert_eq!(
        model
            .asked()
            .iter()
            .map(|(_, n)| n.len())
            .collect::<Vec<_>>(),
        [ORDER_MAX]
    );

    // A model that reads two results at a time finds five too long: asked again in halves, and all scored.
    let given = results(5);
    let mut model = Scoring::by(|q| Some(weight(q)));
    model.reads = 2;
    let (ordered, how) = order(Some(&model), "task", given.clone()).await;
    assert_eq!(how, Ordered::ByRelevance);
    let titles: Vec<&str> = ordered.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Result 4", "Result 3", "Result 2", "Result 1", "Result 0"]
    );
    assert_eq!(
        model
            .asked()
            .iter()
            .map(|(_, n)| n.len())
            .collect::<Vec<_>>(),
        [5, 2, 3, 1, 2]
    );

    // A result too long on its own goes last of those scored, and is kept.
    let given = results(4);
    let model = Scoring::by(|q| {
        let w = weight(q);
        (w as usize != 2).then_some(w)
    });
    let (ordered, how) = order(Some(&model), "task", given.clone()).await;
    assert_eq!(how, Ordered::ByRelevance);
    let titles: Vec<&str> = ordered.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles, ["Result 3", "Result 1", "Result 0", "Result 2"]);
    assert_eq!(sorted(ordered), sorted(given));
}
