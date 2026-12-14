//! Story S102: promotion in closed form (the Backlog's E15). The closed grammar, the lint against a
//! project's ids and labels, the rule, and the person's record with its revert, each with no model.

use super::*;
use cc_core::Edit;
use cc_graph::{Graph, NewNode};
use cc_store::testing::{TempDir, temp_project};

const TOOLS: [&str; 3] = ["resolve", "neighbourhood", "timeline"];
const WALK: &str = "- resolve(name: {name})\n- neighbourhood(node: {found}, depth: 2)\n";

fn form() -> ClosedForm {
    ClosedForm::parse("answer", WALK, &TOOLS).expect("a closed form")
}

fn h0() -> String {
    "a".repeat(64)
}

fn contribution(project: &str, run: &str) -> Contribution {
    Contribution {
        project: project.into(),
        version: 1,
        run: run.into(),
        unsupported: 0,
        lost_recall: false,
        within_ceiling: true,
    }
}

fn person(name: &str) -> (TempDir, PersonStore) {
    let t = TempDir::new(name).expect("temp");
    let dir = cc_store::DataDir::new(t.path().join("data"));
    let store = PersonStore::open(&dir, &cc_store::Key::generate(), &[7; 32]).expect("person");
    (t, store)
}

/// S102, criterion 2: only typed fields travel. A walk reads in the closed grammar, renders back to
/// the same form, and has one key whichever project it won in; anything written out is refused.
#[test]
fn a_closed_form_is_typed_fields_and_a_value_written_out_is_refused() {
    let form = form();
    assert_eq!(form.kind, "answer");
    assert_eq!(
        form.steps,
        [
            Call {
                tool: "resolve".into(),
                args: vec![Arg {
                    name: "name".into(),
                    value: Bound::Plan("name".into())
                }],
            },
            Call {
                tool: "neighbourhood".into(),
                args: vec![
                    Arg {
                        name: "node".into(),
                        value: Bound::Plan("found".into())
                    },
                    Arg {
                        name: "depth".into(),
                        value: Bound::Number(2)
                    },
                ],
            },
        ]
    );
    assert_eq!(form.render(), WALK);
    assert_eq!(form.path(), "recipes/answer.md");
    assert_eq!(
        form.words(),
        "an answer task starts from resolve, then neighbourhood"
    );
    // However it was spaced, the same walk is the same form, with the same key.
    let spaced = ClosedForm::parse(
        "answer",
        "\n  -  resolve( name : { name } )\n\n- neighbourhood(node:{found},depth:2)",
        &TOOLS,
    )
    .expect("the same walk");
    assert_eq!(spaced, form);
    assert_eq!(spaced.key(), form.key());
    assert_eq!(form.key().len(), 16);
    assert_ne!(
        ClosedForm::parse("draft", WALK, &TOOLS)
            .expect("draft")
            .key(),
        form.key(),
        "the kind is part of the form"
    );
    assert_eq!(
        ClosedForm::parse("answer", &form.render(), &TOOLS).expect("read back"),
        form
    );
    assert_eq!(form.open_words(), "name\nname\nnode\nfound\ndepth\n2");

    for (kind, text, why) in [
        (
            "answer",
            "- resolve(name: \"Helen Okafor\")",
            "name is given a value written out",
        ),
        (
            "answer",
            "- resolve(name: Helen Okafor)",
            "name is given a value written out",
        ),
        (
            "answer",
            "- neighbourhood(node: PERSON:helen okafor)",
            "node is given a value written out",
        ),
        (
            "answer",
            "- resolve(name: {Helen Okafor})",
            "is no name to bind name from",
        ),
        (
            "answer",
            "- resolve(name: -2)",
            "name is given a value written out",
        ),
        (
            "answer",
            "- shell(cmd: {cmd})",
            "shell is no tool the app carries",
        ),
        (
            "answer",
            "Start from the people named in the question.",
            "is no step",
        ),
        (
            "answer",
            "- resolve(name: {name}) then read what it shows",
            "is no step",
        ),
        ("answer", "- resolve({name})", "has no name"),
        ("answer", "", "it has no step"),
        ("gossip", WALK, "gossip is no kind of task"),
    ] {
        let refused = ClosedForm::parse(kind, text, &TOOLS).expect_err(text);
        assert!(
            refused.iter().any(|r| r.contains(why)),
            "{text:?}: {refused:?}"
        );
    }
    let long = "- resolve(name: {name})\n".repeat(STEPS_CAP + 1);
    let refused = ClosedForm::parse("answer", &long, &TOOLS).expect_err("too long");
    assert!(
        refused[0].contains("over the 12 a walk may have"),
        "{refused:?}"
    );

    // Of a win's edit only its walk recipes that read travel: prose, a skill, a tool's words stay.
    let edit = Edit::new()
        .set("approach.md", "Look Helen Okafor up first.")
        .set("recipes/answer.md", WALK)
        .set("recipes/draft.md", "Start from the people named.")
        .set("tools.md", "resolve finds a person.")
        .remove("recipes/research.md");
    assert_eq!(closed_forms(&edit, &TOOLS), [form]);
}

