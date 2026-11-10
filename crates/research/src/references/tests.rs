//! Story S083: check scholarly references (E11-Web-Research.md). Every reference, author, title and DOI
//! here is invented; Crossref and OpenAlex are a scripted lookup, or stubs on this machine reached
//! through the gateway. No test reaches the internet.

use super::*;
use cc_egress::testing::StubServer;
use cc_egress::{Decision, EgressConfig, MemorySink, Mode, OutboundLog, Purpose};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Mutex;

const TITLE: &str = "Tides at night in small harbours";
const DOI: &str = "10.5555/tides.2019.001";

/// A reference written out in full, as a reference list has it.
fn written_out() -> String {
    format!(
        "Tarn, J., & Voss, K. (2019). {TITLE}. Journal of Invented Results, 12(3), 45–67. https://doi.org/{DOI}."
    )
}

fn one(text: &str) -> Reference {
    let mut found = references_in(text);
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

fn titled() -> Reference {
    one(&format!(
        "Tarn, J., & Voss, K. (2019). {TITLE}. Journal of Invented Results."
    ))
}

/// The work as Crossref lists it.
fn crossref_work() -> Value {
    json!({
        "DOI": "10.5555/TIDES.2019.001",
        "title": ["Tides at Night in Small <i>Harbours</i>"],
        "author": [{"given": "Jo", "family": "Tarn"}, {"given": "Kit", "family": "Voss"}],
        "issued": {"date-parts": [[2019, 5, 2]]},
        "published-online": {"date-parts": [[2018, 12]]}
    })
}

/// The work as OpenAlex lists it.
fn openalex_work() -> Value {
    json!({
        "doi": format!("https://doi.org/{DOI}"),
        "title": TITLE,
        "display_name": TITLE,
        "publication_year": 2019,
        "authorships": [
            {"author": {"display_name": "Jo Tarn"}},
            {"author": {"display_name": "Kit Voss"}}
        ]
    })
}

fn crossref_one(work: Value) -> Fetched {
    Fetched::Found(
        json!({"status": "ok", "message": work})
            .to_string()
            .into_bytes(),
    )
}

fn crossref_list(works: Vec<Value>) -> Fetched {
    Fetched::Found(
        json!({"status": "ok", "message": {"items": works}})
            .to_string()
            .into_bytes(),
    )
}

fn openalex_list(works: Vec<Value>) -> Fetched {
    Fetched::Found(json!({"results": works}).to_string().into_bytes())
}

/// A lookup that answers each source as scripted, and keeps what it was asked.
struct Scripted {
    answers: BTreeMap<Source, Fetched>,
    asked: Mutex<Vec<(Source, String)>>,
}

impl Scripted {
    fn new(crossref: Fetched, openalex: Fetched) -> Self {
        Scripted {
            answers: [(Source::Crossref, crossref), (Source::OpenAlex, openalex)]
                .into_iter()
                .collect(),
            asked: Mutex::default(),
        }
    }

    fn asked(&self) -> Vec<(Source, String)> {
        self.asked.lock().expect("asked").clone()
    }

    fn sources(&self) -> Vec<Source> {
        self.asked().into_iter().map(|(s, _)| s).collect()
    }
}

impl Lookup for Scripted {
    async fn fetch(&self, source: Source, url: String) -> Fetched {
        self.asked.lock().expect("asked").push((source, url));
        self.answers[&source].clone()
    }
}

async fn checked(lookup: &Scripted, reference: &Reference) -> Checked {
    check(lookup, &ReferenceEndpoints::default(), reference).await
}

fn why(checked: &Checked) -> &str {
    match checked {
        Checked::NotVerified { why } => why,
        Checked::Verified { source } => panic!("verified by {}", source.name()),
    }
}

/// A reference written out in full is one reference: its authors' surnames in order, its year, its
/// title, and the DOI that closes it, the full stop after it left off.
#[test]
fn a_reference_written_out_is_found_with_all_it_gives() {
    let r = one(&format!(
        "The method follows an earlier study. {}",
        written_out()
    ));
    assert_eq!(r.authors, ["Tarn", "Voss"]);
    assert_eq!(r.year, Some(2019));
    assert_eq!(r.title.as_deref(), Some(TITLE));
    assert_eq!(r.doi.as_deref(), Some(DOI));
    assert!(
        r.written.starts_with("Tarn, J., & Voss, K. (2019)"),
        "{}",
        r.written
    );
    assert!(r.written.ends_with(DOI), "{}", r.written);
    assert_eq!(r.sent().as_deref(), Some("DOI 10.5555/tides.2019.001"));

    // A title in quotation marks is taken after a citation in passing too.
    let quoted = one("Tarn and Voss (2019), “Lamps before gas: a survey,” set the method.");
    assert_eq!(quoted.authors, ["Tarn", "Voss"]);
    assert_eq!(quoted.title.as_deref(), Some("Lamps before gas: a survey"));
    assert_eq!(
        quoted.sent().as_deref(),
        Some("Lamps before gas: a survey Tarn 2019")
    );

    // A particle written small belongs to the surname; a given name before a surname is not one.
    let particle = one("van der Marl, A. (2018). Lamps of the northern coast. Invented Press.");
    assert_eq!(particle.authors, ["Marl"]);
    assert!(
        particle.written.starts_with("van der Marl"),
        "{}",
        particle.written
    );
    let given = one("Kit Voss and Jo Tarn (2020) \"Night tides revisited\"");
    assert_eq!(given.authors, ["Voss", "Tarn"]);

    // A reference written out may close its authors with `et al.`: its title is still read.
    let cut = one("Tarn, J., Voss, K., et al. (2019). Tides at night in small harbours. Journal.");
    assert_eq!(cut.authors, ["Tarn", "Voss"]);
    assert!(cut.initials);
    assert_eq!(cut.title.as_deref(), Some(TITLE));
}

/// A citation in passing is a reference where its authors are unmistakable: closed by `et al.`, before
/// the year's brackets or inside them. A word that opens the sentence is no author.
#[test]
fn citations_in_passing_are_found_by_et_al_and_a_year() {
    let found = find(
        "However, Tarn et al. (2019a) measured it, as others did (Voss & Marl, 2021; see Tarn et al., 2020, p. 4). \
         Tarn and Voss's (2018) survey came first, after Marl (2017).",
    );
    let seen = |all: &[Reference]| -> Vec<(Vec<String>, Option<u16>)> {
        all.iter().map(|r| (r.authors.clone(), r.year)).collect()
    };
    assert_eq!(
        seen(&found.references),
        [
            (vec!["Tarn".to_string()], Some(2019)),
            (vec!["Tarn".to_string()], Some(2020)),
        ]
    );
    assert_eq!(found.references[0].written, "Tarn et al. (2019a)");
    // Names joined, or one name, and a year: possible citations, the joined ones first.
    assert_eq!(
        seen(&found.possible),
        [
            (vec!["Voss".to_string(), "Marl".to_string()], Some(2021)),
            (vec!["Tarn".to_string(), "Voss".to_string()], Some(2018)),
            (vec!["Marl".to_string()], Some(2017)),
        ]
    );
    assert_eq!(found.possible[0].written, "Voss & Marl, 2021");
    assert_eq!(found.possible[2].written, "Marl (2017)");
    for r in found.references.iter().chain(&found.possible) {
        assert_eq!(r.title, None);
        assert!(!r.initials);
        assert!(!r.can_be_looked_up());
        assert_eq!(r.sent(), None);
    }
    // The sentence after a citation in passing is not its title: only a reference whose authors are
    // written out with initials is followed by one unquoted.
    let passing = one("This was shown by Tarn et al. (2019). The second survey found less.");
    assert_eq!(passing.title, None);
    // The commonest form in brackets, one name or several works: possible citations, no more.
    let bracketed = find("It is known (Tarn, 2019), and widely (Tarn 2019; Voss 2020).");
    assert_eq!(bracketed.references, []);
    assert_eq!(
        seen(&bracketed.possible),
        [
            (vec!["Tarn".to_string()], Some(2019)),
            (vec!["Tarn".to_string()], Some(2019)),
            (vec!["Voss".to_string()], Some(2020)),
        ]
    );
}

/// A year in brackets is not a reference by itself, whatever capitalised words stand before it: one
/// word, a month, a figure, or two joined by `and` or `&`, which are as often months, places, people
/// or a report's name as authors. Nor is a number that only looks like a DOI.
#[test]
fn names_and_a_year_alone_are_no_reference() {
    for text in [
        "Revenue (2019) rose by a tenth.",
        "In March (2020) the harbour closed, and the Budget (2024) did not reopen it.",
        "The lamp was lit 2019 times (2019 in all).",
        "Version 10.2 of the table, and a ratio of 10.5/2, are not references.",
        "",
        "Sales rose in the spring (March and April 2024).",
        "The Budget and Forecast (2024) shows a rise.",
        "Revenue grew in Europe and Asia (2023).",
        "The plan (Sales and Marketing, 2023) sets it out.",
        "Helen Okafor and Tom Reed (2024) signed the lease.",
        "The Health and Safety Act (1974) applies.",
        "It was agreed between January and June (2023).",
        "The lease was signed by H. Okafor and T. Reed (2024). The harbour opened in May.",
        "The Budget (2024) \"sets out the plan\" for the harbour.",
        "Tarn and Voss (2019) measured the night tides.",
    ] {
        assert_eq!(references_in(text), [], "{text}");
    }
    // What a possible citation is good for: it cites a reference written out with its year and its
    // first surnames in order, and no other.
    let full = titled();
    for citing in [
        "Tarn and Voss (2019)",
        "(Tarn & Voss, 2019)",
        "Tarn (2019)",
        "(Tarn, 2019)",
    ] {
        let found = find(citing);
        assert_eq!(found.references, [], "{citing}");
        assert_eq!(found.possible.len(), 1, "{citing}");
        assert!(found.possible[0].cites(&full), "{citing}");
    }
    assert!(one("Tarn et al. (2019)").cites(&full));
    for other in [
        "Tarn and Marl (2019)",
        "Voss (2019)",
        "Tarn and Voss (2020)",
        "Tarn, Voss and Marl (2019)",
    ] {
        let found = find(other);
        assert_eq!(found.possible.len(), 1, "{other}");
        assert!(!found.possible[0].cites(&full), "{other}");
    }
    assert!(!one("Tarn et al. (2019)").cites(&one("Tarn et al. (2019)")));
    assert!(!full.cites(&full), "a reference written out cites nothing");
}

/// An unquoted title is not ended by the full stop of an abbreviation in it, and a work whose title goes
/// on after a question mark is the reference's, which stops there.
#[tokio::test]
async fn a_title_with_an_abbreviation_or_a_question_in_it_is_read_whole() {
    let r = one(
        "Tarn, J. (2019). Tides at night vs. day in U.S. harbours. Journal of Invented Results.",
    );
    assert_eq!(
        r.title.as_deref(),
        Some("Tides at night vs. day in U.S. harbours")
    );
    // A single letter that ends a title is no abbreviation.
    let r = one("Tarn, J. (2019). Tides and vitamin D. Journal of Invented Results.");
    assert_eq!(r.title.as_deref(), Some("Tides and vitamin D"));

    let asked = one(
        "Tarn, J. (2019). What moves the night tide? A survey of small harbours. Journal of Invented Results.",
    );
    assert_eq!(asked.title.as_deref(), Some("What moves the night tide?"));
    let work = |title: &str| {
        json!({"DOI": "10.5555/q", "title": [title], "author": [{"family": "Tarn"}],
               "issued": {"date-parts": [[2019]]}})
    };
    let lookup = Scripted::new(
        crossref_list(vec![work(
            "What moves the night tide? A survey of small harbours",
        )]),
        Fetched::NotThere,
    );
    assert!(checked(&lookup, &asked).await.is_verified());
    // A title that only starts the same way is another work's.
    let lookup = Scripted::new(
        crossref_list(vec![work("What moves the night tide in small harbours?")]),
        openalex_list(vec![]),
    );
    assert!(!checked(&lookup, &asked).await.is_verified());
}

/// A DOI belongs to a citation with no title only when nothing but `doi:` or its address lies between:
/// one in a later sentence, or after other words, stands alone, and the citation keeps no DOI.
#[test]
fn a_doi_in_another_sentence_is_not_a_citations() {
    let found =
        references_in("Tarn et al. (2019) found it. Later the set was put at 10.5555/other.9.");
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(
        (found[0].authors.as_slice(), found[0].doi.as_deref()),
        (&["Tarn".to_string()][..], None)
    );
    assert_eq!(found[0].written, "Tarn et al. (2019)");
    assert_eq!(
        (
            found[1].authors.len(),
            found[1].year,
            found[1].doi.as_deref()
        ),
        (0, None, Some("10.5555/other.9"))
    );
    let found = references_in("Tarn et al. (2019; see doi:10.5555/other.9) found it.");
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(found[0].doi, None);

    // Straight after it, the DOI is the citation's, and makes two names and a year a reference.
    for text in [
        "Tarn et al. (2019), doi:10.5555/tides.9, found it.",
        "Tarn et al. (2019). https://doi.org/10.5555/tides.9",
        "Tarn and Voss (2019), DOI: 10.5555/tides.9.",
    ] {
        let r = one(text);
        assert_eq!(r.doi.as_deref(), Some("10.5555/tides.9"), "{text}");
        assert_eq!(r.year, Some(2019), "{text}");
        assert!(r.written.ends_with("10.5555/tides.9"), "{}", r.written);
    }
}

/// A DOI alone is a reference; one in an address or after `doi:` is the same DOI, in lower case, with
/// the punctuation that closes the sentence or the bracket left off and its own brackets kept.
#[test]
fn a_doi_alone_is_a_reference() {
    let r = one("The data are public (see doi:10.5555/ABC-12(3)4).");
    assert_eq!(r.doi.as_deref(), Some("10.5555/abc-12(3)4"));
    assert_eq!(
        (r.authors.len(), r.year, r.title.as_deref()),
        (0, None, None)
    );
    assert!(r.can_be_looked_up());

    let two = references_in(&format!(
        "{} A later set is at https://doi.org/10.5555/later.7, far from any reference: {}",
        written_out(),
        "x ".repeat(200)
    ));
    assert_eq!(two.len(), 2, "{two:?}");
    assert_eq!(two[0].doi.as_deref(), Some(DOI));
    assert_eq!(two[1].doi.as_deref(), Some("10.5555/later.7"));
    assert_eq!(
        two[1].title, None,
        "the second DOI is no part of the first reference"
    );
}

/// The addresses a reference is looked up at: Crossref by DOI as one path segment, else by a
/// bibliographic query; OpenAlex by a DOI filter, else by a search for the title.
#[test]
fn a_lookup_is_by_doi_where_there_is_one_else_by_title() {
    let at = ReferenceEndpoints::default();
    let by_doi = one(&written_out());
    assert_eq!(
        at.lookup(Source::Crossref, &by_doi).as_deref(),
        Some("https://api.crossref.org/works/10.5555%2Ftides.2019.001")
    );
    let openalex = url::Url::parse(&at.lookup(Source::OpenAlex, &by_doi).expect("address"))
        .expect("an address");
    assert_eq!(openalex.host_str(), Some("api.openalex.org"));
    assert_eq!(openalex.path(), "/works");
    let pairs: BTreeMap<String, String> = openalex.query_pairs().into_owned().collect();
    assert_eq!(pairs["filter"], format!("doi:{DOI}"));

    let by_title = titled();
    let crossref = url::Url::parse(&at.lookup(Source::Crossref, &by_title).expect("address"))
        .expect("an address");
    let pairs: BTreeMap<String, String> = crossref.query_pairs().into_owned().collect();
    assert_eq!(crossref.path(), "/works");
    assert_eq!(pairs["query.bibliographic"], format!("{TITLE} Tarn 2019"));
    assert_eq!(pairs["rows"], "5");
    let openalex = url::Url::parse(&at.lookup(Source::OpenAlex, &by_title).expect("address"))
        .expect("an address");
    let pairs: BTreeMap<String, String> = openalex.query_pairs().into_owned().collect();
    assert_eq!(pairs["search"], TITLE);

    let passing = one("Tarn et al. (2019)");
    assert_eq!(at.lookup(Source::Crossref, &passing), None);
    assert_eq!(at.lookup(Source::OpenAlex, &passing), None);
}

/// A reference Crossref lists, agreeing on its DOI, title, first author and year, is verified by
/// Crossref, and OpenAlex is not asked. The title is the same whatever its capitals and markup.
#[tokio::test]
async fn a_reference_crossref_lists_is_verified_there() {
    let by_doi = one(&written_out());
    let lookup = Scripted::new(crossref_one(crossref_work()), Fetched::NotThere);
    let got = checked(&lookup, &by_doi).await;
    assert_eq!(
        got,
        Checked::Verified {
            source: Source::Crossref
        }
    );
    assert_eq!(
        got.mark(&by_doi),
        None,
        "a verified reference carries no mark"
    );
    assert_eq!(lookup.sources(), [Source::Crossref]);

    // With no DOI it is found among the works a search for its title gives, the first not the one.
    let lookup = Scripted::new(
        crossref_list(vec![
            json!({"DOI": "10.5555/other", "title": ["Tides by day"], "author": [{"family": "Tarn"}],
                   "issued": {"date-parts": [[2019]]}}),
            crossref_work(),
        ]),
        Fetched::NotThere,
    );
    assert_eq!(
        checked(&lookup, &titled()).await,
        Checked::Verified {
            source: Source::Crossref
        }
    );
    assert_eq!(lookup.sources(), [Source::Crossref]);
}

/// A title that is nearly the work's, a year that is not its year, or an author who is not its first
/// is not verified, and the mark says what the source has otherwise.
#[tokio::test]
async fn a_near_miss_is_not_verified() {
    let listed = || {
        Scripted::new(
            crossref_list(vec![crossref_work()]),
            openalex_list(vec![openalex_work()]),
        )
    };

    let near_title = one(
        "Tarn, J., & Voss, K. (2019). Tides at night in small harbors. Journal of Invented Results.",
    );
    let lookup = listed();
    let got = checked(&lookup, &near_title).await;
    assert_eq!(
        why(&got),
        "Crossref has no work with that title; OpenAlex has no work with that title"
    );
    assert_eq!(lookup.sources(), [Source::Crossref, Source::OpenAlex]);
    assert_eq!(
        got.mark(&near_title).as_deref(),
        Some(
            "Reference not verified: \"Tarn, J., & Voss, K. (2019). Tides at night in small harbors\": \
             Crossref has no work with that title; OpenAlex has no work with that title."
        )
    );

    let wrong_year = one(&format!(
        "Tarn, J., & Voss, K. (2021). {TITLE}. Journal of Invented Results."
    ));
    assert_eq!(
        why(&checked(&listed(), &wrong_year).await),
        "Crossref lists that title with a different year; OpenAlex lists that title with a different year"
    );

    // Voss is the work's second author, so a reference that leads with Voss is not this work's.
    let wrong_author = one(&format!(
        "Voss, K., & Tarn, J. (2019). {TITLE}. Journal of Invented Results."
    ));
    assert_eq!(
        why(&checked(&listed(), &wrong_author).await),
        "Crossref lists that title with a different first author; OpenAlex lists that title with a different first author"
    );

    // Authors written out are each held against the work: one it does not list is not its author,
    // whichever source is asked; a reference that writes fewer than the work has is still the work's.
    let wrong_second = one(&format!(
        "Tarn, J., & Marl, A. (2019). {TITLE}. Journal of Invented Results."
    ));
    assert_eq!(
        why(&checked(&listed(), &wrong_second).await),
        "Crossref lists that title with a different co-author; OpenAlex lists that title with a different co-author"
    );
    let first_only = one(&format!(
        "Tarn, J. (2019). {TITLE}. Journal of Invented Results."
    ));
    assert!(checked(&listed(), &first_only).await.is_verified());
    // A citation's names are not all written out, so only its first is held against the work.
    let quoted = one(&format!("Tarn and Marl (2019), \"{TITLE}\""));
    assert!(!quoted.initials);
    assert!(checked(&listed(), &quoted).await.is_verified());

    // The year a work came out online is its year too, as Crossref lists both.
    let online = one(&format!(
        "Tarn, J., & Voss, K. (2018). {TITLE}. Journal of Invented Results."
    ));
    assert!(checked(&listed(), &online).await.is_verified());
}

/// A DOI that is another work's, or that neither source has, is not verified.
#[tokio::test]
async fn a_wrong_doi_is_not_verified() {
    let other = json!({"DOI": DOI, "title": ["Lamps before gas"], "author": [{"family": "Marl"}],
                       "issued": {"date-parts": [[2019]]}});
    let other_openalex = json!({"doi": format!("https://doi.org/{DOI}"), "title": "Lamps before gas",
                                "publication_year": 2019, "authorships": [{"author": {"display_name": "Ada Marl"}}]});
    let lookup = Scripted::new(crossref_one(other), openalex_list(vec![other_openalex]));
    let r = one(&written_out());
    assert_eq!(
        why(&checked(&lookup, &r).await),
        "Crossref lists that DOI with a different title and first author; \
         OpenAlex lists that DOI with a different title and first author"
    );

    let lookup = Scripted::new(Fetched::NotThere, openalex_list(vec![]));
    let got = checked(&lookup, &r).await;
    assert_eq!(
        why(&got),
        "Crossref has no work with that DOI; OpenAlex has no work with that DOI"
    );
    assert!(
        got.mark(&r)
            .expect("a mark")
            .starts_with("Reference not verified: ")
    );

    // A work that lists no author cannot bear out the reference's.
    let no_authors = json!({"DOI": DOI, "title": [TITLE], "issued": {"date-parts": [[2019]]}});
    let lookup = Scripted::new(crossref_one(no_authors), openalex_list(vec![]));
    assert!(
        why(&checked(&lookup, &r).await)
            .starts_with("Crossref lists that DOI with a different first author;")
    );
}

/// What Crossref does not have, OpenAlex is asked for, second; a work it lists verifies the reference.
#[tokio::test]
async fn a_crossref_miss_falls_back_to_openalex() {
    let r = one(&written_out());
    for crossref in [
        Fetched::NotThere,
        Fetched::Failed("it answered 503".into()),
        Fetched::Found(b"<html>busy</html>".to_vec()),
    ] {
        let lookup = Scripted::new(crossref, openalex_list(vec![openalex_work()]));
        assert_eq!(
            checked(&lookup, &r).await,
            Checked::Verified {
                source: Source::OpenAlex
            }
        );
        assert_eq!(lookup.sources(), [Source::Crossref, Source::OpenAlex]);
    }
    // By title too; OpenAlex gives an author's whole name, the family name last or, with a comma, first.
    let family_first = json!({"doi": null, "title": TITLE, "publication_year": 2019,
                              "authorships": [{"author": {"display_name": "Tarn, Jo"}},
                                              {"author": {"display_name": "Kit Voss"}}]});
    let lookup = Scripted::new(crossref_list(vec![]), openalex_list(vec![family_first]));
    assert_eq!(
        checked(&lookup, &titled()).await,
        Checked::Verified {
            source: Source::OpenAlex
        }
    );
}

/// A source that cannot be asked, times out or answers something unreadable never verifies: with
/// neither source's word the reference is not verified, and the mark says why of each.
#[tokio::test]
async fn sources_that_fail_leave_the_reference_not_verified() {
    let r = one(&written_out());
    let lookup = Scripted::new(
        Fetched::Failed("api.crossref.org:443 took too long to answer".into()),
        Fetched::Found(b"{\"error\": \"busy\"}".to_vec()),
    );
    let got = checked(&lookup, &r).await;
    assert_eq!(
        why(&got),
        "Crossref could not be asked (api.crossref.org:443 took too long to answer); \
         OpenAlex's answer could not be read"
    );
    assert!(!got.is_verified());

    // An answer with no list of works is unreadable, never "no such work", and never a match.
    let lookup = Scripted::new(
        Fetched::Found(b"{\"status\": \"ok\", \"message\": []}".to_vec()),
        Fetched::Failed("it answered 401".into()),
    );
    assert_eq!(
        why(&checked(&lookup, &r).await),
        "Crossref's answer could not be read; OpenAlex could not be asked (it answered 401)"
    );
}

/// A citation in passing gives nothing to look up: it is not verified, and nothing is asked.
#[tokio::test]
async fn a_reference_with_nothing_to_look_up_is_not_verified_and_not_asked() {
    let r = one("Tarn et al. (2019) measured the night tides.");
    let lookup = Scripted::new(
        crossref_one(crossref_work()),
        openalex_list(vec![openalex_work()]),
    );
    let got = checked(&lookup, &r).await;
    assert_eq!(
        got.mark(&r).as_deref(),
        Some(
            "Reference not verified: \"Tarn et al. (2019)\": it gives no title or DOI to look up."
        )
    );
    assert_eq!(lookup.asked(), []);
    assert_eq!(
        Checked::not_looked_up("web search is off.")
            .mark(&r)
            .as_deref(),
        Some("Reference not verified: \"Tarn et al. (2019)\": web search is off.")
    );
}

/// The same reference, however it is written, has one key; another year, title, author or DOI has
/// another.
#[test]
fn a_reference_has_one_key_however_it_is_written() {
    let a = titled();
    let b = one(&format!(
        "Tarn, J. and Voss, K. (2019). {}. Another journal.",
        TITLE.to_uppercase()
    ));
    assert_eq!(a.key(), b.key());
    assert_ne!(a.key(), one(&written_out()).key());
    assert_ne!(
        a.key(),
        one(&format!(
            "Tarn, J. (2020). {TITLE}. Journal of Invented Results."
        ))
        .key()
    );
    // Another co-author is another reference.
    assert_ne!(
        a.key(),
        one(&format!(
            "Tarn, J., & Marl, A. (2019). {TITLE}. Journal of Invented Results."
        ))
        .key()
    );
}

/// Crossref and OpenAlex as stubs, and a gateway that may reach them to search.
struct Sources {
    crossref: StubServer,
    openalex: StubServer,
    gateway: Gateway,
    sink: MemorySink,
    at: ReferenceEndpoints,
}

async fn sources(mode: Mode) -> Sources {
    let crossref = StubServer::start().await.expect("crossref");
    let openalex = StubServer::start().await.expect("openalex");
    let (log, sink) = OutboundLog::memory();
    let gateway = Gateway::new(
        EgressConfig {
            mode,
            model_hosts: Vec::new(),
        },
        log,
    )
    .expect("gateway");
    // The stubs stand where the public sources are, so the gateway is told it may search them.
    gateway.set_search_hosts(vec![crossref.host_port(), openalex.host_port()]);
    let at = ReferenceEndpoints {
        crossref: crossref.url(),
        openalex: openalex.url(),
    };
    Sources {
        crossref,
        openalex,
        gateway,
        sink,
        at,
    }
}

/// Through the gateway, under "Web search on": Crossref is asked for the DOI and verifies it; what it
/// does not have OpenAlex is asked for. Each call is a search in the outbound log, by its host alone.
#[tokio::test]
async fn the_gateway_lookup_asks_crossref_then_openalex_as_searches() {
    let s = sources(Mode::WebOn).await;
    s.crossref.respond_json(
        "/works/10.5555%2Ftides.2019.001",
        200,
        &json!({"status": "ok", "message": crossref_work()}),
    );
    let lookup = GatewayLookup {
        gateway: &s.gateway,
        project: Some("p-1"),
    };
    let r = one(&written_out());
    assert_eq!(
        check(&lookup, &s.at, &r).await,
        Checked::Verified {
            source: Source::Crossref
        }
    );
    assert_eq!(s.openalex.requests().len(), 0, "Crossref verified it");

    // A DOI Crossref answers 404 for is asked of OpenAlex, by filter.
    s.openalex
        .respond_json("/works", 200, &json!({"results": [openalex_work()]}));
    let later = one("The set is at https://doi.org/10.5555/later.7.");
    let got = check(&lookup, &s.at, &later).await;
    assert_eq!(
        why(&got),
        "Crossref has no work with that DOI; OpenAlex has no work with that DOI",
        "the work OpenAlex gave is another DOI's, so it is not this one"
    );
    let asked = s.openalex.requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        asked[0].param("filter").as_deref(),
        Some("doi:10.5555/later.7")
    );
    assert_eq!(asked[0].header("accept"), Some("application/json"));

    let entries = s.sink.entries();
    assert_eq!(entries.len(), 3);
    for entry in &entries {
        assert_eq!(entry.purpose, Purpose::Search);
        assert_eq!(entry.decision, Decision::Allowed);
        assert_eq!(entry.project.as_deref(), Some("p-1"));
        let line = serde_json::to_string(entry).expect("json");
        assert!(!line.contains("tides") && !line.contains("later"), "{line}");
    }
}

