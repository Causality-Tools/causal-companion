//! S121: the angle file's and the document type file's refusals, each naming its field, every problem at
//! once; and their schemas kept beside the types and the starter templates.

use crate::{
    ANGLE_SCHEMA_FILE, Base, DOCUMENT_TYPE_SCHEMA_FILE, Folder, Manifest, Problem,
    angle_schema_text, document_type_schema_text, validate_angle, validate_document_type,
};
use serde_json::{Value, json};
use std::path::Path;

/// An invented base: a few kinds of thing under their apexes, and two kinds of link.
const BASE: Base = Base {
    types: &[
        ("DOCUMENT", "ASSET"),
        ("PERSON", "IDENTITY"),
        ("ORGANISATION", "IDENTITY"),
        ("AMOUNT", "VALUE"),
    ],
    edges: &["PART_OF", "CONCERNS"],
    ends_meet: None,
};

/// An invented module an angle sits over: one kind of thing, one of link, two layouts and a seed skill.
fn module() -> Manifest {
    serde_json::from_value(json!({
        "id": "ledger", "version": "1.0.0", "tier": "D", "publisher": "An invented publisher",
        "title": "Ledger", "about": "An invented module.",
        "overlays": [
            {"name": "ledger.ENTRY", "refines": "AMOUNT"},
            {"name": "ledger.BOOKED_TO", "link": {"from": ["ledger.ENTRY"], "to": ["ORGANISATION"]}}
        ],
        "harness": {"skills/answer/SKILL.md": "skill.md"},
        "arcs": {
            "year-end": [{"id": "a", "title": "A", "brief": "B"}],
            "review": [{"id": "a", "title": "A", "brief": "B"}]
        }
    }))
    .expect("an invented module reads")
}

fn angle() -> Value {
    json!({
        "$schema": "./angle.schema.json",
        "id": "second-look",
        "name": "Second look",
        "handle": "@second-look",
        "over": "ledger",
        "chatFraming": "Answer as a second reader: say what a first reading missed.",
        "arc": "review",
        "focusTypes": ["ledger.ENTRY", "PERSON"],
        "skills": ["answer"],
        "strings": {"report.voice": "Plain and direct."}
    })
}

fn has(found: &[Problem], field: &str, words: &str) -> bool {
    found
        .iter()
        .any(|p| p.field == field && p.words.contains(words))
}

fn refused(found: Result<impl std::fmt::Debug, Vec<Problem>>) -> Vec<Problem> {
    found.expect_err("refused")
}

#[test]
fn an_angle_over_its_module_passes() {
    let m = module();
    let a = validate_angle(&angle().to_string(), Some(&m), &BASE).expect("passes");
    assert_eq!(a.id, "second-look");
    assert_eq!(a.over, "ledger");
    assert_eq!(a.focus_types, ["ledger.ENTRY", "PERSON"]);
}

#[test]
fn an_angle_is_refused_with_every_problem_at_once_each_naming_its_field() {
    let m = module();
    let mut a = angle();
    a["id"] = json!("Second Look");
    a["handle"] = json!("second");
    a["name"] = json!("  ");
    a["arc"] = json!("tax");
    a["focusTypes"] = json!(["ledger.BOOKED_TO", "ledger.INVENTED", "CONCERNS"]);
    a["skills"] = json!(["plan"]);
    a["strings"] = json!({"report.voice": "x".repeat(2_001), "chat.opening": " "});
    let p = refused(validate_angle(&a.to_string(), Some(&m), &BASE));
    assert!(has(&p, "id", "is not lowercase kebab"), "{p:?}");
    assert!(has(&p, "handle", "is not an @ and lowercase kebab"));
    assert!(has(&p, "name", "is empty"));
    assert!(has(
        &p,
        "arc",
        "tax is not one of ledger's report layouts; they are review, year-end"
    ));
    assert!(has(&p, "focusTypes[0]", "is a kind of link"));
    assert!(has(&p, "focusTypes[1]", "an angle never adds a kind"));
    assert!(has(&p, "focusTypes[2]", "is a kind of link"));
    assert!(has(
        &p,
        "skills[0]",
        "names the skill plan, which ledger's harness does not hold"
    ));
    assert!(has(&p, "strings[\"report.voice\"]", "over the cap of 2000"));
    assert!(has(&p, "strings[\"chat.opening\"]", "is empty"));
    assert_eq!(p.len(), 10, "{p:?}");
}

