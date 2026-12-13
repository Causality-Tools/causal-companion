//! Modules (S139): domain packs as data, under the workspace's `modules/` folder, carried in the binary.
//! A module brings namespaced kinds of thing and link (`module.TYPE`), what each of its links may join,
//! and guidance for extraction. A project switches modules on; its ontology is the base and theirs.
//! A module may declare its harness base, H0 (S030): each path of the harness tree and the file in its
//! folder that holds its text; a run's harness is the pinned core and the base of the modules switched on.
//! Every manifest is read through `cc-sdk`'s validator (S116): a module it refuses never loads, and the
//! Add-ons screen lists it with every problem found ([`Modules::listing`]).
//!
//! The three tiers (S117): a tier D module is data, carried in the binary or added by the person as a
//! folder in the data folder's `modules/`, which is read again at every call, so one added, changed or
//! removed counts with no restart. A tier B module's code is a crate the composition roots compile in
//! and register under its id ([`Registry`]); nothing here names one. A tier X module is installed but
//! off: its server runs only in the add-on sandbox, which no platform has proven yet.
//!
//! Modules in a project (S118): a module a project uses is its `primary`, at most one, or a
//! `secondary`. A project with none runs on the base ontology and the built-in general angle, kept on
//! each of its runs ([`Framing`]). When files arrive, System One suggests the modules that fit them, on
//! one card the person accepts or declines ([`suggest`]); nothing is switched on unasked.

use crate::{AppError, Result};
use cc_catalogue::Entry;
use cc_core::{Assembled, Layer, Tree};
use cc_graph::Ontology;
/// One problem a validator found, naming its field: a module's, an angle file's or a document type's.
pub use cc_sdk::Problem;
use cc_sdk::{Base, Finding, Folder, Manifest, Tier, TierB, View};
use cc_store::{ProjectStore, Val};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

include!(concat!(env!("OUT_DIR"), "/modules.rs"));

mod suggest;
pub use suggest::{
    NONE_FITS, OFFER_LINE, OFFER_MAX, Offered, Suggestion, accept, decline, files_of, suggestion,
};

/// The steps of a project's migrations S118 adds: each module a project uses with its role, at most
/// one `primary` (a project using modules already makes the first by name its primary); the modules
/// offered to it, each once, and what the person said; what the last suggestion was asked from and
/// what it said when it offered nothing; and the framing each run had.
pub(crate) const ROLE_STEP: &str = "ALTER TABLE project_module ADD COLUMN role TEXT NOT NULL
        DEFAULT 'secondary' CHECK (role IN ('primary', 'secondary'));
    UPDATE project_module SET role = 'primary' WHERE name = (SELECT min(name) FROM project_module);
    CREATE UNIQUE INDEX project_module_one_primary ON project_module (role) WHERE role = 'primary';
    CREATE TABLE module_offer (
        name TEXT PRIMARY KEY CHECK (length(trim(name)) > 0),
        fit REAL NOT NULL,
        state TEXT NOT NULL CHECK (state IN ('pending', 'accepted', 'declined')),
        offered_at INTEGER NOT NULL,
        decided_at INTEGER
    );
    CREATE TABLE module_asked (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        files TEXT NOT NULL,
        said TEXT CHECK (said IN ('none-fits', 'cannot')),
        why TEXT
    );
    CREATE TABLE run_framing (
        run TEXT PRIMARY KEY CHECK (length(trim(run)) > 0),
        angle TEXT NOT NULL CHECK (length(trim(angle)) > 0),
        modules TEXT NOT NULL CHECK (json_valid(modules))
    );";

/// The step S311 adds: each module a project switches on keeps the version and the hash it had at that
/// moment. A row switched on before this step keeps neither, which says the pin was not recorded; it is
/// never filled from the module as it is now, which would claim a pin made at a moment it was not.
pub(crate) const PIN_STEP: &str = "ALTER TABLE project_module ADD COLUMN version TEXT;
    ALTER TABLE project_module ADD COLUMN hash TEXT;";

/// The step S317 adds: a hash pinned before it covered only an added module's manifest, not the files
/// the manifest names, so it cannot be compared with one that does. It is cleared, which says the pin
/// was not recorded, rather than reading as a change the module never had. Its version is kept.
pub(crate) const PIN_FILES_STEP: &str = "UPDATE project_module SET hash = NULL;";

/// How a module a project uses compares with the one it switched on (S311).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pinned {
    /// The module that loads now has the version and the hash it was switched on with.
    Same,
    /// The module that loads now has another version or hash.
    Changed,
    /// It was switched on before pins were kept, so there is nothing to compare.
    NotRecorded,
    /// No module by its name loads now: removed, refused or off.
    Gone,
}

/// A module a project uses, with the version and the hash it was switched on with, none when that was
/// not recorded, and how the module as it loads now compares (S311).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub name: String,
    pub version: Option<String>,
    pub hash: Option<String>,
    pub now: Pinned,
}

/// The built-in angle a project runs on when no module it uses brings a default angle (S118).
pub const GENERAL_ANGLE: &str = "general";

/// A module's place in a project (S118): the Main pack, at most one, whose default angle is the
/// project's; or Also used, whose overlays and checks join but which never sets the default angle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Primary,
    Secondary,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Role::Primary => "primary",
            Role::Secondary => "secondary",
        }
    }
}

/// The modules a project uses and how (S118): its primary first, then the rest by name.
pub fn roles(store: &ProjectStore) -> Result<Vec<(String, Role)>> {
    store.migrate(crate::MIGRATIONS)?;
    store
        .db()
        .rows(
            "SELECT name, role FROM project_module ORDER BY role = 'secondary', name",
            &[],
        )?
        .iter()
        .map(|r| {
            let role = if r.text(1)? == "primary" {
                Role::Primary
            } else {
                Role::Secondary
            };
            Ok((r.text(0)?.to_string(), role))
        })
        .collect()
}

/// The module a project uses as its primary, if any.
pub fn primary(store: &ProjectStore) -> Result<Option<String>> {
    Ok(roles(store)?
        .into_iter()
        .find(|(_, r)| *r == Role::Primary)
        .map(|(n, _)| n))
}

