//! Add-ons from pinned sources (S074, Product/Tools/Extensions.md, "Installing an add-on"): a source read
//! without running anything, everything it holds shown, and on the person's approval of exactly that and
//! of its hosts, copied into the data folder's `extensions/`. An archive at a web address is downloaded
//! through the gateway, as a download. Each server's tools are pinned by the hash of their definitions
//! at install, and a list of them that differs is compared with the pins and a change approved by its
//! hash (S076). A skill is switched on per project, never everywhere at install, and a run in that
//! project is given each skill on in it as its name and short description, with its body only once the
//! person uses it by its name (S077).

use crate::{App, AppError, Result};
use cc_catalogue::Catalogued;
pub use cc_extensions::{
    Approval, ArchiveAt, CATALOGUE_CHARS, ExtensionError, Inspection, Kind as AddonKind,
    Listing as AddonToolListing, Record as InstalledAddon, Skill, SkillCheck,
    Source as AddonSource, Staged as StagedAddon, ToolReview as AddonToolReview,
    ToolState as AddonToolState, ToolView as AddonTool, check_skill,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The person's setting, one for each project, that lists the skills switched on in it.
const SKILLS_ON: &str = "skills.on";

/// A skill switched on in a project: by its name and the version installed when it was (S077). An update
/// is a new pin, so it is on nowhere until switched on again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillOn {
    pub name: String,
    pub pin: String,
}

/// The setting that keeps the skill a project was made to start, until a question is asked in it (S253).
const STARTED_WITH: &str = "started-with";

fn started_key(project: &str) -> String {
    format!("{STARTED_WITH}.{project}")
}

fn skills_key(project: &str) -> String {
    format!("{SKILLS_ON}.{project}")
}

/// Whether the person's question uses the skill `name`: it starts `/<name>`, followed by nothing or a
/// space, as other agents invoke a skill by hand (`assumption`).
pub fn uses_skill(question: &str, name: &str) -> bool {
    question
        .trim_start()
        .strip_prefix('/')
        .and_then(|rest| rest.strip_prefix(name))
        .is_some_and(|after| after.is_empty() || after.starts_with(char::is_whitespace))
}

