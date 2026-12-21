//! Fast or Deep, each project's own (S485): how its folder is mapped, and so how its questions read
//! it. Fast is the map of arc F1 (ADR 0153): a card for each document, System One's labels, topics,
//! the graph and the living Wiki, with depth at question time. Deep reads every document in depth
//! as the map did before arc F1. The choice is the person's, saved for the project; a project with
//! none takes the app's `deep-map` lever, off unless an eval or a test turns it on. A change steers
//! the next map and reads nothing again of itself: the next update adds the other way's work to what
//! is there. Questions follow the way the project was last mapped to its end, kept as each map ends
//! unstopped, so a choice changes no answer until a map has run it. An eval's arm maps and reads as
//! its levers say.

use crate::{App, Result};
use cc_store::PersonStore;

/// The person's setting that keeps a project's choice, by the project's id.
const MAP_MODE: &str = "map-mode";

/// The person's setting that keeps the way a project's last whole map ran, by the project's id.
const MAPPED_AS: &str = "mapped-as";

fn key(project: &str) -> String {
    format!("{MAP_MODE}.{project}")
}

fn deep_of(mode: Option<String>) -> Option<bool> {
    match mode.as_deref() {
        Some("deep") => Some(true),
        Some("fast") => Some(false),
        _ => None,
    }
}

fn mode_of(deep: bool) -> &'static str {
    if deep { "deep" } else { "fast" }
}

/// Whether the person chose Deep for `project` (S485): `None` where they have not chosen.
pub fn chosen_deep_in(person: &PersonStore, project: &str) -> Result<Option<bool>> {
    Ok(deep_of(person.setting(&key(project))?))
}

/// Keeps the person's choice of Fast or Deep for `project` (S485), for its next map and question.
pub fn choose_deep_in(person: &PersonStore, project: &str, deep: bool) -> Result<()> {
    person.set_setting(&key(project), mode_of(deep))?;
    Ok(())
}

impl App {
    /// Whether `project` is mapped Deep (S485): the person's choice for it, else the app's
    /// `deep-map` lever; an eval's arm, as its lever says.
    pub fn maps_deep(&self, project: &str) -> Result<bool> {
        if self.is_arm() {
            return Ok(self.levers().deep_map);
        }
        Ok(chosen_deep_in(self.person(), project)?.unwrap_or(self.levers().deep_map))
    }

    /// Whether `project`'s questions read it as the deep map's (S485): the way its last whole map
    /// ran, else the app's `deep-map` lever; an eval's arm, as its lever says. A choice not yet
    /// mapped changes nothing here.
    pub fn reads_deep(&self, project: &str) -> Result<bool> {
        if self.is_arm() {
            return Ok(self.levers().deep_map);
        }
        let mapped = deep_of(self.person().setting(&format!("{MAPPED_AS}.{project}"))?);
        Ok(mapped.unwrap_or(self.levers().deep_map))
    }

    /// Keeps the way `project`'s map ran to its end (S485), Deep or Fast, for its questions.
    pub(crate) fn mark_mapped(&self, project: &str, deep: bool) -> Result<()> {
        let key = format!("{MAPPED_AS}.{project}");
        self.person().set_setting(&key, mode_of(deep))?;
        Ok(())
    }

    /// Forgets the way `project` was last mapped (S486): what that map made is gone.
    pub(crate) fn forget_mapped(&self, project: &str) -> Result<()> {
        self.person()
            .remove_setting(&format!("{MAPPED_AS}.{project}"))?;
        Ok(())
    }

    /// Keeps the person's choice of Fast or Deep for `project` (S485).
    pub fn set_maps_deep(&self, project: &str, deep: bool) -> Result<()> {
        choose_deep_in(self.person(), project, deep)
    }
}
