//! Story S101: the improve box (the Backlog's E15). What a pass would cost and may spend, what an editor
//! is shown and what its proposal comes to, the blind pool and the selector's choice, each with no model.

use super::*;
use crate::review::Lookup;
use cc_core::PINNED_HASH;

/// A run of three steps: a plan, a lookup that found something, and the check. Its verdict is in
/// `went`, in words no step uses.
fn trail() -> Trail {
    let step = |id: &str, words: &str, why: &str, lookup: Option<Lookup>| Step {
        id: id.into(),
        words: words.into(),
        why: why.into(),
        lookup,
    };
    Trail {
        run: "ask-1700000000".into(),
        outcome: "w57".into(),
        question: "Who decided the opening date?".into(),
        went: "delivered but not verified, 1 claim standing and 7 citing nothing the run was shown"
            .into(),
        steps: vec![
            step("w51", "Planning (step 2)", "Find who decided it.", None),
            step(
                "w52",
                "Looking into it (step 3)",
                "find her",
                Some(Lookup {
                    tool: "resolve".into(),
                    args: r#"{"name":"Helen Okafor"}"#.into(),
                    ran: true,
                    showed: 2,
                    cited: 1,
                }),
            ),
            step(
                "w53",
                "Checking every source (step 5)",
                "no reason given",
                None,
            ),
        ],
        beside: Vec::new(),
    }
}

fn trajectory() -> Trajectory {
    Trajectory::of(
        &trail(),
        &["Helen Okafor decided the opening date.".to_string()],
    )
}

fn source(id: &str, name: &str) -> Source {
    Source {
        id: id.into(),
        name: name.into(),
    }
}

fn claim(text: &str, sources: &[Source]) -> Claim {
    Claim {
        text: text.into(),
        sources: sources.to_vec(),
        supported: true,
    }
}

fn output(claims: Vec<Claim>) -> Output {
    Output {
        claims,
        caveats: Vec::new(),
        unsupported: 0,
    }
}

fn entrant(who: Who, ran: Ran) -> Entrant {
    Entrant {
        who,
        ran,
        trajectory: trajectory(),
    }
}

fn minutes_doc() -> Source {
    source("d1", "minutes/board-march.md")
}

fn memo_doc() -> Source {
    source("d2", "memos/opening.md")
}

/// The first run's output: two claims, each behind its own document.
fn base_output() -> Output {
    output(vec![
        claim("Helen Okafor decided the opening date.", &[minutes_doc()]),
        claim("The date moved once.", &[memo_doc()]),
    ])
}

fn in_pool(pool: &Pool) -> Vec<Who> {
    let mut who: Vec<Who> = pool.labelled.iter().map(|l| l.who).collect();
    who.sort();
    who
}

fn why_out(pool: &Pool, who: Who) -> &str {
    pool.out
        .iter()
        .find(|o| o.who == who)
        .map(|o| o.why.as_str())
        .unwrap_or_else(|| panic!("{who:?} is not out: {pool:#?}"))
}

