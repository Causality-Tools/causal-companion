//! The app's own connection to a tailnet (S130, ADR 0068): a node of the person's tailnet inside the
//! app, so a model host on it is reached with no Tailscale app on this computer.
//!
//! The library that makes the node (Tailscale's `tailscale` crate, a preview) sits behind the `tailnet`
//! feature and the [`Library`] trait. Without the feature there is no library: the connection is
//! [`TailnetState::Unavailable`] and nothing here ever starts. Everything else is always built, so the
//! tests hold it against a stand-in ([`crate::testing::StandInTailnet`]).
//!
//! What this module guards, which the library does not:
//! - **A time limit on every question and every stream** ([`Limits`]): the library's own calls wait
//!   without end while the network is down.
//! - **The node made again from its kept keys**, both when it has stopped and when it runs on with no
//!   control connection: found by asking it for its own node, which then fails, before each call.
//! - **A start that passes its limit is never dropped part way**, which could leave what the library
//!   had begun running with nothing to stop it by: it goes on, and a node it gives late is stopped.
//! - **Never in Offline**: it does not start, and a running one is stopped.
//! - **The outbound log**: its start, the sign-in and its stop are entries; a start that cannot be
//!   logged is refused.
//! - **The keys**: kept (through [`KeyStore`], the encrypted person's file) only once the node is
//!   signed in, and deleted only by [`Tailnet::leave`]: a joined node whose control server does not
//!   answer is unreachable, and one that must be signed in again waits for that, its keys kept. An
//!   auth key is handed to the library once and kept nowhere.
//!
//! The node lives on a thread and runtime of its own: the app's runtimes run only while a command
//! waits, and the node's tasks must go on between them.

#[cfg(feature = "tailnet")]
mod library;

use crate::log::{Decision, Draft};
use crate::{EgressError, Method, Mode, OutboundLog, Purpose, Settings};
use cc_catalogue::{Catalogued, Entry};
use std::fmt;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};

/// The log's reason for the connection starting.
pub const STARTED: &str = "the app's own Tailscale connection: start";
/// The log's reason for the node being signed in to the tailnet.
pub const SIGNED_IN: &str = "the app's own Tailscale connection: signed in";
/// The log's reason for the connection stopping.
pub const STOPPED: &str = "the app's own Tailscale connection: stop";
/// The log's reason for a model call that went out through the connection.
pub const THROUGH: &str = "configured model host, through the app's own Tailscale connection";

/// A future the library hands back.
pub type Fut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The stream a call travels on.
pub trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}

/// What the control server says of a node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    /// It is a node of the tailnet.
    SignedIn,
    /// It is not yet: the person signs it in at this link, on a device already signed in.
    SignInAt(String),
}

/// A node's own name and address on its tailnet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Own {
    pub name: String,
    pub address: IpAddr,
}

/// One running node of a tailnet, as the library gives it. An error is the library's own words.
pub trait Node: Send + Sync {
    /// Whether the control server knows the node. The library waits until that server answers.
    fn auth(&self) -> Fut<'_, Result<Auth, String>>;
    /// The node's own name and address. Fails while it has no control connection.
    fn own(&self) -> Fut<'_, Result<Own, String>>;
    /// A peer's address by its name; none when the tailnet has no such peer.
    fn peer<'a>(&'a self, name: &'a str) -> Fut<'a, Result<Option<IpAddr>, String>>;
    /// A TCP stream to a peer.
    fn connect(&self, to: SocketAddr) -> Fut<'_, Result<Box<dyn Io>, String>>;
    /// Stops the node.
    fn stop(&self) -> Fut<'_, ()>;
}

