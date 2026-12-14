//! Identity: the same person or thing named differently becomes one through `SAME_AS` links, never by
//! rewriting a node. A link is made by rule where it is safe (names, initials and surnames within one
//! kind; organisation names without "Ltd"; a name the source gives as another name for a thing), each with
//! its reason; an unsure pair is listed for the person, never joined. A link can be undone, and an undone
//! pair is never joined again. The walks follow the links, so "Ms Okafor" reaches Helen Okafor's edges.

use crate::{
    Edge, Graph, GraphError, NewEdge, NewEvidence, Node, NodeId, Reason, Result, name_key,
    node_from, normalise,
};
use cc_store::{Tx, Val};
use std::collections::{BTreeMap, BTreeSet};

/// A `SAME_AS` link the identity pass made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SameAs {
    pub from: NodeId,
    pub to: NodeId,
    pub reason: String,
}

/// A name that may mean any of several things, listed for the person to decide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsure {
    pub node: NodeId,
    pub candidates: Vec<NodeId>,
}

/// What one identity pass did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdentityReport {
    pub linked: Vec<SameAs>,
    pub unsure: Vec<Unsure>,
    /// `WEBSITE_OF` links from a web address to the organisation its name gives (S138).
    pub websites: usize,
}

/// Whether a name is a web address: one word with a dot, ending in a label of letters ("lampworks.ai",
/// "www.example.org"). A web address is never the same thing as its owner (S138).
pub fn is_web_address(name: &str) -> bool {
    let n = name.trim().trim_end_matches('/').to_lowercase();
    let n = n
        .strip_prefix("https://")
        .or_else(|| n.strip_prefix("http://"))
        .unwrap_or(&n);
    !n.contains(char::is_whitespace)
        && n.contains('.')
        && n.rsplit('.').next().is_some_and(|tld| {
            (2..=12).contains(&tld.len()) && tld.chars().all(|c| c.is_ascii_alphabetic())
        })
        && n.split('.').all(|l| !l.is_empty())
}

/// The names of the owner a web address gives, normalised: "www.lampworks.ai" gives "lampworks" and
/// "lampworks ai"; "gullhaven.studio" gives "gullhaven" and "gullhaven studio".
fn address_owner_names(name: &str) -> Vec<String> {
    let n = name.trim().trim_end_matches('/').to_lowercase();
    let n = n
        .strip_prefix("https://")
        .or_else(|| n.strip_prefix("http://"))
        .unwrap_or(&n)
        .to_string();
    let n = n.strip_prefix("www.").unwrap_or(&n).to_string();
    let labels: Vec<&str> = n.split('.').collect();
    let mut out = vec![normalise(&labels.join(" "))];
    if labels.len() >= 2 {
        out.push(normalise(&labels[..labels.len() - 1].join(" ")));
    }
    out.dedup();
    out
}

/// Whether one organisation's name holds the other's whole name and more ("SCC Heritage Programme" and
/// "SCC"): a part of it, not the same body (S138).
fn names_a_part(a: &str, b: &str) -> bool {
    let (wa, wb): (Vec<String>, Vec<String>) = (
        normalise(a).split(' ').map(str::to_string).collect(),
        normalise(b).split(' ').map(str::to_string).collect(),
    );
    let holds = |long: &[String], short: &[String]| {
        long.len() > short.len() && long.windows(short.len()).any(|w| w == short)
    };
    !wa.is_empty() && !wb.is_empty() && (holds(&wa, &wb) || holds(&wb, &wa))
}

const HONORIFICS: &[&str] = &[
    "mr",
    "mrs",
    "ms",
    "miss",
    "mx",
    "dr",
    "prof",
    "professor",
    "sir",
    "dame",
    "lord",
    "lady",
];
const ORG_SUFFIXES: &[&str] = &[
    "ltd", "limited", "plc", "inc", "llc", "llp", "co", "company", "the",
];

fn ordered<'a>(a: &'a NodeId, b: &'a NodeId) -> (&'a str, &'a str) {
    if a.as_str() <= b.as_str() {
        (a.as_str(), b.as_str())
    } else {
        (b.as_str(), a.as_str())
    }
}

