//! Stories S049–S051 (contract part): pages as rows, the retrieval seam and the Wiki's index.

use super::*;
use cc_store::testing::temp_project;

/// When the tests' pages are written, as a caller gives it.
const WHEN: &str = "2026-11-05T01:02:03Z";

fn page(path: &str, title: &str, body: &str) -> Page {
    Page {
        path: path.into(),
        title: title.into(),
        description: format!("About {title}."),
        body_md: body.into(),
        written_by_run: "run_1".into(),
        as_of: "fp_abc".into(),
        ..Page::default()
    }
}

#[test]
fn pages_are_written_read_listed_and_searched() {
    let (_t, store) = temp_project("codex").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let ada = page(
        "entities/ada-byron.md",
        "Ada Byron",
        "Ada decided to delay the launch.",
    );
    codex.write(Writer::Wiki, &ada).expect("write");
    let minutes = page("answers/minutes.md", "Minutes", "The board met on 1 March.");
    codex.write(Writer::Answers, &minutes).expect("write");
    let mut again = page("entities/ada-byron.md", "Ada Byron", "Ada signed the memo.");
    again.written_by_run = "run_2".into();
    codex.write(Writer::Wiki, &again).expect("rewrite");
    again.written_at = WHEN.into();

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
        ["answers/minutes.md", "entities/ada-byron.md"]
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
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    for bad in ["/abs.md", "../up.md", "a//b.md", "no-extension", ""] {
        assert!(
            matches!(
                codex.write(Writer::Wiki, &page(bad, "T", "b")),
                Err(CodexError::BadPath(_))
            ),
            "{bad}"
        );
    }
    let mut p = page("entities/a.md", "T", "b");
    p.description = " ".into();
    assert!(matches!(
        codex.write(Writer::Wiki, &p),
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
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada-byron.md", "Ada Byron", "x"),
        )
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
    codex.write_index(&facts, "run_2").expect("write index");
    let again = codex.index(&facts).expect("index after");
    assert_eq!(a, again);
    assert_eq!(
        codex.page(INDEX_PATH).expect("page").map(|p| p.body_md),
        Some(a)
    );
}

// ---- Slice 2: writers, pages from rows, the Wiki's index, staleness, blocks ----

use cc_graph::{NewEdge, NewEvidence, NewNode, Reason};
use cc_store::testing::TempDir;
use std::path::Path;

fn put(root: &Path, rel: &str, text: &[u8]) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().expect("parent")).expect("dirs");
    std::fs::write(p, text).expect("write");
}

/// A mapped project: a Markdown memo with a date line, and a file no parser reads.
fn mapped(name: &str) -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new(&format!("{name}-folder")).expect("folder");
    put(
        folder.path(),
        "notes/memo.md",
        b"# Memo\n\nAda Byron decided to delay the launch.\n",
    );
    put(folder.path(), "bad.txt", &[0xff, 0xfe, 0x00, 0x41]);
    let (dir, store) = temp_project(name).expect("project");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");
    (folder, dir, store)
}

#[test]
fn each_writer_writes_and_clears_only_its_own_pages() {
    assert!(Writer::Sources.owns("documents/doc_1/source.md"));
    assert!(!Writer::Sources.owns("documents/doc_1/extraction.md"));
    assert!(!Writer::Sources.owns("documents/a/b/source.md"));
    assert!(!Writer::Sources.owns("documents//source.md"));
    assert!(Writer::Extraction.owns("documents/doc_1/extraction.md"));
    assert!(Writer::Index.owns("index.md"));
    assert!(!Writer::Wiki.owns("index.md"));
    assert!(Writer::Wiki.owns("entities/ada.md"));
    assert!(Writer::Wiki.owns("overview.md"));
    assert!(!Writer::Answers.owns("answers/"));

    let (_t, store) = temp_project("codex-writers").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let e = codex
        .write(Writer::Sources, &page("entities/ada.md", "Ada", "x"))
        .expect_err("not its page");
    assert!(matches!(e, CodexError::NotYours { .. }));
    assert_eq!(e.entry().problem, "codex/not-yours");
    assert_eq!(
        e.entry().words(),
        "A page could not be saved at entities/ada.md: the source page writer writes only its own pages. \
         The page was not saved. Report it with the run that wrote it."
    );
    assert!(codex.page("entities/ada.md").expect("read").is_none());

    codex
        .write(Writer::Wiki, &page("entities/ada.md", "Ada", "x"))
        .expect("wiki");
    for id in ["doc_a", "doc_b"] {
        codex
            .write(
                Writer::Sources,
                &page(&format!("documents/{id}/source.md"), id, "x"),
            )
            .expect("source");
    }
    let kept = vec!["documents/doc_a/source.md".to_string()];
    assert_eq!(codex.clear(Writer::Sources, &kept).expect("clear"), 1);
    assert_eq!(
        codex
            .list()
            .expect("list")
            .iter()
            .map(|p| p.path.as_str())
            .collect::<Vec<_>>(),
        ["documents/doc_a/source.md", "entities/ada.md"],
        "the wiki's page is never the source writer's to delete"
    );
}

#[test]
fn source_and_extraction_pages_are_written_from_rows_and_an_unreadable_file_gets_one() {
    let (_f, _t, store) = mapped("codex-sources");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let rows = gather_sources(&store).expect("rows");
    assert_eq!(codex.write_sources("run_map", &rows).expect("write"), 2);
    let memo = cc_ingest::doc_id("notes/memo.md");
    let page = codex
        .page(&format!("documents/{memo}/source.md"))
        .expect("read")
        .expect("page");
    assert_eq!(page.title, "notes/memo.md");
    assert_eq!(page.written_by_run, "run_map");
    assert_eq!(page.basis, Basis::DocumentAlone(memo.clone()));
    assert_eq!(page.stale, None);
    assert_eq!(
        page.body_md,
        "# notes/memo.md\n\n- Kind: a .md file.\n- Date: none stated.\n\
         - Size: 47 characters of text, 1 page.\n- Read: in full.\n\n## Taken into the map\n\n\
         Nothing yet: no node or link in the map cites it.\n"
    );
    let bad = codex
        .page(&format!(
            "documents/{}/source.md",
            cc_ingest::doc_id("bad.txt")
        ))
        .expect("read")
        .expect("an unreadable file still has its page");
    assert!(
        bad.body_md
            .contains("- Size: no text was read.\n- Read: not read, because "),
        "{}",
        bad.body_md
    );
    assert!(bad.body_md.contains("Nothing: it was not read.\n"));

    let mut dropped = std::collections::BTreeMap::new();
    dropped.insert("quote_not_found".to_string(), 2);
    dropped.insert("type_not_allowed".to_string(), 1);
    let row = ExtractionRow {
        doc_id: memo.clone(),
        path: "notes/memo.md".into(),
        nodes_written: 2,
        links_written: 1,
        dropped,
    };
    codex
        .write_extraction("run_x", std::slice::from_ref(&row))
        .expect("extraction");
    let page = codex
        .page(&format!("documents/{memo}/extraction.md"))
        .expect("read")
        .expect("page");
    assert_eq!(
        page.body_md,
        "# What was taken from notes/memo.md\n\n- Written to the map: 2 nodes and 1 link.\n\
         - Dropped: 3 items, by reason:\n  - quote not found: 2\n  - type not allowed: 1\n"
    );
    assert_eq!(page.written_by_run, "run_x");
}

/// S152: a Word file with a table nested more than two deep says on its source page that it was flattened.
#[test]
fn a_source_page_counts_the_tables_read_flattened() {
    let folder = TempDir::new("codex-nested-folder").expect("folder");
    put(
        folder.path(),
        "partners.docx",
        include_bytes!("../../../samples/docx/nested-tables.docx"),
    );
    let (_t, store) = temp_project("codex-nested").expect("project");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let rows = gather_sources(&store).expect("rows");
    codex.write_sources("run_map", &rows).expect("write");
    let page = codex
        .page(&format!(
            "documents/{}/source.md",
            cc_ingest::doc_id("partners.docx")
        ))
        .expect("read")
        .expect("page");
    assert!(
        page.body_md.contains(
            "- Read: in full.\n- Note: 1 table nested more than two deep is read flattened into its cell.\n"
        ),
        "{}",
        page.body_md
    );
}