/// In Standard mode the gateway refuses the lookup, so nothing reaches either source and the reference
/// is not verified, in the gateway's words; a source that hangs up leaves it not verified too.
#[tokio::test]
async fn a_lookup_the_gateway_refuses_or_that_fails_is_not_verified() {
    let s = sources(Mode::Standard).await;
    s.crossref.respond_json(
        "/works/10.5555%2Ftides.2019.001",
        200,
        &json!({"status": "ok", "message": crossref_work()}),
    );
    let lookup = GatewayLookup {
        gateway: &s.gateway,
        project: None,
    };
    let r = one(&written_out());
    let got = check(&lookup, &s.at, &r).await;
    let said = why(&got);
    assert!(
        said.starts_with("Crossref could not be asked (Blocked: a web search to "),
        "{said}"
    );
    assert!(
        said.contains("; OpenAlex could not be asked (Blocked: "),
        "{said}"
    );
    assert_eq!(s.crossref.requests().len() + s.openalex.requests().len(), 0);
    assert!(
        s.sink
            .entries()
            .iter()
            .all(|e| e.decision == Decision::Blocked)
    );

    let s = sources(Mode::WebOn).await;
    s.crossref.hang_up("/works/10.5555%2Ftides.2019.001");
    s.openalex.respond("/works", 429, "application/json", "{}");
    let lookup = GatewayLookup {
        gateway: &s.gateway,
        project: None,
    };
    let got = check(&lookup, &s.at, &r).await;
    let said = why(&got);
    assert!(said.starts_with("Crossref could not be asked ("), "{said}");
    assert!(
        said.ends_with("; OpenAlex could not be asked (it answered 429)"),
        "{said}"
    );
}
