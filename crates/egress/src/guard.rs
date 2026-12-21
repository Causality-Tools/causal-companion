//! The SSRF guard and the mode check: what may leave, and where to.
//!
//! - Public addresses only. A name is resolved and every address it resolves to must be public.
//! - Configured model hosts are the exception for model calls, by exact host and port; a configured
//!   search host (a search engine the person runs) is the exception for a search under "Web search on".
//! - The same check runs again inside the connection's own name lookup, so a name that changes
//!   its answer between the check and the connection is still refused.

use crate::{EgressConfig, EgressError, HostPort, Mode, Purpose, Settings};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, RwLock};

/// Marker carried by the connection's lookup error when it refuses a private address.
pub(crate) const REFUSED_MARKER: &str = "egress guard refused a private address";

/// Marker carried by the connection's lookup error when the name has no address at all, so a
/// name that is not found is told apart from a host that is not answering.
pub(crate) const NOT_FOUND_MARKER: &str = "egress guard found no address for the name";

/// Whether a failed lookup is the answer that the name has no address ([`NOT_FOUND_MARKER`]),
/// rather than a lookup that could not be made just now: a resolver that timed out or failed, or
/// no way to ask one. Only the system's own "no such name" answers count (`EAI_NONAME` and
/// `EAI_NODATA` in each C library's words, Windows' `WSAHOST_NOT_FOUND` and `WSANO_DATA`); anything
/// else stays the connection failure it was, so a dropped network is never read as a name not found.
pub(crate) fn name_not_found(e: &std::io::Error) -> bool {
    if cfg!(windows) && matches!(e.raw_os_error(), Some(11001 | 11004)) {
        return true;
    }
    if e.raw_os_error().is_some() || e.kind() == std::io::ErrorKind::TimedOut {
        return false;
    }
    let words = e.to_string().to_ascii_lowercase();
    [
        // macOS and the BSDs: EAI_NONAME, EAI_NODATA.
        "nodename nor servname provided, or not known",
        "no address associated with nodename",
        // glibc: EAI_NONAME, EAI_NODATA.
        "name or service not known",
        "no address associated with hostname",
        // musl: EAI_NONAME.
        "name does not resolve",
    ]
    .iter()
    .any(|w| words.contains(w))
}

/// Whether a name is under `.invalid`, which never has an address: such a name is not found at once,
/// as RFC 6761 asks of a resolver, rather than after asking a network resolver that may be slow.
fn under_invalid(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "invalid" || host.ends_with(".invalid")
}

/// Whether this computer's own lookup answers that a name has no address ([`name_not_found`]): a
/// lookup that could not be made just now is not that answer.
pub(crate) async fn no_such_name(target: &HostPort) -> bool {
    if under_invalid(&target.host) {
        return true;
    }
    match tokio::net::lookup_host((target.host.as_str(), target.port)).await {
        Ok(mut addrs) => addrs.next().is_none(),
        Err(e) => name_not_found(&e),
    }
}

/// What the mode check found: whether the target is a configured model host, a configured search host
/// reached to search, or must be public.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    ModelHost,
    SearchHost,
    NeedsPublic,
}

impl Admission {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Admission::ModelHost => "configured model host",
            Admission::SearchHost => "configured search host",
            Admission::NeedsPublic => "public address",
        }
    }
}

/// The mode check with the person's search hosts beside the configuration: a search to one of them, by
/// exact host and port, is admitted under "Web search on" wherever it is, as a model call is to a model
/// host. Every other call, a page read or a download to the same host among them, is judged by [`admit`],
/// so a search host is never a way into the private network for anything but a search.
pub fn admit_among(
    cfg: &EgressConfig,
    search_hosts: &[HostPort],
    purpose: Purpose,
    target: &HostPort,
) -> Result<Admission, EgressError> {
    if cfg.mode == Mode::WebOn && purpose == Purpose::Search && search_hosts.contains(target) {
        return Ok(Admission::SearchHost);
    }
    admit(cfg, purpose, target)
}

