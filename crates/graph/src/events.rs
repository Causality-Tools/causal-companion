//! The same event told by several documents: candidate pairs found by rule (similar names, close dates,
//! shared neighbours such as the same decider or cause), each put to a yes-or-no judge the caller passes
//! in — a local System One decision model first (ADR 0054), or a chat model. Above the confidence line
//! the pair is joined by `SAME_AS` with both sources as evidence; below it the pair is listed as unsure
//! for the person. Every judgement is remembered with the version of the rule that made it, so a
//! second pass under the same rule asks nothing again, and an undone link is never made again. Under
//! another version every pair is judged again, and a join the judging made that the new rule no longer
//! makes is taken out (S142): each such join is asked on its own, its two sides as they stand without
//! any join still waiting for its new answer. Never across kinds: only events are paired.

use crate::identity::{canonical_in, class_in, undone_reason};
use crate::{
    EvidenceOf, Graph, NewEdge, NewEvidence, Node, NodeId, Reason, Result, SameAs, node_from,
    normalise,
};
use cc_catalogue::Entry;
use cc_store::{Tx, Val};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// The question each pair is put, worded for a System One yes-or-no (`noul`) and readable by a chat
/// model. The state it is asked about is "A: … B: …" with the two summaries.
pub const EVENT_QUESTION: &str = "A and B each describe an event from the project's documents. Do they \
describe the same real event: one occurrence, told twice? Answer yes only if they are the same \
occurrence, not two similar or related events. A meeting and a decision taken at it are different \
events, and so are an event and its cause or its outcome.";

/// What System One is told beside a page of events: when two of them are one.
const SAME_EVENT: &str = "Two entries are the same event only if both tell of one occurrence, told \
twice. Two similar or related events are different. A meeting and a decision taken at it are different \
events, and so are an event and its cause or its outcome.";

/// The question of one pair of a page, by the two events' numbers on it. Their names are not said
/// again: with them it joined 17 of 21 pairs, by number alone all 21, as when asked one at a time.
fn same_question(a: usize, b: usize) -> String {
    format!("Are [{a}] and [{b}] the same real event: one occurrence, told twice?")
}

/// The most pairs one page asks about, the questions one request to the decision model holds.
pub const PAIRS_A_PAGE: usize = 64;

/// The most characters of summaries one page holds, unless its one pair alone is longer.
const PAGE_MOST: usize = 12_000;

/// Pairs of events asked about together (S427): each event told once, numbered, and a question a
/// pair. A request costs much the same whatever it holds, so a map waits for a few, not one a pair.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PairsPage {
    pub state: String,
    /// Each question's name and its words, in the order of the pairs.
    pub asks: Vec<(String, String)>,
}

/// The page that asks about the first of `pairs`, as many of them as it holds.
fn page_of(pairs: &[&EventPair]) -> PairsPage {
    let mut told: Vec<(&str, &str)> = Vec::new();
    let mut asks = Vec::new();
    let mut held = 0;
    for p in pairs.iter().take(PAIRS_A_PAGE) {
        let sides = [(p.a.as_str(), &p.a_summary), (p.b.as_str(), &p.b_summary)];
        let new: Vec<_> = sides
            .iter()
            .map(|(id, summary)| (*id, summary.as_str()))
            .filter(|side| !told.contains(side))
            .collect();
        let more: usize = new.iter().map(|(_, s)| s.chars().count()).sum();
        if !asks.is_empty() && held + more > PAGE_MOST {
            break;
        }
        held += more;
        told.extend(new);
        let number = |(id, summary): (&str, &String)| {
            1 + told
                .iter()
                .position(|t| *t == (id, summary.as_str()))
                .unwrap_or_default()
        };
        asks.push((
            format!("same_{:03}", asks.len()),
            same_question(number(sides[0]), number(sides[1])),
        ));
    }
    let events: String = told
        .iter()
        .enumerate()
        .map(|(i, (_, summary))| format!("[{}] {summary}\n\n", i + 1))
        .collect();
    let state = format!("Events told of in the project's documents:\n\n{events}{SAME_EVENT}");
    PairsPage { state, asks }
}

/// What a judge is asked about, from the two summaries [`EventPair`] gives it: the two events' names,
/// each summary's quoted start, so a pair keeps one subject however its sides are described (S394).
pub fn judged_pair(a: &str, b: &str) -> String {
    let name = |summary: &str| {
        summary
            .strip_prefix('"')
            .and_then(|rest| rest.split_once("\"."))
            .map_or(summary, |(name, _)| name)
            .to_string()
    };
    format!("{}\n{}", name(a), name(b))
}

/// The confidence a "same" judgement needs before the pair is joined.
pub const DEFAULT_LINE: f64 = 0.8;

/// At or above this, System One's "different" stands and the chat model is not asked (S138, an
/// `assumption`, not yet calibrated on pplx-decider-flash).
pub const DIFFERENT_LINE: f64 = 0.6;

/// The version of the joining rule, kept by judge with each pair it judged (S142, S396): System
/// One's part is its model and the question; the chat model's, its instructions, the question and the
/// line System One's "different" stands at, which decides when it is asked. A pair is judged again
/// only when the part of the judge that judged it changes. The line a "same" needs is in neither: a
/// new one re-reads the kept judgements, asking nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JoiningRule {
    pub system_one: String,
    pub chat: String,
}

impl JoiningRule {
    /// The part a pair decided by `by` was judged under.
    fn part(&self, by: &DecidedBy) -> &str {
        match by {
            DecidedBy::ChatModel { .. } => &self.chat,
            DecidedBy::SystemOne | DecidedBy::Judge => &self.system_one,
        }
    }

    /// Both parts, for a query's `IN (?, ?)`.
    fn parts(&self) -> [Val; 2] {
        [self.system_one.as_str().into(), self.chat.as_str().into()]
    }
}

/// One judge's rule, both parts the same: what [`Graph::join_events`] judges under.
impl From<&str> for JoiningRule {
    fn from(rule: &str) -> Self {
        Self {
            system_one: rule.to_string(),
            chat: rule.to_string(),
        }
    }
}

