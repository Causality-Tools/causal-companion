//! The egress gateway: egress modes, the SSRF guard, the outbound log and the proxy for sandboxed code.
//! The only crate that opens a socket.
//!
//! Every call goes through [`Gateway::send`], [`Gateway::stream`] or [`Gateway::stream_one`], which in order:
//! 1. reads the address and finds its exact `host:port`;
//! 2. checks the egress mode allows a call of that [`Purpose`] there ([`guard::admit`]);
//! 3. for anything but a configured model host, or a configured search host reached to search,
//!    resolves the name and refuses any address that is not public ([`guard::check_public`]), and
//!    checks again inside the connection's own lookup;
//! 4. writes the decision to the [`OutboundLog`], refusing the call if it cannot;
//! 5. makes the call. A redirect (GET and HEAD only) goes back through steps 1 to 4, and once it leaves
//!    the scheme, host and port the call was sent to it carries no credential header: a host's API key
//!    or a search engine's goes only where the caller sent it. [`Gateway::stream_one`] makes one hop and
//!    hands a redirect back, for a caller that judges each hop itself before following it (a page read
//!    asks the next host's `robots.txt` first).
//!
//! A model host whose name this computer's own lookup does not find is reached through the app's own
//! tailnet connection ([`tailnet`], S130), when the app has joined one: the same five steps, the log
//! entry saying which way the call went. An `https` host is reached there over TLS, its certificate
//! checked as on the other way out; nothing of a call is written to such a host before that.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Security/Sensitivity-and-Egress.md.

mod error;
#[cfg(test)]
mod gateway_tests;
pub mod guard;
mod log;
pub mod tailnet;
#[cfg(test)]
mod tailnet_tests;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

pub use bytes::Bytes;
pub use error::EgressError;
pub use log::{
    BreakKind, Decision, GENESIS, JsonlFileSink, LogBreak, LogEntry, LogHistory, LogSink,
    MemorySink, OutboundLog, verify_chain, verify_chain_keyed,
};
pub use tailnet::{Tailnet, TailnetError, TailnetState, TailnetView};

use futures_util::{Stream, StreamExt};
use guard::Admission;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::task::{Context, Poll};
use std::time::Duration;

/// Redirects followed for GET and HEAD before giving up, each checked again.
pub const MAX_REDIRECTS: usize = 5;
/// The largest body [`Gateway::send`] reads, unless set otherwise ([`Gateway::set_body_limit`]).
pub const DEFAULT_BODY_LIMIT: u64 = 64 * 1024 * 1024;
/// The longest any one read may wait, for every call: a backstop under the per-purpose limits.
pub const READ_TIMEOUT: Duration = Duration::from_secs(600);
/// How long a connection may wait in the pool for its next call. Under the 5 s after which
/// SGLang's and vLLM's server (uvicorn) closes one, so no call goes out on a connection the host
/// is closing just then (S172).
pub const POOL_IDLE: Duration = Duration::from_secs(3);

/// The name the app's client gives itself, with its version, in every call's `User-Agent`: generic, with
/// nothing of the person or their computer. A `robots.txt` group that names it is the app's own.
pub const PRODUCT: &str = "causal-companion";

/// What may leave this computer. Ordered from narrowest to widest, so the narrower of two
/// settings (app, project, chat, task) is the smaller: `a.min(b)`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Nothing past this machine: only a model host on it.
    Offline,
    /// Configured model hosts, the update check and agreed downloads. The default.
    #[default]
    Standard,
    /// Standard, plus search engines and page reads.
    WebOn,
}

impl Mode {
    /// The name the person sees.
    pub fn words(self) -> &'static str {
        match self {
            Mode::Offline => "Offline",
            Mode::Standard => "Standard",
            Mode::WebOn => "Web search on",
        }
    }
}

/// Why a call is made: the mode decides by purpose, and the log records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Purpose {
    ModelCall,
    Search,
    PageRead,
    Download,
    UpdateCheck,
    /// The app's own tailnet connection starting, signing in or stopping ([`tailnet`]): entries in
    /// the log, never a call through the gateway.
    Tailnet,
}

impl Purpose {
    /// The longest a whole call of this purpose may take. A streamed model call has no total
    /// limit: the model-host port stops it when it falls silent.
    pub fn timeout(self) -> Duration {
        Duration::from_secs(match self {
            Purpose::ModelCall => 600,
            Purpose::Search | Purpose::UpdateCheck | Purpose::Tailnet => 30,
            Purpose::PageRead => 60,
            Purpose::Download => 3600,
        })
    }

    /// The purpose in plain words, as part of a sentence.
    pub fn words(self) -> &'static str {
        match self {
            Purpose::ModelCall => "a model call",
            Purpose::Search => "a web search",
            Purpose::PageRead => "reading a web page",
            Purpose::Download => "a download",
            Purpose::UpdateCheck => "the update check",
            Purpose::Tailnet => "the app's own Tailscale connection",
        }
    }
}

/// The HTTP methods the app uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Delete,
}

impl Method {
    fn to_reqwest(self) -> reqwest::Method {
        match self {
            Method::Get => reqwest::Method::GET,
            Method::Head => reqwest::Method::HEAD,
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Delete => reqwest::Method::DELETE,
        }
    }
}

/// An exact `host:port`. Hosts are kept in lower case, IPv6 without brackets.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HostPort {
    pub host: String,
    pub port: u16,
}

impl HostPort {
    pub fn new(host: impl AsRef<str>, port: u16) -> Self {
        let host = host
            .as_ref()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase();
        Self { host, port }
    }

    /// Reads `host:port`, or a URL such as `http://localhost:11434` (the scheme's port when none
    /// is given).
    pub fn parse(s: &str) -> Result<Self, EgressError> {
        if s.contains("://") {
            return Self::from_url(s);
        }
        Self::from_url(&format!("http://{s}"))
    }

    /// The exact `host:port` a URL reaches.
    pub fn from_url(url: &str) -> Result<Self, EgressError> {
        let parsed = parse_url(url)?;
        Self::of(&parsed)
    }

