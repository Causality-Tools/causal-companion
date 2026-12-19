//! Story S102: adoption, Go back, and promotion in closed form (the Backlog's E15). A chosen candidate
//! is adopted at once and the next run works by it; Go back restores the version before; a win travels
//! above its project only as a closed form, once measured, never from a Private project, and reverts
//! itself on the first unsupported claim.

use super::harness_page::{ANSWER, PLAN, demo};
use super::*;
use crate::improve::{ImproveEnding, Improved};
use cc_learning::{
    Adopted, ClosedForm, Editor, NewVersion, PromotionState, Reason, VersionState, Who, Win,
};
use serde_json::json;

const QUESTION: &str = "What led to the delay, and who decided it?";
pub(super) const WALK: &str = "- resolve(name: {name})\n- neighbourhood(node: {found})\n";
/// An answer whose every claim cites what the run was shown.
const CLEAN: &str = r#"{"step":"final_answer","claims":[
  {"text":"Helen Okafor set the opening date herself.","cites":["E1"]}],"caveats":[]}"#;

async fn asked(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
) -> AnswerReport {
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    app.ask(entry, QUESTION, routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked")
        .answer
        .expect("a delivery")
}

/// A pass on `first` in which the procedure editor proposes `text` for `path`, the practice editor
/// nothing, the candidate's run answers cleanly and the selector chooses it.
async fn chosen_pass(
    stub: &StubServer,
    app: &App,
    entry: &ProjectEntry,
    routes: &Routes,
    first: &AnswerReport,
    path: &str,
    text: &str,
) -> Improved {
    stub.script_chat(ChatScript::answer(
        &json!({
            "edits": [{"path": path, "text": text}],
            "because": [{"path": path, "step": "S1", "note": "the plan chose where to start"}]
        })
        .to_string(),
    ));
    stub.script_chat(ChatScript::answer(r#"{"edits":[],"because":[]}"#));
    for reply in [PLAN, CLEAN] {
        stub.script_chat(ChatScript::answer(reply));
    }
    // The check after the candidate's delivery is left unanswered.
    stub.script_chat(ChatScript::error(
        500,
        "the stub has no scripted answer left",
    ));
    let label = cc_learning::shuffled(
        vec![Who::Base, Who::Candidate(Editor::Procedure)],
        &first.run,
    )
    .iter()
    .position(|w| *w == Who::Candidate(Editor::Procedure))
    .map(|i| ["A", "B"][i])
    .expect("in the pool");
    stub.script_chat(ChatScript::answer(
        &json!({"choice": label, "reasons": [{"text": "Its lookup found the link its claims cite.", "steps": [format!("{label}:1")]}]})
            .to_string(),
    ));
    let pass = app
        .improve(entry, &first.run, routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("a pass");
    assert_eq!(pass.ending, ImproveEnding::Chosen, "{pass:#?}");
    pass
}

fn harness_hash(app: &App, entry: &ProjectEntry) -> String {
    let store = app.open_project(&entry.id).expect("store");
    app.harness_of(&store).expect("assembled").hash
}

/// S102, criterion 1: a chosen candidate is adopted for its project at once, with its evidence and the
/// hash of the base it extends, and the next run works by it. Go back restores the previous version,
/// then what the project inherits, and is refused when nothing is adopted.
#[tokio::test(flavor = "current_thread")]
async fn a_win_is_adopted_at_once_and_go_back_restores_the_previous_version() {
    let t = TempDir::new("app-adopt").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    let first = asked(&stub, &app, &entry, &routes).await;
    let inherited = first.harness.clone().expect("the first run's harness");
    assert_eq!(harness_hash(&app, &entry), inherited);
    assert_eq!(app.harness_versions(&entry).expect("versions"), []);

    // The first win: adopted as version 1, and the pass says so.
    let approach = "Look a person up in the map before reading.";
    let pass = chosen_pass(
        &stub,
        &app,
        &entry,
        &routes,
        &first,
        "approach.md",
        approach,
    )
    .await;
    assert_eq!(
        pass.adoption.as_deref(),
        Some(
            "It was adopted for this project as version 1 of its harness, which its next question runs on. Go back, in Memory, restores the harness this project inherits."
        )
    );
    let lane = &pass.lanes[0];
    let versions = app.harness_versions(&entry).expect("versions");
    assert_eq!(versions.len(), 1);
    let v1 = versions[0].clone();
    assert_eq!(
        (v1.number, v1.previous, v1.state),
        (1, None, VersionState::Current)
    );
    assert_eq!(v1.edit, lane.edit);
    assert_eq!(v1.sha256, cc_learning::edit_sha256(&lane.edit));
    assert_eq!(v1.layer.get("approach.md"), Some(approach));
    assert_eq!(v1.extends, inherited, "the hash of the base it extends");
    assert_eq!(Some(v1.harness.clone()), lane.harness, "adopted as it won");
    assert_ne!(v1.harness, inherited);
    // Its evidence: the runs, the blind selection, and what the chosen output stood on.
    let pool = pass.pool.clone().expect("a pool");
    let evidence = v1.evidence.clone();
    assert_eq!(
        evidence,
        Win {
            run: first.run.clone(),
            chosen_run: format!("{}-improve-procedure", first.run),
            editor: Editor::Procedure,
            kind: "answer".into(),
            seed: first.run.clone(),
            label: pool
                .labelled
                .iter()
                .find(|l| l.who == Who::Candidate(Editor::Procedure))
                .expect("in the pool")
                .label
                .clone(),
            pool: 2,
            reasons: pass.reasons.clone(),
            because: lane.because.clone(),
            unsupported: 0,
            lost: Vec::new(),
            within_ceiling: true,
        }
    );
    assert_eq!(evidence.reasons.len(), 1);
    assert_eq!(evidence.because[0].step, "S1");
    // The pass reads back with what came of adopting it.
    assert_eq!(
        app.improved(&entry, &first.run).expect("read"),
        Some(pass.clone())
    );

    // The next run works by it: its answer records the adopted harness's hash.
    let second = asked(&stub, &app, &entry, &routes).await;
    assert_eq!(second.harness, Some(v1.harness.clone()));

    // A second win extends the first: version 2, with version 1 the one before it.
    let pass = chosen_pass(
        &stub,
        &app,
        &entry,
        &routes,
        &second,
        "recipes/answer.md",
        WALK,
    )
    .await;
    let adoption = pass.adoption.clone().expect("adopted");
    assert!(
        adoption.starts_with(
            "It was adopted for this project as version 2 of its harness, which its next question runs on. Go back, in Memory, restores version 1."
        ),
        "{adoption}"
    );
    let v2 = app.harness_versions(&entry).expect("versions")[0].clone();
    assert_eq!(
        (v2.number, v2.previous, v2.state),
        (2, Some(1), VersionState::Current)
    );
    assert_eq!(v2.extends, v1.harness);
    assert_eq!(v2.layer.get("approach.md"), Some(approach));
    assert_eq!(v2.layer.get("recipes/answer.md"), Some(WALK));
    assert_eq!(harness_hash(&app, &entry), v2.harness);

    // Go back: version 1 is the project's again, and the next run works by it.
    let back = app.go_back(&entry).expect("went back");
    assert_eq!(
        (back.from.number, back.from.state),
        (2, VersionState::SetAside)
    );
    assert_eq!(back.to.as_ref().map(|v| v.number), Some(1));
    assert_eq!(harness_hash(&app, &entry), v1.harness);
    let third = asked(&stub, &app, &entry, &routes).await;
    assert_eq!(third.harness, Some(v1.harness.clone()));
    assert_eq!(
        app.harness_versions(&entry)
            .expect("versions")
            .iter()
            .map(|v| (v.number, v.state))
            .collect::<Vec<_>>(),
        [(2, VersionState::SetAside), (1, VersionState::Current)],
        "nothing is deleted"
    );

    // Back again: the project runs on what it inherits, and there is nothing left to go back from.
    assert_eq!(app.go_back(&entry).expect("went back").to, None);
    assert_eq!(harness_hash(&app, &entry), inherited);
    let refused = app.go_back(&entry).expect_err("nothing adopted");
    assert_eq!(refused.entry().problem, "learning/nothing-adopted");
}

/// S102, criteria 1 and 2: a win a pass adopts is counted at once. With two clean wins of the same
/// walk in another project, the pass's own makes three across two projects: its closed form is
/// promoted as the pass ends, the pass says so, and a project that won nothing works by it.
#[tokio::test(flavor = "current_thread")]
async fn a_win_a_pass_adopts_is_counted_at_once_and_promoted_when_it_makes_three() {
    let t = TempDir::new("app-adopt-promote").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    let (elsewhere, other) = (bare_project(&app, "Elsewhere"), bare_project(&app, "Other"));
    seed_win(&app, &elsewhere.id, win("ask-1", "answer"), WALK);
    seed_win(&app, &elsewhere.id, win("ask-2", "answer"), WALK);
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());

    let first = asked(&stub, &app, &entry, &routes).await;
    let pass = chosen_pass(
        &stub,
        &app,
        &entry,
        &routes,
        &first,
        "recipes/answer.md",
        WALK,
    )
    .await;
    assert_eq!(
        pass.adoption.as_deref(),
        Some(
            "It was adopted for this project as version 1 of its harness, which its next question runs on. Go back, in Memory, restores the harness this project inherits. How an answer task starts from resolve, then neighbourhood is now shared with your other projects, measured in 3 wins across 2 projects."
        )
    );
    let promotions = app.promotions().expect("read");
    assert_eq!(promotions.len(), 1);
    assert_eq!(promotions[0].state, PromotionState::Promoted);
    assert!(
        promotions[0]
            .wins
            .iter()
            .any(|w| w.project == entry.id && w.run == first.run && w.version == 1),
        "the pass's own win is among those it rests on: {:?}",
        promotions[0].wins
    );
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));
}

/// S102, criterion 1: a candidate is adopted only as it won. One whose change the project's adopted
/// layer cannot hold, here because the harness the project inherits changed while the pass ran, is
/// not adopted: the pass says why, and the project's harness is as it was.
#[tokio::test(flavor = "current_thread")]
async fn a_candidate_is_adopted_only_as_it_won() {
    let t = TempDir::new("app-adopt-as-won").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    let first = asked(&stub, &app, &entry, &routes).await;
    let pass = chosen_pass(
        &stub,
        &app,
        &entry,
        &routes,
        &first,
        "approach.md",
        "Plan first.",
    )
    .await;
    let store = app.open_project(&entry.id).expect("store");
    assert_eq!(app.harness_versions(&entry).expect("versions").len(), 1);

    // The same pass again, once a form is shared with the person's projects: the project inherits
    // more than the candidate was built over, so what won is not what adopting it would give.
    seed_promotion(&app, "answer", WALK);
    let before = app.harness_of(&store).expect("assembled").hash;
    let base = cc_core::Assembled::default();
    let said = app.adopt_chosen(&store, &pass, &first, &base);
    assert_eq!(
        said,
        "It was not adopted for this project: The project's adopted harness cannot hold this change as it won: it takes away something the project inherits, or what the project inherits changed while the pass ran. The project's harness is as it was."
    );
    assert_eq!(app.harness_versions(&entry).expect("versions").len(), 1);
    assert_eq!(app.harness_of(&store).expect("assembled").hash, before);
}

fn digest(of: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(of.as_bytes()))
}

