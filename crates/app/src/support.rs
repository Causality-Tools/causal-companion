//! A support check per fact (S038), after the deterministic verifier: does what each claim says stand in
//! the passages it cites? Each claim is split into its facts by the checker role; a fact whose figure its
//! passages do not hold, or that System One scores under [`NOT_STATED_BELOW`], is not stated; the rest
//! go to the checker role. A claim with a fact not stated is sent back to the answering model once to be
//! corrected or withdrawn, checked again, and if it still fails it is kept, marked as not stated by its
//! sources (the product owner's choice, 6 November 2026). The verifier's `verified` never changes.

use crate::figures::{claim_figures, holds};
use crate::work::{CitedClaim, Routed, Routes};
use crate::{AnswerReport, Result};
use cc_models::{Answer, ChatMessage, ChatRequest, DecisionModel, OllamaSystemOne, Role};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What System One is asked of a fact and its claim's passages. pplx-decider-flash, asked so, scored all
/// 19 of run 7's 45 hand-labelled facts under [`NOT_STATED_BELOW`] as not stated, rightly; above it,
/// distortions whose words are in the passage scored as high as stated facts, so those go to the
/// checker role (Arc Q, 6 November 2026).
pub const FACT_QUESTION: &str =
    "Do the passages state this claim, including every figure and name in it?";

/// Under this, System One's yes marks a fact not stated without asking the checker role.
pub const NOT_STATED_BELOW: f64 = 0.2;

/// The checker's instructions: on the 45 facts, 41 agreed with a reading by hand, none of them stated
/// facts called not stated, with thinking off (34 s for all, 8 at once). Worded more strictly, it called
/// 12 of the 20 stated facts not stated, over "we" against the organisation's name and word forms.
const CHECK_SYSTEM: &str = "You check whether passages state a fact. The passages come from an \
organisation's own documents: 'we', 'our' and 'us' in them mean that organisation, by whatever name the \
fact gives it. Say stated when the passages say what the fact says, in the same or other words: grammar, \
word forms and paraphrase do not matter. Say not stated when the fact gets a figure, name, date or \
relation wrong, or adds something the passages do not say. Plain British English.";

const SPLIT_SYSTEM: &str = "You split claims into the facts they state. For each numbered claim, list \
its separate facts: each a short sentence stating one thing (a figure, a name, a date, who did or said \
what), in the claim's own words. Leave out advice and opinion that state no fact; a claim that states \
none has an empty list. Add nothing.";

const REPAIR_SYSTEM: &str = "You correct claims that say more than the passages they cite. For each \
numbered claim you are given its passages and the facts in it that they do not state. Rewrite the claim \
to say only what its passages state, keeping what it says that they do state, or withdraw it when none of \
it is stated. Keep it one claim in plain British English. Write its words only, with no citation markers such as \
[3]: it keeps its own citations.";

/// How many checker calls and System One calls go at once.
const AT_ONCE: usize = 8;

/// What the check did, beside the verifier's verdict.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupportReport {
    pub claims: usize,
    /// Claims whose every fact its passages state, after any repair.
    pub stated: usize,
    /// Claims corrected once, and stated after.
    pub repaired: usize,
    /// Claims withdrawn by the answering model, now caveats.
    pub withdrawn: usize,
    /// Claims kept but marked as not stated by their sources.
    pub marked: usize,
    pub facts: usize,
    /// Why the check did not run, or ran only in part, in plain words.
    pub note: Option<String>,
}

impl SupportReport {
    /// The check in a sentence, for beside the verdict.
    pub fn words(&self) -> String {
        if let Some(note) = &self.note
            && self.facts == 0
        {
            return note.clone();
        }
        let mut s = format!(
            "Checked fact by fact against their sources: {} of {} claims stated",
            self.stated, self.claims
        );
        if self.repaired > 0 {
            s.push_str(&format!(" ({} after a correction)", self.repaired));
        }
        if self.withdrawn > 0 {
            s.push_str(&format!(", {} withdrawn as caveats", self.withdrawn));
        }
        if self.marked > 0 {
            s.push_str(&format!(
                ", {} marked as not stated by their sources",
                self.marked
            ));
        }
        s.push('.');
        if let Some(note) = &self.note {
            s.push(' ');
            s.push_str(note);
        }
        s
    }
}

/// One fact's check.
#[derive(Debug, Clone, PartialEq)]
struct FactCheck {
    fact: String,
    stated: bool,
    why: String,
}

