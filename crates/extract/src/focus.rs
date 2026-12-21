//! The focus step of a map (S366, ADR 0125, 0126): links classified by decision from candidates,
//! so a link does not wait on a written extraction of its passage.
//!
//! - **Candidates are found by code, never by the decision model.** The things of a passage are
//!   those the parsers and a reading left evidence of in it, and the known things it names. The
//!   pairs are two such things near each other in the one passage, a signal word between them
//!   first, capped a passage; no step compares every pair of a project.
//! - **Two requests.** One a passage asks of each pair whether the passage states a relationship,
//!   none, not enough to tell, or that one does not hold. One a pair that has something asks which
//!   one link its two kinds allow the passage states, or another relationship, or none (S376), then
//!   which way it runs, how the source puts it and who says it. Another relationship is an unknown
//!   type: it goes to the categories' queue and is never forced into a name.
//! - **Evidence is found by Locate and checked in code.** Locate's span is widened to its sentence
//!   and counts only when that holds words of both ends (S376). Where no host serves Locate, the
//!   spans a reading wrote stand in only when one names both ends; otherwise the claim stays a
//!   proposal.
//! - **Code decides what becomes a link** ([`cc_graph::policy`]): everything else is kept as a
//!   proposal, with how the source puts it and who says it.
//! - **Bounded, once, and resumable.** A map looks at a bounded number of passages, each once for
//!   its text and the version of the questions and the ontology; the rest wait and the map says
//!   so. A decision model that stops answering ends the pass, and nothing goes to the chat model.
//!
//! The crate asks through closures and holds no model's name.

use crate::found::SIDE_BY_SIDE;
use crate::gate::passage_item;
use crate::reader::locate::{FoundBy, LocateSaid, Located, evidence_in, in_passage};
use crate::reader::{SURE_AT, SkimCard, cards};
use crate::step::ExtractError;
use cc_catalogue::Entry;
use cc_graph::{
    Categories, Claim, ClaimBy, Decided, Family, Frozen, Graph, GraphError, Ground, Kept, LINK_AT,
    MAYBE_AT, NEVER_CLASSIFIED, NewEvidence, Node, Ontology, PROJECT_PREFIX, Proposals, Speaker,
    Stance, Unfit, Unknown, Verdict, Way, policy,
};
use cc_ingest::Chunk;
use cc_store::ProjectStore;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// The most passages one map looks at (`assumption`: sized so the step fits a map of half an hour
/// at one request at a time; tuned in arc D5).
pub const PASSAGES_A_MAP_MOST: usize = 24;
/// The most things of one passage taken as candidates, in the order they come (`assumption`;
/// raised from 12 in S376, a long passage holding most of a folder's causes).
pub const THINGS_A_PASSAGE_MOST: usize = 16;
/// The most pairs of one passage put to the decision model (`assumption`; raised from 6 in S376,
/// the second request being four questions where it was up to twelve).
pub const PAIRS_A_PASSAGE_MOST: usize = 10;

/// The most pairs past [`PAIRS_A_PASSAGE_MOST`] a passage is asked because a reading of another
/// document linked them (S382, `assumption`): wherever both are named, a passage may deny or correct
/// that link, as a correction naming many things does.
pub const READ_PAIRS_MOST: usize = 10;
/// The most links offered one pair, as the answers of its one choice (`assumption`).
pub const LINKS_A_PAIR_MOST: usize = 8;
/// How far apart, in characters, two things may be named and still be a pair (`assumption`).
pub const NEAR_CHARS: usize = 400;
/// How often a passage is tried before it is left alone under a version.
pub const TRIES_MOST: i64 = 3;

/// Words that signal one thing acting on another: a pair with one between its two names comes first.
const SIGNALS: &[&str] = &[
    "because",
    "caused",
    "led to",
    "due to",
    "resulted",
    "after",
    "before",
    "following",
    "so that",
    "prevented",
    "delayed",
    "enabled",
    "decided",
    "agreed",
    "paid",
    "approved",
    "refused",
    "owing to",
];

/// Kinds that are never one end of a classified link: the document is where things are named.
const NOT_CANDIDATES: &[&str] = &["DOCUMENT"];

/// One question of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusAsk {
    pub name: String,
    pub instructions: String,
    pub kind: FocusKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FocusKind {
    YesNo,
    /// Pick one: each option's key and what it means.
    Pick(BTreeMap<String, String>),
}

/// One answer: a yes from 0 to 1, or the option picked and its probability, with every option's
/// probability where the model gave them (S376).
#[derive(Debug, Clone, PartialEq)]
pub enum FocusAnswer {
    Yes(f64),
    Picked {
        key: String,
        p: f64,
        all: BTreeMap<String, f64>,
    },
}

/// What the decision model said to a request.
#[derive(Debug, Clone, PartialEq)]
pub enum FocusSaid {
    Answers(BTreeMap<String, FocusAnswer>),
    /// The passage is longer than the model reads.
    TooLong,
}

/// What the step did, for the map's report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FocusReport {
    /// Passages looked at, and of those the ones with no two things near each other.
    pub passages: usize,
    pub no_pairs: usize,
    /// Pairs put to the decision model, and those a passage's cap left out.
    pub pairs: usize,
    pub pairs_left: usize,
    /// Pairs the passage states no relationship of, and pairs it does not say enough of.
    pub no_relation: usize,
    pub not_enough: usize,
    /// Pairs related in a way no link names: put to the categories' queue, never forced.
    pub unknown: usize,
    /// Links written, proposals kept and not written, and links given one of the project's
    /// categories.
    pub written: usize,
    pub held: usize,
    pub sorted: usize,
    /// Denials of a link a reading wrote, kept (S382): each holds that link when sure enough.
    pub denied_read: usize,
    /// Why proposals were held, most frequent first.
    pub held_why: Vec<(String, usize)>,
    /// Passages that wait for the next map: past the map's cap, after a stop, or after a failure.
    pub left: usize,
    /// Passages whose requests failed; they are tried again at the next map.
    pub failed: usize,
    /// Why the pass ended early, in the person's words.
    pub ended: Option<String>,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

impl FocusReport {
    /// The report in the person's words; none when the step had nothing to look at.
    pub fn words(&self) -> Option<String> {
        if self.passages == 0 && self.left == 0 && self.ended.is_none() {
            return None;
        }
        let mut w = format!(
            "Links by decision: {} looked at, {} of things put to the decision model.",
            plural(self.passages, "passage", "passages"),
            plural(self.pairs, "pair", "pairs"),
        );
        w.push_str(&format!(
            " {} written; {} kept as {}, not established.",
            plural(self.written, "link", "links"),
            self.held,
            if self.held == 1 {
                "a proposal"
            } else {
                "proposals"
            },
        ));
        if let Some((why, n)) = self.held_why.first() {
            w.push_str(&format!(" Most often ({n}): {why}."));
        }
        if self.sorted > 0 {
            w.push_str(&format!(
                " {} one of this project's categories.",
                if self.sorted == 1 {
                    "1 link carries".to_string()
                } else {
                    format!("{} links carry", self.sorted)
                }
            ));
        }
        if self.unknown > 0 {
            w.push_str(&format!(
                " {} related in a way no link type names: kept for a new category, not forced into one.",
                if self.unknown == 1 {
                    "1 pair is".to_string()
                } else {
                    format!("{} pairs are", self.unknown)
                }
            ));
        }
        if self.failed > 0 {
            w.push_str(&format!(
                " {} could not be asked about and will be tried at the next map.",
                plural(self.failed, "passage", "passages")
            ));
        }
        if let Some(why) = &self.ended {
            w.push_str(&format!(" The step ended early: {why}."));
        }
        if self.left > 0 {
            w.push_str(&format!(
                " {} for the next map: one map looks at {PASSAGES_A_MAP_MOST}.",
                if self.left == 1 {
                    "1 more passage waits".to_string()
                } else {
                    format!("{} more passages wait", self.left)
                }
            ));
        }
        Some(w)
    }
}

/// A thing of a passage, and where in the passage it is first named, in characters.
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    pub node: Node,
    pub at: Option<usize>,
}

