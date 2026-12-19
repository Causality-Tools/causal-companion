//! Story S083: check scholarly references (the Backlog's E11). Every reference, author, title and DOI
//! here is invented; Crossref and OpenAlex are stubs on this machine, the dialog a stand-in and the model
//! a stub: no test reaches the internet.

use super::harness_page::{PLAN, demo};
use super::*;
use crate::confirm::{Confirm, Confirmation, Confirmed};
use cc_egress::Mode;
use cc_host::Cancel;
use cc_research::ReferenceEndpoints;
use futures_util::future::BoxFuture;
use serde_json::json;
use std::sync::{Arc, Mutex};

const TITLE: &str = "Tides at night in small harbours";
const DOI: &str = "10.5555/tides.2019.001";
/// The DOI as Crossref's address holds it: one segment of the path.
const DOI_PATH: &str = "/works/10.5555%2Ftides.2019.001";

/// A dialog that answers as told and keeps what it showed.
struct Stand {
    answer: Confirmed,
    shown: Mutex<Vec<Confirmation>>,
}

impl Stand {
    fn answering(answer: Confirmed) -> Arc<Self> {
        Arc::new(Stand {
            answer,
            shown: Mutex::default(),
        })
    }

    fn shown(&self) -> Vec<Confirmation> {
        self.shown.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl Confirm for Stand {
    fn confirm(&self, ask: Confirmation) -> BoxFuture<'static, Confirmed> {
        self.shown
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(ask);
        let answer = self.answer.clone();
        Box::pin(async move { answer })
    }
}

/// Crossref and OpenAlex as stubs: Crossref lists the one work, by its DOI and by its title; OpenAlex
/// lists nothing.
async fn sources() -> (StubServer, StubServer) {
    let work = json!({
        "DOI": DOI,
        "title": [TITLE],
        "author": [{"given": "Jo", "family": "Tarn"}, {"given": "Kit", "family": "Voss"}],
        "issued": {"date-parts": [[2019, 5, 2]]}
    });
    let crossref = StubServer::start().await.expect("crossref");
    crossref.respond_json(DOI_PATH, 200, &json!({"status": "ok", "message": work}));
    crossref.respond_json(
        "/works",
        200,
        &json!({"status": "ok", "message": {"items": [work]}}),
    );
    let openalex = StubServer::start().await.expect("openalex");
    openalex.respond_json("/works", 200, &json!({"results": []}));
    (crossref, openalex)
}

/// An app that reaches the two sources at the stubs, its gateway told it may search them, in `mode`,
/// with `dialog` the shell's, if any.
fn app_in(
    t: &TempDir,
    crossref: &StubServer,
    openalex: &StubServer,
    mode: Mode,
    dialog: Option<Arc<Stand>>,
) -> App {
    let app = App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
    .with_reference_endpoints(ReferenceEndpoints {
        crossref: crossref.url(),
        openalex: openalex.url(),
    });
    let app = match dialog {
        Some(d) => app.with_confirm(d),
        None => app,
    };
    // The stubs stand where the public sources are, so the gateway is told it may search them.
    app.gateway()
        .set_search_hosts(vec![crossref.host_port(), openalex.host_port()]);
    app.gateway().set_mode(mode);
    app
}

fn claim(text: &str) -> crate::CitedClaim {
    crate::CitedClaim {
        text: text.into(),
        citations: vec![crate::Citation {
            number: 1,
            handle: String::new(),
            doc_id: "d".into(),
            document: "d.md".into(),
            start: 0,
            end: 8,
            snippet: String::new(),
            place: None,
        }],
        support: None,
        open: None,
        references: Vec::new(),
    }
}

fn answer(claims: &[&str], caveats: &[&str]) -> AnswerReport {
    AnswerReport {
        coverage: Vec::new(),
        settings: None,
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: None,
        run: "ask-1".into(),
        question: "What moves the night tide?".into(),
        claims: claims.iter().map(|t| claim(t)).collect(),
        caveats: caveats.iter().map(|c| c.to_string()).collect(),
        verified: true,
        supported: claims.len(),
        unsupported: 0,
        verdict: String::new(),
        warnings: vec![],
        reading: String::new(),
        routing: None,
        support: None,
    }
}

/// The reference the stubs list, written out in full.
fn listed() -> String {
    format!(
        "Tarn, J., & Voss, K. (2019). {TITLE}. Journal of Invented Results. https://doi.org/{DOI}"
    )
}

/// The same work with a year that is not its year, and no DOI.
fn wrong_year() -> String {
    format!("Tarn, J., & Voss, K. (2021). {TITLE}. Journal of Invented Results.")
}

/// The searches in the outbound log: each one's decision and project.
fn searches(t: &TempDir) -> Vec<(String, String)> {
    std::fs::read_to_string(t.path().join("data").join(OUTBOUND_LOG))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).expect("entry"))
        .filter(|e| e["purpose"] == "search")
        .map(|e| {
            (
                e["decision"].as_str().unwrap_or_default().to_string(),
                e["project"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// Under "Web search on", on the person's yes: the dialog shows exactly what is sent and who receives
/// it, once; a reference Crossref lists is left unmarked, one with a wrong year is marked beside its
/// claim and among the warnings, and a reference written twice is looked up once. A citation in passing
/// follows the reference in full it cites, in whatever claim: clean beside the one verified, and
/// carrying the mark of the one that is not. One that cites neither is marked itself where it is closed
/// by `et al.`; two names and a year that cite neither are no reference. Each lookup is a search in the
/// outbound log, for the project.
#[tokio::test]
async fn each_reference_is_looked_up_on_the_persons_yes_and_one_not_borne_out_is_marked() {
    let t = TempDir::new("app-references").expect("temp");
    let (crossref, openalex) = sources().await;
    let dialog = Stand::answering(Confirmed::Allowed);
    let app = app_in(&t, &crossref, &openalex, Mode::WebOn, Some(dialog.clone()));
    let mut report = answer(
        &[
            &format!("The tide turns later at night. {}", listed()),
            &format!("A later paper says the same. {}", wrong_year()),
            &format!("Tarn et al. (2019) measured it twice. {}", listed()),
            "Tarn et al. (2019) measured it at night, and (Tarn & Voss, 2019) by day.",
            "Tarn et al. (2021) found the same, as Tarn and Voss (2021) say, and Tarn (2021) again.",
            "Tarn and Marl (2019) is another work, as Marl et al. (2019) is.",
        ],
        &["Tarn et al. (2021) was not among the files."],
    );
    app.check_references("p-1", false, true, &Cancel::new(), &mut report)
        .await;

    let shown = dialog.shown();
    assert_eq!(shown.len(), 1, "one ask an answer");
    assert_eq!(shown[0].tool, crate::CHECK_REFERENCES);
    assert_eq!(
        shown[0].action,
        "Look up the 2 scholarly references this answer gives, to check that each exists as written."
    );
    assert_eq!(
        shown[0].text,
        format!("DOI {DOI}\n{TITLE} Tarn 2021"),
        "exactly what is sent, and nothing of the claims"
    );
    assert_eq!(
        shown[0].receiver,
        "Crossref (api.crossref.org), then OpenAlex (api.openalex.org) for a reference Crossref does not bear out"
    );

    assert_eq!(
        report.claims[0].references,
        Vec::<String>::new(),
        "verified"
    );
    let mark = format!(
        "Reference not verified: \"Tarn, J., & Voss, K. (2021). {TITLE}\": Crossref lists that title with a \
         different year; OpenAlex has no work with that title."
    );
    assert_eq!(report.claims[1].references, std::slice::from_ref(&mark));
    assert_eq!(
        report.claims[2].references,
        Vec::<String>::new(),
        "the reference again, and its citation in passing, follow the one verified"
    );
    assert_eq!(
        report.claims[3].references,
        Vec::<String>::new(),
        "citations in passing of the reference verified, in a claim of their own"
    );
    assert_eq!(
        report.claims[4].references,
        std::slice::from_ref(&mark),
        "citations in passing of the reference not verified carry its mark, once"
    );
    let no_title =
        "Reference not verified: \"Marl et al. (2019)\": it gives no title or DOI to look up.";
    assert_eq!(
        report.claims[5].references,
        [no_title],
        "another work's citation follows neither reference"
    );
    assert_eq!(
        report.warnings,
        [
            format!("Claim 2: {mark}"),
            format!("Claim 5: {mark}"),
            format!("Claim 6: {no_title}")
        ]
    );
    assert_eq!(
        report.caveats,
        ["Tarn et al. (2021) was not among the files.", mark.as_str()],
        "a caveat's citation carries the mark as a caveat of its own"
    );

    // The DOI was asked for once though written twice; the title once of each source.
    let asked: Vec<String> = crossref.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(asked, [DOI_PATH, "/works"]);
    assert_eq!(openalex.requests().len(), 1);
    assert_eq!(
        searches(&t),
        vec![("allowed".to_string(), "p-1".to_string()); 3],
        "each lookup is a search in the outbound log"
    );
}

/// Nothing is looked up, and every reference is marked with why, when the person does not allow it,
/// nobody is there to ask, the run is one nobody watches, the project is Private, or web search is
/// off. Only the first asks at all; none reaches a source.
#[tokio::test]
async fn a_reference_that_may_not_be_looked_up_is_marked_never_clean() {
    let text = format!("The tide turns later at night. {}", listed());
    let written = format!(
        "Tarn, J., & Voss, K. (2019). {TITLE}. Journal of Invented Results. https://doi.org/{DOI}"
    );
    for (mode, dialog, private, present, why, asks) in [
        (
            Mode::WebOn,
            Some(Confirmed::NotAllowed),
            false,
            true,
            "you did not allow the lookup, so nothing was looked up",
            1,
        ),
        (
            Mode::WebOn,
            Some(Confirmed::Failed("no window.".into())),
            false,
            true,
            "the app's dialog could not be shown (no window), so nothing was looked up",
            1,
        ),
        (
            Mode::WebOn,
            None,
            false,
            true,
            "nobody was there to allow the lookup, so nothing was looked up",
            0,
        ),
        (
            Mode::WebOn,
            Some(Confirmed::Allowed),
            false,
            false,
            "nobody was there to allow the lookup, so nothing was looked up",
            0,
        ),
        (
            Mode::WebOn,
            Some(Confirmed::Allowed),
            true,
            true,
            "this project is Private, so nothing is looked up for it",
            0,
        ),
        (
            Mode::Standard,
            Some(Confirmed::Allowed),
            false,
            true,
            "web search is off, so nothing was looked up",
            0,
        ),
    ] {
        let t = TempDir::new("app-references-held").expect("temp");
        let (crossref, openalex) = sources().await;
        let dialog = dialog.map(Stand::answering);
        let app = app_in(&t, &crossref, &openalex, mode, dialog.clone());
        let mut report = answer(&[&text], &[]);
        app.check_references("p-1", private, present, &Cancel::new(), &mut report)
            .await;
        let mark = format!("Reference not verified: \"{written}\": {why}.");
        assert_eq!(
            report.claims[0].references,
            std::slice::from_ref(&mark),
            "{why}"
        );
        assert_eq!(report.warnings, [format!("Claim 1: {mark}")]);
        assert_eq!(dialog.map_or(0, |d| d.shown().len()), asks, "{why}");
        assert_eq!(
            crossref.requests().len() + openalex.requests().len(),
            0,
            "{why}"
        );
        assert_eq!(
            searches(&t),
            [],
            "nothing went out, so nothing is logged as sent"
        );
    }
}

/// A citation in passing closed by `et al.` has nothing to look up: it is marked without the dialog or
/// a call. A reference a caveat gives is marked as a caveat of its own. An answer that gives no
/// reference, whatever names and years in brackets it writes, is left as it was, and nobody is asked.
#[tokio::test]
async fn a_citation_in_passing_and_a_caveats_reference_are_marked_and_no_reference_asks_nothing() {
    let t = TempDir::new("app-references-passing").expect("temp");
    let (crossref, openalex) = sources().await;
    let dialog = Stand::answering(Confirmed::Allowed);
    let app = app_in(&t, &crossref, &openalex, Mode::WebOn, Some(dialog.clone()));
    let mut report = answer(
        &["The tide turns later at night, as Tarn et al. (2019) measured."],
        &["Voss et al. (2021) could not be read."],
    );
    app.check_references("p-1", false, true, &Cancel::new(), &mut report)
        .await;
    assert_eq!(
        report.claims[0].references,
        ["Reference not verified: \"Tarn et al. (2019)\": it gives no title or DOI to look up."]
    );
    assert_eq!(
        report.caveats,
        [
            "Voss et al. (2021) could not be read.",
            "Reference not verified: \"Voss et al. (2021)\": it gives no title or DOI to look up."
        ]
    );
    assert_eq!(dialog.shown().len(), 0);
    assert_eq!(crossref.requests().len() + openalex.requests().len(), 0);

    // Capitalised words and a year in brackets, as any answer writes them: months, places, people, a
    // report's or an act's name. None is a reference, so nothing is marked.
    let plain = answer(
        &[
            "The tide turns later at night (2019 was a calm year).",
            "Sales rose in the spring (March and April 2024).",
            "The Budget and Forecast (2024) shows a rise.",
            "Revenue grew in Europe and Asia (2023).",
            "The plan (Sales and Marketing, 2023) sets it out.",
            "Helen Okafor and Tom Reed (2024) signed the lease.",
            "The Health and Safety Act (1974) applies.",
        ],
        &[
            "Nothing more was read.",
            "It was agreed between January and June (2023).",
        ],
    );
    let mut report = plain.clone();
    app.check_references("p-1", false, true, &Cancel::new(), &mut report)
        .await;
    assert_eq!(report, plain);
    assert_eq!(dialog.shown().len(), 0);
}

/// An answer's references past the first twenty are not looked up, and say so: none is left unmarked.
#[tokio::test]
async fn references_past_the_first_twenty_are_marked_as_not_looked_up() {
    let t = TempDir::new("app-references-many").expect("temp");
    let (crossref, openalex) = sources().await;
    let dialog = Stand::answering(Confirmed::Allowed);
    let app = app_in(&t, &crossref, &openalex, Mode::WebOn, Some(dialog.clone()));
    let texts: Vec<String> = (1..=crate::LOOKED_UP_MAX + 1)
        .map(|n| format!("Set {n} is at doi:10.5555/set.{n}"))
        .collect();
    let mut report = answer(&texts.iter().map(String::as_str).collect::<Vec<_>>(), &[]);
    app.check_references("p-1", false, true, &Cancel::new(), &mut report)
        .await;
    assert_eq!(dialog.shown()[0].text.lines().count(), crate::LOOKED_UP_MAX);
    assert_eq!(crossref.requests().len(), crate::LOOKED_UP_MAX);
    assert_eq!(
        report.claims[0].references,
        [
            "Reference not verified: \"10.5555/set.1\": Crossref has no work with that DOI; OpenAlex has no work with that DOI."
        ]
    );
    assert_eq!(
        report.claims[crate::LOOKED_UP_MAX].references,
        [
            "Reference not verified: \"10.5555/set.21\": only the first 20 references of an answer are looked up."
        ]
    );
    assert!(report.claims.iter().all(|c| c.references.len() == 1));
}

/// With web search off, as it is until something turns it on, a reference in full is not looked up, and
/// a citation in passing of it in another claim is marked with it: never clean beside a reference that
/// is not verified.
#[tokio::test]
async fn a_citation_of_a_reference_not_looked_up_is_marked_with_it() {
    let t = TempDir::new("app-references-cited").expect("temp");
    let (crossref, openalex) = sources().await;
    let app = app_in(&t, &crossref, &openalex, Mode::Standard, None);
    let mut report = answer(
        &[
            "Tarn et al. (2019) found the tide turns later at night.",
            &format!("The survey is listed. {}", listed()),
            "The harbour opened in May (Tarn, 2019).",
            "Voss (2019) is not cited by it.",
        ],
        &[],
    );
    app.check_references("p-1", false, true, &Cancel::new(), &mut report)
        .await;
    let mark = format!(
        "Reference not verified: \"{}\": web search is off, so nothing was looked up.",
        listed()
    );
    for claim in 0..3 {
        assert_eq!(
            report.claims[claim].references,
            std::slice::from_ref(&mark),
            "claim {}",
            claim + 1
        );
    }
    assert_eq!(report.claims[3].references, Vec::<String>::new());
    assert_eq!(crossref.requests().len() + openalex.requests().len(), 0);
}

/// The lookups hold the answer back, so they end: stopping the run stops the one under way at once and
/// starts no other, and none starts once they have taken as long as they may. Each reference not
/// looked up says which, and the answer is left with its marks.
#[tokio::test]
async fn the_lookups_stop_with_the_run_and_after_their_time() {
    let texts: Vec<String> = (1..=3)
        .map(|n| format!("Set {n} is at doi:10.5555/set.{n}"))
        .collect();
    let claims: Vec<&str> = texts.iter().map(String::as_str).collect();
    let hold = |crossref: &StubServer| {
        for n in 1..=3 {
            crossref.hold(&format!("/works/10.5555%2Fset.{n}"), 20_000);
        }
    };

    // Stopped while Crossref is silent on the first: no call is waited for, and no other is made.
    let t = TempDir::new("app-references-stopped").expect("temp");
    let (crossref, openalex) = sources().await;
    hold(&crossref);
    let dialog = Stand::answering(Confirmed::Allowed);
    let app = app_in(&t, &crossref, &openalex, Mode::WebOn, Some(dialog.clone()));
    let cancel = Cancel::new();
    let stop = cancel.clone();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        stop.cancel();
    });
    let began = std::time::Instant::now();
    let mut report = answer(&claims, &[]);
    app.check_references("p-1", false, true, &cancel, &mut report)
        .await;
    stopper.join().expect("stopper");
    assert!(
        began.elapsed() < std::time::Duration::from_secs(10),
        "the silent source was not waited for"
    );
    for (n, claim) in report.claims.iter().enumerate() {
        assert_eq!(
            claim.references,
            [format!(
                "Reference not verified: \"10.5555/set.{}\": the run was stopped, so this was not looked up.",
                n + 1
            )]
        );
    }
    assert_eq!(crossref.requests().len(), 1, "only the first was under way");
    assert_eq!(openalex.requests().len(), 0);

    // Stopped while the dialog asks: nothing is looked up.
    let mut report = answer(&claims, &[]);
    app.check_references("p-1", false, true, &cancel, &mut report)
        .await;
    assert!(report.claims.iter().all(|c| c.references.len() == 1
        && c.references[0].ends_with(": the run was stopped, so this was not looked up.")));
    assert_eq!(crossref.requests().len(), 1);

    // Out of time: the lookups may take no time at all, so none starts.
    let t = TempDir::new("app-references-late").expect("temp");
    let (crossref, openalex) = sources().await;
    let app = app_in(&t, &crossref, &openalex, Mode::WebOn, Some(dialog.clone()));
    let mut report = answer(&claims, &[]);
    app.check_references_within(
        "p-1",
        false,
        true,
        &Cancel::new(),
        std::time::Duration::ZERO,
        &mut report,
    )
    .await;
    for (n, claim) in report.claims.iter().enumerate() {
        assert_eq!(
            claim.references,
            [format!(
                "Reference not verified: \"10.5555/set.{}\": the answer's lookups had taken 0 seconds, so this was not looked up.",
                n + 1
            )]
        );
    }
    assert_eq!(crossref.requests().len() + openalex.requests().len(), 0);

    // A slow source: the first lookup is let finish, and the rest are not started after it.
    let t = TempDir::new("app-references-slow").expect("temp");
    let (crossref, openalex) = sources().await;
    crossref.hold("/works/10.5555%2Fset.1", 1_100);
    let app = app_in(&t, &crossref, &openalex, Mode::WebOn, Some(dialog.clone()));
    let mut report = answer(&claims, &[]);
    app.check_references_within(
        "p-1",
        false,
        true,
        &Cancel::new(),
        std::time::Duration::from_secs(1),
        &mut report,
    )
    .await;
    assert!(
        report.claims[0].references[0]
            .ends_with(": Crossref has no work with that DOI; OpenAlex has no work with that DOI."),
        "{:?}",
        report.claims[0].references
    );
    for claim in &report.claims[1..] {
        assert!(
            claim.references[0].ends_with(
                ": the answer's lookups had taken 1 seconds, so this was not looked up."
            ),
            "{:?}",
            claim.references
        );
    }
    assert_eq!(crossref.requests().len(), 1);
    assert_eq!(openalex.requests().len(), 1);
}

/// A document written from the answer says an unverified reference among its caveats.
#[test]
fn a_document_written_from_the_answer_carries_the_mark_among_its_caveats() {
    let mut report = answer(
        &["The tide turns later at night, as Tarn et al. (2019) measured."],
        &[],
    );
    let mark =
        "Reference not verified: \"Tarn et al. (2019)\": it gives no title or DOI to look up.";
    report.claims[0].references.push(mark.into());
    let (draft, unanchored) = crate::work::answer_draft(&report, "harness 0.1.0");
    assert_eq!(unanchored, 0);
    let written = serde_json::to_string(&draft).expect("json");
    assert!(
        written.contains("Reference not verified: \\\"Tarn et al. (2019)\\\""),
        "{written}"
    );
    report.claims[0].references.clear();
    let (clean, _) = crate::work::answer_draft(&report, "harness 0.1.0");
    assert!(
        !serde_json::to_string(&clean)
            .expect("json")
            .contains("Reference not verified")
    );
}

/// A question asked of a project: the answer's references are checked before it is shown and kept. With
/// web search off, as it is until something turns it on, each is marked beside its claim, among the
/// warnings and, for a caveat's, among the caveats; the kept answer holds the marks.
#[tokio::test(flavor = "current_thread")]
async fn an_asked_answers_references_are_marked_before_it_is_shown_and_kept() {
    let t = TempDir::new("app-references-asked").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let answer = r#"{"step":"final_answer","claims":[
  {"text":"Helen Okafor decided the opening date, as Tarn et al. (2019) describe.","cites":["E1","E1"]},
  {"text":"The opening date was hers to set.","cites":["E1"]},
  {"text":"The lens was damaged.","cites":["ev_999"]}],"caveats":["Voss et al. (2021) was not among the files."]}"#;
    for reply in [PLAN, answer, answer] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let asked = app
        .ask(
            &entry,
            "What led to the delay, and who decided it?",
            &routes,
            |_| {},
            &cc_host::Cancel::new(),
        )
        .await
        .expect("asked");
    let report = asked.answer.expect("a delivery");
    let mark =
        "Reference not verified: \"Tarn et al. (2019)\": it gives no title or DOI to look up.";
    assert_eq!(report.claims[0].references, [mark], "{report:#?}");
    assert_eq!(report.claims[1].references, Vec::<String>::new());
    assert!(
        report.warnings.contains(&format!("Claim 1: {mark}")),
        "{:?}",
        report.warnings
    );
    assert!(
        report.caveats.iter().any(|c| c
            == "Reference not verified: \"Voss et al. (2021)\": it gives no title or DOI to look up."),
        "{:?}",
        report.caveats
    );
    let kept = app
        .answer_by_run(&entry, &report.run)
        .expect("read")
        .expect("the kept answer");
    assert_eq!(kept.claims[0].references, [mark]);
}

