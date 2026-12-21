//! Fast or Deep, each project's own (S485): how its folder is mapped, and so how its questions read
//! it. Fast is the map of arc F1 (ADR 0153): a card for each document, System One's labels, topics,
//! the graph and the living Wiki, with depth at question time. Deep reads every document in depth
//! as the map did before arc F1. The choice is the person's, saved for the project; a project with
//! none takes the app's `deep-map` lever, off unless an eval or a test turns it on. A change steers
//! the next map and the next question, and reads nothing again of itself: the next update adds the
//! other way's work to what is there.

use crate::{App, Result};
use cc_store::PersonStore;

/// The person's setting that keeps a project's choice, by the project's id.
const MAP_MODE: &str = "map-mode";

fn key(project: &str) -> String {
    format!("{MAP_MODE}.{project}")
}

/// Whether the person chose Deep for `project` (S485): `None` where they have not chosen.
pub fn chosen_deep_in(person: &PersonStore, project: &str) -> Result<Option<bool>> {
    Ok(match person.setting(&key(project))?.as_deref() {
        Some("deep") => Some(true),
        Some("fast") => Some(false),
        _ => None,
    })
}

/// Keeps the person's choice of Fast or Deep for `project` (S485), for its next map and question.
pub fn choose_deep_in(person: &PersonStore, project: &str, deep: bool) -> Result<()> {
    let mode = if deep { "deep" } else { "fast" };
    person.set_setting(&key(project), mode)?;
    Ok(())
}

impl App {
    /// Whether `project` is mapped Deep (S485): the person's choice for it, else the app's
    /// `deep-map` lever.
    pub fn maps_deep(&self, project: &str) -> Result<bool> {
        Ok(chosen_deep_in(self.person(), project)?.unwrap_or(self.levers().deep_map))
    }

    /// Keeps the person's choice of Fast or Deep for `project` (S485).
    pub fn set_maps_deep(&self, project: &str, deep: bool) -> Result<()> {
        choose_deep_in(self.person(), project, deep)
    }
}