/// What a run worked within (S118): its angle, the general one when the project's primary module
/// brings no default angle or there is none, and the modules on, primary first. Kept by its run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Framing {
    pub angle: String,
    pub modules: Vec<String>,
    /// Every angle that answered the run, in order, when it was given angles (S119): the first is
    /// `angle`. Empty for a run kept before S119.
    #[serde(default)]
    pub angles: Vec<String>,
}

/// Keeps the framing a run had, by its run.
pub(crate) fn keep_framing(store: &ProjectStore, run: &str, framing: &Framing) -> Result<()> {
    store.db().exec(
        "INSERT INTO run_framing (run, angle, modules, angles) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(run) DO UPDATE SET angle = excluded.angle, modules = excluded.modules,
           angles = excluded.angles",
        &[
            run.into(),
            framing.angle.clone().into(),
            serde_json::to_string(&framing.modules)
                .unwrap_or_else(|_| "[]".into())
                .into(),
            serde_json::to_string(&framing.angles)
                .unwrap_or_else(|_| "[]".into())
                .into(),
        ],
    )?;
    Ok(())
}

/// The framing a run had, as kept; none for a run kept before S118 or never run.
pub fn framing_of_run(store: &ProjectStore, run: &str) -> Result<Option<Framing>> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT angle, modules, angles FROM run_framing WHERE run = ?1",
        &[run.into()],
    )?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    Ok(Some(Framing {
        angle: r.text(0)?.to_string(),
        modules: serde_json::from_str(r.text(1)?).unwrap_or_default(),
        angles: r
            .opt_text(2)?
            .and_then(|a| serde_json::from_str(a).ok())
            .unwrap_or_default(),
    }))
}

/// A module as the binary carries it: its folder's name, its manifest, its text files and every file in
/// its folder by size.
type Carried = (
    &'static str,
    &'static str,
    &'static [File],
    &'static [(&'static str, u64)],
);

/// The base ontology a module's overlays are checked against.
pub fn base() -> Base<'static> {
    Base {
        types: cc_graph::BASE_TYPES,
        edges: cc_graph::BASE_EDGES,
        ends_meet: Some(cc_graph::refined_ends_meet),
    }
}

/// Checks a module's folder on disk with the validator every carried module is loaded through, as
/// `harness check-module` does (S116).
pub fn check(dir: &std::path::Path) -> std::result::Result<Manifest, Vec<Problem>> {
    cc_sdk::check_dir(dir, &base())
}

/// A module as the app reads it: its manifest, its guidance's text, its harness base, what its document
/// types are read with, every file of it the app read and, for tier B, the code compiled in under its id.
pub(crate) struct Loaded {
    manifest: Manifest,
    /// The manifest's text, as read: with `files`, what its pin is a hash of.
    json: String,
    guidance: Option<String>,
    pub(crate) harness: Tree,
    code: Option<Arc<dyn TierB>>,
    /// Every file of it the app read in, by path in its folder: each one the binary carries as text, and
    /// each one an added module's manifest names that the app reads in (S317).
    files: BTreeMap<String, Vec<u8>>,
    /// Each template an added module's document types name, by path in its folder: hashed as it was
    /// read and not kept, since one may be large and every turn loads the modules (S317).
    templates: BTreeMap<String, Hashed>,
    /// Each of its angles' chat framing, by the angle's id: its prompt file's text, or its short line;
    /// empty when the manifest gives none (S119).
    framings: BTreeMap<String, String>,
    /// Each document type's summary, in the manifest's order: its prompt file's text, or its short line
    /// (S120).
    summaries: Vec<String>,
}

/// What a tier X module says on the Add-ons screen, installed but off (S117, ADR 0002): its server never
/// runs outside the add-on sandbox, and no platform has proven that sandbox for a module's server yet.
pub const TIER_X_OFF: &str = "Can't run on this computer yet: its server runs only in the add-on \
     sandbox, which is not proven on this computer yet. It turns on once it is.";

/// What a tier B module whose code this build does not compile in says, installed but off.
pub const NO_CODE: &str = "Its code is not in this build of the app, so it stays off.";

/// What a tier B manifest added from a folder says: tier B code is first party, compiled into the app.
pub const ADDED_TIER_B: &str = "Tier B is first party: its code comes only with the app, never from a folder, so it stays off.";

/// The tier B module code this build compiles in, each under its module's id (S117). The composition
/// roots fill it; a tier B module listed without its code here is installed but off.
#[derive(Clone, Default)]
pub struct Registry {
    code: BTreeMap<String, Arc<dyn TierB>>,
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.code.keys()).finish()
    }
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    /// `code` registered under its id. A second under an id taken is refused, naming it.
    pub fn with(mut self, code: impl TierB + 'static) -> Result<Self> {
        let id = code.id().to_string();
        if self.code.contains_key(&id) {
            return Err(bad(&id, "a second crate is registered under its id"));
        }
        self.code.insert(id, Arc::new(code));
        Ok(self)
    }

    /// The ids registered, in order.
    pub fn ids(&self) -> Vec<String> {
        self.code.keys().cloned().collect()
    }
}

/// The modules an app works with (S117): those the binary carries, the person's own added as folders
/// to `added` (read again at every call), and the tier B code compiled in.
#[derive(Clone, Debug, Default)]
pub struct Modules {
    added: Option<PathBuf>,
    code: Registry,
}

/// A module as it is found, before the validator reads it: its folder's name, its manifest's text (or
/// why it could not be read), every file in its folder by size, its text files, and, for one added to
/// the data folder, the folder on disk its named files are read from.
pub(crate) struct Found {
    folder: String,
    json: std::result::Result<String, Problem>,
    listing: Folder,
    texts: BTreeMap<String, String>,
    dir: Option<PathBuf>,
}

impl Found {
    pub(crate) fn carried((folder, json, files, sizes): &Carried) -> Self {
        Self {
            folder: (*folder).to_string(),
            json: Ok((*json).to_string()),
            listing: Folder::of(sizes.iter().map(|(f, n)| ((*f).to_string(), *n))),
            texts: files
                .iter()
                .map(|(f, t)| ((*f).to_string(), (*t).to_string()))
                .collect(),
            dir: None,
        }
    }

