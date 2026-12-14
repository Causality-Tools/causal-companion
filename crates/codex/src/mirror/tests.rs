//! Story S058 (the Backlog's E09): the Wiki's pages mirrored one way into a folder the person chose; a hand
//! edit there is named and never read back, and no chapter text reaches it.

use super::*;
use crate::{Page, Writer, gather_case_facts};
use cc_graph::{Graph, NewEdge, NewEvidence, NewNode, Reason};
use cc_store::testing::temp_project;

const WHEN: &str = "2026-11-11T01:02:03Z";

fn page(path: &str, title: &str, body: &str) -> Page {
    Page {
        path: path.into(),
        title: title.into(),
        description: format!("About \"{title}\"."),
        body_md: body.into(),
        written_by_run: "run_1".into(),
        as_of: "run_1".into(),
        ..Page::default()
    }
}

/// Every file under `dir`, by its path inside it, with what it holds.
fn files(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).expect("read dir") {
            let p = e.expect("entry").path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.push((
                    p.strip_prefix(dir).expect("under").display().to_string(),
                    std::fs::read_to_string(&p).expect("text"),
                ));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn a_projects_folder_name_keeps_its_name_and_id_and_drops_what_a_path_refuses() {
    assert_eq!(folder_name("Board review", "p1"), "Board review (p1)");
    assert_eq!(folder_name("a/b: c?", "p2"), "a-b- c- (p2)");
    assert_eq!(folder_name("  ..  ", "p3"), "p3");
}

#[test]
fn pages_are_written_with_front_matter_and_written_again_only_when_they_change() {
    let (t, store) = temp_project("mirror-write").expect("project");
    let root = t.path().join("folder");
    std::fs::create_dir(&root).expect("root");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada signed the memo.\n"),
        )
        .expect("write");
    codex
        .write(
            Writer::Answers,
            &page("answers/minutes.md", "Minutes", "The board met.\n"),
        )
        .expect("write");

    let first = codex.mirror_to(&root, "One (p1)").expect("mirrored");
    assert_eq!((first.written, first.unchanged, first.removed), (2, 0, 0));
    assert!(first.edited.is_empty());
    let dir = root.join("One (p1)");
    assert_eq!(first.dir, dir);
    assert_eq!(
        std::fs::read_to_string(dir.join("entities/ada.md")).expect("ada"),
        "---\ntitle: \"Ada\"\ndescription: \"About \\\"Ada\\\".\"\nas_of: \"run_1\"\n\
         written_by_run: \"run_1\"\nwritten_at: \"2026-11-11T01:02:03Z\"\n\
         mirror: \"A copy of the Wiki's page. Edits here are never read back.\"\n---\n\n\
         Ada signed the memo.\n"
    );
    // Nothing is left beside a file written through a rename.
    assert_eq!(
        files(&dir)
            .iter()
            .map(|(p, _)| p.as_str())
            .collect::<Vec<_>>(),
        ["answers/minutes.md", "entities/ada.md"]
    );

    // Unchanged pages are not written again; a changed one is; a page gone takes its file.
    let again = codex.mirror_to(&root, "One (p1)").expect("again");
    assert_eq!((again.written, again.unchanged, again.removed), (0, 2, 0));
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada signed it twice.\n"),
        )
        .expect("rewrite");
    codex.clear(Writer::Answers, &[]).expect("answers cleared");
    let third = codex.mirror_to(&root, "One (p1)").expect("third");
    assert_eq!((third.written, third.unchanged, third.removed), (1, 0, 1));
    assert!(
        std::fs::read_to_string(dir.join("entities/ada.md"))
            .expect("ada")
            .ends_with("Ada signed it twice.\n")
    );
    assert!(!dir.join("answers/minutes.md").exists());
}

#[test]
fn a_mirror_never_makes_the_folder_it_was_given() {
    let (t, store) = temp_project("mirror-gone").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(Writer::Wiki, &page("entities/ada.md", "Ada", "Ada."))
        .expect("write");
    let root = t.path().join("never-made");
    let err = codex.mirror_to(&root, "One (p1)").expect_err("gone");
    assert!(
        matches!(&err, CodexError::Mirror { folder, .. } if folder == &root.display().to_string())
    );
    assert!(
        cc_catalogue::Catalogued::entry(&err)
            .message
            .contains(&root.display().to_string())
    );
    assert!(!root.exists());
}

