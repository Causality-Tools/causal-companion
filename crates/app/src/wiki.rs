//! The wiki run (S053): the project's living wiki is written from the map's rows, at a map's end
//! and on demand, a page at a time as each page's material is ready (S298). Every fact on its pages is read from rows; the overview at the top of the front
//! page, an entity's page and a theme's page is asked of the map's chat model, from exactly the
//! facts on that page. A page whose facts are as they were keeps its overview and makes no call. An
//! overview a failed call, a stop, a lost host or the month's budget kept from being written leaves
//! its page with its facts, saying so, and is asked for again next time.

use cc_catalogue::{Catalogued, Entry};
use cc_codex::Codex;
use cc_models::{ChatMessage, ChatRequest, Role};
use cc_store::ProjectStore;
use serde_json::Value;

use crate::wiki_told::{PageState, Told};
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

/// The wiki as the map's rows now give it, and the overviews owed a call (S298): what a map knows
/// of its wiki before it asks for the first.
pub(crate) struct WikiDue {
    plan: cc_codex::WikiPlan,
    questions: Vec<cc_codex::WikiQuestion>,
    due: Vec<cc_codex::WikiQuestion>,
}

/// Lays the wiki out from the map's rows and finds which overviews are owed. No model is asked and
/// no page is written. `extracted_now` names the documents, by their paths, whose extraction pages
/// the caller is about to write: the wiki is laid out as it will be once they are, so a document
/// read by this map is not listed as never extracted because its page comes a moment later.
pub(crate) fn wiki_due(
    store: &ProjectStore,
    codex: &Codex<'_>,
    extracted_now: &[&str],
) -> Result<WikiDue> {
    let mut rows = cc_codex::gather_wiki(store).map_err(codex_error)?;
    rows.never_extracted
        .retain(|path| !extracted_now.contains(&path.as_str()));
    let plan = cc_codex::plan_wiki(&rows);
    let questions = plan.questions(WIKI_INSTRUCTIONS);
    let due = codex.overviews_due(&questions).map_err(codex_error)?;
    Ok(WikiDue {
        plan,
        questions,
        due,
    })
}

impl WikiDue {
    /// The wiki's pages in the order they are written, each with whether it waits on a model:
    /// first the pages whose material is whole already (those with no overview, and those whose
    /// overview is kept and still answers its facts), then each page whose overview is asked for,
    /// as it is kept; the front page is written last of all.
    pub(crate) fn order(&self) -> Vec<(&cc_codex::WikiPage, bool)> {
        let waits = |p: &cc_codex::WikiPage| self.due.iter().any(|q| q.path == p.path);
        let front = |p: &&cc_codex::WikiPage| p.path == cc_codex::WIKI_OVERVIEW_PATH;
        let rest = || self.plan.pages.iter().filter(|p| !front(p));
        rest()
            .filter(|p| !waits(p))
            .chain(rest().filter(|p| waits(p)))
            .chain(self.plan.pages.iter().filter(front))
            .map(|p| (p, waits(p)))
            .collect()
    }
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
    let wiki = wiki_due(store, codex, &[])?;
    write_wiki_pages(
        codex,
        run,
        model,
        &wiki,
        call,
        may_ask,
        &crate::wiki_told::untold,
    )
    .await
}