#[test]
fn an_angle_never_declares_a_kind_a_check_or_a_level_nor_is_a_default() {
    let mut a = angle();
    a["overlays"] = json!([{"name": "ledger.MINE", "refines": "PERSON"}]);
    a["sensitivity"] = json!("secret");
    a["sensitivityFloor"] = json!("private");
    a["default"] = json!(true);
    a["colour"] = json!("red");
    a["focusTypes"] = json!("PERSON");
    let p = refused(validate_angle(&a.to_string(), Some(&module()), &BASE));
    assert!(has(&p, "overlays", "only a module adds kinds"), "{p:?}");
    // S235: a level is the person's, for each project; an angle is never told a module may set one.
    for f in ["sensitivity", "sensitivityFloor"] {
        assert!(
            has(
                &p,
                f,
                "neither an angle nor a module sets a sensitivity level; the person sets one level for each project. Remove the field"
            ),
            "{p:?}"
        );
    }
    assert!(has(
        &p,
        "default",
        "only a module's own angle is its default"
    ));
    assert!(has(
        &p,
        "colour",
        "is not an angle field; the fields are $schema, id"
    ));
    assert!(has(&p, "focusTypes", "invalid type"));
    assert_eq!(p.len(), 6, "{p:?}");
}

#[test]
fn an_angle_holds_its_framing_inline_and_within_its_cap() {
    let mut a = angle();
    a["chatFraming"] = json!("prompts/framing.md");
    let p = refused(validate_angle(&a.to_string(), Some(&module()), &BASE));
    assert!(has(&p, "chatFraming", "names a file"), "{p:?}");
    a["chatFraming"] = json!("y ".repeat(4_001));
    let p = refused(validate_angle(&a.to_string(), Some(&module()), &BASE));
    assert!(has(&p, "chatFraming", "over the cap of 8000"), "{p:?}");
}

#[test]
fn an_angle_needs_the_module_it_names() {
    let p = refused(validate_angle(&angle().to_string(), None, &BASE));
    assert!(
        has(
            &p,
            "over",
            "names ledger, which is not among the modules that load here"
        ),
        "{p:?}"
    );
    let mut other = module();
    other.id = "other".into();
    let p = refused(validate_angle(&angle().to_string(), Some(&other), &BASE));
    assert!(
        has(&p, "over", "names ledger, but the module given is other"),
        "{p:?}"
    );
    let mut a = angle();
    a.as_object_mut().expect("object").remove("over");
    let p = refused(validate_angle(&a.to_string(), Some(&module()), &BASE));
    assert!(has(&p, "over", "is missing"), "{p:?}");
}

fn document_type() -> Value {
    json!({
        "$schema": "./document-type.schema.json",
        "name": "Agreement",
        "recognise": "An agreement between named parties, with numbered clauses.",
        "fields": [
            {"name": "parties", "kind": {"entity": "ORGANISATION"}, "required": true},
            {"name": "effective", "kind": "date"},
            {"name": "termMonths", "kind": "number"},
            {"name": "renews", "kind": "flag"},
            {"name": "law", "kind": {"oneOf": ["here", "elsewhere"]}},
            {"name": "notice", "kind": "text"}
        ],
        "summary": "Say who the parties are and how it ends.",
        "sensitivity": "project",
        "template": "agreement.dotx",
        "sourcesShowAs": "comments",
        "marking": "header"
    })
}

fn folder(files: &[(&str, u64)]) -> Folder {
    Folder::of(files.iter().map(|(f, n)| ((*f).to_string(), *n)))
}

#[test]
fn a_document_type_with_its_template_passes() {
    let f = folder(&[("document-type.json", 10), ("agreement.dotx", 2_000)]);
    let d = validate_document_type(&document_type().to_string(), &f, &BASE).expect("passes");
    assert_eq!(d.name, "Agreement");
    assert_eq!(d.fields.len(), 6);
    assert_eq!(d.marking, crate::Marking::Header);
}

#[test]
fn a_document_type_is_refused_with_every_problem_at_once_each_naming_its_field() {
    let mut d = document_type();
    d["recognise"] = json!(" ");
    d["fields"] = json!([
        {"name": "parties", "kind": {"entity": "ledger.ENTRY"}},
        {"name": "Notice Period", "kind": "text"},
        {"name": "name", "kind": "text"},
        {"name": "law", "kind": {"oneOf": []}},
        {"name": "court", "kind": {"oneOf": ["high", " ", "high"]}},
        {"name": "law", "kind": "text"}
    ]);
    d["summary"] = json!("prompts/summary.md");
    let f = folder(&[("document-type.json", 10)]);
    let p = refused(validate_document_type(&d.to_string(), &f, &BASE));
    assert!(has(&p, "recognise", "is empty"), "{p:?}");
    assert!(has(
        &p,
        "fields[0].kind",
        "ledger.ENTRY is not a base kind of thing; they are DOCUMENT"
    ));
    assert!(has(&p, "fields[1].name", "is not camelCase"));
    assert!(has(
        &p,
        "fields[2].name",
        "a key every thing already carries"
    ));
    assert!(has(&p, "fields[3].kind", "lists no choice"));
    assert!(has(&p, "fields[4].kind.oneOf[1]", "is empty"));
    assert!(has(&p, "fields[4].kind.oneOf[2]", "high is listed twice"));
    assert!(has(&p, "fields[5].name", "law is declared twice"));
    assert!(has(
        &p,
        "summary",
        "names prompts/summary.md, which the type's folder does not hold"
    ));
    assert!(has(
        &p,
        "template",
        "names agreement.dotx, which the type's folder does not hold"
    ));
    assert_eq!(p.len(), 10, "{p:?}");
}

