//! The line the person's own labels draw over System One's worth answers on passages (S021): whether
//! it is learning from their decisions, the line, its separation, what is below it, and the passages
//! to label next. Nothing acts on it at mapping since the labelled gate was removed (S381). Both roots
//! share it; `harness system-one` labels.

use crate::{App, AppError, Result, is_system_one};
use cc_catalogue::Entry;
use cc_core::Label;
use cc_extract::GateState;
use cc_store::ProjectEntry;

impl App {
    /// The gate as the project's labels make it, for the app's System One model with the most answers,
    /// else whichever model answered most; none before the gate has run.
    pub fn system_one_gate(&self, project: &ProjectEntry) -> Result<Option<GateState>> {
        let store = self.open_project(&project.id)?;
        let models = cc_extract::gate_models(&store)?;
        let Some((model, _)) = models
            .iter()
            .find(|(m, _)| is_system_one(m))
            .or(models.first())
        else {
            return Ok(None);
        };
        Ok(Some(cc_extract::gate_state(&store, model)?))
    }

    /// Keeps the person's label on the passage `item` names, then gives the gate as it now stands.
    pub fn label_passage(
        &self,
        project: &ProjectEntry,
        item: &str,
        label: Label,
    ) -> Result<Option<GateState>> {
        let store = self.open_project(&project.id)?;
        if !cc_extract::label_passage(&store, item, label)? {
            return Err(AppError::Work(Entry::new(
                "app/no-such-passage",
                format!(
                    "No passage of {} has the key {}, so nothing was labelled.",
                    project.name,
                    item.trim()
                ),
                "List the passages to label with `harness system-one review`, and copy a key from there.",
            )));
        }
        drop(store);
        self.system_one_gate(project)
    }
}
