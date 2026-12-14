//! A skill's checklist (S220, `assumption`): a skill that says what an item of its work is gives the project
//! a checklist at its first use there, drawn from the project's documents by one model call; each item a
//! title, a weight where the work gives one, and whether it is done. Kept in the project's own file. No word
//! of any skill's work is here: what an item is comes from the skill.

use crate::{App, AppError, Result};
use cc_store::{ProjectStore, Val};
use serde_json::{Value, json};

/// The table this module owns in a project's file.
pub(crate) const STEP: &str = "CREATE TABLE checklist_item (
    n INTEGER PRIMARY KEY,
    skill TEXT NOT NULL CHECK (length(trim(skill)) > 0),
    title TEXT NOT NULL CHECK (length(trim(title)) > 0),
    weight TEXT,
    done INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1))
);";

/// The most characters of the project's documents the drawing call is shown (`assumption`).
pub const CHECKLIST_SOURCE_CHARS: usize = 40_000;

/// The most items a checklist holds.
pub const CHECKLIST_ITEMS: usize = 60;

/// One item of a checklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub title: String,
    pub weight: Option<String>,
    pub done: bool,
}

/// A project's checklist: the skill that gave it, and its items in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checklist {
    pub skill: String,
    pub items: Vec<Item>,
}

impl Checklist {
    /// Its progress in words: "7 of 12".
    pub fn progress(&self) -> String {
        let done = self.items.iter().filter(|i| i.done).count();
        format!("{done} of {}", self.items.len())
    }
}

/// The project's checklist, if a skill has given it one.
pub fn checklist_in(store: &ProjectStore) -> Result<Option<Checklist>> {
    store.migrate(crate::MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT skill, title, weight, done FROM checklist_item ORDER BY n",
        &[],
    )?;
    let mut skill = String::new();
    let mut items = Vec::new();
    for r in &rows {
        skill = r.text(0)?.to_string();
        items.push(Item {
            title: r.text(1)?.to_string(),
            weight: r.opt_text(2)?.map(str::to_string),
            done: r.int(3)? == 1,
        });
    }
    Ok((!items.is_empty()).then_some(Checklist { skill, items }))
}

/// Keeps `items` as the project's checklist, given by `skill`, in place of any before.
pub(crate) fn keep(store: &ProjectStore, skill: &str, items: &[Item]) -> Result<()> {
    store.migrate(crate::MIGRATIONS)?;
    let db = store.db();
    db.exec("DELETE FROM checklist_item", &[])?;
    for (i, item) in items.iter().take(CHECKLIST_ITEMS).enumerate() {
        db.exec(
            "INSERT INTO checklist_item (n, skill, title, weight, done) VALUES (?1, ?2, ?3, ?4, ?5)",
            &[
                Val::Int(i64::try_from(i + 1).unwrap_or(i64::MAX)),
                Val::from(skill.to_string()),
                Val::from(item.title.trim().to_string()),
                item.weight
                    .as_ref()
                    .map_or(Val::Null, |w| Val::from(w.trim().to_string())),
                Val::Int(i64::from(item.done)),
            ],
        )?;
    }
    Ok(())
}

/// The schema the drawing call answers to.
fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "items": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "weight": { "type": ["string", "null"] }
                    },
                    "required": ["title", "weight"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["items"],
        "additionalProperties": false
    })
}

/// What the project's documents hold, for the drawing call: each read document's path and the start of its
/// text, within [`CHECKLIST_SOURCE_CHARS`] in all.
fn sources(store: &ProjectStore) -> Result<String> {
    let mut out = String::new();
    for d in cc_ingest::folder_documents(store)? {
        let Some(parsed) = cc_ingest::parsed(store, &d.id)? else {
            continue;
        };
        let left = CHECKLIST_SOURCE_CHARS.saturating_sub(out.chars().count());
        if left < 200 {
            break;
        }
        let text: String = parsed.text.chars().take(left - 100).collect();
        out.push_str(&format!("### {}\n{}\n\n", d.path, text.trim()));
    }
    Ok(out)
}

impl App {
    /// Draws the project's checklist for `skill`, whose `what` says what an item is, from the project's
    /// documents by one call of the planner's model, and keeps it. Gives the number of items, or what to
    /// say when none was found: then the project has no checklist.
    pub(crate) async fn draw_checklist(
        &self,
        store: &ProjectStore,
        routes: &crate::Routes,
        skill: &str,
        what: &str,
    ) -> Result<std::result::Result<usize, String>> {
        let Some(planner) = routes.get(cc_models::Role::Planner) else {
            return Err(routes.missing(cc_models::Role::Planner).into());
        };
        let docs = sources(store)?;
        if docs.trim().is_empty() {
            return Ok(Err(format!(
                "The {skill} checklist was not made: the project has no document read yet. It is made at the next use once the folder is mapped."
            )));
        }
        let req = cc_models::ChatRequest {
            purpose: cc_models::ChatPurpose::SkillChecklist,
            model: planner.model.clone(),
            system: Some(
                "You list the items of a piece of work from a project's documents. Each item's title is in the documents' own words. Give an item's weight only where the documents state one. List nothing the documents do not hold.".into(),
            ),
            messages: vec![cc_models::ChatMessage::user(format!(
                "What an item is: {what}\n\nThe documents:\n{docs}\nList every item, in order."
            ))],
            format: None,
            think: false,
            num_ctx: planner.num_ctx(),
            max_reply: None,
        };
        let reply = planner
            .client
            .chat_json(&req, &schema())
            .await
            .map_err(|e| AppError::Work(cc_catalogue::Catalogued::entry(&e)))?;
        let items: Vec<Item> = reply.value["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|i| {
                let title = i["title"].as_str()?.trim().to_string();
                (!title.is_empty()).then(|| Item {
                    title,
                    weight: i["weight"]
                        .as_str()
                        .map(|w| w.trim().to_string())
                        .filter(|w| !w.is_empty()),
                    done: false,
                })
            })
            .collect();
        if items.is_empty() {
            return Ok(Err(format!(
                "The {skill} checklist was not made: the project's documents hold no item it describes."
            )));
        }
        keep(store, skill, &items)?;
        Ok(Ok(items.len().min(CHECKLIST_ITEMS)))
    }

    /// The project's checklist, if a skill has given it one.
    pub fn checklist(&self, project: &str) -> Result<Option<Checklist>> {
        checklist_in(&self.open_project(project)?)
    }
}
