//! The client against the stub Ollama, through a real gateway.

use super::*;
use cc_catalogue::Catalogued;
use cc_egress::testing::{ChatScript, StubServer};
use cc_egress::{EgressConfig, Mode, OutboundLog};

async fn setup() -> (StubServer, OllamaClient) {
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let (log, _) = OutboundLog::memory();
    let gw = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![stub.host_port()],
        },
        log,
    )
    .unwrap();
    let host = HostConfig {
        id: "stub".into(),
        base_url: stub.url(),
        trusted_for_private: true,
    };
    (stub, OllamaClient::new(gw, host))
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "stub:1b".into(),
        system: Some("Answer briefly.".into()),
        messages: vec![ChatMessage::user("Hello?")],
        format: Some(json!({"type": "object"})),
        think: true,
        num_ctx: 8192,
    }
}

#[tokio::test]
async fn version_tags_show_and_ps() {
    let (_stub, c) = setup().await;
    assert_eq!(c.version().await.unwrap(), "0.40.13");
    let tags = c.tags().await.unwrap();
    assert_eq!(tags[0].name, "stub:1b");
    assert_eq!(tags[0].details.quantization_level, "Q4_K_M");
    let d = c.show("stub:1b").await.unwrap();
    assert_eq!(d.context_length, Some(32768));
    assert!(d.capabilities.contains(&"thinking".to_string()));
    assert_eq!(c.ps().await.unwrap()[0].name, "stub:1b");
}

#[tokio::test]
async fn a_chat_streams_thinking_tokens_and_usage_and_sends_what_it_must() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::answer("It was the supplier.").with_thinking("Let me see."));
    let mut stream = c.chat(&request()).await.unwrap();
    let mut frames = Vec::new();
    while let Some(f) = stream.next().await {
        frames.push(f.unwrap());
    }
    assert_eq!(frames[0], ChatFrame::Thinking("Let me see.".into()));
    assert_eq!(frames[1], ChatFrame::Token("It ".into()));
    let Some(ChatFrame::Done { text, usage }) = frames.last() else {
        panic!("no Done frame: {frames:?}");
    };
    assert_eq!(text, "It was the supplier.");
    assert_eq!(usage.tokens_in, 42);
    assert_eq!(usage.tokens_out, 4);
    assert_eq!(usage.total_ms, 1500);

    let sent = stub.requests().last().unwrap().json();
    assert_eq!(sent["options"]["num_ctx"], 8192);
    assert_eq!(sent["think"], true);
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["format"], json!({"type": "object"}));
    assert_eq!(sent["messages"][0]["role"], "system");
    assert_eq!(sent["messages"][1]["content"], "Hello?");
}

#[tokio::test]
async fn a_chat_reply_collects_the_whole_answer() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::answer("Done."));
    let r = c.chat_reply(&request()).await.unwrap();
    assert_eq!(r.text, "Done.");
}

#[tokio::test]
async fn a_chat_without_its_context_size_is_refused_before_sending() {
    let (stub, c) = setup().await;
    let err = c
        .chat(&ChatRequest {
            num_ctx: 0,
            ..request()
        })
        .await
        .err()
        .unwrap();
    assert_eq!(err.entry().problem, "models/no-context-set");
    assert!(stub.requests().iter().all(|r| r.path != "/api/chat"));
}

#[tokio::test]
async fn a_missing_model_is_named() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::error(
        404,
        "model \"nope\" not found, try pulling it first",
    ));
    let err = c
        .chat(&ChatRequest {
            model: "nope".into(),
            ..request()
        })
        .await
        .err()
        .unwrap();
    assert_eq!(
        err.to_string(),
        "The model nope is not on stub. Pull it on that host, or choose another model."
    );
}

#[tokio::test]
async fn a_broken_stream_fails_visibly() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::raw(&[
        r#"{"message":{"content":"half"},"done":false}"#,
        "{not json",
    ]));
    let mut stream = c.chat(&request()).await.unwrap();
    assert_eq!(
        stream.next().await.unwrap().unwrap(),
        ChatFrame::Token("half".into())
    );
    let err = stream.next().await.unwrap().unwrap_err();
    assert_eq!(err.entry().problem, "models/bad-answer");

    stub.script_chat(ChatScript::raw(&[
        r#"{"message":{"content":"cut"},"done":false}"#,
    ]));
    let err = c.chat_reply(&request()).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("the answer stopped before the model finished")
    );
}

#[tokio::test]
async fn a_host_that_is_not_answering_is_named_with_its_address() {
    let base = cc_egress::testing::unused_local_url().unwrap();
    let (log, _) = OutboundLog::memory();
    let gw = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![HostPort::from_url(&base).unwrap()],
        },
        log,
    )
    .unwrap();
    let c = OllamaClient::new(
        gw,
        HostConfig {
            id: "spark-2".into(),
            base_url: base.clone(),
            trusted_for_private: false,
        },
    );
    let err = c.version().await.unwrap_err();
    assert_eq!(
        err.to_string(),
        format!(
            "The model host spark-2 is not answering at {base}. Check it is running and that this computer can reach it."
        )
    );
}

#[tokio::test]
async fn a_host_not_configured_in_the_gateway_is_blocked() {
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let (log, _) = OutboundLog::memory();
    let gw = Gateway::new(EgressConfig::default(), log).unwrap();
    let c = OllamaClient::new(
        gw,
        HostConfig {
            id: "stub".into(),
            base_url: stub.url(),
            trusted_for_private: false,
        },
    );
    let err = c.version().await.unwrap_err();
    assert_eq!(err.entry().problem, "egress/not-a-model-host");
}

#[test]
fn remote_models_and_roles_in_plain_words() {
    assert_eq!(
        ModelsError::RemoteModelRefused {
            model: "big:120b-cloud".into()
        }
        .to_string(),
        "big:120b-cloud runs on someone else's servers, so it is not used. Choose a model that runs on one of your own hosts."
    );
    assert_eq!(
        ModelsError::NoModelForRole {
            role: Role::PartReader
        }
        .to_string(),
        "No model in your hosts can act as the part reader yet. Add a host with a model that fits, or pin one to this role."
    );
}
