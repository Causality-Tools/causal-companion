//! Story S445 (the Backlog's E28), test F11: a decision model that stops answering is never read as
//! a "no". An ask consults System One at several points; here each in turn goes unanswered while the
//! rest answer, each on a folder of its own so nothing is answered from what an earlier ask saved.
//! The run carries on in a limited way and says which, nothing of the failure is saved, and with the
//! chat model away too the passages found are quoted. The folder is the demo's and both models are
//! stubs on this machine.

use super::*;
use cc_core::{Frame, Outcome};
use cc_models::paths;
use serde_json::json;

const ASKED: &str = "What does the folder say about the delay?";

/// What the chat model writes when it is asked to: one claim, cited to the first passage.
const WRITTEN: &str = r#"{"step":"final_answer","claims":[{"text":"The opening was postponed because the safety inspection failed.","cites":["ev_1"]}],"caveats":[]}"#;

/// The plan the chat model writes when the pick is handed up to it.
const PLAN: &str = r#"{"approach":"Search the documents.","look_for":["the delay"],"lookups":[]}"#;

/// The points an ask consults System One at, each with words only its request holds.
const KIND: &str = "A question about what the project's files say";
const WIKI_FIRST: &str = "Do these lines from the project's Wiki";
const WAY: &str = "How should the run go about this task?";
const TAKE: &str = "Should the run make this look-up before it writes?";
const REORDER: &str = "Does this passage answer the question, or hold the fact";
const PAGE: &str = "Does this document hold what the question asks for?";
const ENOUGH: &str = "Is what was found enough to answer the task?";
const FACT: &str = "Do the passages state this claim";

/// How a decision model stops answering: its connection closes with the request in hand, or its
/// host answers 503, as one does whose model is loading or has failed.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Outage {
    Closed,
    Failing,
}

/// Every decision request holds this.
const EVERY_DECISION: &str = "\"questions\"";

/// Stops `s1` answering the requests that hold `words`.
fn stop_answering(s1: &StubServer, words: &str, how: Outage) {
    match how {
        Outage::Closed => s1.hang_up_where(words),
        Outage::Failing => s1.fail_where(words, 503),
    }
}

/// Has `s1` answer everything again. A run of failed requests marks a decision model as not
/// answering, and one request looks every 30 seconds whether it is back: that look is stood in
/// for here, as a test cannot wait for it.
async fn answering_again(app: &App, entry: &ProjectEntry, s1: &StubServer) {
    s1.answer_all_again();
    let routes = app.routes(app.ask_level(entry)).await.expect("routes");
    let r = routes.system_one().expect("a decision model");
    cc_models::HostQueue::of(&r.client.host().base_url).heard(&r.model, true);
}

struct Folder {
    app: App,
    entry: ProjectEntry,
    chat: StubServer,
    s1: StubServer,
    _t: TempDir,
}

/// What an ask did, read from its frames, its report and the trace of its calls.
struct Ran {
    outcome: Outcome,
    noted: Vec<String>,
    report: Option<crate::AnswerReport>,
    /// Each step's calls: how many, and how many answered from what was saved.
    asked: std::collections::BTreeMap<String, (usize, usize)>,
    /// The decisions sent to the decision model's host.
    sent: usize,
    /// The chat model's requests, as it was sent them.
    chats: Vec<String>,
    /// Why each step of the run did what it did, as the step list keeps it.
    steps: Vec<String>,
}

impl Ran {
    fn report(&self) -> &crate::AnswerReport {
        self.report.as_ref().expect("an answer")
    }

    fn claims(&self) -> Vec<(&str, Option<&str>)> {
        self.report()
            .claims
            .iter()
            .map(|c| (c.text.as_str(), c.support.as_deref()))
            .collect()
    }

    /// Everything the run told the person of how it worked: what it noted as it went, how it read
    /// the task, what it read, what the check said, and each step's reason.
    fn said(&self) -> String {
        let r = self.report();
        let mut said = self.noted.clone();
        said.push(r.reading.clone());
        said.extend(r.routing.clone());
        said.extend(r.support.as_ref().and_then(|s| s.note.clone()));
        said.extend(self.steps.iter().cloned());
        said.join("\n")
    }
}

