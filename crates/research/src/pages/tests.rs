//! Story S080: read a page into the project (E11-Web-Research.md). Every host is a stub on this
//! machine, standing in for a public one; no test reaches the internet.

use super::*;
use cc_catalogue::Catalogued;
use cc_egress::testing::StubServer;
use cc_egress::{Decision, EgressConfig, MemorySink, Mode, OutboundLog};

fn gateway(mode: Mode, public: &[&StubServer]) -> (Gateway, MemorySink) {
    let (log, sink) = OutboundLog::memory();
    let gateway = Gateway::new(
        EgressConfig {
            mode,
            model_hosts: Vec::new(),
        },
        log,
    )
    .expect("gateway");
    for stub in public {
        gateway.stand_in_for_public(stub.host_port());
    }
    (gateway, sink)
}

fn reader<'a>(gateway: &'a Gateway, pace: &'a Pace) -> PageRead<'a> {
    PageRead {
        gateway,
        pace,
        project: Some("p-1"),
        now: 1_000,
        max_bytes: PAGE_MAX_BYTES,
    }
}

/// The paths a stub was asked for, in order.
fn asked(stub: &StubServer) -> Vec<String> {
    stub.requests().into_iter().map(|r| r.path).collect()
}

fn why(e: &ResearchError) -> &Unread {
    match e {
        ResearchError::NotRead { why, .. } => why,
        other => panic!("not read: {other:?}"),
    }
}

/// A page is fetched through the gateway as a page read for its project, after its host's robots.txt:
/// both are in the outbound log, by host alone, and the page comes back with its kind and its bytes.
#[tokio::test]
async fn a_page_is_read_through_the_gateway_after_its_hosts_robots_and_both_are_logged() {
    let host = StubServer::start().await.expect("host");
    host.respond(
        "/robots.txt",
        200,
        "text/plain",
        "User-agent: *\nDisallow: /private\n",
    );
    host.respond(
        "/lights",
        200,
        "text/html; charset=utf-8",
        "<p>Leading lights mark the channel.</p>",
    );
    let (gateway, sink) = gateway(Mode::WebOn, &[&host]);
    let pace = Pace::new();

    let page = reader(&gateway, &pace)
        .read(&format!("{}/lights?tide=high#top", host.url()))
        .await
        .expect("read");
    assert_eq!(page.asked, format!("{}/lights?tide=high", host.url()));
    assert_eq!(page.address, page.asked);
    assert_eq!(page.host, host.host_port().to_string());
    assert_eq!(page.kind, "html");
    assert_eq!(page.body, b"<p>Leading lights mark the channel.</p>");
    assert_eq!(asked(&host), vec!["/robots.txt", "/lights"]);
    assert_eq!(host.requests()[1].query, "tide=high");
    assert!(
        host.requests().iter().all(|r| r
            .header("user-agent")
            .is_some_and(|a| a.starts_with(PRODUCT))),
        "the client names itself generically"
    );

    let entries = sink.entries();
    assert_eq!(entries.len(), 2);
    for e in &entries {
        assert_eq!(e.purpose, Purpose::PageRead);
        assert_eq!(e.decision, Decision::Allowed);
        assert_eq!(e.project.as_deref(), Some("p-1"));
        assert_eq!(e.host, host.host_port().to_string());
        let line = serde_json::to_string(e).expect("line");
        assert!(!line.contains("lights") && !line.contains("tide"), "{line}");
    }
}

/// A page its host's robots.txt disallows is not read, saying why, and is never requested.
#[tokio::test]
async fn a_page_its_hosts_robots_disallows_is_not_read_and_never_requested() {
    let host = StubServer::start().await.expect("host");
    host.respond(
        "/robots.txt",
        200,
        "text/plain",
        "User-agent: *\nDisallow: /private\n",
    );
    host.respond("/private/notes", 200, "text/html", "<p>Members only.</p>");
    let (gateway, sink) = gateway(Mode::WebOn, &[&host]);
    let pace = Pace::new();
    let address = format!("{}/private/notes", host.url());

    let e = reader(&gateway, &pace)
        .read(&address)
        .await
        .expect_err("not read");
    assert_eq!(
        why(&e),
        &Unread::Robots {
            host: host.host_port().to_string()
        }
    );
    assert_eq!(e.entry().problem, "research/not-read");
    assert_eq!(
        e.entry().message,
        format!(
            "Not read: {address}, because {}'s robots.txt asks automated readers not to read it.",
            host.host_port()
        )
    );
    assert_eq!(
        asked(&host),
        vec!["/robots.txt"],
        "the page was never asked for"
    );
    assert_eq!(sink.entries().len(), 1, "only robots.txt went out");
}

