//! Links as proposals (S366, ADR 0125): a relationship the decision model classified between two
//! candidate things is first a proposal, and becomes a link only when code's policy, the types, the
//! evidence and the ontology all pass, more strictly for a cause than for anything else.
//!
//! - **What a source claims is kept apart from what is established.** A proposal keeps how the
//!   source puts it (asserted, supposed, denied, disputed, only following in time) and who says it.
//!   A denied, a reported, a supposed and an uncertain claim stay here, and never reach the map.
//! - **Claims that conflict are both kept.** A proposal is keyed by its ends, its link, its passage,
//!   its evidence and the version of the ontology it was decided under, so two sources that
//!   disagree are two rows. A cause another source denies or disputes stays a proposal, whichever
//!   came first.
//! - **A repeat is harmless.** The same claim decided again replaces its own row, and the link it
//!   wrote gains nothing new. The policy is one pure function, [`policy`].
//! - **Written as every link is.** A link goes through [`Graph::add_edge`], with a reason and its
//!   evidence, as a part of its own (`focus:` and the passage), so it stands while the passage's
//!   text does and is taken back when the text changes.
//!
//! The tables are an owner of their own in the store's migrations. [`forget_proposals`] is the way
//! back.

use crate::categories::{CATEGORY_MIGRATIONS, Family, Frozen, take_parts};
use crate::ontology::PROJECT_PREFIX;
use crate::{Graph, GraphError, NewEdge, NewEvidence, NodeId, Ontology, Reason, Result};
use cc_store::{Migrations, ProjectStore, Tx, Val};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// The proposals' own tables. Append a step; never edit one.
pub const PROPOSAL_MIGRATIONS: Migrations = (
    "proposals",
    &["CREATE TABLE link_proposal (
           key TEXT PRIMARY KEY,
           from_id TEXT NOT NULL,
           type TEXT NOT NULL,
           to_id TEXT NOT NULL,
           category TEXT,
           stance TEXT NOT NULL
               CHECK (stance IN ('asserted', 'supposed', 'denied', 'disputed', 'follows')),
           speaker TEXT NOT NULL CHECK (speaker IN ('source', 'named', 'unclear')),
           doc_id TEXT NOT NULL,
           item TEXT NOT NULL,
           start_char INTEGER,
           end_char INTEGER,
           snippet TEXT,
           version TEXT NOT NULL,
           model TEXT NOT NULL,
           decision TEXT NOT NULL CHECK (json_valid(decision)),
           state TEXT NOT NULL CHECK (state IN ('written', 'held')),
           why TEXT NOT NULL,
           at INTEGER NOT NULL
       );
       CREATE INDEX link_proposal_ends ON link_proposal (from_id, type, to_id);
       CREATE INDEX link_proposal_passage ON link_proposal (doc_id, item);
       CREATE TABLE focus_passage (
           doc_id TEXT NOT NULL,
           item TEXT NOT NULL,
           version TEXT NOT NULL,
           model TEXT NOT NULL,
           attempts INTEGER NOT NULL DEFAULT 0,
           done INTEGER,
           outcome TEXT,
           at INTEGER NOT NULL,
           PRIMARY KEY (doc_id, item, version)
       );"],
);

/// At or above this an answer is sure enough to act on (`assumption`, calibrated in arc D5).
pub const LINK_AT: f64 = 0.7;
/// The stricter line every answer about a cause must reach (`assumption`, calibrated in arc D5).
pub const CAUSE_AT: f64 = 0.85;
/// Below this a link type is not said of the pair at all, and nothing is kept (`assumption`).
pub const MAYBE_AT: f64 = 0.5;

/// Base links the classifier never offers: the machinery of identity and of where a thing is named.
pub const NEVER_CLASSIFIED: [&str; 3] = ["MENTIONED_IN", "SAME_AS", "WEBSITE_OF"];

/// How the source puts a relationship.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stance {
    Asserted,
    Supposed,
    Denied,
    Disputed,
    /// Only that one came after the other.
    Follows,
}

