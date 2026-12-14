//! Where a win goes first (S102; Asking.md, Learning, Where a win goes): the project, at once.
//!
//! A candidate chosen blind is adopted for its project as a version of the project's adopted harness,
//! the layer a run assembles over the module's base and what the person's projects learned. A version
//! keeps the edit that won with its SHA-256, the layer as it then stands, the hash of the harness a run
//! then works by, the hash of the harness the win was measured against (the base it extends), the hash
//! of the module base the layer sits on, the version it took the place of, and its evidence
//! ([`Win`]): the runs, the blind selection and what the chosen output stood on.
//!
//! **Go back** restores the previous version ([`Adopted::go_back`]): the one gone back from is set
//! aside, never deleted, and its win counts for nothing above the project. With no version before it,
//! the project runs on what it inherits.
//!
//! The table lives in the project's own file, so deleting the project erases it with everything else.
//!
//! An adoption and a Go back are writes in the project's ledger, by the improve pass and the person,
//! each undone on its own (S103, [`crate::Ledger`]).

use crate::improve::{Because, Editor, Output, Reason};
use crate::ledger::{self, Action, Author, Target};
use crate::{LearningError, Result};
use cc_core::{Edit, Layer, Tree};
use cc_store::{ProjectStore, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The step that adds the project's adopted harness to its file (see [`crate::MIGRATIONS`]).
pub(crate) const STEP: &str = "CREATE TABLE adopted (
    version INTEGER PRIMARY KEY CHECK (version > 0),
    edit TEXT NOT NULL CHECK (json_valid(edit)),
    sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
    layer TEXT NOT NULL CHECK (json_valid(layer)),
    harness TEXT NOT NULL CHECK (length(harness) = 64),
    extends TEXT NOT NULL CHECK (length(extends) = 64),
    h0 TEXT NOT NULL CHECK (length(h0) = 64),
    previous INTEGER REFERENCES adopted(version),
    evidence TEXT NOT NULL CHECK (json_valid(evidence)),
    state TEXT NOT NULL CHECK (state IN ('current', 'earlier', 'set_aside')),
    at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE UNIQUE INDEX adopted_current ON adopted(state) WHERE state = 'current';";

/// The evidence behind an adopted version: the runs, the blind selection, and what the chosen output
/// stood on beside the first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Win {
    /// The run of the first answer, which the pass started from.
    pub run: String,
    /// The run the chosen output was made by.
    pub chosen_run: String,
    /// The editor whose candidate was chosen.
    pub editor: Editor,
    /// The kind of task the runs were, by its key.
    pub kind: String,
    /// The seed the blind pool's order came from.
    pub seed: String,
    /// The label the chosen output was known by.
    pub label: String,
    /// How many answers were in the pool, the first among them.
    pub pool: usize,
    /// The selector's reasons, each citing steps by label and number.
    pub reasons: Vec<Reason>,
    /// The step of the first run each change of the edit answers.
    pub because: Vec<Because>,
    /// How many claims of the chosen output its sources do not support.
    pub unsupported: usize,
    /// The sources behind the first answer's supported claims that no supported claim of the chosen
    /// output stands on, by name: recall lost against the base.
    pub lost: Vec<String>,
    /// Whether the pass ended under its ceiling.
    pub within_ceiling: bool,
}

impl Win {
    /// Whether the win counts above its project: no unsupported claim, no recall lost against the
    /// base, and its pass under the ceiling.
    pub fn clean(&self) -> bool {
        self.unsupported == 0 && self.lost.is_empty() && self.within_ceiling
    }
}

/// The sources behind `first`'s supported claims that no supported claim of `chosen` stands on, by
/// name, each once: what a chosen output lost against the base, a caveat naming it or not.
pub fn lost_sources(first: &Output, chosen: &Output) -> Vec<String> {
    let kept: std::collections::BTreeSet<&str> = chosen
        .claims
        .iter()
        .filter(|c| c.supported)
        .flat_map(|c| &c.sources)
        .map(|s| s.id.as_str())
        .collect();
    let mut lost: Vec<String> = first
        .claims
        .iter()
        .filter(|c| c.supported)
        .flat_map(|c| &c.sources)
        .filter(|s| !kept.contains(s.id.as_str()))
        .map(|s| s.name.clone())
        .collect();
    lost.sort();
    lost.dedup();
    lost
}

/// How many claims of an output its sources do not support: those marked, and those citing nothing
/// the run was shown.
pub fn unsupported_in(output: &Output) -> usize {
    output.unsupported + output.claims.iter().filter(|c| !c.supported).count()
}

