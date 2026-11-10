//! Search engines with an API, reading pages, sources.
//!
//! Today: web search (S079) and reading a page (S080). [`Search`] asks the engines the person chose, each through the egress
//! gateway as a search, and gives their results merged; [`order`] has System One put them in order of
//! relevance to the task, never dropping one. The engines with an API or an open endpoint are
//! [`Engine::API`]; the scraped ones are listed, off and labelled, and this crate has no code that runs
//! them (ADR 0018). [`PageRead`] fetches one page through the gateway as a page read: one request at a
//! time to a host ([`Pace`]), after the host's `robots.txt` allows it ([`Robots`]). A scholarly reference a
//! text writes out is found by [`find`], which keeps names and a year alone apart as possible citations,
//! and checked against Crossref, then OpenAlex, by [`check`] (S083).
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Experience/Research-and-Web.md.

mod engines;
mod error;
mod key;
mod order;
mod pages;
mod references;
mod robots;
mod search;

pub use engines::{AT_YOUR_OWN_RISK, Endpoints, Engine, Engines, Listed, SearchResult};
pub use error::ResearchError;
#[cfg(any(test, feature = "test-support"))]
pub use key::MemoryKeys;
pub use key::{BRAVE_KEY, KeyStore, Secret, has_brave_key, set_brave_key};
pub use order::{LEVELS, ORDER_MAX, Ordered, order};
pub use pages::{
    PAGE_MAX_BYTES, Pace, Page, PageRead, ROBOTS_KEPT_SECS, Unread, page_address, page_host,
};
pub use references::{
    Checked, Fetched, Found, GatewayLookup, Lookup, NOT_VERIFIED, Reference, ReferenceEndpoints,
    Source, check, find, references_in,
};
pub use robots::Robots;
pub use search::{Search, Searched};

#[cfg(test)]
mod tests;