impl Stance {
    pub const ALL: [Stance; 5] = [
        Stance::Asserted,
        Stance::Supposed,
        Stance::Denied,
        Stance::Disputed,
        Stance::Follows,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Stance::Asserted => "asserted",
            Stance::Supposed => "supposed",
            Stance::Denied => "denied",
            Stance::Disputed => "disputed",
            Stance::Follows => "follows",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.as_str() == s)
    }
}

/// Who says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaker {
    /// The document itself.
    Source,
    /// Someone the document reports.
    Named,
    Unclear,
}

impl Speaker {
    pub const ALL: [Speaker; 3] = [Speaker::Source, Speaker::Named, Speaker::Unclear];

    pub fn as_str(self) -> &'static str {
        match self {
            Speaker::Source => "source",
            Speaker::Named => "named",
            Speaker::Unclear => "unclear",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.as_str() == s)
    }
}

/// Which way a relationship runs between the two candidates, as they were put: A then B.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Forward,
    Backward,
    Both,
    Unclear,
}

impl Way {
    pub const ALL: [Way; 4] = [Way::Forward, Way::Backward, Way::Both, Way::Unclear];

    pub fn as_str(self) -> &'static str {
        match self {
            Way::Forward => "a_to_b",
            Way::Backward => "b_to_a",
            Way::Both => "both",
            Way::Unclear => "unclear",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.as_str() == s)
    }
}

/// What the decision model said of one link type between one pair: each answer with how sure.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decided {
    /// That the passage says this link of the pair, from 0 to 1.
    pub fits: f64,
    pub direction: (Way, f64),
    pub stance: (Stance, f64),
    pub speaker: (Speaker, f64),
}

impl Decided {
    fn json(&self) -> Value {
        json!({
            "fits": self.fits,
            "direction": [self.direction.0.as_str(), self.direction.1],
            "stance": [self.stance.0.as_str(), self.stance.1],
            "speaker": [self.speaker.0.as_str(), self.speaker.1],
        })
    }
}

/// Why a proposal is not a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The link is not one the ontology in force names, or is one never classified.
    NotInOntology,
    /// The source says it is not so.
    Denied,
    /// The source says it is contested.
    Disputed,
    /// The source puts it as a possibility.
    Supposed,
    /// The source says only that one followed the other, and the link is not one of time.
    FollowsOnly,
    /// How the source puts it is not sure enough.
    StanceUnsure,
    /// Someone the source reports says so, not the source.
    Reported,
    /// It is not clear who says so, and the link is a cause.
    SpeakerUnclear,
    /// A cause below its line.
    UncertainCause,
    /// Any other link below its line.
    Unsure,
    /// No span of the passage was found that states it.
    NoEvidence,
    /// Which way it runs is not sure, and the types do not settle it.
    DirectionUnclear,
    /// The link's type does not join these two kinds of thing that way.
    TypesRefuse,
    /// A cause another passage denies or disputes.
    DisputedElsewhere,
}

impl Why {
    pub fn words(self) -> &'static str {
        match self {
            Why::NotInOntology => "the link is not one this project's ontology names",
            Why::Denied => "the source says it is not so",
            Why::Disputed => "the source says it is contested",
            Why::Supposed => "the source puts it as a possibility, not as fact",
            Why::FollowsOnly => "the source says only that one came after the other",
            Why::StanceUnsure => "how the source puts it is not sure enough",
            Why::Reported => "someone the source reports says so, not the source itself",
            Why::SpeakerUnclear => "it is not clear who says so, and a cause needs that",
            Why::UncertainCause => "a cause the decision model is not sure enough of",
            Why::Unsure => "the decision model is not sure enough of it",
            Why::NoEvidence => "no words of the passage were found that state it",
            Why::DirectionUnclear => "which way it runs is not clear",
            Why::TypesRefuse => "the link does not join these two kinds of thing",
            Why::DisputedElsewhere => "a cause another passage denies or disputes",
        }
    }
}

/// What the policy makes of a proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It becomes a link; `reversed` when it runs from the second candidate to the first.
    Write { reversed: bool },
    /// It stays a proposal.
    Hold(Why),
}

