//! The person's answer to a cause that waits (S428): yes puts it in the map as their own, no keeps it
//! out whatever a model later says, and either can be taken back.
//!
//! A cause the policy held is a claim with its reason and its quote. The person reads both and
//! decides; their answer is kept by the two ends, apart from what any model said, so it outlives a
//! new version of the questions. What a yes writes stands under a part of its own, with the quote it
//! was shown with, while the document still holds those words.

use super::{LinkProposal, Proposals, Speaker, Stance, Why, ends_in, key_of};
use crate::{Graph, GraphError, NewEdge, NewEvidence, NewNode, NodeId, Reason, Result};
use cc_store::{Tx, Val};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The answers: one for two ends, the cause then its effect.
pub(super) const TABLE: &str = "CREATE TABLE cause_answer (
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    type TEXT NOT NULL,
    yes INTEGER NOT NULL CHECK (yes IN (0, 1)),
    ends TEXT NOT NULL CHECK (json_valid(ends)),
    doc_id TEXT NOT NULL,
    start_char INTEGER NOT NULL,
    end_char INTEGER NOT NULL,
    snippet TEXT NOT NULL,
    at INTEGER NOT NULL,
    PRIMARY KEY (from_id, to_id)
);";

/// How the part of every cause the person said yes to begins.
pub const PERSON_PARTS: &str = "person:";

/// The links that say a cause, as the base names them.
const CAUSAL: [&str; 2] = ["CAUSED", "CONTRIBUTED_TO"];

/// A cause that waits for the person, or that they have answered.
#[derive(Debug, Clone, PartialEq)]
pub struct CauseToCheck {
    /// The two ends, the cause then its effect, with their kinds and names.
    pub from: NodeId,
    pub to: NodeId,
    pub ends: [(String, String); 2],
    /// The words it rests on, and where they lie.
    pub quote: NewEvidence,
    /// Why it waits, in the person's words.
    pub why: &'static str,
    /// The person's answer, when they have given one.
    pub answer: Option<bool>,
}

/// Why a held cause waits, in the person's words.
fn waits_because(p: &LinkProposal) -> &'static str {
    match (p.stance, p.speaker) {
        (Stance::Denied, _) => "The document says this is not so.",
        (Stance::Disputed, _) => "The document says this is contested.",
        (Stance::Supposed, _) => "The document puts it as a possibility.",
        (Stance::Follows, _) => "The document says only that one came after the other.",
        (Stance::Asserted, Speaker::Named) => "Someone the document reports says so.",
        _ if p.why == Why::DisputedElsewhere.words() => "Another passage says this is not so.",
        _ => "System One is not sure enough of it.",
    }
}

fn part_of(from: &NodeId, to: &NodeId) -> String {
    format!("{PERSON_PARTS}{}", key_of(&[from.as_str(), to.as_str()]))
}