    /// A module folder on disk. A manifest or folder that cannot be read is a problem the listing says.
    pub(crate) fn on_disk(dir: &Path) -> Self {
        let folder = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let json = std::fs::read_to_string(dir.join(cc_sdk::MANIFEST_FILE)).map_err(|e| Problem {
            field: cc_sdk::MANIFEST_FILE.to_string(),
            words: format!("could not be read ({e})"),
        });
        let (json, listing) = match Folder::read(dir) {
            Ok(listing) => (json, listing),
            Err(e) => (
                Err(Problem {
                    field: cc_sdk::MANIFEST_FILE.to_string(),
                    words: format!("its folder could not be read ({e})"),
                }),
                Folder::default(),
            ),
        };
        Self {
            folder,
            json,
            listing,
            texts: BTreeMap::new(),
            dir: Some(dir.to_path_buf()),
        }
    }
}

/// Reads the files a module's manifest names, for the app: one the binary carries as text, or one in an
/// added module's folder that the validator found there. Every read of a named file as a module loads
/// goes through it and it keeps what it returned, or for a template only its hash, so the pin, with the
/// manifest's own text, covers what the app read without a list of what to hash (S317). A template is
/// read once more when its document type is copied in, and handed over only if it matches that hash.
struct Reader<'a> {
    found: &'a Found,
    read: std::cell::RefCell<BTreeMap<String, Vec<u8>>>,
    hashed: std::cell::RefCell<BTreeMap<String, Hashed>>,
}

fn unread(field: &str, file: &str) -> Vec<Problem> {
    vec![Problem {
        field: field.to_string(),
        words: format!("{file} could not be read"),
    }]
}

#[cfg(test)]
thread_local! {
    /// How many templates this thread has read through to hash them, for the tests of the cache.
    pub(crate) static STREAMED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Run on a named file's path after it is looked at and before it is opened, for the tests that
    /// swap the file in between.
    #[allow(clippy::type_complexity)]
    pub(crate) static BEFORE_OPEN: std::cell::RefCell<Option<Box<dyn Fn(&Path)>>> =
        const { std::cell::RefCell::new(None) };
}

/// A file of an added module's folder read for its hash alone: the folder it is in, its size as listed,
/// and the Sha256 of its bytes.
struct Hashed {
    dir: PathBuf,
    size: u64,
    digest: [u8; 32],
}

/// Opens `file`, a path the validator listed in the added module's folder `dir` at `size` bytes, to
/// read it. Every read of a file a manifest names goes through it (S317): the folder was listed, and its
/// links resolved, before the read, so a file or folder on the way that is now a link, a file that is not
/// a plain one, or one not the size listed, is refused rather than followed or read whole. On unix alone,
/// the file is opened neither through a link nor waiting on a pipe put in its place, and checked to be
/// the file looked at, so one swapped in between is refused too; elsewhere what was opened is checked
/// only to be a plain file of the size listed.
fn open_listed(
    dir: &Path,
    file: &str,
    size: u64,
) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    let refused = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_string());
    let mut path = dir.to_path_buf();
    let mut looked = None;
    for part in file.split('/') {
        path.push(part);
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            return Err(refused("a link"));
        }
        looked = Some(meta);
    }
    let looked = looked
        .filter(|m| m.file_type().is_file())
        .ok_or_else(|| refused("not a plain file"))?;
    #[cfg(test)]
    BEFORE_OPEN.with(|f| {
        if let Some(f) = f.borrow().as_ref() {
            f(&path);
        }
    });
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let opened = options.open(&path)?;
    let meta = opened.metadata()?;
    if !meta.is_file() {
        return Err(refused("not a plain file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (meta.dev(), meta.ino()) != (looked.dev(), looked.ino()) {
            return Err(refused("not the file looked at"));
        }
    }
    #[cfg(not(unix))]
    let _ = looked;
    if meta.len() != size {
        return Err(refused("not the size listed"));
    }
    Ok((opened, meta))
}

/// Reads `file`, as [`open_listed`] opens it, in full: refused when it is not the size listed.
fn read_listed(dir: &Path, file: &str, size: u64) -> Option<Vec<u8>> {
    let (opened, _) = open_listed(dir, file, size).ok()?;
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
    let (_, len) = stream(opened, size, |piece| bytes.extend_from_slice(piece)).ok()?;
    (len == size).then_some(bytes)
}

/// Reads `file` in fixed-size pieces, never more than one byte past `size`, handing each piece to
/// `piece`: the Sha256 of what was read, and how many bytes it was.
fn stream(
    file: std::fs::File,
    size: u64,
    mut piece: impl FnMut(&[u8]),
) -> std::io::Result<([u8; 32], u64)> {
    use std::io::Read;
    let mut file = file.take(size.saturating_add(1));
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut len = 0u64;
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        h.update(&buf[..n]);
        piece(&buf[..n]);
        len += n as u64;
    }
    Ok((h.finalize().into(), len))
}

/// The Sha256 of each template an added module's document types name, by its absolute path, with the
/// size and modified time it had when it was read: every turn loads the modules, so a template unchanged
/// since is not read again (S317). One entry a path, so it holds no more than there are templates. An edit
/// that keeps both is caught where the template is read again for its bytes, which checks its hash and,
/// when it differs, forgets the entry, so the next load reads the template through again.
static HASHES: std::sync::Mutex<BTreeMap<PathBuf, Hash>> = std::sync::Mutex::new(BTreeMap::new());

/// A template's size and modified time when it was hashed, with its Sha256.
type Hash = (u64, std::time::SystemTime, [u8; 32]);

/// The Sha256 of `file`, a file of the added module's folder `dir` listed at `size` bytes, opened as
/// [`open_listed`] opens it: from [`HASHES`] when its size and modified time are those it was hashed
/// with, or else read through and kept there. None when it cannot be read or is not that size.
fn digest_of(dir: &Path, file: &str, size: u64) -> Option<[u8; 32]> {
    let (opened, meta) = open_listed(dir, file, size).ok()?;
    let key = digest_key(dir, file)?;
    let modified = meta.modified().ok();
    if let Some(at) = modified
        && let Some(&(n, was, digest)) = hashes().get(&key)
        && n == size
        && was == at
    {
        return Some(digest);
    }
    #[cfg(test)]
    STREAMED.with(|n| n.set(n.get() + 1));
    let (digest, len) = stream(opened, size, |_| {}).ok()?;
    if len != size {
        return None;
    }
    if let Some(at) = modified {
        hashes().insert(key, (size, at, digest));
    }
    Some(digest)
}

