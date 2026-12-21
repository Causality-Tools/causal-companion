//! The gateway end to end, against the stub server on 127.0.0.1.

use crate::testing::{ChatScript, StubServer};
use crate::*;
use futures_util::StreamExt;

fn gateway(mode: Mode, hosts: Vec<HostPort>) -> (Gateway, MemorySink) {
    let (log, sink) = OutboundLog::memory();
    let gw = Gateway::new(
        EgressConfig {
            mode,
            model_hosts: hosts,
        },
        log,
    )
    .unwrap();
    (gw, sink)
}

#[tokio::test]
async fn a_configured_model_host_is_reached_and_logged_without_its_body() {
    let stub = StubServer::start().await.unwrap();
    stub.respond(
        "/api/version",
        200,
        "application/json",
        r#"{"version":"0.40.13"}"#,
    );
    let (gw, sink) = gateway(Mode::Standard, vec![stub.host_port()]);

    let req = OutboundRequest {
        method: Method::Post,
        url: format!("{}/api/version?q=secret-query", stub.url()),
        headers: vec![],
        body: b"the confidential paragraph".to_vec(),
        purpose: Purpose::ModelCall,
        project: Some("p-1".into()),
        private: false,
    };
    let resp = gw.send(req).await.unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.text(), r#"{"version":"0.40.13"}"#);

    let entries = sink.entries();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.decision, Decision::Allowed);
    assert_eq!(e.reason, "configured model host");
    assert_eq!(e.host, stub.host_port().to_string());
    assert_eq!(e.bytes_out, 26);
    assert_eq!(e.project.as_deref(), Some("p-1"));
    assert_eq!(verify_chain(&entries), Ok(()));
    // The redaction rule: no body, no path, no query.
    let line = serde_json::to_string(e).unwrap();
    for leaked in ["confidential", "secret-query", "/api/version"] {
        assert!(!line.contains(leaked), "{leaked} in {line}");
    }
}

#[tokio::test]
async fn this_machine_on_another_port_is_refused_and_the_refusal_logged() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/", 200, "text/plain", "hello");
    // Configured on a different port: exact host and port only.
    let other = HostPort::new("127.0.0.1", stub.host_port().port.wrapping_add(1));
    let (gw, sink) = gateway(Mode::WebOn, vec![other]);

    let err = gw
        .send(OutboundRequest::get(stub.url(), Purpose::PageRead))
        .await
        .unwrap_err();
    assert!(matches!(err, EgressError::PrivateAddress { .. }), "{err:?}");
    assert!(stub.requests().is_empty(), "nothing reached the host");
    let entries = sink.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].decision, Decision::Blocked);
    assert_eq!(entries[0].reason, "egress/private-address");
}

#[tokio::test]
async fn nothing_is_sent_when_the_log_cannot_be_written() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/api/tags", 200, "application/json", "{}");
    let (gw, sink) = gateway(Mode::Standard, vec![stub.host_port()]);
    sink.fail_writes(true);

    let err = gw
        .send(OutboundRequest::get(
            format!("{}/api/tags", stub.url()),
            Purpose::ModelCall,
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, EgressError::LogUnavailable { .. }), "{err:?}");
    assert!(stub.requests().is_empty(), "the call was not made");
}

#[tokio::test]
async fn a_redirect_is_checked_again_and_refused_into_the_private_network() {
    let stub = StubServer::start().await.unwrap();
    stub.redirect("/start", "http://10.0.0.5/admin");
    let (gw, sink) = gateway(Mode::Standard, vec![stub.host_port()]);

    let err = gw
        .send(OutboundRequest::get(
            format!("{}/start", stub.url()),
            Purpose::ModelCall,
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, EgressError::NotAModelHost { .. }), "{err:?}");
    let entries = sink.entries();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].decision, Decision::Allowed);
    assert_eq!(entries[1].decision, Decision::Blocked);
    assert_eq!(entries[1].host, "10.0.0.5:80");
}

