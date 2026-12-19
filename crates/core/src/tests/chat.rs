//! Chats (S028): a turn's run is seeded with its line's book and ledger, so a claim from turn 1 still
//! verifies in turn 3 after compaction; a branch is a fork of the turn list and both lines stay.

use crate::*;

fn finish(input: RunInput, replies: &[&str]) -> (Run, Outcome, Vec<Effect>) {
    let mut run = Run::start(input);
    let mut replies = replies.iter();
    let mut asked = Vec::new();
    loop {
        match run.next() {
            Next::Done(o) => return (run, o, asked),
            Next::Effects(effects) => {
                let results = effects
                    .iter()
                    .filter_map(|e| match e {
                        Effect::Model { id, .. } => Some(EffectResult::Model {
                            id: *id,
                            reply: ModelReply {
                                moved: None,
                                text: replies.next().copied().unwrap_or("{}").into(),
                                meter: Meter::default(),
                            },
                        }),
                        _ => None,
                    })
                    .collect();
                asked.extend(effects);
                run.feed(results);
            }
        }
    }
}

fn turn(text: &str, history: History, material: Vec<Material>) -> RunInput {
    let mut i = RunInput::new(TaskKind::Answer, text);
    i.route = RouteMode::Off;
    i.history = history;
    i.material = material;
    i
}

fn evidence(key: &str, text: &str) -> Material {
    Material {
        kind: HandleKind::Evidence,
        key: key.into(),
        text: text.into(),
    }
}

fn verified(o: &Outcome) -> bool {
    matches!(o, Outcome::Delivered { verification, dropped, .. } if verification.verified && dropped.is_empty())
}

#[test]
fn a_claim_from_turn_one_still_verifies_in_turn_three_after_compaction() {
    let mut chat = Chat::new();
    let first = vec![
        evidence("doc-1:0-40", "The supplier missed the March delivery."),
        Material {
            kind: HandleKind::Edge,
            key: "n-miss|CAUSED|n-delay".into(),
            text: "The missed delivery caused the delay.".into(),
        },
    ];
    let (run, o, _) = finish(
        turn("What led to the delay?", History::default(), first),
        &[
            r#"{"claims":[{"text":"The missed delivery caused the delay.","cites":["E1","ev_1"]}],"caveats":[]}"#,
        ],
    );
    assert!(verified(&o));
    let t1 = chat.record(None, &run, &o);

    let (run, o, asked) = finish(
        turn(
            "Who decided to wait?",
            chat.history(Some(t1)),
            vec![evidence("doc-2:0-30", "The board decided to wait.")],
        ),
        &[
            r#"{"claims":[{"text":"The board decided to wait after the delay.","cites":["ev_2","E1"]}],"caveats":[]}"#,
        ],
    );
    assert!(verified(&o), "turn 2 cites turn 1's edge: {o:?}");
    assert!(asked.iter().any(|e| matches!(e, Effect::Model { prompt, .. }
        if prompt.contains("Earlier in this chat:\nAsked: What led to the delay?\n- The missed delivery caused the delay. [E1, ev_1]")
            && prompt.contains("[ev_2] The board decided to wait."))));
    let t2 = chat.record(Some(t1), &run, &o);

    let mut third = turn("Summarise the cause.", chat.history(Some(t2)), vec![]);
    third.limits.history_chars = 40;
    let (run, o, asked) = finish(
        third,
        &[
            r#"{"goals":["why the delay happened"],"decisions":["the missed delivery caused it [E1]"],"open":[],"cited":["E1","ev_1","ev_2","ev_9"]}"#,
            r#"{"claims":[{"text":"The missed delivery caused the delay.","cites":["E1"]}],"caveats":[]}"#,
        ],
    );
    assert!(
        verified(&o),
        "turn 1's handle still verifies after compaction: {o:?}"
    );
    assert!(asked.iter().any(
        |e| matches!(e, Effect::Emit(Frame::StepStarted { words, .. })
        if words == "Summarising the earlier conversation")
    ));
    let answer_prompt = asked
        .iter()
        .filter_map(|e| match e {
            Effect::Model {
                role: Role::Planner,
                prompt,
                ..
            } => Some(prompt.clone()),
            _ => None,
        })
        .next_back()
        .unwrap_or_default();
    assert!(
        answer_prompt
            .contains("Earlier in this chat (summarised):\nGoals:\n- why the delay happened\n")
    );
    assert!(
        answer_prompt.contains("Cited before: E1, ev_1, ev_2\n"),
        "a handle never shown is left out"
    );
    assert!(!answer_prompt.contains("Asked: What led to the delay?"));
    assert!(
        run.ledger().contains(&Handle::parse("ev_1")),
        "the ledger is never summarised"
    );
    let t3 = chat.record(Some(t2), &run, &o);

    let after = chat.history(Some(t3));
    assert!(after.summary.is_some());
    assert_eq!(
        after.turns.len(),
        1,
        "after the summary, only the turn that wrote it"
    );
}