/// What the policy is told beside the decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ground<'a> {
    /// The link: a shared type, or a category as `project.NAME`.
    pub link: &'a str,
    /// The kinds of the two candidates, as they were put: A then B.
    pub kinds: (&'a str, &'a str),
    /// A span of the passage was found, by code, that states it.
    pub has_evidence: bool,
    /// Another passage's proposal denies or disputes the same link between the same two.
    pub disputed_elsewhere: bool,
}

/// The policy (S366): whether a proposal becomes a link. Pure, and the only place that decides.
/// Everything must pass: the ontology names the link; the source asserts it, itself; the decision
/// model is sure, more so of a cause; a span states it; the types join the two ends the way it
/// runs; and, for a cause, no other passage denies it. Whatever the scores, a claim the source
/// denies, disputes, supposes or reports is never a link.
pub fn policy(o: &Ontology, g: &Ground<'_>, d: &Decided) -> Verdict {
    let shared = o.shared_link(g.link);
    if !o.names_link(g.link) || NEVER_CLASSIFIED.contains(&o.edge_base(shared).unwrap_or(shared)) {
        return Verdict::Hold(Why::NotInOntology);
    }
    let family = Family::of_link(o, g.link);
    let causal = family == Some(Family::Causal);
    let line = if causal { CAUSE_AT } else { LINK_AT };
    match d.stance.0 {
        Stance::Denied => return Verdict::Hold(Why::Denied),
        Stance::Disputed => return Verdict::Hold(Why::Disputed),
        Stance::Supposed => return Verdict::Hold(Why::Supposed),
        // "Precedes" never implies "causes": following in time carries a link of time only.
        Stance::Follows if family != Some(Family::Temporal) => {
            return Verdict::Hold(Why::FollowsOnly);
        }
        Stance::Follows | Stance::Asserted => {}
    }
    if d.stance.1 < line {
        return Verdict::Hold(Why::StanceUnsure);
    }
    match d.speaker.0 {
        Speaker::Named => return Verdict::Hold(Why::Reported),
        Speaker::Unclear if causal => return Verdict::Hold(Why::SpeakerUnclear),
        Speaker::Source if causal && d.speaker.1 < line => {
            return Verdict::Hold(Why::SpeakerUnclear);
        }
        Speaker::Source | Speaker::Unclear => {}
    }
    if !d.fits.is_finite() || d.fits < line {
        return Verdict::Hold(if causal {
            Why::UncertainCause
        } else {
            Why::Unsure
        });
    }
    if !g.has_evidence {
        return Verdict::Hold(Why::NoEvidence);
    }
    let forward = o.allows_ends(g.link, g.kinds.0, g.kinds.1);
    let backward = o.allows_ends(g.link, g.kinds.1, g.kinds.0);
    let sure = d.direction.1 >= line;
    let reversed = match d.direction.0 {
        Way::Forward if sure => Some(false),
        Way::Backward if sure => Some(true),
        // It holds both ways alike: one link, the way the types allow. Never for a cause.
        Way::Both if sure && !causal => match (forward, backward) {
            (true, _) => Some(false),
            (false, true) => Some(true),
            (false, false) => return Verdict::Hold(Why::TypesRefuse),
        },
        _ if causal => None,
        // Unsure of the way, and the types allow only one: code takes it.
        _ => match (forward, backward) {
            (true, false) => Some(false),
            (false, true) => Some(true),
            (false, false) => return Verdict::Hold(Why::TypesRefuse),
            (true, true) => None,
        },
    };
    let Some(reversed) = reversed else {
        return Verdict::Hold(Why::DirectionUnclear);
    };
    if !(if reversed { backward } else { forward }) {
        return Verdict::Hold(Why::TypesRefuse);
    }
    if causal && g.disputed_elsewhere {
        return Verdict::Hold(Why::DisputedElsewhere);
    }
    Verdict::Write { reversed }
}

