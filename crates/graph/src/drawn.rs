//! What a view draws (S301, ADR 0044): at most [`DRAWN_MOST`] things, chosen here so the window ranks
//! and caps nothing.
//!
//! The rule, kept by the graph's own tables (the last step of [`crate::MIGRATIONS`]) and by
//! [`Graph::choose_drawn`]:
//!
//! - the best connected are drawn, most links first, either way, a tie going to the thing stored first;
//! - while things are being stored (a map runs), a new thing is drawn while there is room, and waits
//!   otherwise; nothing drawn leaves but what is taken back from the graph;
//! - a link is drawn once both its ends are;
//! - [`Graph::choose_drawn`] chooses afresh, as a map ends: what leaves the drawn set and what joins it
//!   are written to the drawn graph's record, which the feed ([`Graph::growth`]) reads, so a view is told
//!   a thing leaving as taken back and a thing joining as stored.

use super::*;

/// How many things a view draws at most (`assumption`: the story's 2,000), unless a test sets fewer.
pub const DRAWN_MOST: u32 = 2000;

/// The best connected things, most links first, a tie to the thing stored first: the drawn set's rule,
/// as the migration that keeps the drawn set first applied it.
const BEST_CONNECTED: &str = "SELECT n.id FROM graph_node n
     LEFT JOIN (SELECT id, count(*) AS links FROM
                  (SELECT from_id AS id FROM graph_edge UNION ALL SELECT to_id FROM graph_edge)
                GROUP BY id) d ON d.id = n.id
     ORDER BY coalesce(d.links, 0) DESC, n.first_seen, n.rowid
     LIMIT (SELECT most FROM graph_drawn_most)";

/// The steps of choosing afresh, in order: links that leave, things that leave, things that join, links
/// that join, each in the order stored. `temp.drawn_wanted` holds the set chosen.
const CHOOSE: [&str; 6] = [
    "INSERT INTO graph_drawn_change (added, from_id, type, to_id)
     SELECT 0, from_id, type, to_id FROM graph_edge
     WHERE from_id IN graph_drawn AND to_id IN graph_drawn
       AND (from_id NOT IN temp.drawn_wanted OR to_id NOT IN temp.drawn_wanted)
     ORDER BY rowid",
    "INSERT INTO graph_drawn_change (added, from_id, type)
     SELECT 0, id, type FROM graph_node
     WHERE id IN graph_drawn AND id NOT IN temp.drawn_wanted ORDER BY rowid",
    "DELETE FROM graph_drawn WHERE id NOT IN temp.drawn_wanted",
    "INSERT INTO graph_drawn_change (added, from_id, type, words, occurred_at)
     SELECT 1, id, type, name, occurred_at FROM graph_node
     WHERE id IN temp.drawn_wanted AND id NOT IN graph_drawn ORDER BY rowid",
    "INSERT INTO graph_drawn_change (added, from_id, type, to_id, words)
     SELECT 1, from_id, type, to_id, reason FROM graph_edge
     WHERE from_id IN temp.drawn_wanted AND to_id IN temp.drawn_wanted
       AND (from_id NOT IN graph_drawn OR to_id NOT IN graph_drawn)
     ORDER BY rowid",
    "INSERT INTO graph_drawn (id) SELECT id FROM temp.drawn_wanted WHERE id NOT IN graph_drawn",
];

/// How many things the graph holds that are not drawn, in a transaction already open.
pub(crate) fn not_drawn(tx: &Tx<'_>) -> Result<u32> {
    let n = tx
        .rows(
            "SELECT (SELECT count(*) FROM graph_node) - (SELECT count(*) FROM graph_drawn)",
            &[],
        )?
        .first()
        .map_or(Ok(0), |r| r.int(0))?;
    Ok(u32::try_from(n.max(0)).unwrap_or(u32::MAX))
}

impl Graph<'_> {
    /// Chooses afresh which things are drawn, by the rule (see the module's words), and records what
    /// leaves and what joins so the feed tells a view. Called as a map ends, never while one runs.
    /// Says how many things left or joined.
    pub fn choose_drawn(&self) -> Result<usize> {
        self.store.db().tx(|tx| {
            tx.exec(
                "CREATE TEMP TABLE IF NOT EXISTS drawn_wanted (id TEXT PRIMARY KEY)",
                &[],
            )?;
            tx.exec("DELETE FROM temp.drawn_wanted", &[])?;
            tx.exec(
                &format!("INSERT INTO temp.drawn_wanted (id) {BEST_CONNECTED}"),
                &[],
            )?;
            let moved = tx
                .rows(
                    "SELECT (SELECT count(*) FROM graph_drawn WHERE id NOT IN temp.drawn_wanted)
                          + (SELECT count(*) FROM temp.drawn_wanted WHERE id NOT IN graph_drawn)",
                    &[],
                )?
                .first()
                .map_or(Ok(0), |r| r.int(0))?;
            if moved > 0 {
                for step in CHOOSE {
                    tx.exec(step, &[])?;
                }
            }
            tx.exec("DELETE FROM temp.drawn_wanted", &[])?;
            Ok(usize::try_from(moved).unwrap_or(0))
        })
    }

    /// The ids of the things drawn now.
    pub fn drawn_ids(&self) -> Result<HashSet<String>> {
        self.store.db().tx(|tx| {
            tx.rows("SELECT id FROM graph_drawn", &[])?
                .iter()
                .map(|r| Ok(r.text(0)?.to_string()))
                .collect()
        })
    }

    /// How many things the graph holds that are not drawn: what a view says it does not show.
    pub fn not_drawn(&self) -> Result<u32> {
        self.store.db().tx(not_drawn)
    }

    /// Sets how many things are drawn at most ([`DRAWN_MOST`] unless set): for a test that would
    /// otherwise store thousands. What is drawn already stays until [`Graph::choose_drawn`].
    pub fn set_drawn_most(&self, most: u32) -> Result<()> {
        self.store.db().tx(|tx| {
            tx.exec(
                "UPDATE graph_drawn_most SET most = ?",
                &[i64::from(most.max(1)).into()],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