/// A group that names the app's own client is the one that applies to it.
#[tokio::test]
async fn a_robots_group_that_names_the_apps_client_applies_to_it() {
    let host = StubServer::start().await.expect("host");
    host.respond(
        "/robots.txt",
        200,
        "text/plain",
        format!("User-agent: *\nDisallow:\n\nUser-agent: {PRODUCT}\nDisallow: /\n"),
    );
    host.respond("/open", 200, "text/html", "<p>Open to others.</p>");
    let (gateway, _) = gateway(Mode::WebOn, &[&host]);
    let e = reader(&gateway, &Pace::new())
        .read(&format!("{}/open", host.url()))
        .await
        .expect_err("not read");
    assert!(matches!(why(&e), Unread::Robots { .. }), "{e:?}");
    assert_eq!(asked(&host), vec!["/robots.txt"]);
}

/// A host's robots.txt is asked once and kept a day by the caller's clock; then it is asked again.
#[tokio::test]
async fn robots_is_asked_once_a_host_and_again_after_a_day() {
    let host = StubServer::start().await.expect("host");
    host.respond(
        "/robots.txt",
        200,
        "text/plain",
        "User-agent: *\nAllow: /\n",
    );
    host.respond("/a", 200, "text/html", "<p>A</p>");
    host.respond("/b", 200, "text/html", "<p>B</p>");
    let (gateway, _) = gateway(Mode::WebOn, &[&host]);
    let pace = Pace::new();
    let at = |now: u64| PageRead {
        now,
        ..reader(&gateway, &pace)
    };

    at(1_000)
        .read(&format!("{}/a", host.url()))
        .await
        .expect("a");
    at(1_000 + ROBOTS_KEPT_SECS - 1)
        .read(&format!("{}/b", host.url()))
        .await
        .expect("b");
    assert_eq!(asked(&host), vec!["/robots.txt", "/a", "/b"]);

    at(1_000 + ROBOTS_KEPT_SECS)
        .read(&format!("{}/a", host.url()))
        .await
        .expect("a again");
    assert_eq!(
        asked(&host),
        vec!["/robots.txt", "/a", "/b", "/robots.txt", "/a"]
    );
}

/// One request at a time reaches a host: two reads made together take turns, the robots.txt among
/// them. Two readers that share no pace reach it together, which is what the pace prevents.
#[tokio::test]
async fn one_request_at_a_time_reaches_a_host() {
    let host = StubServer::start().await.expect("host");
    host.respond("/robots.txt", 200, "text/plain", "");
    host.respond("/a", 200, "text/html", "<p>A</p>");
    host.respond("/b", 200, "text/html", "<p>B</p>");
    for path in ["/robots.txt", "/a", "/b"] {
        host.hold(path, 40);
    }
    let (gateway, _) = gateway(Mode::WebOn, &[&host]);
    let (a, b) = (format!("{}/a", host.url()), format!("{}/b", host.url()));

    let pace = Pace::new();
    let (first, second) = futures_util::future::join(
        reader(&gateway, &pace).read(&a),
        reader(&gateway, &pace).read(&b),
    )
    .await;
    assert!(first.is_ok() && second.is_ok());
    assert_eq!(host.max_in_flight(), 1, "they took turns");
    assert_eq!(host.requests().len(), 3, "robots.txt once, then each page");

    host.reset_max_in_flight();
    let (one, other) = (Pace::new(), Pace::new());
    let (first, second) = futures_util::future::join(
        reader(&gateway, &one).read(&a),
        reader(&gateway, &other).read(&b),
    )
    .await;
    assert!(first.is_ok() && second.is_ok());
    assert_eq!(host.max_in_flight(), 2, "with no shared pace they overlap");
}

