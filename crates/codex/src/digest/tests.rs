//! Story S052: a chapter's digest is a page, its text is not, and the digest is written only when
//! the text changed (the Backlog's E09).

use super::*;
use crate::{CodexError, gather_case_facts};
use cc_graph::{NewEdge, NewEvidence, NewNode, NodeId, Reason};
use cc_store::ProjectStore;
use cc_store::testing::{TempDir, temp_project};

const WHEN: &str = "2026-11-10T01:02:03Z";

fn link(
    g: &Graph<'_>,
    from: &NodeId,
    kind: &str,
    to: &NodeId,
    reason: &str,
    doc: &str,
    quote: &str,
) {
    g.add_edge(NewEdge {
        from: from.clone(),
        kind: kind.into(),
        to: to.clone(),
        reason: Reason::new(reason).expect("reason"),
        deterministic: false,
        evidence: vec![NewEvidence {
            doc_id: doc.into(),
            start: 0,
            end: quote.chars().count(),
            snippet: quote.into(),
        }],
    })
    .expect("edge");
}

fn event(g: &Graph<'_>, name: &str, when: &str) -> NodeId {
    g.add_node(
        NewNode::new("EVENT", name)
            .occurred_at(when)
            .with_evidence(NewEvidence {
                doc_id: "d1".into(),
                start: 100,
                end: 100 + name.chars().count(),
                snippet: name.into(),
            }),
    )
    .expect("event")
}

/// A project whose map holds one thread: the missed delivery caused the delay, which Ada decided.
fn mapped(name: &str) -> (TempDir, ProjectStore) {
    let (t, store) = temp_project(name).expect("project");
    {
        let g = Graph::new(&store).expect("graph");
        let ada = g
            .add_node(NewNode::new("PERSON", "Ada Byron"))
            .expect("ada");
        let miss = event(&g, "Missed delivery", "2026-02-20");
        let delay = event(&g, "The delay", "2026-03-01");
        link(
            &g,
            &miss,
            "CAUSED",
            &delay,
            "the parts were late",
            "d1",
            "the parts came a week late",
        );
        link(
            &g,
            &ada,
            "DECIDED",
            &delay,
            "she signed the memo",
            "d1",
            "Ada signed the memo",
        );
        g.sync_chapters().expect("sync");
    }
    (t, store)
}

const SENTENCES: &str = "The missed delivery of 20 February led to the delay [c1.2]. \n Ada Byron \
    decided it by signing the memo [c1.4], and nothing here says what followed [c1.99].";