impl Folder {
    /// The demo folder, mapped, with a decision model that answers every point of an ask: a
    /// question to answer, not answered by what the run starts from, so two look-ups are taken,
    /// found enough, and the one claim written is stated by its passage.
    async fn new(name: &str) -> Folder {
        let t = TempDir::new(name).expect("temp");
        let (app, entry, chat, s1) = super::pick::project(&t, "look_up").await;
        let sure = super::quick::sure;
        s1.answer_offering("take", &sure("take"));
        s1.answer_offering("answer", &sure("answer"));
        s1.answer_offering("does_not", &sure("does_not"));
        s1.answer_offering("enough", &sure("enough"));
        s1.answer_instructed(WIKI_FIRST, &sure("short"));
        let noul = |yes: f64| json!({"type": "noul", "noul": yes});
        s1.answer_questions(
            "/v1/systemone",
            &json!({"states": noul(0.97), "answers": noul(0.7), "read": noul(0.1)}),
        );
        app.set_levers(crate::Levers::default());
        Folder {
            app,
            entry,
            chat,
            s1,
            _t: t,
        }
    }

    /// Why each step kept in the project's step list did what it did, oldest first.
    fn step_reasons(&self) -> Vec<String> {
        let store = self.app.open_project(&self.entry.id).expect("open");
        let (all, _) = cc_graph::WorkGraph::new(&store)
            .and_then(|w| w.snapshot(&[]))
            .expect("the work graph");
        all.iter()
            .filter(|n| n.kind == cc_graph::WorkKind::Step)
            .map(|n| n.reason.as_str().to_string())
            .collect()
    }

    fn decisions(&self) -> usize {
        self.s1
            .requests()
            .iter()
            .filter(|q| q.path == "/v1/systemone")
            .count()
    }

    /// Asks the question, the chat model answering `replies` in turn and refusing nothing.
    async fn ask(&self, replies: &[&str]) -> Ran {
        for reply in replies {
            self.chat.script_chat(ChatScript::answer(reply));
        }
        let routes = self
            .app
            .routes(self.app.ask_level(&self.entry))
            .await
            .expect("routes");
        let (from, sent, chats) = (
            self.app.cache().trace().len(),
            self.decisions(),
            self.chat.requests().len(),
        );
        let steps_before = self.step_reasons().len();
        let mut frames = Vec::new();
        let asked = Box::pin(self.app.ask(
            &self.entry,
            ASKED,
            &routes,
            |f| frames.push(f),
            &cc_host::Cancel::new(),
        ))
        .await
        .expect("asked");
        let trace = self.app.cache().trace().split_off(from);
        let mut steps = std::collections::BTreeMap::new();
        for t in &trace {
            steps.insert(t.purpose.clone(), paths::asked_for(&trace, &t.purpose));
        }
        let reasons = self.step_reasons().split_off(steps_before);
        Ran {
            outcome: asked.outcome,
            noted: frames
                .into_iter()
                .filter_map(|f| match f {
                    Frame::Noted { words } => Some(words),
                    _ => None,
                })
                .collect(),
            report: asked.answer,
            asked: steps,
            sent: self.decisions() - sent,
            chats: self
                .chat
                .requests()
                .split_off(chats)
                .into_iter()
                .filter(|q| q.path == "/api/chat")
                .map(|q| q.json().to_string())
                .collect(),
            steps: reasons,
        }
    }
}

/// Words that say a run worked in a limited way because a model did not answer.
const LIMITED: [&str; 5] = [
    "did not answer",
    "could not be asked",
    "could not read the task type",
    "was not judged",
    "decision model failed",
];

const CLAIM: &str = "The opening was postponed because the safety inspection failed.";