/// S042: a cap reached is recorded on the document's source page, in its own words.
#[test]
fn a_cap_reached_is_recorded_on_the_source_page() {
    let folder = TempDir::new("codex-cap-folder").expect("folder");
    put(
        folder.path(),
        "long.txt",
        "a line of text\n".repeat(70_000).as_bytes(),
    );
    let (_t, store) = temp_project("codex-cap").expect("project");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let rows = gather_sources(&store).expect("rows");
    codex.write_sources("run_map", &rows).expect("write");
    let page = codex
        .page(&format!(
            "documents/{}/source.md",
            cc_ingest::doc_id("long.txt")
        ))
        .expect("read")
        .expect("page");
    assert!(
        page.body_md.contains(
            "- Read: in part, because the file has 1050000 characters and the first 1000000 were read.\n"
        ),
        "{}",
        page.body_md
    );
}

/// S128: the Wiki's index shows the whole project's summary.
#[test]
fn the_case_index_shows_the_whole_projects_summary() {
    let (_f, _t, store) = mapped("codex-index-summary");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let facts = CaseFacts {
        summary: vec![
            "The opening moved to May.".into(),
            "The Director decided it.".into(),
        ],
        ..gather_case_facts(&store).expect("facts")
    };
    let index = codex.index(&facts).expect("index");
    assert!(
        index.contains("- What the project says, in brief: The opening moved to May. The Director decided it.\n"),
        "{}",
        index
    );
    let none = codex
        .index(&gather_case_facts(&store).expect("facts"))
        .expect("index");
    assert!(!none.contains("What the project says"));
}

#[test]
fn the_case_index_gathers_rows_and_the_same_rows_give_the_same_bytes() {
    let (_f, _t, store) = mapped("codex-case-index");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let facts = CaseFacts {
        brief: Some("What led to the delay?".into()),
        ..gather_case_facts(&store).expect("facts")
    };
    assert_eq!(facts.documents_listed, 2);
    assert_eq!(facts.documents_read, 1);
    assert_eq!(facts.not_read.len(), 1);
    assert!(facts.not_read[0].starts_with("bad.txt: "));
    assert_eq!(facts.never_extracted, ["notes/memo.md"]);
    assert_eq!(facts.graph_nodes, None, "an empty map has not been built");

    let first = codex.write_index(&facts, "run_1").expect("index");
    assert!(
        first
            .body_md
            .contains("### Never extracted\n\n- notes/memo.md\n")
    );
    assert!(first.body_md.contains("### Chapters\n\nNo chapters yet"));
    assert!(
        first
            .body_md
            .contains("- The map has not been built yet.\n")
    );
    // A run that only answers leaves the same rows, so the index is untouched: same bytes, first stamp.
    let again = codex
        .write_index(&gather_and(&store, &facts), "run_2")
        .expect("again");
    assert_eq!(again.body_md, first.body_md);
    assert_eq!(again.written_by_run, "run_1");
    assert_eq!(
        codex.page(INDEX_PATH).expect("read").expect("page").stale,
        None
    );
}

/// Arc F2's review: a document the fast map carded is in the map, so the index never tells a run it
/// was never extracted; and the cards are one line of the index's pages, before the others, so a
/// large folder's cards never crowd the overview out of it.
#[test]
fn a_carded_document_is_in_the_map_and_its_card_is_one_line_of_the_index() {
    let (_f, _t, store) = mapped("codex-carded");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let memo = cc_ingest::documents(&store)
        .expect("documents")
        .into_iter()
        .find(|d| d.path == "notes/memo.md")
        .expect("the memo")
        .id;
    let card = page(&card_path(&memo), "The memo", "Its card.");
    codex.write(Writer::Cards, &card).expect("card");
    let overview = page("overview.md", "Overview", "The folder.");
    codex.write(Writer::Wiki, &overview).expect("overview");
    let facts = gather_case_facts(&store).expect("facts");
    assert!(
        facts.never_extracted.is_empty(),
        "{:?}",
        facts.never_extracted
    );
    let index = codex.index(&facts).expect("index");
    assert!(
        index.contains(
            "### Wiki pages\n\n- `documents/<document id>/card.md`: each document's card, 1 in all.\n- `overview.md`: Overview."
        ),
        "{index}"
    );
    assert!(!index.contains(&card_path(&memo)), "{index}");
}

fn gather_and(store: &ProjectStore, facts: &CaseFacts) -> CaseFacts {
    CaseFacts {
        brief: facts.brief.clone(),
        ..gather_case_facts(store).expect("facts")
    }
}

/// S327: the list of every page reads the map once for all the documents; each page's mark there is
/// the mark the page has read alone, whatever it was written from.
fn the_list_marks_each_page_as_the_page_read_alone(codex: &Codex<'_>) {
    let listed = codex.list().expect("list");
    assert!(!listed.is_empty());
    for p in listed {
        let alone = codex.page(&p.path).expect("read").expect("page").stale;
        assert_eq!(p.stale, alone, "{}", p.path);
    }
}

#[test]
fn a_page_is_stale_when_the_rows_it_was_written_from_change() {
    let (folder, _t, store) = mapped("codex-stale");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let mut p = page("entities/ada.md", "Ada", "x");
    p.basis = Basis::Graph;
    codex.write(Writer::Wiki, &p).expect("write");
    codex
        .write_sources("run_map", &gather_sources(&store).expect("rows"))
        .expect("sources");
    let facts = gather_case_facts(&store).expect("facts");
    codex.write_index(&facts, "run_1").expect("index");
    let memo_page = format!("documents/{}/source.md", cc_ingest::doc_id("notes/memo.md"));
    assert!(
        codex
            .list()
            .expect("list")
            .iter()
            .all(|p| p.stale.is_none())
    );

    // The map changes, though nothing in it cites a document: the graph page and the index go stale,
    // the source pages stay current.
    let bad_page = format!("documents/{}/source.md", cc_ingest::doc_id("bad.txt"));
    Graph::new(&store)
        .expect("graph")
        .add_node(NewNode::new("PERSON", "Ada Byron"))
        .expect("node");
    let read = codex.page("entities/ada.md").expect("read").expect("page");
    assert_eq!(
        read.stale.as_deref(),
        Some("The map has changed since this page was written.")
    );
    let listed = codex.list().expect("list");
    let stale = |path: &str| {
        listed
            .iter()
            .find(|p| p.path == path)
            .and_then(|p| p.stale.clone())
    };
    assert_eq!(stale(&memo_page), None);
    assert_eq!(stale(&bad_page), None);
    assert_eq!(
        stale(INDEX_PATH).as_deref(),
        Some("The project's documents, map or pages have changed since this index was built.")
    );
    // A node that cites the memo makes the memo's page stale, and only the memo's.
    let memo = cc_ingest::doc_id("notes/memo.md");
    Graph::new(&store)
        .expect("graph")
        .add_node(
            NewNode::new("EVENT", "Launch delay").with_evidence(NewEvidence {
                doc_id: memo.clone(),
                start: 8,
                end: 17,
                snippet: "Ada Byron".into(),
            }),
        )
        .expect("node");
    let listed = codex.list().expect("list");
    let stale = |path: &str| {
        listed
            .iter()
            .find(|p| p.path == path)
            .and_then(|p| p.stale.clone())
    };
    assert_eq!(
        stale(&memo_page).as_deref(),
        Some(
            "Its document, or what the map took from it, has changed since this page was written."
        )
    );
    assert_eq!(
        stale(&bad_page),
        None,
        "another document's change leaves it current"
    );
    the_list_marks_each_page_as_the_page_read_alone(&codex);
    // Rewritten from the rows now, each is current again.
    codex.write(Writer::Wiki, &p).expect("rewrite");
    assert_eq!(
        codex
            .page("entities/ada.md")
            .expect("read")
            .expect("page")
            .stale,
        None
    );
    // Two events joined as the same, the join citing the memo: a map joins them afresh each time, so
    // the memo's page stays current (round 2's look: a later map opened on a wall of "out of date").
    let g = Graph::new(&store).expect("graph");
    let at = |label: &str| {
        g.add_node(NewNode::new("EVENT", label).with_evidence(NewEvidence {
            doc_id: memo.clone(),
            start: 0,
            end: 4,
            snippet: "Ada Byron".into(),
        }))
        .expect("node")
    };
    let (one, two) = (at("Launch slip"), at("Launch moved"));
    codex
        .write_sources("run_map", &gather_sources(&store).expect("rows"))
        .expect("sources again");
    let listed = codex.list().expect("list");
    assert_eq!(
        listed
            .iter()
            .find(|p| p.path == memo_page)
            .and_then(|p| p.stale.clone()),
        None
    );
    g.add_edge(NewEdge {
        from: one.clone(),
        kind: "SAME_AS".into(),
        to: two.clone(),
        reason: Reason::new("the same launch").expect("reason"),
        deterministic: false,
        evidence: vec![NewEvidence {
            doc_id: memo.clone(),
            start: 0,
            end: 4,
            snippet: "Ada Byron".into(),
        }],
    })
    .expect("join");
    let listed = codex.list().expect("list");
    assert_eq!(
        listed
            .iter()
            .find(|p| p.path == memo_page)
            .and_then(|p| p.stale.clone()),
        None,
        "a join is not the document's own"
    );
    // S300: a link the memo gives the map, then another document reading the same link later in the
    // same map. What the memo alone gives is unmoved, so its page, written as soon as it was read,
    // stays current; a page judged the old way, on all that cites the document, would not.
    let cite = |doc: &str| NewEvidence {
        doc_id: doc.to_string(),
        start: 0,
        end: 4,
        snippet: "Ada Byron".into(),
    };
    let link = |doc: &str| NewEdge {
        from: one.clone(),
        kind: "PRECEDED".into(),
        to: two.clone(),
        reason: Reason::new("the slip came first").expect("reason"),
        deterministic: false,
        evidence: vec![cite(doc)],
    };
    g.add_edge(link(&memo)).expect("link");
    codex
        .write_sources("run_map", &gather_sources(&store).expect("rows"))
        .expect("sources again");
    let mut old = codex.page(&memo_page).expect("read").expect("page");
    old.path = "documents/old-way/source.md".into();
    old.basis = Basis::Document(memo.clone());
    codex.write(Writer::Sources, &old).expect("old way");
    let stale_of = |path: &str| codex.page(path).expect("read").expect("page").stale;
    assert_eq!((stale_of(&memo_page), stale_of(&old.path)), (None, None));
    g.add_edge(link(&cc_ingest::doc_id("bad.txt")))
        .expect("the same link, read again");
    assert_eq!(stale_of(&memo_page), None, "another document's reading");
    assert!(stale_of(&old.path).is_some(), "the old basis moved with it");
    // Both bases, one current and one out of date, read the same from the list (S327).
    the_list_marks_each_page_as_the_page_read_alone(&codex);
    codex
        .clear_sources(std::slice::from_ref(&memo_page))
        .expect("cleared");

    // The document itself goes: its source page says so.
    std::fs::remove_file(folder.path().join("notes/memo.md")).expect("remove");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("remap");
    let read = codex.page(&memo_page).expect("read").expect("page");
    assert!(
        read.stale.is_some(),
        "a document that changed state makes its page stale"
    );
}