/// The things of a passage (criterion 1): those with evidence in it, which the parsers and a
/// reading wrote, then the known things its text names. At most [`THINGS_A_PASSAGE_MOST`].
pub fn things_in(graph: &Graph<'_>, chunk: &Chunk) -> Result<Vec<Thing>, ExtractError> {
    let mut out: Vec<Thing> = Vec::new();
    for (node, start, _) in graph.mentions_in(&chunk.doc_id, chunk.start, chunk.end)? {
        out.push(Thing {
            node,
            at: Some(start.saturating_sub(chunk.start)),
        });
    }
    let lower = chunk.text.to_lowercase();
    for node in graph.named_in(&chunk.text, THINGS_A_PASSAGE_MOST)? {
        if out.iter().any(|t| t.node.id == node.id) {
            continue;
        }
        let at = lower
            .find(&node.name.to_lowercase())
            .map(|b| lower[..b].chars().count());
        out.push(Thing { node, at });
    }
    out.retain(|t| !NOT_CANDIDATES.contains(&t.node.kind.as_str()));
    out.sort_by(|a, b| {
        a.at.unwrap_or(usize::MAX)
            .cmp(&b.at.unwrap_or(usize::MAX))
            .then_with(|| a.node.id.cmp(&b.node.id))
    });
    // As many happenings as others at most (S426): a page's causes never crowd out who, when and
    // where.
    let (mut happenings, mut others) = (0, 0);
    out.retain(|t| {
        let n = if happening(t) {
            &mut happenings
        } else {
            &mut others
        };
        *n += 1;
        *n <= THINGS_A_PASSAGE_MOST
    });
    Ok(out)
}

/// A candidate pair, by position among a passage's things, with how far apart they are named and
/// whether a signal word lies between them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    pub a: usize,
    pub b: usize,
    pub apart: usize,
    pub signal: bool,
    /// Whether one of those words says when one came beside the other ("after").
    pub timed: bool,
}

/// The signals of time.
const TIMED: &[&str] = &["after", "before", "following"];

/// Whether a thing is a happening, one that can be a cause or an effect: by apex, as the ontology
/// joins a cause's ends (S391), so a category of event counts too.
fn happening(t: &Thing) -> bool {
    cc_graph::HAPPENINGS.contains(&t.node.apex.as_str())
}

/// The pairs of a passage's things worth asking about, best first, and how many the cap left out:
/// two things named within [`NEAR_CHARS`] of each other, a signal word between them first, then
/// the nearest. Each thing is taken where it is first placed and wherever its name is written in the
/// passage (S376): minutes that name the chair among those present and her decision a page later
/// pair her with the decision where it is written. The things of one passage only, themselves
/// capped, so the work is bounded.
pub fn pairs_of(text: &str, things: &[Thing]) -> (Vec<Pair>, usize) {
    let mut pairs = ranked_pairs(text, things);
    let left = pairs.len().saturating_sub(PAIRS_A_PASSAGE_MOST);
    pairs.truncate(PAIRS_A_PASSAGE_MOST);
    (pairs, left)
}

/// The pairs a passage is asked, of those `ranked` best first (S382): the first
/// [`PAIRS_A_PASSAGE_MOST`], then up to [`READ_PAIRS_MOST`] of the rest that a reading of another
/// document linked, as `read` says, in their order. Each with whether it is one of those past the
/// cap, which is asked only how the passage puts the reading's link, never what else it states.
fn past_the_cap(
    ranked: &[Pair],
    mut read: impl FnMut(&Pair) -> Result<bool, ExtractError>,
) -> Result<Vec<(Pair, bool)>, ExtractError> {
    let mut pairs: Vec<(Pair, bool)> = ranked
        .iter()
        .take(PAIRS_A_PASSAGE_MOST)
        .map(|p| (*p, false))
        .collect();
    for p in ranked.iter().skip(PAIRS_A_PASSAGE_MOST) {
        if pairs.len() == PAIRS_A_PASSAGE_MOST + READ_PAIRS_MOST {
            break;
        }
        if read(p)? {
            pairs.push((*p, true));
        }
    }
    Ok(pairs)
}

/// Every pair [`pairs_of`] would take, best first, before its cap.
fn ranked_pairs(text: &str, things: &[Thing]) -> Vec<Pair> {
    let lower: Vec<char> = text.to_lowercase().chars().collect();
    let places: Vec<Vec<usize>> = things.iter().map(|t| places_of(&lower, t)).collect();
    let mut pairs = Vec::new();
    for a in 0..things.len() {
        for b in a + 1..things.len() {
            let nearest = places[a]
                .iter()
                .flat_map(|p| places[b].iter().map(move |q| (*p.min(q), *p.max(q))))
                .min_by_key(|(lo, hi)| (hi - lo, *lo));
            let Some((lo, hi)) = nearest else {
                continue;
            };
            if hi - lo > NEAR_CHARS {
                continue;
            }
            let between: String = lower[lo.min(lower.len())..hi.min(lower.len())]
                .iter()
                .collect();
            pairs.push(Pair {
                a,
                b,
                apart: hi - lo,
                signal: SIGNALS.iter().any(|s| between.contains(s)),
                timed: TIMED.iter().any(|s| between.contains(s)),
            });
        }
    }
    // A signal word between them first; then two things that can be a cause and an effect, an
    // event, a claim, an issue or a task (S376); then the nearest.
    pairs.sort_by_key(|p| {
        (
            !p.signal,
            !(happening(&things[p.a]) && happening(&things[p.b])),
            p.apart,
            p.a,
            p.b,
        )
    });
    pairs
}

/// Where a thing is named in a passage, in characters (S376): where it was first placed, and every
/// place its name is written as whole words.
fn places_of(lower: &[char], thing: &Thing) -> Vec<usize> {
    let name: Vec<char> = thing.node.name.to_lowercase().chars().collect();
    let mut out: Vec<usize> = thing.at.into_iter().collect();
    if !name.is_empty() && name.len() <= lower.len() {
        let edge = |i: Option<&char>| i.is_none_or(|c| !c.is_alphanumeric());
        for at in 0..=lower.len() - name.len() {
            if lower[at..at + name.len()] == name[..]
                && edge(at.checked_sub(1).and_then(|i| lower.get(i)))
                && edge(lower.get(at + name.len()))
            {
                out.push(at);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// What a base link says of two things, for a question.
fn gloss(base: &str) -> Option<&'static str> {
    Some(match base {
        "CAUSED" => "caused, or brought about,",
        "CONTRIBUTED_TO" => "contributed to, or was one reason for,",
        "PRECEDED" => "came before",
        // What was decided, never what it is about (S393): "Helen Okafor decided the spring
        // exhibition" was said of the decision to postpone it.
        "DECIDED" => "made the decision, or gave the approval or ruling, that is",
        "PARTICIPATED_IN" => "took part in",
        "ASSERTED" => "stated, claimed or reported",
        "CONCERNS" => "is about, or concerns,",
        "PART_OF" => "is part of, or belongs to,",
        "LOCATED_AT" => "is located at, or took place at,",
        "ON_DATE" => "happened on, or is dated,",
        "INVOLVES_AMOUNT" => "involves the amount",
        _ => return None,
    })
}

/// A link offered for a pair: its name in the ontology, and what the question says of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    /// A shared type, or a category as `project.NAME`.
    pub link: String,
    pub says: String,
}

/// The links to ask of a pair (criterion 3): those of the ontology in force whose ends its two
/// kinds fit one way or the other, the project's categories with their definitions among them,
/// never a link of identity. A shared type the two are already linked by is not asked again; a
/// category under it still is. The links the passage's card scored highest come first, and at
/// most [`LINKS_A_PAIR_MOST`] are asked.
pub fn links_for(
    frozen: &Frozen,
    definitions: &BTreeMap<String, String>,
    kinds: (&str, &str),
    linked: &BTreeSet<String>,
    card: Option<&SkimCard>,
) -> Vec<Offered> {
    let o = &frozen.ontology;
    let mut out: Vec<(u16, Offered)> = Vec::new();
    let names: Vec<String> = o
        .edge_types()
        .chain(o.project_edge_types())
        .map(str::to_string)
        .collect();
    for link in names {
        let shared = o.shared_link(&link).to_string();
        let base = o.edge_base(&shared).unwrap_or(&shared).to_string();
        if NEVER_CLASSIFIED.contains(&base.as_str())
            || (link == shared && linked.contains(&shared))
            || !(o.allows_ends(&link, kinds.0, kinds.1) || o.allows_ends(&link, kinds.1, kinds.0))
        {
            continue;
        }
        let says = match link.strip_prefix(PROJECT_PREFIX) {
            Some(own) => match definitions.get(own) {
                Some(d) => format!("is in this relationship with: {d} It is called {own};"),
                None => continue,
            },
            None => gloss(&base)
                .map(str::to_string)
                .unwrap_or_else(|| format!("{}:", link.to_lowercase().replace(['_', '.'], " "))),
        };
        let mut score = card
            .and_then(|c| c.topics.get(&shared))
            .copied()
            .unwrap_or(0);
        // A passage the skim found causal is asked its causes first.
        if Family::of_link(o, &link) == Some(Family::Causal) {
            score = score.max(card.map_or(0, |c| c.causal));
        }
        out.push((score, Offered { link, says }));
    }
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.link.cmp(&b.1.link)));
    out.truncate(LINKS_A_PAIR_MOST);
    out.into_iter().map(|(_, l)| l).collect()
}

