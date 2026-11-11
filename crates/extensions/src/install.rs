//! Staging an add-on from its pinned source, and installing it by copy into `extensions/<name>/<pin>/`
//! with a record beside it. An update is a new pin and a new folder, shown and approved again.

use crate::ExtensionError;
use crate::archive;
use crate::inspect::{Inspection, Kind, ToolView, inspect};
use crate::skill::{self, SkillRecord};
use crate::source::{ArchiveAt, Source};
use crate::tree;
use cc_egress::{Gateway, OutboundRequest, Purpose};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The folder, under the extensions folder, where an archive is unpacked and a copy made before it is
/// moved into place.
const STAGING: &str = ".staging";

/// An add-on read from its source and ready to show: an archive already checked and unpacked. A staged
/// archive's folder is removed when this is dropped.
#[derive(Debug)]
pub struct Staged {
    pub source: Source,
    /// The pin its install folder is named by: `files-…` for a folder (the hash of its files),
    /// `sha256-…` for an archive.
    pub pin: String,
    pub inspection: Inspection,
    root: PathBuf,
    work: Option<PathBuf>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(w) = &self.work {
            let _ = std::fs::remove_dir_all(w);
        }
    }
}

/// What the person approved in the install dialog: the add-on's content, as its hash, and the hosts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub content: String,
    pub hosts: Vec<String>,
    /// A skill's description for the catalogue, at most 60 characters: needed where its own is longer,
    /// and offered as its first sentence trimmed to fit (S077).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short: Option<String>,
}

/// An installed add-on, as recorded beside its folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub name: String,
    pub kind: Kind,
    pub version: Option<String>,
    pub pin: String,
    pub source: Source,
    pub content: String,
    pub hosts: Vec<String>,
    pub tools: Vec<ToolView>,
    pub scripts: Vec<String>,
    pub files: usize,
    /// Where its files are.
    pub folder: PathBuf,
    /// A skill's honoured fields and its description for the catalogue (S077).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<SkillRecord>,
}

/// Reads an add-on from `source`, running nothing. An archive at a web address is downloaded through
/// `gateway` as a download; with none, it is refused. An archive's SHA-256 is checked before it is
/// unpacked, so one that does not match is never read. A git source is refused for now.
pub async fn stage(
    source: &Source,
    gateway: Option<&Gateway>,
    extensions: &Path,
) -> Result<Staged, ExtensionError> {
    let bytes = match source {
        Source::Archive {
            at: ArchiveAt::Url { url },
            ..
        } => {
            let gateway = gateway.ok_or_else(|| ExtensionError::NoGateway(url.clone()))?;
            let resp = gateway
                .send(OutboundRequest::get(url.clone(), Purpose::Download))
                .await?;
            if !resp.is_success() {
                return Err(ExtensionError::DownloadFailed {
                    url: url.clone(),
                    status: resp.status,
                });
            }
            Some(resp.body.to_vec())
        }
        _ => None,
    };
    stage_with(source, bytes, extensions)
}

/// [`stage`] for a source on this computer: a folder or an archive file.
pub fn stage_local(source: &Source, extensions: &Path) -> Result<Staged, ExtensionError> {
    stage_with(source, None, extensions)
}

fn stage_with(
    source: &Source,
    downloaded: Option<Vec<u8>>,
    extensions: &Path,
) -> Result<Staged, ExtensionError> {
    match source {
        Source::Git { url, commit } => Err(ExtensionError::GitNotYet {
            url: url.clone(),
            commit: commit.clone(),
        }),
        Source::Folder { path } => {
            let inspection = inspect(path)?;
            // A skill is named as its folder is, as the agentskills.io core requires (S077).
            let folder = path.file_name().map(|f| f.to_string_lossy());
            if inspection.kind == Kind::Skill && folder.as_deref() != Some(inspection.name.as_str())
            {
                return Err(ExtensionError::BadManifest {
                    file: crate::SKILL_FILE.into(),
                    why: format!(
                        "names it {:?}, but its folder is {:?}, and a skill is named as its folder is",
                        inspection.name,
                        folder.unwrap_or_default()
                    ),
                });
            }
            Ok(Staged {
                pin: format!("files-{}", &inspection.content[..16]),
                source: source.clone(),
                inspection,
                root: path.clone(),
                work: None,
            })
        }
        Source::Archive { at, sha256 } => {
            let (bytes, what) = match (at, downloaded) {
                (ArchiveAt::File { path }, _) => {
                    (archive::read_file(path)?, path.display().to_string())
                }
                (ArchiveAt::Url { url }, Some(b)) => (b, url.clone()),
                (ArchiveAt::Url { url }, None) => {
                    return Err(ExtensionError::NoGateway(url.clone()));
                }
            };
            archive::check_pin(&bytes, sha256)?;
            let work = fresh(extensions, "archive")?;
            let staged = |root: PathBuf| -> Result<Staged, ExtensionError> {
                let inspection = inspect(&root)?;
                if inspection.kind == Kind::Skill {
                    return Err(ExtensionError::SkillFromArchive);
                }
                Ok(Staged {
                    pin: format!("sha256-{}", &sha256[..16]),
                    source: source.clone(),
                    inspection,
                    root,
                    work: Some(work.clone()),
                })
            };
            let result = archive::unpack(&bytes, &what, &work).and_then(staged);
            if result.is_err() {
                let _ = std::fs::remove_dir_all(&work);
            }
            result
        }
    }
}

