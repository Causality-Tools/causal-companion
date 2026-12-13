//! Story S120: document types with templates (E16-Modules-and-Angles.md). A type is a row in the
//! person's library, copied into each project, with its fields, summary, sensitivity, template, how
//! sources show and marking; System One suggests each document's type during mapping, in shadow until
//! the person's corrections draw its line, and the person's choice outranks it; `create_document`
//! builds from the type's template. Every type, module, template and file here is invented.

use super::*;
use crate::doc_types::{
    FieldKind, Marking, NewType, SourcesAs, TemplateKind, TypeField, add, calibration,
    check_template, choose, held, library, project_types, take_in, type_of, types_of,
};
use cc_core::Way;
use cc_models::Sensitivity;
use serde_json::json;
use std::io::Write;
use zip::write::SimpleFileOptions;

const S1: &str = "pplx-decider-flash:4b";
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const DOTX: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml";
const DOTM: &str = "application/vnd.ms-word.template.macroEnabledTemplate.main+xml";

/// A Word template whose body style is `HouseBody`, in Georgia, with a footer, its main part of
/// `main_type`.
fn word_template(main_type: &str) -> Vec<u8> {
    let parts: Vec<(&str, String)> = vec![
        (
            "[Content_Types].xml",
            format!(
                r#"{DECL}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{main_type}"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/><Override PartName="/word/footer1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/document.xml",
            format!(
                r#"{DECL}<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body><w:p><w:r><w:t>Sample text.</w:t></w:r></w:p><w:sectPr><w:footerReference w:type="default" r:id="rId9"/><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:body></w:document>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"{DECL}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{R}/styles" Target="styles.xml"/><Relationship Id="rId9" Type="{R}/footer" Target="footer1.xml"/></Relationships>"#
            ),
        ),
        (
            "word/styles.xml",
            format!(
                r#"{DECL}<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:default="1" w:styleId="HouseBody"><w:name w:val="Normal"/><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="HouseTitle"><w:name w:val="Title"/><w:basedOn w:val="HouseBody"/></w:style><w:style w:type="paragraph" w:styleId="HouseHeading"><w:name w:val="heading 1"/><w:basedOn w:val="HouseBody"/></w:style></w:styles>"#
            ),
        ),
        (
            "word/footer1.xml",
            format!(
                r#"{DECL}<w:ftr xmlns:w="{W}"><w:p><w:r><w:t>House footer</w:t></w:r></w:p></w:ftr>"#
            ),
        ),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in parts {
        zip.start_file(name, SimpleFileOptions::default())
            .expect("starts");
        zip.write_all(body.as_bytes()).expect("writes");
    }
    zip.finish().expect("finishes").into_inner()
}

/// A deck the office crate wrote, which serves as a PowerPoint template.
fn deck_template() -> Vec<u8> {
    cc_office::write_pptx(
        &cc_office::DeckDraft {
            title: "Sample".into(),
            slides: vec![cc_office::SlideDraft {
                title: "Sample".into(),
                bullets: vec![cc_office::Paragraph::plain("Sample.")],
                notes: None,
            }],
            run: None,
            harness: None,
        },
        None,
    )
    .expect("a deck")
}

fn note_type() -> NewType {
    NewType {
        name: "Meeting note".into(),
        recognise: "Notes of a meeting: who came, what was said, what was agreed.".into(),
        fields: vec![
            TypeField {
                name: "held on".into(),
                kind: FieldKind::Date,
                required: true,
            },
            TypeField {
                name: "chair".into(),
                kind: FieldKind::Entity("PERSON".into()),
                required: false,
            },
            TypeField {
                name: "outcome".into(),
                kind: FieldKind::OneOf(vec!["agreed".into(), "deferred".into()]),
                required: false,
            },
        ],
        summary: "Say what was agreed, and by whom.".into(),
        sensitivity: Some(Sensitivity::Private),
        sources: SourcesAs::Footnotes,
        marking: Marking::Footer,
    }
}

fn log_type() -> NewType {
    NewType {
        name: "Field log".into(),
        recognise: "A dated log kept outdoors: readings, weather, counts.".into(),
        ..NewType::default()
    }
}

fn open_app(t: &TempDir) -> App {
    App::open(
        t.path().join("data"),
        &Keys::generate(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open")
}

/// S120, criterion 1: a type is a row in the person's library with its fields, summary, sensitivity,
/// template, how sources show and marking; copied into a project with its template, it is the
/// project's own: a library change shows as an update and reaches the copy only when taken in again.
#[test]
fn a_type_is_a_library_row_copied_into_a_project_with_every_part() {
    let t = TempDir::new("app-s120-library").expect("temp");
    let app = open_app(&t);
    let template = word_template(DOTX);
    let added = add(
        app.person(),
        &note_type(),
        Some(("House note.dotx", &template)),
    )
    .expect("added");
    assert_eq!(added.template_refused, None);
    let kept = added.doc_type;
    assert_eq!(kept.id, "own.meeting-note");
    assert_eq!(kept.module, None);

    // Read back from person.db, every part as it was given.
    let lib = library(app.modules(), app.person()).expect("library");
    let row = lib
        .iter()
        .find(|l| l.id == kept.id)
        .expect("in the library");
    assert_eq!(row, &kept);
    assert_eq!(row.fields.len(), 3);
    assert_eq!(row.fields[1].kind, FieldKind::Entity("PERSON".into()));
    assert!(row.fields[0].required);
    assert_eq!(row.summary, "Say what was agreed, and by whom.");
    assert_eq!(row.sensitivity, Some(Sensitivity::Private));
    assert_eq!(row.sources, SourcesAs::Footnotes);
    assert_eq!(row.marking, Marking::Footer);
    let tp = row.template.as_ref().expect("its template");
    assert_eq!(
        (tp.name.as_str(), tp.kind()),
        ("House note.dotx", Some(TemplateKind::Word))
    );
    assert_eq!(tp.bytes, template);

    // A Private type raises a Shared project's level, and keeps a Private project's.
    assert_eq!(
        row.level_in(Sensitivity::Confidential),
        Sensitivity::Private
    );
    assert_eq!(row.level_in(Sensitivity::Private), Sensitivity::Private);
    let plain = add(app.person(), &log_type(), None)
        .expect("added")
        .doc_type;
    assert_eq!(
        plain.level_in(Sensitivity::Confidential),
        Sensitivity::Confidential
    );

    // Copied into a project, with its template.
    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    let id = app.new_project("Notes", &folder).expect("made").id;
    let store = app.open_project(&id).expect("store");
    assert!(held(&store).expect("held").is_empty());
    let types = take_in(app.modules(), app.person(), &store, &kept.id).expect("taken in");
    assert_eq!(types.len(), 1);
    assert_eq!(types[0].doc_type, kept);
    assert!(!types[0].update);

    // The library changes: the copy is the project's own until the person takes the change in.
    let mut changed = note_type();
    changed.summary = "Say what was agreed.".into();
    add(app.person(), &changed, Some(("House note.dotx", &template))).expect("changed");
    let types = project_types(app.modules(), app.person(), &store).expect("types");
    assert!(types[0].update, "1 update available");
    assert_eq!(
        types[0].doc_type.summary,
        "Say what was agreed, and by whom."
    );
    let types = take_in(app.modules(), app.person(), &store, &kept.id).expect("reviewed");
    assert!(!types[0].update);
    assert_eq!(types[0].doc_type.summary, "Say what was agreed.");

    // One not in the library is refused in words.
    let e = take_in(app.modules(), app.person(), &store, "own.nothing").unwrap_err();
    assert_eq!(e.entry().problem, "app/no-such-document-type");
}

/// S120: a type's level can only rise; a field naming no base kind of thing, a field twice and a type
/// with no name or no way to recognise it are refused, each in words.
#[test]
fn a_type_only_raises_the_level_and_its_fields_are_checked() {
    let t = TempDir::new("app-s120-checks").expect("temp");
    let app = open_app(&t);
    let refused = |n: NewType| add(app.person(), &n, None).unwrap_err().entry();
    let lower = refused(NewType {
        sensitivity: Some(Sensitivity::Public),
        ..log_type()
    });
    assert_eq!(lower.problem, "app/document-type-lowers-level");
    assert!(lower.message.contains("only raise"), "{}", lower.message);
    let mut not_base = log_type();
    not_base.fields = vec![TypeField {
        name: "keeper".into(),
        kind: FieldKind::Entity("GARDENER".into()),
        required: false,
    }];
    let e = refused(not_base);
    assert_eq!(e.problem, "app/document-type-field");
    assert!(e.next_step.contains("PERSON"), "{}", e.next_step);
    let mut twice = log_type();
    twice.fields = vec![
        TypeField {
            name: "Count".into(),
            kind: FieldKind::Number,
            required: false,
        },
        TypeField {
            name: "count".into(),
            kind: FieldKind::Text,
            required: false,
        },
    ];
    assert_eq!(refused(twice).problem, "app/document-type-field");
    assert_eq!(
        refused(NewType {
            name: " ".into(),
            ..log_type()
        })
        .problem,
        "app/document-type-unnamed"
    );
    assert_eq!(
        refused(NewType {
            recognise: String::new(),
            ..log_type()
        })
        .problem,
        "app/document-type-unrecognisable"
    );
    assert!(
        library(app.modules(), app.person())
            .expect("lib")
            .is_empty()
    );
    // The kinds as the harness command writes them read back.
    for k in [
        FieldKind::Text,
        FieldKind::Flag,
        FieldKind::OneOf(vec!["a".into(), "b".into()]),
        FieldKind::Entity("PERSON".into()),
    ] {
        assert_eq!(FieldKind::from_word(&k.word()), Some(k));
    }
}

/// S120: a macro-enabled template is refused, by its name or, through the office crate, by what it
/// holds; the type is kept without it and says "This template can't be used", with why. A Word and a
/// PowerPoint template are each accepted.
#[test]
fn a_macro_enabled_template_is_refused_and_the_type_kept_without_it() {
    let t = TempDir::new("app-s120-macro").expect("temp");
    let app = open_app(&t);
    let by_name = add(
        app.person(),
        &log_type(),
        Some(("Log.dotm", &word_template(DOTX))),
    )
    .expect("kept");
    let why = by_name.template_refused.expect("refused");
    assert!(why.starts_with("This template can't be used:"), "{why}");
    assert!(why.contains("macro-enabled"), "{why}");
    assert_eq!(by_name.doc_type.template, None);

    let by_content = add(
        app.person(),
        &log_type(),
        Some(("Log.dotx", &word_template(DOTM))),
    )
    .expect("kept");
    let why = by_content.template_refused.expect("refused");
    assert!(why.contains("holds macros"), "{why}");
    let lib = library(app.modules(), app.person()).expect("lib");
    assert_eq!(lib.len(), 1);
    assert_eq!(lib[0].template, None, "kept without it");

    assert_eq!(
        check_template("Log.dotx", &word_template(DOTX)),
        Ok(TemplateKind::Word)
    );
    assert_eq!(
        check_template("Deck.pptx", &deck_template()),
        Ok(TemplateKind::PowerPoint)
    );
    assert!(check_template("Log.pdf", b"%PDF").is_err());
    assert!(check_template("Log.dotx", b"not a zip").is_err());
}

/// S120: a module's document types show in the library from its pack, with its summary and the
/// template in its folder, and are copied into a project when the module is switched on there.
#[test]
fn a_modules_types_show_from_packs_and_join_a_project_that_switches_it_on() {
    let t = TempDir::new("app-s120-pack").expect("temp");
    let app = open_app(&t);
    let dir = app.data_dir().added_modules().join("jots");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(
        dir.join("module.json"),
        r#"{"id":"jots","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Invented jots","about":"For invented notes.","overlays":[{"name":"jots.ITEM","refines":"TASK"}],
          "documentTypes":[{"name":"Jotting","recognise":"A short jotted note.","fields":[{"name":"jotted on","kind":"date","required":true}],"summary":"Say what it is about.","template":"jotting.dotx","sourcesShowAs":"comments"}]}"#,
    )
    .expect("manifest");
    std::fs::write(dir.join("jotting.dotx"), word_template(DOTX)).expect("template");
    let lib = library(app.modules(), app.person()).expect("lib");
    let jot = lib
        .iter()
        .find(|l| l.id == "jots.jotting")
        .expect("from packs");
    assert_eq!(jot.module.as_deref(), Some("jots"));
    assert_eq!(jot.summary, "Say what it is about.");
    assert_eq!(jot.fields[0].kind, FieldKind::Date);
    assert_eq!(
        jot.template.as_ref().map(|t| t.bytes.clone()),
        Some(word_template(DOTX))
    );

    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    let id = app.new_project("Notes", &folder).expect("made").id;
    let store = app.open_project(&id).expect("store");
    app.modules().set(&store, "jots", true).expect("on");
    let copies = held(&store).expect("held");
    assert_eq!(copies.len(), 1);
    assert_eq!(&copies[0], jot);
    // The template was copied in, never linked: the module's file going changes nothing.
    std::fs::remove_file(dir.join("jotting.dotx")).expect("removed");
    assert!(held(&store).expect("held")[0].template.is_some());
}

/// S317: a module's template edited keeping its size and modified time, as a copy that keeps times
/// leaves it, is not taken into a project from bytes its pin does not cover: taking the type in is
/// refused and the project's copy keeps its template. The app reads the template through again on the
/// next load, so its pin covers the edit and taking the type in again copies the edited template.
#[test]
fn a_template_edited_keeping_its_size_and_time_is_refused_once_then_read_again() {
    let t = TempDir::new("app-s317-same-time").expect("temp");
    let app = open_app(&t);
    let dir = app.data_dir().added_modules().join("jots");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(
        dir.join("module.json"),
        r#"{"id":"jots","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Invented jots","about":"For invented notes.","overlays":[{"name":"jots.ITEM","refines":"TASK"}],
          "documentTypes":[{"name":"Jotting","recognise":"A short jotted note.","summary":"Say what it is about.","template":"jotting.dotx"}]}"#,
    )
    .expect("manifest");
    let path = dir.join("jotting.dotx");
    let first = word_template(DOTX);
    std::fs::write(&path, &first).expect("template");
    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    let id = app.new_project("Notes", &folder).expect("made").id;
    let store = app.open_project(&id).expect("store");
    app.modules().set(&store, "jots", true).expect("on");
    let pin = || {
        app.modules()
            .loaded_modules()
            .iter()
            .find(|l| l.manifest().id == "jots")
            .expect("loads")
            .pin()
    };
    let was_pinned = pin();
    let template = || {
        held(&store).expect("held")[0]
            .template
            .clone()
            .map(|t| t.bytes)
    };
    assert_eq!(template(), Some(first.clone()));

    // The first entry's modified time, in its local header, flipped: a template that still opens,
    // of the same size, and the file's own modified time put back.
    let mut edited = first.clone();
    edited[10] ^= 0xff;
    assert_ne!(edited, first);
    assert!(
        check_template("jotting.dotx", &edited).is_ok(),
        "still a template"
    );
    let at = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .expect("modified");
    std::fs::write(&path, &edited).expect("edited");
    std::fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|f| f.set_modified(at))
        .expect("modified time put back");

    let refused = take_in(app.modules(), app.person(), &store, "jots.jotting")
        .expect_err("bytes its pin does not cover are not taken in");
    assert_eq!(refused.entry().problem, "app/module-changed");
    assert_eq!(
        template(),
        Some(first.clone()),
        "the project's copy keeps its template"
    );

    assert_ne!(pin(), was_pinned, "the next load reads the template again");
    let types = take_in(app.modules(), app.person(), &store, "jots.jotting").expect("taken in");
    assert!(!types[0].update);
    assert_eq!(template(), Some(edited));
}

/// A project over `files` (name, text), mapped, its library holding the two invented types and the
/// project both, and a System One host answering `said` for each document.
async fn setup(
    t: &TempDir,
    files: &[(&str, &str)],
    said: serde_json::Value,
) -> (App, StubServer, String) {
    let app = open_app(t);
    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    for (name, text) in files {
        std::fs::write(folder.join(name), text).expect("file");
    }
    let s1 = system_one_host(S1, said).await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("s1");
    app.new_project("Notes", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    for n in [note_type(), log_type()] {
        let id = add(app.person(), &n, None).expect("added").doc_type.id;
        take_in(app.modules(), app.person(), &store, &id).expect("taken in");
    }
    (app, s1, entry.id)
}

fn picks(probabilities: serde_json::Value) -> serde_json::Value {
    json!({"document_type": {"type": "choice", "probabilities": probabilities}})
}

/// The suggestion's requests to System One so far.
fn asked(s1: &StubServer) -> Vec<serde_json::Value> {
    s1.requests()
        .iter()
        .filter(|r| r.path == "/v1/systemone")
        .map(|r| r.json())
        .filter(|v| v["questions"].get("document_type").is_some())
        .collect()
}

/// S360: a decision server that is not Ollama (it lists the decision model at `/v1/models` and
/// answers `/v1/systemone`) serves a use of System One as an Ollama host does: the use takes its
/// decision model from the role, on a host of either kind.
#[tokio::test(flavor = "current_thread")]
async fn a_decision_server_beside_ollama_serves_a_use_of_system_one() {
    const DECIDER: &str = "pplx-decider-v1.3";
    let t = TempDir::new("app-s360-decision-server").expect("temp");
    let app = open_app(&t);
    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("monday.md"),
        "# Monday meeting\n\nPresent: Ada, Ben. Agreed: the plan.",
    )
    .expect("file");
    let server = StubServer::start().await.expect("stub");
    server.respond_json(
        "/v1/models",
        200,
        &json!({"object": "list", "data": [{"id": DECIDER, "object": "model",
            "meta": {"engine": "mlx"}}]}),
    );
    server.respond("/health", 200, "application/json", r#"{"status":"ok"}"#);
    server.answers_the_decision_test();
    server.answer_questions(
        "/v1/systemone",
        &picks(json!({"own.meeting-note": 0.8, "own.field-log": 0.1, "(none)": 0.1})),
    );
    app.add_host(&server.url(), false, |_| {})
        .await
        .expect("the decision server");
    app.new_project("Notes", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    for n in [note_type(), log_type()] {
        let id = add(app.person(), &n, None).expect("added").doc_type.id;
        take_in(app.modules(), app.person(), &store, &id).expect("taken in");
    }

    let done = app.suggest_document_types(&entry.id).await.expect("asked");
    assert_eq!((done.asked, done.too_long, done.cannot), (1, 0, None));
    let reqs = asked(&server);
    assert_eq!(reqs.len(), 1, "the decision server was asked");
    assert_eq!(reqs[0]["model"], DECIDER);
    let of = types_of(&store).expect("types");
    assert_eq!(of[0].detected.as_deref(), Some("own.meeting-note"));
    assert_eq!(of[0].fit, Some(0.8));
}

/// S120, criterion 2: System One is asked one choice question per document over the project's types,
/// from its name and opening text, each option a type's "how to recognise it"; what it detected is a
/// suggestion in shadow, never the document's type, until a line is drawn; the person's choice
/// outranks it; a document already asked about is not asked again.
#[tokio::test(flavor = "current_thread")]
async fn system_one_suggests_a_files_type_and_the_persons_correction_outranks_it() {
    let t = TempDir::new("app-s120-suggest").expect("temp");
    let (app, s1, id) = setup(
        &t,
        &[
            (
                "monday.md",
                "# Monday meeting\n\nPresent: Ada, Ben. Agreed: the plan.",
            ),
            ("readings.txt", "Readings at dawn: 4, 7, 2. Rain."),
        ],
        picks(json!({"own.meeting-note": 0.7, "own.field-log": 0.2, "(none)": 0.1})),
    )
    .await;
    let done = app.suggest_document_types(&id).await.expect("asked");
    assert_eq!((done.asked, done.too_long, done.cannot), (2, 0, None));
    let reqs = asked(&s1);
    assert_eq!(reqs.len(), 2, "one question per document");
    let q = &reqs[0]["questions"]["document_type"];
    assert_eq!(q["type"], "choice");
    assert_eq!(
        q["criteria"]["own.meeting-note"],
        "Meeting note: Notes of a meeting: who came, what was said, what was agreed."
    );
    assert!(q["criteria"].get("(none)").is_some());
    let states: Vec<String> = reqs
        .iter()
        .map(|r| r["state"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        states
            .iter()
            .any(|s| s.contains("monday.md") && s.contains("Agreed: the plan.")),
        "{states:?}"
    );

    let store = app.open_project(&id).expect("store");
    let of = types_of(&store).expect("types");
    assert_eq!(of.len(), 2);
    for d in &of {
        assert_eq!(d.detected.as_deref(), Some("own.meeting-note"));
        assert_eq!(d.fit, Some(0.7));
        assert_eq!(d.way, Way::Shadow, "no line yet");
        assert_eq!(d.type_id(), None, "a suggestion only, in shadow");
    }

    // The person's correction outranks it, and is a label the line is drawn from.
    choose(&store, "readings.txt", Some("own.field-log")).expect("chosen");
    assert_eq!(
        type_of(&store, "readings.txt").expect("type").as_deref(),
        Some("own.field-log")
    );
    let c = calibration(&store).expect("calibration");
    assert_eq!((c.kept, c.set_aside), (1, 0));
    choose(&store, "monday.md", Some("own.meeting-note")).expect("confirmed");
    assert_eq!(calibration(&store).expect("c").set_aside, 1);
    // Nothing changed: nothing is asked again.
    app.suggest_document_types(&id).await.expect("asked");
    assert_eq!(asked(&s1).len(), 2);
    assert_eq!(
        type_of(&store, "readings.txt").expect("type").as_deref(),
        Some("own.field-log"),
        "the choice still outranks what is detected"
    );
    // A type the project does not hold, or a document it does not have, is refused.
    assert_eq!(
        choose(&store, "monday.md", Some("own.nothing"))
            .unwrap_err()
            .entry()
            .problem,
        "app/no-such-document-type"
    );
    assert_eq!(
        choose(&store, "nowhere.md", None)
            .unwrap_err()
            .entry()
            .problem,
        "app/no-such-document"
    );
    // Taken back, the suggestion stands as a suggestion again.
    choose(&store, "readings.txt", None).expect("taken back");
    assert_eq!(type_of(&store, "readings.txt").expect("type"), None);
}

/// S120: once the person's corrections draw the suggestion's line, a sure suggestion counts as the
/// document's type on its own; one in more doubt stays a suggestion.
#[tokio::test(flavor = "current_thread")]
async fn once_the_corrections_draw_a_line_a_sure_suggestion_counts() {
    let t = TempDir::new("app-s120-line").expect("temp");
    let names: Vec<String> = (0..cc_core::MIN_KEPT)
        .map(|i| format!("log-{i:02}.md"))
        .collect();
    let texts: Vec<String> = (0..cc_core::MIN_KEPT)
        .map(|i| format!("Readings on day {i}: 3, 5."))
        .collect();
    let files: Vec<(&str, &str)> = names
        .iter()
        .zip(&texts)
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    let (app, s1, id) = setup(
        &t,
        &files,
        picks(json!({"own.meeting-note": 0.7, "own.field-log": 0.3})),
    )
    .await;
    app.suggest_document_types(&id).await.expect("asked");
    let store = app.open_project(&id).expect("store");
    // The person corrects every one: each a label kept, in doubt 0.300.
    for n in &names {
        choose(&store, n, Some("own.field-log")).expect("corrected");
    }
    let line = calibration(&store).expect("c").line.expect("a line");
    assert_eq!(line.line(), 250);

    // A sure suggestion (doubt 0.100) for a new file counts; one in doubt 0.400 does not.
    let sure = (0..)
        .map(|i| format!("minutes-{i}.md"))
        .find(|n| !cc_core::sampled(n))
        .expect("a name");
    let folder = t.path().join("notes");
    std::fs::write(folder.join(&sure), "Minutes: present, agreed.").expect("file");
    std::fs::write(folder.join("unsure.md"), "Minutes, or a log.").expect("file");
    drop(store);
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    s1.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": picks(json!({"own.meeting-note": 0.9, "own.field-log": 0.1}))}),
    );
    let done = app.suggest_document_types(&id).await.expect("asked");
    assert_eq!(done.asked, 2, "only the new files");
    let store = app.open_project(&id).expect("store");
    assert_eq!(
        type_of(&store, &sure).expect("type").as_deref(),
        Some("own.meeting-note")
    );
    s1.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": picks(json!({"own.meeting-note": 0.6, "own.field-log": 0.4}))}),
    );
    std::fs::write(folder.join("unsure.md"), "Minutes, or a log, changed.").expect("file");
    drop(store);
    app.map(&entry, |_| {}).expect("mapped");
    app.suggest_document_types(&id).await.expect("asked");
    let store = app.open_project(&id).expect("store");
    let unsure = types_of(&store)
        .expect("types")
        .into_iter()
        .find(|d| d.document == "unsure.md")
        .expect("asked");
    assert_eq!(unsure.way, Way::Slow);
    assert_eq!(
        unsure.type_id(),
        None,
        "in doubt above the line: the person's"
    );
}

/// S120: with no System One model there is no suggestion, and it says "Choose a type" with what it
/// needs; a document longer than the decision model reads is kept as too long, never cut.
#[tokio::test(flavor = "current_thread")]
async fn no_system_one_or_a_document_too_long_gives_no_suggestion() {
    let t = TempDir::new("app-s120-none").expect("temp");
    let app = open_app(&t);
    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("a.md"), "A note.").expect("file");
    app.new_project("Notes", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    // No type held: nothing to ask, and nothing said.
    let done = app.suggest_document_types(&entry.id).await.expect("ran");
    assert_eq!(done, crate::doc_types::Suggested::default());
    let store = app.open_project(&entry.id).expect("store");
    let tid = add(app.person(), &log_type(), None)
        .expect("added")
        .doc_type
        .id;
    take_in(app.modules(), app.person(), &store, &tid).expect("taken in");
    drop(store);
    let done = app.suggest_document_types(&entry.id).await.expect("ran");
    let why = done.cannot.expect("said");
    assert!(why.starts_with("Choose a type:"), "{why}");
    assert!(why.contains("a System One decision model"), "{why}");

    // A decision model that reads 64 tokens: the document is too long for it.
    // It answers the test of it when its host is added; what it reads is asked of its host again
    // when a document is sent.
    let s1 = system_one_host(S1, picks(json!({"own.field-log": 0.9}))).await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("s1");
    s1.respond_json(
        "/api/show",
        200,
        &json!({"details": {}, "capabilities": ["decision"],
                "model_info": {"general.architecture": "qwen3", "qwen3.context_length": 64}}),
    );
    let done = app.suggest_document_types(&entry.id).await.expect("ran");
    assert_eq!((done.asked, done.too_long), (1, 1));
    assert!(asked(&s1).is_empty(), "never sent to be cut");
    let store = app.open_project(&entry.id).expect("store");
    let of = types_of(&store).expect("types");
    assert!(of[0].too_long && of[0].detected.is_none());
}

/// S120: a map asks the suggestion for each document as it reads the folder, on the System One host
/// beside the extractor.
#[tokio::test(flavor = "current_thread")]
async fn a_map_suggests_each_documents_type() {
    let t = TempDir::new("app-s120-map").expect("temp");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(
        folder.join("minutes.md"),
        "Ada Byron chaired. Agreed: the plan.",
    )
    .expect("file");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let app = open_app(&t);
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    let s1 = system_one_host(
        S1,
        json!({"worth": {"type": "noul", "noul": 0.9},
               "document_type": {"type": "choice", "probabilities": {"own.meeting-note": 0.8, "(none)": 0.2}}}),
    )
    .await;
    app.add_host(&s1.url(), false, |_| {}).await.expect("s1");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    {
        let store = app.open_project(&entry.id).expect("store");
        let tid = add(app.person(), &note_type(), None)
            .expect("added")
            .doc_type
            .id;
        take_in(app.modules(), app.person(), &store, &tid).expect("taken in");
    }
    app.map(&entry, |_| {}).expect("mapped");
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    for _ in 0..8 {
        stub.script_chat(ChatScript::answer(
            r#"{"entities":[{"type":"PERSON","name":"Ada Byron","quote":"Ada Byron"}],"relations":[]}"#,
        ));
    }
    app.extract(&entry, &routes, |_| {}).await.expect("ran");
    let store = app.open_project(&entry.id).expect("store");
    let of = types_of(&store).expect("types");
    assert_eq!(of.len(), 1);
    assert_eq!(of[0].detected.as_deref(), Some("own.meeting-note"));
}

/// S120, criterion 3: `create_document` builds from the type's copied template, its styles found
/// through the office crate: the body takes the template's style and its footer is kept. A type with
/// no template writes the default; one in PowerPoint, or one the project does not hold, is refused.
#[test]
fn create_document_uses_the_types_template() {
    let t = TempDir::new("app-s120-write").expect("temp");
    let app = open_app(&t);
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    app.new_project("Demo", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    let store = app.open_project(&entry.id).expect("store");
    crate::work::save_last_answer(&store, &two_claims()).expect("saved");
    let template = word_template(DOTX);
    for (n, tp) in [
        (note_type(), Some(("House note.dotx", template.as_slice()))),
        (log_type(), None),
    ] {
        let id = add(app.person(), &n, tp).expect("added").doc_type.id;
        take_in(app.modules(), app.person(), &store, &id).expect("taken in");
    }
    let deck = deck_template();
    let id = add(
        app.person(),
        &NewType {
            name: "Briefing deck".into(),
            recognise: "Slides for a briefing.".into(),
            ..NewType::default()
        },
        Some(("Briefing.pptx", &deck)),
    )
    .expect("added")
    .doc_type
    .id;
    take_in(app.modules(), app.person(), &store, &id).expect("taken in");
    drop(store);

    let made = app
        .create_document(
            &entry,
            "ask-1",
            Some("own.meeting-note"),
            "harness 0.1.0",
            None,
        )
        .expect("written");
    let bytes = std::fs::read(&made.path).expect("the file");
    assert_eq!(cc_office::body_style(&bytes).as_deref(), Some("HouseBody"));
    assert_eq!(cc_office::read_anchors(&bytes).expect("anchors").len(), 2);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).expect("zip");
    let mut footer = String::new();
    std::io::Read::read_to_string(
        &mut zip.by_name("word/footer1.xml").expect("footer"),
        &mut footer,
    )
    .expect("read");
    assert!(footer.contains("House footer"));

    let plain = app
        .create_document(
            &entry,
            "ask-1",
            Some("own.field-log"),
            "harness 0.1.0",
            None,
        )
        .expect("written");
    let plain = std::fs::read(&plain.path).expect("the file");
    assert_ne!(cc_office::body_style(&plain).as_deref(), Some("HouseBody"));

    let e = app
        .create_document(
            &entry,
            "ask-1",
            Some("own.briefing-deck"),
            "harness 0.1.0",
            None,
        )
        .unwrap_err();
    assert_eq!(e.entry().problem, "app/document-type-not-word");
    let e = app
        .create_document(&entry, "ask-1", Some("own.nothing"), "harness 0.1.0", None)
        .unwrap_err();
    assert_eq!(e.entry().problem, "app/no-such-document-type");
}

/// A decision model whose request never comes back: it waits its turn on a host's queue for good.
struct NeverAnswers;

impl cc_models::DecisionModel for NeverAnswers {
    async fn decide(
        &self,
        _state: &str,
        _questions: &std::collections::BTreeMap<String, cc_models::Question>,
    ) -> std::result::Result<cc_models::Answers, cc_models::ModelsError> {
        std::future::pending().await
    }

    fn provenance(&self) -> cc_models::Provenance {
        cc_models::MockDecisions::sure(0.9).provenance()
    }
}

/// S363, criterion 5: Stop reaches a request that waits on the host's queue. The suggestion gives it
/// up at once, keeps nothing for the document, and the next map asks about it again.
#[tokio::test(flavor = "current_thread")]
async fn stop_gives_up_a_type_request_that_is_still_waiting() {
    let t = TempDir::new("app-s363-stop-type").expect("temp");
    let app = open_app(&t);
    let folder = t.path().join("notes");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("a.md"), "A note.").expect("file");
    app.new_project("Notes", &folder).expect("made");
    let entry = app.projects().expect("list").remove(0);
    app.map(&entry, |_| {}).expect("mapped");
    let store = app.open_project(&entry.id).expect("store");
    let tid = add(app.person(), &log_type(), None)
        .expect("added")
        .doc_type
        .id;
    take_in(app.modules(), app.person(), &store, &tid).expect("taken in");
    // Not stopped as the document comes up, stopped while its request waits.
    let looked = std::cell::Cell::new(0);
    let stop = || {
        looked.set(looked.get() + 1);
        looked.get() > 1
    };
    let done = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        crate::doc_types::suggest_with(&store, &NeverAnswers, &stop),
    )
    .await
    .expect("given up at once, not waited out")
    .expect("ran");
    assert_eq!(done.asked, 0);
    assert!(
        types_of(&store)
            .expect("types")
            .iter()
            .all(|d| d.detected.is_none())
    );
}