/// [`HASHES`], held.
fn hashes() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, Hash>> {
    HASHES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Where [`HASHES`] keeps the hash of `file` of the folder `dir`: its absolute path.
fn digest_key(dir: &Path, file: &str) -> Option<PathBuf> {
    std::path::absolute(dir.join(file)).ok()
}

/// Forgets the hash [`HASHES`] keeps of `file` of the folder `dir`, so the next load reads it through.
fn forget_digest(dir: &Path, file: &str) {
    if let Some(key) = digest_key(dir, file) {
        hashes().remove(&key);
    }
}

impl<'a> Reader<'a> {
    /// A reader of `found`. A module the binary carries hands the app every text file it carries, as
    /// its Reference reads its prose, so each counts as read.
    fn new(found: &'a Found) -> Self {
        let carried = found
            .texts
            .iter()
            .map(|(f, t)| (f.clone(), t.as_bytes().to_vec()))
            .collect();
        Self {
            found,
            read: std::cell::RefCell::new(carried),
            hashed: std::cell::RefCell::default(),
        }
    }

    /// The added module's folder `file` is in, with its size as listed: only when the validator found
    /// it there.
    fn on_disk(&self, file: &str) -> Option<(PathBuf, u64)> {
        let found = self.found;
        let size = found.listing.size(file)?;
        found.dir.clone().map(|dir| (dir, size))
    }

    /// The file `file` that the manifest's `field` names. One that cannot be read is a problem naming
    /// both, never an empty file.
    fn bytes(&self, field: &str, file: &str) -> std::result::Result<Vec<u8>, Vec<Problem>> {
        let bytes = match self.found.texts.get(file) {
            Some(t) => Some(t.as_bytes().to_vec()),
            None => self
                .on_disk(file)
                .and_then(|(dir, size)| read_listed(&dir, file, size)),
        }
        .ok_or_else(|| unread(field, file))?;
        self.read
            .borrow_mut()
            .insert(file.to_string(), bytes.clone());
        Ok(bytes)
    }

    /// Hashes the file `file` that the manifest's `field` names as it reads it, keeping only the hash.
    /// One that cannot be read, or is not the size the validator found, is a problem naming both. A
    /// module the binary carries holds only its `.md` files, as text: one it does not carry is left
    /// out, so its document type has no template, as before templates were hashed (S317).
    fn hash(&self, field: &str, file: &str) -> std::result::Result<(), Vec<Problem>> {
        if self.found.texts.contains_key(file) {
            return self.bytes(field, file).map(drop);
        }
        if self.found.dir.is_none() {
            return Ok(());
        }
        let (dir, size) = self.on_disk(file).ok_or_else(|| unread(field, file))?;
        let digest = digest_of(&dir, file, size).ok_or_else(|| unread(field, file))?;
        self.hashed
            .borrow_mut()
            .insert(file.to_string(), Hashed { dir, size, digest });
        Ok(())
    }

    fn text(&self, field: &str, file: &str) -> std::result::Result<String, Vec<Problem>> {
        String::from_utf8(self.bytes(field, file)?).map_err(|_| {
            vec![Problem {
                field: field.to_string(),
                words: format!("{file} could not be read as text"),
            }]
        })
    }
}

/// A module the person may switch on for a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    /// The name a project switches it on by: its id, which namespaces its kinds.
    pub name: String,
    pub title: String,
    pub about: String,
    /// Its kinds of thing and link, for the person to see.
    pub kinds: Vec<String>,
}

/// A module the app carries, as the Add-ons screen lists it (S116): ready, or refused with every
/// problem the validator found, each naming its field. A refused module never loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleState {
    /// Its id, or its folder's name when the manifest does not give one.
    pub name: String,
    pub title: String,
    pub about: String,
    pub version: String,
    /// D, B or X; empty when the manifest does not say.
    pub tier: String,
    pub kinds: Vec<String>,
    /// Why it was refused, one line per problem; empty when it loads.
    pub refused: Vec<String>,
    /// Installed but off (S117): why it cannot run here, and what would turn it on. None when it loads
    /// or was refused.
    pub off: Option<String>,
    /// Whether the person added it to the data folder, rather than the app carrying it.
    pub added: bool,
}

impl Loaded {
    pub(crate) fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Whether it holds the bytes of `file` of its folder.
    #[cfg(test)]
    pub(crate) fn holds(&self, file: &str) -> bool {
        self.files.contains_key(file)
    }

    /// A text file of its folder, when the app read it: carried as text, or named and read in.
    pub(crate) fn text(&self, file: &str) -> Option<&str> {
        std::str::from_utf8(self.files.get(file)?).ok()
    }

    /// What a project pins when it switches the module on (S311): a hash of its manifest and of every
    /// file of it the app read (S317), its content alone, so nothing but a change to the module changes
    /// it.
    pub(crate) fn pin(&self) -> String {
        let mut h = Sha256::new();
        let mut part = |bytes: &[u8]| {
            h.update((bytes.len() as u64).to_le_bytes());
            h.update(bytes);
        };
        part(self.json.as_bytes());
        for (file, bytes) in &self.files {
            part(file.as_bytes());
            part(bytes);
        }
        for (file, t) in &self.templates {
            part(file.as_bytes());
            part(&t.digest);
        }
        hex::encode(h.finalize())[..16].to_string()
    }