fn named(t: &Thing) -> String {
    format!(
        "\"{}\" (a {})",
        t.node.name,
        t.node.kind.to_lowercase().replace(['_', '.'], " ")
    )
}

fn pick(name: String, instructions: String, options: &[(&str, &str)]) -> FocusAsk {
    FocusAsk {
        name,
        instructions,
        kind: FocusKind::Pick(
            options
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        ),
    }
}

/// The state for questions that share one set of options, their meanings said once beneath it and no
/// more with each question (S426): a decision model reads every option of every question, so meanings
/// spelt out in each were most of what it read. One question alone keeps its own.
pub(crate) fn said_once(state: &str, head: &str, asks: &mut [FocusAsk]) -> String {
    let Some(FocusKind::Pick(shared)) = asks.first().map(|a| a.kind.clone()) else {
        return state.to_string();
    };
    if asks.len() < 2
        || asks
            .iter()
            .any(|a| a.kind != FocusKind::Pick(shared.clone()))
    {
        return state.to_string();
    }
    let keys: BTreeMap<String, String> =
        shared.keys().map(|k| (k.clone(), String::new())).collect();
    for ask in asks.iter_mut() {
        ask.kind = FocusKind::Pick(keys.clone());
    }
    let meanings: Vec<String> = shared.iter().map(|(k, v)| format!("- {k}: {v}")).collect();
    format!("{state}\n\n{head}\n{}", meanings.join("\n"))
}

/// What the standing answers' meanings are said under.
const STANDING_HEAD: &str = "What the passage may say of a relationship between A and B:";

/// The first request, one question a pair: whether the passage states a relationship at all. Its
/// options are the standing answers: none, not enough evidence, and contradicted.
pub fn standing_asks(things: &[Thing], pairs: &[Pair]) -> Vec<FocusAsk> {
    pairs
        .iter()
        .enumerate()
        .map(|(i, p)| {
            pick(
                format!("pair_{i}"),
                format!(
                    "A is {}. B is {}. What does the passage say of a relationship between A and B?",
                    named(&things[p.a]),
                    named(&things[p.b])
                ),
                &[
                    (
                        "stated",
                        "It states how A and B are related, or what one did to or for the other.",
                    ),
                    ("none", "It states no relationship between A and B."),
                    (
                        "thin",
                        "A and B may be related, but the passage does not say enough to tell how.",
                    ),
                    (
                        "denied",
                        "It says a relationship between A and B does not hold or did not happen.",
                    ),
                ],
            )
        })
        .collect()
}

/// The second request, about one pair (S376): which one of the links offered the passage states
/// between them, another relationship none of them names, or none. One choice, so the model has to
/// tell a cause from an order in time and a decision from what it is about, where a yes for each
/// link let it say yes to all. Of a pair the passage was said to deny (S391), which link it denies:
/// "none" is not offered, so a denial is never lost to it.
pub fn link_asks(a: &Thing, b: &Thing, offered: &[Offered], denied: bool) -> Vec<FocusAsk> {
    let who = format!("A is {}. B is {}.", named(a), named(b));
    let mut options: BTreeMap<String, String> = offered
        .iter()
        .enumerate()
        .map(|(i, l)| {
            (
                format!("link_{i}"),
                format!("One of them {} the other.", l.says),
            )
        })
        .collect();
    options.insert(
        LINK_OTHER.into(),
        "They are related in a way none of the other answers describes.".into(),
    );
    if !denied {
        options.insert(
            LINK_NONE.into(),
            "The passage states none of these between A and B.".into(),
        );
    }
    let asks = vec![FocusAsk {
        name: LINK.into(),
        instructions: match denied {
            false => format!(
                "{who} Which one of these does the passage state? Choose the most exact one."
            ),
            true => format!(
                "{who} The passage says a relationship between them does not hold or did not happen. Which one of these is it? Choose the most exact one."
            ),
        },
        kind: FocusKind::Pick(options),
    }];
    asks
}

/// The third request, about the link chosen (S376): which way it runs, how the source puts it and
/// who says it, each asked of that link in its own words, so the answer is of what was chosen and
/// not of whatever relates the two.
pub fn claim_asks(a: &Thing, b: &Thing, says: &str) -> Vec<FocusAsk> {
    let who = format!("A is {}. B is {}.", named(a), named(b));
    let it = format!("that one of them {says} the other");
    let mut asks = vec![pick(
        "way".into(),
        format!("{who} The passage states {it}. Which one does?"),
        &[
            ("a_to_b", &format!("A {says} B.")),
            ("b_to_a", &format!("B {says} A.")),
            ("both", "Each does to the other alike."),
            ("unclear", "The passage does not say which."),
        ],
    )];
    // No "only one after the other": that is a link of its own among the choices before.
    asks.push(pick(
        "stance".into(),
        format!("{who} How does the passage put it {it}?"),
        &[
            ("asserted", "As a fact."),
            ("supposed", "As a possibility, a plan, a hope or a guess."),
            ("denied", "As something that is not so, or did not happen."),
            (
                "disputed",
                "As something contested, or that sources disagree about.",
            ),
        ],
    ));
    asks.push(pick(
        "speaker".into(),
        format!("{who} Who says {it}?"),
        &[
            ("source", "The document itself, in its own voice."),
            ("named", "Someone the document reports or quotes."),
            ("unclear", "It is not clear who says so."),
        ],
    ));
    asks
}

/// The question of the second request that chooses the link, and its two answers that name none.
pub const LINK: &str = "link";
const LINK_OTHER: &str = "other";
const LINK_NONE: &str = "none";

/// What the second request's choice comes to for one pair (S376).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Chosen {
    /// The link offered at this place, sure to this much.
    Link { at: usize, fits: f64 },
    /// Related in a way no link offered names.
    Unknown,
    /// Nothing sure enough to keep.
    NotEnough,
}

/// Reads the second request's choice (S376): the one link chosen, at its probability. A cause needs
/// its own probability at the cause's line (S391); a contribution is the weaker claim a cause also
/// makes, so the probabilities of every causal link offered count together towards it, and a cause
/// short of its own line that passes with them is a contribution, where one is offered. "Another relationship" is an unknown type when the
/// model is sure of it, and is never given the nearest name; "none", or a choice below
/// [`MAYBE_AT`], is not enough. `None` when the answer names nothing offered.
pub fn chosen(
    o: &Ontology,
    offered: &[Offered],
    answers: &BTreeMap<String, FocusAnswer>,
) -> Option<Chosen> {
    let Some(FocusAnswer::Picked { key, p, all }) = answers.get(LINK) else {
        return None;
    };
    if !p.is_finite() {
        return None;
    }
    let at = match key.as_str() {
        LINK_OTHER => {
            return Some(if *p >= LINK_AT {
                Chosen::Unknown
            } else {
                Chosen::NotEnough
            });
        }
        LINK_NONE => return Some(Chosen::NotEnough),
        k => k
            .strip_prefix("link_")
            .and_then(|i| i.parse::<usize>().ok())
            .filter(|i| *i < offered.len())?,
    };
    let p_of = |i: usize| {
        let k = format!("link_{i}");
        if k == *key {
            *p
        } else {
            all.get(&k)
                .copied()
                .filter(|x| x.is_finite())
                .unwrap_or(0.0)
        }
    };
    let causal = |i: usize| Family::of_link(o, &offered[i].link) == Some(Family::Causal);
    let base = |i: usize| {
        let shared = o.shared_link(&offered[i].link);
        o.edge_base(shared).unwrap_or(shared)
    };
    let together = || {
        (0..offered.len())
            .filter(|i| causal(*i))
            .map(p_of)
            .sum::<f64>()
            .min(1.0)
    };
    let contribution = (0..offered.len())
        .find(|i| offered[*i].link == "CONTRIBUTED_TO")
        .or_else(|| (0..offered.len()).find(|i| base(*i) == "CONTRIBUTED_TO"));
    let (at, fits) = match (causal(at), base(at) == "CAUSED") {
        (true, true) if *p >= cc_graph::CAUSE_AT => (at, *p),
        (true, true) => match contribution {
            Some(c) if together() >= cc_graph::CAUSE_AT => (c, together()),
            _ => (at, *p),
        },
        (true, false) => (at, together()),
        (false, _) => (at, *p),
    };
    Some(match fits < MAYBE_AT {
        true => Chosen::NotEnough,
        false => Chosen::Link { at, fits },
    })
}

