//! Story S025 (the read tools): each tool's words and what it shows, paging, plain words when nothing
//! is found, corrections for bad handles, "not in this project", and no raw key outside `{n}`.

use super::*;
use cc_codex::{CaseFacts, Page, Writer};
use cc_core::{EffectId, Ledger, render_output};
use cc_graph::{NewEdge, NewEvidence, NewNode, Reason};
use cc_store::testing::{TempDir, temp_project};
use std::path::Path;

const MEMO: &str = "# Memo\n\nAda Byron decided to delay the launch.\n\nThe parts arrived late from the supplier.\n";

struct Fixture {
    _folder: TempDir,
    _dir: TempDir,
    store: ProjectStore,
    /// Every raw key in the project, none of which may appear in a tool's text.
    keys: Vec<String>,
    book: HandleBook,
    ledger: Ledger,
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().expect("parent")).expect("dirs");
    std::fs::write(p, text).expect("write");
}

fn fixture(name: &str) -> Fixture {
    let folder = TempDir::new(&format!("{name}-folder")).expect("folder");
    write(folder.path(), "notes/memo.md", MEMO);
    let long: String = (1..=45)
        .map(|i| format!("Line {i} of the long note.\n"))
        .collect();
    write(folder.path(), "long.md", &long);
    let (dir, store) = temp_project(name).expect("project");
    cc_ingest::map_folder(folder.path(), &store, |_| {}).expect("map");

    let doc = cc_ingest::doc_id("notes/memo.md");
    let text = cc_ingest::parsed(&store, &doc)
        .expect("parsed")
        .expect("text")
        .text;
    let span = |s: &str| {
        let start = text.find(s).expect("in the memo");
        NewEvidence {
            doc_id: doc.clone(),
            start,
            end: start + s.chars().count(),
            snippet: s.to_string(),
        }
    };
    let g = Graph::new(&store).expect("graph");
    let ada = g
        .add_node(NewNode::new("PERSON", "Ada Byron").with_evidence(span("Ada Byron")))
        .expect("node");
    let delay = g
        .add_node(
            NewNode::new("EVENT", "Launch delay")
                .occurred_at("2026-03-14")
                .with_evidence(span("delay the launch")),
        )
        .expect("node");
    let parts = g
        .add_node(
            NewNode::new("EVENT", "Parts late")
                .occurred_at("2026-03-01")
                .with_evidence(span("The parts arrived late")),
        )
        .expect("node");
    let decided = span("Ada Byron decided to delay the launch.");
    let caused = span("The parts arrived late from the supplier.");
    let mut keys = vec![
        ada.to_string(),
        delay.to_string(),
        parts.to_string(),
        doc.clone(),
        cc_ingest::doc_id("long.md"),
    ];
    for s in ["Ada Byron", "delay the launch", "The parts arrived late"] {
        keys.push(span(s).id());
    }
    keys.push(decided.id());
    keys.push(caused.id());
    g.add_edge(NewEdge {
        from: ada.clone(),
        kind: "DECIDED".into(),
        to: delay.clone(),
        reason: Reason::new("The memo says she decided it").expect("reason"),
        deterministic: false,
        evidence: vec![decided],
    })
    .expect("edge");
    g.add_edge(NewEdge {
        from: parts.clone(),
        kind: "CAUSED".into(),
        to: delay.clone(),
        reason: Reason::new("The delay followed the late parts").expect("reason"),
        deterministic: false,
        evidence: vec![caused],
    })
    .expect("edge");
    keys.push(format!("{ada}|DECIDED|{delay}"));
    keys.push(format!("{parts}|CAUSED|{delay}"));

    let codex = Codex::new(&store)
        .expect("codex")
        .at("2026-11-05T01:02:03Z");
    codex
        .write(
            Writer::Wiki,
            &Page {
                path: "entities/ada-byron.md".into(),
                title: "Ada Byron".into(),
                description: "Who she is and what she decided".into(),
                body_md: "Ada Byron decided the delay.\n\nSee the memo.".into(),
                written_by_run: "run-1".into(),
                as_of: "fp-1".into(),
                ..Page::default()
            },
        )
        .expect("page");
    keys.push("entities/ada-byron.md".into());
    keys.push("span:".into());
    Fixture {
        _folder: folder,
        _dir: dir,
        store,
        keys,
        book: HandleBook::new(),
        ledger: Ledger::new(),
    }
}

impl Fixture {
    /// Calls a tool as the core would: checks the output's shape, renders it into the run's book and
    /// returns both.
    fn call(&mut self, name: &str, args: Value) -> Result<(ToolOutput, String), ToolError> {
        let call = ToolCall {
            id: EffectId(1),
            name: name.into(),
            args,
        };
        let out = dispatch(&self.store, &self.book, &call)?;
        self.check(&out, &[]);
        let rendered = render_output(&mut self.book, &mut self.ledger, &out);
        Ok((out, rendered))
    }

    fn ok(&mut self, name: &str, args: Value) -> (ToolOutput, String) {
        match self.call(name, args) {
            Ok(r) => r,
            Err(e) => panic!("{name} failed: {}", e.correction()),
        }
    }

    fn correction(&mut self, name: &str, args: Value) -> String {
        match self.call(name, args) {
            Ok((out, _)) => panic!("{name} answered {:?}", out.text),
            Err(e) => e.correction(),
        }
    }

    /// Every text span shown slices back, from the document's parsed text, to exactly the text written
    /// after its `{n}`: up to the next `{`, the end of the line, or a closing quote.
    fn spans_slice_back(&self, out: &ToolOutput) {
        let mut checked = 0;
        for (n, shown) in out.shown.iter().enumerate() {
            let Some(rest) = shown.key.strip_prefix("span:") else {
                continue;
            };
            let mut parts = rest.rsplitn(3, ':');
            let end: usize = parts.next().expect("end").parse().expect("end");
            let start: usize = parts.next().expect("start").parse().expect("start");
            let doc = parts.next().expect("doc");
            let text = cc_ingest::parsed(&self.store, doc)
                .expect("parsed")
                .expect("text")
                .text;
            let slice: String = text.chars().skip(start).take(end - start).collect();
            let marker = format!("{{{n}}} ");
            let after = &out.text[out.text.find(&marker).expect("named") + marker.len()..];
            let written = match after.find(": \"") {
                Some(q) if !after[..q].contains('{') && !after[..q].contains('\n') => {
                    let quote = &after[q + 3..];
                    &quote[..quote.find('"').expect("closing quote")]
                }
                _ => after.split(['\n', '{']).next().expect("text").trim_end(),
            };
            assert_eq!(written, slice, "{}", shown.key);
            checked += 1;
        }
        assert!(checked > 0, "no span shown in {:?}", out.text);
    }