/// Whether the person said no to a cause between two things, or between names joined to them as the
/// same.
pub(super) fn turned_down_in(tx: &Tx<'_>, (from, to): (&[String], &[String])) -> Result<bool> {
    for r in &tx.rows("SELECT from_id, to_id FROM cause_answer WHERE yes = 0", &[])? {
        let (f, t) = (r.text(0)?, r.text(1)?);
        if from.iter().any(|x| x == f) && to.iter().any(|x| x == t) {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Proposals<'_> {
    /// The causes held for the person to check, each pair once, then those they have answered. One the
    /// map already links, or a later passage states as a fact, has nothing left to check; one with no
    /// quote has nothing to check it by. What a document says is not so comes after what it only leaves
    /// open. An answer is listed from its own record, so it can be taken back whatever a later
    /// version of the questions finds.
    pub fn to_check(&self) -> Result<Vec<CauseToCheck>> {
        let graph = Graph::new(self.store)?;
        let answered = self.answered()?;
        let mut all: Vec<LinkProposal> = self
            .list()?
            .into_iter()
            .filter(|p| !p.written && CAUSAL.contains(&p.kind.as_str()))
            .collect();
        let fits = |p: &LinkProposal| p.decision["fits"].as_f64().unwrap_or(0.0);
        all.sort_by(|a, b| {
            let against = |p: &LinkProposal| p.stance == Stance::Denied;
            against(a)
                .cmp(&against(b))
                .then(fits(b).total_cmp(&fits(a)))
        });
        let mut seen: BTreeSet<(String, String)> = answered
            .iter()
            .map(|c| (c.from.to_string(), c.to.to_string()))
            .collect();
        let mut out = Vec::new();
        for p in all {
            let Some((start, end, snippet)) = p.evidence.clone() else {
                continue;
            };
            if !seen.insert((p.from.to_string(), p.to.to_string()))
                || self.linked(&p.from, &p.to)?
            {
                continue;
            }
            let Some(ends) = self.ends_of(&graph, &p)? else {
                continue;
            };
            // A module's own kind is written by its module's ontology alone; a cause held by the
            // causes step never has one.
            let base =
                |(kind, _): &(String, String)| crate::BASE_TYPES.iter().any(|(b, _)| b == kind);
            if !ends.iter().all(base) {
                continue;
            }
            out.push(CauseToCheck {
                why: waits_because(&p),
                quote: NewEvidence {
                    doc_id: p.doc_id,
                    start,
                    end,
                    snippet,
                },
                from: p.from,
                to: p.to,
                ends,
                answer: None,
            });
        }
        out.extend(answered);
        Ok(out)
    }

    /// The causes the person has answered, the newest first.
    fn answered(&self) -> Result<Vec<CauseToCheck>> {
        self.store
            .db()
            .rows(
                "SELECT from_id, to_id, ends, doc_id, start_char, end_char, snippet, yes
                 FROM cause_answer ORDER BY at DESC, from_id, to_id",
                &[],
            )?
            .iter()
            .map(|r| {
                let ends: Value = serde_json::from_str(r.text(2)?).unwrap_or(Value::Null);
                let end = |at: &str| {
                    let field = |f: &str| ends[at][f].as_str().unwrap_or_default().to_string();
                    (field("kind"), field("name"))
                };
                Ok(CauseToCheck {
                    from: NodeId::from_stored(r.text(0)?),
                    to: NodeId::from_stored(r.text(1)?),
                    ends: [end("from"), end("to")],
                    quote: NewEvidence {
                        doc_id: r.text(3)?.to_string(),
                        start: usize::try_from(r.int(4)?).unwrap_or(0),
                        end: usize::try_from(r.int(5)?).unwrap_or(0),
                        snippet: r.text(6)?.to_string(),
                    },
                    why: "You answered this one.",
                    answer: Some(r.bool(7)?),
                })
            })
            .collect()
    }

    /// Whether the map links the two as a cause already, under any name joined to them as the same.
    fn linked(&self, from: &NodeId, to: &NodeId) -> Result<bool> {
        self.store.db().tx(|tx| -> Result<bool> {
            let (froms, tos) = ends_in(tx, from.as_str(), to.as_str())?;
            for r in &tx.rows(
                "SELECT from_id, to_id FROM graph_edge WHERE type IN ('CAUSED', 'CONTRIBUTED_TO')",
                &[],
            )? {
                let (f, t) = (r.text(0)?, r.text(1)?);
                if froms.iter().any(|x| x == f) && tos.iter().any(|x| x == t) {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    /// A proposal's two ends, from the map or from its own row.
    fn ends_of(
        &self,
        graph: &Graph<'_>,
        p: &LinkProposal,
    ) -> Result<Option<[(String, String); 2]>> {
        let own: Value = self
            .store
            .db()
            .rows(
                "SELECT ends FROM link_proposal
                 WHERE from_id = ? AND to_id = ? AND ends IS NOT NULL LIMIT 1",
                &[p.from.as_str().into(), p.to.as_str().into()],
            )?
            .first()
            .map(|r| r.text(0).map(str::to_string))
            .transpose()?
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let end = |id: &NodeId, at: &str| -> Result<Option<(String, String)>> {
            if let Some(n) = graph.node(id)? {
                return Ok(Some((n.kind, n.name)));
            }
            let field = |f: &str| Some(own[at][f].as_str()?.to_string());
            Ok(field("kind").zip(field("name")))
        };
        Ok(end(&p.from, "from")?
            .zip(end(&p.to, "to")?)
            .map(|(a, b)| [a, b]))
    }

    /// Keeps the person's answer to the cause held between `from` and `to`, and writes it into the map on
    /// a yes: as one of the causes, with the quote it was held with. The same answer again changes
    /// nothing, the other one replaces it. Says whether there was such a cause to answer.
    pub fn answer(&self, from: &NodeId, to: &NodeId, yes: bool) -> Result<bool> {
        let Some(c) = self
            .to_check()?
            .into_iter()
            .find(|c| c.from == *from && c.to == *to)
        else {
            return Ok(false);
        };
        if c.answer == Some(yes) {
            return Ok(true);
        }
        self.unanswer(from, to)?;
        let quote = &c.quote;
        let [a, b] = &c.ends;
        let ends = json!({
            "from": { "kind": a.0, "name": a.1 },
            "to": { "kind": b.0, "name": b.1 },
        });
        self.store.db().exec(
            "INSERT INTO cause_answer
                 (from_id, to_id, type, yes, ends, doc_id, start_char, end_char, snippet, at)
             VALUES (?, ?, 'CONTRIBUTED_TO', ?, ?, ?, ?, ?, ?, unixepoch())",
            &[
                from.as_str().into(),
                to.as_str().into(),
                i64::from(yes).into(),
                ends.to_string().into(),
                quote.doc_id.as_str().into(),
                quote.start.into(),
                quote.end.into(),
                quote.snippet.as_str().into(),
            ],
        )?;
        if yes {
            self.write_answers(|doc, words| {
                (doc == quote.doc_id && words == quote.snippet).then_some(quote.start)
            })?;
        }
        Ok(true)
    }

    /// Takes the person's answer back: the cause waits again, and what a yes put in the map goes with it.
    pub fn unanswer(&self, from: &NodeId, to: &NodeId) -> Result<()> {
        let ends: [Val; 2] = [from.as_str().into(), to.as_str().into()];
        let rows = self.store.db().rows(
            "SELECT doc_id, yes FROM cause_answer WHERE from_id = ? AND to_id = ?",
            &ends,
        )?;
        let Some(r) = rows.first() else {
            return Ok(());
        };
        let (doc, yes) = (r.text(0)?.to_string(), r.bool(1)?);
        self.store.db().exec(
            "DELETE FROM cause_answer WHERE from_id = ? AND to_id = ?",
            &ends,
        )?;
        if yes {
            let others: Vec<String> = self
                .store
                .db()
                .rows(
                    "SELECT DISTINCT part FROM graph_link_part WHERE doc_id = ? AND part <> ?",
                    &[doc.as_str().into(), part_of(from, to).into()],
                )?
                .iter()
                .map(|r| Ok(r.text(0)?.to_string()))
                .collect::<Result<_>>()?;
            Graph::new(self.store)?.retract_stale(&doc, &others)?;
        }
        Ok(())
    }

    /// The parts of the person's causes a document holds up: those whose words are still where they were.
    pub fn person_parts(&self, doc_id: &str, text: &str) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for r in &self.store.db().rows(
            "SELECT from_id, to_id, start_char, snippet FROM cause_answer
             WHERE yes = 1 AND doc_id = ?",
            &[doc_id.into()],
        )? {
            let (start, words) = (usize::try_from(r.int(2)?).unwrap_or(0), r.text(3)?);
            let there = text.chars().skip(start).take(words.chars().count());
            if there.eq(words.chars()) {
                out.push(part_of(
                    &NodeId::from_stored(r.text(0)?),
                    &NodeId::from_stored(r.text(1)?),
                ));
            }
        }
        Ok(out)
    }

    /// Writes into the map each cause the person said yes to whose words `find` still finds in its
    /// document, at the place it gives: what an edit before them moved is written again where it now
    /// is. A cause whose words are gone is not written, and its answer is kept.
    pub fn write_answers(&self, find: impl Fn(&str, &str) -> Option<usize>) -> Result<usize> {
        let mut written = 0;
        for r in &self.store.db().rows(
            "SELECT from_id, to_id, type, ends, doc_id, snippet FROM cause_answer WHERE yes = 1",
            &[],
        )? {
            let (from, to) = (
                NodeId::from_stored(r.text(0)?),
                NodeId::from_stored(r.text(1)?),
            );
            let (doc, words) = (r.text(4)?, r.text(5)?);
            let Some(start) = find(doc, words) else {
                continue;
            };
            let ends: Value = serde_json::from_str(r.text(3)?).unwrap_or(Value::Null);
            let quote = NewEvidence {
                doc_id: doc.to_string(),
                start,
                end: start + words.chars().count(),
                snippet: words.to_string(),
            };
            let node = |at: &str| -> Result<NewNode> {
                let field = |f: &str| ends[at][f].as_str().unwrap_or_default().to_string();
                if field("name").is_empty() {
                    return Err(GraphError::EmptyName);
                }
                let mut n = NewNode::new(field("kind"), field("name"));
                n.evidence.push(quote.clone());
                Ok(n)
            };
            let graph = Graph::new(self.store)?.for_part(part_of(&from, &to));
            let (a, b) = (node("from")?, node("to")?);
            let edge = NewEdge {
                from: from.clone(),
                kind: r.text(2)?.to_string(),
                to: to.clone(),
                reason: Reason::new("You said yes to this cause, from the passage quoted.")?,
                deterministic: false,
                evidence: vec![quote],
            };
            self.store.db().tx(|tx| -> Result<()> {
                graph.add_node_in(tx, &a)?;
                graph.add_node_in(tx, &b)?;
                graph.add_edge_in(tx, &edge)?;
                tx.exec(
                    "UPDATE cause_answer SET start_char = ?, end_char = ?
                     WHERE from_id = ? AND to_id = ?",
                    &[
                        edge.evidence[0].start.into(),
                        edge.evidence[0].end.into(),
                        from.as_str().into(),
                        to.as_str().into(),
                    ],
                )?;
                Ok(())
            })?;
            written += 1;
        }
        Ok(written)
    }
}

#[cfg(test)]
mod tests;
