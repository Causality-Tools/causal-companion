//! Story S117: the three tiers (E16-Modules-and-Angles.md). A tier D module the person adds to the data
//! folder loads at run time, beside the carried ones, with no restart; a tier B module's code is a crate
//! the composition root registers under its id, whose findings the host checks; a tier X module is
//! installed but off, and says why. Every module here is invented.

use super::*;
use crate::modules::{
    ADDED_TIER_B, Found, Modules, NO_CODE, Registry, TIER_X_OFF, findings_in, sort,
};
use cc_sdk::{BuiltIn, Finding, Thing, TierB, View};

fn manifest(id: &str, tier: &str, extra: &str) -> String {
    format!(
        r#"{{"id":"{id}","version":"1.0.0","tier":"{tier}","publisher":"An invented publisher","title":"Invented {id}","about":"An invented module.","overlays":[{{"name":"{id}.ITEM","refines":"TASK"}}]{extra}}}"#
    )
}

/// Writes a module's folder under `added`.
fn add(added: &Path, folder: &str, json: &str, files: &[(&str, &str)]) {
    let dir = added.join(folder);
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(dir.join("module.json"), json).expect("manifest");
    for (f, text) in files {
        std::fs::write(dir.join(f), text).expect("file");
    }
}

#[test]
fn a_tier_d_module_added_to_the_data_folder_loads_at_run_time_with_no_restart() {
    let t = TempDir::new("tier-d").expect("temp");
    let root = t.path().join("data");
    let app = App::open(&root, &Keys::generate(), IfMissing::Create, HOLDER).expect("app");
    let added = app.data_dir().added_modules();
    assert_eq!(app.modules().added_folder(), Some(added.as_path()));
    let carried = Modules::carried().listing().len();
    assert_eq!(
        app.modules().listing().len(),
        carried,
        "no folder, none added"
    );

    // Added while the app runs: the next call lists it, offers it and gives a project its kinds.
    let json = manifest("jots", "D", r#","extraction":{"guidance":"guidance.md"}"#);
    add(
        &added,
        "jots",
        &json,
        &[("guidance.md", "Record each jots.ITEM you read.")],
    );
    let listed = app.modules().listing();
    let jots = listed.iter().find(|m| m.name == "jots").expect("listed");
    assert!(
        jots.added && jots.refused.is_empty() && jots.off.is_none(),
        "{jots:?}"
    );
    assert_eq!(jots.tier, "D");
    assert!(
        listed.iter().filter(|m| m.name != "jots").all(|m| !m.added),
        "the carried ones come with the app"
    );
    let offered: Vec<String> = app
        .modules()
        .available()
        .expect("available")
        .into_iter()
        .map(|m| m.name)
        .collect();
    assert!(offered.contains(&"jots".to_string()), "{offered:?}");
    let o = app
        .modules()
        .ontology_with(&["jots".to_string()])
        .expect("ontology");
    assert!(o.allows_node("jots.ITEM"));
    assert!(o.guidance().iter().any(|g| g.contains("jots.ITEM")));
    let (_p, store) = cc_store::testing::temp_project("tier-d").expect("project");
    app.modules()
        .set(&store, "jots", true)
        .expect("switched on");
    assert!(
        app.modules()
            .ontology_of(&store)
            .expect("ontology")
            .allows_node("jots.ITEM")
    );

    // A twin made after reads the same folder.
    assert!(
        app.twin()
            .expect("twin")
            .modules()
            .listing()
            .iter()
            .any(|m| m.name == "jots")
    );

    // Changed on disk, the next call reads the change; removed, it is gone, and the project's
    // ontology is the base again.
    add(&added, "jots", &manifest("jots", "D", ""), &[]);
    let o = app
        .modules()
        .ontology_with(&["jots".to_string()])
        .expect("ontology");
    assert!(o.guidance().is_empty(), "its guidance went with the change");
    std::fs::remove_dir_all(added.join("jots")).expect("removed");
    assert_eq!(app.modules().listing().len(), carried);
    assert!(
        !app.modules()
            .ontology_of(&store)
            .expect("ontology")
            .allows_node("jots.ITEM")
    );
    app.modules()
        .set(&store, "jots", false)
        .expect("a gone module switches off");
}

#[test]
fn an_added_module_the_validator_refuses_or_whose_id_is_taken_never_loads_and_says_why() {
    let t = TempDir::new("tier-d-refused").expect("temp");
    let added = t.path().join("modules");
    let carried = Modules::carried().listing();
    let first = carried.first().expect("a carried module").name.clone();
    add(
        &added,
        "a-wrong",
        &manifest("wrong", "D", r#","extraction":{"guidance":"gone.md"}"#),
        &[],
    );
    add(&added, "b-taken", &manifest(&first, "D", ""), &[]);
    add(&added, "c-broken", "{ not json", &[]);
    std::fs::create_dir_all(added.join("d-no-manifest")).expect("a folder with no manifest");
    let modules = Modules::new(&added, Registry::new());
    let listed = modules.listing();
    let added_ones: Vec<_> = listed.iter().filter(|m| m.added).collect();
    assert_eq!(
        added_ones.len(),
        3,
        "a folder with no manifest is not a module: {added_ones:?}"
    );
    assert!(
        added_ones[0]
            .refused
            .iter()
            .any(|w| w.starts_with("extraction.guidance: names gone.md")),
        "{:?}",
        added_ones[0].refused
    );
    assert!(
        added_ones[1].refused[0].contains(&format!("already {first}")),
        "a carried module keeps its id: {:?}",
        added_ones[1].refused
    );
    assert_eq!(added_ones[2].name, "c-broken", "named by its folder");
    assert!(
        added_ones[2].refused[0].contains("is not JSON"),
        "{:?}",
        added_ones[2].refused
    );
    let offered: Vec<String> = modules
        .available()
        .expect("available")
        .into_iter()
        .map(|m| m.name)
        .collect();
    assert!(!offered.contains(&"wrong".to_string()));
    assert_eq!(
        offered.iter().filter(|n| **n == first).count(),
        1,
        "only the carried one"
    );
}

#[test]
fn a_tier_x_module_is_installed_but_off_and_says_why() {
    let t = TempDir::new("tier-x").expect("temp");
    let added = t.path().join("modules");
    let server = r#","requires":["sandbox"],"server":{"command":["./serve"],"tools":[{"name":"look","description":"Looks."}]},"checks":[{"code":"PROBE-SEEN","tool":"look"}],"reference":{"codes":[{"code":"PROBE-SEEN","means":"Seen."}]}"#;
    add(
        &added,
        "probe",
        &manifest("probe", "X", server),
        &[("serve", "#!/bin/sh\n")],
    );
    let modules = Modules::new(&added, Registry::new());
    let listed = modules.listing();
    let probe = listed.iter().find(|m| m.name == "probe").expect("listed");
    assert!(
        probe.refused.is_empty(),
        "its manifest is valid: {:?}",
        probe.refused
    );
    assert_eq!(probe.off.as_deref(), Some(TIER_X_OFF));
    assert!(TIER_X_OFF.starts_with("Can't run on this computer yet"));
    assert_eq!(probe.tier, "X");
    assert!(
        !modules
            .available()
            .expect("available")
            .iter()
            .any(|m| m.name == "probe"),
        "never offered to a project"
    );
    let (_p, store) = cc_store::testing::temp_project("tier-x").expect("project");
    let e = modules.set(&store, "probe", true).expect_err("refused");
    assert_eq!(e.entry().problem, "app/no-such-module");
    assert!(
        !modules
            .ontology_with(&["probe".to_string()])
            .expect("o")
            .allows_node("probe.ITEM")
    );
    // Installed but off, it keeps its id: a second module giving it is refused.
    add(&added, "probe-again", &manifest("probe", "D", ""), &[]);
    let again = modules
        .listing()
        .into_iter()
        .find(|m| m.added && !m.refused.is_empty())
        .expect("the second");
    assert!(
        again.refused[0].contains("already probe"),
        "{:?}",
        again.refused
    );
}

/// An invented tier B module's code: one check raising its code for each item with no date, and one
/// that names a handle the view does not hold.
struct Jots;
struct NoDate;
struct Stray;
impl BuiltIn for NoDate {
    fn run(&self, view: &View) -> Vec<Finding> {
        view.things
            .iter()
            .filter(|t| t.kind == "jots.ITEM" && !t.attributes.contains_key("date"))
            .map(|t| Finding {
                code: "JOTS-NO-DATE".into(),
                handles: vec![t.handle.clone()],
                words: format!("{} has no date", t.name),
            })
            .collect()
    }
}
impl BuiltIn for Stray {
    fn run(&self, _: &View) -> Vec<Finding> {
        vec![Finding {
            code: "JOTS-STRAY".into(),
            handles: vec!["nowhere".into()],
            words: "found".into(),
        }]
    }
}
impl TierB for Jots {
    fn id(&self) -> &str {
        "jots"
    }
    fn built_ins(&self) -> Vec<(&str, &dyn BuiltIn)> {
        vec![("no-date", &NoDate), ("stray", &Stray)]
    }
}

const TIER_B_CHECKS: &str = r#","checks":[{"code":"JOTS-NO-DATE","builtIn":"no-date"},{"code":"JOTS-STRAY","builtIn":"stray"}],"reference":{"codes":[{"code":"JOTS-NO-DATE","means":"No date."},{"code":"JOTS-STRAY","means":"Stray."}]}"#;

fn carried_b(json: &'static str) -> Found {
    static FILES: &[(&str, &str)] = &[];
    static SIZES: &[(&str, u64)] = &[("module.json", 1)];
    Found::carried(&("jots", json, FILES, SIZES))
}

#[test]
fn a_tier_b_module_runs_only_with_its_code_registered_and_the_host_checks_its_findings() {
    let json: &'static str = Box::leak(manifest("jots", "B", TIER_B_CHECKS).into_boxed_str());
    let found = [carried_b(json)];

    // Its code not in this build: installed but off, never offered.
    let (loaded, listed) = sort(&found, &Registry::new());
    assert!(loaded.is_empty());
    assert_eq!(listed[0].off.as_deref(), Some(NO_CODE));

    // Registered under its id by the composition root, it loads and its checks run on a typed view.
    let code = Registry::new().with(Jots).expect("registered");
    assert_eq!(code.ids(), ["jots"]);
    let (loaded, listed) = sort(&found, &code);
    assert!(
        listed[0].off.is_none() && listed[0].refused.is_empty(),
        "{:?}",
        listed[0]
    );
    let view = View {
        things: vec![
            Thing {
                handle: "n1".into(),
                kind: "jots.ITEM".into(),
                name: "First".into(),
                attributes: [("date".to_string(), "2026-01-02".to_string())].into(),
            },
            Thing {
                handle: "n2".into(),
                kind: "jots.ITEM".into(),
                name: "Second".into(),
                ..Default::default()
            },
        ],
        links: Vec::new(),
    };
    let (kept, refused) = findings_in(&loaded, &["jots".to_string()], &view);
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].code, "JOTS-NO-DATE");
    assert_eq!(kept[0].handles, ["n2"]);
    assert_eq!(
        refused.len(),
        1,
        "the stray finding is refused: {refused:?}"
    );
    assert!(refused[0].contains("named nowhere, which the view it was handed does not hold"));
    let (none, _) = findings_in(&loaded, &[], &view);
    assert!(none.is_empty(), "only a switched-on module's checks run");

    // A second crate under a taken id is refused.
    let e = Registry::new()
        .with(Jots)
        .and_then(|r| r.with(Jots))
        .expect_err("refused");
    assert!(e.entry().message.contains("jots"));

    // Code that lacks a check its manifest names: installed but off, naming the check.
    let more: &'static str = Box::leak(
        manifest(
            "jots",
            "B",
            r#","checks":[{"code":"JOTS-NO-DATE","builtIn":"no-date"},{"code":"JOTS-GONE","builtIn":"gone"}],"reference":{"codes":[{"code":"JOTS-NO-DATE","means":"No date."},{"code":"JOTS-GONE","means":"Gone."}]}"#,
        )
        .into_boxed_str(),
    );
    let (loaded, listed) = sort(&[carried_b(more)], &code);
    assert!(loaded.is_empty());
    let off = listed[0].off.as_deref().expect("off");
    assert!(
        off.contains("checks[1].builtIn: the code compiled in has no check called gone"),
        "{off}"
    );

    // A tier B manifest added from a folder never runs, whatever is registered: tier B is first party.
    let t = TempDir::new("tier-b-added").expect("temp");
    let added = t.path().join("modules");
    add(&added, "jots", &manifest("jots", "B", TIER_B_CHECKS), &[]);
    let modules = Modules::new(&added, code);
    let jots = modules
        .listing()
        .into_iter()
        .find(|m| m.name == "jots")
        .expect("listed");
    assert_eq!(jots.off.as_deref(), Some(ADDED_TIER_B));
    let (kept, _) = modules.findings(&["jots".to_string()], &view);
    assert!(kept.is_empty());
}

