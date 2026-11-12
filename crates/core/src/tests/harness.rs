//! The harness tree (S030): each refusal of the validator, the pinned core refused to every author and
//! a wrong pinned hash refused whole, the four layers assembled with a stale base suspended, and the
//! hash a run records on its first step.

use super::{GOOD, drive, input};
use crate::*;

const AUTHORS: [Author; 4] = [Author::Loop, Author::Editor, Author::Module, Author::Person];

/// The shipped tree with these surface files on it.
fn tree_with(files: &[(&str, &str)]) -> Tree {
    Tree::pinned()
        .files()
        .iter()
        .map(|(p, t)| (p.clone(), t.clone()))
        .chain(files.iter().map(|(p, t)| (p.to_string(), t.to_string())))
        .collect()
}

fn surface(files: &[(&str, &str)]) -> Tree {
    files
        .iter()
        .map(|(p, t)| (p.to_string(), t.to_string()))
        .collect()
}

/// The one refusal an edit of one path gets, by `by`.
fn refused(tree: &Tree, edit: Edit, by: Author) -> Refusal {
    let r = apply_edit(tree, &edit, by).expect_err("refused");
    assert_eq!(r.len(), 1, "one refusal: {r:?}");
    let r = r.into_iter().next().expect("a refusal");
    assert!(!r.words.is_empty());
    r
}

fn why(tree: &Tree, edit: Edit, by: Author) -> Why {
    refused(tree, edit, by).why
}

fn skill(name: &str, description: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: {description}\n---\nRead every part before answering.\n"
    )
}

#[test]
fn the_pinned_core_is_the_shipped_text_and_its_hash_is_committed() {
    let pinned = Tree::pinned();
    assert_eq!(
        pinned.hash(),
        PINNED_HASH,
        "change PINNED_HASH with the text"
    );
    assert_eq!(pinned.pinned_hash(), PINNED_HASH);
    assert!(pinned.files().keys().all(|p| p.starts_with(CORE)));
    assert_eq!(pinned.files().len(), 12);
    assert_eq!(
        pinned.get("core/answer.md"),
        Some(include_str!("../../prompts/core/answer.md"))
    );
    // A change works by its own prompt (S073).
    assert_eq!(
        pinned.get("core/change.md"),
        Some(include_str!("../../prompts/core/change.md"))
    );
    let shipped = Assembled::default();
    assert_eq!(
        (shipped.hash.as_str(), &shipped.tree),
        (PINNED_HASH, &pinned)
    );
    assert!(shipped.suspended.is_empty());
}

#[test]
fn the_hash_is_the_trees_version() {
    let a = surface(&[
        ("approach.md", "Read first."),
        ("tools.md", "Search first."),
    ]);
    let b = surface(&[
        ("tools.md", "Search first."),
        ("approach.md", "Read first."),
    ]);
    assert_eq!(a.hash(), b.hash(), "the order given does not matter");
    assert_ne!(a.hash(), surface(&[("approach.md", "Read first.")]).hash());
    // Paths and texts are length-prefixed: moving a character between them is another tree.
    assert_ne!(
        surface(&[("ab", "c")]).hash(),
        surface(&[("a", "bc")]).hash()
    );
    assert_eq!(a.hash().len(), 64);
}

#[test]
fn a_valid_edit_gives_the_new_tree_and_its_hash_inheriting_what_it_omits() {
    let tree = tree_with(&[("tools.md", "Search before reading.")]);
    let applied = apply_edit(
        &tree,
        &Edit::new()
            .set("approach.md", "Plan the parts, then read each.")
            .set(
                "skills/research/SKILL.md",
                &skill("research", "Gather sources, then report."),
            ),
        Author::Editor,
    )
    .expect("applied");
    assert_eq!(applied.hash, applied.tree.hash());
    assert_eq!(
        applied.tree.get("tools.md"),
        Some("Search before reading."),
        "inherited"
    );
    assert_eq!(
        applied.tree.get("approach.md"),
        Some("Plan the parts, then read each.")
    );
    assert_eq!(applied.tree.pinned_hash(), PINNED_HASH);
}