/// The models the check calls.
pub(crate) struct Checkers<'a> {
    pub checker: &'a Routed,
    pub answerer: Option<&'a Routed>,
    pub system_one: Option<OllamaSystemOne>,
    pub project: String,
}

impl Checkers<'_> {
    pub(crate) fn from_routes<'r>(routes: &'r Routes, project: &str) -> Option<Checkers<'r>> {
        Some(Checkers {
            checker: routes.get(Role::Checker)?,
            answerer: routes.get(Role::Planner),
            system_one: routes.system_one().and_then(|r| {
                r.client.ollama().map(|c| {
                    OllamaSystemOne::new(
                        c.clone().for_project(Some(project.to_string())),
                        r.model.clone(),
                    )
                })
            }),
            project: project.to_string(),
        })
    }

    async fn call(
        &self,
        routed: &Routed,
        system: &str,
        user: String,
        schema: &Value,
        think: bool,
    ) -> std::result::Result<Value, String> {
        let req = ChatRequest {
            model: routed.model.clone(),
            system: Some(system.to_string()),
            messages: vec![ChatMessage::user(user)],
            format: Some(schema.clone()),
            think: think && routed.abilities.as_ref().is_some_and(|a| a.think),
            num_ctx: routed
                .abilities
                .as_ref()
                .map_or(cc_models::MIN_READING_CONTEXT, |a| a.context_length),
        };
        routed
            .client
            .clone()
            .for_project(Some(self.project.clone()))
            .chat_json(&req, schema)
            .await
            .map(|r| r.value)
            .map_err(|e| cc_catalogue::Catalogued::entry(&e).message)
    }

    /// Each claim's facts, by its place; a claim the split left out is checked whole.
    async fn split(
        &self,
        claims: &[(usize, String)],
    ) -> std::result::Result<BTreeMap<usize, Vec<String>>, String> {
        let schema = json!({"type": "object", "required": ["claims"], "additionalProperties": false,
            "properties": {"claims": {"type": "array", "items": {"type": "object", "required": ["n", "facts"],
                "additionalProperties": false, "properties": {"n": {"type": "integer"},
                "facts": {"type": "array", "items": {"type": "string"}}}}}}});
        // Numbered by place in this list, never by the claim's own number: given claims 1, 2, 3, 5 and
        // on after a correction, the model answered 1, 2, 3, 4 and on, and every fact from the gap fell
        // to the claim before it, judged against that claim's passages (seen live, 7 November 2026).
        let listing: String = claims
            .iter()
            .enumerate()
            .map(|(i, (_, t))| format!("{}. {t}\n", i + 1))
            .collect();
        let v = self
            .call(
                self.checker,
                SPLIT_SYSTEM,
                format!("The claims:\n\n{listing}"),
                &schema,
                false,
            )
            .await?;
        let mut out: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for c in v["claims"].as_array().into_iter().flatten() {
            let Some(n) = c["n"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n >= 1)
            else {
                continue;
            };
            let facts: Vec<String> = c["facts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| {
                    f.as_str()
                        .map(str::trim)
                        .filter(|f| !f.is_empty())
                        .map(str::to_string)
                })
                .collect();
            // Back from its place in the list to the claim's own number.
            let Some((claim, _)) = claims.get(n - 1) else {
                continue;
            };
            out.insert(*claim, facts);
        }
        for (n, t) in claims {
            out.entry(*n).or_insert_with(|| vec![t.clone()]);
        }
        Ok(out)
    }

    /// One fact against its claim's passages: the figure check, then System One, then the checker.
    async fn check_fact(
        &self,
        fact: &str,
        passages: &str,
    ) -> std::result::Result<FactCheck, String> {
        let not = |why: String| FactCheck {
            fact: fact.to_string(),
            stated: false,
            why,
        };
        for f in claim_figures(fact) {
            if !holds(&f, passages) {
                return Ok(not(format!("{} is not in its sources", f.raw)));
            }
        }
        let state = format!("Passages:\n{passages}\n\nClaim: {fact}");
        if let Some(s1) = &self.system_one {
            let qs: BTreeMap<String, cc_models::Question> = [(
                "states".to_string(),
                cc_models::Question::Noul {
                    instructions: FACT_QUESTION.to_string(),
                },
            )]
            .into_iter()
            .collect();
            if let Ok(a) = s1.decide(&state, &qs).await
                && let Some(Answer::Noul { yes, .. }) = a.get("states")
                && *yes < NOT_STATED_BELOW
            {
                return Ok(not("its sources do not state it".into()));
            }
        }
        let schema = json!({"type": "object", "required": ["stated", "why"], "additionalProperties": false,
            "properties": {"stated": {"type": "boolean"}, "why": {"type": "string"}}});
        let v = self
            .call(
                self.checker,
                CHECK_SYSTEM,
                format!("Passages:\n{passages}\n\nFact: {fact}"),
                &schema,
                false,
            )
            .await?;
        Ok(FactCheck {
            fact: fact.to_string(),
            stated: v["stated"].as_bool().unwrap_or(false),
            why: v["why"].as_str().unwrap_or_default().trim().to_string(),
        })
    }

    /// Every fact of these claims, checked 8 at once; a claim's facts by its place.
    async fn check(
        &self,
        claims: &[(usize, String)],
        passages: &BTreeMap<usize, String>,
    ) -> std::result::Result<BTreeMap<usize, Vec<FactCheck>>, String> {
        let facts = self.split(claims).await?;
        let jobs: Vec<(usize, String)> = facts
            .iter()
            .flat_map(|(n, fs)| fs.iter().map(move |f| (*n, f.clone())))
            .collect();
        let done: Vec<(usize, std::result::Result<FactCheck, String>)> =
            futures_util::stream::iter(jobs)
                .map(|(n, f)| async move {
                    let p = passages.get(&n).map_or("", String::as_str);
                    (n, self.check_fact(&f, p).await)
                })
                .buffered(AT_ONCE)
                .collect()
                .await;
        let mut out: BTreeMap<usize, Vec<FactCheck>> =
            claims.iter().map(|(n, _)| (*n, Vec::new())).collect();
        for (n, r) in done {
            out.entry(n).or_default().push(r?);
        }
        Ok(out)
    }

    /// The answering model's one correction of these claims: new words, or withdrawn (`None`).
    async fn repair(
        &self,
        failing: &[(usize, String, Vec<FactCheck>)],
        passages: &BTreeMap<usize, String>,
    ) -> std::result::Result<BTreeMap<usize, Option<String>>, String> {
        let Some(answerer) = self.answerer else {
            return Err("there is no answering model to correct them".into());
        };
        let schema = json!({"type": "object", "required": ["claims"], "additionalProperties": false,
            "properties": {"claims": {"type": "array", "items": {"type": "object",
                "required": ["n", "text", "withdraw"], "additionalProperties": false,
                "properties": {"n": {"type": "integer"}, "text": {"type": "string"},
                    "withdraw": {"type": "boolean"}}}}}});
        // Numbered by place, as the split is: a model answering a list numbers it from 1.
        let listing: String = failing
            .iter()
            .enumerate()
            .map(|(i, (n, text, facts))| {
                let not: Vec<String> = facts
                    .iter()
                    .filter(|f| !f.stated)
                    .map(|f| format!("- {} ({})", f.fact, f.why))
                    .collect();
                format!(
                    "Claim {}: {text}\nIts passages:\n{}\nNot stated by them:\n{}\n\n",
                    i + 1,
                    passages.get(n).map_or("", String::as_str),
                    not.join("\n")
                )
            })
            .collect();
        let v = self
            .call(answerer, REPAIR_SYSTEM, listing, &schema, true)
            .await?;
        let mut out = BTreeMap::new();
        for c in v["claims"].as_array().into_iter().flatten() {
            let Some(n) = c["n"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n >= 1)
            else {
                continue;
            };
            // Its words only: the claim keeps its own citations, and markers written into the words
            // would show twice (seen live, 7 November 2026).
            let text = crate::figures::without_markers(c["text"].as_str().unwrap_or_default());
            let text = text.as_str();
            let withdrawn = c["withdraw"].as_bool().unwrap_or(false) || text.is_empty();
            let Some((claim, _, _)) = failing.get(n - 1) else {
                continue;
            };
            out.insert(*claim, (!withdrawn).then(|| text.to_string()));
        }
        Ok(out)
    }
}

