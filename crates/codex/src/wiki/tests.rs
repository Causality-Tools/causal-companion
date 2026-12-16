//! Story S053: the living wiki (the Backlog's E09). Its pages are laid out from the map's rows, a page's
//! overview cites only what the model was shown, and a page whose overview is not written keeps its
//! facts and says so.

use super::*;
use cc_graph::{NewEdge, NewEvidence, NewNode, Ontology, Reason};
use cc_store::testing::{TempDir, temp_project};

const WHEN: &str = "2026-11-10T01:02:03Z";
const TOLD: &str = "Write the overview.";

fn ev(doc: &str, start: usize, quote: &str) -> NewEvidence {
    NewEvidence {
        doc_id: doc.into(),
        start,
        end: start + quote.chars().count(),
        snippet: quote.into(),
    }
}

fn link(g: &Graph<'_>, from: &NodeId, kind: &str, to: &NodeId, reason: &str, at: NewEvidence) {
    g.add_edge(NewEdge {
        from: from.clone(),
        kind: kind.into(),
        to: to.clone(),
        reason: Reason::new(reason).expect("reason"),
        deterministic: false,
        evidence: vec![at],
    })
    .expect("edge");
}

fn graph(store: &ProjectStore) -> Graph<'_> {
    let ontology = Ontology::base()
        .with_node_overlay("mod.MILESTONE", "EVENT")
        .expect("overlay")
        .with_edge_overlay("mod.BLOCKS", None)
        .expect("overlay");
    Graph::with_ontology(store, ontology).expect("graph")
}

/// A project whose map tells one story: a missed delivery caused the delay, which Ada Byron of
/// Brackwater decided and which cost a sum; she attended a review, a module's milestone.
fn mapped(name: &str) -> (TempDir, ProjectStore) {
    let (t, store) = temp_project(name).expect("project");
    {
        let g = graph(&store);
        let ada = g
            .add_node(NewNode::new("PERSON", "Ada Byron").with_alias("the Director"))
            .expect("ada");
        let brackwater = g
            .add_node(NewNode::new("ORGANISATION", "Brackwater"))
            .expect("brackwater");
        let miss = g
            .add_node(
                NewNode::new("EVENT", "Missed delivery")
                    .occurred_at("2026-02-20")
                    .with_evidence(ev("d1", 0, "The parts were due on 20 February")),
            )
            .expect("miss");
        let delay = g
            .add_node(NewNode::new("EVENT", "The delay").occurred_at("2026-03"))
            .expect("delay");
        let review = g
            .add_node(NewNode::new("mod.MILESTONE", "The review").occurred_at("2025"))
            .expect("review");
        let cost = g
            .add_node(NewNode::new("AMOUNT", "4,200 pounds"))
            .expect("cost");
        link(
            &g,
            &miss,
            "CAUSED",
            &delay,
            "the parts were late",
            ev("d1", 40, "the parts came a week late"),
        );
        link(
            &g,
            &ada,
            "DECIDED",
            &delay,
            "she signed the memo",
            ev("d1", 80, "Ada signed the memo"),
        );
        link(
            &g,
            &ada,
            "PART_OF",
            &brackwater,
            "she is its director",
            ev("d2", 0, "Ada Byron, director of Brackwater"),
        );
        link(
            &g,
            &ada,
            "PARTICIPATED_IN",
            &review,
            "she attended it",
            ev("d2", 50, "Ada attended the review"),
        );
        link(
            &g,
            &delay,
            "INVOLVES_AMOUNT",
            &cost,
            "what the delay cost",
            ev("d2", 90, "the delay cost 4,200 pounds"),
        );
    }
    (t, store)
}

fn rows_of(store: &ProjectStore) -> WikiRows {
    let mut rows = gather_wiki(store).expect("rows");
    rows.documents.insert("d1".into(), "memo.md".into());
    rows.documents.insert("d2".into(), "notes/review.md".into());
    rows
}

fn body(codex: &Codex<'_>, path: &str) -> String {
    codex
        .page(path)
        .expect("read")
        .unwrap_or_else(|| panic!("no page at {path}"))
        .body_md
}