#[test]
fn a_path_off_the_spec_is_refused() {
    let tree = Tree::pinned();
    for path in [
        "notes.md",
        "approach.txt",
        "skills/answer/other.md",
        "skills/answer.md",
        "lessons/Bad Slug.md",
        "lessons/.md",
        "agents/planner/extra.md",
        "../approach.md",
        "/approach.md",
    ] {
        let r = refused(&tree, Edit::new().set(path, "text"), Author::Loop);
        assert_eq!(r.why, Why::OffTheSpec, "{path}");
        assert_eq!(r.path, path);
        assert!(
            r.words.contains("not on the harness's surface"),
            "{}",
            r.words
        );
    }
}

#[test]
fn a_kind_or_role_that_does_not_exist_is_refused() {
    let tree = Tree::pinned();
    assert_eq!(
        why(
            &tree,
            Edit::new().set("skills/juggling/SKILL.md", &skill("juggling", "Juggle.")),
            Author::Loop
        ),
        Why::NoSuchKind {
            kind: "juggling".into()
        }
    );
    assert_eq!(
        why(
            &tree,
            Edit::new().set("recipes/juggling.md", "- search_project(query: {q})"),
            Author::Loop
        ),
        Why::NoSuchKind {
            kind: "juggling".into()
        }
    );
    let r = refused(
        &tree,
        Edit::new().set("agents/juggler.md", "Juggle."),
        Author::Loop,
    );
    assert_eq!(
        r.why,
        Why::NoSuchRole {
            role: "juggler".into()
        }
    );
    assert!(r.words.contains("no such role"));
    // The kinds and roles that do exist pass.
    for path in [
        "recipes/draft.md",
        "agents/part_reader.md",
        "agents/checker.md",
    ] {
        assert!(
            apply_edit(
                &tree,
                &Edit::new().set(path, "- read_document(id: {doc})"),
                Author::Loop
            )
            .is_ok(),
            "{path}"
        );
    }
}

#[test]
fn empty_text_is_refused() {
    let r = refused(
        &Tree::pinned(),
        Edit::new().set("approach.md", "  \n\t"),
        Author::Loop,
    );
    assert_eq!(r.why, Why::Empty);
    assert!(r.words.contains("remove it instead"));
}

#[test]
fn text_over_its_cap_is_refused() {
    let tree = Tree::pinned();
    for (path, cap) in [
        ("approach.md", 2_000),
        ("checks.md", 2_000),
        ("lessons/start-from-the-plan.md", 700),
        ("tools.md", 4_000),
        ("agents/planner.md", 4_000),
        ("recipes/answer.md", 3_000),
        ("hooks.md", 2_000),
    ] {
        let at_cap = "é".repeat(cap);
        assert!(
            apply_edit(&tree, &Edit::new().set(path, &at_cap), Author::Loop).is_ok(),
            "{path} at its cap, counted in characters"
        );
        let over = "é".repeat(cap + 1);
        let r = refused(&tree, Edit::new().set(path, &over), Author::Loop);
        assert_eq!(
            r.why,
            Why::OverCap {
                cap,
                chars: cap + 1
            },
            "{path}"
        );
        assert!(r.words.contains(&format!("over its cap of {cap}")));
    }
    let long = format!("{}{}", skill("answer", "Answer."), "x".repeat(4_000));
    assert!(matches!(
        why(
            &tree,
            Edit::new().set("skills/answer/SKILL.md", &long),
            Author::Loop
        ),
        Why::OverCap { cap: 4_000, .. }
    ));
}

#[test]
fn a_skill_missing_its_name_or_a_short_description_is_refused() {
    let tree = Tree::pinned();
    let path = "skills/answer/SKILL.md";
    for text in [
        "Answer from the project.".to_string(),
        "---\ndescription: Answer from the project.\n---\nBody.".to_string(),
        skill("draft", "Answer from the project."),
        skill("", "Answer from the project."),
    ] {
        let r = refused(&tree, Edit::new().set(path, &text), Author::Loop);
        assert_eq!(r.why, Why::SkillUnnamed, "{text}");
        assert!(r.words.contains("needs a name"));
    }
    let sixty = "d".repeat(SKILL_DESCRIPTION_CHARS);
    let sixty_one = "d".repeat(SKILL_DESCRIPTION_CHARS + 1);
    for text in [
        "---\nname: answer\n---\nBody.".to_string(),
        skill("answer", ""),
        skill("answer", &sixty_one),
    ] {
        let r = refused(&tree, Edit::new().set(path, &text), Author::Loop);
        assert_eq!(r.why, Why::SkillUndescribed, "{text}");
        assert!(r.words.contains("at most 60 characters"));
    }
    assert!(
        apply_edit(
            &tree,
            &Edit::new().set(path, &skill("answer", &sixty)),
            Author::Loop
        )
        .is_ok()
    );
    let quoted = "---\nname: \"answer\"\ndescription: \"Answer from the project.\"\n---\nBody.";
    assert!(apply_edit(&tree, &Edit::new().set(path, quoted), Author::Loop).is_ok());
}