/// S102, criterion 2: a candidate naming a contributing project's node ids or labels is refused. The
/// lint reads the project's map: a label bound in braces, or an id's words, is found, however short.
#[test]
fn a_closed_form_naming_a_projects_id_or_label_is_refused() {
    let (_t, store) = temp_project("learning-lint").expect("project");
    let graph = Graph::new(&store).expect("graph");
    let helen = graph
        .add_node(NewNode::new("PERSON", "Helen Okafor").with_alias("the Director"))
        .expect("node");
    graph.add_node(NewNode::new("PERSON", "Ox")).expect("node");
    assert_eq!(helen.as_str(), "PERSON:helen okafor");

    assert_eq!(leaked(&form(), &store).expect("lint"), Vec::<String>::new());
    for (walk, name) in [
        // A label, written where the grammar takes a name to bind from.
        ("- resolve(name: {helen_okafor})", "Helen Okafor"),
        // Another name recorded for the thing.
        ("- resolve(name: {the_director})", "Helen Okafor"),
        // An id's words, as an argument's name.
        (
            "- neighbourhood(person_helen_okafor: {node})",
            "Helen Okafor",
        ),
        // A short label.
        ("- resolve(ox: {name})", "Ox"),
    ] {
        let carrying = ClosedForm::parse("answer", walk, &TOOLS).expect(walk);
        assert_eq!(leaked(&carrying, &store).expect("lint"), [name], "{walk}");
    }
    // A number written out is read too: a thing a project knows by a year or a reference number is
    // named by it, alone or with the argument it is given to. A number that names nothing is not.
    graph.add_node(NewNode::new("EVENT", "2019")).expect("node");
    graph
        .add_node(NewNode::new("DOCUMENT", "Report 41"))
        .expect("node");
    for (walk, name) in [
        ("- timeline(from: 2019)", "2019"),
        ("- timeline(report: 41)", "Report 41"),
    ] {
        let carrying = ClosedForm::parse("answer", walk, &TOOLS).expect(walk);
        assert_eq!(leaked(&carrying, &store).expect("lint"), [name], "{walk}");
    }
    // A project with nothing by those names is not named by them.
    let (_t2, other) = temp_project("learning-lint-other").expect("project");
    let carrying =
        ClosedForm::parse("answer", "- resolve(name: {helen_okafor})", &TOOLS).expect("a form");
    assert_eq!(
        leaked(&carrying, &other).expect("lint"),
        Vec::<String>::new()
    );
}

/// S102, criterion 2: promoted after at least three blind wins across at least two projects, each
/// with no unsupported claim, no lost recall and under the ceiling; a run counts once.
#[test]
fn a_form_is_promoted_after_three_clean_wins_across_two_projects() {
    let rule = Rule::default();
    assert_eq!((rule.wins, rule.projects), (3, 2));
    let wins = vec![
        contribution("p1", "ask-1"),
        contribution("p1", "ask-2"),
        contribution("p2", "ask-3"),
    ];
    assert_eq!(judge_wins(&wins, &rule), Standing::Promote(wins.clone()));

    // Two wins; three in one project; and three runs of which one is counted twice.
    assert_eq!(
        judge_wins(&wins[..2], &rule),
        Standing::NotYet {
            wins: 2,
            projects: 1
        }
    );
    let one_project = vec![
        contribution("p1", "ask-1"),
        contribution("p1", "ask-2"),
        contribution("p1", "ask-3"),
    ];
    assert_eq!(
        judge_wins(&one_project, &rule),
        Standing::NotYet {
            wins: 3,
            projects: 1
        }
    );
    let twice = vec![
        contribution("p1", "ask-1"),
        contribution("p1", "ask-1"),
        contribution("p2", "ask-3"),
    ];
    assert_eq!(
        judge_wins(&twice, &rule),
        Standing::NotYet {
            wins: 2,
            projects: 2
        }
    );

    // A win with an unsupported claim, one that lost recall and one over the ceiling count for
    // nothing: each leaves two wins, and the last leaves one project.
    for dirty in [
        Contribution {
            unsupported: 1,
            ..contribution("p2", "ask-3")
        },
        Contribution {
            lost_recall: true,
            ..contribution("p2", "ask-3")
        },
        Contribution {
            within_ceiling: false,
            ..contribution("p2", "ask-3")
        },
    ] {
        assert!(!dirty.clean());
        let wins = vec![
            contribution("p1", "ask-1"),
            contribution("p1", "ask-2"),
            dirty,
        ];
        assert_eq!(
            judge_wins(&wins, &rule),
            Standing::NotYet {
                wins: 2,
                projects: 1
            }
        );
    }
    // The rule is the caller's to set.
    assert!(matches!(
        judge_wins(
            &wins[..1],
            &Rule {
                wins: 1,
                projects: 1
            }
        ),
        Standing::Promote(_)
    ));
}