/// What a build with the `tailnet` feature brings: the library that makes nodes, and the QR code a
/// sign-in link is shown as.
pub trait Library: Send + Sync {
    /// The keys of a new node, as bytes to keep.
    fn new_keys(&self) -> Result<Vec<u8>, String>;
    /// Starts a node on `keys`. `auth_key` signs it in with no link; it is used here and not kept.
    fn start(
        &self,
        keys: Vec<u8>,
        auth_key: Option<String>,
    ) -> Fut<'static, Result<Arc<dyn Node>, String>>;
    /// The server every node signs in at and hears of its peers from, as `host:port`: what the
    /// outbound log names.
    fn control(&self) -> String;
    /// A link as a QR code: its rows from the top, `#` a dark module and `.` a light one.
    fn code(&self, link: &str) -> Option<Vec<String>>;
    /// The name the node asks the tailnet for, and why it is the bare one where this computer's name
    /// gave nothing usable (S320). The library names the node after this computer.
    fn node_name(&self) -> (String, Option<&'static str>) {
        (NODE_BASE.to_string(), None)
    }
}

/// The name every node of the app's starts from; alone, where this computer's name gives nothing usable.
pub const NODE_BASE: &str = "causal-companion";
/// The longest a name in a tailnet may be: one DNS label.
const NODE_NAME_MAX: usize = 63;

/// The name the app's node asks the tailnet for (S320): `causal-companion-` and this computer's name,
/// its first label lowered with every run of other characters one hyphen, cut to a DNS label, so a
/// team's Macs are told apart. `causal-companion` alone, with why, where the name gives nothing usable.
pub fn node_name_for(computer: Option<&str>) -> (String, Option<&'static str>) {
    let Some(computer) = computer else {
        return (
            NODE_BASE.to_string(),
            Some("this computer's name could not be read"),
        );
    };
    let first = computer.split('.').next().unwrap_or_default();
    let mut label = String::new();
    for c in first.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            label.push(c);
        } else if matches!(c, '\'' | '\u{2019}') {
            // "Ana's Mac" is anas-mac, not ana-s-mac.
        } else if !label.is_empty() && !label.ends_with('-') {
            label.push('-');
        }
    }
    let label = label.trim_end_matches('-');
    if label.is_empty() {
        return (
            NODE_BASE.to_string(),
            Some("this computer's name has no letters or digits a tailnet name can take"),
        );
    }
    let mut name = format!("{NODE_BASE}-{label}");
    name.truncate(NODE_NAME_MAX);
    (name.trim_end_matches('-').to_string(), None)
}

/// The library this build has: none without the `tailnet` feature.
pub fn library() -> Option<Arc<dyn Library>> {
    #[cfg(feature = "tailnet")]
    {
        Some(Arc::new(library::TailscaleRs))
    }
    #[cfg(not(feature = "tailnet"))]
    {
        None
    }
}

/// Where the node's keys are kept: the encrypted person's file, given by the composition root.
pub trait KeyStore: Send + Sync {
    fn load(&self) -> Result<Option<Vec<u8>>, String>;
    fn save(&self, keys: &[u8]) -> Result<(), String>;
    /// Deletes the keys; nothing kept is no error.
    fn forget(&self) -> Result<(), String>;
}

/// The app's own time limits on the library, which has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Starting a node: with no network the library waits without end.
    pub start: Duration,
    /// One question of a node: signed in, its own node, a peer.
    pub ask: Duration,
    /// Opening a stream to a peer.
    pub connect: Duration,
    /// Stopping a node before it is dropped.
    pub stop: Duration,
    /// Any one read of an answer: the library's streams carry no timeout or keep-alive.
    pub read: Duration,
    /// After a start failed, how long before the next is tried: calls made meanwhile fail at once.
    pub retry_after: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            start: Duration::from_secs(30),
            ask: Duration::from_secs(5),
            connect: Duration::from_secs(10),
            stop: Duration::from_secs(5),
            read: crate::READ_TIMEOUT,
            retry_after: Duration::from_secs(15),
        }
    }
}

