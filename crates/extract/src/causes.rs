//! Causes found by System One (S426, the inversion): what led to what, as a document states it, with
//! no chat model asked anything.
//!
//! The decision model cannot list a page's causes, and asked of two names whether one caused the
//! other it must be handed the right two first. So the question is turned round: code cuts the text
//! into statements ([`crate::statements`]), and of each statement System One is asked one choice,
//! over all the others: *which of these happened because of that?*
//!
//! - **A stretch of a document is read at once** ([`stretches`]), not a passage: minutes give a
//!   decision in one paragraph and its reasons in the next.
//! - **The page is sent once, as a numbered list, and every question is a few words about a number**
//!   ("What is statement \[12\]?"): what a decision costs is the text it reads, and a host that reads
//!   a request's state once for all its questions then reads a page once, not a hundred times. What
//!   the answers mean stands beside the list, not in each question.
//! - **Each statement is typed**: what names, points or only greets is left out, and so is a rule,
//!   which says what is to be done and reports nothing that has happened.
//! - **What came of each; then, of each thing nothing led to, its reason**; and, inside a statement
//!   that says both, which of its phrases is the cause and which its result.
//! - **Each candidate is checked**, one choice that also says how the text puts it: as a fact, as
//!   someone's claim, as a risk, as wrong, or only as before or after. An unsure one is asked again
//!   with the answers spelt out, and the mean stands.
//! - **Code decides what becomes a link**, by the one policy ([`cc_graph::policy`]) every link goes
//!   through. A claim, a risk and a cause said to be wrong stay proposals.
//! - **Only what a cause joins is written**: a statement no cause was found for is no thing of the
//!   map, so the map is not filled with things that stand alone.
//!
//! The numbers here were set on invented documents and proven on others whose answers were written
//! by readers told nothing of the method. The crate asks through closures and holds no model's name.

use crate::focus::{FocusAnswer, FocusAsk, FocusKind, FocusSaid, TRIES_MOST};
use crate::found::{
    FOUND_MIGRATIONS, SIDE_BY_SIDE, found_version_of, give_back_a_try, looked_at, part_of,
    record_stretch, sentences,
};
use crate::gate::passage_item;
use crate::reader::cards;
use crate::statements::{Statement, phrases, statements};
use crate::step::ExtractError;
use cc_catalogue::Entry;
use cc_graph::{
    Brings, CAUSE_AT, Categories, Claim, ClaimBy, DENIAL_AT, Decided, Frozen, GraphError, Kept,
    NewEvidence, NewNode, NodeId, Ontology, Proposals, Speaker, Stance, Way,
};
use cc_ingest::Chunk;
use cc_store::ProjectStore;
use futures_util::StreamExt;
use std::collections::{BTreeMap, BTreeSet};

/// The most characters of a document read at once, and how many the next stretch reads again, so
/// that a cause across the cut is not lost: a choice holds 255 options, a statement each.
pub const STRETCH_CHARS: usize = 4_000;
pub const OVERLAP_CHARS: usize = 800;
/// How many characters of text one map reads for causes (`assumption`: about half an hour on the
/// service this was measured on); the rest wait for the next map, and the map says so.
pub const CHARS_A_MAP_MOST: usize = 200_000;
/// How an item of this step begins: the same tables keep a passage's links and a stretch's causes.
pub const CAUSE_ITEMS: &str = "cause:";
/// The questions as worded and the rules that cut the text: a change to either asks again.
const WORDING: &str = "causes-3";

/// How many questions go in one request, the most the app asks at once, and how much they say between
/// them beside the state (`assumption`: about 20 seconds on the service this was measured on): a
/// request is given up after a minute, and a Stop is soon heeded.
const ASKS_A_REQUEST: usize = 64;
const SAID_A_REQUEST: usize = 40_000;
/// A failed request of more questions than this is asked once more, in halves: a host that reads the
/// state again for each question may not have answered them all in time.
const HALVED_FROM: usize = 8;
/// The most statements of a stretch put as options; with "none" they fit one choice.
pub(crate) const OPTIONS_MOST: usize = 250;
/// From here on a statement is taken to be of the kinds left out.
pub(crate) const LEFT_OUT_AT: f64 = 0.5;
/// Where the passage may hold an effect of a statement, or a reason for it, from here on, which one it
/// is is asked: a short question spares most of the long ones.
const ANY_AT: f64 = 0.1;
/// The same for the reasons of those nothing is said to have led to, asked second: less sure than
/// this, the long question that follows found no cause a reader did.
const WHY_AT: f64 = 0.5;
/// What came of a statement is a candidate from here on (low: each is checked on its own,
/// and a check costs little); its reason from [`REASON_AT`] on.
const EFFECT_AT: f64 = 0.04;
const REASON_AT: f64 = 0.2;
/// An effect named this surely is not asked its reason again.
const LED_TO_AT: f64 = 0.3;
/// Where the check says a cause or a reason from here on, the policy is asked.
const CHECKED_AT: f64 = 0.5;
/// Between these the check is unsure, and is asked again with its answers spelt out.
const UNSURE_FROM: f64 = 0.3;
const SURE_FROM: f64 = 0.8;
/// How much a claim, a risk or a mistake must be the check's answer to be kept as a proposal.
const PUT_AT: f64 = 0.5;
/// The fewest words of a statement that may hold a cause and its result.
const INSIDE_WORDS_LEAST: usize = 8;
const INSIDE_AT: f64 = 0.5;
/// The most phrases of a statement put as options, the shortest first.
const PHRASES_MOST: usize = 60;
const CAUSE_PHRASE_AT: f64 = 0.25;
const RESULT_PHRASE_AT: f64 = 0.15;
const CAUSES_INSIDE_MOST: usize = 2;
const RESULTS_INSIDE_MOST: usize = 3;
/// A link is moved from a statement to a phrase of it only where the check is about as sure of the
/// phrase, and the phrase has words enough to say what is meant.
const AS_SURE_WITHIN: f64 = 0.02;
const PHRASE_WORDS_LEAST: usize = 3;
/// A statement and its cause are quoted as one span up to this length, as two beyond it.
const ONE_QUOTE_CHARS: usize = 600;
/// The longest name of a thing: past it, its words are cut and the quote holds the whole.
const NAME_CHARS_MOST: usize = 200;

/// A stretch of a document read at once: its text, and where it lies in the document, in characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stretch {
    pub doc_id: String,
    pub start: usize,
    pub end: usize,
    pub text: String,
}

impl Stretch {
    /// What this step's records of the stretch are kept under: its text, so an edit asks again.
    pub fn item(&self) -> String {
        format!("{CAUSE_ITEMS}{}", passage_item(&self.text))
    }