    fn of(url: &url::Url) -> Result<Self, EgressError> {
        let host = url.host_str().ok_or_else(|| EgressError::InvalidAddress {
            detail: "it has no host".into(),
        })?;
        let port = url
            .port_or_known_default()
            .ok_or_else(|| EgressError::InvalidAddress {
                detail: "it has no port".into(),
            })?;
        Ok(Self::new(host, port))
    }

    /// The address, when the host is written as one.
    pub fn ip(&self) -> Option<IpAddr> {
        self.host.parse().ok()
    }

    /// Whether the host is written as an address on a private network: RFC 1918, link-local,
    /// the shared space tailnets use (100.64.0.0/10), or IPv6 unique local and link-local.
    pub fn is_private_network(&self) -> bool {
        self.ip().is_some_and(guard::is_private_address)
    }

    /// Whether the host is this machine: `localhost`, a `.localhost` name or a loopback address.
    pub fn is_loopback(&self) -> bool {
        self.host == "localhost"
            || self.host.ends_with(".localhost")
            || self.ip().is_some_and(|ip| ip.is_loopback())
    }
}

impl fmt::Display for HostPort {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

/// An address as the person typed it, read the url crate's way (the way the gateway reads it), with
/// what of it may be said back when it is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Typed {
    /// It reads as an address with a host and no user name or password.
    Address(url::Url),
    /// It reads as an address with a host and a user name or password; the address here has them
    /// cleared, and is said back only as [`Typed::said_back`] gives it.
    SignIn(url::Url),
    /// It reads as no address with a host. None of it is ever said back: the url crate finds no
    /// sign-in to leave out, so any of it might be one.
    NoHost,
    /// Read as a base address ([`Typed::read_base`]), it reads as an address with a host and an `@`
    /// after the host, where a sign-in the standard reads as a host and a path leaves one. None of it
    /// is ever said back: the url crate reads no sign-in in it to leave out.
    AtAfterHost,
}

impl Typed {
    /// Reads `typed`, trimmed. One reading, for every caller that refuses an address in words, so
    /// none splits an address by hand and says back a password it misread.
    pub fn read(typed: &str) -> Self {
        let Ok(mut url) = url::Url::parse(typed.trim()) else {
            return Self::NoHost;
        };
        if url.host_str().is_none_or(str::is_empty) {
            return Self::NoHost;
        }
        if url.username().is_empty() && url.password().is_none() {
            return Self::Address(url);
        }
        // Neither fails on an address with a host.
        let _ = url.set_username("");
        let _ = url.set_password(None);
        Self::SignIn(url)
    }

    /// Reads `typed` as a base address, one others are added to (a model host's, a SearXNG
    /// instance's): as [`Typed::read`] reads it, and [`Typed::AtAfterHost`] when an `@` stands
    /// anywhere after its host. The standard ends a user name at `\ / ? #` and reads a port of digits
    /// or none as a port, so `http://CORP\me:s3cret@corp.example` reads as host `corp` and a path
    /// holding the password; a base address has no use for an `@` there. A page's address may hold
    /// one (`https://mastodon.social/@me`), so it is read with [`Typed::read`].
    pub fn read_base(typed: &str) -> Self {
        let read = Self::read(typed);
        match read {
            Self::Address(_) | Self::SignIn(_) if read.said_back().is_none() => Self::AtAfterHost,
            read => read,
        }
    }

    /// What of the address a refusal may say back: the address read, without any sign-in, unless an
    /// `@` stands anywhere after its host, where the standard may have read part of a sign-in as a
    /// path (`https://u@CORP\me:s3cret@intranet/` reads as `https://corp/me:s3cret@intranet/`); then,
    /// as for an address with no host, nothing. Every refusal in words names an address only as this
    /// gives it.
    pub fn said_back(&self) -> Option<&url::Url> {
        match self {
            Self::Address(url) | Self::SignIn(url)
                if !url[url::Position::BeforePath..].contains('@') =>
            {
                Some(url)
            }
            _ => None,
        }
    }
}

fn parse_url(url: &str) -> Result<url::Url, EgressError> {
    let parsed = url::Url::parse(url).map_err(|e| EgressError::InvalidAddress {
        detail: e.to_string(),
    })?;
    match parsed.scheme() {
        "http" | "https" => Ok(parsed),
        other => Err(EgressError::InvalidAddress {
            detail: format!("`{other}` addresses are not used"),
        }),
    }
}

/// The gateway's settings: the egress mode and the configured model hosts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressConfig {
    pub mode: Mode,
    /// Model hosts, by exact host and port: the one exception to "public addresses only".
    pub model_hosts: Vec<HostPort>,
}

/// The settings as the gateway holds them: its configuration, and beside it the search hosts the person
/// configured (a search engine they run themselves), each by exact host and port. A search host is the
/// exception to "public addresses only" for a search under "Web search on", and for nothing else.
#[derive(Debug, Clone, Default)]
pub(crate) struct Settings {
    pub(crate) cfg: EgressConfig,
    pub(crate) search_hosts: Vec<HostPort>,
    /// The model hosts the person has agreed may be sent Private material over plain HTTP through the
    /// app's own tailnet connection (S132), each by exact host and port.
    pub(crate) private_through_tailnet: Vec<HostPort>,
    /// Test support only: stand-in hosts on this machine that a test reads as public ones
    /// ([`testing`]). The field does not exist in the app as it is built.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) stand_ins: Vec<HostPort>,
}

/// One outbound call. Its `Debug` hides the value of a header that carries a credential: `Authorization`
/// (a host's API key) and `X-Subscription-Token` (a search engine's). Such a header is sent to the
/// scheme, host and port of `url` and to no other: a redirect that leaves them is followed without it.
#[derive(Clone, PartialEq, Eq)]
pub struct OutboundRequest {
    pub method: Method,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Empty for no body. Never logged: only its size and HMAC are.
    pub body: Vec<u8>,
    pub purpose: Purpose,
    /// The project the call is made for, recorded in the log.
    pub project: Option<String>,
    /// The call carries Private material. Over plain HTTP through the app's own tailnet connection
    /// such a call goes only to a host the person has agreed to that connection's warning for
    /// ([`Gateway::agree_private_through_tailnet`], S132); to any other it is refused, and logged so.
    pub private: bool,
}