#[test]
fn a_digest_is_written_only_when_its_chapters_text_changed_and_is_stale_until_rewritten() {
    let (_t, store) = mapped("digest-stale");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let g = Graph::new(&store).expect("graph");

    // A chapter with no digest is owed one.
    let due = codex.digests_due().expect("due");
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].summary.n, 1);
    let written = codex
        .write_digest("map-1", &due[0], SENTENCES, "a-model")
        .expect("written");
    assert_eq!(
        written,
        DigestWritten {
            path: "chapters/c1.md".into(),
            handles_dropped: 1
        }
    );
    let page = codex.page("chapters/c1.md").expect("page").expect("there");
    assert_eq!(page.stale, None);
    assert_eq!(page.title, "Chapter 1: Missed delivery");
    assert_eq!(
        page.description,
        "The missed delivery of 20 February led to the delay [c1.2]."
    );
    assert_eq!(page.as_of, due[0].summary.fingerprint);
    assert_eq!(page.written_by_run, "map-1");
    assert_eq!(
        page.body_md,
        format!(
            "# Chapter 1: Missed delivery\n\n\
             _A map, not a source: its sentences were written by a model from the chapter's text. Cite the \
             passages the links it names quote, never this page._\n\n\
             - Covers: 2026-02-20 to 2026-03-01.\n\
             - Holds: 2 links and 2 events, in {} characters of text.\n\
             - Links by type: CAUSED 1, DECIDED 1.\n\
             - Most linked: Ada Byron 1.\n\
             - Written by: a-model.\n\n\
             ## Digest\n\n\
             The missed delivery of 20 February led to the delay [c1.2]. Ada Byron decided it by signing \
             the memo [c1.4], and nothing here says what followed.\n\n\
             1 handle it named is not in this chapter and was taken out.\n",
            due[0].summary.chars
        )
    );

    // While the chapter's text is as it was, no digest is owed: bringing the chapters up to the map
    // again changes nothing, and the page stays current.
    g.sync_chapters().expect("sync");
    assert!(codex.digests_due().expect("due").is_empty());
    assert_eq!(
        codex
            .page("chapters/c1.md")
            .expect("page")
            .expect("there")
            .stale,
        None
    );

    // The chapter's text changes: from that moment the digest is served stale, on its own and in a
    // list, before the chapters are even brought up to the map.
    let late = event(&g, "Late launch", "2026-05-10");
    let delay = NodeId::of("EVENT", "The delay");
    link(
        &g,
        &delay,
        "CAUSED",
        &late,
        "launch moved",
        "d2",
        "moved to May",
    );
    let words = Some("Its chapter has changed since this digest was written.".to_string());
    assert_eq!(
        codex
            .page("chapters/c1.md")
            .expect("page")
            .expect("there")
            .stale,
        words
    );
    let listed = codex.list().expect("list");
    assert_eq!(
        listed
            .iter()
            .find(|p| p.path == "chapters/c1.md")
            .expect("listed")
            .stale,
        words
    );

    // Brought up to the map, the chapter is owed its digest again, and stays stale until written.
    g.sync_chapters().expect("sync");
    let due = codex.digests_due().expect("due");
    assert_eq!(due.len(), 1);
    assert_ne!(due[0].summary.fingerprint, page.as_of);
    assert_eq!(
        codex
            .page("chapters/c1.md")
            .expect("page")
            .expect("there")
            .stale,
        words
    );
    codex
        .write_digest(
            "map-2",
            &due[0],
            "The delay moved the launch to May [c1.6].",
            "a-model",
        )
        .expect("rewritten");
    let again = codex.page("chapters/c1.md").expect("page").expect("there");
    assert_eq!(
        (again.stale, again.written_by_run.as_str()),
        (None, "map-2")
    );
    assert!(codex.digests_due().expect("due").is_empty());
}

