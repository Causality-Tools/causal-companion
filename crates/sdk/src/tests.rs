//! The validator's refusals, each naming its field, and the schema kept beside the types.

use crate::{
    Base, Folder, MANIFEST_FILE, PROMPT_CAP, Problem, check_dir, schema, schema_text, validate,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// An invented base: a few kinds of thing under their apexes, and two kinds of link.
const BASE: Base = Base {
    types: &[
        ("DOCUMENT", "ASSET"),
        ("PERSON", "IDENTITY"),
        ("ORGANISATION", "IDENTITY"),
        ("TASK", "OBJECT"),
        ("PLACE", "LOCATION"),
    ],
    edges: &["PART_OF", "CONCERNS"],
    ends_meet: None,
};

/// A module folder of its own under the system's temp folder, removed when dropped.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "cc-sdk-{}-{}-{name}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("temp folder");
        Self(path)
    }

    fn put(&self, file: &str, text: &str) -> &Self {
        let p = self.0.join(file);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).expect("folder");
        }
        std::fs::write(p, text).expect("written");
        self
    }

    fn manifest(&self, m: &Value) -> &Self {
        self.put(
            MANIFEST_FILE,
            &serde_json::to_string_pretty(m).expect("json"),
        )
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An invented module using every part of the manifest, all of it right.
fn good() -> Value {
    json!({
        "$schema": "../module.schema.json",
        "id": "garden",
        "version": "1.0.0",
        "tier": "D",
        "publisher": "An invented publisher",
        "title": "A garden's notes",
        "about": "For a folder of notes on beds, plantings and the work they need.",
        "optional": ["web"],
        "overlays": [
            {"name": "garden.BED", "refines": "PLACE", "apex": "LOCATION", "about": "a bed in the garden"},
            {"name": "garden.SOWING", "refines": "TASK"},
            {"name": "garden.PLANTED_IN", "link": {"from": ["garden.SOWING"], "to": ["garden.BED", "LOCATION"]}},
            {"name": "garden.TENDS", "refines": "CONCERNS", "link": {"from": ["IDENTITY"], "to": []}}
        ],
        "reference": {
            "glossary": "glossary.md",
            "codes": [{"code": "BED-NO-SOIL", "means": "a bed whose soil is not recorded"}]
        },
        "documentTypes": [{
            "name": "Bed plan",
            "recognise": "A page naming one bed and what is sown in it.",
            "fields": [
                {"name": "soil", "kind": {"oneOf": ["clay", "loam", "sand"]}, "required": true},
                {"name": "bed", "kind": {"entity": "garden.BED"}},
                {"name": "sown", "kind": "date"}
            ],
            "summary": "summary.md",
            "template": "plan.dotx",
            "sourcesShowAs": "comments"
        }],
        "extraction": {
            "framing": "This folder is a garden's own notes.",
            "guidance": "guidance.md",
            "edgeExamples": [{"good": "sown in the north bed in March", "bad": "related"}],
            "attributes": [{"type": "garden.BED", "name": "area", "kind": "number"}],
            "allowedTypes": ["garden.BED", "PERSON"],
            "allowedRelations": ["garden.PLANTED_IN", "PART_OF"]
        },
        "harness": {"skills/plan/SKILL.md": "plan-skill.md"},
        "arcs": {"season": [{"id": "beds", "title": "The beds", "brief": "Each bed and its state.", "needs": ["garden.BED"]}]},
        "angles": [{
            "id": "planner", "name": "The planner", "default": true, "handle": "@planner",
            "chatFraming": "Answer as the person who plans the season.", "arc": "season",
            "focusTypes": ["garden.BED"], "skills": ["plan"], "strings": {"greeting": "What is sown where?"}
        }],
        "sources": [{"id": "almanac", "host": "almanac.example.org"}],
        "checks": [{"code": "BED-NO-SOIL", "template": "missing-attribute", "documentType": "Bed plan", "field": "soil"}]
    })
}

fn good_dir(name: &str) -> Dir {
    let d = Dir::new(name);
    d.manifest(&good())
        .put("glossary.md", "Bed: a patch of soil.")
        .put("summary.md", "Summarise the bed.")
        .put("plan.dotx", "not really a template")
        .put("guidance.md", "Record each bed as a garden.BED.")
        .put(
            "plan-skill.md",
            "---\nname: plan\ndescription: Plan a season.\n---\nPlan.\n",
        );
    d
}

/// The problems a manifest is refused with, from its folder.
fn refused(d: &Dir) -> Vec<Problem> {
    check_dir(d.path(), &BASE).expect_err("refused")
}

fn has(problems: &[Problem], field: &str, words: &str) -> bool {
    problems
        .iter()
        .any(|p| p.field == field && p.words.contains(words))
}

fn with(edit: impl FnOnce(&mut Value)) -> Value {
    let mut m = good();
    edit(&mut m);
    m
}

#[test]
fn a_module_using_every_part_rightly_is_accepted() {
    let d = good_dir("good");
    let m = check_dir(d.path(), &BASE).expect("accepted");
    assert_eq!(m.id, "garden");
    assert_eq!(m.overlays.len(), 4);
}

/// S235 (ADR 0090): a project has one level, set by the person, so a module sets none. A manifest still
/// carrying `sensitivityFloor` is refused with words saying so, never read and ignored.
#[test]
fn a_manifest_carrying_a_sensitivity_floor_is_refused_as_a_module_sets_no_level() {
    for level in ["shared", "private"] {
        let d = good_dir("floor");
        d.manifest(&with(|m| m["sensitivityFloor"] = json!(level)));
        let p = refused(&d);
        assert!(
            has(
                &p,
                "sensitivityFloor",
                "a module sets no sensitivity level; the person sets one level for each project. Remove the field"
            ),
            "{p:?}"
        );
        assert_eq!(p.len(), 1, "{p:?}");
    }
}

#[test]
fn every_shape_problem_is_named_by_its_field_at_once() {
    let d = good_dir("shape");
    d.manifest(&with(|m| {
        let o = m.as_object_mut().expect("object");
        o.remove("publisher");
        o.insert("colour".into(), json!("green"));
        o["tier"] = json!("Z");
        o["overlays"][1]["refinez"] = json!("TASK");
        o.insert("requires".into(), json!(["telepathy"]));
    }));
    let p = refused(&d);
    assert!(has(&p, "publisher", "is missing"), "{p:?}");
    assert!(has(&p, "colour", "is not a manifest field"), "{p:?}");
    assert!(has(&p, "tier", "unknown variant"), "{p:?}");
    assert!(has(&p, "overlays[1]", "unknown field `refinez`"), "{p:?}");
    assert!(has(&p, "requires[0]", "unknown variant"), "{p:?}");
    assert_eq!(p.len(), 5, "{p:?}");
    // Text that is not JSON at all says so.
    d.put(MANIFEST_FILE, "{ not json");
    assert!(has(&refused(&d), MANIFEST_FILE, "is not JSON"));
}

#[test]
fn an_overlay_redeclaring_a_base_type_or_under_another_apex_is_refused() {
    let d = good_dir("overlays");
    d.manifest(&with(|m| {
        m["overlays"] = json!([
            {"name": "PERSON", "refines": "PERSON"},
            {"name": "garden.PERSON", "refines": "PERSON"},
            {"name": "garden.BED", "refines": "PLACE", "apex": "IDENTITY"},
            {"name": "BED", "refines": "PLACE"},
            {"name": "other.BED", "refines": "PLACE"},
            {"name": "garden.Bed", "refines": "PLACE"},
            {"name": "garden.SOWING", "refines": "SEASON"},
            {"name": "garden.SOWING2"},
            {"name": "garden.PLANTED_IN", "apex": "OBJECT", "refines": "TASK", "link": {"from": ["garden.NOTHING"]}}
        ]);
        m["documentTypes"][0]["fields"][1]["kind"] = json!({"entity": "garden.NOTHING"});
        m["extraction"]["attributes"] = json!([]);
        m["extraction"]["allowedTypes"] = json!([]);
        m["extraction"]["allowedRelations"] = json!([]);
        m["angles"][0]["focusTypes"] = json!([]);
    }));
    let p = refused(&d);
    assert!(
        has(&p, "overlays[0].name", "PERSON redeclares a base type"),
        "{p:?}"
    );
    assert!(
        has(&p, "overlays[1].name", "redeclares the base type PERSON"),
        "{p:?}"
    );
    assert!(
        has(
            &p,
            "overlays[2].apex",
            "under IDENTITY, but its base type PLACE is under LOCATION"
        ),
        "{p:?}"
    );
    assert!(
        has(
            &p,
            "overlays[3].name",
            "is not namespaced: name it garden.BED"
        ),
        "{p:?}"
    );
    assert!(
        has(
            &p,
            "overlays[4].name",
            "namespaced other, not the module's id garden"
        ),
        "{p:?}"
    );
    assert!(
        has(&p, "overlays[5].name", "Bed is not SCREAMING_SNAKE"),
        "{p:?}"
    );
    assert!(
        has(&p, "overlays[6].refines", "SEASON is not a base type"),
        "{p:?}"
    );
    assert!(
        has(&p, "overlays[7].refines", "names the base type it refines"),
        "{p:?}"
    );
    assert!(
        has(&p, "overlays[8].apex", "a kind of link is under no apex"),
        "{p:?}"
    );
    assert!(
        has(&p, "overlays[8].refines", "TASK is not a base kind of link"),
        "{p:?}"
    );
    assert!(
        has(&p, "overlays[8].link.from[0]", "garden.NOTHING is not"),
        "{p:?}"
    );
    assert!(
        has(&p, "documentTypes[0].fields[1].kind", "garden.NOTHING"),
        "{p:?}"
    );
}

#[test]
fn a_file_missing_outside_the_folder_or_over_its_cap_is_refused() {
    let d = good_dir("files");
    d.manifest(&with(|m| {
        m["reference"]["glossary"] = json!("missing.md");
        m["reference"]["method"] = json!("../method.md");
        m["extraction"]["guidance"] = json!("big.md");
        m["documentTypes"][0]["template"] = json!("plan.docx");
        m["harness"] =
            json!({"../skills/plan/SKILL.md": "plan-skill.md", "approach.md": "/etc/approach.md"});
        m["angles"][0]["skills"] = json!([]);
    }));
    d.put("big.md", &"x".repeat(PROMPT_CAP as usize + 1));
    let p = refused(&d);
    assert!(
        has(
            &p,
            "reference.glossary",
            "names missing.md, which the module's folder does not hold"
        ),
        "{p:?}"
    );
    assert!(
        has(&p, "reference.method", "points outside the module's folder"),
        "{p:?}"
    );
    assert!(has(&p, "extraction.guidance", "over the cap of"), "{p:?}");
    assert!(
        has(&p, "documentTypes[0].template", "not a .dotx or .potx"),
        "{p:?}"
    );
    assert!(
        has(
            &p,
            "harness[\"../skills/plan/SKILL.md\"]",
            "not a path inside"
        ),
        "{p:?}"
    );
    assert!(
        has(&p, "harness[\"approach.md\"]", "points outside"),
        "{p:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_folder_is_never_followed() {
    let outside = Dir::new("outside");
    outside.put("secret.md", "Not the module's.");
    let d = good_dir("link");
    std::os::unix::fs::symlink(
        outside.path().join("secret.md"),
        d.path().join("guidance-link.md"),
    )
    .expect("link");
    d.manifest(&with(|m| {
        m["extraction"]["guidance"] = json!("guidance-link.md")
    }));
    let p = refused(&d);
    assert!(
        has(
            &p,
            "extraction.guidance",
            "points outside the module's folder"
        ),
        "{p:?}"
    );
    assert!(
        Folder::read(d.path())
            .expect("read")
            .size("guidance-link.md")
            .is_none()
    );
}

/// S317: the app reads only plain files of a module's folder, never through a link, so a link that
/// stays inside the folder, to a file or to a folder on the way to one, is refused here too: a module
/// that validates also loads.
#[cfg(unix)]
#[test]
fn a_link_inside_the_folder_is_refused_as_the_app_does_not_read_through_it() {
    let d = good_dir("inner-link");
    d.put("notes/glossary.md", "Bed: a patch of soil.");
    std::os::unix::fs::symlink(
        d.path().join("guidance.md"),
        d.path().join("guidance-link.md"),
    )
    .expect("file link");
    std::os::unix::fs::symlink(d.path().join("notes"), d.path().join("linked"))
        .expect("folder link");
    d.manifest(&with(|m| {
        m["extraction"]["guidance"] = json!("guidance-link.md");
        m["reference"]["glossary"] = json!("linked/glossary.md");
    }));
    let p = refused(&d);
    assert!(
        has(&p, "extraction.guidance", "guidance-link.md is a link"),
        "{p:?}"
    );
    assert!(
        has(&p, "reference.glossary", "linked/glossary.md is a link"),
        "{p:?}"
    );
    let folder = Folder::read(d.path()).expect("read");
    assert_eq!(folder.size("guidance-link.md"), None);
    assert_eq!(folder.size("linked/glossary.md"), None);
    assert_eq!(folder.size("notes/glossary.md"), Some(21));
}

#[test]
fn source_and_server_hosts_are_plain_names() {
    let d = good_dir("hosts");
    d.manifest(&with(|m| {
        m["sources"] = json!([
            {"id": "a", "host": "https://almanac.example.org"},
            {"id": "b", "host": "almanac.example.org:8080"},
            {"id": "c", "host": "10.0.0.1"},
            {"id": "d", "host": "localhost"},
            {"id": "e", "host": "Almanac.example.org/path"}
        ]);
        m["optional"] = json!([]);
    }));
    let p = refused(&d);
    for i in 0..5 {
        assert!(
            has(
                &p,
                &format!("sources[{i}].host"),
                "is not a plain host name"
            ),
            "{i} {p:?}"
        );
    }
    assert!(
        has(&p, "sources", "names web in requires or optional"),
        "{p:?}"
    );
}

#[test]
fn tier_d_carries_no_code_and_tier_x_carries_its_server() {
    let d = good_dir("tiers");
    d.manifest(&with(|m| {
        m["checks"] = json!([
            {"code": "BED-NO-SOIL", "builtIn": "soil-check"},
            {"code": "BED-UNDECLARED", "template": "missing-attribute", "documentType": "Bed plan", "field": "colour"},
            {"code": "BED-NO-SOIL", "template": "missing-attribute", "builtIn": "x", "documentType": "Seed list", "field": "soil"}
        ]);
        m["server"] = json!({"command": ["./serve"]});
    }));
    let p = refused(&d);
    assert!(
        has(
            &p,
            "checks[0]",
            "tier D carries check templates only, no code"
        ),
        "{p:?}"
    );
    assert!(
        has(
            &p,
            "checks[1].code",
            "BED-UNDECLARED, which reference.codes does not declare"
        ),
        "{p:?}"
    );
    assert!(
        has(&p, "checks[1].field", "colour is not a field of Bed plan"),
        "{p:?}"
    );
    assert!(
        has(
            &p,
            "checks[2]",
            "names exactly one of template, builtIn and tool"
        ),
        "{p:?}"
    );
    assert!(
        has(&p, "checks[2].documentType", "Seed list is not one of"),
        "{p:?}"
    );
    assert!(
        has(
            &p,
            "server",
            "only tier X runs a server; this module is tier D"
        ),
        "{p:?}"
    );

    // Tier X without a server, and a server whose tool is not the one a check names.
    d.manifest(&with(|m| {
        m["tier"] = json!("X");
        m["checks"] = json!([{"code": "BED-NO-SOIL", "tool": "soil"}]);
    }));
    assert!(has(
        &refused(&d),
        "server",
        "tier X carries its server section"
    ));
    d.manifest(&with(|m| {
        m["tier"] = json!("X");
        m["checks"] = json!([{"code": "BED-NO-SOIL", "tool": "soil"}]);
        m["server"] = json!({"command": [""], "hosts": ["https://x.example.org"],
            "tools": [{"name": "dig", "description": "Digs.", "inputSchema": 3}]});
    }));
    let p = refused(&d);
    assert!(
        has(
            &p,
            "checks[0].tool",
            "soil is not a tool of the module's server"
        ),
        "{p:?}"
    );
    assert!(has(&p, "server.command", "names no command"), "{p:?}");
    assert!(
        has(&p, "server.hosts[0]", "is not a plain host name"),
        "{p:?}"
    );
    assert!(
        has(
            &p,
            "server.tools[0].inputSchema",
            "is not a JSON Schema object"
        ),
        "{p:?}"
    );
    // With its server and the tool its check names, tier X is accepted.
    d.manifest(&with(|m| {
        m["tier"] = json!("X");
        m["checks"] = json!([{"code": "BED-NO-SOIL", "tool": "soil"}]);
        m["server"] = json!({"command": ["./serve"], "hosts": ["almanac.example.org"],
            "tools": [{"name": "soil", "description": "Checks a bed's soil.", "inputSchema": {"type": "object"}}]});
    }));
    check_dir(d.path(), &BASE).expect("tier X with its server");
}

#[test]
fn the_header_and_the_parts_across_fields_are_checked() {
    let d = good_dir("header");
    d.manifest(&with(|m| {
        m["id"] = json!("Garden_Notes");
        m["version"] = json!("1.0");
        m["title"] = json!("  ");
        m["requires"] = json!(["web"]);
        m["angles"] = json!([
            {"id": "a", "name": "A", "default": true, "handle": "planner", "arc": "winter", "skills": ["prune"]},
            {"id": "a", "name": "B", "default": true, "handle": "@b", "focusTypes": ["garden.NOTHING"]}
        ]);
        m["reference"]["codes"] = json!([{"code": "bed-no-soil", "means": ""}]);
        m["checks"] = json!([]);
    }));
    let p = refused(&d);
    assert!(has(&p, "id", "is not lowercase kebab"), "{p:?}");
    assert!(has(&p, "version", "is not a version"), "{p:?}");
    assert!(has(&p, "title", "is empty"), "{p:?}");
    assert!(has(&p, "optional[0]", "is also in requires"), "{p:?}");
    assert!(has(&p, "angles", "2 angles are the default"), "{p:?}");
    assert!(
        has(&p, "angles[0].handle", "is not an @ and lowercase kebab"),
        "{p:?}"
    );
    assert!(
        has(
            &p,
            "angles[0].arc",
            "winter is not one of the module's arcs"
        ),
        "{p:?}"
    );
    assert!(has(&p, "angles[0].skills[0]", "the skill prune"), "{p:?}");
    assert!(has(&p, "angles[1].id", "a is declared twice"), "{p:?}");
    assert!(
        has(&p, "angles[1].focusTypes[0]", "garden.NOTHING"),
        "{p:?}"
    );
    assert!(has(&p, "reference.codes[0].code", "is not a code"), "{p:?}");
    assert!(has(&p, "reference.codes[0].means", "is empty"), "{p:?}");
    // Every overlay is namespaced by an id that is no longer the module's: each says so too.
    assert!(
        has(&p, "overlays[0].name", "not the module's id Garden_Notes"),
        "{p:?}"
    );
}

#[test]
fn a_folder_the_app_carries_is_checked_as_one_on_disk() {
    let d = good_dir("carried");
    let on_disk = Folder::read(d.path()).expect("read");
    let carried = Folder::of(
        [
            "glossary.md",
            "summary.md",
            "plan.dotx",
            "guidance.md",
            "plan-skill.md",
            MANIFEST_FILE,
        ]
        .iter()
        .map(|f| {
            let n = std::fs::metadata(d.path().join(f)).expect("file").len();
            ((*f).to_string(), n)
        }),
    );
    assert_eq!(on_disk, carried);
    let json = serde_json::to_string(&good()).expect("json");
    validate(&json, &carried, &BASE).expect("accepted");
    let p = validate(&json, &Folder::of([]), &BASE).expect_err("refused");
    assert!(has(&p, "extraction.guidance", "does not hold"), "{p:?}");
    // A problem reads as its field and its words, and as JSON for scripts.
    let one = &p[0];
    assert_eq!(one.to_string(), format!("{}: {}", one.field, one.words));
    let line = serde_json::to_value(one).expect("json");
    assert_eq!(line["field"], json!(one.field));
}

#[test]
fn the_schema_is_generated_from_the_types_and_its_checked_in_copy_matches() {
    let s = serde_json::to_value(schema()).expect("schema");
    assert_eq!(
        s["additionalProperties"],
        json!(false),
        "unknown fields refused"
    );
    let mut props: Vec<&str> = s["properties"]
        .as_object()
        .expect("properties")
        .keys()
        .map(String::as_str)
        .collect();
    let mut fields = crate::validate::FIELDS.to_vec();
    props.sort_unstable();
    fields.sort_unstable();
    assert_eq!(props, fields, "the shape check knows every field");

    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../modules")
        .join(crate::SCHEMA_FILE);
    if std::env::var_os("UPDATE_SCHEMA").is_some() {
        std::fs::write(&path, schema_text()).expect("schema written");
    }
    let checked_in = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        checked_in == schema_text(),
        "modules/{} is not the schema the types generate; run UPDATE_SCHEMA=1 cargo test -p cc-sdk",
        crate::SCHEMA_FILE
    );
}

// ---- S117 tier B: a module's code over a typed view, checked by the host and the test kit ----

mod tier_b {
    use crate::{
        BuiltIn, Finding, Manifest, Thing, TierB, View, accept, fits, run_checks, testkit,
    };
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn manifest(tier: &str, checks: serde_json::Value) -> Manifest {
        serde_json::from_value(json!({
            "id": "notes", "version": "1.0.0", "tier": tier, "publisher": "An invented publisher",
            "title": "Notes", "about": "An invented module.",
            "overlays": [{"name": "notes.ITEM", "refines": "TASK"}],
            "checks": checks
        }))
        .expect("manifest")
    }

    fn one_check() -> serde_json::Value {
        json!([{"code": "NOTES-NO-DATE", "builtIn": "no-date"}])
    }

    /// Raises its code for every item with no date.
    struct NoDate;
    impl BuiltIn for NoDate {
        fn run(&self, view: &View) -> Vec<Finding> {
            view.things
                .iter()
                .filter(|t| t.kind == "notes.ITEM" && !t.attributes.contains_key("date"))
                .map(|t| Finding {
                    code: "NOTES-NO-DATE".into(),
                    handles: vec![t.handle.clone()],
                    words: format!("{} has no date", t.name),
                })
                .collect()
        }
    }

    struct Code {
        id: &'static str,
        names: Vec<&'static str>,
        check: Box<dyn BuiltIn>,
    }
    impl TierB for Code {
        fn id(&self) -> &str {
            self.id
        }
        fn built_ins(&self) -> Vec<(&str, &dyn BuiltIn)> {
            self.names.iter().map(|n| (*n, &*self.check)).collect()
        }
    }

    fn code(check: impl BuiltIn + 'static) -> Code {
        Code {
            id: "notes",
            names: vec!["no-date"],
            check: Box::new(check),
        }
    }

    fn sample() -> View {
        let item = |h: &str, date: Option<&str>| Thing {
            handle: h.into(),
            kind: "notes.ITEM".into(),
            name: format!("Item {h}"),
            attributes: date
                .map(|d| [("date".to_string(), d.to_string())].into())
                .unwrap_or_default(),
        };
        View {
            things: vec![
                item("t1", Some("2026-01-02")),
                item("t2", None),
                item("t3", None),
            ],
            links: Vec::new(),
        }
    }

    #[test]
    fn conforming_code_passes_the_test_kit_and_its_findings_rest_on_handles() {
        let m = manifest("B", one_check());
        assert!(testkit::conformance(&m, &code(NoDate), &sample()).is_empty());
        let (found, refused) = run_checks(&m, &code(NoDate), &sample());
        assert!(refused.is_empty(), "{refused:?}");
        let handles: Vec<&str> = found.iter().map(|f| f.handles[0].as_str()).collect();
        assert_eq!(handles, ["t2", "t3"]);
        assert!(found.iter().all(|f| f.code == "NOTES-NO-DATE"));
    }

    #[test]
    fn code_that_does_not_fit_its_manifest_is_named() {
        let m = manifest("B", one_check());
        let wrong_id = Code {
            id: "other",
            ..code(NoDate)
        };
        let p = fits(&m, &wrong_id);
        assert!(
            p.iter()
                .any(|p| p.field == "id" && p.words.contains("other")),
            "{p:?}"
        );
        let lacking = Code {
            names: vec!["something-else"],
            ..code(NoDate)
        };
        let p = fits(&m, &lacking);
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(p[0].field, "checks[0].builtIn");
        let p = testkit::conformance(&m, &lacking, &sample());
        assert!(
            p.iter()
                .any(|p| p.words.contains("which no check of the manifest names")),
            "{p:?}"
        );
        let twice = Code {
            names: vec!["no-date", "no-date"],
            ..code(NoDate)
        };
        let p = testkit::conformance(&m, &twice, &sample());
        assert!(
            p.iter()
                .any(|p| p.words.contains("registers no-date twice")),
            "{p:?}"
        );
        let data = manifest("D", json!([]));
        assert!(fits(&data, &code(NoDate)).iter().any(|p| p.field == "tier"));
    }

    #[test]
    fn the_host_refuses_a_finding_with_another_code_no_handle_or_one_not_in_the_view() {
        let m = manifest("B", one_check());
        let check = &m.checks[0];
        let f = |code: &str, handles: &[&str]| Finding {
            code: code.into(),
            handles: handles.iter().map(|h| (*h).to_string()).collect(),
            words: "found".into(),
        };
        let (kept, refused) = accept(
            check,
            &sample(),
            vec![
                f("NOTES-NO-DATE", &["t2"]),
                f("NOTES-OTHER", &["t2"]),
                f("NOTES-NO-DATE", &[]),
                f("NOTES-NO-DATE", &["t9"]),
            ],
        );
        assert_eq!(kept, vec![f("NOTES-NO-DATE", &["t2"])]);
        let words: Vec<String> = refused.iter().map(ToString::to_string).collect();
        assert_eq!(words.len(), 3, "{words:?}");
        assert!(words[0].contains("raised NOTES-OTHER, which is not the code it declares"));
        assert!(words[1].contains("resting on no handle"));
        assert!(words[2].contains("named t9, which the view it was handed does not hold"));
    }

    #[test]
    fn the_test_kit_refuses_a_check_that_is_not_deterministic() {
        /// Finds a different thing each time it runs.
        struct Restless(AtomicUsize);
        impl BuiltIn for Restless {
            fn run(&self, view: &View) -> Vec<Finding> {
                let n = self.0.fetch_add(1, Ordering::SeqCst) % view.things.len();
                vec![Finding {
                    code: "NOTES-NO-DATE".into(),
                    handles: vec![view.things[n].handle.clone()],
                    words: "found".into(),
                }]
            }
        }
        let m = manifest("B", one_check());
        let p = testkit::conformance(&m, &code(Restless(AtomicUsize::new(0))), &sample());
        assert!(
            p.iter().any(|p| p.words.contains("must be deterministic")),
            "{p:?}"
        );
        // One that reads the view in its order rather than by handle is caught too.
        struct First;
        impl BuiltIn for First {
            fn run(&self, view: &View) -> Vec<Finding> {
                vec![Finding {
                    code: "NOTES-NO-DATE".into(),
                    handles: vec![view.things[0].handle.clone()],
                    words: "first".into(),
                }]
            }
        }
        let p = testkit::conformance(&m, &code(First), &sample());
        assert!(
            p.iter().any(|p| p.words.contains("must be deterministic")),
            "{p:?}"
        );
    }
}