#[test]
fn a_body_becomes_typed_blocks_and_never_html() {
    let md = "# Title\n\nA *short* paragraph\nover two lines with `code`.\n\n## Part\n\n\
              - first [link](https://example.org)\n- second\n\n> a quote\n\n```\nfn x() {}\n```\n\n\
              <script>alert(1)</script>\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    assert_eq!(
        blocks(md),
        [
            Block::Heading {
                level: 1,
                text: "Title".into()
            },
            Block::Paragraph {
                text: "A short paragraph over two lines with code.".into()
            },
            Block::Heading {
                level: 2,
                text: "Part".into()
            },
            Block::ListItem {
                text: "first link".into()
            },
            Block::ListItem {
                text: "second".into()
            },
            Block::Quote {
                text: "a quote".into()
            },
            Block::Code {
                text: "fn x() {}".into()
            },
            Block::Paragraph {
                text: "a | b".into()
            },
            Block::Paragraph {
                text: "1 | 2".into()
            },
        ]
    );
    assert!(blocks("").is_empty());
}

#[test]
fn a_source_page_lists_what_its_document_supports_within_its_budget() {
    let (_f, _t, store) = mapped("codex-supports");
    let memo = cc_ingest::doc_id("notes/memo.md");
    let quote = |start: usize, end: usize, snippet: &str| NewEvidence {
        doc_id: memo.clone(),
        start,
        end,
        snippet: snippet.into(),
    };
    let g = Graph::new(&store).expect("graph");
    let ada = g
        .add_node(NewNode::new("PERSON", "Ada Byron").with_evidence(quote(8, 17, "Ada Byron")))
        .expect("node");
    let delay = g
        .add_node(
            NewNode::new("EVENT", "Launch delay")
                .occurred_at("2026-03-14")
                .with_evidence(quote(30, 46, "delay the launch")),
        )
        .expect("node");
    g.add_edge(NewEdge {
        from: ada,
        kind: "DECIDED".into(),
        to: delay,
        reason: Reason::new("The memo says\nshe decided it").expect("reason"),
        deterministic: false,
        evidence: vec![quote(8, 46, "Ada Byron decided to delay the launch")],
    })
    .expect("edge");
    for i in 0..22 {
        g.add_node(
            NewNode::new("TASK", format!("Task {i:02}")).with_evidence(quote(8, 17, "Ada Byron")),
        )
        .expect("node");
    }
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write_sources("run_map", &gather_sources(&store).expect("rows"))
        .expect("sources");
    let body = codex
        .page(&format!("documents/{memo}/source.md"))
        .expect("read")
        .expect("page")
        .body_md;
    assert!(
        body.contains(
            "- 24 nodes:\n  - Launch delay (EVENT), 2026-03-14\n  - Ada Byron (PERSON)\n"
        ),
        "{body}"
    );
    assert!(body.contains("  - … and 4 more, not shown.\n"), "{body}");
    assert!(
        body.ends_with(
            "- 1 link:\n  - Ada Byron -DECIDED-> Launch delay: The memo says she decided it\n"
        ),
        "{body}"
    );
    let bad = codex
        .page(&format!(
            "documents/{}/source.md",
            cc_ingest::doc_id("bad.txt")
        ))
        .expect("read")
        .expect("page");
    assert!(
        bad.body_md.ends_with("Nothing: it was not read.\n"),
        "{}",
        bad.body_md
    );
}

#[test]
fn a_page_carries_when_it_was_written_apart_from_its_mark() {
    let (_t, store) = temp_project("codex").expect("project");
    let reader = Codex::new(&store).expect("codex");
    let e = reader
        .write(Writer::Wiki, &page("entities/a.md", "A", "a"))
        .expect_err("no time");
    assert_eq!(
        e.entry().words(),
        "A page could not be saved because it had no written-at time. The page was not saved. Report it with the run that wrote it."
    );

    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(Writer::Wiki, &page("entities/a.md", "A", "a"))
        .expect("write");
    let read = codex.page("entities/a.md").expect("read").expect("page");
    assert_eq!(read.written_at, WHEN);
    assert_eq!(read.as_of, "fp_abc", "the mark is kept under its own name");
    assert_eq!(codex.list().expect("list")[0].written_at, WHEN);

    let later = Codex::new(&store)
        .expect("codex")
        .at("2026-11-06T09:00:00Z");
    later
        .write(Writer::Wiki, &page("entities/a.md", "A", "a, again"))
        .expect("rewrite");
    assert_eq!(
        later
            .page("entities/a.md")
            .expect("read")
            .expect("page")
            .written_at,
        "2026-11-06T09:00:00Z"
    );
}

#[test]
fn a_page_written_before_the_caller_gave_the_time_reads_as_iso_8601() {
    let (_t, store) = temp_project("codex").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write(Writer::Wiki, &page("entities/a.md", "A", "a"))
        .expect("write");
    store
        .db()
        .exec(
            "UPDATE codex_page SET written_at = '2026-11-04 23:59:01'",
            &[],
        )
        .expect("old row");
    let read = codex.page("entities/a.md").expect("read").expect("page");
    assert_eq!(read.written_at, "2026-11-04T23:59:01Z");
}

/// S062: a fenced diagram is a block of its own, with its language and source; other code stays code.
#[test]
fn a_diagram_in_a_page_is_a_block_of_its_own() {
    let b = crate::blocks(
        "Before.\n\n```mermaid\ngraph TD\n  A --> B\n```\n\n```rust\nfn main() {}\n```\n",
    );
    assert_eq!(
        b,
        [
            crate::Block::Paragraph {
                text: "Before.".into()
            },
            crate::Block::Diagram {
                kind: "mermaid".into(),
                source: "graph TD\n  A --> B".into()
            },
            crate::Block::Code {
                text: "fn main() {}".into()
            },
        ]
    );
}