#[test]
fn a_branch_forks_the_line_and_both_lines_stay() {
    let mut chat = Chat::new();
    let reply = r#"{"claims":[],"caveats":[]}"#;
    let (run, o, _) = finish(turn("First?", History::default(), vec![]), &[reply]);
    let t1 = chat.record(None, &run, &o);
    let (run, o, _) = finish(turn("Second?", chat.history(Some(t1)), vec![]), &[reply]);
    let t2 = chat.record(Some(t1), &run, &o);
    let (run, o, _) = finish(
        turn("Second, put another way?", chat.history(Some(t1)), vec![]),
        &[reply],
    );
    let t2b = chat.record(Some(t1), &run, &o);
    let ids = |tip| chat.line(tip).iter().map(|t| t.id).collect::<Vec<_>>();
    assert_eq!(ids(t2), [t1, t2]);
    assert_eq!(ids(t2b), [t1, t2b]);
    assert_eq!(chat.turns.len(), 3);
    let tasks: Vec<String> = chat
        .history(Some(t2b))
        .turns
        .iter()
        .map(|t| t.task.clone())
        .collect();
    assert_eq!(tasks, ["First?", "Second, put another way?"]);
}

#[test]
fn handles_go_on_numbering_across_turns() {
    let mut chat = Chat::new();
    let (run, o, _) = finish(
        turn("One?", History::default(), vec![evidence("a", "A.")]),
        &[r#"{"claims":[],"caveats":[]}"#],
    );
    let t1 = chat.record(None, &run, &o);
    let run = Run::start(turn(
        "Two?",
        chat.history(Some(t1)),
        vec![evidence("b", "B."), evidence("a", "A.")],
    ));
    assert_eq!(
        run.book()
            .handle_for(HandleKind::Evidence, "b")
            .map(Handle::as_str),
        Some("ev_2")
    );
    assert_eq!(
        run.book()
            .handle_for(HandleKind::Evidence, "a")
            .map(Handle::as_str),
        Some("ev_1")
    );
}

fn asked_of(asked: &[Effect]) -> Vec<(Role, String)> {
    asked
        .iter()
        .filter_map(|e| match e {
            Effect::Model { role, prompt, .. } => Some((*role, prompt.clone())),
            _ => None,
        })
        .collect()
}

fn said(asked: &[Effect]) -> String {
    asked
        .iter()
        .filter_map(|e| match e {
            Effect::Emit(Frame::Noted { words }) => Some(words.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

/// S417: a question's reading that passes one room is cut to fit by code, in the order it was
/// ranked, and written from in one call: no part is read apart. What was cut was not shown, so a
/// claim citing it does not verify, and the step says how much was read. With the fitting off, the
/// same reading is read in parts, as before.
#[test]
fn a_questions_reading_past_its_room_is_cut_to_fit_and_never_read_in_parts() {
    let long = |opening: &str| format!("{opening} {}", "It was written down. ".repeat(14));
    let material = vec![
        evidence(
            "doc-1:0-40",
            &long("The supplier missed the March delivery."),
        ),
        evidence("doc-2:0-40", &long("The kiln was repaired in April.")),
        evidence("doc-3:0-40", &long("The opening moved to June.")),
    ];
    let reading = |fit: bool| {
        let mut i = turn(
            "What led to the delay?",
            History::default(),
            material.clone(),
        );
        // Room for two of the three pieces.
        i.limits.read_chars = 760;
        i.limits.fit = fit;
        i
    };
    let (_, _, asked) = finish(reading(false), &[]);
    assert!(
        asked_of(&asked)
            .iter()
            .any(|(role, _)| *role == Role::PartReader),
        "with the fitting off the reading is read in parts"
    );

    let (_, o, asked) = finish(
        reading(true),
        &[
            r#"{"claims":[{"text":"The supplier missed the March delivery.","cites":["ev_1"]}],"caveats":[]}"#,
        ],
    );
    assert!(verified(&o), "{o:?}");
    let calls = asked_of(&asked);
    assert_eq!(calls.len(), 1, "one writing call: {calls:?}");
    assert_ne!(calls[0].0, Role::PartReader);
    let prompt = &calls[0].1;
    assert!(prompt.contains("March delivery") && prompt.contains("repaired in April"));
    assert!(
        !prompt.contains("moved to June"),
        "what is past the room is not shown"
    );
    assert!(
        said(&asked).contains("the first 2 of its 3 pieces were read"),
        "{}",
        said(&asked)
    );

    // What was cut was never shown: a claim that cites it does not stand.
    let (_, o, _) = finish(
        reading(true),
        &[
            r#"{"claims":[{"text":"The opening moved to June.","cites":["ev_3"]}],"caveats":[]}"#,
            r#"{"claims":[{"text":"The opening moved to June.","cites":["ev_3"]}],"caveats":[]}"#,
        ],
    );
    assert!(!verified(&o), "{o:?}");
}

/// S417: a long chat carries its earlier turns by what they asked and the handles they cited,
/// before any summary is asked for; the latest turn stays in full. The summariser is asked only
/// once the prose that must be carried, the latest turn's, itself passes the room.
#[test]
fn a_long_chat_is_carried_by_its_handles_before_any_summary_is_asked_for() {
    let mut chat = Chat::new();
    let (run, o, _) = finish(
        turn(
            "What led to the delay?",
            History::default(),
            vec![evidence(
                "doc-1:0-40",
                "The supplier missed the March delivery.",
            )],
        ),
        &[
            r#"{"claims":[{"text":"The supplier missed the March delivery, and the works waited on it for the whole of the spring.","cites":["ev_1"]}],"caveats":[]}"#,
        ],
    );
    assert!(verified(&o));
    let t1 = chat.record(None, &run, &o);
    let (run, o, _) = finish(
        turn(
            "Who decided to wait?",
            chat.history(Some(t1)),
            vec![evidence("doc-2:0-30", "The board decided to wait.")],
        ),
        &[r#"{"claims":[{"text":"The board decided to wait.","cites":["ev_2"]}],"caveats":[]}"#],
    );
    assert!(verified(&o));
    let t2 = chat.record(Some(t1), &run, &o);
    let third = |room: u32, fit: bool| {
        let mut i = turn("And when did it reopen?", chat.history(Some(t2)), vec![]);
        i.limits.history_chars = room;
        i.limits.fit = fit;
        i
    };
    let answer = r#"{"claims":[],"caveats":["Nothing says when."]}"#;
    let summarised = |asked: &[Effect]| {
        asked_of(asked)
            .iter()
            .any(|(role, _)| *role == Role::Summariser)
    };

    // Past the room in full, within it once the first turn is carried by its handle.
    let (_, _, asked) = finish(third(150, false), &["{}", answer]);
    assert!(summarised(&asked), "with the fitting off, a summary");
    let (_, _, asked) = finish(third(150, true), &[answer]);
    assert!(!summarised(&asked), "{:?}", asked_of(&asked));
    let prompt = &asked_of(&asked)[0].1;
    assert!(
        prompt.contains(
            "Earlier in this chat:\nAsked: What led to the delay?\n- Answered from [ev_1].\nAsked: Who decided to wait?\n- The board decided to wait. [ev_2]"
        ),
        "{prompt}"
    );

    // The latest turn alone passes the room: prose that must be carried, so a summary is due.
    let (_, _, asked) = finish(third(40, true), &["{}", answer]);
    assert!(summarised(&asked));
}