    /// What the step that says who, when and where keeps of it (S427), under its text as well.
    pub(crate) fn who_item(&self) -> String {
        format!("{}{}", crate::who::WHO_ITEMS, passage_item(&self.text))
    }
}

/// A document's text in stretches, each cut at a line's or a sentence's end where one is near.
pub fn stretches(doc_id: &str, text: &str) -> Vec<Stretch> {
    let chars: Vec<char> = text.chars().collect();
    let cut = |a: usize, b: usize| Stretch {
        doc_id: doc_id.to_string(),
        start: a,
        end: b,
        text: chars[a..b].iter().collect(),
    };
    if chars.iter().all(|c| c.is_whitespace()) {
        return Vec::new();
    }
    if chars.len() <= STRETCH_CHARS + OVERLAP_CHARS {
        return vec![cut(0, chars.len())];
    }
    let stop = |i: &usize| chars[*i] == '.' && chars.get(i + 1) == Some(&' ');
    let mut out = Vec::new();
    let mut a = 0;
    loop {
        let mut b = chars.len().min(a + STRETCH_CHARS);
        if b < chars.len() {
            let half = a + STRETCH_CHARS / 2;
            let line = (half..b).rev().find(|i| chars[*i] == '\n');
            let full = (half..b - 1).rev().find(stop).map(|i| i + 1);
            b = line.max(full).unwrap_or(half);
        }
        out.push(cut(a, b));
        if b >= chars.len() {
            return out;
        }
        let again = b - OVERLAP_CHARS;
        a = (again..b - 1).find(stop).map_or(again, |i| i + 2);
    }
}

/// The items of the stretches of a document as it now is, this step's and the next's: what either keeps
/// of any other goes.
pub fn items_of(store: &ProjectStore, doc_id: &str) -> Result<BTreeSet<String>, ExtractError> {
    Ok(of_document(store, doc_id)?
        .iter()
        .flat_map(|s| [s.item(), s.who_item()])
        .collect())
}

pub(crate) fn of_document(
    store: &ProjectStore,
    doc_id: &str,
) -> Result<Vec<Stretch>, ExtractError> {
    Ok(cc_ingest::parsed(store, doc_id)?
        .map(|p| stretches(doc_id, &p.text))
        .unwrap_or_default())
}

/// The version a stretch's causes are kept under.
pub fn causes_version(under: &str, model: &str) -> String {
    found_version_of(WORDING, under, model)
}

/// Who answers, for what the causes are kept under.
#[derive(Debug, Clone, Copy)]
pub struct CausesBy<'a> {
    pub model: &'a str,
    /// The ontology's version, as the map names it.
    pub under: &'a str,
}

/// What the step did, for the map's report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CausesReport {
    /// Stretches read, and the statements in them that report something.
    pub stretches: usize,
    pub statements: usize,
    /// The things written: each is an end of a cause, written or held.
    pub things: usize,
    /// Causal links written, and those kept as proposals for the person.
    pub written: usize,
    pub held: usize,
    /// Why proposals were held, most frequent first.
    pub held_why: Vec<(String, usize)>,
    /// Stretches whose requests failed; they are tried again at the next map.
    pub failed: usize,
    /// Stretches that wait for the next map.
    pub left: usize,
    /// Why the pass ended early, in the person's words.
    pub ended: Option<String>,
}

impl CausesReport {
    /// The report in the person's words; none when the step had nothing to look at.
    pub fn words(&self) -> Option<String> {
        if self.stretches == 0 && self.failed == 0 && self.left == 0 && self.ended.is_none() {
            return None;
        }
        let many =
            |n: usize, one: &str, more: &str| format!("{n} {}", if n == 1 { one } else { more });
        let mut w = format!(
            "Causes found by the decision model: {} read; {} written, {} kept as {}, not established.",
            many(self.statements, "statement", "statements"),
            many(self.written, "causal link", "causal links"),
            self.held,
            if self.held == 1 {
                "a proposal"
            } else {
                "proposals"
            },
        );
        if let Some((why, n)) = self.held_why.first() {
            w.push_str(&format!(" Most often ({n}): {why}."));
        }
        if self.failed > 0 {
            w.push_str(&format!(
                " {} could not be asked about and will be tried at the next map.",
                many(self.failed, "stretch of text", "stretches of text")
            ));
        }
        if let Some(why) = &self.ended {
            w.push_str(&format!(" The step ended early: {why}."));
        }
        if self.left > 0 {
            w.push_str(&format!(
                " {} for the next map.",
                if self.left == 1 {
                    "1 stretch of text waits".to_string()
                } else {
                    format!("{} stretches of text wait", self.left)
                }
            ));
        }
        Some(w)
    }
}

/// What a statement is, as the first question's options: each option's key and what it means. The
/// last four say nothing that happened.
pub(crate) const KINDS: &[(&str, &str)] = &[
    ("event", "Something that happened or was done."),
    (
        "decision",
        "A decision, an approval or a ruling that someone made.",
    ),
    (
        "plan",
        "Something planned, expected, promised, required or still to be done.",
    ),
    (
        "state",
        "A condition, a problem, a figure or a fact that holds: how something is, or that it is missing or cannot be done.",
    ),
    (
        "pointer",
        "It only points to other statements or introduces them, such as \"there were two reasons\" or \"here is why\", and says nothing itself.",
    ),
    (
        "feeling",
        "A greeting, thanks, an apology, a feeling or an opinion, and no more than that.",
    ),
    (
        "label",
        "Not a statement: a name, a job, a title, a heading, a date or an address.",
    ),
    (
        "rule",
        "A rule, an instruction or a procedure: what is to be done, or what applies, whenever something is the case. It reports nothing that has happened.",
    ),
];
pub(crate) const SAYS_NOTHING: [&str; 4] = ["pointer", "feeling", "label", "rule"];

/// How the text puts two statements, A and B: the check's options, as explained beside the page.
const PUTS: &[(&str, &str)] = &[
    ("cause", "A caused B, or brought it about, as a fact."),
    (
        "reason",
        "A was a reason for B, or one of several things that led to it, as a fact.",
    ),
    ("reverse", "B caused A, or was a reason for it."),
    (
        "evidence",
        "A is a sign or a proof from which B is known, not what made B happen.",
    ),
    (
        "same",
        "A and B say the same thing, or one is part or a detail of the other.",
    ),
    (
        "time",
        "One came before or after the other, or they are only told together.",
    ),
    (
        "claimed",
        "Someone says that A caused B, and the passage does not say whether that is right.",
    ),
    (
        "wrong",
        "The passage says that A did not cause B, or that this is a mistake.",
    ),
    (
        "possible",
        "A may lead to B, as a risk or a worry, and it has not happened.",
    ),
    ("none", "The passage does not connect A and B."),
];

