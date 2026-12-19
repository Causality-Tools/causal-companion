//! The OpenAI-compatible client against a stub server, through a real gateway: the body it sends,
//! a streamed structured answer, and each failure in its words.

use super::*;
use crate::ChatMessage;
use cc_catalogue::Catalogued;
use cc_egress::testing::{ChatScript, StubServer};
use cc_egress::{EgressConfig, Mode, OutboundLog};

const MODEL: &str = "Qwen/Qwen3.8-27B-FP8";

async fn setup() -> (StubServer, OpenAiClient) {
    let stub = StubServer::start().await.expect("stub");
    let c = client_for(&stub);
    (stub, c)
}

fn client_for(stub: &StubServer) -> OpenAiClient {
    let (log, _) = OutboundLog::memory();
    let gw = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![stub.host_port()],
        },
        log,
    )
    .expect("gateway");
    let host = HostConfig {
        id: "spark-1".into(),
        base_url: stub.url(),
        trusted_for_private: true,
        api_key: None,
    };
    OpenAiClient::new(gw, host)
}

fn request() -> ChatRequest {
    ChatRequest {
        purpose: crate::ChatPurpose::Write,
        model: MODEL.into(),
        system: Some("Answer briefly.".into()),
        messages: vec![ChatMessage::user("Name the colours.")],
        format: None,
        think: false,
        num_ctx: 32_768,
        max_reply: None,
    }
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {"colours": {"type": "array", "items": {"type": "string"}}},
        "required": ["colours"],
        "additionalProperties": false
    })
}

/// A server-sent event stream: one event per piece of content, then usage, then `[DONE]`.
fn sse(pieces: &[&str], done: bool) -> String {
    let mut s = String::new();
    for p in pieces {
        let chunk =
            json!({"choices": [{"index": 0, "delta": {"content": p}, "finish_reason": null}]});
        s.push_str(&format!("data: {chunk}\n\n"));
    }
    let usage = json!({"choices": [], "usage": {"prompt_tokens": 42, "completion_tokens": 7}});
    s.push_str(&format!("data: {usage}\n\n"));
    if done {
        s.push_str("data: [DONE]\n\n");
    }
    s
}

#[test]
fn the_body_streams_with_usage_turns_thinking_off_and_carries_the_schema() {
    let mut req = request();
    req.format = Some(schema());
    let body = OpenAiClient::body(&req);
    assert_eq!(
        body["messages"][0],
        json!({"role": "system", "content": "Answer briefly."})
    );
    assert_eq!(body["messages"][1]["role"], "user");
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["chat_template_kwargs"]["enable_thinking"], false);
    assert_eq!(body["response_format"]["type"], "json_schema");
    assert_eq!(body["response_format"]["json_schema"]["schema"], schema());
    assert!(
        body.get("options").is_none(),
        "the server's own context, never num_ctx"
    );
    assert_eq!(
        body["max_tokens"],
        req.reply_cap(),
        "every call has a reply cap"
    );
}

#[tokio::test]
async fn a_reply_that_reaches_its_cap_is_asked_again_without_thinking_then_named() {
    let (stub, c) = setup().await;
    let cut =
        json!({"choices": [{"index": 0, "delta": {"content": " and"}, "finish_reason": "length"}]});
    stub.respond(
        "/v1/chat/completions",
        200,
        "text/event-stream",
        format!("{}data: {cut}\n\ndata: [DONE]\n\n", sse(&["so on"], false)),
    );
    let mut thinking = request();
    thinking.think = true;
    let err = c.chat_reply(&thinking).await.unwrap_err();
    assert_eq!(err.entry().problem, "models/reply-cut");
    let sent: Vec<Value> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/v1/chat/completions")
        .map(|r| r.json())
        .collect();
    assert_eq!(sent.len(), 2, "asked once more, then named");
    assert_eq!(sent[0]["chat_template_kwargs"]["enable_thinking"], true);
    assert_eq!(
        sent[1]["chat_template_kwargs"]["enable_thinking"], false,
        "the second time without thinking"
    );
    assert_eq!(sent[1]["max_tokens"], sent[0]["max_tokens"]);
    assert!(
        err.to_string().starts_with(&format!(
            "The model {MODEL} on spark-1 wrote past its limit of {} tokens",
            request().reply_cap()
        )),
        "{err}"
    );
}

