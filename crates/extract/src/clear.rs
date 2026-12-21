//! What a map made again from scratch (S486) takes away of the reading: the fast map's cards,
//! topics, near documents and the marks of what was read in depth; the skim's cards, questions,
//! tries and the parts it put off; what was found, its causes and who; the deep map's parts read,
//! its summaries and the documents held for the month's budget. Kept: the files' text and passages,
//! which a map reads again only where a file changed; the person's labels on passages
//! (`chunk_label`), their choice of passes and budget, what was spent, and System One's scores of
//! the passages it gated (`chunk_gate`), which the same passage would be given again.

/// The reading's tables of the map's work. None refers to another, so the order is free.
pub const MAP_TABLES: &[&str] = &[
    "doc_depth",
    "doc_near",
    "doc_topic",
    "doc_card",
    "skim_card",
    "skim_question",
    "skim_tries",
    "reader_deferred",
    "reader_key",
    "found_passage",
    "extract_part",
    "doc_summary",
    "folder_summary",
    "gate_set_aside",
    "extract_waiting",
];
