//! S181, S182, S183: every run has one of the eight kinds, the kind sets its delivery and whether it is
//! checked, and an unchecked kind is delivered as written, saying it is not source-checked.

use super::drive;
use crate::*;

/// The run's model effects and the step records it kept.
fn models_and_records(log: &RunLog) -> (usize, Vec<StepRecord>) {
    let effects: Vec<&Effect> = log.turns.iter().flat_map(|t| t.effects.iter()).collect();
    let models = effects
        .iter()
        .filter(|e| matches!(e, Effect::Model { .. }))
        .count();
    let records = effects
        .iter()
        .filter_map(|e| match e {
            Effect::Record(r) => Some(r.clone()),
            _ => None,
        })
        .collect();
    (models, records)
}

fn noted(log: &RunLog) -> Vec<String> {
    log.turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Emit(Frame::Noted { words }) => Some(words.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn every_kind_fixes_its_delivery_and_whether_it_is_checked() {
    let walked: Vec<(&str, &str, bool, &str)> = TaskKind::ALL
        .iter()
        .map(|k| (kind_key(*k), delivery_step(*k), k.checked(), k.words()))
        .collect();
    assert_eq!(
        walked,
        [
            ("answer", "final_answer", true, "Answer"),
            ("research", "final_answer", true, "Research"),
            ("fill", "final_document", true, "Fill a response"),
            ("draft", "final_document", false, "Draft"),
            ("edit", "final_document", false, "Edit"),
            ("transform", "final_document", false, "Transform"),
            ("organise", "final_result", false, "Organise files"),
            ("chat", "final_result", false, "Chat"),
        ]
    );
    // Each kind reads back from its key; an older run's `general` reads as an answer, and a change is
    // never a kind routing or the plan may give.
    for k in TaskKind::ALL {
        assert_eq!(kind_from_key(kind_key(k)), Some(k));
    }
    assert_eq!(kind_from_key("general"), Some(TaskKind::Answer));
    assert_eq!(kind_from_key("change"), None);
    assert_eq!(NOT_SOURCE_CHECKED, "Not source-checked");
}

/// Which kinds are checked is the pinned core's: the label and the rule are in the shipped text, and
/// an assembled harness with anything changed under `core/` is refused whole, so nothing a person, a
/// lesson, a skill or a module writes can loosen it.
#[test]
fn which_kinds_are_checked_is_held_in_the_pinned_core() {
    let pinned = Tree::pinned();
    assert!(
        pinned
            .get("core/write.md")
            .is_some_and(|t| t.replace('\n', " ").contains("not source-checked"))
    );
    assert!(
        pinned
            .get("core/result.md")
            .is_some_and(|t| t.replace('\n', " ").contains("not source-checked"))
    );
    // A core whose unchecked prompt says its work is checked, as a lesson or a module might try.
    let mut files: std::collections::BTreeMap<String, String> = pinned
        .files()
        .iter()
        .map(|(p, t)| (p.clone(), t.clone()))
        .collect();
    files.insert(
        "core/write.md".into(),
        "Your work is source-checked.".into(),
    );
    let tree: Tree = files.into_iter().collect();
    let mut i = RunInput::new(TaskKind::Edit, "Shorten this.");
    i.harness = Assembled {
        hash: tree.hash(),
        tree,
        suspended: Vec::new(),
    };
    let log = drive(i, &[]);
    assert!(
        matches!(&log.outcome, Some(Outcome::Failed { failure }) if failure.problem == "core/harness-refused"),
        "{:?}",
        log.outcome
    );
}

#[test]
fn an_edit_is_delivered_as_written_with_no_verifier_and_says_it_is_not_source_checked() {
    let edited = r#"{"step":"final_document","title":"Shorter","sections":[{"heading":"","paragraphs":["The opening moved to May."]}],"missing":[],"caveats":[]}"#;
    let log = drive(
        RunInput::new(TaskKind::Edit, "Shorten this paragraph."),
        &[edited],
    );
    let Some(Outcome::Delivered {
        delivery,
        verification,
        dropped,
        ..
    }) = &log.outcome
    else {
        panic!("a delivery, not {:?}", log.outcome);
    };
    assert_eq!(
        delivery,
        &Delivery::Document {
            title: "Shorter".into(),
            sections: vec![DraftSection {
                heading: String::new(),
                claims: vec![Claim {
                    text: "The opening moved to May.".into(),
                    cites: vec![],
                }],
            }],
            caveats: vec![],
            changes: vec![],
        }
    );
    assert!(!verification.checked && !verification.verified);
    assert!(dropped.is_empty());
    let (models, records) = models_and_records(&log);
    assert_eq!(models, 1, "one model call: no repair round");
    // Its writing is the drafter's (S189).
    assert!(
        log.turns
            .iter()
            .flat_map(|t| t.effects.iter())
            .any(|e| matches!(e, Effect::Model { role, .. } if *role == Role::Drafter))
    );
    assert!(
        records.iter().all(|r| r.operation != Operation::Verify),
        "no Verify step"
    );
    assert!(
        noted(&log)
            .iter()
            .any(|w| w.starts_with("Not source-checked: an edit is delivered as written")),
        "{:?}",
        noted(&log)
    );
    assert_eq!(replay(&log), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn a_draft_lists_what_it_marked_as_missing() {
    let drafted = r#"{"step":"final_document","title":"Delivery risks","sections":[{"heading":"Delivery risks","paragraphs":["The cases arrive in [missing: the cases' delivery date]."]}],"missing":["the cases' delivery date."],"caveats":["Written from the plan alone."]}"#;
    let log = drive(
        RunInput::new(TaskKind::Draft, "Add a section on delivery risks."),
        &[drafted],
    );
    let Some(Outcome::Delivered { delivery, .. }) = &log.outcome else {
        panic!("a delivery, not {:?}", log.outcome);
    };
    assert_eq!(
        delivery.caveats(),
        [
            "Written from the plan alone.",
            "Missing: the cases' delivery date"
        ]
    );
    assert!(
        delivery.claims()[0]
            .text
            .contains("[missing: the cases' delivery date]")
    );
}

#[test]
fn a_chat_replies_in_final_result_with_no_claims_and_changes_no_file() {
    let replied = r#"{"step":"final_result","done":"A risk register lists each risk with its owner, likelihood, impact and response.","files":[],"caveats":[]}"#;
    let log = drive(
        RunInput::new(TaskKind::Chat, "How would I lay out a risk register?"),
        &[replied],
    );
    let Some(Outcome::Delivered {
        delivery,
        verification,
        ..
    }) = &log.outcome
    else {
        panic!("a delivery, not {:?}", log.outcome);
    };
    assert!(matches!(delivery, Delivery::Result { files, .. } if files.is_empty()));
    assert!(delivery.claims().is_empty());
    assert!(!verification.checked);
    let (_, records) = models_and_records(&log);
    assert!(records.iter().all(|r| r.operation != Operation::Verify));
}

#[test]
fn a_source_in_unchecked_text_is_corrected_once_then_the_run_cannot_deliver() {
    let with_handle = r#"{"step":"final_result","done":"The delay came from the supplier [ev_1].","files":[],"caveats":[]}"#;
    let log = drive(
        RunInput::new(TaskKind::Chat, "Why the delay?"),
        &[with_handle, with_handle],
    );
    let prompts: Vec<String> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(prompts.len(), 2, "corrected once");
    assert!(prompts[1].contains("not source-checked, so it carries no sources"));
    assert!(
        matches!(&log.outcome, Some(Outcome::Failed { failure }) if failure.problem == "core/delivery-unreadable"),
        "{:?}",
        log.outcome
    );
}

/// A delivery through another kind's step is refused in one line and corrected once.
#[test]
fn another_kinds_delivery_is_refused_and_corrected_once() {
    let answer = r#"{"step":"final_answer","claims":[],"caveats":[]}"#;
    let replied = r#"{"step":"final_result","done":"Here is how.","files":[],"caveats":[]}"#;
    let log = drive(
        RunInput::new(TaskKind::Chat, "How would I lay out a risk register?"),
        &[answer, replied],
    );
    let prompts: Vec<String> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt.clone()),
            _ => None,
        })
        .collect();
    assert!(prompts[1].contains("step must be final_result, not final_answer"));
    assert!(matches!(
        &log.outcome,
        Some(Outcome::Delivered {
            delivery: Delivery::Result { .. },
            ..
        })
    ));
}

/// S194: the plan and every step are told which file is open, its outline, the selection and the
/// section, as their own block before the task.
#[test]
fn every_prompt_is_told_the_open_file_and_the_selection() {
    let mut i = RunInput::new(TaskKind::Edit, "Shorten this.");
    i.open = Some(
        "File: Opening delay report.docx\nOutline: Summary; Causes\nSelection: The storm let water into the Lamp Room gallery and soaked the lighting circuit.".into(),
    );
    let edited = r#"{"step":"final_document","title":"","sections":[{"heading":"","paragraphs":["The storm soaked the lighting circuit."]}],"missing":[],"caveats":[]}"#;
    let log = drive(i, &[edited]);
    let prompt = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .find_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt.clone()),
            _ => None,
        })
        .expect("a model step");
    let open = prompt
        .find("The file open in front of the person, their work in progress (never a source to cite):\nFile: Opening delay report.docx")
        .expect("the open file");
    let task = prompt.find("Task: Shorten this.").expect("the task");
    assert!(open < task, "the open file comes before the task");
    assert!(prompt.contains("Selection: The storm let water into the Lamp Room gallery"));
}