/// A relationship the decisions found between two candidates in one passage.
#[derive(Debug, Clone, PartialEq)]
pub struct Claim<'a> {
    /// The two candidates, as they were put: A then B.
    pub pair: (&'a NodeId, &'a NodeId),
    /// The link: a shared type, or a category as `project.NAME`.
    pub link: &'a str,
    pub decided: Decided,
    pub doc_id: &'a str,
    /// The passage, by the hash of its text.
    pub item: &'a str,
    /// The span of the passage that states it, already found there by code.
    pub evidence: Option<NewEvidence>,
}

/// What decided, and under what.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimBy<'a> {
    pub model: &'a str,
    /// The version the decisions were asked under: the prompts' and the ontology's.
    pub version: &'a str,
}

/// What became of a claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// A link, new or one already there that gained the evidence.
    Written,
    Held(Why),
}

/// A proposal as kept.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkProposal {
    pub from: NodeId,
    /// The shared type.
    pub kind: String,
    pub to: NodeId,
    pub category: Option<String>,
    pub stance: Stance,
    pub speaker: Speaker,
    pub doc_id: String,
    pub item: String,
    pub evidence: Option<(usize, usize, String)>,
    pub version: String,
    pub model: String,
    pub written: bool,
    pub why: String,
    /// What the decision model said, with how sure of each (S376): the figures the policy read.
    pub decision: Value,
}

/// The part a passage's classified links are written under.
pub fn focus_part(item: &str) -> String {
    format!("{FOCUS_PARTS}{item}")
}

/// How the part of every link a classification wrote begins.
pub const FOCUS_PARTS: &str = "focus:";

/// A project's proposals, over its store.
pub struct Proposals<'s> {
    store: &'s ProjectStore,
}

impl<'s> Proposals<'s> {
    /// The project's proposals. Runs their migrations: an existing project gains empty tables and
    /// nothing else of it changes.
    pub fn open(store: &'s ProjectStore) -> Result<Self> {
        store.migrate(crate::MIGRATIONS)?;
        store.migrate(CATEGORY_MIGRATIONS)?;
        store.migrate(PROPOSAL_MIGRATIONS)?;
        Ok(Self { store })
    }

    /// Keeps a claim, and writes its link when the policy passes it. The link is of the shared type,
    /// under the passage's own part, with a reason and its evidence; a category is kept beside it.
    /// The same claim offered again replaces its row. A denial or a dispute of a cause takes back
    /// the cause other passages' proposals had written here, and they stay as proposals.
    pub fn offer(&self, frozen: &Frozen, claim: &Claim<'_>, by: &ClaimBy<'_>) -> Result<Kept> {
        Ok(self.offer_keyed(frozen, claim, by)?.0)
    }