/// The connection's state, as the person sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TailnetState {
    /// This build has no connection of its own (the `tailnet` feature is off).
    Unavailable,
    /// No node runs.
    Off,
    /// A node waits to be signed in: at this link, once the control server gave one, drawn as
    /// `code` ([`Library::code`]). A joined node is here when the tailnet asks for it to be signed
    /// in again; one whose control server does not answer is [`TailnetState::Unreachable`].
    SigningIn {
        link: Option<String>,
        code: Option<Vec<String>>,
    },
    /// A node of the tailnet, by this name at this address.
    On { name: String, address: IpAddr },
    /// Joined, and the tailnet cannot be reached just now.
    Unreachable { why: String },
}

/// The connection's state with whether the app has joined, in plain words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailnetView {
    pub state: TailnetState,
    /// Whether a node's keys are kept: the app joined a tailnet and has not left it.
    pub joined: bool,
    pub words: String,
}

/// Why the connection could not do what was asked. Each has its catalogue entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TailnetError {
    /// This build has no connection of its own.
    NotBuilt,
    /// The app is set to Offline, where the connection never starts.
    Offline,
    /// The tailnet could not be reached.
    Unreachable { detail: String },
    /// The node's keys could not be read, kept or deleted.
    Keys { detail: String },
    /// The start could not be written to the outbound log, so nothing started.
    Log(EgressError),
}

impl Catalogued for TailnetError {
    fn entry(&self) -> Entry {
        match self {
            Self::NotBuilt => Entry::new(
                "egress/tailnet-not-built",
                "This build of the app cannot join a tailnet itself.",
                "Start the Tailscale app on this computer to reach hosts on your tailnet.",
            ),
            Self::Offline => Entry::new(
                "egress/tailnet-offline",
                "Blocked: the app's own Tailscale connection never starts while the app is set to Offline.",
                "Switch to Standard or Web search on, then join again.",
            ),
            Self::Unreachable { detail } => Entry::new(
                "egress/tailnet-unreachable",
                format!("The tailnet could not be reached ({detail})."),
                "Check this computer's network connection and try again.",
            ),
            Self::Keys { detail } => Entry::new(
                "egress/tailnet-keys",
                format!(
                    "The keys of the app's own Tailscale connection could not be kept or read ({detail})."
                ),
                "Check the app's data folder can be written, then try again.",
            ),
            Self::Log(e) => e.entry(),
        }
    }
}

impl fmt::Display for TailnetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.entry().words())
    }
}

impl std::error::Error for TailnetError {}

/// A way to a peer through the connection: the node that carries it and the peer's tailnet address.
#[derive(Clone)]
pub(crate) struct Via {
    node: Arc<dyn Node>,
    pub(crate) to: SocketAddr,
}

impl fmt::Debug for Via {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Via({})", self.to)
    }
}

enum Live {
    Stopped,
    /// A node not yet seen signed in. `asked` is whether the person is signing it in (new keys, an
    /// auth key or a link shown), so the log says so when it is.
    SigningIn {
        node: Arc<dyn Node>,
        keys: Vec<u8>,
        link: Option<String>,
        asked: bool,
    },
    On {
        node: Arc<dyn Node>,
        own: Own,
    },
}

struct State {
    live: Live,
    /// Why the connection, joined, is not on.
    trouble: Option<String>,
    /// When a start last failed ([`Limits::retry_after`]).
    failed_at: Option<Instant>,
}

/// The connection's own thread: a runtime that runs on between the app's commands.
struct Runner {
    handle: tokio::runtime::Handle,
    /// Dropped with the connection: the thread's runtime then ends, and the node's tasks with it.
    _stop: tokio::sync::oneshot::Sender<()>,
}

impl Runner {
    fn start() -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let handle = rt.handle().clone();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        std::thread::Builder::new()
            .name("tailnet".into())
            .spawn(move || {
                rt.block_on(async {
                    let _ = stopped.await;
                });
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            handle,
            _stop: stop,
        })
    }
}

struct Inner {
    library: Option<Arc<dyn Library>>,
    keys: Arc<dyn KeyStore>,
    cfg: Arc<RwLock<Settings>>,
    log: OutboundLog,
    limits: Limits,
    state: tokio::sync::Mutex<State>,
    joined: AtomicBool,
    /// The state last seen, read without waiting for whatever the connection is doing.
    view: Mutex<TailnetView>,
    runner: OnceLock<Result<Runner, String>>,
}