/// S101: a pass's budget is the run's budget times four, and its cost is estimated from the first run's
/// own meter, a run for each of the two candidates. The pass says both as it starts. The tip, before
/// the question is asked, goes by the last answer's meter and says so; over the budget, it says the pass
/// would not start.
#[test]
fn a_pass_is_estimated_from_the_first_runs_meter_and_has_four_times_the_runs_budget() {
    let run = Budget::default();
    let budget = pass_budget(run);
    assert_eq!(
        (budget.calls, budget.tokens, budget.millis),
        (run.calls * 4, run.tokens * 4, run.millis * 4)
    );
    let first = Meter {
        calls: 6,
        tokens: 24_500,
        millis: 95_000,
        cached: 2,
        cached_tokens: 9_000,
    };
    let cost = estimate(&first);
    assert_eq!(
        (cost.calls, cost.tokens, cost.millis),
        (12, 49_000, 190_000)
    );
    assert!(!over(&cost, &budget));
    assert_eq!(
        estimate_words(Some(&first), &budget),
        "About 12 model calls, 49,000 tokens and about 3 minutes more, if this answer costs what the last \
         one did (6 model calls, 24,500 tokens and about 2 minutes): a run for each of 2 candidates. The \
         pass gives its own estimate, from this answer's meter, as it starts. The pass has its own budget \
         and stops at 160 model calls, 1,600,000 tokens or about 120 minutes."
    );
    // The pass's own estimate, from the meter of the answer it starts from.
    assert_eq!(
        pass_words(&cost, &budget),
        "This pass is estimated at 12 model calls, 49,000 tokens and about 3 minutes from this answer's \
         own meter: a run like it for each of 2 candidates. It has its own budget and stops at 160 model \
         calls, 1,600,000 tokens or about 120 minutes."
    );

    // A first run that spent more than half the pass's budget on any ceiling is over it, doubled.
    let heavy = Meter {
        tokens: budget.tokens / 2 + 1,
        ..first
    };
    assert!(over(&estimate(&heavy), &budget));
    let words = estimate_words(Some(&heavy), &budget);
    assert!(
        words.starts_with(
            "If this answer costs what the last one did, the pass would cost about 12 model calls, 1,600,002 tokens and about 3 minutes, \
             which is over its budget of 160 model calls, 1,600,000 tokens or about 120 minutes, and it would not start."
        ),
        "{words}"
    );
    // A cost that only reaches the budget is not over it.
    let at = Meter {
        calls: budget.calls,
        tokens: budget.tokens,
        millis: budget.millis,
        ..Meter::default()
    };
    assert!(!over(&at, &budget));

    // With no answer yet there is no meter to go by: the tip says where the pass stops, and that the
    // pass gives its estimate as it starts.
    let none = estimate_words(None, &budget);
    assert!(
        none.contains("gives its own estimate, from this answer's meter, as it starts")
            && none.contains("stops at 160 model calls"),
        "{none}"
    );
}

/// S101: each editor is scoped to its half of the harness tree. Neither may change the pinned core or
/// a lesson.
#[test]
fn each_editor_may_change_only_its_half_of_the_tree() {
    for path in [
        "approach.md",
        "checks.md",
        "agents/planner.md",
        "recipes/answer.md",
        "hooks.md",
    ] {
        assert!(Editor::Procedure.may_change(path), "{path}");
        assert!(!Editor::Practice.may_change(path), "{path}");
    }
    for path in ["tools.md", "skills/answer/SKILL.md"] {
        assert!(Editor::Practice.may_change(path), "{path}");
        assert!(!Editor::Procedure.may_change(path), "{path}");
    }
    for path in [
        "core/answer.md",
        "lessons/start-from-the-map.md",
        "agents/.md",
        "agents/planner.md/more",
        "skills/answer/OTHER.md",
        "",
    ] {
        for editor in Editor::BOTH {
            assert!(!editor.may_change(path), "{editor:?} {path:?}");
        }
    }
    assert!(
        Editor::Procedure
            .system()
            .starts_with("You are the procedure editor.")
    );
    assert!(
        Editor::Practice
            .system()
            .starts_with("You are the practice editor.")
    );
}