// ---- S098: the project's harness page, from rows ----

/// Several runs' rows: lookups behind supported claims, names that did not resolve, a name no cited
/// source mentions and dropped claims.
fn harness_rows() -> HarnessRows {
    let mut rows = HarnessRows::default();
    let answer = rows.tasks.entry("answer".into()).or_default();
    answer.insert("stopped".into(), 1);
    answer.insert("delivered".into(), 2);
    rows.tasks
        .entry("research".into())
        .or_default()
        .insert("over_budget".into(), 1);
    rows.unfinished = 1;
    rows.routed.insert(
        "System One read the task as research, without choosing".into(),
        1,
    );
    rows.routed
        .insert("System One read the task as answer and chose it".into(), 2);
    rows.reads.insert(
        "search_passages".into(),
        ToolReads {
            lookups: 3,
            behind: 2,
            cited: 4,
        },
    );
    rows.reads.insert(
        "find_name".into(),
        ToolReads {
            lookups: 1,
            behind: 0,
            cited: 0,
        },
    );
    rows.cited_from_start = 5;
    rows.behind = vec![
        ReadBehind {
            run: "ask-1".into(),
            step: 3,
            tool: "search_passages".into(),
            args: r#"{"query":"the  launch\ndate"}"#.into(),
            why: "find when it launched.".into(),
            showed: 5,
            cited: 1,
        },
        ReadBehind {
            run: "ask-2".into(),
            step: 4,
            tool: "search_passages".into(),
            args: r#"{"query":"who signed"}"#.into(),
            why: "find who signed it".into(),
            showed: 3,
            cited: 3,
        },
    ];
    rows.unresolved.insert("Mina Okoro".into(), 2);
    rows.unresolved.insert("Ada Byron".into(), 1);
    rows.unmentioned.insert("Tomas Brandt".into(), 1);
    rows.dropped = vec![
        DroppedClaim {
            run: "ask-1".into(),
            claim: "The launch slipped to March.".into(),
            why: "it cited nothing".into(),
        },
        DroppedClaim {
            run: "ask-2".into(),
            claim: "The board signed it.".into(),
            why: "it cited a source the run was never shown".into(),
        },
    ];
    rows
}

/// S098: the harness page lists the tasks by kind, the reads behind supported claims, the unresolved
/// names and the dropped claims, each from its rows, sorted or newest first; and, apart from the names
/// that did not resolve, the names no cited source mentions.
#[test]
fn the_harness_page_lists_tasks_reads_unresolved_names_and_dropped_claims() {
    let body = harness_body(&harness_rows());
    for words in [
        "# How the harness has worked here\n",
        "\n## Tasks by kind\n\n- answer: 3 runs (2 delivered, 1 stopped).\n- research: 1 run (1 over budget).\n\
         - No ending was recorded for 1 run: stopped with the app, or still running.\n",
        "\n### What chose how to work\n\n- System One read the task as answer and chose it: 2 runs.\n\
         - System One read the task as research, without choosing: 1 run.\n",
        "\n## Reads behind supported claims\n",
        "- find_name: 0 of 1 lookup behind a supported claim.\n\
         - search_passages: 2 of 3 lookups behind a supported claim; 4 things shown are cited.\n\
         - Cited from what a run was shown at its start, by no lookup: 5 things.\n",
        "\n### The lookups behind them, newest first\n\n\
         - `ask-2` step 4, search_passages {\"query\":\"who signed\"}: 3 of the 3 things it showed are cited. Why: find who signed it.\n\
         - `ask-1` step 3, search_passages {\"query\":\"the launch\\ndate\"}: 1 of the 5 things it showed is cited. Why: find when it launched.\n",
        "\n## Unresolved names\n\nNames a run looked up in the map that matched nothing there.\n\n\
         - Ada Byron: 1 run.\n- Mina Okoro: 2 runs.\n",
        "\n## Names no cited source mentions\n\nNames a claim that stood used, though none of the sources it \
         cites mentions them.\n\n- Tomas Brandt: 1 run.\n",
        "\n## Dropped claims\n",
        "- `ask-2`: The board signed it. (it cited a source the run was never shown).\n\
         - `ask-1`: The launch slipped to March. (it cited nothing).\n",
    ] {
        assert!(body.contains(words), "missing {words:?} in:\n{body}");
    }
    // Runs whose steps do not say which lookup showed what are said, only when there are any.
    assert!(!body.contains("Not counted here"), "{body}");
    let older = harness_body(&HarnessRows {
        reads_not_kept: 2,
        ..harness_rows()
    });
    assert!(
        older.contains(
            "- Cited from what a run was shown at its start, by no lookup: 5 things.\n\
             - Not counted here: 2 runs, whose steps do not say which lookup showed what.\n"
        ),
        "{older}"
    );

    // With no rows, every section says so and none is left out.
    let empty = harness_body(&HarnessRows::default());
    for words in [
        "## Tasks by kind\n\nNo run has been recorded yet.\n",
        "### What chose how to work\n\nNothing chose: each run worked as the kind it was given.\n",
        "## Reads behind supported claims\n",
        "No run has looked anything up yet.\n",
        "No lookup has shown something a supported claim cites.\n",
        "## Unresolved names\n\nNames a run looked up in the map that matched nothing there.\n\nNone.\n",
        "cites mentions them.\n\nNone.\n",
        "first.\n\nNone.\n",
    ] {
        assert!(empty.contains(words), "missing {words:?} in:\n{empty}");
    }
}

/// S098: the same rows give the same bytes, whatever order they were gathered in and whenever the page
/// is written; a list past its budget says how many it left out, and a long claim says it is cut.
#[test]
fn the_same_harness_rows_give_the_same_bytes() {
    let rows = harness_rows();
    let body = harness_body(&rows);
    assert_eq!(body, harness_body(&rows.clone()));
    // Gathered in another order: the maps are sorted, so the bytes are the same.
    let mut other = HarnessRows {
        unfinished: rows.unfinished,
        cited_from_start: rows.cited_from_start,
        behind: rows.behind.clone(),
        dropped: rows.dropped.clone(),
        ..HarnessRows::default()
    };
    for (kind, endings) in rows.tasks.iter().rev() {
        for (ending, n) in endings.iter().rev() {
            other
                .tasks
                .entry(kind.clone())
                .or_default()
                .insert(ending.clone(), *n);
        }
    }
    for (k, n) in rows.routed.iter().rev() {
        other.routed.insert(k.clone(), *n);
    }
    for (k, r) in rows.reads.iter().rev() {
        other.reads.insert(k.clone(), *r);
    }
    for (k, n) in rows.unresolved.iter().rev() {
        other.unresolved.insert(k.clone(), *n);
    }
    for (k, n) in rows.unmentioned.iter().rev() {
        other.unmentioned.insert(k.clone(), *n);
    }
    assert_eq!(body, harness_body(&other));

    // Written at two different times by two runs, the page holds the same bytes, and the second
    // write leaves the first as it was.
    let (_t, store) = temp_project("codex-harness").expect("project");
    let first = Codex::new(&store)
        .expect("codex")
        .at(WHEN)
        .write_harness(&rows, "ask-2")
        .expect("written");
    assert_eq!(first.path, HARNESS_PATH);
    assert_eq!(first.body_md, body);
    let again = Codex::new(&store)
        .expect("codex")
        .at("2026-11-06T09:00:00Z")
        .write_harness(&rows, "ask-3")
        .expect("written again");
    assert_eq!(again.body_md, body);
    assert_eq!(again.written_by_run, "ask-2", "left as it was");
    assert_eq!(again.written_at, WHEN);
    assert!(!body.contains("2026-"), "no clock in the body");
    // Other rows give other bytes, written by the run that changed them.
    let mut more = rows.clone();
    more.cited_from_start += 1;
    let changed = Codex::new(&store)
        .expect("codex")
        .at("2026-11-06T09:00:00Z")
        .write_harness(&more, "ask-3")
        .expect("rewritten");
    assert_ne!(changed.body_md, body);
    assert_eq!(
        Codex::new(&store)
            .expect("codex")
            .page(HARNESS_PATH)
            .expect("page")
            .map(|p| (p.written_by_run, p.stale)),
        Some(("ask-3".to_string(), None)),
        "never stale by rows: it is rebuilt after every run"
    );

    // Budgets: a list stops at its budget and says so; a long claim is cut with a mark.
    let mut many = HarnessRows::default();
    for i in 0..SECTION_BUDGET + 3 {
        many.dropped.push(DroppedClaim {
            run: format!("ask-{i:02}"),
            claim: if i == SECTION_BUDGET + 2 {
                "word ".repeat(100)
            } else {
                format!("Claim {i:02}.")
            },
            why: "it cited nothing".into(),
        });
    }
    let capped = harness_body(&many);
    assert!(capped.contains("- … and 3 more, not shown.\n"), "{capped}");
    assert!(
        capped.contains("- `ask-03`: Claim 03. (it cited nothing).\n"),
        "{capped}"
    );
    assert!(!capped.contains("Claim 02."), "the oldest are left out");
    let newest = capped
        .lines()
        .find(|l| l.starts_with("- `ask-22`"))
        .expect("the newest first");
    assert!(newest.ends_with("word … (it cited nothing)."), "{newest}");
    assert!(newest.chars().count() < 300);
}

