//! Story S102: adoption and Go back (the Backlog's E15). A win is kept as a version of the project's
//! adopted harness with its evidence and the hashes around it, and Go back restores the one before.

use super::*;
use crate::improve::{Claim, Source};
use cc_store::testing::temp_project;

pub(crate) fn win(run: &str) -> Win {
    Win {
        run: run.to_string(),
        chosen_run: format!("{run}-improve-procedure"),
        editor: Editor::Procedure,
        kind: "answer".into(),
        seed: run.to_string(),
        label: "B".into(),
        pool: 3,
        reasons: vec![Reason {
            text: "Its lookup found the link its claims cite.".into(),
            steps: vec!["B:1".into()],
        }],
        because: vec![Because {
            path: "approach.md".into(),
            step: "S1".into(),
            note: "the plan chose where to start".into(),
        }],
        unsupported: 0,
        lost: Vec::new(),
        within_ceiling: true,
    }
}

fn hash(of: &str) -> String {
    hex::encode(Sha256::digest(of.as_bytes()))
}

pub(crate) fn new_version(layer: &Tree, path: &str, text: &str, run: &str) -> NewVersion {
    let edit = Edit::new().set(path, text);
    let layer = layer_with(layer, &edit);
    NewVersion {
        harness: hash(&format!("harness after {run}")),
        extends: hash(&format!("harness before {run}")),
        h0: hash("the module base"),
        evidence: win(run),
        edit,
        layer,
    }
}

/// S102, criterion 1: a win is adopted with the edit that won and its SHA-256, its evidence, the hash
/// of the base it extends and the version before it; the layer a run assembles is the current
/// version's. Go back restores the previous version, then what the project inherits, and is refused
/// when nothing is adopted. Nothing is deleted, and a win gone back from no longer stands.
#[test]
fn a_win_is_adopted_with_its_evidence_and_base_and_go_back_restores_the_previous_version() {
    let (_t, store) = temp_project("learning-adopt").expect("project");
    let adopted = Adopted::new(&store).expect("adopted");
    assert_eq!(adopted.current().expect("read"), None);
    assert_eq!(adopted.layer().expect("layer"), Layer::default());
    assert!(matches!(
        adopted.go_back(),
        Err(LearningError::NothingAdopted)
    ));

    let first = new_version(
        &Tree::default(),
        "approach.md",
        "Look a name up first.",
        "ask-1",
    );
    let v1 = adopted.adopt(&first).expect("adopted");
    assert_eq!(
        (v1.number, v1.previous, v1.state),
        (1, None, VersionState::Current)
    );
    assert_eq!(v1.edit, first.edit);
    assert_eq!(v1.sha256, edit_sha256(&first.edit));
    assert_eq!(v1.sha256.len(), 64);
    assert_eq!(
        v1.evidence,
        win("ask-1"),
        "its evidence: the runs and the selection"
    );
    assert_eq!(v1.extends, first.extends, "the hash of the base it extends");
    assert_eq!(v1.harness, first.harness);
    assert_eq!(v1.h0, first.h0);
    assert_eq!(adopted.current().expect("read"), Some(v1.clone()));
    assert_eq!(
        adopted.layer().expect("layer"),
        Layer {
            tree: first.layer.clone(),
            base: Some(first.h0.clone()),
        }
    );

    // A second win builds on the first: both paths are in its layer, and the first is the one before.
    let second = new_version(&first.layer, "tools.md", "resolve finds a name.", "ask-2");
    let v2 = adopted.adopt(&second).expect("adopted");
    assert_eq!(
        (v2.number, v2.previous, v2.state),
        (2, Some(1), VersionState::Current)
    );
    assert_eq!(v2.layer.get("approach.md"), Some("Look a name up first."));
    assert_eq!(v2.layer.get("tools.md"), Some("resolve finds a name."));
    assert_ne!(v2.sha256, v1.sha256);
    let numbers = |vs: &[Version]| vs.iter().map(|v| (v.number, v.state)).collect::<Vec<_>>();
    assert_eq!(
        numbers(&adopted.versions().expect("versions")),
        [(2, VersionState::Current), (1, VersionState::Earlier)]
    );
    assert_eq!(adopted.standing().expect("standing").len(), 2);

    // Go back: the previous version is the project's again, exactly as it was adopted.
    let back = adopted.go_back().expect("went back");
    assert_eq!(
        (back.from.number, back.from.state),
        (2, VersionState::SetAside)
    );
    let restored = back.to.expect("the previous version");
    assert_eq!(
        Version {
            state: VersionState::Earlier,
            ..restored.clone()
        },
        Version {
            state: VersionState::Earlier,
            ..v1.clone()
        }
    );
    assert_eq!(restored.state, VersionState::Current);
    assert_eq!(adopted.layer().expect("layer").tree, first.layer);
    assert_eq!(
        numbers(&adopted.versions().expect("versions")),
        [(2, VersionState::SetAside), (1, VersionState::Current)],
        "nothing is deleted"
    );
    assert_eq!(
        numbers(&adopted.standing().expect("standing")),
        [(1, VersionState::Current)],
        "a win gone back from no longer stands"
    );

    // A win after going back takes the next number, with the restored version before it.
    let third = new_version(&first.layer, "checks.md", "Check each date.", "ask-3");
    let v3 = adopted.adopt(&third).expect("adopted");
    assert_eq!((v3.number, v3.previous), (3, Some(1)));
    assert_eq!(
        v3.layer.get("tools.md"),
        None,
        "what was gone back from is not in it"
    );

    // Back, and back again: the project runs on what it inherits, and there is nothing left to go
    // back from.
    assert_eq!(
        adopted.go_back().expect("back").to.map(|v| v.number),
        Some(1)
    );
    assert_eq!(adopted.go_back().expect("back").to, None);
    assert_eq!(adopted.layer().expect("layer"), Layer::default());
    assert!(matches!(
        adopted.go_back(),
        Err(LearningError::NothingAdopted)
    ));
    assert_eq!(adopted.versions().expect("versions").len(), 3);
}