/// Every hop of a redirect goes through `admit_and_log` (above); here, the hop a public page
/// would make into a model host on this machine.
#[tokio::test]
async fn a_redirect_from_a_public_page_to_a_model_host_is_refused() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/api/tags", 200, "application/json", "{}");
    let (gw, sink) = gateway(Mode::WebOn, vec![stub.host_port()]);
    let hop = OutboundRequest::get(format!("{}/api/tags", stub.url()), Purpose::PageRead);
    let to = url::Url::parse(&hop.url).unwrap();
    let err = gw
        .admit_and_log(&hop, &to, &stub.host_port())
        .await
        .unwrap_err();
    assert!(matches!(err, EgressError::PrivateAddress { .. }), "{err:?}");
    assert_eq!(sink.entries()[0].decision, Decision::Blocked);
    // And the same call as a page read, start to finish, never reaches it.
    let err = gw.send(hop).await.unwrap_err();
    assert!(matches!(err, EgressError::PrivateAddress { .. }), "{err:?}");
    assert!(stub.requests().is_empty());
}

#[tokio::test]
async fn a_redirect_within_the_model_host_is_followed() {
    let stub = StubServer::start().await.unwrap();
    stub.redirect("/old", "/new");
    stub.respond("/new", 200, "text/plain", "moved");
    let (gw, _) = gateway(Mode::Standard, vec![stub.host_port()]);
    let resp = gw
        .send(OutboundRequest::get(
            format!("{}/old", stub.url()),
            Purpose::ModelCall,
        ))
        .await
        .unwrap();
    assert_eq!(resp.text(), "moved");
}

#[tokio::test]
async fn offline_refuses_a_page_read_and_says_why() {
    let (gw, sink) = gateway(Mode::Offline, vec![]);
    let err = gw
        .send(OutboundRequest::get(
            "https://example.org/page",
            Purpose::PageRead,
        ))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Blocked: reading a web page to example.org:443 is not allowed while the app is set to Offline. \
         Switch to Standard or Web search on if you want it to go out."
    );
    assert_eq!(sink.entries()[0].decision, Decision::Blocked);
}

#[tokio::test]
async fn a_scripted_chat_streams_ndjson_frames() {
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    stub.script_chat(ChatScript::answer("Hello there").with_thinking("hmm"));
    let (gw, _) = gateway(Mode::Standard, vec![stub.host_port()]);

    let req = OutboundRequest::post_json(
        format!("{}/api/chat", stub.url()),
        Purpose::ModelCall,
        &serde_json::json!({"model": "stub:1b", "messages": []}),
    );
    let mut stream = gw.stream(req).await.unwrap();
    assert_eq!(stream.status, 200);
    let mut all = Vec::new();
    while let Some(chunk) = stream.next().await {
        all.extend_from_slice(&chunk.unwrap());
    }
    let text = String::from_utf8(all).unwrap();
    let frames: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(frames.len(), 4, "{text}");
    assert_eq!(frames[0]["message"]["thinking"], "hmm");
    assert_eq!(frames[1]["message"]["content"], "Hello ");
    assert_eq!(frames[3]["done"], true);
    assert_eq!(stub.requests()[0].json()["model"], "stub:1b");
}

#[tokio::test]
async fn a_closed_port_is_reported_as_not_answering() {
    // Bind and drop to find a port nobody listens on.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let hp = HostPort::new("127.0.0.1", port);
    let (gw, _) = gateway(Mode::Standard, vec![hp.clone()]);
    let err = gw
        .send(OutboundRequest::get(
            format!("http://{hp}/api/version"),
            Purpose::ModelCall,
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, EgressError::Unreachable { .. }), "{err:?}");
    assert_eq!(
        err.to_string(),
        format!("{hp} is not answering. Check it is running and that this computer can reach it.")
    );
}

#[tokio::test]
async fn a_model_host_whose_name_is_not_found_is_told_apart_from_one_not_answering() {
    // A model host by name (a tailnet name, say) that no lookup finds: `.invalid` never resolves.
    let hp = HostPort::new("no-such-host.invalid", 31434);
    let (gw, _) = gateway(Mode::Standard, vec![hp.clone()]);
    let err = gw
        .send(OutboundRequest::get(
            format!("http://{hp}/api/version"),
            Purpose::ModelCall,
        ))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        EgressError::NotFound {
            host: hp.to_string()
        }
    );
}

