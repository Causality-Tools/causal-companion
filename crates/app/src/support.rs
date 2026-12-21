//! A support check per fact (S038), after the deterministic verifier: does what each claim says stand in
//! the passages it cites? Each claim is split into its facts by the checker role; a fact whose figure its
//! passages do not hold, or that System One scores under [`NOT_STATED_BELOW`], is not stated; one it
//! scores at [`STATED_FROM`] or more is stated (S435); the rest go to the checker role. A claim with a fact not stated is sent back to the answering model once to be
//! corrected or withdrawn, checked again, and if it still fails it is kept, marked as not stated by its
//! sources (the product owner's choice, 6 November 2026). The verifier's `verified` never changes.

use crate::figures::{claim_figures, holds};
use crate::work::{CitedClaim, Routed, Routes};
use crate::{AnswerReport, Result};
use cc_catalogue::Catalogued;
use cc_models::{Answer, ChatMessage, ChatRequest, DecisionModel, OllamaSystemOne, Role};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// What System One is asked of a fact and its claim's passages. An earlier model, asked so, scored
/// distortions whose words are in the passage as high as stated facts, so it only ever ruled a fact out
/// (Arc Q, 6 November 2026). Decider v1.3 tells them apart: of 58 facts written for it, the 22 stated
/// scored 0.98 or more and the 36 distorted 0.79 or less (16 December 2026), so it also clears one at
/// [`STATED_FROM`] (S435, ADR 0142).
pub const FACT_QUESTION: &str =
    "Do the passages state this claim, including every figure and name in it?";

/// What System One is asked of the claims that stand once others were found not stated (S442): on
/// its yes the claims not stated are kept, marked, and no correction is asked of the chat model.
pub const STANDS_QUESTION: &str = "Do these statements answer the question?";
/// From this, System One's yes keeps the claims not stated as they are, marked (`assumption`).
pub const STANDS_AT: f64 = 0.7;

/// Under this, System One's yes marks a fact not stated without asking the checker role.
pub const NOT_STATED_BELOW: f64 = 0.2;

/// At or above this, System One's yes marks a fact stated without asking the checker role (S435,
/// provisional). Between the two the checker role judges.
pub const STATED_FROM: f64 = 0.95;

/// What System One is asked of a fact that is not stated (S361): do its sources say otherwise? It
/// is asked in a request of its own, so the support question is asked exactly as it was measured.
pub const CONTRADICTION_QUESTION: &str = "Do the passages contradict this claim: do they give another figure, name, date or outcome for the same thing?";

/// At or above this, System One's yes says the sources say otherwise. Provisional (`assumption`):
/// it changes only the words a fact not stated is marked with, never whether it is marked.
pub const CONTRADICTED_AT: f64 = 0.7;

/// What a fact its sources contradict is marked with.
pub const SAY_OTHERWISE: &str = "its sources say otherwise";

/// What a fact is marked with besides when System One was asked whether its sources say otherwise
/// and gave no answer (S385): a failure is said, never read as "they do not".
pub const OTHERWISE_UNANSWERED: &str = "System One could not say whether they say otherwise";

/// The checker's instructions: on the 45 facts, 41 agreed with a reading by hand, none of them stated
/// facts called not stated, with thinking off (34 s for all, 8 at once). Worded more strictly, it called
/// 12 of the 20 stated facts not stated, over "we" against the organisation's name and word forms.
const CHECK_SYSTEM: &str = "You check whether passages state a fact. The passages come from an \
organisation's own documents: 'we', 'our' and 'us' in them mean that organisation, by whatever name the \
fact gives it. Say stated when the passages say what the fact says, in the same or other words: grammar, \
word forms and paraphrase do not matter. What the person was told says what the fact is about, and is \
never evidence for it. Say not stated when the fact gets a figure, name, date or \
relation wrong, or adds something the passages do not say. Plain British English.";

/// The split's instructions. A strategy's lines advise: kept in a fact, the advice ("the wrong orange
/// must be corrected") is never stated by a passage that states only the fault, so the facts under it
/// are split out instead (the product owner's choice, 7 November 2026).
pub(crate) const SPLIT_SYSTEM: &str = "You split claims into the facts they state. For each numbered claim, \
list its separate facts: each a short sentence stating one thing (a figure, a name, a date, who did or \
said what). A claim often advises: state the facts its advice rests on, never the advice. For 'Fix the \
site's stock orange before any campaign' the fact is 'The site renders stock orange, not the brand \
orange'; for 'Lead every offer with a free brief' it is 'Every offer starts with a free brief'. No fact \
says should, must or needs to, or tells anyone to do something. Leave out advice and opinion that rest on \
no fact; a claim that states none has an empty list. Add nothing the claim does not say.";

const REPAIR_SYSTEM: &str = "You correct claims that say more than the passages they cite. For each \
numbered claim you are given its passages and the facts in it that they do not state. Rewrite the claim \
to say only what its passages state, keeping what it says that they do state, or withdraw it when none of \
it is stated. Keep it one claim in plain British English. Write its words only, with no citation markers such as \
[3]: it keeps its own citations.";

/// The handle of a citation the check added: a passage it found in a document the claim cites, which
/// states a fact the claim's own passages did not (ADR 0076). The run was not shown it.
pub const FOUND_BY_CHECK: &str = "found by the support check";
/// Why a fact is not stated where its claim's own passages say nothing of it and a passage the
/// check found in a document it cites denies it (S444).
pub const FOUND_SAYS_OTHERWISE: &str = "a passage the check found says otherwise";

/// Whether a fact's check asks System One if the passages say otherwise, where they do not state it.
#[derive(Clone, Copy)]
enum Otherwise {
    Wanted,
    NotWanted,
}

/// What the check's own search of a claim's documents found for one fact (S444).
enum Elsewhere {
    /// A passage that states it, and, where it is of another document the run was shown (S483), the
    /// citation it was shown as.
    States(cc_ingest::Chunk, Option<crate::work::Citation>),
    /// None states it, and this one says otherwise: kept, never thrown away.
    Denies(cc_ingest::Chunk),
    /// None states or denies it, and the check of one could not be made, with why.
    Unchecked(String),
    Nothing,
}

/// How many passages of its claim's documents a fact not stated is checked against, best first.
const RECITE_TRIES: usize = 2;

/// Words too common to rank a passage by.
const COMMON: &[&str] = &[
    "with", "from", "that", "this", "their", "they", "them", "have", "will", "into", "than",
    "then", "every", "each", "more", "most", "only", "over", "such", "what", "when", "which",
    "while", "would",
];

/// How many checker calls and System One calls go at once, at the least: a checker whose host measured
/// more is sent as many as it measured ([`Checkers::at_once`]).
const AT_ONCE: usize = 8;

/// The most a check of one fact may write, in tokens (S242, an `assumption`): its answer is a yes or no
/// and a line of why, about 60 tokens; on the sample folder one ran to 939 and held its batch 33 s.
/// Past it, the call is stopped and the fact is not checked.
pub const FACT_REPLY_TOKENS: u32 = 400;

/// What a correction may write beyond the claim it is given (S243, an assumption to be timed):
/// the JSON around them and a little slack.
pub const REPAIR_MARGIN_TOKENS: u32 = 300;

/// The least a correction that thinks is given for its thinking (S243, an assumption).
pub const REPAIR_THINKING_TOKENS: u32 = 1500;