/// What the second and third requests' answers come to for one pair.
#[derive(Debug, Clone, PartialEq)]
pub enum Sorted {
    /// The link said of the pair, with its answers.
    Claims(Vec<(String, Decided)>),
    /// Related in a way no link offered names.
    Unknown,
    /// Nothing sure enough to keep.
    NotEnough,
}

/// Reads the second and third requests' answers (S376): the one link chosen is the claim, at its
/// probability ([`chosen`]), with which way it runs, how the source puts it and who says it, as
/// the third request answered them of that link.
pub fn sort(
    o: &Ontology,
    offered: &[Offered],
    answers: &BTreeMap<String, FocusAnswer>,
) -> Option<Sorted> {
    let (at, fits) = match chosen(o, offered, answers)? {
        Chosen::Unknown => return Some(Sorted::Unknown),
        Chosen::NotEnough => return Some(Sorted::NotEnough),
        Chosen::Link { at, fits } => (at, fits),
    };
    Some(Sorted::Claims(vec![(
        offered[at].link.clone(),
        decided_of(fits, answers)?,
    )]))
}

/// The third request's answers about one link (S376): which way it runs, how the source puts it
/// and who says it, with `fits`, how sure the passage says it. `None` when one is missing.
pub fn decided_of(fits: f64, answers: &BTreeMap<String, FocusAnswer>) -> Option<Decided> {
    let picked = |name: &str| match answers.get(name) {
        Some(FocusAnswer::Picked { key, p, .. }) if p.is_finite() => Some((key.as_str(), *p)),
        _ => None,
    };
    let way = picked("way")?;
    let stance = picked("stance")?;
    let speaker = picked("speaker")?;
    Some(Decided {
        fits,
        direction: (Way::parse(way.0)?, way.1),
        stance: (Stance::parse(stance.0)?, stance.1),
        speaker: (Speaker::parse(speaker.0)?, speaker.1),
    })
}

/// The version a passage's classification is kept under: the questions as worded, the lines, and
/// the caller's version of the prompts and the ontology.
pub fn focus_version(under: &str) -> String {
    let probe = Thing {
        node: Node {
            id: cc_graph::NodeId::of("EVENT", "x"),
            kind: "EVENT".into(),
            apex: "EVENT".into(),
            name: "x".into(),
            occurred_at: None,
            props: serde_json::Value::Null,
            date_inferred: false,
        },
        at: Some(0),
    };
    let pair = Pair {
        a: 0,
        b: 1,
        apart: 0,
        signal: false,
        timed: false,
    };
    let things = [probe.clone(), probe.clone()];
    let mut h = Sha256::new();
    for ask in standing_asks(&things, &[pair])
        .into_iter()
        .chain(link_asks(&probe, &probe, &[], false))
        .chain(link_asks(&probe, &probe, &[], true))
        .chain(claim_asks(&probe, &probe, "x"))
    {
        h.update(format!("{ask:?}").as_bytes());
    }
    h.update(STANDING_HEAD.as_bytes());
    for base in cc_graph::BASE_EDGES {
        h.update(gloss(base).unwrap_or("").as_bytes());
    }
    h.update(
        format!(
            "{LINK_AT}/{MAYBE_AT}/{}/{THINGS_A_PASSAGE_MOST}/{PAIRS_A_PASSAGE_MOST}/{READ_PAIRS_MOST}/{NEAR_CHARS}/s393",
            cc_graph::CAUSE_AT
        )
        .as_bytes(),
    );
    let mut d = hex::encode(h.finalize());
    d.truncate(12);
    format!("{under}:focus {d}")
}

/// The evidence for a claim from what was found in its passage (S376), the best scored first, then
/// the earliest. A span from Locate is widened to the sentence of the source it lies in, never past
/// the passage, and counts only when that sentence holds words of both ends: Locate asked about two
/// things often gives back one name, and a name alone states nothing. A span from a reading counts
/// only when it names both.
fn evidence_from(source: &str, found: &Located, a: &Thing, b: &Thing) -> Option<NewEvidence> {
    let mut best: Option<((u16, std::cmp::Reverse<usize>), NewEvidence)> = None;
    for f in &found.found {
        let (start, end, text) = if found.by == FoundBy::Locate {
            let Some((start, end)) =
                sentence_around(source, (found.start, found.end), f.start, f.end)
            else {
                continue;
            };
            match cc_ingest::slice_chars(source, start, end) {
                Some(t)
                    if holds_both(t, a, b)
                        && in_passage(source, (found.start, found.end), start, end, t) =>
                {
                    (start, end, t.to_string())
                }
                _ => continue,
            }
        } else if names_both(&f.text, a, b) {
            (f.start, f.end, f.text.clone())
        } else {
            continue;
        };
        let rank = (f.score.unwrap_or(0), std::cmp::Reverse(start));
        if best.as_ref().is_none_or(|(r, _)| rank > *r) {
            best = Some((
                rank,
                NewEvidence {
                    doc_id: found.doc_id.clone(),
                    start,
                    end,
                    snippet: text,
                },
            ));
        }
    }
    best.map(|(_, e)| e)
}

/// The evidence code finds for a claim with no span that holds it (S405): a sentence of the passage
/// that names both ends in full, as things found by code are named by their own words. The first
/// with a word that signals one thing acting on another, or else the first. Checked against the
/// source: the passage's own text there, never a copy.
fn sentence_naming_both(source: &str, chunk: &Chunk, a: &Thing, b: &Thing) -> Option<NewEvidence> {
    let chars: Vec<char> = chunk.text.chars().collect();
    let naming: Vec<(usize, usize, String)> = crate::found::sentences(&chars)
        .into_iter()
        .map(|(s, e)| (s, e, chars[s..e].iter().collect::<String>()))
        .filter(|(_, _, t)| names_both(t, a, b))
        .collect();
    let signalled = |t: &str| {
        let lower = t.to_lowercase();
        SIGNALS.iter().any(|w| lower.contains(w))
    };
    let (s, e, text) = naming
        .iter()
        .find(|(_, _, t)| signalled(t))
        .or(naming.first())?
        .clone();
    let (start, end) = (chunk.start + s, chunk.start + e);
    (cc_ingest::slice_chars(source, start, end) == Some(text.as_str())).then(|| NewEvidence {
        doc_id: chunk.doc_id.clone(),
        start,
        end,
        snippet: text,
    })
}

/// The sentence a span lies in, in characters of the source: from after the last end of a
/// sentence before it to the next end after it, its stop kept, never past the passage, and trimmed
/// of space. A full stop ends a sentence only before space and a word not in lower case, or at the
/// passage's end (S388), so "3.5", "e.g. the" and "U.S." do not; "!", "?", a new line and the
/// stops of scripts without spaces always do.
fn sentence_around(
    source: &str,
    passage: (usize, usize),
    start: usize,
    end: usize,
) -> Option<(usize, usize)> {
    let chars: Vec<char> = source
        .chars()
        .skip(passage.0)
        .take(passage.1.saturating_sub(passage.0))
        .collect();
    let (s, e) = (start.checked_sub(passage.0)?, end.checked_sub(passage.0)?);
    if s >= e || e > chars.len() {
        return None;
    }
    let ends = |i: usize| match chars[i] {
        '!' | '?' | '\n' | '\u{3002}' | '\u{FF01}' | '\u{FF1F}' => true,
        '.' => {
            let mut j = i + 1;
            while j < chars.len()
                && matches!(chars[j], '"' | '\'' | '\u{201D}' | '\u{2019}' | ')' | ']')
            {
                j += 1;
            }
            let spaced = j < chars.len() && chars[j].is_whitespace();
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            j == chars.len() || (spaced && !chars[j].is_lowercase())
        }
        _ => false,
    };
    let mut lo = s;
    while lo > 0 && !ends(lo - 1) {
        lo -= 1;
    }
    let mut hi = e;
    while hi < chars.len() && !ends(hi) {
        hi += 1;
    }
    if hi < chars.len() && chars[hi] != '\n' {
        hi += 1;
    }
    while lo < hi && chars[lo].is_whitespace() {
        lo += 1;
    }
    while hi > lo && chars[hi - 1].is_whitespace() {
        hi -= 1;
    }
    (lo < hi).then_some((passage.0 + lo, passage.0 + hi))
}

