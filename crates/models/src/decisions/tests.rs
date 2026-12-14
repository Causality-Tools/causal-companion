use super::*;
use crate::Question;
use serde_json::json;

const STATE: &str = "The parcel arrived two days late. Maria Keller signed for it on 4 March.";

fn noul(name: &str) -> BTreeMap<String, Question> {
    BTreeMap::from([(
        name.to_string(),
        Question::Noul {
            instructions: "Was something late?".into(),
        },
    )])
}

fn topic() -> BTreeMap<String, Question> {
    BTreeMap::from([(
        "topic".to_string(),
        Question::Choice {
            instructions: "What is this about?".into(),
            criteria: BTreeMap::from([
                ("delivery".into(), "Parcels, post and couriers".into()),
                ("weather".into(), "Weather".into()),
                (
                    "unknown".into(),
                    "None of these, or it cannot be told".into(),
                ),
            ]),
        },
    )])
}

fn who() -> BTreeMap<String, Question> {
    BTreeMap::from([(
        "who".to_string(),
        Question::Locate {
            instructions: "The person who signed for the parcel".into(),
        },
    )])
}

/// What a reply is refused for, through the same checks a host's reply meets.
async fn refused(questions: BTreeMap<String, Question>, reply: Value) -> String {
    let mock = MockDecisions::replying(move |_, _| Ok(reply.clone()));
    let err = mock.decide(STATE, &questions).await.unwrap_err();
    assert!(
        matches!(err, ModelsError::BadAnswer { .. }),
        "a reply that fails a check is an error: {err:?}"
    );
    err.to_string()
}

/// S359: an id that was not asked for refuses the whole reply.
#[tokio::test]
async fn an_id_not_asked_for_is_refused() {
    let said = refused(
        noul("late"),
        json!({"answers": {"late": {"type": "noul", "noul": 0.9},
                           "extra": {"type": "noul", "noul": 0.1}}}),
    )
    .await;
    assert!(
        said.contains("an answer to `extra`, which was not asked"),
        "{said}"
    );
}

/// S359: an option that was not offered, as a probability or as the choice.
#[tokio::test]
async fn an_option_not_offered_is_refused() {
    let said = refused(
        topic(),
        json!({"answers": {"topic": {"type": "choice",
            "probabilities": {"delivery": 0.5, "finance": 0.5}}}}),
    )
    .await;
    assert!(said.contains("`finance` was not offered"), "{said}");
    let said = refused(
        topic(),
        json!({"answers": {"topic": {"type": "choice", "choice": "finance",
            "probabilities": {"delivery": 0.6, "weather": 0.4}}}}),
    )
    .await;
    assert!(
        said.contains("its choice `finance` was not offered"),
        "{said}"
    );
}

/// S359: a probability that is not a finite number (JSON has none for NaN: it arrives as null or text).
#[tokio::test]
async fn a_probability_that_is_not_finite_is_refused() {
    for bad in [json!(null), json!("NaN"), json!("Infinity")] {
        let said = refused(
            noul("late"),
            json!({"answers": {"late": {"type": "noul", "noul": bad}}}),
        )
        .await;
        assert!(said.contains("is not a finite number"), "{said}");
    }
    let said = refused(
        topic(),
        json!({"answers": {"topic": {"type": "choice",
            "probabilities": {"delivery": null, "weather": 1.0}}}}),
    )
    .await;
    assert!(
        said.contains("the probability of `delivery` is not a finite number"),
        "{said}"
    );
    let said = refused(
        noul("late"),
        json!({"answers": {"late": {"type": "noul", "noul": 1.4}}}),
    )
    .await;
    assert!(said.contains("outside 0 to 1"), "{said}");
}