pub(super) fn win(run: &str, kind: &str) -> Win {
    Win {
        run: run.to_string(),
        chosen_run: format!("{run}-improve-procedure"),
        editor: Editor::Procedure,
        kind: kind.to_string(),
        seed: run.to_string(),
        label: "B".into(),
        pool: 2,
        reasons: vec![Reason {
            text: "Its lookup found the link its claims cite.".into(),
            steps: vec!["B:1".into()],
        }],
        because: Vec::new(),
        unsupported: 0,
        lost: Vec::new(),
        within_ceiling: true,
    }
}

/// A win adopted in a project, as an improve pass would have adopted it: the walk for a kind of task.
pub(super) fn seed_win(app: &App, project: &str, evidence: Win, walk: &str) {
    let store = app.open_project(project).expect("store");
    let adopted = Adopted::new(&store).expect("adopted");
    let edit = cc_core::Edit::new()
        .set(&format!("recipes/{}.md", evidence.kind), walk)
        .set(
            "approach.md",
            "Look up who the question names before reading.",
        );
    let layer = cc_learning::layer_with(&adopted.layer().expect("layer").tree, &edit);
    adopted
        .adopt(&NewVersion {
            harness: digest(&format!("after {}", evidence.run)),
            extends: digest(&format!("before {}", evidence.run)),
            h0: crate::modules::Modules::carried()
                .base_in(&store)
                .expect("base")
                .hash(),
            evidence,
            edit,
            layer,
        })
        .expect("adopted");
}