/// S223: an Edit may review the open document: each change its words as they stand, the new words and
/// why, with no sources; a change that names no words to replace is corrected.
#[test]
fn an_edit_may_review_the_document_as_changes_with_their_why() {
    let reviewed = r#"{"step":"final_document","title":"","sections":[],"missing":[],"caveats":[],"changes":[{"find":"in order to","replace":"to","why":"Shorter."}]}"#;
    let log = drive(
        RunInput::new(TaskKind::Edit, "Review this document."),
        &[reviewed],
    );
    let Some(Outcome::Delivered {
        delivery,
        verification,
        ..
    }) = &log.outcome
    else {
        panic!("a delivery, not {:?}", log.outcome);
    };
    assert!(!verification.checked);
    assert!(matches!(
        delivery,
        Delivery::Document { changes, .. } if changes == &vec![Suggested { find: "in order to".into(), replace: "to".into(), why: "Shorter.".into() }]
    ));
    let schema = turn_schema(TaskKind::Edit, &[], false);
    assert_eq!(
        schema["properties"]["changes"]["items"]["required"],
        serde_json::json!(["find", "replace", "why"])
    );

    let empty = r#"{"step":"final_document","title":"","sections":[],"missing":[],"caveats":[],"changes":[{"find":" ","replace":"to","why":"Shorter."}]}"#;
    let log = drive(
        RunInput::new(TaskKind::Edit, "Review this document."),
        &[empty, empty],
    );
    assert!(
        matches!(&log.outcome, Some(Outcome::Failed { .. })),
        "{:?}",
        log.outcome
    );
}