impl From<String> for JoiningRule {
    fn from(rule: String) -> Self {
        Self::from(rule.as_str())
    }
}

/// The joining rule for System One `system_one` and the chat model's instructions.
pub fn joining_rule(system_one: &str, chat_instructions: &str) -> JoiningRule {
    let digest = |text: &str| {
        let mut d = hex::encode(Sha256::digest(text.as_bytes()));
        d.truncate(12);
        d
    };
    let question = digest(EVENT_QUESTION);
    // System One reads a page of pairs, in its own words.
    let paged = digest(&format!("{SAME_EVENT}\n{}", same_question(1, 2)));
    JoiningRule {
        system_one: format!("System One {system_one}, question {paged}"),
        chat: format!(
            "chat instructions {}, question {question}, different at {DIFFERENT_LINE}",
            digest(chat_instructions)
        ),
    }
}

/// A rule as kept before S396, all of it in one string: "same at {line}, different at {d}, System One
/// {model}, question {q}, chat instructions {c}". Each pair it judged is kept under its judge's part.
fn carried_over(old: &str) -> Option<JoiningRule> {
    let rest = old.strip_prefix("same at ")?;
    let (_, rest) = rest.split_once(", different at ")?;
    let (different, rest) = rest.split_once(", System One ")?;
    let (model, rest) = rest.split_once(", question ")?;
    let (question, chat) = rest.split_once(", chat instructions ")?;
    Some(JoiningRule {
        system_one: format!("System One {model}, question {question}"),
        chat: format!("chat instructions {chat}, question {question}, different at {different}"),
    })
}

/// The most pairs one pass puts to the judge.
pub const DEFAULT_PAIR_CAP: usize = 30;
/// The most pairs one run judges, over all its passes: passes go on until no unjudged candidate is
/// left or this many have been judged.
pub const MAX_JUDGED_PER_RUN: usize = 200;

/// Who decided a pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DecidedBy {
    /// The one judge passed to [`Graph::join_events`].
    Judge,
    /// The System One decision model, sure enough on its own.
    SystemOne,
    /// The chat model, because System One was unsure (its answer given) or could not answer (`None`).
    ChatModel { system_one: Option<Judgement> },
}

impl DecidedBy {
    /// Plain words for a reason or a report.
    pub fn words(&self) -> String {
        match self {
            DecidedBy::Judge => "the judge".into(),
            DecidedBy::SystemOne => "System One".into(),
            DecidedBy::ChatModel {
                system_one: Some(s),
            } => format!(
                "the chat model, after System One was unsure ({} at {:.2})",
                if s.same { "same" } else { "different" },
                s.confidence
            ),
            DecidedBy::ChatModel { system_one: None } => {
                "the chat model, as System One could not answer".into()
            }
        }
    }
}

/// A judge's answer: whether the two are the same, and how sure (0 to 1) it is of that answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Judgement {
    pub same: bool,
    pub confidence: f64,
}

/// Two events that may be one, with what the judge is shown and why they were paired.
#[derive(Debug, Clone, PartialEq)]
pub struct EventPair {
    pub a: NodeId,
    pub b: NodeId,
    pub a_summary: String,
    pub b_summary: String,
    /// Why the pair was put forward, in plain words.
    pub signals: String,
    pub score: f64,
    /// The two were joined by a judgement under another version of the rule, and are judged again
    /// (S142): each summary is of its own side of that join, without any join still to be judged again.
    pub joined: bool,
    /// The event each summary is of: the one that stands for its side. `a` and `b` themselves, unless
    /// the pair is a join judged again whose side holds more than its end.
    pub stands: (NodeId, NodeId),
}

/// A pair the judge was not sure enough about, listed for the person to decide.
#[derive(Debug, Clone, PartialEq)]
pub struct UnsurePair {
    pub a: NodeId,
    pub b: NodeId,
    pub same: bool,
    pub confidence: f64,
}

/// What one event-identity pass did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EventIdentityReport {
    /// Pairs put forward over all passes (each pass after its cap, before skipping ones joined meanwhile).
    pub candidates: usize,
    pub judged: usize,
    pub linked: Vec<SameAs>,
    pub unsure: Vec<UnsurePair>,
    /// Pairs the judge could not answer, with its words; they are asked again next time.
    pub failures: Vec<String>,
    /// Passes run.
    pub passes: usize,
    /// Pairs decided by System One alone, and by the chat model (with the mixed judge).
    pub by_system_one: usize,
    pub by_chat: usize,
    /// The run stopped at [`MAX_JUDGED_PER_RUN`] with candidates still waiting.
    pub stopped_at_cap: bool,
    /// Of those judged, the pairs judged before under another version of the rule (S142); of them, the
    /// joins taken out because the rule in force no longer makes them, and the joins it newly made.
    pub judged_again: usize,
    pub undone: usize,
    pub made: usize,
}

const STOP: &[&str] = &[
    "the", "of", "a", "an", "to", "in", "on", "for", "and", "by", "at", "with", "from", "its",
    "his", "her", "their", "new",
];

fn tokens(name: &str) -> Vec<String> {
    normalise(name)
        .split(' ')
        .filter(|w| w.chars().count() > 1 && !STOP.contains(w))
        .map(str::to_string)
        .collect()
}

/// Two words agree when they are equal or share their first six letters ("postponement", "postponed").
fn agree(a: &str, b: &str) -> bool {
    a == b
        || (a.chars().count() >= 6
            && b.chars().count() >= 6
            && a.chars().take(6).eq(b.chars().take(6)))
}

/// The share of the shorter name's words found in the other (0 to 1).
fn name_overlap(a: &[String], b: &[String]) -> f64 {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.is_empty() {
        return 0.0;
    }
    let hits = short
        .iter()
        .filter(|w| long.iter().any(|v| agree(w, v)))
        .count();
    hits as f64 / short.len() as f64
}

/// A day number for `YYYY-MM-DD`, close enough to compare dates a week apart.
fn day(date: &str) -> Option<i64> {
    let mut p = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (p.next()??, p.next()??, p.next()??);
    Some(y * 372 + m * 31 + d)
}

