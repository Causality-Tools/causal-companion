//! What a map made again from scratch (S486) takes away of the graph: every thing, link and quote
//! the map, a reading in depth or the joining wrote, the chapters, the links held as proposals and
//! the passages kept for a closer look, and what was read of the categories. Kept: the person's
//! answers to the causes held for them (`cause_answer`, written back as the map ends), the pairs
//! they parted (`graph_identity_undone`), the categories they confirmed, refused or took back, with
//! their versions and history, and the record of changes, to which taking back adds. The person-wide
//! graph, in the person's file, is the next deep map's to replace.

/// The graph's tables of the map's work, in the order their rows can go: what refers to a thing
/// before the thing, and a quote last.
pub const MAP_TABLES: &[&str] = &[
    "chapter_fts",
    "chapter_text",
    "chapter_member",
    "chapter",
    "graph_link_part",
    "graph_identity_judged",
    "graph_node_evidence",
    "graph_alias",
    "graph_edge",
    "graph_node",
    "evidence",
    "focus_passage",
    "link_proposal",
    "category_fact",
    "category_replaced",
    "category_unknown",
];
