//! The ledger: every handle this run was shown, in the order first shown. It lives beside the rendered
//! state and is never rendered or summarised, so trimming what a model reads cannot erase why a
//! citation stands.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::handle::Handle;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<Handle>", into = "Vec<Handle>")]
pub struct Ledger {
    order: Vec<Handle>,
    seen: BTreeSet<Handle>,
}

impl From<Vec<Handle>> for Ledger {
    fn from(handles: Vec<Handle>) -> Self {
        let mut ledger = Ledger::default();
        ledger.show_all(handles);
        ledger
    }
}

impl From<Ledger> for Vec<Handle> {
    fn from(ledger: Ledger) -> Self {
        ledger.order
    }
}

impl Ledger {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records that the run was shown this handle. Showing it again changes nothing.
    pub fn show(&mut self, handle: Handle) {
        if self.seen.insert(handle.clone()) {
            self.order.push(handle);
        }
    }

    pub fn show_all(&mut self, handles: impl IntoIterator<Item = Handle>) {
        for h in handles {
            self.show(h);
        }
    }

    pub fn contains(&self, handle: &Handle) -> bool {
        self.seen.contains(handle)
    }

    /// Every handle shown, in the order first shown.
    pub fn handles(&self) -> &[Handle] {
        &self.order
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}