fn ordered(a: &NodeId, b: &NodeId) -> (String, String) {
    if a.as_str() <= b.as_str() {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

/// Joining `a` and `b` would put two things the person said were different back into one identity.
fn rejoins_undone(tx: &cc_store::Tx<'_>, a: &NodeId, b: &NodeId) -> Result<bool> {
    let mut union = class_in(tx, a)?;
    union.extend(class_in(tx, b)?);
    let members = crate::identity::class_json(&union);
    Ok(!tx
        .rows(
            "SELECT 1 FROM graph_identity_undone
             WHERE a IN (SELECT value FROM json_each(?1)) AND b IN (SELECT value FROM json_each(?1))",
            &[members],
        )?
        .is_empty())
}

/// A judgement with its confidence kept between 0 and 1.
fn clamped(j: Judgement) -> Judgement {
    Judgement {
        same: j.same,
        confidence: if j.confidence.is_finite() {
            j.confidence.clamp(0.0, 1.0)
        } else {
            0.0
        },
    }
}

struct EventInfo {
    node: Node,
    words: Vec<String>,
    neighbours: BTreeSet<NodeId>,
    /// Those of its neighbours that are a date or an amount.
    values: BTreeSet<NodeId>,
    summary: String,
}

/// How alike two events look by rule: what candidates are ranked by, and why in plain words.
struct Likeness {
    overlap: f64,
    /// Linked things in common that are neither a date nor an amount.
    things: usize,
    score: f64,
    signals: String,
}

fn likeness(a: &EventInfo, b: &EventInfo) -> Likeness {
    let overlap = name_overlap(&a.words, &b.words);
    let common: Vec<&NodeId> = a.neighbours.intersection(&b.neighbours).collect();
    let shared = common.len();
    let things = common
        .iter()
        .filter(|n| !a.values.contains(n) && !b.values.contains(n))
        .count();
    let close = match (
        a.node.occurred_at.as_deref().and_then(day),
        b.node.occurred_at.as_deref().and_then(day),
    ) {
        (Some(x), Some(y)) => (x - y).abs() <= 7,
        _ => false,
    };
    let mut signals = Vec::new();
    if overlap > 0.0 {
        signals.push(format!(
            "{:.0}% of the shorter name's words in common",
            overlap * 100.0
        ));
    }
    if shared > 0 {
        signals.push(format!("{shared} linked thing(s) in common"));
    }
    if close {
        signals.push("dates within a week".to_string());
    }
    Likeness {
        overlap,
        things,
        score: overlap + 0.5 * shared.min(2) as f64 + if close { 0.3 } else { 0.0 },
        signals: signals.join(", "),
    }
}

/// The most events one word or one linked thing may pair by itself (`assumption`): a word in more
/// names than this, or a thing more events are linked to, tells two events apart no better than
/// chance, and pairing all that share it would grow with the square of their number.
pub const BLOCK_MOST: usize = 50;

/// What two of a name's words must share to agree ([`agree`]): the word, or its first six letters
/// once it has six.
fn word_key(word: &str) -> String {
    if word.chars().count() >= 6 {
        word.chars().take(6).collect()
    } else {
        word.to_string()
    }
}

/// The pairs of events worth comparing, by position, each once and in order: those that share a
/// word of their names or a linked thing, found from an index of each. No pair is compared that
/// shares neither, which [`likeness`] would drop anyway, so nothing is compared pair against pair
/// (S366). A word or a thing shared by more than [`BLOCK_MOST`] events pairs none by itself.
fn alike_by_index(events: &[EventInfo]) -> BTreeSet<(usize, usize)> {
    let mut by_word: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut by_neighbour: BTreeMap<&NodeId, Vec<usize>> = BTreeMap::new();
    for (i, e) in events.iter().enumerate() {
        let keys: BTreeSet<String> = e.words.iter().map(|w| word_key(w)).collect();
        for k in keys {
            by_word.entry(k).or_default().push(i);
        }
        for n in &e.neighbours {
            by_neighbour.entry(n).or_default().push(i);
        }
    }
    let mut pairs = BTreeSet::new();
    for block in by_word.values().chain(by_neighbour.values()) {
        if block.len() > BLOCK_MOST {
            continue;
        }
        for (x, i) in block.iter().enumerate() {
            for j in &block[x + 1..] {
                pairs.insert((*i, *j));
            }
        }
    }
    pairs
}

/// What is joined to `id` through `SAME_AS` once every join still to be judged again under `rule` is
/// set aside (those a judgement made under another version): what stands with it whatever the new
/// answers are, in id order. A join judged again is asked of two such sides, so a wrong join beside
/// it in the same identity is in neither.
fn side_in(tx: &Tx<'_>, id: &NodeId, rule: &JoiningRule) -> Result<Vec<NodeId>> {
    Ok(tx
        .rows(
            "WITH RECURSIVE ident(id) AS (
                 SELECT ?1
                 UNION
                 SELECT CASE WHEN e.from_id = ident.id THEN e.to_id ELSE e.from_id END
                 FROM graph_edge e JOIN ident ON e.from_id = ident.id OR e.to_id = ident.id
                 WHERE e.type = 'SAME_AS'
                   AND NOT EXISTS (SELECT 1 FROM graph_identity_judged j
                       WHERE j.joined = 1 AND (j.rule IS NULL OR j.rule NOT IN (?2, ?3))
                         AND ((j.a = e.from_id AND j.b = e.to_id) OR (j.a = e.to_id AND j.b = e.from_id)))
             )
             SELECT id FROM ident ORDER BY id",
            &[
                id.as_str().into(),
                rule.system_one.as_str().into(),
                rule.chat.as_str().into(),
            ],
        )?
        .iter()
        .map(|r| r.text(0).map(NodeId::from_stored))
        .collect::<std::result::Result<_, _>>()?)
}

/// Keeps a judgement of `a` and `b` with the version of the rule that made it, and whether it holds
/// the pair's `SAME_AS` link.
fn record(
    tx: &Tx<'_>,
    (a, b): (&NodeId, &NodeId),
    j: Judgement,
    by: &DecidedBy,
    rule: &JoiningRule,
    joined: bool,
) -> Result<()> {
    let (x, y) = ordered(a, b);
    let rule = rule.part(by);
    tx.exec(
        "INSERT INTO graph_identity_judged (a, b, same, confidence, judged_by, rule, joined)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (a, b) DO UPDATE SET same = excluded.same, confidence = excluded.confidence,
             judged_by = excluded.judged_by, rule = excluded.rule, joined = excluded.joined,
             judged_at = datetime('now')",
        &[
            x.into(),
            y.into(),
            j.same.into(),
            j.confidence.into(),
            by.words().into(),
            rule.into(),
            joined.into(),
        ],
    )?;
    Ok(())
}

/// Keeps the answer that parted a join under the two events its question was asked of, when they are
/// not the join's own ends, so the same question is not asked again as a new pair. A row that holds a
/// join of its own is left: that join is judged again in its turn.
fn record_parted_sides(
    tx: &Tx<'_>,
    p: &EventPair,
    j: Judgement,
    by: &DecidedBy,
    rule: &JoiningRule,
) -> Result<()> {
    let (x, y) = ordered(&p.stands.0, &p.stands.1);
    let rule = rule.part(by);
    if (x.clone(), y.clone()) == ordered(&p.a, &p.b) {
        return Ok(());
    }
    tx.exec(
        "INSERT INTO graph_identity_judged (a, b, same, confidence, judged_by, rule, joined)
         VALUES (?, ?, ?, ?, ?, ?, 0)
         ON CONFLICT (a, b) DO UPDATE SET same = excluded.same, confidence = excluded.confidence,
             judged_by = excluded.judged_by, rule = excluded.rule, judged_at = datetime('now')
         WHERE graph_identity_judged.joined = 0",
        &[
            x.into(),
            y.into(),
            j.same.into(),
            j.confidence.into(),
            by.words().into(),
            rule.into(),
        ],
    )?;
    Ok(())
}

impl Graph<'_> {
    /// The version of the joining rule this graph judges under; unnamed when none was given.
    fn rule(&self) -> JoiningRule {
        self.rule.clone().unwrap_or_default()
    }

    /// Rewrites each judgement kept under a rule of before S396, all of it in one string, as its
    /// judge's part of that rule, so a pair is judged again only when that judge's part has changed.
    fn carry_over_rules(&self) -> Result<()> {
        let olds = self.store.db().rows(
            "SELECT DISTINCT rule FROM graph_identity_judged WHERE rule LIKE 'same at %'",
            &[],
        )?;
        for r in &olds {
            let old = r.text(0)?.to_string();
            let Some(rule) = carried_over(&old) else {
                continue;
            };
            self.store.db().exec(
                "UPDATE graph_identity_judged
                 SET rule = CASE WHEN judged_by LIKE 'the chat model%' THEN ?2 ELSE ?1 END
                 WHERE rule = ?3",
                &[
                    rule.system_one.as_str().into(),
                    rule.chat.as_str().into(),
                    old.as_str().into(),
                ],
            )?;
        }
        Ok(())
    }

    /// The judgements kept under this rule, read again at `line` (S396): a join no longer at or above
    /// it is taken out, its pair listed as unsure when below it; a "same" now at or above it is joined
    /// on its two events' quotes, unless the person parted them. Nothing is asked.
    fn reread_at(&self, line: f64, report: &mut EventIdentityReport) -> Result<()> {
        let rule = self.rule();
        let [s1, chat] = rule.parts();
        let rows = self.store.db().rows(
            "SELECT a, b, same, confidence, coalesce(judged_by, 'the judge'), joined
             FROM graph_identity_judged
             WHERE rule IN (?1, ?2)
               AND joined <> (CASE WHEN same = 1 AND confidence >= ?3 THEN 1 ELSE 0 END)
             ORDER BY a, b",
            &[s1, chat, line.into()],
        )?;
        for r in &rows {
            let (a, b) = (
                NodeId::from_stored(r.text(0)?),
                NodeId::from_stored(r.text(1)?),
            );
            let (same, confidence) = (r.int(2)? == 1, r.real(3)?);
            let by = r.text(4)?.to_string();
            let ends: [Val; 2] = [a.as_str().into(), b.as_str().into()];
            if r.int(5)? == 1 {
                self.store.db().tx(|tx| -> Result<()> {
                    tx.exec(
                        "DELETE FROM graph_edge WHERE type = 'SAME_AS'
                         AND ((from_id = ?1 AND to_id = ?2) OR (from_id = ?2 AND to_id = ?1))",
                        &ends,
                    )?;
                    tx.exec(
                        "UPDATE graph_identity_judged SET joined = 0 WHERE a = ?1 AND b = ?2",
                        &ends,
                    )?;
                    Ok(())
                })?;
                report.undone += 1;
                if confidence < line {
                    report.unsure.push(UnsurePair {
                        a,
                        b,
                        same,
                        confidence,
                    });
                }
                continue;
            }
            let parted = self.store.db().tx(|tx| -> Result<bool> {
                Ok(class_in(tx, &a)?.contains(&b)
                    || undone_reason(tx, &a, &b)?.is_some()
                    || rejoins_undone(tx, &a, &b)?)
            })?;
            let mut evidence = self.quotes_for(&a)?;
            evidence.extend(self.quotes_for(&b)?);
            if parted || evidence.is_empty() {
                continue;
            }
            let (na, nb) = (
                self.node(&a)?.map(|n| n.name).unwrap_or_default(),
                self.node(&b)?.map(|n| n.name).unwrap_or_default(),
            );
            let reason = format!(
                "judged the same event by {by}: \"{na}\" and \"{nb}\" (confidence {confidence:.2}; \
                 read again at {line})"
            );
            self.add_edge(NewEdge {
                from: a.clone(),
                kind: "SAME_AS".into(),
                to: b.clone(),
                reason: Reason::new(reason.clone())?,
                deterministic: false,
                evidence,
            })?;
            self.store.db().exec(
                "UPDATE graph_identity_judged SET joined = 1 WHERE a = ?1 AND b = ?2",
                &ends,
            )?;
            report.made += 1;
            report.linked.push(SameAs {
                from: a,
                to: b,
                reason,
            });
        }
        Ok(())
    }

    /// Pairs of events to put to the judge, at most `cap`. First the pairs a judgement joined under
    /// another version of the rule, each side as it stands without any such join (S142). Then the
    /// pairs that may be one, best first: not already joined, not undone by the person, and not judged
    /// under this version of the rule. An event whose identity holds a join still to be judged again
    /// is in no such pair: what it stands for may come apart, so it waits for those answers.
    pub fn event_pairs(&self, cap: usize) -> Result<Vec<EventPair>> {
        // A join whose link is gone, however it went, no longer holds its pair apart (S374).
        self.store.db().tx(crate::forget_joins_that_are_gone)?;
        let mut pairs = self.joins_to_judge_again()?;
        let mut unsettled = BTreeSet::new();
        for p in &pairs {
            // The join stands, so both its ends are in the one identity.
            unsettled.insert(
                self.store
                    .db()
                    .tx(|tx| canonical_in(tx, &class_in(tx, &p.a)?))?,
            );
        }
        let events = self.event_infos()?;
        let judged: BTreeSet<(String, String)> = self
            .store
            .db()
            .rows(
                "SELECT a, b FROM graph_identity_judged WHERE rule IN (?, ?)",
                &self.rule().parts(),
            )?
            .iter()
            .map(|r| Ok((r.text(0)?.to_string(), r.text(1)?.to_string())))
            .collect::<Result<_>>()?;
        let mut candidates = Vec::new();
        for (i, j) in alike_by_index(&events) {
            let (a, b) = (&events[i], &events[j]);
            let key = ordered(&a.node.id, &b.node.id);
            if judged.contains(&key)
                || unsettled.contains(&a.node.id)
                || unsettled.contains(&b.node.id)
            {
                continue;
            }
            let like = likeness(a, b);
            // A date or an amount in common is never the only ground of a pair (S383), as a day in
            // common is not: it counts towards one that shares a word or a thing.
            if (like.overlap == 0.0 && like.things == 0) || like.score < 0.5 {
                continue;
            }
            // Asked of the store only for a pair the rules would put forward.
            let undone = self.store.db().tx(|tx| -> Result<bool> {
                Ok(undone_reason(tx, &a.node.id, &b.node.id)?.is_some()
                    || rejoins_undone(tx, &a.node.id, &b.node.id)?)
            })?;
            if undone {
                continue;
            }
            candidates.push(EventPair {
                a: a.node.id.clone(),
                b: b.node.id.clone(),
                a_summary: a.summary.clone(),
                b_summary: b.summary.clone(),
                signals: like.signals,
                score: like.score,
                joined: false,
                stands: (a.node.id.clone(), b.node.id.clone()),
            });
        }
        candidates.sort_by(|x, y| {
            y.score
                .total_cmp(&x.score)
                .then_with(|| x.a.cmp(&y.a))
                .then_with(|| x.b.cmp(&y.b))
        });
        pairs.extend(candidates);
        pairs.truncate(cap);
        Ok(pairs)
    }

    /// The joins a judgement made under another version of the rule, or before versions were kept,
    /// whose link still stands: each to be judged again, with what stands on either side of it once
    /// all of them are set aside. So each is asked on its own: two such joins in one identity (a right
    /// one chained to a wrong one) are two questions, and neither side carries the other join. A link
    /// the judging did not write (a rule's, or one made by hand) is never among them, and stays in
    /// its side.
    fn joins_to_judge_again(&self) -> Result<Vec<EventPair>> {
        let rows = self.store.db().rows(
            "SELECT j.a, j.b FROM graph_identity_judged j
             WHERE j.joined = 1 AND (j.rule IS NULL OR j.rule NOT IN (?1, ?2))
               AND EXISTS (SELECT 1 FROM graph_edge e WHERE e.type = 'SAME_AS'
                   AND ((e.from_id = j.a AND e.to_id = j.b) OR (e.from_id = j.b AND e.to_id = j.a)))
             ORDER BY j.a, j.b",
            &self.rule().parts(),
        )?;
        let mut out = Vec::new();
        for r in &rows {
            let (a, b) = (
                NodeId::from_stored(r.text(0)?),
                NodeId::from_stored(r.text(1)?),
            );
            let sides = self.store.db().tx(|tx| -> Result<_> {
                let rule = self.rule();
                let (sa, sb) = (side_in(tx, &a, &rule)?, side_in(tx, &b, &rule)?);
                // One through links that are not judged again: taking this one out would part nothing.
                if sa.contains(&b) {
                    return Ok(None);
                }
                let (ca, cb) = (canonical_in(tx, &sa)?, canonical_in(tx, &sb)?);
                Ok(Some((sa, ca, sb, cb)))
            })?;
            let Some((sa, ca, sb, cb)) = sides else {
                continue;
            };
            let (Some(na), Some(nb)) = (self.node(&ca)?, self.node(&cb)?) else {
                continue;
            };
            let (ia, ib) = (self.event_info(na, &sa)?, self.event_info(nb, &sb)?);
            let like = likeness(&ia, &ib);
            out.push(EventPair {
                a,
                b,
                a_summary: ia.summary,
                b_summary: ib.summary,
                signals: if like.signals.is_empty() {
                    "nothing in common by rule".to_string()
                } else {
                    like.signals
                },
                score: like.score,
                joined: true,
                stands: (ca, cb),
            });
        }
        Ok(out)
    }

    /// Puts each candidate pair to `judge` and joins those judged the same above `line`, pass after
    /// pass of at most `cap` pairs, until none is left unjudged or [`MAX_JUDGED_PER_RUN`] are judged.
    pub async fn join_events(
        &self,
        judge: impl AsyncFn(&str, &str, &str) -> std::result::Result<Judgement, Entry>,
        line: f64,
        cap: usize,
    ) -> Result<EventIdentityReport> {
        let judge = &judge;
        self.join_with(
            async |q: &str, a: &str, b: &str| judge(q, a, b).await.map(|j| (j, DecidedBy::Judge)),
            line,
            cap,
        )
        .await
    }

    /// System One only (S392): its confident "yes" (at or above `line`) joins a pair, and anything
    /// else leaves it two. A pair it is unsure of is kept with its answer and listed for the person
    /// ([`Graph::unsure_pairs`]), never handed to the chat model, which makes no bounded decision; a
    /// request it does not answer fails, and its pairs are asked again at the next run. Pairs are asked
    /// about a page at a time ([`PairsPage`]), and `system_one` gives each question's answer by name.
    pub async fn join_events_by_system_one(
        &self,
        system_one: impl AsyncFn(&PairsPage) -> std::result::Result<BTreeMap<String, Judgement>, Entry>,
        line: f64,
        cap: usize,
    ) -> Result<EventIdentityReport> {
        let ask = async |pairs: &[&EventPair]| {
            let mut said = Vec::with_capacity(pairs.len());
            while said.len() < pairs.len() {
                let page = page_of(&pairs[said.len()..]);
                match system_one(&page).await {
                    Ok(answers) => said.extend(page.asks.iter().map(|(name, _)| {
                        answers
                            .get(name)
                            .map(|j| (clamped(*j), DecidedBy::SystemOne))
                            .ok_or_else(|| {
                                Entry::new(
                                    "graph/pair-not-answered",
                                    "The decision model gave no answer for this pair.",
                                    "Update the map: the pair is asked about again.",
                                )
                            })
                    })),
                    Err(e) => said.extend(page.asks.iter().map(|_| Err(e.clone()))),
                }
            }
            said
        };
        self.join_pages(ask, usize::MAX, line, cap).await
    }

    /// Parked (S392): the app joins events by System One only. Kept, switched off, for the product
    /// owner to bring back. System One first (ADR 0054): its confident "no" ends a pair as different, its confident "yes"
    /// (at or above `line`) joins it, and anything in between goes to the chat model, whose answer
    /// then stands under the same line. Which of them decided is kept with each pair and said in
    /// each link's reason. A request System One does not answer, whatever the reason (a time limit,
    /// a host away, a reply it refuses), is never handed to the chat model (S372): the pair fails and
    /// is asked again at the next run.
    pub async fn join_events_mixed(
        &self,
        system_one: impl AsyncFn(&str, &str, &str) -> std::result::Result<Judgement, Entry>,
        chat: impl AsyncFn(&str, &str, &str) -> std::result::Result<Judgement, Entry>,
        line: f64,
        cap: usize,
    ) -> Result<EventIdentityReport> {
        let (system_one, chat) = (&system_one, &chat);
        self.join_with(
            async |q: &str, a: &str, b: &str| {
                let s = clamped(system_one(q, a, b).await?);
                match s {
                    s if s.confidence >= line => Ok((s, DecidedBy::SystemOne)),
                    // A "different" System One is fairly sure of stands: the chat model joined about
                    // 9 of 28 pairs wrongly, most of them over System One's "different" (S138).
                    s if !s.same && s.confidence >= DIFFERENT_LINE => Ok((s, DecidedBy::SystemOne)),
                    s => chat(q, a, b).await.map(|c| {
                        (
                            c,
                            DecidedBy::ChatModel {
                                system_one: Some(s),
                            },
                        )
                    }),
                }
            },
            line,
            cap,
        )
        .await
    }

    async fn join_with(
        &self,
        judge: impl AsyncFn(&str, &str, &str) -> std::result::Result<(Judgement, DecidedBy), Entry>,
        line: f64,
        cap: usize,
    ) -> Result<EventIdentityReport> {
        let one = async |pairs: &[&EventPair]| {
            let mut said = Vec::with_capacity(pairs.len());
            for p in pairs {
                said.push(judge(EVENT_QUESTION, &p.a_summary, &p.b_summary).await);
            }
            said
        };
        self.join_pages(one, 1, line, cap).await
    }

    /// Puts the pairs to `judge`, `together` at a time, and settles each by its answer.
    async fn join_pages(
        &self,
        judge: impl AsyncFn(&[&EventPair]) -> Vec<std::result::Result<(Judgement, DecidedBy), Entry>>,
        together: usize,
        line: f64,
        cap: usize,
    ) -> Result<EventIdentityReport> {
        let mut report = EventIdentityReport::default();
        // What was judged before is kept by judge, and read again at this line, asking nothing (S396).
        self.store.db().tx(crate::forget_joins_that_are_gone)?;
        self.carry_over_rules()?;
        self.reread_at(line, &mut report)?;
        loop {
            let left = MAX_JUDGED_PER_RUN.saturating_sub(report.judged);
            let pairs = self.event_pairs(cap.min(left).max(1))?;
            if pairs.is_empty() {
                break;
            }
            if left == 0 {
                report.stopped_at_cap = true;
                break;
            }
            report.passes += 1;
            report.candidates += pairs.len();
            let judged_before = report.judged;
            for some in pairs.chunks(together.min(pairs.len())) {
                let mut asked = Vec::with_capacity(some.len());
                for p in some {
                    if !self.settled(p)? {
                        asked.push(p);
                    }
                }
                if asked.is_empty() {
                    continue;
                }
                for (p, said) in asked.iter().zip(judge(&asked).await) {
                    self.settle(p, said, line, &mut report)?;
                }
            }
            if report.judged == judged_before {
                // Only failures this pass: they are asked again next run, not again now.
                break;
            }
        }
        Ok(report)
    }

    /// Whether a pair needs no judging: its two are one already, or joining them would put back a join
    /// the person undid.
    fn settled(&self, p: &EventPair) -> Result<bool> {
        self.store.db().tx(|tx| -> Result<bool> {
            Ok(
                !p.joined
                    && (class_in(tx, &p.a)?.contains(&p.b) || rejoins_undone(tx, &p.a, &p.b)?),
            )
        })
    }

    /// Writes what was said of a pair, unless one answered before it, on the same page, settled it.
    fn settle(
        &self,
        p: &EventPair,
        said: std::result::Result<(Judgement, DecidedBy), Entry>,
        line: f64,
        report: &mut EventIdentityReport,
    ) -> Result<()> {
        if self.settled(p)? {
            return Ok(());
        }
        let (j, by) = match said {
            Ok((j, by)) => (clamped(j), by),
            Err(e) => {
                report
                    .failures
                    .push(format!("{} / {}: {}", p.a, p.b, e.message));
                return Ok(());
            }
        };
        report.judged += 1;
        match by {
            DecidedBy::SystemOne => report.by_system_one += 1,
            DecidedBy::ChatModel { .. } => report.by_chat += 1,
            DecidedBy::Judge => {}
        }
        let rule = &self.rule();
        // A pair is put forward only when it has no judgement under this version of the rule, so one
        // it already has was made under another.
        let (x, y) = ordered(&p.a, &p.b);
        let again = !self
            .store
            .db()
            .rows(
                "SELECT 1 FROM graph_identity_judged WHERE a = ? AND b = ?",
                &[x.into(), y.into()],
            )?
            .is_empty();
        if again {
            report.judged_again += 1;
        }
        let keep = |joined: bool| -> Result<()> {
            self.store
                .db()
                .tx(|tx| record(tx, (&p.a, &p.b), j, &by, rule, joined))
        };
        let unsure = || UnsurePair {
            a: p.a.clone(),
            b: p.b.clone(),
            same: j.same,
            confidence: j.confidence,
        };
        let (na, nb) = (
            self.node(&p.a)?.map(|n| n.name).unwrap_or_default(),
            self.node(&p.b)?.map(|n| n.name).unwrap_or_default(),
        );
        let reason = format!(
            "judged the same event by {}: \"{na}\" and \"{nb}\" (confidence {:.2}; {})",
            by.words(),
            j.confidence,
            p.signals
        );
        let same = j.same && j.confidence >= line;
        if p.joined {
            // Joined under another version of the rule: the join stands only if this one makes it too.
            let ends: [Val; 2] = [p.a.as_str().into(), p.b.as_str().into()];
            self.store.db().tx(|tx| -> Result<()> {
                if same {
                    tx.exec(
                        "UPDATE graph_edge SET reason = ?3 WHERE type = 'SAME_AS'
                         AND ((from_id = ?1 AND to_id = ?2) OR (from_id = ?2 AND to_id = ?1))",
                        &[ends[0].clone(), ends[1].clone(), reason.as_str().into()],
                    )?;
                } else {
                    // Taken out, not undone by the person: nothing keeps a later rule from joining it.
                    tx.exec(
                        "DELETE FROM graph_edge WHERE type = 'SAME_AS'
                         AND ((from_id = ?1 AND to_id = ?2) OR (from_id = ?2 AND to_id = ?1))",
                        &ends,
                    )?;
                    record_parted_sides(tx, p, j, &by, rule)?;
                }
                record(tx, (&p.a, &p.b), j, &by, rule, same)
            })?;
            if !same {
                report.undone += 1;
                if j.confidence < line {
                    report.unsure.push(unsure());
                }
            }
            return Ok(());
        }
        if j.confidence < line {
            keep(false)?;
            report.unsure.push(unsure());
            return Ok(());
        }
        if !j.same {
            return keep(false);
        }
        let mut evidence = self.quotes_for(&p.a)?;
        evidence.extend(self.quotes_for(&p.b)?);
        if evidence.is_empty() {
            keep(false)?;
            report.unsure.push(unsure());
            return Ok(());
        }
        keep(true)?;
        self.add_edge(NewEdge {
            from: p.a.clone(),
            kind: "SAME_AS".into(),
            to: p.b.clone(),
            reason: Reason::new(reason.clone())?,
            deterministic: false,
            evidence,
        })?;
        if again {
            report.made += 1;
        }
        report.linked.push(SameAs {
            from: p.a.clone(),
            to: p.b.clone(),
            reason,
        });
        Ok(())
    }

    /// The pairs of events a judge left unjoined without being sure, as they stand now, in id order:
    /// judged the same but not joined, or judged either way with a confidence under `line`. A pair
    /// since joined, one the person said is not the same, and one whose event is gone are not
    /// listed. What a page lists as worth checking (S053).
    pub fn unsure_pairs(&self, line: f64) -> Result<Vec<UnsurePair>> {
        self.store.db().tx(|tx| {
            let rows = tx.rows(
                "SELECT j.a, j.b, j.same, j.confidence FROM graph_identity_judged j
                 WHERE j.joined = 0 AND (j.same = 1 OR j.confidence < ?1)
                   AND EXISTS (SELECT 1 FROM graph_node n WHERE n.id = j.a)
                   AND EXISTS (SELECT 1 FROM graph_node n WHERE n.id = j.b)
                   AND NOT EXISTS (SELECT 1 FROM graph_identity_undone u
                                   WHERE u.a = j.a AND u.b = j.b)
                 ORDER BY j.a, j.b",
                &[line.into()],
            )?;
            let mut out = Vec::new();
            for r in &rows {
                let (a, b) = (
                    NodeId::from_stored(r.text(0)?),
                    NodeId::from_stored(r.text(1)?),
                );
                if class_in(tx, &a)?.contains(&b) {
                    continue;
                }
                out.push(UnsurePair {
                    a,
                    b,
                    same: r.int(2)? == 1,
                    confidence: r.real(3)?,
                });
            }
            Ok(out)
        })
    }

    /// One quote for a node: its own evidence, else the evidence of its first edge.
    fn quotes_for(&self, id: &NodeId) -> Result<Vec<NewEvidence>> {
        let mut ev = self.evidence(&EvidenceOf::Node(id.clone()))?;
        if ev.is_empty()
            && let Some(nb) = self.neighbourhood(id, &[], 1)?.items.first()
        {
            ev = self.evidence(&EvidenceOf::Edge {
                from: nb.edge.from.clone(),
                kind: nb.edge.kind.clone(),
                to: nb.edge.to.clone(),
            })?;
        }
        Ok(ev
            .into_iter()
            .take(1)
            .map(|e| NewEvidence {
                doc_id: e.doc_id,
                start: e.start,
                end: e.end,
                snippet: e.snippet,
            })
            .collect())
    }

    /// Every event that stands for its identity, with its words, neighbours and the summary a judge reads.
    fn event_infos(&self) -> Result<Vec<EventInfo>> {
        let rows = self.store.db().rows(
            &format!(
                "SELECT {} FROM graph_node n WHERE n.type = 'EVENT' ORDER BY n.id",
                crate::NODE_COLS
            ),
            &[],
        )?;
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for r in &rows {
            let node = node_from(r)?;
            let canon = self
                .store
                .db()
                .tx(|tx| canonical_in(tx, &class_in(tx, &node.id)?))?;
            // One event per identity: the node that stands for it.
            if canon != node.id || !seen.insert(canon.clone()) {
                continue;
            }
            let class = self.identity(&node.id)?;
            out.push(self.event_info(node, &class)?);
        }
        Ok(out)
    }

    /// What a judge reads of an event that stands for `members`: its words, what its members are
    /// linked to, and its summary.
    fn event_info(&self, node: Node, members: &[NodeId]) -> Result<EventInfo> {
        let walk = self
            .store
            .db()
            .tx(|tx| crate::touching(tx, members, &[], 12))?;
        let mut neighbours = BTreeSet::new();
        let mut values = BTreeSet::new();
        let mut links: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for nb in &walk.items {
            let c = self
                .store
                .db()
                .tx(|tx| canonical_in(tx, &class_in(tx, &nb.node.id)?))?;
            if self.ontology.apex(&nb.node.kind) == Some("VALUE") {
                values.insert(c.clone());
            }
            neighbours.insert(c);
            let label = match (nb.direction, nb.edge.kind.as_str()) {
                (crate::Direction::In, "DECIDED") => "decided by",
                (crate::Direction::In, "CAUSED" | "CONTRIBUTED_TO") => "caused by",
                (crate::Direction::Out, "CAUSED" | "CONTRIBUTED_TO") => "led to",
                _ => "linked to",
            };
            links
                .entry(label.to_string())
                .or_default()
                .push(nb.node.name.clone());
        }
        let quote = self
            .evidence(&EvidenceOf::Node(node.id.clone()))?
            .into_iter()
            .next()
            .map(|e| format!(" Source says: \"{}\".", e.snippet))
            .unwrap_or_default();
        let date = match (&node.occurred_at, node.date_inferred) {
            (Some(d), false) => format!(" Date: {d}."),
            (Some(d), true) => format!(" Date: {d} (the document's date)."),
            (None, _) => String::new(),
        };
        let links = links
            .iter()
            .map(|(k, v)| format!(" {k}: {}.", v.join("; ")))
            .collect::<String>();
        let summary = format!("\"{}\".{date}{links}{quote}", node.name);
        Ok(EventInfo {
            words: tokens(&node.name),
            node,
            neighbours,
            values,
            summary,
        })
    }
}