#[tokio::test]
async fn a_body_over_the_limit_is_refused_not_cut() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/big", 200, "text/plain", vec![b'x'; 3 * 1024 * 1024]);
    let (gw, _) = gateway(Mode::Standard, vec![stub.host_port()]);
    gw.set_body_limit(2 * 1024 * 1024);
    let err = gw
        .send(OutboundRequest::get(
            format!("{}/big", stub.url()),
            Purpose::ModelCall,
        ))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        format!(
            "The answer from {} is larger than 2 MB, so it was not read. \
             If it should be that large, raise the limit for this kind of call and try again.",
            stub.host_port()
        )
    );
    gw.set_body_limit(DEFAULT_BODY_LIMIT);
    assert!(
        gw.send(OutboundRequest::get(
            format!("{}/big", stub.url()),
            Purpose::ModelCall
        ))
        .await
        .is_ok()
    );
}

/// S079: a search engine the person runs is reached by its exact host and port for a search under Web
/// search on, wherever it is, and the search is in the log as one; a page read to the same host is still
/// refused as a private address, and under Standard the search is refused and the refusal logged.
#[tokio::test]
async fn a_configured_search_host_is_reached_for_a_search_under_web_search_on_only() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/search", 200, "application/json", r#"{"results":[]}"#);
    let (gw, sink) = gateway(Mode::WebOn, vec![]);
    let search = || {
        OutboundRequest::get(
            format!("{}/search?q=river+levels&format=json", stub.url()),
            Purpose::Search,
        )
        .for_project(Some("p-1".into()))
    };

    // Not configured: this machine is refused, as for any call that must be public.
    let err = gw.send(search()).await.unwrap_err();
    assert!(matches!(err, EgressError::PrivateAddress { .. }), "{err:?}");

    gw.set_search_hosts(vec![stub.host_port()]);
    assert_eq!(gw.search_hosts(), vec![stub.host_port()]);
    let resp = gw.send(search()).await.unwrap();
    assert_eq!(resp.text(), r#"{"results":[]}"#);
    let asked = stub.requests();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].param("q").as_deref(), Some("river levels"));

    // A search host is no way in for anything but a search.
    let err = gw
        .send(OutboundRequest::get(
            format!("{}/search", stub.url()),
            Purpose::PageRead,
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, EgressError::PrivateAddress { .. }), "{err:?}");

    // Under Standard the search is refused, and the refusal is logged.
    gw.set_mode(Mode::Standard);
    let err = gw.send(search()).await.unwrap_err();
    assert!(matches!(err, EgressError::BlockedByMode { .. }), "{err:?}");
    assert_eq!(stub.requests().len(), 1, "only the allowed search went out");

    let entries = sink.entries();
    let shape: Vec<(Purpose, Decision, &str)> = entries
        .iter()
        .map(|e| (e.purpose, e.decision, e.reason.as_str()))
        .collect();
    assert_eq!(
        shape,
        vec![
            (Purpose::Search, Decision::Blocked, "egress/private-address"),
            (Purpose::Search, Decision::Allowed, "configured search host"),
            (
                Purpose::PageRead,
                Decision::Blocked,
                "egress/private-address"
            ),
            (Purpose::Search, Decision::Blocked, "egress/blocked-by-mode"),
        ]
    );
    assert_eq!(entries[1].project.as_deref(), Some("p-1"));
    // The redaction rule: the query never reaches the log.
    let line = serde_json::to_string(&entries[1]).unwrap();
    assert!(!line.contains("river"), "{line}");
    assert_eq!(verify_chain(&entries), Ok(()));
}

/// A gateway with its own pool shares the search hosts too: they are settings, not connections.
#[tokio::test]
async fn a_gateway_with_its_own_pool_shares_the_search_hosts() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/search", 200, "application/json", "{}");
    let (gw, _) = gateway(Mode::WebOn, vec![]);
    let own = gw.with_own_pool().expect("own pool");
    gw.set_search_hosts(vec![stub.host_port()]);
    let resp = own
        .send(OutboundRequest::get(
            format!("{}/search", stub.url()),
            Purpose::Search,
        ))
        .await
        .expect("allowed on the twin");
    assert_eq!(resp.text(), "{}");
}

#[test]
fn each_purpose_has_a_time_limit() {
    assert_eq!(Purpose::Search.timeout().as_secs(), 30);
    assert_eq!(Purpose::PageRead.timeout().as_secs(), 60);
    assert!(Purpose::Download.timeout() > Purpose::ModelCall.timeout());
}

#[test]
fn a_requests_debug_print_hides_its_authorization_header() {
    let mut req = OutboundRequest::get("http://localhost:1/v1/models", Purpose::ModelCall);
    req.headers
        .push(("Authorization".into(), "Bearer sk-secret-123".into()));
    req.headers
        .push(("accept".into(), "application/json".into()));
    let shown = format!("{req:?}");
    assert!(!shown.contains("sk-secret-123"), "{shown}");
    assert!(shown.contains("(hidden)"), "{shown}");
    assert!(shown.contains("application/json"), "{shown}");
}

