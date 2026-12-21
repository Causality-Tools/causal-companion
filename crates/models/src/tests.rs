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
        api_key: None,
    };
    (stub, OllamaClient::new(gw, host))
}

fn request() -> ChatRequest {
    ChatRequest {
        purpose: crate::ChatPurpose::Write,
        model: "stub:1b".into(),
        system: Some("Answer briefly.".into()),
        messages: vec![ChatMessage::user("Hello?")],
        format: Some(json!({"type": "object"})),
        think: true,
        num_ctx: 8192,
        max_reply: None,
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

/// S014: a role's client names the role that uses the missing model.
#[tokio::test]
async fn a_missing_model_is_named_with_the_role_that_uses_it() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::error(
        404,
        "model \"nope\" not found, try pulling it first",
    ));
    let err = ModelClient::Ollama(c)
        .for_role(Role::Planner.key())
        .chat(&ChatRequest {
            model: "nope".into(),
            ..request()
        })
        .await
        .err()
        .unwrap();
    assert_eq!(
        err.to_string(),
        "The model nope, which the planner and answerer uses, is not on stub. Pull it on that host, or choose \
         another model."
    );
}

/// S014: a model the host has not the memory to load is named with both sizes.
#[tokio::test]
async fn a_model_too_big_for_its_hosts_memory_says_both_sizes() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::error(
        500,
        "model requires more system memory (24.3 GiB) than is available (12.1 GiB)",
    ));
    let err = c.chat(&request()).await.err().unwrap();
    assert_eq!(err.entry().problem, "models/too-big-for-memory");
    assert_eq!(
        err.to_string(),
        "The model stub:1b needs 24.3 GiB of memory to run on stub, which has 12.1 GiB free. Use it on a host \
         with more memory, or choose a smaller model or quantisation."
    );
}

/// S014: a host that stops answering is named with when it last answered.
#[tokio::test]
async fn a_host_that_stops_answering_says_when_it_last_answered() {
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
    let base = stub.url();
    let c = OllamaClient::new(
        gw,
        HostConfig {
            id: "studio-7".into(),
            base_url: base.clone(),
            trusted_for_private: false,
            api_key: None,
        },
    );
    c.version().await.expect("answers");
    drop(stub);
    let err = c.version().await.unwrap_err();
    let said = err.to_string();
    let words = said
        .strip_prefix(&format!("The model host studio-7 is not answering at {base} ("))
        .and_then(|rest| {
            rest.strip_suffix(
                "); it last answered under a minute ago. Check it is running and that this computer can \
                 reach it.",
            )
        });
    assert!(
        words.is_some_and(|w| !w.is_empty() && !w.contains("http:")),
        "the network's words in brackets, without the address called: {said}"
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

    // Cut short twice: asked once more, then the entry.
    for _ in 0..2 {
        stub.script_chat(ChatScript::raw(&[
            r#"{"message":{"content":"cut"},"done":false}"#,
        ]));
    }
    let err = c.chat_reply(&request()).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "The model stub:1b on stub stopped before it finished its answer. \
         Try again; if it keeps happening, check the host has enough memory for the model."
    );
}

const XML_ERROR: &str =
    r#"{"error":"XML syntax error on line 3: unexpected end element </parameter>"}"#;

#[tokio::test]
async fn an_error_inside_a_200_stream_is_asked_again_once() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::raw(&[
        r#"{"message":{"role":"assistant","content":"","thinking":"Let me"},"done":false}"#,
        XML_ERROR,
    ]));
    stub.script_chat(ChatScript::answer("It was the supplier."));
    let r = c.chat_reply(&request()).await.unwrap();
    assert_eq!(r.text, "It was the supplier.");
    let chats: Vec<_> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/api/chat")
        .collect();
    assert_eq!(chats.len(), 2);
    let (first, second) = (chats[0].json(), chats[1].json());
    assert_eq!(first["think"], true);
    assert_eq!(second["think"], false, "the retry goes with thinking off");
    let mut same = second.clone();
    same["think"] = json!(true);
    assert_eq!(first, same, "otherwise the same request");

    // A structured answer: the failed attempt is asked again, then its validator retry as before.
    stub.script_chat(ChatScript::raw(&[XML_ERROR]));
    stub.script_chat(ChatScript::answer(r#"{"year": "soon"}"#));
    stub.script_chat(ChatScript::answer(r#"{"year": 1815}"#));
    let r = c.chat_json(&request(), &schema()).await.unwrap();
    assert_eq!((r.value["year"].as_i64(), r.retried), (Some(1815), true));
}

#[tokio::test]
async fn a_connection_that_breaks_part_way_is_asked_again_once() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::answer("It was the supplier.").broken_after(1));
    stub.script_chat(ChatScript::answer("It was the supplier."));
    let r = c.chat_reply(&request()).await.unwrap();
    assert_eq!(r.text, "It was the supplier.");
    let chats = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/api/chat")
        .count();
    assert_eq!(chats, 2);

    stub.script_chat(ChatScript::answer("It was the supplier.").broken_after(1));
    stub.script_chat(ChatScript::answer("It was the supplier.").broken_after(1));
    let err = c.chat_reply(&request()).await.unwrap_err();
    assert_eq!(err.entry().problem, "egress/transfer");
}

/// How a host takes a chat and gives it no reply, set on a stub at the chat's path, and the problem
/// the call then fails with.
pub(crate) type GivenNoReply = (&'static str, fn(&StubServer, &str), &'static str);

/// Each way a host takes a chat and gives it no reply ([`GivenNoReply`]). A host that closes or
/// resets the connection before any reply, as a proxy whose model server is down does, is not
/// answering, as a refused connection is; bytes that are not HTTP are a broken transfer; a server
/// error is the host's refusal, and so is one whose words never come. Shared by both kinds of
/// client.
pub(crate) fn chats_given_no_reply() -> [GivenNoReply; 5] {
    [
        (
            "closed",
            |stub, path| stub.hang_up(path),
            "models/host-unreachable",
        ),
        (
            "reset",
            |stub, path| stub.reset(path),
            "models/host-unreachable",
        ),
        (
            "not HTTP",
            |stub, path| stub.answer_not_http(path, b"SSH-2.0-OpenSSH_9.6\r\n"),
            "egress/transfer",
        ),
        (
            "a server error",
            |stub, _| stub.script_chat(ChatScript::error(500, "the model crashed")),
            "models/host-refused",
        ),
        (
            "a server error whose words never come",
            |stub, path| {
                stub.answer_then_stall(
                    path,
                    b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 64\r\n\r\n",
                );
            },
            "models/host-refused",
        ),
    ]
}

/// A chat the host takes and gives no reply is sent once, never again: the host may have it and be
/// running it.
#[tokio::test]
async fn a_chat_the_host_gives_no_reply_is_sent_once() {
    for (how, given, problem) in chats_given_no_reply() {
        let (stub, c) = setup().await;
        given(&stub, "/api/chat");
        let err = c.chat_reply(&request()).await.expect_err(how);
        assert_eq!(err.entry().problem, problem, "{how}: {err:?}");
        if let ModelsError::HostUnreachable { detail, .. } = &err {
            let detail = detail.as_deref().unwrap_or_default();
            assert!(
                !detail.is_empty(),
                "{how}: the network's words are kept: {err:?}"
            );
            assert!(
                err.entry().message.contains(&format!("({detail})")),
                "{how}: the person is told them: {err}"
            );
            assert!(
                !detail.contains("/api/chat"),
                "{how}: the words carry no address the call went to: {detail}"
            );
        }
        let chats = stub
            .requests()
            .into_iter()
            .filter(|r| r.path == "/api/chat")
            .count();
        assert_eq!(chats, 1, "{how}: sent once");
    }
}

#[tokio::test]
async fn two_failed_answers_give_the_entrys_words() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::raw(&[XML_ERROR]));
    stub.script_chat(ChatScript::raw(&[r#"{"error":"EOF"}"#]));
    let err = c.chat_reply(&request()).await.unwrap_err();
    assert_eq!(err.entry().problem, "models/failed-mid-answer");
    assert_eq!(
        err.to_string(),
        "The model stub:1b on stub stopped part way through its answer, twice, with an error (EOF). \
         Try again; if it keeps happening, check the host's own log or try another model."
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
            api_key: None,
        },
    );
    let err = c.version().await.unwrap_err();
    let said = err.to_string();
    let words = said
        .strip_prefix(&format!(
            "The model host spark-2 is not answering at {base} ("
        ))
        .and_then(|rest| {
            rest.strip_suffix("). Check it is running and that this computer can reach it.")
        });
    assert!(
        words.is_some_and(|w| !w.is_empty() && !w.contains("http:")),
        "the network's words in brackets, without the address called: {said}"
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
            api_key: None,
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
        "No model in your hosts can act as the part reader yet: it needs a model that reads at least 8,192 tokens. Add a host with a model that fits, or pin one to this role."
    );
}

// ---- S011 structured answers, S014 failures in plain words ----

fn schema() -> Value {
    json!({"type": "object", "required": ["year"], "properties": {"year": {"type": "integer"}}})
}

#[tokio::test]
async fn a_structured_answer_that_misses_is_retried_once_with_the_validators_words() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::answer(r#"{"year": "soon"}"#));
    stub.script_chat(ChatScript::answer(r#"{"year": 1815}"#));
    let r = c.chat_json(&request(), &schema()).await.unwrap();
    assert_eq!(r.value["year"], 1815);
    assert!(r.retried);
    let retry = stub.requests().last().unwrap().json();
    let said = retry["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(said.contains("`year` should be of type integer"), "{said}");
    assert_eq!(retry["format"], schema());
    assert_eq!(retry["keep_alive"], DEFAULT_KEEP_ALIVE);
}

#[tokio::test]
async fn a_second_miss_fails_visibly() {
    let (stub, c) = setup().await;
    stub.script_chat(ChatScript::answer("not json"));
    stub.script_chat(ChatScript::answer("{}"));
    let err = c.chat_json(&request(), &schema()).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "The model stub:1b twice gave an answer that does not fit what was asked (the answer is missing `year`). \
         Try again, or pin a stronger model to this role."
    );
}

#[tokio::test]
async fn an_ollama_too_old_is_refused_with_what_to_do() {
    let (stub, c) = setup().await;
    stub.respond_json("/api/version", 200, &json!({"version": "0.5.7"}));
    let err = c.check_version().await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "The model host stub runs Ollama 0.5.7, but the app needs 0.9.0 or newer. Update Ollama on that host, then add it again."
    );
    assert!(version_at_least("0.34.0", MIN_OLLAMA_VERSION));
    assert!(version_at_least("0.40.13", MIN_OLLAMA_VERSION));
    assert!(!version_at_least("0.8.9-rc1", MIN_OLLAMA_VERSION));
}

#[tokio::test]
async fn a_host_that_falls_silent_is_stopped_and_named() {
    let (stub, c) = setup().await;
    let c = c.with_idle_timeout(std::time::Duration::from_millis(300));
    stub.script_chat(ChatScript::answer("one two three").hanging_after(1));
    let err = c.chat_reply(&request()).await.unwrap_err();
    assert_eq!(
        err.to_string(),
        "The model host stub sent nothing for 0 seconds, so the call was stopped. Check the host is not overloaded, then try again."
    );
    assert_eq!(err.entry().problem, "models/timed-out");
}

#[test]
fn plain_http_outside_a_private_network_needs_a_yes() {
    for safe in [
        "http://localhost:11434",
        "http://127.0.0.1:11434",
        "http://100.64.0.7:31434",
        "http://192.168.1.20:11434",
        "http://spark-2:11434",
        "http://spark.tail1234.ts.net:11434",
        "https://models.example.org",
    ] {
        assert!(plain_http_risk(safe).unwrap().is_none(), "{safe}");
    }
    let risk = plain_http_risk("http://models.example.org:11434")
        .unwrap()
        .unwrap();
    assert_eq!(
        risk.to_string(),
        "models.example.org:11434 is reached over plain HTTP, and the app cannot tell it is on your private network. \
         Ollama has no sign-in and its traffic is not encrypted, so anyone along the way could read or use it. \
         Add it only if it is on a network you trust, such as Tailscale or your own LAN, and confirm to add it anyway."
    );
}

#[tokio::test]
async fn plain_http_is_judged_by_where_the_name_resolves() {
    for safe in [
        "http://localhost:11434",
        "http://100.64.0.7:31434",
        "http://192.168.1.20:11434",
        "https://models.example.org",
    ] {
        assert!(
            plain_http_risk_resolved(safe).await.unwrap().is_none(),
            "{safe}"
        );
    }
    // Looks local by its name, but does not resolve: asked about.
    for ask in ["http://8.8.8.8:11434", "http://spark-2.local.invalid:11434"] {
        let risk = plain_http_risk_resolved(ask).await.unwrap();
        assert!(
            matches!(risk, Some(ModelsError::PlainHttpRisk { .. })),
            "{ask}"
        );
    }
}

// ---- S012 the probe ----

fn script_probe(stub: &StubServer, tool_ok: bool) {
    stub.script_chat(ChatScript::answer("ready"));
    stub.script_chat(ChatScript::answer("Light scatters.").with_thinking("Rayleigh."));
    stub.script_chat(ChatScript::answer(
        r#"{"surname": "Lovelace", "year": 1815}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"colours": ["red", "white", "green"]}"#,
    ));
    let call = if tool_ok {
        r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"get_weather","arguments":{"city":"Paris"}}}]},"done":true}"#
    } else {
        r#"{"message":{"role":"assistant","content":"It is sunny."},"done":true}"#
    };
    stub.script_chat(ChatScript::raw(&[call]));
}