    /// Every `{n}` names a shown thing, every shown thing is named, no raw key is written outside
    /// `{n}`, and the page is at most a header, 20 lines and a footer.
    fn check(&self, out: &ToolOutput, allowed: &[&str]) {
        let mut used = vec![false; out.shown.len()];
        let mut chars = out.text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '{' if chars.peek() == Some(&'{') => {
                    chars.next();
                }
                '{' => {
                    let mut digits = String::new();
                    while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
                        digits.push(*d);
                        chars.next();
                    }
                    assert_eq!(chars.next(), Some('}'), "a lone brace in {:?}", out.text);
                    let n: usize = digits.parse().expect("a number");
                    *used.get_mut(n).expect("a shown thing") = true;
                }
                _ => {}
            }
        }
        assert!(used.iter().all(|u| *u), "shown but not named: {:?}", out);
        for key in self.keys.iter().filter(|k| !allowed.contains(&k.as_str())) {
            assert!(
                !out.text.contains(key.as_str()),
                "raw key {key} in {:?}",
                out.text
            );
        }
        assert!(out.text.lines().count() <= PAGE_LINES + 2, "{}", out.text);
    }
}

#[test]
fn the_read_tools_are_closed_typed_and_never_ask() {
    let specs = read_tools();
    assert_eq!(
        specs.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        READ_TOOLS
    );
    for s in &specs {
        assert_eq!(s.class, ApprovalClass::A, "{}", s.name);
        assert!(!s.class.asks());
        assert_eq!(s.schema["additionalProperties"], json!(false), "{}", s.name);
        let props = s.schema["properties"].as_object().expect("properties");
        assert!(
            props.keys().all(|k| !k.contains("project")),
            "{} takes a project",
            s.name
        );
        assert!(s.schema["description"].is_string(), "{}", s.name);
    }
}

/// S355: the core cuts what it searches for to the search's own limit, read from this schema: the limit
/// is where the core reads it, and it counts characters, never bytes.
#[test]
fn the_searchs_limit_is_in_its_schema_and_counts_characters() {
    let spec = read_tools()
        .into_iter()
        .find(|t| t.name == "search_project")
        .expect("the search");
    let most = spec
        .schema
        .pointer("/properties/query/maxLength")
        .and_then(Value::as_u64)
        .expect("a limit on the query");
    let mut f = fixture("search-limit");
    let fits = "é".repeat(usize::try_from(most).expect("a count"));
    f.ok("search_project", json!({ "query": fits }));
    let over = f.correction("search_project", json!({ "query": format!("{fits}é") }));
    assert!(
        over.contains(&format!("query must be at most {most} characters")),
        "{over}"
    );
}

#[test]
fn resolve_names_every_best_match_by_handle() {
    let mut fx = fixture("tools-resolve");
    let (out, rendered) = fx.ok("resolve", json!({"name": "ada"}));
    assert_eq!(
        out.text,
        "\"ada\" may mean 1 node:\n{0} \"Ada Byron\" (PERSON)"
    );
    assert_eq!(
        out.shown,
        [Shown {
            kind: HandleKind::Node,
            key: "PERSON:ada byron".into()
        }]
    );
    assert_eq!(
        rendered,
        "\"ada\" may mean 1 node:\nN1 \"Ada Byron\" (PERSON)"
    );
    let (out, _) = fx.ok("resolve", json!({"name": "launch"}));
    assert_eq!(
        out.text,
        "\"launch\" may mean 1 node:\n{0} \"Launch delay\" (EVENT), 2026-03-14"
    );
    let (out, _) = fx.ok("resolve", json!({"name": "Grace Hopper"}));
    assert_eq!(
        out.text,
        "No node matches \"Grace Hopper\"; try a shorter or different name, or search_project for the words."
    );
    assert!(out.shown.is_empty());
    // S098: a resolve that ran and showed nothing is a name that did not resolve, and the name asked
    // is read from the call; no other tool takes a name as written.
    assert_eq!(
        crate::name_asked("resolve", &json!({"name": " Grace Hopper "})),
        Some("Grace Hopper")
    );
    assert_eq!(crate::name_asked("resolve", &json!({"name": " "})), None);
    assert_eq!(crate::name_asked("resolve", &json!({"page": 2})), None);
    for other in READ_TOOLS.iter().filter(|t| **t != "resolve") {
        assert_eq!(
            crate::name_asked(other, &json!({"name": "Grace Hopper"})),
            None,
            "{other}"
        );
    }
}

#[test]
fn neighbourhood_lists_each_link_with_its_reason() {
    let mut fx = fixture("tools-neighbourhood");
    fx.ok("resolve", json!({"name": "launch delay"}));
    let (out, rendered) = fx.ok("neighbourhood", json!({"node": "N1"}));
    assert_eq!(
        out.text,
        "{0} \"Launch delay\" (EVENT), 2026-03-14 has 2 links:\n\
         {1} <-CAUSED- {2} \"Parts late\" (EVENT): The delay followed the late parts [1 quote]\n\
         {3} <-DECIDED- {4} \"Ada Byron\" (PERSON): The memo says she decided it [1 quote]"
    );
    assert_eq!(
        out.shown.iter().map(|s| s.kind).collect::<Vec<_>>(),
        [
            HandleKind::Node,
            HandleKind::Edge,
            HandleKind::Node,
            HandleKind::Edge,
            HandleKind::Node
        ]
    );
    assert_eq!(
        out.shown[1].key,
        "EVENT:parts late|CAUSED|EVENT:launch delay"
    );
    assert!(
        rendered.contains("E1 <-CAUSED- N2 \"Parts late\""),
        "{rendered}"
    );

    let (out, _) = fx.ok(
        "neighbourhood",
        json!({"node": "N1", "types": ["PRECEDED"]}),
    );
    assert_eq!(
        out.text,
        "{0} \"Launch delay\" (EVENT), 2026-03-14 has no links of type PRECEDED; \
         try evidence for its quotes, or timeline around it."
    );
}

