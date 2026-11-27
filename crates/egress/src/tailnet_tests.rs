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

/// DER: a tag, the length of what it holds, and that.
fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let held = parts.concat();
    let mut out = vec![tag];
    match held.len() {
        n if n < 0x80 => out.push(n as u8),
        n if n <= 0xff => out.extend([0x81, n as u8]),
        n => out.extend([0x82, (n >> 8) as u8, n as u8]),
    }
    out.extend(held);
    out
}

/// A key and a certificate for `name`, signed by itself, made here so that none is kept in the
/// repository: an X.509 certificate with the name as its one alternative name.
fn certificate_for(
    name: &str,
) -> (
    rustls::pki_types::CertificateDer<'static>,
    rustls::pki_types::PrivateKeyDer<'static>,
) {
    use ring::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
    const ECDSA_WITH_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02];
    const EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
    const P256: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
    const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
    const ALTERNATIVE_NAME: &[u8] = &[0x55, 0x1d, 0x11];
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
    let pair =
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng).unwrap();
    let algorithm = der(0x30, &[&der(0x06, &[ECDSA_WITH_SHA256])]);
    let who = der(
        0x30,
        &[&der(
            0x31,
            &[&der(
                0x30,
                &[&der(0x06, &[COMMON_NAME]), &der(0x0c, &[name.as_bytes()])],
            )],
        )],
    );
    let valid = der(
        0x30,
        &[
            &der(0x17, &[b"250101000000Z"]),
            &der(0x18, &[b"20991231235959Z"]),
        ],
    );
    let key = der(
        0x30,
        &[
            &der(0x30, &[&der(0x06, &[EC_PUBLIC_KEY]), &der(0x06, &[P256])]),
            &der(0x03, &[&[0], pair.public_key().as_ref()]),
        ],
    );
    let names = der(0x30, &[&der(0x82, &[name.as_bytes()])]);
    let extensions = der(
        0xa3,
        &[&der(
            0x30,
            &[&der(
                0x30,
                &[&der(0x06, &[ALTERNATIVE_NAME]), &der(0x04, &[&names])],
            )],
        )],
    );
    let body = der(
        0x30,
        &[
            // Version 3, serial number 1.
            &der(0xa0, &[&der(0x02, &[&[2]])]),
            &der(0x02, &[&[1]]),
            &algorithm,
            &who,
            &valid,
            &who,
            &key,
            &extensions,
        ],
    );
    let signature = pair.sign(&rng, &body).unwrap();
    let certificate = der(
        0x30,
        &[&body, &algorithm, &der(0x03, &[&[0], signature.as_ref()])],
    );
    (
        certificate.into(),
        rustls::pki_types::PrivateKeyDer::Pkcs8(pkcs8.as_ref().to_vec().into()),
    )
}

/// A TLS host in front of a stub server, holding a certificate for `name`: what reaches the stub
/// came inside TLS, and anything else is dropped. Gives where it listens and its certificate.
async fn tls_in_front_of(
    stub: &StubServer,
    name: &str,
) -> (HostPort, rustls::pki_types::CertificateDer<'static>) {
    let (certificate, key) = certificate_for(name);
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], key)
        .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let behind = format!("127.0.0.1:{}", stub.host_port().port);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (acceptor, behind) = (acceptor.clone(), behind.clone());
            tokio::spawn(async move {
                let Ok(mut secured) = acceptor.accept(socket).await else {
                    return;
                };
                let Ok(mut plain) = tokio::net::TcpStream::connect(behind).await else {
                    return;
                };
                let _ = tokio::io::copy_bidirectional(&mut secured, &mut plain).await;
            });
        }
    });
    (HostPort::new("127.0.0.1", at.port()), certificate)
}

fn trusting(certificate: rustls::pki_types::CertificateDer<'static>) -> rustls::RootCertStore {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(certificate).unwrap();
    roots
}

