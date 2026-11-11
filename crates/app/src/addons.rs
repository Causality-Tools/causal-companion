//! Add-ons from pinned sources (S074, Product/Tools/Extensions.md, "Installing an add-on"): a source read
//! without running anything, everything it holds shown, and on the person's approval of exactly that and
//! of its hosts, copied into the data folder's `extensions/`. An archive at a web address is downloaded
//! through the gateway, as a download.

use crate::{App, AppError, Result};
use cc_catalogue::Catalogued;
pub use cc_extensions::{
    Approval, ArchiveAt, ExtensionError, Inspection, Kind as AddonKind, Record as InstalledAddon,
    Source as AddonSource, Staged as StagedAddon, ToolView as AddonTool,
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
}