impl fmt::Debug for OutboundRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(k, v)| {
                let shown = if is_secret_header(k) {
                    "(hidden)"
                } else {
                    v.as_str()
                };
                (k.as_str(), shown)
            })
            .collect();
        f.debug_struct("OutboundRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &headers)
            .field("body_len", &self.body.len())
            .field("purpose", &self.purpose)
            .field("project", &self.project)
            .field("private", &self.private)
            .finish()
    }
}

/// A header whose value is a credential: hidden from debug prints, marked sensitive on the wire, and
/// left off every hop of a redirect once it leaves the address the call was sent to.
fn is_secret_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("authorization") || name.eq_ignore_ascii_case("x-subscription-token")
}

impl OutboundRequest {
    /// A GET with no headers, for no project.
    pub fn get(url: impl Into<String>, purpose: Purpose) -> Self {
        Self {
            method: Method::Get,
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
            purpose,
            project: None,
            private: false,
        }
    }

    /// A POST of a JSON body, for no project.
    pub fn post_json(url: impl Into<String>, purpose: Purpose, body: &serde_json::Value) -> Self {
        Self {
            method: Method::Post,
            url: url.into(),
            headers: vec![("content-type".into(), "application/json".into())],
            body: serde_json::to_vec(body).unwrap_or_default(),
            purpose,
            project: None,
            private: false,
        }
    }

    /// The same call, recorded against a project.
    pub fn for_project(mut self, project: Option<String>) -> Self {
        self.project = project;
        self
    }

    /// The same call, carrying Private material or not ([`OutboundRequest::private`]).
    pub fn carrying_private(mut self, private: bool) -> Self {
        self.private = private;
        self
    }
}

/// A whole response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

impl OutboundResponse {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The body as text, with anything that is not UTF-8 replaced.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// The body chunks of a streamed response.
pub type ByteStream = Pin<Box<dyn Stream<Item = Result<Bytes, EgressError>> + Send + 'static>>;

/// A streamed response: its status and headers, and a [`Stream`] of body chunks.
pub struct StreamingResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    body: ByteStream,
}

impl StreamingResponse {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Reads the rest of the body.
    pub async fn collect(mut self) -> Result<Bytes, EgressError> {
        let mut all = Vec::new();
        while let Some(chunk) = self.body.next().await {
            all.extend_from_slice(&chunk?);
        }
        Ok(Bytes::from(all))
    }
}

impl Stream for StreamingResponse {
    type Item = Result<Bytes, EgressError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.get_mut().body.as_mut().poll_next(cx)
    }
}

/// A response as the gateway reads it, whichever way the call went out.
struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    /// The body's length, where the host said it.
    length: Option<u64>,
    body: ByteStream,
}

impl Answer {
    fn of(host: &HostPort, resp: reqwest::Response) -> Self {
        let status = resp.status().as_u16();
        let headers = headers_of(resp.headers());
        let length = resp.content_length();
        let host_words = host.to_string();
        let body = resp
            .bytes_stream()
            .map(move |r| r.map_err(|e| transfer(&host_words, &e)));
        Self {
            status,
            headers,
            length,
            body: Box::pin(body),
        }
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// The way a call goes out.
#[derive(Debug)]
enum Route {
    /// This computer's own network.
    Direct,
    /// The app's own tailnet connection, to a peer it found by the host's name.
    Tailnet(tailnet::Via),
}

/// What every call says it is.
const USER_AGENT: &str = concat!("causal-companion/", env!("CARGO_PKG_VERSION"));

/// Waits for `what` within `limit`, and no later than `deadline`; nothing when neither let it end.
async fn within<T>(
    limit: Duration,
    deadline: Option<tokio::time::Instant>,
    what: impl Future<Output = T>,
) -> Option<T> {
    let until = tokio::time::Instant::now() + limit;
    let until = deadline.map_or(until, |d| d.min(until));
    tokio::time::timeout_at(until, what).await.ok()
}

struct Inner {
    cfg: Arc<RwLock<Settings>>,
    log: OutboundLog,
    client: reqwest::Client,
    /// The client every POST model call goes out on, chats among them: none of its connections is
    /// kept, so each is opened for its call.
    unpooled: reqwest::Client,
    body_limit: AtomicU64,
    /// The app's own tailnet connection, when the composition root gave one; shared with every
    /// gateway over the same settings.
    tailnet: Arc<RwLock<Option<Tailnet>>>,
    /// How an `https` host is reached through that connection ([`tls_through`]), made when first
    /// needed; shared as the connection is.
    tailnet_tls: Arc<RwLock<Option<Arc<rustls::ClientConfig>>>>,
}

/// TLS for an `https` host reached through the app's own tailnet connection: on ring, the host's
/// certificate checked by this computer's own verifier, as reqwest checks it on the other way out,
/// and HTTP/1.1 asked for, the one protocol that way speaks.
fn tls_through() -> Result<Arc<rustls::ClientConfig>, EgressError> {
    use rustls_platform_verifier::BuilderVerifierExt;
    let setup = |e: rustls::Error| EgressError::Setup {
        detail: e.to_string(),
    };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(setup)?
        .with_platform_verifier()
        .map_err(setup)?
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(tls))
}

/// An HTTP client calls go out on, its lookups checked by the guard against `cfg`, keeping at most
/// `kept` idle connections to each host.
/// The longest the gateway waits for a connection to be made.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// What a host that gave no connection within [`CONNECT_TIMEOUT`] is said to have done (S319).
pub fn no_connection_words() -> String {
    format!("no connection within {} seconds", CONNECT_TIMEOUT.as_secs())
}

fn client_for(cfg: &Arc<RwLock<Settings>>, kept: usize) -> Result<reqwest::Client, EgressError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .dns_resolver(Arc::new(guard::GuardedResolver { cfg: cfg.clone() }))
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .pool_idle_timeout(POOL_IDLE)
        .pool_max_idle_per_host(kept)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| EgressError::Setup {
            detail: e.to_string(),
        })
}