/// How a word of a name is looked for in a span.
enum Key {
    /// A word of four letters or more, or a figure of two digits or more, by its first five
    /// characters at a word's start, so "postponement" is found in "postpone".
    Starts(String),
    /// A shorter word as a whole word (S388): one with a figure in it ("5m"), and one written with
    /// a capital ("BP", "UN") in a name with no longer word.
    Whole(String),
    /// A word of a script written without spaces (S388), anywhere in a run of the span's text.
    Within(String),
}

/// Whether a word is of a script written without spaces between words (S388): Han, kana, Thai,
/// Lao, Khmer or Myanmar, where a name is found within a run of text, not as a word of it.
fn unspaced(word: &str) -> bool {
    word.chars().any(|c| {
        matches!(c as u32,
            0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF | 0x3040..=0x30FF
            | 0x31F0..=0x31FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
            | 0x20000..=0x3FFFF)
    })
}

/// The words of a text as written (S388): runs of letters and digits, a figure's decimal point or
/// thousands comma kept inside it, so "£2.5m" is one word, never "2" and "5m".
fn words_in(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(char::is_ascii_digit)
    };
    let mut out = Vec::new();
    let mut word = String::new();
    for (i, c) in chars.iter().enumerate() {
        let in_figure = matches!(c, '.' | ',') && digit(i.checked_sub(1)) && digit(Some(i + 1));
        if c.is_alphanumeric() || in_figure {
            word.push(*c);
        } else if !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// The words of a name that can be looked for in a span, each as a [`Key`]. A figure of one
/// character is none: it stands for too much.
fn name_keys(name: &str) -> Vec<Key> {
    let words = words_in(name);
    let long = |w: &str| {
        !unspaced(w)
            && (w.chars().count() >= 4 || (w.len() >= 2 && w.chars().all(|c| c.is_ascii_digit())))
    };
    let any_long = words.iter().any(|w| long(w));
    words
        .iter()
        .map(String::as_str)
        .filter_map(|w| {
            let lower = w.to_lowercase();
            if unspaced(w) {
                Some(Key::Within(lower))
            } else if long(w) {
                Some(Key::Starts(lower.chars().take(5).collect()))
            } else if w.chars().count() >= 2
                && (w.chars().any(char::is_numeric)
                    || (!any_long && w.chars().next().is_some_and(|c| !c.is_lowercase())))
            {
                Some(Key::Whole(lower))
            } else {
                None
            }
        })
        .collect()
}

/// Whether a span holds words of both ends (S376): a word of each end's name is in it, and two
/// words of it in all, so one name, or a word the two names share, is not enough. A place is a
/// word of the span, and where in it a word of a script without spaces was found.
pub fn holds_both(span: &str, a: &Thing, b: &Thing) -> bool {
    let words: Vec<String> = words_in(span).iter().map(|w| w.to_lowercase()).collect();
    let hits = |t: &Thing| -> BTreeSet<(usize, usize)> {
        let keys = name_keys(&t.node.name);
        let mut at = BTreeSet::new();
        for (i, w) in words.iter().enumerate() {
            for k in &keys {
                match k {
                    Key::Starts(k) if w.starts_with(k.as_str()) => {
                        at.insert((i, 0));
                    }
                    Key::Whole(k) if w == k => {
                        at.insert((i, 0));
                    }
                    Key::Within(k) => at.extend(w.match_indices(k.as_str()).map(|(o, _)| (i, o))),
                    _ => {}
                }
            }
        }
        at
    };
    let (ha, hb) = (hits(a), hits(b));
    !ha.is_empty() && !hb.is_empty() && ha.union(&hb).count() >= 2
}

/// A reading's span stands in for Locate only when it names both ends: what the reading wrote for
/// the passage is every span of it, whatever was asked.
fn names_both(span: &str, a: &Thing, b: &Thing) -> bool {
    let s = span.to_lowercase();
    s.contains(&a.node.name.to_lowercase()) && s.contains(&b.node.name.to_lowercase())
}

/// Who is asked, and how much.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FocusBy<'a> {
    /// The decision model, for the record.
    pub model: &'a str,
    /// The version of the prompts and the ontology the caller asks under.
    pub under: &'a str,
    /// Whether pairs are asked for causes too, as they were before System One was asked what led to
    /// what of every statement (S426). Not where the causes step runs ([`crate::causes`]): then this
    /// step links who, when and where, and two happenings are a pair only where a word of time
    /// stands between them.
    pub causes: bool,
    /// Only these documents' passages are looked at when set: a reading in depth at question time
    /// looks at the documents it reads, never the folder (arc F1).
    pub only: Option<&'a BTreeSet<String>>,
}

/// The passages of the documents still in their folders, by id, and each as the step names it.
type Standing = (BTreeMap<String, Chunk>, BTreeSet<(String, String)>);

fn standing(store: &ProjectStore) -> Result<Standing, ExtractError> {
    let mut by_id: BTreeMap<String, Chunk> = BTreeMap::new();
    let mut standing = BTreeSet::new();
    for doc in cc_ingest::documents(store)? {
        // A document gone from its folder keeps its text and answers nothing (S137): what was kept
        // from its passages goes, and nothing more is asked of them.
        if doc.state == cc_ingest::DocState::Missing {
            continue;
        }
        // The causes step keeps its claims in the same tables, by stretch of a document (S426).
        for item in crate::causes::items_of(store, &doc.id)? {
            standing.insert((doc.id.clone(), item));
        }
        for c in cc_ingest::chunks(store, &doc.id)? {
            standing.insert((c.doc_id.clone(), passage_item(&c.text)));
            by_id.insert(c.id.clone(), c);
        }
    }
    Ok((by_id, standing))
}

/// Drops what the step keeps for passages no longer in the project's evidence, and says how many
/// rows went. Code alone: a map in which the step does not run, with System One first switched off
/// or no decision model answering, still calls it, so the list of classified links never shows a
/// link the graph has taken back.
pub fn tidy(store: &ProjectStore) -> Result<usize, ExtractError> {
    let (_, standing) = standing(store)?;
    let props = Proposals::open(store)?;
    let (gone, released) = props.keep_only(&standing, &crate::step::reading_parts(store)?)?;
    crate::step::read_again(store, &released)?;
    let (_, again) = props.hold_denied()?;
    crate::step::read_again(store, &again)?;
    Ok(gone)
}

/// Holds what a denial kept stands against (S382): a link a reading wrote since, or one between
/// names joined as the same since; and lets go of what none stands against now, as a join undone
/// leaves it, its passage asked again or its reading's part read again at the next map. Code alone,
/// run as a map's joining ends. Says how many ties were held.
pub fn hold_denied(store: &ProjectStore) -> Result<usize, ExtractError> {
    let (held, again) = Proposals::open(store)?.hold_denied()?;
    crate::step::read_again(store, &again)?;
    Ok(held)
}

/// Writes again each cause the person said yes to (S428) whose words an edit of its document moved;
/// one whose words are gone stays out of the map, its answer kept. Code alone, run as a map ends.
pub fn stand_answers(store: &ProjectStore) -> Result<usize, ExtractError> {
    let here: BTreeSet<String> = cc_ingest::documents(store)?
        .into_iter()
        .map(|d| d.id)
        .collect();
    Ok(Proposals::open(store)?.write_answers(|doc, words| {
        let text = here
            .contains(doc)
            .then(|| cc_ingest::parsed(store, doc).ok().flatten())??
            .text;
        text.find(words).map(|b| text[..b].chars().count())
    })?)
}

/// The passages worth looking at, best first: those whose card says a relationship is likely.
/// First drops what is kept for passages no longer in the project's evidence.
fn queue(
    store: &ProjectStore,
    props: &Proposals<'_>,
    only: Option<&BTreeSet<String>>,
) -> Result<Vec<(Chunk, SkimCard, String)>, ExtractError> {
    let (by_id, standing) = standing(store)?;
    let (_, released) = props.keep_only(&standing, &crate::step::reading_parts(store)?)?;
    crate::step::read_again(store, &released)?;
    // What a reading wrote since a denial was kept is held before any passage is asked, and what no
    // denial holds now is let go (S382).
    let (_, again) = props.hold_denied()?;
    crate::step::read_again(store, &again)?;
    let mut out = Vec::new();
    for card in cards(store, None)? {
        let Some(chunk) = by_id
            .get(&card.chunk_id)
            .filter(|c| likely(&card) && only.is_none_or(|o| o.contains(&c.doc_id)))
        else {
            continue;
        };
        let item = passage_item(&chunk.text);
        out.push((chunk.clone(), card, item));
    }
    out.sort_by(|a, b| {
        (b.1.causal, b.1.importance)
            .cmp(&(a.1.causal, a.1.importance))
            .then_with(|| a.0.id.cmp(&b.0.id))
    });
    Ok(out)
}