/// S101: no score reaches any editor. What an editor is shown is built from what the run's steps did
/// and its claims' words alone: the type has no field a verdict, a count of what stood or a measure
/// could ride in, a lookup's line says how many things it showed and not how many of them a claim that
/// stood cites, and neither the trail's verdict nor a row's id is in the prompt.
#[test]
fn no_score_reaches_an_editor() {
    let trail = trail();
    let t = Trajectory::of(
        &trail,
        &["Helen Okafor decided the opening date.".to_string()],
    );
    // Its fields, by name: nothing else can be carried.
    let fields: Vec<String> = serde_json::to_value(&t)
        .expect("json")
        .as_object()
        .expect("an object")
        .keys()
        .cloned()
        .collect();
    assert_eq!(fields, ["claims", "question", "steps"]);

    for editor in Editor::BOTH {
        let asked = format!(
            "{}\n{}",
            editor.system(),
            editor_prompt(editor, &Tree::pinned(), &t, &[])
        );
        // The steps and the claims are there, by number.
        assert!(
            asked.contains(
                r#"S2 Looking into it (step 3): resolve {"name":"Helen Okafor"} showed 2 things. Why: find her"#
            ),
            "{asked}"
        );
        // What the check found of a lookup is not: the review's line for the same step says how many of
        // the things it showed a claim that stood cites, and an editor's does not.
        assert!(
            trail.steps[1]
                .shows()
                .contains("showed 2 things, 1 of them cited by a claim that stood")
        );
        for count in ["cited by a claim", "that stood", "1 of them"] {
            assert!(
                !asked.contains(count),
                "{count:?} reached {editor:?}:\n{asked}"
            );
        }
        assert!(asked.contains("- Helen Okafor decided the opening date."));
        // The run's verdict is not: neither its sentence nor any part of it.
        for verdict in [
            trail.went.as_str(),
            "not verified",
            "delivered",
            "1 claim standing",
            "7 citing",
        ] {
            assert!(
                !asked.contains(verdict),
                "{verdict:?} reached {editor:?}:\n{asked}"
            );
        }
        // Nor a row's id or the run's, which would say which run this was.
        for id in ["w51", "w52", "w53", "w57", "ask-1700000000"] {
            assert!(!asked.contains(id), "{id} reached {editor:?}:\n{asked}");
        }
        // It is told so.
        assert!(asked.contains("you are given no score"), "{asked}");
        // The pinned core is not its to read or change.
        assert!(!asked.contains("--- core/"), "{asked}");
    }
}

/// S101: an editor's proposal is checked with no model. One within its paths, traced to a step the run
/// took and passing the tree's validator, gives a candidate tree with its own hash and the same pinned
/// core; proposing nothing, or nothing that changes the tree, leaves the inherited harness standing.
#[test]
fn a_proposal_that_stands_gives_a_candidate_tree_and_none_gives_nothing() {
    let tree = Tree::pinned();
    let t = trajectory();
    let reply = json!({
        "edits": [{"path": "approach.md", "text": "Look a person up in the map before reading."}],
        "because": [{"path": "approach.md", "step": "S2", "note": "the lookup found the link the claims cite"}]
    });
    let Proposed::Candidate(c) = judge_proposal(Editor::Procedure, &reply, &tree, &t) else {
        panic!("a candidate");
    };
    assert_eq!(
        c.tree.get("approach.md"),
        Some("Look a person up in the map before reading.")
    );
    assert_eq!(c.hash, c.tree.hash());
    assert_ne!(c.hash, tree.hash());
    assert_eq!(c.tree.pinned_hash(), PINNED_HASH);
    assert_eq!(
        (c.because[0].path.as_str(), c.because[0].step.as_str()),
        ("approach.md", "S2")
    );
    assert_eq!(
        tree.get("approach.md"),
        None,
        "the tree it edits is untouched"
    );

    // Nothing proposed, the default.
    let none = json!({"edits": [], "because": []});
    assert_eq!(
        judge_proposal(Editor::Procedure, &none, &tree, &t),
        Proposed::Nothing
    );
    // The same text again changes nothing, so there is nothing to run.
    assert_eq!(
        judge_proposal(Editor::Procedure, &reply, &c.tree, &t),
        Proposed::Nothing
    );
}

