//! Links as proposals (S366, ADR 0125): a relationship the decision model classified between two
//! candidate things is first a proposal, and becomes a link only when code's policy, the types, the
//! evidence and the ontology all pass, more strictly for a cause than for anything else.
//!
//! - **What a source claims is kept apart from what is established.** A proposal keeps how the
//!   source puts it (asserted, supposed, denied, disputed, only following in time) and who says it.
//!   A denied, a reported, a supposed and an uncertain claim stay here, and never reach the map.
//! - **Claims that conflict are both kept.** A proposal is keyed by its ends, its link, its passage,
//!   its evidence and the version of the ontology it was decided under, so two sources that
//!   disagree are two rows. A link another source denies or disputes stays a proposal, whichever
//!   came first, and so does a link a reading wrote (S382): the same two are matched through every
//!   name joined to each as the same.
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
use crate::{Graph, GraphError, NewEdge, NewEvidence, NewNode, NodeId, Ontology, Reason, Result};
use cc_store::{Migrations, ProjectStore, Tx, Val};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// The proposals' own tables. Append a step; never edit one.
pub const PROPOSAL_MIGRATIONS: Migrations = (
    "proposals",
    &[
        "CREATE TABLE link_proposal (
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
       );",
        "ALTER TABLE link_proposal ADD COLUMN ends TEXT CHECK (ends IS NULL OR json_valid(ends));",
        person::TABLE,
    ],
);

/// At or above this an answer is sure enough to act on (`assumption`, calibrated in arc D5).
pub const LINK_AT: f64 = 0.7;
/// The stricter line every answer about a cause must reach (`assumption`, calibrated in arc D5).
pub const CAUSE_AT: f64 = 0.85;
/// Below this a link type is not said of the pair at all, and nothing is kept (`assumption`).
pub const MAYBE_AT: f64 = 0.5;

/// How sure a denial must be to hold a link that is no cause, written by another passage or by a
/// reading (S382, `assumption`). A cause is held on any denial.
pub const DENIAL_AT: f64 = LINK_AT;

/// The item a reading's link held on a denial is kept under (S382), before the reading's part.
const READ_ITEM: &str = "read:";

/// The words a link held on another passage's denial was kept with before S382, when only a cause
/// was: still read, so a hold kept then is let go as one kept now is.
const DISPUTED_ELSEWHERE_BEFORE: &str = "a cause another passage denies or disputes";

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
    /// A link another passage denies or disputes (S382: any link, a reading's too).
    DisputedElsewhere,
    /// The person said it is no cause (S428).
    TurnedDown,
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
            Why::DisputedElsewhere => "a link another passage denies or disputes",
            Why::TurnedDown => "you said it is not a cause",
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
    /// Another passage's proposal denies or disputes the same link between the same two, or between
    /// names joined to them as the same, sure enough to hold it ([`DENIAL_AT`]).
    pub disputed_elsewhere: bool,
}

/// The policy (S366): whether a proposal becomes a link. Pure, and the only place that decides.
/// Everything must pass: the ontology names the link; the source asserts it, itself; the decision
/// model is sure, more so of a cause; a span states it; the types join the two ends the way it
/// runs; and no other passage denies it (S382: any link, not only a cause). Whatever the scores, a
/// claim the source denies, disputes, supposes or reports is never a link.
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
    if g.disputed_elsewhere {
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
    /// The two ends' names, from and to, where the claim brought them (S426): one that is held may
    /// be the only place they are kept.
    pub names: Option<(String, String)>,
}