/// The app's own connection to a tailnet. Clones share the one node.
#[derive(Clone)]
pub struct Tailnet {
    inner: Arc<Inner>,
}

/// Writes one of the connection's own entries to the outbound log, naming the control server.
fn entry(
    log: &OutboundLog,
    control: String,
    decision: Decision,
    reason: &str,
) -> Result<(), EgressError> {
    log.record(Draft {
        project: None,
        purpose: Purpose::Tailnet,
        method: Method::Post,
        host: control,
        body: &[],
        decision,
        reason: reason.into(),
    })
    .map(|_| ())
}

fn seconds(d: Duration) -> String {
    if d.subsec_millis() == 0 {
        format!("{} s", d.as_secs())
    } else {
        format!("{:.1} s", d.as_secs_f32())
    }
}

impl Inner {
    fn offline(&self) -> bool {
        self.cfg
            .read()
            .map(|c| c.cfg.mode == Mode::Offline)
            .unwrap_or(true)
    }

    fn record(&self, decision: Decision, reason: &str) -> Result<(), EgressError> {
        let control = self
            .library
            .as_ref()
            .map(|l| l.control())
            .unwrap_or_default();
        entry(&self.log, control, decision, reason)
    }

    fn runner(&self) -> Result<&Runner, String> {
        self.runner
            .get_or_init(Runner::start)
            .as_ref()
            .map_err(|e| format!("the connection's own thread could not start: {e}"))
    }