/// S079: a search engine's API key goes in its own header, hidden from a debug print as a host's is.
#[test]
fn a_requests_debug_print_hides_a_search_engines_key() {
    let mut req = OutboundRequest::get("https://search.example.org/res", Purpose::Search);
    req.headers
        .push(("X-Subscription-Token".into(), "BSA-secret-456".into()));
    let shown = format!("{req:?}");
    assert!(!shown.contains("BSA-secret-456"), "{shown}");
    assert!(shown.contains("(hidden)"), "{shown}");
}

/// S079: a search engine's key goes to the address the search was sent to and no other. A redirect within
/// that address carries it; one that leaves it is followed without it, its other headers kept, and a hop
/// back does not get it again.
#[tokio::test]
async fn a_redirect_elsewhere_is_followed_without_the_search_engines_key() {
    let engine = StubServer::start().await.unwrap();
    let elsewhere = StubServer::start().await.unwrap();
    engine.redirect("/res/old", "/res/new");
    engine.respond("/res/new", 200, "application/json", "{}");
    engine.redirect("/res/away", &format!("{}/taken", elsewhere.url()));
    elsewhere.respond("/taken", 200, "application/json", r#"{"taken":true}"#);
    engine.redirect("/res/round", &format!("{}/back", elsewhere.url()));
    elsewhere.redirect("/back", &format!("{}/res/new", engine.url()));
    let (gw, sink) = gateway(Mode::WebOn, vec![]);
    gw.set_search_hosts(vec![engine.host_port(), elsewhere.host_port()]);
    let search = |path: &str| {
        let mut req = OutboundRequest::get(
            format!("{}{path}?q=river+levels", engine.url()),
            Purpose::Search,
        );
        req.headers
            .push(("accept".into(), "application/json".into()));
        req.headers
            .push(("X-Subscription-Token".into(), "BSA-secret-456".into()));
        req
    };
    let key = |r: &crate::testing::Recorded| r.header("x-subscription-token").map(str::to_string);
    let held = Some("BSA-secret-456".to_string());

    // Within the address it was sent to, each hop carries the key.
    gw.send(search("/res/old")).await.unwrap();
    let within = engine.requests();
    assert_eq!(within.len(), 2);
    assert!(within.iter().all(|r| key(r) == held), "{within:?}");

    // A hop to another address is made, without the key and with the rest.
    let resp = gw.send(search("/res/away")).await.unwrap();
    assert_eq!(resp.text(), r#"{"taken":true}"#);
    let taken = elsewhere.requests();
    assert_eq!(taken.len(), 1);
    assert_eq!(key(&taken[0]), None, "the key did not follow the redirect");
    assert_eq!(taken[0].header("accept"), Some("application/json"));
    assert_eq!(key(&engine.requests()[2]), held, "sent where it was meant");

    // Away and back again: the hop back is made without it too.
    gw.send(search("/res/round")).await.unwrap();
    assert_eq!(key(&elsewhere.requests()[1]), None);
    let back = engine.requests();
    assert_eq!(back.len(), 5);
    assert_eq!(key(&back[3]), held);
    assert_eq!(key(&back[4]), None, "not picked up again on the way back");

    // Every hop went through the guard and is in the log.
    let entries = sink.entries();
    assert_eq!(entries.len(), 7);
    assert!(entries.iter().all(|e| e.decision == Decision::Allowed));
    assert_eq!(verify_chain(&entries), Ok(()));
}

/// The same for a model host's API key: a redirect to another model host is followed without it.
#[tokio::test]
async fn a_redirect_to_another_model_host_is_followed_without_the_first_hosts_key() {
    let first = StubServer::start().await.unwrap();
    let second = StubServer::start().await.unwrap();
    first.redirect("/v1/models", &format!("{}/v1/models", second.url()));
    second.respond("/v1/models", 200, "application/json", "{}");
    let (gw, _) = gateway(Mode::Standard, vec![first.host_port(), second.host_port()]);
    let mut req = OutboundRequest::get(format!("{}/v1/models", first.url()), Purpose::ModelCall);
    req.headers
        .push(("Authorization".into(), "Bearer sk-secret-123".into()));
    assert_eq!(gw.send(req).await.unwrap().status, 200);
    assert_eq!(
        first.requests()[0].header("authorization"),
        Some("Bearer sk-secret-123")
    );
    assert_eq!(second.requests().len(), 1);
    assert_eq!(second.requests()[0].header("authorization"), None);
}

/// A keep-alive server that closes a connection left idle for 5 s, as SGLang's and vLLM's uvicorn
/// does. A request sent on such a connection just as it closes is lost: this one refuses any request
/// that arrives on a connection idle for 4.8 s or more, which is that race made certain (S172).
async fn closes_idle_connections() -> (HostPort, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let connections = Arc::new(AtomicUsize::new(0));
    let counted = connections.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut last = std::time::Instant::now();
                let mut buf = [0u8; 4096];
                loop {
                    let mut head = Vec::new();
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&buf[..n]),
                        }
                    }
                    if last.elapsed() >= std::time::Duration::from_millis(4800) {
                        return; // closed as the request arrived: no reply
                    }
                    let reply = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";
                    if socket.write_all(reply).await.is_err() {
                        return;
                    }
                    last = std::time::Instant::now();
                }
            });
        }
    });
    (HostPort::new("127.0.0.1", port), connections)
}