/// S098: the harness's own pages are its record for the person: only the harness writer writes them,
/// and the Wiki's index neither lists them nor goes stale when one is written.
#[test]
fn the_case_index_leaves_the_harness_pages_out() {
    assert!(Writer::Harness.owns(HARNESS_PATH));
    assert!(!Writer::Index.owns(HARNESS_PATH));
    let (_t, store) = temp_project("codex-harness-index").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let e = codex
        .write(Writer::Wiki, &page(HARNESS_PATH, "Harness", "x"))
        .expect_err("not the wiki's page");
    assert!(matches!(e, CodexError::NotYours { .. }));
    codex
        .write(
            Writer::Wiki,
            &page("entities/ada-byron.md", "Ada Byron", "x"),
        )
        .expect("write");
    let facts = CaseFacts::default();
    let before = codex.write_index(&facts, "run_1").expect("index");
    codex
        .write_harness(&harness_rows(), "ask-1")
        .expect("harness page");
    let index = codex.page(INDEX_PATH).expect("page").expect("the index");
    assert_eq!(
        index.stale, None,
        "a run that only answers leaves it current"
    );
    assert_eq!(index.body_md, before.body_md);
    let rebuilt = codex.index(&facts).expect("index");
    assert_eq!(rebuilt, before.body_md);
    assert!(!rebuilt.contains("harness/"), "{rebuilt}");
    // It is still a page the person can list and open.
    assert!(
        codex
            .list()
            .expect("list")
            .iter()
            .any(|p| p.path == HARNESS_PATH)
    );
}

/// S394: a run's hits are ranked on the pages a run may be shown alone, so the harness's own record,
/// which grows with every run and holds each run's questions, never moves them: the same question is
/// handed the same hits, and its model call is answered from the cache.
#[test]
fn a_runs_hits_are_ranked_on_the_pages_a_run_may_be_shown() {
    let (_t, store) = temp_project("codex-runs-ranked").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    for (path, title, body) in [
        (
            "entities/ada-byron.md",
            "Ada Byron",
            "The launch was delayed. Ada decided it.",
        ),
        (
            "themes/the-season.md",
            "The season",
            "The board heard how the season went: the launch slipped twice, and the board said \
             the launch was delayed by the weather and the printers.",
        ),
    ] {
        codex
            .write(Writer::Wiki, &page(path, title, body))
            .expect("write");
    }
    let ranked = || {
        codex
            .search_for_runs("launch delayed", 10)
            .expect("search")
            .into_iter()
            .map(|h| (h.path, h.rank))
            .collect::<Vec<_>>()
    };
    let before = ranked();
    assert_eq!(before.len(), 2);
    for runs in [1, 40] {
        codex
            .write(
                Writer::Harness,
                &page(
                    "harness/lessons.md",
                    "Lookups",
                    &"- search_project {\"query\":\"Why was the launch delayed?\"}\n".repeat(runs),
                ),
            )
            .expect("write");
        assert_eq!(ranked(), before, "after {runs} runs");
    }
    // The person's search still finds the harness's record, ranked with the rest.
    let all = codex.search("launch delayed", 10).expect("search");
    assert_eq!(all.len(), 3);
    assert!(all.iter().any(|h| h.path == "harness/lessons.md"));
}

/// S394: a project whose harness pages were kept in a run's search table has them moved to their own
/// at its next opening, the person's search still finding them.
#[test]
fn the_harness_pages_kept_before_are_moved_to_their_own_search_table() {
    let (_t, store) = temp_project("codex-own-table").expect("project");
    let steps = MIGRATIONS.1.len();
    store
        .migrate((MIGRATIONS.0, &MIGRATIONS.1[..steps - 1]))
        .expect("as before");
    for (path, body) in [
        ("harness/lessons.md", "The launch slipped."),
        ("entities/ada-byron.md", "Ada saw the launch."),
    ] {
        store
            .db()
            .exec(
                "INSERT INTO codex_fts (path, title, description, body_md) VALUES (?, 'T', 'D', ?)",
                &[path.into(), body.into()],
            )
            .expect("kept as before");
    }
    let codex = Codex::new(&store).expect("codex");
    let paths = |hits: Vec<Hit>| hits.into_iter().map(|h| h.path).collect::<Vec<_>>();
    assert_eq!(
        paths(codex.search_for_runs("launch", 10).expect("search")),
        ["entities/ada-byron.md"]
    );
    let mut all = paths(codex.search("launch", 10).expect("search"));
    all.sort();
    assert_eq!(all, ["entities/ada-byron.md", "harness/lessons.md"]);
    let in_runs = store
        .db()
        .rows(
            "SELECT count(*) FROM codex_fts WHERE path = 'harness/lessons.md'",
            &[],
        )
        .expect("rows");
    assert_eq!(in_runs[0].int(0).expect("count"), 0);
}

/// S098: what is put in front of a run never holds the harness's own pages. The search for runs passes
/// over them, and they take none of its limit; the person's search finds them like any page.
#[test]
fn the_search_for_runs_passes_over_the_harness_pages() {
    assert!(!shown_to_runs(HARNESS_PATH));
    assert!(!shown_to_runs("harness/lessons.md"));
    for path in [
        INDEX_PATH,
        "entities/ada-byron.md",
        "harness.md",
        "themes/harness/index.md",
    ] {
        assert!(shown_to_runs(path), "{path}");
    }
    let (_t, store) = temp_project("codex-harness-search").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let long = "The board met in the spring to hear how the season had gone and what came next.";
    for (path, title) in [
        ("entities/ada-byron.md", "Ada Byron"),
        ("themes/the-season.md", "The season"),
    ] {
        codex
            .write(
                Writer::Wiki,
                &page(
                    path,
                    title,
                    &format!("{long} The launch was mentioned once."),
                ),
            )
            .expect("write");
    }
    // The harness's pages say the word far more densely than either: a dropped claim does.
    let rows = HarnessRows {
        dropped: vec![DroppedClaim {
            run: "ask-3".into(),
            claim: "The launch slipped.".into(),
            why: "it cited nothing".into(),
        }],
        ..HarnessRows::default()
    };
    codex.write_harness(&rows, "ask-3").expect("harness page");
    for name in ["adopted", "lessons"] {
        codex
            .write(
                Writer::Harness,
                &page(
                    &format!("harness/{name}.md"),
                    "Launch",
                    "launch launch launch launch",
                ),
            )
            .expect("write");
    }

    let paths = |hits: Vec<Hit>| {
        let mut paths: Vec<String> = hits.into_iter().map(|h| h.path).collect();
        paths.sort();
        paths
    };
    assert_eq!(
        paths(codex.search("launch", 10).expect("search")),
        [
            "entities/ada-byron.md",
            "harness/adopted.md",
            "harness/index.md",
            "harness/lessons.md",
            "themes/the-season.md"
        ],
        "the person's search finds every page"
    );
    let wiki = ["entities/ada-byron.md", "themes/the-season.md"];
    assert_eq!(
        paths(codex.search_for_runs("launch", 10).expect("search")),
        wiki
    );
    // The pages passed over take none of the limit: the person's best two are the harness's, and a
    // run asking for two is still handed two it may see.
    assert_eq!(
        paths(codex.search("launch", 2).expect("search")),
        ["harness/adopted.md", "harness/lessons.md"]
    );
    assert_eq!(
        paths(codex.search_for_runs("launch", 2).expect("search")),
        wiki
    );
    // Words only a harness page holds find nothing for a run.
    assert_eq!(codex.search("slipped", 10).expect("search").len(), 1);
    assert!(
        codex
            .search_for_runs("slipped", 10)
            .expect("search")
            .is_empty()
    );
}