/// Installs a staged add-on as the person approved it: its hosts each approved, and its files exactly
/// the ones shown. They are copied, never linked, into `<extensions>/<name>/<pin>/`; the copy is read
/// again and must be what was approved before it is moved into place.
pub fn install(
    staged: &Staged,
    approval: &Approval,
    extensions: &Path,
) -> Result<Record, ExtensionError> {
    let shown = &staged.inspection;
    if approval.content != shown.content {
        return Err(ExtensionError::NotApproved);
    }
    if let Some(host) = shown.hosts.iter().find(|h| !approval.hosts.contains(h)) {
        return Err(ExtensionError::HostNotApproved(host.clone()));
    }
    let kept_skill = shown
        .skill
        .as_ref()
        .map(|view| skill::record(&shown.name, view, approval.short.as_deref()))
        .transpose()?;
    let folder = extensions.join(&shown.name).join(&staged.pin);
    let record_path = extensions
        .join(&shown.name)
        .join(format!("{}.json", staged.pin));
    if folder.exists() || record_path.exists() {
        return Err(ExtensionError::AlreadyInstalled {
            name: shown.name.clone(),
            pin: staged.pin.clone(),
        });
    }
    let work = fresh(extensions, "copy")?;
    let copied = (|| {
        let tree = tree::walk(&staged.root)?;
        tree::copy(&tree, &work)?;
        let again = inspect(&work)?;
        if again.content != approval.content {
            return Err(ExtensionError::NotApproved);
        }
        Ok(again)
    })();
    let again = match copied {
        Ok(a) => a,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&work);
            return Err(e);
        }
    };
    let parent = extensions.join(&shown.name);
    std::fs::create_dir_all(&parent)
        .map_err(|e| ExtensionError::io(format!("Making {}", parent.display()), e))?;
    if let Err(e) = std::fs::rename(&work, &folder) {
        let _ = std::fs::remove_dir_all(&work);
        return Err(ExtensionError::io(
            format!("Moving the add-on into {}", folder.display()),
            e,
        ));
    }
    let record = Record {
        name: again.name,
        kind: again.kind,
        version: again.version,
        pin: staged.pin.clone(),
        source: staged.source.clone(),
        content: again.content,
        hosts: again.hosts,
        tools: again.tools,
        scripts: again.scripts,
        files: again.files.len(),
        folder: folder.clone(),
        skill: kept_skill,
    };
    write_record(&record)?;
    Ok(record)
}

/// Where `record` is kept: `<pin>.json` beside its folder.
fn record_file(record: &Record) -> PathBuf {
    let parent = record.folder.parent().unwrap_or(Path::new("."));
    parent.join(format!("{}.json", record.pin))
}

/// Writes `record` beside its folder, replacing the one there whole: written aside, then moved into
/// place, so a record is never half written.
pub(crate) fn write_record(record: &Record) -> Result<(), ExtensionError> {
    let path = record_file(record);
    let json = serde_json::to_vec_pretty(record)
        .map_err(|e| ExtensionError::io("Writing the install record", e))?;
    let aside = path.with_extension("json.new");
    std::fs::write(&aside, json)
        .map_err(|e| ExtensionError::io(format!("Writing {}", aside.display()), e))?;
    std::fs::rename(&aside, &path).map_err(|e| {
        let _ = std::fs::remove_file(&aside);
        ExtensionError::io(format!("Writing {}", path.display()), e)
    })
}

/// The add-on installed under `extensions` as `name`, at `pin` where given; with none given, the only
/// version installed. Refused when none is, or when several are and no pin says which.
pub fn installed_one(
    extensions: &Path,
    name: &str,
    pin: Option<&str>,
) -> Result<Record, ExtensionError> {
    let mut all: Vec<Record> = installed(extensions)?
        .into_iter()
        .filter(|r| r.name == name && pin.is_none_or(|p| r.pin == p))
        .collect();
    match all.len() {
        1 => Ok(all.remove(0)),
        0 => Err(ExtensionError::NotInstalled {
            name: name.into(),
            pin: pin.map(str::to_string),
        }),
        _ => Err(ExtensionError::WhichVersion {
            name: name.into(),
            pins: all.into_iter().map(|r| r.pin).collect(),
        }),
    }
}

/// Every add-on installed under `extensions`, by name then pin.
pub fn installed(extensions: &Path) -> Result<Vec<Record>, ExtensionError> {
    let mut out = Vec::new();
    let Ok(names) = std::fs::read_dir(extensions) else {
        return Ok(out);
    };
    for name in names.flatten() {
        if name.file_name() == STAGING || !name.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(pins) = std::fs::read_dir(name.path()) else {
            continue;
        };
        for p in pins.flatten() {
            let path = p.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let text = std::fs::read(&path)
                .map_err(|e| ExtensionError::io(format!("Reading {}", path.display()), e))?;
            let record: Record =
                serde_json::from_slice(&text).map_err(|e| ExtensionError::BadManifest {
                    file: path.display().to_string(),
                    why: format!("is not an install record ({e})"),
                })?;
            out.push(record);
        }
    }
    out.sort_by(|a, b| (&a.name, &a.pin).cmp(&(&b.name, &b.pin)));
    Ok(out)
}

/// A new, empty folder under the staging folder.
fn fresh(extensions: &Path, what: &str) -> Result<PathBuf, ExtensionError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let dir = extensions.join(STAGING).join(format!(
        "{what}-{}-{stamp}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir)
        .map_err(|e| ExtensionError::io(format!("Making {}", dir.display()), e))?;
    Ok(dir)
}
