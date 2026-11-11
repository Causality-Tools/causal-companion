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
        "checks": [{"code": "BED-NO-SOIL", "template": "missing-attribute", "documentType": "Bed plan", "field": "soil"}],
        "sensitivityFloor": "private"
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
    assert_eq!(m.sensitivity_floor, crate::Floor::Private);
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