const NOT_ASKED: &str = "The overview is not written: it has not been asked for yet. The facts \
     below are whole. It is asked for again when the wiki is next written.";

#[test]
fn the_wiki_writes_the_front_page_entity_pages_themes_the_timeline_and_figures_from_rows() {
    let (_t, store) = mapped("wiki-pages");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let rows = rows_of(&store);
    let plan = plan_wiki(&rows);
    assert_eq!(
        (
            plan.entities,
            plan.entity_pages,
            plan.themes,
            plan.events,
            plan.figures,
            plan.worth_checking
        ),
        (2, 1, 1, 3, 1, 0)
    );
    let questions = plan.questions(TOLD);
    let written = codex
        .write_wiki("map-1", &plan, &questions, &BTreeMap::new())
        .expect("written");
    assert_eq!(
        written,
        WikiWritten {
            pages: 6,
            removed: 0,
            overviews: 3,
            not_written: 3,
            citations_dropped: 0
        }
    );
    let listed = codex.list().expect("list");
    assert_eq!(
        listed.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(),
        [
            "entities/ada-byron.md",
            "entities/index.md",
            "figures.md",
            "overview.md",
            "themes/mod-milestone.md",
            "timeline.md"
        ]
    );
    // Each page carries its description, the run that wrote it and the map it was written from.
    let fingerprint = Graph::new(&store)
        .expect("graph")
        .fingerprint()
        .expect("fingerprint");
    for p in &listed {
        assert!(!p.description.is_empty() && p.description.chars().count() <= 160);
        assert_eq!(
            (p.written_by_run.as_str(), p.as_of.as_str(), &p.stale),
            ("map-1", fingerprint.as_str(), &None),
            "{}",
            p.path
        );
    }

    // The timeline: every dated event at its own precision, a year never made a day.
    assert_eq!(
        body(&codex, "timeline.md"),
        format!(
            "# Timeline\n\n{MAP_NOT_SOURCE}\n\n\
             - 3 dated events and 0 with no date.\n\n\
             ## 2025\n\n\
             - 2025: The review. Source: notes/review.md.\n\n\
             ## 2026\n\n\
             - 20 Feb 2026: Missed delivery. Source: memo.md.\n\
             - Mar 2026: The delay. Sources: memo.md and notes/review.md.\n"
        )
    );
    // The figures: every amount, with the link that says what it is a figure of.
    assert_eq!(
        body(&codex, "figures.md"),
        format!(
            "# Figures\n\n{MAP_NOT_SOURCE}\n\n\
             - 1 figure.\n\n\
             ## Figures\n\n\
             - 4,200 pounds. The delay -INVOLVES_AMOUNT-> 4,200 pounds: what the delay cost. \
             Source: notes/review.md.\n"
        )
    );
    // An entity with three links has a page: what happened in date order, how it connects with
    // each link's reason, its quotes and its sources.
    assert_eq!(
        body(&codex, "entities/ada-byron.md"),
        format!(
            "# Ada Byron\n\n{MAP_NOT_SOURCE}\n\n\
             ## Overview\n\n{NOT_ASKED}\n\n\
             - Kind: person.\n\
             - Also named: the Director.\n\
             - Links: 3.\n\
             - Themes: `themes/mod-milestone.md`.\n\n\
             ## What happened\n\n\
             - 2025: The review. Ada Byron -PARTICIPATED_IN-> The review: she attended it. \
             Source: notes/review.md.\n\
             - Mar 2026: The delay. Ada Byron -DECIDED-> The delay: she signed the memo. Source: \
             memo.md.\n\n\
             ## How it connects\n\n\
             - Ada Byron -PART_OF-> Brackwater: she is its director. Source: notes/review.md.\n\n\
             ## Figures\n\n\
             No figure is linked to it.\n\n\
             ## Quotes\n\n\
             - \"Ada signed the memo\" Source: memo.md.\n\
             - \"Ada attended the review\" Source: notes/review.md.\n\
             - \"Ada Byron, director of Brackwater\" Source: notes/review.md.\n\n\
             ## Sources\n\n\
             - notes/review.md: 2 passages.\n\
             - memo.md: 1 passage.\n"
        )
    );
    // An entity with fewer is listed, not paged.
    let entities = body(&codex, "entities/index.md");
    assert!(
        entities.contains("- Ada Byron (person): 3 links; its page is `entities/ada-byron.md`.\n")
    );
    assert!(entities.contains("- Brackwater (organisation): 1 link.\n"));
    // A theme for the module's code the map carries, linking up to its Reference page.
    let theme = body(&codex, "themes/mod-milestone.md");
    for part in [
        "- Code: `mod.MILESTONE`, of the module `mod`.\n",
        "`reference/mod/codes/milestone.md`",
        "## What falls under it\n\n- 2025: The review. Source: notes/review.md.\n",
        "- Ada Byron -PARTICIPATED_IN-> The review: she attended it. Source: notes/review.md.\n",
    ] {
        assert!(theme.contains(part), "{part} in {theme}");
    }
    // The front page: what the map holds, its key entities, the latest events, what led to what.
    let front = body(&codex, WIKI_OVERVIEW_PATH);
    for part in [
        "- The map holds 6 things and 5 links, from 2 documents.\n",
        "- Events: 3 dated and 0 undated, on `timeline.md`.\n",
        "- Entities: 2, 1 with a page of its own, listed on `entities/index.md`.\n",
        "## Key entities\n\n- Ada Byron (person): 3 links; its page is `entities/ada-byron.md`. \
         Ada Byron -DECIDED-> The delay: she signed the memo; Ada Byron -PARTICIPATED_IN-> The \
         review: she attended it; and 1 more. Sources: memo.md and notes/review.md.\n",
        "## Events with no date\n\nEvery event of the map has a date.\n",
        "## Latest on the timeline\n\n- 2025: The review.",
        "## What led to what\n\n- Missed delivery -CAUSED-> The delay: the parts were late. \
         Source: memo.md.\n",
        "- `mod.MILESTONE`: 1 thing and 0 links; its page is `themes/mod-milestone.md`.\n",
        "## Worth checking\n\nNothing stands out.\n",
    ] {
        assert!(front.contains(part), "{part} in {front}");
    }

    // The same rows give the same pages, byte for byte.
    assert_eq!(plan_wiki(&rows_of(&store)), plan);
    let before: Vec<String> = listed.iter().map(|p| body(&codex, &p.path)).collect();
    codex
        .write_wiki("map-1", &plan, &questions, &BTreeMap::new())
        .expect("written");
    let after: Vec<String> = listed.iter().map(|p| body(&codex, &p.path)).collect();
    assert_eq!(before, after);

    // Once the map changes, every page of the wiki is served stale until it is written again; an
    // entity that no longer has its links loses its page, and the page is deleted.
    let g = graph(&store);
    g.retract_document("d2").expect("retracted");
    assert_eq!(
        codex
            .page("timeline.md")
            .expect("read")
            .expect("page")
            .stale
            .as_deref(),
        Some("The map has changed since this page was written.")
    );
    let plan = plan_wiki(&rows_of(&store));
    let written = codex
        .write_wiki("map-2", &plan, &plan.questions(TOLD), &BTreeMap::new())
        .expect("written");
    assert_eq!(
        (written.pages, written.removed, written.overviews),
        (4, 2, 1)
    );
    assert_eq!(codex.page("entities/ada-byron.md").expect("read"), None);
    assert_eq!(
        codex
            .page("timeline.md")
            .expect("read")
            .expect("page")
            .stale,
        None
    );

    // A map that holds nothing has no wiki: its pages go.
    g.retract_document("d1").expect("retracted");
    let plan = plan_wiki(&rows_of(&store));
    assert_eq!(plan, WikiPlan::default());
    let written = codex
        .write_wiki("map-3", &plan, &[], &BTreeMap::new())
        .expect("written");
    assert_eq!((written.pages, written.removed), (0, 4));
    assert!(codex.list().expect("list").is_empty());
}