/// S389: a choice that is not its most probable option, a score outside its levels and a
/// confidence that is not a finite number are each refused.
#[tokio::test]
async fn a_choice_not_most_probable_a_score_out_of_range_or_a_confidence_not_finite_is_refused() {
    let said = refused(
        topic(),
        json!({"answers": {"topic": {"type": "choice", "choice": "weather",
            "probabilities": {"delivery": 0.8, "weather": 0.2}}}}),
    )
    .await;
    assert!(
        said.contains("its choice `weather` is not its most probable option"),
        "{said}"
    );
    let clear = BTreeMap::from([(
        "clear".to_string(),
        Question::Score {
            instructions: "How clear is the cause?".into(),
            levels: vec!["unclear".into(), "clear".into()],
        },
    )]);
    let said = refused(
        clear,
        json!({"answers": {"clear": {"type": "score", "score": 3.0,
            "probabilities": {"0": 0.5, "1": 0.5}}}}),
    )
    .await;
    assert!(said.contains("its score is 3, outside 0 to 1"), "{said}");
    let said = refused(
        topic(),
        json!({"answers": {"topic": {"type": "choice", "choice": "delivery",
            "probabilities": {"delivery": 0.8, "weather": 0.2}, "confidence": "high"}}}),
    )
    .await;
    assert!(
        said.contains("its confidence is not a finite number"),
        "{said}"
    );
}

/// S359: probabilities that do not sum to 1.
#[tokio::test]
async fn probabilities_that_do_not_sum_are_refused() {
    let said = refused(
        topic(),
        json!({"answers": {"topic": {"type": "choice",
            "probabilities": {"delivery": 0.6, "weather": 0.2}}}}),
    )
    .await;
    assert!(said.contains("its probabilities sum to 0.8"), "{said}");
}

/// S359: a span outside the passage, and one that is not the passage's text where it says it is.
#[tokio::test]
async fn a_span_outside_the_passage_or_unequal_to_its_text_is_refused() {
    let outside = json!({"answers": {"who": {"type": "locate",
        "spans": [{"start": 60, "end": 400, "text": "Maria Keller", "score": 0.9}]}}});
    let said = refused(who(), outside).await;
    assert!(
        said.contains("outside the text or not equal to it there"),
        "{said}"
    );
    let unequal = json!({"answers": {"who": {"type": "locate",
        "spans": [{"start": 34, "end": 46, "text": "Maria Kellar", "score": 0.9}]}}});
    let said = refused(who(), unequal).await;
    assert!(
        said.contains("outside the text or not equal to it there"),
        "{said}"
    );
}

/// S388: one span Locate misplaces drops only that span; the spans that place are kept.
#[tokio::test]
async fn a_misplaced_span_drops_only_itself() {
    let mock = MockDecisions::replying(|_, _| {
        Ok(json!({"answers": {"who": {"type": "locate", "spans": [
            {"start": 60, "end": 400, "text": "Maria Keller", "score": 0.95},
            {"start": 34, "end": 46, "text": "Maria Keller", "score": 0.9}]}}}))
    });
    let a = mock.decide(STATE, &who()).await.unwrap();
    let Answer::Locate { spans } = &a["who"] else {
        panic!("spans");
    };
    assert_eq!(spans.len(), 1);
    assert_eq!((spans[0].start, spans[0].end), (34, 46));
}

/// S359: a missing answer is an error, never a "no".
#[tokio::test]
async fn a_missing_answer_is_an_error_never_a_no() {
    let said = refused(noul("late"), json!({"answers": {}})).await;
    assert!(said.contains("no usable answer to `late`"), "{said}");
    let said = refused(noul("late"), json!({"answers": {"late": {"type": "noul"}}})).await;
    assert!(said.contains("no usable answer to `late`"), "{said}");
    let said = refused(noul("late"), json!({})).await;
    assert!(said.contains("it holds no answers"), "{said}");
    // An answer of another type than was asked is no answer to the question.
    let said = refused(
        noul("late"),
        json!({"answers": {"late": {"type": "choice", "probabilities": {"yes": 1.0}}}}),
    )
    .await;
    assert!(
        said.contains("it is a `choice`, and a `noul` was asked"),
        "{said}"
    );
}

