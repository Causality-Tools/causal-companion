//! Reading one web page (S080): fetched through the egress gateway as a page read, one request at a
//! time to a host, after the host's `robots.txt` has been asked and allows it. A redirect is followed a
//! hop at a time, so the host it leads to is asked for its own `robots.txt` first and takes its own
//! turn; a `robots.txt` that redirects is followed the same way, each hop taking the turn of the host
//! it asks. What comes back is the page's bytes and what kind of file they are; reading them into text
//! and keeping them is the caller's.
//!
//! A page that is not read says why: its host asks automated readers to keep out, it wants a sign-in,
//! it answered with a refusal, it is larger than a page may be, or the gateway refused the call (the
//! egress mode, the SSRF guard). Nothing here sleeps or retries.

use crate::ResearchError;
use crate::robots::Robots;
use cc_egress::{EgressError, Gateway, MAX_REDIRECTS, OutboundRequest, PRODUCT, Purpose, Typed};
use futures_util::StreamExt;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// The largest page read, unless a reader is given another ([`PageRead::max_bytes`]).
pub const PAGE_MAX_BYTES: usize = 20 * 1024 * 1024;
/// The most of a `robots.txt` that is read: the standard asks for at least 500 KiB.
const ROBOTS_MAX_BYTES: usize = 500 * 1024;
/// How long a host's `robots.txt` is gone by before it is asked again: a day, as the standard advises.
pub const ROBOTS_KEPT_SECS: u64 = 24 * 60 * 60;

/// Why a page was not read, in the person's words after "because".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    /// The host's `robots.txt` asks automated readers not to read it.
    Robots { host: String },
    /// The host's `robots.txt` could not be read, so the page was left unread.
    RobotsUnread { host: String, why: String },
    /// The page wants a sign-in.
    SignIn { status: u16 },
    /// The host answered with something other than the page.
    Status { status: u16 },
    /// The page is larger than a page may be.
    TooLarge { limit_mb: usize },
    /// It sent the reader round more redirects than are followed.
    Redirects,
    /// It redirects to something that is not a web address.
    BadRedirect,
}

impl Unread {
    pub fn words(&self) -> String {
        match self {
            Unread::Robots { host } => {
                format!("{host}'s robots.txt asks automated readers not to read it")
            }
            Unread::RobotsUnread { host, why } => format!(
                "{host}'s robots.txt could not be read ({}), so the page was left unread",
                why.trim_end_matches('.')
            ),
            Unread::SignIn { status } => {
                format!("it asks for a sign-in (its host answered {status})")
            }
            Unread::Status { status: 429 } => {
                "its host is taking no more requests just now (it answered 429)".into()
            }
            Unread::Status { status } => format!("its host answered {status} in place of the page"),
            Unread::TooLarge { limit_mb } => {
                format!("it is larger than the {limit_mb} MB a page may be")
            }
            Unread::Redirects => {
                format!("it sent the reader round more than {MAX_REDIRECTS} redirects")
            }
            Unread::BadRedirect => "it redirects to something that is not a web address".into(),
        }
    }
}

/// A page as it came back: the address asked for, the address it was read at (another, after a
/// redirect), its host, what kind of file it is (`html`, `pdf`, `txt`, …, as a file's extension would
/// say) and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub asked: String,
    pub address: String,
    pub host: String,
    pub kind: String,
    pub body: Vec<u8>,
}

/// What a host asked of readers, and when it was asked.
struct Asked {
    at: u64,
    robots: Robots,
}

/// One host's place in the pace. Whoever holds its `turn` is the one request the host has: it is held
/// for one request and its answer, never while another host is waited for, so two reads can never
/// each hold the turn the other waits on. Whoever holds `asked` is the one asking what the host's
/// `robots.txt` says, kept there by origin, so however many reads wait the file is asked once.
#[derive(Default)]
struct HostTurn {
    turn: futures_util::lock::Mutex<()>,
    asked: futures_util::lock::Mutex<BTreeMap<String, Asked>>,
}

/// The pace page reads keep, shared by every read the app makes: one request at a time to a host, and
/// each host's `robots.txt` asked once a day at most.
#[derive(Default)]
pub struct Pace {
    hosts: Mutex<BTreeMap<String, Arc<HostTurn>>>,
}

impl Pace {
    pub fn new() -> Self {
        Self::default()
    }

    fn host(&self, host: &str) -> Arc<HostTurn> {
        self.hosts
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(host.to_string())
            .or_default()
            .clone()
    }
}