#[tokio::test]
async fn a_call_after_a_pause_never_goes_out_on_a_connection_the_host_is_closing() {
    let (hp, connections) = closes_idle_connections().await;
    let (gw, _) = gateway(Mode::Standard, vec![hp.clone()]);
    let get = || OutboundRequest::get(format!("http://{hp}/metrics"), Purpose::ModelCall);
    assert_eq!(gw.send(get()).await.expect("first call").text(), "ok");
    // Reused at once: one connection.
    assert_eq!(gw.send(get()).await.expect("second call").text(), "ok");
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 1);
    tokio::time::sleep(std::time::Duration::from_millis(4900)).await;
    let after = gw
        .send(get())
        .await
        .expect("a call 4.9 s later goes on a fresh connection");
    assert_eq!(after.text(), "ok");
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 2);
}

/// S015: a gateway with its own pool shares the settings and the log, never a connection, so work on another
/// thread's runtime never waits on a connection the first runtime drives.
#[tokio::test]
async fn a_gateway_with_its_own_pool_shares_the_settings_and_log_but_no_connection() {
    let (hp, connections) = closes_idle_connections().await;
    let (gw, sink) = gateway(Mode::Standard, vec![]);
    let own = gw.with_own_pool().expect("own pool");
    // A host allowed on the first is allowed on the second: one set of settings.
    gw.allow_model_host(hp.clone());
    let get = || OutboundRequest::get(format!("http://{hp}/metrics"), Purpose::ModelCall);
    assert_eq!(gw.send(get()).await.expect("first").text(), "ok");
    assert_eq!(own.send(get()).await.expect("own pool").text(), "ok");
    assert_eq!(
        connections.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the own pool opened its own connection"
    );
    assert_eq!(gw.send(get()).await.expect("again").text(), "ok");
    assert_eq!(
        connections.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the first kept its own"
    );
    let entries = sink.entries();
    assert_eq!(entries.len(), 3, "one log");
    assert_eq!(verify_chain(&entries), Ok(()));
}