/// S121: the starter module and the worked example modules in the repository's `templates/` load as a
/// person's added modules do: none refused or off, each one's harness base assembles over the pinned
/// core, and the worked example's document type keeps its Word template, which opens.
#[test]
fn the_template_and_worked_example_modules_load_and_their_harness_assembles() {
    let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
    for (folder, ids) in [
        (templates.clone(), vec!["my-module"]),
        (
            templates.join("examples"),
            vec!["audit", "student-research"],
        ),
    ] {
        let modules = Modules::new(&folder, Registry::new());
        let added: Vec<_> = modules.listing().into_iter().filter(|m| m.added).collect();
        let names: Vec<&str> = added.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ids);
        for m in &added {
            assert!(m.refused.is_empty() && m.off.is_none(), "{m:?}");
        }
        let loaded = modules.loaded_modules();
        for id in ids {
            crate::modules::harness_from(&loaded, &[id.to_string()])
                .unwrap_or_else(|e| panic!("{id}'s harness base: {e}"));
        }
    }
    let modules = Modules::new(templates.join("examples"), Registry::new());
    let types = modules
        .loaded_modules()
        .into_iter()
        .find(|l| l.manifest().id == "student-research")
        .expect("loaded")
        .document_types()
        .expect("its types are read");
    let review = types
        .iter()
        .find(|t| t.name == "Literature review")
        .expect("the review type");
    let template = review.template.as_ref().expect("its template is kept");
    assert_eq!(
        crate::doc_types::check_template(&template.name, &template.bytes),
        Ok(crate::doc_types::TemplateKind::Word)
    );
}

