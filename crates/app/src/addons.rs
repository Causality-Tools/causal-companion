//! Add-ons from pinned sources (S074, Product/Tools/Extensions.md, "Installing an add-on"): a source read
//! without running anything, everything it holds shown, and on the person's approval of exactly that and
//! of its hosts, copied into the data folder's `extensions/`. An archive at a web address is downloaded
//! through the gateway, as a download. Each server's tools are pinned by the hash of their definitions
//! at install, and a list of them that differs is compared with the pins and a change approved by its
//! hash (S076).

use crate::{App, AppError, Result};
use cc_catalogue::Catalogued;
pub use cc_extensions::{
    Approval, ArchiveAt, ExtensionError, Inspection, Kind as AddonKind,
    Listing as AddonToolListing, Record as InstalledAddon, Source as AddonSource,
    Staged as StagedAddon, ToolReview as AddonToolReview, ToolState as AddonToolState,
    ToolView as AddonTool,
};
use std::path::PathBuf;

impl From<ExtensionError> for AppError {
    fn from(e: ExtensionError) -> Self {
        AppError::Work(e.entry())
    }
}

impl App {
    /// The folder add-ons are installed into.
    pub fn extensions_dir(&self) -> PathBuf {
        self.data_dir().root().join("extensions")
    }

    /// Reads the add-on `source` names, as the person typed it, running nothing: what the install
    /// dialog shows.
    pub async fn stage_addon(&self, source: &str) -> Result<StagedAddon> {
        let source = AddonSource::parse(source)?;
        Ok(cc_extensions::stage(&source, Some(self.gateway()), &self.extensions_dir()).await?)
    }

    /// Installs a staged add-on as the person approved it: exactly what they were shown, and each of its
    /// hosts.
    pub fn install_addon(
        &self,
        staged: &StagedAddon,
        approval: &Approval,
    ) -> Result<InstalledAddon> {
        Ok(cc_extensions::install(
            staged,
            approval,
            &self.extensions_dir(),
        )?)
    }

    /// Every add-on installed, each version its own.
    pub fn addons(&self) -> Result<Vec<InstalledAddon>> {
        Ok(cc_extensions::installed(&self.extensions_dir())?)
    }

    /// The tools the installed server `name` (at `pin`, where several versions are installed) lists in
    /// `answer`, its answer to `tools/list`, each compared with the definition approved: what a connect
    /// or a `tools/list_changed` does, and what "Review the change" shows.
    pub fn addon_tools_listed(
        &self,
        name: &str,
        pin: Option<&str>,
        answer: serde_json::Value,
    ) -> Result<(InstalledAddon, AddonToolListing)> {
        let record = cc_extensions::installed_one(&self.extensions_dir(), name, pin)?;
        let listing = cc_extensions::McpServer::of(&record)?.listed(answer)?;
        Ok((record, listing))
    }

    /// Approves the change to a tool of the server `name` that the person was shown, by its `hash`:
    /// the tool in `answer` with that definition is recorded as approved.
    pub fn approve_addon_tool(
        &self,
        name: &str,
        pin: Option<&str>,
        answer: serde_json::Value,
        hash: &str,
    ) -> Result<InstalledAddon> {
        let (record, listing) = self.addon_tools_listed(name, pin, answer)?;
        Ok(cc_extensions::approve_listed(
            &record,
            &listing.tools,
            hash,
        )?)
    }
}