/// The one way out. Clones share the configuration, the log and the connection pool.
#[derive(Clone)]
pub struct Gateway {
    inner: Arc<Inner>,
}

impl Gateway {
    pub fn new(config: EgressConfig, log: OutboundLog) -> Result<Self, EgressError> {
        // rustls on ring; installing it twice is harmless.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let cfg = Arc::new(RwLock::new(Settings {
            cfg: config,
            ..Settings::default()
        }));
        let client = client_for(&cfg, usize::MAX)?;
        let unpooled = client_for(&cfg, 0)?;
        Ok(Self {
            inner: Arc::new(Inner {
                cfg,
                log,
                client,
                unpooled,
                body_limit: AtomicU64::new(DEFAULT_BODY_LIMIT),
                tailnet: Arc::default(),
                tailnet_tls: Arc::default(),
            }),
        })
    }

    /// A gateway sharing this one's settings and log, its body limit this one's now, with connections of its
    /// own: for work on another thread's runtime (S015). A pooled connection is driven by the runtime that
    /// opened it, so a call on another runtime that took it up would wait whenever that runtime is idle.
    pub fn with_own_pool(&self) -> Result<Self, EgressError> {
        Ok(Self {
            inner: Arc::new(Inner {
                cfg: self.inner.cfg.clone(),
                log: self.inner.log.clone(),
                client: client_for(&self.inner.cfg, usize::MAX)?,
                unpooled: client_for(&self.inner.cfg, 0)?,
                body_limit: AtomicU64::new(self.inner.body_limit.load(Ordering::Relaxed)),
                tailnet: self.inner.tailnet.clone(),
                tailnet_tls: self.inner.tailnet_tls.clone(),
            }),
        })
    }

    /// The current settings.
    pub fn config(&self) -> EgressConfig {
        self.settings().cfg
    }

    fn settings(&self) -> Settings {
        self.inner.cfg.read().map(|c| c.clone()).unwrap_or_default()
    }

    /// Sets the egress mode. Offline stops the app's own tailnet connection, which never runs there.
    pub fn set_mode(&self, mode: Mode) {
        if let Ok(mut c) = self.inner.cfg.write() {
            c.cfg.mode = mode;
        }
        if mode == Mode::Offline
            && let Some(tailnet) = self.tailnet()
        {
            tailnet.stop_soon();
        }
    }

    /// Gives the gateway the app's own tailnet connection (S130), not yet started: `library` is what
    /// this build has ([`tailnet::library`]), `keys` where a node's keys are kept. A model host this
    /// computer's own lookup does not find is then reached through it, once the app has joined.
    pub fn attach_tailnet(
        &self,
        library: Option<Arc<dyn tailnet::Library>>,
        keys: Arc<dyn tailnet::KeyStore>,
    ) -> Tailnet {
        self.attach_tailnet_with(library, keys, tailnet::Limits::default())
    }

    /// [`Gateway::attach_tailnet`] with time limits of the caller's own, for tests.
    pub fn attach_tailnet_with(
        &self,
        library: Option<Arc<dyn tailnet::Library>>,
        keys: Arc<dyn tailnet::KeyStore>,
        limits: tailnet::Limits,
    ) -> Tailnet {
        let tailnet = Tailnet::new(
            library,
            keys,
            self.inner.cfg.clone(),
            self.inner.log.clone(),
            limits,
        );
        if let Ok(mut slot) = self.inner.tailnet.write() {
            *slot = Some(tailnet.clone());
        }
        tailnet
    }

    /// The app's own tailnet connection, when the gateway was given one.
    pub fn tailnet(&self) -> Option<Tailnet> {
        self.inner.tailnet.read().ok().and_then(|t| t.clone())
    }

    /// Allows a model host by its exact host and port.
    pub fn allow_model_host(&self, host: HostPort) {
        if let Ok(mut c) = self.inner.cfg.write()
            && !c.cfg.model_hosts.contains(&host)
        {
            c.cfg.model_hosts.push(host);
        }
    }

    /// Stops allowing a model host, and forgets the person's yes to Private material reaching it
    /// through the app's own tailnet connection.
    pub fn remove_model_host(&self, host: &HostPort) {
        if let Ok(mut c) = self.inner.cfg.write() {
            c.cfg.model_hosts.retain(|h| h != host);
            c.private_through_tailnet.retain(|h| h != host);
        }
    }

    /// Records the person's yes to the warning about the app's own tailnet connection for this model
    /// host (S132): Private material may go to it over plain HTTP through that connection, whose
    /// library is a preview with its encryption not independently checked. Without it such a call is
    /// refused. The composition root gives it from what the person's file keeps.
    pub fn agree_private_through_tailnet(&self, host: HostPort) {
        if let Ok(mut c) = self.inner.cfg.write()
            && !c.private_through_tailnet.contains(&host)
        {
            c.private_through_tailnet.push(host);
        }
    }

    /// Whether Private material is held from the model host at `url` just now (S132): a call to it
    /// would go out over plain HTTP through the app's own tailnet connection, and the person has not
    /// agreed to that for this host. Never for an `https` address, whose TLS the call keeps, or for
    /// a host this computer's own lookup finds, which is not reached through the connection.
    pub async fn holds_private_from(&self, url: &str) -> bool {
        let Ok(url) = parse_url(url) else {
            return false;
        };
        let Ok(target) = HostPort::of(&url) else {
            return false;
        };
        let settings = self.settings();
        url.scheme() == "http"
            && settings.cfg.model_hosts.contains(&target)
            && !settings.private_through_tailnet.contains(&target)
            && matches!(self.route(&target).await, Route::Tailnet(_))
    }

    /// Whether only the app's own tailnet connection finds this host (S131): the app has joined a
    /// tailnet, this computer's own lookup has no address for the name, and the connection has it as
    /// a peer. Never for an address or for this computer.
    pub async fn finds_through_tailnet(&self, target: &HostPort) -> bool {
        matches!(self.route(target).await, Route::Tailnet(_))
    }

    /// The search hosts the person configured, each by exact host and port.
    pub fn search_hosts(&self) -> Vec<HostPort> {
        self.settings().search_hosts
    }

    /// Sets the search hosts: a search engine the person runs themselves, reached by its exact host and
    /// port for a search under "Web search on" and for nothing else, like a model host for a model call.
    pub fn set_search_hosts(&self, hosts: Vec<HostPort>) {
        if let Ok(mut c) = self.inner.cfg.write() {
            c.search_hosts = hosts;
        }
    }

    pub fn log(&self) -> &OutboundLog {
        &self.inner.log
    }

    /// Makes a call and reads the whole response.
    /// The largest body [`Gateway::send`] reads; a larger one is refused, not cut.
    pub fn set_body_limit(&self, bytes: u64) {
        self.inner.body_limit.store(bytes, Ordering::Relaxed);
    }

    /// Makes a call and reads the whole response, within [`Purpose::timeout`] and the body limit.
    pub async fn send(&self, req: OutboundRequest) -> Result<OutboundResponse, EgressError> {
        let (host, mut answer) = self.execute(&req, false, true).await?;
        let limit = self.inner.body_limit.load(Ordering::Relaxed);
        let too_large = || EgressError::TooLarge {
            host: host.to_string(),
            limit_mb: limit.div_ceil(1024 * 1024),
        };
        if answer.length.is_some_and(|n| n > limit) {
            return Err(too_large());
        }
        let mut body = Vec::new();
        while let Some(chunk) = answer.body.next().await {
            let chunk = chunk?;
            if (body.len() + chunk.len()) as u64 > limit {
                return Err(too_large());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(OutboundResponse {
            status: answer.status,
            headers: answer.headers,
            body: Bytes::from(body),
        })
    }

    /// Makes a call and streams the response body.
    pub async fn stream(&self, req: OutboundRequest) -> Result<StreamingResponse, EgressError> {
        self.streamed(req, true).await
    }

    /// Makes one hop of a call and streams what it answered: a redirect comes back as it is, with its
    /// `Location` among the headers, and is not followed. For a caller that must judge each hop itself
    /// before it goes there; the hop it then makes is a call of its own, admitted and logged like any.
    pub async fn stream_one(&self, req: OutboundRequest) -> Result<StreamingResponse, EgressError> {
        self.streamed(req, false).await
    }

    async fn streamed(
        &self,
        req: OutboundRequest,
        follow: bool,
    ) -> Result<StreamingResponse, EgressError> {
        let (_, answer) = self.execute(&req, true, follow).await?;
        Ok(StreamingResponse {
            status: answer.status,
            headers: answer.headers,
            body: answer.body,
        })
    }

    /// The decision, the log entry and the call, following redirects through the guard again; with
    /// `follow` off, the first hop's answer is the call's, a redirect included.
    async fn execute(
        &self,
        req: &OutboundRequest,
        streaming: bool,
        follow: bool,
    ) -> Result<(HostPort, Answer), EgressError> {
        let mut url = parse_url(&req.url)?;
        // A credential header goes to the scheme, host and port the call was sent to and no other: once
        // a redirect leaves them it is left off, and stays off even if a later hop comes back.
        let sent_to = url.origin();
        let mut credentials = true;
        let mut hops = 0;
        loop {
            let target = HostPort::of(&url)?;
            credentials = credentials && url.origin() == sent_to;
            let resp = match self.admit_and_log(req, &url, &target).await? {
                Route::Direct => {
                    let resp = self
                        .perform(req, &url, &target, streaming, credentials)
                        .await?;
                    Answer::of(&target, resp)
                }
                Route::Tailnet(via) => {
                    self.perform_through(&via, req, &url, &target, streaming, credentials)
                        .await?
                }
            };
            let follows = follow
                && (300..400).contains(&resp.status)
                && matches!(req.method, Method::Get | Method::Head);
            let location = resp.header("location").map(str::to_string);
            match location {
                Some(loc) if follows => {
                    hops += 1;
                    if hops > MAX_REDIRECTS {
                        return Err(EgressError::TooManyRedirects {
                            host: target.to_string(),
                        });
                    }
                    url = url.join(&loc).map_err(|e| EgressError::InvalidAddress {
                        detail: e.to_string(),
                    })?;
                    if !matches!(url.scheme(), "http" | "https") {
                        return Err(EgressError::InvalidAddress {
                            detail: format!("a redirect to a `{}` address", url.scheme()),
                        });
                    }
                }
                _ => return Ok((target, resp)),
            }
        }
    }

    /// The way a model call goes out to a configured host. This computer's own lookup comes first:
    /// where it finds the host's name (the Tailscale app's MagicDNS here, or the network's), that
    /// way is used. A name it answers has no address is asked of the app's own tailnet connection,
    /// when the app has joined one.
    async fn route(&self, target: &HostPort) -> Route {
        let Some(tailnet) = self.tailnet() else {
            return Route::Direct;
        };
        if !tailnet.joined() || target.ip().is_some() || target.is_loopback() {
            return Route::Direct;
        }
        if !guard::no_such_name(target).await {
            return Route::Direct;
        }
        match tailnet.via(&target.host, target.port).await {
            Some(via) => Route::Tailnet(via),
            None => Route::Direct,
        }
    }

    async fn admit_and_log(
        &self,
        req: &OutboundRequest,
        url: &url::Url,
        target: &HostPort,
    ) -> Result<Route, EgressError> {
        let settings = self.settings();
        let decided =
            match guard::admit_among(&settings.cfg, &settings.search_hosts, req.purpose, target) {
                // A test's stand-in for a public host is taken as one; the app as built has none.
                Ok(Admission::NeedsPublic) if stands_in(&settings, target) => {
                    Ok(Admission::NeedsPublic)
                }
                Ok(Admission::NeedsPublic) => guard::check_public(target)
                    .await
                    .map(|_| Admission::NeedsPublic),
                other => other,
            };
        let route = match &decided {
            Ok(Admission::ModelHost) => self.route(target).await,
            _ => Route::Direct,
        };
        // Private material goes over plain HTTP through the app's own connection only to a host the
        // person has agreed to its warning for (S132): judged here, where the way out is decided, for
        // each call and each hop of a redirect.
        let decided = match decided {
            Ok(_)
                if req.private
                    && url.scheme() == "http"
                    && matches!(route, Route::Tailnet(_))
                    && !settings.private_through_tailnet.contains(target) =>
            {
                Err(EgressError::PrivateThroughPreview {
                    host: target.to_string(),
                })
            }
            other => other,
        };
        let draft = |decision, reason: String| log::Draft {
            project: req.project.clone(),
            purpose: req.purpose,
            method: req.method,
            host: target.to_string(),
            body: &req.body,
            decision,
            reason,
        };
        match decided {
            Ok(admission) => {
                let reason = match &route {
                    Route::Direct => admission.reason(),
                    Route::Tailnet(_) => tailnet::THROUGH,
                };
                self.inner
                    .log
                    .record(draft(Decision::Allowed, reason.into()))?;
                Ok(route)
            }
            Err(refusal) => {
                // A refusal that cannot be logged is reported as the log failure: the person
                // must hear that the record is broken.
                self.inner
                    .log
                    .record(draft(Decision::Blocked, refusal.entry_problem().into()))?;
                Err(refusal)
            }
        }
    }

    async fn perform(
        &self,
        req: &OutboundRequest,
        url: &url::Url,
        target: &HostPort,
        streaming: bool,
        credentials: bool,
    ) -> Result<reqwest::Response, EgressError> {
        // Every POST model call, chats among them, goes out on a connection opened for it, as on the
        // tailnet way out: a kept one the host closes just as a chat is written on it would leave the
        // chat unanswered by a healthy host. Only such a connection says a request was left unanswered.
        let fresh = req.purpose == Purpose::ModelCall && req.method == Method::Post;
        let client = if fresh {
            &self.inner.unpooled
        } else {
            &self.inner.client
        };
        let mut builder = client.request(req.method.to_reqwest(), url.clone());
        for (k, v) in req
            .headers
            .iter()
            .filter(|(k, _)| credentials || !is_secret_header(k))
        {
            builder = builder.header(k.as_str(), header_value(k, v)?);
        }
        if !req.body.is_empty() {
            builder = builder.body(req.body.clone());
        }
        if !(streaming && req.purpose == Purpose::ModelCall) {
            builder = builder.timeout(req.purpose.timeout());
        }
        builder.send().await.map_err(|e| {
            let host = target.to_string();
            // Without the address the call went to, which the person may be shown: the host is named.
            let e = e.without_url();
            let detail = chain(&e);
            if detail.contains(guard::REFUSED_MARKER) {
                EgressError::PrivateAddress { host }
            } else if detail.contains(guard::NOT_FOUND_MARKER) {
                EgressError::NotFound { host }
            } else if e.is_timeout() && e.is_connect() {
                // No connection was made in time: the host is not answering, and the person is told
                // how long the app waited (S319).
                EgressError::Unreachable {
                    host,
                    detail: no_connection_words(),
                }
            } else if e.is_timeout() {
                EgressError::TimedOut { host }
            } else if e.is_connect() {
                EgressError::Unreachable { host, detail }
            } else {
                EgressError::Transfer {
                    host,
                    detail,
                    unanswered: fresh && unanswered(&e),
                }
            }
        })
    }
}

impl Gateway {
    /// The TLS settings for an `https` host reached through the app's own tailnet connection.
    fn tailnet_tls(&self) -> Result<Arc<rustls::ClientConfig>, EgressError> {
        if let Some(tls) = self.inner.tailnet_tls.read().ok().and_then(|t| t.clone()) {
            return Ok(tls);
        }
        let tls = tls_through()?;
        if let Ok(mut slot) = self.inner.tailnet_tls.write() {
            *slot = Some(tls.clone());
        }
        Ok(tls)
    }

    /// Tests only: `https` hosts reached through the app's own tailnet connection are checked
    /// against `roots` alone, in place of this computer's own.
    #[cfg(test)]
    pub(crate) fn trust_only_through_tailnet(&self, roots: rustls::RootCertStore) {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring has the default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        if let Ok(mut slot) = self.inner.tailnet_tls.write() {
            *slot = Some(Arc::new(tls));
        }
    }

    /// TLS over a stream of the app's own tailnet connection, for an `https` host: the host is
    /// named to it and its certificate checked before anything of the call is written. Agreed on
    /// the connection's own thread, within the limit for opening a stream.
    async fn secure(
        &self,
        tailnet: &Tailnet,
        io: Box<dyn tailnet::Io>,
        target: &HostPort,
    ) -> Result<Box<dyn tailnet::Io>, EgressError> {
        let host = target.to_string();
        let name = rustls::pki_types::ServerName::try_from(target.host.clone()).map_err(|_| {
            EgressError::InvalidAddress {
                detail: "its host is not a name a certificate can be checked against".into(),
            }
        })?;
        let connector = tokio_rustls::TlsConnector::from(self.tailnet_tls()?);
        tailnet
            .on_own_thread(tailnet.limits().connect, async move {
                match connector.connect(name, io).await {
                    Ok(secured) => Ok(Box::new(secured) as Box<dyn tailnet::Io>),
                    Err(e) => Err(format!("TLS could not be agreed: {}", chain(&e))),
                }
            })
            .await
            .map_err(|(late, detail)| {
                if late {
                    EgressError::TimedOut { host }
                } else {
                    EgressError::Unreachable { host, detail }
                }
            })
    }

    /// Makes a call through the app's own tailnet connection: HTTP over the connection's stream to
    /// the peer, inside TLS when the host's address is `https`, under the app's own time limits,
    /// which the library's streams lack. Opening the stream has the connection's limit, each read
    /// its read limit, and a call that is not streamed its purpose's limit for the whole of it, as
    /// on the other way out.
    async fn perform_through(
        &self,
        via: &tailnet::Via,
        req: &OutboundRequest,
        url: &url::Url,
        target: &HostPort,
        streaming: bool,
        credentials: bool,
    ) -> Result<Answer, EgressError> {
        use http_body_util::BodyExt;
        let host = target.to_string();
        let Some(tailnet) = self.tailnet() else {
            return Err(EgressError::Setup {
                detail: "the app's own Tailscale connection is gone".into(),
            });
        };
        let limits = tailnet.limits();
        let deadline = (!(streaming && req.purpose == Purpose::ModelCall))
            .then(|| tokio::time::Instant::now() + req.purpose.timeout());
        let timed_out = || EgressError::TimedOut { host: host.clone() };
        let io = tailnet.open(via).await.map_err(|(late, detail)| {
            if late {
                timed_out()
            } else {
                EgressError::Unreachable {
                    host: host.clone(),
                    detail,
                }
            }
        })?;
        // Never plain HTTP to an `https` host: the library's own encryption is a preview's, and the
        // call carries the host's key.
        let io = match url.scheme() {
            "https" => self.secure(&tailnet, io, target).await?,
            _ => io,
        };
        let (mut sender, connection) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(io))
                .await
                .map_err(|e| EgressError::Unreachable {
                    host: host.clone(),
                    detail: chain(&e),
                })?;
        // The stream was opened on the connection's own thread, and is driven there.
        tailnet.spawn(async move {
            let _ = connection.await;
        });
        let mut path = url.path().to_string();
        if let Some(query) = url.query() {
            path.push('?');
            path.push_str(query);
        }
        let mut builder = hyper::Request::builder()
            .method(req.method.to_reqwest())
            .uri(path)
            .header("host", host.as_str())
            .header("user-agent", USER_AGENT)
            .header("accept", "*/*");
        for (k, v) in req
            .headers
            .iter()
            .filter(|(k, _)| credentials || !is_secret_header(k))
        {
            builder = builder.header(k.as_str(), header_value(k, v)?);
        }
        let request = builder
            .body(http_body_util::Full::new(Bytes::from(req.body.clone())))
            .map_err(|e| EgressError::Setup {
                detail: e.to_string(),
            })?;
        let transfer = |e: &hyper::Error| EgressError::Transfer {
            host: host.clone(),
            detail: chain(e),
            unanswered: unanswered(e),
        };
        let head = within(limits.read, deadline, sender.send_request(request))
            .await
            .ok_or_else(timed_out)?
            .map_err(|e| transfer(&e))?;
        let (parts, body) = head.into_parts();
        let length = parts
            .headers
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse().ok());
        let host_words = host.clone();
        // The sender is kept until the body ends: the stream closes with it.
        let body = futures_util::stream::unfold(Some((body, sender)), move |state| {
            let host = host_words.clone();
            async move {
                let (mut body, sender) = state?;
                loop {
                    match within(limits.read, deadline, body.frame()).await {
                        None => return Some((Err(EgressError::TimedOut { host }), None)),
                        Some(None) => return None,
                        Some(Some(Err(e))) => {
                            let broke = EgressError::Transfer {
                                host,
                                detail: chain(&e),
                                unanswered: false,
                            };
                            return Some((Err(broke), None));
                        }
                        Some(Some(Ok(frame))) => {
                            if let Ok(data) = frame.into_data() {
                                return Some((Ok(data), Some((body, sender))));
                            }
                        }
                    }
                }
            }
        });
        Ok(Answer {
            status: parts.status.as_u16(),
            headers: headers_of(&parts.headers),
            length,
            body: Box::pin(body),
        })
    }
}