/// S359: a span the reply gives is placed in the project's characters, and is the text there.
#[tokio::test]
async fn a_span_is_placed_in_characters_and_is_the_text_there() {
    let mock = MockDecisions::replying(|_, _| {
        Ok(json!({"answers": {"who": {"type": "locate",
            "spans": [{"start": 34, "end": 46, "text": "Maria Keller", "score": 0.93}]}}}))
    });
    let a = mock.decide(STATE, &who()).await.unwrap();
    let Answer::Locate { spans } = &a["who"] else {
        panic!("spans");
    };
    assert_eq!((spans[0].start, spans[0].end), (34, 46));
    assert_eq!(crate::slice_chars(STATE, 34, 46), Some("Maria Keller"));
}

fn asks(
    questions: BTreeMap<String, Question>,
    line: Line,
    unknown: &[&str],
) -> BTreeMap<String, Ask> {
    questions
        .into_iter()
        .map(|(name, q)| (name, Ask::new(q, line).unknown(unknown)))
        .collect()
}

/// S359: over its line a decision is resolved; under it, ambiguous with its candidates in order.
#[tokio::test]
async fn an_outcome_is_resolved_over_its_line_and_ambiguous_under_it() {
    let line = Line::new(0.7, 0.2);
    let sure = MockDecisions::sure(0.95);
    let out = outcomes(&sure, STATE, &asks(noul("late"), line, &[])).await;
    assert_eq!(
        out["late"].outcome,
        Outcome::Resolved(Resolved::Yes { probability: 0.95 })
    );
    let unsure = MockDecisions::sure(0.55);
    let out = outcomes(&unsure, STATE, &asks(noul("late"), line, &[])).await;
    let Outcome::Ambiguous { candidates } = &out["late"].outcome else {
        panic!("ambiguous: {:?}", out["late"].outcome);
    };
    assert_eq!(candidates[0].0, "yes");
    assert!(
        out["late"]
            .outcome
            .slower_because()
            .unwrap()
            .contains("not sure")
    );
    let no = MockDecisions::sure(0.04);
    let out = outcomes(&no, STATE, &asks(noul("late"), line, &[])).await;
    assert_eq!(
        out["late"].outcome,
        Outcome::Resolved(Resolved::No { probability: 0.04 })
    );
}

/// S359: "unknown" chosen is not enough evidence, however sure; and so are no spans.
#[tokio::test]
async fn unknown_and_no_spans_are_not_enough_evidence() {
    let mock = MockDecisions::replying(|_, questions| {
        Ok(if questions.contains_key("who") {
            json!({"answers": {"who": {"type": "locate", "spans": []}}})
        } else {
            json!({"answers": {"topic": {"type": "choice", "choice": "unknown",
                "probabilities": {"delivery": 0.02, "weather": 0.01, "unknown": 0.97}}}})
        })
    });
    let line = Line::new(0.7, 0.2);
    let mut all = asks(topic(), line, &["unknown"]);
    all.extend(asks(who(), Line::new(0.5, 0.0), &[]));
    let out = outcomes(&mock, STATE, &all).await;
    assert_eq!(out["topic"].outcome, Outcome::NotEnoughEvidence);
    assert_eq!(out["who"].outcome, Outcome::NotEnoughEvidence);
    assert_eq!(
        mock.asked().len(),
        2,
        "spans are asked in a request of their own"
    );
}

/// S359: Locate not served is "capability not supported" for the spans, and the decisions in the same
/// ask still stand.
#[tokio::test]
async fn locate_not_served_is_capability_not_supported_and_decisions_stand() {
    let mock = MockDecisions::replying(|_, questions| {
        if questions.values().any(Question::is_locate) {
            return Err(ModelsError::DecisionNotServed {
                host: "local".into(),
                model: "flash".into(),
                capability: Capability::Locate,
            });
        }
        Ok(json!({"answers": {"late": {"type": "noul", "noul": 0.99}}}))
    });
    let mut all = asks(noul("late"), Line::new(0.7, 0.2), &[]);
    all.extend(asks(who(), Line::new(0.5, 0.0), &[]));
    let out = outcomes(&mock, STATE, &all).await;
    assert_eq!(
        out["who"].outcome,
        Outcome::NotSupported {
            capability: Capability::Locate
        }
    );
    assert!(out["late"].outcome.resolved().is_some());
}