    /// [`Self::offer`], with the key the claim is kept under: what a classification of a passage
    /// hands to [`Self::done`], so that what an earlier one kept and this one did not can go.
    pub fn offer_keyed(
        &self,
        frozen: &Frozen,
        claim: &Claim<'_>,
        by: &ClaimBy<'_>,
    ) -> Result<(Kept, String)> {
        let o = &frozen.ontology;
        let graph = Graph::with_ontology(self.store, o.clone())?;
        let kind_of = |id: &NodeId| -> Result<(String, String)> {
            graph
                .node(id)?
                .map(|n| (n.kind, n.name))
                .ok_or_else(|| GraphError::MissingEnd(id.to_string()))
        };
        let (a, b) = (kind_of(claim.pair.0)?, kind_of(claim.pair.1)?);
        let shared = o.shared_link(claim.link).to_string();
        let category = claim.link.strip_prefix(PROJECT_PREFIX).map(str::to_string);
        let causal = Family::of_link(o, claim.link) == Some(Family::Causal);
        let disputed_elsewhere = !self
            .store
            .db()
            .rows(
                "SELECT 1 FROM link_proposal
                 WHERE type = ?1 AND stance IN ('denied', 'disputed')
                   AND ((from_id = ?2 AND to_id = ?3) OR (from_id = ?3 AND to_id = ?2))
                   AND NOT (doc_id = ?4 AND item = ?5) LIMIT 1",
                &[
                    shared.as_str().into(),
                    claim.pair.0.as_str().into(),
                    claim.pair.1.as_str().into(),
                    claim.doc_id.into(),
                    claim.item.into(),
                ],
            )?
            .is_empty();
        let verdict = policy(
            o,
            &Ground {
                link: claim.link,
                kinds: (&a.0, &b.0),
                has_evidence: claim.evidence.is_some(),
                disputed_elsewhere,
            },
            &claim.decided,
        );
        let reversed = matches!(verdict, Verdict::Write { reversed: true })
            || (matches!(verdict, Verdict::Hold(_)) && claim.decided.direction.0 == Way::Backward);
        let (from, to) = if reversed {
            (claim.pair.1, claim.pair.0)
        } else {
            claim.pair
        };
        let kept = match verdict {
            Verdict::Hold(why) => Kept::Held(why),
            Verdict::Write { .. } => Kept::Written,
        };
        if kept == Kept::Written && claim.evidence.is_none() {
            return Err(GraphError::NoEvidence);
        }
        let (state, why) = match kept {
            Kept::Written => ("written", "every check passed"),
            Kept::Held(why) => ("held", why.words()),
        };
        let span = claim.evidence.as_ref();
        let key = key_of(&[
            from.as_str(),
            &shared,
            to.as_str(),
            category.as_deref().unwrap_or(""),
            claim.doc_id,
            claim.item,
            &span.map_or(String::new(), |e| format!("{}-{}", e.start, e.end)),
            by.version,
        ]);
        let part = graph.for_part(focus_part(claim.item));
        // One transaction: the link, the category beside it and the proposal's row are written
        // whole or not at all, so a failure leaves nothing half done and a repeat finds nothing to
        // undo (S368).
        self.store.db().tx(|tx| -> Result<()> {
            if crate::categories::version_in(tx)?.0 != frozen.n {
                return Err(GraphError::CategoriesMoved);
            }
            if let (Kept::Written, Some(evidence)) = (kept, span) {
                let reason = format!(
                    "Stated in the passage quoted, as the source's own assertion{}{} by {}.",
                    crate::CLASSIFIED_BY,
                    category.as_deref().unwrap_or(&shared),
                    by.model
                );
                part.add_edge_in(
                    tx,
                    &NewEdge {
                        from: from.clone(),
                        kind: shared.clone(),
                        to: to.clone(),
                        reason: Reason::new(reason)?,
                        deterministic: false,
                        evidence: vec![evidence.clone()],
                    },
                )?;
                if let Some(name) = &category {
                    crate::categories::classify_in(
                        tx,
                        frozen,
                        (from, &shared, to),
                        name,
                        by.model,
                        None,
                    )?;
                }
            }
            tx.exec(
                "INSERT OR REPLACE INTO link_proposal
                     (key, from_id, type, to_id, category, stance, speaker, doc_id, item,
                      start_char, end_char, snippet, version, model, decision, state, why, at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, unixepoch())",
                &[
                    key.as_str().into(),
                    from.as_str().into(),
                    shared.as_str().into(),
                    to.as_str().into(),
                    category.as_deref().into(),
                    claim.decided.stance.0.as_str().into(),
                    claim.decided.speaker.0.as_str().into(),
                    claim.doc_id.into(),
                    claim.item.into(),
                    span.map(|e| e.start).into(),
                    span.map(|e| e.end).into(),
                    span.map(|e| e.snippet.as_str()).into(),
                    by.version.into(),
                    by.model.into(),
                    claim.decided.json().to_string().into(),
                    state.into(),
                    why.into(),
                ],
            )?;
            // A cause this passage denies or disputes is uncertain wherever it was written from.
            if causal && matches!(claim.decided.stance.0, Stance::Denied | Stance::Disputed) {
                for r in &tx.rows(
                    "SELECT key, from_id, to_id, item FROM link_proposal
                     WHERE state = 'written' AND type = ?1
                       AND ((from_id = ?2 AND to_id = ?3) OR (from_id = ?3 AND to_id = ?2))",
                    &[
                        shared.as_str().into(),
                        claim.pair.0.as_str().into(),
                        claim.pair.1.as_str().into(),
                    ],
                )? {
                    let edge = format!("{}|{shared}|{}", r.text(1)?, r.text(2)?);
                    take_parts(tx, &focus_part(r.text(3)?), Some(&edge))?;
                    tx.exec(
                        "UPDATE link_proposal SET state = 'held', why = ? WHERE key = ?",
                        &[Why::DisputedElsewhere.words().into(), r.text(0)?.into()],
                    )?;
                }
                tidy(tx)?;
            }
            Ok(())
        })?;
        Ok((kept, key))
    }