/// A win as [`seed_win`] adopts it, adopted at `at` as the project's file would have written it.
fn seed_win_at(app: &App, project: &str, evidence: Win, walk: &str, at: &str) {
    seed_win(app, project, evidence, walk);
    let store = app.open_project(project).expect("store");
    store
        .db()
        .exec(
            "UPDATE adopted SET at = ? WHERE version = (SELECT max(version) FROM adopted)",
            &[at.into()],
        )
        .expect("dated");
}

fn states(app: &App) -> Vec<(i64, PromotionState)> {
    app.promotions()
        .expect("read")
        .iter()
        .map(|p| (p.id, p.state))
        .collect()
}

pub(super) fn bare_project(app: &App, name: &str) -> ProjectEntry {
    app.person().create_project(name).expect("project")
}

/// Three clean wins of one walk across two projects made for it, promoted.
fn seed_promotion(app: &App, kind: &str, walk: &str) -> cc_learning::Promotion {
    let (one, two) = (
        bare_project(app, &format!("One for {kind}")),
        bare_project(app, &format!("Two for {kind}")),
    );
    seed_win(app, &one.id, win("ask-1", kind), walk);
    seed_win(app, &one.id, win("ask-2", kind), walk);
    seed_win(app, &two.id, win("ask-3", kind), walk);
    let mut promoting = app.promote_wins().expect("counted");
    assert_eq!(promoting.refused, Vec::<String>::new());
    assert_eq!(promoting.promoted.len(), 1, "{promoting:#?}");
    promoting.promoted.remove(0)
}

pub(super) fn open_app(t: &TempDir) -> App {
    App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
}

pub(super) fn learned(app: &App, project: &str) -> Option<String> {
    let store = app.open_project(project).expect("store");
    app.harness_of(&store)
        .expect("assembled")
        .tree
        .get("recipes/answer.md")
        .map(str::to_string)
}

