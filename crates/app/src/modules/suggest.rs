//! The suggestion card (S118): when files arrive, System One is asked one choice question over the
//! descriptions of the modules a project could use, from its files' names and opening text. What fits
//! is kept as one pending suggestion the person accepts or declines; nothing is switched on unasked.
//! The best accepted module becomes the project's primary when it has none, the rest secondary. Later,
//! a module that fits better than every one the project uses is offered once, as a secondary, and a
//! decline is remembered: a module is offered to a project once, whatever the person said.

use super::{Modules, Role, active, primary};
use crate::{App, AppError, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_models::{Answer, DecisionModel, OllamaSystemOne, Question};
use cc_store::{ProjectStore, StoreError, Val};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

/// The least System One's probability for a module that offers it (an `assumption`, to be measured on
/// real folders with the rest of the suggestion).
pub const OFFER_LINE: f64 = 0.25;

/// The most modules one card offers.
pub const OFFER_MAX: usize = 3;

/// What the card says when no module fits the files.
pub const NONE_FITS: &str =
    "No pack fits these files, so the project goes on with the general perspective.";

/// The option of the choice question that no module fits: never a module's id, which is kebab case.
const NONE_KEY: &str = "(none)";

/// The most files described to System One, and the characters of each one's opening text.
const FILES_MAX: usize = 24;
const OPENING_CHARS: usize = 240;

/// The most files looked at in a project's folders, for whether new ones have arrived.
const WALK_MAX: usize = 2_000;

/// The extensions read as plain text for a file not yet mapped.
const TEXT_KINDS: &[&str] = &["md", "txt", "csv", "markdown", "text"];

/// A module the card offers, with how well System One found it fits.
#[derive(Debug, Clone, PartialEq)]
pub struct Offered {
    pub name: String,
    pub title: String,
    pub about: String,
    pub fit: f64,
}

/// What the suggestion card shows for a project.
#[derive(Debug, Clone, PartialEq)]
pub enum Suggestion {
    /// No card.
    Nothing,
    /// Modules to accept or decline, best first. With `adds`, the project already uses a module and
    /// the one offered joins as a secondary, "Also used".
    Offer { modules: Vec<Offered>, adds: bool },
    /// No module fits the files: the project goes on with the general angle.
    NoneFits,
    /// No suggestion could be made: "Choose a pack yourself", and what the suggestion needs.
    Cannot { why: String },
}

impl Suggestion {
    /// The card's words.
    pub fn words(&self) -> String {
        match self {
            Suggestion::Nothing => String::new(),
            Suggestion::Offer { modules, adds: true } => match modules.first() {
                Some(m) => format!(
                    "{} fits these files better than the packs this project uses. Add it as Also used? You are asked once.",
                    m.title
                ),
                None => String::new(),
            },
            Suggestion::Offer { .. } => "These packs fit the files you added. Accept those you want: the best match becomes the Main pack, the rest Also used.".to_string(),
            Suggestion::NoneFits => NONE_FITS.to_string(),
            Suggestion::Cannot { why } => format!("Choose a pack yourself: {why}"),
        }
    }
}

/// Why a suggestion could not be made with no System One model on a host the project may use.
pub(crate) fn no_system_one() -> String {
    format!(
        "the suggestion needs the System One decision model, {}, on this computer or on a host this project may use.",
        crate::SYSTEM_ONE_MODEL
    )
}

fn now() -> i64 {
    i64::try_from(crate::work::now_secs()).unwrap_or(0)
}

/// Each module ever offered to the project, by name: its state and fit.
fn offers(store: &ProjectStore) -> Result<BTreeMap<String, (String, f64)>> {
    store.migrate(crate::MIGRATIONS)?;
    store
        .db()
        .rows("SELECT name, state, fit FROM module_offer", &[])?
        .iter()
        .map(|r| Ok((r.text(0)?.to_string(), (r.text(1)?.to_string(), r.real(2)?))))
        .collect()
}

/// What the last suggestion was asked from, what it said when it offered nothing, and why.
type Asked = (String, Option<String>, Option<String>);

/// What the last suggestion was asked from, and what it said when it offered nothing.
fn asked(store: &ProjectStore) -> Result<Option<Asked>> {
    let rows = store.db().rows(
        "SELECT files, said, why FROM module_asked WHERE id = 1",
        &[],
    )?;
    let Some(r) = rows.first() else {
        return Ok(None);
    };
    Ok(Some((
        r.text(0)?.to_string(),
        r.opt_text(1)?.map(str::to_string),
        r.opt_text(2)?.map(str::to_string),
    )))
}

fn keep_asked(store: &ProjectStore, files: &str, said: Option<(&str, &str)>) -> Result<()> {
    let (said, why) = match said {
        Some((s, w)) => (Val::from(s.to_string()), Val::from(w.to_string())),
        None => (Val::Null, Val::Null),
    };
    store.db().exec(
        "INSERT INTO module_asked (id, files, said, why) VALUES (1, ?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET files = excluded.files, said = excluded.said, why = excluded.why",
        &[files.to_string().into(), said, why],
    )?;
    Ok(())
}

/// What the card shows now: the pending offer, else what the last suggestion said when it offered
/// nothing. A pending module that no longer loads is left off it.
pub fn suggestion(modules: &Modules, store: &ProjectStore) -> Result<Suggestion> {
    let offered = offers(store)?;
    let available = modules.available()?;
    let mut pending: Vec<Offered> = offered
        .iter()
        .filter(|(_, (state, _))| state == "pending")
        .filter_map(|(name, (_, fit))| {
            let m = available.iter().find(|m| &m.name == name)?;
            Some(Offered {
                name: name.clone(),
                title: m.title.clone(),
                about: m.about.clone(),
                fit: *fit,
            })
        })
        .collect();
    if !pending.is_empty() {
        pending.sort_by(|a, b| b.fit.total_cmp(&a.fit).then(a.name.cmp(&b.name)));
        return Ok(Suggestion::Offer {
            modules: pending,
            adds: !active(store)?.is_empty(),
        });
    }
    Ok(match asked(store)? {
        Some((_, Some(said), _)) if said == "none-fits" => Suggestion::NoneFits,
        Some((_, Some(said), why)) if said == "cannot" => Suggestion::Cannot {
            why: why.unwrap_or_default(),
        },
        _ => Suggestion::Nothing,
    })
}

/// Accepts `names` from the pending offer (S118): each is switched on, the best fitting the project's
/// primary when it has none and the rest secondary; any other pending module is declined, and
/// remembered as declined. A name not on the card is refused.
pub fn accept(modules: &Modules, store: &ProjectStore, names: &[String]) -> Result<()> {
    let offered = offers(store)?;
    let pending: Vec<(&String, f64)> = offered
        .iter()
        .filter(|(_, (s, _))| s == "pending")
        .map(|(n, (_, f))| (n, *f))
        .collect();
    let mut chosen: Vec<(&String, f64)> = Vec::new();
    for name in names {
        match pending.iter().find(|(n, _)| *n == name) {
            Some(p) => chosen.push(*p),
            None => {
                return Err(AppError::Work(Entry::new(
                    "app/module-not-offered",
                    format!("The pack {name} is not on the suggestion card, so nothing changed."),
                    "Accept a pack the card offers, or switch it on yourself in the project's settings.",
                )));
            }
        }
    }
    chosen.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    let has_primary = primary(store)?.is_some();
    for (i, (name, _)) in chosen.iter().enumerate() {
        if i == 0 && !has_primary {
            modules.set_primary(store, name)?;
        } else {
            modules.set(store, name, true)?;
            store.db().exec(
                "UPDATE project_module SET role = ?2 WHERE name = ?1",
                &[(*name).clone().into(), Role::Secondary.as_str().into()],
            )?;
        }
    }
    let at = Val::Int(now());
    for (name, _) in &pending {
        let state = if chosen.iter().any(|(n, _)| n == name) {
            "accepted"
        } else {
            "declined"
        };
        store.db().exec(
            "UPDATE module_offer SET state = ?2, decided_at = ?3 WHERE name = ?1",
            &[(*name).clone().into(), state.into(), at.clone()],
        )?;
    }
    clear_said(store)
}

/// Declines the pending offer, each module on it remembered as declined and never offered to the
/// project again; a card that offered nothing is put away.
pub fn decline(store: &ProjectStore) -> Result<()> {
    store.migrate(crate::MIGRATIONS)?;
    store.db().exec(
        "UPDATE module_offer SET state = 'declined', decided_at = ?1 WHERE state = 'pending'",
        &[Val::Int(now())],
    )?;
    clear_said(store)
}

fn clear_said(store: &ProjectStore) -> Result<()> {
    store.db().exec(
        "UPDATE module_asked SET said = NULL, why = NULL WHERE id = 1",
        &[],
    )?;
    Ok(())
}

/// A project's files as System One is shown them, at most [`FILES_MAX`]: each mapped document's path
/// and the opening of its text, then the files in its folders not yet mapped, by name, with the
/// opening of those that are plain text. And a fingerprint of every file name found, by which the
/// suggestion knows whether files have arrived since it was last asked.
pub fn files_of(store: &ProjectStore) -> Result<(Vec<(String, String)>, String)> {
    let mut described: BTreeMap<String, String> = BTreeMap::new();
    let docs = cc_ingest::folder_documents(store)?;
    for d in &docs {
        if described.len() >= FILES_MAX {
            break;
        }
        let opening = cc_ingest::chunks(store, &d.id)?
            .first()
            .map(|c| cut(&c.text))
            .unwrap_or_default();
        described.insert(d.path.clone(), opening);
    }
    let mut names: Vec<String> = docs.iter().map(|d| d.path.clone()).collect();
    for f in crate::folders::folders(store)? {
        let mut found = Vec::new();
        walk(&f.path, &f.path, 0, &mut found);
        for (path, rel) in found {
            let name = format!("{}{rel}", f.prefix);
            if described.len() < FILES_MAX && !described.contains_key(&name) {
                described.insert(name.clone(), opening_of(&path));
            }
            names.push(name);
        }
    }
    names.sort();
    names.dedup();
    let mut h = Sha256::new();
    for n in &names {
        h.update(n.as_bytes());
        h.update([0]);
    }
    Ok((described.into_iter().collect(), hex::encode(h.finalize())))
}

/// The opening of a plain text file, or nothing for another kind.
fn opening_of(path: &Path) -> String {
    let kind = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !TEXT_KINDS.contains(&kind.as_str()) {
        return String::new();
    }
    use std::io::Read;
    let mut buf = vec![0u8; 2_048];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    cut(&String::from_utf8_lossy(&buf[..n]))
}

fn cut(text: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match one.char_indices().nth(OPENING_CHARS) {
        Some((i, _)) => format!("{}…", &one[..i]),
        None => one,
    }
}

/// Every file under `dir`, hidden ones and links left out, at most [`WALK_MAX`], with its path from
/// `root`.
fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(std::path::PathBuf, String)>) {
    if depth > cc_ingest::MAX_DEPTH {
        return;
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = read.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        if out.len() >= WALK_MAX {
            return;
        }
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        if meta.is_dir() {
            walk(root, &e.path(), depth + 1, out);
        } else if meta.is_file() {
            let rel = e
                .path()
                .strip_prefix(root)
                .map(|p| {
                    p.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/")
                })
                .unwrap_or_default();
            out.push((e.path(), rel));
        }
    }
}

