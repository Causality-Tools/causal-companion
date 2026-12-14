//! Story S052: chapters hold every link and event in one stable part each (the Backlog's E09).

use super::*;
use crate::{NewEdge, NewEvidence, NewNode, NodeId, Reason};
use cc_store::ProjectStore;
use cc_store::testing::{TempDir, temp_project};

fn project(name: &str) -> (TempDir, ProjectStore) {
    temp_project(name).expect("project")
}

fn ev(doc: &str, start: usize, snippet: &str) -> NewEvidence {
    NewEvidence {
        doc_id: doc.into(),
        start,
        end: start + snippet.chars().count(),
        snippet: snippet.into(),
    }
}

fn link(g: &Graph<'_>, from: &NodeId, kind: &str, to: &NodeId, reason: &str, quote: NewEvidence) {
    g.add_edge(NewEdge {
        from: from.clone(),
        kind: kind.into(),
        to: to.clone(),
        reason: Reason::new(reason).expect("reason"),
        deterministic: false,
        evidence: vec![quote],
    })
    .expect("edge");
}

fn event(g: &Graph<'_>, name: &str, when: &str) -> NodeId {
    g.add_node(NewNode::new("EVENT", name).occurred_at(when))
        .expect("event")
}

/// Ada decided the delay; the missed delivery caused it; the delay caused the late launch. Apart
/// from it, a flood closed the depot.
fn story(g: &Graph<'_>) -> (NodeId, NodeId, NodeId, NodeId) {
    let ada = g
        .add_node(NewNode::new("PERSON", "Ada Byron"))
        .expect("ada");
    let miss = event(g, "Missed delivery", "2026-02-20");
    let delay = event(g, "The delay", "2026-03-01");
    let late = event(g, "Late launch", "2026-05-10");
    link(
        g,
        &ada,
        "DECIDED",
        &delay,
        "she signed the memo",
        ev("d1", 10, "Ada signed"),
    );
    link(
        g,
        &miss,
        "CAUSED",
        &delay,
        "the parts were late",
        ev("d1", 40, "parts late"),
    );
    link(
        g,
        &delay,
        "CAUSED",
        &late,
        "launch moved",
        ev("d2", 0, "moved to May"),
    );
    let flood = event(g, "The flood", "2026-08-02");
    let closed = event(g, "Depot closed", "2026-08-03");
    link(
        g,
        &flood,
        "CAUSED",
        &closed,
        "water in the yard",
        ev("d3", 5, "yard under water"),
    );
    (ada, miss, delay, late)
}

/// Each member and its handle, as the texts give them.
fn handles(g: &Graph<'_>) -> BTreeMap<String, String> {
    g.chapter_texts(&[])
        .expect("texts")
        .into_iter()
        .flat_map(|t| t.handles.into_iter().map(|(h, m)| (m, h)))
        .collect()
}

fn members(store: &ProjectStore) -> Vec<(String, i64)> {
    store
        .db()
        .rows(
            "SELECT member, chapter FROM chapter_member WHERE gone = 0 ORDER BY member",
            &[],
        )
        .expect("rows")
        .iter()
        .map(|r| (r.text(0).expect("member").to_string(), r.int(1).expect("n")))
        .collect()
}

fn chapter_of(store: &ProjectStore, member: &str) -> i64 {
    members(store)
        .into_iter()
        .find(|(m, _)| m == member)
        .unwrap_or_else(|| panic!("{member} is placed"))
        .1
}