/// S238: a node is named by its name as well as its handle, so a lookup can be named before anything
/// is shown; a name meaning several things is a correction naming them.
#[test]
fn a_node_may_be_named_by_its_name_and_a_name_meaning_several_is_corrected() {
    let mut fx = fixture("tools-by-name");
    let (by_name, _) = fx.ok("neighbourhood", json!({"node": "ada byron"}));
    assert!(
        by_name
            .text
            .starts_with("{0} \"Ada Byron\" (PERSON) has 1 link:"),
        "{}",
        by_name.text
    );
    let (paths, _) = fx.ok(
        "causal_paths",
        json!({"from": "Parts late", "to": "Launch delay"}),
    );
    assert!(paths.text.contains("CAUSED"), "{}", paths.text);
    let (around, _) = fx.ok("timeline", json!({"around": "Launch delay"}));
    assert!(around.text.contains("2026-03-14"), "{}", around.text);
    Graph::new(&fx.store)
        .expect("graph")
        .add_node(NewNode::new("PERSON", "Ada Lovelace"))
        .expect("node");
    assert_eq!(
        fx.correction("neighbourhood", json!({"node": "ada"})),
        "neighbourhood: node: \"ada\" may mean 2 things: Ada Byron (PERSON), Ada Lovelace (PERSON); resolve it and use one's handle."
    );
    // The one whose name is the name given wins over names it only begins.
    let (exact, _) = fx.ok("neighbourhood", json!({"node": "Ada Byron"}));
    assert!(exact.text.starts_with("{0} \"Ada Byron\""));
}

/// S256: looked up at once, a name that means several things is looked up for each, the closest three;
/// the output says so first, gives each thing's result under its name, and its handles still slice back
/// to what they show; past three the rest are passed over; a name that matches nothing fails as before.
#[test]
fn looked_up_at_once_a_name_meaning_several_things_is_looked_up_for_each() {
    let mut fx = fixture("tools-every-match");
    let every = |fx: &Fixture, name: &str, args: Value| {
        let call = ToolCall {
            id: EffectId(1),
            name: name.into(),
            args,
        };
        dispatch_every(&fx.store, &[], &fx.book, &call, None, Prepared::default())
    };
    // One match: the call's own result, as ever.
    let one = every(&fx, "neighbourhood", json!({"node": "ada byron"})).expect("one");
    assert!(
        one.text
            .starts_with("{0} \"Ada Byron\" (PERSON) has 1 link:"),
        "{}",
        one.text
    );

    Graph::new(&fx.store)
        .expect("graph")
        .add_node(NewNode::new("PERSON", "Ada Lovelace"))
        .expect("node");
    let both = every(&fx, "neighbourhood", json!({"node": "ada"})).expect("both");
    let lines: Vec<&str> = both.text.lines().collect();
    assert_eq!(lines[0], "\"ada\" means 2 things; looked at both.");
    assert!(
        both.text.contains("\n\nFor Ada Byron (PERSON):\n"),
        "{}",
        both.text
    );
    assert!(
        both.text.contains("\n\nFor Ada Lovelace (PERSON):\n"),
        "{}",
        both.text
    );
    fx.check(&both, &[]);
    // Each thing's own lines name it by its own handle: the second's references moved on past the first's.
    let rendered = render_output(&mut fx.book, &mut fx.ledger, &both);
    assert!(
        rendered.contains("\"Ada Byron\" (PERSON) has 1 link"),
        "{rendered}"
    );
    assert!(rendered.contains("\"Ada Lovelace\" (PERSON)"), "{rendered}");
    let byron = rendered
        .lines()
        .find(|l| l.contains("\"Ada Byron\" (PERSON) has"))
        .expect("byron");
    let lovelace = rendered
        .lines()
        .find(|l| l.contains("\"Ada Lovelace\" (PERSON)"))
        .expect("lovelace");
    assert_ne!(
        byron.split_whitespace().next(),
        lovelace.split_whitespace().next(),
        "each thing has its own handle: {rendered}"
    );
    // The model's own way, round by round, is still the correction.
    assert!(
        fx.correction("neighbourhood", json!({"node": "ada"}))
            .contains("may mean 2 things")
    );

    // Past three, the three closest are looked at and the rest passed over.
    for name in ["Ada Stone", "Ada Marsh", "Ada Quill"] {
        Graph::new(&fx.store)
            .expect("graph")
            .add_node(NewNode::new("PERSON", name))
            .expect("node");
    }
    let many = every(&fx, "neighbourhood", json!({"node": "ada"})).expect("many");
    assert_eq!(
        many.text.lines().next(),
        Some("\"ada\" means 5 things; looked at the 3 closest, 2 passed over.")
    );
    assert_eq!(
        many.text.matches("\n\nFor Ada ").count(),
        3,
        "{}",
        many.text
    );

    // A name that matches nothing fails on its line as before.
    let none = every(&fx, "neighbourhood", json!({"node": "nobody at all"})).expect_err("none");
    assert!(
        none.correction()
            .contains("nothing in the map is called \"nobody at all\"")
    );
}

#[test]
fn a_bad_handle_earns_a_correction_and_a_foreign_one_is_not_in_this_project() {
    let mut fx = fixture("tools-handles");
    assert_eq!(
        fx.correction("neighbourhood", json!({"node": "Charles Babbage"})),
        "neighbourhood: node: nothing in the map is called \"Charles Babbage\"; try resolve with a shorter name, or search_project for the words."
    );
    assert_eq!(
        fx.correction("neighbourhood", json!({"node": "N9"})),
        "neighbourhood: N9 is not a node you have been shown; call resolve with its name first."
    );
    assert_eq!(
        fx.correction("neighbourhood", json!({"node": "E1"})),
        "neighbourhood: E1 is a link, not a node; node takes a node handle such as N3."
    );
    assert_eq!(
        fx.correction("neighbourhood", json!({"node": "N1", "depth": 2})),
        "neighbourhood: depth is not an argument."
    );
    assert_eq!(
        fx.correction("resolve", json!({"name": ""})),
        "resolve: name must not be empty."
    );
    assert_eq!(
        fx.correction("read_document", json!({"path": "long.md", "page": "two"})),
        "read_document: page must be a whole number."
    );
    // A handle the run was given for a node of another project.
    fx.book.mint(HandleKind::Node, "PERSON:someone elsewhere");
    let e = fx
        .call("neighbourhood", json!({"node": "N1"}))
        .expect_err("not here");
    assert_eq!(e, ToolError::NotInProject);
    assert_eq!(e.correction(), "Not in this project.");
    fx.book.mint(
        HandleKind::Edge,
        "PERSON:someone elsewhere|CAUSED|EVENT:launch delay",
    );
    assert_eq!(
        fx.call("evidence", json!({"of": ["E1"]})),
        Err(ToolError::NotInProject)
    );
}