    /// The proposals kept, written or held, oldest first.
    pub fn list(&self) -> Result<Vec<LinkProposal>> {
        self.store
            .db()
            .rows(
                "SELECT from_id, type, to_id, category, stance, speaker, doc_id, item, start_char,
                        end_char, snippet, version, model, state, why, decision
                 FROM link_proposal ORDER BY at, key",
                &[],
            )?
            .iter()
            .map(|r| {
                Ok(LinkProposal {
                    from: NodeId::from_stored(r.text(0)?),
                    kind: r.text(1)?.to_string(),
                    to: NodeId::from_stored(r.text(2)?),
                    category: r.opt_text(3)?.map(str::to_string),
                    stance: Stance::parse(r.text(4)?).unwrap_or(Stance::Asserted),
                    speaker: Speaker::parse(r.text(5)?).unwrap_or(Speaker::Unclear),
                    doc_id: r.text(6)?.to_string(),
                    item: r.text(7)?.to_string(),
                    evidence: match (r.opt_int(8)?, r.opt_int(9)?, r.opt_text(10)?) {
                        (Some(s), Some(e), Some(t)) => Some((
                            usize::try_from(s).unwrap_or(0),
                            usize::try_from(e).unwrap_or(0),
                            t.to_string(),
                        )),
                        _ => None,
                    },
                    version: r.text(11)?.to_string(),
                    model: r.text(12)?.to_string(),
                    written: r.text(13)? == "written",
                    why: r.text(14)?.to_string(),
                    decision: serde_json::from_str(r.text(15)?).unwrap_or(Value::Null),
                })
            })
            .collect()
    }

    /// How many proposals are links, and how many are held.
    pub fn counts(&self) -> Result<(usize, usize)> {
        let rows = self.store.db().rows(
            "SELECT coalesce(sum(state = 'written'), 0), coalesce(sum(state = 'held'), 0)
             FROM link_proposal",
            &[],
        )?;
        Ok((
            usize::try_from(rows[0].int(0)?).unwrap_or(0),
            usize::try_from(rows[0].int(1)?).unwrap_or(0),
        ))
    }