/// The same, in the words of the second look.
const PUTS_SPELT_OUT: &[(&str, &str)] = &[
    ("cause", "A caused B"),
    (
        "reason",
        "A was a reason for B, or one of several things that led to it",
    ),
    ("reverse", "B caused A, or was a reason for it"),
    ("evidence", "A is only a sign from which B is known"),
    (
        "same",
        "A and B say the same thing, or one is a part of the other",
    ),
    (
        "time",
        "one came before the other, or they are only told together",
    ),
    (
        "claimed",
        "someone says A caused B, and the passage does not say if that is right",
    ),
    ("wrong", "the passage says A did not cause B"),
    ("possible", "A may lead to B, and it has not happened"),
    ("none", "the passage does not connect them"),
];

pub(crate) fn pick(
    name: String,
    instructions: String,
    options: BTreeMap<String, String>,
) -> FocusAsk {
    FocusAsk {
        name,
        instructions,
        kind: FocusKind::Pick(options),
    }
}

fn yes_or_no(name: String, instructions: String) -> FocusAsk {
    FocusAsk {
        name,
        instructions,
        kind: FocusKind::YesNo,
    }
}

fn options(of: &[(&str, &str)]) -> BTreeMap<String, String> {
    of.iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

/// Options by their keys alone: what they mean stands beside the page, or is the key itself.
pub(crate) fn bare<'a>(keys: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, String> {
    keys.into_iter()
        .map(|k| (k.to_string(), String::new()))
        .collect()
}

/// What the keys of a question's options mean, as it stands beside the page.
pub(crate) fn meanings(head: &str, of: &[(&str, &str)]) -> String {
    let lines: Vec<String> = of.iter().map(|(k, v)| format!("- {k}: {v}")).collect();
    format!("\n\n{head}\n{}", lines.join("\n"))
}

/// The statements of a stretch by their numbers: every number as wide as the last, so that they keep
/// their order wherever keys are sorted.
pub(crate) struct Page<'a> {
    all: &'a [Statement],
    wide: usize,
}

impl<'a> Page<'a> {
    pub(crate) fn new(all: &'a [Statement]) -> Self {
        Self {
            all,
            wide: all.len().to_string().len(),
        }
    }

    pub(crate) fn number(&self, i: usize) -> String {
        format!("{:0wide$}", i + 1, wide = self.wide)
    }

    fn words(&self, i: usize) -> &'a str {
        &self.all[i].words
    }

    /// The page as the state of a request: the statements `of` it, each with its number.
    pub(crate) fn text(&self, of: &[usize]) -> String {
        let lines: Vec<String> = of
            .iter()
            .map(|i| format!("[{}] {}", self.number(*i), self.words(*i)))
            .collect();
        format!(
            "The passage, as numbered statements in order:\n{}",
            lines.join("\n")
        )
    }

    /// The index a number stands for.
    fn index(&self, number: &str) -> Option<usize> {
        number.parse::<usize>().ok()?.checked_sub(1)
    }

    /// A statement as a check names it.
    fn named(&self, i: usize) -> String {
        format!("[{}]: \"{}\"", self.number(i), self.words(i))
    }
}

/// The index a question's name ends in, or begins with after its first word.
fn asked_of(name: &str) -> Option<usize> {
    name.split('_').nth(1)?.parse().ok()
}

/// The key a yes or no's answer is kept under.
const YES: &str = "yes";

/// Every option's probability, by its key.
pub(crate) type Odds = BTreeMap<String, f64>;

fn odds(a: &FocusAnswer) -> Odds {
    match a {
        FocusAnswer::Yes(p) => Odds::from([(YES.to_string(), *p)]),
        FocusAnswer::Picked { key, p, all } if all.is_empty() => Odds::from([(key.clone(), *p)]),
        FocusAnswer::Picked { all, .. } => all.clone(),
    }
}

pub(crate) fn of(p: &Odds, key: &str) -> f64 {
    p.get(key).copied().unwrap_or(0.0)
}

pub(crate) fn sum(p: &Odds, keys: &[&str]) -> f64 {
    keys.iter().map(|k| of(p, k)).sum()
}

/// Why a stretch's questions stopped.
pub(crate) enum Halt {
    /// A request failed: the stretch is tried again.
    Failed(String),
    /// The decision model is away: the pass ends.
    End(String),
}

/// `asks` in as many requests as they need, the first last.
fn requests(asks: &[FocusAsk]) -> Vec<&[FocusAsk]> {
    let says = |a: &FocusAsk| {
        let options = match &a.kind {
            FocusKind::YesNo => 0,
            FocusKind::Pick(o) => o
                .iter()
                .map(|(k, v)| k.chars().count() + v.chars().count())
                .sum(),
        };
        a.instructions.chars().count() + options
    };
    let mut out = Vec::new();
    let (mut from, mut so_far) = (0, 0);
    for (i, a) in asks.iter().enumerate() {
        let n = says(a);
        if i > from && (so_far + n > SAID_A_REQUEST || i - from == ASKS_A_REQUEST) {
            out.push(&asks[from..i]);
            (from, so_far) = (i, 0);
        }
        so_far += n;
    }
    if from < asks.len() {
        out.push(&asks[from..]);
    }
    out.reverse();
    out
}

/// Puts `asks` about one `state`, many to a request, and gives each one's odds. One too long for
/// the model is asked in smaller requests, and left out where it is too long alone; a large one that
/// fails is asked once more, in halves.
pub(crate) async fn put(
    decide: &impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
    state: &str,
    asks: &[FocusAsk],
) -> Result<BTreeMap<String, Odds>, Halt> {
    let mut out = BTreeMap::new();
    let mut waiting: Vec<(&[FocusAsk], bool)> =
        requests(asks).into_iter().map(|r| (r, false)).collect();
    while let Some((some, halved)) = waiting.pop() {
        let mut halves = |halved: bool| {
            let (first, rest) = some.split_at(some.len() / 2);
            waiting.push((rest, halved));
            waiting.push((first, halved));
        };
        // On the heap: a request's future held by each of a stretch's questions would fill the stack.
        match Box::pin(decide(state, some)).await {
            Ok(FocusSaid::Answers(a)) => {
                for ask in some {
                    if let Some(x) = a.get(&ask.name) {
                        out.insert(ask.name.clone(), odds(x));
                    }
                }
            }
            Ok(FocusSaid::TooLong) if some.len() > 1 => halves(halved),
            Ok(FocusSaid::TooLong) => {}
            Err(e) if e.problem == cc_catalogue::DECISION_AWAY => {
                return Err(Halt::End(
                    "the decision model stopped answering, and nothing is handed to the chat model in its place"
                        .into(),
                ));
            }
            Err(_) if !halved && some.len() > HALVED_FROM => halves(true),
            Err(e) => return Err(Halt::Failed(e.message)),
        }
    }
    Ok(out)
}