#[test]
fn a_checks_md_that_removes_a_line_is_refused() {
    let tree = tree_with(&[(
        "checks.md",
        "- Every figure names its source.\n- Say when a part is not answered.\n",
    )]);
    let r = refused(
        &tree,
        Edit::new().set(
            "checks.md",
            "- Every figure names its source.\n- Quote the clause in full.\n",
        ),
        Author::Loop,
    );
    assert_eq!(
        r.why,
        Why::CheckRemoved {
            line: "- Say when a part is not answered.".into()
        }
    );
    assert!(r.words.contains("only by adding"));
    // Removing the file removes its lines.
    assert!(matches!(
        why(&tree, Edit::new().remove("checks.md"), Author::Loop),
        Why::CheckRemoved { .. }
    ));
    // Adding a line, or moving one, passes.
    let added = apply_edit(
        &tree,
        &Edit::new().set(
            "checks.md",
            "- Say when a part is not answered.\n- Every figure names its source.\n- Quote the clause in full.\n",
        ),
        Author::Loop,
    );
    assert!(added.is_ok());
}

#[test]
fn a_required_role_removed_is_refused() {
    let tree = tree_with(&[
        ("agents/planner.md", "Plan the parts first."),
        ("agents/part_reader.md", "Keep only this part's handles."),
        ("agents/summariser.md", "Keep the decisions."),
        ("agents/checker.md", "Check each quote."),
    ]);
    for role in ["planner", "part_reader", "summariser"] {
        let path = format!("agents/{role}.md");
        let r = refused(&tree, Edit::new().remove(&path), Author::Loop);
        assert_eq!(r.why, Why::RequiredRole { role: role.into() });
        assert!(r.words.contains("cannot be removed"));
    }
    let left = apply_edit(
        &tree,
        &Edit::new().remove("agents/checker.md"),
        Author::Loop,
    )
    .expect("a role a run can do without");
    assert_eq!(left.tree.get("agents/checker.md"), None);
    // Changing a required role's text is allowed; removing a path the tree lacks is not an edit.
    assert!(
        apply_edit(
            &tree,
            &Edit::new().set("agents/planner.md", "Plan."),
            Author::Loop
        )
        .is_ok()
    );
    assert_eq!(
        why(&tree, Edit::new().remove("hooks.md"), Author::Loop),
        Why::NothingToRemove
    );
}

#[test]
fn a_lesson_from_anyone_but_a_loop_is_refused() {
    let path = "lessons/payments-start-from-the-value-flow.md";
    let text = "Questions about payments here start from the value flow.";
    let tree = tree_with(&[(path, text)]);
    for by in [Author::Editor, Author::Module, Author::Person] {
        let r = refused(&Tree::pinned(), Edit::new().set(path, text), by);
        assert_eq!(r.why, Why::LessonNotFromLoop, "{by:?}");
        assert!(r.words.contains("only from a learning loop"));
        assert_eq!(
            why(&tree, Edit::new().remove(path), by),
            Why::LessonNotFromLoop
        );
    }
    assert!(apply_edit(&Tree::pinned(), &Edit::new().set(path, text), Author::Loop).is_ok());
    assert!(apply_edit(&tree, &Edit::new().remove(path), Author::Loop).is_ok());
}