/// S102, criteria 2 and 3: a promotion is kept in the person's file with the wins it rests on and is
/// the learned layer a run on its module base assembles; reverted on harm, it is out of the layer with
/// why and the run, and is never promoted again.
#[test]
fn a_promotion_is_the_learned_layer_until_it_is_reverted_with_why_and_the_run() {
    let (_t, person) = person("learning-promotions");
    let promotions = Promotions::new(&person).expect("promotions");
    assert_eq!(promotions.all().expect("all"), []);
    assert_eq!(promotions.layer(&h0()).expect("layer"), Layer::default());

    let wins = vec![
        contribution("p1", "ask-1"),
        contribution("p1", "ask-2"),
        contribution("p2", "ask-3"),
    ];
    let promoted = promotions.promote(&form(), &h0(), &wins).expect("promoted");
    assert_eq!(promoted.state, PromotionState::Promoted);
    assert_eq!(promoted.form, form());
    assert_eq!(
        promoted.wins, wins,
        "which projects contributed is kept in the record"
    );
    assert_eq!((promoted.why.clone(), promoted.harm.clone()), (None, None));
    let layer = promotions.layer(&h0()).expect("layer");
    assert_eq!(layer.base, Some(h0()));
    assert_eq!(layer.tree.get("recipes/answer.md"), Some(WALK));
    assert_eq!(layer.tree.files().len(), 1);
    // The layer holds the rendered form and nothing of a project: no id of one is in it.
    assert!(!serde_json::to_string(&layer).expect("json").contains("p1"));

    // A run on another module base assembles nothing of it: it was never measured there.
    let other = "b".repeat(64);
    assert_eq!(promotions.layer(&other).expect("layer"), Layer::default());

    // A later win for the same kind of task takes its place.
    let walk = ClosedForm::parse("answer", "- timeline(from: {start})", &TOOLS).expect("form");
    let newer = promotions.promote(&walk, &h0(), &wins).expect("promoted");
    assert_eq!(
        promotions
            .all()
            .expect("all")
            .iter()
            .map(|p| (p.id, p.state))
            .collect::<Vec<_>>(),
        [
            (newer.id, PromotionState::Promoted),
            (promoted.id, PromotionState::Replaced)
        ]
    );
    assert_eq!(
        promotions
            .layer(&h0())
            .expect("layer")
            .tree
            .get("recipes/answer.md"),
        Some("- timeline(from: {start})\n")
    );

    // Harm: reverted with why and the run, out of the layer, and never promoted again.
    let harm = Harm {
        project: "p3".into(),
        run: "ask-9".into(),
    };
    let why = "A later answer had a claim its sources do not support.";
    let reverted = promotions.revert(newer.id, why, &harm).expect("reverted");
    assert_eq!(reverted.state, PromotionState::Reverted);
    assert_eq!(reverted.why.as_deref(), Some(why));
    assert_eq!(reverted.harm, Some(harm.clone()));
    assert!(reverted.ended_at.is_some());
    assert_eq!(promotions.layer(&h0()).expect("layer"), Layer::default());
    assert_eq!(promotions.promoted().expect("promoted"), []);
    assert!(promotions.was_reverted(&walk, &h0()).expect("read"));
    assert!(!promotions.was_reverted(&form(), &h0()).expect("read"));
    assert!(!promotions.was_reverted(&walk, &other).expect("read"));
    // Reverting is done once: a second is refused, and the record stands as it was.
    assert!(matches!(
        promotions.revert(newer.id, "again", &harm),
        Err(LearningError::NotPromoted(_))
    ));
    assert_eq!(promotions.all().expect("all")[0], reverted);

    // Withdrawn: out of the layer with why, and no run named.
    let again = promotions.promote(&form(), &h0(), &wins).expect("promoted");
    let rested = promotions
        .rest_on(again.id, &wins[1..])
        .expect("rests on fewer");
    assert_eq!(rested.wins, wins[1..]);
    let withdrawn = promotions
        .withdraw(again.id, "A project it was measured in is now Private.")
        .expect("withdrawn");
    assert_eq!(
        (withdrawn.state, withdrawn.harm),
        (PromotionState::Withdrawn, None)
    );
    assert!(!promotions.was_reverted(&form(), &h0()).expect("read"));
}