/// A host that speaks no TLS: it takes what arrives on its first connection, answers as a plain
/// HTTP server would, and gives what arrived.
async fn plain_host() -> (HostPort, tokio::sync::oneshot::Receiver<Vec<u8>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let (tell, told) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let Ok((mut socket, _)) = listener.accept().await else {
            return;
        };
        let mut arrived = Vec::new();
        let mut buf = [0u8; 4096];
        if let Ok(n) = socket.read(&mut buf).await {
            arrived.extend_from_slice(&buf[..n]);
        }
        let _ = socket
            .write_all(
                b"HTTP/1.1 400 Bad Request\r\nconnection: close\r\ncontent-length: 0\r\n\r\n",
            )
            .await;
        // Whatever else is sent before the caller gives up.
        while let Ok(Ok(n)) =
            tokio::time::timeout(Duration::from_millis(300), socket.read(&mut buf)).await
        {
            if n == 0 {
                break;
            }
            arrived.extend_from_slice(&buf[..n]);
        }
        let _ = tell.send(arrived);
    });
    (HostPort::new("127.0.0.1", at.port()), told)
}

/// A call to the peer at its `https` address, carrying a host's key, a query and a body.
fn https_call() -> OutboundRequest {
    OutboundRequest {
        method: Method::Post,
        url: format!("https://{PEER}/api/version?q=secret-query"),
        headers: vec![("authorization".into(), "Bearer invented-host-key".into())],
        body: b"the confidential paragraph".to_vec(),
        purpose: Purpose::ModelCall,
        project: Some("p-1".into()),
        private: false,
    }
}