/// What System One is shown: the files, each by name with its opening, at most `limit` characters.
fn state_of(files: &[(String, String)], limit: usize) -> String {
    let mut s = String::from("The project's files, each by name with the opening of its text:\n");
    for (name, opening) in files {
        let line = if opening.is_empty() {
            format!("- {name}\n")
        } else {
            format!("- {name}: {opening}\n")
        };
        if s.len() + line.len() > limit {
            break;
        }
        s.push_str(&line);
    }
    s
}

/// The most characters of the files' description System One is shown.
const STATE_CHARS: usize = 6_000;

/// The question System One is asked: which module fits the files, each option a module's description.
pub(crate) const QUESTION: &str = "pack";

fn question(options: &[&crate::modules::ModuleInfo]) -> Question {
    let mut criteria: BTreeMap<String, String> = options
        .iter()
        .map(|m| {
            (
                m.name.clone(),
                format!(
                    "{}: {} Its kinds: {}.",
                    m.title,
                    m.about,
                    m.kinds.join(", ")
                ),
            )
        })
        .collect();
    criteria.insert(
        NONE_KEY.to_string(),
        "None of these: the files are general, or about something no pack here covers.".into(),
    );
    Question::Choice {
        instructions: "Which pack fits these files best? A pack frames a project's documents with the kinds of thing its field reads in them. Choose none when no pack fits.".into(),
        criteria,
    }
}

