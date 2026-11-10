//! The app's own tailnet connection (S130) against the stand-in library: joining, its state, the log,
//! the keys, the app's own time limits, and model calls through it.

use crate::tailnet::{Limits, SIGNED_IN, STARTED, STOPPED, THROUGH, TailnetError, TailnetState};
use crate::testing::{ChatScript, MemoryKeys, StandInTailnet, StubServer};
use crate::*;
use cc_catalogue::Catalogued;
use std::sync::Arc;
use std::time::Duration;

/// A model host by a name this computer's own lookup never finds: `.invalid` has no address.
const PEER: &str = "spark-1.invalid";
const PEER_PORT: u16 = 31434;
/// An auth key, invented.
const AUTH_KEY: &str = "tskey-auth-invented-0001";

/// Limits no test here is meant to reach: only a wait the test makes hang runs into one it shortens.
fn roomy() -> Limits {
    Limits {
        retry_after: Duration::ZERO,
        ..Limits::default()
    }
}

struct Fixture {
    gw: Gateway,
    sink: MemorySink,
    lib: StandInTailnet,
    keys: MemoryKeys,
    tailnet: Tailnet,
}

fn fixture_over(lib: &StandInTailnet, keys: &MemoryKeys, mode: Mode, limits: Limits) -> Fixture {
    let (log, sink) = OutboundLog::memory();
    let gw = Gateway::new(
        EgressConfig {
            mode,
            model_hosts: vec![HostPort::new(PEER, PEER_PORT)],
        },
        log,
    )
    .unwrap();
    let tailnet =
        gw.attach_tailnet_with(Some(Arc::new(lib.clone())), Arc::new(keys.clone()), limits);
    Fixture {
        gw,
        sink,
        lib: lib.clone(),
        keys: keys.clone(),
        tailnet,
    }
}

fn fixture(limits: Limits) -> Fixture {
    fixture_over(
        &StandInTailnet::new(),
        &MemoryKeys::new(),
        Mode::Standard,
        limits,
    )
}

/// A fixture already joined by an auth key, with a stub server as the tailnet's peer.
async fn joined(limits: Limits) -> (Fixture, StubServer) {
    let f = fixture(limits);
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    f.lib.peer(PEER, PEER_PORT, &stub.host_port());
    let view = f.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    assert!(matches!(view.state, TailnetState::On { .. }), "{view:?}");
    (f, stub)
}

fn version_call() -> OutboundRequest {
    OutboundRequest::get(
        format!("http://{PEER}:{PEER_PORT}/api/version"),
        Purpose::ModelCall,
    )
}

/// The log's entries about the connection itself, as (decision, reason).
fn connection_entries(sink: &MemorySink) -> Vec<(Decision, String)> {
    sink.entries()
        .into_iter()
        .filter(|e| e.purpose == Purpose::Tailnet)
        .map(|e| (e.decision, e.reason))
        .collect()
}

#[tokio::test]
async fn join_shows_a_link_and_its_code_and_signing_in_on_another_device_joins() {
    let f = fixture(roomy());
    assert_eq!(f.tailnet.status().state, TailnetState::Off);
    assert!(f.tailnet.status().words.starts_with("Not joined."));

    let view = f.tailnet.join(None).await.unwrap();
    let TailnetState::SigningIn { link, code } = &view.state else {
        panic!("{view:?}");
    };
    assert_eq!(link.as_deref(), Some(StandInTailnet::LINK));
    let code = code.as_ref().expect("the link drawn as a code");
    assert!(code.len() == 21 && code.iter().all(|row| row.len() == 21));
    // Nothing is typed into the app: the link is opened where the person is already signed in.
    assert_eq!(
        view.words,
        "Signing in: open the link, or scan the code, on a device already signed in to Tailscale. \
         The app never asks for your password."
    );
    // Not a node of the tailnet yet: no keys are kept, and looking again changes nothing.
    assert!(!view.joined && f.keys.kept().is_none());
    assert_eq!(f.tailnet.refresh().await, view);
    assert_eq!(f.tailnet.status(), view);

    f.lib.approve();
    let view = f.tailnet.refresh().await;
    assert_eq!(
        view.state,
        TailnetState::On {
            name: StandInTailnet::NODE_NAME.into(),
            address: StandInTailnet::NODE_ADDRESS.parse().unwrap(),
        }
    );
    assert_eq!(view.words, "On, as causal-companion at 100.64.0.1.");
    assert!(view.joined);
    let starts = f.lib.starts();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].1, None, "no auth key: the link signed it in");
    assert_eq!(f.keys.kept(), Some(starts[0].0.clone()));

    // The start and the sign-in are in the log, as the connection's own entries.
    assert_eq!(
        connection_entries(&f.sink),
        vec![
            (Decision::Allowed, STARTED.to_string()),
            (Decision::Allowed, SIGNED_IN.to_string()),
        ]
    );
    let entries = f.sink.entries();
    assert!(entries.iter().all(|e| e.host == StandInTailnet::CONTROL));
    assert_eq!(verify_chain(&entries), Ok(()));
}