/// The mode check: may a call of this purpose go to this target under this configuration?
/// Pure: it does no lookup. A target that must be public is checked by [`check_public`].
pub fn admit(
    cfg: &EgressConfig,
    purpose: Purpose,
    target: &HostPort,
) -> Result<Admission, EgressError> {
    let model_host = cfg.model_hosts.contains(target);
    let blocked = || EgressError::BlockedByMode {
        mode: cfg.mode,
        purpose,
        host: target.to_string(),
    };
    match (cfg.mode, purpose) {
        // The app's own tailnet connection is no call through the gateway: it logs its own start,
        // sign-in and stop.
        (_, Purpose::Tailnet) => Err(EgressError::InvalidAddress {
            detail: "the app's own Tailscale connection is not a call".into(),
        }),
        // Offline: nothing past this machine, only a model host on it.
        (Mode::Offline, Purpose::ModelCall) if model_host && target.is_loopback() => {
            Ok(Admission::ModelHost)
        }
        (Mode::Offline, _) => Err(blocked()),
        // Model calls go to configured model hosts only, in every mode.
        (_, Purpose::ModelCall) if model_host => Ok(Admission::ModelHost),
        (_, Purpose::ModelCall) => Err(EgressError::NotAModelHost {
            host: target.to_string(),
        }),
        // Search and page reads need Web search on.
        (Mode::Standard, Purpose::Search | Purpose::PageRead) => Err(blocked()),
        // A model host is the exception for model calls only: a page, a download or a redirect
        // must reach a public address, so a public page cannot send a call into a model host.
        (_, _) => Ok(Admission::NeedsPublic),
    }
}

/// Resolves a target that must be public and refuses it if any address is not.
pub async fn check_public(target: &HostPort) -> Result<Vec<SocketAddr>, EgressError> {
    let private = || EgressError::PrivateAddress {
        host: target.to_string(),
    };
    if let Some(ip) = target.ip() {
        return if is_public(ip) {
            Ok(vec![SocketAddr::new(ip, target.port)])
        } else {
            Err(private())
        };
    }
    if target.is_loopback() {
        return Err(private());
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((target.host.as_str(), target.port))
        .await
        .map_err(|_| EgressError::NotFound {
            host: target.to_string(),
        })?
        .collect();
    if addrs.is_empty() {
        return Err(EgressError::NotFound {
            host: target.to_string(),
        });
    }
    if addrs.iter().any(|a| !is_public(a.ip())) {
        return Err(private());
    }
    Ok(addrs)
}

/// Whether an address is on a private network: RFC 1918, link-local, the shared space tailnets
/// use (100.64.0.0/10), or IPv6 unique local and link-local (IPv4 inside IPv6 judged as IPv4).
pub fn is_private_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private() || v4.is_link_local() || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_private_address(IpAddr::V4(v4)),
            None => {
                let s = v6.segments();
                (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
            }
        },
    }
}

/// Whether every address a target reaches is this machine or a private network
/// ([`is_private_address`]). A name is resolved here, where the app's lookups live; one public
/// address among its answers makes it not private. A name with no address is
/// [`EgressError::NotFound`]; a lookup that could not be made just now is [`EgressError::Unreachable`].
pub async fn resolves_privately(target: &HostPort) -> Result<bool, EgressError> {
    let local = |ip: IpAddr| ip.is_loopback() || is_private_address(ip);
    if let Some(ip) = target.ip() {
        return Ok(local(ip));
    }
    if target.is_loopback() {
        return Ok(true);
    }
    let not_found = || EgressError::NotFound {
        host: target.to_string(),
    };
    if under_invalid(&target.host) {
        return Err(not_found());
    }
    // A lookup that could not be made just now is not a name not found ([`name_not_found`]).
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((target.host.as_str(), target.port))
        .await
        .map_err(|e| {
            if name_not_found(&e) {
                not_found()
            } else {
                EgressError::Unreachable {
                    host: target.to_string(),
                    detail: e.to_string(),
                }
            }
        })?
        .collect();
    if addrs.is_empty() {
        return Err(not_found());
    }
    Ok(addrs.iter().all(|a| local(a.ip())))
}

/// A name lookup this long or longer is said in the trace, so a connection that took long is told
/// apart from its lookup: a name is looked up on this computer, or a tailnet's, in milliseconds.
const SLOW_LOOKUP: std::time::Duration = std::time::Duration::from_millis(250);