    /// The bytes of `file`, a template its document types name: the ones it holds, or read again from
    /// its folder and refused unless they are the bytes its pin covers, so no type is copied in from
    /// a template that changed after the module was read. A refused template's hash is forgotten, so
    /// one edited keeping its size and modified time is read through on the next load.
    fn template(&self, file: &str) -> Result<Option<Vec<u8>>> {
        if let Some(bytes) = self.files.get(file) {
            return Ok(Some(bytes.clone()));
        }
        let Some(t) = self.templates.get(file) else {
            return Ok(None);
        };
        let mut bytes = Vec::with_capacity(usize::try_from(t.size).unwrap_or(0));
        let read = open_listed(&t.dir, file, t.size)
            .and_then(|(opened, _)| stream(opened, t.size, |piece| bytes.extend_from_slice(piece)));
        match read {
            Ok((digest, len)) if digest == t.digest && len == t.size => Ok(Some(bytes)),
            _ => {
                forget_digest(&t.dir, file);
                Err(AppError::Work(Entry::new(
                    "app/module-changed",
                    format!(
                        "The module {}'s file {file} changed after the module was read, so its document types were not copied in.",
                        self.manifest.id
                    ),
                    "Try again.",
                )))
            }
        }
    }

    /// Its document types as the library shows them, for display only: as [`Loaded::document_types`]
    /// gives them, save that a template whose bytes changed since the module was read leaves its type
    /// without one, as a template the office crate refuses does, so the library is never refused whole
    /// for it (S317). Nothing copied into a project is taken from it.
    pub(crate) fn listed_types(&self) -> Vec<crate::doc_types::DocumentType> {
        self.types(|t| self.template(t).ok().flatten())
    }

    /// Its angles as a project copies them (S119): the default first, then the rest in the manifest's
    /// order, each with its chat framing.
    pub(crate) fn angles(&self) -> Vec<crate::angles::AngleCopy> {
        let m = &self.manifest;
        let mut list: Vec<&cc_sdk::Angle> = m.angles.iter().filter(|a| a.default).collect();
        list.extend(m.angles.iter().filter(|a| !a.default));
        list.into_iter()
            .map(|a| crate::angles::AngleCopy {
                id: format!("{}.{}", m.id, a.id),
                handle: a.handle.clone(),
                name: a.name.clone(),
                module: Some(m.id.clone()),
                framing: self.framings.get(&a.id).cloned().unwrap_or_default(),
            })
            .collect()
    }

    /// Its document types as a project copies them in (S120): each with its summary's text and, when it
    /// names one, its template's bytes, the ones its pin covers. A template the office crate refuses
    /// leaves the type without one; one whose bytes changed since the module was read refuses them all,
    /// so a pin never covers bytes it did not see (S317).
    pub(crate) fn document_types(&self) -> Result<Vec<crate::doc_types::DocumentType>> {
        let mut changed = None;
        let types = self.types(|t| match self.template(t) {
            Ok(bytes) => bytes,
            Err(e) => {
                changed.get_or_insert(e);
                None
            }
        });
        changed.map_or(Ok(types), Err)
    }