/// S239 (ADR 0110): a plan that names no tool looks nothing up. An edit on the open file is then written
/// in one further step from the task and the open file alone: no tool round, none of the material.
#[test]
fn an_edit_whose_plan_names_no_tool_is_written_from_the_open_file_alone() {
    let mut i = super::input(TaskKind::Edit);
    i.task.text = "Rewrite this more plainly.".into();
    i.open = Some("File: Report.docx\nSelected, what \"this\" means: The supplier's failure to deliver occasioned the delay.".into());
    i.tools = vec![ToolOffer {
        name: "search_project".into(),
        description: "Searches the project.".into(),
        schema: serde_json::json!({"type": "object", "properties": {}, "additionalProperties": false}),
        class: ToolClass::A,
    }];
    i.limits.plan = true;
    let plan = r#"{"approach":"Rewrite the selected sentence.","look_for":[],"tools":[],"parts":[{"part":"rewrite","look_for":[]}]}"#;
    let edited = r#"{"step":"final_document","title":"","sections":[{"heading":"","paragraphs":["The supplier delivered late, which caused the delay."]}],"missing":[],"caveats":[]}"#;
    let log = drive(i.clone(), &[plan, edited]);
    assert!(
        matches!(log.outcome, Some(Outcome::Delivered { .. })),
        "{:?}",
        log.outcome
    );
    let prompts: Vec<String> = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(prompts.len(), 2, "the plan, then the writing");
    let writing = &prompts[1];
    assert!(writing.contains("The file open in front of the person"));
    assert!(
        !writing.contains("Material, each with its handle"),
        "{writing}"
    );
    assert!(!writing.contains("Tools you may call:"), "{writing}");
    assert!(!writing.contains("The supplier missed the March delivery."));
    // Shown none of the material, it lists none as read (S250).
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("a delivery");
    };
    assert!(reading.alone && reading.in_full.is_empty(), "{reading:?}");
    assert_eq!(
        reading.words(),
        "Written from the open file alone: nothing in the project was read."
    );

    // The same plan naming a lookup still looks it up, and is shown the material (S238: the lookup runs
    // at once, and the writer is offered no tools).
    let looks = r#"{"approach":"Check the minutes, then rewrite.","look_for":[],"lookups":[{"name":"search_project","args":{},"why":"the minutes"}],"parts":[{"part":"rewrite","look_for":[]}]}"#;
    let log = drive(i, &[looks, edited]);
    assert!(
        log.turns
            .iter()
            .flat_map(|t| t.effects.iter())
            .any(|e| matches!(e, Effect::Tool { name, .. } if name == "search_project"))
    );
    let second = log
        .turns
        .iter()
        .flat_map(|t| t.effects.iter())
        .filter_map(|e| match e {
            Effect::Model { prompt, .. } => Some(prompt.clone()),
            _ => None,
        })
        .nth(1)
        .expect("a step after the plan");
    assert!(second.contains("Material, each with its handle"));
    assert!(!second.contains("Tools you may call:"), "{second}");
}