#[test]
fn every_link_and_event_is_in_exactly_one_chapter_and_a_new_member_joins_what_it_touches() {
    let (_t, store) = project("chapters-members");
    let g = Graph::new(&store).expect("graph");
    let (_ada, _miss, delay, late) = story(&g);
    let first = g.sync_chapters().expect("sync");
    assert_eq!(
        (first.version, first.placed),
        (1, 9),
        "4 links and 5 events"
    );

    // Every link and every event has one row, so one chapter: the table allows a member no second.
    let placed = members(&store);
    let stats = g.stats().expect("stats");
    assert_eq!(placed.len() as i64, stats.edges + 5);
    for (m, _) in &placed {
        assert!(m.starts_with("e:") || m.starts_with("v:"), "{m}");
    }
    assert!(
        store
            .db()
            .exec(
                "INSERT INTO chapter_member (member, chapter, ord) VALUES (?, 1, 99)",
                &[placed[0].0.as_str().into()],
            )
            .is_err(),
        "a member cannot be placed twice"
    );
    let before = handles(&g);
    assert_eq!(before.len(), 9);

    // The same graph again places nothing, moves nothing and renders nothing.
    let again = g.sync_chapters().expect("again");
    assert_eq!((again.placed, again.rendered.len()), (0, 0));
    assert_eq!(handles(&g), before);

    // New members join the chapter of what they touch: a link at the delay its chapter, an event
    // the launch led to the launch's.
    let grace = g
        .add_node(NewNode::new("PERSON", "Grace Hopper"))
        .expect("grace");
    link(
        &g,
        &grace,
        "PARTICIPATED_IN",
        &delay,
        "she chaired it",
        ev("d1", 70, "Grace chaired"),
    );
    let refund = event(&g, "Refunds paid", "2026-06-01");
    link(
        &g,
        &late,
        "CAUSED",
        &refund,
        "buyers were promised May",
        ev("d2", 30, "promised May"),
    );
    let grown = g.sync_chapters().expect("grown");
    assert_eq!(grown.placed, 3);
    let delay_chapter = chapter_of(&store, "v:EVENT:the delay");
    assert_eq!(
        chapter_of(
            &store,
            "e:PERSON:grace hopper|PARTICIPATED_IN|EVENT:the delay"
        ),
        delay_chapter
    );
    assert_eq!(chapter_of(&store, "v:EVENT:refunds paid"), delay_chapter);
    assert_eq!(
        chapter_of(&store, "e:EVENT:late launch|CAUSED|EVENT:refunds paid"),
        delay_chapter
    );
    let after = handles(&g);
    assert_eq!(after.len(), 12);
    for (member, handle) in &before {
        assert_eq!(after.get(member), Some(handle), "{member} kept its handle");
    }
    assert_eq!(
        members(&store).len() as i64,
        g.stats().expect("stats").edges + 6
    );
}

