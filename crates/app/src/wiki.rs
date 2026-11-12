//! The wiki run (S053): the project's living wiki is written from the map's rows, at a map's end
//! and on demand. Every fact on its pages is read from rows; the overview at the top of the front
//! page, an entity's page and a theme's page is asked of the map's chat model, from exactly the
//! facts on that page. A page whose facts are as they were keeps its overview and makes no call. An
//! overview a failed call, a stop, a lost host or the month's budget kept from being written leaves
//! its page with its facts, saying so, and is asked for again next time.

use std::collections::BTreeMap;

use cc_catalogue::{Catalogued, Entry};
use cc_codex::Codex;
use cc_models::{ChatMessage, ChatRequest, Role};
use cc_store::ProjectStore;
use serde_json::Value;

use crate::work::{EXTRACT_CTX, Routes, codex_error, now_secs, tokens_counted};
use crate::{App, ProjectEntry, Result};

/// What the model is told when it writes a page's overview.
pub(crate) const WIKI_INSTRUCTIONS: &str = "You write the overview at the top of one page of a project's wiki: a few plain sentences telling a reader what the project's documents say about the page's subject.

You are given the page's facts, read from the project's map: events with their dates, links with the reason each holds, figures and quotes. Under PASSAGES are the passages those facts rest on, each under a handle such as [e3].

In three to six sentences say what matters most: who or what the subject is, what happened and when, and how one thing led to another. After a statement, cite the passage it rests on by its handle in square brackets, such as [e3]; cite only handles listed under PASSAGES.

Say only what the facts say. Add no fact, no judgement and no conclusion of your own, and do not mention the page, the map or these instructions.";

const NO_OVERVIEW: &str = "The model's reply held no overview.";

/// What a reply that fits the schema is told when it still holds no overview: the schema counts
/// characters, so spaces alone fit it, and so do citations of what the model was not shown, which
/// are taken out.
const SAYS_TOO_LITTLE: &str = "`overview` should say in plain sentences what the page's facts say, \
     citing only handles listed under PASSAGES";

/// What a wiki run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WikiReport {
    /// The wiki's pages, all written from rows.
    pub pages: usize,
    pub entity_pages: usize,
    pub themes: usize,
    /// Pages of an earlier wiki the map no longer gives, deleted.
    pub removed: usize,
    /// Overviews written this time, each because its page's facts changed or it had none.
    pub written: usize,
    /// Pages whose facts are as they were when their overview was written: no call was made.
    pub unchanged: usize,
    /// Pages whose overview could not be written, with why; asked for again next time.
    pub failed: Vec<(String, String)>,
    /// Pages whose overview waits: no chat model, a stop, a lost host or the month's budget came
    /// first.
    pub waiting: usize,
    /// Citations of passages a model was not shown, taken out of the overviews on the pages.
    pub citations_dropped: usize,
    /// Lines under the front page's "worth checking".
    pub worth_checking: usize,
}

impl WikiReport {
    pub fn words(&self) -> String {
        if self.pages == 0 {
            return "Wiki: none, as the map holds nothing.".into();
        }
        let count = |n: usize, one: &str, many: &str| match n {
            1 => format!("1 {one}"),
            n => format!("{n} {many}"),
        };
        let mut s = format!(
            "Wiki: {}, with {} and {}. Overviews: {} written, {} unchanged",
            count(self.pages, "page", "pages"),
            count(self.entity_pages, "entity page", "entity pages"),
            count(self.themes, "theme page", "theme pages"),
            self.written,
            self.unchanged
        );
        if !self.failed.is_empty() {
            s.push_str(&format!(", {} not written", self.failed.len()));
        }
        if self.waiting > 0 {
            s.push_str(&format!(", {} waiting", self.waiting));
        }
        s.push('.');
        // Each overview not written is named with why; its page keeps its facts.
        for (path, why) in &self.failed {
            s.push_str(&format!(
                " The overview of {path} was not written: {why} Its page keeps its facts, and it \
                 is asked for again next time."
            ));
        }
        if self.citations_dropped > 0 {
            s.push_str(&format!(
                " {} an overview gave to nothing it was shown {} taken out.",
                count(self.citations_dropped, "citation", "citations"),
                if self.citations_dropped == 1 {
                    "was"
                } else {
                    "were"
                }
            ));
        }
        if self.worth_checking > 0 {
            s.push_str(&format!(
                " {} worth checking, on the front page.",
                count(self.worth_checking, "thing is", "things are")
            ));
        }
        s
    }
}

/// The reply an overview's call is held to. One too short to be an overview does not fit, so it is
/// asked for once more and, failing again, is not kept among the saved replies.
fn overview_schema() -> Value {
    serde_json::json!({
        "type": "object",
        "required": ["overview"],
        "properties": {"overview": {"type": "string", "minLength": cc_codex::WIKI_MIN_CHARS}}
    })
}