/// Where a version stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionState {
    /// The project's runs work by it.
    Current,
    /// A later version took its place; Go back from that one restores it.
    Earlier,
    /// The person went back from it: kept, used by no run, and its win counts for nothing.
    SetAside,
}

impl VersionState {
    const ALL: [VersionState; 3] = [
        VersionState::Current,
        VersionState::Earlier,
        VersionState::SetAside,
    ];

    /// The state as the table keeps it.
    pub fn key(self) -> &'static str {
        match self {
            VersionState::Current => "current",
            VersionState::Earlier => "earlier",
            VersionState::SetAside => "set_aside",
        }
    }
}

/// A win to adopt: the edit that won, the adopted layer with it applied, and the hashes around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVersion {
    /// The edit that won, as its editor proposed it.
    pub edit: Edit,
    /// The project's adopted layer with the edit applied.
    pub layer: Tree,
    /// The hash of the harness a run assembles with this layer: the candidate's, which won.
    pub harness: String,
    /// The hash of the harness the win was measured against: the base it extends.
    pub extends: String,
    /// The hash of the module base the layer sits on.
    pub h0: String,
    pub evidence: Win,
}

/// One version of a project's adopted harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Counted from 1 in the order adopted.
    pub number: u32,
    pub edit: Edit,
    /// The SHA-256 of the edit, as kept.
    pub sha256: String,
    pub layer: Tree,
    pub harness: String,
    pub extends: String,
    pub h0: String,
    /// The version it took the place of, which Go back restores; none for a project's first.
    pub previous: Option<u32>,
    pub evidence: Win,
    pub state: VersionState,
    /// When it was adopted, as the file's clock wrote it.
    pub at: String,
}

/// What Go back came to: the version gone back from, and the one restored, none when the project is
/// back on what it inherits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WentBack {
    pub from: Version,
    pub to: Option<Version>,
}

/// The SHA-256 of an edit: of its paths in order, each with its text or its removal.
pub fn edit_sha256(edit: &Edit) -> String {
    let mut h = Sha256::new();
    for (path, text) in &edit.changes {
        h.update((path.len() as u64).to_be_bytes());
        h.update(path.as_bytes());
        match text {
            Some(text) => {
                h.update([1]);
                h.update((text.len() as u64).to_be_bytes());
                h.update(text.as_bytes());
            }
            None => h.update([0]),
        }
    }
    hex::encode(h.finalize())
}

/// The adopted layer with an edit applied: each path it sets, set; each it removes, taken out of the
/// layer. A path the layer does not hold cannot be removed here: it is inherited, and the layer can
/// only add to what it inherits or replace it, so the caller checks what the layer then assembles to.
pub fn layer_with(layer: &Tree, edit: &Edit) -> Tree {
    let mut files = layer.files().clone();
    for (path, text) in &edit.changes {
        match text {
            Some(text) => files.insert(path.clone(), text.clone()),
            None => files.remove(path),
        };
    }
    files.into_iter().collect()
}

/// A project's adopted harness, over its own store.
pub struct Adopted<'s> {
    store: &'s ProjectStore,
}

const COLS: &str =
    "version, edit, sha256, layer, harness, extends, h0, previous, evidence, state, at";

impl<'s> Adopted<'s> {
    /// The adopted harness of a project's store. Runs this crate's migrations, so the store must be
    /// open to write.
    pub fn new(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(crate::MIGRATIONS)?;
        Ok(Self { store })
    }

    /// The version the project's runs work by, if it has adopted one.
    pub fn current(&self) -> Result<Option<Version>> {
        self.one("state = 'current'", &[])
    }

    /// Every version, the newest first, those set aside among them.
    pub fn versions(&self) -> Result<Vec<Version>> {
        self.store
            .db()
            .rows(
                &format!("SELECT {COLS} FROM adopted ORDER BY version DESC"),
                &[],
            )?
            .iter()
            .map(version_from)
            .collect()
    }

    /// The versions whose wins stand: the current one and those before it, never one gone back from.
    pub fn standing(&self) -> Result<Vec<Version>> {
        Ok(self
            .versions()?
            .into_iter()
            .filter(|v| v.state != VersionState::SetAside)
            .collect())
    }

    /// The layer a run assembles: the current version's files on the module base it recorded; empty
    /// when the project has adopted nothing.
    pub fn layer(&self) -> Result<Layer> {
        Ok(self.current()?.map_or_else(Layer::default, |v| Layer {
            tree: v.layer,
            base: Some(v.h0),
        }))
    }