/// S102: an edit's removal takes a path out of the layer when the layer holds it; the edit's hash
/// tells a removal from a text.
#[test]
fn a_layer_takes_an_edit_and_an_edits_hash_tells_a_removal_from_a_text() {
    let layer: Tree = [("approach.md".to_string(), "Plan first.".to_string())]
        .into_iter()
        .collect();
    let edit = Edit::new()
        .remove("approach.md")
        .set("tools.md", "resolve finds a name.");
    let after = layer_with(&layer, &edit);
    assert_eq!(after.get("approach.md"), None);
    assert_eq!(after.get("tools.md"), Some("resolve finds a name."));
    assert_ne!(
        edit_sha256(&Edit::new().remove("approach.md")),
        edit_sha256(&Edit::new().set("approach.md", ""))
    );
    assert_eq!(edit_sha256(&edit), edit_sha256(&edit.clone()));
}

/// S102: what a chosen output lost against the first, and how many of its claims do not stand: what
/// a win's evidence keeps, and what makes it count above its project or not.
#[test]
fn a_win_counts_only_with_no_unsupported_claim_no_lost_recall_and_under_the_ceiling() {
    let source = |id: &str| Source {
        id: id.into(),
        name: format!("notes/{id}.md"),
    };
    let claim = |text: &str, ids: &[&str], supported: bool| Claim {
        text: text.into(),
        sources: ids.iter().map(|id| source(id)).collect(),
        supported,
    };
    let first = Output {
        claims: vec![
            claim("One.", &["d1", "d2"], true),
            claim("Two.", &["d3"], false),
        ],
        caveats: Vec::new(),
        unsupported: 0,
    };
    // The chosen output stands on d1 alone: d2 is lost; d3 was behind no supported claim.
    let chosen = Output {
        claims: vec![
            claim("One.", &["d1"], true),
            claim("Three.", &["d2"], false),
        ],
        caveats: vec!["notes/d2.md was left out.".into()],
        unsupported: 1,
    };
    assert_eq!(lost_sources(&first, &chosen), ["notes/d2.md"]);
    assert_eq!(lost_sources(&first, &first), Vec::<String>::new());
    assert_eq!(
        unsupported_in(&chosen),
        2,
        "one marked, one citing nothing shown"
    );
    assert_eq!(unsupported_in(&first), 1);

    assert!(win("ask-1").clean());
    for dirty in [
        Win {
            unsupported: 1,
            ..win("ask-1")
        },
        Win {
            lost: vec!["notes/d2.md".into()],
            ..win("ask-1")
        },
        Win {
            within_ceiling: false,
            ..win("ask-1")
        },
    ] {
        assert!(!dirty.clean(), "{dirty:?}");
    }
}