#[tokio::test]
async fn the_probe_measures_thinking_schemas_tools_context_and_speed() {
    let (stub, c) = setup().await;
    script_probe(&stub, true);
    let p = probe(&ModelClient::Ollama(c.clone()), "stub:1b")
        .await
        .unwrap();
    assert!(p.abilities.think);
    assert!(p.abilities.format_schemas);
    assert!(p.abilities.tool_calls);
    assert_eq!(p.declared_context, Some(32768));
    assert_eq!(p.abilities.context_length, 32768);
    // Ollama loads a model at the size each call asks for, so no served size is kept (S325).
    assert_eq!(p.abilities.served_context, None);
    assert_eq!(p.abilities.room(), 32768);
    assert!(p.abilities.first_token_ms.is_some());
    assert!(
        p.notes
            .iter()
            .any(|n| n == "structured outputs: 2 of 2 right first time"),
        "{:?}",
        p.notes
    );
}

// ---- S010 the host registry ----

fn person() -> (cc_store::testing::TempDir, cc_store::PersonStore) {
    let t = cc_store::testing::TempDir::new("models-hosts").unwrap();
    let dir = cc_store::DataDir::new(t.path().join("data"));
    let store = cc_store::PersonStore::open(&dir, &cc_store::Key::generate(), &[7; 32]).unwrap();
    (t, store)
}

#[tokio::test]
async fn a_host_is_added_listed_probed_routed_and_removed() {
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let (_t, store) = person();
    let (log, _) = OutboundLog::memory();
    let gw = Gateway::new(EgressConfig::default(), log).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();

    let view = hosts.add(&stub.url(), false, None).await.unwrap();
    assert_eq!(view.version.as_deref(), Some("0.40.13"));
    assert_eq!(view.models[0].name, "stub:1b");
    assert!(view.models[0].loaded);
    assert!(
        view.trusted_for_private,
        "this machine is trusted for Private"
    );
    assert!(gw.config().model_hosts.contains(&stub.host_port()));
    assert_eq!(
        hosts.pool().unwrap().route(Role::Planner),
        None,
        "nothing measured yet"
    );

    script_probe(&stub, false);
    let p = hosts.probe(&view.id, "stub:1b").await.unwrap();
    assert!(!p.abilities.tool_calls);
    assert!(
        !hosts
            .needs_probe(&view.id, "stub:1b", "sha256:0123456789abcdef", "0.40.13")
            .unwrap()
    );
    assert!(
        hosts
            .needs_probe(&view.id, "stub:1b", "sha256:changed", "0.40.13")
            .unwrap()
    );
    let listed = hosts.list().await.unwrap();
    assert!(listed[0].models[0].abilities.is_some());
    let (host, model) = hosts.pool().unwrap().route(Role::Planner).unwrap();
    assert_eq!(
        (host.id.as_str(), model.as_str()),
        (view.id.as_str(), "stub:1b")
    );

    // A reopened registry allows saved hosts again.
    let gw2 = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    Hosts::open(&store, gw2.clone()).unwrap();
    assert!(gw2.config().model_hosts.contains(&stub.host_port()));

    // Trust with Private material is the person's to give, and kept in their file.
    assert!(
        hosts
            .pool()
            .unwrap()
            .route_for(Role::Planner, Sensitivity::Private)
            .is_ok()
    );
    hosts.set_trusted(&view.id, false, false).await.unwrap();
    assert!(!hosts.config(&view.id).unwrap().trusted_for_private);
    let err = hosts
        .pool()
        .unwrap()
        .route_for(Role::Planner, Sensitivity::Private)
        .unwrap_err();
    assert_eq!(err.entry().problem, "models/no-trusted-host");
    hosts.set_trusted(&view.id, true, false).await.unwrap();
    assert!(
        hosts
            .pool()
            .unwrap()
            .route_for(Role::Planner, Sensitivity::Private)
            .is_ok()
    );
    assert_eq!(
        hosts
            .set_trusted("nope", true, false)
            .await
            .unwrap_err()
            .entry()
            .problem,
        "models/no-such-host"
    );

    hosts.remove(&view.id).unwrap();
    assert!(hosts.configs().unwrap().is_empty());
    assert!(!gw.config().model_hosts.contains(&stub.host_port()));
    assert_eq!(
        hosts.remove(&view.id).unwrap_err().to_string(),
        format!(
            "There is no model host called {}. List your hosts to see their names.",
            view.id
        )
    );
}

#[tokio::test]
async fn a_host_that_fails_its_checks_is_not_kept_or_allowed() {
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    stub.respond_json("/api/version", 200, &json!({"version": "0.3.0"}));
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let err = hosts.add(&stub.url(), false, None).await.unwrap_err();
    assert_eq!(err.entry().problem, "models/version-too-old");
    assert!(hosts.configs().unwrap().is_empty());
    assert!(gw.config().model_hosts.is_empty());

    let err = hosts
        .add("http://8.8.8.8:11434", false, None)
        .await
        .unwrap_err();
    assert_eq!(err.entry().problem, "models/plain-http-risk");
}

// ---- S121 the add-host check, saving nothing ----

#[tokio::test]
async fn a_host_is_checked_as_adding_it_would_and_nothing_is_kept_or_allowed() {
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();

    let checked = hosts.check(&stub.url(), false, None).await.unwrap();
    assert_eq!(checked.in_pool, None);
    assert_eq!(checked.view.version.as_deref(), Some("0.40.13"));
    assert_eq!(checked.view.models[0].name, "stub:1b");
    assert!(checked.view.models[0].loaded);
    assert!(hosts.configs().unwrap().is_empty(), "nothing is saved");
    assert!(
        gw.config().model_hosts.is_empty(),
        "the gateway allows it no longer than the check"
    );

    let added = hosts.add(&stub.url(), false, None).await.unwrap();
    let again = hosts.check(&stub.url(), false, None).await.unwrap();
    assert_eq!(again.in_pool, Some(added.id));
    assert!(
        gw.config().model_hosts.contains(&stub.host_port()),
        "a host in the pool stays allowed"
    );

    let other = StubServer::ollama("stub:1b").await.unwrap();
    other.respond_json("/api/version", 200, &json!({"version": "0.3.0"}));
    let err = hosts.check(&other.url(), false, None).await.unwrap_err();
    assert_eq!(err.entry().problem, "models/version-too-old");
    assert!(!gw.config().model_hosts.contains(&other.host_port()));
    let err = hosts
        .check("http://8.8.8.8:11434", false, None)
        .await
        .unwrap_err();
    assert_eq!(err.entry().problem, "models/plain-http-risk");
}

#[test]
fn a_failed_measurement_says_why_in_a_few_words_and_how_to_measure_again() {
    let timed_out = ModelsError::TimedOut {
        host: "h".into(),
        secs: 120,
    };
    assert_eq!(timed_out.measure_failure(), "it timed out");
    assert_eq!(
        ModelsError::Egress(cc_egress::EgressError::TimedOut { host: "h".into() })
            .measure_failure(),
        "it timed out"
    );
    assert_eq!(
        ModelsError::StoppedMidStream {
            host: "h".into(),
            model: "m".into()
        }
        .measure_failure(),
        "it stopped part way through an answer"
    );
    assert_eq!(
        ModelsError::NoContextSet { model: "m".into() }.measure_failure(),
        "the call to m did not say how much it may read"
    );
    let e = ModelsError::NotMeasured {
        model: "qwen3.8:27b".into(),
        address: "100.64.0.1:31434".into(),
        id: "100-64-0-1-31434".into(),
        why: timed_out.measure_failure(),
    };
    assert_eq!(e.entry().problem, "models/not-measured");
    assert_eq!(
        e.entry().words(),
        "qwen3.8:27b on 100.64.0.1:31434 has not been measured (it timed out). Measure it again: Measure again on the host in Settings, Models (`harness host measure 100-64-0-1-31434` does the same)."
    );
}

// ---- S123 an OpenAI-compatible host (SGLang, vLLM) ----

const SERVED: &str = "Qwen/Qwen3.8-27B-FP8";