    /// Its document types, each with its summary and, when it names one, the template `bytes` gives
    /// for its file, unless the office crate refuses it.
    fn types(
        &self,
        mut bytes: impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Vec<crate::doc_types::DocumentType> {
        let m = &self.manifest;
        m.document_types
            .iter()
            .zip(&self.summaries)
            .map(|(d, summary)| {
                let template = match &d.template {
                    Some(t) => bytes(t).and_then(|bytes| {
                        let name = t.rsplit('/').next().unwrap_or(t).to_string();
                        crate::doc_types::check_template(&name, &bytes).ok()?;
                        Some(crate::doc_types::Template { name, bytes })
                    }),
                    None => None,
                };
                crate::doc_types::DocumentType {
                    id: format!("{}.{}", m.id, crate::doc_types::slug(&d.name)),
                    name: d.name.clone(),
                    module: Some(m.id.clone()),
                    recognise: d.recognise.clone(),
                    fields: d
                        .fields
                        .iter()
                        .map(crate::doc_types::TypeField::from_manifest)
                        .collect(),
                    summary: summary.clone(),
                    sensitivity: None,
                    sources: d.sources_show_as.map(Into::into).unwrap_or_default(),
                    marking: crate::doc_types::Marking::None,
                    template,
                }
            })
            .collect()
    }
}

fn bad(module: &str, why: impl std::fmt::Display) -> AppError {
    AppError::Work(Entry::new(
        "app/module-unreadable",
        format!("The module {module} could not be read ({why})."),
        "This is a fault in the app's build; report it.",
    ))
}

fn kinds_of(m: &Manifest) -> Vec<String> {
    m.overlays.iter().map(|o| o.name.clone()).collect()
}

/// Reads one module through the validator: its manifest and the files it names, each of which must be
/// in its folder and is read through one [`Reader`], so its pin covers each.
fn read(found: &Found) -> std::result::Result<Loaded, Vec<Problem>> {
    let json = found.json.as_ref().map_err(|p| vec![p.clone()])?;
    let m = cc_sdk::validate(json, &found.listing, &base())?;
    let reader = Reader::new(found);
    let prompt = |field: &str, value: &str| -> std::result::Result<String, Vec<Problem>> {
        if cc_sdk::is_file(value) {
            reader.text(field, value)
        } else {
            Ok(value.to_string())
        }
    };
    let guidance = m
        .extraction
        .guidance
        .as_deref()
        .map(|g| prompt("extraction.guidance", g))
        .transpose()?;
    let framings = m
        .angles
        .iter()
        .map(|a| {
            let framing = match &a.chat_framing {
                Some(f) => prompt(&format!("angles[{}].chatFraming", a.id), f)?,
                None => String::new(),
            };
            Ok((a.id.clone(), framing))
        })
        .collect::<std::result::Result<BTreeMap<_, _>, Vec<Problem>>>()?;
    let harness = m
        .harness
        .iter()
        .map(|(path, file)| {
            Ok((
                path.clone(),
                reader.text(&format!("harness[{path:?}]"), file)?,
            ))
        })
        .collect::<std::result::Result<Tree, Vec<Problem>>>()?;
    let mut summaries = Vec::new();
    for (i, d) in m.document_types.iter().enumerate() {
        let at = format!("documentTypes[{i}]");
        summaries.push(match &d.summary {
            Some(s) => prompt(&format!("{at}.summary"), s)?,
            None => String::new(),
        });
        if let Some(t) = &d.template {
            let field = format!("{at}.template");
            reader.hash(&field, t).map_err(|_| {
                vec![Problem {
                    field,
                    words: format!(
                        "{t}, the template of the document type {}, could not be read",
                        d.name
                    ),
                }]
            })?;
        }
    }
    Ok(Loaded {
        manifest: m,
        json: json.clone(),
        guidance,
        harness,
        code: None,
        files: reader.read.into_inner(),
        templates: reader.hashed.into_inner(),
        framings,
        summaries,
    })
}

/// Reads one module whose folder holds only these text files. A module the validator refuses is
/// refused in its words, every problem named.
#[cfg(test)]
pub(crate) fn load(folder: &str, json: &str, files: &[(&str, &str)]) -> Result<Loaded> {
    let found = Found {
        folder: folder.to_string(),
        json: Ok(json.to_string()),
        listing: Folder::of(
            files
                .iter()
                .map(|(f, t)| ((*f).to_string(), t.len() as u64)),
        ),
        texts: files
            .iter()
            .map(|(f, t)| ((*f).to_string(), (*t).to_string()))
            .collect(),
        dir: None,
    };
    read(&found).map_err(|problems| {
        let words: Vec<String> = problems.iter().map(ToString::to_string).collect();
        bad(folder, words.join("; "))
    })
}

/// Sorts the modules found into those that load and how each is listed. A module the validator
/// refuses, or one giving an id another module has already taken, never loads and says why. One that
/// reads but cannot run here (tier X; tier B without its code, or added from a folder) is installed but
/// off, keeps its id, and says why (S117).
pub(crate) fn sort(found: &[Found], code: &Registry) -> (Vec<Loaded>, Vec<ModuleState>) {
    let mut loaded: Vec<Loaded> = Vec::new();
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut listed = Vec::new();
    for f in found {
        let added = f.dir.is_some();
        match read(f) {
            Ok(l) if taken.contains(&l.manifest.id) => {
                listed.push(refused_state(
                    f,
                    vec![format!(
                        "id: another module the app carries is already {}",
                        l.manifest.id
                    )],
                ));
            }
            Ok(mut l) => {
                let m = &l.manifest;
                taken.insert(m.id.clone());
                let off = match m.tier {
                    Tier::D => None,
                    Tier::X => Some(TIER_X_OFF.to_string()),
                    Tier::B if added => Some(ADDED_TIER_B.to_string()),
                    Tier::B => match code.code.get(&m.id) {
                        None => Some(NO_CODE.to_string()),
                        Some(c) => {
                            let unfit = cc_sdk::fits(m, c.as_ref());
                            if unfit.is_empty() {
                                l.code = Some(c.clone());
                                None
                            } else {
                                let words: Vec<String> =
                                    unfit.iter().map(ToString::to_string).collect();
                                Some(format!(
                                    "Its code does not fit its manifest, so it stays off: {}.",
                                    words.join("; ")
                                ))
                            }
                        }
                    },
                };
                let m = &l.manifest;
                listed.push(ModuleState {
                    name: m.id.clone(),
                    title: m.title.clone(),
                    about: m.about.clone(),
                    version: m.version.clone(),
                    tier: m.tier.letter().to_string(),
                    kinds: kinds_of(m),
                    refused: Vec::new(),
                    off: off.clone(),
                    added,
                });
                if off.is_none() {
                    loaded.push(l);
                }
            }
            Err(problems) => listed.push(refused_state(
                f,
                problems.iter().map(ToString::to_string).collect(),
            )),
        }
    }
    (loaded, listed)
}

/// How a refused module is listed: what its manifest says of itself, as far as it can be read.
fn refused_state(found: &Found, refused: Vec<String>) -> ModuleState {
    let v: serde_json::Value = found
        .json
        .as_ref()
        .ok()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default();
    let said = |key: &str| {
        v.get(key)
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    let id = said("id");
    ModuleState {
        name: if id.is_empty() {
            found.folder.clone()
        } else {
            id
        },
        title: said("title"),
        about: said("about"),
        version: said("version"),
        tier: said("tier"),
        kinds: Vec::new(),
        refused,
        off: None,
        added: found.dir.is_some(),
    }
}

impl Modules {
    /// The modules the binary carries alone, with no folder of the person's and no code compiled in.
    pub fn carried() -> Self {
        Self::default()
    }

    /// The modules the binary carries, those the person adds as folders to `added`, and `code`.
    pub fn new(added: impl Into<PathBuf>, code: Registry) -> Self {
        Self {
            added: Some(added.into()),
            code,
        }
    }

    /// These modules with `code` as the tier B code compiled in.
    pub fn with_code(mut self, code: Registry) -> Self {
        self.code = code;
        self
    }

    /// The folder the person adds their own modules to, one folder each, when there is one.
    pub fn added_folder(&self) -> Option<&Path> {
        self.added.as_deref()
    }

    /// Every module, found now: those the binary carries first, then each folder in the added folder
    /// holding a manifest, by name. A missing added folder adds none.
    fn found(&self) -> Vec<Found> {
        let mut found: Vec<Found> = MODULES.iter().map(Found::carried).collect();
        if let Some(dir) = &self.added {
            let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && !p
                            .file_name()
                            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                        && p.join(cc_sdk::MANIFEST_FILE).is_file()
                })
                .collect();
            dirs.sort();
            found.extend(dirs.iter().map(|d| Found::on_disk(d)));
        }
        found
    }

    fn sorted(&self) -> (Vec<Loaded>, Vec<ModuleState>) {
        sort(&self.found(), &self.code)
    }

    /// Every module, as the Add-ons screen lists it: those that load, those installed but off and those
    /// refused, each with why.
    pub fn listing(&self) -> Vec<ModuleState> {
        self.sorted().1
    }

    /// The modules that load: those the validator accepts that can run here.
    fn loaded(&self) -> Vec<Loaded> {
        self.sorted().0
    }

    /// Every module that loads, as the app reads it.
    pub(crate) fn loaded_modules(&self) -> Vec<Loaded> {
        self.loaded()
    }