/// A redirect is followed a hop at a time: the host it leads to is asked for its own robots.txt
/// first, and a page that host disallows is never requested. One it allows is read at its final
/// address, the address asked for kept beside it.
#[tokio::test]
async fn a_redirect_is_followed_a_hop_at_a_time_and_the_next_hosts_robots_asked_first() {
    let first = StubServer::start().await.expect("first");
    let second = StubServer::start().await.expect("second");
    first.respond("/robots.txt", 404, "text/plain", "");
    first.redirect("/closed", &format!("{}/members/page", second.url()));
    first.redirect("/open", &format!("{}/landing#part", second.url()));
    second.respond(
        "/robots.txt",
        200,
        "text/plain",
        "User-agent: *\nDisallow: /members\n",
    );
    second.respond("/members/page", 200, "text/html", "<p>Members.</p>");
    second.respond("/landing", 200, "text/plain", "The landing page.");
    let (gateway, sink) = gateway(Mode::WebOn, &[&first, &second]);
    let pace = Pace::new();

    let e = reader(&gateway, &pace)
        .read(&format!("{}/closed", first.url()))
        .await
        .expect_err("not read");
    assert_eq!(
        why(&e),
        &Unread::Robots {
            host: second.host_port().to_string()
        }
    );
    assert_eq!(asked(&second), vec!["/robots.txt"]);

    let page = reader(&gateway, &pace)
        .read(&format!("{}/open", first.url()))
        .await
        .expect("read");
    assert_eq!(page.asked, format!("{}/open", first.url()));
    assert_eq!(page.address, format!("{}/landing", second.url()));
    assert_eq!(page.host, second.host_port().to_string());
    assert_eq!(page.kind, "txt");
    assert_eq!(page.body, b"The landing page.");
    assert_eq!(asked(&first), vec!["/robots.txt", "/closed", "/open"]);
    assert_eq!(asked(&second), vec!["/robots.txt", "/landing"]);
    assert!(
        sink.entries()
            .iter()
            .all(|e| e.purpose == Purpose::PageRead && e.decision == Decision::Allowed),
        "each hop is a page read of its own in the log"
    );
    assert_eq!(sink.entries().len(), 5);

    // A redirect that never ends is given up on.
    first.redirect("/round", "/round");
    let e = reader(&gateway, &pace)
        .read(&format!("{}/round", first.url()))
        .await
        .expect_err("not read");
    assert_eq!(why(&e), &Unread::Redirects);
}

/// A robots.txt that redirects is followed a hop at a time, as a page is: the host it leads to takes
/// its own turn, so it has one request at a time while another read asks it, and the rules at the end
/// are the first host's. One that redirects without end asks nothing; one that redirects to something
/// that is not a web address leaves the page unread.
#[tokio::test]
async fn a_robots_that_redirects_is_followed_a_hop_at_a_time_and_takes_the_next_hosts_turn() {
    let first = StubServer::start().await.expect("first");
    // The second host is reached by a name, so the two are two hosts to the pace.
    let second = StubServer::start().await.expect("second");
    let port = second.host_port().port;
    let named = format!("http://localhost:{port}");
    first.redirect("/robots.txt", &format!("{named}/robots.txt"));
    first.respond("/open", 200, "text/html", "<p>Open.</p>");
    first.respond("/members/list", 200, "text/html", "<p>Members.</p>");
    second.respond(
        "/robots.txt",
        200,
        "text/plain",
        "User-agent: *\nDisallow: /members\n",
    );
    second.respond("/b", 200, "text/html", "<p>B</p>");
    for path in ["/robots.txt", "/b"] {
        second.hold(path, 40);
    }
    let (gateway, sink) = gateway(Mode::WebOn, &[&first]);
    gateway.stand_in_for_public(cc_egress::HostPort::new("localhost", port));
    let pace = Pace::new();

    // Two reads at once: a page of the first host, whose robots.txt is kept at the second, and a
    // page of the second.
    let (open, b) = futures_util::future::join(
        reader(&gateway, &pace).read(&format!("{}/open", first.url())),
        reader(&gateway, &pace).read(&format!("{named}/b")),
    )
    .await;
    assert_eq!(open.expect("open").body, b"<p>Open.</p>");
    assert_eq!(b.expect("b").host, format!("localhost:{port}"));
    assert_eq!(
        second.max_in_flight(),
        1,
        "the host a robots.txt redirects to has one request at a time"
    );
    assert_eq!(asked(&first), vec!["/robots.txt", "/open"]);
    let mut seen = asked(&second);
    seen.sort();
    assert_eq!(
        seen,
        vec!["/b", "/robots.txt", "/robots.txt"],
        "asked once for the first host, by its redirect, and once for itself"
    );
    assert!(
        sink.entries()
            .iter()
            .all(|e| e.purpose == Purpose::PageRead && e.decision == Decision::Allowed),
        "each hop is a page read of its own in the log"
    );
    assert_eq!(sink.entries().len(), 5);

    // The rules the redirect led to are the first host's: a page they close is never requested.
    let e = reader(&gateway, &pace)
        .read(&format!("{}/members/list", first.url()))
        .await
        .expect_err("not read");
    assert_eq!(
        why(&e),
        &Unread::Robots {
            host: first.host_port().to_string()
        }
    );
    assert_eq!(asked(&first), vec!["/robots.txt", "/open"]);

    // Round and round: as a file that is not there, after the redirects that are followed.
    let round = StubServer::start().await.expect("round");
    round.redirect("/robots.txt", "/robots.txt");
    round.respond("/page", 200, "text/html", "<p>Here.</p>");
    // To something that is not a web address: the page is left unread.
    let astray = StubServer::start().await.expect("astray");
    astray.redirect("/robots.txt", "ftp://files.example.org/robots.txt");
    astray.respond("/page", 200, "text/html", "<p>Here.</p>");
    let (gateway, _) = super::tests::gateway(Mode::WebOn, &[&round, &astray]);
    reader(&gateway, &pace)
        .read(&format!("{}/page", round.url()))
        .await
        .expect("read");
    assert_eq!(asked(&round).len(), MAX_REDIRECTS + 2);
    assert_eq!(asked(&round).last().map(String::as_str), Some("/page"));
    let e = reader(&gateway, &pace)
        .read(&format!("{}/page", astray.url()))
        .await
        .expect_err("not read");
    assert_eq!(
        why(&e),
        &Unread::RobotsUnread {
            host: astray.host_port().to_string(),
            why: "it redirects to something that is not a web address".into()
        }
    );
    assert_eq!(asked(&astray), vec!["/robots.txt"]);
}