/// S245: a run of an unchecked kind ends in its own words, claiming no check that did not run; a
/// checked kind keeps its words; an unchecked run out of budget says so with no word of a repair.
#[test]
fn an_unchecked_run_ends_in_its_own_words_and_a_checked_one_keeps_its_own() {
    let written = r#"{"step":"final_document","title":"Shorter","sections":[{"heading":"","paragraphs":["The opening moved to May."]}],"missing":[],"caveats":[]}"#;
    let talked = r#"{"step":"final_result","done":"A risk register lists each risk with its owner.","files":[],"caveats":[]}"#;
    let filed = r#"{"step":"final_result","done":"Moved the minutes into Minutes.","files":["Minutes/minutes.docx"],"caveats":[]}"#;
    let ended = |kind: TaskKind, reply: &str| {
        drive(RunInput::new(kind, "Do the work."), &[reply])
            .outcome
            .expect("an outcome")
            .words()
    };
    for kind in [TaskKind::Draft, TaskKind::Edit, TaskKind::Transform] {
        assert_eq!(
            ended(kind, written),
            "Done. Not source-checked.",
            "{kind:?}"
        );
    }
    assert_eq!(
        ended(TaskKind::Organise, filed),
        "Done. Not source-checked."
    );
    assert_eq!(ended(TaskKind::Chat, talked), "Done.");

    // A checked kind's words stand, and say what was checked.
    let answered = r#"{"step":"final_answer","claims":[],"caveats":["Nothing read says."]}"#;
    let words = ended(TaskKind::Answer, answered);
    assert!(words.starts_with("Done, with no answer"), "{words}");
    let checked = Outcome::Delivered {
        delivery: Delivery::Answer {
            claims: vec![Claim {
                text: "The opening moved.".into(),
                cites: Vec::new(),
            }],
            caveats: Vec::new(),
        },
        verification: Verification {
            verified: true,
            checked: true,
            claims: Vec::new(),
            judged: None,
            warnings: Vec::new(),
        },
        dropped: Vec::new(),
        cut_short: None,
        reading: Reading::default(),
    };
    assert_eq!(
        checked.words(),
        "Done. Every claim cites a passage the run was shown."
    );

    // Out of budget before it wrote: stopped, with no word of an answer to repair.
    let mut i = RunInput::new(TaskKind::Edit, "Shorten this paragraph.");
    i.budget.calls = 0;
    let words = drive(i, &[written]).outcome.expect("an outcome").words();
    assert!(
        words.starts_with("Stopped: the run used all its model calls"),
        "{words}"
    );
    assert!(!words.contains("repair"), "{words}");
}

