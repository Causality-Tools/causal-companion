//! The contracts fit together: a mapped folder's chunk, a scripted extraction answer, validated, stored
//! in the graph, and its evidence opening the document's parsed text at the same characters.

use cc_extract::{Passage, validate};
use cc_graph::{EvidenceOf, Graph, Ontology};
use cc_store::testing::{TempDir, temp_project};

#[test]
fn a_mapped_chunk_becomes_evidenced_graph_rows() {
    let folder = TempDir::new("flow-folder").expect("folder");
    std::fs::write(
        folder.path().join("memo.md"),
        "# Memo\n\nCaf\u{e9} owner Ada Byron decided to delay the launch.\n\nThe parts arrived late, which caused the delay.",
    )
    .expect("write");
    let (_t, store) = temp_project("flow").expect("project");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");
    let doc = &cc_ingest::documents(&store).expect("docs")[0];
    let chunk = &cc_ingest::chunks(&store, &doc.id).expect("chunks")[0];

    let raw = r#"{"entities": [
        {"type": "PERSON", "name": "Ada Byron", "quote": "Ada Byron"},
        {"type": "EVENT", "name": "the delay", "quote": "decided to delay the launch"},
        {"type": "EVENT", "name": "late parts", "quote": "The parts arrived late"}],
      "relations": [
        {"from": "Ada Byron", "type": "DECIDED", "to": "the delay", "reason": "she made the call", "quote": "Ada Byron decided to delay"},
        {"from": "late parts", "type": "CAUSED", "to": "the delay", "reason": "the memo says so", "quote": "which caused the delay"}]}"#;
    let passage = Passage {
        doc_id: &chunk.doc_id,
        start: chunk.start,
        text: &chunk.text,
    };
    let (nodes, edges, drops) = validate(raw, &passage, &Ontology::base());
    assert!(drops.is_empty(), "{drops:?}");

    let graph = Graph::new(&store).expect("graph");
    for n in nodes {
        graph.add_node(n).expect("node");
    }
    let first = edges[0].clone();
    for e in edges {
        graph.add_edge(e).expect("edge");
    }
    let spans = graph
        .evidence(&EvidenceOf::Edge {
            from: first.from,
            kind: first.kind,
            to: first.to,
        })
        .expect("evidence");
    let text = cc_ingest::parsed(&store, &doc.id)
        .expect("parsed")
        .expect("text")
        .text;
    let at: String = text
        .chars()
        .skip(spans[0].start)
        .take(spans[0].end - spans[0].start)
        .collect();
    assert_eq!(at, "Ada Byron decided to delay");
    assert_eq!(spans[0].snippet, at);
}