    /// The manifest of the module `id` among those that load here: the module an angle file sits over,
    /// as `harness check-angle` reads it (S121).
    pub fn manifest_of(&self, id: &str) -> Option<Manifest> {
        self.loaded()
            .into_iter()
            .find(|l| l.manifest.id == id)
            .map(|l| l.manifest)
    }

    /// Every module that loads, which a person may switch on: one refused, or installed but off, is
    /// never offered.
    pub fn available(&self) -> Result<Vec<ModuleInfo>> {
        Ok(available_in(&self.loaded()))
    }

    /// The module base, H0, of the modules this project has switched on.
    pub(crate) fn base_in(&self, store: &ProjectStore) -> Result<Tree> {
        base_of(&self.loaded(), &active(store)?)
    }

    /// The harness of this project's switched-on modules alone: the pinned core and their base, with
    /// nothing learned or adopted over it. A run's harness is [`crate::App::harness_of`].
    pub fn base_harness_of(&self, store: &ProjectStore) -> Result<Assembled> {
        harness_from(&self.loaded(), &active(store)?)
    }

    /// The ontology of a project with these modules switched on: the base and theirs.
    pub fn ontology_with(&self, active: &[String]) -> Result<Ontology> {
        ontology_from(&self.loaded(), active)
    }

    /// A project's ontology: the base, its switched-on modules', and the categories of its own
    /// that are in force (S365). Those are no part of what extraction and the skim are told.
    pub fn ontology_of(&self, store: &ProjectStore) -> Result<Ontology> {
        cc_graph::project_ontology(store, &self.shared_ontology_of(store)?)
            .map_err(crate::work::graph_error)
    }

    /// The part of a project's ontology that is not its own: the base and its switched-on modules'.
    pub fn shared_ontology_of(&self, store: &ProjectStore) -> Result<Ontology> {
        self.ontology_with(&active(store)?)
    }

    /// Switches a module on or off for a project. A module that does not load is refused, in words
    /// naming those that do.
    pub fn set(&self, store: &ProjectStore, name: &str, on: bool) -> Result<()> {
        let known = self.available()?;
        if on && !known.iter().any(|m| m.name == name) {
            let names: Vec<String> = known.iter().map(|m| m.name.clone()).collect();
            return Err(AppError::Work(Entry::new(
                "app/no-such-module",
                format!("There is no module called {name} that can run here."),
                format!("The modules are: {}.", names.join(", ")),
            )));
        }
        store.migrate(crate::MIGRATIONS)?;
        if on {
            let loaded = self.loaded();
            let module = loaded.iter().find(|l| l.manifest.id == name);
            // Read before anything is written, so a template that changed since it was pinned leaves
            // the project as it was.
            let types = module.map(Loaded::document_types).transpose()?;
            // The first module a project uses is its primary; any after it is a secondary (S118). It
            // keeps the version and hash it is switched on with (S311). assumption (S311): the pin is
            // only recorded and reported; a module that differs from it changes nothing, as the drift
            // offer is parked (ADR 0107). One already on keeps its pin; switched off and on, it is
            // pinned afresh.
            let added = store.db().exec(
                "INSERT OR IGNORE INTO project_module (name, role, version, hash) VALUES (?1, CASE WHEN
                 EXISTS (SELECT 1 FROM project_module WHERE role = 'primary') THEN 'secondary'
                 ELSE 'primary' END, ?2, ?3)",
                &[
                    name.into(),
                    module.map_or(Val::Null, |l| l.manifest.version.clone().into()),
                    module.map_or(Val::Null, |l| l.pin().into()),
                ],
            )?;
            // Its angles join the project's, its default first, up to the cap (S119).
            if added > 0
                && let Some(l) = module
            {
                crate::angles::fill(self, store, &l.angles())?;
                // And its document types are copied in, each one the project does not hold (S120).
                crate::doc_types::fill(store, types.as_deref().unwrap_or_default())?;
            }
        } else {
            store
                .db()
                .exec("DELETE FROM project_module WHERE name = ?", &[name.into()])?;
        }
        Ok(())
    }

    /// Makes `name` the project's primary module, its Main pack, switching it on when it is not; the
    /// primary before it stays on as a secondary (S118). A module that does not load is refused.
    pub fn set_primary(&self, store: &ProjectStore, name: &str) -> Result<()> {
        self.set(store, name, true)?;
        store.db().tx(|tx| -> Result<()> {
            tx.exec(
                "UPDATE project_module SET role = 'secondary' WHERE role = 'primary' AND name <> ?1",
                &[name.into()],
            )?;
            tx.exec(
                "UPDATE project_module SET role = 'primary' WHERE name = ?1",
                &[name.into()],
            )?;
            Ok(())
        })
    }

    /// Each module a project uses, by name, with the version and the hash it was switched on with and
    /// how the module as it loads now compares (S311). A module that no longer loads is gone, whether
    /// or not its pin was recorded. assumption (S311): this only reports; nothing acts on a difference.
    pub fn pins(&self, store: &ProjectStore) -> Result<Vec<Pin>> {
        store.migrate(crate::MIGRATIONS)?;
        let loaded = self.loaded();
        store
            .db()
            .rows(
                "SELECT name, version, hash FROM project_module ORDER BY name",
                &[],
            )?
            .iter()
            .map(|r| {
                let name = r.text(0)?.to_string();
                let version = r.opt_text(1)?.map(str::to_string);
                let hash = r.opt_text(2)?.map(str::to_string);
                let now = match (
                    loaded.iter().find(|l| l.manifest.id == name),
                    &version,
                    &hash,
                ) {
                    (None, _, _) => Pinned::Gone,
                    (Some(_), None, _) | (Some(_), _, None) => Pinned::NotRecorded,
                    (Some(l), Some(v), Some(h)) if *v == l.manifest.version && *h == l.pin() => {
                        Pinned::Same
                    }
                    (Some(_), Some(_), Some(_)) => Pinned::Changed,
                };
                Ok(Pin {
                    name,
                    version,
                    hash,
                    now,
                })
            })
            .collect()
    }

    /// What a run in this project works within now (S118): the general angle with no primary module,
    /// or one whose manifest gives no default angle; else the primary's default angle, by
    /// `module.angle`. Its modules, primary first.
    pub fn framing(&self, store: &ProjectStore) -> Result<Framing> {
        let roles = roles(store)?;
        let loaded = self.loaded();
        let angle = roles
            .iter()
            .find(|(_, r)| *r == Role::Primary)
            .and_then(|(name, _)| {
                let l = loaded.iter().find(|l| &l.manifest.id == name)?;
                let a = l.manifest.angles.iter().find(|a| a.default)?;
                Some(format!("{name}.{}", a.id))
            })
            .unwrap_or_else(|| GENERAL_ANGLE.to_string());
        Ok(Framing {
            angle,
            modules: roles.into_iter().map(|(n, _)| n).collect(),
            angles: Vec::new(),
        })
    }

    /// What the tier B checks of the modules switched on find in `view` (S117), each finding accepted
    /// by the host first ([`cc_sdk::accept`]); a finding refused is said in words, never written.
    pub fn findings(&self, active: &[String], view: &View) -> (Vec<Finding>, Vec<String>) {
        findings_in(&self.loaded(), active, view)
    }
}