#[test]
fn causal_paths_walks_from_one_node_to_another() {
    let mut fx = fixture("tools-paths");
    fx.ok("resolve", json!({"name": "parts late"}));
    fx.ok("resolve", json!({"name": "launch delay"}));
    let (out, rendered) = fx.ok("causal_paths", json!({"from": "N1", "to": "N2"}));
    assert_eq!(
        out.text,
        "1 path leads from {0} \"Parts late\" to {1} \"Launch delay\", shortest first:\n\
         Path 1, 1 step:\n  {2} {0} \"Parts late\" -CAUSED-> {1} \"Launch delay\": \
         The delay followed the late parts [1 quote]"
    );
    assert_eq!(out.shown.len(), 3);
    assert!(
        rendered.contains("E1 N1 \"Parts late\" -CAUSED-> N2"),
        "{rendered}"
    );
    let (out, _) = fx.ok("causal_paths", json!({"from": "N2", "to": "N1"}));
    assert_eq!(
        out.text,
        "No path leads from {0} \"Launch delay\" to {1} \"Parts late\" within 4 steps; \
         try neighbourhood on either, or a larger max_hops."
    );
    assert_eq!(
        fx.correction("causal_paths", json!({"from": "N1", "to": "N1"})),
        "causal_paths: from and to are the same node."
    );
    assert_eq!(
        fx.correction(
            "causal_paths",
            json!({"from": "N1", "to": "N2", "max_hops": 9})
        ),
        "causal_paths: max_hops must be at most 6."
    );
}

#[test]
fn timeline_puts_dated_nodes_in_order() {
    let mut fx = fixture("tools-timeline");
    let (out, _) = fx.ok("timeline", json!({}));
    assert_eq!(
        out.text,
        "2 dated nodes, in date order:\n2026-03-01 {0} \"Parts late\" (EVENT)\n\
         2026-03-14 {1} \"Launch delay\" (EVENT)"
    );
    fx.ok("resolve", json!({"name": "ada"}));
    let (out, _) = fx.ok("timeline", json!({"around": "N3"}));
    assert_eq!(
        out.text,
        "1 dated node around {0} \"Ada Byron\", in date order:\n2026-03-14 {1} \"Launch delay\" (EVENT)"
    );
    let (out, _) = fx.ok("timeline", json!({"from": "2027"}));
    assert_eq!(
        out.text,
        "No dated nodes from 2027; try timeline without limits, or neighbourhood for links."
    );
}

#[test]
fn evidence_quotes_each_span_with_its_document_and_place() {
    let mut fx = fixture("tools-evidence");
    fx.ok("resolve", json!({"name": "launch delay"}));
    fx.ok("neighbourhood", json!({"node": "N1"}));
    let (out, rendered) = fx.ok("evidence", json!({"of": ["E2", "N1"]}));
    assert_eq!(
        out.text,
        "  {0} {1} \"Ada Byron\" -DECIDED-> {2} \"Launch delay\": The memo says she decided it [1 quote]:\n  \
         {3} notes/memo.md, read_document page 1, chars 8–46: \"Ada Byron decided to delay the launch.\"\n\
         {2} \"Launch delay\" (EVENT), 2026-03-14:\n  \
         {4} notes/memo.md, read_document page 1, chars 29–45: \"delay the launch\""
    );
    assert_eq!(out.shown[3].kind, HandleKind::Evidence);
    assert!(out.shown[3].key.starts_with("ev_"));
    assert!(rendered.contains("ev_1 notes/memo.md"), "{rendered}");
    let (out, _) = fx.ok("evidence", json!({"of": ["ev_1"]}));
    assert_eq!(
        out.text,
        "  {0} notes/memo.md, read_document page 1, chars 8–46: \"Ada Byron decided to delay the launch.\""
    );
    assert_eq!(
        fx.correction("evidence", json!({"of": ["the memo"]})),
        "evidence: of takes handles you were shown, such as N3, E2 or ev_4, not \"the memo\"."
    );
}

/// Story S383: a link told under two names of one event joined as the same is one link of the world.
/// The walk gives it once, under the name that stands for the event, and its quotes are those of
/// both; walked from the event, it is one link too.
#[test]
fn a_link_told_under_two_names_of_one_event_is_one_line_with_the_quotes_of_both() {
    let mut fx = fixture("tools-one-name");
    let doc = cc_ingest::doc_id("notes/memo.md");
    let text = cc_ingest::parsed(&fx.store, &doc)
        .expect("parsed")
        .expect("text")
        .text;
    let span = |s: &str| {
        let start = text.find(s).expect("in the memo");
        NewEvidence {
            doc_id: doc.clone(),
            start,
            end: start + s.chars().count(),
            snippet: s.to_string(),
        }
    };
    let g = Graph::new(&fx.store).expect("graph");
    let (ada, delay) = (
        NodeId::of("PERSON", "Ada Byron"),
        NodeId::of("EVENT", "Launch delay"),
    );
    let other = g
        .add_node(NewNode::new("EVENT", "the delay of the launch").with_evidence(span("to delay")))
        .expect("node");
    for (from, kind, to, quote) in [
        (&ada, "DECIDED", &other, "Ada Byron decided"),
        (&delay, "SAME_AS", &other, "delay the launch"),
    ] {
        g.add_edge(NewEdge {
            from: from.clone(),
            kind: kind.into(),
            to: to.clone(),
            reason: Reason::new("The memo says so").expect("reason"),
            deterministic: false,
            evidence: vec![span(quote)],
        })
        .expect("edge");
    }
    fx.ok("resolve", json!({"name": "ada byron"}));
    let (out, _) = fx.ok("neighbourhood", json!({"node": "N1"}));
    assert_eq!(
        out.text,
        "{0} \"Ada Byron\" (PERSON) has 1 link:\n\
         {1} -DECIDED-> {2} \"the delay of the launch\" (EVENT): The memo says she decided it [2 quotes]"
    );
    let (out, _) = fx.ok("evidence", json!({"of": ["E1"]}));
    assert_eq!(
        out.text,
        "  {0} {1} \"Ada Byron\" -DECIDED-> {2} \"the delay of the launch\": The memo says she decided it [2 quotes]:\n  \
         {3} notes/memo.md, read_document page 1, chars 8–46: \"Ada Byron decided to delay the launch.\"\n  \
         {4} notes/memo.md, read_document page 1, chars 8–25: \"Ada Byron decided\""
    );
    let (out, _) = fx.ok("neighbourhood", json!({"node": "N2"}));
    assert_eq!(
        out.text.lines().filter(|l| l.contains("DECIDED")).count(),
        1,
        "{}",
        out.text
    );
}