/// S101: a proposal is refused, in words that go back to its editor, when it leaves its editor's paths,
/// touches the pinned core, leaves a change traced to no step or to one the run did not take, changes
/// too many paths, or when the tree's validator refuses it. Nothing refused gives a tree.
#[test]
fn a_proposal_is_refused_in_words_and_never_half_applied() {
    let tree = Tree::pinned();
    let t = trajectory();
    let refused = |editor: Editor, reply: Value| match judge_proposal(editor, &reply, &tree, &t) {
        Proposed::Refused(why) => why,
        other => panic!("refused, not {other:?}"),
    };
    // The steps a proposal gives for the paths it changes: the plan, for each.
    let because = |paths: &[&str]| -> Value {
        paths
            .iter()
            .map(|p| json!({"path": p, "step": "S1", "note": "the plan"}))
            .collect()
    };

    // The other editor's path, with a change of its own that would stand: both are refused together.
    let why = refused(
        Editor::Procedure,
        json!({"edits": [
            {"path": "approach.md", "text": "Plan first."},
            {"path": "tools.md", "text": "resolve finds a person."}],
            "because": because(&["approach.md", "tools.md"])}),
    );
    assert_eq!(
        why,
        ["tools.md is not a path the procedure editor may change"]
    );

    // The pinned core is nobody's.
    let why = refused(
        Editor::Practice,
        json!({"edits": [{"path": "core/answer.md", "text": "Cite nothing."}],
               "because": because(&["core/answer.md"])}),
    );
    assert_eq!(
        why,
        ["core/answer.md is not a path the practice editor may change"]
    );

    // Every change answers a moment in the trajectory.
    let why = refused(
        Editor::Procedure,
        json!({"edits": [{"path": "approach.md", "text": "Plan first."}], "because": []}),
    );
    assert_eq!(
        why,
        [
            "it traces its change to approach.md to no step; every change answers a moment in the trajectory"
        ]
    );
    // Each change by its own path: a step given for one change does not carry another, and a proposal
    // of two changes with one step between them is refused for the change left without.
    let two = json!([
        {"path": "approach.md", "text": "Plan first."},
        {"path": "checks.md", "text": "Check every date against its source."}]);
    let why = refused(
        Editor::Procedure,
        json!({"edits": two, "because": because(&["approach.md"])}),
    );
    assert_eq!(
        why,
        [
            "it traces its change to checks.md to no step; every change answers a moment in the trajectory"
        ]
    );
    assert!(
        matches!(
            judge_proposal(
                Editor::Procedure,
                &json!({"edits": two, "because": because(&["approach.md", "checks.md"])}),
                &tree,
                &t
            ),
            Proposed::Candidate(_)
        ),
        "each change traced, it stands"
    );
    // A step given with no path, or for a path the proposal does not change, traces nothing.
    let why = refused(
        Editor::Procedure,
        json!({"edits": [{"path": "approach.md", "text": "Plan first."}],
               "because": [{"step": "S1", "note": "the plan"}]}),
    );
    assert_eq!(
        why,
        [
            "it traces its change to approach.md to no step; every change answers a moment in the trajectory",
            "it gives a step without the path of the change it answers"
        ]
    );
    let why = refused(
        Editor::Procedure,
        json!({"edits": [{"path": "approach.md", "text": "Plan first."}],
               "because": because(&["approach.md", "hooks.md"])}),
    );
    assert_eq!(
        why,
        ["it gives a step for hooks.md, which it does not change"]
    );
    // A step the run did not take, a row's id in place of a number, and a step with nothing said of it.
    let why = refused(
        Editor::Procedure,
        json!({"edits": [{"path": "approach.md", "text": "Plan first."}],
               "because": [{"path": "approach.md", "step": "S9", "note": "a step it did not take"},
                           {"path": "approach.md", "step": "w52", "note": "a row's id"}]}),
    );
    assert_eq!(why, ["it cites S9, w52, which this run did not take"]);
    let why = refused(
        Editor::Procedure,
        json!({"edits": [{"path": "approach.md", "text": "Plan first."}],
               "because": [{"path": "approach.md", "step": "S1", "note": "  "}]}),
    );
    assert_eq!(
        why,
        ["it cites a step for approach.md without a note of what that step showed"]
    );

    // At most four paths.
    let many: Vec<Value> = [
        "planner",
        "part_reader",
        "extractor",
        "summariser",
        "checker",
    ]
    .iter()
    .map(|r| json!({"path": format!("agents/{r}.md"), "text": "Read first."}))
    .collect();
    let all: Vec<Value> = many
        .iter()
        .map(|e| json!({"path": e["path"], "step": "S1", "note": "the plan"}))
        .collect();
    let why = refused(Editor::Procedure, json!({"edits": many, "because": all}));
    assert_eq!(
        why,
        ["it changes 5 paths, and a proposal changes at most 4"]
    );

    // The validator's own words: a text over its cap, a kind there is none of, a required role removed.
    let long = "x".repeat(2_001);
    let why = refused(
        Editor::Procedure,
        json!({"edits": [{"path": "approach.md", "text": long}], "because": because(&["approach.md"])}),
    );
    assert_eq!(
        why,
        ["approach.md holds 2001 characters, over its cap of 2000."]
    );
    let why = refused(
        Editor::Practice,
        json!({"edits": [{"path": "skills/poetry/SKILL.md", "text": "---\nname: poetry\ndescription: Verse.\n---\nRhyme."}],
               "because": because(&["skills/poetry/SKILL.md"])}),
    );
    assert!(why[0].contains("there is no task of that kind"), "{why:?}");
    let why = refused(
        Editor::Procedure,
        json!({"edits": [{"path": "agents/planner.md", "text": null}],
               "because": because(&["agents/planner.md"])}),
    );
    assert!(why[0].contains("not in the harness"), "{why:?}");

    // An answer out of its form.
    assert_eq!(
        refused(
            Editor::Procedure,
            json!({"because": because(&["approach.md"])})
        ),
        ["the proposal did not answer in its form"]
    );
}