/// Writes the wiki from the map's rows. `call` asks the chat model (instructions, the page's facts,
/// the reply's schema, and what else a reply that fits it must pass) and gives its reply. `may_ask`
/// is asked before each call: once it gives why not, the overviews left wait, each page saying so.
/// An overview whose call or reply fails is counted, not fatal: its page keeps its facts.
pub(crate) async fn write_wiki(
    store: &ProjectStore,
    codex: &Codex<'_>,
    run: &str,
    model: &str,
    call: impl AsyncFn(&str, &str, &Value, cc_models::Fits<'_>) -> std::result::Result<String, Entry>,
    may_ask: &dyn Fn() -> Result<Option<String>>,
) -> Result<WikiReport> {
    let plan = cc_codex::plan_wiki(&cc_codex::gather_wiki(store).map_err(codex_error)?);
    let questions = plan.questions(WIKI_INSTRUCTIONS);
    let due = codex.overviews_due(&questions).map_err(codex_error)?;
    let mut report = WikiReport {
        entity_pages: plan.entity_pages,
        themes: plan.themes,
        unchanged: questions.len() - due.len(),
        worth_checking: plan.worth_checking,
        ..WikiReport::default()
    };
    let mut not_written: BTreeMap<String, String> = BTreeMap::new();
    let schema = overview_schema();
    for (i, question) in due.iter().enumerate() {
        let mut waits = |why: String, not_written: &mut BTreeMap<String, String>| {
            report.waiting = due.len() - i;
            for q in &due[i..] {
                not_written.insert(q.path.clone(), why.clone());
            }
        };
        if let Some(why) = may_ask()? {
            waits(why, &mut not_written);
            break;
        }
        let user = format!("{}\nWrite this page's overview.", question.text);
        let says_enough = |v: &Value| -> Vec<String> {
            match v["overview"].as_str() {
                Some(s) if cc_codex::overview_says_enough(s, question) => Vec::new(),
                _ => vec![SAYS_TOO_LITTLE.to_string()],
            }
        };
        let overview = match call(WIKI_INSTRUCTIONS, &user, &schema, &says_enough).await {
            Ok(reply) => serde_json::from_str::<Value>(&reply)
                .ok()
                .and_then(|v| v["overview"].as_str().map(str::to_string))
                .ok_or_else(|| NO_OVERVIEW.to_string()),
            // A call a stop or a lost host kept from being made is not a failure: it waits.
            Err(e) if e.problem == crate::work::STOPPED => {
                waits("the run was stopped first.".into(), &mut not_written);
                break;
            }
            Err(e) => Err(e.message),
        };
        let why = match overview.map(|s| codex.keep_overview(question, &s, model)) {
            Ok(Ok(())) => {
                report.written += 1;
                continue;
            }
            // A reply that leaves nothing to keep failed, as any other.
            Ok(Err(cc_codex::CodexError::EmptyField(_))) => NO_OVERVIEW.to_string(),
            Ok(Err(e)) => return Err(codex_error(e)),
            Err(why) => why,
        };
        not_written.insert(question.path.clone(), why.clone());
        report.failed.push((question.path.clone(), why));
    }
    let written = codex
        .write_wiki(run, &plan, &questions, &not_written)
        .map_err(codex_error)?;
    report.pages = written.pages;
    report.removed = written.removed;
    report.citations_dropped = written.citations_dropped;
    Ok(report)
}

impl App {
    /// Writes the project's wiki now, from the map as it stands (S053): `harness wiki`. Its facts
    /// are written whatever the hosts; each overview is asked of the map's chat model, and waits,
    /// its page saying why, when no chat model can be asked. What the calls read and wrote goes on the
    /// month's count as the person's. The Wiki's index is left as it was: the next map rebuilds it.
    pub async fn wiki(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        stop: &dyn Fn() -> bool,
    ) -> Result<WikiReport> {
        let store = self.open_project(&project.id)?;
        let codex = Codex::new(&store)
            .map_err(codex_error)?
            .at(crate::utc_now_iso());
        let run = format!("wiki-{}", now_secs());
        let month = crate::budget::month_now();
        let chat = routes.get(Role::Extractor).map(|r| {
            (
                r.client.clone().for_project(Some(project.id.clone())),
                r.model.clone(),
                r.num_ctx().min(EXTRACT_CTX),
            )
        });
        let model = chat.as_ref().map_or("", |(_, m, _)| m.as_str());
        let call = async |system: &str, user: &str, schema: &Value, fits: cc_models::Fits<'_>| {
            // Asked only when a chat model is set up: `may_ask` says why not before each call.
            let Some((client, model, num_ctx)) = &chat else {
                return Err(routes.missing(Role::Extractor).entry());
            };
            let req = ChatRequest {
                model: model.clone(),
                system: Some(system.to_string()),
                messages: vec![ChatMessage::user(user)],
                format: None,
                think: false,
                num_ctx: *num_ctx,
                max_reply: None,
            };
            let answer = client
                .chat_json_fitting(&req, schema, fits)
                .await
                .map_err(|e| e.entry())?;
            let chars =
                system.chars().count() + user.chars().count() + answer.reply.text.chars().count();
            match tokens_counted(&answer.reply.usage, chars) {
                0 => {}
                used => cc_extract::spend(&store, &month, cc_extract::Started::ByPerson, used)
                    .map_err(|e| e.entry())?,
            }
            Ok(answer.reply.text)
        };
        let may_ask = || -> Result<Option<String>> {
            Ok(if chat.is_none() {
                // Why no chat model can write it, in the words the map would give.
                Some(routes.missing(Role::Extractor).entry().message)
            } else if stop() {
                Some("the run was stopped first.".into())
            } else {
                None
            })
        };
        write_wiki(&store, &codex, &run, model, call, &may_ask).await
    }
}