#[test]
fn codex_serves_the_index_a_list_a_page_and_a_search() {
    let mut fx = fixture("tools-codex");
    let (out, _) = fx.ok("codex", json!({}));
    assert_eq!(
        out.text,
        "No index has been written yet; call codex with op list for the pages, or search_project for words."
    );
    let (out, rendered) = fx.ok("codex", json!({"op": "list"}));
    assert_eq!(
        out.text,
        "1 Wiki page, by path:\n{0} Ada Byron: Who she is and what she decided"
    );
    assert_eq!(
        out.shown,
        [Shown {
            kind: HandleKind::Page,
            key: "entities/ada-byron.md".into()
        }]
    );
    assert_eq!(
        rendered,
        "1 Wiki page, by path:\nP1 Ada Byron: Who she is and what she decided"
    );
    let (out, _) = fx.ok("codex", json!({"path": "P1"}));
    assert_eq!(
        out.text,
        "{0} Ada Byron: Who she is and what she decided\nAda Byron decided the delay.\n\nSee the memo."
    );
    let (by_path, _) = fx.ok(
        "codex",
        json!({"op": "page", "path": "entities/ada-byron.md"}),
    );
    assert_eq!(by_path, out);
    let (out, _) = fx.ok("codex", json!({"query": "decided"}));
    assert_eq!(
        out.text,
        "1 Wiki page matches \"decided\", best first:\n{0} Ada Byron: Ada Byron [decided] the delay. See the memo."
    );
    let (out, _) = fx.ok("codex", json!({"path": "entities/grace.md"}));
    assert_eq!(
        out.text,
        "No Wiki page at \"entities/grace.md\"; call codex with op list to see them."
    );
    assert_eq!(
        fx.correction("codex", json!({"op": "search"})),
        "codex: op search needs a query."
    );

    let codex = Codex::new(&fx.store)
        .expect("codex")
        .at("2026-11-05T01:02:03Z");
    codex
        .write_index(&CaseFacts::default(), "run-1")
        .expect("index");
    let (out, _) = fx.ok("codex", json!({"op": "index"}));
    let index_check = out.clone();
    fx.check(&index_check, &["entities/ada-byron.md"]);
    assert!(
        out.text.starts_with("{0} Case index:\n# Case index\n"),
        "{}",
        out.text
    );
    assert_eq!(out.shown[0].key, INDEX_PATH);
}

/// S098: the harness's own page is the person's to read: the codex tool does not list it, find it or
/// serve it, so a claim a run dropped never comes back to a model as orientation.
#[test]
fn codex_passes_over_the_harness_own_pages() {
    let mut fx = fixture("tools-codex-harness");
    let rows = cc_codex::HarnessRows {
        dropped: vec![cc_codex::DroppedClaim {
            run: "ask-1".into(),
            claim: "The lighthouse decided the delay.".into(),
            why: "it cited nothing".into(),
        }],
        ..cc_codex::HarnessRows::default()
    };
    Codex::new(&fx.store)
        .expect("codex")
        .at("2026-11-05T01:02:03Z")
        .write_harness(&rows, "ask-1")
        .expect("the harness page");
    let codex = Codex::new(&fx.store).expect("codex");
    assert_eq!(
        codex.search("lighthouse", 10).expect("search").len(),
        1,
        "the person's search finds it"
    );

    let (out, _) = fx.ok("codex", json!({"op": "list"}));
    assert_eq!(
        out.text,
        "1 Wiki page, by path:\n{0} Ada Byron: Who she is and what she decided"
    );
    let (out, _) = fx.ok("codex", json!({"query": "lighthouse"}));
    assert_eq!(
        out.text,
        "No Wiki page mentions \"lighthouse\"; try search_project for the documents."
    );
    assert!(out.shown.is_empty());
    let (out, _) = fx.ok("codex", json!({"query": "decided"}));
    assert_eq!(
        out.text,
        "1 Wiki page matches \"decided\", best first:\n{0} Ada Byron: Ada Byron [decided] the delay. See the memo."
    );
    let (out, _) = fx.ok("codex", json!({"path": cc_codex::HARNESS_PATH}));
    assert_eq!(
        out.text,
        "\"harness/index.md\" is the harness's own record of its work, kept for the person; a run is not shown it. Call codex with op list for the pages there are."
    );
    assert!(out.shown.is_empty());
}

#[test]
fn read_document_pages_twenty_lines_at_a_time() {
    let mut fx = fixture("tools-read");
    let (out, _) = fx.ok("read_document", json!({"path": "long.md"}));
    let lines: Vec<&str> = out.text.lines().collect();
    assert_eq!(lines.len(), 22);
    assert_eq!(lines[0], "long.md, lines 1–20 of 45:");
    assert_eq!(lines[1], "{0} Line 1 of the long note.");
    assert_eq!(lines[20], "{19} Line 20 of the long note.");
    assert_eq!(
        lines[21],
        "Page 1 of 3; call read_document with page 2 for the next."
    );
    assert_eq!(out.shown.len(), 20);
    assert!(out.shown.iter().all(|s| s.kind == HandleKind::Evidence));
    fx.spans_slice_back(&out);
    let (out, _) = fx.ok("read_document", json!({"path": "long.md", "page": 3}));
    let lines: Vec<&str> = out.text.lines().collect();
    assert_eq!(lines[0], "long.md, lines 41–45 of 45:");
    assert_eq!(lines[1], "{0} Line 41 of the long note.");
    assert_eq!(lines.last(), Some(&"Page 3 of 3."));
    assert_eq!(lines.len(), 7);
    assert_eq!(out.shown.len(), 5, "only this page's spans are shown");
    assert_eq!(
        fx.correction("read_document", json!({"path": "long.md", "page": 4})),
        "read_document: page 4 is past the end; there are 3 pages."
    );
    let (out, rendered) = fx.ok("read_document", json!({"path": "memo.md"}));
    assert_eq!(
        out.text,
        "notes/memo.md, lines 1–5 of 5:\n{0} # Memo\n\n{1} Ada Byron decided to delay the launch.\n\n\
         {2} The parts arrived late from the supplier."
    );
    let doc = cc_ingest::doc_id("notes/memo.md");
    assert_eq!(out.shown[1].key, format!("span:{doc}:8:46"));
    let line = rendered.lines().nth(3).expect("line");
    assert!(
        line.starts_with("ev_") && line.ends_with(" Ada Byron decided to delay the launch."),
        "{rendered}"
    );
    fx.spans_slice_back(&out);
    let (out, _) = fx.ok("read_document", json!({"path": "minutes.txt"}));
    assert_eq!(
        out.text,
        "No document at \"minutes.txt\"; try search_project for its words, or codex with op list."
    );
}