/// S357: an edit whose plan reads the file its task names, and looks up nothing else, works from that
/// file. The project's material is not read in parts first, the writer is shown none of it, and the run
/// says what it worked from. A file the task does not name, a plan that looks up more, or a kind whose
/// work is not changing files reads the material as before.
#[test]
fn an_edit_whose_plan_reads_only_the_file_its_task_names_reads_none_of_the_material() {
    let offer = |name: &str| ToolOffer {
        name: name.into(),
        description: format!("The tool {name}."),
        schema: serde_json::json!({"type": "object", "properties": {
            "path": {"type": "string"}, "whole": {"type": "boolean"}, "query": {"type": "string"}},
            "additionalProperties": false}),
        class: ToolClass::A,
    };
    let mut i = super::input(TaskKind::Edit);
    i.task.text = "Add a row at the top of the table in wiki/Decisions-Log.md.".into();
    i.tools = vec![offer("read_file"), offer("search_project")];
    i.limits.plan = true;
    // More material than one reading holds: it is read in parts.
    i.limits.read_chars = 60;
    let plan = r#"{"approach":"Read the file, then add the row.","look_for":[],"lookups":[{"name":"read_file","args":{"path":"wiki/Decisions-Log.md","whole":true},"why":"the table as it stands"}],"parts":[{"part":"add the row","look_for":[]}]}"#;
    let notes = r#"{"notes":[],"gaps":[]}"#;
    let edited = r#"{"step":"final_document","title":"","sections":[{"heading":"","paragraphs":["The row is added."]}],"missing":[],"caveats":[]}"#;
    let read = |name: &str, _: &serde_json::Value| ToolOutput {
        text: format!("what {name} read: | Ref | Date |"),
        shown: vec![],
        meter: Meter::default(),
    };
    let models = |log: &RunLog| -> Vec<(Role, String)> {
        log.turns
            .iter()
            .flat_map(|t| t.effects.iter())
            .filter_map(|e| match e {
                Effect::Model { role, prompt, .. } => Some((*role, prompt.clone())),
                _ => None,
            })
            .collect()
    };
    let part_readers = |log: &RunLog| {
        models(log)
            .iter()
            .filter(|(role, _)| *role == Role::PartReader)
            .count()
    };

    let log = super::drive_with(i.clone(), &[plan, edited], read);
    let Some(Outcome::Delivered { reading, .. }) = &log.outcome else {
        panic!("{:?}", log.outcome);
    };
    let asked = models(&log);
    assert_eq!(asked.len(), 2, "the plan, then the writing: {asked:?}");
    assert_eq!(part_readers(&log), 0);
    let writing = &asked[1].1;
    assert!(writing.contains("what read_file read"), "{writing}");
    assert!(
        !writing.contains("Material, each with its handle")
            && !writing.contains("The material was read in")
            && !writing.contains("The supplier missed the March delivery."),
        "{writing}"
    );
    assert_eq!(reading.named, ["wiki/Decisions-Log.md"]);
    assert!(reading.in_full.is_empty() && reading.parts == 0 && !reading.alone);
    assert_eq!(
        reading.words(),
        "Worked from the file you named, wiki/Decisions-Log.md: nothing else in the project was read."
    );
    // Named by its name alone, in other case, it is still the file the task names.
    let mut by_name = i.clone();
    by_name.task.text = "Add a row at the top of the table in decisions-log.md.".into();
    assert_eq!(
        part_readers(&super::drive_with(by_name, &[plan, edited], read)),
        0
    );

    // A file the task does not name: the material is read in parts, as for any task.
    let mut unnamed = i.clone();
    unnamed.task.text = "Add a row at the top of the decisions table.".into();
    let log = super::drive_with(unnamed, &[plan, notes, notes, notes, edited], read);
    assert!(part_readers(&log) > 0, "{:?}", models(&log));
    // A plan that looks up more than the named file.
    let more = r#"{"approach":"Read the file and the minutes.","look_for":[],"lookups":[{"name":"read_file","args":{"path":"wiki/Decisions-Log.md","whole":true},"why":"the table"},{"name":"search_project","args":{"query":"minutes"},"why":"what was decided"}],"parts":[{"part":"add the row","look_for":[]}]}"#;
    let log = super::drive_with(i.clone(), &[more, notes, notes, notes, edited], read);
    assert!(part_readers(&log) > 0, "{:?}", models(&log));
    // A kind whose work is not changing files.
    let mut draft = i.clone();
    draft.task.kind = TaskKind::Draft;
    let log = super::drive_with(draft, &[plan, notes, notes, notes, edited], read);
    assert!(part_readers(&log) > 0, "{:?}", models(&log));
}
