//! Every way an outbound call can fail, each with its catalogue entry.

use crate::{Mode, Purpose};
use cc_catalogue::{Catalogued, Entry};
use std::fmt;

/// Why the gateway refused or could not complete a call. The words the person sees come from
/// [`Catalogued::entry`]; `Display` shows the same words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgressError {
    /// The address could not be read as a web address.
    InvalidAddress { detail: String },
    /// The egress mode does not allow this kind of call.
    BlockedByMode {
        mode: Mode,
        purpose: Purpose,
        host: String,
    },
    /// A model call to a host that is not a configured model host.
    NotAModelHost { host: String },
    /// The address points into this computer or the private network.
    PrivateAddress { host: String },
    /// The host's name could not be looked up.
    NotFound { host: String },
    /// The outbound log could not be written, so the call was not made.
    LogUnavailable { detail: String },
    /// The connection could not be made.
    Unreachable { host: String, detail: String },
    /// The host took too long to answer.
    TimedOut { host: String },
    /// The connection broke while sending or receiving. `unanswered` when a connection opened for the
    /// request was closed or reset before any reply, by the error's kind: the host may or may not have
    /// taken the request, so it is not sent again. A short model call answered whole that met this on a
    /// kept connection was sent once more already, on a connection opened for it.
    Transfer {
        host: String,
        detail: String,
        unanswered: bool,
    },
    /// The host sent the call round too many redirects.
    TooManyRedirects { host: String },
    /// The answer was larger than the gateway reads.
    TooLarge { host: String, limit_mb: u64 },
    /// The connection machinery could not be set up.
    Setup { detail: String },
    /// A call carrying Private material to a host reached over plain HTTP through the app's own
    /// tailnet connection, before the person agreed to that connection's warning for the host (S132).
    PrivateThroughPreview { host: String },
}

impl Catalogued for EgressError {
    fn entry(&self) -> Entry {
        match self {
            Self::InvalidAddress { detail } => Entry::new(
                "egress/invalid-address",
                format!("That is not a web address the app can use ({detail})."),
                "Check the address and try again.",
            ),
            Self::BlockedByMode {
                mode,
                purpose,
                host,
            } => Entry::new(
                "egress/blocked-by-mode",
                format!(
                    "Blocked: {} to {host} is not allowed while the app is set to {}.",
                    purpose.words(),
                    mode.words()
                ),
                match mode {
                    Mode::Offline => {
                        "Switch to Standard or Web search on if you want it to go out."
                    }
                    Mode::Standard => "Turn on Web search for this chat if you want it to go out.",
                    Mode::WebOn => "Nothing more can be allowed for this kind of call.",
                },
            ),
            Self::NotAModelHost { host } => Entry::new(
                "egress/not-a-model-host",
                format!("Blocked: {host} is not one of your model hosts."),
                "Add it as a model host first if you trust it.",
            ),
            Self::PrivateAddress { host } => Entry::new(
                "egress/private-address",
                format!(
                    "Blocked: {host} points into this computer or your private network, and only your model hosts may be reached there."
                ),
                "If it is a model host, add it with its exact address and port.",
            ),
            Self::NotFound { host } => Entry::new(
                "egress/not-found",
                format!("The address {host} could not be found."),
                "Check the spelling and your network connection.",
            ),
            Self::LogUnavailable { detail } => Entry::new(
                "egress/log-unavailable",
                format!(
                    "Nothing was sent: the record of what leaves this computer could not be written ({detail})."
                ),
                "Check there is free disk space and that the app's data folder can be written, then try again.",
            ),
            Self::Unreachable { host, .. } => Entry::new(
                "egress/unreachable",
                format!("{host} is not answering."),
                "Check it is running and that this computer can reach it.",
            ),
            Self::TimedOut { host } => Entry::new(
                "egress/timed-out",
                format!("{host} took too long to answer."),
                "Try again in a moment.",
            ),
            Self::Transfer { host, .. } => Entry::new(
                "egress/transfer",
                format!("The connection to {host} broke part way through."),
                "Try again; if it keeps happening, check the network.",
            ),
            Self::TooLarge { host, limit_mb } => Entry::new(
                "egress/too-large",
                format!("The answer from {host} is larger than {limit_mb} MB, so it was not read."),
                "If it should be that large, raise the limit for this kind of call and try again.",
            ),
            Self::TooManyRedirects { host } => Entry::new(
                "egress/too-many-redirects",
                format!("{host} sent the request round too many redirects."),
                "Try the final address directly.",
            ),
            Self::Setup { detail } => Entry::new(
                "egress/setup",
                format!("The app could not set up its network connection ({detail})."),
                "Restart the app; if it keeps happening, report it.",
            ),
            Self::PrivateThroughPreview { host } => Entry::new(
                "egress/private-through-preview",
                format!(
                    "Blocked: {host} is reached over plain HTTP through the app's own Tailscale connection, and you have not \
                     agreed to send Private projects that way. The library that makes that connection is a preview whose \
                     encryption has not been independently checked."
                ),
                "In Model hosts, read the warning on that host and say yes if you accept it; or start the Tailscale app on \
                 this computer, or put the host behind HTTPS.",
            ),
        }
    }
}

impl fmt::Display for EgressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.entry().words())
    }
}

impl std::error::Error for EgressError {}