/// Why a pair's link was undone, if it was.
pub(crate) fn undone_reason(tx: &Tx<'_>, a: &NodeId, b: &NodeId) -> Result<Option<String>> {
    let (x, y) = ordered(a, b);
    Ok(tx
        .rows(
            "SELECT reason FROM graph_identity_undone WHERE a = ? AND b = ?",
            &[x.into(), y.into()],
        )?
        .first()
        .map(|r| r.text(0).map(str::to_string))
        .transpose()?)
}

/// Every node joined to `id` through `SAME_AS`, `id` included, in id order.
pub(crate) fn class_in(tx: &Tx<'_>, id: &NodeId) -> Result<Vec<NodeId>> {
    Ok(tx
        .rows(
            "WITH RECURSIVE ident(id) AS (
                 SELECT ?1
                 UNION
                 SELECT CASE WHEN e.from_id = ident.id THEN e.to_id ELSE e.from_id END
                 FROM graph_edge e JOIN ident ON e.from_id = ident.id OR e.to_id = ident.id
                 WHERE e.type = 'SAME_AS'
             )
             SELECT id FROM ident ORDER BY id",
            &[id.as_str().into()],
        )?
        .iter()
        .map(|r| r.text(0).map(NodeId::from_stored))
        .collect::<std::result::Result<_, _>>()?)
}

/// The member of a class that stands for it: not a name another member gives as its alias, then the
/// fullest name (honorifics, initials and "the" not counted), then the most links, then the id.
pub(crate) fn canonical_in(tx: &Tx<'_>, class: &[NodeId]) -> Result<NodeId> {
    let members = class_json(class);
    let alias_keys: BTreeSet<String> = tx
        .rows(
            "SELECT norm_alias FROM graph_alias WHERE node_id IN (SELECT value FROM json_each(?))",
            &[members],
        )?
        .iter()
        .map(|r| r.text(0).map(str::to_string))
        .collect::<std::result::Result<_, _>>()?;
    let mut best: Option<((bool, usize, i64), NodeId)> = None;
    for id in class {
        let r = tx.rows(
            "SELECT n.name, (SELECT count(*) FROM graph_edge e
                 WHERE (e.from_id = n.id OR e.to_id = n.id) AND e.type <> 'SAME_AS')
             FROM graph_node n WHERE n.id = ?",
            &[id.as_str().into()],
        )?;
        let Some(r) = r.first() else { continue };
        let name = r.text(0)?;
        let words = normalise(name)
            .split(' ')
            .filter(|w| w.chars().count() > 1 && *w != "the" && !HONORIFICS.contains(w))
            .count();
        let key = (!alias_keys.contains(&name_key(name)), words, r.int(1)?);
        let better = match &best {
            None => true,
            Some((k, b)) => key > *k || (key == *k && id < b),
        };
        if better {
            best = Some((key, id.clone()));
        }
    }
    best.map(|b| b.1).ok_or_else(|| {
        GraphError::NoSuchNode(class.first().map(NodeId::to_string).unwrap_or_default())
    })
}

/// A person's name split for comparing: honorifics dropped, initials kept as single letters.
fn person_parts(name: &str) -> (Vec<String>, Option<String>) {
    let words: Vec<String> = normalise(name)
        .split(' ')
        .filter(|w| !w.is_empty() && !HONORIFICS.contains(w))
        .map(str::to_string)
        .collect();
    match words.split_last() {
        Some((last, given)) => (given.to_vec(), Some(last.clone())),
        None => (Vec::new(), None),
    }
}

