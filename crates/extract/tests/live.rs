//! A live check of the extraction step against a real Ollama: runs only with `CC_LIVE_OLLAMA=<url>` and
//! `CC_LIVE_MODEL=<name>` set, otherwise passes without calling anything. The model call goes through
//! cc-models' client and egress's gateway (only egress opens sockets).
//! `CC_LIVE_OLLAMA=http://<your-ollama-host>:<port> CC_LIVE_MODEL=<model> cargo test -p cc-extract --test live -- --nocapture`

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
        api_key: None,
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
            purpose: cc_models::ChatPurpose::ExtractPart,
            model: model.clone(),
            system: Some(system.to_string()),
            messages: vec![ChatMessage::user(user)],
            format: None,
            think: false,
            num_ctx: 16_384,
            max_reply: None,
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

/// Maps every parsed file of the demo folder, then prints the whole graph for checking against
/// `samples/demo-folder.key.md`: every node with its date and identity, every edge with its reason,
/// evidence and source document.
#[tokio::test]
async fn live_map_of_the_whole_demo_folder() {
    let Some((client, model)) = live() else {
        return;
    };
    if std::env::var("CC_LIVE_FULL").is_err() {
        println!("set CC_LIVE_FULL=1 to map the whole folder");
        return;
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/demo-folder");
    let (_t, store) = temp_project("live-full").expect("project");
    let mapped = cc_ingest::map_folder(&folder, &store, |_| {}).expect("map");
    println!(
        "mapped: {} parsed, {} not read",
        mapped.parsed,
        mapped.unreadable.len()
    );
    let ontology = Ontology::base();
    let call = async |system: &str, user: &str, schema: &Value| -> Result<String, Entry> {
        let req = ChatRequest {
            purpose: cc_models::ChatPurpose::ExtractPart,
            model: model.clone(),
            system: Some(system.to_string()),
            messages: vec![ChatMessage::user(user)],
            format: None,
            think: false,
            num_ctx: 16_384,
            max_reply: None,
        };
        let r = client
            .chat_json(&req, schema)
            .await
            .map_err(|e| e.entry())?;
        Ok(r.value.to_string())
    };
    let started = std::time::Instant::now();
    let r = cc_extract::extract_all(&store, &ontology, &call, |p| {
        println!(
            "  {} part {}/{} ({:.0} s)",
            p.doc_id,
            p.done,
            p.total,
            started.elapsed().as_secs_f32()
        )
    })
    .await
    .expect("extract");
    println!(
        "extract_all: {:.0} s; parts {}, nodes +{}, edges +{}, merged {}, identities linked {}, unsure {}, drops {:?}, failures {:?}",
        started.elapsed().as_secs_f32(),
        r.parts_done,
        r.nodes_added,
        r.edges_added,
        r.merged,
        r.identities_linked,
        r.identities_unsure,
        r.drops,
        r.failures
    );
    let docs: std::collections::BTreeMap<String, String> = cc_ingest::documents(&store)
        .expect("docs")
        .into_iter()
        .map(|d| (d.id, d.path))
        .collect();
    let graph = Graph::new(&store).expect("graph");
    println!("\n== nodes");
    for row in store
        .db()
        .rows("SELECT id FROM graph_node ORDER BY id", &[])
        .expect("nodes")
    {
        let id = cc_graph::NodeId::from_stored(row.text(0).expect("id"));
        let n = graph.node(&id).expect("node").expect("there");
        let class = graph.identity(&id).expect("identity");
        println!(
            "{id}{}{}{}",
            n.occurred_at
                .map(|d| format!(
                    " @{d}{}",
                    if n.date_inferred {
                        " (document's date)"
                    } else {
                        ""
                    }
                ))
                .unwrap_or_default(),
            if class.len() > 1 {
                format!(
                    " same as {:?}",
                    class
                        .iter()
                        .filter(|c| **c != id)
                        .map(|c| c.as_str())
                        .collect::<Vec<_>>()
                )
            } else {
                String::new()
            },
            {
                let a = graph.aliases(&id).expect("aliases");
                if a.is_empty() {
                    String::new()
                } else {
                    format!(" aliases {a:?}")
                }
            }
        );
    }
    println!("\n== edges");
    for row in store
        .db()
        .rows(
            "SELECT from_id, type, to_id FROM graph_edge ORDER BY type, from_id, to_id",
            &[],
        )
        .expect("edges")
    {
        let (f, k, t) = (
            cc_graph::NodeId::from_stored(row.text(0).expect("f")),
            row.text(1).expect("k").to_string(),
            cc_graph::NodeId::from_stored(row.text(2).expect("t")),
        );
        let e = graph.edge(&f, &k, &t).expect("edge").expect("there");
        let ev = graph
            .evidence(&EvidenceOf::Edge {
                from: f.clone(),
                kind: k.clone(),
                to: t.clone(),
            })
            .expect("evidence");
        println!(
            "{f} -{k}-> {t} | {} | {}",
            e.reason.as_str(),
            ev.iter()
                .map(|x| format!(
                    "[{}] \"{}\"",
                    docs.get(&x.doc_id).map(String::as_str).unwrap_or("?"),
                    x.snippet
                ))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    println!("\n== timeline");
    for n in graph
        .timeline(&Default::default(), 500)
        .expect("timeline")
        .items
    {
        println!(
            "{} {}{}",
            n.occurred_at.unwrap_or_default(),
            n.id,
            if n.date_inferred {
                " (document's date)"
            } else {
                ""
            }
        );
    }
    let okafor = graph.resolve("the Director", 5).expect("resolve");
    println!(
        "\nresolve(\"the Director\") -> {:?}",
        okafor
            .items
            .iter()
            .map(|n| n.id.as_str())
            .collect::<Vec<_>>()
    );
    if let Some(o) = okafor.items.first() {
        for nb in graph
            .neighbourhood(&o.id, &["DECIDED"], 50)
            .expect("walk")
            .items
        {
            println!("  decided: {} | {}", nb.node.id, nb.edge.reason.as_str());
        }
    }
    assert!(r.nodes_added > 0);
}

/// Joins the same event across documents on the real graph of the five documents that tell of the
/// postponement and the café: every candidate pair is put to the local System One model (`tev1:4b`
/// through `/v1/systemone`) and to the chat model, and the chat model's judgements are applied.
/// `CC_LIVE_EVENTS=1`, with `CC_LIVE_SYSTEMONE=http://localhost:11434` to include System One.
#[tokio::test]
async fn live_event_identity() {
    use cc_graph::{DEFAULT_LINE, Judgement};
    use cc_models::{Answer, DecisionModel, OllamaSystemOne, Question};
    let Some((client, model)) = live() else {
        return;
    };
    if std::env::var("CC_LIVE_EVENTS").is_err() {
        println!("set CC_LIVE_EVENTS=1 to judge events");
        return;
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/demo-folder");
    let (_t, store) = temp_project("live-events").expect("project");
    cc_ingest::map_folder(&folder, &store, |_| {}).expect("map");
    let ontology = Ontology::base();
    let call = async |system: &str, user: &str, schema: &Value| -> Result<String, Entry> {
        let req = ChatRequest {
            purpose: cc_models::ChatPurpose::ExtractPart,
            model: model.clone(),
            system: Some(system.to_string()),
            messages: vec![ChatMessage::user(user)],
            format: None,
            think: false,
            num_ctx: 16_384,
            max_reply: None,
        };
        Ok(client
            .chat_json(&req, schema)
            .await
            .map_err(|e| e.entry())?
            .value
            .to_string())
    };
    let started = std::time::Instant::now();
    for path in [
        "04-harbour-cafe-notice.txt",
        "09-steering-group-minutes.docx",
        "10-project-log.md",
        "11-volunteer-newsletter.txt",
        "12-director-correction.md",
    ] {
        let doc = cc_ingest::document_by_path(&store, path)
            .expect("ok")
            .expect(path);
        extract_document(&store, &doc.id, &ontology, &call, |_| {})
            .await
            .expect("extract");
    }
    println!(
        "extracted five documents in {:.0} s",
        started.elapsed().as_secs_f32()
    );
    let graph = Graph::new(&store).expect("graph");
    let pairs = graph
        .event_pairs(cc_graph::DEFAULT_PAIR_CAP)
        .expect("pairs");
    println!("{} candidate pairs", pairs.len());

    // The chat model's judge.
    let schema = serde_json::json!({"type": "object", "required": ["same", "confidence"],
        "properties": {"same": {"type": "boolean"}, "confidence": {"type": "number"}}});
    let chat_judge = async |q: &str, a: &str, b: &str| -> Result<Judgement, Entry> {
        let req = ChatRequest {
            purpose: cc_models::ChatPurpose::ExtractPart,
            model: model.clone(),
            system: Some("You answer one yes-or-no question about two descriptions, in JSON: `same`, and `confidence` from 0 to 1 that your answer is right.".into()),
            messages: vec![ChatMessage::user(format!("{q}\n\nA: {a}\n\nB: {b}"))],
            format: None,
            think: false,
            num_ctx: 8_192,
            max_reply: None,
        };
        let v = client
            .chat_json(&req, &schema)
            .await
            .map_err(|e| e.entry())?
            .value;
        Ok(Judgement {
            same: v["same"].as_bool().unwrap_or(false),
            confidence: v["confidence"].as_f64().unwrap_or(0.0),
        })
    };
    // The System One judge, when a local decision model is offered.
    let s1 = std::env::var("CC_LIVE_SYSTEMONE").ok().and_then(|url| {
        let gw = Gateway::new(
            EgressConfig {
                mode: Mode::Standard,
                model_hosts: vec![HostPort::from_url(&url).ok()?],
            },
            OutboundLog::memory().0,
        )
        .ok()?;
        let host = HostConfig {
            id: "local".into(),
            base_url: url,
            trusted_for_private: false,
            api_key: None,
        };
        Some(OllamaSystemOne::new(OllamaClient::new(gw, host), "tev1:4b"))
    });
    let s1_judge = async |q: &str, a: &str, b: &str| -> Result<Judgement, Entry> {
        let Some(s1) = &s1 else {
            return Err(Entry::new(
                "live/no-systemone",
                "No System One host was given.",
                "Set CC_LIVE_SYSTEMONE.",
            ));
        };
        let qs = [(
            "same".to_string(),
            Question::Noul {
                instructions: q.to_string(),
            },
        )]
        .into_iter()
        .collect();
        let answers = s1
            .decide(&format!("A: {a}\n\nB: {b}"), &qs)
            .await
            .map_err(|e| e.entry())?;
        match answers.get("same") {
            Some(Answer::Noul { yes, .. }) => Ok(Judgement {
                same: *yes >= 0.5,
                confidence: yes.max(1.0 - yes),
            }),
            other => Err(Entry::new(
                "live/systemone",
                format!("System One gave {other:?}"),
                "",
            )),
        }
    };
    // System One first; the chat model only where System One is unsure (or cannot answer).
    let mixed = std::env::var("CC_LIVE_SYSTEMONE").is_ok();
    let started = std::time::Instant::now();
    let report = if mixed {
        graph
            .join_events_mixed(
                &s1_judge,
                &chat_judge,
                DEFAULT_LINE,
                cc_graph::DEFAULT_PAIR_CAP,
            )
            .await
    } else {
        graph
            .join_events(&chat_judge, DEFAULT_LINE, cc_graph::DEFAULT_PAIR_CAP)
            .await
    }
    .expect("join");
    println!(
        "join_events ({}): {:.0} s; passes {}, candidates {}, judged {}, by System One {}, by the chat model {}, linked {}, unsure {}, failures {}, stopped at cap {}",
        if mixed { "mixed" } else { "chat" },
        started.elapsed().as_secs_f32(),
        report.passes,
        report.candidates,
        report.judged,
        report.by_system_one,
        report.by_chat,
        report.linked.len(),
        report.unsure.len(),
        report.failures.len(),
        report.stopped_at_cap
    );
    for l in &report.linked {
        println!("  linked {} = {} | {}", l.from, l.to, l.reason);
    }
    for u in &report.unsure {
        println!(
            "  unsure {} / {} (same {}, {:.2})",
            u.a, u.b, u.same, u.confidence
        );
    }
    for r in store.db().rows("SELECT id FROM graph_node WHERE type = 'EVENT' AND (id LIKE '%postpone%' OR id LIKE '%cafe%' OR id LIKE '%reopen%' OR id LIKE '%meeting%' OR id LIKE '%inspection%' OR id LIKE '%storm%') ORDER BY id", &[]).expect("events") {
        let id = cc_graph::NodeId::from_stored(r.text(0).expect("id"));
        println!("identity of {id}: {:?}", graph.identity(&id).expect("identity").iter().map(|n| n.as_str()).collect::<Vec<_>>());
    }
}
