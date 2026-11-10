//! The app's own tailnet connection (S130, ADR 0068) as both composition roots use it: the node's keys
//! kept in the encrypted person's file, and the connection's state as the window and `harness` show it.
//! The connection itself, its time limits and its log entries are the gateway's (`cc_egress::tailnet`).

use crate::{App, Result};
use cc_egress::tailnet::{KeyStore, Library};
use cc_egress::{Tailnet, TailnetState, TailnetView};
use cc_store::PersonStore;
use serde::Serialize;
use std::sync::{Arc, Mutex};

/// The setting the node's keys are kept under in the person's file, as hex.
pub const NODE_KEYS: &str = "tailnet.node-keys";

/// What leaving says: the connection's own words say only that the app has not joined.
pub const LEFT: &str = "Left the tailnet: the app's own connection is stopped and its keys are deleted. \
This computer stays in your tailnet's list of machines until you remove it there.";

/// The node's keys in the person's file, on a connection of their own to it.
pub(crate) struct PersonKeys(Mutex<PersonStore>);

impl PersonKeys {
    pub(crate) fn new(person: PersonStore) -> Self {
        Self(Mutex::new(person))
    }

    fn with<T>(
        &self,
        f: impl FnOnce(&PersonStore) -> cc_store::Result<T>,
    ) -> std::result::Result<T, String> {
        let person = self.0.lock().unwrap_or_else(|p| p.into_inner());
        f(&person).map_err(|e| e.to_string())
    }
}

impl KeyStore for PersonKeys {
    fn load(&self) -> std::result::Result<Option<Vec<u8>>, String> {
        match self.with(|p| p.setting(NODE_KEYS))? {
            Some(kept) => hex::decode(kept)
                .map(Some)
                .map_err(|_| "the kept keys are not as they were written".to_string()),
            None => Ok(None),
        }
    }

    fn save(&self, keys: &[u8]) -> std::result::Result<(), String> {
        self.with(|p| p.set_setting(NODE_KEYS, &hex::encode(keys)))
    }

    fn forget(&self) -> std::result::Result<(), String> {
        self.with(|p| p.remove_setting(NODE_KEYS)).map(|_| ())
    }
}

/// The connection's state as the window's Model hosts tab and `harness tailnet status` show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TailnetReport {
    /// Whether this build can join a tailnet itself; where it cannot, nothing of it is offered.
    pub available: bool,
    /// Whether the app has joined a tailnet and not left it.
    pub joined: bool,
    /// `off`, `signing-in`, `on` or `unreachable`.
    pub state: &'static str,
    /// The state in plain words.
    pub words: String,
    /// On: the node's name on the tailnet and its address there.
    pub name: Option<String>,
    pub address: Option<String>,
    /// Signing in: the link to open on a device already signed in, and the same as a QR code, its
    /// rows from the top, `#` a dark module.
    pub link: Option<String>,
    pub code: Option<Vec<String>>,
}

impl From<TailnetView> for TailnetReport {
    fn from(view: TailnetView) -> Self {
        let mut report = Self {
            available: view.state != TailnetState::Unavailable,
            joined: view.joined,
            state: "off",
            words: view.words,
            name: None,
            address: None,
            link: None,
            code: None,
        };
        match view.state {
            TailnetState::Unavailable | TailnetState::Off => {}
            TailnetState::SigningIn { link, code } => {
                report.state = "signing-in";
                report.link = link;
                report.code = code;
            }
            TailnetState::On { name, address } => {
                report.state = "on";
                report.name = Some(name);
                report.address = Some(address.to_string());
            }
            TailnetState::Unreachable { .. } => report.state = "unreachable",
        }
        report
    }
}

impl App {
    /// The app's own connection to a tailnet: not started until the person joins, or, joined, until
    /// it is first needed. Twins share it.
    pub fn tailnet(&self) -> Tailnet {
        self.tailnet.clone()
    }

    /// The app with `library` as its tailnet library in place of this build's own, which has none
    /// without the `tailnet` feature: for tests, whose library is a stand-in. The connection made
    /// when the app opened is replaced, so this comes before anything joins.
    pub fn with_tailnet_library(mut self, library: Arc<dyn Library>) -> Result<Self> {
        self.tailnet = attach(&self.gateway, &self.person, Some(library))?;
        Ok(self)
    }
}

/// Gives the gateway its tailnet connection, with the node's keys in the person's file.
pub(crate) fn attach(
    gateway: &cc_egress::Gateway,
    person: &PersonStore,
    library: Option<Arc<dyn Library>>,
) -> Result<Tailnet> {
    let keys = Arc::new(PersonKeys::new(person.reopen()?));
    Ok(gateway.attach_tailnet(library, keys))
}