#[tokio::test]
async fn an_auth_key_joins_at_once_is_used_once_and_is_kept_nowhere() {
    let (f, _stub) = joined(roomy()).await;
    let starts = f.lib.starts();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].1.as_deref(), Some(AUTH_KEY));
    // Kept: the node's keys, and nothing of the auth key, in the store or in the log.
    let kept = f.keys.kept().unwrap();
    assert_eq!(kept, starts[0].0);
    assert!(!String::from_utf8_lossy(&kept).contains(AUTH_KEY));
    let log = serde_json::to_string(&f.sink.entries()).unwrap();
    assert!(!log.contains(AUTH_KEY) && !log.contains("tskey"));

    // Made again, the node starts on its kept keys with no auth key: the key was used once.
    f.lib.lose_control();
    assert!(matches!(
        f.tailnet.refresh().await.state,
        TailnetState::On { .. }
    ));
    let starts = f.lib.starts();
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[1], (kept, None));
}

#[tokio::test]
async fn a_sign_in_by_link_is_given_up_for_an_auth_key_pasted_after() {
    let f = fixture(roomy());
    let waiting = f.tailnet.join(None).await.unwrap();
    assert!(matches!(waiting.state, TailnetState::SigningIn { .. }));
    let view = f.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    assert!(matches!(view.state, TailnetState::On { .. }), "{view:?}");
    assert_eq!(f.lib.stops(), 1, "the node that waited for the link");
    assert_eq!(f.keys.kept(), Some(f.lib.starts()[1].0.clone()));
}

#[tokio::test]
async fn the_connection_never_starts_in_offline() {
    let f = fixture_over(
        &StandInTailnet::new(),
        &MemoryKeys::new(),
        Mode::Offline,
        roomy(),
    );
    let refused = f.tailnet.join(None).await.unwrap_err();
    assert_eq!(refused, TailnetError::Offline);
    assert_eq!(
        refused.to_string(),
        "Blocked: the app's own Tailscale connection never starts while the app is set to Offline. \
         Switch to Standard or Web search on, then join again."
    );
    assert!(f.lib.starts().is_empty(), "nothing was started");
    assert_eq!(
        connection_entries(&f.sink),
        vec![(Decision::Blocked, "egress/tailnet-offline".to_string())]
    );

    // Joined before, and Offline now: looking at it starts nothing either.
    let (lib, keys) = (StandInTailnet::new(), MemoryKeys::new());
    {
        let before = fixture_over(&lib, &keys, Mode::Standard, roomy());
        before.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    }
    let f = fixture_over(&lib, &keys, Mode::Offline, roomy());
    let view = f.tailnet.refresh().await;
    assert_eq!(view.state, TailnetState::Off);
    assert!(view.joined);
    assert_eq!(
        view.words,
        "Joined, and off while the app is set to Offline."
    );
    assert_eq!(lib.starts().len(), 1, "only the join's own start");
    assert!(connection_entries(&f.sink).is_empty());
}