/// A page address as it is read and kept: an `http` or `https` address with a host and no sign-in in
/// it, its fragment dropped (a fragment names a place in the page, never another page).
pub fn page_address(address: &str) -> Result<String, ResearchError> {
    let mut url = typed_address(Typed::read(address), |address| ResearchError::NotAPage {
        address,
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ResearchError::NotAPage {
            address: Some(said_back(&url)),
        });
    }
    url.set_fragment(None);
    Ok(url.to_string())
}

/// An address as it was typed, read the url crate's way ([`Typed`]): the address, when it has a host
/// and no sign-in in it; else refused, with a sign-in as [`ResearchError::SignInInAddress`] saying the
/// address back without it, or none of it when an `@` stands after its host, and as no address with a
/// host by `not`, saying none of it back.
pub(crate) fn typed_address(
    typed: Typed,
    not: impl FnOnce(Option<String>) -> ResearchError,
) -> Result<url::Url, ResearchError> {
    match typed {
        Typed::Address(url) => Ok(url),
        Typed::SignIn(without) => Err(ResearchError::SignInInAddress {
            address: Some(said_back(&without)),
        }),
        Typed::AtAfterHost => Err(ResearchError::SignInInAddress { address: None }),
        Typed::NoHost => Err(not(None)),
    }
}

/// An address the url crate read, as a refusal says it back: cut at 200 characters.
pub(crate) fn said_back(url: &url::Url) -> String {
    url.as_str().chars().take(200).collect()
}

/// The host whose turn a request to `url` takes: its name, lower-cased, whatever the port.
fn turn_host(url: &url::Url) -> String {
    url.host_str().unwrap_or_default().to_ascii_lowercase()
}

/// A response header's value, by its name in any case.
fn header(headers: &[(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.clone())
}

/// The host of a page address, lower-cased, with its port when it is not the scheme's own.
pub fn page_host(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    })
}

/// A page read to make: the gateway it goes out through, the pace it keeps, the project it is recorded
/// against in the outbound log, the time now in seconds (the caller's clock, for how old a kept
/// `robots.txt` is) and the largest page read.
pub struct PageRead<'a> {
    pub gateway: &'a Gateway,
    pub pace: &'a Pace,
    pub project: Option<&'a str>,
    pub now: u64,
    pub max_bytes: usize,
}