    /// The parts that hold up the links classified from a document's passages whose text is among
    /// `items`: handed to the graph beside the readings' own parts, so a map of an unchanged
    /// document takes none back.
    pub fn standing_parts(&self, doc_id: &str, items: &BTreeSet<String>) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for r in &self.store.db().rows(
            "SELECT DISTINCT part FROM graph_link_part
             WHERE doc_id = ? AND substr(part, 1, 6) = 'focus:'",
            &[doc_id.into()],
        )? {
            let part = r.text(0)?;
            if items.contains(&part[6..]) {
                out.push(part.to_string());
            }
        }
        Ok(out)
    }

    /// Whether a passage was classified under `version`.
    pub fn focused(&self, doc_id: &str, item: &str, version: &str) -> Result<bool> {
        Ok(!self
            .store
            .db()
            .rows(
                "SELECT 1 FROM focus_passage
                 WHERE doc_id = ? AND item = ? AND version = ? AND done IS NOT NULL",
                &[doc_id.into(), item.into(), version.into()],
            )?
            .is_empty())
    }

    /// Records that a passage's classification was tried and did not finish; it is tried again.
    pub fn tried(&self, doc_id: &str, item: &str, by: &ClaimBy<'_>) -> Result<()> {
        self.store.db().exec(
            "INSERT INTO focus_passage (doc_id, item, version, model, attempts, at)
             VALUES (?, ?, ?, ?, 1, unixepoch())
             ON CONFLICT (doc_id, item, version) DO UPDATE SET attempts = attempts + 1,
                 model = excluded.model, at = excluded.at",
            &[
                doc_id.into(),
                item.into(),
                by.version.into(),
                by.model.into(),
            ],
        )?;
        Ok(())
    }

    /// Records a passage as classified under `by.version`, with what came of it in a few words:
    /// it is not classified again while its text and that version stand. `kept` are the keys this
    /// classification's claims were kept under. What an earlier classification or a failed try of
    /// the same passage kept and this one did not goes: a link only it wrote is taken back, and a
    /// passage whose cause was held on a denial that is gone is put back in the queue. All of it is
    /// one transaction (S368).
    pub fn done(
        &self,
        doc_id: &str,
        item: &str,
        by: &ClaimBy<'_>,
        outcome: &str,
        kept: &BTreeSet<String>,
    ) -> Result<()> {
        self.store.db().tx(|tx| -> Result<()> {
            let rows = tx.rows(
                "SELECT key, from_id, type, to_id, state, stance FROM link_proposal
                 WHERE doc_id = ? AND item = ?",
                &[doc_id.into(), item.into()],
            )?;
            let mut all = Vec::new();
            for r in &rows {
                all.push(Row {
                    key: r.text(0)?.to_string(),
                    from: r.text(1)?.to_string(),
                    kind: r.text(2)?.to_string(),
                    to: r.text(3)?.to_string(),
                    written: r.text(4)? == "written",
                    against: matches!(r.text(5)?, "denied" | "disputed"),
                });
            }
            let (stay, go): (Vec<&Row>, Vec<&Row>) = all.iter().partition(|r| kept.contains(&r.key));
            for g in go {
                let same_pair = |s: &&Row| {
                    s.kind == g.kind
                        && ((s.from == g.from && s.to == g.to) || (s.from == g.to && s.to == g.from))
                };
                let still_written = stay
                    .iter()
                    .any(|s| s.written && s.kind == g.kind && s.from == g.from && s.to == g.to);
                if g.written && !still_written {
                    let edge = format!("{}|{}|{}", g.from, g.kind, g.to);
                    take_parts(tx, &focus_part(item), Some(&edge))?;
                }
                if g.against && !stay.iter().any(|s| s.against && same_pair(s)) {
                    ask_again(tx, (&g.from, &g.kind, &g.to))?;
                }
                tx.exec(
                    "DELETE FROM link_proposal WHERE key = ?",
                    &[g.key.as_str().into()],
                )?;
            }
            tx.exec(
                "DELETE FROM focus_passage WHERE doc_id = ? AND item = ? AND version <> ?",
                &[doc_id.into(), item.into(), by.version.into()],
            )?;
            tx.exec(
                "INSERT INTO focus_passage (doc_id, item, version, model, attempts, done, outcome, at)
                 VALUES (?, ?, ?, ?, 1, unixepoch(), ?, unixepoch())
                 ON CONFLICT (doc_id, item, version) DO UPDATE SET done = unixepoch(),
                     outcome = excluded.outcome, model = excluded.model, at = excluded.at",
                &[
                    doc_id.into(),
                    item.into(),
                    by.version.into(),
                    by.model.into(),
                    outcome.into(),
                ],
            )?;
            tidy(tx)
        })
    }

    /// How often a passage's classification was tried without finishing under `version`.
    pub fn attempts(&self, doc_id: &str, item: &str, version: &str) -> Result<i64> {
        Ok(self
            .store
            .db()
            .rows(
                "SELECT attempts FROM focus_passage
                 WHERE doc_id = ? AND item = ? AND version = ? AND done IS NULL",
                &[doc_id.into(), item.into(), version.into()],
            )?
            .first()
            .map(|r| r.int(0))
            .transpose()?
            .unwrap_or(0))
    }

    /// Drops what is kept for passages whose text is no longer in the project: the graph took their
    /// links back when the text changed. What depended on a claim that goes is queued (S368): a
    /// cause held because a passage that is gone denied or disputed it is asked about again. One
    /// transaction.
    pub fn keep_only(&self, standing: &BTreeSet<(String, String)>) -> Result<usize> {
        self.store.db().tx(|tx| -> Result<usize> {
            let mut gone = 0;
            for r in &tx.rows(
                "SELECT DISTINCT doc_id, item, from_id, type, to_id FROM link_proposal
                 WHERE stance IN ('denied', 'disputed')",
                &[],
            )? {
                if !standing.contains(&(r.text(0)?.to_string(), r.text(1)?.to_string())) {
                    ask_again(tx, (r.text(2)?, r.text(3)?, r.text(4)?))?;
                }
            }
            for table in ["link_proposal", "focus_passage"] {
                let rows = tx.rows(&format!("SELECT DISTINCT doc_id, item FROM {table}"), &[])?;
                for r in &rows {
                    let (doc, item) = (r.text(0)?, r.text(1)?);
                    if !standing.contains(&(doc.to_string(), item.to_string())) {
                        gone += tx.exec(
                            &format!("DELETE FROM {table} WHERE doc_id = ? AND item = ?"),
                            &[doc.into(), item.into()],
                        )?;
                    }
                }
            }
            Ok(gone)
        })
    }
}