#[tokio::test]
async fn an_openai_compatible_server_is_found_added_measured_and_routed() {
    let stub = StubServer::openai(SERVED).await.unwrap();
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();

    let view = hosts.add(&stub.url(), false, None).await.unwrap();
    assert_eq!(view.kind, HostKind::OpenAi);
    assert_eq!(view.version.as_deref(), Some("vLLM 0.29.0"));
    assert_eq!(view.models.len(), 1);
    assert_eq!(view.models[0].name, SERVED);
    assert!(
        view.models[0].loaded,
        "a server serves what it was started with"
    );
    assert_eq!(hosts.kind(&view.id).unwrap(), HostKind::OpenAi);
    assert_eq!(hosts.client(&view.id).unwrap().kind(), HostKind::OpenAi);

    stub.script_chat(ChatScript::answer("ready"));
    stub.script_chat(ChatScript::answer("Light scatters.").with_thinking("Rayleigh."));
    stub.script_chat(ChatScript::answer(
        r#"{"surname": "Lovelace", "year": 1815}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"colours": ["red", "white", "green"]}"#,
    ));
    // The parallel measure: 1 at once, then 2, 4, 8 and 16 at once read twice each (S326), each answer
    // taking 400 ms on a server that takes them all side by side: long enough that the pause this
    // computer sometimes takes as sixteen calls start, up to a tenth of a second, is not read as a
    // host that gains nothing.
    for _ in 0..61 {
        stub.script_chat(ChatScript::answer("The lock fills and the boat rises.").delayed(400));
    }
    let p = hosts.probe(&view.id, SERVED).await.unwrap();
    assert_eq!(p.abilities.parallel_slots, 16, "{:?}", p.notes);
    // What all sixteen wrote together in a second is kept (S332), as the note says it.
    let together = p.abilities.tokens_per_second_at_once.expect("kept");
    assert!(
        p.notes.iter().any(|n| n.starts_with(&format!(
            "parallel: 16 at once, {together:.0} tokens a second"
        ))),
        "{together} in {:?}",
        p.notes
    );
    assert!(
        p.notes
            .iter()
            .any(|n| n.starts_with("parallel: 16 at once, ")),
        "{:?}",
        p.notes
    );
    assert_eq!(stub.max_in_flight(), 16);
    assert!(p.abilities.think, "its thinking came apart from the answer");
    assert!(p.abilities.format_schemas);
    assert!(!p.abilities.tool_calls);
    assert_eq!(p.abilities.context_length, 32_768);
    // A server of one fixed size has the size it declares kept (S325).
    assert_eq!(p.abilities.served_context, Some(32_768));
    assert!(
        p.notes
            .iter()
            .any(|n| n == "tool calls: not measured on this kind of server; steps do not use them"),
        "{:?}",
        p.notes
    );
    let schema_calls: Vec<Value> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/v1/chat/completions")
        .map(|r| r.json())
        .filter(|b| b.get("response_format").is_some())
        .collect();
    assert_eq!(
        schema_calls.len(),
        2,
        "each schema task sent its schema; the parallel task is plain writing (S326)"
    );
    assert!(
        p.notes.iter().any(
            |n| n.starts_with("parallel readings, in tokens a second: 1 at once ")
                && n.contains("; 16 at once ")
                && n.contains(" and ")
        ),
        "every reading taken is in the notes: {:?}",
        p.notes
    );

    let listed = hosts.list().await.unwrap();
    assert_eq!(listed[0].kind, HostKind::OpenAi);
    assert!(
        listed[0].models[0].abilities.is_some(),
        "the measurement is kept"
    );
    let (host, model) = hosts.pool().unwrap().route(Role::Planner).unwrap();
    assert_eq!(
        (host.id.as_str(), model.as_str()),
        (view.id.as_str(), SERVED)
    );
}

/// S279: one level with no gain does not end the parallel measure. A model takes a different time
/// over each call, so two at once can look no faster than one; four and eight are still tried, and the
/// host that takes eight is given eight: its sixteen finish no faster than its eight (S323). One that
/// takes sixteen is given sixteen. A host that gains at no level is tried at two and four only, and
/// keeps one. S326: a level is kept only when two readings of it both gain, and a first reading with
/// no gain is not taken again. The rule is given its readings here, so it is tested exactly: read
/// by the clock, a short pause of this computer's as sixteen calls start is a slow host.
#[tokio::test]
async fn one_slow_level_does_not_end_the_parallel_measure() {
    // The levels the rule read, each with the tokens a second it was told, and what it kept.
    let measure = async |readings: &[(u32, f64)]| {
        let left = std::cell::RefCell::new(readings.to_vec());
        let read = std::cell::RefCell::new(Vec::new());
        let mut notes = Vec::new();
        let rate = async |at_once: u32| -> Result<f64, ModelsError> {
            read.borrow_mut().push(at_once);
            let mut left = left.borrow_mut();
            assert!(
                !left.is_empty(),
                "{at_once} at once was read, past the script"
            );
            let (level, rate) = left.remove(0);
            assert_eq!(level, at_once, "the level read next");
            Ok(rate)
        };
        let (slots, at_once) = crate::probe::slots_by(rate, &mut notes).await;
        assert!(left.borrow().is_empty(), "not read: {:?}", left.borrow());
        (slots, at_once, read.into_inner(), notes)
    };
    // One alone writes 100 tokens a second. Of the two at once one is slow, so two look slower
    // than one and are not read again; four and eight gain in both their readings. Sixteen gain
    // the first time and not the second: the host takes eight, and is given eight.
    let eight = [
        (1, 100.0),
        (2, 40.0),
        (4, 400.0),
        (4, 390.0),
        (8, 800.0),
        (8, 790.0),
        (16, 1_500.0),
        (16, 800.0),
    ];
    let (slots, at_once, read, notes) = measure(&eight).await;
    assert_eq!((slots, at_once), (8, Some(790.0)), "{notes:?}");
    assert_eq!(read, [1, 2, 4, 4, 8, 8, 16, 16]);
    assert!(
        notes.contains(
            &"parallel readings, in tokens a second: 1 at once 100; 2 at once 40; 4 at once 400 and 390; 8 at once 800 and 790; 16 at once 1500 and 800"
                .to_string()
        ) && notes.contains(
            &"parallel: 8 at once, 790 tokens a second against 100 one at a time".to_string()
        ),
        "{notes:?}"
    );
    // Sixteen that finish no faster than eight are read once.
    let mut once = eight[..6].to_vec();
    once.push((16, 800.0));
    let (slots, _, read, notes) = measure(&once).await;
    assert_eq!(slots, 8, "{notes:?}");
    assert_eq!(read, [1, 2, 4, 4, 8, 8, 16], "sixteen read once");
    // Sixteen that gain in both readings: the host is given sixteen, at the lower of the two.
    let mut sixteen = eight[..6].to_vec();
    sixteen.extend([(16, 1_600.0), (16, 1_500.0)]);
    let (slots, at_once, _, notes) = measure(&sixteen).await;
    assert_eq!((slots, at_once), (16, Some(1_500.0)), "{notes:?}");
    // A quarter more is a gain and a little under it is not: the best so far is what a level is
    // read against, not one call alone.
    let (slots, _, read, _) =
        measure(&[(1, 100.0), (2, 125.0), (2, 125.0), (4, 156.0), (8, 156.0)]).await;
    assert_eq!((slots, read), (2, vec![1, 2, 2, 4, 8]));
    // Each level takes as long as its calls one after another: no level gains, two levels with no
    // gain end it, and eight is not sent.
    let (slots, at_once, read, notes) = measure(&[(1, 100.0), (2, 100.0), (4, 100.0)]).await;
    assert_eq!((slots, at_once), (1, Some(100.0)), "{notes:?}");
    assert_eq!(read, [1, 2, 4], "no level read twice");
    // One quick reading is not a gain (S326): two at once are quick the first time and no faster
    // than one the second, so two is not kept; four gain nothing, and the host keeps one.
    let (slots, _, read, notes) = measure(&[(1, 100.0), (2, 200.0), (2, 100.0), (4, 100.0)]).await;
    assert_eq!(slots, 1, "{notes:?}");
    assert_eq!(read, [1, 2, 2, 4]);
    assert!(
        notes.contains(
            &"parallel readings, in tokens a second: 1 at once 100; 2 at once 200 and 100; 4 at once 100"
                .to_string()
        ),
        "{notes:?}"
    );
    // A level that fails ends the measure with what was kept, and why.
    let failing = std::cell::Cell::new(0);
    let mut notes = Vec::new();
    let rate = async |at_once: u32| -> Result<f64, ModelsError> {
        failing.set(failing.get() + 1);
        match at_once {
            1 => Ok(100.0),
            2 => Ok(200.0),
            _ => Err(ModelsError::TimedOut {
                host: "a host".into(),
                secs: 30,
            }),
        }
    };
    let (slots, _) = crate::probe::slots_by(rate, &mut notes).await;
    assert_eq!((slots, failing.get()), (2, 4), "{notes:?}");
    assert!(
        notes
            .iter()
            .any(|n| n.starts_with("parallel: 4 at once failed (")
                && n.ends_with("), so measured no further")),
        "{notes:?}"
    );
}

/// The measure itself, on a host: the calls of a level go out side by side and each level is read
/// by the clock. Each level here takes as long as its calls one after another, so none gains
/// however this computer paces them: two levels with no gain end it, and the host keeps one.
#[tokio::test]
async fn a_host_that_takes_one_call_at_a_time_is_sent_two_and_four_and_keeps_one() {
    let stub = StubServer::openai(SERVED).await.unwrap();
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let view = hosts.add(&stub.url(), false, None).await.unwrap();
    stub.script_chat(ChatScript::answer("ready"));
    stub.script_chat(ChatScript::answer("Light scatters.").with_thinking("Rayleigh."));
    stub.script_chat(ChatScript::answer(
        r#"{"surname": "Lovelace", "year": 1815}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"colours": ["red", "white", "green"]}"#,
    ));
    for ms in [80, 160, 160, 320, 320, 320, 320] {
        stub.script_chat(ChatScript::answer("The lock fills and the boat rises.").delayed(ms));
    }
    let p = hosts.probe(&view.id, SERVED).await.unwrap();
    // The calls the parallel measure made, by its task's words.
    let calls = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/v1/chat/completions")
        .filter(|r| r.json().to_string().contains("a canal lock raises a boat"))
        .count();
    assert_eq!(p.abilities.parallel_slots, 1, "{:?}", p.notes);
    assert_eq!(stub.max_in_flight(), 4, "two levels with no gain end it");
    assert_eq!(calls, 1 + 2 + 4, "no level read twice: {:?}", p.notes);
}

#[tokio::test]
async fn a_parallel_measure_that_fails_keeps_one_slot_and_says_why() {
    let (stub, c) = setup().await;
    script_probe(&stub, true);
    let p = probe(&ModelClient::Ollama(c.clone()), "stub:1b")
        .await
        .unwrap();
    assert_eq!(p.abilities.parallel_slots, 1);
    assert_eq!(p.abilities.tokens_per_second_at_once, None);
    assert!(
        p.notes
            .iter()
            .any(|n| n.starts_with("parallel: not measured (")
                && n.ends_with("); one call at a time")),
        "{:?}",
        p.notes
    );
}

#[tokio::test]
async fn a_server_that_is_neither_ollama_nor_openai_compatible_is_named() {
    let stub = StubServer::start().await.unwrap();
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let e = hosts
        .add(&stub.url(), false, None)
        .await
        .expect_err("neither");
    assert_eq!(e.entry().problem, "models/not-ollama");
    assert_eq!(
        e.entry().message,
        format!(
            "Something answered at {}, but it is not Ollama, SGLang or vLLM.",
            stub.url()
        )
    );
    assert_eq!(
        e.entry().next_step,
        "Check the address and port of your model server."
    );
    assert!(hosts.configs().unwrap().is_empty(), "nothing is saved");
    assert!(
        !gw.config().model_hosts.contains(&stub.host_port()),
        "and it is not allowed"
    );
}

// ---- S133 a host that needs an API key ----

const KEY: &str = "sk-s133-test-key-0123456789";

fn bearer_of(r: &cc_egress::testing::Recorded) -> Option<String> {
    r.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
        .map(|(_, v)| v.clone())
}