/// A name lookup under way, said in the trace when it took [`SLOW_LOOKUP`] or more, or when it was
/// given up before it ended, as when its connection's time ran out.
struct Lookup {
    host: String,
    began: std::time::Instant,
    ended: bool,
}

impl Drop for Lookup {
    fn drop(&mut self) {
        let took = self.began.elapsed().as_secs_f64();
        if !self.ended {
            crate::trace!("lookup {}: given up after {took:.3} s", self.host);
        } else if took >= SLOW_LOOKUP.as_secs_f64() {
            crate::trace!("lookup {}: took {took:.3} s", self.host);
        }
    }
}

/// The connection's own name lookup: the guard again, at connect time.
pub(crate) struct GuardedResolver {
    pub(crate) cfg: Arc<RwLock<Settings>>,
}

impl reqwest::dns::Resolve for GuardedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_ascii_lowercase();
        // A model host's name, or a search host's, may resolve into the private network: the call was
        // admitted to it by its exact host and port before the connection was made. So may the name a
        // test gave its stand-in for a public host, which the app as it is built never has.
        let model_host_name = self
            .cfg
            .read()
            .map(|c| {
                c.cfg
                    .model_hosts
                    .iter()
                    .chain(&c.search_hosts)
                    .any(|h| h.host == host)
                    || crate::stands_in_by_name(&c, &host)
            })
            .unwrap_or(false);
        Box::pin(async move {
            let not_found = |why: String| {
                let e = std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("{NOT_FOUND_MARKER} ({why})"),
                );
                Box::new(e) as Box<dyn std::error::Error + Send + Sync>
            };
            if under_invalid(&host) {
                return Err(not_found("a name under .invalid has none".into()));
            }
            let mut lookup = Lookup {
                host: host.clone(),
                began: std::time::Instant::now(),
                ended: false,
            };
            let found = tokio::net::lookup_host((host.as_str(), 0)).await;
            lookup.ended = true;
            drop(lookup);
            // Only the answer that the name has none is marked; a lookup that could not be made
            // just now goes on as the connection failure it is.
            let addrs: Vec<SocketAddr> = found
                .map_err(|e| {
                    if name_not_found(&e) {
                        not_found(e.to_string())
                    } else {
                        Box::new(e) as Box<dyn std::error::Error + Send + Sync>
                    }
                })?
                .collect();
            if addrs.is_empty() {
                return Err(not_found("no addresses".into()));
            }
            if !model_host_name && addrs.iter().any(|a| !is_public(a.ip())) {
                let refused =
                    std::io::Error::new(std::io::ErrorKind::PermissionDenied, REFUSED_MARKER);
                return Err(Box::new(refused) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Whether an address is on the public internet: not this machine, not a private network, not
/// link-local, not reserved.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let not_public = ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        // Shared address space 100.64.0.0/10: carrier NAT and tailnets.
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
        // Protocol assignments 192.0.0.0/24.
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        // Benchmarking 198.18.0.0/15.
        || (o[0] == 198 && (o[1] & 0xfe) == 18)
        // Reserved 240.0.0.0/4.
        || o[0] >= 240;
    !not_public
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let s = ip.segments();
    // IPv4-translated ::ffff:0:a.b.c.d (SIIT) embeds an IPv4 address: judge it as that address.
    if s[..4] == [0, 0, 0, 0] && s[4] == 0xffff && s[5] == 0 {
        let v4 = Ipv4Addr::new((s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8);
        return is_public_v4(v4);
    }
    // 6to4 embeds an IPv4 address: it must be public too.
    if s[0] == 0x2002 {
        let v4 = Ipv4Addr::new((s[1] >> 8) as u8, s[1] as u8, (s[2] >> 8) as u8, s[2] as u8);
        return is_public_v4(v4);
    }
    let not_public = ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Unique local fc00::/7, link-local fe80::/10, old site-local fec0::/10.
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        // Documentation 2001:db8::/32, Teredo 2001::/32, NAT64 64:ff9b::/96 and the local-use
        // NAT64 64:ff9b:1::/48 (both inside 64:ff9b::/32): the IPv4 address inside is unknown.
        || (s[0] == 0x2001 && (s[1] == 0x0db8 || s[1] == 0))
        || (s[0] == 0x64 && s[1] == 0xff9b)
        // IPv4-compatible ::a.b.c.d (deprecated).
        || s[..6] == [0, 0, 0, 0, 0, 0];
    !not_public
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn only_public_addresses_are_public() {
        for public in [
            "93.184.215.14",
            "1.1.1.1",
            "2606:4700:4700::1111",
            "::ffff:8.8.8.8",
            "::ffff:0:808:808",
        ] {
            assert!(is_public(ip(public)), "{public}");
        }
        for private in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.7",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "198.18.0.1",
            "192.0.2.1",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "2002:7f00:1::",
            "64:ff9b::a00:1",
            "2001:db8::1",
            "::ffff:0:7f00:1",
            "::ffff:0:a00:1",
            "64:ff9b:1::a00:1",
            "64:ff9b:1::808:808",
        ] {
            assert!(!is_public(ip(private)), "{private}");
        }
    }

    fn cfg(mode: Mode, hosts: &[&str]) -> EgressConfig {
        EgressConfig {
            mode,
            model_hosts: hosts.iter().map(|h| HostPort::parse(h).unwrap()).collect(),
        }
    }

    fn hp(s: &str) -> HostPort {
        HostPort::parse(s).unwrap()
    }

    #[test]
    fn offline_allows_only_a_model_call_to_a_model_host_on_this_machine() {
        let c = cfg(Mode::Offline, &["localhost:11434", "100.64.0.7:31434"]);
        assert_eq!(
            admit(&c, Purpose::ModelCall, &hp("localhost:11434")),
            Ok(Admission::ModelHost)
        );
        assert!(matches!(
            admit(&c, Purpose::ModelCall, &hp("100.64.0.7:31434")),
            Err(EgressError::BlockedByMode { .. })
        ));
        assert!(matches!(
            admit(&c, Purpose::UpdateCheck, &hp("example.org:443")),
            Err(EgressError::BlockedByMode { .. })
        ));
    }

    #[test]
    fn standard_allows_model_hosts_updates_and_downloads_but_not_the_web() {
        let c = cfg(Mode::Standard, &["100.64.0.7:31434"]);
        assert_eq!(
            admit(&c, Purpose::ModelCall, &hp("100.64.0.7:31434")),
            Ok(Admission::ModelHost)
        );
        // Exact host and port: another port on the same host is not a model host.
        assert!(matches!(
            admit(&c, Purpose::ModelCall, &hp("100.64.0.7:22")),
            Err(EgressError::NotAModelHost { .. })
        ));
        assert_eq!(
            admit(&c, Purpose::UpdateCheck, &hp("example.org:443")),
            Ok(Admission::NeedsPublic)
        );
        assert_eq!(
            admit(&c, Purpose::Download, &hp("example.org:443")),
            Ok(Admission::NeedsPublic)
        );
        for p in [Purpose::Search, Purpose::PageRead] {
            assert!(matches!(
                admit(&c, p, &hp("example.org:443")),
                Err(EgressError::BlockedByMode { .. })
            ));
        }
    }

    #[test]
    fn a_model_host_is_the_exception_for_model_calls_only() {
        let c = cfg(Mode::WebOn, &["localhost:11434"]);
        for p in [
            Purpose::PageRead,
            Purpose::Search,
            Purpose::Download,
            Purpose::UpdateCheck,
        ] {
            assert_eq!(
                admit(&c, p, &hp("localhost:11434")),
                Ok(Admission::NeedsPublic),
                "{p:?}"
            );
        }
        assert_eq!(
            admit(&c, Purpose::ModelCall, &hp("localhost:11434")),
            Ok(Admission::ModelHost)
        );
    }

    #[test]
    fn web_on_adds_search_and_page_reads() {
        let c = cfg(Mode::WebOn, &[]);
        for p in [Purpose::Search, Purpose::PageRead] {
            assert_eq!(
                admit(&c, p, &hp("example.org:443")),
                Ok(Admission::NeedsPublic)
            );
        }
        assert!(matches!(
            admit(&c, Purpose::ModelCall, &hp("example.org:443")),
            Err(EgressError::NotAModelHost { .. })
        ));
    }

    /// S079: a search host is admitted for a search under Web search on, by exact host and port, and for
    /// nothing else: a page read, a download or a model call to it is judged as to any other host, and no
    /// search reaches it under Standard or Offline.
    #[test]
    fn a_search_host_is_the_exception_for_a_search_under_web_search_on_only() {
        let hosts = [hp("100.64.0.9:8080")];
        let on = cfg(Mode::WebOn, &[]);
        assert_eq!(
            admit_among(&on, &hosts, Purpose::Search, &hp("100.64.0.9:8080")),
            Ok(Admission::SearchHost)
        );
        // Exact host and port: another port on the same host is judged as any other address.
        assert_eq!(
            admit_among(&on, &hosts, Purpose::Search, &hp("100.64.0.9:22")),
            Ok(Admission::NeedsPublic)
        );
        for p in [Purpose::PageRead, Purpose::Download, Purpose::UpdateCheck] {
            assert_eq!(
                admit_among(&on, &hosts, p, &hp("100.64.0.9:8080")),
                Ok(Admission::NeedsPublic),
                "{p:?}"
            );
        }
        assert!(matches!(
            admit_among(&on, &hosts, Purpose::ModelCall, &hp("100.64.0.9:8080")),
            Err(EgressError::NotAModelHost { .. })
        ));
        for mode in [Mode::Standard, Mode::Offline] {
            assert!(
                matches!(
                    admit_among(
                        &cfg(mode, &[]),
                        &hosts,
                        Purpose::Search,
                        &hp("100.64.0.9:8080")
                    ),
                    Err(EgressError::BlockedByMode { .. })
                ),
                "{mode:?}"
            );
        }
    }

    #[tokio::test]
    async fn private_resolution_needs_every_address_private() {
        for local in [
            "localhost:11434",
            "127.0.0.1:1",
            "100.64.0.7:31434",
            "[fd00::1]:80",
            "10.1.2.3:80",
        ] {
            assert_eq!(resolves_privately(&hp(local)).await, Ok(true), "{local}");
        }
        for public in ["8.8.8.8:11434", "[2606:4700:4700::1111]:80"] {
            assert_eq!(resolves_privately(&hp(public)).await, Ok(false), "{public}");
        }
        assert!(matches!(
            resolves_privately(&hp("no-such-host.invalid:80")).await,
            Err(EgressError::NotFound { .. })
        ));
    }

    #[test]
    fn a_name_under_invalid_is_known_to_have_no_address() {
        for missing in ["gone-1.invalid", "GONE.Invalid.", "invalid"] {
            assert!(under_invalid(missing), "{missing}");
        }
        for name in ["invalid.example.com", "notinvalid", "host.invalidated"] {
            assert!(!under_invalid(name), "{name}");
        }
    }

    #[test]
    fn only_a_no_such_name_answer_is_a_name_not_found() {
        use std::io::{Error, ErrorKind};
        let lookup =
            |detail: &str| Error::other(format!("failed to lookup address information: {detail}"));
        for missing in [
            "nodename nor servname provided, or not known",
            "Name or service not known",
            "No address associated with hostname",
            "Name does not resolve",
        ] {
            assert!(name_not_found(&lookup(missing)), "{missing}");
        }
        // A resolver that could not answer just now, or no network to ask on, is not a name not found.
        for passing in [
            "Temporary failure in name resolution",
            "temporary failure in name resolution",
            "Non-recoverable failure in name resolution",
        ] {
            assert!(!name_not_found(&lookup(passing)), "{passing}");
        }
        assert!(!name_not_found(&Error::new(
            ErrorKind::TimedOut,
            "timed out"
        )));
        if !cfg!(windows) {
            // EAI_SYSTEM carries the system's own error, such as the network being unreachable.
            assert!(!name_not_found(&Error::from_raw_os_error(51)));
        }
    }

    #[tokio::test]
    async fn a_private_literal_or_this_machine_is_refused_before_connecting() {
        for t in [
            "127.0.0.1:80",
            "169.254.169.254:80",
            "localhost:8080",
            "[::1]:80",
        ] {
            assert!(
                matches!(
                    check_public(&hp(t)).await,
                    Err(EgressError::PrivateAddress { .. })
                ),
                "{t}"
            );
        }
        assert!(check_public(&hp("93.184.215.14:443")).await.is_ok());
    }
}