/// The control: with every point answering, each is asked of its host, the answer is the one
/// written, and nothing says a limited mode was taken.
#[tokio::test(flavor = "current_thread")]
async fn with_the_decision_model_answering_no_limited_mode_is_said() {
    let f = Folder::new("app-s445-control").await;
    let ran = f.ask(&[WRITTEN]).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    assert_eq!(ran.claims(), [(CLAIM, None)]);
    for step in [
        "route",
        "start",
        "pick",
        "take",
        "rerank",
        "open-page",
        "gate",
        "support",
    ] {
        let (calls, cached) = ran.asked.get(step).copied().unwrap_or_default();
        assert!(calls > 0 && cached == 0, "{step}: {:?}", ran.asked);
    }
    assert_eq!(ran.chats.len(), 1, "the writing alone");
    let said = ran.said();
    for words in LIMITED {
        assert!(!said.contains(words), "{words}: {said}");
    }
    // What was answered is saved: the same question sends the decision model nothing.
    assert!(ran.sent > 0);
    let again = f.ask(&[]).await;
    assert_eq!(again.claims(), [(CLAIM, None)]);
    assert_eq!(again.sent, 0, "{:?}", again.asked);
}

/// One point of an ask that System One is consulted at, going unanswered.
struct Point {
    /// Words only its request holds.
    request: &'static str,
    /// The step, as the trace names it.
    step: &'static str,
    /// What the chat model is asked in the run, in turn.
    replies: &'static [&'static str],
    /// How the run says the limited mode it took.
    says: &'static [&'static str],
}