    /// Asks the library something on the connection's own thread, within `limit`.
    async fn within<T: Send + 'static>(
        &self,
        limit: Duration,
        what: &str,
        ask: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> Result<T, String> {
        let task = self
            .runner()?
            .handle
            .spawn(async move { tokio::time::timeout(limit, ask).await });
        match task.await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(format!("{what} took longer than {}", seconds(limit))),
            Err(_) => Err(format!("{what} stopped part way")),
        }
    }

    /// Starts a node on the connection's own thread, within the start limit. A start that passes the
    /// limit is not dropped part way: the library may by then have begun a node that nothing could
    /// stop. It goes on there instead, and a node it gives late is stopped at once, its stop logged.
    async fn start_within(
        &self,
        library: Arc<dyn Library>,
        keys: Vec<u8>,
        auth_key: Option<String>,
    ) -> Result<Arc<dyn Node>, String> {
        let (limit, stop_within) = (self.limits.start, self.limits.stop);
        let (log, control) = (self.log.clone(), library.control());
        let task = self.runner()?.handle.spawn(async move {
            let mut starting = library.start(keys, auth_key);
            match tokio::time::timeout(limit, &mut starting).await {
                Ok(started) => Some(started),
                Err(_) => {
                    tokio::spawn(async move {
                        if let Ok(node) = starting.await {
                            let _ = entry(&log, control, Decision::Allowed, STOPPED);
                            let _ = tokio::time::timeout(stop_within, node.stop()).await;
                        }
                    });
                    None
                }
            }
        });
        match task.await {
            Ok(Some(started)) => started,
            Ok(None) => Err(format!(
                "starting the connection took longer than {}",
                seconds(limit)
            )),
            Err(_) => Err("starting the connection stopped part way".into()),
        }
    }

    fn view_of(&self, st: &State) -> TailnetView {
        let joined = self.joined.load(Ordering::SeqCst);
        let (state, words) = match (&self.library, &st.live) {
            (None, _) => (
                TailnetState::Unavailable,
                "This build of the app cannot join a tailnet itself. Hosts on a tailnet are reached \
                 through the Tailscale app on this computer."
                    .to_string(),
            ),
            (Some(lib), Live::On { own, .. }) => (
                TailnetState::On {
                    name: own.name.clone(),
                    address: own.address,
                },
                match lib.node_name() {
                    (_, Some(why)) => format!(
                        "On, as {} at {}. It is named {NODE_BASE} alone: {why}.",
                        own.name, own.address
                    ),
                    (_, None) => format!("On, as {} at {}.", own.name, own.address),
                },
            ),
            (Some(lib), Live::SigningIn { link, .. }) => match link {
                Some(link) => (
                    TailnetState::SigningIn {
                        link: Some(link.clone()),
                        code: lib.code(link),
                    },
                    if joined {
                        "The tailnet asks for this computer to be signed in again: open the link, or \
                         scan the code, on a device already signed in to Tailscale. The app never \
                         asks for your password. Its keys are kept until you leave."
                    } else {
                        "Signing in: open the link, or scan the code, on a device already signed in to \
                         Tailscale. The app never asks for your password."
                    }
                    .to_string(),
                ),
                None => (
                    TailnetState::SigningIn {
                        link: None,
                        code: None,
                    },
                    match &st.trouble {
                        Some(why) => {
                            format!("Signing in: waiting for Tailscale's server to answer ({why}).")
                        }
                        None => "Signing in: waiting for Tailscale's server to answer.".to_string(),
                    },
                ),
            },
            (Some(_), Live::Stopped) if joined && self.offline() => (
                TailnetState::Off,
                "Joined, and off while the app is set to Offline.".to_string(),
            ),
            (Some(_), Live::Stopped) => match (&st.trouble, joined) {
                (Some(why), true) => (
                    TailnetState::Unreachable { why: why.clone() },
                    format!(
                        "The tailnet cannot be reached just now ({why}). The app tries again when it is next needed."
                    ),
                ),
                (Some(why), false) => (
                    TailnetState::Unreachable { why: why.clone() },
                    format!(
                        "The tailnet could not be reached ({why}), so the app has not joined. Check this computer's network connection and join again."
                    ),
                ),
                (None, true) => (
                    TailnetState::Off,
                    "Joined; the connection starts when it is first needed.".to_string(),
                ),
                (None, false) => (
                    TailnetState::Off,
                    "Not joined. Hosts on a tailnet are reached through the Tailscale app on this \
                     computer, while it runs."
                        .to_string(),
                ),
            },
        };
        TailnetView {
            state,
            joined,
            words,
        }
    }

    /// Keeps what the state now is for [`Tailnet::status`], and returns it.
    fn seen(&self, st: &State) -> TailnetView {
        let view = self.view_of(st);
        if let Ok(mut kept) = self.view.lock() {
            *kept = view.clone();
        }
        view
    }

    /// Stops the node, if one runs, and says so in the log.
    async fn stop_node(&self, st: &mut State) {
        match std::mem::replace(&mut st.live, Live::Stopped) {
            Live::Stopped => {}
            Live::SigningIn { node, .. } | Live::On { node, .. } => self.stop_this(node).await,
        }
    }

    /// Stops a node, the stop logged first.
    async fn stop_this(&self, node: Arc<dyn Node>) {
        // Stopping sends nothing the person has not seen logged: a log that cannot be written
        // never keeps a node running.
        let _ = self.record(Decision::Allowed, STOPPED);
        let _ = self
            .within(self.limits.stop, "stopping the connection", async move {
                node.stop().await;
                Ok(())
            })
            .await;
    }

    /// Starts a node on `keys`, the start logged first; then sees whether it is signed in.
    async fn start_node(
        &self,
        st: &mut State,
        keys: Vec<u8>,
        auth_key: Option<String>,
        asked: bool,
    ) -> Result<(), TailnetError> {
        let Some(library) = self.library.clone() else {
            return Err(TailnetError::NotBuilt);
        };
        if self.offline() {
            let refusal = TailnetError::Offline;
            self.record(Decision::Blocked, refusal.entry().problem)
                .map_err(TailnetError::Log)?;
            return Err(refusal);
        }
        self.record(Decision::Allowed, STARTED)
            .map_err(TailnetError::Log)?;
        let asked = asked || auth_key.is_some();
        let started = self.start_within(library, keys.clone(), auth_key).await;
        match started {
            Ok(node) => {
                st.trouble = None;
                st.failed_at = None;
                st.live = Live::SigningIn {
                    node,
                    keys,
                    link: None,
                    asked,
                };
                self.see_sign_in(st).await
            }
            Err(detail) => {
                st.trouble = Some(detail.clone());
                st.failed_at = Some(Instant::now());
                Err(TailnetError::Unreachable { detail })
            }
        }
    }

    /// Asks a node not yet seen signed in whether it now is. Signed in, its keys are kept and it is on.
    async fn see_sign_in(&self, st: &mut State) -> Result<(), TailnetError> {
        let Live::SigningIn { node, .. } = &st.live else {
            return Ok(());
        };
        let asking = node.clone();
        let auth = self
            .within(self.limits.ask, "Tailscale's server", async move {
                asking.auth().await
            })
            .await;
        match auth {
            Ok(Auth::SignInAt(at)) => {
                st.trouble = None;
                if let Live::SigningIn { link, asked, .. } = &mut st.live {
                    *link = Some(at);
                    *asked = true;
                }
                Ok(())
            }
            // No answer, from a node of the tailnet already (its keys are kept): the tailnet cannot
            // be reached, as when its start fails. It is stopped, its keys kept, and made again when
            // next needed; nobody is signing in, so nothing here may be given up as a sign-in.
            Err(detail) if self.joined.load(Ordering::SeqCst) => {
                self.stop_node(st).await;
                st.trouble = Some(detail.clone());
                st.failed_at = Some(Instant::now());
                Err(TailnetError::Unreachable { detail })
            }
            // No answer yet to a new sign-in: the next look asks again, and the state says what is
            // waited for.
            Err(why) => {
                st.trouble = Some(why);
                Ok(())
            }
            Ok(Auth::SignedIn) => {
                st.trouble = None;
                let Live::SigningIn {
                    node, keys, asked, ..
                } = std::mem::replace(&mut st.live, Live::Stopped)
                else {
                    return Ok(());
                };
                if let Err(detail) = self.keys.save(&keys) {
                    self.stop_this(node).await;
                    return Err(TailnetError::Keys { detail });
                }
                self.joined.store(true, Ordering::SeqCst);
                if asked {
                    let _ = self.record(Decision::Allowed, SIGNED_IN);
                }
                // The node's own details arrive with the tailnet's first map, a moment after it is
                // signed in: asked for until they come, within the limit.
                let (asking, limit) = (node.clone(), self.limits.ask);
                let own = self
                    .within(limit, "this computer's own details", async move {
                        loop {
                            match asking.own().await {
                                Ok(own) => return Ok(own),
                                Err(_) => tokio::time::sleep(limit / 20).await,
                            }
                        }
                    })
                    .await;
                match own {
                    Ok(own) => {
                        st.live = Live::On { node, own };
                        Ok(())
                    }
                    Err(detail) => {
                        self.stop_this(node).await;
                        st.trouble = Some(detail.clone());
                        st.failed_at = Some(Instant::now());
                        Err(TailnetError::Unreachable { detail })
                    }
                }
            }
        }
    }

    /// Starts the node from its kept keys, unless a start failed a moment ago.
    async fn start_from_kept(&self, st: &mut State) {
        if st
            .failed_at
            .is_some_and(|at| at.elapsed() < self.limits.retry_after)
        {
            return;
        }
        match self.keys.load() {
            Ok(Some(keys)) => {
                let _ = self.start_node(st, keys, None, false).await;
            }
            Ok(None) => self.joined.store(false, Ordering::SeqCst),
            Err(detail) => st.trouble = Some(detail),
        }
    }

    /// Brings the connection to where it should be: off in Offline, a joined one started, a sign-in
    /// looked at again, and a node that has stopped or lost its control connection made again from
    /// its kept keys.
    async fn refresh(&self, st: &mut State) {
        if self.library.is_none() {
            return;
        }
        if self.offline() {
            self.stop_node(st).await;
            return;
        }
        match &st.live {
            Live::Stopped => {
                if self.joined.load(Ordering::SeqCst) {
                    self.start_from_kept(st).await;
                }
            }
            Live::SigningIn { .. } => {
                let _ = self.see_sign_in(st).await;
            }
            Live::On { node, .. } => {
                let asking = node.clone();
                let own = self
                    .within(self.limits.ask, "this computer's own details", async move {
                        asking.own().await
                    })
                    .await;
                match own {
                    Ok(now) => {
                        if let Live::On { own, .. } = &mut st.live {
                            *own = now;
                        }
                    }
                    Err(_) => {
                        self.stop_node(st).await;
                        self.start_from_kept(st).await;
                    }
                }
            }
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if !matches!(self.state.get_mut().live, Live::Stopped) {
            let _ = self.record(Decision::Allowed, STOPPED);
        }
    }
}