/// The check of each of `pairs`, A and B as they are named: one choice each, from its name. One whose
/// answer is unsure is asked again with the answers spelt out, and the mean of the two stands.
async fn check(
    decide: &impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
    page: &str,
    pairs: &BTreeMap<String, (String, String)>,
) -> Result<BTreeMap<String, Odds>, Halt> {
    let ask = |name: &String, options: BTreeMap<String, String>| {
        let (a, b) = &pairs[name];
        pick(
            name.clone(),
            format!("A is {a}. B is {b}. What does the passage say of A and B?"),
            options,
        )
    };
    let first: Vec<FocusAsk> = pairs
        .keys()
        .map(|n| ask(n, bare(PUTS.iter().map(|(k, _)| *k))))
        .collect();
    let beside = format!(
        "{page}{}",
        meanings("What the passage can say of A and B:", PUTS)
    );
    let mut said = put(decide, &beside, &first).await?;
    let unsure: Vec<FocusAsk> = said
        .iter()
        .filter(|(_, p)| (UNSURE_FROM..SURE_FROM).contains(&sum(p, &["cause", "reason"])))
        .map(|(n, _)| ask(n, options(PUTS_SPELT_OUT)))
        .collect();
    for (name, again) in put(decide, page, &unsure).await? {
        if let Some(p) = said.get_mut(&name) {
            *p = PUTS
                .iter()
                .map(|(k, _)| ((*k).to_string(), f64::midpoint(of(p, k), of(&again, k))))
                .collect();
        }
    }
    Ok(said)
}

/// One end of a claim: what it is called, its kind, and where its words lie in the stretch.
#[derive(Debug, Clone, PartialEq)]
struct End {
    words: String,
    kind: &'static str,
    at: (usize, usize),
}

/// A cause the stretch gives, as the decision model put it.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    cause: End,
    effect: End,
    /// How surely the one was chosen as the cause of the other, before the check.
    chosen: f64,
    /// The check's answer.
    said: Odds,
}

/// What the policy is told of a cause: how surely it was found, which way it runs, how the text puts
/// it and who says it, each from the check's own answer. `None` where the text gives no cause.
fn decided(chosen: f64, said: &Odds) -> Option<Decided> {
    let fact = sum(said, &["cause", "reason"]);
    let against = |keys: &[&str]| fact / (fact + sum(said, keys)).max(f64::MIN_POSITIVE);
    if fact >= CHECKED_AT {
        return Some(Decided {
            fits: 1.0 - (1.0 - chosen) * (1.0 - fact),
            direction: (Way::Forward, against(&["reverse"])),
            stance: (Stance::Asserted, against(&["wrong", "possible"])),
            speaker: (Speaker::Source, against(&["claimed"])),
        });
    }
    let put = |stance, speaker, p| Decided {
        fits: p,
        direction: (Way::Forward, p),
        stance,
        speaker,
    };
    let (claimed, wrong, possible) = (of(said, "claimed"), of(said, "wrong"), of(said, "possible"));
    if wrong >= PUT_AT {
        // A denial takes the same cause back wherever it is written, so it must be sure; short of
        // that the text is only not sure enough to write it.
        return Some(put(
            match wrong >= DENIAL_AT {
                true => (Stance::Denied, wrong),
                false => (Stance::Asserted, 1.0 - wrong),
            },
            (Speaker::Source, wrong),
            wrong,
        ));
    }
    if possible >= PUT_AT {
        return Some(put(
            (Stance::Supposed, possible),
            (Speaker::Source, possible),
            possible,
        ));
    }
    (claimed >= PUT_AT).then(|| put((Stance::Asserted, 1.0), (Speaker::Named, claimed), claimed))
}

/// Whether the policy would write it, so far as the decision model's answers go.
fn stands(d: &Decided) -> bool {
    d.stance.0 == Stance::Asserted
        && d.speaker.0 == Speaker::Source
        && [d.fits, d.direction.1, d.stance.1, d.speaker.1]
            .iter()
            .all(|p| *p >= CAUSE_AT)
}

/// The links a cause is offered as. A cause said to be wrong is denied whichever way it was told.
fn links(d: &Decided, said: &Odds) -> &'static [&'static str] {
    match d.stance.0 {
        Stance::Denied => &["CAUSED", "CONTRIBUTED_TO"],
        _ if stands(d) && of(said, "cause") < CAUSE_AT => &["CONTRIBUTED_TO"],
        _ => &["CAUSED"],
    }
}

/// The kind a statement is written as: what happened or was decided is an event, what is still to be
/// done a task, and how something is a claim (`assumption`). A phrase has its statement's kind.
pub(crate) fn kind_of(p: &Odds) -> &'static str {
    let happened = sum(p, &["event", "decision"]);
    let (plan, state) = (of(p, "plan"), of(p, "state"));
    if happened >= plan && happened >= state {
        "EVENT"
    } else if plan >= state {
        "TASK"
    } else {
        "CLAIM"
    }
}