/// A question that starts a skill by name (S253): the name written after the `/`, and what was asked of
/// it after the name. None when the question does not start `/name`, a name being lower-case letters,
/// digits and hyphens.
pub fn skill_asked(question: &str) -> Option<(&str, &str)> {
    let rest = question.trim_start().strip_prefix('/')?;
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let (name, asked) = rest.split_at(end);
    let shaped = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && name.chars().next().is_some_and(|c| c.is_ascii_lowercase());
    shaped.then_some((name, asked.trim()))
}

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

    /// The skills switched on in `project`, as the person's file keeps them.
    pub fn skills_on(&self, project: &str) -> Result<Vec<SkillOn>> {
        let Some(kept) = self.person().setting(&skills_key(project))? else {
            return Ok(Vec::new());
        };
        Ok(serde_json::from_str(&kept).unwrap_or_default())
    }

    /// Switches the installed skill `name` (at `pin`, where several versions are installed) on or off in
    /// `project`, and gives the skills on in it after. Installing switches a skill on nowhere; only this
    /// does, and one whose files changed since they were approved is not switched on.
    pub fn set_skill_on(
        &self,
        project: &str,
        name: &str,
        pin: Option<&str>,
        on: bool,
    ) -> Result<Vec<SkillOn>> {
        if !self.projects()?.iter().any(|p| p.id == project) {
            return Err(cc_store::StoreError::NoSuchProject(project.to_string()).into());
        }
        let mut kept = self.skills_on(project)?;
        if on {
            let record = cc_extensions::installed_one(&self.extensions_dir(), name, pin)?;
            Skill::of(&record)?;
            kept.retain(|s| s.name != record.name);
            kept.push(SkillOn {
                name: record.name,
                pin: record.pin,
            });
            kept.sort_by(|a, b| a.name.cmp(&b.name));
        } else {
            kept.retain(|s| s.name != name || pin.is_some_and(|p| p != s.pin));
        }
        let json = serde_json::to_string(&kept).unwrap_or_else(|_| "[]".into());
        self.person().set_setting(&skills_key(project), &json)?;
        Ok(kept)
    }

    /// The skill `project` was made to start and has not been asked with yet (S253), by its name: kept in
    /// the person's file, so the project opens with it started, its kind chosen, until a question is asked.
    pub fn started_with(&self, project: &str) -> Result<Option<String>> {
        Ok(self
            .person()
            .setting(&started_key(project))?
            .filter(|name| !name.is_empty()))
    }

    /// Keeps the skill `project` is to open started with, or none once a question is asked in it or the
    /// person takes the skill off.
    pub fn set_started_with(&self, project: &str, skill: Option<&str>) -> Result<()> {
        self.person()
            .set_setting(&started_key(project), skill.unwrap_or_default())?;
        Ok(())
    }

    /// Whether the skill `name` can be used in `project` now (S253): it is in the box, or switched on in
    /// the project and still installed as it was approved.
    pub fn skill_installed(&self, project: &str, name: &str) -> bool {
        let (boxed, _) = self.box_skills();
        if boxed.iter().any(|s| s.name == name) {
            return true;
        }
        self.skills_on(project).is_ok_and(|on| {
            on.iter().any(|o| {
                o.name == name
                    && cc_extensions::installed_one(&self.extensions_dir(), &o.name, Some(&o.pin))
                        .is_ok()
            })
        })
    }

    /// The skills a run in `project` is given for `question`: each skill on in it as its name and its
    /// short description, the body only of one the question uses by name. A skill only the person uses
    /// (`disable-model-invocation`) is given only when used. One that cannot be loaded, its files
    /// changed since approval or it is no longer installed, is left out, and why is the second part,
    /// to say beside the answer.
    pub fn skill_cards(
        &self,
        project: &str,
        question: &str,
    ) -> Result<(Vec<cc_core::SkillCard>, Vec<String>)> {
        let mut cards = Vec::new();
        let mut left_out = Vec::new();
        // The skills in the box are on in every project (S220); one the person installed under the same
        // name stands in its place.
        let on_here = self.skills_on(project)?;
        let (boxed, unloaded) = self.box_skills();
        left_out.extend(unloaded);
        let mut loaded_all: Vec<
            std::result::Result<Skill, (String, cc_extensions::ExtensionError)>,
        > = boxed
            .into_iter()
            .filter(|s| !on_here.iter().any(|o| o.name == s.name))
            .map(Ok)
            .collect();
        for on in on_here {
            loaded_all.push(
                cc_extensions::installed_one(&self.extensions_dir(), &on.name, Some(&on.pin))
                    .and_then(|r| Skill::of(&r))
                    .map_err(|e| (on.name.clone(), e)),
            );
        }
        for loaded in loaded_all {
            let skill = match loaded {
                Ok(s) => s,
                Err((name, e)) => {
                    left_out.push(format!(
                        "The skill {} was not used: {}",
                        name,
                        e.entry().message
                    ));
                    continue;
                }
            };
            let used = uses_skill(question, &skill.name);
            if skill.fields.person_only && !used {
                continue;
            }
            let body = match used {
                true => match skill.body() {
                    Ok(b) => Some(b),
                    Err(e) => {
                        left_out.push(format!(
                            "The skill {} was not used: {}",
                            skill.name,
                            e.entry().message
                        ));
                        continue;
                    }
                },
                false => None,
            };
            cards.push(cc_core::SkillCard {
                name: skill.name,
                description: skill.short,
                hint: skill.fields.argument_hint,
                body,
            });
        }
        Ok((cards, left_out))
    }
}