impl Tailnet {
    /// A connection not yet started, over the gateway's settings and log.
    pub(crate) fn new(
        library: Option<Arc<dyn Library>>,
        keys: Arc<dyn KeyStore>,
        cfg: Arc<RwLock<Settings>>,
        log: OutboundLog,
        limits: Limits,
    ) -> Self {
        // Keys that cannot be read now are read again at the first start, which says why.
        let joined = library.is_some() && !matches!(keys.load(), Ok(None));
        let inner = Inner {
            library,
            keys,
            cfg,
            log,
            limits,
            state: tokio::sync::Mutex::new(State {
                live: Live::Stopped,
                trouble: None,
                failed_at: None,
            }),
            joined: AtomicBool::new(joined),
            view: Mutex::new(TailnetView {
                state: TailnetState::Off,
                joined,
                words: String::new(),
            }),
            runner: OnceLock::new(),
        };
        let view = inner.view_of(&State {
            live: Live::Stopped,
            trouble: None,
            failed_at: None,
        });
        if let Ok(mut kept) = inner.view.lock() {
            *kept = view;
        }
        Self {
            inner: Arc::new(inner),
        }
    }

    /// Whether this build can join a tailnet itself.
    pub fn available(&self) -> bool {
        self.inner.library.is_some()
    }