#[cfg(test)]
mod pair_tests {
    use super::*;

    /// S394: a pair is asked about the two events' names, however their sides are described.
    #[test]
    fn a_judged_pair_is_its_two_names() {
        let a = "\"The opening postponed\". Date: 2026-03-14. decided by: Helen.";
        let b = "\"Opening moved\". Source says: \"moved to May\".";
        let fewer = "\"The opening postponed\".";
        assert_eq!(judged_pair(a, b), "The opening postponed\nOpening moved");
        assert_eq!(judged_pair(a, b), judged_pair(fewer, b));
    }
}

#[cfg(test)]
mod index_tests {
    //! Story S366: candidates come from an index, never from every pair. The loop over every pair
    //! that stood before is kept here only to check the index against.
    use super::*;

    fn event(name: &str, linked: &[&str]) -> EventInfo {
        EventInfo {
            node: Node {
                id: NodeId::of("EVENT", name),
                kind: "EVENT".into(),
                apex: "EVENT".into(),
                name: name.into(),
                occurred_at: None,
                props: serde_json::Value::Null,
                date_inferred: false,
            },
            words: tokens(name),
            neighbours: linked
                .iter()
                .map(|n| NodeId::of("ORGANISATION", n))
                .collect(),
            values: BTreeSet::new(),
            summary: name.into(),
        }
    }