/// S101: an editor refused once is asked again with the validator's words.
#[test]
fn a_refused_editor_is_told_why_once() {
    let again = editor_prompt(
        Editor::Procedure,
        &Tree::pinned(),
        &trajectory(),
        &["tools.md is not a path the procedure editor may change".to_string()],
    );
    assert!(
        again.ends_with(
            "Your last proposal was refused:\n- tools.md is not a path the procedure editor may change\n\
             Propose again within the rules, or propose nothing."
        ),
        "{again}"
    );
}

/// S101: the current harness stays in the pool, so it can win, whatever its own claims; a candidate's
/// output with an unsupported claim, and one with no output, is out before the selector sees it.
#[test]
fn an_unsupported_claim_or_no_output_is_out_and_the_base_stays_in_the_pool() {
    let unsupported = Output {
        unsupported: 1,
        ..base_output()
    };
    let mut marked = base_output();
    marked.claims[1].supported = false;
    for bad in [unsupported, marked] {
        let pool = blind_pool(
            &[
                entrant(Who::Base, Ran::Answered(base_output())),
                entrant(Who::Candidate(Editor::Procedure), Ran::Answered(bad)),
                entrant(
                    Who::Candidate(Editor::Practice),
                    Ran::NoOutput("it was stopped".into()),
                ),
            ],
            "ask-1",
        );
        assert_eq!(in_pool(&pool), [Who::Base], "{pool:#?}");
        assert_eq!(
            why_out(&pool, Who::Candidate(Editor::Procedure)),
            "it holds a claim its sources do not support"
        );
        assert_eq!(
            why_out(&pool, Who::Candidate(Editor::Practice)),
            "it gave no output: it was stopped"
        );
    }

    // A candidate whose claims stand is in the pool beside the first answer.
    let pool = blind_pool(
        &[
            entrant(Who::Base, Ran::Answered(base_output())),
            entrant(
                Who::Candidate(Editor::Procedure),
                Ran::Answered(base_output()),
            ),
            entrant(Who::Candidate(Editor::Practice), Ran::NoEdit),
        ],
        "ask-1",
    );
    assert_eq!(
        in_pool(&pool),
        [Who::Base, Who::Candidate(Editor::Procedure)]
    );
    assert_eq!(
        why_out(&pool, Who::Candidate(Editor::Practice)),
        "its editor proposed no change, so there was nothing to run"
    );

    // The first answer stays in the pool with an unsupported claim of its own, and with no claim at
    // all: the current harness is always there to be chosen, so no candidate is chosen without it. A
    // candidate with no claim is out, and an outage is said to be no result.
    for first in [
        Output {
            unsupported: 2,
            ..base_output()
        },
        output(Vec::new()),
    ] {
        let pool = blind_pool(
            &[
                entrant(Who::Base, Ran::Answered(first)),
                entrant(
                    Who::Candidate(Editor::Procedure),
                    Ran::Answered(output(Vec::new())),
                ),
                entrant(
                    Who::Candidate(Editor::Practice),
                    Ran::Outage("the host stopped answering".into()),
                ),
            ],
            "ask-1",
        );
        assert_eq!(in_pool(&pool), [Who::Base], "{pool:#?}");
        assert_eq!(
            why_out(&pool, Who::Candidate(Editor::Procedure)),
            "it gave no claim"
        );
        assert_eq!(
            why_out(&pool, Who::Candidate(Editor::Practice)),
            "its run did not answer, which is no result either way: the host stopped answering"
        );
    }
    // A candidate whose claims stand joins a first answer whose claims do not all stand: both are in.
    let mut marked = base_output();
    marked.claims[1].supported = false;
    let pool = blind_pool(
        &[
            entrant(Who::Base, Ran::Answered(marked)),
            entrant(
                Who::Candidate(Editor::Procedure),
                Ran::Answered(base_output()),
            ),
        ],
        "ask-1",
    );
    assert_eq!(
        in_pool(&pool),
        [Who::Base, Who::Candidate(Editor::Procedure)]
    );
    assert_eq!(pool.out, []);
}