    /// Adopts a win as the project's next version: the current one, if any, becomes the one before it.
    pub fn adopt(&self, new: &NewVersion) -> Result<Version> {
        let unreadable = |e: serde_json::Error| LearningError::Unreadable(e.to_string());
        let edit = serde_json::to_string(&new.edit).map_err(unreadable)?;
        let layer = serde_json::to_string(&new.layer).map_err(unreadable)?;
        let evidence = serde_json::to_string(&new.evidence).map_err(unreadable)?;
        let sha256 = edit_sha256(&new.edit);
        let write = |tx: &cc_store::Tx<'_>| -> Result<i64> {
            let previous = tx
                .rows("SELECT version FROM adopted WHERE state = 'current'", &[])?
                .first()
                .map(|r| r.int(0))
                .transpose()?;
            tx.exec(
                "UPDATE adopted SET state = 'earlier' WHERE state = 'current'",
                &[],
            )?;
            let number = tx
                .rows("SELECT coalesce(max(version), 0) + 1 FROM adopted", &[])?
                .first()
                .map(|r| r.int(0))
                .transpose()?
                .unwrap_or(1);
            tx.exec(
                "INSERT INTO adopted
                    (version, edit, sha256, layer, harness, extends, h0, previous, evidence, state)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, 'current')",
                &[
                    number.into(),
                    edit.as_str().into(),
                    sha256.as_str().into(),
                    layer.as_str().into(),
                    new.harness.as_str().into(),
                    new.extends.as_str().into(),
                    new.h0.as_str().into(),
                    previous.into(),
                    evidence.as_str().into(),
                ],
            )?;
            Ok(number)
        };
        let (number, _) = ledger::write(
            self.store,
            &Target::Adopted,
            Action::Adopted,
            Author::Improve,
            write,
        )?;
        self.one("version = ?", &[number.into()])?
            .ok_or_else(|| LearningError::Unreadable("the version adopted was not kept".into()))
    }

    /// Go back: the current version is set aside and the one it took the place of is the project's
    /// again; with none before it, the project runs on what it inherits. Refused when the project has
    /// adopted nothing.
    pub fn go_back(&self) -> Result<WentBack> {
        let Some(mut from) = self.current()? else {
            return Err(LearningError::NothingAdopted);
        };
        let number = i64::from(from.number);
        let previous = from.previous.map(i64::from);
        let write = |tx: &cc_store::Tx<'_>| -> Result<()> {
            tx.exec(
                "UPDATE adopted SET state = 'set_aside' WHERE version = ?",
                &[number.into()],
            )?;
            if let Some(previous) = previous {
                tx.exec(
                    "UPDATE adopted SET state = 'current' WHERE version = ?",
                    &[previous.into()],
                )?;
            }
            Ok(())
        };
        ledger::write(
            self.store,
            &Target::Adopted,
            Action::WentBack,
            Author::Person,
            write,
        )?;
        from.state = VersionState::SetAside;
        Ok(WentBack {
            from,
            to: self.current()?,
        })
    }

    fn one(&self, state: &str, params: &[cc_store::Val]) -> Result<Option<Version>> {
        self.store
            .db()
            .rows(&format!("SELECT {COLS} FROM adopted WHERE {state}"), params)?
            .first()
            .map(version_from)
            .transpose()
    }
}

fn version_from(r: &Row) -> Result<Version> {
    let unreadable = |e: serde_json::Error| LearningError::Unreadable(e.to_string());
    let number = |n: i64| {
        u32::try_from(n).map_err(|_| LearningError::Unreadable(format!("the version {n} is none")))
    };
    let state = r.text(9)?;
    Ok(Version {
        number: number(r.int(0)?)?,
        edit: serde_json::from_str(r.text(1)?).map_err(unreadable)?,
        sha256: r.text(2)?.to_string(),
        layer: serde_json::from_str(r.text(3)?).map_err(unreadable)?,
        harness: r.text(4)?.to_string(),
        extends: r.text(5)?.to_string(),
        h0: r.text(6)?.to_string(),
        previous: r.opt_int(7)?.map(number).transpose()?,
        evidence: serde_json::from_str(r.text(8)?).map_err(unreadable)?,
        state: VersionState::ALL
            .into_iter()
            .find(|s| s.key() == state)
            .ok_or_else(|| {
                LearningError::Unreadable(format!("the state {state} is none it knows"))
            })?,
        at: r.text(10)?.to_string(),
    })
}

#[cfg(test)]
pub(crate) mod tests;
