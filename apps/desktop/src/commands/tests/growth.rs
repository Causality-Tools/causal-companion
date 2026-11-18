//! Story S292: the graph's feed as the window reads it, what was added and what was taken back, in
//! order (E10-Graph-and-Wiki-Views.md).

use super::*;
use crate::testing::{EXTRACTED, NOTHING_EXTRACTED, script_finishing, script_probe};
use cc_ipc::GraphGrowth;
use std::time::{Duration, Instant};

/// A read that hands nothing, at `newest`.
fn nothing_at(newest: u32) -> GraphGrowth {
    GraphGrowth {
        nodes: vec![],
        edges: vec![],
        gone_nodes: vec![],
        gone_edges: vec![],
        newest,
        more: false,
        restart: false,
        hidden: 0,
    }
}

/// The feed is read on the views' own connection while the map holds the core's thread: here the
/// map's second model call is held open, and what its first reply stored is handed meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn the_feed_is_read_beside_a_map_whose_model_call_is_held_open() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("growth-mid-map").expect("temp");
    let core = crate::testing::core(&t);
    script_probe(&stub);
    add_host(&core, stub.url(), false, None)
        .await
        .expect("host added");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    // Watching from now, before anything was ever stored.
    assert_eq!(
        graph_growth(&core, p.id.clone(), None)
            .await
            .expect("newest"),
        nothing_at(0)
    );

    // The first document's reading stores two things and a link; the second's reply is held.
    stub.script_chat(ChatScript::answer(EXTRACTED));
    stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED).delayed(4000));
    for _ in 0..11 {
        stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED));
    }
    script_finishing(&stub);
    let frames = Arc::new(Mutex::new(Vec::new()));
    let job = {
        let (core, id, sink) = (core.clone(), p.id.clone(), frames.clone());
        tokio::spawn(async move {
            map_project(&core, 7, id, Arc::new(AtomicBool::new(false)), move |f| {
                sink.lock().expect("frames").push(f);
                true
            })
            .await
        })
    };

    // The window's beat: read what is new since the last number, until the link has come.
    let deadline = Instant::now() + Duration::from_secs(60);
    let (mut at, mut nodes, mut edges) = (0, Vec::new(), Vec::new());
    while edges.is_empty() {
        assert!(Instant::now() < deadline, "nothing was handed in a minute");
        let grown = graph_growth(&core, p.id.clone(), Some(at))
            .await
            .expect("read beside the map");
        assert!(grown.newest >= at && !grown.restart && !grown.more);
        assert!(grown.gone_nodes.is_empty() && grown.gone_edges.is_empty());
        at = grown.newest;
        nodes.extend(grown.nodes);
        edges.extend(grown.edges);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !job.is_finished()
            && !frames
                .lock()
                .expect("frames")
                .iter()
                .any(|f| matches!(f, JobFrame::Finished { .. })),
        "the map is still running: its second model call is held open"
    );
    assert_eq!(at, 3, "two things and a link, each under its own number");
    let drawn: Vec<(&str, &str, &str)> = nodes
        .iter()
        .map(|n| (n.id.as_str(), n.label.as_str(), n.kind.as_str()))
        .collect();
    assert_eq!(
        drawn,
        [
            ("PERSON:helen okafor", "Helen Okafor", "PERSON"),
            ("EVENT:exhibition opening", "Exhibition opening", "EVENT"),
        ],
        "in the order they were stored"
    );
    assert_eq!(edges.len(), 1);
    let link = edges[0].clone();
    assert_eq!(
        (
            link.id.as_str(),
            link.from.as_str(),
            link.kind.as_str(),
            link.to.as_str(),
            link.reason.as_str()
        ),
        (
            "PERSON:helen okafor|DECIDED|EVENT:exhibition opening",
            "PERSON:helen okafor",
            "DECIDED",
            "EVENT:exhibition opening",
            "She holds the authority to set the opening date."
        )
    );
    assert!(
        !serde_json::to_string(&link)
            .expect("json")
            .contains("evidence"),
        "the feed carries no evidence"
    );

    job.await.expect("joined").expect("mapped");
    // Nothing else changed the graph, and a replay from nothing hands what the slice holds.
    assert_eq!(
        graph_growth(&core, p.id.clone(), Some(at))
            .await
            .expect("after the map"),
        nothing_at(3)
    );
    let replay = graph_growth(&core, p.id.clone(), Some(0))
        .await
        .expect("replay");
    let slice = graph_slice(&core, p.id.clone(), None, 50)
        .await
        .expect("slice");
    let by_id = |mut nodes: Vec<GraphNodeView>| {
        nodes.sort_by(|a, b| a.id.cmp(&b.id));
        nodes
    };
    assert_eq!(
        by_id(replay.nodes),
        by_id(slice.nodes),
        "id, label, kind and date as the slice has them"
    );
    // A link's evidence is read when it is opened: the slice around either of its ends carries it.
    let around = graph_slice(&core, p.id.clone(), Some(link.from.clone()), 50)
        .await
        .expect("around");
    let opened = around
        .edges
        .iter()
        .find(|e| e.id == link.id)
        .expect("the same link, by the same id");
    assert_eq!(
        (opened.reason.as_str(), opened.evidence.len()),
        (link.reason.as_str(), 1)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_feed_names_what_was_taken_back_and_starts_again_from_a_number_it_does_not_hold() {
    let (_t, core) = core("cmd-growth");
    let (p, _) = mapped(&core).await;
    let id = p.id.clone();
    core.call(move |app, _| {
        let store = app.open_project(&id).map_err(fail)?;
        let g = Graph::new(&store).map_err(fail)?;
        let quote = |start: usize| NewEvidence {
            doc_id: "a-document".into(),
            start,
            end: start + 5,
            snippet: "words".into(),
        };
        let delay = g
            .add_node(
                NewNode::new("EVENT", "The delay")
                    .occurred_at("2026-03")
                    .with_evidence(quote(0)),
            )
            .map_err(fail)?;
        let launch = g
            .add_node(NewNode::new("EVENT", "Move the launch").with_evidence(quote(10)))
            .map_err(fail)?;
        g.add_edge(NewEdge {
            from: launch,
            kind: "CAUSED".into(),
            to: delay,
            reason: Reason::new("the launch moved, so the work slipped").map_err(fail)?,
            deterministic: false,
            evidence: vec![quote(20)],
        })
        .map_err(fail)?;
        Ok(())
    })
    .await
    .expect("stored");

    let first = graph_growth(&core, p.id.clone(), Some(0))
        .await
        .expect("growth");
    assert_eq!(
        serde_json::to_value(&first).expect("json"),
        serde_json::json!({
            "nodes": [
                {"id": "EVENT:the delay", "label": "The delay", "kind": "EVENT", "date": "2026-03", "drawn": true},
                {"id": "EVENT:move the launch", "label": "Move the launch", "kind": "EVENT", "drawn": true},
            ],
            "edges": [{
                "id": "EVENT:move the launch|CAUSED|EVENT:the delay",
                "from": "EVENT:move the launch",
                "to": "EVENT:the delay",
                "kind": "CAUSED",
                "reason": "the launch moved, so the work slipped",
            }],
            "goneNodes": [],
            "goneEdges": [],
            "newest": 3,
            "more": false,
            "restart": false,
            "hidden": 0,
        }),
        "what the window is handed, word for word"
    );
    assert_eq!(
        graph_growth(&core, p.id.clone(), None)
            .await
            .expect("newest"),
        nothing_at(3),
        "with no number, only the newest one"
    );

    // The document goes: its things and its link are taken back, named by the ids a slice gives.
    let id = p.id.clone();
    core.call(move |app, _| {
        let store = app.open_project(&id).map_err(fail)?;
        Graph::new(&store)
            .map_err(fail)?
            .retract_stale("a-document", &[])
            .map_err(fail)?;
        Ok(())
    })
    .await
    .expect("retracted");
    let mut after = graph_growth(&core, p.id.clone(), Some(first.newest))
        .await
        .expect("growth");
    after.gone_nodes.sort();
    assert_eq!(
        after,
        GraphGrowth {
            gone_nodes: vec!["EVENT:move the launch".into(), "EVENT:the delay".into()],
            gone_edges: vec!["EVENT:move the launch|CAUSED|EVENT:the delay".into()],
            ..nothing_at(6)
        }
    );
    // A view that never saw them is told nothing of them.
    assert_eq!(
        graph_growth(&core, p.id.clone(), Some(0))
            .await
            .expect("replay"),
        nothing_at(6)
    );

    // A number the record does not hold: start again from nothing.
    let again = graph_growth(&core, p.id.clone(), Some(7))
        .await
        .expect("beyond the record");
    assert_eq!(
        again,
        GraphGrowth {
            restart: true,
            ..nothing_at(6)
        }
    );
}

/// A project that is not there is refused in words, whichever way the feed is asked, and nothing is
/// handed.
#[tokio::test(flavor = "multi_thread")]
async fn the_feed_of_a_project_that_is_not_there_is_refused() {
    let (_t, core) = core("cmd-growth-refused");
    for since in [None, Some(0), Some(12)] {
        let refused = graph_growth(&core, "nope".into(), since).await.unwrap_err();
        assert_eq!(
            (
                refused.problem.as_str(),
                refused.message.as_str(),
                refused.next_step.as_str()
            ),
            (
                "desktop/no-such-project",
                "That project is not in your list any more.",
                "Choose another project, or make a new one."
            )
        );
    }
}