/// S102, criterion 2: after at least three blind wins across at least two projects, with no
/// unsupported claim and no lost recall, a win's closed form is promoted to the person's layer, which
/// every project's next run assembles. Only the closed form travels: nothing else of the edit.
#[test]
fn a_closed_form_is_promoted_after_three_clean_wins_across_two_projects() {
    let t = TempDir::new("app-promote").expect("temp");
    let app = open_app(&t);
    let (one, two, other) = (
        bare_project(&app, "One"),
        bare_project(&app, "Two"),
        bare_project(&app, "Other"),
    );
    let form = ClosedForm::parse("answer", WALK, &cc_tools::READ_TOOLS).expect("form");

    // Two wins in one project: not yet. A third there: three wins, one project, not yet.
    seed_win(&app, &one.id, win("ask-1", "answer"), WALK);
    seed_win(&app, &one.id, win("ask-2", "answer"), WALK);
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    seed_win(&app, &one.id, win("ask-3", "answer"), WALK);
    assert_eq!(app.promote_wins().expect("counted").promoted, []);
    assert_eq!(app.promotions().expect("read"), []);
    assert_eq!(learned(&app, &other.id), None);

    // A win in a second project with an unsupported claim, and one that lost recall: they count for
    // nothing. A clean one: promoted, on the wins that count.
    seed_win(
        &app,
        &two.id,
        Win {
            unsupported: 1,
            ..win("ask-4", "answer")
        },
        WALK,
    );
    seed_win(
        &app,
        &two.id,
        Win {
            lost: vec!["notes/fit-out.md".into()],
            ..win("ask-5", "answer")
        },
        WALK,
    );
    assert_eq!(app.promote_wins().expect("counted").promoted, []);
    seed_win(&app, &two.id, win("ask-6", "answer"), WALK);
    let promoting = app.promote_wins().expect("counted");
    assert_eq!(promoting.promoted.len(), 1, "{promoting:#?}");
    let promoted = &promoting.promoted[0];
    assert_eq!(promoted.form, form);
    assert_eq!(promoted.state, PromotionState::Promoted);
    let mut rests_on: Vec<(&str, &str)> = promoted
        .wins
        .iter()
        .map(|w| (w.project.as_str(), w.run.as_str()))
        .collect();
    rests_on.sort_by_key(|(_, run)| *run);
    assert_eq!(
        rests_on,
        [
            (one.id.as_str(), "ask-1"),
            (one.id.as_str(), "ask-2"),
            (one.id.as_str(), "ask-3"),
            (two.id.as_str(), "ask-6")
        ],
        "which projects contributed is kept in the record"
    );
    assert_eq!(crate::projects_of(&promoted.wins), 2);
    assert_eq!(app.promotions().expect("read"), promoting.promoted);

    // A project that won nothing now works by it, in its closed form: the walk as rendered, and
    // nothing else of the edits it came from.
    let store = app.open_project(&other.id).expect("store");
    let harness = app.harness_of(&store).expect("assembled");
    assert_eq!(harness.tree.get("recipes/answer.md"), Some(WALK));
    assert_eq!(
        harness.tree.get("approach.md"),
        None,
        "prose stays in its project"
    );
    assert_eq!(harness.suspended, []);
    assert_ne!(harness.hash, cc_core::Assembled::default().hash);
    // Counted again, nothing is promoted twice.
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());

    // A walk measured on another kind of task than its recipe is for does not travel, and neither
    // does a win gone back from.
    let (three, four) = (bare_project(&app, "Three"), bare_project(&app, "Four"));
    for (project, run) in [(&three, "ask-7"), (&three, "ask-8"), (&four, "ask-9")] {
        let edit_for_draft = Win {
            kind: "answer".into(),
            ..win(run, "draft")
        };
        let store = app.open_project(&project.id).expect("store");
        Adopted::new(&store)
            .expect("adopted")
            .adopt(&NewVersion {
                edit: cc_core::Edit::new().set("recipes/draft.md", WALK),
                layer: cc_core::Tree::default(),
                harness: digest("after"),
                extends: digest("before"),
                h0: cc_core::Tree::default().hash(),
                evidence: edit_for_draft,
            })
            .expect("adopted");
    }
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    let timeline = "- timeline(from: {start})\n";
    seed_win(&app, &three.id, win("ask-10", "research"), timeline);
    seed_win(&app, &three.id, win("ask-11", "research"), timeline);
    seed_win(&app, &four.id, win("ask-12", "research"), timeline);
    app.go_back(&four).expect("went back");
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
}

/// S102, criterion 2: a candidate naming a contributing project's ids or labels is refused, in words
/// that carry nothing of the project, and nothing is written to the person's file.
#[test]
fn a_closed_form_naming_a_contributing_projects_label_is_refused() {
    let t = TempDir::new("app-promote-lint").expect("temp");
    let app = open_app(&t);
    let (one, two) = (bare_project(&app, "One"), bare_project(&app, "Two"));
    {
        let store = app.open_project(&two.id).expect("store");
        Graph::new(&store)
            .expect("graph")
            .add_node(NewNode::new("PERSON", "Helen Okafor"))
            .expect("node");
    }
    let naming = "- resolve(name: {helen_okafor})\n";
    seed_win(&app, &one.id, win("ask-1", "answer"), naming);
    seed_win(&app, &one.id, win("ask-2", "answer"), naming);
    seed_win(&app, &two.id, win("ask-3", "answer"), naming);
    let promoting = app.promote_wins().expect("counted");
    assert_eq!(promoting.promoted, []);
    assert_eq!(
        promoting.refused,
        [
            "A win was not shared with your other projects: how an answer task starts from resolve carries the name of something in a project it was measured in, or a project could not be read to check."
        ]
    );
    assert_eq!(app.promotions().expect("read"), []);
    assert_eq!(
        learned(&app, &one.id).as_deref(),
        Some(naming),
        "its own project keeps it"
    );
    let other = bare_project(&app, "Other");
    assert_eq!(learned(&app, &other.id), None);
}