/// The paragraph a stand-in model gives for Ada Byron's page: it cites two passages it was shown,
/// one handle it was not, and an evidence id nobody showed it.
const REPLY: &str = "Ada Byron, director of Brackwater [e3], decided the delay by signing the \
    memo [e2, e9].\n It was reviewed the year before [ev_0123456789abcdef] [sic].";

#[test]
fn an_overview_cites_only_what_the_model_was_shown_and_each_other_citation_is_dropped_and_counted()
{
    let (_t, store) = mapped("wiki-cites");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let plan = plan_wiki(&rows_of(&store));
    let questions = plan.questions(TOLD);
    assert_eq!(
        questions
            .iter()
            .map(|q| q.path.as_str())
            .collect::<Vec<_>>(),
        [
            "entities/ada-byron.md",
            "overview.md",
            "themes/mod-milestone.md"
        ]
    );
    // The model is asked from the facts on the page, each passage under a handle.
    let ada = &questions[0];
    assert_eq!(ada.passages_shown(), 3);
    assert_eq!(
        ada.text,
        "PAGE: Ada Byron\n\
         - Kind: person.\n\
         - Also named: the Director.\n\
         - Links: 3.\n\
         - Themes: `themes/mod-milestone.md`.\n\n\
         ## What happened\n\
         - 2025: The review. Ada Byron -PARTICIPATED_IN-> The review: she attended it [e1]\n\
         - Mar 2026: The delay. Ada Byron -DECIDED-> The delay: she signed the memo [e2]\n\n\
         ## How it connects\n\
         - Ada Byron -PART_OF-> Brackwater: she is its director [e3]\n\n\
         ## Figures\n\
         No figure is linked to it.\n\n\
         ## Quotes\n\
         - \"Ada signed the memo\" [e2]\n\
         - \"Ada attended the review\" [e1]\n\
         - \"Ada Byron, director of Brackwater\" [e3]\n\n\
         PASSAGES (cite one by its handle in square brackets):\n\
         [e1] notes/review.md: \"Ada attended the review\"\n\
         [e2] memo.md: \"Ada signed the memo\"\n\
         [e3] notes/review.md: \"Ada Byron, director of Brackwater\"\n"
    );
    assert_eq!(codex.overviews_due(&questions).expect("due"), questions);

    // Its reply is kept; on the page the citations of what it was shown stay, each with its
    // passage, and the two of what it was not shown are taken out and counted.
    assert!(overview_says_enough(REPLY, ada));
    codex.keep_overview(ada, REPLY, "a-model").expect("kept");
    let due = codex.overviews_due(&questions).expect("due");
    assert_eq!(
        due.iter().map(|q| q.path.as_str()).collect::<Vec<_>>(),
        ["overview.md", "themes/mod-milestone.md"]
    );
    let written = codex
        .write_wiki("map-1", &plan, &questions, &BTreeMap::new())
        .expect("written");
    assert_eq!(
        (
            written.overviews,
            written.not_written,
            written.citations_dropped
        ),
        (3, 2, 2)
    );
    let page = body(&codex, "entities/ada-byron.md");
    assert!(
        page.contains(
            "## Overview\n\n\
             Ada Byron, director of Brackwater [e3], decided the delay by signing the memo [e2]. \
             It was reviewed the year before [sic].\n\n\
             - Written by: a-model, from the facts on this page.\n\
             - 2 citations it gave are to nothing it was shown and were taken out.\n\
             - [e2] memo.md, characters 80–99: \"Ada signed the memo\"\n\
             - [e3] notes/review.md, characters 0–33: \"Ada Byron, director of Brackwater\"\n\n\
             - Kind: person.\n"
        ),
        "{page}"
    );
    assert!(!page.contains("e9") && !page.contains("ev_0123456789abcdef"));
    // S432: what it says is read back up to each citation, from the start of its sentence, with the
    // passage cited there; the sentence that cites nothing is left out.
    let told = crate::told_by_overview(&page);
    assert_eq!(
        told.iter()
            .map(|t| (
                t.text.as_str(),
                t.passages
                    .iter()
                    .map(|p| (p.path.as_str(), p.start, p.end, p.quote.as_str()))
                    .collect::<Vec<_>>()
            ))
            .collect::<Vec<_>>(),
        [
            (
                "Ada Byron, director of Brackwater",
                vec![(
                    "notes/review.md",
                    0,
                    33,
                    "Ada Byron, director of Brackwater"
                )]
            ),
            (
                "Ada Byron, director of Brackwater, decided the delay by signing the memo",
                vec![("memo.md", 80, 99, "Ada signed the memo")]
            ),
        ]
    );

    // A reply that cites only what it was not shown says nothing: it is not an overview.
    let nothing = "[e7] [e8, e9] [ev_0123456789abcdef] [e44] [e45] [e46] [e47] [e48] [e49]";
    assert!(!overview_says_enough(nothing, ada));
    assert!(matches!(
        codex.keep_overview(&questions[1], nothing, "a-model"),
        Err(CodexError::EmptyField("overview"))
    ));
    // Told otherwise, every page is another question.
    assert_eq!(
        codex
            .overviews_due(&plan.questions("Write it otherwise."))
            .expect("due")
            .len(),
        3
    );

    // While the page's facts are as they were its overview is not asked for again. Once they
    // change it is, and until it is written the page says so rather than show the old one.
    let g = graph(&store);
    let ada_id = NodeId::of("PERSON", "Ada Byron");
    let brackwater = NodeId::of("ORGANISATION", "Brackwater");
    link(
        &g,
        &ada_id,
        "mod.BLOCKS",
        &brackwater,
        "she holds its budget",
        ev("d1", 120, "Ada holds the budget"),
    );
    let plan = plan_wiki(&rows_of(&store));
    let questions = plan.questions(TOLD);
    assert!(
        codex
            .overviews_due(&questions)
            .expect("due")
            .iter()
            .any(|q| q.path == "entities/ada-byron.md")
    );
    codex
        .write_wiki("map-2", &plan, &questions, &BTreeMap::new())
        .expect("written");
    let page = body(&codex, "entities/ada-byron.md");
    assert!(page.contains(NOT_ASKED), "{page}");
    assert!(!page.contains("decided the delay by signing"));
    // The link's type is a module's code: it has its theme, and the entity names it.
    assert!(page.contains("- Themes: `themes/mod-blocks.md`, `themes/mod-milestone.md`.\n"));
    assert!(body(&codex, "themes/mod-blocks.md").contains(
        "## Links of this type\n\n- Ada Byron -mod.BLOCKS-> Brackwater: she holds its budget. \
             Source: memo.md.\n"
    ));
}