#[tokio::test]
async fn a_streamed_structured_answer_is_read_whole_with_its_usage() {
    let (stub, c) = setup().await;
    stub.respond(
        "/v1/chat/completions",
        200,
        "text/event-stream",
        sse(&[r#"{"colours": ["#, r#""red", "green", "blue"]}"#], true),
    );
    let out = c
        .chat_json(&request(), &schema())
        .await
        .expect("structured");
    assert_eq!(out.value, json!({"colours": ["red", "green", "blue"]}));
    assert!(!out.retried);
    assert_eq!(
        (out.reply.usage.tokens_in, out.reply.usage.tokens_out),
        (42, 7)
    );
    let sent = stub
        .requests()
        .into_iter()
        .find(|r| r.path == "/v1/chat/completions")
        .expect("sent");
    assert_eq!(
        sent.json()["response_format"]["json_schema"]["schema"],
        schema()
    );
}

#[tokio::test]
async fn an_answer_that_breaks_its_schema_twice_fails_in_words() {
    let (stub, c) = setup().await;
    stub.respond(
        "/v1/chat/completions",
        200,
        "text/event-stream",
        sse(&[r#"{"shades": []}"#], true),
    );
    let e = c.chat_json(&request(), &schema()).await.expect_err("twice");
    assert!(matches!(e, ModelsError::MalformedAnswer { .. }), "{e:?}");
    let asked = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/v1/chat/completions")
        .count();
    assert_eq!(asked, 2, "asked once more, with the validator's words");
}

#[tokio::test]
async fn a_stream_that_ends_without_done_is_asked_once_more_then_has_stopped() {
    let (stub, c) = setup().await;
    stub.respond(
        "/v1/chat/completions",
        200,
        "text/event-stream",
        sse(&["half an answer"], false),
    );
    let e = c.chat_reply(&request()).await.expect_err("stopped");
    assert!(matches!(e, ModelsError::StoppedMidStream { .. }), "{e:?}");
    let asked = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/v1/chat/completions")
        .count();
    assert_eq!(asked, 2, "asked once more, then named");
}

#[tokio::test]
async fn a_connection_that_breaks_part_way_is_asked_once_more_unchanged() {
    let stub = StubServer::openai(MODEL).await.expect("stub");
    let c = client_for(&stub);
    stub.script_chat(ChatScript::answer("a whole answer").broken_after(1));
    stub.script_chat(ChatScript::answer("a whole answer"));
    let mut thinking = request();
    thinking.think = true;
    let out = c
        .chat_reply(&thinking)
        .await
        .expect("answered the second time");
    assert_eq!(out.text, "a whole answer");
    let sent: Vec<Value> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/v1/chat/completions")
        .map(|r| r.json())
        .collect();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], sent[1], "the same request, thinking and all");

    // Broken twice, the call fails, naming the broken connection.
    stub.script_chat(ChatScript::answer("a whole answer").broken_after(1));
    stub.script_chat(ChatScript::answer("a whole answer").broken_after(1));
    let e = c.chat_reply(&request()).await.expect_err("broke twice");
    assert_eq!(e.entry().problem, "egress/transfer", "{e:?}");
}

#[tokio::test]
async fn an_error_inside_the_stream_is_a_failed_answer_with_the_servers_words() {
    let (stub, c) = setup().await;
    let event = json!({"error": {"message": "out of memory", "code": 500}});
    stub.respond(
        "/v1/chat/completions",
        200,
        "text/event-stream",
        format!("data: {event}\n\n"),
    );
    let e = c.chat_reply(&request()).await.expect_err("failed");
    match e {
        ModelsError::FailedMidAnswer { said, .. } => assert_eq!(said, "out of memory"),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_prompt_past_the_servers_context_is_refused_in_its_words_never_cut() {
    let (stub, c) = setup().await;
    stub.respond_json(
        "/v1/chat/completions",
        400,
        &json!({"object": "error", "message": "This model's maximum context length is 32768 tokens.", "code": 400}),
    );
    let e = c.chat_reply(&request()).await.expect_err("refused");
    match &e {
        ModelsError::HostRefused { status, said, .. } => {
            assert_eq!(*status, 400);
            assert_eq!(said, "This model's maximum context length is 32768 tokens.");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_model_the_server_does_not_serve_is_named() {
    let (stub, c) = setup().await;
    stub.respond_json(
        "/v1/chat/completions",
        404,
        &json!({"error": {"message": "The model `Qwen/Qwen3.8-27B-FP8` does not exist."}}),
    );
    let e = c.chat_reply(&request()).await.expect_err("missing");
    assert!(matches!(e, ModelsError::ModelMissing { .. }), "{e:?}");
    assert_eq!(e.entry().problem, "models/model-missing");
}

#[tokio::test]
async fn the_served_model_and_its_context_are_listed_and_health_is_checked() {
    let (stub, c) = setup().await;
    stub.respond_json(
        "/v1/models",
        200,
        &json!({"object": "list", "data": [{"id": MODEL, "object": "model", "max_model_len": 32768}]}),
    );
    stub.respond("/health", 200, "text/plain", "");
    c.health().await.expect("healthy");
    assert_eq!(
        c.models().await.expect("models"),
        vec![ServedModel {
            id: MODEL.into(),
            context_length: Some(32_768),
            engine: None,
            decides: Vec::new(),
        }]
    );
}

#[tokio::test]
async fn a_server_that_is_not_there_is_not_answering() {
    let (stub, c) = setup().await;
    drop(stub);
    let e = c.chat_reply(&request()).await.expect_err("gone");
    assert_eq!(e.entry().problem, "models/host-unreachable");
}

/// A chat the server takes and gives no reply is sent once and fails as Ollama's client says
/// ([`crate::tests::chats_given_no_reply`]).
#[tokio::test]
async fn a_chat_the_server_gives_no_reply_is_sent_once() {
    for (how, given, problem) in crate::tests::chats_given_no_reply() {
        let (stub, c) = setup().await;
        given(&stub, "/v1/chat/completions");
        let e = c.chat_reply(&request()).await.expect_err(how);
        assert_eq!(e.entry().problem, problem, "{how}: {e:?}");
        if let ModelsError::HostUnreachable { detail, .. } = &e {
            assert!(
                detail.as_deref().is_some_and(|d| !d.is_empty()),
                "{how}: the network's words are kept: {e:?}"
            );
        }
        let asked = stub
            .requests()
            .iter()
            .filter(|r| r.path == "/v1/chat/completions")
            .count();
        assert_eq!(asked, 1, "{how}: sent once");
    }
}

// ---- S134 thinking effort ----

#[tokio::test]
async fn a_thinking_call_carries_its_effort_and_a_call_without_thinking_does_not() {
    let (stub, client) = setup().await;
    let client = client.with_effort(Effort::Medium);
    for _ in 0..3 {
        stub.respond(
            "/v1/chat/completions",
            200,
            "text/event-stream",
            sse(&["ok"], true),
        );
    }
    let mut thinking = request();
    thinking.think = true;
    client.chat_reply(&thinking).await.expect("thinking");
    client.chat_reply(&request()).await.expect("not thinking");
    client
        .clone()
        .with_effort(Effort::Model)
        .chat_reply(&thinking)
        .await
        .expect("the model's own");
    let sent: Vec<Value> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/v1/chat/completions")
        .map(|r| r.json()["chat_template_kwargs"].clone())
        .collect();
    assert_eq!(
        sent,
        [
            json!({"enable_thinking": true, "reasoning_effort": "medium"}),
            json!({"enable_thinking": false}),
            json!({"enable_thinking": true}),
        ]
    );
}

// ---- S141 a host's state, and stopping what it runs ----

#[tokio::test]
async fn an_sglang_host_says_what_it_runs_and_can_stop_it_all() {
    let (stub, c) = setup().await;
    stub.respond(
        "/metrics",
        200,
        "text/plain",
        "sglang:num_running_reqs{tp_rank=\"0\"} 2.0\nsglang:num_queue_reqs{tp_rank=\"0\"} 0.0\n"
            .to_string(),
    );
    stub.respond_json("/abort_request", 200, &json!({}));
    let client = crate::ModelClient::OpenAi(c);
    let s = client.state().await;
    assert_eq!(
        (s.answering, s.running, s.waiting, s.can_stop_all),
        (true, Some(2), Some(0), true)
    );
    assert_eq!(client.stop_all().await.expect("stopped"), Some(2));
    let sent = stub
        .requests()
        .into_iter()
        .find(|r| r.path == "/abort_request")
        .expect("asked to stop")
        .json();
    assert_eq!(sent, json!({"rid": "", "abort_all": true}));
}

#[tokio::test]
async fn a_server_with_no_call_to_stop_all_is_refused_in_words() {
    let (stub, c) = setup().await;
    stub.respond(
        "/metrics",
        200,
        "text/plain",
        "vllm:num_requests_running{model_name=\"m\"} 1.0\nvllm:num_requests_waiting{model_name=\"m\"} 3.0\n".to_string(),
    );
    let client = crate::ModelClient::OpenAi(c);
    let s = client.state().await;
    assert_eq!(
        (s.running, s.waiting, s.can_stop_all),
        (Some(1), Some(3), false)
    );
    let err = client.stop_all().await.unwrap_err();
    assert_eq!(err.entry().problem, "models/cannot-stop-all");
    assert!(
        err.to_string()
            .starts_with("The app cannot stop everything spark-1 runs: this server has no call"),
        "{err}"
    );
    assert!(stub.requests().iter().all(|r| r.path != "/abort_request"));
}

// ---- S172 a failed read never hides Stop all ----

#[tokio::test]
async fn an_sglang_host_whose_metrics_read_fails_is_unread_and_can_still_be_stopped() {
    let (stub, c) = setup().await;
    stub.hang_up("/metrics");
    stub.respond("/health", 200, "text/plain", "");
    stub.respond_json("/abort_request", 200, &json!({}));
    let client = crate::ModelClient::OpenAi(c);
    let s = client.state().await;
    assert_eq!(
        (
            s.unread,
            s.answering,
            s.can_stop_all,
            s.stop_all_why_not.clone()
        ),
        (true, false, false, None),
        "a failed read is said as one, never as a server with no call to stop it all"
    );
    assert!(
        s.words().starts_with("not read just now ("),
        "{}",
        s.words()
    );
    // /health runs a request on SGLang: a failed /metrics read does not fall back to it.
    assert!(stub.requests().iter().all(|r| r.path != "/health"));
    // Stop all does not wait on a fresh read: it asks, and the count is not known.
    assert_eq!(client.stop_all().await.expect("stopped"), None);
    assert!(stub.requests().iter().any(|r| r.path == "/abort_request"));
}

#[tokio::test]
async fn a_server_that_refuses_the_stop_call_is_refused_in_words_after_a_failed_read() {
    let (stub, c) = setup().await;
    stub.hang_up("/metrics");
    let client = crate::ModelClient::OpenAi(c);
    let err = client.stop_all().await.unwrap_err();
    assert_eq!(err.entry().problem, "models/cannot-stop-all");
    assert!(err.to_string().contains("this server has no call"), "{err}");
}

#[tokio::test]
async fn a_host_without_metrics_is_read_from_health_and_offers_stop_all() {
    let (stub, c) = setup().await;
    stub.respond("/health", 200, "text/plain", "");
    let client = crate::ModelClient::OpenAi(c);
    let s = client.state().await;
    assert_eq!(
        (
            s.answering,
            s.unread,
            s.can_stop_all,
            s.stop_all_why_not.clone()
        ),
        (true, false, true, None)
    );
    // Its server has no /abort_request: refused in its own words.
    let err = client.stop_all().await.unwrap_err();
    assert!(err.to_string().contains("this server has no call"), "{err}");
}

#[tokio::test]
async fn a_host_that_cannot_be_reached_says_so_at_once() {
    let (log, _) = OutboundLog::memory();
    let base = cc_egress::testing::unused_local_url().unwrap();
    let gw = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![cc_egress::HostPort::from_url(&base).unwrap()],
        },
        log,
    )
    .expect("gateway");
    let host = HostConfig {
        id: "spark-1".into(),
        base_url: base,
        trusted_for_private: true,
        api_key: None,
    };
    let s = crate::ModelClient::OpenAi(OpenAiClient::new(gw, host))
        .state()
        .await;
    assert_eq!((s.answering, s.unread), (false, false));
    assert!(s.words().starts_with("not answering ("), "{}", s.words());
}

// ---- S134 the thinking efforts a server takes ----

#[test]
fn a_servers_refusal_names_the_efforts_it_takes() {
    assert_eq!(
        efforts_in(
            "Unexpected reasoning effort high. Supported types are xhigh (default), medium, and low."
        ),
        Some(vec!["xhigh".to_string(), "medium".into(), "low".into()])
    );
    assert_eq!(efforts_in("Bad request: no such model"), None);
    use crate::{Effort, HostKind, effective_effort};
    let taken = ["xhigh".to_string(), "medium".into(), "low".into()];
    // A level the server dropped falls back to medium; one it takes stands; Ollama takes none.
    assert_eq!(
        effective_effort(Some(Effort::High), Some(&taken), HostKind::OpenAi),
        Effort::Medium
    );
    assert_eq!(
        effective_effort(Some(Effort::Low), Some(&taken), HostKind::OpenAi),
        Effort::Low
    );
    assert_eq!(
        effective_effort(None, None, HostKind::OpenAi),
        Effort::Medium
    );
    assert_eq!(
        effective_effort(Some(Effort::High), None, HostKind::OpenAi),
        Effort::High
    );
    assert_eq!(
        effective_effort(None, None, HostKind::Ollama),
        Effort::Model
    );
    let only_xhigh = ["xhigh".to_string()];
    assert_eq!(
        effective_effort(None, Some(&only_xhigh), HostKind::OpenAi),
        Effort::Model
    );
}

#[tokio::test]
async fn measuring_asks_the_server_which_efforts_it_takes() {
    let (stub, c) = setup().await;
    stub.respond_json(
        "/v1/chat/completions",
        400,
        &json!({"object": "error", "message": "Unexpected reasoning effort no-such-level. Supported types are xhigh (default), medium, and low.", "code": 400}),
    );
    assert_eq!(
        c.accepted_efforts(MODEL).await,
        Some(vec!["xhigh".to_string(), "medium".into(), "low".into()])
    );
    let sent = stub
        .requests()
        .into_iter()
        .find(|r| r.path == "/v1/chat/completions")
        .expect("asked")
        .json();
    assert_eq!(
        sent["chat_template_kwargs"]["reasoning_effort"],
        "no-such-level"
    );
    assert_eq!(sent["max_tokens"], 1);
}

#[tokio::test]
async fn the_version_moves_on_past_a_broken_reply_and_stops_at_a_host_that_gives_no_connection() {
    let (stub, c) = setup().await;
    stub.reset("/version");
    stub.respond_json("/get_server_info", 200, &json!({"version": "0.5.23"}));
    assert_eq!(c.version().await.expect("version"), "SGLang 0.5.23");

    // A host that gives no connection is said not to answer, once: its next address is not tried (S321).
    let addr = stub.url();
    stub.stop().await;
    let e = c.version().await.expect_err("no connection");
    assert!(matches!(e, ModelsError::HostUnreachable { .. }), "{e:?}");
    assert!(
        e.entry().message.contains(&addr.replace("http://", ""))
            || e.entry().message.contains("not answering")
    );
}

/// S454: a structured answer the model follows with blank space until its cap is ended after
/// [`BLANK_RUN`] such pieces, closed by code, and asked once only.
#[tokio::test]
async fn a_structured_reply_that_runs_on_in_blank_space_is_ended_and_closed() {
    let (stub, c) = setup().await;
    let mut pieces = vec![r#"{"colours": ["#, r#""red", "#, "\n  ", r#""green"],"#];
    pieces.extend(std::iter::repeat_n("    \n", 400));
    stub.respond(
        "/v1/chat/completions",
        200,
        "text/event-stream",
        // No usage and no [DONE] ever come: the reply is ended by what was read.
        sse(&pieces, false),
    );
    let out = c
        .chat_json(&request(), &schema())
        .await
        .expect("closed by code");
    assert_eq!(out.value, json!({"colours": ["red", "green"]}));
    assert!(!out.retried);
    let asked = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/v1/chat/completions")
        .count();
    assert_eq!(asked, 1, "nothing is asked again");
}

/// S454: what closing cannot make an answer of is a reply cut, as one that reached its cap is; and
/// blank space in prose, with no schema asked for, is the model's to write.
#[tokio::test]
async fn blank_space_that_closes_to_no_answer_is_a_cut_reply_and_prose_is_left_alone() {
    assert_eq!(
        closed("{\"a\": [1, 2,\n  \n"),
        Some("{\"a\": [1, 2]}".into())
    );
    assert_eq!(
        closed("{\"a\": \"said \\\"so\\\"\"}  \n"),
        Some("{\"a\": \"said \\\"so\\\"\"}".into())
    );
    assert_eq!(closed("{\"a\": \"it went on\n\n"), None, "inside a string");
    assert_eq!(closed("{\"a\":  \n"), None, "before a value");

    let (stub, c) = setup().await;
    let mut pieces = vec![r#"{"colours": "#];
    pieces.extend(std::iter::repeat_n("  \n", 60));
    stub.respond(
        "/v1/chat/completions",
        200,
        "text/event-stream",
        sse(&pieces, false),
    );
    let err = c.chat_json(&request(), &schema()).await.unwrap_err();
    assert_eq!(err.entry().problem, "models/reply-cut");

    let (stub, c) = setup().await;
    let mut pieces = vec!["Red."];
    pieces.extend(std::iter::repeat_n("\n", 60));
    pieces.push("Green.");
    stub.respond(
        "/v1/chat/completions",
        200,
        "text/event-stream",
        sse(&pieces, true),
    );
    let reply = c.chat_reply(&request()).await.expect("prose");
    assert!(reply.text.ends_with("Green."), "{}", reply.text);
}