/// A sign-in wall, a refusal and a page over the size cap are each not read, with why.
#[tokio::test]
async fn a_sign_in_wall_a_refusal_and_a_page_too_large_are_not_read_with_why() {
    let host = StubServer::start().await.expect("host");
    host.respond("/robots.txt", 404, "text/plain", "");
    host.respond("/account", 401, "text/html", "<p>Sign in</p>");
    host.respond("/forbidden", 403, "text/html", "<p>No</p>");
    host.respond("/busy", 429, "text/plain", "slow down");
    host.respond("/long", 200, "text/html", "x".repeat(4_000));
    let (gateway, _) = gateway(Mode::WebOn, &[&host]);
    let pace = Pace::new();
    let read = async |path: &str| {
        PageRead {
            max_bytes: 1_024,
            ..reader(&gateway, &pace)
        }
        .read(&format!("{}{path}", host.url()))
        .await
        .expect_err("not read")
    };

    assert_eq!(
        why(&read("/account").await),
        &Unread::SignIn { status: 401 }
    );
    assert_eq!(
        why(&read("/forbidden").await),
        &Unread::SignIn { status: 403 }
    );
    assert_eq!(why(&read("/busy").await), &Unread::Status { status: 429 });
    assert_eq!(why(&read("/gone").await), &Unread::Status { status: 404 });
    let large = read("/long").await;
    assert_eq!(why(&large), &Unread::TooLarge { limit_mb: 1 });
    assert!(
        large
            .entry()
            .message
            .ends_with("because it is larger than the 1 MB a page may be."),
        "{}",
        large.entry().message
    );
    assert_eq!(
        read("/account").await.entry().message,
        format!(
            "Not read: {}/account, because it asks for a sign-in (its host answered 401).",
            host.url()
        )
    );
}

/// A robots.txt that is not there asks nothing; one its host could not give leaves the page unread
/// and is asked for again the next time.
#[tokio::test]
async fn a_missing_robots_asks_nothing_and_one_the_host_cannot_give_leaves_the_page_unread() {
    let host = StubServer::start().await.expect("host");
    host.respond("/page", 200, "text/html", "<p>Here.</p>");
    host.respond("/robots.txt", 503, "text/plain", "down");
    let (gateway, _) = gateway(Mode::WebOn, &[&host]);
    let pace = Pace::new();
    let address = format!("{}/page", host.url());

    let e = reader(&gateway, &pace)
        .read(&address)
        .await
        .expect_err("not read");
    assert_eq!(
        why(&e),
        &Unread::RobotsUnread {
            host: host.host_port().to_string(),
            why: "its host answered 503".into()
        }
    );
    assert_eq!(asked(&host), vec!["/robots.txt"]);

    // Nothing was kept of the failure: the next read asks again, and a file that is not there allows.
    host.respond("/robots.txt", 404, "text/plain", "");
    reader(&gateway, &pace).read(&address).await.expect("read");
    assert_eq!(asked(&host), vec!["/robots.txt", "/robots.txt", "/page"]);
}