/// Reads one stretch: its causes as the decision model gives them, and how many of its statements
/// report anything.
async fn read(
    text: &str,
    decide: &impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
) -> Result<(Vec<Found>, usize), Halt> {
    let chars: Vec<char> = text.chars().collect();
    let mut all = statements(text);
    all.truncate(OPTIONS_MOST);
    let page = Page::new(&all);
    let words = |i: usize| page.words(i);
    let every: Vec<usize> = (0..all.len()).collect();

    // What each statement is, and whether it holds a cause and its result of its own.
    let mut asks: Vec<FocusAsk> = every
        .iter()
        .map(|i| {
            pick(
                format!("states_{i:03}"),
                format!("What is statement [{}]?", page.number(*i)),
                bare(KINDS.iter().map(|(k, _)| *k)),
            )
        })
        .collect();
    asks.extend(
        every
            .iter()
            .filter(|i| words(**i).split_whitespace().count() >= INSIDE_WORDS_LEAST)
            .map(|i| {
                yes_or_no(
                    format!("holds_{i:03}"),
                    format!(
                        "Does statement [{}], on its own, name both a cause and what came of it?",
                        page.number(*i)
                    ),
                )
            }),
    );
    asks.sort_by(|a, b| a.name.cmp(&b.name));
    let beside = page.text(&every) + &meanings("What a statement can be:", KINDS);
    let said = put(decide, &beside, &asks).await?;
    let typed: BTreeMap<usize, &Odds> = every
        .iter()
        .filter_map(|i| Some((*i, said.get(&format!("states_{i:03}"))?)))
        .filter(|(_, p)| sum(p, &SAYS_NOTHING) < LEFT_OUT_AT)
        .collect();
    let kept: Vec<usize> = typed.keys().copied().collect();
    let reports = kept.len();
    let here = page.text(&kept);

    // What came of each statement, then the reason of each nothing is said to have led to.
    let mut chosen: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    // A cause and its result inside one statement, asked beside these: the page is read once for both.
    let hold: Vec<(usize, f64)> = kept
        .iter()
        .filter_map(|i| Some((*i, of(said.get(&format!("holds_{i:03}"))?, YES))))
        .filter(|(_, p)| *p >= INSIDE_AT)
        .collect();
    let within = Within::of(&page, &hold);
    let of_each = if reports > 1 { &kept[..] } else { &[] };
    let mut asks = any(&page, of_each, "leads", |n| {
        format!("Does the passage say that something happened, or was decided, because of [{n}]?")
    });
    asks.extend(within.causes());
    let first = put(decide, &here, &asks).await?;
    let causes = within.chosen(&first);
    let mut asks = which(
        &page,
        (&yes_to(&first, "leads", ANY_AT), &kept),
        "effects",
        |n| {
            format!(
                "Which numbered statement does the passage say happened, or was decided, because of [{n}]? Choose none if it names nothing."
            )
        },
    );
    asks.extend(within.results(&causes));
    let second = put(decide, &here, &asks).await?;
    let inside = within.pairs(&causes, &second);
    if reports > 1 {
        let effects = ones(&second, &page, "effects");
        chosen.extend(effects.into_iter().filter(|(_, v)| *v >= EFFECT_AT));
        let led_to: BTreeSet<usize> = chosen
            .iter()
            .filter(|(_, v)| **v >= LED_TO_AT)
            .map(|((_, j), _)| *j)
            .collect();
        let alone: Vec<usize> = kept
            .iter()
            .copied()
            .filter(|j| {
                !led_to.contains(j) && sum(typed[j], &["event", "state", "decision"]) >= 0.5
            })
            .collect();
        let asks = any(&page, &alone, "reasoned", |n| {
            format!("Does the passage give a cause of [{n}], or a reason for it?")
        });
        let reasoned = yes_to(&put(decide, &here, &asks).await?, "reasoned", WHY_AT);
        let asks = which(&page, (&reasoned, &kept), "reason", |n| {
            format!(
                "Which numbered statement does the passage give as the cause of [{n}], or as a reason for it? Choose none if it gives none."
            )
        });
        let reasons = ones(&put(decide, &here, &asks).await?, &page, "reason");
        for ((j, i), v) in reasons.into_iter().filter(|(_, v)| *v >= REASON_AT) {
            let best = chosen.entry((i, j)).or_insert(v);
            *best = best.max(v);
        }
    }

    let mut pairs: BTreeMap<String, (String, String)> = chosen
        .keys()
        .map(|(i, j)| {
            (
                format!("check_{i:03}_{j:03}"),
                (page.named(*i), page.named(*j)),
            )
        })
        .collect();
    let quoted = |a: &str, b: &str| (format!("\"{a}\""), format!("\"{b}\""));
    pairs.extend(
        inside
            .iter()
            .enumerate()
            .map(|(n, (_, a, b, _))| (format!("check_in_{n:03}"), quoted(a, b))),
    );
    let checked = check(decide, &here, &pairs).await?;

    let whole = |i: usize| End {
        words: words(i).to_string(),
        kind: kind_of(typed[&i]),
        at: (all[i].start, all[i].end),
    };
    let phrase = |i: usize, p: &str| {
        let s = &all[i];
        let of_s: String = chars[s.start..s.end].iter().collect();
        let at = of_s.find(p).map_or((s.start, s.end), |b| {
            let from = s.start + of_s[..b].chars().count();
            (from, from + p.chars().count())
        });
        End {
            words: p.to_string(),
            kind: kind_of(typed[&i]),
            at,
        }
    };
    let mut out: Vec<Found> = Vec::new();
    // The causes and the results each statement holds of its own, as facts.
    let mut own: BTreeMap<usize, (Vec<String>, Vec<String>)> = BTreeMap::new();
    for (n, (i, a, b, p)) in inside.iter().enumerate() {
        let Some(said) = checked.get(&format!("check_in_{n:03}")) else {
            continue;
        };
        if decided(*p, said).is_some_and(|d| stands(&d)) {
            let (causes, results) = own.entry(*i).or_default();
            for (list, x) in [(causes, a), (results, b)] {
                if !list.contains(x) {
                    list.push(x.clone());
                }
            }
        }
        out.push(Found {
            cause: phrase(*i, a),
            effect: phrase(*i, b),
            chosen: *p,
            said: said.clone(),
        });
    }
    // A link to or from a statement that holds a cause of its own is asked of the phrase it means:
    // what came of "the strike delayed the deliveries" came of the delay, and what led to it led to
    // the strike. So a chain of causes is one chain in the map, not two pieces.
    let mut nearer: Vec<((usize, usize), End, End)> = Vec::new();
    for ((i, j), p) in &chosen {
        let Some(said) = checked.get(&format!("check_{i:03}_{j:03}")) else {
            continue;
        };
        out.push(Found {
            cause: whole(*i),
            effect: whole(*j),
            chosen: *p,
            said: said.clone(),
        });
        if !decided(*p, said).is_some_and(|d| stands(&d)) {
            continue;
        }
        let causes = own.get(i).map_or_else(
            || vec![whole(*i)],
            |(_, results)| results.iter().map(|r| phrase(*i, r)).collect(),
        );
        let effects = own.get(j).map_or_else(
            || vec![whole(*j)],
            |(causes, _)| causes.iter().map(|c| phrase(*j, c)).collect(),
        );
        if !own.contains_key(i) && !own.contains_key(j) {
            continue;
        }
        for a in &causes {
            for b in &effects {
                let enough = |e: &End| e.words.split_whitespace().count() >= PHRASE_WORDS_LEAST;
                if a.words != b.words && enough(a) && enough(b) {
                    nearer.push(((*i, *j), a.clone(), b.clone()));
                }
            }
        }
    }
    let pairs = nearer
        .iter()
        .enumerate()
        .map(|(n, (_, a, b))| (format!("check_near_{n:03}"), quoted(&a.words, &b.words)))
        .collect();
    let again = check(decide, &here, &pairs).await?;
    let mut moved: BTreeMap<(usize, usize), Found> = BTreeMap::new();
    for (n, (pair, cause, effect)) in nearer.into_iter().enumerate() {
        let Some(said) = again.get(&format!("check_near_{n:03}")) else {
            continue;
        };
        let chosen = chosen.get(&pair).copied().unwrap_or(0.0);
        let fact = |p: &Odds| sum(p, &["cause", "reason"]);
        let whole = checked
            .get(&format!("check_{:03}_{:03}", pair.0, pair.1))
            .map_or(1.0, fact);
        if decided(chosen, said).is_some_and(|d| stands(&d))
            && fact(said) >= whole - AS_SURE_WITHIN
            && moved.get(&pair).is_none_or(|m| fact(&m.said) < fact(said))
        {
            moved.insert(
                pair,
                Found {
                    cause,
                    effect,
                    chosen,
                    said: said.clone(),
                },
            );
        }
    }
    for ((i, j), better) in moved {
        let (a, b) = (whole(i), whole(j));
        if let Some(f) = out.iter_mut().find(|f| f.cause == a && f.effect == b) {
            *f = better;
        }
    }
    Ok((out, reports))
}