/// F11: each point an ask consults System One at goes unanswered in turn, the rest answering. The
/// run still delivers the answer written, its claim is not marked as unsupported, and it says the
/// limited mode it took. Nothing of the failure is saved: once the decision model answers again,
/// the same question asks that point of its host, and no limited mode is said.
#[tokio::test(flavor = "current_thread")]
async fn each_point_system_one_is_consulted_at_carries_on_and_says_so_when_it_does_not_answer() {
    let _ships = crate::tests::ships_the_loop();
    let points = [
        Point {
            request: KIND,
            step: "route",
            replies: &[WRITTEN],
            says: &["System One could not read the task type: "],
        },
        Point {
            request: WIKI_FIRST,
            step: "start",
            replies: &[WRITTEN],
            says: &[
                ": whether the passages search found answer the task was not judged, so the run looks further",
            ],
        },
        Point {
            request: WAY,
            step: "pick",
            replies: &[PLAN, WRITTEN],
            says: &[
                "The decision model did not answer (",
                "), so the chat model plans this run.",
            ],
        },
        Point {
            request: TAKE,
            step: "take",
            replies: &[WRITTEN],
            says: &[
                "The decision model did not answer about 2 of the 2 look-ups offered (",
                "), so each is taken.",
            ],
        },
        Point {
            request: REORDER,
            step: "rerank",
            replies: &[WRITTEN],
            says: &["Search's own order: System One could not be asked ("],
        },
        Point {
            request: PAGE,
            step: "open-page",
            replies: &[WRITTEN],
            says: &[
                "Whether to read a page whole was judged for 0 of 12: System One could not be asked about the rest (",
                "), so they were read only where search found them.",
            ],
        },
        Point {
            request: ENOUGH,
            step: "gate",
            replies: &[WRITTEN],
            says: &[
                ": whether what was found is enough was not judged, so the run writes from what was found",
            ],
        },
        Point {
            request: FACT,
            step: "support",
            replies: &[WRITTEN, r#"{"stated":true,"why":""}"#],
            says: &[
                "System One did not answer 1 question the check put to it (",
                "): what it was asked went to the chat model in its place, or reads as not checked.",
            ],
        },
    ];
    let outages = [Outage::Closed, Outage::Failing];
    for (point, how) in points
        .iter()
        .flat_map(|p| outages.into_iter().map(move |how| (p, how)))
    {
        let step = point.step;
        // The reordering and the pages are asked of many passages at once: failing on the host's
        // own side, three of those mark the model as not answering, and every later point then
        // goes unasked too. That is the outage of the test below, not one point's.
        if how == Outage::Failing && matches!(step, "rerank" | "open-page") {
            continue;
        }
        let step = &format!("{step}, {how:?}");
        let f = Folder::new("app-s445-point").await;
        stop_answering(&f.s1, point.request, how);
        let ran = f.ask(point.replies).await;
        assert!(
            matches!(ran.outcome, Outcome::Delivered { .. }),
            "{step}: {:?}",
            ran.outcome
        );
        // No false negative: the claim written is delivered, and nothing marks it unsupported.
        assert_eq!(ran.claims(), [(CLAIM, None)], "{step}");
        assert_eq!(ran.chats.len(), point.replies.len(), "{step}");
        let (calls, cached) = ran.asked.get(point.step).copied().unwrap_or_default();
        assert!(calls > 0 && cached == 0, "{step}: {:?}", ran.asked);
        let said = ran.said();
        for words in point.says {
            assert!(said.contains(words), "{step}: {words}\n{said}");
        }
        // A reordering or a page that cannot be judged stops the asking there.
        if matches!(point.step, "rerank" | "open-page") {
            assert!(calls <= 2, "{step}: {:?}", ran.asked);
        }
        // The look-up whose passages stayed in search's order says so where the writer reads it.
        if point.step == "rerank" {
            assert!(
                ran.chats[0].contains("Search's own order: System One could not be asked ("),
                "{}",
                ran.chats[0]
            );
        }

        // Answering again, the point is asked of its host: nothing was saved of its silence.
        answering_again(&f.app, &f.entry, &f.s1).await;
        let again = f.ask(&[WRITTEN, WRITTEN]).await;
        assert_eq!(again.claims(), [(CLAIM, None)], "{step}");
        let (calls, cached) = again.asked.get(point.step).copied().unwrap_or_default();
        assert!(calls > 0 && cached == 0, "{step} again: {:?}", again.asked);
        let said = again.said();
        for words in LIMITED {
            assert!(!said.contains(words), "{step} again: {words}\n{said}");
        }
    }
}

/// F11 with the chat model away too: the decision model answers nothing and the chat model
/// refuses every call. The run looks up what code offers and quotes the passages found, as it does
/// with no chat model set up; it says why at each step, and no claim is called unsupported for a
/// check nobody could make. With both back, the same question is written as usual.
#[tokio::test(flavor = "current_thread")]
async fn with_both_models_away_the_passages_found_are_quoted_and_nothing_is_saved() {
    let _ships = crate::tests::ships_the_loop();
    for how in [Outage::Closed, Outage::Failing] {
        both_away(how).await;
    }
}

async fn both_away(how: Outage) {
    let f = Folder::new("app-s445-both").await;
    stop_answering(&f.s1, EVERY_DECISION, how);
    f.chat.refuse_chat();
    let ran = f.ask(&[]).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    let report = ran.report();
    assert!(
        report.caveats[0].starts_with(cc_core::CHAT_DID_NOT_WRITE)
            && report.caveats[0].contains(cc_core::QUOTED_INSTEAD)
            && report.caveats[0].ends_with("check the host's own log."),
        "{:?}",
        report.caveats
    );
    assert!(!report.claims.is_empty());
    for claim in &report.claims {
        assert!(
            claim.text.starts_with('"') && !claim.citations.is_empty(),
            "{claim:?}"
        );
        assert!(
            claim
                .support
                .as_deref()
                .is_none_or(|s| s.starts_with("Not checked")),
            "{claim:?}"
        );
    }
    // Asked to plan, once; never asked to write.
    assert_eq!(
        ran.asked.get("plan").map(|a| a.0),
        Some(1),
        "{:?}",
        ran.asked
    );
    assert_eq!(ran.asked.get("write"), None, "{:?}", ran.asked);
    for words in [
        "), so the chat model plans this run.",
        "The chat model did not answer when asked to plan (",
        "and the chat model that would plan did not answer, so the run looks up what was offered.",
    ] {
        assert!(
            ran.noted.iter().any(|n| n.contains(words)),
            "{words}: {:?}",
            ran.noted
        );
    }

    answering_again(&f.app, &f.entry, &f.s1).await;
    f.chat.refuse_chat_but("");
    let again = f.ask(&[WRITTEN]).await;
    assert_eq!(again.claims(), [(CLAIM, None)]);
    let said = again.said();
    for words in LIMITED {
        assert!(!said.contains(words), "{words}\n{said}");
    }
}

/// S445: the decision model answers and the chat model refuses when asked to write. What the
/// look-ups found is quoted with its sources, the answer says the chat model did not write and
/// why, and it is asked once.
#[tokio::test(flavor = "current_thread")]
async fn a_chat_model_that_refuses_to_write_gets_the_passages_found_quoted() {
    let f = Folder::new("app-s445-refused").await;
    f.chat.refuse_chat();
    let ran = f.ask(&[]).await;
    assert!(
        matches!(ran.outcome, Outcome::Delivered { .. }),
        "{:?}",
        ran.outcome
    );
    let report = ran.report();
    assert!(
        report.caveats[0].starts_with(cc_core::CHAT_DID_NOT_WRITE)
            && report.caveats[0].contains("refused")
            && report.caveats[0].ends_with("check the host's own log."),
        "{:?}",
        report.caveats
    );
    assert!(!report.claims.is_empty());
    assert!(
        report
            .claims
            .iter()
            .all(|c| c.text.starts_with('"') && !c.citations.is_empty()),
        "{:?}",
        report.claims
    );
    assert_eq!(
        ran.asked.get("write").map(|a| a.0),
        Some(1),
        "{:?}",
        ran.asked
    );
    assert_eq!(ran.asked.get("plan"), None, "{:?}", ran.asked);
    // Typed, for whoever compares answers: the chat model's failure, with what to do.
    let failure = ran.outcome.chat_failed().expect("the chat model's failure");
    assert_eq!(failure.problem, "models/host-refused");
    assert!(!failure.next_step.is_empty());
}

/// S445, in a map: while the decision model does not answer what the focus step asks, a passage's
/// tries are not spent. However many maps run during the outage, each asks again, and once it
/// answers the passages are looked at and their links written.
#[tokio::test(flavor = "current_thread")]
async fn an_outage_spends_none_of_the_tries_focus_has_for_a_passage() {
    use super::identity::{Did, Mapped};
    for how in [Outage::Closed, Outage::Failing] {
        let m = Mapped::unmapped("app-s445-focus", super::focus::S1).await;
        stop_answering(&m.s1, "pair_", how);
        for map in 0..=cc_extract::focus::TRIES_MOST {
            m.map().await;
            assert!(
                m.links() < 2,
                "{how:?}, map {map}: a link only focus writes is missing"
            );
        }
        answering_again(&m.app, &m.entry, &m.s1).await;
        let did = m.map().await;
        assert_eq!(did["focus"], Did::AskedHost, "{how:?}: {did:?}");
        assert_eq!(m.links(), 2, "{how:?}");
    }
}

/// S445: the note a look-up carries when System One could not order its passages holds the failure's
/// words, which may be a host's own. Its braces are doubled, as a tool's output writes them, so
/// what a host said is never read as a handle to something the run was shown.
#[test]
fn a_hosts_words_beside_a_look_up_are_never_read_as_a_handle() {
    let note = "Search's own order: System One could not be asked (the host said {0} and }}).";
    let said = crate::work::beside_a_look_up(note);
    assert!(said.starts_with("\n("), "{said}");
    let (mut book, mut ledger) = (cc_core::HandleBook::default(), cc_core::Ledger::default());
    let shown = cc_core::render_output(
        &mut book,
        &mut ledger,
        &cc_core::ToolOutput {
            text: format!("1 passage matches.{said}"),
            shown: Vec::new(),
            meter: cc_core::Meter::default(),
        },
    );
    assert_eq!(shown, format!("1 passage matches.\n({note})"));
    assert!(ledger.handles().is_empty());
}