/// Every byte under a folder, for a search that must find nothing.
fn every_byte_under(dir: &std::path::Path) -> Vec<u8> {
    let mut all = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            all.extend(every_byte_under(&p));
        } else {
            all.extend(std::fs::read(&p).unwrap_or_default());
        }
    }
    all
}

#[tokio::test]
async fn an_api_key_goes_only_to_its_host_and_is_never_shown_logged_or_written_plain() {
    let stub = StubServer::openai(SERVED).await.unwrap();
    let other = StubServer::ollama("stub:1b").await.unwrap();
    let (t, store) = person();
    let (log, sink) = OutboundLog::memory();
    let gw = Gateway::new(EgressConfig::default(), log).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();

    let pasted = ApiKey::parse(&format!("  {KEY}\n")).unwrap();
    let view = hosts.add(&stub.url(), false, Some(pasted)).await.unwrap();
    assert!(view.has_api_key);
    let plain = hosts.add(&other.url(), false, None).await.unwrap();
    assert!(!plain.has_api_key);

    let sent = stub.requests();
    assert!(!sent.is_empty());
    for r in &sent {
        assert_eq!(
            bearer_of(r).as_deref(),
            Some(format!("Bearer {KEY}").as_str()),
            "{} {} went without the key",
            r.method,
            r.path
        );
    }
    assert!(
        other.requests().iter().all(|r| bearer_of(r).is_none()),
        "the key went to another host"
    );

    let config = hosts.config(&view.id).unwrap();
    let shown = [
        format!("{config:?}"),
        serde_json::to_string(&config).unwrap(),
        serde_json::to_string(&hosts.list().await.unwrap()).unwrap(),
        format!("{:?}", hosts.list().await.unwrap()),
        serde_json::to_string(&sink.entries()).unwrap(),
        format!("{:?}", sink.entries()),
    ];
    for s in &shown {
        assert!(!s.contains(KEY), "the key showed in: {s}");
    }
    assert!(format!("{config:?}").contains("ApiKey(hidden)"));
    let on_disk = every_byte_under(t.path());
    assert!(
        !on_disk.windows(KEY.len()).any(|w| w == KEY.as_bytes()),
        "the key is on disk in plain text"
    );

    // Adding the host again without a key keeps it; removing it from the host stops sending it.
    let again = hosts.add(&stub.url(), false, None).await.unwrap();
    assert!(again.has_api_key);
    hosts.set_api_key(&view.id, None).unwrap();
    let before = stub.requests().len();
    let cleared = hosts.host(&view.id).await.unwrap();
    assert!(!cleared.has_api_key);
    assert!(
        stub.requests()[before..]
            .iter()
            .all(|r| bearer_of(r).is_none())
    );
    assert_eq!(
        hosts
            .set_api_key("no-such-host", None)
            .unwrap_err()
            .entry()
            .problem,
        "models/no-such-host"
    );

    // Removing the host deletes its key with it.
    hosts
        .set_api_key(&view.id, Some(&ApiKey::parse(KEY).unwrap()))
        .unwrap();
    hosts.remove(&view.id).unwrap();
    let rows = store
        .db()
        .rows(
            "SELECT count(*) FROM model_host WHERE api_key IS NOT NULL",
            &[],
        )
        .unwrap();
    assert_eq!(rows[0].opt_int(0).unwrap(), Some(0));
}

#[tokio::test]
async fn a_server_that_needs_a_key_or_refuses_one_says_so() {
    let stub = StubServer::start().await.unwrap();
    for path in ["/api/version", "/v1/models", "/health"] {
        stub.respond_json(path, 401, &json!({"error": "Unauthorized"}));
    }
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let address = stub.url();

    let e = hosts.add(&address, false, None).await.expect_err("no key");
    assert_eq!(e.entry().problem, "models/needs-api-key");
    assert_eq!(
        e.entry().message,
        format!("The model server at {address} needs an API key.")
    );
    let id = host_id_for(&address).unwrap();
    assert_eq!(
        e.entry().next_step,
        format!(
            "Give it the server's key: paste it in the host's API key field or choose its file, in Settings, Models (`harness host add --api-key-stdin` and `harness host key {id}` do the same)."
        )
    );
    assert!(hosts.configs().unwrap().is_empty(), "not kept");

    let e = hosts
        .add(&address, false, Some(ApiKey::parse("wrong-key").unwrap()))
        .await
        .expect_err("refused");
    assert_eq!(e.entry().problem, "models/api-key-refused");
    assert_eq!(
        e.entry().words(),
        format!(
            "The model server at {address} refused the API key it was given. Check the key with whoever runs the server, then set it again on the host in Settings, Models (`harness host key {id}` does the same)."
        )
    );
    assert!(!e.entry().words().contains("wrong-key"));
}

#[test]
fn a_pasted_key_is_trimmed_and_one_that_cannot_be_a_key_is_refused() {
    assert_eq!(ApiKey::parse(" abc-123\r\n").unwrap().expose(), "abc-123");
    for bad in ["", "   \n", "two words", "line\nbreak", "tab\there", "clé"] {
        let e = ApiKey::parse(bad).expect_err(bad);
        assert_eq!(e.entry().problem, "models/api-key-unusable", "{bad:?}");
    }
    assert_eq!(
        ModelsError::ApiKeyUnusable.entry().words(),
        "That API key cannot be used: it is empty, or holds a space, a line break or a character a key never has. Paste the key alone, on one line."
    );
}

#[test]
fn an_address_given_with_v1_is_the_servers_address() {
    for (given, kept) in [
        ("http://spark-2:8888/v1", "http://spark-2:8888"),
        ("http://spark-2:8888/v1/", "http://spark-2:8888"),
        (" http://spark-2:8888/ ", "http://spark-2:8888"),
        ("http://localhost:11434", "http://localhost:11434"),
        (
            "https://models.example.org/serve/v1",
            "https://models.example.org/serve",
        ),
    ] {
        assert_eq!(normalise_base_url(given), kept, "{given}");
    }
}

// ---- S131 a host by its tailnet name ----

#[test]
fn a_bare_name_and_port_is_taken_as_plain_http_and_kept_by_its_name() {
    for (given, kept) in [
        ("spark-1:31434", "http://spark-1:31434"),
        (" spark-1:31434/ ", "http://spark-1:31434"),
        ("spark-1:8888/v1", "http://spark-1:8888"),
        (
            "spark-1.tail-net.ts.net:31434",
            "http://spark-1.tail-net.ts.net:31434",
        ),
        ("localhost:11434", "http://localhost:11434"),
        ("100.64.0.7:31434", "http://100.64.0.7:31434"),
    ] {
        assert_eq!(normalise_base_url(given), kept, "{given}");
    }
    let kept = normalise_base_url("spark-1:31434");
    assert_eq!(host_id_for(&kept).unwrap(), "spark-1-31434");
    assert_eq!(
        HostPort::from_url(&kept).unwrap(),
        HostPort::new("spark-1", 31434),
        "allowed by its name, not an address"
    );
    // A tailnet name looks local, so nothing is said about plain HTTP before it is looked up.
    assert!(plain_http_risk(&kept).unwrap().is_none());
}

#[tokio::test]
async fn a_host_added_by_its_bare_name_is_kept_by_name_and_looked_up_again_at_each_start() {
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let port = stub.host_port().port;
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();

    // A name that resolves privately is added without a word about plain HTTP.
    let view = hosts
        .add(&format!("localhost:{port}"), false, None)
        .await
        .unwrap();
    let address = format!("http://localhost:{port}");
    assert_eq!(view.id, format!("localhost-{port}"));
    assert_eq!(view.base_url, address, "shown by its name");
    assert_eq!(view.version.as_deref(), Some("0.40.13"));
    assert_eq!(
        hosts.configs().unwrap()[0].base_url,
        address,
        "kept by its name"
    );
    let by_name = HostPort::new("localhost", port);
    assert_eq!(gw.config().model_hosts, vec![by_name.clone()]);

    // At the next start the name is allowed again, never an address it once had, and the host
    // is reached by looking the name up again.
    let gw2 = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let again = Hosts::open(&store, gw2.clone()).unwrap();
    assert_eq!(gw2.config().model_hosts, vec![by_name]);
    let listed = again.list().await.unwrap();
    assert_eq!(listed[0].base_url, address);
    assert_eq!(listed[0].version.as_deref(), Some("0.40.13"));
    assert_eq!(listed[0].problem, None);
}

#[tokio::test]
async fn a_name_no_lookup_finds_says_to_start_tailscale_before_asking_anything() {
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();

    // `.invalid` never resolves: a tailnet name while Tailscale is not running here looks the same.
    let e = hosts
        .add("spark-1.invalid:31434", false, None)
        .await
        .unwrap_err();
    assert_eq!(
        e,
        ModelsError::HostNotFound {
            name: "spark-1.invalid".into()
        }
    );
    assert_eq!(e.entry().problem, "models/host-not-found");
    assert_eq!(
        e.entry().words(),
        "No computer called spark-1.invalid was found. Start Tailscale on this computer, or check the name."
    );
    assert!(hosts.configs().unwrap().is_empty(), "not kept");
    assert!(gw.config().model_hosts.is_empty(), "not allowed");

    // A saved host whose name stops resolving says the same, not that it is not answering.
    let base = "http://spark-1.invalid:31434".to_string();
    let gw = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![HostPort::from_url(&base).unwrap()],
        },
        OutboundLog::memory().0,
    )
    .unwrap();
    let host = HostConfig {
        id: "spark-1-invalid-31434".into(),
        base_url: base,
        trusted_for_private: false,
        api_key: None,
    };
    let e = OllamaClient::new(gw.clone(), host.clone())
        .version()
        .await
        .unwrap_err();
    assert_eq!(e.entry().problem, "models/host-not-found");
    assert_eq!(
        e.measure_failure(),
        "no computer called spark-1.invalid was found"
    );
    let e = OpenAiClient::new(gw.clone(), host.clone())
        .version()
        .await
        .unwrap_err();
    assert_eq!(e.entry().problem, "models/host-not-found");
    // And its state now says it is not found, never that it is not answering.
    let state = ModelClient::Ollama(OllamaClient::new(gw, host))
        .state()
        .await;
    assert!(state.not_found && !state.answering);
    assert_eq!(
        state.words(),
        "not found (No computer called spark-1.invalid was found.)"
    );
}

// ---- S013 the person's pins, kept ----