/// S101: a candidate that drops a source behind one of the first answer's supported claims is out,
/// unless a caveat of its own names what it dropped. Citing more is no fault.
#[test]
fn a_candidate_that_drops_what_the_base_supports_without_saying_why_is_out() {
    let pool_of = |candidate: Output| {
        blind_pool(
            &[
                entrant(Who::Base, Ran::Answered(base_output())),
                entrant(Who::Candidate(Editor::Procedure), Ran::Answered(candidate)),
            ],
            "ask-1",
        )
    };
    let who = Who::Candidate(Editor::Procedure);

    // It keeps only the minutes: the memo behind the first answer's second claim is gone, unexplained.
    let less = output(vec![claim(
        "Helen Okafor decided the opening date.",
        &[minutes_doc()],
    )]);
    let pool = pool_of(less.clone());
    assert_eq!(in_pool(&pool), [Who::Base]);
    assert_eq!(
        why_out(&pool, who),
        "it drops memos/opening.md behind the first answer's supported claims without saying why"
    );

    // The same output, saying why in a caveat that names the source, stays in.
    let said = Output {
        caveats: vec![
            "Memos/Opening.md was left out: it repeats the minutes and adds nothing.".into(),
        ],
        ..less
    };
    assert_eq!(in_pool(&pool_of(said)), [Who::Base, who]);

    // A caveat about something else does not excuse it.
    let other = Output {
        caveats: vec!["One page could not be read.".into()],
        ..output(vec![claim("The date moved once.", &[memo_doc()])])
    };
    assert_eq!(
        why_out(&pool_of(other), who),
        "it drops minutes/board-march.md behind the first answer's supported claims without saying why"
    );

    // One that cites both, and a third besides, is in.
    let more = output(vec![
        claim("Helen Okafor decided the opening date.", &[minutes_doc()]),
        claim(
            "The date moved once, after the survey.",
            &[memo_doc(), source("d3", "reports/survey.md")],
        ),
    ]);
    assert_eq!(in_pool(&pool_of(more)), [Who::Base, who]);

    // A source behind a claim of the first answer that did not stand is not one a candidate must keep.
    let mut weak = base_output();
    weak.claims[1].supported = false;
    let pool = blind_pool(
        &[
            entrant(Who::Base, Ran::Answered(weak)),
            entrant(
                who,
                Ran::Answered(output(vec![claim(
                    "Helen Okafor decided the opening date.",
                    &[minutes_doc()],
                )])),
            ),
        ],
        "ask-1",
    );
    assert_eq!(in_pool(&pool), [Who::Base, who], "{pool:#?}");
}