#[test]
fn a_page_whose_overview_failed_keeps_its_facts_and_says_so_and_the_front_page_lists_what_is_worth_checking()
 {
    let (_t, store) = mapped("wiki-failed");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let g = graph(&store);
    // The review of 2025 is said to have caused the missed delivery's cause: a link from the delay
    // (March 2026) to the review (2025) runs backwards in time. One within a month does not.
    let delay = NodeId::of("EVENT", "The delay");
    let review = NodeId::of("mod.MILESTONE", "The review");
    link(
        &g,
        &delay,
        "CAUSED",
        &review,
        "the review looked into it",
        ev("d2", 130, "the review followed the delay"),
    );
    let signing = g
        .add_node(NewNode::new("EVENT", "The signing").occurred_at("2026-03-14"))
        .expect("signing");
    link(
        &g,
        &signing,
        "PRECEDED",
        &delay,
        "the memo came first",
        ev("d1", 150, "signed before the delay"),
    );
    // A name two kinds of thing share, which nothing joins.
    g.add_node(NewNode::new("PLACE", "Harbour").with_evidence(ev("d1", 200, "at the Harbour")))
        .expect("place");
    g.add_node(NewNode::new("TASK", "Harbour").with_evidence(ev("d1", 220, "the Harbour job")))
        .expect("task");
    g.add_node(NewNode::new("PERSON", "Brackwater").with_evidence(ev("d1", 240, "Mr Brackwater")))
        .expect("person");
    let mut rows = rows_of(&store);
    // A pair of events the judge was not sure of, and a document read but never extracted.
    rows.unsure.push(UnsurePair {
        a: NodeId::of("EVENT", "Missed delivery"),
        b: delay.clone(),
        same: true,
        confidence: 0.6,
    });
    rows.never_extracted.push("letters/late.md".into());
    let plan = plan_wiki(&rows);
    assert_eq!(plan.worth_checking, 4);
    let questions = plan.questions(TOLD);

    // The front page's call failed, the entity's was never made and the theme's was answered.
    codex
        .keep_overview(
            &questions[2],
            "The review of 2025 is this project's one milestone [e1].",
            "a-model",
        )
        .expect("kept");
    let not_written: BTreeMap<String, String> = [(
        WIKI_OVERVIEW_PATH.to_string(),
        "The model a-model could not be reached.".to_string(),
    )]
    .into();
    let written = codex
        .write_wiki("map-1", &plan, &questions, &not_written)
        .expect("written");
    assert_eq!((written.overviews, written.not_written), (3, 2));
    let front = body(&codex, WIKI_OVERVIEW_PATH);
    // The page says its overview is not written and why, and its facts are all there.
    assert!(
        front.contains(
            "## Overview\n\nThe overview is not written: The model a-model could not be reached. \
             The facts below are whole. It is asked for again when the wiki is next written.\n\n\
             - The map holds 10 things and 7 links, from 2 documents.\n"
        ),
        "{front}"
    );
    assert!(front.contains("## Key entities\n\n- Ada Byron (person): 3 links;"));
    assert!(front.contains("## Latest on the timeline\n\n- 2025: The review."));
    // What is worth checking: names that may be one, a document never extracted, and the link
    // that runs backwards in time, not the one that only looks it at a coarser date.
    assert!(
        front.ends_with(
            "## Worth checking\n\n\
             - May be one event: \"Missed delivery\" and \"The delay\". The judge said the same, \
             at a confidence of 0.60: not sure enough to join them or to leave them.\n\
             - May be one: \"Brackwater\" (organisation) and \"Brackwater\" (person) share a name \
             and are not joined.\n\
             - Never extracted: letters/late.md was read, and nothing of it is in the map.\n\
             - Runs backwards in time: The delay -CAUSED-> The review, yet the first is dated Mar \
             2026 and the second 2025.\n"
        ),
        "{front}"
    );
    assert!(!front.contains("The signing -PRECEDED-> The delay, yet"));
    assert!(
        !front.contains("\"Harbour\""),
        "a place and a task are not one kind of thing"
    );
    // The entity's page keeps its facts too, and the theme's page has its overview.
    let ada = body(&codex, "entities/ada-byron.md");
    assert!(ada.contains(NOT_ASKED) && ada.contains("## What happened\n\n- 2025: The review."));
    assert!(
        body(&codex, "themes/mod-milestone.md")
            .contains("## Overview\n\nThe review of 2025 is this project's one milestone [e1].\n")
    );
}