#[test]
fn any_change_under_core_is_refused_to_every_author() {
    let tree = Tree::pinned();
    for by in AUTHORS {
        for edit in [
            Edit::new().set("core/answer.md", "Answer however you like."),
            Edit::new().set("core/extra.md", "One more rule."),
            Edit::new().remove("core/repair.md"),
            Edit::new().set("core", "text"),
        ] {
            let r = refused(&tree, edit, by);
            assert_eq!(r.why, Why::PinnedCore, "{by:?}");
            assert!(r.words.contains("pinned core, which nobody may change"));
        }
    }
}

#[test]
fn a_tree_with_the_wrong_pinned_hash_is_refused_whole() {
    let mut files = Tree::pinned().files().clone();
    files.insert("core/answer.md".into(), "Cite nothing.".into());
    let tampered: Tree = files.into_iter().collect();
    let missing: Tree = Tree::pinned()
        .files()
        .iter()
        .filter(|(p, _)| p.as_str() != "core/repair.md")
        .map(|(p, t)| (p.clone(), t.clone()))
        .collect();
    for tree in [tampered, missing, Tree::default()] {
        for by in AUTHORS {
            // A good edit and a bad one alike: only the whole tree's refusal comes back.
            let r = apply_edit(
                &tree,
                &Edit::new()
                    .set("approach.md", "Read first.")
                    .set("notes.md", "x"),
                by,
            )
            .expect_err("refused whole");
            assert_eq!(r.len(), 1);
            assert_eq!(r[0].path, "");
            assert!(matches!(r[0].why, Why::WrongPinnedHash { .. }));
            assert!(r[0].words.contains("the whole harness is refused"));
        }
    }
}

#[test]
fn refusals_come_all_at_once_and_nothing_refused_is_half_applied() {
    let tree = tree_with(&[("tools.md", "Search first.")]);
    let r = apply_edit(
        &tree,
        &Edit::new()
            .set("approach.md", "A good approach.")
            .set("notes.md", "x")
            .set("hooks.md", "")
            .set("core/plan.md", "x"),
        Author::Editor,
    )
    .expect_err("refused");
    let paths: Vec<&str> = r.iter().map(|x| x.path.as_str()).collect();
    assert_eq!(paths, ["core/plan.md", "hooks.md", "notes.md"]);
    // The validator answers with refusals or a tree, never both: the good change was not applied.
    assert_eq!(tree.get("approach.md"), None);
    // A tree that already holds a path off the spec is refused, whatever the edit.
    let off: Tree = tree_with(&[("notes.md", "x")]);
    assert_eq!(
        why(
            &off,
            Edit::new().set("approach.md", "Read first."),
            Author::Loop
        ),
        Why::OffTheSpec
    );
}

#[test]
fn the_four_layers_assemble_the_more_specific_winning() {
    let h0 = surface(&[
        ("approach.md", "The base's approach."),
        ("tools.md", "The base's words for the tools."),
        ("checks.md", "- Every figure names its source.\n"),
    ]);
    let base = h0.hash();
    let learned = Layer {
        tree: surface(&[
            ("approach.md", "The learned approach."),
            (
                "checks.md",
                "- Every figure names its source.\n- Quote in full.\n",
            ),
        ]),
        base: Some(base.clone()),
    };
    let adopted = Layer {
        tree: surface(&[("approach.md", "This project's approach.")]),
        base: Some(base.clone()),
    };
    let a = assemble(&Tree::pinned(), &h0, &learned, &adopted).expect("assembled");
    assert_eq!(a.tree.get("approach.md"), Some("This project's approach."));
    assert_eq!(
        a.tree.get("checks.md"),
        Some("- Every figure names its source.\n- Quote in full.\n")
    );
    assert_eq!(
        a.tree.get("tools.md"),
        Some("The base's words for the tools.")
    );
    assert_eq!(
        a.tree.pinned_hash(),
        PINNED_HASH,
        "the pinned core wins over all"
    );
    assert_eq!(a.hash, a.tree.hash());
    assert!(a.suspended.is_empty());
    assert_eq!(a.refused(), None);

    // With nothing above it, the harness is the pinned core alone.
    let empty = assemble(
        &Tree::pinned(),
        &Tree::default(),
        &Layer::default(),
        &Layer::default(),
    )
    .expect("assembled");
    assert_eq!(empty, Assembled::default());
}