/// A header's value as it goes on the wire, a credential marked so it is never printed.
fn header_value(name: &str, value: &str) -> Result<reqwest::header::HeaderValue, EgressError> {
    let mut value =
        reqwest::header::HeaderValue::from_str(value).map_err(|_| EgressError::Setup {
            detail: format!("the `{name}` header holds a character a header cannot"),
        })?;
    value.set_sensitive(is_secret_header(name));
    Ok(value)
}

/// Whether `target` is a test's stand-in for a public host: never, in the app as it is built.
#[cfg(any(test, feature = "test-support"))]
fn stands_in(settings: &Settings, target: &HostPort) -> bool {
    settings.stand_ins.contains(target)
}

#[cfg(not(any(test, feature = "test-support")))]
fn stands_in(_: &Settings, _: &HostPort) -> bool {
    false
}

/// Whether `host` is the name of a test's stand-in for a public host, which resolves to this machine:
/// never, in the app as it is built.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn stands_in_by_name(settings: &Settings, host: &str) -> bool {
    settings.stand_ins.iter().any(|h| h.host == host)
}

#[cfg(not(any(test, feature = "test-support")))]
pub(crate) fn stands_in_by_name(_: &Settings, _: &str) -> bool {
    false
}

impl EgressError {
    fn entry_problem(&self) -> &'static str {
        use cc_catalogue::Catalogued;
        self.entry().problem
    }
}