#[test]
fn a_line_of_several_sentences_gives_each_its_own_quote() {
    let mut fx = fixture("tools-sentences");
    write(
        fx._folder.path(),
        "two.md",
        "Ada decided. The parts were late, e.g. by rail.\n",
    );
    cc_ingest::map_folder(fx._folder.path(), &fx.store, |_| {}).expect("remap");
    fx.keys.push(cc_ingest::doc_id("two.md"));
    let (out, _) = fx.ok("read_document", json!({"path": "two.md"}));
    assert_eq!(
        out.text,
        "two.md, lines 1–1 of 1:\n{0} Ada decided. {1} The parts were late, e.g. by rail."
    );
    fx.spans_slice_back(&out);
}

/// S415: the page a search places a passage on is the page `read_document` shows that passage on.
#[test]
fn the_page_a_search_names_is_the_page_that_shows_the_passage() {
    let mut fx = fixture("tools-place-page");
    let (found, _) = fx.ok("search_project", json!({"query": "41"}));
    assert!(
        found
            .text
            .contains("{0} long.md, read_document page 3, chars "),
        "{}",
        found.text
    );
    let (read, _) = fx.ok("read_document", json!({"path": "long.md", "page": 3}));
    assert!(read.shown.contains(&found.shown[0]), "{}", read.text);
    let (first, _) = fx.ok("read_document", json!({"path": "long.md"}));
    assert!(!first.shown.contains(&found.shown[0]));
}

#[test]
fn search_project_finds_the_matching_sentence_as_a_citable_quote() {
    let mut fx = fixture("tools-search");
    let (out, rendered) = fx.ok("search_project", json!({"query": "supplier"}));
    let doc = cc_ingest::doc_id("notes/memo.md");
    assert_eq!(
        out.text,
        "1 passage matches \"supplier\", best first:\n\
         {0} notes/memo.md, read_document page 1, chars 48–89: \"The parts arrived late from the supplier.\""
    );
    assert_eq!(
        out.shown,
        [Shown {
            kind: HandleKind::Evidence,
            key: format!("span:{doc}:48:89")
        }]
    );
    assert!(rendered.contains("ev_1 notes/memo.md"), "{rendered}");
    fx.spans_slice_back(&out);
    // The handle a search showed is a quote the evidence tool reads back.
    let (out, _) = fx.ok("evidence", json!({"of": ["ev_1"]}));
    assert_eq!(
        out.text,
        "  {0} notes/memo.md, read_document page 1, chars 48–89: \"The parts arrived late from the supplier.\""
    );
    let (out, _) = fx.ok("search_project", json!({"query": "zeppelin"}));
    assert_eq!(
        out.text,
        "Nothing in the documents matches \"zeppelin\"; try other words, or resolve a name."
    );
    // A span handle for text this project does not hold is not in this project.
    fx.book.mint(HandleKind::Evidence, "span:doc_elsewhere:0:5");
    assert_eq!(
        fx.call("evidence", json!({"of": ["ev_2"]})),
        Err(ToolError::NotInProject)
    );
}

#[test]
fn braces_in_free_text_are_doubled_and_only_this_pages_things_are_shown() {
    let mut out = String::new();
    escape("a {b} c", &mut out);
    assert_eq!(out, "a {{b}} c");
    let mut refs = Refs::default();
    let a = refs.show(HandleKind::Node, "A:a");
    let b = refs.show(HandleKind::Node, "B:b");
    assert_eq!(refs.show(HandleKind::Node, "A:a"), a);
    let lines = [Line::default().r(b).t(" then ").r(a).t(" {x}")];
    let out = render(&refs.0, lines.iter(), None);
    assert_eq!(out.text, "{0} then {1} {{x}}");
    assert_eq!(out.shown[0].key, "B:b");
}

#[test]
fn a_long_line_is_cut_at_a_space_and_places_find_their_page() {
    let long = format!("{}\nshort", "word ".repeat(100));
    let shown = display_lines(&long);
    assert_eq!(shown.len(), 4);
    assert!(shown.iter().all(|(_, l)| l.chars().count() <= WRAP));
    assert_eq!(shown[0].0, 0);
    assert_eq!(shown[3], (501, "short".to_string()));
    let starts: Vec<usize> = (0..45).map(|i| i * 10).collect();
    assert_eq!(page_of(&starts, 0), 1);
    assert_eq!(page_of(&starts, 199), 1);
    assert_eq!(page_of(&starts, 200), 2);
}

#[test]
fn a_tool_that_cannot_run_keeps_the_failing_crates_words() {
    let e = ToolError::failed("codex", &cc_codex::CodexError::EmptyField("title"));
    assert_eq!(
        e.correction(),
        "codex could not run: A page could not be saved because it had no title."
    );
    assert_eq!(e.entry().problem, "codex/empty-field");
}

#[test]
fn a_long_walk_is_paged_and_each_page_shows_only_what_it_names() {
    let mut fx = fixture("tools-paging");
    let g = Graph::new(&fx.store).expect("graph");
    let doc = cc_ingest::doc_id("notes/memo.md");
    let ada = NodeId::of("PERSON", "Ada Byron");
    for i in 0..25 {
        let task = g
            .add_node(NewNode::new("TASK", format!("Task {i:02}")))
            .expect("node");
        fx.keys.push(task.to_string());
        g.add_edge(NewEdge {
            from: ada.clone(),
            kind: "PARTICIPATED_IN".into(),
            to: task,
            reason: Reason::new("She was named on it").expect("reason"),
            deterministic: false,
            evidence: vec![NewEvidence {
                doc_id: doc.clone(),
                start: 8,
                end: 17,
                snippet: "Ada Byron".into(),
            }],
        })
        .expect("edge");
    }
    fx.ok("resolve", json!({"name": "ada"}));
    let (first, _) = fx.ok("neighbourhood", json!({"node": "N1"}));
    let lines: Vec<&str> = first.text.lines().collect();
    assert_eq!(lines.len(), 22);
    assert_eq!(lines[0], "{0} \"Ada Byron\" (PERSON) has 26 links:");
    assert_eq!(
        lines[21],
        "Page 1 of 2; call neighbourhood with page 2 for the next."
    );
    assert_eq!(first.shown.len(), 1 + 2 * 20);
    let (second, rendered) = fx.ok("neighbourhood", json!({"node": "N1", "page": 2}));
    let lines: Vec<&str> = second.text.lines().collect();
    assert_eq!(lines.len(), 8);
    assert_eq!(lines.last(), Some(&"Page 2 of 2."));
    assert_eq!(second.shown.len(), 1 + 2 * 6);
    assert!(
        second.shown.iter().all(|s| !first.shown[1..].contains(s)),
        "the second page shows only its own links"
    );
    assert!(rendered.starts_with("N1 \"Ada Byron\""), "{rendered}");
}