impl App {
    /// Asks System One which modules fit the project's files, once files have arrived since it was
    /// last asked (S118), and gives what the card now shows. Nothing is asked while an offer waits for
    /// the person, when every module has been on or offered, or when the project has no files. With no
    /// System One model on a host the project may use, the card says "Choose a pack yourself" and what
    /// the suggestion needs. Nothing is switched on here.
    pub async fn suggest_modules(&self, project: &str) -> Result<Suggestion> {
        let entry = self
            .person
            .projects()?
            .into_iter()
            .find(|p| p.id == project)
            .ok_or_else(|| StoreError::NoSuchProject(project.to_string()))?;
        let store = self.open_project(project)?;
        let offered = offers(&store)?;
        // An offer waiting for the person is shown again, never asked over; one whose modules no
        // longer load is passed over.
        if let shown @ Suggestion::Offer { .. } = suggestion(&self.modules, &store)? {
            return Ok(shown);
        }
        let on = active(&store)?;
        let available = self.modules.available()?;
        let candidates: Vec<&crate::modules::ModuleInfo> = available
            .iter()
            .filter(|m| !on.contains(&m.name) && !offered.contains_key(&m.name))
            .collect();
        let (files, fingerprint) = files_of(&store)?;
        if candidates.is_empty() || files.is_empty() {
            return suggestion(&self.modules, &store);
        }
        let mut key: Vec<String> = candidates.iter().map(|m| m.name.clone()).collect();
        key.extend(on.iter().map(|n| format!("on:{n}")));
        let key = format!("{fingerprint} {}", key.join(","));
        if asked(&store)?.is_some_and(|(k, _, _)| k == key) {
            return suggestion(&self.modules, &store);
        }
        // System One answers through Ollama's `/v1/systemone`, so its route is always an Ollama host,
        // and only one the project's level allows: it reads the project's files.
        let routes = self.routes(self.level(&entry)).await?;
        let cannot = |why: String| -> Result<Suggestion> {
            // Kept with no key, so the next arrival asks again.
            keep_asked(&store, "", Some(("cannot", &why)))?;
            Ok(Suggestion::Cannot { why })
        };
        let Some((s1r, s1c)) = routes
            .system_one()
            .and_then(|r| r.client.ollama().map(|c| (r, c)))
        else {
            return cannot(no_system_one());
        };
        let s1 = OllamaSystemOne::new(
            s1c.clone().for_project(Some(project.to_string())),
            s1r.model.clone(),
        );
        let mut options: Vec<&crate::modules::ModuleInfo> =
            available.iter().filter(|m| on.contains(&m.name)).collect();
        options.extend(candidates.iter().copied());
        let questions: BTreeMap<String, Question> =
            [(QUESTION.to_string(), question(&options))].into();
        let answers = match s1.decide(&state_of(&files, STATE_CHARS), &questions).await {
            Ok(a) => a,
            Err(e) => {
                return cannot(format!(
                    "the decision model could not be asked ({}).",
                    e.entry().message.trim_end_matches('.')
                ));
            }
        };
        let probabilities = match answers.get(QUESTION) {
            Some(Answer::Choice { probabilities, .. }) => probabilities.clone(),
            Some(Answer::TooLong) => {
                return cannot(
                    "the files' names and openings are longer than the decision model reads."
                        .into(),
                );
            }
            _ => return cannot("the decision model gave no choice.".into()),
        };
        let fit = |name: &str| probabilities.get(name).copied().unwrap_or(0.0);
        let mut fitting: Vec<(&crate::modules::ModuleInfo, f64)> = candidates
            .iter()
            .map(|m| (*m, fit(&m.name)))
            .filter(|(_, f)| *f >= OFFER_LINE)
            .collect();
        fitting.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.name.cmp(&b.0.name)));
        if on.is_empty() {
            fitting.truncate(OFFER_MAX);
        } else {
            // A better fit than every module the project uses, offered alone.
            let best_on = on.iter().map(|n| fit(n)).fold(0.0, f64::max);
            fitting.retain(|(_, f)| *f > best_on);
            fitting.truncate(1);
        }
        if fitting.is_empty() {
            keep_asked(&store, &key, on.is_empty().then_some(("none-fits", "")))?;
            return suggestion(&self.modules, &store);
        }
        let at = Val::Int(now());
        for (m, f) in &fitting {
            store.db().exec(
                "INSERT INTO module_offer (name, fit, state, offered_at) VALUES (?1, ?2, 'pending', ?3)",
                &[m.name.clone().into(), Val::Real(*f), at.clone()],
            )?;
        }
        keep_asked(&store, &key, None)?;
        suggestion(&self.modules, &store)
    }

    /// The framing a run of `project` had, as kept (S118).
    pub fn framing_of_run(&self, project: &str, run: &str) -> Result<Option<super::Framing>> {
        super::framing_of_run(&self.open_project(project)?, run)
    }
}