#[test]
fn a_chapters_text_is_a_table_of_the_maps_and_never_a_page() {
    let (_t, store) = mapped("digest-text");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let g = Graph::new(&store).expect("graph");
    let due = codex.digests_due().expect("due");
    codex
        .write_digest("map-1", &due[0], SENTENCES, "a-model")
        .expect("written");
    let facts = gather_case_facts(&store).expect("facts");
    codex.write_index(&facts, "map-1").expect("index");

    // The text holds each link's passage word for word, and is found by the map's own search.
    let text = &g.chapter_texts(&[]).expect("texts")[0];
    assert!(
        text.body
            .contains(r#""quote":"the parts came a week late""#)
    );
    assert_eq!(
        g.search_chapters("a week late", 5).expect("search").len(),
        1
    );

    // No page holds it: the only pages are the digest and the index, neither carries a line of the
    // text or a passage it quotes, and the Wiki's search does not find the passage.
    let pages = codex.list().expect("list");
    assert_eq!(
        pages.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(),
        ["chapters/c1.md", "index.md"]
    );
    for p in &pages {
        let page = codex.page(&p.path).expect("page").expect("there");
        for line in text.body.lines() {
            assert!(!page.body_md.contains(line), "{} holds {line}", p.path);
        }
        for quote in ["the parts came a week late", "Ada signed the memo"] {
            assert!(!page.body_md.contains(quote), "{} quotes {quote}", p.path);
        }
    }
    assert!(codex.search("week late", 5).expect("search").is_empty());
    // The chapter writer writes digests under `chapters/` and nothing else.
    let mut stray = codex.page("chapters/c1.md").expect("page").expect("there");
    stray.path = "chapters.md".into();
    assert!(matches!(
        codex.write(Writer::Chapters, &stray),
        Err(CodexError::NotYours { .. })
    ));
}

#[test]
fn the_case_index_lists_each_chapter_with_its_size() {
    let (_t, store) = mapped("digest-index");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let chars = Graph::new(&store)
        .expect("graph")
        .chapters()
        .expect("chapters")[0]
        .chars;
    let facts = gather_case_facts(&store).expect("facts");
    assert_eq!(
        facts.chapters,
        [format!(
            "`c1` Missed delivery: 2026-02-20 to 2026-03-01; 2 links and 2 events; {chars} characters of text."
        )]
    );
    let index = codex.write_index(&facts, "map-1").expect("index");
    assert!(
        index
            .body_md
            .contains(&format!("### Chapters\n\n- {}\n", facts.chapters[0])),
        "{}",
        index.body_md
    );
    // The same rows give the same bytes.
    assert_eq!(
        codex
            .index(&gather_case_facts(&store).expect("facts"))
            .expect("index"),
        index.body_md
    );
}

#[test]
fn a_digest_goes_with_its_chapter_and_blank_sentences_are_refused() {
    let (_t, store) = mapped("digest-gone");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let g = Graph::new(&store).expect("graph");
    let due = codex.digests_due().expect("due");
    assert!(matches!(
        codex.write_digest("map-1", &due[0], " \n ", "a-model"),
        Err(CodexError::EmptyField("digest"))
    ));
    assert!(codex.page("chapters/c1.md").expect("page").is_none());
    // Handles the chapter does not hold, however many, leave nothing either: such a reply does not
    // say enough to be a digest, nor does a run of spaces, and neither is written.
    let strays = "[c9.1] [c9.2] [c9.3] [c9.4]";
    assert!(strays.chars().count() >= crate::DIGEST_MIN_CHARS);
    assert!(!crate::digest_says_enough(strays, &due[0]));
    assert!(!crate::digest_says_enough(&" ".repeat(40), &due[0]));
    assert!(!crate::digest_says_enough(
        "Too short [c9.1] [c9.2].",
        &due[0]
    ));
    assert!(crate::digest_says_enough(SENTENCES, &due[0]));
    assert!(matches!(
        codex.write_digest("map-1", &due[0], strays, "a-model"),
        Err(CodexError::EmptyField("digest"))
    ));
    assert!(codex.page("chapters/c1.md").expect("page").is_none());
    // Sentences that run on are cut at a sentence's end.
    let long = "It holds one thread. ".repeat(100);
    codex
        .write_digest("map-1", &due[0], &long, "a-model")
        .expect("written");
    let page = codex.page("chapters/c1.md").expect("page").expect("there");
    let digest = page.body_md.split("## Digest\n\n").nth(1).expect("digest");
    assert!(
        digest.chars().count() <= 1_201 && digest.ends_with("thread.\n"),
        "{digest}"
    );
    assert_eq!(codex.clear_digests().expect("kept"), 0);

    // Its document gone and the project partitioned from scratch, the chapter is no longer the
    // project's: its digest says so, then goes.
    g.retract_stale("d1", &[]).expect("retracted");
    assert_eq!(g.stats().expect("stats").edges, 0);
    g.rechapter().expect("rechapter");
    assert_eq!(
        codex
            .page("chapters/c1.md")
            .expect("page")
            .expect("there")
            .stale,
        Some("Its chapter is no longer one of the project's.".to_string())
    );
    assert_eq!(codex.clear_digests().expect("cleared"), 1);
    assert!(codex.page("chapters/c1.md").expect("page").is_none());
}