/// The most a correction of these claims may write (S243; one claim a call since S334): their own words over again,
/// counted at three characters a token and doubled for a rewrite that runs longer, and the margin;
/// when it thinks, as much again for the thinking, and never less than its floor. Past it the call is
/// stopped, and the claims stay marked.
pub(crate) fn repair_reply_tokens(claims: &[&str], thinks: bool) -> u32 {
    let chars: usize = claims.iter().map(|c| c.chars().count()).sum();
    let words = u32::try_from(chars / 3).unwrap_or(u32::MAX);
    let writing = words.saturating_mul(2).saturating_add(REPAIR_MARGIN_TOKENS);
    if thinks {
        writing.saturating_add(writing.max(REPAIR_THINKING_TOKENS))
    } else {
        writing
    }
}

/// The most characters a fact check's `why` may hold (S242).
const WHY_CHARS: u32 = 300;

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
    /// Claims given a passage the check found in a document they cite, which states a fact their own
    /// passages did not (ADR 0076).
    #[serde(default)]
    pub recited: usize,
    /// Of those, the claims given a passage of another document the run was shown (S483).
    #[serde(default)]
    pub recited_shown: usize,
    /// Claims kept but marked as not stated by their sources.
    pub marked: usize,
    /// Claims with a fact whose check could not be made, stopped past its limit or failed (S242):
    /// open, said as not checked, never as stated.
    #[serde(default)]
    pub unchecked: usize,
    /// Claims with a fact System One was not sure of and no chat model to judge it (S451, S456):
    /// open, never stated.
    #[serde(default)]
    pub unconfirmed: usize,
    /// Whether this was the quick check (S451, S456): code and System One, the chat model judging
    /// only what they left open, and nothing corrected.
    #[serde(default)]
    pub quick: bool,
    pub facts: usize,
    /// Why the check did not run, or ran only in part, in plain words.
    pub note: Option<String>,
    /// Why a correction was asked of the chat model (S442): what stood did not answer the question,
    /// or nothing could say that it did. None where the claims not stated were kept, marked.
    #[serde(default)]
    pub corrected_because: Option<String>,
}

impl SupportReport {
    /// Claims left open (S456): a fact of each could not be checked to the end.
    pub fn open(&self) -> usize {
        self.unchecked + self.unconfirmed
    }

    /// Whether the check ran over the claims: it neither found no model for the checker role nor failed
    /// before checking a fact. One that ran in part marks each claim it could not clear.
    pub fn ran(&self) -> bool {
        self.note.is_none() || self.facts > 0
    }

    /// The check in a sentence, for beside the verdict.
    pub fn words(&self) -> String {
        if let (false, Some(note)) = (self.ran(), &self.note) {
            return note.clone();
        }
        let mut s = format!(
            "{}: {} of {} claims stated",
            match self.quick {
                true => {
                    "Checked against their sources by code and System One, and by the chat model where they were not sure"
                }
                false => "Checked fact by fact against their sources",
            },
            self.stated,
            self.claims
        );
        let found = |r: usize| {
            format!(
                "{r} with a passage the check found in a document {}",
                if r == 1 { "it cites" } else { "they cite" }
            )
        };
        let shown = self.recited_shown.min(self.recited);
        let mut why: Vec<String> = Vec::new();
        if self.recited > shown {
            why.push(found(self.recited - shown));
        }
        if shown > 0 {
            why.push(format!(
                "{shown} with a passage of another document the run read"
            ));
        }
        if self.repaired > 0 {
            why.push(format!("{} after a correction", self.repaired));
        }
        if !why.is_empty() {
            s.push_str(&format!(" ({})", why.join(", ")));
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
        if self.unchecked > 0 {
            s.push_str(&format!(
                ", {} with a fact that could not be checked",
                self.unchecked
            ));
        }
        if self.unconfirmed > 0 {
            s.push_str(&format!(
                ", {} not confirmed: System One was not sure, and there is no chat model to judge",
                self.unconfirmed
            ));
        }
        s.push('.');
        if let Some(why) = &self.corrected_because {
            s.push_str(&format!(" A correction was asked for: {why}."));
        }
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
    /// False when its check could not be made (S242): then it is neither stated nor not stated.
    checked: bool,
    /// The quick check left it open (S451, S456): System One was not sure of it and there is no
    /// chat model to judge it. Not checked, and no failure of the check either.
    unsure: bool,
}

/// The most characters of a claim checked as the one fact it is (S441, an `assumption`): a short
/// sentence states one thing, and a split of it only wrote it out again.
pub const ONE_FACT_CHARS: usize = 160;

/// Whether a claim is one short sentence: no longer than [`ONE_FACT_CHARS`], with no second sentence,
/// no list and no clause set off by a semicolon.
pub(crate) fn one_short_sentence(claim: &str) -> bool {
    let text = crate::figures::without_markers(claim);
    let text = text.trim();
    if text.is_empty() || text.chars().count() > ONE_FACT_CHARS || text.contains(['\n', ';']) {
        return false;
    }
    // A full stop, a question mark or an exclamation mark, a space and a capital: another sentence
    // follows. After "approx." or "Ltd." what follows starts small, or with a figure.
    let chars: Vec<char> = text.chars().collect();
    !chars
        .windows(3)
        .any(|w| matches!(w[0], '.' | '?' | '!') && w[1] == ' ' && w[2].is_uppercase())
}

/// A claim's sentences (S451), for the quick check: cut where a full stop, a question mark or an
/// exclamation mark is followed by a space and a capital, and at each new line; the claim itself
/// where it is one sentence. One under [`SENTENCE_CHARS`] is joined to its neighbour. After "approx." or "Ltd." what follows starts small, or with a figure.
pub(crate) fn sentences(claim: &str) -> Vec<String> {
    let chars: Vec<char> = claim.chars().collect();
    let mut out = Vec::new();
    let mut from = 0;
    for i in 0..chars.len() {
        let ends = chars[i] == '\n'
            || (matches!(chars[i], '.' | '?' | '!')
                && chars.get(i + 1) == Some(&' ')
                && chars.get(i + 2).is_some_and(|c| c.is_uppercase())
                && !(chars[i] == '.' && after_a_title(&chars[from..i])));
        if ends {
            out.push(chars[from..=i].iter().collect::<String>());
            from = i + 1;
        }
    }
    out.push(chars[from..].iter().collect::<String>());
    let pieces: Vec<String> = out
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !crate::figures::without_markers(s).trim().is_empty())
        .collect();
    // A sentence too short to state anything by itself, such as "Yes." or "It did.", is read with
    // the one after it, or the one before where it comes last: alone, nothing could state it.
    let mut out: Vec<String> = Vec::new();
    let mut lead = String::new();
    for piece in pieces {
        let piece = match lead.is_empty() {
            true => piece,
            false => format!("{lead} {piece}"),
        };
        lead.clear();
        match crate::figures::without_markers(&piece)
            .trim()
            .chars()
            .count()
            < SENTENCE_CHARS
        {
            true => lead = piece,
            false => out.push(piece),
        }
    }
    if !lead.is_empty() {
        match out.last_mut() {
            Some(last) => {
                last.push(' ');
                last.push_str(&lead);
            }
            None => out.push(lead),
        }
    }
    match out.len() {
        0 | 1 => vec![claim.to_string()],
        _ => out,
    }
}

/// Whether the words so far end in what may be a title or a short form before a name, "Dr", "Mrs" or
/// "St": at most three letters, the first a capital. A sentence is not cut after one, since a name cut
/// from its title states nothing; a sentence that ends in such a word is read with the next.
fn after_a_title(so_far: &[char]) -> bool {
    let word: Vec<char> = so_far
        .iter()
        .rev()
        .take_while(|c| !c.is_whitespace())
        .copied()
        .collect();
    (1..=3).contains(&word.len())
        && word.iter().all(|c| c.is_alphabetic())
        && word.last().is_some_and(|c| c.is_uppercase())
}

/// The fewest characters a sentence is checked alone at (S451, an `assumption`).
pub const SENTENCE_CHARS: usize = 16;

/// Why a fact could not be checked when System One was not sure of it, or did not answer, and no
/// chat model is there to judge it (S441).
pub const NO_CHECKER: &str =
    "System One was not sure of it, and there is no chat model to judge it";

/// The same where System One was asked and did not answer (S445): no answer is not a doubt.
pub const SILENT_NO_CHECKER: &str =
    "System One did not answer, and there is no chat model to judge it";

/// The models the check calls.
pub(crate) struct Checkers<'a> {
    /// The chat model that splits a longer claim and judges what System One is not sure of; with
    /// none, code and System One check what they can, and the rest reads as not checked (S441).
    pub checker: Option<&'a Routed>,
    pub answerer: Option<&'a Routed>,
    pub system_one: Option<OllamaSystemOne>,
    pub project: String,
    /// Whether the one correction thinks before it writes (S243): the lever's, on unless set off.
    pub repair_thinks: bool,
    /// What the person asked, where the check is told (S442): what the claims that stand are read
    /// against before a correction is asked for.
    pub question: Option<String>,
    /// What ends the check early (S443); none where nothing does.
    pub ending: Option<Ending<'a>>,
    /// The questions System One was asked and did not answer (S445), and why the first time: its
    /// silence is never a "no", and the check says what it did in its place.
    pub silent: std::sync::Mutex<(usize, Option<String>)>,
    /// The run's spans, where the check is part of a run that keeps them (S449): its calls to the
    /// chat model are counted as time in the models, on the span of the checks.
    pub spans: Option<std::sync::Arc<crate::spans::Spans>>,
    /// The quick check (S451, S456, ADR 0148): a longer claim is split into its sentences by code,
    /// the chat model judges only a fact System One was not sure of or did not answer on, and a
    /// claim not stated is kept, marked, never corrected.
    pub quick: bool,
    /// The passages the run was shown (S483): a fact its claim's passages do not state may be stated by
    /// one of another document, which is then cited beside them. None where the check is not of a run.
    pub shown: Vec<crate::work::Citation>,
}