/// Whether a passage's card says a relationship is likely: what the step looks at, and what the
/// chat model may be left to read where code found too little (S406).
pub fn likely(card: &SkimCard) -> bool {
    card.causal >= SURE_AT || card.unnamed >= SURE_AT || card.topics.values().any(|t| *t >= SURE_AT)
}

/// The parts that hold up the links classified from a document's passages, for those whose text is
/// among `passages`: handed to the graph beside the readings' own parts.
pub fn standing_parts(
    store: &ProjectStore,
    doc_id: &str,
    passages: &[Chunk],
) -> Result<Vec<String>, ExtractError> {
    let mut items: BTreeSet<String> = passages.iter().map(|c| passage_item(&c.text)).collect();
    items.extend(crate::causes::items_of(store, doc_id)?);
    let props = Proposals::open(store)?;
    let mut parts = props.standing_parts(doc_id, &items)?;
    // A cause the person said yes to (S428) stands while its words do.
    if let Some(p) = cc_ingest::parsed(store, doc_id)? {
        parts.extend(props.person_parts(doc_id, &p.text)?);
    }
    Ok(parts)
}

enum Passage {
    Done(String),
    /// The pass cannot go on: the decision model is away, or the categories moved.
    End(String),
    Failed,
    /// The request got no answer at all (S445): a try of the passage's own only where the decision
    /// model answered something else in the same map.
    Silent,
}

/// What code finds to ask of one passage, before any model is asked.
struct Candidates {
    things: Vec<Thing>,
    /// Each pair with the links to ask of it, then the links a reading of another document wrote
    /// between the two, or between names joined to them as the same, to ask again only how the
    /// passage puts them once it first answers that it states or denies a relationship of the two,
    /// sure at [`MAYBE_AT`] (S382): answered none or thin, they are not asked.
    asked: Vec<(Pair, Vec<Offered>, Vec<Offered>)>,
    /// Pairs the passage's cap left out.
    left: usize,
    /// What the passage's classification is kept under: the questions as worded, and each pair
    /// with every link its kinds allow. A passage is asked about again only when this changes: a
    /// new category its pairs could carry, or a thing newly known that it names (S368).
    key: String,
}

fn candidates(
    graph: &Graph<'_>,
    frozen: &Frozen,
    definitions: &BTreeMap<String, String>,
    (chunk, card): (&Chunk, &SkimCard),
    (worded, causes): (&str, bool),
) -> Result<Candidates, ExtractError> {
    let things = things_in(graph, chunk)?;
    let mut ranked = ranked_pairs(&chunk.text, &things);
    if !causes {
        // Two happenings with no word of time between them: the causes step has asked of them. A
        // pair a reading of another document linked is still asked how this passage puts it.
        let mut asked = Vec::new();
        for p in ranked {
            let (a, b) = (&things[p.a], &things[p.b]);
            if !(happening(a) && happening(b))
                || p.timed
                || !graph
                    .read_links_between(&a.node.id, &b.node.id, &chunk.doc_id)?
                    .is_empty()
            {
                asked.push(p);
            }
        }
        ranked = asked;
    }
    let not_a_cause =
        |o: &Offered| causes || Family::of_link(&frozen.ontology, &o.link) != Some(Family::Causal);
    let pairs = past_the_cap(&ranked, |p| {
        let (a, b) = (&things[p.a].node.id, &things[p.b].node.id);
        Ok(!graph.read_links_between(a, b, &chunk.doc_id)?.is_empty())
    })?;
    let left = ranked.len() - pairs.len();
    let mut h = Sha256::new();
    h.update(worded.as_bytes());
    let mut asked = Vec::new();
    for (p, only_read) in pairs {
        let (a, b) = (&things[p.a].node, &things[p.b].node);
        // A link only this step's classifications wrote is asked about all the same: another
        // passage may bear it out with its own evidence, or deny it.
        let linked: BTreeSet<String> = graph
            .links_between(&a.id, &b.id, Some(cc_graph::FOCUS_PARTS))?
            .into_iter()
            .map(|(kind, _)| kind)
            .collect();
        if linked.contains("SAME_AS") {
            continue;
        }
        let kinds = (a.kind.as_str(), b.kind.as_str());
        let mut every = links_for(frozen, definitions, kinds, &BTreeSet::new(), Some(card));
        every.retain(not_a_cause);
        h.update(format!("{}|{}|{every:?}\n", a.id.as_str(), b.id.as_str()).as_bytes());
        // What a reading of another document wrote between the two, or between names joined to
        // them as the same, is not offered again; the passage is asked how it puts it (S382).
        let read: Vec<String> = graph
            .read_links_between(&a.id, &b.id, &chunk.doc_id)?
            .into_iter()
            .filter(|t| {
                let base = frozen.ontology.edge_base(t).unwrap_or(t);
                !NEVER_CLASSIFIED.contains(&base)
            })
            .collect();
        if !read.is_empty() {
            h.update(format!("read {}|{}|{read:?}\n", a.id.as_str(), b.id.as_str()).as_bytes());
        }
        let mut not_again = linked;
        not_again.extend(read.iter().cloned());
        let mut offered = match only_read {
            true => Vec::new(),
            false => links_for(frozen, definitions, kinds, &not_again, Some(card)),
        };
        offered.retain(not_a_cause);
        let decided =
            |o: &Offered| frozen.ontology.edge_base(&o.link).unwrap_or(&o.link) == "DECIDED";
        if offered.iter().any(decided) && decision_names_it(graph, &things, a, b)? {
            offered.retain(|o| !decided(o));
            h.update(format!("not decided {}|{}\n", a.id.as_str(), b.id.as_str()).as_bytes());
        }
        let recheck: Vec<Offered> = read
            .into_iter()
            .map(|link| {
                let base = frozen
                    .ontology
                    .edge_base(&link)
                    .unwrap_or(&link)
                    .to_string();
                Offered {
                    says: gloss(&base).map(str::to_string).unwrap_or_else(|| {
                        format!("{}:", link.to_lowercase().replace(['_', '.'], " "))
                    }),
                    link,
                }
            })
            .collect();
        if !offered.is_empty() || !recheck.is_empty() {
            asked.push((p, offered, recheck));
        }
    }
    let mut key = hex::encode(h.finalize());
    key.truncate(16);
    Ok(Candidates {
        things,
        asked,
        left,
        key,
    })
}

/// Whether `name`'s words stand together, whole and in lower case, among more of `within`'s.
fn named_within(name: &str, within: &str) -> bool {
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let (n, w) = (words(name), words(within));
    !n.is_empty() && n.len() < w.len() && w.windows(n.len()).any(|x| x == n.as_slice())
}