/// A yes or no of each of `of_these`, under `name`: `ask` words it from a statement's number.
fn any(
    page: &Page<'_>,
    of_these: &[usize],
    name: &str,
    ask: impl Fn(&str) -> String,
) -> Vec<FocusAsk> {
    of_these
        .iter()
        .map(|i| yes_or_no(format!("{name}_{i:03}"), ask(&page.number(*i))))
        .collect()
}

/// The answers to the questions asked under `name`, each with its statement.
fn under<'a>(
    said: &'a BTreeMap<String, Odds>,
    name: &str,
) -> impl Iterator<Item = (usize, &'a Odds)> {
    let begins = format!("{name}_");
    said.iter()
        .filter(move |(n, _)| n.starts_with(&begins))
        .filter_map(|(n, p)| Some((asked_of(n)?, p)))
}

/// Those the decision model says yes of, at least this surely.
fn yes_to(said: &BTreeMap<String, Odds>, name: &str, at: f64) -> Vec<usize> {
    under(said, name)
        .filter(|(_, p)| of(p, YES) >= at)
        .map(|(i, _)| i)
        .collect()
}

/// Which of the `others` each of `these` is asked for, one choice each, under `name`.
fn which(
    page: &Page<'_>,
    (these, others): (&[usize], &[usize]),
    name: &str,
    ask: impl Fn(&str) -> String,
) -> Vec<FocusAsk> {
    these
        .iter()
        .map(|i| {
            let mut o: BTreeMap<String, String> = others
                .iter()
                .filter(|j| *j != i)
                .map(|j| (page.number(*j), String::new()))
                .collect();
            o.insert("none".into(), String::new());
            pick(format!("{name}_{i:03}"), ask(&page.number(*i)), o)
        })
        .collect()
}

/// How surely each other statement is the one asked for, by the two.
fn ones(
    said: &BTreeMap<String, Odds>,
    page: &Page<'_>,
    name: &str,
) -> BTreeMap<(usize, usize), f64> {
    under(said, name)
        .flat_map(|(i, p)| {
            p.iter()
                .filter_map(move |(k, v)| Some(((i, page.index(k)?), *v)))
        })
        .collect()
}

/// Whether a phrase only points back ("This means", "it was this that"): it names no cause of its
/// own, and what it points to is asked about as a statement.
fn only_points(words: &str) -> bool {
    const POINTS: &[&str] = &[
        "this", "that", "these", "those", "it", "which", "means", "meant", "is", "was", "led",
        "result", "why", "reason", "the", "a", "so", "has",
    ];
    words
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .all(|w| POINTS.contains(&w.to_lowercase().as_str()))
}

/// The causes statements give inside themselves: which phrase names the cause, then which its result,
/// both chosen from the statement's own phrases.
struct Within<'a> {
    page: &'a Page<'a>,
    /// Each statement that holds one: how surely, and its phrases.
    of_each: BTreeMap<usize, (f64, Vec<String>)>,
}

impl<'a> Within<'a> {
    fn of(page: &'a Page<'a>, hold: &[(usize, f64)]) -> Self {
        let of_each = hold
            .iter()
            .map(|(i, p)| {
                let mut all = phrases(page.words(*i));
                all.truncate(PHRASES_MOST);
                (*i, (*p, all))
            })
            .filter(|(_, (_, all))| all.len() > 1)
            .collect();
        Within { page, of_each }
    }

    fn causes(&self) -> Vec<FocusAsk> {
        self.of_each
            .iter()
            .map(|(i, (_, all))| {
                pick(
                    format!("cause_{i:03}"),
                    format!(
                        "Which words of [{}] name in full the thing that caused, or was the reason for, something else in it?",
                        self.page.number(*i)
                    ),
                    bare(all.iter().map(String::as_str)),
                )
            })
            .collect()
    }

    /// The causes chosen, each under the name its result is asked by.
    fn chosen(&self, said: &BTreeMap<String, Odds>) -> BTreeMap<String, (usize, Place)> {
        under(said, "cause")
            .flat_map(|(i, p)| {
                places(self.page.words(i), p)
                    .into_iter()
                    .take(CAUSES_INSIDE_MOST)
                    .enumerate()
                    .filter(|(_, c)| c.p >= CAUSE_PHRASE_AT && !only_points(&c.words))
                    .map(move |(n, c)| (format!("result_{i:03}_{n}"), (i, c)))
            })
            .collect()
    }

    fn results(&self, causes: &BTreeMap<String, (usize, Place)>) -> Vec<FocusAsk> {
        causes
            .iter()
            .filter_map(|(name, (i, c))| {
                let apart = |p: &&String| {
                    place(self.page.words(*i), p).is_some_and(|(a, b)| b <= c.at.0 || c.at.1 <= a)
                };
                let (_, all) = self.of_each.get(i)?;
                let mut rest = bare(all.iter().filter(apart).map(String::as_str));
                if rest.is_empty() {
                    return None;
                }
                rest.insert("none".into(), String::new());
                Some(pick(
                    name.clone(),
                    format!(
                        "In [{}], which words name in full what \"{}\" caused, or was the reason for?",
                        self.page.number(*i),
                        c.words
                    ),
                    rest,
                ))
            })
            .collect()
    }

