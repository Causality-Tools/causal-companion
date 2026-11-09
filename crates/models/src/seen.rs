//! When each host last answered, in this run of the app (S014): a host that stops answering is named with
//! when it was last seen.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

static ANSWERED: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());

/// The host answered just now, whatever it said.
pub(crate) fn answered(host: &str) {
    ANSWERED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(host.to_string(), Instant::now());
}

/// How many seconds ago the host last answered, if it has in this run of the app.
pub(crate) fn ago(host: &str) -> Option<u64> {
    ANSWERED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(host)
        .map(|at| at.elapsed().as_secs())
}

/// "under a minute ago", "4 minutes ago", "2 hours ago".
pub(crate) fn words(secs: u64) -> String {
    let count = |n: u64, what: &str| {
        if n == 1 {
            format!("1 {what} ago")
        } else {
            format!("{n} {what}s ago")
        }
    };
    match secs {
        0..60 => "under a minute ago".to_string(),
        60..3600 => count(secs / 60, "minute"),
        _ => count(secs / 3600, "hour"),
    }
}