/// The text of each claim's cited passages, numbered as the answer numbers them.
pub(crate) fn claim_passages(
    claims: &[CitedClaim],
    text_of: &dyn Fn(&str) -> Option<Vec<char>>,
) -> BTreeMap<usize, String> {
    let mut texts: BTreeMap<String, Option<Vec<char>>> = BTreeMap::new();
    claims
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let p: Vec<String> = c
                .citations
                .iter()
                .filter_map(|cite| {
                    let t = texts
                        .entry(cite.doc_id.clone())
                        .or_insert_with(|| text_of(&cite.doc_id))
                        .as_ref()?;
                    let words: String = t
                        .get(cite.start.min(t.len())..cite.end.min(t.len()))?
                        .iter()
                        .collect();
                    Some(format!(
                        "[{}] {}",
                        cite.number,
                        words.split_whitespace().collect::<Vec<_>>().join(" ")
                    ))
                })
                .collect();
            (i, p.join("\n"))
        })
        .collect()
}

/// Checks an answer's claims fact by fact, repairs the failing ones once, and marks what still fails
/// (S038). Never fails the answer: a check that cannot run says why in the report.
pub(crate) async fn check_answer(
    report: &mut AnswerReport,
    checkers: Option<Checkers<'_>>,
    text_of: &dyn Fn(&str) -> Option<Vec<char>>,
) -> Result<()> {
    let mut out = SupportReport {
        claims: report.claims.len(),
        ..SupportReport::default()
    };
    let Some(checkers) = checkers else {
        out.note = Some("Not checked fact by fact: there is no model for the checker role.".into());
        report.support = Some(out);
        return Ok(());
    };
    if report.claims.is_empty() {
        report.support = Some(out);
        return Ok(());
    }
    let passages = claim_passages(&report.claims, text_of);
    let all: Vec<(usize, String)> = report
        .claims
        .iter()
        .enumerate()
        .map(|(i, c)| (i, c.text.clone()))
        .collect();
    let first = match checkers.check(&all, &passages).await {
        Ok(f) => f,
        Err(why) => {
            out.note = Some(format!(
                "Not checked fact by fact: the check failed ({why})."
            ));
            report.support = Some(out);
            return Ok(());
        }
    };
    out.facts = first.values().map(Vec::len).sum();
    let failing: Vec<(usize, String, Vec<FactCheck>)> = first
        .iter()
        .filter(|(_, fs)| fs.iter().any(|f| !f.stated))
        .map(|(n, fs)| (*n, report.claims[*n].text.clone(), fs.clone()))
        .collect();
    let mut still: BTreeMap<usize, Vec<FactCheck>> = BTreeMap::new();
    let mut withdrawn: Vec<usize> = Vec::new();
    if !failing.is_empty() {
        match checkers.repair(&failing, &passages).await {
            Ok(fixed) => {
                let mut again: Vec<(usize, String)> = Vec::new();
                for (n, _, facts) in &failing {
                    match fixed.get(n) {
                        Some(Some(text)) => {
                            report.claims[*n].text = text.clone();
                            again.push((*n, text.clone()));
                        }
                        Some(None) => withdrawn.push(*n),
                        None => {
                            still.insert(*n, facts.clone());
                        }
                    }
                }
                match checkers.check(&again, &passages).await {
                    Ok(checked) => {
                        for (n, fs) in checked {
                            if fs.iter().any(|f| !f.stated) {
                                still.insert(n, fs);
                            } else {
                                out.repaired += 1;
                            }
                        }
                    }
                    Err(why) => {
                        out.note = Some(format!(
                            "The corrected claims were not checked again ({why})."
                        ));
                        for (n, _) in again {
                            still.insert(n, first.get(&n).cloned().unwrap_or_default());
                        }
                    }
                }
            }
            Err(why) => {
                out.note = Some(format!("The failing claims were not corrected ({why})."));
                for (n, _, facts) in failing {
                    still.insert(n, facts);
                }
            }
        }
    }
    for (n, facts) in &still {
        let not: Vec<String> = facts
            .iter()
            .filter(|f| !f.stated)
            .map(|f| format!("\"{}\": {}", f.fact, f.why))
            .collect();
        report.claims[*n].support = Some(if not.is_empty() {
            "Not stated by its sources.".to_string()
        } else {
            format!("Not stated by its sources: {}.", not.join("; "))
        });
    }
    out.marked = still.len();
    out.withdrawn = withdrawn.len();
    // A withdrawn claim becomes a caveat, its words kept, so nothing is dropped without a word.
    withdrawn.sort_unstable();
    for n in withdrawn.into_iter().rev() {
        let c = report.claims.remove(n);
        report.caveats.push(format!(
            "Withdrawn when checked against its sources, which did not state it: {}",
            c.text
        ));
    }
    out.stated = report.claims.len() - out.marked;
    report.support = Some(out);
    Ok(())
}