/// What the tier B checks of the switched-on modules among `modules` find in `view`, and the words
/// for each finding the host refused.
pub(crate) fn findings_in(
    modules: &[Loaded],
    active: &[String],
    view: &View,
) -> (Vec<Finding>, Vec<String>) {
    let mut kept = Vec::new();
    let mut refused = Vec::new();
    for l in modules.iter().filter(|l| active.contains(&l.manifest.id)) {
        let Some(code) = &l.code else {
            continue;
        };
        let (k, r) = cc_sdk::run_checks(&l.manifest, code.as_ref(), view);
        kept.extend(k);
        refused.extend(r.iter().map(|p| format!("{}: {p}", l.manifest.id)));
    }
    kept.sort();
    (kept, refused)
}

/// The modules the app carries that load: those the validator accepts. A refused one is listed,
/// never loaded; a module the person added as a folder is not among them.
pub(crate) fn loaded() -> Result<Vec<Loaded>> {
    Ok(Modules::carried().loaded())
}

/// The module base, H0, of the modules switched on: each one's harness files, none when none declares
/// one. Two modules giving the same path are refused, naming both, rather than one silently winning.
pub(crate) fn base_of(modules: &[Loaded], active: &[String]) -> Result<Tree> {
    let mut base: BTreeMap<String, (String, String)> = BTreeMap::new();
    for l in modules.iter().filter(|l| active.contains(&l.manifest.id)) {
        for (path, text) in l.harness.files() {
            if let Some((other, _)) = base.get(path) {
                return Err(AppError::Work(Entry::new(
                    "app/module-harness-clash",
                    format!(
                        "The modules {other} and {} both give the harness's {path}.",
                        l.manifest.id
                    ),
                    "Switch one of them off for this project.",
                )));
            }
            base.insert(path.clone(), (l.manifest.id.clone(), text.clone()));
        }
    }
    Ok(base.into_iter().map(|(p, (_, t))| (p, t)).collect())
}

/// The harness a run works by with these modules switched on (S030): the pinned core and their base,
/// H0, with nothing learned or adopted over it. A base the harness's validator refuses is refused in
/// its words.
pub(crate) fn harness_from(modules: &[Loaded], active: &[String]) -> Result<Assembled> {
    assembled(
        &base_of(modules, active)?,
        &Layer::default(),
        &Layer::default(),
    )
}

/// The harness of the pinned core, the module base `h0`, the person's `learned` layer and the
/// project's `adopted` one (S030, S102). A base the validator refuses is refused in its words; a
/// learned or adopted layer it refuses, or one built on another base, is left out and said to be.
pub(crate) fn assembled(h0: &Tree, learned: &Layer, adopted: &Layer) -> Result<Assembled> {
    cc_core::assemble(&Tree::pinned(), h0, learned, adopted).map_err(|refusals| {
        let words: Vec<&str> = refusals.iter().map(|r| r.words.as_str()).collect();
        AppError::Work(Entry::new(
            "app/module-harness-refused",
            format!(
                "The harness of the modules switched on here was refused: {}",
                words.join(" ")
            ),
            "Switch the module off for this project, and report it.",
        ))
    })
}

/// The modules among `modules` as a project is offered them.
pub(crate) fn available_in(modules: &[Loaded]) -> Vec<ModuleInfo> {
    modules
        .iter()
        .map(|l| ModuleInfo {
            name: l.manifest.id.clone(),
            title: l.manifest.title.clone(),
            about: l.manifest.about.clone(),
            kinds: kinds_of(&l.manifest),
        })
        .collect()
}

/// The ontology of a project with the modules among `modules` in `active` switched on: the base and
/// theirs.
pub(crate) fn ontology_from(modules: &[Loaded], active: &[String]) -> Result<Ontology> {
    let mut o = Ontology::base();
    for l in modules.iter().filter(|l| active.contains(&l.manifest.id)) {
        let (m, guidance) = (&l.manifest, &l.guidance);
        let oops = |x: cc_graph::OverlayError| bad(&m.id, format!("{x:?}"));
        for k in m.overlays.iter().filter(|k| k.link.is_none()) {
            o = o
                .with_node_overlay(&k.name, k.refines.as_deref().unwrap_or_default())
                .map_err(oops)?;
        }
        for k in &m.overlays {
            let Some(ends) = &k.link else {
                continue;
            };
            o = o
                .with_edge_overlay(&k.name, k.refines.as_deref())
                .map_err(oops)?;
            let (from, to): (Vec<&str>, Vec<&str>) = (
                ends.from.iter().map(String::as_str).collect(),
                ends.to.iter().map(String::as_str).collect(),
            );
            o = o.with_ends(&k.name, &from, &to);
        }
        if let Some(g) = &guidance {
            o = o.with_guidance(g);
        }
    }
    Ok(o)
}

/// The modules a project has switched on, by name.
pub fn active(store: &ProjectStore) -> Result<Vec<String>> {
    store.migrate(crate::MIGRATIONS)?;
    Ok(store
        .db()
        .rows("SELECT name FROM project_module ORDER BY name", &[])?
        .iter()
        .map(|r| r.text(0).map(str::to_string))
        .collect::<std::result::Result<_, _>>()?)
}