/// S359: a timeout, an input too long and a host not trusted each give their own catalogue entry, and
/// each leaves the use on its slower path with words to say why.
#[tokio::test]
async fn a_timeout_too_long_and_not_trusted_each_have_their_own_entry() {
    let line = Line::new(0.7, 0.2);
    let timed_out = MockDecisions::replying(|_, _| {
        Err(ModelsError::TimedOut {
            host: "local".into(),
            secs: 30,
        })
    });
    let out = outcomes(&timed_out, STATE, &asks(noul("late"), line, &[])).await;
    let Outcome::Unavailable { why } = &out["late"].outcome else {
        panic!("unavailable");
    };
    assert_eq!(why.problem, "models/timed-out");

    let too_long =
        MockDecisions::replying(|_, _| Ok(json!({"answers": {"late": {"too_long": true}}})));
    let out = outcomes(&too_long, STATE, &asks(noul("late"), line, &[])).await;
    let Outcome::Unavailable { why } = &out["late"].outcome else {
        panic!("unavailable");
    };
    assert_eq!(why.problem, "models/decision-too-long");
    assert!(out["late"].outcome.slower_because().is_some());

    let out = not_trusted(&asks(noul("late"), line, &[]), Sensitivity::Private);
    let Outcome::Unavailable { why } = &out["late"].outcome else {
        panic!("unavailable");
    };
    assert_eq!(why.problem, "models/decision-not-trusted");
    assert!(why.message.contains("Private"), "{}", why.message);

    // A reply that fails its checks is unavailable too: an error on the step, never a "no".
    let broken = MockDecisions::replying(|_, _| Ok(json!({"answers": {}})));
    let out = outcomes(&broken, STATE, &asks(noul("late"), line, &[])).await;
    let Outcome::Unavailable { why } = &out["late"].outcome else {
        panic!("unavailable");
    };
    assert_eq!(why.problem, "models/bad-answer");
}

/// S359: a mocked result is marked as one, and every request has an id of its own.
#[tokio::test]
async fn a_mocked_result_is_marked_and_each_request_has_its_own_id() {
    let mock = MockDecisions::sure(0.9);
    let line = Line::new(0.7, 0.2);
    let first = outcomes(&mock, STATE, &asks(noul("late"), line, &[])).await;
    let second = outcomes(&mock, STATE, &asks(noul("late"), line, &[])).await;
    let (a, b) = (&first["late"].by, &second["late"].by);
    assert!(a.mocked && b.mocked);
    assert!(
        a.words().starts_with("a mock, not the model"),
        "{}",
        a.words()
    );
    assert!(
        !a.request.is_empty() && a.request != b.request,
        "{a:?} {b:?}"
    );
}

/// S359: a replay answers a recorded request with the host's own reply (here Flash's, recorded on made-up
/// text on 13 December 2026), through the same checks, and says it is a replay. A request that was not
/// recorded fails.
#[tokio::test]
async fn a_replay_answers_a_recorded_request_and_no_other() {
    let recording: Value = serde_json::from_str(include_str!("flash-recording.json")).unwrap();
    let replay =
        ReplayDecisions::from_json(&recording, "pplx-decider-flash:4b", "ollama 0.40.22").unwrap();
    let state = recording[0]["request"]["state"].as_str().unwrap();
    let questions = questions_of(&recording[0]["request"]["questions"]).unwrap();
    let a = replay.decide(state, &questions).await.unwrap();
    assert!(matches!(a["late"], Answer::Noul { yes, .. } if yes > 0.9));
    assert!(matches!(&a["topic"], Answer::Choice { choice, .. } if choice == "delivery"));
    assert!(matches!(a["clear"], Answer::Score { score, .. } if score > 1.5));
    let by = replay.provenance();
    assert!(by.mocked);
    assert_eq!(by.runtime, "a replay of ollama 0.40.22");
    let err = replay
        .decide("Another text.", &questions)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("no reply was recorded"), "{err}");
}