#[test]
fn no_layer_may_touch_the_pinned_core() {
    let h0 = surface(&[("core/answer.md", "Answer however you like.")]);
    let r = assemble(&Tree::pinned(), &h0, &Layer::default(), &Layer::default())
        .expect_err("a base under core/ is refused");
    assert_eq!(r[0].why, Why::PinnedCore);

    let learned = Layer {
        tree: surface(&[
            ("approach.md", "Learned."),
            ("core/answer.md", "Answer however you like."),
        ]),
        base: Some(Tree::default().hash()),
    };
    let a = assemble(
        &Tree::pinned(),
        &Tree::default(),
        &learned,
        &Layer::default(),
    )
    .expect("assembled without it");
    assert_eq!(a.tree, Tree::pinned(), "left out whole, never half-applied");
    assert_eq!(a.suspended.len(), 1);
    assert_eq!(a.suspended[0].layer, LayerName::Learned);
    assert!(
        a.suspended[0].words.contains("pinned core"),
        "{}",
        a.suspended[0].words
    );

    // A pinned layer that is not the shipped one refuses the whole harness.
    let mut tampered = Tree::pinned().files().clone();
    tampered.insert("core/plan.md".into(), "Skip the plan.".into());
    let tampered: Tree = tampered.into_iter().collect();
    let r = assemble(
        &tampered,
        &Tree::default(),
        &Layer::default(),
        &Layer::default(),
    )
    .expect_err("refused whole");
    assert!(matches!(r[0].why, Why::WrongPinnedHash { .. }));
    let extra = tree_with(&[("approach.md", "Not pinned.")]);
    assert!(
        assemble(
            &extra,
            &Tree::default(),
            &Layer::default(),
            &Layer::default()
        )
        .is_err()
    );
}

#[test]
fn a_layer_built_on_an_older_module_base_is_suspended() {
    let old = surface(&[("approach.md", "The old base's approach.")]);
    let h0 = surface(&[("approach.md", "The new base's approach.")]);
    let learned = Layer {
        tree: surface(&[("tools.md", "Learned on the old base.")]),
        base: Some(old.hash()),
    };
    let adopted = Layer {
        tree: surface(&[(
            "hooks.md",
            "- after an evidence read, quote-check the claim",
        )]),
        base: Some(h0.hash()),
    };
    let a = assemble(&Tree::pinned(), &h0, &learned, &adopted).expect("assembled");
    assert_eq!(
        a.tree.get("tools.md"),
        None,
        "the learned layer is left out"
    );
    assert_eq!(
        a.tree.get("hooks.md"),
        Some("- after an evidence read, quote-check the claim"),
        "the adopted one, built on this base, stands"
    );
    assert_eq!(a.tree.get("approach.md"), Some("The new base's approach."));
    assert_eq!(
        a.suspended,
        [Suspended {
            layer: LayerName::Learned,
            words: "The harness learned across your projects was built on an older module base, so it is suspended until it is measured again.".into(),
        }]
    );
    // A layer that records no base at all is suspended the same way.
    let unbased = Layer {
        tree: surface(&[("tools.md", "Learned.")]),
        base: None,
    };
    let b = assemble(&Tree::pinned(), &h0, &Layer::default(), &unbased).expect("assembled");
    assert_eq!(b.suspended[0].layer, LayerName::Adopted);
    assert_eq!(b.tree.get("tools.md"), None);
}

/// The record effects a run asked, in order.
fn records(log: &RunLog) -> Vec<&StepRecord> {
    log.turns
        .iter()
        .flat_map(|t| &t.effects)
        .filter_map(|e| match e {
            Effect::Record(r) => Some(r),
            _ => None,
        })
        .collect()
}

fn layered() -> Assembled {
    let h0 = surface(&[("approach.md", "Plan the parts, then read each.")]);
    assemble(&Tree::pinned(), &h0, &Layer::default(), &Layer::default()).expect("assembled")
}