#[test]
fn a_document_type_declares_no_kind_and_its_level_only_rises() {
    let mut d = document_type();
    d["refines"] = json!("PERSON");
    d["overlays"] = json!([]);
    d["sensitivity"] = json!("public");
    d["fields"][0]["kind"] = json!("money");
    d["page"] = json!(1);
    let f = folder(&[("agreement.dotx", 2_000)]);
    let p = refused(validate_document_type(&d.to_string(), &f, &BASE));
    assert!(
        has(&p, "refines", "refines DOCUMENT and nothing else"),
        "{p:?}"
    );
    assert!(has(&p, "overlays", "refines DOCUMENT and nothing else"));
    assert!(has(&p, "sensitivity", "is not project or a higher level"));
    assert!(has(&p, "fields[0]", "unknown variant `money`"));
    assert!(has(&p, "page", "is not a document type field"));
    assert_eq!(p.len(), 5, "{p:?}");
}

#[test]
fn a_document_types_template_is_data_and_its_choices_fit_it() {
    let mut d = document_type();
    d["template"] = json!("agreement.dotm");
    let f = folder(&[("agreement.dotm", 2_000), ("deck.potx", 2_000)]);
    let p = refused(validate_document_type(&d.to_string(), &f, &BASE));
    assert!(has(&p, "template", "is macro-enabled"), "{p:?}");
    d["template"] = json!("agreement.pdf");
    let p = refused(validate_document_type(&d.to_string(), &f, &BASE));
    assert!(
        has(&p, "template", "is not a .dotx or .potx template"),
        "{p:?}"
    );
    d["template"] = json!("deck.potx");
    let p = refused(validate_document_type(&d.to_string(), &f, &BASE));
    assert!(
        has(&p, "sourcesShowAs", "comments fit a Word template"),
        "{p:?}"
    );
    assert!(has(&p, "marking", "a deck has no header to mark"));
    assert_eq!(p.len(), 2, "{p:?}");
    d["sourcesShowAs"] = json!("notes");
    d["marking"] = json!("footer");
    validate_document_type(&d.to_string(), &f, &BASE).expect("notes and a footer fit a deck");
    let mut w = document_type();
    w["sourcesShowAs"] = json!("notes");
    let f = folder(&[("agreement.dotx", 2_000)]);
    let p = refused(validate_document_type(&w.to_string(), &f, &BASE));
    assert!(has(&p, "sourcesShowAs", "notes are a slide's"), "{p:?}");
    w["template"] = json!("../agreement.dotx");
    w["sourcesShowAs"] = json!("footnotes");
    let p = refused(validate_document_type(&w.to_string(), &f, &BASE));
    assert!(
        has(&p, "template", "points outside the type's folder"),
        "{p:?}"
    );
}

/// The schemas are generated from the types: each field the shape check knows is in its schema, and the
/// copies the starter templates carry are what the types generate (`UPDATE_SCHEMA=1` writes them).
#[test]
fn the_entry_schemas_are_the_types_and_the_templates_carry_them() {
    let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    for (text, fields, at) in [
        (
            angle_schema_text(),
            crate::entries::ANGLE_FIELDS,
            templates.join("angle").join(ANGLE_SCHEMA_FILE),
        ),
        (
            document_type_schema_text(),
            crate::entries::DOCUMENT_TYPE_FIELDS,
            templates
                .join("document-type")
                .join(DOCUMENT_TYPE_SCHEMA_FILE),
        ),
        (
            crate::schema_text(),
            crate::validate::FIELDS,
            templates.join("module").join(crate::SCHEMA_FILE),
        ),
    ] {
        let schema: Value = serde_json::from_str(&text).expect("schema is JSON");
        let mut props: Vec<&str> = schema["properties"]
            .as_object()
            .expect("properties")
            .keys()
            .map(String::as_str)
            .collect();
        let mut fields = fields.to_vec();
        props.sort_unstable();
        fields.sort_unstable();
        assert_eq!(props, fields, "the shape check knows every field");
        if std::env::var_os("UPDATE_SCHEMA").is_some() {
            std::fs::write(&at, &text).expect("schema written");
        }
        let checked_in = std::fs::read_to_string(&at).unwrap_or_default();
        assert!(
            checked_in == text,
            "{} is not the schema the types generate; run UPDATE_SCHEMA=1 cargo test -p cc-sdk",
            at.display()
        );
    }
}