fn org_core(name: &str) -> String {
    normalise(name)
        .split(' ')
        .filter(|w| !ORG_SUFFIXES.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A name without a title before it or a company suffix after it ("Dr Helen Okafor" and "Helen
/// Okafor", "Brackwater Ltd" and "Brackwater"), normalised: how names in two projects are met (S048).
pub(crate) fn bare_name(name: &str) -> String {
    normalise(name)
        .split(' ')
        .filter(|w| !HONORIFICS.contains(w) && !ORG_SUFFIXES.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

impl Graph<'_> {
    /// Who is the same as whom: every node joined to `id` through `SAME_AS`, `id` included.
    pub fn identity(&self, id: &NodeId) -> Result<Vec<NodeId>> {
        self.store.db().tx(|tx| class_in(tx, id))
    }

    /// The node that stands for `id`'s identity (S383): `id`'s own when nothing is joined to it.
    /// None when there is no such node.
    pub fn standing(&self, id: &NodeId) -> Result<Option<Node>> {
        let canon = self
            .store
            .db()
            .tx(|tx| canonical_in(tx, &class_in(tx, id)?));
        match canon {
            Ok(c) => self.node(&c),
            Err(GraphError::NoSuchNode(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The links of `edge`'s type from anything joined to its first end to anything joined to its
    /// second, `edge` among them, in order (S383): one link of the world, told under several names of
    /// the same things. A `SAME_AS` link is only itself.
    pub fn parallel(&self, edge: &Edge) -> Result<Vec<Edge>> {
        if edge.kind == "SAME_AS" {
            return Ok(vec![edge.clone()]);
        }
        self.store.db().tx(|tx| {
            let (from, to) = (class_in(tx, &edge.from)?, class_in(tx, &edge.to)?);
            tx.rows(
                &format!(
                    "SELECT {} FROM graph_edge e WHERE e.type = ?1
                       AND e.from_id IN (SELECT value FROM json_each(?2))
                       AND e.to_id IN (SELECT value FROM json_each(?3))
                     ORDER BY e.from_id, e.to_id",
                    crate::EDGE_COLS
                ),
                &[
                    edge.kind.as_str().into(),
                    class_json(&from),
                    class_json(&to),
                ],
            )?
            .iter()
            .map(|r| crate::edge_from(r, 0))
            .collect()
        })
    }

    /// Every identity of more than one node: the member that stands for it, then all its members in
    /// id order, read in one snapshot and listed by the standing member. A page written from the map
    /// tells one thing once, under the name that stands for it (S053).
    pub fn identity_classes(&self) -> Result<Vec<(NodeId, Vec<NodeId>)>> {
        self.store.db().tx(|tx| {
            let joined: Vec<NodeId> = tx
                .rows(
                    "SELECT from_id FROM graph_edge WHERE type = 'SAME_AS'
                     UNION SELECT to_id FROM graph_edge WHERE type = 'SAME_AS' ORDER BY 1",
                    &[],
                )?
                .iter()
                .map(|r| r.text(0).map(NodeId::from_stored))
                .collect::<std::result::Result<_, _>>()?;
            let mut seen: BTreeSet<NodeId> = BTreeSet::new();
            let mut classes = Vec::new();
            for id in joined {
                if seen.contains(&id) {
                    continue;
                }
                let class = class_in(tx, &id)?;
                seen.extend(class.iter().cloned());
                classes.push((canonical_in(tx, &class)?, class));
            }
            classes.sort();
            Ok(classes)
        })
    }

    /// Other names recorded for a node.
    pub fn aliases(&self, id: &NodeId) -> Result<Vec<String>> {
        Ok(self
            .store
            .db()
            .rows(
                "SELECT alias FROM graph_alias WHERE node_id = ? ORDER BY norm_alias",
                &[id.as_str().into()],
            )?
            .iter()
            .map(|r| r.text(0).map(str::to_string))
            .collect::<std::result::Result<_, _>>()?)
    }

    /// Undoes a `SAME_AS` link between two nodes, with the reason, and remembers it so the pair is
    /// never joined again. Says whether there was a link to undo.
    pub fn undo_same_as(&self, a: &NodeId, b: &NodeId, reason: &str) -> Result<bool> {
        let reason = Reason::new(reason)?;
        self.store.db().tx(|tx| {
            let n = tx.exec(
                "DELETE FROM graph_edge WHERE type = 'SAME_AS'
                 AND ((from_id = ?1 AND to_id = ?2) OR (from_id = ?2 AND to_id = ?1))",
                &[a.as_str().into(), b.as_str().into()],
            )?;
            let (x, y) = ordered(a, b);
            tx.exec(
                "INSERT INTO graph_identity_undone (a, b, reason) VALUES (?, ?, ?)
                 ON CONFLICT (a, b) DO UPDATE SET reason = excluded.reason, undone_at = datetime('now')",
                &[x.into(), y.into(), reason.as_str().into()],
            )?;
            Ok(n > 0)
        })
    }

    /// Joins what the rules say is safely the same, within one kind, and lists the unsure.
    pub fn link_identities(&self) -> Result<IdentityReport> {
        let nodes: Vec<Node> = self
            .store
            .db()
            .rows(
                &format!(
                    "SELECT {} FROM graph_node n ORDER BY n.id",
                    crate::NODE_COLS
                ),
                &[],
            )?
            .iter()
            .map(node_from)
            .collect::<Result<_>>()?;
        let mut proposals: Vec<(NodeId, NodeId, String, Vec<NewEvidence>)> = Vec::new();
        let mut report = IdentityReport::default();

        // A name the source gives as another name for a thing.
        let by_norm: BTreeMap<(String, String), NodeId> = nodes
            .iter()
            .map(|n| ((n.kind.clone(), name_key(&n.name)), n.id.clone()))
            .collect();
        let name_of: BTreeMap<NodeId, String> = nodes
            .iter()
            .map(|n| (n.id.clone(), n.name.clone()))
            .collect();
        for r in self.store.db().rows(
            "SELECT a.node_id, a.alias, a.norm_alias, n.type, n.name FROM graph_alias a
             JOIN graph_node n ON n.id = a.node_id ORDER BY a.node_id, a.norm_alias",
            &[],
        )? {
            let owner = NodeId::from_stored(r.text(0)?);
            if let Some(other) = by_norm.get(&(r.text(3)?.to_string(), r.text(2)?.to_string()))
                && *other != owner
            {
                // Never across a web address and a name, a part-of, or a name that holds the other's
                // and more: those are parts or properties of a thing, not the thing (S138).
                let (a, b) = (r.text(4)?, name_of.get(other).map_or("", String::as_str));
                if is_web_address(a) != is_web_address(b)
                    || names_a_part(a, b)
                    || self.part_of_between(&owner, other)?
                {
                    continue;
                }
                let evidence = self.node_evidence(&owner)?;
                proposals.push((
                    other.clone(),
                    owner,
                    format!("the source calls {} \"{}\" too", r.text(4)?, r.text(1)?),
                    evidence,
                ));
            }
        }

        // People: the same surname, and given names that agree or are initials of them.
        let people: Vec<&Node> = nodes.iter().filter(|n| n.kind == "PERSON").collect();
        let full: Vec<(&Node, Vec<String>, String)> = people
            .iter()
            .filter_map(|n| {
                let (given, last) = person_parts(&n.name);
                let last = last?;
                (given.first().is_some_and(|g| g.chars().count() > 1)).then_some((*n, given, last))
            })
            .collect();
        // Looked up by surname: a person is compared only with those who share theirs (S366).
        type Named<'a> = (&'a Node, Vec<String>, String);
        let mut by_surname: BTreeMap<&str, Vec<&Named<'_>>> = BTreeMap::new();
        for f in &full {
            by_surname.entry(f.2.as_str()).or_default().push(f);
        }
        for p in &people {
            let (given, Some(last)) = person_parts(&p.name) else {
                continue;
            };
            let fits = |(f, fgiven, flast): &&(&Node, Vec<String>, String)| {
                f.id != p.id
                    && *flast == last
                    && given.len() <= fgiven.len()
                    && given.iter().zip(fgiven).all(|(g, fg)| {
                        g == fg || (g.chars().count() == 1 && fg.starts_with(g.as_str()))
                    })
                    && !(given.len() == fgiven.len() && given == *fgiven)
            };
            let candidates: Vec<&Node> = by_surname
                .get(last.as_str())
                .into_iter()
                .flatten()
                .copied()
                .filter(fits)
                .map(|(f, _, _)| *f)
                .collect();
            match candidates.as_slice() {
                [] => {}
                [one] => {
                    let how = if given.is_empty() {
                        format!("\"{}\" gives only the surname", p.name)
                    } else {
                        format!("\"{}\" gives the initials of \"{}\"", p.name, one.name)
                    };
                    proposals.push((
                        p.id.clone(),
                        one.id.clone(),
                        format!("{how}, and no other person in this project has that surname"),
                        Vec::new(),
                    ));
                }
                many => report.unsure.push(Unsure {
                    node: p.id.clone(),
                    candidates: many.iter().map(|n| n.id.clone()).collect(),
                }),
            }
        }

        // Organisations: the same name once "Ltd", "plc" and the like are set aside.
        let orgs: Vec<&Node> = nodes.iter().filter(|n| n.kind == "ORGANISATION").collect();
        // Grouped by that name: an organisation is compared only with those of its group (S366).
        let mut by_core: BTreeMap<(String, bool), Vec<usize>> = BTreeMap::new();
        for (i, o) in orgs.iter().enumerate() {
            let core = org_core(&o.name);
            if !core.is_empty() {
                by_core
                    .entry((core, is_web_address(&o.name)))
                    .or_default()
                    .push(i);
            }
        }
        for (i, a) in orgs.iter().enumerate() {
            let group = by_core.get(&(org_core(&a.name), is_web_address(&a.name)));
            for b in group
                .into_iter()
                .flatten()
                .filter(|j| **j > i)
                .map(|j| orgs[*j])
            {
                {
                    proposals.push((
                        a.id.clone(),
                        b.id.clone(),
                        format!(
                            "\"{}\" and \"{}\" differ only by a company suffix",
                            a.name, b.name
                        ),
                        Vec::new(),
                    ));
                }
            }
        }

        let mut done: BTreeSet<(String, String)> = BTreeSet::new();
        for (from, to, reason, evidence) in proposals {
            let (x, y) = ordered(&from, &to);
            if !done.insert((x.to_string(), y.to_string())) {
                continue;
            }
            let joined = self.store.db().tx(|tx| -> Result<bool> {
                Ok(class_in(tx, &from)?.contains(&to) || undone_reason(tx, &from, &to)?.is_some())
            })?;
            if joined {
                continue;
            }
            let deterministic = evidence.is_empty();
            self.add_edge(NewEdge {
                from: from.clone(),
                kind: "SAME_AS".into(),
                to: to.clone(),
                reason: Reason::new(reason.clone())?,
                deterministic,
                evidence,
            })?;
            report.linked.push(SameAs { from, to, reason });
        }

        // A web address belongs to the organisation its name gives: a WEBSITE_OF link, never SAME_AS.
        if self.ontology.allows_edge("WEBSITE_OF") {
            let owners: Vec<&Node> = nodes
                .iter()
                .filter(|n| n.kind == "ORGANISATION" && !is_web_address(&n.name))
                .collect();
            for site in nodes.iter().filter(|n| is_web_address(&n.name)) {
                let names = address_owner_names(&site.name);
                for owner in owners.iter().filter(|o| names.contains(&org_core(&o.name))) {
                    if site.id == owner.id
                        || self.edge(&site.id, "WEBSITE_OF", &owner.id)?.is_some()
                    {
                        continue;
                    }
                    self.add_edge(NewEdge {
                        from: site.id.clone(),
                        kind: "WEBSITE_OF".into(),
                        to: owner.id.clone(),
                        reason: Reason::new(format!(
                            "\"{}\" is a web address in {}'s name",
                            site.name, owner.name
                        ))?,
                        deterministic: true,
                        evidence: Vec::new(),
                    })?;
                    report.websites += 1;
                }
            }
        }
        Ok(report)
    }

    /// Whether a PART_OF link joins two things, either way.
    fn part_of_between(&self, a: &NodeId, b: &NodeId) -> Result<bool> {
        Ok(!self
            .store
            .db()
            .rows(
                "SELECT 1 FROM graph_edge WHERE type = 'PART_OF'
                 AND ((from_id = ?1 AND to_id = ?2) OR (from_id = ?2 AND to_id = ?1)) LIMIT 1",
                &[a.as_str().into(), b.as_str().into()],
            )?
            .is_empty())
    }

    fn node_evidence(&self, id: &NodeId) -> Result<Vec<NewEvidence>> {
        Ok(self
            .evidence(&crate::EvidenceOf::Node(id.clone()))?
            .into_iter()
            .take(3)
            .map(|e| NewEvidence {
                doc_id: e.doc_id,
                start: e.start,
                end: e.end,
                snippet: e.snippet,
            })
            .collect())
    }
}

/// The ids of a class as a JSON array, for `json_each` in a walk's query.
pub(crate) fn class_json(class: &[NodeId]) -> Val {
    Val::Text(
        serde_json::to_string(&class.iter().map(NodeId::as_str).collect::<Vec<_>>())
            .unwrap_or_else(|_| "[]".into()),
    )
}