const LISTS: &str = "Steps agreed:\n1. Order new cases from the glass laminator.\n2. Book the re-inspection.\n\
- Ask the conservator to start early.\n•\n\
5. The storm of 9 February damaged the stairwell emergency lighting circuit. It rained.\n\
The fire doors failed their inspection on 17 February because both closers were too weak to pull the doors shut. \
The storm of 9 February contributed to the delay by damaging the stairwell emergency lighting circuit before it could be commissioned.\n";

fn with_lists(name: &str) -> Fixture {
    let mut fx = fixture(name);
    write(fx._folder.path(), "lists.md", LISTS);
    cc_ingest::map_folder(fx._folder.path(), &fx.store, |_| {}).expect("remap");
    fx.keys.push(cc_ingest::doc_id("lists.md"));
    fx
}

#[test]
fn a_list_marker_belongs_to_its_sentence_and_no_span_is_a_fragment() {
    let mut fx = with_lists("tools-lists");
    let (out, _) = fx.ok("read_document", json!({"path": "lists.md"}));
    let lines: Vec<&str> = out.text.lines().collect();
    assert_eq!(lines[0], "lists.md, lines 1–8 of 8:");
    assert_eq!(lines[1], "{0} Steps agreed:");
    assert_eq!(lines[2], "{1} 1. Order new cases from the glass laminator.");
    assert_eq!(lines[3], "{2} 2. Book the re-inspection.");
    assert_eq!(lines[4], "{3} - Ask the conservator to start early.");
    assert_eq!(lines[5], "•", "a marker alone on its line is not a quote");
    assert_eq!(
        lines[6],
        "{4} 5. The storm of 9 February damaged the stairwell emergency lighting circuit. It rained."
    );
    // A line too long to show whole breaks between its sentences, never inside one.
    assert!(
        lines[7].starts_with("{5} The fire doors failed"),
        "{}",
        lines[7]
    );
    assert!(lines[7].ends_with("pull the doors shut."), "{}", lines[7]);
    assert!(
        lines[8].starts_with("{6} The storm of 9 February contributed"),
        "{}",
        lines[8]
    );
    assert!(
        lines[8].ends_with("before it could be commissioned."),
        "{}",
        lines[8]
    );
    fx.spans_slice_back(&out);
    for s in &out.shown {
        let mut parts = s.key.rsplitn(3, ':');
        let end: usize = parts.next().expect("end").parse().expect("end");
        let start: usize = parts.next().expect("start").parse().expect("start");
        assert!(end - start >= 12, "a fragment was made a quote: {}", s.key);
    }
}

#[test]
fn the_same_sentence_has_the_same_key_through_either_tool() {
    let mut fx = with_lists("tools-same-key");
    let (read, _) = fx.ok("read_document", json!({"path": "lists.md"}));
    for (query, n) in [("commissioned", 6), ("laminator", 1), ("rained", 4)] {
        let (found, _) = fx.ok("search_project", json!({"query": query}));
        let hit = found
            .shown
            .iter()
            .find(|s| s.key.contains(&cc_ingest::doc_id("lists.md")))
            .unwrap_or_else(|| panic!("{query} found in lists.md: {}", found.text));
        assert_eq!(hit.key, read.shown[n].key, "{query}");
        fx.spans_slice_back(&found);
    }
}

#[test]
fn search_and_reading_reach_the_projects_drawn_on_each_named() {
    let (_a, own) = cc_store::testing::temp_project("tools-own").expect("own");
    let (_b, theirs) = cc_store::testing::temp_project("tools-drawn").expect("drawn");
    let mine = TempDir::new("tools-own-folder").expect("temp");
    std::fs::write(
        mine.path().join("brief.md"),
        "# Brief\n\nThe harbour needs a crane.",
    )
    .expect("write");
    let company = TempDir::new("tools-drawn-folder").expect("temp");
    std::fs::write(
        company.path().join("case-study.md"),
        "# Case study\n\nWe installed a harbour crane for the port authority.",
    )
    .expect("write");
    cc_ingest::map_folder(mine.path(), &own, |_| {}).expect("own mapped");
    cc_ingest::map_folder(company.path(), &theirs, |_| {}).expect("drawn mapped");
    let drawn = [cc_ingest::Drawn {
        id: "p2",
        name: "Company project",
        store: &theirs,
    }];
    let book = HandleBook::new();
    let call = |name: &str, args: Value| ToolCall {
        id: EffectId(1),
        name: name.into(),
        args,
    };
    let out = crate::dispatch_across(
        &own,
        &drawn,
        &book,
        &call("search_project", json!({"query": "harbour crane"})),
        None,
        Default::default(),
    )
    .expect("search");
    assert!(
        out.text.contains("Company project › case-study.md"),
        "{}",
        out.text
    );
    assert!(out.text.contains("brief.md"), "{}", out.text);
    assert!(
        out.shown.iter().any(|s| s.key.starts_with("span:p2/doc_")),
        "{:?}",
        out.shown
    );
    let read = crate::dispatch_across(
        &own,
        &drawn,
        &book,
        &call(
            "read_document",
            json!({"path": "Company project › case-study.md"}),
        ),
        None,
        Default::default(),
    )
    .expect("read");
    assert!(read.text.contains("port authority"), "{}", read.text);
    // By its path alone, when the asking project has no document there.
    let read = crate::dispatch_across(
        &own,
        &drawn,
        &book,
        &call("read_document", json!({"path": "case-study.md"})),
        None,
        Default::default(),
    )
    .expect("read");
    assert!(read.text.contains("port authority"), "{}", read.text);
    // Without it drawn on, the asking project reads only its own.
    let alone = crate::dispatch(
        &own,
        &book,
        &call("search_project", json!({"query": "port authority"})),
    )
    .expect("search");
    assert!(!alone.text.contains("Company project"), "{}", alone.text);
}

