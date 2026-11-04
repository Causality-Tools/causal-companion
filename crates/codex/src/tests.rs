//! Stories S049–S051 (contract part): pages as rows, the retrieval seam and the case index.

use super::*;
use cc_store::testing::temp_project;

fn page(path: &str, title: &str, body: &str) -> Page {
    Page {
        path: path.into(),
        title: title.into(),
        description: format!("About {title}."),
        body_md: body.into(),
        written_by_run: "run_1".into(),
        as_of: "fp_abc".into(),
    }
}

#[test]
fn pages_are_written_read_listed_and_searched() {
    let (_t, store) = temp_project("codex").expect("project");
    let codex = Codex::new(&store).expect("codex");
    codex
        .write(&page(
            "entities/ada-byron.md",
            "Ada Byron",
            "Ada decided to delay the launch.",
        ))
        .expect("write");
    codex
        .write(&page(
            "sources/minutes.md",
            "Minutes",
            "The board met on 1 March.",
        ))
        .expect("write");
    let mut again = page("entities/ada-byron.md", "Ada Byron", "Ada signed the memo.");
    again.written_by_run = "run_2".into();
    codex.write(&again).expect("rewrite");

    assert_eq!(
        codex.page("entities/ada-byron.md").expect("page"),
        Some(again)
    );
    assert_eq!(codex.page("nothing.md").expect("none"), None);
    assert_eq!(
        codex
            .list()
            .expect("list")
            .iter()
            .map(|p| p.path.as_str())
            .collect::<Vec<_>>(),
        ["entities/ada-byron.md", "sources/minutes.md"]
    );
    let hits = codex.search("memo", 10).expect("search");
    assert_eq!(hits.len(), 1);
    assert!(hits[0].snippet.contains("[memo]"));
    assert!(codex.search("delay", 10).expect("old body gone").is_empty());
    assert!(codex.search("\"(", 10).expect("no syntax").is_empty());
}

#[test]
fn a_page_needs_a_good_path_and_its_fields() {
    let (_t, store) = temp_project("codex-refuse").expect("project");
    let codex = Codex::new(&store).expect("codex");
    for bad in ["/abs.md", "../up.md", "a//b.md", "no-extension", ""] {
        assert!(
            matches!(
                codex.write(&page(bad, "T", "b")),
                Err(CodexError::BadPath(_))
            ),
            "{bad}"
        );
    }
    let mut p = page("a.md", "T", "b");
    p.description = " ".into();
    assert!(matches!(
        codex.write(&p),
        Err(CodexError::EmptyField("description"))
    ));
    let e = CodexError::EmptyField("description").entry();
    assert_eq!(
        e.words(),
        "A page could not be saved because it had no description. The page was not saved. Report it with the run that wrote it."
    );
}

#[test]
fn the_case_index_is_built_from_rows_byte_stable_and_discloses_truncation() {
    let (_t, store) = temp_project("codex-index").expect("project");
    let codex = Codex::new(&store).expect("codex");
    codex
        .write(&page("entities/ada-byron.md", "Ada Byron", "x"))
        .expect("write");
    let facts = CaseFacts {
        brief: Some("What led to the delay?".into()),
        documents_listed: 30,
        documents_read: 3,
        not_read: (0..25)
            .map(|i| format!("scan{i:02}.pdf: .pdf files are not read yet"))
            .collect(),
        graph_nodes: Some(4),
        graph_edges: Some(3),
        latest_runs: vec![RunLine {
            kind: "map".into(),
            id: "run_1".into(),
            outcome: "finished".into(),
        }],
        ..CaseFacts::default()
    };
    let a = codex.index(&facts).expect("index");
    assert_eq!(
        a,
        codex.index(&facts).expect("again"),
        "the same rows give the same bytes"
    );
    assert!(a.contains("- Brief: What led to the delay?\n"));
    assert!(a.contains(
        "- Documents: 30 listed; 3 read, 0 read in part, 25 not read, 0 missing, 0 excluded.\n"
    ));
    assert!(a.contains("- Map: 4 things, 3 links.\n"));
    assert!(a.contains("- scan19.pdf"));
    assert!(!a.contains("- scan20.pdf"));
    assert!(a.contains("- … and 5 more, not shown.\n"));
    assert!(a.contains("### Never extracted\n\nEvery read document was extracted.\n"));
    assert!(a.contains("- `entities/ada-byron.md`: Ada Byron. About Ada Byron.\n"));
    assert!(a.contains("It is not evidence"));
    // Written as index.md, and never listed in itself.
    codex
        .write_index(&facts, "run_2", "fp_abc")
        .expect("write index");
    let again = codex.index(&facts).expect("index after");
    assert_eq!(a, again);
    assert_eq!(
        codex.page(INDEX_PATH).expect("page").map(|p| p.body_md),
        Some(a)
    );
}