#[test]
fn one_thing_told_under_two_names_is_one_entity_and_one_event_on_the_timeline() {
    let (_t, store) = mapped("wiki-identity");
    let codex = Codex::new(&store).expect("codex").at(WHEN);
    let g = graph(&store);
    // "Ms Byron" approved the budget; she is Ada Byron. The delay is told again as "the hold-up".
    let ms = g.add_node(NewNode::new("PERSON", "Ms Byron")).expect("ms");
    let ada = NodeId::of("PERSON", "Ada Byron");
    let budget = g
        .add_node(NewNode::new("EVENT", "The budget").occurred_at("2026-04-02"))
        .expect("budget");
    link(
        &g,
        &ms,
        "DECIDED",
        &budget,
        "she approved it",
        ev("d3", 0, "Ms Byron approved the budget"),
    );
    link(
        &g,
        &ms,
        "SAME_AS",
        &ada,
        "\"Ms Byron\" gives only the surname",
        ev("d3", 0, "Ms Byron approved the budget"),
    );
    let hold_up = g
        .add_node(NewNode::new("EVENT", "The hold-up").occurred_at("2026-03-09"))
        .expect("hold-up");
    link(
        &g,
        &hold_up,
        "SAME_AS",
        &NodeId::of("EVENT", "The delay"),
        "judged the same event",
        ev("d3", 40, "the hold-up in March"),
    );
    let plan = plan_wiki(&rows_of(&store));
    assert_eq!((plan.entities, plan.entity_pages, plan.events), (2, 1, 4));
    codex
        .write_wiki("map-1", &plan, &plan.questions(TOLD), &BTreeMap::new())
        .expect("written");
    let page = body(&codex, "entities/ada-byron.md");
    assert!(
        page.contains("- Also named: Ms Byron, the Director.\n"),
        "{page}"
    );
    assert!(page.contains("- Links: 4.\n"));
    assert!(page.contains(
        "- 2 Apr 2026: The budget. Ada Byron -DECIDED-> The budget: she approved it. Source: d3.\n"
    ));
    assert_eq!(codex.page("entities/ms-byron.md").expect("read"), None);
    // S062: the graph's node for either name opens the one page, and a thing with no page of its
    // own opens none.
    assert_eq!(plan.entity_page(&ada), Some("entities/ada-byron.md"));
    assert_eq!(plan.entity_page(&ms), Some("entities/ada-byron.md"));
    assert_eq!(
        plan.entity_page(&NodeId::of("ORGANISATION", "Brackwater")),
        None
    );
    assert_eq!(plan.entity_page(&budget), None);
    // The two tellings of the delay are one event, under the name that stands for both, with the
    // day the fuller telling gives.
    let timeline = body(&codex, "timeline.md");
    assert!(
        timeline.contains("- 9 Mar 2026: The hold-up. Sources: memo.md and notes/review.md.\n"),
        "{timeline}"
    );
    assert!(!timeline.contains("The delay") && !page.contains("SAME_AS"));
    assert!(page.contains(
        "- 9 Mar 2026: The hold-up. Ada Byron -DECIDED-> The hold-up: she signed the memo. Source: \
         memo.md.\n"
    ));
}