    /// Each with how surely its statement holds it: the statement, the cause's phrase, its result's.
    fn pairs(
        &self,
        causes: &BTreeMap<String, (usize, Place)>,
        said: &BTreeMap<String, Odds>,
    ) -> Vec<(usize, String, String, f64)> {
        let mut out = Vec::new();
        for (name, (i, c)) in causes {
            let (Some(p), Some((holds, _))) = (said.get(name), self.of_each.get(i)) else {
                continue;
            };
            for r in places(self.page.words(*i), p)
                .into_iter()
                .take(RESULTS_INSIDE_MOST)
                .filter(|r| r.p >= RESULT_PHRASE_AT)
            {
                out.push((*i, c.words.clone(), r.words, holds * c.p.min(r.p)));
            }
        }
        out
    }
}

/// Where a phrase first stands in a statement, in bytes.
fn place(statement: &str, phrase: &str) -> Option<(usize, usize)> {
    statement.find(phrase).map(|a| (a, a + phrase.len()))
}

/// A place in a statement the decision model leaned to: overlapping phrases share one vote, as each
/// is a longer or a shorter way to name the one thing.
#[derive(Debug, Clone, PartialEq)]
struct Place {
    words: String,
    at: (usize, usize),
    p: f64,
}

fn places(statement: &str, said: &Odds) -> Vec<Place> {
    let mut by_odds: Vec<(&str, (usize, usize), f64)> = said
        .iter()
        .filter(|(k, _)| *k != "none")
        .filter_map(|(k, v)| Some((k.as_str(), place(statement, k)?, *v)))
        .collect();
    by_odds.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut out: Vec<(Place, f64)> = Vec::new();
    for (words, at, v) in by_odds.iter().filter(|x| x.2 >= 0.02) {
        match out.iter_mut().find(|(g, _)| at.0 < g.at.1 && g.at.0 < at.1) {
            Some((g, _)) => g.p += v,
            None => out.push((
                Place {
                    words: (*words).to_string(),
                    at: *at,
                    p: *v,
                },
                *v,
            )),
        }
    }
    // The fullest wording of the place, among those nearly as likely: not the clipped one.
    for (g, best) in &mut out {
        for (words, at, v) in &by_odds {
            let holds = at.0 <= g.at.0 && g.at.1 <= at.1 && at.1 - at.0 > g.at.1 - g.at.0;
            if *v >= 0.3 * *best && holds {
                g.words = (*words).to_string();
                g.at = *at;
            }
        }
    }
    out.into_iter().map(|(g, _)| g).collect()
}

/// The stretches to read: those of the documents of `passages` that hold one of them, the ones the
/// skim found most likely to state a cause first.
pub(crate) fn queue(
    store: &ProjectStore,
    passages: &[Chunk],
) -> Result<Vec<Stretch>, ExtractError> {
    let causal: BTreeMap<String, u16> = cards(store, None)?
        .into_iter()
        .map(|c| (c.chunk_id, c.causal))
        .collect();
    let mut by_doc: BTreeMap<&str, Vec<&Chunk>> = BTreeMap::new();
    for c in passages {
        by_doc.entry(&c.doc_id).or_default().push(c);
    }
    let mut out: Vec<(u16, Stretch)> = Vec::new();
    for (doc, chunks) in by_doc {
        for s in of_document(store, doc)? {
            let likely = chunks
                .iter()
                .filter(|c| c.start < s.end && s.start < c.end)
                .map(|c| causal.get(&c.id).copied().unwrap_or(0))
                .max();
            if let Some(likely) = likely {
                out.push((likely, s));
            }
        }
    }
    out.sort_by_key(|(likely, _)| std::cmp::Reverse(*likely));
    Ok(out.into_iter().map(|(_, s)| s).collect())
}

/// Finds the causes the documents of `passages` state (S426), one stretch at a time, and writes each
/// as the policy allows. `decide` is asked with the stretch, or the lines about one statement, as
/// its state. No store transaction is open while it is awaited.
pub async fn find(
    store: &ProjectStore,
    ontology: &Ontology,
    by: CausesBy<'_>,
    passages: &[Chunk],
    decide: impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
    stop: &dyn Fn() -> bool,
) -> Result<CausesReport, ExtractError> {
    store.migrate(FOUND_MIGRATIONS)?;
    let version = causes_version(by.under, by.model);
    let props = Proposals::open(store)?;
    let frozen = Categories::open(store)?.freeze(ontology)?;
    let claim_by = ClaimBy {
        model: by.model,
        version: &version,
    };
    let dates: BTreeMap<String, Option<String>> = cc_ingest::documents(store)?
        .into_iter()
        .map(|d| (d.id, d.date))
        .collect();
    let mut report = CausesReport::default();
    let mut why: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut taken = 0;
    // As the finding step keeps them (S410): a try given back where the decision model then stops
    // answering, as its going away is the likely reason the last ones failed.
    let mut failed_now: Vec<(String, String)> = Vec::new();
    let mut reads: Vec<(Stretch, String, bool)> = Vec::new();
    for s in queue(store, passages)? {
        let item = s.item();
        let (done, attempts) = looked_at(store, &s.doc_id, &item, &version)?;
        // Read once; again where a denial that held one of its causes is gone, which unsettles it.
        if (done && props.focused(&s.doc_id, &item, &version)?) || (!done && attempts >= TRIES_MOST)
        {
            continue;
        }
        if report.ended.is_some() || taken >= CHARS_A_MAP_MOST {
            report.left += 1;
            continue;
        }
        if stop() {
            report.ended = Some("the map was stopped".into());
            report.left += 1;
            continue;
        }
        taken += s.end - s.start;
        reads.push((s, item, done));
    }
    // Read side by side, written in order.
    let decide = &decide;
    let asked = reads
        .iter()
        .map(|r| async move { (r, read(&r.0.text, decide).await) });
    let mut asked = std::pin::pin!(futures_util::stream::iter(asked).buffered(SIDE_BY_SIDE));
    let mut left = reads.len();
    while let Some(((s, item, done), said)) = asked.next().await {
        left -= 1;
        match said {
            Ok((found, reports)) => {
                let date = dates.get(&s.doc_id).cloned().flatten();
                let wrote = write(
                    store,
                    &frozen,
                    (s, item),
                    claim_by,
                    &found,
                    (date, reports),
                    (&mut report, &mut why),
                )?;
                if wrote {
                    report.stretches += 1;
                    report.statements += reports;
                } else {
                    report.ended = Some(
                        "the project's categories changed while it ran, so the rest wait".into(),
                    );
                    report.left += 1;
                }
            }
            // A request a Stop ended is no failure: the stretch waits, and is not counted as tried.
            Err(Halt::Failed(_)) if stop() => {
                report.ended = Some("the map was stopped".into());
                report.left += 1;
            }
            Err(Halt::Failed(why)) => {
                report.failed += 1;
                if !done {
                    record_stretch(store, (&s.doc_id, item, &version), Err(&why))?;
                    failed_now.push((s.doc_id.clone(), item.clone()));
                }
            }
            Err(Halt::End(words)) => {
                report.ended = Some(words);
                report.left += 1;
                for (doc_id, item) in failed_now.drain(..) {
                    give_back_a_try(store, (&doc_id, &item, &version))?;
                    report.failed -= 1;
                    report.left += 1;
                }
            }
        }
        // Ended: those still being read are given up, and wait for the next map.
        if report.ended.is_some() {
            report.left += left;
            break;
        }
    }
    let mut held: Vec<(String, usize)> = why.into_iter().map(|(w, n)| (w.to_string(), n)).collect();
    held.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    report.held_why = held;
    Ok(report)
}