/// Writes the wiki a page at a time, in [`WikiDue::order`], telling each as it is being written,
/// written, or kept without its overview and why (S298). A page whose overview is owed is written
/// as soon as that overview is kept, or is known not to come. The overviews owed are asked side by
/// side (S331), `may_ask` once before them all; when it gives why not, the
/// pages left are written with their facts, each saying so. Then the pages of an earlier wiki the
/// map no longer gives are deleted.
pub(crate) async fn write_wiki_pages(
    codex: &Codex<'_>,
    run: &str,
    model: &str,
    wiki: &WikiDue,
    call: impl AsyncFn(&str, &str, &Value, cc_models::Fits<'_>) -> std::result::Result<String, Entry>,
    may_ask: &dyn Fn() -> Result<Option<String>>,
    told: Told<'_>,
) -> Result<WikiReport> {
    let WikiDue {
        plan,
        questions,
        due,
    } = wiki;
    let mut report = WikiReport {
        entity_pages: plan.entity_pages,
        themes: plan.themes,
        unchanged: questions.len() - due.len(),
        worth_checking: plan.worth_checking,
        ..WikiReport::default()
    };
    let schema = overview_schema();
    // The replies of the overviews owed, by page, asked for at the first page that waits on one;
    // and why they wait instead, when something came before their calls.
    let mut fetched: Option<std::collections::HashMap<String, std::result::Result<String, Entry>>> =
        None;
    let mut waits: Option<String> = None;
    for (page, owed) in wiki.order() {
        let question = questions.iter().find(|q| q.path == page.path);
        // Why this page's overview is not written, as its page says it.
        let mut why_not: Option<String> = None;
        match question.filter(|_| owed) {
            None => told(&page.path, PageState::Writing),
            Some(question) => {
                // Every overview owed is asked at once (S331), once the pages that wait on no model
                // are written: each is told as being written before its call, and the host's own
                // slots hold the calls to what it takes.
                if fetched.is_none() {
                    waits = may_ask()?;
                    let mut replies = std::collections::HashMap::new();
                    if waits.is_none() {
                        let asked = due.iter().map(async |question| {
                            told(&question.path, PageState::Writing);
                            let user = format!("{}\nWrite this page's overview.", question.text);
                            let says_enough = |v: &Value| -> Vec<String> {
                                match v["overview"].as_str() {
                                    Some(s) if cc_codex::overview_says_enough(s, question) => {
                                        Vec::new()
                                    }
                                    _ => vec![SAYS_TOO_LITTLE.to_string()],
                                }
                            };
                            (
                                question.path.clone(),
                                call(WIKI_INSTRUCTIONS, &user, &schema, &says_enough).await,
                            )
                        });
                        replies.extend(futures_util::future::join_all(asked).await);
                    }
                    fetched = Some(replies);
                }
                let reply = fetched.as_mut().and_then(|f| f.remove(&question.path));
                let overview = match reply {
                    Some(Ok(reply)) => Some(
                        serde_json::from_str::<Value>(&reply)
                            .ok()
                            .and_then(|v| v["overview"].as_str().map(str::to_string))
                            .ok_or_else(|| NO_OVERVIEW.to_string()),
                    ),
                    // A call a stop or a lost host kept from being made is not a failure: it waits.
                    Some(Err(e)) if e.problem == crate::work::STOPPED => {
                        waits = Some("the run was stopped first.".into());
                        None
                    }
                    Some(Err(e)) => Some(Err(e.message)),
                    None => None,
                };
                match overview {
                    Some(overview) => {
                        let why = match overview.map(|s| codex.keep_overview(question, &s, model)) {
                            Ok(Ok(())) => None,
                            // A reply that leaves nothing to keep failed, as any other.
                            Ok(Err(cc_codex::CodexError::EmptyField(_))) => {
                                Some(NO_OVERVIEW.to_string())
                            }
                            Ok(Err(e)) => return Err(codex_error(e)),
                            Err(why) => Some(why),
                        };
                        match why {
                            None => report.written += 1,
                            Some(why) => {
                                report.failed.push((question.path.clone(), why.clone()));
                                why_not = Some(why);
                            }
                        }
                    }
                    None => {
                        report.waiting += 1;
                        why_not = Some(
                            waits
                                .clone()
                                .unwrap_or_else(|| "its overview was not asked for.".to_string()),
                        );
                    }
                }
            }
        }
        let written = codex
            .write_wiki_page(run, plan, page, question, why_not.as_deref())
            .map_err(codex_error)?;
        report.citations_dropped += written.citations_dropped;
        told(
            &page.path,
            match why_not {
                None => PageState::Written,
                Some(why) => PageState::NotWritten(format!(
                    "Its overview was not written: {why} The page keeps its facts."
                )),
            },
        );
    }
    report.pages = plan.pages.len();
    report.removed = codex.finish_wiki(plan).map_err(codex_error)?;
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
        crate::wiki_folder::read(&store);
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
                purpose: cc_models::ChatPurpose::WikiOverview,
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