    /// Whether the app has joined a tailnet and not left it: a node's keys are kept.
    pub fn joined(&self) -> bool {
        self.inner.joined.load(Ordering::SeqCst)
    }

    /// The state last seen, without waiting for whatever the connection is doing.
    pub fn status(&self) -> TailnetView {
        self.inner
            .view
            .lock()
            .map(|v| v.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    /// Brings the connection to where it should be and says its state: a joined one is started, a
    /// sign-in looked at again, a node that has stopped or lost its control connection made again.
    pub async fn refresh(&self) -> TailnetView {
        let mut st = self.inner.state.lock().await;
        self.inner.refresh(&mut st).await;
        self.inner.seen(&st)
    }

    /// Joins a tailnet: with no `auth_key`, the state then carries the link to sign in at; with
    /// one, the node is signed in by it. The key goes to the library once and is kept nowhere.
    /// Already joined, the connection is started from its kept keys: unreachable when its control
    /// server does not answer, and signing in, still joined, when the tailnet asks for it again.
    pub async fn join(&self, auth_key: Option<String>) -> Result<TailnetView, TailnetError> {
        let Some(library) = self.inner.library.clone() else {
            return Err(TailnetError::NotBuilt);
        };
        let mut st = self.inner.state.lock().await;
        if self.inner.offline() {
            // Never in Offline: a node still running there is stopped, and the join refused below.
            self.inner.stop_node(&mut st).await;
        }
        let joining = match &st.live {
            Live::On { .. } => Ok(()),
            Live::SigningIn { .. } if auth_key.is_none() => self.inner.see_sign_in(&mut st).await,
            _ => {
                // A sign-in by link is given up for the auth key now pasted.
                self.inner.stop_node(&mut st).await;
                let kept = self
                    .inner
                    .keys
                    .load()
                    .map_err(|detail| TailnetError::Keys { detail });
                match kept {
                    Err(e) => Err(e),
                    Ok(Some(keys)) => self.inner.start_node(&mut st, keys, auth_key, false).await,
                    Ok(None) => match library.new_keys() {
                        Ok(keys) => self.inner.start_node(&mut st, keys, auth_key, true).await,
                        Err(detail) => Err(TailnetError::Unreachable { detail }),
                    },
                }
            }
        };
        let view = self.inner.seen(&st);
        joining.map(|()| view)
    }

    /// Leaves the tailnet: stops the connection and deletes the node's keys.
    pub async fn leave(&self) -> Result<TailnetView, TailnetError> {
        let mut st = self.inner.state.lock().await;
        self.inner.stop_node(&mut st).await;
        st.trouble = None;
        st.failed_at = None;
        let forgotten = self
            .inner
            .keys
            .forget()
            .map_err(|detail| TailnetError::Keys { detail });
        if forgotten.is_ok() {
            self.inner.joined.store(false, Ordering::SeqCst);
        }
        let view = self.inner.seen(&st);
        forgotten.map(|()| view)
    }

    /// Stops the connection, its keys kept: it starts again when next needed. A sign-in not yet
    /// made is given up by it, with nothing kept to delete.
    pub async fn stop(&self) -> TailnetView {
        let mut st = self.inner.state.lock().await;
        self.inner.stop_node(&mut st).await;
        self.inner.seen(&st)
    }

    /// Stops the connection without waiting, on its own thread: when the app is set to Offline.
    pub(crate) fn stop_soon(&self) {
        let Some(Ok(runner)) = self.inner.runner.get() else {
            return;
        };
        let this = self.clone();
        runner.handle.spawn(async move {
            this.stop().await;
        });
    }

    /// The way to a peer by its name, when the app has joined and the tailnet has such a peer. The
    /// node is first asked for its own details, and made again from its kept keys if that fails.
    pub(crate) async fn via(&self, name: &str, port: u16) -> Option<Via> {
        if !self.available() || !self.joined() {
            return None;
        }
        let node = {
            let mut st = self.inner.state.lock().await;
            self.inner.refresh(&mut st).await;
            self.inner.seen(&st);
            match &st.live {
                Live::On { node, .. } => node.clone(),
                _ => return None,
            }
        };
        let (asking, name) = (node.clone(), name.to_string());
        let ip = self
            .inner
            .within(
                self.inner.limits.ask,
                "finding the computer on the tailnet",
                async move { asking.peer(&name).await },
            )
            .await
            .ok()??;
        Some(Via {
            node,
            to: SocketAddr::new(ip, port),
        })
    }

    /// Opens a stream to a peer, within the connect limit; an error is whether it timed out, and why.
    pub(crate) async fn open(&self, via: &Via) -> Result<Box<dyn Io>, (bool, String)> {
        let (node, to) = (via.node.clone(), via.to);
        self.on_own_thread(
            self.inner.limits.connect,
            async move { node.connect(to).await },
        )
        .await
    }

    /// Does a step of opening a stream on the connection's own thread, where its streams are driven,
    /// within `limit`; an error is whether it timed out, and why.
    pub(crate) async fn on_own_thread<T: Send + 'static>(
        &self,
        limit: Duration,
        step: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> Result<T, (bool, String)> {
        let task = self
            .inner
            .runner()
            .map_err(|e| (false, e))?
            .handle
            .spawn(async move { tokio::time::timeout(limit, step).await });
        match task.await {
            Ok(Ok(Ok(done))) => Ok(done),
            Ok(Ok(Err(why))) => Err((false, why)),
            Ok(Err(_)) => Err((true, format!("no connection within {}", seconds(limit)))),
            Err(_) => Err((false, "the connection stopped part way".into())),
        }
    }

    /// Runs a stream's own task on the connection's thread, where the stream was opened.
    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        if let Ok(runner) = self.inner.runner() {
            runner.handle.spawn(task);
        }
    }

    pub(crate) fn limits(&self) -> Limits {
        self.inner.limits
    }
}