/// Under Standard the gateway refuses the read and logs the refusal; nothing reaches the host. Under
/// "Web search on" a host on this machine or the private network is refused by the guard.
#[tokio::test]
async fn under_standard_or_into_the_private_network_the_read_is_refused_and_logged() {
    let host = StubServer::start().await.expect("host");
    host.respond("/page", 200, "text/html", "<p>Here.</p>");
    let (gateway, sink) = gateway(Mode::Standard, &[&host]);
    let pace = Pace::new();
    let address = format!("{}/page", host.url());

    let e = reader(&gateway, &pace)
        .read(&address)
        .await
        .expect_err("refused");
    assert!(
        matches!(e, ResearchError::Refused(EgressError::BlockedByMode { .. })),
        "{e:?}"
    );
    assert_eq!(e.entry().problem, "egress/blocked-by-mode");
    assert!(
        e.entry()
            .message
            .starts_with("Blocked: reading a web page to "),
        "{}",
        e.entry().message
    );

    // No stand-in: this machine is where it is, and the guard refuses it.
    let (guarded, guarded_sink) = super::tests::gateway(Mode::WebOn, &[]);
    let e = reader(&guarded, &pace)
        .read(&address)
        .await
        .expect_err("refused");
    assert!(
        matches!(
            e,
            ResearchError::Refused(EgressError::PrivateAddress { .. })
        ),
        "{e:?}"
    );
    assert!(host.requests().is_empty(), "nothing reached the host");
    for (entries, reason) in [
        (sink.entries(), "egress/blocked-by-mode"),
        (guarded_sink.entries(), "egress/private-address"),
    ] {
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].purpose, Purpose::PageRead);
        assert_eq!(entries[0].decision, Decision::Blocked);
        assert_eq!(entries[0].reason, reason);
    }
}

/// An address that is not a web page's is refused before anything goes out; a page's address is kept
/// without its fragment, and its host with a port that is not the scheme's own.
#[test]
fn a_page_address_is_a_web_address_with_no_sign_in_and_no_fragment() {
    assert_eq!(
        page_address("  https://Example.org/Lights?x=1#part ").as_deref(),
        Ok("https://example.org/Lights?x=1")
    );
    for bad in [
        "example.org/page",
        "ftp://example.org/file",
        "file:///etc/hosts",
        "",
    ] {
        let e = page_address(bad).expect_err(bad);
        assert_eq!(e.entry().problem, "research/not-a-page", "{bad}");
        assert!(
            !e.entry().message.contains("secret"),
            "no sign-in is echoed"
        );
    }
    let signed_in = page_address("https://sam:secret@example.org/a?b#c")
        .expect_err("a sign-in")
        .entry();
    assert_eq!(signed_in.problem, "research/sign-in-in-address");
    assert_eq!(
        signed_in.message,
        "The address given for https://example.org/a?b#c has a user name or password in it, so it was not used."
    );
    assert_eq!(
        page_host("https://Example.org/a").as_deref(),
        Some("example.org")
    );
    assert_eq!(
        page_host("http://example.org:8080/a").as_deref(),
        Some("example.org:8080")
    );
}

/// A page's kind is its content type's, else its address's extension, else a web page's.
#[test]
fn a_pages_kind_is_its_content_types_then_its_addresss_extension() {
    let at = |s: &str| url::Url::parse(s).expect("address");
    let page = at("https://example.org/reports/annual.PDF");
    assert_eq!(kind_of(Some("text/html; charset=utf-8"), &page), "html");
    assert_eq!(kind_of(Some("application/pdf"), &page), "pdf");
    assert_eq!(kind_of(Some("application/octet-stream"), &page), "pdf");
    assert_eq!(kind_of(None, &page), "pdf");
    let bare = at("https://example.org/reports/");
    assert_eq!(kind_of(None, &bare), "html");
    assert_eq!(kind_of(Some("TEXT/PLAIN"), &bare), "txt");
    assert_eq!(kind_of(Some("image/png"), &bare), "image/png");
}
