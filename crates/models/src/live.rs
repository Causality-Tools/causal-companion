//! Live tests against a real Ollama: run only with `CC_LIVE_OLLAMA=<url>` and
//! `CC_LIVE_MODEL=<name>` set, otherwise they pass without calling anything.
//! `CC_LIVE_OLLAMA=http://<your-ollama-host>:<port> CC_LIVE_MODEL=<model> cargo test -p cc-models live -- --nocapture`
//! (set `CC_LIVE_OLLAMA` to your own host; no address is kept in the source)

use super::*;
use cc_egress::{EgressConfig, Mode, OutboundLog};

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
        id: "live".to_string(),
        base_url: url,
        trusted_for_private: false,
        api_key: None,
    };
    Some((OllamaClient::new(gw, host), model))
}

#[tokio::test]
async fn live_version_and_probe() {
    let Some((c, model)) = live() else {
        return;
    };
    let version = c.check_version().await.unwrap();
    let tags = c.tags().await.unwrap();
    assert!(
        tags.iter().any(|m| m.name == model),
        "{model} not on the host"
    );
    let started = std::time::Instant::now();
    let p = probe(&ModelClient::Ollama(c.clone()), &model)
        .await
        .unwrap();
    println!(
        "live probe: Ollama {version}, {model}, {:.0} s\n  {:?}\n  {}",
        started.elapsed().as_secs_f32(),
        p.abilities,
        p.notes.join("\n  ")
    );
}

#[tokio::test]
async fn live_structured_answer() {
    let Some((c, model)) = live() else {
        return;
    };
    let schema = json!({"type": "object", "required": ["answer"],
                        "properties": {"answer": {"type": "integer"}}});
    let req = ChatRequest {
        purpose: crate::ChatPurpose::Measure,
        model,
        system: Some("Answer in JSON.".into()),
        messages: vec![ChatMessage::user("What is 17 + 25?")],
        format: None,
        think: false,
        num_ctx: 4096,
        max_reply: None,
    };
    let r = c.chat_json(&req, &schema).await.unwrap();
    println!(
        "live structured: {} (retried: {}) {:?}",
        r.value, r.retried, r.reply.usage
    );
    assert_eq!(r.value["answer"], 42);
}