#[tokio::test]
async fn a_pin_is_kept_routes_its_role_and_is_dropped_with_its_host() {
    let a = StubServer::ollama("stub:1b").await.unwrap();
    let b = StubServer::ollama("other:2b").await.unwrap();
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let ha = hosts.add(&a.url(), false, None).await.unwrap();
    let hb = hosts.add(&b.url(), false, None).await.unwrap();
    script_probe(&a, false);
    hosts.probe(&ha.id, "stub:1b").await.unwrap();

    // Only a measured model can be pinned, on a host that is there.
    let e = hosts.pin(Role::Planner, &hb.id, "other:2b").unwrap_err();
    assert_eq!(e.entry().problem, "models/pin-unmeasured");
    assert_eq!(
        e.entry().words(),
        format!(
            "other:2b has not been measured on {id}, so no role can be pinned to it. Measure it first: Measure again on the host in Settings, Models (`harness host measure {id}` does the same). Only a chat model is measured.",
            id = hb.id
        )
    );
    assert_eq!(
        hosts
            .pin(Role::Planner, "nope", "stub:1b")
            .unwrap_err()
            .entry()
            .problem,
        "models/no-such-host"
    );

    script_probe(&b, false);
    hosts.probe(&hb.id, "other:2b").await.unwrap();
    let first = hosts.pool().unwrap().route(Role::Extractor).unwrap();
    assert_eq!(first.0.id, ha.id, "unpinned, the earlier host");

    hosts.pin(Role::Extractor, &hb.id, "other:2b").unwrap();
    hosts.pin(Role::Planner, &ha.id, "stub:1b").unwrap();
    assert_eq!(
        hosts.pins().unwrap(),
        vec![
            (Role::Planner, ha.id.clone(), "stub:1b".to_string()),
            (Role::Extractor, hb.id.clone(), "other:2b".to_string()),
        ]
    );
    // Kept in the person file: a registry opened again routes by them.
    let again = Hosts::open(&store, gw.clone()).unwrap();
    let pool = again.pool().unwrap();
    assert_eq!(
        pool.route(Role::Extractor).unwrap(),
        (hosts.config(&hb.id).unwrap(), "other:2b".to_string())
    );
    assert_eq!(
        pool.spread_for(Role::Extractor, Sensitivity::Private)
            .into_iter()
            .map(|(c, _)| c.id)
            .collect::<Vec<_>>(),
        std::slice::from_ref(&hb.id),
        "a pinned role goes only to its pin"
    );

    // A second pin of a role takes the first one's place; unpinning routes by measurement again.
    hosts.pin(Role::Extractor, &ha.id, "stub:1b").unwrap();
    assert_eq!(
        hosts.pool().unwrap().route(Role::Extractor).unwrap().0.id,
        ha.id
    );
    assert!(hosts.unpin(Role::Extractor).unwrap());
    assert!(!hosts.unpin(Role::Extractor).unwrap(), "it was not pinned");

    // Removing a host drops its pins.
    hosts.remove(&ha.id).unwrap();
    assert!(hosts.pins().unwrap().is_empty());
}

/// S326: a reply from an OpenAI-compatible server says how long its first token took, by this
/// computer's clock, so a slow host is told from a long reply: here the server waits 60 ms, then writes.
#[tokio::test]
async fn an_openai_compatible_reply_says_how_long_its_first_token_took() {
    let stub = StubServer::openai(SERVED).await.unwrap();
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let view = hosts.add(&stub.url(), false, None).await.unwrap();
    stub.script_chat(ChatScript::answer("The lock fills and the boat rises.").delayed(60));
    let reply = hosts
        .client(&view.id)
        .unwrap()
        .chat_reply(&ChatRequest {
            model: SERVED.into(),
            ..request()
        })
        .await
        .unwrap();
    let first = reply.usage.first_ms.expect("a first token's time");
    assert!(
        (60..=reply.usage.total_ms).contains(&first),
        "first after {first} ms of {}",
        reply.usage.total_ms
    );
}

/// Hosts added within one second come back in the order added, not by their ids: an id is the
/// address and port, so the later host's lower port would put it first.
#[test]
fn hosts_added_in_one_second_come_back_in_the_order_added() {
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw).unwrap();
    for (id, url) in [
        ("127-0-0-1-60000", "http://127.0.0.1:60000"),
        ("127-0-0-1-50000", "http://127.0.0.1:50000"),
    ] {
        store
            .db()
            .exec(
                "INSERT INTO model_host (id, base_url, added_at) VALUES (?1, ?2, 1795700000)",
                &[cc_store::Val::from(id), cc_store::Val::from(url)],
            )
            .unwrap();
    }
    let order: Vec<String> = hosts.configs().unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(
        order,
        ["127-0-0-1-60000", "127-0-0-1-50000"],
        "in the order added"
    );
}

#[test]
fn a_role_has_one_key_and_is_found_by_it() {
    for r in Role::ALL {
        assert_eq!(Role::from_key(r.key()), Some(r));
    }
    assert_eq!(Role::from_key(" part-reader "), Some(Role::PartReader));
    assert_eq!(Role::from_key("answerer"), None);
}

// ---- S134 the thinking effort a model is asked for ----

#[tokio::test]
async fn an_openai_compatible_model_thinks_at_medium_unless_the_person_chooses() {
    let sglang = StubServer::openai(SERVED).await.unwrap();
    let ollama = StubServer::ollama("stub:1b").await.unwrap();
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let s = hosts.add(&sglang.url(), false, None).await.unwrap();
    let o = hosts.add(&ollama.url(), false, None).await.unwrap();

    assert_eq!(hosts.effort_of(&s.id, SERVED).unwrap(), Effort::Medium);
    assert_eq!(hosts.effort_of(&o.id, "stub:1b").unwrap(), Effort::Model);
    hosts.set_effort(&s.id, SERVED, Effort::Xhigh).unwrap();
    assert_eq!(
        Hosts::open(&store, gw.clone())
            .unwrap()
            .effort_of(&s.id, SERVED)
            .unwrap(),
        Effort::Xhigh,
        "kept in the person file"
    );
    hosts.set_effort(&s.id, SERVED, Effort::Model).unwrap();
    assert_eq!(hosts.effort_of(&s.id, SERVED).unwrap(), Effort::Model);

    let e = hosts.set_effort(&o.id, "stub:1b", Effort::Low).unwrap_err();
    assert_eq!(
        e.entry().words(),
        format!(
            "{} is an Ollama host, which takes no thinking effort. Set a thinking effort on an SGLang or vLLM host.",
            o.id
        )
    );
    assert_eq!(
        hosts
            .set_effort("nope", SERVED, Effort::Low)
            .unwrap_err()
            .entry()
            .problem,
        "models/no-such-host"
    );

    hosts.remove(&s.id).unwrap();
    let rows = store
        .db()
        .rows("SELECT count(*) FROM model_effort", &[])
        .unwrap();
    assert_eq!(rows[0].opt_int(0).unwrap(), Some(0));
}

#[test]
fn an_effort_has_one_key_and_says_what_it_sends() {
    for e in Effort::ALL {
        assert_eq!(Effort::from_key(e.key()), Some(e));
    }
    assert_eq!(Effort::Medium.sent(), Some("medium"));
    assert_eq!(Effort::Model.sent(), None);
    assert_eq!(Effort::Xhigh.words(), "extra high");
}

#[test]
fn an_effort_the_server_does_not_take_is_refused_naming_the_host_and_those_it_takes() {
    let e = ModelsError::EffortNotOffered {
        host: "sparks".into(),
        effort: "high".into(),
        taken: "xhigh, medium, low".into(),
    }
    .entry();
    assert_eq!(
        e.message,
        "The host sparks does not take the thinking effort high; its server takes xhigh, medium, low."
    );
    assert_eq!(e.next_step, "Choose one of those, or the model's own.");
}

// ---- S140 every model call has a reply cap ----

#[test]
fn a_reply_is_capped_by_what_its_context_leaves_within_the_bounds() {
    let mut req = request();
    req.num_ctx = 32_768;
    assert_eq!(req.reply_cap(), crate::MAX_REPLY_TOKENS);
    // A prompt of 90,000 characters, about 30,000 tokens, leaves 2,768.
    req.messages = vec![ChatMessage::user("x".repeat(90_000))];
    (req.system, req.format) = (None, None);
    assert_eq!(req.reply_cap(), 2_768);
    req.messages = vec![ChatMessage::user("x".repeat(200_000))];
    assert_eq!(req.reply_cap(), crate::MIN_REPLY_TOKENS);
    assert_eq!(
        request().body()["options"]["num_predict"],
        request().reply_cap()
    );
    // A call whose answer is short by nature is held to less (S242), never to more than its context
    // leaves.
    req.max_reply = Some(400);
    assert_eq!(req.reply_cap(), 400);
    req.messages = vec![ChatMessage::user("x".to_string())];
    req.max_reply = Some(100_000);
    assert_eq!(req.reply_cap(), crate::MAX_REPLY_TOKENS);
}

#[tokio::test]
async fn a_reply_cut_at_its_cap_is_asked_again_without_thinking_then_named() {
    let (stub, c) = setup().await;
    let cut = r#"{"message":{"role":"assistant","content":"and so on"},"done":true,"done_reason":"length","eval_count":4096}"#;
    stub.script_chat(ChatScript::raw(&[cut]));
    stub.script_chat(ChatScript::answer("It was the supplier."));
    let r = c.chat_reply(&request()).await.unwrap();
    assert_eq!(r.text, "It was the supplier.");
    let chats: Vec<_> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/api/chat")
        .collect();
    assert_eq!(
        chats[1].json()["think"],
        false,
        "asked again without thinking"
    );

    stub.script_chat(ChatScript::raw(&[cut]));
    stub.script_chat(ChatScript::raw(&[cut]));
    let err = c.chat_reply(&request()).await.unwrap_err();
    assert_eq!(err.entry().problem, "models/reply-cut");
    assert_eq!(
        err.to_string(),
        format!(
            "The model stub:1b on stub wrote past its limit of {} tokens without finishing its answer, so it was stopped. \
             Ask again; if it keeps happening, lower its thinking effort in the Model hosts tab.",
            request().reply_cap()
        )
    );
    // Cut with thinking off already, it would be cut the same way again: it is sent once.
    let sent = || {
        stub.requests()
            .iter()
            .filter(|r| r.path == "/api/chat")
            .count()
    };
    let before = sent();
    stub.script_chat(ChatScript::raw(&[cut]));
    let plain = ChatRequest {
        think: false,
        ..request()
    };
    let err = c.chat_reply(&plain).await.unwrap_err();
    assert_eq!(err.entry().problem, "models/reply-cut");
    assert_eq!(sent(), before + 1, "never sent again unchanged");
}

#[tokio::test]
async fn an_ollama_host_says_what_it_holds_and_cannot_stop_all() {
    let (stub, c) = setup().await;
    stub.respond_json(
        "/api/ps",
        200,
        &json!({"models": [{"name": "stub:1b", "size_vram": 1}]}),
    );
    let client = crate::ModelClient::Ollama(c);
    let s = client.state().await;
    assert_eq!(
        (s.answering, s.loaded.clone(), s.can_stop_all),
        (true, vec!["stub:1b".to_string()], false)
    );
    assert!(
        s.stop_all_why_not
            .unwrap()
            .starts_with("Ollama stops a request")
    );
    assert_eq!(
        client.stop_all().await.unwrap_err().entry().problem,
        "models/cannot-stop-all"
    );
}

// ---- S132 Private trust through the app's own tailnet connection asks once ----

/// A saved host given a name this computer's own lookup never finds (`.invalid` has no address), as a
/// tailnet name is while the Tailscale app is not running here; the stand-in tailnet has it as a peer,
/// so the app's own connection reaches it. Its id and measurements stay. Returns its new address.
fn only_through_the_connection(
    store: &cc_store::PersonStore,
    lib: &cc_egress::testing::StandInTailnet,
    stub: &StubServer,
    scheme: &str,
    name: &str,
) -> String {
    let port = stub.host_port().port;
    let base = format!("{scheme}://{name}:{port}");
    store
        .db()
        .exec(
            "UPDATE model_host SET base_url = ?1 WHERE id = ?2",
            &[
                cc_store::Val::from(&base),
                cc_store::Val::from(host_id_for(&stub.url()).unwrap()),
            ],
        )
        .unwrap();
    lib.peer(name, port, &stub.host_port());
    base
}