fn headers_of(headers: &reqwest::header::HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .map(|(k, v)| {
            (
                k.to_string(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect()
}

fn transfer(host: &impl ToString, e: &reqwest::Error) -> EgressError {
    if e.is_timeout() {
        EgressError::TimedOut {
            host: host.to_string(),
        }
    } else {
        EgressError::Transfer {
            host: host.to_string(),
            detail: chain(e),
            unanswered: false,
        }
    }
}

/// Whether a request that failed before its answer began failed because the connection was closed or
/// reset, by the error's kind anywhere in its sources: hyper's message cut short, or the connection
/// reset, aborted, broken or ended. Whether the host took the request first is not known. A reply that
/// is not HTTP is not that, and TLS that fails is a connection not made before it gets here.
fn unanswered(e: &(dyn std::error::Error + 'static)) -> bool {
    use std::io::ErrorKind;
    std::iter::successors(Some(e), |e| e.source()).any(|e| {
        e.downcast_ref::<hyper::Error>()
            .is_some_and(hyper::Error::is_incomplete_message)
            || e.downcast_ref::<std::io::Error>().is_some_and(|io| {
                matches!(
                    io.kind(),
                    ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::BrokenPipe
                        | ErrorKind::UnexpectedEof
                )
            })
    })
}

/// An error and its sources, joined.
fn chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        out.push_str(": ");
        out.push_str(&s.to_string());
        source = s.source();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_catalogue::Catalogued;

    #[test]
    fn the_narrower_mode_wins() {
        assert_eq!(Mode::WebOn.min(Mode::Offline), Mode::Offline);
        assert_eq!(Mode::Standard.min(Mode::WebOn), Mode::Standard);
        assert_eq!(Mode::default(), Mode::Standard);
    }

    /// A typed address is read once, the url crate's way: a sign-in in it, however it is written, is
    /// found and cleared from the only form said back, and what reads as no address with a host is
    /// never said back.
    #[test]
    fn a_typed_address_is_read_once_and_its_sign_in_is_never_kept() {
        for &(typed, host) in testing::SIGNED_IN_ADDRESSES {
            match (Typed::read(typed), host) {
                (Typed::SignIn(said), Some(host)) => {
                    assert_eq!(said.host_str(), Some(host), "{typed}");
                    assert!(!said.as_str().contains("cret"), "{typed}: {said}");
                    assert!(!said.as_str().contains('@'), "{typed}: {said}");
                }
                (Typed::NoHost, None) => {}
                (read, _) => panic!("{typed}: read as {read:?}"),
            }
        }
        assert_eq!(
            Typed::read(" https://Example.org/a?b#c "),
            Typed::Address(url::Url::parse("https://example.org/a?b#c").unwrap())
        );
        assert_eq!(Typed::read("not an address"), Typed::NoHost);
        assert_eq!(Typed::read("search.local:8080"), Typed::NoHost);
        assert_eq!(Typed::read("file:///etc/hosts"), Typed::NoHost);
    }

    /// A base address, one others are added to, is refused whole when an `@` stands after its host,
    /// where a sign-in the standard reads as a host and a path leaves one; a page's address is read as
    /// the standard reads it, an `@` in its path and all.
    #[test]
    fn a_base_address_with_an_at_after_its_host_is_never_said_back() {
        for &typed in testing::SIGNED_IN_PAST_HOST {
            assert_eq!(Typed::read_base(typed), Typed::AtAfterHost, "{typed}");
            assert!(matches!(Typed::read(typed), Typed::Address(_)), "{typed}");
        }
        for &(typed, _) in testing::SIGNED_IN_ADDRESSES {
            assert_eq!(Typed::read_base(typed), Typed::read(typed), "{typed}");
        }
        let page = "https://mastodon.social/@me";
        assert_eq!(Typed::read_base(page), Typed::AtAfterHost);
        assert_eq!(
            Typed::read(page),
            Typed::Address(url::Url::parse(page).unwrap())
        );
        assert_eq!(
            Typed::read_base("http://127.0.0.1:11434/v1"),
            Typed::Address(url::Url::parse("http://127.0.0.1:11434/v1").unwrap())
        );
    }

    /// Whatever an address is read as, no form of it with an `@` after its host is ever given to be
    /// said back, a page's among them; one without is given as read, without any sign-in.
    #[test]
    fn no_address_with_an_at_after_its_host_is_given_to_be_said_back() {
        for typed in testing::typed_addresses() {
            for read in [Typed::read(typed), Typed::read_base(typed)] {
                if let Some(said) = read.said_back() {
                    assert!(!said[url::Position::BeforePath..].contains('@'), "{typed}");
                    assert!(!said.as_str().contains("cret"), "{typed}: {said}");
                }
            }
        }
        for &typed in testing::PASSWORD_PAST_HOST {
            assert_eq!(Typed::read(typed).said_back(), None, "{typed}");
        }
        assert_eq!(Typed::read("https://mastodon.social/@me").said_back(), None);
        assert_eq!(
            Typed::read("https://sam:s3cret@example.org/a").said_back(),
            Some(&url::Url::parse("https://example.org/a").unwrap())
        );
    }

    #[test]
    fn host_ports_are_exact_and_normalised() {
        assert_eq!(
            HostPort::parse("http://LocalHost:11434/api").unwrap(),
            HostPort::new("localhost", 11434)
        );
        assert_eq!(HostPort::parse("https://example.org").unwrap().port, 443);
        assert_eq!(HostPort::parse("[::1]:80").unwrap().to_string(), "[::1]:80");
        assert!(HostPort::parse("[::1]:80").unwrap().is_loopback());
        assert!(matches!(
            HostPort::parse("ftp://example.org"),
            Err(EgressError::InvalidAddress { .. })
        ));
    }

    #[test]
    fn the_words_the_person_sees() {
        let e = EgressError::BlockedByMode {
            mode: Mode::Standard,
            purpose: Purpose::PageRead,
            host: "example.org:443".into(),
        };
        assert_eq!(e.entry().problem, "egress/blocked-by-mode");
        assert_eq!(
            e.to_string(),
            "Blocked: reading a web page to example.org:443 is not allowed while the app is set to Standard. \
             Turn on Web search for this chat if you want it to go out."
        );
        let e = EgressError::LogUnavailable {
            detail: "disk full".into(),
        };
        assert_eq!(
            e.to_string(),
            "Nothing was sent: the record of what leaves this computer could not be written (disk full). \
             Check there is free disk space and that the app's data folder can be written, then try again."
        );
        let e = EgressError::PrivateAddress {
            host: "10.0.0.5:80".into(),
        };
        assert!(
            e.to_string().starts_with(
                "Blocked: 10.0.0.5:80 points into this computer or your private network"
            )
        );
    }
}