/// What ends the check before every fact is checked (S443): the person's Stop, and the run's budget,
/// which the check's own calls to the chat model count in. A fact not reached reads "not checked".
pub(crate) struct Ending<'a> {
    cancel: &'a cc_host::Cancel,
    budget: cc_core::Budget,
    /// The calls and tokens the run spent, and those the check has since: a call counts as it
    /// starts. Its time is not kept here: it is read from the clock.
    spent: std::sync::Mutex<cc_core::Meter>,
    /// When the run began.
    began: std::time::Instant,
}

/// Why a check that was stopped did no more.
pub const CHECK_STOPPED: &str = "the check was stopped";

impl<'a> Ending<'a> {
    /// The check ends on `cancel`, or once `spent`, the run's own calls and tokens, with the
    /// check's added reaches a ceiling of `budget`, or once the time since the run `began` does.
    /// Time is the clock's, as the run's own ceiling reads it (S324): never the times of calls
    /// that ran side by side added up, which a long reading in parts passes many times over.
    pub(crate) fn new(
        cancel: &'a cc_host::Cancel,
        budget: cc_core::Budget,
        spent: cc_core::Meter,
        began: std::time::Instant,
    ) -> Self {
        Ending {
            cancel,
            budget,
            spent: std::sync::Mutex::new(spent),
            began,
        }
    }

    /// Why nothing more is asked, where the check has ended.
    fn ended(&self) -> Option<String> {
        if self.cancel.is_cancelled() {
            return Some(CHECK_STOPPED.into());
        }
        let mut spent = *self.spent.lock().unwrap_or_else(|p| p.into_inner());
        spent.millis = u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.budget.reached(&spent).map(|ceiling| {
            format!(
                "the run reached its ceiling of {}",
                match ceiling {
                    cc_core::Ceiling::Calls => "model calls",
                    cc_core::Ceiling::Tokens => "tokens",
                    cc_core::Ceiling::Minutes => "time",
                }
            )
        })
    }

    /// Takes a chat call's place in the run's count, or says why it is not made.
    fn begin_call(&self) -> std::result::Result<(), String> {
        match self.ended() {
            Some(why) => Err(why),
            None => {
                self.spent.lock().unwrap_or_else(|p| p.into_inner()).calls += 1;
                Ok(())
            }
        }
    }

    fn add_tokens(&self, tokens: u64) {
        let mut spent = self.spent.lock().unwrap_or_else(|p| p.into_inner());
        spent.tokens = spent.tokens.saturating_add(tokens);
    }
}

/// What becomes of claims found not stated (S442).
enum Unsupported {
    /// Kept as they are, marked: the claims that stand answer the question.
    Kept,
    /// Sent to the chat model once, with why where the question was known.
    Corrected(Option<String>),
}

