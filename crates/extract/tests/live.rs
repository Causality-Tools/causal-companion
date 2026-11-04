//! A live check of the extraction step against a real Ollama: runs only with `CC_LIVE_OLLAMA=<url>` and
//! `CC_LIVE_MODEL=<name>` set, otherwise passes without calling anything. The model call goes through
//! cc-models' client and egress's gateway (only egress opens sockets).
//! `CC_LIVE_OLLAMA=http://100.79.174.118:31434 CC_LIVE_MODEL=qwen3.8:27b cargo test -p cc-extract --test live -- --nocapture`

use cc_catalogue::{Catalogued, Entry};
use cc_egress::{EgressConfig, Gateway, HostPort, Mode, OutboundLog};
use cc_extract::{ExtractReport, extract_document};
use cc_graph::{EvidenceOf, Graph, Ontology};
use cc_models::{ChatMessage, ChatRequest, HostConfig, OllamaClient};
use cc_store::testing::temp_project;
use serde_json::Value;
use std::path::Path;

fn live() -> Option<(OllamaClient, String)> {
    let url = std::env::var("CC_LIVE_OLLAMA").ok()?;
    let model = std::env::var("CC_LIVE_MODEL").ok()?;
    let gw = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![HostPort::from_url(&url).ok()?],
        },
        OutboundLog::memory().0,
    )
    .ok()?;
    let host = HostConfig {
        id: "live".into(),
        base_url: url,
        trusted_for_private: false,
    };
    Some((OllamaClient::new(gw, host), model))
}

#[tokio::test]
async fn live_extraction_of_two_demo_documents() {
    let Some((client, model)) = live() else {
        return;
    };
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/demo-folder");
    let (_t, store) = temp_project("live-extract").expect("project");
    cc_ingest::map_folder(&folder, &store, |_| {}).expect("map");
    let ontology = Ontology::base();
    let call = async |system: &str, user: &str, schema: &Value| -> Result<String, Entry> {
        let req = ChatRequest {
            model: model.clone(),
            system: Some(system.to_string()),
            messages: vec![ChatMessage::user(user)],
            format: None,
            think: false,
            num_ctx: 16_384,
        };
        let started = std::time::Instant::now();
        let r = client
            .chat_json(&req, schema)
            .await
            .map_err(|e| e.entry())?;
        println!(
            "  call: {:.0} s, {} tokens in, {} out, retried: {}",
            started.elapsed().as_secs_f32(),
            r.reply.usage.tokens_in,
            r.reply.usage.tokens_out,
            r.retried
        );
        Ok(r.value.to_string())
    };
    let mut total = ExtractReport::default();
    for path in [
        "09-steering-group-minutes.docx",
        "03-display-cases-revised-date.eml",
    ] {
        let doc = cc_ingest::document_by_path(&store, path)
            .expect("ok")
            .expect(path);
        let r = extract_document(&store, &doc.id, &ontology, &call, |_| {})
            .await
            .expect("extract");
        println!(
            "{path}: parts {}, nodes +{}, edges +{}, merged {}, drops {:?}, failures {:?}",
            r.parts_done, r.nodes_added, r.edges_added, r.merged, r.drops, r.failures
        );
        total.nodes_added += r.nodes_added;
        total.edges_added += r.edges_added;
        for (k, v) in r.drops {
            *total.drops.entry(k).or_insert(0) += v;
        }
    }
    let graph = Graph::new(&store).expect("graph");
    let mut edges = Vec::new();
    // Every edge, through each node's outgoing neighbourhood.
    for r in store
        .db()
        .rows("SELECT id FROM graph_node ORDER BY id", &[])
        .expect("nodes")
    {
        let id = cc_graph::NodeId::from_stored(r.text(0).expect("id"));
        println!("node {id}");
        for nb in graph.neighbourhood(&id, &[], 1_000).expect("walk").items {
            if nb.direction == cc_graph::Direction::Out {
                edges.push(nb.edge);
            }
        }
    }
    for e in &edges {
        let ev = graph
            .evidence(&EvidenceOf::Edge {
                from: e.from.clone(),
                kind: e.kind.clone(),
                to: e.to.clone(),
            })
            .expect("evidence");
        println!(
            "edge {} -{}-> {} | {} | {:?}",
            e.from,
            e.kind,
            e.to,
            e.reason.as_str(),
            ev.iter().map(|x| x.snippet.as_str()).collect::<Vec<_>>()
        );
    }
    let decided = edges
        .iter()
        .filter(|e| e.kind == "DECIDED" && e.from.as_str().contains("okafor"))
        .count();
    let causes = edges
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "CAUSED" | "CONTRIBUTED_TO"))
        .count();
    println!(
        "total: nodes +{}, edges +{}, drops {:?}; decision edges from Okafor: {decided}; cause edges: {causes}",
        total.nodes_added, total.edges_added, total.drops
    );
    assert!(total.nodes_added > 0 && total.edges_added > 0);
}