#[tokio::test]
async fn an_https_host_is_reached_over_tls_through_the_connection() {
    let (f, stub) = joined(roomy()).await;
    let (front, certificate) = tls_in_front_of(&stub, PEER).await;
    f.lib.peer(PEER, 443, &front);
    f.gw.allow_model_host(HostPort::new(PEER, 443));
    f.gw.trust_only_through_tailnet(trusting(certificate));

    let resp = f.gw.send(https_call()).await.unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(resp.text(), r#"{"version":"0.40.13"}"#);
    // The host got the call whole, and only inside TLS: its front takes nothing else.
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
    assert_eq!(header("host"), Some("spark-1.invalid:443"));
    assert_eq!(header("authorization"), Some("Bearer invented-host-key"));
    let entries = f.sink.entries();
    let e = entries.last().unwrap();
    assert_eq!(
        (e.decision, e.reason.as_str()),
        (Decision::Allowed, THROUGH)
    );
    assert_eq!(e.host, "spark-1.invalid:443");

    // A streamed chat comes through the same way.
    stub.script_chat(ChatScript::answer("Hello through TLS"));
    let chat = OutboundRequest::post_json(
        format!("https://{PEER}/api/chat"),
        Purpose::ModelCall,
        &serde_json::json!({"model": "stub:1b", "messages": []}),
    );
    let body = f.gw.stream(chat).await.unwrap().collect().await.unwrap();
    assert!(String::from_utf8_lossy(&body).contains("Hello"));
    assert_eq!(stub.requests().len(), 2);
}

#[tokio::test]
async fn an_https_host_whose_certificate_does_not_check_is_sent_nothing_of_the_call() {
    let (f, stub) = joined(roomy()).await;
    f.gw.allow_model_host(HostPort::new(PEER, 443));
    let unreachable = |err: EgressError| match err {
        EgressError::Unreachable { host, detail } => {
            assert_eq!(host, "spark-1.invalid:443");
            assert!(detail.starts_with("TLS could not be agreed: "), "{detail}");
            detail
        }
        other => panic!("{other:?}"),
    };

    // A certificate nobody this gateway trusts signed.
    let (front, _its_own) = tls_in_front_of(&stub, PEER).await;
    f.lib.peer(PEER, 443, &front);
    let (another, _) = certificate_for(PEER);
    f.gw.trust_only_through_tailnet(trusting(another));
    unreachable(f.gw.send(https_call()).await.unwrap_err());
    assert!(stub.requests().is_empty());

    // A certificate for another computer's name, though one the gateway trusts.
    let other = StandInTailnet::new();
    let g = fixture_over(&other, &MemoryKeys::new(), Mode::Standard, roomy());
    g.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    g.gw.allow_model_host(HostPort::new(PEER, 443));
    let (front, for_another_name) = tls_in_front_of(&stub, "spark-2.invalid").await;
    other.peer(PEER, 443, &front);
    g.gw.trust_only_through_tailnet(trusting(for_another_name));
    let detail = unreachable(g.gw.send(https_call()).await.unwrap_err());
    assert!(detail.contains("certificate"), "{detail}");
    assert!(stub.requests().is_empty());
    // The call was allowed and logged as going through the connection; it then failed.
    assert_eq!(g.sink.entries().last().unwrap().reason, THROUGH);
}

#[tokio::test]
async fn an_https_host_that_speaks_no_tls_is_never_sent_the_call_in_the_clear() {
    // The gateway's own TLS settings here: this computer's verifier, as the app runs.
    let (f, _stub) = joined(roomy()).await;
    let (plain, arrived) = plain_host().await;
    f.lib.peer(PEER, 443, &plain);
    f.gw.allow_model_host(HostPort::new(PEER, 443));

    let err = f.gw.send(https_call()).await.unwrap_err();
    assert!(
        matches!(&err, EgressError::Unreachable { detail, .. } if detail.starts_with("TLS could not be agreed: ")),
        "{err:?}"
    );
    // What the host was sent: the opening of a TLS handshake, and nothing of the call.
    let arrived = arrived.await.unwrap();
    assert_eq!(arrived.first(), Some(&0x16), "a TLS handshake record");
    let sent = String::from_utf8_lossy(&arrived).to_ascii_lowercase();
    for leaked in [
        "authorization",
        "invented-host-key",
        "confidential",
        "secret-query",
        "/api/version",
        "post ",
    ] {
        assert!(!sent.contains(leaked), "{leaked} was sent in the clear");
    }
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
        private: false,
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

/// A host's key goes to the host the call was sent to and no other, through the connection as on the
/// other way out: a redirect to another model host of the tailnet is followed without it.
#[tokio::test]
async fn a_redirect_through_the_connection_to_another_host_is_followed_without_the_first_hosts_key()
{
    const OTHER: &str = "spark-2.invalid";
    let (f, first) = joined(roomy()).await;
    let second = StubServer::start().await.unwrap();
    f.lib.peer(OTHER, PEER_PORT, &second.host_port());
    f.gw.allow_model_host(HostPort::new(OTHER, PEER_PORT));
    first.redirect(
        "/v1/models",
        &format!("http://{OTHER}:{PEER_PORT}/v1/models"),
    );
    second.respond("/v1/models", 200, "application/json", "{}");

    let mut req = OutboundRequest::get(
        format!("http://{PEER}:{PEER_PORT}/v1/models"),
        Purpose::ModelCall,
    );
    req.headers
        .push(("Authorization".into(), "Bearer invented-host-key".into()));
    assert_eq!(f.gw.send(req).await.unwrap().status, 200);
    assert_eq!(
        first.requests()[0].header("authorization"),
        Some("Bearer invented-host-key")
    );
    assert_eq!(second.requests().len(), 1);
    assert_eq!(second.requests()[0].header("authorization"), None);
    // Both hops went through the connection, each with its own entry.
    let entries = f.sink.entries();
    let hops: Vec<&str> = entries
        .iter()
        .filter(|e| e.purpose == Purpose::ModelCall)
        .map(|e| e.host.as_str())
        .collect();
    assert_eq!(hops, ["spark-1.invalid:31434", "spark-2.invalid:31434"]);
    assert!(
        entries
            .iter()
            .filter(|e| e.purpose == Purpose::ModelCall)
            .all(|e| e.decision == Decision::Allowed && e.reason == THROUGH)
    );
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

/// A fixture over a connection joined before: the app opened again on its kept keys.
async fn opened_again(limits: Limits) -> Fixture {
    let (lib, keys) = (StandInTailnet::new(), MemoryKeys::new());
    {
        let before = fixture_over(&lib, &keys, Mode::Standard, roomy());
        before.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    }
    fixture_over(&lib, &keys, Mode::Standard, limits)
}

#[tokio::test]
async fn a_joined_connection_whose_control_server_does_not_answer_is_unreachable_and_keeps_its_keys()
 {
    let f = opened_again(Limits {
        ask: Duration::from_millis(200),
        ..roomy()
    })
    .await;
    let kept = f.keys.kept().unwrap();
    // The stand-in still counts the node of the app that closed, which ended with its thread.
    let closed = f.lib.running();
    // The node starts on its kept keys, and Tailscale's server never says whether it is signed in.
    f.lib.silence_new(true);
    let view = f.tailnet.refresh().await;
    assert_eq!(
        view.state,
        TailnetState::Unreachable {
            why: "Tailscale's server took longer than 0.2 s".into()
        }
    );
    assert_eq!(
        view.words,
        "The tailnet cannot be reached just now (Tailscale's server took longer than 0.2 s). The \
         app tries again when it is next needed."
    );
    assert!(view.joined, "not a sign-in: the app has joined");
    assert_eq!(f.keys.kept(), Some(kept.clone()));
    // The node that did not answer is stopped, not left waiting.
    assert_eq!((f.lib.stops(), f.lib.running()), (1, closed));

    // Joining again is no sign-in to wait for or give up: it says the tailnet cannot be reached.
    let err = f.tailnet.join(None).await.unwrap_err();
    assert_eq!(
        err,
        TailnetError::Unreachable {
            detail: "Tailscale's server took longer than 0.2 s".into()
        }
    );
    let view = f.tailnet.status();
    assert!(matches!(view.state, TailnetState::Unreachable { .. }) && view.joined);
    assert_eq!(f.keys.kept(), Some(kept.clone()));
    // A call meanwhile is the name not found it would be with no connection.
    let err = f.gw.send(version_call()).await.unwrap_err();
    assert!(matches!(err, EgressError::NotFound { .. }), "{err:?}");
    assert_eq!(f.lib.running(), closed);

    // The server answering again, the same node goes on, nobody signing in.
    f.lib.silence_new(false);
    assert!(matches!(
        f.tailnet.refresh().await.state,
        TailnetState::On { .. }
    ));
    assert_eq!(f.lib.starts().last().unwrap(), &(kept.clone(), None));
    assert_eq!(f.keys.kept(), Some(kept));
    let reasons: Vec<String> = connection_entries(&f.sink)
        .into_iter()
        .map(|e| e.1)
        .collect();
    assert!(!reasons.iter().any(|r| r == SIGNED_IN), "{reasons:?}");
    assert_eq!(reasons.last().map(String::as_str), Some(STARTED));
}

#[tokio::test]
async fn a_silent_control_server_is_not_asked_again_at_once_by_every_call() {
    let f = opened_again(Limits {
        ask: Duration::from_millis(200),
        retry_after: Duration::from_secs(3600),
        ..Limits::default()
    })
    .await;
    f.lib.silence_new(true);
    for _ in 0..3 {
        let _ = f.gw.send(version_call()).await.unwrap_err();
    }
    assert_eq!(f.lib.starts().len(), 2, "the join, then one start");
}

#[tokio::test]
async fn a_joined_connection_asked_to_sign_in_again_says_so_and_keeps_its_keys() {
    let f = opened_again(roomy()).await;
    let kept = f.keys.kept().unwrap();
    // Its keys have expired, or the computer was removed from the tailnet's list.
    f.lib.expire();
    let view = f.tailnet.refresh().await;
    let TailnetState::SigningIn { link, code } = &view.state else {
        panic!("{view:?}");
    };
    assert_eq!(link.as_deref(), Some(StandInTailnet::LINK));
    assert!(code.is_some());
    assert!(view.joined, "joined still: its keys are kept");
    assert_eq!(
        view.words,
        "The tailnet asks for this computer to be signed in again: open the link, or scan the \
         code, on a device already signed in to Tailscale. The app never asks for your password. \
         Its keys are kept until you leave."
    );
    assert_eq!(f.tailnet.join(None).await.unwrap(), view);
    assert_eq!(f.keys.kept(), Some(kept.clone()));

    // Giving the sign-in up stops the node and deletes nothing: only Leave deletes the keys.
    let stopped = f.tailnet.stop().await;
    assert_eq!(stopped.state, TailnetState::Off);
    assert!(stopped.joined);
    assert_eq!(f.keys.kept(), Some(kept.clone()));
    assert!(matches!(
        f.tailnet.refresh().await.state,
        TailnetState::SigningIn { .. }
    ));

    // Signed in again on another device, it is the same node on the same keys.
    f.lib.approve();
    assert!(matches!(
        f.tailnet.refresh().await.state,
        TailnetState::On { .. }
    ));
    assert_eq!(f.keys.kept(), Some(kept.clone()));
    assert!(f.lib.starts().iter().all(|(keys, _)| keys == &kept));
    assert_eq!(
        connection_entries(&f.sink).last(),
        Some(&(Decision::Allowed, SIGNED_IN.to_string()))
    );
}

#[tokio::test]
async fn a_start_that_answers_after_the_apps_limit_is_stopped_not_left_running() {
    let f = fixture(Limits {
        start: Duration::from_millis(200),
        ..roomy()
    });
    f.lib.slow_starts(Some(Duration::from_millis(700)));
    let err = f.tailnet.join(Some(AUTH_KEY.into())).await.unwrap_err();
    assert_eq!(
        err,
        TailnetError::Unreachable {
            detail: "starting the connection took longer than 0.2 s".into()
        }
    );
    assert!(!f.tailnet.joined() && f.keys.kept().is_none());
    // The start goes on, and the node it gives late is stopped at once: nothing is left running
    // that the app has no way to stop.
    for _ in 0..500 {
        if f.lib.stops() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!((f.lib.stops(), f.lib.running()), (1, 0));
    assert_eq!(
        connection_entries(&f.sink),
        vec![
            (Decision::Allowed, STARTED.to_string()),
            (Decision::Allowed, STOPPED.to_string()),
        ]
    );
    assert!(!f.tailnet.joined() && f.keys.kept().is_none());

    // The next start, in time, is the one node that runs.
    f.lib.slow_starts(None);
    let view = f.tailnet.join(Some(AUTH_KEY.into())).await.unwrap();
    assert!(matches!(view.state, TailnetState::On { .. }), "{view:?}");
    assert_eq!(f.lib.running(), 1);
}

// ---- S132: Private material through the connection waits for the person's yes ----

/// A chat call to the peer over plain HTTP, carrying Private material.
fn private_chat() -> OutboundRequest {
    OutboundRequest::post_json(
        format!("http://{PEER}:{PEER_PORT}/api/chat"),
        Purpose::ModelCall,
        &serde_json::json!({"model": "stub:1b", "messages": [{"role": "user", "content": "the private paragraph"}]}),
    )
    .for_project(Some("p-1".into()))
    .carrying_private(true)
}

#[tokio::test]
async fn private_material_is_refused_a_plain_http_host_through_the_connection_until_the_person_agrees()
 {
    let (f, stub) = joined(roomy()).await;
    let peer = HostPort::new(PEER, PEER_PORT);
    let address = format!("http://{PEER}:{PEER_PORT}");
    assert!(f.gw.holds_private_from(&address).await);

    // Refused before anything is sent, whole or streamed: no stream is opened to the peer.
    let err = f.gw.send(private_chat()).await.unwrap_err();
    assert_eq!(
        err,
        EgressError::PrivateThroughPreview {
            host: peer.to_string()
        }
    );
    assert!(matches!(
        f.gw.stream(private_chat()).await,
        Err(EgressError::PrivateThroughPreview { .. })
    ));
    assert!(stub.requests().is_empty(), "nothing reached the host");
    assert_eq!(f.lib.connects(), 0, "no stream was opened");
    // The words say what the library is, in plain words, and where to say yes.
    let entry = err.entry();
    assert_eq!(entry.problem, "egress/private-through-preview");
    assert_eq!(
        entry.words(),
        "Blocked: spark-1.invalid:31434 is reached over plain HTTP through the app's own Tailscale connection, \
         and you have not agreed to send Private projects that way. The library that makes that connection is a \
         preview whose encryption has not been independently checked. In Model hosts, read the warning on that \
         host and say yes if you accept it; or start the Tailscale app on this computer, or put the host behind \
         HTTPS."
    );
    // Each refusal is in the outbound log, blocked, with why, and nothing of what it carried.
    let entries = f.sink.entries();
    let blocked: Vec<_> = entries
        .iter()
        .filter(|e| e.purpose == Purpose::ModelCall)
        .collect();
    assert_eq!(blocked.len(), 2);
    for e in &blocked {
        assert_eq!(e.decision, Decision::Blocked);
        assert_eq!(e.reason, "egress/private-through-preview");
        assert_eq!(e.host, "spark-1.invalid:31434");
        assert_eq!(e.project.as_deref(), Some("p-1"));
        assert!(!serde_json::to_string(e).unwrap().contains("paragraph"));
    }
    assert_eq!(verify_chain(&entries), Ok(()));

    // A call that carries nothing Private goes through as before: the host's details, a measurement.
    assert_eq!(f.gw.send(version_call()).await.unwrap().status, 200);
    assert_eq!(stub.requests().len(), 1);

    // The person's yes, for this host: the same call now goes through, logged as any call through it.
    f.gw.agree_private_through_tailnet(peer.clone());
    assert!(!f.gw.holds_private_from(&address).await);
    stub.script_chat(ChatScript::answer("Read"));
    let body =
        f.gw.stream(private_chat())
            .await
            .unwrap()
            .collect()
            .await
            .unwrap();
    assert!(String::from_utf8_lossy(&body).contains("Read"));
    let last = f.sink.entries().last().cloned().unwrap();
    assert_eq!(
        (last.decision, last.reason.as_str()),
        (Decision::Allowed, THROUGH)
    );

    // The yes is the host's own: another peer still waits for its own, and a host removed loses it.
    const OTHER: &str = "spark-2.invalid";
    let second = StubServer::ollama("stub:1b").await.unwrap();
    f.lib.peer(OTHER, PEER_PORT, &second.host_port());
    f.gw.allow_model_host(HostPort::new(OTHER, PEER_PORT));
    let other = OutboundRequest::get(
        format!("http://{OTHER}:{PEER_PORT}/api/version"),
        Purpose::ModelCall,
    )
    .carrying_private(true);
    assert!(matches!(
        f.gw.send(other).await,
        Err(EgressError::PrivateThroughPreview { .. })
    ));
    assert!(second.requests().is_empty());
    f.gw.remove_model_host(&peer);
    f.gw.allow_model_host(peer);
    assert!(f.gw.holds_private_from(&address).await, "asked again");
    assert!(matches!(
        f.gw.send(private_chat()).await,
        Err(EgressError::PrivateThroughPreview { .. })
    ));
}

#[tokio::test]
async fn private_material_to_an_https_host_through_the_connection_asks_nothing() {
    let (f, stub) = joined(roomy()).await;
    let (front, certificate) = tls_in_front_of(&stub, PEER).await;
    f.lib.peer(PEER, 443, &front);
    f.gw.allow_model_host(HostPort::new(PEER, 443));
    f.gw.trust_only_through_tailnet(trusting(certificate));

    // TLS to the host protects the call whatever carries it: nothing is held, with no yes given.
    assert!(!f.gw.holds_private_from(&format!("https://{PEER}")).await);
    let resp =
        f.gw.send(https_call().carrying_private(true))
            .await
            .unwrap();
    assert_eq!(resp.status, 200);
    assert_eq!(stub.requests().len(), 1);
    let last = f.sink.entries().last().cloned().unwrap();
    assert_eq!(
        (last.decision, last.reason.as_str()),
        (Decision::Allowed, THROUGH)
    );
}

#[tokio::test]
async fn private_material_to_a_host_this_computer_finds_itself_keeps_todays_rule() {
    let (f, _peer) = joined(roomy()).await;
    // `localhost` is found by this computer's own lookup, as a tailnet name is while the Tailscale app
    // runs here: the call does not go through the app's own connection, so nothing is asked about it.
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let here = HostPort::new("localhost", stub.host_port().port);
    f.gw.allow_model_host(here.clone());
    f.lib.peer("localhost", here.port, &stub.host_port());
    assert!(!f.gw.holds_private_from(&format!("http://{here}")).await);
    let call = OutboundRequest::get(format!("http://{here}/api/version"), Purpose::ModelCall)
        .carrying_private(true);
    assert_eq!(f.gw.send(call).await.unwrap().status, 200);
    assert_eq!(
        f.sink.entries().last().unwrap().reason,
        "configured model host"
    );
    assert_eq!(f.lib.connects(), 0);

    // And before the app has joined, or in a build with no library, nothing is held from any host.
    let not_joined = fixture(roomy());
    assert!(
        !not_joined
            .gw
            .holds_private_from(&format!("http://{PEER}:{PEER_PORT}"))
            .await
    );
}

/// Through the connection as on the other way out: a chat the host takes and gives no reply is told
/// apart by how ([`crate::gateway_tests::given_no_reply`]), and is sent once.
#[tokio::test]
async fn a_chat_closed_unanswered_through_the_connection_is_told_apart_from_a_bad_answer() {
    use crate::gateway_tests::{chat_to, given_no_reply, said_as_given};
    for (how, given, unanswered) in given_no_reply() {
        let (f, stub) = joined(roomy()).await;
        given(&stub);
        let got =
            f.gw.stream(chat_to(&format!("http://{PEER}:{PEER_PORT}")))
                .await;
        said_as_given(how, got, unanswered);
        let chats = stub
            .requests()
            .iter()
            .filter(|r| r.path == "/api/chat")
            .count();
        assert_eq!(chats, 1, "{how}: sent once");
    }
}

// ---- S320 a node named after its computer ----

#[test]
fn a_node_is_named_after_its_computer_in_a_form_a_tailnet_takes() {
    use crate::tailnet::{NODE_BASE, node_name_for};
    let named = |c: &str| node_name_for(Some(c));
    assert_eq!(
        named("Studio-Mac.local"),
        ("causal-companion-studio-mac".into(), None)
    );
    assert_eq!(
        named("Ana's MacBook Air"),
        ("causal-companion-anas-macbook-air".into(), None)
    );
    assert_eq!(
        named("Ana\u{2019}s Mac mini"),
        ("causal-companion-anas-mac-mini".into(), None)
    );
    assert_eq!(
        named("  Back__Office  PC "),
        ("causal-companion-back-office-pc".into(), None)
    );
    let long = named(&"room-".repeat(30)).0;
    assert!(
        long.len() <= 63 && long.starts_with("causal-companion-room-"),
        "{long}"
    );
    assert!(!long.ends_with('-'), "{long}");
    // Nothing usable: the bare name, and why.
    for nothing in ["", "---", "\u{2603}\u{2603}", ".local"] {
        let (name, why) = named(nothing);
        assert_eq!(name, NODE_BASE, "{nothing:?}");
        assert!(
            why.is_some_and(|w| w.contains("no letters or digits")),
            "{nothing:?}"
        );
    }
    let (name, why) = node_name_for(None);
    assert_eq!(name, NODE_BASE);
    assert_eq!(why, Some("this computer's name could not be read"));
}

#[tokio::test]
async fn a_node_named_causal_companion_alone_says_why() {
    let (f, _stub) = joined(roomy()).await;
    f.lib.named_after(Some("\u{2603}"));
    let view = f.tailnet.refresh().await;
    assert_eq!(
        view.words,
        "On, as causal-companion at 100.64.0.1. It is named causal-companion alone: this \
         computer's name has no letters or digits a tailnet name can take."
    );
    f.lib.named_after(Some("Studio-Mac.local"));
    assert_eq!(
        f.tailnet.refresh().await.words,
        "On, as causal-companion at 100.64.0.1.",
        "a node named after its computer says nothing more: its name is the tailnet's"
    );
}