/// One kept claim of a passage, as [`Proposals::done`] sorts them.
struct Row {
    key: String,
    from: String,
    kind: String,
    to: String,
    written: bool,
    /// The passage denied or disputed the link.
    against: bool,
}

/// Puts back in the queue each passage whose claim of this link, either way round, is held because
/// another passage denied or disputed it: that denial is going.
fn ask_again(tx: &Tx<'_>, (from, kind, to): (&str, &str, &str)) -> Result<()> {
    tx.exec(
        "UPDATE focus_passage SET done = NULL, attempts = 0
         WHERE EXISTS (SELECT 1 FROM link_proposal h
             WHERE h.doc_id = focus_passage.doc_id AND h.item = focus_passage.item
               AND h.state = 'held' AND h.why = ?1 AND h.type = ?2
               AND ((h.from_id = ?3 AND h.to_id = ?4) OR (h.from_id = ?4 AND h.to_id = ?3)))",
        &[
            Why::DisputedElsewhere.words().into(),
            kind.into(),
            from.into(),
            to.into(),
        ],
    )?;
    Ok(())
}

fn key_of(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0]);
    }
    hex::encode(h.finalize())
}

/// Evidence nothing cites any more, and categories kept for links that are gone.
fn tidy(tx: &Tx<'_>) -> Result<()> {
    tx.exec(
        "DELETE FROM evidence
         WHERE NOT EXISTS (SELECT 1 FROM graph_node_evidence ne WHERE ne.evidence_id = evidence.id)
           AND NOT EXISTS (SELECT 1 FROM graph_edge e, json_each(e.evidence_ids) j
                           WHERE j.value = evidence.id)",
        &[],
    )?;
    tx.exec(
        "DELETE FROM category_fact WHERE NOT EXISTS (SELECT 1 FROM graph_edge e
             WHERE e.from_id = category_fact.from_id AND e.type = category_fact.type
               AND e.to_id = category_fact.to_id)",
        &[] as &[Val],
    )?;
    Ok(())
}

/// The way back (S366): every link only a classification made is taken back, a quote a reading also
/// holds stays, and the proposals' tables are taken away. The file is then as a build from before
/// proposals made it.
pub fn forget_proposals(store: &ProjectStore) -> Result<()> {
    Proposals::open(store)?;
    store.db().tx(|tx| -> Result<()> {
        take_parts(tx, "focus:", None)?;
        tidy(tx)
    })?;
    for sql in [
        "DROP TABLE IF EXISTS link_proposal",
        "DROP TABLE IF EXISTS focus_passage",
        "DELETE FROM store_migration WHERE owner = 'proposals'",
    ] {
        store.db().exec(sql, &[])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
