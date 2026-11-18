//! The graph's feed (S292, ADR 0115): what was stored and what was taken back, in the order it happened.
//!
//! The record itself is written by the graph's tables (see the last step of [`crate::MIGRATIONS`]): one
//! row per thing or link stored or taken back, under a number that only rises and is never used twice,
//! in the transaction of the change. A thing seen again, or a link that only gained evidence, writes
//! nothing: the graph a view draws did not change.
//!
//! [`Graph::growth`] reads the record after a number and nets it, so a view applies what it is handed
//! and decides nothing:
//!
//! - a thing or link stored and taken back within the read is not handed at all;
//! - one taken back and stored again within the read is not handed either: the view already draws it;
//! - what is stored comes in the order it was written, and a link's ends are always stored before it,
//!   in this read or an earlier one;
//! - what is taken back is named by id only.
//!
//! The feed reads the record of the drawn graph (`graph_drawn_change`, S301), shaped as the whole
//! graph's: a thing waiting for room is not in it, a thing leaving the drawn set is taken back in it,
//! and one joining it is stored in it (see [`crate::drawn`]). While the graph holds no more than a view
//! draws, the two records say the same.
//!
//! The read is one index range over the record and one count, so its cost follows what is new and not
//! the size of the project.

use super::*;

/// How many changes one read of the record covers at most.
pub const GROWTH_READ: usize = 500;

/// A thing as it was stored: what a view needs to draw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrownNode {
    pub id: NodeId,
    pub kind: String,
    pub name: String,
    /// Its date when it was stored. A date found later is not a change of this record.
    pub occurred_at: Option<String>,
}

/// A link as it was stored, with its reason and without its evidence, which is read when it is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrownEdge {
    pub from: NodeId,
    pub kind: String,
    pub to: NodeId,
    pub reason: String,
}

/// What changed in the graph after a number, netted (see the module's words).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Growth {
    /// Things stored, in the order written.
    pub nodes: Vec<GrownNode>,
    /// Links stored, in the order written. Both ends of each are in `nodes` or were handed before.
    pub edges: Vec<GrownEdge>,
    /// Things taken back.
    pub gone_nodes: Vec<NodeId>,
    /// Links taken back, as their ends and type.
    pub gone_edges: Vec<(NodeId, String, NodeId)>,
    /// The number of the last change this read covers: what the next read is asked from.
    pub newest: u32,
    /// The record holds more after `newest` than one read covers: read again from it.
    pub more: bool,
    /// The number asked from is beyond the record (a project's file put back from a backup): this read
    /// starts from nothing, and whatever a view drew before it is to be dropped first.
    pub restart: bool,
    /// How many things the graph holds that are not drawn, as of the end of the record.
    pub hidden: u32,
}

/// A thing or a link, as the record names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Item {
    Node(String),
    Edge(String, String, String),
}

/// A number of the record as it crosses to a view, which holds no 64-bit integer. The record would
/// need four thousand million changes to pass it.
fn number(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The read itself: the record after a number, in order. One range over the record's own key.
const CHANGES_AFTER: &str =
    "SELECT n, added, from_id, type, to_id, words, occurred_at FROM graph_drawn_change
     WHERE n > ? ORDER BY n LIMIT ?";

fn newest(tx: &Tx<'_>) -> Result<i64> {
    Ok(tx
        .rows("SELECT coalesce(max(n), 0) FROM graph_drawn_change", &[])?
        .first()
        .map_or(Ok(0), |r| r.int(0))?)
}

impl Graph<'_> {
    /// The number of the newest change recorded, 0 when nothing ever was: where a view that wants only
    /// what happens from now starts reading.
    pub fn newest_change(&self) -> Result<u32> {
        self.store.db().tx(|tx| Ok(number(newest(tx)?)))
    }

    /// What changed after `since`, netted, over at most `limit` changes (see [`GROWTH_READ`]), in one
    /// read. From 0 it replays the graph in the order it was written.
    pub fn growth(&self, since: u32, limit: usize) -> Result<Growth> {
        let limit = limit.max(1);
        self.store.db().tx(|tx| {
            let last = newest(tx)?;
            let restart = i64::from(since) > last;
            let from = if restart { 0 } else { i64::from(since) };
            let mut rows = tx.rows(CHANGES_AFTER, &[from.into(), (limit + 1).into()])?;
            let more = rows.len() > limit;
            rows.truncate(limit);
            let item_of = |r: &Row| -> Result<Item> {
                Ok(match r.opt_text(4)? {
                    Some(to) => Item::Edge(r.text(2)?.into(), r.text(3)?.into(), to.into()),
                    None => Item::Node(r.text(2)?.into()),
                })
            };
            // Each item's first change in the read says whether a view had it before (taken back
            // first: it did), and its last says whether the graph holds it after.
            let mut seen: HashMap<Item, (bool, usize)> = HashMap::new();
            for (i, r) in rows.iter().enumerate() {
                let added = r.int(1)? == 1;
                seen.entry(item_of(r)?)
                    .and_modify(|(_, at)| *at = i)
                    .or_insert((added, i));
            }
            let mut out = Growth {
                newest: number(rows.last().map_or(Ok(from), |r| r.int(0))?),
                more,
                restart,
                hidden: crate::drawn::not_drawn(tx)?,
                ..Growth::default()
            };
            for (i, r) in rows.iter().enumerate() {
                let item = item_of(r)?;
                let Some(&(first_added, at)) = seen.get(&item) else {
                    continue;
                };
                let added = r.int(1)? == 1;
                // Only an item's last change speaks, and only if it differs from what was there before.
                if at != i || added != first_added {
                    continue;
                }
                match (item, added) {
                    (Item::Node(id), true) => out.nodes.push(GrownNode {
                        id: NodeId::from_stored(id),
                        kind: r.text(3)?.to_string(),
                        name: r.opt_text(5)?.unwrap_or_default().to_string(),
                        occurred_at: r.opt_text(6)?.map(str::to_string),
                    }),
                    (Item::Node(id), false) => out.gone_nodes.push(NodeId::from_stored(id)),
                    (Item::Edge(from, kind, to), true) => out.edges.push(GrownEdge {
                        from: NodeId::from_stored(from),
                        kind,
                        to: NodeId::from_stored(to),
                        reason: r.opt_text(5)?.unwrap_or_default().to_string(),
                    }),
                    (Item::Edge(from, kind, to), false) => out.gone_edges.push((
                        NodeId::from_stored(from),
                        kind,
                        NodeId::from_stored(to),
                    )),
                }
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
