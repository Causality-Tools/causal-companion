//! How the graph hangs together, and the overview a window opens on: the best-connected things and every
//! link among them, so a folder with few dated events still shows its structure.

use super::*;

/// A project's graph at a glance: what `harness inspect` prints and what judging an extraction needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphShape {
    pub nodes: i64,
    pub edges: i64,
    /// Nodes with a date, which a timeline can place.
    pub dated: i64,
    /// Nodes no edge touches.
    pub unlinked: i64,
    /// How many separate groups the linked nodes fall into, joined by edges either way.
    pub groups: i64,
    /// The nodes in the largest of them.
    pub largest_group: i64,
    /// Edges by type, most first.
    pub edge_kinds: Vec<(String, i64)>,
    /// Nodes by type, most first.
    pub node_kinds: Vec<(String, i64)>,
}

impl Graph<'_> {
    /// The graph's shape, in one read.
    pub fn shape(&self) -> Result<GraphShape> {
        self.store.db().tx(|tx| {
            let kinds = |table: &str| -> Result<Vec<(String, i64)>> {
                tx.rows(
                    &format!("SELECT type, count(*) FROM {table} GROUP BY type ORDER BY 2 DESC, 1"),
                    &[],
                )?
                .iter()
                .map(|r| Ok((r.text(0)?.to_string(), r.int(1)?)))
                .collect()
            };
            let ids: Vec<String> = tx
                .rows("SELECT id FROM graph_node", &[])?
                .iter()
                .map(|r| Ok(r.text(0)?.to_string()))
                .collect::<Result<_>>()?;
            let dated = tx
                .rows(
                    "SELECT count(*) FROM graph_node WHERE occurred_at IS NOT NULL",
                    &[],
                )?
                .first()
                .map_or(Ok(0), |r| r.int(0))?;
            let ends: Vec<(String, String)> = tx
                .rows("SELECT from_id, to_id FROM graph_edge", &[])?
                .iter()
                .map(|r| Ok((r.text(0)?.to_string(), r.text(1)?.to_string())))
                .collect::<Result<_>>()?;
            let (groups, largest_group, linked) = groups(&ids, &ends);
            Ok(GraphShape {
                nodes: ids.len() as i64,
                edges: ends.len() as i64,
                dated,
                unlinked: (ids.len() - linked) as i64,
                groups,
                largest_group,
                edge_kinds: kinds("graph_edge")?,
                node_kinds: kinds("graph_node")?,
            })
        })
    }

    /// The `budget` best-connected nodes: most edges first, either way, then by name. An overview starts
    /// here rather than from the timeline, which holds only what is dated.
    pub fn best_connected(&self, budget: usize) -> Result<Walked<Node>> {
        self.store.db().tx(|tx| {
            let rows = tx.rows(
                &format!(
                    "SELECT {NODE_COLS} FROM graph_node n
                     LEFT JOIN (SELECT id, count(*) AS links FROM
                                  (SELECT from_id AS id FROM graph_edge
                                   UNION ALL SELECT to_id FROM graph_edge)
                                GROUP BY id) d ON d.id = n.id
                     ORDER BY coalesce(d.links, 0) DESC, n.name, n.id"
                ),
                &[],
            )?;
            budgeted(rows.len(), budget, rows.iter().map(node_from))
        })
    }

    /// Every edge whose two ends are both among `ids`, so a slice shows how what it holds connects, not
    /// only what touches its seeds.
    pub fn edges_among(&self, ids: &[NodeId]) -> Result<Vec<Edge>> {
        let set: BTreeSet<String> = ids.iter().map(|i| i.as_str().to_string()).collect();
        self.store.db().tx(|tx| {
            tx.rows(
                &format!(
                    "SELECT {EDGE_COLS} FROM graph_edge e
                     WHERE e.from_id IN (SELECT value FROM json_each(?1))
                       AND e.to_id IN (SELECT value FROM json_each(?1))
                     ORDER BY e.from_id, e.type, e.to_id"
                ),
                &[ids_json(&set).into()],
            )?
            .iter()
            .map(|r| edge_from(r, 0))
            .collect()
        })
    }
}

/// The groups the edges join the nodes into: how many hold more than one node, the size of the largest,
/// and how many nodes are in one.
fn groups(ids: &[String], ends: &[(String, String)]) -> (i64, i64, usize) {
    let at: HashMap<&str, usize> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut parent: Vec<usize> = (0..ids.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for (a, b) in ends {
        if let (Some(&a), Some(&b)) = (at.get(a.as_str()), at.get(b.as_str())) {
            let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
            if ra != rb {
                parent[ra] = rb;
            }
        }
    }
    let mut size: HashMap<usize, i64> = HashMap::new();
    for i in 0..ids.len() {
        *size.entry(root(&mut parent, i)).or_default() += 1;
    }
    let joined: Vec<i64> = size.into_values().filter(|s| *s > 1).collect();
    let linked = joined.iter().sum::<i64>() as usize;
    (
        joined.len() as i64,
        joined.iter().copied().max().unwrap_or(0),
        linked,
    )
}