impl<'a> Checkers<'a> {
    pub(crate) fn from_routes<'r>(routes: &'r Routes, project: &str) -> Option<Checkers<'r>> {
        let checkers = Checkers {
            checker: routes.get(Role::Checker),
            answerer: routes.get(Role::Planner),
            system_one: routes
                .decision_model(Some(project))
                .map(|s| s.for_task("support")),
            project: project.to_string(),
            repair_thinks: true,
            question: None,
            ending: None,
            silent: Default::default(),
            spans: None,
            quick: false,
            shown: Vec::new(),
        };
        // With neither a chat model nor System One, nothing can judge a fact.
        (checkers.checker.is_some() || checkers.system_one.is_some()).then_some(checkers)
    }

    /// The models the check calls as the levers say (S097): with System One's pre-check off, the checker
    /// judges every fact, System One asked nothing.
    pub(crate) fn with_levers<'r>(
        routes: &'r Routes,
        project: &str,
        levers: &crate::Levers,
    ) -> Option<Checkers<'r>> {
        let mut checkers = Checkers::from_routes(routes, project)?;
        if !levers.pre_check {
            checkers.system_one = None;
        }
        checkers.repair_thinks = levers.correction_thinking;
        // The quick check, unless the lever asks for the full one (S451, S456): with System One
        // there, the chat model judges only what it leaves open. With none, the chat model checks
        // as before.
        if !levers.full_check && checkers.system_one.is_some() {
            checkers.quick = true;
        }
        (checkers.checker.is_some() || checkers.system_one.is_some()).then_some(checkers)
    }

    /// The same, ended by the person's Stop or the run's budget (S443).
    pub(crate) fn until(mut self, ending: Ending<'a>) -> Self {
        self.ending = Some(ending);
        self
    }

    /// The check's chat calls are timed into the run's `spans` (S449).
    pub(crate) fn spanned(mut self, spans: std::sync::Arc<crate::spans::Spans>) -> Self {
        self.spans = Some(spans);
        self
    }

    /// Why the check asks nothing more, where it has ended (S443).
    fn ended(&self) -> Option<String> {
        self.ending.as_ref().and_then(Ending::ended)
    }

    /// A System One decision of the check, given up the moment the person stops it (S443): a
    /// request still waiting its turn on its host is then never sent.
    async fn decide(
        &self,
        s1: &OllamaSystemOne,
        state: &str,
        questions: &BTreeMap<String, cc_models::Question>,
    ) -> Option<cc_models::Answers> {
        // On the heap: a request's future, held by value by all that waits on it, would fill the
        // stack of the ask it is part of.
        let asking = Box::pin(s1.decide(state, questions));
        let said = match &self.ending {
            Some(ending) => ending.cancel.until(asking).await?,
            None => asking.await,
        };
        said.map_err(|e| {
            let mut silent = self.silent.lock().unwrap_or_else(|p| p.into_inner());
            silent.0 += 1;
            silent.1.get_or_insert_with(|| e.entry().message);
        })
        .ok()
    }

    /// What the check says when System One left questions unanswered (S445).
    fn silence(&self) -> Option<String> {
        let silent = self.silent.lock().unwrap_or_else(|p| p.into_inner());
        let why = silent.1.as_deref()?.trim_end_matches('.');
        Some(format!(
            "System One did not answer {} the check put to it ({why}): what it was asked went to the chat model in its place, or reads as not checked.",
            match silent.0 {
                1 => "1 question".to_string(),
                n => format!("{n} questions"),
            }
        ))
    }

    /// The same, told what the person asked.
    pub(crate) fn asked(mut self, question: &str) -> Self {
        self.question = Some(question.to_string());
        self
    }

    /// The passages the run was shown (S483).
    pub(crate) fn shown(mut self, passages: Vec<crate::work::Citation>) -> Self {
        self.shown = passages;
        self
    }

    /// Whether claims found not stated are kept, marked, or corrected (S442): kept where System One
    /// says the claims that stand, `standing`, answer the question. With none standing, or nothing
    /// to say that they answer it, a correction is asked for as before, and why is told.
    async fn unsupported(&self, standing: &[&str]) -> Unsupported {
        // The quick check corrects nothing (S451): what is not stated is kept, marked.
        if self.quick {
            return Unsupported::Kept;
        }
        let Some(question) = &self.question else {
            return Unsupported::Corrected(None);
        };
        let because = |why: &str| Unsupported::Corrected(Some(why.to_string()));
        if standing.is_empty() {
            return because("no claim stands without them");
        }
        let Some(s1) = &self.system_one else {
            return because(
                "no decision model says whether the claims that stand answer the question",
            );
        };
        let state = format!(
            "Question: {question}\n\nStatements:\n{}",
            standing
                .iter()
                .map(|c| format!("- {c}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let qs: BTreeMap<String, cc_models::Question> = [(
            "stands".to_string(),
            cc_models::Question::Noul {
                instructions: STANDS_QUESTION.to_string(),
            },
        )]
        .into_iter()
        .collect();
        match self
            .decide(s1, &state, &qs)
            .await
            .as_ref()
            .and_then(|a| a.get("stands"))
        {
            Some(Answer::Noul { yes, .. }) if *yes >= STANDS_AT => Unsupported::Kept,
            Some(Answer::Noul { .. }) => {
                because("the claims that stand do not answer the question")
            }
            _ => because(
                "System One could not say whether the claims that stand answer the question",
            ),
        }
    }

    /// How many checks go at once (S323): as many as the checker's host measured it takes, and never
    /// fewer than [`AT_ONCE`], which System One on this computer takes.
    pub(crate) fn at_once(&self) -> usize {
        self.checker
            .and_then(|c| c.abilities.as_ref())
            .map_or(AT_ONCE, |a| (a.parallel_slots as usize).max(AT_ONCE))
    }

    // Its purpose names the call in the trace (S398).
    #[allow(clippy::too_many_arguments)]
    async fn call(
        &self,
        routed: &Routed,
        purpose: cc_models::ChatPurpose,
        system: &str,
        user: String,
        schema: &Value,
        think: bool,
        cap: Option<u32>,
    ) -> std::result::Result<Value, String> {
        let req = ChatRequest {
            purpose,
            model: routed.model.clone(),
            system: Some(system.to_string()),
            messages: vec![ChatMessage::user(user)],
            format: Some(schema.clone()),
            think: think && routed.abilities.as_ref().is_some_and(|a| a.think),
            num_ctx: routed
                .abilities
                .as_ref()
                .map_or(cc_models::MIN_READING_CONTEXT, |a| a.context_length),
            max_reply: cap,
        };
        // Timed with the run's other calls when timing is on (S237).
        let timed = crate::timing::started(
            "Checker",
            &routed.model,
            &routed.address,
            req.think,
            system,
            Some(schema),
            &req.messages[0].content,
        );
        // The call counts in the run's budget as it starts, and a Stop gives it up (S443).
        if let Some(ending) = &self.ending {
            ending.begin_call()?;
        }
        let client = routed
            .client
            .clone()
            .for_project(Some(self.project.clone()));
        let asking = Box::pin(client.chat_json(&req, schema));
        let _spanned = self.spans.as_ref().map(|s| s.chat());
        let asked = match &self.ending {
            Some(ending) => match ending.cancel.until(asking).await {
                Some(asked) => asked,
                None => return Err(CHECK_STOPPED.into()),
            },
            None => asking.await,
        };
        if let (Some(ending), Ok(reply)) = (&self.ending, asked.as_ref()) {
            let usage = &reply.reply.usage;
            ending.add_tokens(u64::from(usage.tokens_in) + u64::from(usage.tokens_out));
        }
        if let (Some(timed), Ok(reply)) = (timed, asked.as_ref()) {
            timed.done(Some(&reply.reply.usage));
        }
        // What the check's call was sent, kept with the run's result (S458).
        if let (Some(spans), Ok(reply)) = (&self.spans, asked.as_ref()) {
            spans.sent(
                "check",
                system.chars().count()
                    + req.messages[0].content.chars().count()
                    + schema.to_string().chars().count(),
                &reply.reply.usage,
            );
        }
        asked
            .map(|r| r.value)
            .map_err(|e| cc_catalogue::Catalogued::entry(&e).message)
    }

    /// Each claim's facts, by its place. A claim code wrote (`as_written`) is the one fact it was
    /// written as, and so is a claim of one short sentence (S441): neither is sent to be split. Each
    /// other claim is split in a call of its own and side by side (S435): one reply for them all was
    /// written out end to end while nothing was checked. A claim whose own call fails, or that the
    /// split left out, is checked whole, as every claim is with no chat model; when every call made
    /// fails, that is the error.
    async fn split(
        &self,
        claims: &[(usize, String)],
        as_written: bool,
    ) -> std::result::Result<BTreeMap<usize, Vec<String>>, String> {
        // The quick check splits a longer claim into its sentences by code (S451): each is judged
        // with its claim shown, so what one leaves out the claim still says.
        if self.quick && !as_written {
            return Ok(claims
                .iter()
                .map(|(n, text)| (*n, sentences(text)))
                .collect());
        }
        let whole = |text: &str| as_written || self.checker.is_none() || one_short_sentence(text);
        let to_split: Vec<&(usize, String)> = claims.iter().filter(|(_, t)| !whole(t)).collect();
        let split: Vec<(usize, std::result::Result<Vec<String>, String>)> =
            futures_util::stream::iter(to_split)
                .map(|(n, text)| async move { (*n, self.facts_of(text).await) })
                .buffered(self.at_once())
                .collect()
                .await;
        if !split.is_empty() && split.iter().all(|(_, r)| r.is_err()) {
            return split
                .into_iter()
                .find_map(|(_, r)| r.err())
                .map_or_else(|| Ok(BTreeMap::new()), Err);
        }
        let mut split: BTreeMap<usize, Vec<String>> = split
            .into_iter()
            .filter_map(|(n, facts)| Some((n, facts.ok()?)))
            .collect();
        Ok(claims
            .iter()
            .map(|(n, text)| (*n, split.remove(n).unwrap_or_else(|| vec![text.clone()])))
            .collect())
    }

    /// One claim's facts, as the checker splits them; the claim itself where the reply leaves it out.
    async fn facts_of(&self, claim: &str) -> std::result::Result<Vec<String>, String> {
        let Some(checker) = self.checker else {
            return Ok(vec![claim.to_string()]);
        };
        let schema = json!({"type": "object", "required": ["claims"], "additionalProperties": false,
            "properties": {"claims": {"type": "array", "items": {"type": "object", "required": ["n", "facts"],
                "additionalProperties": false, "properties": {"n": {"type": "integer"},
                "facts": {"type": "array", "items": {"type": "string"}}}}}}});
        let v = self
            .call(
                checker,
                cc_models::ChatPurpose::SplitClaims,
                SPLIT_SYSTEM,
                format!("The claims:\n\n1. {claim}\n"),
                &schema,
                false,
                None,
            )
            .await?;
        let Some(items) = v["claims"].as_array().filter(|c| !c.is_empty()) else {
            return Ok(vec![claim.to_string()]);
        };
        Ok(items
            .iter()
            .flat_map(|c| c["facts"].as_array().into_iter().flatten())
            .filter_map(|f| f.as_str().map(str::trim))
            .filter(|f| !f.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// One fact against its claim's passages: its figures, dates and names compared in code (S441),
    /// then System One, then the checker. Not stated, System One is asked whether the passages say
    /// otherwise only where that is `wanted`: a passage of another document counts only where it
    /// states the fact (S483).
    async fn check_fact(
        &self,
        fact: &str,
        claim: &str,
        passages: &str,
        otherwise: Otherwise,
    ) -> std::result::Result<FactCheck, String> {
        let contradicted = async |state: &str| match otherwise {
            Otherwise::Wanted => self.contradicted(state).await,
            Otherwise::NotWanted => Some(false),
        };
        // Stopped, or past the run's budget, between facts: this one is not checked (S443).
        if let Some(why) = self.ended() {
            return Ok(FactCheck {
                fact: fact.to_string(),
                stated: false,
                why,
                checked: false,
                unsure: false,
            });
        }
        let not = |why: String| FactCheck {
            fact: fact.to_string(),
            stated: false,
            why,
            checked: true,
            unsure: false,
        };
        for f in claim_figures(fact) {
            if !holds(&f, passages) {
                return Ok(not(format!("{} is not in its sources", f.raw)));
            }
        }
        // A date and a name are compared as typed values too (S441, F12): a date the passages surely
        // do not give, and a name they write with another accent, character by character.
        if let Some(date) = crate::figures::date_not_given(fact, passages) {
            return Ok(not(format!("{date} is not in its sources")));
        }
        if let Some((name, theirs)) = crate::figures::name_written_otherwise(fact, passages) {
            return Ok(not(format!("its sources write {name} as {theirs}")));
        }
        // The claim the fact is from goes with it, before the passages (S435): split out, "it was
        // postponed" no longer says what was, and judged alone it was true of whichever was.
        let told = format!("The person was told: {claim}\n\nPassages:\n{passages}");
        let state = format!("{told}\n\nClaim: {fact}");
        let mut unanswered = false;
        if let Some(s1) = &self.system_one {
            let qs: BTreeMap<String, cc_models::Question> = [(
                "states".to_string(),
                cc_models::Question::Noul {
                    instructions: FACT_QUESTION.to_string(),
                },
            )]
            .into_iter()
            .collect();
            let said = self.decide(s1, &state, &qs).await;
            unanswered = said.is_none();
            if let Some(a) = said
                && let Some(Answer::Noul { yes, .. }) = a.get("states")
            {
                if *yes >= STATED_FROM {
                    return Ok(FactCheck {
                        fact: fact.to_string(),
                        stated: true,
                        why: String::new(),
                        checked: true,
                        unsure: false,
                    });
                }
                if *yes < NOT_STATED_BELOW {
                    return Ok(not(match contradicted(&state).await {
                        Some(true) => SAY_OTHERWISE.into(),
                        Some(false) => "its sources do not state it".into(),
                        None => format!("its sources do not state it; {OTHERWISE_UNANSWERED}"),
                    }));
                }
            }
        }
        let schema = json!({"type": "object", "required": ["stated", "why"], "additionalProperties": false,
            "properties": {"stated": {"type": "boolean"}, "why": {"type": "string", "maxLength": WHY_CHARS}}});
        // With no chat model to judge what System One was not sure of, the fact is not checked: never
        // stated, and never ruled out (S441). In the quick check that is no failure of the check
        // (S451): System One answered, and the fact is left open.
        let Some(checker) = self.checker else {
            return Ok(FactCheck {
                fact: fact.to_string(),
                stated: false,
                why: match unanswered {
                    true => SILENT_NO_CHECKER.into(),
                    false => NO_CHECKER.into(),
                },
                checked: false,
                unsure: self.quick && !unanswered,
            });
        };
        // Held to what its answer needs (S242): a call that runs past it, or fails, leaves this fact not
        // checked and the others go on.
        let v = match self
            .call(
                checker,
                cc_models::ChatPurpose::JudgeFact,
                CHECK_SYSTEM,
                format!("{told}\n\nFact: {fact}"),
                &schema,
                false,
                Some(FACT_REPLY_TOKENS),
            )
            .await
        {
            Ok(v) => v,
            Err(why) => {
                return Ok(FactCheck {
                    fact: fact.to_string(),
                    stated: false,
                    why,
                    checked: false,
                    unsure: false,
                });
            }
        };
        let stated = v["stated"].as_bool().unwrap_or(false);
        let mut why = v["why"].as_str().unwrap_or_default().trim().to_string();
        // The checker decides; System One only adds that the sources say otherwise (S361).
        if !stated {
            let more = match contradicted(&state).await {
                Some(true) => Some(SAY_OTHERWISE),
                Some(false) => None,
                None => Some(OTHERWISE_UNANSWERED),
            };
            if let Some(more) = more {
                why = match why.trim_end_matches('.') {
                    "" => more.to_string(),
                    said => format!("{said}; {more}"),
                };
            }
        }
        Ok(FactCheck {
            fact: fact.to_string(),
            stated,
            why,
            checked: true,
            unsure: false,
        })
    }

    /// Whether System One reads the passages as contradicting the fact: asked only of a fact that
    /// is not stated; no with no decision model or an answer short of its line, and none when it was
    /// asked and gave no answer (S385).
    async fn contradicted(&self, state: &str) -> Option<bool> {
        let Some(s1) = &self.system_one else {
            return Some(false);
        };
        let qs: BTreeMap<String, cc_models::Question> = [(
            "contradicts".to_string(),
            cc_models::Question::Noul {
                instructions: CONTRADICTION_QUESTION.to_string(),
            },
        )]
        .into_iter()
        .collect();
        match self
            .decide(s1, state, &qs)
            .await
            .as_ref()
            .and_then(|a| a.get("contradicts"))
        {
            Some(Answer::Noul { yes, .. }) => Some(*yes >= CONTRADICTED_AT),
            _ => None,
        }
    }

    /// Every fact of these claims, checked [`Checkers::at_once`] at a time; a claim's facts by its place.
    async fn check(
        &self,
        claims: &[(usize, String)],
        passages: &BTreeMap<usize, String>,
        as_written: bool,
    ) -> std::result::Result<BTreeMap<usize, Vec<FactCheck>>, String> {
        let facts = self.split(claims, as_written).await?;
        let told: BTreeMap<usize, &str> = claims.iter().map(|(n, t)| (*n, t.as_str())).collect();
        let told = &told;
        let jobs: Vec<(usize, usize, String)> = facts
            .iter()
            .flat_map(|(n, fs)| fs.iter().map(move |f| (*n, f.clone())))
            .enumerate()
            .map(|(i, (n, f))| (i, n, f))
            .collect();
        // Each call's place is taken by the next as soon as it answers (S242): a slow one holds up no
        // other's start. Put back in order after.
        let mut done: Vec<(usize, usize, std::result::Result<FactCheck, String>)> =
            futures_util::stream::iter(jobs)
                .map(|(i, n, f)| async move {
                    let p = passages.get(&n).map_or("", String::as_str);
                    let claim = told.get(&n).map_or(f.as_str(), |c| *c);
                    (i, n, self.check_fact(&f, claim, p, Otherwise::Wanted).await)
                })
                .buffer_unordered(self.at_once())
                .collect()
                .await;
        done.sort_by_key(|(i, _, _)| *i);
        // With not one fact's check made, the check did not run, and why is the error: as it was when
        // the split, asked first of every claim, failed for them all. A check that ran in part marks
        // each claim it could not clear (S242).
        if !done.is_empty()
            && let Some(why) = done
                .iter()
                .map(|(_, _, r)| match r {
                    // A fact the quick check left open was checked: its check did not fail (S451).
                    Ok(f) if !f.checked && !f.unsure => Some(f.why.clone()),
                    _ => None,
                })
                .collect::<Option<Vec<String>>>()
                .and_then(|whys| whys.into_iter().next())
        {
            return Err(why);
        }
        let done = done.into_iter().map(|(_, n, r)| (n, r));
        let mut out: BTreeMap<usize, Vec<FactCheck>> =
            claims.iter().map(|(n, _)| (*n, Vec::new())).collect();
        for (n, r) in done {
            out.entry(n).or_default().push(r?);
        }
        Ok(out)
    }

    /// The answering model's correction of these claims, each in a call of its own and side by side
    /// (S334): new words, or withdrawn (`None`). One call for them all let a single reply decide every
    /// claim at once, and one such reply withdrew most of an answer. A claim whose own call fails is left out, to stay
    /// marked, with why beside the map; when every call fails, that is the error.
    async fn repair(
        &self,
        failing: &[(usize, String, Vec<FactCheck>)],
        passages: &BTreeMap<usize, String>,
    ) -> std::result::Result<(BTreeMap<usize, Option<String>>, Option<String>), String> {
        let Some(answerer) = self.answerer else {
            return Err("there is no answering model to correct them".into());
        };
        if let Some(why) = self.ended() {
            return Err(why);
        }
        let schema = json!({"type": "object", "required": ["claims"], "additionalProperties": false,
            "properties": {"claims": {"type": "array", "items": {"type": "object",
                "required": ["n", "text", "withdraw"], "additionalProperties": false,
                "properties": {"n": {"type": "integer"}, "text": {"type": "string"},
                    "withdraw": {"type": "boolean"}}}}}});
        // It thinks when the lever says so and its model can.
        let thinks = self.repair_thinks && answerer.abilities.as_ref().is_some_and(|a| a.think);
        // As many at once as the answering model's host measured it takes.
        let at_once = answerer
            .abilities
            .as_ref()
            .map_or(1, |a| (a.parallel_slots as usize).max(1));
        let schema = &schema;
        let done: Vec<(usize, std::result::Result<Option<String>, String>)> =
            futures_util::stream::iter(failing)
                .map(|(n, text, facts)| async move {
                    // Only what was ruled not stated: a fact whose check failed is not known to be wrong.
                    let not: Vec<String> = facts
                        .iter()
                        .filter(|f| f.checked && !f.stated)
                        .map(|f| format!("- {} ({})", f.fact, f.why))
                        .collect();
                    // The one claim of its call, numbered 1 as a model numbers a list.
                    let listing = format!(
                        "Claim 1: {text}\nIts passages:\n{}\nNot stated by them:\n{}\n\n",
                        passages.get(n).map_or("", String::as_str),
                        not.join("\n")
                    );
                    // Held to what its answer needs, as each fact's check is (S242, S243): a correction
                    // that runs past it is stopped, and its claim stays marked as not stated.
                    let cap = repair_reply_tokens(&[text.as_str()], thinks);
                    let v = self
                        .call(
                            answerer,
                            cc_models::ChatPurpose::CorrectClaim,
                            REPAIR_SYSTEM,
                            listing,
                            schema,
                            thinks,
                            Some(cap),
                        )
                        .await;
                    let corrected = v.and_then(|v| {
                        let c = v["claims"]
                            .as_array()
                            .and_then(|claims| claims.first())
                            .ok_or_else(|| "the correction held no claim".to_string())?;
                        // Its words only: the claim keeps its own citations, and markers written into
                        // the words would show twice (seen live, 7 November 2026).
                        let text =
                            crate::figures::without_markers(c["text"].as_str().unwrap_or_default());
                        let withdrawn = c["withdraw"].as_bool().unwrap_or(false) || text.is_empty();
                        Ok((!withdrawn).then_some(text))
                    });
                    (*n, corrected)
                })
                .buffer_unordered(at_once)
                .collect()
                .await;
        let mut out = BTreeMap::new();
        let mut failed: Vec<String> = Vec::new();
        for (n, corrected) in done {
            match corrected {
                Ok(c) => {
                    out.insert(n, c);
                }
                Err(why) => failed.push(why),
            }
        }
        match failed.first() {
            Some(why) if out.is_empty() => Err(why.clone()),
            Some(why) => {
                let note = format!(
                    "{} of the {} failing claims {} not corrected ({why}).",
                    failed.len(),
                    failing.len(),
                    if failed.len() == 1 { "was" } else { "were" }
                );
                Ok((out, Some(note)))
            }
            None => Ok((out, None)),
        }
    }
}

/// The passages of a claim's documents that may state a fact, best first: chunks it does not already
/// cite, ranked by how many of the fact's words and figures they hold, at most [`RECITE_TRIES`], none
/// holding fewer than two.
fn candidates<'c>(
    fact: &str,
    chunks: &'c [cc_ingest::Chunk],
    cited: &[(String, usize, usize)],
) -> Vec<&'c cc_ingest::Chunk> {
    let lower = fact.to_lowercase();
    let words: std::collections::BTreeSet<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4 && !COMMON.contains(w))
        .collect();
    let figures = claim_figures(fact);
    let mut scored: Vec<(usize, &cc_ingest::Chunk)> = chunks
        .iter()
        .filter(|c| {
            !cited
                .iter()
                .any(|(d, s, e)| d == &c.doc_id && c.start >= *s && c.end <= *e)
        })
        .map(|c| {
            let text = c.text.to_lowercase();
            let held = words.iter().filter(|w| text.contains(*w)).count()
                + 2 * figures.iter().filter(|f| holds(f, &c.text)).count();
            (held, c)
        })
        .filter(|(held, _)| *held >= 2)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.start.cmp(&b.1.start)));
    scored
        .into_iter()
        .take(RECITE_TRIES)
        .map(|(_, c)| c)
        .collect()
}