/// Whether "decided" between `a` and `b` would name what a decision is about, not the decision
/// (S393): the map already says one of them made a decision the passage names, a happening whose
/// name holds the other's whole. "Helen Okafor decided on 24 February to postpone the opening of
/// the spring exhibition", where she decided the postponement, is not asked of the exhibition.
fn decision_names_it(
    graph: &Graph<'_>,
    things: &[Thing],
    a: &Node,
    b: &Node,
) -> Result<bool, ExtractError> {
    for (who, what) in [(a, b), (b, a)] {
        for t in things {
            let n = &t.node;
            if n.id == a.id
                || n.id == b.id
                || !cc_graph::HAPPENINGS.contains(&n.apex.as_str())
                || !named_within(&what.name, &n.name)
            {
                continue;
            }
            if graph.decided(&who.id, &n.id)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Looks at up to [`PASSAGES_A_MAP_MOST`] passages (S366). `decide` is asked one request at a
/// time, with the passage's own text as its state; `locate`, where a host serves it, finds each
/// link's evidence. No store transaction is open while either is awaited: each write is a
/// transaction of its own, made once the answers are in (S368).
pub async fn focus(
    store: &ProjectStore,
    shared: &Ontology,
    by: FocusBy<'_>,
    decide: impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
    locate: Option<impl AsyncFn(&str, &str) -> Result<LocateSaid, Entry>>,
    stop: &dyn Fn() -> bool,
) -> Result<FocusReport, ExtractError> {
    let props = Proposals::open(store)?;
    let cats = Categories::open(store)?;
    let frozen = cats.freeze(shared)?;
    let worded = focus_version(by.under);
    let definitions: BTreeMap<String, String> = cats
        .list()?
        .into_iter()
        .filter(|c| c.state.in_force())
        .map(|c| (c.name, c.definition))
        .collect();
    let graph = Graph::with_ontology(store, frozen.ontology.clone())?;
    let mut report = FocusReport::default();
    let mut why: BTreeMap<&'static str, usize> = BTreeMap::new();
    let of = |chunk: &Chunk, card: &SkimCard| {
        candidates(
            &graph,
            &frozen,
            &definitions,
            (chunk, card),
            (&worded, by.causes),
        )
    };
    let no_pairs = |chunk: &Chunk, item: &str, by: &ClaimBy<'_>| -> Result<(), ExtractError> {
        let outcome = "no two things to ask about";
        let released = props.done(&chunk.doc_id, item, by, outcome, &BTreeSet::new())?;
        crate::step::read_again(store, &released)?;
        Ok(())
    };
    let mut looks = Vec::new();
    for (chunk, card, item) in queue(store, &props, by.only)? {
        let found = of(&chunk, &card)?;
        if props.focused(&chunk.doc_id, &item, &found.key)?
            || props.attempts(&chunk.doc_id, &item, &found.key)? >= TRIES_MOST
        {
            continue;
        }
        let claim_by = ClaimBy {
            model: by.model,
            version: &found.key,
        };
        if found.asked.is_empty() {
            // Nothing to ask: settled in code, and no part of what a map may look at.
            report.no_pairs += 1;
            no_pairs(&chunk, &item, &claim_by)?;
            continue;
        }
        if report.ended.is_some() || looks.len() >= PASSAGES_A_MAP_MOST {
            report.left += 1;
            continue;
        }
        if stop() {
            report.ended = Some("the map was stopped".into());
            report.left += 1;
            continue;
        }
        looks.push((chunk, card, item, found));
    }
    // Asked side by side a few at a time, and each few written in order once all its answers are
    // in. Writing one may ask again (a passage whose question an earlier one changed) or look up a
    // link's words, and those requests wait for a place on the same host's queue: awaited while
    // other answers were left unread, they could wait for ever behind the places those held.
    let (decide, ontology) = (&decide, &frozen.ontology);
    let mut left = looks.len();
    // The passages whose request failed in this map: counted as tried at its end, and not where the
    // decision model then stopped answering, as that is the likely reason the last ones failed.
    let mut failed_now: Vec<(&Chunk, &str, String)> = Vec::new();
    let mut away = false;
    // The passages whose request got no answer at all, and whether the decision model answered
    // anything in this map (S445): with nothing answered it is an outage, and no passage's try.
    let mut silent_now: Vec<(&Chunk, &str, String)> = Vec::new();
    let mut heard = false;
    'looks: for few in looks.chunks(SIDE_BY_SIDE) {
        let answers = futures_util::future::join_all(
            few.iter()
                .map(|l| async move { (l, ask(&l.0.text, &l.3, ontology, decide).await) }),
        )
        .await;
        for ((chunk, card, item, found), said) in answers {
            left -= 1;
            // What the passages before it wrote may have changed what is asked of this one: it is
            // then asked as it now stands.
            let now = of(chunk, card)?;
            let (found, said) = match now.key == found.key {
                true => (found, said),
                false if now.asked.is_empty() => (&now, Err(Passage::Failed)),
                false => (&now, ask(&chunk.text, &now, ontology, decide).await),
            };
            let claim_by = ClaimBy {
                model: by.model,
                version: &found.key,
            };
            if found.asked.is_empty() {
                report.no_pairs += 1;
                no_pairs(chunk, item, &claim_by)?;
                continue;
            }
            report.pairs_left += found.left;
            // The keys this look's claims are kept under: what an earlier look kept besides goes.
            let mut kept = BTreeSet::new();
            heard |= matches!(said, Ok(_) | Err(Passage::Done(_)));
            let one = match said {
                Ok(said) => {
                    passage(
                        store,
                        &frozen,
                        (chunk, item),
                        (found, &said),
                        claim_by,
                        locate.as_ref(),
                        (&mut report, &mut why, &mut kept),
                    )
                    .await?
                }
                Err(instead) => {
                    away = matches!(instead, Passage::End(_));
                    instead
                }
            };
            match one {
                // Finished as the map was being stopped, a passage waits too: a request for a
                // link's words that the Stop ended leaves the link without them, and kept so it
                // would be held for want of evidence and never looked at again (S443).
                Passage::Done(_) if stop() => {
                    report.ended = Some("the map was stopped".into());
                    report.left += 1;
                }
                Passage::Done(outcome) => {
                    report.passages += 1;
                    let released = props.done(&chunk.doc_id, item, &claim_by, &outcome, &kept)?;
                    crate::step::read_again(store, &released)?;
                }
                // A request a Stop ended is no failure: the passage waits, and is not counted as
                // tried.
                Passage::Failed | Passage::Silent if stop() => {
                    report.ended = Some("the map was stopped".into());
                    report.left += 1;
                }
                Passage::Failed => {
                    report.failed += 1;
                    failed_now.push((chunk, item, found.key.clone()));
                }
                Passage::Silent => {
                    report.failed += 1;
                    silent_now.push((chunk, item, found.key.clone()));
                }
                Passage::End(words) => {
                    report.ended = Some(words);
                    report.left += 1;
                }
            }
            // Ended: those still being asked about are given up, and wait for the next map.
            if report.ended.is_some() {
                report.left += left;
                break 'looks;
            }
        }
    }
    // Unanswered while the decision model answered others, a passage's request is a try of its own;
    // with nothing answered it waits for the next map, as tried as it was.
    match heard {
        true => failed_now.append(&mut silent_now),
        false => {
            report.left += silent_now.len();
            report.failed -= silent_now.len();
            if !silent_now.is_empty() && report.ended.is_none() {
                report.ended = Some(
                    "the decision model did not answer, and nothing is handed to the chat model in its place"
                        .to_string(),
                );
            }
        }
    }
    if away {
        report.left += failed_now.len();
        report.failed -= failed_now.len();
        failed_now.clear();
    }
    for (chunk, item, key) in failed_now {
        let claim_by = ClaimBy {
            model: by.model,
            version: &key,
        };
        props.tried(&chunk.doc_id, item, &claim_by)?;
        // Its last try failed (S385): what its tries wrote is taken back, never left as if the
        // passage had been read.
        if props.attempts(&chunk.doc_id, item, &key)? >= TRIES_MOST {
            let released = props.gave_up(&chunk.doc_id, item, &claim_by)?;
            crate::step::read_again(store, &released)?;
        }
    }
    let mut held: Vec<(String, usize)> = why.into_iter().map(|(w, n)| (w.to_string(), n)).collect();
    held.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    report.held_why = held;
    Ok(report)
}

/// The most questions of one request: what the app asks at once.
const ASKS_A_REQUEST: usize = 64;
/// What stands between the name of what a question is of and its own, where many are asked together.
const OF: &str = "__";

/// Puts several sets of questions about one `state` together, as few requests as they need, and gives
/// each set's answers under its own name. None where the state is longer than the model reads.
async fn together(
    decide: &impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
    state: &str,
    sets: Vec<(String, Vec<FocusAsk>)>,
) -> Result<Option<BTreeMap<String, BTreeMap<String, FocusAnswer>>>, Entry> {
    let mut out: BTreeMap<String, BTreeMap<String, FocusAnswer>> = BTreeMap::new();
    let mut all = Vec::new();
    for (of, asks) in sets {
        out.entry(of.clone()).or_default();
        all.extend(asks.into_iter().map(|a| FocusAsk {
            name: format!("{of}{OF}{}", a.name),
            ..a
        }));
    }
    for some in all.chunks(ASKS_A_REQUEST) {
        match Box::pin(decide(state, some)).await? {
            FocusSaid::TooLong => return Ok(None),
            FocusSaid::Answers(answers) => {
                for (name, answer) in answers {
                    if let Some((of, own)) = name.split_once(OF) {
                        out.entry(of.to_string())
                            .or_default()
                            .insert(own.to_string(), answer);
                    }
                }
            }
        }
    }
    Ok(Some(out))
}

/// What the decision model said of a passage's pairs: whether each is stated, and what was then asked
/// of it, by the pair's place.
struct Said {
    first: BTreeMap<String, FocusAnswer>,
    then: BTreeMap<String, BTreeMap<String, FocusAnswer>>,
}

/// Asks everything asked of a passage's pairs, writing nothing: whether each is stated, which link it
/// is, and the link's way, stance and speaker. How the look ends instead, where it cannot be asked.
async fn ask(
    text: &str,
    found: &Candidates,
    o: &Ontology,
    decide: &impl AsyncFn(&str, &[FocusAsk]) -> Result<FocusSaid, Entry>,
) -> Result<Said, Passage> {
    let (things, asked) = (&found.things, &found.asked);
    let unanswered = |e: &Entry| {
        if let Some(words) = crate::asking_ends(e) {
            return Passage::End(words);
        }
        match cc_catalogue::gave_no_answer(e.problem) {
            true => Passage::Silent,
            false => Passage::Failed,
        }
    };
    let only: Vec<Pair> = asked.iter().map(|(p, _, _)| *p).collect();
    let mut standing = standing_asks(things, &only);
    let state = said_once(text, STANDING_HEAD, &mut standing);
    let first = match Box::pin(decide(&state, &standing)).await {
        Ok(FocusSaid::Answers(a)) => a,
        Ok(FocusSaid::TooLong) => {
            return Err(Passage::Done("longer than the decision model reads".into()));
        }
        Err(e) => return Err(unanswered(&e)),
    };
    // What is asked next of each pair the passage states or denies something of goes with the rest of
    // its passage's (S427): the state is the same, and a request costs its sending whatever it holds.
    let says_so = |i: usize| match first.get(&format!("pair_{i}")) {
        Some(FocusAnswer::Picked { key, p, .. }) if *p >= MAYBE_AT => match key.as_str() {
            "stated" => Some(false),
            "denied" => Some(true),
            _ => None,
        },
        _ => None,
    };
    let mut next = Vec::new();
    for (i, (p, offered, recheck)) in asked.iter().enumerate() {
        let Some(denied) = says_so(i) else { continue };
        let (a, b) = (&things[p.a], &things[p.b]);
        for (n, r) in recheck.iter().enumerate() {
            next.push((format!("{i}r{n}"), claim_asks(a, b, &r.says)));
        }
        if !offered.is_empty() {
            next.push((i.to_string(), link_asks(a, b, offered, denied)));
        }
    }
    let mut said = match together(decide, text, next).await {
        Ok(Some(x)) => x,
        Ok(None) => {
            return Err(Passage::Done("longer than the decision model reads".into()));
        }
        Err(e) => return Err(unanswered(&e)),
    };
    // Then, only where a link was chosen: its way, stance and speaker, asked of it.
    let mut next = Vec::new();
    for (i, (p, offered, _)) in asked.iter().enumerate() {
        let Some(second) = said.get(&i.to_string()) else {
            continue;
        };
        if let Some(Chosen::Link { at, .. }) = chosen(o, offered, second) {
            let (a, b) = (&things[p.a], &things[p.b]);
            next.push((i.to_string(), claim_asks(a, b, &offered[at].says)));
        }
    }
    match together(decide, text, next).await {
        Ok(Some(x)) => {
            for (of, answers) in x {
                said.entry(of).or_default().extend(answers);
            }
        }
        Ok(None) => {
            return Err(Passage::Done("longer than the decision model reads".into()));
        }
        Err(e) => return Err(unanswered(&e)),
    }
    Ok(Said { first, then: said })
}

async fn passage(
    store: &ProjectStore,
    frozen: &Frozen,
    (chunk, item): (&Chunk, &str),
    (found, Said { first, then: said }): (&Candidates, &Said),
    by: ClaimBy<'_>,
    locate: Option<&impl AsyncFn(&str, &str) -> Result<LocateSaid, Entry>>,
    (report, why, kept): (
        &mut FocusReport,
        &mut BTreeMap<&'static str, usize>,
        &mut BTreeSet<String>,
    ),
) -> Result<Passage, ExtractError> {
    let o = &frozen.ontology;
    let props = Proposals::open(store)?;
    let (things, asked) = (&found.things, &found.asked);
    report.pairs += asked.len();
    let (mut written, mut held) = (0, 0);
    for (i, (p, offered, recheck)) in asked.iter().enumerate() {
        let Some(FocusAnswer::Picked { key, p: sure, .. }) = first.get(&format!("pair_{i}")) else {
            return Ok(Passage::Failed);
        };
        match key.as_str() {
            "none" => {
                report.no_relation += 1;
                continue;
            }
            "stated" | "denied" if *sure >= MAYBE_AT => {}
            _ => {
                report.not_enough += 1;
                continue;
            }
        }
        let (a, b) = (&things[p.a], &things[p.b]);
        // A relationship stated or denied where a reading wrote one (S382): how the passage puts
        // that link is asked, and nothing else of it. A passage that tells a claim to correct it, as
        // "the newsletter said Rupert Vane postponed it; that is not right" does, is as likely to be
        // answered stated as denied. A denial or a dispute is kept, and holds the reading's link when
        // sure enough; anything else changes nothing.
        for (n, r) in recheck.iter().enumerate() {
            let Some(decided) = said
                .get(&format!("{i}r{n}"))
                .and_then(|said| decided_of(*sure, said))
            else {
                return Ok(Passage::Failed);
            };
            if !matches!(decided.stance.0, Stance::Denied | Stance::Disputed) {
                continue;
            }
            let claim = Claim {
                pair: (&a.node.id, &b.node.id),
                link: &r.link,
                decided,
                doc_id: &chunk.doc_id,
                item,
                evidence: None,
            };
            match props.offer_keyed(frozen, &claim, &by) {
                Ok((Kept::Held(w), key)) => {
                    kept.insert(key);
                    held += 1;
                    report.held += 1;
                    report.denied_read += 1;
                    *why.entry(w.words()).or_default() += 1;
                }
                Ok((Kept::Written, key)) => {
                    kept.insert(key);
                }
                Err(GraphError::CategoriesMoved) => {
                    return Ok(Passage::End(
                        "the project's categories changed while it ran, so the rest wait".into(),
                    ));
                }
                Err(e) => return Err(e.into()),
            }
        }
        if offered.is_empty() {
            continue;
        }
        let Some(second) = said.get(&i.to_string()) else {
            return Ok(Passage::Failed);
        };
        let claims = match sort(o, offered, second) {
            None => return Ok(Passage::Failed),
            Some(Sorted::NotEnough) => {
                report.not_enough += 1;
                continue;
            }
            Some(Sorted::Unknown) => {
                // Never forced into the nearest name: the passage waits for a new category.
                report.unknown += 1;
                Categories::open(store)?.note(
                    &Unknown {
                        doc_id: chunk.doc_id.clone(),
                        item: item.to_string(),
                        chunk_id: chunk.id.clone(),
                        start: chunk.start,
                        end: chunk.end,
                        reason: format!(
                            "\"{}\" and \"{}\" are related in a way no link type names",
                            a.node.name, b.node.name
                        ),
                        attempts: 0,
                        last_attempt: None,
                        settled: None,
                    },
                    Unfit::UnknownType,
                )?;
                continue;
            }
            Some(Sorted::Claims(c)) => c,
        };
        for (link, decided) in claims {
            // Evidence is looked for only where everything else would pass.
            let ground = Ground {
                link: &link,
                kinds: (&a.node.kind, &b.node.kind),
                has_evidence: true,
                disputed_elsewhere: false,
            };
            let evidence = if matches!(policy(o, &ground, &decided), Verdict::Write { .. }) {
                let says = offered
                    .iter()
                    .find(|l| l.link == link)
                    .map_or("is related to", |l| l.says.as_str());
                let what = format!(
                    "The words that say \"{}\" and \"{}\" are related: that one {} the other.",
                    a.node.name, b.node.name, says
                );
                let found = evidence_in(store, o, &chunk.id, &what, locate).await?;
                let source = cc_ingest::parsed(store, &found.doc_id)?
                    .map(|p| p.text)
                    .unwrap_or_default();
                // Where no span Locate or a reading gave holds both, the one sentence of the
                // passage that names both in full, found by code (S405).
                evidence_from(&source, &found, a, b)
                    .or_else(|| sentence_naming_both(&source, chunk, a, b))
            } else {
                None
            };
            let claim = Claim {
                pair: (&a.node.id, &b.node.id),
                link: &link,
                decided,
                doc_id: &chunk.doc_id,
                item,
                evidence,
            };
            let offered = props.offer_keyed(frozen, &claim, &by).map(|(k, key)| {
                kept.insert(key);
                k
            });
            match offered {
                Ok(Kept::Written) => {
                    written += 1;
                    report.written += 1;
                    if link.starts_with(PROJECT_PREFIX) {
                        report.sorted += 1;
                    }
                }
                Ok(Kept::Held(w)) => {
                    held += 1;
                    report.held += 1;
                    *why.entry(w.words()).or_default() += 1;
                }
                Err(GraphError::CategoriesMoved) => {
                    return Ok(Passage::End(
                        "the project's categories changed while it ran, so the rest wait".into(),
                    ));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(Passage::Done(format!(
        "{} asked, {written} written, {held} held",
        plural(asked.len(), "pair", "pairs")
    )))
}

#[cfg(test)]
mod tests;