/// S317: a file an added module's manifest names that is swapped for a link after its folder was listed
/// is never followed, whatever the link points at, and one grown past the size it was listed at is not
/// read whole: each is refused as a file that could not be read, naming its field.
#[cfg(unix)]
#[test]
fn a_named_file_swapped_for_a_link_or_grown_after_listing_is_refused() {
    let t = TempDir::new("tier-d-swapped").expect("temp");
    let added = t.path().join("added");
    let secret = t.path().join("secret.md");
    std::fs::write(&secret, "Not the module's.").expect("secret");
    let typed = r#","extraction":{"guidance":"guidance.md"},"documentTypes":[{"name":"Jotting","recognise":"A short jotted note.","template":"jot.dotx"}]"#;
    let files = [
        ("guidance.md", "Read each jot."),
        ("jot.dotx", "A template."),
    ];
    add(&added, "jots", &manifest("jots", "D", typed), &files);
    let dir = added.join("jots");
    let refused = |swap: &dyn Fn(&Path)| {
        let found = Found::on_disk(&dir);
        for (file, _) in files {
            swap(&dir.join(file));
        }
        let (loaded, listed) = sort(&[found], &Registry::new());
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::remove_file(&path).expect("removed");
            std::fs::write(&path, text).expect("restored");
        }
        assert!(loaded.is_empty(), "{:?}", listed[0]);
        listed[0].refused.clone()
    };
    let (loaded, _) = sort(&[Found::on_disk(&dir)], &Registry::new());
    assert_eq!(loaded.len(), 1, "as listed, it loads");

    let linked = refused(&|path| {
        std::fs::remove_file(path).expect("removed");
        std::os::unix::fs::symlink(&secret, path).expect("linked");
    });
    assert_eq!(
        linked,
        ["extraction.guidance: guidance.md could not be read"]
    );
    let grown = refused(&|path| {
        let mut bytes = std::fs::read(path).expect("read");
        bytes.extend_from_slice(b" And more.");
        std::fs::write(path, bytes).expect("grown");
    });
    assert_eq!(
        grown,
        ["extraction.guidance: guidance.md could not be read"]
    );

    // The template alone, linked after listing, refuses the module naming its type.
    let found = Found::on_disk(&dir);
    let template = dir.join("jot.dotx");
    std::fs::remove_file(&template).expect("removed");
    std::os::unix::fs::symlink(&secret, &template).expect("linked");
    let (loaded, listed) = sort(&[found], &Registry::new());
    assert!(loaded.is_empty(), "{:?}", listed[0]);
    assert!(
        listed[0].refused[0].contains("jot.dotx") && listed[0].refused[0].contains("Jotting"),
        "{:?}",
        listed[0].refused
    );
}

/// S317, S120: a module the binary carries holds only its `.md` files as text, so a template one of its
/// document types names that it does not carry as text leaves that type without a template, as before
/// templates were hashed; the module is not refused for it.
#[test]
fn a_carried_modules_type_whose_template_is_not_carried_as_text_loads_without_it() {
    static FILES: &[(&str, &str)] = &[];
    static SIZES: &[(&str, u64)] = &[("module.json", 1), ("templates/jot.dotx", 4096)];
    let typed = r#","documentTypes":[{"name":"Jotting","recognise":"A short jotted note.","template":"templates/jot.dotx"}]"#;
    let json: &'static str = Box::leak(manifest("jots", "D", typed).into_boxed_str());
    let (loaded, listed) = sort(
        &[Found::carried(&("jots", json, FILES, SIZES))],
        &Registry::new(),
    );
    assert!(listed[0].refused.is_empty(), "{:?}", listed[0].refused);
    let types = loaded[0].document_types().expect("its types are read");
    assert_eq!(types[0].name, "Jotting");
    assert_eq!(types[0].template, None);
}