/// S080: a page read from the web has a source page that leads with where it came from (its address,
/// host, when it was fetched and the search that found it) and says it was read during research; it
/// is written as soon as the page is kept, leaving every other source page as it is. The Wiki's index
/// counts it as a page read, never as a document the map has yet to extract.
#[test]
fn a_page_read_from_the_web_has_a_source_page_that_leads_with_where_it_came_from() {
    let (_f, _t, store) = mapped("codex-fetched");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    codex
        .write_sources("run_map", &gather_sources(&store).expect("rows"))
        .expect("sources");
    let before = codex.list().expect("list").len();
    let scratch = cc_store::testing::TempDir::new("codex-scratch").expect("scratch");
    let address = "https://ports.example.org/lights";
    let keep = |asked: &str, query: Option<&str>| {
        cc_ingest::keep_fetched(
            &store,
            &cc_ingest::InProcess,
            scratch.path(),
            &cc_ingest::FetchedPage {
                asked,
                address: asked,
                host: "ports.example.org",
                kind: "html",
                query,
                at: 1_794_319_320,
            },
            b"<p>Leading lights mark the channel.</p>".to_vec(),
            &cc_ingest::Caps::default(),
        )
        .expect("kept")
        .0
    };
    let doc = keep(address, Some("harbour lighting"));
    let path = codex
        .write_source("ask-1", &gather_source(&store, doc.clone()).expect("row"))
        .expect("written");
    assert_eq!(path, format!("documents/{}/source.md", doc.id));
    let page = codex.page(&path).expect("read").expect("page");
    assert_eq!(page.title, address);
    assert_eq!(page.written_by_run, "ask-1");
    assert_eq!(
        page.body_md,
        "# https://ports.example.org/lights\n\n\
         - Read during research: a page read from the web and kept in the project, not a file of its \
         folders. It is Public, and its words are the web's.\n\
         - Address: https://ports.example.org/lights\n\
         - Host: ports.example.org\n\
         - Fetched: 2026-11-10 14:02 UTC.\n\
         - Found by the search: \"harbour lighting\".\n\
         - Kind: a .html file.\n- Date: none stated.\n\
         - Size: 32 characters of text, 1 page.\n- Read: in full.\n\n## Taken into the map\n\n\
         Nothing: a page read during research is cited, not extracted into the map.\n"
    );
    assert_eq!(
        codex.list().expect("list").len(),
        before + 1,
        "every other source page is as it was"
    );

    // The same content at another address, given with no search: said on its page.
    let again = keep("https://mirror.example.net/lights", None);
    let body = crate::writer::source_body(&gather_source(&store, again).expect("row"));
    assert!(
        body.contains(
            "- Also read, with the same content, at: https://mirror.example.net/lights\n"
        ),
        "{body}"
    );
    let unsearched = keep_other(&store, &scratch);
    assert!(
        crate::writer::source_body(&gather_source(&store, unsearched).expect("row"))
            .contains("- Found by: no search; its address was given.\n")
    );

    // The next map's source pages keep the page's, and the Wiki's index counts it apart.
    let rows = gather_sources(&store).expect("rows");
    codex.write_sources("run_map_2", &rows).expect("sources");
    assert!(codex.page(&path).expect("read").is_some());
    let facts = gather_case_facts(&store).expect("facts");
    assert_eq!(facts.pages_read, 2);
    assert_eq!(facts.documents_listed, 2, "the folder's own");
    assert!(
        facts
            .never_extracted
            .iter()
            .all(|p| !p.starts_with("https://")),
        "{:?}",
        facts.never_extracted
    );
    let index = codex.index(&facts).expect("index");
    assert!(
        index.contains("- Web pages read during research: 2, kept as documents;"),
        "{index}"
    );
}

/// Another page, read at an address given with no search.
fn keep_other(store: &ProjectStore, scratch: &cc_store::testing::TempDir) -> cc_ingest::Document {
    cc_ingest::keep_fetched(
        store,
        &cc_ingest::InProcess,
        scratch.path(),
        &cc_ingest::FetchedPage {
            asked: "https://ports.example.org/tides",
            address: "https://ports.example.org/tides",
            host: "ports.example.org",
            kind: "html",
            query: None,
            at: 1_794_319_320,
        },
        b"<p>High water at noon.</p>".to_vec(),
        &cc_ingest::Caps::default(),
    )
    .expect("kept")
    .0
}

/// One research run's rows (S082): a search made and one refused, a page read, one refused and one
/// that failed, and a span taken from the page and from a file.
fn inquiry() -> Inquiry {
    let not_done = |what: &str, why: &str| NotDone {
        what: what.into(),
        why: why.into(),
    };
    Inquiry {
        run: "ask-1794319320".into(),
        question: "What marks the channel, and when did the quay lights fail?".into(),
        ended: "Delivered, with every claim backed by a source".into(),
        by_allowlist: false,
        questions: vec![
            "what marks the channel".into(),
            "when the quay lights failed".into(),
        ],
        queries: vec!["leading lights channel".into()],
        sources: vec![
            "the memo in the project".into(),
            "a pilotage guide on the web".into(),
        ],
        searched: vec!["leading lights channel".into()],
        not_searched: vec![not_done(
            "quay lights failure",
            "Not allowed: Don't allow, chosen in the app's own dialog",
        )],
        read: vec!["https://pilot.example/lights".into()],
        not_read: vec![
            not_done(
                "https://pilot.example/members",
                "Not allowed: Don't allow, chosen in the app's own dialog",
            ),
            not_done("https://pilot.example/gone", "Its host answered 404."),
        ],
        taken: vec![
            Taken {
                source: "memo.md".into(),
                web: false,
                place: "characters 0–32".into(),
                claim: "The quay lights failed in March.".into(),
            },
            Taken {
                source: "https://pilot.example/lights".into(),
                web: true,
                place: "characters 0–56".into(),
                claim: "Leading lights are a pair of beacons that mark a channel".into(),
            },
        ],
    }
}