    /// As it was: every event against every other, kept where the rules see anything in common.
    fn every_pair(events: &[EventInfo]) -> BTreeSet<(usize, usize)> {
        let mut out = BTreeSet::new();
        for (i, a) in events.iter().enumerate() {
            for (j, b) in events.iter().enumerate().skip(i + 1) {
                let like = likeness(a, b);
                if like.overlap > 0.0 || a.neighbours.intersection(&b.neighbours).next().is_some() {
                    out.insert((i, j));
                }
            }
        }
        out
    }

    #[test]
    fn the_index_finds_every_pair_the_rules_would_and_no_other() {
        let events = [
            event("Kiln relining postponed", &["Marrow Glassworks"]),
            event("Postponement of the kiln relining", &[]),
            event("Spring opening", &["Tidewell Trust", "Marrow Glassworks"]),
            event("The spring opening of the museum", &["Tidewell Trust"]),
            event("Annual audit", &[]),
            event("Board vote on the loan", &["Fenwick Collection"]),
            event("Loan agreed", &["Fenwick Collection"]),
            event("Flood", &[]),
        ];
        let found = alike_by_index(&events);
        assert_eq!(found, every_pair(&events));
        assert!(found.contains(&(0, 1)), "words that agree by their start");
        assert!(found.contains(&(5, 6)), "a linked thing in common");
        assert!(!found.contains(&(4, 7)), "nothing in common is no pair");
        assert!(found.len() < events.len() * (events.len() - 1) / 2);
    }

    #[test]
    fn a_word_in_too_many_names_pairs_none_by_itself() {
        // Sixty meetings share one word; two of them share a thing as well.
        let mut events: Vec<EventInfo> = (0..BLOCK_MOST + 10)
            .map(|i| event(&format!("Meeting n{i}x"), &[]))
            .collect();
        events[3]
            .neighbours
            .insert(NodeId::of("PERSON", "Ada Finch"));
        events[40]
            .neighbours
            .insert(NodeId::of("PERSON", "Ada Finch"));
        assert_eq!(alike_by_index(&events), BTreeSet::from([(3, 40)]));
    }
}