/// S102, criterion 4: a project marked Private contributes nothing to promotion, closed form
/// included. Its wins are not counted; marked Private later, what rested on them is withdrawn at
/// once; and it still works by what the person's other projects shared.
#[test]
fn a_private_project_contributes_nothing_to_promotion() {
    let t = TempDir::new("app-promote-private").expect("temp");
    let app = open_app(&t);
    let (one, other) = (bare_project(&app, "One"), bare_project(&app, "Other"));
    let private = app
        .person()
        .create_project_as("Kept apart", true)
        .expect("project");
    assert!(private.private);
    seed_win(&app, &one.id, win("ask-1", "answer"), WALK);
    seed_win(&app, &one.id, win("ask-2", "answer"), WALK);
    seed_win(&app, &private.id, win("ask-3", "answer"), WALK);
    seed_win(&app, &private.id, win("ask-4", "answer"), WALK);

    // Four clean wins across two projects, two of them a Private project's: nothing is promoted, and
    // nothing of it is in the person's file.
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    assert_eq!(app.promotions().expect("read"), []);
    assert_eq!(learned(&app, &other.id), None);

    // Marked Shared, its wins count; marked Private again, the promotion that rested on them is
    // withdrawn at once, saying why, and no run works by it.
    app.set_sharing(&private.id, Sharing::Shared)
        .expect("shared");
    let promoting = app.promote_wins().expect("counted");
    assert_eq!(promoting.promoted.len(), 1, "{promoting:#?}");
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));
    app.set_sharing(&private.id, Sharing::Private)
        .expect("private");
    let all = app.promotions().expect("read");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].state, PromotionState::Withdrawn);
    assert_eq!(
        all[0].why.as_deref(),
        Some(
            "A project it was measured in is now marked Private, which contributes nothing, and the wins left are too few to share it."
        )
    );
    assert_eq!(learned(&app, &other.id), None);
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());

    // With enough wins elsewhere, a promotion rests on those alone once a contributor is Private.
    let two = bare_project(&app, "Two");
    seed_win(&app, &two.id, win("ask-5", "answer"), WALK);
    app.set_sharing(&private.id, Sharing::Shared)
        .expect("shared");
    let promoted = app.promote_wins().expect("counted").promoted;
    assert_eq!(promoted[0].wins.len(), 5);
    app.set_sharing(&private.id, Sharing::Private)
        .expect("private");
    let standing = app.promotions().expect("read").remove(0);
    assert_eq!(standing.state, PromotionState::Promoted);
    assert!(
        standing.wins.iter().all(|w| w.project != private.id),
        "{:?}",
        standing.wins
    );
    assert_eq!(standing.wins.len(), 3);
    // A Private project reads what the others shared: it contributes nothing, and learns from them.
    assert_eq!(learned(&app, &private.id).as_deref(), Some(WALK));
}

/// S102, criterion 3: the first unsupported claim in a later run that worked by a promoted win
/// reverts it, with why and the run; the next run no longer works by it, and it is not promoted again.
#[tokio::test(flavor = "current_thread")]
async fn the_first_unsupported_claim_in_a_later_run_reverts_a_promoted_win() {
    let t = TempDir::new("app-revert").expect("temp");
    let (stub, app, entry, routes) = demo(&t).await;
    let routes = routes.uncached();
    let inherited = harness_hash(&app, &entry);
    let promoted = seed_promotion(&app, "answer", WALK);
    let with = harness_hash(&app, &entry);
    assert_ne!(with, inherited);

    // A run that works by it and whose claims stand: it stays promoted.
    let clean = asked(&stub, &app, &entry, &routes).await;
    assert_eq!(clean.harness, Some(with.clone()));
    assert!(clean.claims.iter().all(|c| c.support.is_none()));
    assert_eq!(
        app.promotions().expect("read")[0].state,
        PromotionState::Promoted
    );

    // A later run: the check after its delivery finds a figure its sources do not state, and the
    // correction is not made, so the claim is marked.
    // Its first claim, one short sentence checked as the fact it is (S441), gives the figure; the
    // checker judges the second stated.
    let answer = ANSWER.replace(
        "decided the opening date.",
        "decided the opening date 99 days late.",
    );
    for reply in [PLAN, answer.as_str(), answer.as_str()] {
        stub.script_chat(ChatScript::answer(reply));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"stated":true,"why":"The passage says so."}"#,
    ));
    let harmed = app
        .ask(&entry, QUESTION, &routes, |_| {}, &cc_host::Cancel::new())
        .await
        .expect("asked")
        .answer
        .expect("a delivery");
    assert_eq!(harmed.harness, Some(with));
    assert!(
        harmed.claims[0].support.is_some(),
        "the claim is marked: {harmed:#?}"
    );
    let all = app.promotions().expect("read");
    assert_eq!(all.len(), 1);
    let reverted = &all[0];
    assert_eq!(reverted.id, promoted.id);
    assert_eq!(reverted.state, PromotionState::Reverted);
    assert_eq!(
        reverted.why.as_deref(),
        Some("A later answer that worked by it had 1 claim its sources do not support.")
    );
    assert_eq!(
        reverted
            .harm
            .as_ref()
            .map(|h| (h.project.clone(), h.run.clone())),
        Some((entry.id.clone(), harmed.run.clone())),
        "the run that showed harm"
    );

    // The next run no longer works by it, and counting the wins again does not promote it again.
    assert_eq!(harness_hash(&app, &entry), inherited);
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    assert_eq!(
        app.promotions().expect("read")[0].state,
        PromotionState::Reverted
    );
}