/// S082: a research run's page lists its searches, the pages read and not read with why, and what
/// was taken, under its series' folder; it is the research writer's alone, and another run of the
/// same question adds a page beside it.
#[test]
fn a_research_page_lists_the_searches_the_pages_read_and_not_read_with_why_and_what_was_taken() {
    let (_t, store) = temp_project("codex-inquiry").expect("project");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let rows = inquiry();
    let path = codex.write_inquiry(&rows).expect("written");
    assert_eq!(
        path,
        "research/what-marks-the-channel-and-when-did-the-quay-lights-fail/ask-1794319320.md"
    );
    assert!(Writer::Research.owns(&path));
    let written = codex.page(&path).expect("read").expect("a page");
    assert_eq!(written.written_by_run, "ask-1794319320");
    assert_eq!(written.body_md, inquiry_body(&rows));
    assert_eq!(
        written.body_md,
        "# Research: What marks the channel, and when did the quay lights fail?\n\n\
         _What run `ask-1794319320` searched, read and took. Each search and each page read asked before it ran; its plan approved none of them. This page is a record, never a source to cite._\n\n\
         - Ended: Delivered, with every claim backed by a source.\n\n\
         ## The inquiry\n\n\
         - Questions to answer: what marks the channel; when the quay lights failed.\n\
         - Seed queries: leading lights channel.\n\
         - Sources that bear: the memo in the project; a pilotage guide on the web.\n\n\
         ## Searches\n\n\
         - \"leading lights channel\": searched.\n\
         - \"quay lights failure\": not searched. Not allowed: Don't allow, chosen in the app's own dialog.\n\n\
         ## Pages read\n\n\
         - https://pilot.example/lights\n\n\
         ## Pages not read, and why\n\n\
         - https://pilot.example/members: Not allowed: Don't allow, chosen in the app's own dialog.\n\
         - https://pilot.example/gone: Its host answered 404.\n\n\
         ## What was taken\n\n\
         Each span a claim of the answer rests on.\n\n\
         ### From the web\n\n\
         - https://pilot.example/lights, characters 0–56: Leading lights are a pair of beacons that mark a channel.\n\n\
         ### From the project's files\n\n\
         - memo.md, characters 0–32: The quay lights failed in March.\n"
    );

    // A second run of the same question is a page of the same series; the first is left as it is.
    let mut again = inquiry();
    again.run = "ask-1794319999".into();
    again.read.clear();
    again.taken.clear();
    let second = codex.write_inquiry(&again).expect("written");
    assert_eq!(
        second,
        "research/what-marks-the-channel-and-when-did-the-quay-lights-fail/ask-1794319999.md"
    );
    assert_eq!(
        codex.page(&path).expect("read").expect("kept").body_md,
        inquiry_body(&rows)
    );
    let body = codex.page(&second).expect("read").expect("a page").body_md;
    assert!(body.contains("## Pages read\n\nNo page was read from the web.\n"));
    assert!(
        body.contains("### From the web\n\nNothing.\n\n### From the project's files\n\nNothing.\n")
    );

    // A run that planned nothing and asked for nothing says so in each section.
    let bare = inquiry_body(&Inquiry {
        run: "ask-1".into(),
        question: "?".into(),
        ended: "Stopped.".into(),
        ..Inquiry::default()
    });
    assert!(bare.contains("## The inquiry\n\nThe run made no plan.\n"));
    assert!(bare.contains("## Searches\n\nNo search of the web was asked for.\n"));
    assert!(bare.contains("## Pages not read, and why\n\nNone: every page asked for was read.\n"));

    // A run with nobody present, answered by its signed allowlist, says so: nobody was asked.
    let listed = inquiry_body(&Inquiry {
        by_allowlist: true,
        ..inquiry()
    });
    assert!(
        listed.contains(
            "searched, read and took. Nobody was present to ask: the run's signed allowlist answered for each search and each page read, and its plan approved none of them. This page is a record"
        ),
        "{listed}"
    );
    assert!(!listed.contains("asked before it ran"), "{listed}");

    // A research page is a Wiki page: a run is shown it, and the search made for runs finds it by
    // its question's words. One page can be removed, the other left; a path that is not a research
    // page's removes nothing.
    assert!(shown_to_runs(&path));
    let found = |codex: &Codex| -> Vec<String> {
        codex
            .search_for_runs("quay lights", 10)
            .expect("searched")
            .into_iter()
            .map(|h| h.path)
            .collect()
    };
    assert!(found(&codex).contains(&path) && found(&codex).contains(&second));
    assert!(codex.remove_inquiry(&second).expect("removed"));
    assert!(!codex.remove_inquiry(&second).expect("gone already"));
    assert!(codex.page(&second).expect("read").is_none());
    assert_eq!(found(&codex), [path.as_str()]);
    assert!(
        !codex
            .remove_inquiry("index.md")
            .expect("not a research page")
    );

    // No other writer may write or clear a research page.
    let e = codex
        .write(Writer::Answers, &page(&path, "Research", "x"))
        .expect_err("not its page");
    assert!(matches!(e, CodexError::NotYours { .. }));
    assert_eq!(codex.clear(Writer::Answers, &[]).expect("cleared"), 0);
    assert!(codex.page(&path).expect("read").is_some());
}

/// S082: a series is named from its question, within 60 characters and cut at a word; a run's name
/// is kept to what a path may hold.
#[test]
fn a_series_is_named_from_its_question() {
    assert_eq!(
        series_of("  Leading lights: what are they?  "),
        "leading-lights-what-are-they"
    );
    assert_eq!(series_of("?!"), "inquiry");
    let long = series_of(
        "What marks the channel into the harbour, and when did the quay lights last fail outright?",
    );
    assert_eq!(
        long,
        "what-marks-the-channel-into-the-harbour-and-when-did-the"
    );
    assert!(long.chars().count() <= 60);
    assert_eq!(series_of(&"a".repeat(80)), "a".repeat(60));
    assert_eq!(
        inquiry_path("Leading lights", "ask 1/../x"),
        "research/leading-lights/ask-1----x.md"
    );
    assert_eq!(inquiry_path("", ""), "research/inquiry/run.md");
}

/// A person's file and one project in it, for Reference's tests.
fn person_and_project(
    name: &str,
) -> (
    cc_store::testing::TempDir,
    cc_store::PersonStore,
    ProjectStore,
) {
    let t = cc_store::testing::TempDir::new(name).expect("temp");
    let dir = cc_store::DataDir::new(t.path().join("data"));
    let person =
        cc_store::PersonStore::open(&dir, &cc_store::Key::generate(), &[3; 32]).expect("person");
    let p = person.create_project(name).expect("project");
    let store = person.open_project(&p.id, "a test").expect("open");
    (t, person, store)
}

fn reference_page(path: &str, body: &str) -> ReferencePage {
    ReferencePage {
        path: path.into(),
        title: format!("Page {path}"),
        description: format!("What {path} means."),
        body_md: body.into(),
    }
}

/// S055: a module's Reference is rendered into the person's file, where a project's Wiki reaches it
/// up; the same hash leaves it as it was, and a changed one replaces it whole, dropping a page the
/// module no longer gives.
#[test]
fn reference_renders_into_the_persons_file_and_is_replaced_whole() {
    let (_t, person, store) = person_and_project("reference");
    let reference = Reference::new(&person).expect("reference");
    let first = [
        reference_page("reference/notes/index.md", "The notes module."),
        reference_page("reference/notes/kinds/notes.ITEM.md", "An item."),
        reference_page("reference/notes/kinds/notes.OLD.md", "An old kind."),
    ];
    assert_eq!(
        reference
            .render("notes", "h1", "the notes module 1.0.0", WHEN, &first)
            .expect("render"),
        Rendered::Written(3)
    );
    assert_eq!(reference.hash_of("notes").expect("hash"), Some("h1".into()));
    assert_eq!(reference.modules().expect("modules"), ["notes"]);

    // A project's Wiki finds no Reference page until it reaches up to the person's file.
    let alone = Codex::new(&store).expect("codex");
    assert_eq!(alone.page("reference/notes/index.md").expect("page"), None);
    assert!(alone.list().expect("list").is_empty());
    let up = Codex::new(&store)
        .expect("codex")
        .up_to(&person)
        .expect("up");
    let index = up
        .page("reference/notes/index.md")
        .expect("page")
        .expect("found up");
    assert_eq!(index.body_md, "The notes module.");
    assert_eq!(index.as_of, "h1");
    assert_eq!(index.written_by_run, "the notes module 1.0.0");
    assert_eq!(index.written_at, WHEN);
    assert_eq!(index.stale, None);
    assert_eq!(up.list().expect("list").len(), 3);

    // The same hash: left as it was, even with other pages offered.
    assert_eq!(
        reference
            .render("notes", "h1", "the notes module 1.0.0", WHEN, &first[..1])
            .expect("again"),
        Rendered::Unchanged
    );
    assert_eq!(reference.list().expect("list").len(), 3);

    // An upgrade replaces the module's pages whole: the kind it no longer declares is gone.
    let second = [
        reference_page("reference/notes/index.md", "The notes module, again."),
        reference_page("reference/notes/kinds/notes.ITEM.md", "An item, again."),
    ];
    assert_eq!(
        reference
            .render("notes", "h2", "the notes module 1.1.0", WHEN, &second)
            .expect("upgrade"),
        Rendered::Written(2)
    );
    let paths: Vec<String> = up
        .list()
        .expect("list")
        .into_iter()
        .map(|p| p.path)
        .collect();
    assert_eq!(
        paths,
        [
            "reference/notes/index.md",
            "reference/notes/kinds/notes.ITEM.md"
        ]
    );
    assert_eq!(
        up.page("reference/notes/kinds/notes.OLD.md").expect("page"),
        None
    );

    // Another module's pages are its own: removing one leaves the other.
    reference
        .render(
            "other",
            "h9",
            "the other module 1.0.0",
            WHEN,
            &[reference_page("reference/other/index.md", "Other.")],
        )
        .expect("other");
    assert_eq!(reference.remove("notes").expect("removed"), 2);
    assert_eq!(reference.modules().expect("modules"), ["other"]);
}