/// A gateway that has joined a tailnet through the stand-in library.
async fn joined_gateway(lib: &cc_egress::testing::StandInTailnet) -> Gateway {
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let tailnet = gw.attach_tailnet(
        Some(std::sync::Arc::new(lib.clone())),
        std::sync::Arc::new(cc_egress::testing::MemoryKeys::new()),
    );
    let view = tailnet
        .join(Some("tskey-auth-invented-0001".into()))
        .await
        .unwrap();
    assert!(
        matches!(view.state, cc_egress::TailnetState::On { .. }),
        "{view:?}"
    );
    gw
}

/// S131, criterion 1: a host that only the app's own connection finds is added by its tailnet name.
/// Nothing is asked about plain HTTP, since the peer is on the person's tailnet; its models are read
/// and measured through the connection; and with no tailnet joined the same name is not found.
#[tokio::test]
async fn a_host_only_the_apps_own_connection_finds_is_added_by_its_tailnet_name() {
    let lib = cc_egress::testing::StandInTailnet::new();
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let port = stub.host_port().port;
    let name = format!("http://spark-1.invalid:{port}");
    lib.peer("spark-1.invalid", port, &stub.host_port());

    // Not joined: this computer's own lookup has no address for the name, and nothing else is tried.
    let (_t, store) = person();
    let alone = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let not_joined = Hosts::open(&store, alone).unwrap();
    assert!(matches!(
        not_joined.add(&name, false, None).await.unwrap_err(),
        ModelsError::HostNotFound { .. }
    ));

    // Joined: checked and added with no plain-HTTP question, and reached through the connection.
    let (_t, store) = person();
    let gw = joined_gateway(&lib).await;
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let checked = hosts.check(&name, false, None).await.unwrap();
    assert_eq!(checked.view.models.len(), 1);
    let view = hosts.add(&name, false, None).await.unwrap();
    assert_eq!(view.base_url, name);
    assert_eq!(view.models[0].name, "stub:1b");
    script_probe(&stub, true);
    hosts.probe(&view.id, "stub:1b").await.unwrap();
    let listed = hosts.list().await.unwrap();
    assert!(
        listed[0].models[0].abilities.is_some(),
        "measured through it"
    );
    // An address is never looked for on the tailnet: it is this computer's own network or nothing.
    assert!(
        !gw.finds_through_tailnet(&HostPort::from_url("http://100.64.0.9:8888").unwrap())
            .await
    );
}

#[tokio::test]
async fn a_plain_http_host_through_the_apps_own_connection_is_trusted_for_private_only_after_one_warning()
 {
    let lib = cc_egress::testing::StandInTailnet::new();
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let (_t, store) = person();
    let gw = joined_gateway(&lib).await;
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let id = hosts.add(&stub.url(), false, None).await.unwrap().id;
    script_probe(&stub, true);
    hosts.probe(&id, "stub:1b").await.unwrap();

    // Found by this computer's own lookup, the host keeps today's rule though the app has joined a
    // tailnet: marking it trusted asks nothing, and Private material is routed to it.
    hosts.set_trusted(&id, false, false).await.unwrap();
    hosts.set_trusted(&id, true, false).await.unwrap();
    assert!(!hosts.list().await.unwrap()[0].private_waits);
    assert!(
        hosts
            .pool_now()
            .await
            .unwrap()
            .route_for(Role::Planner, Sensitivity::Private)
            .is_ok()
    );
    hosts.set_trusted(&id, false, false).await.unwrap();

    // Now only the app's own connection finds it, over plain HTTP. Trusting it is refused with the
    // warning, in plain words, and nothing is changed.
    let base = only_through_the_connection(&store, &lib, &stub, "http", "spark-1.invalid");
    let address = HostPort::from_url(&base).unwrap().to_string();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let asked = hosts.set_trusted(&id, true, false).await.unwrap_err();
    assert_eq!(
        asked,
        ModelsError::PreviewConnectionRisk {
            address: address.clone()
        }
    );
    assert_eq!(asked.entry().problem, "models/preview-connection-risk");
    assert_eq!(
        asked.entry().words(),
        format!(
            "{address} is reached over plain HTTP through the app's own Tailscale connection. The library that \
             makes that connection is a preview whose encryption has not been independently checked, so what a \
             Private project sends to this host may not be protected on the way. Say yes only if you accept that \
             for your Private projects. A host behind HTTPS, or one reached through the Tailscale app on this \
             computer, is not asked about."
        )
    );
    assert!(!hosts.config(&id).unwrap().trusted_for_private);
    assert_eq!(
        hosts
            .pool_now()
            .await
            .unwrap()
            .route_for(Role::Planner, Sensitivity::Private)
            .unwrap_err()
            .entry()
            .problem,
        "models/no-trusted-host"
    );

    // The person's yes: it is trusted, Private material is routed to it and reaches it.
    hosts.set_trusted(&id, true, true).await.unwrap();
    let listed = hosts.list().await.unwrap();
    assert!(listed[0].trusted_for_private && !listed[0].private_waits);
    let (to, model) = hosts
        .pool_now()
        .await
        .unwrap()
        .route_for(Role::Planner, Sensitivity::Private)
        .unwrap();
    assert_eq!((to.id.as_str(), model.as_str()), (id.as_str(), "stub:1b"));
    stub.script_chat(ChatScript::answer("Read."));
    let client = hosts
        .client_for(&id, &model)
        .unwrap()
        .at_level(Sensitivity::Private);
    assert_eq!(client.chat_reply(&request()).await.unwrap().text, "Read.");

    // Asked once: the yes is kept with the host in the person's file. Taking the trust away and giving
    // it again asks nothing, and neither does a restart, whose gateway is told of the yes again.
    hosts.set_trusted(&id, false, false).await.unwrap();
    hosts.set_trusted(&id, true, false).await.unwrap();
    let again = joined_gateway(&lib).await;
    let hosts = Hosts::open(&store, again.clone()).unwrap();
    assert!(!again.holds_private_from(&base).await);
    assert!(!hosts.list().await.unwrap()[0].private_waits);
}

#[tokio::test]
async fn routing_refuses_private_material_to_a_host_now_reached_through_the_connection_until_the_yes()
 {
    let lib = cc_egress::testing::StandInTailnet::new();
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let (_t, store) = person();
    let gw = joined_gateway(&lib).await;
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    // Trusted while this computer found it itself (a host on this machine is, when added)...
    let id = hosts.add(&stub.url(), false, None).await.unwrap().id;
    script_probe(&stub, true);
    hosts.probe(&id, "stub:1b").await.unwrap();
    assert!(hosts.config(&id).unwrap().trusted_for_private);
    // ...and later found only by the app's own connection, as when the Tailscale app is quit.
    let base = only_through_the_connection(&store, &lib, &stub, "http", "spark-2.invalid");
    let address = HostPort::from_url(&base).unwrap().to_string();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let before = stub.requests().len();

    // The host says it waits, and routing gives it no Private material, naming it and the warning.
    let listed = hosts.list().await.unwrap();
    assert!(listed[0].trusted_for_private && listed[0].private_waits);
    let pool = hosts.pool_now().await.unwrap();
    let refused = pool
        .route_for(Role::Planner, Sensitivity::Private)
        .unwrap_err();
    assert_eq!(
        refused,
        ModelsError::PrivateWaitsForYes {
            role: Role::Planner,
            id: id.clone(),
            address: address.clone()
        }
    );
    assert_eq!(
        refused.entry().words(),
        format!(
            "Private projects are not sent to {address} yet, so nothing can act as the planner and answerer. It is \
             reached over plain HTTP through the app's own Tailscale connection, and the library that makes that \
             connection is a preview whose encryption has not been independently checked. In Model hosts, read the \
             warning on that host and say yes if you accept it; or start the Tailscale app on this computer, or use \
             a host behind HTTPS."
        )
    );
    assert!(
        pool.spread_for(Role::Extractor, Sensitivity::Private)
            .is_empty()
    );
    assert!(
        pool.route_keeping(Role::Planner, Sensitivity::Private, &id)
            .is_err()
    );
    // Material that is not Private goes to it as before.
    assert!(
        pool.route_for(Role::Planner, Sensitivity::Confidential)
            .is_ok()
    );
    assert!(pool.route_for(Role::Planner, Sensitivity::Public).is_ok());

    // A Private call made all the same is refused at the gateway, before anything is sent, on either
    // kind of client; the host's own details, which carry nothing Private, are still read.
    let listing = stub.requests().len();
    let private = hosts
        .client_for(&id, "stub:1b")
        .unwrap()
        .at_level(Sensitivity::Private);
    let blocked = private.chat_reply(&request()).await.unwrap_err();
    assert_eq!(blocked.entry().problem, "egress/private-through-preview");
    let other = ModelClient::OpenAi(OpenAiClient::new(gw.clone(), hosts.config(&id).unwrap()))
        .at_level(Sensitivity::Private);
    assert_eq!(
        other
            .chat_reply(&request())
            .await
            .unwrap_err()
            .entry()
            .problem,
        "egress/private-through-preview"
    );
    assert_eq!(stub.requests().len(), listing, "nothing reached the host");
    assert!(listing > before, "its version and models were read");
    let shared = hosts
        .client_for(&id, "stub:1b")
        .unwrap()
        .at_level(Sensitivity::Confidential);
    stub.script_chat(ChatScript::answer("Shared."));
    assert_eq!(shared.chat_reply(&request()).await.unwrap().text, "Shared.");

    // The yes, and Private material is routed to it and reaches it.
    hosts.set_trusted(&id, true, true).await.unwrap();
    assert!(!hosts.list().await.unwrap()[0].private_waits);
    assert!(
        hosts
            .pool_now()
            .await
            .unwrap()
            .route_for(Role::Planner, Sensitivity::Private)
            .is_ok()
    );
    stub.script_chat(ChatScript::answer("Private."));
    assert_eq!(
        private.chat_reply(&request()).await.unwrap().text,
        "Private."
    );
}

#[tokio::test]
async fn an_https_host_through_the_apps_own_connection_is_trusted_with_no_warning() {
    let lib = cc_egress::testing::StandInTailnet::new();
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let (_t, store) = person();
    let gw = joined_gateway(&lib).await;
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let id = hosts.add(&stub.url(), false, None).await.unwrap().id;
    script_probe(&stub, true);
    hosts.probe(&id, "stub:1b").await.unwrap();
    hosts.set_trusted(&id, false, false).await.unwrap();

    // Saved with an `https` address, the call keeps its TLS through the connection: nothing is asked.
    let base = only_through_the_connection(&store, &lib, &stub, "https", "spark-3.invalid");
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    assert!(!gw.holds_private_from(&base).await);
    hosts.set_trusted(&id, true, false).await.unwrap();
    assert!(hosts.config(&id).unwrap().trusted_for_private);
    assert!(!hosts.private_waits(&hosts.config(&id).unwrap()).await);
    assert!(
        hosts
            .pool_now()
            .await
            .unwrap()
            .route_for(Role::Planner, Sensitivity::Private)
            .is_ok()
    );
}