/// S102, criterion 3: a run reverts only what it worked by. An answer whose claims stand reverts
/// nothing; a harness that does not carry the promoted form, as a candidate's own, reverts nothing.
#[test]
fn a_run_reverts_only_a_win_it_worked_by() {
    let t = TempDir::new("app-revert-only").expect("temp");
    let app = open_app(&t);
    let promoted = seed_promotion(&app, "answer", WALK);
    let draft = seed_promotion(&app, "draft", WALK);
    let entry = bare_project(&app, "Asked");
    let store = app.open_project(&entry.id).expect("store");
    let worked_by = app.harness_of(&store).expect("assembled");
    let answer = |unsupported: usize| AnswerReport {
        coverage: Vec::new(),
        settings: None,
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: Some(worked_by.hash.clone()),
        run: "ask-20".into(),
        question: QUESTION.into(),
        claims: Vec::new(),
        caveats: Vec::new(),
        verified: true,
        supported: 1,
        unsupported,
        verdict: String::new(),
        warnings: Vec::new(),
        reading: String::new(),
        routing: None,
        support: None,
    };
    assert_eq!(
        app.revert_on_harm(&entry, &worked_by, &answer(0))
            .expect("checked"),
        []
    );
    // A claim left open, its check not finished, is no claim its sources do not support (S456).
    let mut open = answer(0);
    open.claims.push(crate::CitedClaim {
        text: "The board approved the move.".into(),
        citations: Vec::new(),
        support: None,
        open: Some("Not checked against its sources: the check was stopped.".into()),
        references: Vec::new(),
    });
    assert_eq!(
        app.revert_on_harm(&entry, &worked_by, &open)
            .expect("checked"),
        []
    );
    assert_eq!(
        app.revert_on_harm(&entry, &cc_core::Assembled::default(), &answer(2))
            .expect("checked"),
        [],
        "a harness without the form did not work by it"
    );
    // An answer task that worked by both: the answer form is reverted, the draft form is not its.
    let reverted = app
        .revert_on_harm(&entry, &worked_by, &answer(2))
        .expect("checked");
    assert_eq!(reverted.len(), 1);
    assert_eq!(reverted[0].id, promoted.id);
    assert_eq!(
        reverted[0].why.as_deref(),
        Some("A later answer that worked by it had 2 claims its sources do not support.")
    );
    let states: Vec<_> = app
        .promotions()
        .expect("read")
        .iter()
        .map(|p| (p.id, p.state))
        .collect();
    assert!(
        states.contains(&(draft.id, PromotionState::Promoted)),
        "{states:?}"
    );
    assert!(
        states.contains(&(promoted.id, PromotionState::Reverted)),
        "{states:?}"
    );
}

/// S102, criteria 1 and 2: a win gone back from counts for nothing above its project, in a promotion
/// that already rests on it too. The promotion rests on the wins left while they meet the rule and
/// is withdrawn once they do not, saying why; a project gone back to what it inherits works by what
/// is still shared, and a form withdrawn is shared again once measured again.
#[test]
fn going_back_from_a_win_takes_it_out_of_what_is_shared() {
    let t = TempDir::new("app-promote-back").expect("temp");
    let app = open_app(&t);
    let (one, two, three, other) = (
        bare_project(&app, "One"),
        bare_project(&app, "Two"),
        bare_project(&app, "Three"),
        bare_project(&app, "Other"),
    );
    seed_win(&app, &one.id, win("ask-1", "answer"), WALK);
    seed_win(&app, &one.id, win("ask-2", "answer"), WALK);
    seed_win(&app, &two.id, win("ask-3", "answer"), WALK);
    let promoted = app.promote_wins().expect("counted").promoted;
    assert_eq!(promoted.len(), 1);
    assert_eq!(promoted[0].wins.len(), 3);

    // A win measured since joins what the promotion rests on at the next count.
    seed_win(&app, &three.id, win("ask-4", "answer"), WALK);
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    assert_eq!(app.promotions().expect("read")[0].wins.len(), 4);

    // Go back in Two: its win leaves, and three across One and Three still hold the form up. Two is
    // back on what it inherits, which is what the person's projects still share.
    app.go_back(&two).expect("went back");
    let standing = app.promotions().expect("read").remove(0);
    assert_eq!(standing.state, PromotionState::Promoted);
    assert_eq!(standing.wins.len(), 3);
    assert!(
        standing.wins.iter().all(|w| w.project != two.id),
        "{:?}",
        standing.wins
    );
    assert_eq!(learned(&app, &two.id).as_deref(), Some(WALK));

    // Go back in One, from its second win: two wins are left, too few. The form is withdrawn at
    // once, saying why, and no project works by it but the one that still has it as its own.
    app.go_back(&one).expect("went back");
    let all = app.promotions().expect("read");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].state, PromotionState::Withdrawn);
    assert_eq!(
        all[0].why.as_deref(),
        Some(
            "A win it was measured on was gone back from, and the wins left are too few to share it."
        )
    );
    assert_eq!(learned(&app, &other.id), None);
    assert_eq!(learned(&app, &two.id), None);
    assert_eq!(learned(&app, &one.id).as_deref(), Some(WALK));
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());

    // Measured again in Two, it is shared again, on the wins that stand.
    seed_win(&app, &two.id, win("ask-5", "answer"), WALK);
    let again = app.promote_wins().expect("counted").promoted;
    assert_eq!(again.len(), 1);
    let mut runs: Vec<&str> = again[0].wins.iter().map(|w| w.run.as_str()).collect();
    runs.sort_unstable();
    assert_eq!(runs, ["ask-1", "ask-4", "ask-5"]);
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));
}