impl PageRead<'_> {
    fn get(&self, url: &url::Url) -> OutboundRequest {
        OutboundRequest::get(url.to_string(), Purpose::PageRead)
            .for_project(self.project.map(str::to_string))
    }

    /// Reads the page at `address`. Each hop asks what its host's `robots.txt` allows (kept a day), then
    /// takes the host's turn and makes one request; a redirect is the next hop, to a host asked the same.
    pub async fn read(&self, address: &str) -> Result<Page, ResearchError> {
        let asked = page_address(address)?;
        let not_read = |why: Unread| ResearchError::NotRead {
            address: asked.clone(),
            why,
        };
        let mut url = url::Url::parse(&asked).map_err(|_| ResearchError::NotAPage {
            address: Some(asked.clone()),
        })?;
        for _ in 0..=MAX_REDIRECTS {
            let host = turn_host(&url);
            let place = self.pace.host(&host);
            let path = match url.query() {
                Some(q) => format!("{}?{q}", url.path()),
                None => url.path().to_string(),
            };
            let allowed = {
                let mut kept = place.asked.lock().await;
                let origin = url.origin().ascii_serialization();
                let fresh = kept
                    .get(&origin)
                    .is_some_and(|a| self.now.saturating_sub(a.at) < ROBOTS_KEPT_SECS);
                if !fresh {
                    let robots = self.robots(&url).await.map_err(|e| match e {
                        Err(refused) => ResearchError::Refused(refused),
                        Ok(why) => not_read(why),
                    })?;
                    kept.insert(
                        origin.clone(),
                        Asked {
                            at: self.now,
                            robots,
                        },
                    );
                }
                kept.get(&origin).is_some_and(|a| a.robots.allows(&path))
            };
            if !allowed {
                return Err(not_read(Unread::Robots {
                    host: page_host(url.as_str()).unwrap_or(host),
                }));
            }
            // The host's one request, from here to the last byte of its answer.
            let _turn = place.turn.lock().await;
            let mut resp = self
                .gateway
                .stream_one(self.get(&url))
                .await
                .map_err(ResearchError::Refused)?;
            if (300..400).contains(&resp.status)
                && let Some(location) = header(&resp.headers, "location")
            {
                let mut next = url
                    .join(&location)
                    .map_err(|_| not_read(Unread::BadRedirect))?;
                if !matches!(next.scheme(), "http" | "https") || next.host_str().is_none() {
                    return Err(not_read(Unread::BadRedirect));
                }
                next.set_fragment(None);
                url = next;
                continue;
            }
            match resp.status {
                200..300 => {}
                401 | 403 | 407 => {
                    return Err(not_read(Unread::SignIn {
                        status: resp.status,
                    }));
                }
                status => return Err(not_read(Unread::Status { status })),
            }
            let kind = kind_of(header(&resp.headers, "content-type").as_deref(), &url);
            let mut body = Vec::new();
            while let Some(chunk) = resp.next().await {
                body.extend_from_slice(&chunk.map_err(ResearchError::Refused)?);
                if body.len() > self.max_bytes {
                    return Err(not_read(Unread::TooLarge {
                        limit_mb: self.max_bytes.div_ceil(1024 * 1024),
                    }));
                }
            }
            return Ok(Page {
                asked,
                host: page_host(url.as_str()).unwrap_or(host),
                address: url.to_string(),
                kind,
                body,
            });
        }
        Err(not_read(Unread::Redirects))
    }

    /// What the `robots.txt` of `url`'s origin asks of this app's client. A redirect is followed a hop at
    /// a time, as a page's is, each hop taking the turn of the host it asks: a `robots.txt` kept at
    /// another host is that host's one request while it is asked. A file that is not there (any 4xx, or
    /// more redirects than are followed) asks nothing; one that could not be had (a 5xx, no answer, a
    /// redirect to something that is not a web address) leaves the page unread, as the standard has it.
    /// The gateway's own refusal (the egress mode, the guard, the log) is the read's.
    async fn robots(&self, url: &url::Url) -> Result<Robots, Result<Unread, EgressError>> {
        use cc_catalogue::Catalogued;
        let host = page_host(url.as_str()).unwrap_or_default();
        let unread = |why: String| {
            Ok(Unread::RobotsUnread {
                host: host.clone(),
                why,
            })
        };
        let mut at = url.join("/robots.txt").map_err(|e| unread(e.to_string()))?;
        for _ in 0..=MAX_REDIRECTS {
            let place = self.pace.host(&turn_host(&at));
            let _turn = place.turn.lock().await;
            let mut resp = match self.gateway.stream_one(self.get(&at)).await {
                Ok(resp) => resp,
                Err(
                    e @ (EgressError::Unreachable { .. }
                    | EgressError::TimedOut { .. }
                    | EgressError::Transfer { .. }
                    | EgressError::TooLarge { .. }),
                ) => return Err(unread(e.entry().message)),
                Err(refused) => return Err(Err(refused)),
            };
            if (300..400).contains(&resp.status)
                && let Some(location) = header(&resp.headers, "location")
            {
                match at.join(&location) {
                    Ok(next)
                        if matches!(next.scheme(), "http" | "https")
                            && next.host_str().is_some() =>
                    {
                        at = next;
                        continue;
                    }
                    _ => {
                        return Err(unread(
                            "it redirects to something that is not a web address".into(),
                        ));
                    }
                }
            }
            match resp.status {
                200..300 => {}
                400..500 => return Ok(Robots::default()),
                status => return Err(unread(format!("its host answered {status}"))),
            }
            let mut body = Vec::new();
            while body.len() < ROBOTS_MAX_BYTES
                && let Some(chunk) = resp.next().await
            {
                match chunk {
                    Ok(bytes) => body.extend_from_slice(&bytes),
                    Err(e) => return Err(unread(e.entry().message)),
                }
            }
            body.truncate(ROBOTS_MAX_BYTES);
            return Ok(Robots::read(&String::from_utf8_lossy(&body), PRODUCT));
        }
        // More redirects than are followed: as a file that is not there.
        Ok(Robots::default())
    }
}

/// What kind of file a page is, as an extension would say: by its content type, else by the extension
/// its address ends in, else a web page.
fn kind_of(content_type: Option<&str>, url: &url::Url) -> String {
    let ct = content_type
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let known = match ct.as_str() {
        "text/html" | "application/xhtml+xml" => Some("html"),
        "application/pdf" => Some("pdf"),
        "text/plain" => Some("txt"),
        "text/markdown" => Some("md"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some("docx"),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some("xlsx"),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some("pptx"),
        _ => None,
    };
    if let Some(kind) = known {
        return kind.to_string();
    }
    let extension = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .and_then(|last| last.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
        .filter(|e| !e.is_empty() && e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()));
    match extension {
        Some(e) => e,
        // Nothing says what it is: read as the web page an address most often is.
        None if ct.is_empty() => "html".into(),
        // A type the app has no reader for is named as it was sent.
        None => ct,
    }
}

#[cfg(test)]
mod tests;