/// What a claim brings beside itself (S426).
#[derive(Debug, Clone, Copy, Default)]
pub struct Brings<'a> {
    /// The quotes it stands on beside its own: a decision and its reason may be given paragraphs
    /// apart, and the link then holds both.
    pub also: &'a [NewEvidence],
    /// Its two ends, A then B, and the part they are written under, where the claim is what names
    /// them. They go into the map with their link and never without it: a held claim keeps their
    /// names in its own row, so nothing stands in the map that no link joins.
    pub ends: Option<([&'a NewNode; 2], &'a str)>,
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
    /// The same claim offered again replaces its row. A denial or a dispute sure enough to hold
    /// ([`DENIAL_AT`]; any of a cause) takes back that link between the two, or between names
    /// joined to them as the same: what other passages' proposals wrote, and what a reading wrote,
    /// each kept as a held proposal (S382).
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
        self.offer_with(frozen, claim, by, Brings::default())
    }

    /// [`Self::offer_keyed`], with what the claim brings beside itself (S426).
    pub fn offer_with(
        &self,
        frozen: &Frozen,
        claim: &Claim<'_>,
        by: &ClaimBy<'_>,
        brings: Brings<'_>,
    ) -> Result<(Kept, String)> {
        let o = &frozen.ontology;
        let graph = Graph::with_ontology(self.store, o.clone())?;
        let kind_of = |id: &NodeId, at: usize| -> Result<(String, String)> {
            if let Some((ends, _)) = brings.ends {
                let end = ends[at];
                if crate::normalise(&end.name).is_empty() {
                    return Err(GraphError::EmptyName);
                }
                if o.apex(&end.kind).is_none() {
                    return Err(GraphError::TypeNotAllowed(end.kind.clone()));
                }
                return Ok((end.kind.clone(), end.name.trim().to_string()));
            }
            graph
                .node(id)?
                .map(|n| (n.kind, n.name))
                .ok_or_else(|| GraphError::MissingEnd(id.to_string()))
        };
        let (a, b) = (kind_of(claim.pair.0, 0)?, kind_of(claim.pair.1, 1)?);
        let shared = o.shared_link(claim.link).to_string();
        let category = claim.link.strip_prefix(PROJECT_PREFIX).map(str::to_string);
        let causal = Family::of_link(o, claim.link) == Some(Family::Causal);
        let (ends_a, ends_b) = self
            .store
            .db()
            .tx(|tx| ends_in(tx, claim.pair.0.as_str(), claim.pair.1.as_str()))?;
        let disputed_elsewhere = self.store.db().tx(|tx| {
            denied_in(
                tx,
                &shared,
                (&ends_a, &ends_b),
                Some((claim.doc_id, claim.item)),
            )
        })?;
        // A denial or a dispute of this passage's own, sure enough to hold the link elsewhere.
        let against = matches!(claim.decided.stance.0, Stance::Denied | Stance::Disputed);
        let holds = against && (causal || claim.decided.stance.1 >= DENIAL_AT);
        let mut verdict = policy(
            o,
            &Ground {
                link: claim.link,
                kinds: (&a.0, &b.0),
                has_evidence: claim.evidence.is_some(),
                disputed_elsewhere,
            },
            &claim.decided,
        );
        // The person's no stands over any answer of a model (S428).
        if causal
            && let Verdict::Write { reversed } = verdict
            && self.store.db().tx(|tx| {
                let ends = if reversed {
                    (ends_b.as_slice(), ends_a.as_slice())
                } else {
                    (ends_a.as_slice(), ends_b.as_slice())
                };
                person::turned_down_in(tx, ends)
            })?
        {
            verdict = Verdict::Hold(Why::TurnedDown);
        }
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
        let named = brings.ends.map(|_| {
            let end = |(kind, name): &(String, String)| json!({ "kind": kind, "name": name });
            let (from, to) = if reversed { (&b, &a) } else { (&a, &b) };
            json!({ "from": end(from), "to": end(to) }).to_string()
        });
        let of_ends = match brings.ends {
            Some((ends, part)) => Some((
                ends,
                Graph::with_ontology(self.store, o.clone())?.for_part(part.to_string()),
            )),
            None => None,
        };
        let part = graph.for_part(focus_part(claim.item));
        // One transaction: the link, the category beside it and the proposal's row are written
        // whole or not at all, so a failure leaves nothing half done and a repeat finds nothing to
        // undo (S368).
        self.store.db().tx(|tx| -> Result<()> {
            if crate::categories::version_in(tx)?.0 != frozen.n {
                return Err(GraphError::CategoriesMoved);
            }
            if let (Kept::Written, Some(evidence)) = (kept, span) {
                if let Some((ends, under)) = &of_ends {
                    for end in ends {
                        under.add_node_in(tx, end)?;
                    }
                }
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
                        evidence: std::iter::once(evidence)
                            .chain(brings.also)
                            .cloned()
                            .collect(),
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
                      start_char, end_char, snippet, version, model, decision, state, why, ends, at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, unixepoch())",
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
                    decision_json(&claim.decided, against.then_some(holds))
                        .to_string()
                        .into(),
                    state.into(),
                    why.into(),
                    named.as_deref().into(),
                ],
            )?;
            // A link this passage denies or disputes, sure enough, is held wherever it was written
            // from: by another passage's proposal or by a reading (S382).
            if holds {
                hold_in(tx, &shared, (&ends_a, &ends_b), (claim.doc_id, claim.item))?;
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
                        end_char, snippet, version, model, state, why, decision, ends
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
                    names: r.opt_text(16)?.and_then(|t| {
                        let ends: Value = serde_json::from_str(t).ok()?;
                        let name = |at: &str| Some(ends.pointer(at)?.as_str()?.to_string());
                        Some((name("/from/name")?, name("/to/name")?))
                    }),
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

    /// Takes back what a passage's failed tries under `by.version` wrote, once its last try failed
    /// (S385): it is not tried again while its text and that version stand, and an earlier version's
    /// classification stays. Gives back the readings' parts to read again, as [`Proposals::done`].
    pub fn gave_up(
        &self,
        doc_id: &str,
        item: &str,
        by: &ClaimBy<'_>,
    ) -> Result<Vec<(String, String)>> {
        self.store.db().tx(|tx| -> Result<Vec<(String, String)>> {
            let released = take_back(tx, doc_id, item, Keep::NotOf(by.version))?;
            tidy(tx)?;
            Ok(released)
        })
    }

    /// Whether another passage than `except` (a document and its passage) denies or disputes a link
    /// of `kind` between the identities of `from` and `to`, as the policy asks it (S387).
    pub fn denied_elsewhere(
        &self,
        kind: &str,
        (from, to): (&NodeId, &NodeId),
        except: (&str, &str),
    ) -> Result<bool> {
        self.store.db().tx(|tx| -> Result<bool> {
            let (a, b) = ends_in(tx, from.as_str(), to.as_str())?;
            denied_in(tx, kind, (&a, &b), Some(except))
        })
    }

    /// Holds a link a category found as a proposal, not written, because another passage denies it
    /// (S387): listed with why, as a reading's link held on a denial is, and let go as it is.
    #[allow(clippy::too_many_arguments)]
    pub fn hold_example(
        &self,
        category: &str,
        item: &str,
        (from, kind, to): (&NodeId, &str, &NodeId),
        doc_id: &str,
        (start, end, snippet): (usize, usize, &str),
        model: &str,
    ) -> Result<()> {
        let part = format!("cat:{category}:{item}");
        self.store.db().exec(
            "INSERT OR REPLACE INTO link_proposal
                 (key, from_id, type, to_id, category, stance, speaker, doc_id, item,
                  start_char, end_char, snippet, version, model, decision, state, why, at)
             VALUES (?, ?, ?, ?, ?, 'asserted', 'source', ?, ?, ?, ?, ?, ?, ?, ?, 'held', ?,
                     unixepoch())",
            &[
                key_of(&[from.as_str(), kind, to.as_str(), "read", doc_id, &part]).into(),
                from.as_str().into(),
                kind.into(),
                to.as_str().into(),
                category.into(),
                doc_id.into(),
                format!("{READ_ITEM}{part}").into(),
                i64::try_from(start).unwrap_or(i64::MAX).into(),
                i64::try_from(end).unwrap_or(i64::MAX).into(),
                snippet.into(),
                part.as_str().into(),
                model.into(),
                json!({ "category": category }).to_string().into(),
                Why::DisputedElsewhere.words().into(),
            ],
        )?;
        Ok(())
    }

    /// Records a passage as classified under `by.version`, with what came of it in a few words:
    /// it is not classified again while its text and that version stand. `kept` are the keys this
    /// classification's claims were kept under. What an earlier classification or a failed try of
    /// the same passage kept and this one did not goes: a link only it wrote is taken back, and a
    /// passage whose link was held on a denial that is gone is put back in the queue. All of it is
    /// one transaction (S368). Gives back the readings' parts to read again: those of a reading's
    /// link that no denial holds any more (S382).
    pub fn done(
        &self,
        doc_id: &str,
        item: &str,
        by: &ClaimBy<'_>,
        outcome: &str,
        kept: &BTreeSet<String>,
    ) -> Result<Vec<(String, String)>> {
        self.store.db().tx(|tx| -> Result<Vec<(String, String)>> {
            let released = take_back(tx, doc_id, item, Keep::Keys(kept))?;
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
            tidy(tx)?;
            Ok(released)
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
    /// link held because a passage that is gone denied or disputed it is asked about again. A
    /// reading's link held on a denial (S382) is kept while its part is among `reading`, the
    /// readings' parts that stand, by document; once no denial holds it, its part is given back to
    /// be read again. One transaction: says how many rows went, and the parts to read again.
    pub fn keep_only(
        &self,
        standing: &BTreeSet<(String, String)>,
        reading: &BTreeSet<(String, String)>,
    ) -> Result<(usize, Vec<(String, String)>)> {
        self.store
            .db()
            .tx(|tx| -> Result<(usize, Vec<(String, String)>)> {
                let mut gone = 0;
                let mut against_gone = Vec::new();
                for r in &tx.rows(
                    "SELECT DISTINCT doc_id, item, from_id, type, to_id FROM link_proposal
                 WHERE stance IN ('denied', 'disputed')",
                    &[],
                )? {
                    if !standing.contains(&(r.text(0)?.to_string(), r.text(1)?.to_string())) {
                        let ends = (r.text(2)?, r.text(3)?, r.text(4)?);
                        ask_again(tx, ends)?;
                        against_gone.push((
                            ends.0.to_string(),
                            ends.1.to_string(),
                            ends.2.to_string(),
                        ));
                    }
                }
                for table in ["link_proposal", "focus_passage"] {
                    let rows =
                        tx.rows(&format!("SELECT DISTINCT doc_id, item FROM {table}"), &[])?;
                    for r in &rows {
                        let (doc, item) = (r.text(0)?, r.text(1)?);
                        let stands = match item.strip_prefix(READ_ITEM) {
                            Some(part) => reading.contains(&(doc.to_string(), part.to_string())),
                            None => standing.contains(&(doc.to_string(), item.to_string())),
                        };
                        if !stands {
                            gone += tx.exec(
                                &format!("DELETE FROM {table} WHERE doc_id = ? AND item = ?"),
                                &[doc.into(), item.into()],
                            )?;
                        }
                    }
                }
                let mut released = Vec::new();
                for (from, kind, to) in &against_gone {
                    released.extend(release_in(tx, (from, kind, to))?);
                }
                Ok((gone, released))
            })
    }

    /// Holds every link a denial or a dispute sure enough to hold stands against (S382), written by
    /// a reading or by another passage's proposal, matched through names joined as the same: what a
    /// reading wrote since, or a join made since, is held as a denial already kept holds. First lets
    /// go of each hold no such denial stands against now, as a join undone since leaves it: its
    /// passage is asked again, or its reading's part read again. Code alone, one transaction; says
    /// how many ties were held, and the readings' parts to read again.
    pub fn hold_denied(&self) -> Result<(usize, Vec<(String, String)>)> {
        self.store
            .db()
            .tx(|tx| -> Result<(usize, Vec<(String, String)>)> {
                let released = release_unheld(tx)?;
                let mut held = 0;
                let mut seen = BTreeSet::new();
                for r in &tx.rows(
                    "SELECT from_id, type, to_id, decision, doc_id, item FROM link_proposal
                     WHERE stance IN ('denied', 'disputed')",
                    &[],
                )? {
                    let decision: Value = serde_json::from_str(r.text(3)?).unwrap_or(Value::Null);
                    if !holds_of(&decision) {
                        continue;
                    }
                    let (from, kind, to) = (r.text(0)?, r.text(1)?, r.text(2)?);
                    let by = (r.text(4)?, r.text(5)?);
                    let (a, b) = ends_in(tx, from, to)?;
                    if seen.insert((kind.to_string(), a.clone(), b.clone(), by)) {
                        held += hold_in(tx, kind, (&a, &b), by)?;
                    }
                }
                if held > 0 || !released.is_empty() {
                    tidy(tx)?;
                }
                Ok((held, released))
            })
    }
}

impl Graph<'_> {
    /// The links a reading wrote between two things, either way, or between names joined to each
    /// as the same (S382): each type once, held up by a part of a reading, neither a classification
    /// nor a category, or held on a denial, by a reading of a document other than `elsewhere` (the
    /// passage's own): another document may deny or correct a link, and its own document stated it.
    /// What a passage may then be asked again only for how it puts them: the same whether held or
    /// not, so a hold never makes it asked afresh. Only reads.
    pub fn read_links_between(
        &self,
        a: &NodeId,
        b: &NodeId,
        elsewhere: &str,
    ) -> Result<Vec<String>> {
        self.store.db().tx(|tx| -> Result<Vec<String>> {
            let (ends_a, ends_b) = ends_in(tx, a.as_str(), b.as_str())?;
            let mut out = BTreeSet::new();
            let kept = !tx
                .rows(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'link_proposal'",
                    &[],
                )?
                .is_empty();
            if kept {
                for r in &tx.rows(
                    "SELECT from_id, type, to_id FROM link_proposal
                     WHERE substr(item, 1, 5) = ?1 AND doc_id <> ?2",
                    &[READ_ITEM.into(), elsewhere.into()],
                )? {
                    if joins((&ends_a, &ends_b), r.text(0)?, r.text(2)?) {
                        out.insert(r.text(1)?.to_string());
                    }
                }
            }
            for r in &tx.rows(
                "SELECT e.from_id, e.type, e.to_id FROM graph_edge e
                 WHERE e.type <> 'SAME_AS' AND EXISTS (SELECT 1 FROM graph_link_part p
                     WHERE p.kind = 'edge' AND p.item = e.from_id || '|' || e.type || '|' || e.to_id
                       AND substr(p.part, 1, 6) <> 'focus:' AND p.doc_id <> ?1)",
                &[elsewhere.into()],
            )? {
                if joins((&ends_a, &ends_b), r.text(0)?, r.text(2)?) {
                    out.insert(r.text(1)?.to_string());
                }
            }
            Ok(out.into_iter().collect())
        })
    }

    /// Whether a written "decided" link runs from `who` to `what`, or between names joined to each
    /// as the same, whoever wrote it (S393): the map already says who made that decision. A held
    /// link is out of the map, so it does not count. Only reads.
    pub fn decided(&self, who: &NodeId, what: &NodeId) -> Result<bool> {
        self.store.db().tx(|tx| -> Result<bool> {
            let (whos, whats) = ends_in(tx, who.as_str(), what.as_str())?;
            for r in &tx.rows(
                "SELECT from_id, to_id FROM graph_edge WHERE type = 'DECIDED'",
                &[],
            )? {
                let (from, to) = (r.text(0)?, r.text(1)?);
                if whos.iter().any(|x| x == from) && whats.iter().any(|x| x == to) {
                    return Ok(true);
                }
            }
            Ok(false)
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
/// another passage denied or disputed it: that denial is going. Matched through names joined as the
/// same, as [`hold_in`] holds them, so a claim held through a join is asked again too.
fn ask_again(tx: &Tx<'_>, (from, kind, to): (&str, &str, &str)) -> Result<()> {
    let (a, b) = ends_in(tx, from, to)?;
    for r in &tx.rows(
        "SELECT DISTINCT doc_id, item, from_id, to_id FROM link_proposal
         WHERE state = 'held' AND why IN (?, ?) AND type = ?",
        &[
            Why::DisputedElsewhere.words().into(),
            DISPUTED_ELSEWHERE_BEFORE.into(),
            kind.into(),
        ],
    )? {
        if joins((&a, &b), r.text(2)?, r.text(3)?) {
            tx.exec(
                "UPDATE focus_passage SET done = NULL, attempts = 0 WHERE doc_id = ? AND item = ?",
                &[r.text(0)?.into(), r.text(1)?.into()],
            )?;
        }
    }
    Ok(())
}

/// Lets go of each link held because another passage denied or disputed it, once no denial or
/// dispute that holds stands against it, matched through names joined as the same: the join it was
/// held through was undone since, or the denial went. A passage's claim is asked again, and the
/// policy decides it afresh; a reading's link goes from the held list, its part given back, by
/// document, to be read again. Says which parts.
fn release_unheld(tx: &Tx<'_>) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for r in &tx.rows(
        "SELECT from_id, type, to_id, doc_id, item FROM link_proposal
         WHERE state = 'held' AND why IN (?, ?)",
        &[
            Why::DisputedElsewhere.words().into(),
            DISPUTED_ELSEWHERE_BEFORE.into(),
        ],
    )? {
        let (from, kind, to) = (r.text(0)?, r.text(1)?, r.text(2)?);
        let (doc, item) = (r.text(3)?, r.text(4)?);
        if item.starts_with(READ_ITEM) {
            out.extend(release_in(tx, (from, kind, to))?);
            continue;
        }
        let (a, b) = ends_in(tx, from, to)?;
        // As the policy asks it: a denial of the passage's own never holds its claim.
        if !denied_in(tx, kind, (&a, &b), Some((doc, item)))? {
            ask_again(tx, (from, kind, to))?;
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// The two ends of a link, each with every name joined to it as the same (S382), as stored ids.
fn ends_in(tx: &Tx<'_>, a: &str, b: &str) -> Result<(Vec<String>, Vec<String>)> {
    let class = |id: &str| -> Result<Vec<String>> {
        Ok(crate::identity::class_in(tx, &NodeId::from_stored(id))?
            .into_iter()
            .map(|n| n.as_str().to_string())
            .collect())
    };
    Ok((class(a)?, class(b)?))
}

/// Whether a link joins the two identities, either way round.
fn joins(ends: (&[String], &[String]), from: &str, to: &str) -> bool {
    let has = |side: &[String], id: &str| side.iter().any(|x| x == id);
    (has(ends.0, from) && has(ends.1, to)) || (has(ends.0, to) && has(ends.1, from))
}

/// A claim's decisions as kept, and for a denial or a dispute whether it is sure enough to hold the
/// link elsewhere (S382).
fn decision_json(d: &Decided, holds: Option<bool>) -> Value {
    let mut v = d.json();
    if let (Some(h), Some(o)) = (holds, v.as_object_mut()) {
        o.insert("holds".into(), Value::Bool(h));
    }
    v
}

/// Whether a kept denial or dispute holds the link elsewhere: as it was decided when kept, or, for
/// one kept before S382, when sure at [`DENIAL_AT`].
fn holds_of(decision: &Value) -> bool {
    decision
        .get("holds")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            decision
                .pointer("/stance/1")
                .and_then(Value::as_f64)
                .is_some_and(|p| p >= DENIAL_AT)
        })
}

/// Whether a denial or a dispute that holds stands against `kind` between the two identities, from
/// a passage other than `except`.
fn denied_in(
    tx: &Tx<'_>,
    kind: &str,
    ends: (&[String], &[String]),
    except: Option<(&str, &str)>,
) -> Result<bool> {
    for r in &tx.rows(
        "SELECT from_id, to_id, doc_id, item, decision FROM link_proposal
         WHERE type = ? AND stance IN ('denied', 'disputed')",
        &[kind.into()],
    )? {
        if except.is_some_and(|(d, i)| {
            r.text(2).is_ok_and(|x| x == d) && r.text(3).is_ok_and(|x| x == i)
        }) {
            continue;
        }
        let decision: Value = serde_json::from_str(r.text(4)?).unwrap_or(Value::Null);
        if joins(ends, r.text(0)?, r.text(1)?) && holds_of(&decision) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Holds `kind` between the two identities (S382): each link another passage's proposal wrote is
/// taken back and its row held; each tie of a link a reading wrote is taken back and kept as a held
/// proposal of its own, under its document and the reading's part, to be read again once no denial
/// holds it, and a category's own quotes with them (S387). `by` is the passage that denies it: what that
/// passage states itself is never held by its own denial, as the policy weighs it. Says how many
/// ties were held.
fn hold_in(
    tx: &Tx<'_>,
    kind: &str,
    ends: (&[String], &[String]),
    by: (&str, &str),
) -> Result<usize> {
    let mut held = 0;
    for r in &tx.rows(
        "SELECT key, from_id, to_id, item, doc_id FROM link_proposal
         WHERE state = 'written' AND type = ?",
        &[kind.into()],
    )? {
        let (from, to) = (r.text(1)?, r.text(2)?);
        if !joins(ends, from, to) || (r.text(4)?, r.text(3)?) == by {
            continue;
        }
        let edge = format!("{from}|{kind}|{to}");
        take_parts(tx, &focus_part(r.text(3)?), Some(&edge))?;
        tx.exec(
            "UPDATE link_proposal SET state = 'held', why = ? WHERE key = ?",
            &[Why::DisputedElsewhere.words().into(), r.text(0)?.into()],
        )?;
        held += 1;
    }
    for e in &tx.rows(
        "SELECT from_id, to_id FROM graph_edge WHERE type = ?",
        &[kind.into()],
    )? {
        let (from, to) = (e.text(0)?.to_string(), e.text(1)?.to_string());
        if !joins(ends, &from, &to) {
            continue;
        }
        let edge = format!("{from}|{kind}|{to}");
        let ties = tx.rows(
            "SELECT p.doc_id, p.part, p.evidence_id, v.start_char, v.end_char, v.snippet
             FROM graph_link_part p LEFT JOIN evidence v ON v.id = p.evidence_id
             WHERE p.kind = 'edge' AND p.item = ?
               AND substr(p.part, 1, 6) <> 'focus:'",
            &[edge.as_str().into()],
        )?;
        let mut parts = BTreeSet::new();
        for t in &ties {
            let (doc, part, evidence) = (t.text(0)?, t.text(1)?, t.text(2)?);
            tx.exec(
                "INSERT OR REPLACE INTO link_proposal
                     (key, from_id, type, to_id, category, stance, speaker, doc_id, item,
                      start_char, end_char, snippet, version, model, decision, state, why, at)
                 VALUES (?, ?, ?, ?, NULL, 'asserted', 'source', ?, ?, ?, ?, ?, ?, 'the reading',
                         ?, 'held', ?, unixepoch())",
                &[
                    key_of(&[&from, kind, &to, "read", doc, part, evidence]).into(),
                    from.as_str().into(),
                    kind.into(),
                    to.as_str().into(),
                    doc.into(),
                    format!("{READ_ITEM}{part}").into(),
                    t.opt_int(3)?.into(),
                    t.opt_int(4)?.into(),
                    t.opt_text(5)?.into(),
                    part.into(),
                    json!({ "read": part }).to_string().into(),
                    Why::DisputedElsewhere.words().into(),
                ],
            )?;
            parts.insert(part.to_string());
            held += 1;
        }
        for part in &parts {
            take_parts(tx, part, Some(&edge))?;
        }
    }
    Ok(held)
}

/// Lets go of the readings' links of `kind` held between the two identities of `ends` (S382), once
/// no denial or dispute that holds stands against them: their rows go, and their parts are given
/// back, by document, to be read again.
fn release_in(tx: &Tx<'_>, (from, kind, to): (&str, &str, &str)) -> Result<Vec<(String, String)>> {
    let (a, b) = ends_in(tx, from, to)?;
    if denied_in(tx, kind, (&a, &b), None)? {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for r in &tx.rows(
        "SELECT key, from_id, to_id, doc_id, item FROM link_proposal
         WHERE type = ? AND substr(item, 1, 5) = ?",
        &[kind.into(), READ_ITEM.into()],
    )? {
        if !joins((&a, &b), r.text(1)?, r.text(2)?) {
            continue;
        }
        tx.exec(
            "DELETE FROM link_proposal WHERE key = ?",
            &[r.text(0)?.into()],
        )?;
        let part = r.text(4)?.strip_prefix(READ_ITEM).unwrap_or_default();
        // A category's own quote is no reading to give back (S387): its passage waits again in
        // the categories' queue, to be found again by the next map's look.
        if let Some((_, item)) = part.strip_prefix("cat:").and_then(|p| p.split_once(':')) {
            tx.exec(
                "UPDATE category_unknown SET settled = NULL, attempts = 0
                 WHERE doc_id = ? AND item = ?",
                &[r.text(3)?.into(), item.into()],
            )?;
            continue;
        }
        out.push((r.text(3)?.to_string(), part.to_string()));
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Takes back the links the focus step classified into the category `name` (S387), as it is taken
/// back: a link only they wrote goes, and their passages are asked again under the categories that
/// stand. Gives how many written links went.
pub(crate) fn take_back_category(tx: &Tx<'_>, name: &str) -> Result<usize> {
    if tx
        .rows(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'link_proposal'",
            &[],
        )?
        .is_empty()
    {
        return Ok(0);
    }
    let written = tx.rows(
        "SELECT COUNT(*) FROM link_proposal WHERE category = ? AND state = 'written'",
        &[name.into()],
    )?[0]
        .int(0)?;
    for r in &tx.rows(
        "SELECT DISTINCT doc_id, item FROM link_proposal WHERE category = ?",
        &[name.into()],
    )? {
        let (doc, item) = (r.text(0)?, r.text(1)?);
        let mut keep = BTreeSet::new();
        for k in &tx.rows(
            "SELECT key FROM link_proposal
             WHERE doc_id = ? AND item = ? AND (category IS NULL OR category <> ?)",
            &[doc.into(), item.into(), name.into()],
        )? {
            keep.insert(k.text(0)?.to_string());
        }
        take_back(tx, doc, item, Keep::Keys(&keep))?;
        tx.exec(
            "UPDATE focus_passage SET done = NULL, attempts = 0 WHERE doc_id = ? AND item = ?",
            &[doc.into(), item.into()],
        )?;
    }
    Ok(usize::try_from(written).unwrap_or(0))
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
/// proposals made it, once the readings' parts given back, whose links a denial held (S382), are
/// read again.
pub fn forget_proposals(store: &ProjectStore) -> Result<Vec<(String, String)>> {
    Proposals::open(store)?;
    let held = store.db().tx(|tx| -> Result<Vec<(String, String)>> {
        take_parts(tx, "focus:", None)?;
        tidy(tx)?;
        let mut out = Vec::new();
        for r in &tx.rows(
            "SELECT DISTINCT doc_id, item FROM link_proposal WHERE substr(item, 1, 5) = ?",
            &[READ_ITEM.into()],
        )? {
            let part = r.text(1)?.strip_prefix(READ_ITEM).unwrap_or_default();
            out.push((r.text(0)?.to_string(), part.to_string()));
        }
        Ok(out)
    })?;
    for sql in [
        "DROP TABLE IF EXISTS cause_answer",
        "DROP TABLE IF EXISTS link_proposal",
        "DROP TABLE IF EXISTS focus_passage",
        "DELETE FROM store_migration WHERE owner = 'proposals'",
    ] {
        store.db().exec(sql, &[])?;
    }
    Ok(held)
}

/// Which of a passage's proposals stay: those `kept` names, or those not written under `version`.
enum Keep<'a> {
    Keys(&'a BTreeSet<String>),
    NotOf(&'a str),
}

/// Takes back a passage's proposals that `keep` does not keep: a link only they wrote is taken out of
/// the map, and a pair held on a denial that goes is asked again, its readings' parts given back to
/// read again.
fn take_back(
    tx: &Tx<'_>,
    doc_id: &str,
    item: &str,
    keep: Keep<'_>,
) -> Result<Vec<(String, String)>> {
    let mut released = Vec::new();
    let rows = tx.rows(
        "SELECT key, from_id, type, to_id, state, stance, version FROM link_proposal
         WHERE doc_id = ? AND item = ?",
        &[doc_id.into(), item.into()],
    )?;
    let mut all = Vec::new();
    let mut stays = BTreeSet::new();
    for r in &rows {
        let key = r.text(0)?.to_string();
        if match &keep {
            Keep::Keys(k) => k.contains(&key),
            Keep::NotOf(v) => r.text(6)? != *v,
        } {
            stays.insert(key.clone());
        }
        all.push(Row {
            key,
            from: r.text(1)?.to_string(),
            kind: r.text(2)?.to_string(),
            to: r.text(3)?.to_string(),
            written: r.text(4)? == "written",
            against: matches!(r.text(5)?, "denied" | "disputed"),
        });
    }
    let (stay, go): (Vec<&Row>, Vec<&Row>) = all.iter().partition(|r| stays.contains(&r.key));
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
        tx.exec(
            "DELETE FROM link_proposal WHERE key = ?",
            &[g.key.as_str().into()],
        )?;
        if g.against && !stay.iter().any(|s| s.against && same_pair(s)) {
            ask_again(tx, (&g.from, &g.kind, &g.to))?;
            released.extend(release_in(tx, (&g.from, &g.kind, &g.to))?);
        }
    }
    Ok(released)
}

mod person;
pub use person::{CauseToCheck, PERSON_PARTS};

#[cfg(test)]
mod tests;