/// Asked of a project under "Web search on" with the person there: a Private project's reference is not
/// looked up, nobody is asked and nothing reaches a source; made Shared, the same answer's reference is
/// looked up on the person's yes, and is left unmarked once Crossref bears it out.
#[tokio::test(flavor = "current_thread")]
async fn a_private_projects_reference_is_never_looked_up_and_a_shared_ones_is_on_a_yes() {
    let t = TempDir::new("app-references-level").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let (crossref, openalex) = sources().await;
    let dialog = Stand::answering(Confirmed::Allowed);
    let app = app
        .with_confirm(dialog.clone())
        .with_reference_endpoints(ReferenceEndpoints {
            crossref: crossref.url(),
            openalex: openalex.url(),
        });
    app.gateway()
        .set_search_hosts(vec![crossref.host_port(), openalex.host_port()]);
    app.gateway().set_mode(Mode::WebOn);
    let answer = serde_json::json!({"step": "final_answer", "claims": [
        {"text": format!("Helen Okafor decided the opening date. {}", listed()), "cites": ["E1", "E1"]},
        {"text": "The opening date was hers to set.", "cites": ["E1"]}], "caveats": []})
    .to_string();
    let ask = |entry: ProjectEntry| {
        let (app, stub, routes, answer) = (&app, &stub, &routes, &answer);
        async move {
            for reply in [PLAN, answer.as_str()] {
                stub.script_chat(ChatScript::answer(reply));
            }
            app.ask(
                &entry,
                "What led to the delay, and who decided it?",
                routes,
                |_| {},
                &cc_host::Cancel::new(),
            )
            .await
            .expect("asked")
            .answer
            .expect("a delivery")
        }
    };

    app.set_sharing(&entry.id, crate::Sharing::Private)
        .expect("made Private");
    let private = app.projects().expect("list").remove(0);
    let report = ask(private).await;
    assert_eq!(report.claims[0].references.len(), 1, "{report:#?}");
    assert!(
        report.claims[0].references[0]
            .ends_with(": this project is Private, so nothing is looked up for it."),
        "{:?}",
        report.claims[0].references
    );
    assert_eq!(
        dialog.shown().len(),
        0,
        "a Private project's lookup asks nobody"
    );
    assert_eq!(crossref.requests().len() + openalex.requests().len(), 0);

    app.set_sharing(&entry.id, crate::Sharing::Shared)
        .expect("made Shared");
    let shared = app.projects().expect("list").remove(0);
    let report = ask(shared).await;
    assert_eq!(
        report.claims[0].references,
        Vec::<String>::new(),
        "{report:#?}"
    );
    assert_eq!(dialog.shown().len(), 1);
    assert_eq!(dialog.shown()[0].text, format!("DOI {DOI}"));
    let asked: Vec<String> = crossref.requests().into_iter().map(|r| r.path).collect();
    assert_eq!(asked, [DOI_PATH]);
}
