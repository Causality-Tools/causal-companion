//! Story S083: check scholarly references (E11-Web-Research.md). Every reference, author, title and DOI
//! here is invented; Crossref and OpenAlex are stubs on this machine, the dialog a stand-in and the model
//! a stub: no test reaches the internet.

use super::harness_page::{PLAN, ROUND_1, ROUND_2, demo};
use super::*;
use crate::confirm::{Confirm, Confirmation, Confirmed};
use cc_egress::Mode;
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
        &MockKeychain::new(),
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
        references: Vec::new(),
    }
}

fn answer(claims: &[&str], caveats: &[&str]) -> AnswerReport {
    AnswerReport {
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
/// claim and among the warnings, a reference written twice is looked up once, and a citation in passing
/// of a reference given in full follows it. Each lookup is a search in the outbound log, for the project.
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
        ],
        &[],
    );
    app.check_references("p-1", false, true, &mut report).await;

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
    assert_eq!(report.warnings, [format!("Claim 2: {mark}")]);
    assert_eq!(report.caveats, Vec::<String>::new());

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
        app.check_references("p-1", private, present, &mut report)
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

/// A citation in passing has nothing to look up: it is marked without the dialog or a call. A reference
/// a caveat gives is marked as a caveat of its own. An answer that gives no reference is left as it was,
/// and nobody is asked.
#[tokio::test]
async fn a_citation_in_passing_and_a_caveats_reference_are_marked_and_no_reference_asks_nothing() {
    let t = TempDir::new("app-references-passing").expect("temp");
    let (crossref, openalex) = sources().await;
    let dialog = Stand::answering(Confirmed::Allowed);
    let app = app_in(&t, &crossref, &openalex, Mode::WebOn, Some(dialog.clone()));
    let mut report = answer(
        &["The tide turns later at night, as Tarn et al. (2019) measured."],
        &["Voss and Marl (2021) could not be read."],
    );
    app.check_references("p-1", false, true, &mut report).await;
    assert_eq!(
        report.claims[0].references,
        ["Reference not verified: \"Tarn et al. (2019)\": it gives no title or DOI to look up."]
    );
    assert_eq!(
        report.caveats,
        [
            "Voss and Marl (2021) could not be read.",
            "Reference not verified: \"Voss and Marl (2021)\": it gives no title or DOI to look up."
        ]
    );
    assert_eq!(dialog.shown().len(), 0);
    assert_eq!(crossref.requests().len() + openalex.requests().len(), 0);

    let plain = answer(
        &["The tide turns later at night (2019 was a calm year)."],
        &["Nothing more was read."],
    );
    let mut report = plain.clone();
    app.check_references("p-1", false, true, &mut report).await;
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
    app.check_references("p-1", false, true, &mut report).await;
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
  {"text":"The lens was damaged.","cites":["ev_999"]}],"caveats":["Voss and Marl (2021) was not among the files."]}"#;
    for reply in [PLAN, ROUND_1, ROUND_2, answer, answer] {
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
            == "Reference not verified: \"Voss and Marl (2021)\": it gives no title or DOI to look up."),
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
            for reply in [PLAN, ROUND_1, ROUND_2, answer.as_str()] {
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
