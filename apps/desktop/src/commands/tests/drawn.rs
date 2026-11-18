//! Story S301: the core chooses which things are drawn beyond 2,000, and the window is handed only those
//! (E10-Graph-and-Wiki-Views.md).

use super::*;

/// Three things where two are drawn: A and B take the room, C is stored after and waits, though it
/// gains two links (to A and to B) and so is the best connected.
async fn two_of_three(core: &Core) -> ProjectSummary {
    let (p, _) = mapped(core).await;
    let id = p.id.clone();
    core.call(move |app, _| {
        let store = app.open_project(&id).map_err(fail)?;
        let g = Graph::new(&store).map_err(fail)?;
        g.set_drawn_most(2).map_err(fail)?;
        let a = g.add_node(NewNode::new("EVENT", "A")).map_err(fail)?;
        let b = g.add_node(NewNode::new("EVENT", "B")).map_err(fail)?;
        let c = g.add_node(NewNode::new("EVENT", "C")).map_err(fail)?;
        for to in [a, b] {
            g.add_edge(NewEdge {
                from: c.clone(),
                kind: "CAUSED".into(),
                to,
                reason: Reason::new("one led to the other").map_err(fail)?,
                deterministic: true,
                evidence: vec![],
            })
            .map_err(fail)?;
        }
        Ok(())
    })
    .await
    .expect("stored");
    p
}

fn marks(slice: &GraphSlice) -> Vec<(String, Option<bool>)> {
    let mut marks: Vec<_> = slice
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.drawn))
        .collect();
    marks.sort();
    marks
}

#[tokio::test(flavor = "multi_thread")]
async fn the_feed_hands_only_what_is_drawn_and_the_slice_marks_each_thing() {
    let (_t, core) = core("cmd-drawn");
    let p = two_of_three(&core).await;
    let fed = graph_growth(&core, p.id.clone(), Some(0))
        .await
        .expect("growth");
    let ids: Vec<&str> = fed.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids, ["EVENT:a", "EVENT:b"]);
    assert!(fed.edges.is_empty(), "no link has both its ends drawn");
    assert!(fed.nodes.iter().all(|n| n.drawn == Some(true)));
    assert_eq!(
        fed.hidden, 1,
        "the count of what is not shown is the core's"
    );
    assert_eq!(
        graph_growth(&core, p.id.clone(), None)
            .await
            .expect("newest")
            .hidden,
        1
    );
    let slice = graph_slice(&core, p.id.clone(), None, 50)
        .await
        .expect("slice");
    assert_eq!(
        marks(&slice),
        [
            ("EVENT:a".to_string(), Some(true)),
            ("EVENT:b".to_string(), Some(true)),
            ("EVENT:c".to_string(), Some(false)),
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn as_a_map_ends_the_best_connected_are_drawn_and_the_feed_tells_what_left_and_joined() {
    let (_t, core) = core("cmd-drawn-map");
    let p = two_of_three(&core).await;
    let at = graph_growth(&core, p.id.clone(), Some(0))
        .await
        .expect("growth")
        .newest;
    // A map, which here has no model to ask: as it ends the drawn set is chosen afresh all the same.
    map_project(
        &core,
        2,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        |_| true,
    )
    .await
    .expect("mapped");
    let told = graph_growth(&core, p.id.clone(), Some(at))
        .await
        .expect("growth");
    // C (two links) and A (one, stored before B) are drawn now: B leaves, C joins with its link to A.
    assert_eq!(told.gone_nodes, ["EVENT:b"]);
    assert!(
        told.gone_edges.is_empty(),
        "B had no drawn link to take back"
    );
    let joined: Vec<&str> = told.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(joined, ["EVENT:c"]);
    let linked: Vec<&str> = told.edges.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(linked, ["EVENT:c|CAUSED|EVENT:a"]);
    assert_eq!(told.hidden, 1);
}