/// S102, criterion 2: one form is shared for a kind of task on a module base, the newest win's among
/// those that meet the rule. A form whose place was taken keeps its wins and is not promoted again
/// by them, so two forms never swap places count after count; it comes back by a newer win of its
/// own. Two that first meet the rule in one count give the newest win's, whatever order the projects
/// are read in.
#[test]
fn two_forms_for_one_kind_of_task_never_swap_places() {
    let t = TempDir::new("app-promote-two-forms").expect("temp");
    let app = open_app(&t);
    let other = bare_project(&app, "Other");
    let first = seed_promotion(&app, "answer", WALK);
    let timeline = "- timeline(from: {start})\n";
    let (three, four) = (bare_project(&app, "Three"), bare_project(&app, "Four"));
    seed_win_at(
        &app,
        &three.id,
        win("ask-4", "answer"),
        timeline,
        "2030-01-01 09:00:00",
    );
    seed_win_at(
        &app,
        &three.id,
        win("ask-5", "answer"),
        timeline,
        "2030-01-02 09:00:00",
    );
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    seed_win_at(
        &app,
        &four.id,
        win("ask-6", "answer"),
        timeline,
        "2030-01-03 09:00:00",
    );

    // The newer walk meets the rule: it takes the first one's place, once.
    let promoting = app.promote_wins().expect("counted");
    assert_eq!(promoting.promoted.len(), 1, "{promoting:#?}");
    let newer = promoting.promoted[0].clone();
    assert_eq!(newer.form.render(), timeline);
    assert_eq!(
        states(&app),
        [
            (newer.id, PromotionState::Promoted),
            (first.id, PromotionState::Replaced)
        ]
    );
    // The first still has its three clean wins. Counted again and again, nothing changes.
    for _ in 0..3 {
        assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    }
    assert_eq!(states(&app).len(), 2);
    assert_eq!(learned(&app, &other.id).as_deref(), Some(timeline));

    // A newer win of the first walk: it is the newest win's form again, and takes the place back.
    seed_win_at(
        &app,
        &first.wins[0].project,
        win("ask-7", "answer"),
        WALK,
        "2031-01-01 09:00:00",
    );
    let promoting = app.promote_wins().expect("counted");
    assert_eq!(promoting.promoted.len(), 1, "{promoting:#?}");
    assert_eq!(promoting.promoted[0].form, first.form);
    assert_eq!(promoting.promoted[0].wins.len(), 4);
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    assert_eq!(
        states(&app)
            .iter()
            .map(|(_, state)| *state)
            .collect::<Vec<_>>(),
        [
            PromotionState::Promoted,
            PromotionState::Replaced,
            PromotionState::Replaced
        ]
    );
    assert_eq!(learned(&app, &other.id).as_deref(), Some(WALK));

    // Two forms that first meet the rule in one count: the newest win's is promoted and the other
    // is not, though the other's wins are read last.
    let t = TempDir::new("app-promote-two-at-once").expect("temp");
    let app = open_app(&t);
    let (one, two) = (bare_project(&app, "One"), bare_project(&app, "Two"));
    for (project, run, walk, at) in [
        (&one, "ask-1", timeline, "2030-01-01 09:00:00"),
        (&one, "ask-2", timeline, "2030-01-02 09:00:00"),
        (&one, "ask-3", WALK, "2029-01-01 09:00:00"),
        (&one, "ask-4", WALK, "2029-01-02 09:00:00"),
        (&two, "ask-5", timeline, "2030-01-03 09:00:00"),
        (&two, "ask-6", WALK, "2029-01-03 09:00:00"),
    ] {
        seed_win_at(&app, &project.id, win(run, "answer"), walk, at);
    }
    let promoting = app.promote_wins().expect("counted");
    assert_eq!(promoting.promoted.len(), 1, "{promoting:#?}");
    assert_eq!(promoting.promoted[0].form.render(), timeline);
    assert_eq!(app.promote_wins().expect("counted"), Promoting::default());
    assert_eq!(states(&app).len(), 1);
}