/// S055: a module's render may write only under its own folder, and a refused render leaves its old
/// pages standing; a Wiki write never reaches the person's file, and a project's Wiki refuses to
/// write a Reference page at all.
#[test]
fn reference_pages_stay_in_their_module_and_out_of_a_project() {
    let (_t, person, store) = person_and_project("reference-owns");
    let reference = Reference::new(&person).expect("reference");
    reference
        .render(
            "notes",
            "h1",
            "the notes module 1.0.0",
            WHEN,
            &[reference_page("reference/notes/index.md", "Notes.")],
        )
        .expect("render");
    for stray in [
        "reference/other/index.md",
        "entities/ada.md",
        "reference/notes/../other/index.md",
    ] {
        let e = reference
            .render(
                "notes",
                "h2",
                "the notes module 1.1.0",
                WHEN,
                &[reference_page(stray, "Stray.")],
            )
            .expect_err("refused");
        assert!(
            matches!(e, CodexError::NotYours { .. } | CodexError::BadPath(_)),
            "{e:?}"
        );
    }
    assert_eq!(reference.hash_of("notes").expect("hash"), Some("h1".into()));
    assert!(Writer::Reference.owns("reference/notes/index.md"));
    assert!(!Writer::Reference.owns("reference/index.md"));
    assert!(!Writer::Reference.owns("reference/notes/"));
    assert!(!Writer::Wiki.owns("reference/notes/index.md"));

    let codex = Codex::new(&store)
        .expect("codex")
        .up_to(&person)
        .expect("up")
        .at(WHEN);
    let into_reference = page("reference/notes/index.md", "Notes", "Overwritten by a run.");
    for by in [Writer::Reference, Writer::Wiki, Writer::Answers] {
        assert!(matches!(
            codex.write(by, &into_reference),
            Err(CodexError::NotYours { .. })
        ));
    }
    // A Wiki page goes to the project's file alone.
    codex
        .write(
            Writer::Wiki,
            &page("themes/notes.md", "Notes", "A theme page."),
        )
        .expect("Wiki write");
    assert_eq!(
        reference
            .list()
            .expect("list")
            .into_iter()
            .map(|p| p.path)
            .collect::<Vec<_>>(),
        ["reference/notes/index.md"]
    );
    assert_eq!(
        codex
            .page("reference/notes/index.md")
            .expect("page")
            .expect("up")
            .body_md,
        "Notes."
    );
    let rows = store
        .db()
        .rows(
            "SELECT count(*) FROM codex_page WHERE path LIKE 'reference/%'",
            &[],
        )
        .expect("rows");
    assert_eq!(rows[0].int(0).expect("count"), 0);
    // The person's file holds no Wiki page.
    let rows = person
        .db()
        .rows(
            "SELECT count(*) FROM reference_page WHERE path LIKE 'themes/%'",
            &[],
        )
        .expect("rows");
    assert_eq!(rows[0].int(0).expect("count"), 0);
}

/// S057: a person's typed acts beside a page.
mod annotations {
    use super::*;

    #[test]
    fn each_act_is_kept_with_its_author_time_and_text_and_shown_when_the_page_is_read() {
        let (_t, store) = temp_project("codex").expect("project");
        let codex = Codex::new(&store).expect("codex").at(WHEN);
        let ada = page(
            "entities/ada-byron.md",
            "Ada Byron",
            "Ada delayed the launch.",
        );
        codex.write(Writer::Wiki, &ada).expect("write");
        for (act, text) in [
            (Act::Confirm, "Matches the minutes."),
            (
                Act::Dispute,
                "The launch moved for the budget, not for Ada.",
            ),
            (Act::Explain, "She was away that month."),
            (Act::Exclude, "Leave the draft memo out."),
            (Act::Note, "Ask the board."),
        ] {
            codex
                .annotate(&ada.path, None, act, "You", text)
                .expect("kept");
        }
        codex
            .annotate(
                &ada.path,
                Some("finding-1"),
                Act::Dispute,
                "You",
                "Wrong date.",
            )
            .expect("kept on a finding");

        let read = codex.page(&ada.path).expect("read").expect("page");
        let acts: Vec<(&str, &str)> = read
            .annotations
            .iter()
            .map(|a| (a.act.word(), a.text.as_str()))
            .collect();
        assert_eq!(
            acts,
            [
                ("confirm", "Matches the minutes."),
                ("dispute", "The launch moved for the budget, not for Ada."),
                ("explain", "She was away that month."),
                ("exclude", "Leave the draft memo out."),
                ("note", "Ask the board."),
                ("dispute", "Wrong date."),
            ]
        );
        assert!(
            read.annotations
                .iter()
                .all(|a| a.author == "You" && a.at == WHEN)
        );
        assert_eq!(read.annotations[0].target, None);
        assert_eq!(read.annotations[5].target.as_deref(), Some("finding-1"));
        assert_eq!(read.body_md, ada.body_md, "the page itself is not edited");
        assert!(codex.search("budget", 10).expect("search").is_empty());
        assert_eq!(
            codex.annotations(&ada.path).expect("listed"),
            read.annotations
        );
        assert!(
            codex
                .annotations("entities/other.md")
                .expect("none")
                .is_empty()
        );
    }

    #[test]
    fn rewriting_or_clearing_and_rewriting_a_page_keeps_every_annotation() {
        let (_t, store) = temp_project("codex").expect("project");
        let codex = Codex::new(&store).expect("codex").at(WHEN);
        let ada = page(
            "entities/ada-byron.md",
            "Ada Byron",
            "Ada delayed the launch.",
        );
        codex.write(Writer::Wiki, &ada).expect("write");
        codex
            .annotate(&ada.path, None, Act::Dispute, "You", "It was the budget.")
            .expect("kept");
        let kept = codex.annotations(&ada.path).expect("listed");

        let mut again = page("entities/ada-byron.md", "Ada Byron", "Ada signed the memo.");
        again.written_by_run = "run_2".into();
        codex.write(Writer::Wiki, &again).expect("rewrite");
        let read = codex.page(&ada.path).expect("read").expect("page");
        assert_eq!(read.body_md, "Ada signed the memo.");
        assert_eq!(read.annotations, kept, "a rewrite keeps them");

        assert_eq!(codex.clear(Writer::Wiki, &[]).expect("clear"), 1);
        assert_eq!(codex.page(&ada.path).expect("read"), None);
        codex.write(Writer::Wiki, &again).expect("written again");
        assert_eq!(
            codex
                .page(&ada.path)
                .expect("read")
                .expect("page")
                .annotations,
            kept,
            "clearing and rewriting keeps them"
        );
    }

    #[test]
    fn an_empty_text_an_unknown_act_or_a_missing_page_is_refused() {
        let (_t, store) = temp_project("codex").expect("project");
        let codex = Codex::new(&store).expect("codex").at(WHEN);
        let ada = page(
            "entities/ada-byron.md",
            "Ada Byron",
            "Ada delayed the launch.",
        );
        codex.write(Writer::Wiki, &ada).expect("write");

        let e = codex
            .annotate(&ada.path, None, Act::Dispute, "You", "  ")
            .unwrap_err();
        assert!(matches!(e, CodexError::EmptyAnnotation("text")), "{e}");
        assert_eq!(e.entry().problem, "codex/empty-annotation");
        let e = codex
            .annotate(&ada.path, None, Act::Note, "", "A note.")
            .unwrap_err();
        assert!(matches!(e, CodexError::EmptyAnnotation("author")), "{e}");
        let e = codex
            .annotate("entities/nobody.md", None, Act::Note, "You", "A note.")
            .unwrap_err();
        assert_eq!(e.entry().problem, "codex/no-page");
        let e = codex
            .annotate("../x.md", None, Act::Note, "You", "A note.")
            .unwrap_err();
        assert!(matches!(e, CodexError::BadPath(_)), "{e}");
        let untimed = Codex::new(&store).expect("codex");
        let e = untimed
            .annotate(&ada.path, None, Act::Note, "You", "A note.")
            .unwrap_err();
        assert!(matches!(e, CodexError::EmptyAnnotation("time")), "{e}");

        let e = Act::parse("approve").unwrap_err();
        assert_eq!(e.entry().problem, "codex/unknown-act");
        assert_eq!(
            Act::ALL.map(|a| Act::parse(a.word()).expect("each word reads back")),
            Act::ALL
        );
        // The table holds only the five acts and a text that says something, whoever writes to it.
        for (act, text) in [("approve", "A note."), ("note", " ")] {
            assert!(
                store
                    .db()
                    .exec(
                        "INSERT INTO codex_annotation (path, act, author, text, at)
                         VALUES (?, ?, 'You', ?, ?)",
                        &[
                            ada.path.as_str().into(),
                            act.into(),
                            text.into(),
                            WHEN.into()
                        ],
                    )
                    .is_err(),
                "{act} {text:?}"
            );
        }
        assert!(codex.annotations(&ada.path).expect("listed").is_empty());
    }
}