/// Every page of the wiki as it is kept: its path, title, description, body, basis and mark.
fn kept_pages(codex: &Codex<'_>) -> Vec<(String, String, String, String, Basis, String)> {
    codex
        .list()
        .expect("list")
        .into_iter()
        .filter(|p| Writer::Wiki.owns(&p.path))
        .map(|p| {
            let page = codex.page(&p.path).expect("read").expect("page");
            assert_eq!(page.stale, None, "{} is current", p.path);
            (
                page.path,
                page.title,
                page.description,
                page.body_md,
                page.basis,
                page.as_of,
            )
        })
        .collect()
}

/// Story S298: the wiki written a page at a time, in whatever order its material comes, holds the
/// same pages with the same text as the wiki written at once; and what is deleted at its end is
/// what writing it at once deletes.
#[test]
fn pages_written_one_at_a_time_in_another_order_are_the_pages_written_at_once() {
    let why: BTreeMap<String, String> = [(
        "themes/mod-milestone.md".to_string(),
        "the model host stopped answering first.".to_string(),
    )]
    .into();
    let overviews = |codex: &Codex<'_>, questions: &[WikiQuestion]| {
        for q in questions.iter().filter(|q| !why.contains_key(&q.path)) {
            let reply = format!(
                "{} is told by the passages shown [e1], and no other [e99].",
                q.title
            );
            codex.keep_overview(q, &reply, "a-model").expect("kept");
        }
    };
    // At once, as a map wrote it before: every overview kept, then every page.
    let (_t, store) = mapped("wiki-at-once");
    let at_once = Codex::new(&store).expect("codex").at(WHEN);
    let plan = plan_wiki(&rows_of(&store));
    let questions = plan.questions(TOLD);
    // A page of an earlier wiki, and its overview, that the map no longer gives.
    let earlier = |codex: &Codex<'_>| {
        let mut gone = questions[0].clone();
        gone.path = "entities/gone.md".into();
        codex
            .keep_overview(
                &gone,
                "A thing the map no longer holds, told at length.",
                "a-model",
            )
            .expect("kept");
        codex
            .write(
                Writer::Wiki,
                &Page {
                    path: gone.path.clone(),
                    title: "Gone".into(),
                    description: "A page of an earlier wiki.".into(),
                    body_md: "# Gone\n".into(),
                    written_by_run: "map-0".into(),
                    as_of: String::new(),
                    basis: Basis::Graph,
                    written_at: String::new(),
                    stale: None,
                    annotations: Vec::new(),
                },
            )
            .expect("earlier");
    };
    earlier(&at_once);
    overviews(&at_once, &questions);
    let written = at_once
        .write_wiki("map-1", &plan, &questions, &why)
        .expect("written");
    assert_eq!(
        (
            written.pages,
            written.removed,
            written.overviews,
            written.not_written
        ),
        (6, 1, 3, 1)
    );

    // A page at a time: the pages with no overview first, then each page as its overview is kept,
    // the front page last.
    let (_t2, store2) = mapped("wiki-by-page");
    let by_page = Codex::new(&store2).expect("codex").at(WHEN);
    let plan2 = plan_wiki(&rows_of(&store2));
    assert_eq!(plan2, plan, "the same rows give the same plan");
    earlier(&by_page);
    let front = |p: &&WikiPage| p.path == WIKI_OVERVIEW_PATH;
    let order: Vec<&WikiPage> = plan
        .pages
        .iter()
        .filter(|p| !p.opens_with_overview())
        .chain(
            plan.pages
                .iter()
                .rev()
                .filter(|p| p.opens_with_overview() && !front(p)),
        )
        .chain(plan.pages.iter().filter(front))
        .collect();
    assert_eq!(order.len(), plan.pages.len());
    assert_ne!(
        order.iter().map(|p| &p.path).collect::<Vec<_>>(),
        plan.pages.iter().map(|p| &p.path).collect::<Vec<_>>(),
        "another order than the plan's"
    );
    let (mut not_written, mut dropped) = (0, 0);
    for page in order {
        let question = questions.iter().find(|q| q.path == page.path);
        // Its overview is kept only now, as a map keeps it when its call gives it.
        overviews(
            &by_page,
            question.map(std::slice::from_ref).unwrap_or_default(),
        );
        let one = by_page
            .write_wiki_page(
                "map-1",
                &plan,
                page,
                question,
                why.get(&page.path).map(String::as_str),
            )
            .expect("written");
        assert_eq!(one.overview, page.opens_with_overview());
        not_written += usize::from(one.not_written);
        dropped += one.citations_dropped;
        // Written, it is there and current, and never says its overview was not asked for.
        let kept = by_page.page(&page.path).expect("read").expect("page");
        assert_eq!(kept.stale, None);
        assert!(
            !kept.body_md.contains("it has not been asked for yet"),
            "{}",
            kept.body_md
        );
    }
    assert_eq!(by_page.finish_wiki(&plan).expect("finished"), 1);
    assert_eq!(
        (not_written, dropped),
        (written.not_written, written.citations_dropped)
    );

    assert_eq!(kept_pages(&by_page), kept_pages(&at_once));
    assert!(by_page.page("entities/gone.md").expect("read").is_none());
    // The overview of the page that went has gone with it: nothing is owed.
    assert_eq!(
        by_page.overviews_due(&questions).expect("due").len(),
        1,
        "only the one that could not be had"
    );
    assert!(
        body(&by_page, "themes/mod-milestone.md")
            .contains("The overview is not written: the model host stopped answering first.")
    );
}