#[tokio::test]
async fn setting_the_app_offline_stops_a_running_connection_and_leaving_offline_starts_it_again() {
    let (f, _stub) = joined(roomy()).await;
    f.gw.set_mode(Mode::Offline);
    // Stopped without anything asking after it.
    for _ in 0..500 {
        if f.lib.stops() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(f.lib.stops(), 1);
    assert_eq!(f.tailnet.refresh().await.state, TailnetState::Off);
    assert_eq!(
        connection_entries(&f.sink).last(),
        Some(&(Decision::Allowed, STOPPED.to_string()))
    );
    assert_eq!(f.lib.starts().len(), 1);

    f.gw.set_mode(Mode::Standard);
    assert!(matches!(
        f.tailnet.refresh().await.state,
        TailnetState::On { .. }
    ));
    let starts = f.lib.starts();
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[1], (f.keys.kept().unwrap(), None));
}

#[tokio::test]
async fn a_model_call_goes_through_the_connection_and_the_log_says_so() {
    let f = fixture(roomy());
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    f.lib.peer(PEER, PEER_PORT, &stub.host_port());

    // Not joined: the name is not found, as before the app had a connection of its own.
    let err = f.gw.send(version_call()).await.unwrap_err();
    assert!(matches!(err, EgressError::NotFound { .. }), "{err:?}");
    assert_eq!(f.sink.entries()[0].reason, "configured model host");
    assert!(f.lib.starts().is_empty() && stub.requests().is_empty());

    f.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    let req = OutboundRequest {
        method: Method::Post,
        url: format!("http://{PEER}:{PEER_PORT}/api/version?q=secret-query"),
        headers: vec![("authorization".into(), "Bearer invented-host-key".into())],
        body: b"the confidential paragraph".to_vec(),
        purpose: Purpose::ModelCall,
        project: Some("p-1".into()),
    };
    let resp = f.gw.send(req).await.unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.text(), r#"{"version":"0.40.13"}"#);
    // The host got the call as any host does: its path and query, its body, its headers.
    let got = stub.requests();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].method, "POST");
    assert_eq!(got[0].target, "/api/version?q=secret-query");
    assert_eq!(got[0].body, b"the confidential paragraph");
    let header = |name: &str| {
        got[0]
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(header("host"), Some("spark-1.invalid:31434"));
    assert_eq!(header("authorization"), Some("Bearer invented-host-key"));
    assert_eq!(f.lib.connects(), 1);

    // One entry for the call: a model call, made through the app's own Tailscale connection.
    let entries = f.sink.entries();
    let e = entries.last().unwrap();
    assert_eq!(e.purpose, Purpose::ModelCall);
    assert_eq!(e.decision, Decision::Allowed);
    assert_eq!(e.reason, THROUGH);
    assert_eq!(
        e.reason,
        "configured model host, through the app's own Tailscale connection"
    );
    assert_eq!(e.host, "spark-1.invalid:31434");
    assert_eq!(e.bytes_out, 26);
    assert_eq!(e.project.as_deref(), Some("p-1"));
    assert_eq!(
        entries
            .iter()
            .filter(|e| e.purpose == Purpose::ModelCall && e.decision == Decision::Allowed)
            .count(),
        2,
        "the call before joining, and this one once"
    );
    let line = serde_json::to_string(e).unwrap();
    for leaked in [
        "confidential",
        "secret-query",
        "/api/version",
        "invented-host-key",
    ] {
        assert!(!line.contains(leaked), "{leaked} in {line}");
    }
    assert_eq!(verify_chain(&entries), Ok(()));

    // A streamed chat comes through the same way.
    stub.script_chat(ChatScript::answer("Hello from the tailnet"));
    let chat = OutboundRequest::post_json(
        format!("http://{PEER}:{PEER_PORT}/api/chat"),
        Purpose::ModelCall,
        &serde_json::json!({"model": "stub:1b", "messages": []}),
    );
    let stream = f.gw.stream(chat).await.unwrap();
    assert_eq!(stream.status, 200);
    let body = String::from_utf8(stream.collect().await.unwrap().to_vec()).unwrap();
    let said: String = body
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v["message"]["content"].as_str().map(str::to_string))
        .collect();
    assert_eq!(said, "Hello from the tailnet");
    assert_eq!(f.sink.entries().last().unwrap().reason, THROUGH);
}