/// S440: handed the hits gathered already for its query, the search shows them as its own search
/// would, page by page, and searches nothing: with hits that are not the query's, those are shown.
#[test]
fn a_search_handed_its_hits_shows_them_page_by_page_and_searches_nothing() {
    let (_a, own) = temp_project("tools-prepared").expect("own");
    let folder = TempDir::new("tools-prepared-folder").expect("temp");
    for i in 0..70 {
        std::fs::write(
            folder.path().join(format!("note-{i:02}.md")),
            format!(
                "# Note {i}\n\n{}Berth {i} is by the old quay.",
                "The harbour needs a crane. ".repeat(1 + i % 4)
            ),
        )
        .expect("write");
    }
    cc_ingest::map_folder(folder.path(), &own, |_| {}).expect("mapped");
    let search = |query: &str, page: usize, hits: Option<&[cc_ingest::ChunkHit]>| {
        let call = ToolCall {
            id: EffectId(1),
            name: "search_project".into(),
            args: json!({"query": query, "page": page}),
        };
        // A new book each time, so the handles are minted alike.
        let out = crate::dispatch_across(
            &own,
            &[],
            &HandleBook::new(),
            &call,
            None,
            Prepared { order: None, hits },
        )
        .expect("search");
        (out.text, out.shown)
    };
    let gathered = cc_ingest::gather_across(&own, &[], "harbour crane", GATHER, None)
        .expect("gathered")
        .first(&own, &[], GATHER)
        .expect("its first");
    assert_eq!(gathered.len(), 70);
    for page in 1..=4 {
        assert_eq!(
            search("harbour crane", page, Some(&gathered)),
            search("harbour crane", page, None),
            "page {page}"
        );
    }
    // Reordered, the handed hits follow the order as a search's own do.
    let order = [gathered[40].chunk.id.clone(), gathered[3].chunk.id.clone()];
    let call = ToolCall {
        id: EffectId(1),
        name: "search_project".into(),
        args: json!({"query": "harbour crane"}),
    };
    let ordered = |hits| {
        crate::dispatch_across(
            &own,
            &[],
            &HandleBook::new(),
            &call,
            None,
            Prepared {
                order: Some(&order),
                hits,
            },
        )
        .expect("search")
        .text
    };
    assert_eq!(ordered(Some(&gathered)), ordered(None));
    assert_ne!(ordered(None), search("harbour crane", 1, None).0);
    // Nothing is searched: handed two hits, it shows those two, whatever the query finds.
    let (two, _) = search("harbour crane", 1, Some(&gathered[..2]));
    assert!(two.starts_with("2 passages match"), "{two}");
}

#[test]
fn a_walk_from_a_project_drawn_on_runs_in_its_graph_and_names_it() {
    let company = fixture("tools-walk-drawn");
    let (_a, own) = temp_project("tools-walk-own").expect("own");
    let drawn = [cc_ingest::Drawn {
        id: "p2",
        name: "Company project",
        store: &company.store,
    }];
    let mut book = HandleBook::new();
    let mut ledger = Ledger::new();
    let mut run = |book: &mut HandleBook,
                   name: &str,
                   args: Value|
     -> Result<(ToolOutput, String), ToolError> {
        let call = ToolCall {
            id: EffectId(1),
            name: name.into(),
            args,
        };
        let out = crate::dispatch_across(&own, &drawn, book, &call, None, Default::default())?;
        let rendered = render_output(book, &mut ledger, &out);
        Ok((out, rendered))
    };
    // Resolving a name asks every project's graph; a thing from one drawn on is named with it.
    let (out, text) = run(&mut book, "resolve", json!({"name": "Ada Byron"})).expect("resolve");
    assert!(text.contains(" in Company project"), "{text}");
    let node = out
        .shown
        .iter()
        .find(|s| s.kind == HandleKind::Node)
        .expect("a node")
        .key
        .clone();
    assert!(node.starts_with("@p2/"), "{node}");
    let handle = book
        .handle_for(HandleKind::Node, &node)
        .expect("minted")
        .to_string();
    // Its neighbourhood and its quotes are walked in its graph, and come back qualified.
    let (out, text) = run(&mut book, "neighbourhood", json!({"node": handle})).expect("walk");
    assert!(!out.shown.is_empty(), "{text}");
    assert!(
        out.shown
            .iter()
            .all(|s| s.key.starts_with("@p2/") || s.key.starts_with("span:p2/")),
        "{:?}",
        out.shown
    );
    let (out, text) = run(&mut book, "evidence", json!({"of": [handle]})).expect("quotes");
    assert!(text.contains("Company project › "), "{text}");
    assert!(
        out.shown
            .iter()
            .any(|s| s.key.starts_with("span:p2/") || s.key.starts_with("@p2/ev_")),
        "{:?}",
        out.shown
    );
}

/// S080: a page read from the web and kept in the project is shown as `read_document` shows a file:
/// its address, each sentence after a quote handle whose span slices back out of the kept text, and a
/// footer that names `read_document` for the next page; `read_document` and `search_project` then
/// reach it by its address and its words, and give each sentence the same key.
#[test]
fn a_kept_page_is_shown_like_a_document_and_read_and_searched_like_one() {
    let mut fx = fixture("tools-page");
    let scratch = TempDir::new("tools-page-scratch").expect("scratch");
    let address = "https://ports.example.org/lights";
    let html: String = (1..=30)
        .map(|i| format!("<p>Beacon {i} marks the channel.</p>"))
        .collect();
    let (doc, _) = cc_ingest::keep_fetched(
        &fx.store,
        &cc_ingest::InProcess,
        scratch.path(),
        &cc_ingest::FetchedPage {
            asked: address,
            address,
            host: "ports.example.org",
            kind: "html",
            query: Some("harbour lighting"),
            at: 1_794_319_320,
        },
        html.into_bytes(),
        &cc_ingest::Caps::default(),
    )
    .expect("kept");

    let out = document_shown(&fx.store, &fx.book, &doc, 1).expect("shown");
    let lines: Vec<&str> = out.text.lines().collect();
    assert_eq!(lines[0], format!("{address}, lines 1–20 of 30:"));
    assert_eq!(lines[1], "{0} Beacon 1 marks the channel.");
    assert_eq!(
        lines[21],
        "Page 1 of 2; call read_document with page 2 for the next."
    );
    assert_eq!(out.shown.len(), 20);
    assert!(out.shown.iter().all(|s| s.kind == HandleKind::Evidence));
    assert_eq!(out.shown[0].key, format!("span:{}:0:27", doc.id));
    fx.spans_slice_back(&out);
    let last = document_shown(&fx.store, &fx.book, &doc, 2).expect("shown");
    assert_eq!(
        last.text.lines().next(),
        Some(format!("{address}, lines 21–30 of 30:").as_str())
    );
    assert_eq!(
        document_shown(&fx.store, &fx.book, &doc, 3)
            .expect_err("past the end")
            .correction(),
        "read_document: page 3 is past the end; there are 2 pages."
    );

    // Kept, it is one of the project's documents: read by its address, found by its words.
    let (read, _) = fx.ok("read_document", json!({"path": address, "page": 2}));
    assert_eq!(read.text, last.text);
    assert_eq!(read.shown, last.shown);
    let (found, _) = fx.ok("search_project", json!({"query": "Beacon 7 channel"}));
    assert!(
        found
            .shown
            .iter()
            .any(|s| out.shown.iter().any(|o| o.key == s.key)),
        "a sentence has one key however it is reached"
    );
    assert!(found.text.contains(address), "{}", found.text);
}