#[test]
fn the_first_partition_follows_threads_then_time() {
    let (_t, store) = project("chapters-threads");
    let g = Graph::new(&store).expect("graph");
    story(&g);
    g.sync_chapters().expect("sync");
    // Two small threads share the chapter the earlier one opened, the earlier thread first, each in
    // date order with an event before the links at its date.
    let texts = g.chapter_texts(&[]).expect("texts");
    assert_eq!(texts.len(), 1);
    let t = &texts[0];
    assert_eq!(t.summary.title, "Missed delivery");
    assert_eq!(
        (t.summary.from.as_deref(), t.summary.to.as_deref()),
        (Some("2026-02-20"), Some("2026-08-03"))
    );
    assert_eq!((t.summary.links, t.summary.events), (4, 5));
    assert_eq!(t.summary.kinds[0], ("CAUSED".to_string(), 3));
    assert_eq!(t.summary.things, vec![("Ada Byron".to_string(), 1)]);
    assert_eq!(t.summary.chars, t.body.chars().count());
    let lines: Vec<&str> = t.body.lines().collect();
    assert_eq!(lines[0], r#"{"chapter":1}"#);
    assert_eq!(
        lines[1],
        r#"{"id":"c1.1","event":"Missed delivery","type":"EVENT","occurred_at":"2026-02-20"}"#
    );
    // A link carries its reason and the passage it quotes.
    assert!(
        t.body.contains(r#""from":"Missed delivery","type":"CAUSED","to":"The delay","reason":"the parts were late","evidence":[{"id":""#),
        "{}",
        t.body
    );
    assert!(t.body.contains(r#""doc":"d1","quote":"parts late"}"#));
    let at = |needle: &str| t.body.find(needle).unwrap_or_else(|| panic!("{needle}"));
    assert!(
        at("Late launch") < at("The flood"),
        "the earlier thread first"
    );
    assert!(at(r#""event":"The flood""#) < at("water in the yard"));
}

/// Three threads of two events each, one causing the other, in January, March and August: each too
/// long to share a chapter of 1,200 characters with another, so each has its own. Gives each thread's
/// first event.
fn three_chapters(g: &Graph<'_>) -> Vec<NodeId> {
    let reason = "because ".repeat(40);
    let firsts: Vec<NodeId> = [("Winter", "01"), ("Spring", "03"), ("Summer", "08")]
        .into_iter()
        .map(|(name, month)| {
            let first = event(g, &format!("{name} order"), &format!("2026-{month}-05"));
            let then = event(g, &format!("{name} delivery"), &format!("2026-{month}-20"));
            link(
                g,
                &first,
                "CAUSED",
                &then,
                &reason,
                ev("d1", 0, "so it went"),
            );
            first
        })
        .collect();
    let sync = g.sync_chapters_within(false, 1_200).expect("sync");
    assert_eq!((sync.chapters, sync.placed), (3, 9), "{sync:?}");
    firsts
}

#[test]
fn among_several_chapters_a_new_member_joins_the_one_it_touches() {
    let (_t, store) = project("chapters-several");
    let g = Graph::new(&store).expect("graph");
    let firsts = three_chapters(&g);
    let chapters: Vec<i64> = ["winter", "spring", "summer"]
        .iter()
        .map(|name| {
            let c = chapter_of(&store, &format!("v:EVENT:{name} order"));
            // Each thread is whole in its chapter.
            assert_eq!(chapter_of(&store, &format!("v:EVENT:{name} delivery")), c);
            assert_eq!(
                chapter_of(
                    &store,
                    &format!("e:EVENT:{name} order|CAUSED|EVENT:{name} delivery")
                ),
                c
            );
            c
        })
        .collect();
    assert_eq!(chapters, vec![1, 2, 3], "three chapters, none continued");
    let before = handles(&g);

    // A link at the middle thread's event joins the middle chapter: neither the lowest nor the last.
    let grace = g
        .add_node(NewNode::new("PERSON", "Grace Hopper"))
        .expect("grace");
    link(
        &g,
        &grace,
        "PARTICIPATED_IN",
        &firsts[1],
        "she placed it",
        ev("d2", 0, "Grace placed the order"),
    );
    // An event the first thread led to, with its link, joins the first chapter, not the last.
    let refund = event(&g, "Winter refund", "2026-09-01");
    link(
        &g,
        &firsts[0],
        "CAUSED",
        &refund,
        "it came late",
        ev("d2", 30, "refunded in September"),
    );
    let grown = g.sync_chapters_within(false, 1_200).expect("grown");
    assert_eq!((grown.placed, grown.chapters), (3, 3), "{grown:?}");
    assert_eq!(
        chapter_of(
            &store,
            "e:PERSON:grace hopper|PARTICIPATED_IN|EVENT:spring order"
        ),
        2
    );
    assert_eq!(chapter_of(&store, "v:EVENT:winter refund"), 1);
    assert_eq!(
        chapter_of(&store, "e:EVENT:winter order|CAUSED|EVENT:winter refund"),
        1
    );
    assert_eq!(grown.rendered, vec![1, 2], "the last chapter is as it was");

    // A link between two things that are not events joins the chapter where one of them lives:
    // Grace's, the middle one.
    let firm = g
        .add_node(NewNode::new("ORGANISATION", "Hopper and Co"))
        .expect("firm");
    link(
        &g,
        &grace,
        "PART_OF",
        &firm,
        "she founded it",
        ev("d2", 60, "her own firm"),
    );
    let more = g.sync_chapters_within(false, 1_200).expect("more");
    assert_eq!((more.placed, more.chapters), (1, 3), "{more:?}");
    assert_eq!(
        chapter_of(
            &store,
            "e:PERSON:grace hopper|PART_OF|ORGANISATION:hopper and co"
        ),
        2
    );
    let after = handles(&g);
    for (member, handle) in &before {
        assert_eq!(after.get(member), Some(handle), "{member} kept its handle");
    }
}

#[test]
fn what_touches_nothing_placed_shares_the_last_chapter_while_it_has_room() {
    let (_t, store) = project("chapters-new-ground");
    let g = Graph::new(&store).expect("graph");
    three_chapters(&g);
    let before = handles(&g);

    // A later map adds an event that touches nothing placed: it goes on in the last chapter, which
    // has room, so mapping a file at a time does not leave a chapter for each map.
    event(&g, "The audit", "2026-02-11");
    let one = g.sync_chapters_within(false, 1_200).expect("one");
    assert_eq!((one.placed, one.chapters), (1, 3), "{one:?}");
    assert_eq!(chapter_of(&store, "v:EVENT:the audit"), 3);
    assert_eq!(one.rendered, vec![3]);

    // A thread too long for the room left there opens a new chapter of its own, which continues
    // nothing; the next small one shares that.
    let reason = "because ".repeat(40);
    let strike = event(&g, "The strike", "2026-10-01");
    let closure = event(&g, "The closure", "2026-10-09");
    link(
        &g,
        &strike,
        "CAUSED",
        &closure,
        &reason,
        ev("d3", 0, "the gates shut"),
    );
    let two = g.sync_chapters_within(false, 1_200).expect("two");
    assert_eq!((two.placed, two.chapters), (3, 4), "{two:?}");
    assert_eq!(chapter_of(&store, "v:EVENT:the strike"), 4);
    assert_eq!(chapter_of(&store, "v:EVENT:the closure"), 4);
    let last = g.chapter_texts(&[4]).expect("texts").remove(0);
    assert_eq!(
        (last.summary.continues, last.summary.title.as_str()),
        (None, "The strike")
    );
    event(&g, "The inquiry", "2026-11-02");
    let three = g.sync_chapters_within(false, 1_200).expect("three");
    assert_eq!((three.placed, three.chapters), (1, 4), "{three:?}");
    assert_eq!(chapter_of(&store, "v:EVENT:the inquiry"), 4);

    let after = handles(&g);
    for (member, handle) in &before {
        assert_eq!(after.get(member), Some(handle), "{member} kept its handle");
    }
}

#[test]
fn threads_that_cross_in_time_are_kept_whole_not_cut_by_date() {
    // Two threads whose steps alternate in time: the order came in January and led to the delivery
    // in March; the flood came in February and led to the closure in April.
    let build = |g: &Graph<'_>| {
        let reason = "because ".repeat(40);
        let order = event(g, "The order", "2026-01-10");
        let flood = event(g, "The flood", "2026-02-10");
        let delivery = event(g, "The delivery", "2026-03-10");
        let closure = event(g, "The closure", "2026-04-10");
        link(
            g,
            &order,
            "CAUSED",
            &delivery,
            &reason,
            ev("d1", 0, "as ordered"),
        );
        link(
            g,
            &flood,
            "CONTRIBUTED_TO",
            &closure,
            &reason,
            ev("d2", 0, "yard under water"),
        );
    };
    let order_thread = [
        "v:EVENT:the order",
        "e:EVENT:the order|CAUSED|EVENT:the delivery",
        "v:EVENT:the delivery",
    ];
    let flood_thread = [
        "v:EVENT:the flood",
        "e:EVENT:the flood|CONTRIBUTED_TO|EVENT:the closure",
        "v:EVENT:the closure",
    ];

    // In chapters that hold one thread and not two, each thread has its own, the earlier first. Cut
    // by date alone, the first chapter would hold the order and the flood.
    let (_t, store) = project("chapters-crossing");
    let g = Graph::new(&store).expect("graph");
    build(&g);
    let sync = g.sync_chapters_within(false, 1_200).expect("sync");
    assert_eq!((sync.chapters, sync.placed), (2, 6), "{sync:?}");
    for m in order_thread {
        assert_eq!(chapter_of(&store, m), 1, "{m}");
    }
    for m in flood_thread {
        assert_eq!(chapter_of(&store, m), 2, "{m}");
    }
    let texts = g.chapter_texts(&[]).expect("texts");
    assert_eq!(
        (texts[0].summary.title.as_str(), texts[0].summary.continues),
        ("The order", None)
    );
    assert_eq!(
        (texts[1].summary.title.as_str(), texts[1].summary.continues),
        ("The flood", None)
    );
    assert_eq!(
        (
            texts[0].summary.from.as_deref(),
            texts[0].summary.to.as_deref()
        ),
        (Some("2026-01-10"), Some("2026-03-10"))
    );

    // In one chapter with room for both, the numbers tell the order they were placed in: the whole
    // of the earlier thread, then the whole of the later, each in its own time order. The text is
    // still read in date order.
    let (_t, store) = project("chapters-crossing-one");
    let g = Graph::new(&store).expect("graph");
    build(&g);
    assert_eq!(g.sync_chapters().expect("sync").chapters, 1);
    let placed = handles(&g);
    let numbered: Vec<&str> = order_thread
        .iter()
        .chain(&flood_thread)
        .map(|m| placed.get(*m).expect("placed").as_str())
        .collect();
    assert_eq!(numbered, ["c1.1", "c1.2", "c1.3", "c1.4", "c1.5", "c1.6"]);
    let body = &g.chapter_texts(&[]).expect("texts")[0].body;
    let at = |needle: &str| body.find(needle).unwrap_or_else(|| panic!("{needle}"));
    assert!(at(r#""event":"The order""#) < at(r#""event":"The flood""#));
    assert!(at(r#""event":"The flood""#) < at(r#""event":"The delivery""#));
    assert!(at(r#""event":"The delivery""#) < at(r#""event":"The closure""#));
}

#[test]
fn a_full_chapter_is_continued_never_split_and_no_handle_changes() {
    let (_t, store) = project("chapters-full");
    let g = Graph::new(&store).expect("graph");
    // One thread too long for a chapter of 2,000 characters: twelve events, each causing the next.
    let reason = "because ".repeat(40);
    let events: Vec<NodeId> = (0..12)
        .map(|i| {
            event(
                &g,
                &format!("Step {i:02}"),
                &format!("2026-01-{:02}", i + 1),
            )
        })
        .collect();
    for (i, pair) in events.windows(2).enumerate() {
        link(
            &g,
            &pair[0],
            "CAUSED",
            &pair[1],
            &reason,
            ev("d1", i * 10, "so it went"),
        );
    }
    let first = g.sync_chapters_within(false, 2_000).expect("sync");
    assert!(first.chapters > 2, "{first:?}");
    let texts = g.chapter_texts(&[]).expect("texts");
    assert_eq!(texts.len(), first.chapters);
    for (i, t) in texts.iter().enumerate() {
        assert!(
            t.summary.chars <= 2_000 + 60,
            "{} characters",
            t.summary.chars
        );
        if i == 0 {
            assert_eq!(
                (t.summary.continues, t.summary.title.as_str()),
                (None, "Step 00")
            );
        } else {
            // Each further chapter continues the one before it, under the thread's own name.
            assert_eq!(t.summary.continues, Some(texts[i - 1].summary.n));
            assert_eq!(t.summary.title, "Step 00 (continued)");
            assert!(t.body.starts_with(&format!(
                "{{\"chapter\":{},\"continues\":{}}}\n",
                t.summary.n,
                texts[i - 1].summary.n
            )));
        }
    }
    let before = handles(&g);
    let first_chapter: Vec<(String, i64)> = members(&store)
        .into_iter()
        .filter(|(_, c)| *c == 1)
        .collect();

    // More joins the first, full chapter's thread: it goes on at the thread's end, in the last
    // continuation or a new one, and nothing already placed moves.
    let ada = g
        .add_node(NewNode::new("PERSON", "Ada Byron"))
        .expect("ada");
    for e in &events[..4] {
        link(
            &g,
            &ada,
            "PARTICIPATED_IN",
            e,
            &reason,
            ev("d2", 0, "Ada was there"),
        );
    }
    let grown = g.sync_chapters_within(false, 2_000).expect("grown");
    assert_eq!(grown.placed, 4);
    assert!(
        grown.chapters > first.chapters,
        "a new continuation was opened"
    );
    let after = handles(&g);
    for (member, handle) in &before {
        assert_eq!(after.get(member), Some(handle), "{member} kept its handle");
    }
    let still: Vec<(String, i64)> = members(&store)
        .into_iter()
        .filter(|(_, c)| *c == 1)
        .collect();
    assert_eq!(still, first_chapter, "the full chapter holds what it held");
    let last = g.chapter_texts(&[]).expect("texts").pop().expect("last");
    assert!(last.summary.n > 1 && last.summary.continues.is_some());
    assert!(last.body.contains("Ada was there"));
    // Only the chapters the new members joined were rendered again.
    assert!(!grown.rendered.contains(&1), "{:?}", grown.rendered);
}

#[test]
fn chapter_text_is_rebuilt_byte_for_byte_and_only_a_changed_chapter_is_rendered_again() {
    let (_t, store) = project("chapters-text");
    let g = Graph::new(&store).expect("graph");
    let (ada, miss, ..) = story(&g);
    let first = g.sync_chapters_within(false, 600).expect("sync");
    assert!(first.chapters >= 2, "{first:?}");
    let texts = g.chapter_texts(&[]).expect("texts");

    // The text is derived: dropped, the next sync gives the same bytes under the same handles.
    g.drop_chapter_text().expect("dropped");
    assert!(g.chapter_texts(&[]).expect("none").is_empty());
    let rebuilt = g.sync_chapters_within(false, 600).expect("rebuilt");
    assert_eq!(
        (rebuilt.placed, rebuilt.rendered.len()),
        (0, first.chapters)
    );
    assert_eq!(g.chapter_texts(&[]).expect("texts"), texts);

    // A new link changes one chapter's text: that one is rendered again, and no other.
    link(&g, &ada, "PARTICIPATED_IN", &miss, "x", ev("d1", 90, "Ada"));
    let changed = g.sync_chapters_within(false, 600).expect("changed");
    assert_eq!(changed.rendered.len(), 1);
    let joined = chapter_of(
        &store,
        "e:PERSON:ada byron|PARTICIPATED_IN|EVENT:missed delivery",
    );
    assert_eq!(changed.rendered, vec![joined]);
    let now = g.chapter_texts(&[]).expect("texts");
    for (was, is) in texts.iter().zip(&now) {
        if was.summary.n == joined {
            assert_ne!(was.summary.fingerprint, is.summary.fingerprint);
        } else {
            assert_eq!(was, is, "chapter {} is as it was", was.summary.n);
        }
    }
}

#[test]
fn a_member_the_graph_lets_go_keeps_its_number_and_a_handle_is_checked_against_the_graph_now() {
    let (_t, store) = project("chapters-gone");
    let g = Graph::new(&store).expect("graph");
    let (_ada, _miss, delay, late) = story(&g);
    g.sync_chapters().expect("sync");
    let before = handles(&g);
    let moved = "e:EVENT:the delay|CAUSED|EVENT:late launch";
    let handle = before.get(moved).expect("placed").clone();
    let kept = g.chapter_fingerprints().expect("fingerprints");
    assert_eq!(
        kept.get(&1),
        Some(&g.chapters().expect("chapters")[0].fingerprint),
        "the text is as the graph makes it"
    );

    // The document the link rested on goes: before any sync the handle is said to be gone, and the
    // chapter's fingerprint is no longer the one its text was rendered under.
    g.retract_stale("d2", &[]).expect("retracted");
    let cited = [
        handle.clone(),
        "c1.1".to_string(),
        "c9.9".to_string(),
        "x".to_string(),
    ];
    let checked = g.chapter_handles(&cited).expect("handles");
    assert_eq!(
        checked.gone,
        vec![handle.clone(), "c9.9".to_string(), "x".to_string()]
    );
    assert_eq!(
        checked.live.get("c1.1").map(String::as_str),
        Some("v:EVENT:missed delivery")
    );
    assert_ne!(g.chapter_fingerprints().expect("now").get(&1), kept.get(&1));

    // A read brings the chapter up to the graph first: the line is gone from the text.
    let read = g.read_chapters(&[1]).expect("read");
    assert!(!read[0].body.contains("launch moved"), "{}", read[0].body);
    assert!(!read[0].handles.contains_key(&handle));
    assert_eq!(
        g.chapter_fingerprints().expect("now").get(&1),
        Some(&read[0].summary.fingerprint)
    );

    // Its number is not given to another: a new member takes the next one.
    let grace = g
        .add_node(NewNode::new("PERSON", "Grace Hopper"))
        .expect("grace");
    link(
        &g,
        &grace,
        "PARTICIPATED_IN",
        &delay,
        "she chaired it",
        ev("d1", 70, "Grace chaired"),
    );
    let grown = g.sync_chapters().expect("grown");
    assert_eq!((grown.placed, grown.gone), (1, 0));
    let now = handles(&g);
    assert_eq!(
        now.get("e:PERSON:grace hopper|PARTICIPATED_IN|EVENT:the delay")
            .map(String::as_str),
        Some("c1.10")
    );
    assert!(!now.values().any(|h| *h == handle));

    // Read again, the link is back under the handle it had.
    link(
        &g,
        &delay,
        "CAUSED",
        &late,
        "launch moved",
        ev("d2", 0, "moved to May"),
    );
    let back = g.sync_chapters().expect("back");
    assert_eq!((back.placed, back.back), (0, 1));
    assert_eq!(handles(&g).get(moved), Some(&handle));
    assert!(
        g.chapter_handles(std::slice::from_ref(&handle))
            .expect("handles")
            .gone
            .is_empty()
    );
}

#[test]
fn a_search_finds_a_chapter_by_its_words_never_by_a_lines_field_names() {
    let (_t, store) = project("chapters-search");
    let g = Graph::new(&store).expect("graph");
    story(&g);
    g.sync_chapters().expect("sync");
    let hits = g
        .search_chapters("who signed the memo?", 5)
        .expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].n, hits[0].title.as_str()), (1, "Missed delivery"));
    // A passage's words are found; "reason" and "evidence", which every line's JSON carries, are not.
    assert_eq!(
        g.search_chapters("yard under water", 5)
            .expect("quote")
            .len(),
        1
    );
    assert!(
        g.search_chapters("reason evidence quote", 5)
            .expect("none")
            .is_empty()
    );
    assert!(g.search_chapters("  ", 5).expect("blank").is_empty());
}

#[test]
fn partitioning_from_scratch_is_a_new_version() {
    let (_t, store) = project("chapters-version");
    let g = Graph::new(&store).expect("graph");
    story(&g);
    assert_eq!(g.sync_chapters().expect("sync").version, 1);
    let again = g.rechapter().expect("rechapter");
    assert_eq!((again.version, again.placed), (2, 9));
    assert_eq!(g.sync_chapters().expect("sync").version, 2);
    assert_eq!(members(&store).len(), 9);
}