/// S189: the writing measure passes a rewrite in English, at length, that ends whole; says why it fails
/// one that is too short or stops part way; and says it couldn't measure a model that does not answer.
#[tokio::test]
async fn the_writing_measure_checks_language_length_and_a_whole_ending() {
    let (stub, c) = setup().await;
    let client = ModelClient::Ollama(c.clone());
    stub.script_chat(ChatScript::answer(
        "The gallery opened late this year. A storm damaged the roof in February, and the fire doors failed their first inspection.\n\nThe director moved the opening to May. It was the only date that let the repairs finish.\n\nThe volunteers were told in March, and the plans for the opening week were changed to suit the new date.",
    ));
    let mut notes = Vec::new();
    let w = crate::probe::writing(&client, "stub:1b", &mut notes).await;
    assert!(w.passed && w.why.is_none(), "{w:?}");
    assert!(notes[0].starts_with("writing: passes"), "{notes:?}");

    stub.script_chat(ChatScript::answer(
        "The roof of the gallery was damaged in the storm.",
    ));
    let w = crate::probe::writing(&client, "stub:1b", &mut Vec::new()).await;
    assert_eq!(w.why.as_deref(), Some("its rewrite was too short"));

    stub.script_chat(ChatScript::answer(
        "The gallery opened late this year because a storm damaged the roof in February and the fire doors failed their first inspection, so the director moved the opening to May, and the volunteers who had planned the first week were told of the change in March by the director herself, who said that the",
    ));
    let w = crate::probe::writing(&client, "stub:1b", &mut Vec::new()).await;
    assert_eq!(w.why.as_deref(), Some("its rewrite stopped part way"));

    let w = crate::probe::writing(&client, "stub:1b", &mut Vec::new()).await;
    assert!(!w.passed);
    assert!(
        w.why
            .as_deref()
            .is_some_and(|x| x.starts_with("Couldn't measure this model")),
        "{w:?}"
    );
}

/// A host not answering is told in the person's words with the network's own, where there are any,
/// after its address.
#[test]
fn a_host_not_answering_is_told_with_the_networks_words() {
    let said = |last_answered, detail: Option<&str>| {
        ModelsError::HostUnreachable {
            host: "spark-2".into(),
            address: "http://spark-2:31434".into(),
            last_answered,
            detail: detail.map(Into::into),
        }
        .entry()
        .message
    };
    assert_eq!(
        said(None, Some("connection reset by peer")),
        "The model host spark-2 is not answering at http://spark-2:31434 (connection reset by peer)."
    );
    assert_eq!(
        said(Some(5), Some("connection reset by peer")),
        "The model host spark-2 is not answering at http://spark-2:31434 (connection reset by peer); \
         it last answered under a minute ago."
    );
    assert_eq!(
        said(None, None),
        "The model host spark-2 is not answering at http://spark-2:31434."
    );
    assert_eq!(
        said(Some(5), None),
        "The model host spark-2 is not answering at http://spark-2:31434; it last answered under a \
         minute ago."
    );
}

// ---- S359 decision roles, pins and what a host serves ----

/// A listed decision model's name with a tag, read from the list: no model is named in code.
fn listed_model(role: DecisionRole) -> String {
    let m = listed_models()
        .iter()
        .find(|m| m.roles.contains(&role))
        .expect("the list holds one for the role");
    format!("{}:tag", m.name)
}

#[tokio::test]
async fn a_decision_probe_keeps_what_the_host_serves_and_an_ordinary_start_probes_nothing() {
    let model = listed_model(DecisionRole::Fallback);
    let stub = StubServer::ollama(&model).await.unwrap();
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw.clone()).unwrap();
    let h = hosts.add(&stub.url(), false, None).await.unwrap();

    // Not tested yet: a listed model is taken to answer decisions, and Locate is never assumed.
    let views = [hosts.host(&h.id).await.unwrap()];
    let route = hosts
        .decision_route(DecisionRole::Decider, &views)
        .unwrap()
        .unwrap();
    assert_eq!(
        (route.held.model.as_str(), route.as_role),
        (model.as_str(), DecisionRole::Fallback)
    );
    assert_eq!(route.held.capability, None);
    assert_eq!(
        hosts.decision_route(DecisionRole::Locate, &views).unwrap(),
        None
    );

    // The probe: three decisions about one state answer; the span, asked on its own, does not.
    stub.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": {
            "late": {"type": "noul", "noul": 0.99},
            "topic": {"type": "choice", "choice": "delivery",
                      "probabilities": {"delivery": 0.98, "weather": 0.01, "unknown": 0.01}},
            "clear": {"type": "score", "score": 1.9,
                      "probabilities": {"0": 0.02, "1": 0.06, "2": 0.92}}
        }}),
    );
    let found = hosts.probe_decisions(&h.id, &model).await.unwrap();
    assert_eq!(found.decisions, Served::Yes);
    assert!(found.locate.is_no(), "{:?}", found.locate);
    assert_eq!(
        (found.questions, found.options, found.context),
        (3, 3, 32768)
    );
    assert_eq!(found.protocol, "/v1/systemone");
    assert_eq!(found.runtime, "ollama 0.40.13");
    let asked: Vec<Value> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/v1/systemone")
        .map(|r| r.json())
        .collect();
    assert_eq!(asked.len(), 2, "decisions, then the span on its own");
    assert_eq!(asked[0]["questions"].as_object().unwrap().len(), 3);
    assert_eq!(asked[1]["questions"]["who"]["type"], "locate");

    // Kept in the person's file: opened again, the record is read and no host is asked anything.
    let before = stub.requests().len();
    let again = Hosts::open(&store, gw.clone()).unwrap();
    assert_eq!(
        again.decision_capability(&h.id, &model).unwrap(),
        Some(found.clone())
    );
    let _ = again.pool().unwrap();
    assert_eq!(
        stub.requests().len(),
        before,
        "an ordinary start probes nothing"
    );

    // The record stands while the digest and the runtime are unchanged, and not past either.
    let held = again.held_decision_models(&views).unwrap();
    assert_eq!(held[0].capability, Some(found));
    let mut updated = views.clone();
    updated[0].version = Some("0.41.0".into());
    assert_eq!(
        again.held_decision_models(&updated).unwrap()[0].capability,
        None
    );
    let mut repulled = views.clone();
    repulled[0].models[0].digest = "another".into();
    assert_eq!(
        again.held_decision_models(&repulled).unwrap()[0].capability,
        None
    );
}

/// S360: a decision server that is not Ollama (it lists its model at `/v1/models` and answers
/// `/v1/systemone`) holds the decision model, and a probe finds that it serves Locate, in characters.
#[tokio::test]
async fn a_decision_server_beside_ollama_serves_the_decision_model_and_locate() {
    let model = listed_model(DecisionRole::Decider);
    let stub = StubServer::start().await.unwrap();
    stub.respond_json(
        "/v1/models",
        200,
        &json!({"object": "list", "data": [{"id": model, "object": "model",
            "meta": {"engine": "mlx", "decision_type": "pplx-decider"}}]}),
    );
    stub.respond("/health", 200, "application/json", r#"{"status":"ok"}"#);
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw).unwrap();
    let h = hosts.add(&stub.url(), false, None).await.unwrap();
    assert_eq!(hosts.kind(&h.id).unwrap(), HostKind::OpenAi);
    let details = hosts.client(&h.id).unwrap().show(&model).await.unwrap();
    assert_eq!(details.capabilities, ["decision"], "not a chat model");

    let views = [hosts.host(&h.id).await.unwrap()];
    let route = hosts
        .decision_route(DecisionRole::Decider, &views)
        .unwrap()
        .unwrap();
    assert_eq!(
        (route.held.model.as_str(), route.as_role),
        (model.as_str(), DecisionRole::Decider)
    );
    assert_eq!(
        hosts.decision_route(DecisionRole::Locate, &views).unwrap(),
        None,
        "Locate is not assumed of any host before it is probed"
    );

    // It answers the questions each request asks: the decisions, then the span on its own.
    stub.answer_questions(
        "/v1/systemone",
        &json!({
            "late": {"type": "noul", "noul": 0.99},
            "topic": {"type": "choice", "choice": "delivery", "confidence": 0.97,
                      "probabilities": {"delivery": 0.98, "weather": 0.01, "unknown": 0.01}},
            "clear": {"type": "score", "score": 1.9, "confidence": 0.9,
                      "legend": {"0": "no cause is given", "1": "a cause is hinted at", "2": "the cause is stated"},
                      "probabilities": {"0": 0.02, "1": 0.06, "2": 0.92}},
            "who": {"type": "locate", "spans": [
                {"start": 76, "end": 88, "text": "Maria Keller", "score": 0.97}]},
            // The unit's probe, answered as a host counting UTF-8 bytes does: after two accents, an
            // emoji and two Han characters, the words are at bytes 44 to 56, characters 35 to 47.
            "signer": {"type": "locate", "spans": [
                {"start": 44, "end": 56, "text": "Maria Keller", "score": 0.97}]}
        }),
    );
    let found = hosts.probe_decisions(&h.id, &model).await.unwrap();
    assert_eq!(found.decisions, Served::Yes);
    assert_eq!(found.locate, Served::Yes);
    assert_eq!(found.offsets, Some(crate::Unit::Bytes));
    assert_eq!(found.runtime, "an OpenAI-compatible server");
    assert_eq!(found.backend, "mlx");
    assert_eq!(
        found.digest, model,
        "this kind of host gives no digest: its name stands for one"
    );
    let route = hosts
        .decision_route(DecisionRole::Locate, &views)
        .unwrap()
        .expect("Locate goes where a probe found it served");
    assert_eq!(route.held.model, model);

    // An input past what it reads is "too long", in this server's words.
    stub.respond_json(
        "/v1/systemone",
        400,
        &json!({"error": {"code": 400, "type": "exceed_context_size_error",
            "message": "Locate input exceeds max_length (9000 > 8192)"}}),
    );
    let s1 = OllamaSystemOne::over(hosts.client(&h.id).unwrap().uncached(), &model);
    let asks = std::collections::BTreeMap::from([(
        "who".to_string(),
        Question::Locate {
            instructions: "The person who signed".into(),
        },
    )]);
    let said = s1.decide("Maria Keller signed.", &asks).await.unwrap();
    assert_eq!(said["who"], Answer::TooLong);
}

/// A decision service of its own, as the one the app is built for answers: its health address
/// says the model, the pinned revision, the precision and what it reads; its list of models names
/// the kinds of question it answers; and it takes requests at `/v1/decisions`.
async fn a_decision_service(model: &str) -> StubServer {
    let stub = StubServer::start().await.unwrap();
    stub.respond_json(
        "/v1/models",
        200,
        &json!({"object": "list", "data": [{"id": model, "object": "model",
            "owned_by": "its-maker", "capabilities": ["choice", "noul", "score", "locate"]}]}),
    );
    stub.respond_json(
        "/health",
        200,
        &json!({"status": "ready", "model": model, "revision": "0123456789abcdef0123",
            "dtype": "bfloat16", "torch": "2.14.0", "mode": "separate", "fast": false,
            "locate": true, "max_length": 32768}),
    );
    stub
}

