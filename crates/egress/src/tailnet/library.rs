//! Tailscale's own Rust library (`tailscale`, a preview) behind [`super::Library`], and the QR code a
//! sign-in link is shown as: the one file that names either, built only with the `tailnet` feature.

use super::{Auth, Fut, Io, Library, Node, Own};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tailscale::{AuthState, Config, Device};
use tokio::sync::RwLock;

/// The name the node asks the tailnet for, and the client the library reports to the control server.
const NODE_NAME: &str = "causal-companion";

/// How long the library may take to stop a node gracefully before it is killed.
const SHUTDOWN: Duration = Duration::from_secs(3);

pub(super) struct TailscaleRs;

/// A running node. The library stops a node by value, so `stop` takes it out.
struct Running {
    device: RwLock<Option<Device>>,
}

const STOPPED: &str = "the connection has stopped";

impl Library for TailscaleRs {
    fn new_keys(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(&Config::default().key_state).map_err(|e| e.to_string())
    }

    fn start(
        &self,
        keys: Vec<u8>,
        auth_key: Option<String>,
    ) -> Fut<'static, Result<Arc<dyn Node>, String>> {
        Box::pin(async move {
            // The library's TLS helper brings a second rustls provider (AWS-LC) with no switch for
            // ring; with two, its control task panics unless one is chosen first, as the gateway does.
            let _ = rustls::crypto::ring::default_provider().install_default();
            let config = Config {
                key_state: serde_json::from_slice(&keys)
                    .map_err(|e| format!("the kept keys could not be read: {e}"))?,
                requested_hostname: Some(NODE_NAME.into()),
                client_name: Some(NODE_NAME.into()),
                ..Config::default()
            };
            let device = Device::new(&config, auth_key)
                .await
                .map_err(|e| e.to_string())?;
            Ok(Arc::new(Running {
                device: RwLock::new(Some(device)),
            }) as Arc<dyn Node>)
        })
    }

    fn control(&self) -> String {
        static CONTROL: OnceLock<String> = OnceLock::new();
        CONTROL
            .get_or_init(|| {
                let url = Config::default().control_server_url;
                format!(
                    "{}:{}",
                    url.host_str().unwrap_or_default(),
                    url.port_or_known_default().unwrap_or(443)
                )
            })
            .clone()
    }

    fn code(&self, link: &str) -> Option<Vec<String>> {
        let code = qrcode::QrCode::new(link.as_bytes()).ok()?;
        let width = code.width();
        let dark: Vec<bool> = code
            .to_colors()
            .into_iter()
            .map(|c| c == qrcode::Color::Dark)
            .collect();
        Some(
            dark.chunks(width)
                .map(|row| row.iter().map(|d| if *d { '#' } else { '.' }).collect())
                .collect(),
        )
    }
}

impl Node for Running {
    fn auth(&self) -> Fut<'_, Result<Auth, String>> {
        Box::pin(async move {
            let device = self.device.read().await;
            let device = device.as_ref().ok_or(STOPPED)?;
            match device.is_authorized().await.map_err(|e| e.to_string())? {
                AuthState::Authorized => Ok(Auth::SignedIn),
                AuthState::NotAuthorized(link) => Ok(Auth::SignInAt(link.to_string())),
            }
        })
    }

    fn own(&self) -> Fut<'_, Result<Own, String>> {
        Box::pin(async move {
            let device = self.device.read().await;
            let device = device.as_ref().ok_or(STOPPED)?;
            let me = device.self_node().await.map_err(|e| e.to_string())?;
            Ok(Own {
                name: me.hostname,
                address: IpAddr::V4(me.tailnet_address.ipv4.addr()),
            })
        })
    }

    fn peer<'a>(&'a self, name: &'a str) -> Fut<'a, Result<Option<IpAddr>, String>> {
        Box::pin(async move {
            let device = self.device.read().await;
            let device = device.as_ref().ok_or(STOPPED)?;
            let peer = device.peer_by_name(name).await.map_err(|e| e.to_string())?;
            Ok(peer.map(|p| IpAddr::V4(p.tailnet_address.ipv4.addr())))
        })
    }

    fn connect(&self, to: SocketAddr) -> Fut<'_, Result<Box<dyn Io>, String>> {
        Box::pin(async move {
            let device = self.device.read().await;
            let device = device.as_ref().ok_or(STOPPED)?;
            let stream = device.tcp_connect(to).await.map_err(|e| e.to_string())?;
            Ok(Box::new(stream) as Box<dyn Io>)
        })
    }

    fn stop(&self) -> Fut<'_, ()> {
        Box::pin(async move {
            if let Some(device) = self.device.write().await.take() {
                device.shutdown(Some(SHUTDOWN)).await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_nodes_keys_are_bytes_the_library_reads_back() {
        let keys = TailscaleRs.new_keys().unwrap();
        let read: tailscale::keys::PersistState = serde_json::from_slice(&keys).unwrap();
        // Kept and read again, they are the same keys: the same node after a restart.
        assert_eq!(serde_json::to_vec(&read).unwrap(), keys);
        assert_ne!(
            TailscaleRs.new_keys().unwrap(),
            keys,
            "each join makes its own"
        );
    }

    #[test]
    fn the_log_names_tailscales_own_control_server() {
        assert_eq!(TailscaleRs.control(), "controlplane.tailscale.com:443");
    }

    #[test]
    fn a_sign_in_link_is_drawn_as_a_square_code_with_its_three_finders() {
        let rows = TailscaleRs
            .code("https://login.tailscale.com/a/1a2b3c4d5e6f")
            .unwrap();
        let n = rows.len();
        // A QR code is 21 modules a side and four more for each version above the first.
        assert!(n >= 21 && (n - 21).is_multiple_of(4), "{n} modules a side");
        assert!(rows.iter().all(|r| r.len() == n), "square");
        // A finder: a dark 7 by 7 ring around a dark 3 by 3 centre, in three corners and not the fourth.
        let finder = |top: usize, left: usize| {
            (0..7).all(|i| {
                let row = &rows[top + i].as_bytes()[left..left + 7];
                let want: &[u8; 7] = match i {
                    0 | 6 => b"#######",
                    1 | 5 => b"#.....#",
                    _ => b"#.###.#",
                };
                row == want
            })
        };
        assert!(finder(0, 0) && finder(0, n - 7) && finder(n - 7, 0));
        assert!(!finder(n - 7, n - 7));
        assert_ne!(
            TailscaleRs.code("https://login.tailscale.com/a/other"),
            Some(rows)
        );
    }
}