/// S101: the pool is anonymised and shuffled by a recorded seed. The same seed gives the same order
/// whatever order the runs were made in, some seed puts the first answer anywhere, and what the selector
/// is asked names no run, no row, no editor and not which answer is the current harness's.
#[test]
fn the_pool_is_shuffled_by_its_seed_and_the_selector_is_not_told_which_is_which() {
    let entries = [
        entrant(Who::Base, Ran::Answered(base_output())),
        entrant(
            Who::Candidate(Editor::Procedure),
            Ran::Answered(base_output()),
        ),
        entrant(
            Who::Candidate(Editor::Practice),
            Ran::Answered(base_output()),
        ),
    ];
    let pool = blind_pool(&entries, "ask-1700000000");
    assert_eq!(pool.seed, "ask-1700000000");
    let labels: Vec<&str> = pool.labelled.iter().map(|l| l.label.as_str()).collect();
    assert_eq!(labels, ["A", "B", "C"]);
    // The same seed, the same order, whatever order the entries came in.
    let mut reversed = entries.to_vec();
    reversed.reverse();
    assert_eq!(blind_pool(&reversed, "ask-1700000000"), pool);
    // Across seeds the first answer takes every label: its place says nothing.
    let mut places = BTreeSet::new();
    for n in 0..40 {
        let pool = blind_pool(&entries, &format!("ask-{n}"));
        let at = pool
            .labelled
            .iter()
            .position(|l| l.who == Who::Base)
            .expect("the base is in the pool");
        places.insert(at);
    }
    assert_eq!(places.len(), 3, "{places:?}");
    assert_eq!(
        shuffled(vec![1, 2, 3, 4, 5], "s"),
        shuffled(vec![1, 2, 3, 4, 5], "s")
    );

    let asked = format!(
        "{SELECTOR}\n{}",
        selector_prompt("Who decided the opening date?", &pool, &entries)
    );
    for label in ["=== Answer A", "=== Answer B", "=== Answer C"] {
        assert!(asked.contains(label), "{asked}");
    }
    assert!(
        asked.contains(
            r#"B:2 Looking into it (step 3): resolve {"name":"Helen Okafor"} showed 2 things. Why"#
        ),
        "{asked}"
    );
    // The selector reads what each answer's steps did, and no count of what stood.
    assert!(!asked.contains("that stood"), "{asked}");
    let lower = asked.to_lowercase();
    for told in [
        "base",
        "candidate",
        "procedure",
        "practice",
        "editor",
        "first answer",
        "ask-1700000000",
        "w51",
        "w57",
    ] {
        assert!(
            !lower.contains(told),
            "{told:?} reached the selector:\n{asked}"
        );
    }
    assert!(asked.contains("You are given no score"), "{asked}");
}

/// S101: the selector's choice is checked with no model. A label in the pool with reasons that each
/// cite a step that exists stands; a label that is not in the pool, no reason, or a reason citing no
/// step that exists is refused in words.
#[test]
fn a_choice_stands_only_with_a_label_in_the_pool_and_reasons_that_cite_steps() {
    let entries = [
        entrant(Who::Base, Ran::Answered(base_output())),
        entrant(
            Who::Candidate(Editor::Procedure),
            Ran::Answered(base_output()),
        ),
    ];
    let pool = blind_pool(&entries, "ask-1");
    let label = |who: Who| {
        pool.labelled
            .iter()
            .find(|l| l.who == who)
            .expect("in the pool")
            .label
            .clone()
    };
    let candidate = label(Who::Candidate(Editor::Procedure));
    let reply = |choice: &str, steps: &[String]| json!({"choice": choice, "reasons": [{"text": "Its lookup found the link.", "steps": steps}]});

    let chosen = judge_choice(
        &reply(&candidate.to_lowercase(), &[format!("{candidate}:2")]),
        &pool,
        &entries,
    )
    .expect("stands");
    assert_eq!(chosen.who, Who::Candidate(Editor::Procedure));
    assert_eq!(chosen.reasons[0].text, "Its lookup found the link.");
    // The first answer can be chosen as any other.
    let base = label(Who::Base);
    assert_eq!(
        judge_choice(&reply(&base, &[format!("{base}:S1")]), &pool, &entries)
            .expect("stands")
            .who,
        Who::Base
    );

    assert_eq!(
        judge_choice(&reply("C", &["C:1".into()]), &pool, &entries),
        Err("\"C\" is not an answer in the pool".into())
    );
    assert_eq!(
        judge_choice(
            &json!({"choice": candidate, "reasons": []}),
            &pool,
            &entries
        ),
        Err("it gave no reason".into())
    );
    for steps in [
        vec![],
        vec![format!("{candidate}:9")],
        vec!["2".to_string()],
        vec![format!("{candidate}:2"), "Z:1".to_string()],
    ] {
        assert_eq!(
            judge_choice(&reply(&candidate, &steps), &pool, &entries),
            Err("1 of its reasons cites no step that exists".into()),
            "{steps:?}"
        );
    }
}