#[tokio::test]
async fn a_host_this_computer_finds_itself_is_never_sent_through_the_connection() {
    let (f, _peer) = joined(roomy()).await;
    // `localhost` is found by this computer's own lookup, as a tailnet name is while the Tailscale
    // app runs here: that way is used, though the tailnet has a peer of the same name.
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let here = HostPort::new("localhost", stub.host_port().port);
    f.gw.allow_model_host(here.clone());
    f.lib.peer("localhost", here.port, &stub.host_port());
    let resp =
        f.gw.send(OutboundRequest::get(
            format!("http://{here}/api/version"),
            Purpose::ModelCall,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(
        f.sink.entries().last().unwrap().reason,
        "configured model host"
    );
    assert_eq!(f.lib.connects(), 0);
}

#[tokio::test]
async fn a_peer_the_tailnet_does_not_have_stays_a_name_not_found() {
    let (f, _stub) = joined(roomy()).await;
    let other = HostPort::new("spark-9.invalid", 31434);
    f.gw.allow_model_host(other.clone());
    let err =
        f.gw.send(OutboundRequest::get(
            format!("http://{other}/api/version"),
            Purpose::ModelCall,
        ))
        .await
        .unwrap_err();
    assert_eq!(
        err,
        EgressError::NotFound {
            host: other.to_string()
        }
    );
    assert_eq!(
        f.sink.entries().last().unwrap().reason,
        "configured model host"
    );
}

#[tokio::test]
async fn a_node_that_lost_its_control_connection_or_stopped_is_made_again_from_its_kept_keys() {
    let (f, stub) = joined(roomy()).await;
    let kept = f.keys.kept().unwrap();
    assert_eq!(f.gw.send(version_call()).await.unwrap().status, 200);
    assert_eq!(f.lib.starts().len(), 1, "a node that answers is left alone");

    // It runs on with no control connection: an ask for its own node fails, found before the call.
    f.lib.lose_control();
    assert_eq!(f.gw.send(version_call()).await.unwrap().status, 200);
    assert_eq!(f.lib.starts().len(), 2);
    assert_eq!(f.lib.starts()[1], (kept.clone(), None));
    assert_eq!(f.lib.stops(), 1, "the node that ran on was stopped first");

    // It has stopped altogether.
    f.lib.stop_newest();
    assert_eq!(f.gw.send(version_call()).await.unwrap().status, 200);
    assert_eq!(f.lib.starts().len(), 3);
    assert_eq!(f.lib.starts()[2], (kept, None));
    assert_eq!(stub.requests().len(), 3);

    // Each remake is a stop and a start in the log; the person signed in once.
    let reasons: Vec<String> = connection_entries(&f.sink)
        .into_iter()
        .map(|e| e.1)
        .collect();
    assert_eq!(
        reasons,
        [STARTED, SIGNED_IN, STOPPED, STARTED, STOPPED, STARTED]
    );
}

#[tokio::test]
async fn a_start_that_never_answers_ends_at_the_apps_own_limit() {
    let f = fixture(Limits {
        start: Duration::from_millis(200),
        ..roomy()
    });
    f.lib.hang_starts(true);
    let err = f.tailnet.join(None).await.unwrap_err();
    assert_eq!(
        err,
        TailnetError::Unreachable {
            detail: "starting the connection took longer than 0.2 s".into()
        }
    );
    assert_eq!(
        err.to_string(),
        "The tailnet could not be reached (starting the connection took longer than 0.2 s). \
         Check this computer's network connection and try again."
    );
    let view = f.tailnet.status();
    assert!(
        matches!(&view.state, TailnetState::Unreachable { why } if why.contains("0.2 s")),
        "{view:?}"
    );
    assert_eq!(
        view.words,
        "The tailnet could not be reached (starting the connection took longer than 0.2 s), so the \
         app has not joined. Check this computer's network connection and join again."
    );
    assert!(!view.joined && f.keys.kept().is_none());

    // The network back, joining again works.
    f.lib.hang_starts(false);
    f.lib.fail_starts(None);
    let view = f.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    assert!(matches!(view.state, TailnetState::On { .. }));
}

#[tokio::test]
async fn a_joined_connection_that_cannot_start_is_unreachable_and_tries_again_when_next_needed() {
    let (lib, keys) = (StandInTailnet::new(), MemoryKeys::new());
    {
        let before = fixture_over(&lib, &keys, Mode::Standard, roomy());
        before.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    }
    let f = fixture_over(&lib, &keys, Mode::Standard, roomy());
    lib.fail_starts(Some("no route to the control server"));
    let view = f.tailnet.refresh().await;
    assert_eq!(
        view.state,
        TailnetState::Unreachable {
            why: "no route to the control server".into()
        }
    );
    assert_eq!(
        view.words,
        "The tailnet cannot be reached just now (no route to the control server). The app tries \
         again when it is next needed."
    );
    assert!(view.joined, "its keys are kept");
    // A call meanwhile is the name not found it would be with no connection.
    let err = f.gw.send(version_call()).await.unwrap_err();
    assert!(matches!(err, EgressError::NotFound { .. }), "{err:?}");

    lib.fail_starts(None);
    assert!(matches!(
        f.tailnet.refresh().await.state,
        TailnetState::On { .. }
    ));
}

#[tokio::test]
async fn a_failed_start_is_not_tried_again_at_once_by_every_call() {
    let (lib, keys) = (StandInTailnet::new(), MemoryKeys::new());
    {
        let before = fixture_over(&lib, &keys, Mode::Standard, roomy());
        before.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    }
    let f = fixture_over(
        &lib,
        &keys,
        Mode::Standard,
        Limits {
            retry_after: Duration::from_secs(3600),
            ..Limits::default()
        },
    );
    lib.fail_starts(Some("no route to the control server"));
    for _ in 0..3 {
        let _ = f.gw.send(version_call()).await.unwrap_err();
    }
    assert_eq!(lib.starts().len(), 2, "the join, then one failed start");
}

#[tokio::test]
async fn a_stream_that_never_opens_ends_at_the_apps_own_limit() {
    let (f, stub) = joined(Limits {
        connect: Duration::from_millis(200),
        ..roomy()
    })
    .await;
    f.lib.hang_connects(true);
    let err = f.gw.send(version_call()).await.unwrap_err();
    assert_eq!(
        err,
        EgressError::TimedOut {
            host: format!("{PEER}:{PEER_PORT}")
        }
    );
    assert!(stub.requests().is_empty());
}

#[tokio::test]
async fn a_host_that_falls_silent_through_the_connection_ends_at_the_apps_own_limit() {
    let (f, stub) = joined(Limits {
        read: Duration::from_millis(300),
        ..roomy()
    })
    .await;
    stub.script_chat(ChatScript::answer("one two three four").hanging_after(2));
    let chat = OutboundRequest::post_json(
        format!("http://{PEER}:{PEER_PORT}/api/chat"),
        Purpose::ModelCall,
        &serde_json::json!({"model": "stub:1b", "messages": []}),
    );
    let stream = f.gw.stream(chat).await.unwrap();
    let err = stream.collect().await.unwrap_err();
    assert_eq!(
        err,
        EgressError::TimedOut {
            host: format!("{PEER}:{PEER_PORT}")
        }
    );
}

#[tokio::test]
async fn a_node_whose_asks_never_answer_is_made_again_at_the_apps_own_limit() {
    let (f, _stub) = joined(Limits {
        ask: Duration::from_millis(200),
        ..roomy()
    })
    .await;
    f.lib.silence_newest();
    assert_eq!(f.gw.send(version_call()).await.unwrap().status, 200);
    assert_eq!(f.lib.starts().len(), 2);
}

#[tokio::test]
async fn leave_stops_the_connection_and_deletes_its_keys() {
    let (f, stub) = joined(roomy()).await;
    assert!(f.keys.kept().is_some());
    let view = f.tailnet.leave().await.unwrap();
    assert_eq!(view.state, TailnetState::Off);
    assert!(!view.joined);
    assert!(view.words.starts_with("Not joined."));
    assert!(f.keys.kept().is_none(), "the keys are deleted");
    assert_eq!(f.lib.stops(), 1);
    assert_eq!(
        connection_entries(&f.sink).last(),
        Some(&(Decision::Allowed, STOPPED.to_string()))
    );

    // Nothing goes through it after, and nothing starts it again.
    let err = f.gw.send(version_call()).await.unwrap_err();
    assert!(matches!(err, EgressError::NotFound { .. }), "{err:?}");
    assert_eq!(f.tailnet.refresh().await.state, TailnetState::Off);
    assert_eq!(f.lib.starts().len(), 1);
    assert!(stub.requests().is_empty());

    // Joining again is a new node, signed in afresh.
    let again = f.tailnet.join(None).await.unwrap();
    assert!(matches!(again.state, TailnetState::SigningIn { .. }));
    assert_ne!(f.lib.starts()[1].0, f.lib.starts()[0].0);
}

#[tokio::test]
async fn a_restart_goes_on_from_the_kept_keys_with_no_sign_in() {
    let (lib, keys) = (StandInTailnet::new(), MemoryKeys::new());
    {
        let before = fixture_over(&lib, &keys, Mode::Standard, roomy());
        before.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
        // The app closing with the connection on is its stop.
        let sink = before.sink.clone();
        drop(before);
        assert_eq!(
            connection_entries(&sink).last(),
            Some(&(Decision::Allowed, STOPPED.to_string()))
        );
    }
    let f = fixture_over(&lib, &keys, Mode::Standard, roomy());
    let view = f.tailnet.status();
    assert_eq!(view.state, TailnetState::Off);
    assert!(view.joined);
    assert_eq!(
        view.words,
        "Joined; the connection starts when it is first needed."
    );
    assert!(matches!(
        f.tailnet.refresh().await.state,
        TailnetState::On { .. }
    ));
    assert_eq!(lib.starts()[1], (keys.kept().unwrap(), None));
    assert_eq!(
        connection_entries(&f.sink),
        vec![(Decision::Allowed, STARTED.to_string())],
        "started, and nobody signed in again"
    );
}

#[tokio::test]
async fn nothing_starts_when_the_start_cannot_be_logged() {
    let f = fixture(roomy());
    f.sink.fail_writes(true);
    let err = f.tailnet.join(None).await.unwrap_err();
    assert!(
        matches!(err, TailnetError::Log(EgressError::LogUnavailable { .. })),
        "{err:?}"
    );
    assert_eq!(err.entry().problem, "egress/log-unavailable");
    assert!(f.lib.starts().is_empty());
}

#[tokio::test]
async fn a_node_whose_keys_cannot_be_kept_is_stopped() {
    let f = fixture(roomy());
    f.keys.fail_saves(true);
    let err = f.tailnet.join(Some(AUTH_KEY.into())).await.unwrap_err();
    assert_eq!(
        err,
        TailnetError::Keys {
            detail: "saves are failing".into()
        }
    );
    assert_eq!(f.lib.stops(), 1);
    assert!(!f.tailnet.joined());
    assert_eq!(f.tailnet.status().state, TailnetState::Off);
}

#[tokio::test]
async fn a_build_without_the_library_has_no_connection_to_start() {
    let (log, sink) = OutboundLog::memory();
    let gw = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![HostPort::new(PEER, PEER_PORT)],
        },
        log,
    )
    .unwrap();
    // Keys kept by a build that had the library change nothing in one that has not.
    let keys = MemoryKeys::new();
    tailnet::KeyStore::save(&keys, b"kept by another build").unwrap();
    let tailnet = gw.attach_tailnet(None, Arc::new(keys));
    assert!(!tailnet.available() && !tailnet.joined());
    let view = tailnet.refresh().await;
    assert_eq!(view.state, TailnetState::Unavailable);
    assert_eq!(
        view.words,
        "This build of the app cannot join a tailnet itself. Hosts on a tailnet are reached \
         through the Tailscale app on this computer."
    );
    assert_eq!(
        tailnet.join(None).await.unwrap_err(),
        TailnetError::NotBuilt
    );
    let err = gw.send(version_call()).await.unwrap_err();
    assert!(matches!(err, EgressError::NotFound { .. }), "{err:?}");
    assert!(connection_entries(&sink).is_empty());
    // The library is in a build only with the `tailnet` feature.
    assert_eq!(tailnet::library().is_some(), cfg!(feature = "tailnet"));
}

#[tokio::test]
async fn the_connections_own_purpose_is_never_a_call_through_the_gateway() {
    let f = fixture(roomy());
    let err =
        f.gw.send(OutboundRequest::get(
            "https://control.tailnet.example/",
            Purpose::Tailnet,
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, EgressError::InvalidAddress { .. }), "{err:?}");
    assert_eq!(f.sink.entries()[0].decision, Decision::Blocked);
}