#[test]
fn a_hand_edit_is_named_left_as_made_and_never_read_back() {
    let (t, store) = temp_project("mirror-edit").expect("project");
    let root = t.path().join("folder");
    std::fs::create_dir(&root).expect("root");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(Writer::Wiki, &page("entities/ada.md", "Ada", "Ada signed."))
        .expect("write");
    codex
        .write(Writer::Wiki, &page("entities/bo.md", "Bo", "Bo agreed."))
        .expect("write");
    codex.mirror_to(&root, "One (p1)").expect("mirrored");
    let dir = root.join("One (p1)");

    // The person edits one file by hand and deletes the other.
    let edited = "---\ntitle: Ada\n---\n\nAda never signed anything.\n";
    std::fs::write(dir.join("entities/ada.md"), edited).expect("hand edit");
    std::fs::remove_file(dir.join("entities/bo.md")).expect("deleted");
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada.md", "Ada", "Ada signed twice."),
        )
        .expect("rewrite");

    let after = codex.mirror_to(&root, "One (p1)").expect("mirrored");
    assert_eq!(after.edited, ["entities/ada.md"]);
    // The edit is left as the person made it, and the deleted file is written again.
    assert_eq!(
        std::fs::read_to_string(dir.join("entities/ada.md")).expect("ada"),
        edited
    );
    assert!(dir.join("entities/bo.md").exists());
    assert_eq!(after.written, 1);
    // Never read back: the Wiki's page is as its writer left it, and its search knows no edit.
    let kept = codex.page("entities/ada.md").expect("page").expect("there");
    assert_eq!(kept.body_md, "Ada signed twice.");
    assert!(codex.search("never", 5).expect("search").is_empty());
    // It is said again at each mirror while the edit stands.
    assert_eq!(
        codex.mirror_to(&root, "One (p1)").expect("again").edited,
        ["entities/ada.md"]
    );

    // A file of the person's own that the mirror never wrote is not overwritten either.
    codex
        .write(Writer::Wiki, &page("entities/cy.md", "Cy", "Cy left."))
        .expect("write");
    std::fs::write(dir.join("entities/cy.md"), "mine").expect("theirs");
    let theirs = codex.mirror_to(&root, "One (p1)").expect("mirrored");
    assert_eq!(theirs.edited, ["entities/ada.md", "entities/cy.md"]);
    assert_eq!(
        std::fs::read_to_string(dir.join("entities/cy.md")).expect("cy"),
        "mine"
    );

    // A page gone whose file was edited keeps the file, named once, then the person's alone.
    codex.clear(Writer::Wiki, &[]).expect("cleared");
    let gone = codex.mirror_to(&root, "One (p1)").expect("mirrored");
    assert_eq!(gone.edited, ["entities/ada.md"]);
    assert_eq!(gone.removed, 1);
    assert!(dir.join("entities/ada.md").exists());
    assert!(!dir.join("entities/bo.md").exists());
    assert!(
        codex
            .mirror_to(&root, "One (p1)")
            .expect("after")
            .edited
            .is_empty()
    );
}

#[test]
fn only_page_rows_reach_the_folder_never_a_chapters_text() {
    let (t, store) = temp_project("mirror-chapters").expect("project");
    {
        let g = Graph::new(&store).expect("graph");
        let ada = g
            .add_node(NewNode::new("PERSON", "Ada Byron"))
            .expect("ada");
        let delay = g
            .add_node(
                NewNode::new("EVENT", "The delay")
                    .occurred_at("2026-03-01")
                    .with_evidence(NewEvidence {
                        doc_id: "d1".into(),
                        start: 0,
                        end: 9,
                        snippet: "The delay".into(),
                    }),
            )
            .expect("delay");
        g.add_edge(NewEdge {
            from: ada,
            kind: "DECIDED".into(),
            to: delay,
            reason: Reason::new("she signed the memo").expect("reason"),
            deterministic: false,
            evidence: vec![NewEvidence {
                doc_id: "d1".into(),
                start: 0,
                end: 26,
                snippet: "the parts came a week late".into(),
            }],
        })
        .expect("edge");
        g.sync_chapters().expect("sync");
    }
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let due = codex.digests_due().expect("due");
    codex
        .write_digest("map-1", &due[0], "Ada Byron decided the delay.", "a-model")
        .expect("digest");
    codex
        .write_index(&gather_case_facts(&store).expect("facts"), "map-1")
        .expect("index");
    let root = t.path().join("folder");
    std::fs::create_dir(&root).expect("root");
    codex.mirror_to(&root, "One (p1)").expect("mirrored");

    let text = Graph::new(&store)
        .expect("graph")
        .chapter_texts(&[])
        .expect("texts")
        .remove(0);
    assert!(text.body.contains("the parts came a week late"));
    let out = files(&root.join("One (p1)"));
    // The files are exactly the pages, and none holds a line of the chapter's text or its passage.
    assert_eq!(
        out.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(),
        codex
            .list()
            .expect("list")
            .iter()
            .map(|p| p.path.as_str())
            .collect::<Vec<_>>()
    );
    for (path, body) in &out {
        assert!(!body.contains("the parts came a week late"), "{path}");
        for line in text.body.lines().filter(|l| l.trim().len() > 3) {
            assert!(!body.contains(line), "{path} holds {line}");
        }
    }
}