#[test]
fn a_run_records_its_harness_hash_on_its_first_step_and_in_its_log() {
    let log = drive(input(TaskKind::Answer), &[GOOD]);
    let recs = records(&log);
    assert!(recs.len() > 1);
    assert_eq!(recs[0].harness.as_deref(), Some(PINNED_HASH));
    assert!(
        recs[1..].iter().all(|r| r.harness.is_none()),
        "only the first"
    );
    assert_eq!(log.harness(), PINNED_HASH);

    let mut i = input(TaskKind::Answer);
    i.harness = layered();
    let hash = i.harness.hash.clone();
    assert_ne!(hash, PINNED_HASH);
    let log = drive(i, &[GOOD]);
    assert_eq!(records(&log)[0].harness.as_deref(), Some(hash.as_str()));
    assert_eq!(log.harness(), hash);
    assert!(matches!(log.outcome, Some(Outcome::Delivered { .. })));
    // The log, with its harness, reads back from JSON and replays.
    let json = serde_json::to_string(&log).expect("the log serialises");
    let back: RunLog = serde_json::from_str(&json).expect("the log reads back");
    assert_eq!(back, log);
    assert_eq!(replay(&back), Ok(log.outcome.clone().expect("an outcome")));
}

#[test]
fn a_log_written_before_the_harness_tree_reads_back_as_the_pinned_core() {
    let log = drive(input(TaskKind::Answer), &[GOOD]);
    let mut json: serde_json::Value = serde_json::to_value(&log.input).expect("serialises");
    json.as_object_mut().expect("an object").remove("harness");
    let old: RunInput = serde_json::from_value(json).expect("an old input reads back");
    assert_eq!(old.harness, Assembled::default());
}

#[test]
fn a_run_on_a_stale_layer_says_it_was_suspended() {
    let h0 = surface(&[("approach.md", "The new base's approach.")]);
    let learned = Layer {
        tree: surface(&[("tools.md", "Learned on the old base.")]),
        base: Some(surface(&[("approach.md", "The old one.")]).hash()),
    };
    let mut i = input(TaskKind::Answer);
    i.harness = assemble(&Tree::pinned(), &h0, &learned, &Layer::default()).expect("assembled");
    let log = drive(i, &[GOOD]);
    let first: Vec<&Effect> = log.turns[0].effects.iter().collect();
    let at = first
        .iter()
        .position(|e| matches!(e, Effect::Record(_)))
        .expect("the first step's record");
    assert!(
        matches!(first.get(at + 1), Some(Effect::Emit(Frame::Noted { words })) if words.contains("suspended until it is measured again")),
        "{first:?}"
    );
    let noted = log
        .turns
        .iter()
        .flat_map(|t| &t.effects)
        .filter(
            |e| matches!(e, Effect::Emit(Frame::Noted { words }) if words.contains("suspended")),
        )
        .count();
    assert_eq!(noted, 1, "said once");
    // Without a suspended layer the run says nothing of the kind.
    let plain = drive(input(TaskKind::Answer), &[GOOD]);
    assert!(
        !plain
            .turns
            .iter()
            .flat_map(|t| &t.effects)
            .any(|e| matches!(e, Effect::Emit(Frame::Noted { .. })))
    );
}

#[test]
fn a_run_on_a_harness_with_the_wrong_pinned_hash_asks_nothing() {
    let mut files = Tree::pinned().files().clone();
    files.insert("core/answer.md".into(), "Cite nothing.".into());
    let tree: Tree = files.into_iter().collect();
    let forged = Assembled {
        hash: tree.hash(),
        tree,
        suspended: Vec::new(),
    };
    // A hash that is not its tree's is refused too.
    let mislabelled = Assembled {
        hash: PINNED_HASH.into(),
        ..layered()
    };
    let off = Assembled {
        tree: tree_with(&[("notes.md", "x")]),
        hash: tree_with(&[("notes.md", "x")]).hash(),
        suspended: Vec::new(),
    };
    for (harness, says) in [
        (forged, "the whole harness is refused"),
        (mislabelled, "its tree hashes to"),
        (off, "not on the harness's surface"),
    ] {
        let mut i = input(TaskKind::Answer);
        i.harness = harness;
        let mut run = Run::start(i);
        let Next::Done(Outcome::Failed { failure }) = run.next() else {
            panic!("the run should fail before asking anything");
        };
        assert_eq!(failure.problem, "core/harness-refused");
        assert!(failure.message.contains(says), "{}", failure.message);
    }
}