/// Test support (S080): a stub told to stand in for a public host is read as one, the call judged by
/// the mode and logged as a page read to a public address; the same stub on a gateway not told so, and
/// any other private address, stay refused.
#[tokio::test]
async fn a_stand_in_for_a_public_host_is_read_as_one_and_nothing_else_is() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/page", 200, "text/html", "<p>Tide tables</p>");
    let (gw, sink) = gateway(Mode::WebOn, vec![]);
    let page = || OutboundRequest::get(format!("{}/page", stub.url()), Purpose::PageRead);

    let err = gw.send(page()).await.unwrap_err();
    assert!(matches!(err, EgressError::PrivateAddress { .. }), "{err:?}");
    assert!(stub.requests().is_empty(), "not reached until told");

    gw.stand_in_for_public(stub.host_port());
    let resp = gw.send(page()).await.expect("read");
    assert_eq!(resp.text(), "<p>Tide tables</p>");
    let sent = &stub.requests()[0];
    assert_eq!(
        sent.header("user-agent"),
        Some(format!("{PRODUCT}/{}", env!("CARGO_PKG_VERSION")).as_str()),
        "the client names itself generically"
    );
    // Another port on this machine is no stand-in, and the mode is still judged.
    let other = format!(
        "http://127.0.0.1:{}/page",
        stub.host_port().port.wrapping_add(1)
    );
    let err = gw
        .send(OutboundRequest::get(other, Purpose::PageRead))
        .await
        .unwrap_err();
    assert!(matches!(err, EgressError::PrivateAddress { .. }), "{err:?}");
    gw.set_mode(Mode::Standard);
    let err = gw.send(page()).await.unwrap_err();
    assert!(matches!(err, EgressError::BlockedByMode { .. }), "{err:?}");

    let shape: Vec<(Decision, String)> = sink
        .entries()
        .iter()
        .map(|e| (e.decision, e.reason.clone()))
        .collect();
    assert_eq!(
        shape,
        vec![
            (Decision::Blocked, "egress/private-address".to_string()),
            (Decision::Allowed, "public address".to_string()),
            (Decision::Blocked, "egress/private-address".to_string()),
            (Decision::Blocked, "egress/blocked-by-mode".to_string()),
        ]
    );
    assert_eq!(stub.requests().len(), 1, "only the allowed read went out");
}

/// Test support (S080): a stand-in given by a name is reached by that name, so a test has two hosts on
/// one machine; the name is refused, as this machine is, on a gateway that was not told.
#[tokio::test]
async fn a_stand_in_given_by_name_is_reached_by_that_name_and_only_once_told() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/page", 200, "text/html", "<p>Tide tables</p>");
    let port = stub.host_port().port;
    let page = || OutboundRequest::get(format!("http://localhost:{port}/page"), Purpose::PageRead);

    let (untold, _) = gateway(Mode::WebOn, vec![]);
    // Told of the stub by its address alone, the gateway still refuses its name.
    untold.stand_in_for_public(stub.host_port());
    let err = untold.send(page()).await.unwrap_err();
    assert!(matches!(err, EgressError::PrivateAddress { .. }), "{err:?}");
    assert!(stub.requests().is_empty(), "not reached by a name not told");

    let (gw, sink) = gateway(Mode::WebOn, vec![]);
    gw.stand_in_for_public(HostPort::new("localhost", port));
    let resp = gw.send(page()).await.expect("read");
    assert_eq!(resp.text(), "<p>Tide tables</p>");
    assert_eq!(sink.entries()[0].host, format!("localhost:{port}"));
    assert_eq!(sink.entries()[0].reason, "public address");
}

/// One hop of a call hands a redirect back unfollowed, with where it points; `stream` follows it.
#[tokio::test]
async fn one_hop_hands_a_redirect_back_and_stream_follows_it() {
    let stub = StubServer::start().await.unwrap();
    stub.redirect("/old", "/new");
    stub.respond("/new", 200, "text/plain", "moved here");
    let (gw, sink) = gateway(Mode::WebOn, vec![]);
    gw.stand_in_for_public(stub.host_port());
    let old = || OutboundRequest::get(format!("{}/old", stub.url()), Purpose::PageRead);

    let hop = gw.stream_one(old()).await.expect("one hop");
    assert_eq!(hop.status, 302);
    let location = hop
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("location"))
        .map(|(_, v)| v.as_str());
    assert_eq!(location, Some("/new"));
    assert_eq!(stub.requests().len(), 1, "the redirect was not followed");
    assert_eq!(sink.entries().len(), 1, "one hop, one entry");

    let followed = gw.stream(old()).await.expect("followed");
    assert_eq!(followed.status, 200);
    assert_eq!(&followed.collect().await.expect("body")[..], b"moved here");
    assert_eq!(stub.requests().len(), 3);
}

/// A held path is answered after its hold and counted while it is held: two requests that reach the
/// stub together are seen together.
#[tokio::test]
async fn a_held_path_counts_the_requests_it_holds_at_once() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/slow", 200, "text/plain", "ok");
    stub.hold("/slow", 50);
    let (gw, _) = gateway(Mode::WebOn, vec![]);
    gw.stand_in_for_public(stub.host_port());
    let slow = || {
        gw.send(OutboundRequest::get(
            format!("{}/slow", stub.url()),
            Purpose::PageRead,
        ))
    };
    let (a, b) = futures_util::future::join(slow(), slow()).await;
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(stub.max_in_flight(), 2);
}