/// The probe's questions, answered as a model that works does, with Locate counting characters.
fn the_probes_answers() -> serde_json::Value {
    json!({
        "late": {"type": "noul", "noul": 0.99},
        "topic": {"type": "choice", "choice": "delivery", "confidence": 0.97,
                  "probabilities": {"delivery": 0.98, "weather": 0.01, "unknown": 0.01}},
        "clear": {"type": "score", "score": 1.9, "confidence": 0.9,
                  "legend": {"0": "no cause is given", "1": "a cause is hinted at", "2": "the cause is stated"},
                  "probabilities": {"0": 0.02, "1": 0.06, "2": 0.92}},
        "who": {"type": "locate", "spans": [
            {"start": 76, "end": 88, "text": "Maria Keller", "score": 0.97}]},
        "signer": {"type": "locate", "spans": [
            {"start": 35, "end": 47, "text": "Maria Keller", "score": 0.97}]}
    })
}

/// S360: a decision service of its own holds the decision model under its maker's own name. The
/// test of the host finds the interface it speaks and keeps it on the record with the revision,
/// the precision and what it reads; every request goes to `/v1/decisions` and names no model.
#[tokio::test]
async fn a_decision_service_of_its_own_is_asked_at_its_own_address_and_names_no_model() {
    let model = "perplexity-ai/pplx-decider-v1.3";
    assert!(
        crate::listed(model).is_some(),
        "the maker's own name is listed"
    );
    let stub = a_decision_service(model).await;
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw).unwrap();
    let h = hosts.add(&stub.url(), false, None).await.unwrap();
    assert_eq!(hosts.kind(&h.id).unwrap(), HostKind::OpenAi);
    let details = hosts.client(&h.id).unwrap().show(model).await.unwrap();
    assert_eq!(details.capabilities, ["decision"], "not a chat model");
    assert_eq!(
        details.context_length,
        Some(32768),
        "read from its health address"
    );

    stub.answer_questions("/v1/decisions", &the_probes_answers());
    let found = hosts.probe_decisions(&h.id, model).await.unwrap();
    assert_eq!(found.decisions, Served::Yes);
    assert_eq!(found.locate, Served::Yes);
    assert_eq!(found.offsets, Some(crate::Unit::Chars));
    assert_eq!(found.protocol, "/v1/decisions");
    assert_eq!(found.digest, "0123456789abcdef0123", "its pinned revision");
    assert_eq!(found.quantisation, "bfloat16");
    assert_eq!(found.context, 32768);
    assert_eq!(found.runtime, "a decision service on torch 2.14.0");
    assert_eq!(found.backend, "torch 2.14.0");
    let asked: Vec<_> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path.starts_with("/v1/") && r.path != "/v1/models")
        .collect();
    assert!(!asked.is_empty());
    for r in &asked {
        assert_eq!(r.path, "/v1/decisions");
        let body = r.json();
        assert!(body.get("model").is_none(), "{body}");
        assert!(body["state"].is_string() && body["questions"].is_object());
    }

    // The record stands for the host as it is listed, so both roles go to it, and a client built
    // from the record asks as the record says with no question of the host.
    let views = [hosts.host(&h.id).await.unwrap()];
    for role in [DecisionRole::Decider, DecisionRole::Locate] {
        let route = hosts
            .decision_route(role, &views)
            .unwrap()
            .expect("a route");
        assert_eq!(route.held.model, model);
        assert_eq!(
            route.held.capability.as_ref().map(|c| c.protocol.as_str()),
            Some("/v1/decisions")
        );
    }
}

/// S426: a decision service that reads the requests that wait together in one pass says how many it
/// takes, at its health address, and is sent that many at once; asked once, however many requests.
#[tokio::test]
async fn a_decision_service_is_sent_as_many_at_once_as_it_says_it_takes() {
    let model = "perplexity-ai/pplx-decider-v1.3";
    let stub = a_decision_service(model).await;
    stub.respond_json(
        "/health",
        200,
        &json!({"status": "ready", "model": model, "revision": "0123456789abcdef0123", "at_once": 6}),
    );
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw).unwrap();
    let h = hosts.add(&stub.url(), false, None).await.unwrap();
    let s1 = OllamaSystemOne::over(hosts.client(&h.id).unwrap().uncached(), model)
        .speaking(crate::Protocol::Decisions)
        .with_context(32768);
    stub.answer_questions("/v1/decisions", &the_probes_answers());
    let asked = |stub: &StubServer| {
        stub.requests()
            .iter()
            .filter(|r| r.path == "/health")
            .count()
    };
    let before = asked(&stub);
    for text in ["The parcel came late.", "The parcel came on time."] {
        let asks = std::collections::BTreeMap::from([(
            "late".to_string(),
            Question::Noul {
                instructions: "Was it late?".into(),
            },
        )]);
        s1.decide(text, &asks).await.unwrap();
    }
    let queue = crate::HostQueue::of(&hosts.config(&h.id).unwrap().base_url);
    assert_eq!(queue.width(), 6);
    assert_eq!(asked(&stub) - before, 1, "asked once");
}

/// A decision asked for a map or a reading in depth goes on the mapping lane of its host's queue
/// (S363): with one place on the host, a person's request that came after it is sent before it.
#[tokio::test]
async fn a_mappings_decision_waits_behind_a_persons_on_its_hosts_queue() {
    let model = "perplexity-ai/pplx-decider-v1.3";
    let stub = a_decision_service(model).await;
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw).unwrap();
    let h = hosts.add(&stub.url(), false, None).await.unwrap();
    let s1 = OllamaSystemOne::over(hosts.client(&h.id).unwrap().uncached(), model)
        .speaking(crate::Protocol::Decisions)
        .with_context(32768);
    stub.answer_questions("/v1/decisions", &the_probes_answers());
    let queue = crate::HostQueue::of(&hosts.config(&h.id).unwrap().base_url);
    queue.at_most(1);
    // The first holds the one place while the others come to wait for it.
    stub.hold_where("The first parcel", 1_000);
    let asks = std::collections::BTreeMap::from([(
        "late".to_string(),
        Question::Noul {
            instructions: "Was it late?".into(),
        },
    )]);
    let sent = |stub: &StubServer| -> Vec<String> {
        stub.requests()
            .iter()
            .filter(|r| r.path == "/v1/decisions")
            .map(|r| r.json().to_string())
            .collect()
    };
    // Bounded: a request that never comes fails the test by name, never holds up the rest.
    let wait_until = async |ready: &dyn Fn() -> bool| {
        for _ in 0..2_000 {
            if ready() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("the requests did not come to the queue in 10 s");
    };
    let mapping = s1.clone().for_mapping();
    let (first, mapped, persons) = tokio::join!(
        s1.decide("The first parcel came late.", &asks),
        async {
            wait_until(&|| !sent(&stub).is_empty()).await;
            mapping.decide("The mapped parcel came late.", &asks).await
        },
        async {
            wait_until(&|| queue.waiting() == (0, 1)).await;
            s1.decide("The person's parcel came late.", &asks).await
        },
    );
    for said in [first, mapped, persons] {
        said.unwrap();
    }
    let order: Vec<&str> = sent(&stub)
        .iter()
        .map(|b| match b {
            b if b.contains("The first parcel") => "first",
            b if b.contains("The person's parcel") => "person",
            _ => "mapping",
        })
        .collect();
    assert_eq!(order, ["first", "person", "mapping"]);
}

/// S360: a decision service that is full refuses the next request as one too many (429). It is
/// answering: the request is sent again after a wait, the host's queue sends fewer at once from
/// then on, and the model is never marked as not answering, however long it stays full.
#[tokio::test]
async fn a_decision_service_that_is_full_is_asked_again_and_never_taken_for_failing() {
    let model = "perplexity-ai/pplx-decider-v1.3";
    let stub = a_decision_service(model).await;
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw).unwrap();
    let h = hosts.add(&stub.url(), false, None).await.unwrap();
    let s1 = OllamaSystemOne::over(hosts.client(&h.id).unwrap().uncached(), model)
        .speaking(crate::Protocol::Decisions)
        .with_context(32768);
    let asks = std::collections::BTreeMap::from([(
        "late".to_string(),
        Question::Noul {
            instructions: "Was it late?".into(),
        },
    )]);
    let full = json!({"error": "Inference queue is full; retry later"});
    stub.respond_json("/v1/decisions", 429, &full);
    let (said, ()) = tokio::join!(s1.decide("The parcel came late.", &asks), async {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        stub.answer_questions("/v1/decisions", &the_probes_answers());
    });
    assert!(matches!(said.unwrap()["late"], Answer::Noul { .. }));
    let posts = |stub: &StubServer| {
        stub.requests()
            .iter()
            .filter(|r| r.path == "/v1/decisions")
            .count()
    };
    assert_eq!(posts(&stub), 2, "refused once, then answered");
    let queue = crate::HostQueue::of(&hosts.config(&h.id).unwrap().base_url);
    assert_eq!(
        queue.width(),
        crate::SERVICE_AT_ONCE - 1,
        "one fewer at once"
    );

    // Full for as long as the request is tried: it fails as refused, and the model still answers.
    stub.respond_json("/v1/decisions", 429, &full);
    let before = posts(&stub);
    let err = s1.decide("The parcel came late.", &asks).await.unwrap_err();
    assert!(
        matches!(err, crate::ModelsError::HostRefused { status: 429, .. }),
        "{err:?}"
    );
    assert!(!err.is_no_answer());
    assert_eq!(posts(&stub) - before, 1 + crate::BUSY_RETRIES as usize);
    assert!(queue.answers(model), "busy is not away");
    assert_eq!(queue.width(), 1, "never below one");
}

#[tokio::test]
async fn only_a_listed_model_is_pinned_to_a_decision_role() {
    let model = listed_model(DecisionRole::Fallback);
    let stub = StubServer::ollama(&model).await.unwrap();
    let (_t, store) = person();
    let gw = Gateway::new(EgressConfig::default(), OutboundLog::memory().0).unwrap();
    let hosts = Hosts::open(&store, gw).unwrap();
    let h = hosts.add(&stub.url(), false, None).await.unwrap();

    let e = hosts
        .pin_decision(DecisionRole::Decider, &h.id, "some-other-decider:2b")
        .unwrap_err();
    assert_eq!(e.entry().problem, "models/decision-model-not-listed");
    let e = hosts
        .probe_decisions(&h.id, "some-other-decider:2b")
        .await
        .unwrap_err();
    assert_eq!(e.entry().problem, "models/decision-model-not-listed");
    assert_eq!(
        hosts
            .pin_decision(DecisionRole::Decider, "nope", &model)
            .unwrap_err()
            .entry()
            .problem,
        "models/no-such-host"
    );

    hosts
        .pin_decision(DecisionRole::Decider, &h.id, &model)
        .unwrap();
    assert_eq!(
        hosts.decision_pins().unwrap(),
        vec![(DecisionRole::Decider, h.id.clone(), model.clone())]
    );
    assert!(
        hosts.pins().unwrap().is_empty(),
        "a decision pin is no chat role's pin"
    );
    let views = [hosts.host(&h.id).await.unwrap()];
    let route = hosts
        .decision_route(DecisionRole::Decider, &views)
        .unwrap()
        .unwrap();
    assert_eq!(
        route.as_role,
        DecisionRole::Decider,
        "pinned, it answers as the decision model"
    );
    assert!(hosts.unpin_decision(DecisionRole::Decider).unwrap());
    assert!(hosts.decision_pins().unwrap().is_empty());
}