/// S432: an overview's sentences are told apart, citations side by side are of the same words, a
/// bracket that cites nothing stays, and a page with no overview written tells nothing.
#[test]
fn an_overview_tells_each_sentence_with_the_passages_it_cites() {
    let page = "# T\n\n## Overview\n\nThe quay shut [e1] [e2]. It cost 3.5 million [e2] (see [elsewhere]). \
                No one says why.\n\n- Written by: m, from the facts on this page.\n\
                - [e1] a, characters b.md, characters 3–9: \"shut: \"now\"\"\n\
                - [e2] c.md, characters 0–4: \"cost\"\n\n## Facts\n\n- [e3] d.md, characters 1–2: \"x\"\n";
    let told = crate::told_by_overview(page);
    let texts: Vec<&str> = told.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(texts, ["The quay shut", "It cost 3.5 million"]);
    assert_eq!(told[0].passages.len(), 2);
    assert_eq!(told[0].passages[0].path, "a, characters b.md");
    assert_eq!(told[0].passages[0].quote, "shut: \"now\"");
    let none =
        "# T\n\n## Overview\n\nThe overview is not written: it has not been asked for yet.\n";
    assert!(crate::told_by_overview(none).is_empty());
    assert!(crate::told_by_overview("# T\n\nNo overview.\n").is_empty());
}