/// S102, criterion 2: a deleted project's wins hold nothing up. Deleting it takes them out of what
/// is shared at once, the promotion resting on the wins left or withdrawn, saying why; and a count
/// holds every promotion to the wins that stand, however one stopped standing.
#[test]
fn a_deleted_projects_wins_hold_nothing_up() {
    let t = TempDir::new("app-promote-deleted").expect("temp");
    let app = open_app(&t);
    let (one, two, three, other) = (
        bare_project(&app, "One"),
        bare_project(&app, "Two"),
        bare_project(&app, "Three"),
        bare_project(&app, "Other"),
    );
    seed_win(&app, &one.id, win("ask-1", "answer"), WALK);
    seed_win(&app, &one.id, win("ask-2", "answer"), WALK);
    seed_win(&app, &two.id, win("ask-3", "answer"), WALK);
    seed_win(&app, &three.id, win("ask-4", "answer"), WALK);
    assert_eq!(app.promote_wins().expect("counted").promoted.len(), 1);

    // Three deleted: the form rests on the three wins left, and the record names Three no more.
    app.delete_project(&three.id).expect("deleted");
    let standing = app.promotions().expect("read").remove(0);
    assert_eq!(standing.state, PromotionState::Promoted);
    assert_eq!(standing.wins.len(), 3);
    assert!(standing.wins.iter().all(|w| w.project != three.id));
    // Two deleted: two wins in one project are left, and the form is withdrawn, saying why.
    app.delete_project(&two.id).expect("deleted");
    let all = app.promotions().expect("read");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].state, PromotionState::Withdrawn);
    assert_eq!(
        all[0].why.as_deref(),
        Some(
            "A project it was measured in was deleted, and the wins left are too few to share it."
        )
    );
    assert_eq!(learned(&app, &other.id), None);

    // A project that went without the app taking its wins out: the next count does.
    let t = TempDir::new("app-promote-recount").expect("temp");
    let app = open_app(&t);
    let promoted = seed_promotion(&app, "answer", WALK);
    let gone = promoted.wins.last().expect("a win").project.clone();
    app.person().delete_project(&gone).expect("deleted");
    assert_eq!(states(&app), [(promoted.id, PromotionState::Promoted)]);
    let promoting = app.promote_wins().expect("counted");
    assert_eq!(promoting.promoted, []);
    assert_eq!(promoting.withdrawn.len(), 1, "{promoting:#?}");
    assert_eq!(
        promoting.withdrawn[0].why.as_deref(),
        Some(
            "A win it was measured on no longer stands, and the wins left are too few to share it."
        )
    );
    assert_eq!(states(&app), [(promoted.id, PromotionState::Withdrawn)]);
}

/// S102, criterion 4: marking a project Private moves its saved replies out of the shared cache
/// whatever comes of taking its wins out of what is shared. With a promotion record that cannot be
/// read, the mark is refused saying so, and the project is Private with its replies in its own file.
#[tokio::test(flavor = "current_thread")]
async fn marking_a_project_private_moves_its_saved_replies_before_its_wins_are_taken_out() {
    let t = TempDir::new("app-private-order").expect("temp");
    let (_stub, app, entry, _routes) = demo(&t).await;
    seed_promotion(&app, "answer", WALK);
    app.person()
        .db()
        .exec("UPDATE promotion SET form = '{}'", &[])
        .expect("written");

    let refused = app
        .set_sharing(&entry.id, Sharing::Private)
        .expect_err("the record cannot be read");
    assert!(matches!(refused, AppError::Work(_)), "{refused:?}");
    let now = app
        .projects()
        .expect("list")
        .into_iter()
        .find(|p| p.id == entry.id)
        .expect("listed");
    assert!(now.private);
    // Its saved replies moved all the same: marked Shared again, they move back.
    let back = app.set_sharing(&entry.id, Sharing::Shared).expect("shared");
    assert!(back.moved + back.copied > 0, "{back:?}");
}

/// Arc N2's review: what a chosen version lost against the base is read on confirmed claims only.
/// A source behind a claim left open, its check not finished, is not counted as kept (S456).
#[test]
fn a_source_behind_an_open_claim_is_not_counted_as_kept() {
    let claim = |doc: &str, open: Option<&str>| crate::CitedClaim {
        text: format!("What {doc} says."),
        citations: vec![crate::Citation {
            number: 1,
            handle: String::new(),
            doc_id: doc.into(),
            document: format!("{doc}.md"),
            start: 0,
            end: 8,
            snippet: String::new(),
            place: None,
        }],
        support: None,
        open: open.map(str::to_string),
        references: Vec::new(),
    };
    let answer = |claims: Vec<crate::CitedClaim>| AnswerReport {
        coverage: Vec::new(),
        settings: None,
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: None,
        run: "ask-21".into(),
        question: QUESTION.into(),
        claims,
        caveats: Vec::new(),
        verified: true,
        supported: 1,
        unsupported: 0,
        verdict: String::new(),
        warnings: Vec::new(),
        reading: String::new(),
        routing: None,
        support: None,
    };
    let base = answer(vec![claim("a", None)]);
    let chosen = answer(vec![claim(
        "a",
        Some("Not checked against its sources: the check was stopped."),
    )]);
    use crate::improve::{confirmed_output_of, output_of};
    assert_eq!(
        cc_learning::lost_sources(&confirmed_output_of(&base), &confirmed_output_of(&chosen)),
        ["a.md"]
    );
    // The open claim is no failure either: learning's count of claims not backed leaves it out.
    assert_eq!(cc_learning::unsupported_in(&output_of(&chosen)), 0);
}