/// Before any correction (ADR 0076): each fact not stated is checked against the passages of the
/// documents its claim cites that score best for it, then against those of other documents the run was
/// shown (S483); one that states it is added to the claim's citations, and the fact counts as stated. A
/// passage of another document is only ever cited where it states the fact. Returns how many failing
/// claims this left with every fact stated, and how many of those were given a passage the run was
/// shown of another document.
async fn recite(
    checkers: &Checkers<'_>,
    claims: &mut [CitedClaim],
    checked: &mut BTreeMap<usize, Vec<FactCheck>>,
    passages: &mut BTreeMap<usize, String>,
    chunks_of: &dyn Fn(&str) -> Vec<cc_ingest::Chunk>,
) -> (usize, usize) {
    let mut chunks: BTreeMap<String, Vec<cc_ingest::Chunk>> = BTreeMap::new();
    type Try = (cc_ingest::Chunk, Option<crate::work::Citation>);
    let mut jobs: Vec<(usize, usize, String, String, Vec<Try>)> = Vec::new();
    // The passages the run was shown, as the check's search reads them: each its own, numbered.
    let shown: Vec<cc_ingest::Chunk> = checkers
        .shown
        .iter()
        .enumerate()
        .map(|(i, c)| cc_ingest::Chunk {
            id: i.to_string(),
            doc_id: c.doc_id.clone(),
            start: c.start,
            end: c.end,
            text: c.snippet.clone(),
            heading: None,
        })
        .collect();
    for (n, facts) in checked.iter() {
        // A claim whose every fact is stated has nothing to look for: its documents are not read.
        let Some(claim) = claims.get(*n).filter(|_| facts.iter().any(|f| !f.stated)) else {
            continue;
        };
        let cited: Vec<(String, usize, usize)> = claim
            .citations
            .iter()
            .map(|c| (c.doc_id.clone(), c.start, c.end))
            .collect();
        let mut pool: Vec<cc_ingest::Chunk> = Vec::new();
        let docs: std::collections::BTreeSet<&str> =
            claim.citations.iter().map(|c| c.doc_id.as_str()).collect();
        // Another document's passages the run was shown; its own documents' are all in the pool.
        let others: Vec<cc_ingest::Chunk> = shown
            .iter()
            .filter(|c| !docs.contains(c.doc_id.as_str()))
            .cloned()
            .collect();
        for d in docs {
            pool.extend(
                chunks
                    .entry(d.to_string())
                    .or_insert_with(|| chunks_of(d))
                    .iter()
                    .cloned(),
            );
        }
        for (i, f) in facts.iter().enumerate().filter(|(_, f)| !f.stated) {
            let mut tries: Vec<Try> = candidates(&f.fact, &pool, &cited)
                .into_iter()
                .map(|c| (c.clone(), None))
                .collect();
            tries.extend(
                candidates(&f.fact, &others, &cited)
                    .into_iter()
                    .filter_map(|c| {
                        let i: usize = c.id.parse().ok()?;
                        Some((c.clone(), checkers.shown.get(i).cloned()))
                    }),
            );
            if !tries.is_empty() {
                jobs.push((*n, i, f.fact.clone(), claim.text.clone(), tries));
            }
        }
    }
    // Each call's place is taken by the next as soon as it answers (S242); put back in order after, so a
    // span keeps the number it would have had.
    let mut found: Vec<(usize, usize, Elsewhere)> = futures_util::stream::iter(jobs)
        .map(|(n, i, fact, told, tries)| async move {
            // A passage that states it ends the search; one that says otherwise is kept, and so
            // is why a check could not be made, should none state it (S444).
            let mut denies = None;
            let mut unchecked = None;
            for (c, as_shown) in tries {
                let words = c.text.split_whitespace().collect::<Vec<_>>().join(" ");
                // Another document's passage counts only where it states the fact (S483): whether
                // it says otherwise is not asked.
                let otherwise = match as_shown {
                    Some(_) => Otherwise::NotWanted,
                    None => Otherwise::Wanted,
                };
                let check = Box::pin(checkers.check_fact(
                    &fact,
                    &told,
                    &format!("[found] {words}"),
                    otherwise,
                ))
                .await;
                if as_shown.is_some() {
                    if check.as_ref().is_ok_and(|c| c.stated) {
                        return (n, i, Elsewhere::States(c, as_shown));
                    }
                    continue;
                }
                match check {
                    Ok(check) if check.stated => return (n, i, Elsewhere::States(c, None)),
                    Ok(check) if check.checked && check.why.contains(SAY_OTHERWISE) => {
                        denies.get_or_insert(c);
                    }
                    // Not sure of a passage found is no finding (S451): the fact stays as it was.
                    Ok(check) if check.unsure => {}
                    Ok(check) if !check.checked => {
                        unchecked.get_or_insert(check.why);
                    }
                    Ok(_) => {}
                    Err(why) => {
                        unchecked.get_or_insert(why);
                    }
                }
            }
            let found = match (denies, unchecked) {
                (Some(c), _) => Elsewhere::Denies(c),
                // Cut short by a Stop or the run's ceiling, the search found nothing: what the
                // claim's own passages were ruled to say stands.
                (None, Some(_)) if checkers.ended().is_some() => Elsewhere::Nothing,
                (None, Some(why)) => Elsewhere::Unchecked(why),
                (None, None) => Elsewhere::Nothing,
            };
            (n, i, found)
        })
        .buffer_unordered(checkers.at_once())
        .collect()
        .await;
    found.sort_by_key(|(n, i, _)| (*n, *i));
    let failing_before: std::collections::BTreeSet<usize> = checked
        .iter()
        .filter(|(_, fs)| fs.iter().any(|f| !f.stated))
        .map(|(n, _)| *n)
        .collect();
    // A span keeps one number across the answer; a new one takes the next.
    let mut numbers: BTreeMap<(String, usize, usize), usize> = claims
        .iter()
        .flat_map(|c| c.citations.iter())
        .map(|c| ((c.doc_id.clone(), c.start, c.end), c.number))
        .collect();
    let mut next = numbers.values().max().copied().unwrap_or(0) + 1;
    let mut given_shown: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    for (n, i, found) in found {
        let fact = checked.get_mut(&n).and_then(|fs| fs.get_mut(i));
        let (c, as_shown) = match (found, fact) {
            (Elsewhere::States(c, as_shown), Some(f)) => {
                f.stated = true;
                f.checked = true;
                f.unsure = false;
                f.why = match as_shown {
                    Some(_) => "stated by another passage the run read",
                    None => "stated by a passage the check found",
                }
                .into();
                (c, as_shown)
            }
            // Marked as its sources saying otherwise, and the passage cited beside the claim: only
            // a fact its own passages were ruled not to state, and never weaker than their own
            // ruling that they say otherwise. A fact not sure or not checked stays as it was.
            (Elsewhere::Denies(c), Some(f)) if f.checked && !f.stated => {
                if !f.why.contains(SAY_OTHERWISE) {
                    f.why = FOUND_SAYS_OTHERWISE.into();
                }
                f.unsure = false;
                (c, None)
            }
            // Whether another passage states it is not known: not checked, never not stated.
            (Elsewhere::Unchecked(why), Some(f)) => {
                f.checked = false;
                f.unsure = false;
                f.why = format!(
                    "the passages it cites do not state it, and the check of others in its documents could not be made ({})",
                    why.trim_end_matches('.')
                );
                continue;
            }
            _ => continue,
        };
        let key = (c.doc_id.clone(), c.start, c.end);
        let claim = &mut claims[n];
        if claim
            .citations
            .iter()
            .any(|x| (x.doc_id.as_str(), x.start, x.end) == (key.0.as_str(), key.1, key.2))
        {
            continue;
        }
        let number = *numbers.entry(key).or_insert_with(|| {
            next += 1;
            next - 1
        });
        let words = c.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(p) = passages.get_mut(&n) {
            p.push_str(&format!("\n[{number}] {words}"));
        }
        // A passage the run was shown is cited as it was shown, by its own handle (S483).
        if let Some(shown) = as_shown {
            given_shown.insert(n);
            claim
                .citations
                .push(crate::work::Citation { number, ..shown });
            continue;
        }
        let document = claim
            .citations
            .iter()
            .find(|x| x.doc_id == c.doc_id)
            .map(|x| x.document.clone())
            .unwrap_or_default();
        claim.citations.push(crate::work::Citation {
            number,
            handle: FOUND_BY_CHECK.to_string(),
            doc_id: c.doc_id.clone(),
            document,
            start: c.start,
            end: c.end,
            snippet: c.text.clone(),
            place: None,
        });
    }
    let now_stated: Vec<usize> = failing_before
        .iter()
        .copied()
        .filter(|n| checked.get(n).is_some_and(|fs| fs.iter().all(|f| f.stated)))
        .collect();
    let shown = now_stated
        .iter()
        .filter(|n| given_shown.contains(n))
        .count();
    (now_stated.len(), shown)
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
/// (S038). Never fails the answer: a check that cannot run says why in the report. Gives the places the
/// withdrawn claims had among the answer's claims, in order, so a copy kept of them can follow (S318).
pub(crate) async fn check_answer(
    report: &mut AnswerReport,
    checkers: Option<Checkers<'_>>,
    text_of: &dyn Fn(&str) -> Option<Vec<char>>,
    chunks_of: &dyn Fn(&str) -> Vec<cc_ingest::Chunk>,
) -> Result<Vec<usize>> {
    let mut out = SupportReport {
        claims: report.claims.len(),
        ..SupportReport::default()
    };
    let Some(checkers) = checkers else {
        out.note = Some("Not checked fact by fact: there is no model for the checker role.".into());
        report.support = Some(out);
        return Ok(Vec::new());
    };
    out.quick = checkers.quick;
    // What an earlier check left open is checked again here (S456).
    for c in &mut report.claims {
        c.open = None;
    }
    if report.claims.is_empty() {
        report.support = Some(out);
        return Ok(Vec::new());
    }
    let mut passages = claim_passages(&report.claims, text_of);
    let all: Vec<(usize, String)> = report
        .claims
        .iter()
        .enumerate()
        .map(|(i, c)| (i, c.text.clone()))
        .collect();
    // An answer code took from the map is checked as it was written, each claim one fact (S441).
    let as_written = report.caveats.iter().any(|c| c == cc_core::FROM_THE_MAP);
    let mut first = match checkers.check(&all, &passages, as_written).await {
        Ok(f) => f,
        Err(why) => {
            // Ended before a fact was checked (S443): said as it is, and no failure. No claim was
            // cleared, so each is open, as a claim a check left part way is: never taken as checked.
            let ended = checkers.ended();
            out.note = Some(match &ended {
                Some(ended) => format!("Not checked fact by fact: {ended}."),
                None => format!("Not checked fact by fact: the check failed ({why})."),
            });
            let open = match &ended {
                Some(ended) => format!("Not checked against its sources: {ended}."),
                None => format!("Not checked against its sources: the check failed ({why})."),
            };
            for c in report.claims.iter_mut().filter(|c| c.support.is_none()) {
                c.open = Some(open.clone());
                out.unchecked += 1;
            }
            report.support = Some(out);
            return Ok(Vec::new());
        }
    };
    out.facts = first.values().map(Vec::len).sum();
    // A fact the claim's own passages do not state may be stated elsewhere in a document it cites: that
    // passage is cited before anything is corrected (ADR 0076).
    (out.recited, out.recited_shown) = recite(
        &checkers,
        &mut report.claims,
        &mut first,
        &mut passages,
        chunks_of,
    )
    .await;
    let failing: Vec<(usize, String, Vec<FactCheck>)> = first
        .iter()
        .filter(|(_, fs)| fs.iter().any(|f| f.checked && !f.stated))
        .map(|(n, fs)| (*n, report.claims[*n].text.clone(), fs.clone()))
        .collect();
    let sent_back: Vec<usize> = failing.iter().map(|(n, _, _)| *n).collect();
    let mut still: BTreeMap<usize, Vec<FactCheck>> = BTreeMap::new();
    let mut withdrawn: Vec<usize> = Vec::new();
    // Claims not stated are kept, marked, where those that stand still answer the question: no
    // other call rewrites them (S442).
    let corrected = if failing.is_empty() {
        false
    } else {
        let standing: Vec<&str> = first
            .iter()
            .filter(|(_, fs)| !fs.is_empty() && fs.iter().all(|f| f.checked && f.stated))
            .map(|(n, _)| report.claims[*n].text.as_str())
            .collect();
        match checkers.unsupported(&standing).await {
            Unsupported::Kept => {
                for (n, _, facts) in &failing {
                    still.insert(*n, facts.clone());
                }
                false
            }
            Unsupported::Corrected(why) => {
                out.corrected_because = why;
                true
            }
        }
    };
    if corrected {
        match checkers.repair(&failing, &passages).await {
            Ok((fixed, not_all)) => {
                out.note = not_all;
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
                // Nothing rewritten, nothing to check again: no call is made for an empty list.
                let checked_again = if again.is_empty() {
                    Ok(BTreeMap::new())
                } else {
                    // What the answering model has now written is its own.
                    checkers.check(&again, &passages, false).await
                };
                match checked_again {
                    Ok(checked) => {
                        for (n, fs) in checked {
                            if fs.iter().any(|f| f.checked && !f.stated) {
                                still.insert(n, fs);
                            } else {
                                out.repaired += 1;
                            }
                        }
                    }
                    Err(why) => {
                        let said = format!("The corrected claims were not checked again ({why}).");
                        out.note = Some(match out.note.take() {
                            Some(first) => format!("{first} {said}"),
                            None => said,
                        });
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
    // A claim with a fact whose check could not be made, and none found not stated, is open (S242,
    // S456): said as not checked, never shown as stated and never as a failed check.
    let ended = checkers.ended();
    let mut unchecked = 0;
    let mut unconfirmed = 0;
    for (n, facts) in &first {
        if still.contains_key(n) || withdrawn.contains(n) || sent_back.contains(n) {
            continue;
        }
        let not: Vec<String> = facts
            .iter()
            .filter(|f| !f.checked)
            .map(|f| format!("\"{}\"", f.fact))
            .collect();
        if !not.is_empty() && report.claims[*n].support.is_none() {
            // Every fact System One was not sure of, with nobody to judge it: not confirmed (S451).
            let open = ended.is_none() && facts.iter().all(|f| f.checked || f.unsure);
            report.claims[*n].open = Some(match (&ended, open) {
                (Some(why), _) => format!("Not checked against its sources: {why}."),
                (None, true) => format!(
                    "Not confirmed: System One was not sure its sources state {}, and there is no chat model to judge it.",
                    not.join(", ")
                ),
                (None, false) => format!(
                    "Not checked against its sources: the check of {} could not be made.",
                    not.join(", ")
                ),
            });
            match open {
                true => unconfirmed += 1,
                false => unchecked += 1,
            }
        }
    }
    out.unchecked = unchecked;
    out.unconfirmed = unconfirmed;
    // Ended early, the check says how far it came (S443).
    if let Some(why) = &ended {
        let checked = first
            .values()
            .filter(|fs| !fs.is_empty() && fs.iter().all(|f| f.checked))
            .count();
        let mut said = why.clone();
        if let Some(c) = said.get_mut(0..1) {
            c.make_ascii_uppercase();
        }
        let said = format!("{said}: {checked} of {} claims checked.", first.len());
        out.note = Some(match out.note.take() {
            Some(first) => format!("{said} {first}"),
            None => said,
        });
    }
    // Questions System One left unanswered are said, with what was done in its place (S445).
    if let Some(silence) = checkers.silence() {
        out.note = Some(match out.note.take() {
            Some(first) => format!("{first} {silence}"),
            None => silence,
        });
    }
    for (n, facts) in &still {
        let not: Vec<String> = facts
            .iter()
            .filter(|f| f.checked && !f.stated)
            // A chat model's reason ends in its own full stop.
            .map(|f| format!("\"{}\": {}", f.fact, f.why.trim_end_matches('.')))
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
    for n in withdrawn.iter().rev() {
        let c = report.claims.remove(*n);
        report.caveats.push(format!(
            "Withdrawn when checked against its sources, which did not state it: {}",
            c.text
        ));
    }
    out.stated = report.claims.len() - out.marked - out.unchecked - out.unconfirmed;
    report.support = Some(out);
    Ok(withdrawn)
}