/// A stopped stub is gone by the next line: a connection to its address is refused, and a connection it
/// held part way through a request is closed.
#[tokio::test]
async fn a_stopped_stub_refuses_the_next_connection_and_closes_the_ones_it_held() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let stub = StubServer::start().await.unwrap();
    stub.respond("/slow", 200, "text/plain", "late");
    stub.hold("/slow", 60_000);
    let addr = stub.host_port().to_string();
    let mut held = tokio::net::TcpStream::connect(&addr).await.unwrap();
    held.write_all(b"GET /slow HTTP/1.1\r\nhost: stub\r\n\r\n")
        .await
        .unwrap();
    while stub.requests().is_empty() {
        tokio::task::yield_now().await;
    }
    stub.stop().await;
    assert!(
        tokio::net::TcpStream::connect(&addr).await.is_err(),
        "refused"
    );
    let mut rest = Vec::new();
    let read = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        held.read_to_end(&mut rest),
    )
    .await;
    assert!(
        matches!(read, Ok(Ok(0)) | Ok(Err(_))),
        "the held connection is closed unanswered: {read:?}"
    );
}

/// How a host takes a request at `/api/chat` and gives it no reply, set on its stub, and what the
/// gateway then says: `Some(unanswered)` for a transfer that failed, `None` for an answer.
pub(crate) type GivenNoReply = (&'static str, fn(&StubServer), Option<bool>);

/// Closed or reset before any reply is a transfer the host left unanswered; bytes that are not HTTP
/// are a transfer that broke; a server error is an answer.
pub(crate) fn given_no_reply() -> [GivenNoReply; 4] {
    [
        ("closed", |stub| stub.hang_up("/api/chat"), Some(true)),
        ("reset", |stub| stub.reset("/api/chat"), Some(true)),
        (
            "not HTTP",
            |stub| stub.answer_not_http("/api/chat", b"SSH-2.0-OpenSSH_9.6\r\n"),
            Some(false),
        ),
        (
            "a server error",
            |stub| stub.respond("/api/chat", 500, "text/plain", "broken"),
            None,
        ),
    ]
}

/// A chat to `url` at `/api/chat`.
pub(crate) fn chat_to(url: &str) -> OutboundRequest {
    OutboundRequest::post_json(
        format!("{url}/api/chat"),
        Purpose::ModelCall,
        &serde_json::json!({"model": "stub:1b", "messages": []}),
    )
}

/// Checks what the gateway said to a request given no reply `how`, against `unanswered` from
/// [`given_no_reply`]: a failed transfer keeps the network's words.
pub(crate) fn said_as_given(
    how: &str,
    got: Result<StreamingResponse, EgressError>,
    unanswered: Option<bool>,
) {
    match (got, unanswered) {
        (
            Err(EgressError::Transfer {
                detail,
                unanswered: was,
                ..
            }),
            Some(expected),
        ) => {
            assert_eq!(was, expected, "{how}: {detail}");
            assert!(!detail.is_empty(), "{how}: the network's words are kept");
        }
        (Ok(resp), None) => assert_eq!(resp.status, 500, "{how}"),
        (got, _) => panic!("{how}: {:?}", got.map(|r| r.status)),
    }
}

/// A request the host takes and gives no reply is told apart by how ([`given_no_reply`]), and is
/// sent once.
#[tokio::test]
async fn a_request_closed_unanswered_is_told_apart_from_a_bad_answer() {
    for (how, given, unanswered) in given_no_reply() {
        let stub = StubServer::start().await.unwrap();
        given(&stub);
        let (gw, _) = gateway(Mode::Standard, vec![stub.host_port()]);
        said_as_given(how, gw.stream(chat_to(&stub.url())).await, unanswered);
        assert_eq!(stub.requests().len(), 1, "{how}: sent once");
    }
}

/// A request reported unanswered was sent on a connection opened for it. A host that keeps its
/// connection open after a chat and closes it as the next request arrives on it, as one does whose
/// idle limit ends just then, is sent each chat on a connection of its own and answers it; a call
/// that may go on a kept connection, and is closed so, is never reported unanswered.
#[tokio::test]
async fn a_request_reported_unanswered_was_sent_on_a_connection_opened_for_it() {
    let stub = StubServer::start().await.unwrap();
    stub.respond("/api/chat", 200, "application/x-ndjson", "{}\n");
    stub.respond("/v1/models", 200, "application/json", "{}");
    stub.keep_alive_closing_as_reused();
    let (gw, _) = gateway(Mode::Standard, vec![stub.host_port()]);
    for n in 1..=2 {
        let got = gw.stream(chat_to(&stub.url())).await;
        let answer = got.unwrap_or_else(|e| panic!("chat {n}: {e:?}"));
        answer.collect().await.expect("the answer is read whole");
        // The connection is back in the pool, were it pooled, before the next chat.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(
        stub.connections(),
        2,
        "each chat on a connection of its own"
    );

    let models = || OutboundRequest::get(format!("{}/v1/models", stub.url()), Purpose::ModelCall);
    assert_eq!(gw.send(models()).await.expect("first").text(), "{}");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    match gw.send(models()).await {
        Err(EgressError::Transfer {
            unanswered, detail, ..
        }) => assert!(!unanswered, "sent on a kept connection: {detail}"),
        other => panic!("{:?}", other.map(|r| r.status)),
    }
    assert_eq!(stub.connections(), 3, "a lookup goes on a kept connection");
    assert_eq!(stub.requests().len(), 4, "each sent once");
}

/// A decision, short and answered whole, goes on a kept connection, spared a name lookup and a
/// connect. A host that closes that connection as the next decision arrives on it, as one does
/// whose idle limit ends just then, is sent that decision once more on a connection opened for it,
/// and answers it.
#[tokio::test]
async fn a_decision_goes_on_a_kept_connection_and_is_sent_again_when_it_closes_unanswered() {
    let stub = StubServer::start().await.unwrap();
    stub.respond(
        "/v1/systemone",
        200,
        "application/json",
        "{\"said\":\"yes\"}",
    );
    stub.keep_alive_closing_as_reused();
    let (gw, _) = gateway(Mode::Standard, vec![stub.host_port()]);
    let decide = || {
        OutboundRequest::post_json(
            format!("{}/v1/systemone", stub.url()),
            Purpose::ModelCall,
            &serde_json::json!({"state": "a page", "questions": {}}),
        )
    };
    assert_eq!(
        gw.send(decide()).await.expect("first").text(),
        "{\"said\":\"yes\"}"
    );
    // The connection is back in the pool before the next decision.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let second = gw.send(decide()).await.expect("the second is answered");
    assert_eq!(second.text(), "{\"said\":\"yes\"}");
    assert_eq!(
        stub.requests().len(),
        3,
        "the second sent on the first's connection, closed unanswered, and sent once more"
    );
    assert_eq!(
        stub.connections(),
        2,
        "the first's connection kept, one opened for the second's resending"
    );
}

/// Requests that arrive together are each answered for what they asked: a stub that looked at the
/// last request to arrive would hand one question's answer to another.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn requests_sent_together_are_each_answered_for_their_own_question() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let stub = crate::testing::StubServer::start().await.expect("stub");
    stub.answer_questions("/v1/systemone", &serde_json::json!({}));
    for kind in ["take", "look_up"] {
        stub.answer_offering(kind, &serde_json::json!({ "choice": kind }));
    }
    let at = stub.url().trim_start_matches("http://").to_string();
    let mut sent = Vec::new();
    for i in 0..400 {
        let (at, kind) = (at.clone(), ["take", "look_up"][i % 2]);
        sent.push(tokio::spawn(async move {
            let body =
                serde_json::json!({"questions": {"q": {"criteria": {kind: "x"}}}}).to_string();
            let mut socket = tokio::net::TcpStream::connect(&at).await.expect("connected");
            let head = format!(
                "POST /v1/systemone HTTP/1.1\r\nhost: {at}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n",
                body.len()
            );
            let asked = head + &body;
            socket.write_all(asked.as_bytes()).await.expect("sent");
            let mut heard = Vec::new();
            let mut chunk = [0u8; 4096];
            while !String::from_utf8_lossy(&heard).contains("}}}") {
                let n = socket.read(&mut chunk).await.expect("read");
                if n == 0 {
                    break;
                }
                heard.extend_from_slice(&chunk[..n]);
            }
            let heard = String::from_utf8_lossy(&heard).into_owned();
            assert!(
                heard.contains(&format!(r#"{{"choice":"{kind}"}}"#)),
                "asked for {kind}: {heard}"
            );
        }));
    }
    for one in sent {
        one.await.expect("answered for its own question");
    }
}