/// Writes what a stretch was found to say: the things its causes join, and each cause as the policy
/// allows. Says whether it could: not where the project's categories moved meanwhile.
fn write(
    store: &ProjectStore,
    frozen: &Frozen,
    (s, item): (&Stretch, &str),
    by: ClaimBy<'_>,
    found: &[Found],
    (date, reports): (Option<String>, usize),
    (report, why): (&mut CausesReport, &mut BTreeMap<&'static str, usize>),
) -> Result<bool, ExtractError> {
    let props = Proposals::open(store)?;
    let part = part_of(item, by.version);
    let chars: Vec<char> = s.text.chars().collect();
    let lines = sentences(&chars);
    let quote = |(a, b): (usize, usize)| NewEvidence {
        doc_id: s.doc_id.clone(),
        start: s.start + a,
        end: s.start + b,
        snippet: chars[a..b].iter().collect(),
    };
    // Each cause once, the surest telling of it, and never both ways round.
    let mut best: Vec<(&Found, Decided)> = found
        .iter()
        .filter_map(|f| Some((f, decided(f.chosen, &f.said)?)))
        .filter(|(f, _)| name(&f.cause.words) != name(&f.effect.words))
        .collect();
    best.sort_by(|a, b| {
        stands(&b.1)
            .cmp(&stands(&a.1))
            .then(b.1.fits.total_cmp(&a.1.fits))
    });
    let mut joined: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut kept = BTreeSet::new();
    let mut things = BTreeSet::new();
    for (f, d) in best {
        let id = |e: &End| NodeId::of(e.kind, &name(&e.words));
        let (a, b) = (id(&f.cause), id(&f.effect));
        if joined.contains(&(b.clone(), a.clone())) || !joined.insert((a.clone(), b.clone())) {
            continue;
        }
        let end = |e: &End| {
            let mut node = NewNode::new(e.kind, name(&e.words));
            node.evidence.push(quote(e.at));
            match date.clone().filter(|_| e.kind == "EVENT") {
                Some(d) => node.date_from_document(d),
                None => node,
            }
        };
        let (cause, effect) = (end(&f.cause), end(&f.effect));
        let (first, also) = quotes(&lines, f.cause.at, f.effect.at, !stands(&d));
        // A denial is kept against both links a cause may be, and is one claim to check.
        for (n, link) in links(&d, &f.said).iter().enumerate() {
            let claim = Claim {
                pair: (&a, &b),
                link,
                decided: d,
                doc_id: &s.doc_id,
                item,
                evidence: Some(quote(first)),
            };
            let also: Vec<NewEvidence> = also.map(quote).into_iter().collect();
            let brings = Brings {
                also: &also,
                ends: Some(([&cause, &effect], &part)),
            };
            match props.offer_with(frozen, &claim, &by, brings) {
                Ok((k, key)) => {
                    kept.insert(key);
                    match k {
                        Kept::Written => {
                            report.written += 1;
                            things.extend([a.clone(), b.clone()]);
                        }
                        Kept::Held(w) if n == 0 => {
                            report.held += 1;
                            *why.entry(w.words()).or_default() += 1;
                        }
                        Kept::Held(_) => {}
                    }
                }
                // A kind the project's ontology does not hold is not written, nor its cause.
                Err(GraphError::TypeNotAllowed(_) | GraphError::EmptyName) => {}
                Err(GraphError::CategoriesMoved) => return Ok(false),
                Err(e) => return Err(e.into()),
            }
        }
    }
    report.things += things.len();
    record_stretch(store, (&s.doc_id, item, by.version), Ok(reports))?;
    let outcome = format!("{reports} statements, {} causes kept", kept.len());
    let released = props.done(&s.doc_id, item, &by, &outcome, &kept)?;
    crate::step::read_again(store, &released)?;
    Ok(true)
}

/// The quotes that state a cause: one span over both ends where they are near, else the sentence of
/// the later end, which is the one that looks back, then that of the other. With `what_follows`, the
/// sentence after them too, where it fits: "that is not so" comes after what it speaks of.
#[allow(clippy::type_complexity)]
fn quotes(
    lines: &[(usize, usize)],
    a: (usize, usize),
    b: (usize, usize),
    what_follows: bool,
) -> ((usize, usize), Option<(usize, usize)>) {
    let whole = |(x, y): (usize, usize)| {
        let from = lines.iter().rev().find(|l| l.0 <= x).map_or(x, |l| l.0);
        let to = lines.iter().find(|l| l.1 >= y).map_or(y, |l| l.1);
        (from, to)
    };
    let (first, last) = if a.0 <= b.0 { (a, b) } else { (b, a) };
    let (first, last) = (whole(first), whole(last));
    let mut both = (first.0, first.1.max(last.1));
    if what_follows
        && let Some(next) = lines.iter().find(|l| l.0 >= both.1)
        && next.1 - both.0 <= ONE_QUOTE_CHARS
    {
        both.1 = next.1;
    }
    if both.1 - both.0 <= ONE_QUOTE_CHARS {
        (both, None)
    } else {
        (last, Some(first))
    }
}

/// What a thing is called: its words, cut at a word where they run long.
pub(crate) fn name(words: &str) -> String {
    if words.chars().count() <= NAME_CHARS_MOST {
        return words.to_string();
    }
    let cut: String = words.chars().take(NAME_CHARS_MOST).collect();
    let at = cut.rfind(char::is_whitespace).unwrap_or(cut.len());
    format!("{}…", cut[..at].trim_end())
}

#[cfg(test)]
mod tests;
