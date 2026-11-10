//! Search engines with an API, reading pages, sources.
//!
//! Today: web search (S079). [`Search`] asks the engines the person chose, each through the egress
//! gateway as a search, and gives their results merged; [`order`] has System One put them in order of
//! relevance to the task, never dropping one. The engines with an API or an open endpoint are
//! [`Engine::API`]; the scraped ones are listed, off and labelled, and this crate has no code that runs
//! them (ADR 0018).
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Experience/Research-and-Web.md.

mod engines;
mod error;
mod key;
mod order;
mod search;

pub use engines::{AT_YOUR_OWN_RISK, Endpoints, Engine, Engines, Listed, SearchResult};
pub use error::ResearchError;
pub use key::{BRAVE_KEY, has_brave_key, set_brave_key};
pub use order::{LEVELS, ORDER_MAX, Ordered, order};
pub use search::{Search, Searched};

#[cfg(test)]
mod tests;
