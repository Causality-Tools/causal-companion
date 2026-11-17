//! Story S288: the organisation's folder, chosen once, that every project draws on
//! (E20-Drawing-on-Projects.md, ADR 0114).

use super::adopt::{bare_project, open_app};
use super::*;
use crate::{ORGANISATION_MODULE, drawn_in, organisation_in};

/// A folder with one file in it, under the test's own.
fn folder(t: &TempDir, name: &str) -> std::path::PathBuf {
    let dir = t.path().join(name);
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(dir.join("about.md"), "# About us\n\nWe make lighting.\n").expect("file");
    dir
}

#[test]
fn the_organisations_folder_chosen_once_is_drawn_on_by_every_project() {
    let t = TempDir::new("app-organisation").expect("temp");
    let app = open_app(&t);
    let (one, two) = (bare_project(&app, "One"), bare_project(&app, "Two"));
    assert_eq!(app.organisation().expect("read"), None);
    assert!(app.sources(&one.id).expect("sources").is_empty());

    // Chosen: a Shared project is made over the folder, named after it and read as an organisation's
    // own knowledge, and nothing is mapped.
    let org = app
        .set_organisation(&folder(&t, "Our company"))
        .expect("chosen");
    assert_eq!((org.name.as_str(), org.private), ("Our company", false));
    assert_eq!(app.organisation().expect("read"), Some(org.clone()));
    assert_eq!(
        organisation_in(app.person()).expect("read"),
        Some(org.clone())
    );
    if app
        .modules()
        .available()
        .expect("modules")
        .iter()
        .any(|m| m.name == ORGANISATION_MODULE)
    {
        let store = app.open_project(&org.id).expect("store");
        let on = crate::modules::roles(&store).expect("roles");
        assert!(
            on.iter().any(|(name, _)| name == ORGANISATION_MODULE),
            "{on:?}"
        );
    }

    // Every other project draws on it, with no step of its own; it does not draw on itself.
    for p in [&one, &two] {
        let sources = app.sources(&p.id).expect("sources");
        assert_eq!(sources.len(), 1, "{sources:?}");
        assert_eq!(
            (
                sources[0].id.as_str(),
                sources[0].organisation,
                sources[0].gone
            ),
            (org.id.as_str(), true, false)
        );
        let (files, passed_over) = app.drawn_files(&p.id).expect("drawn");
        assert_eq!(
            files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["Our company"]
        );
        assert!(passed_over.is_empty(), "{passed_over:?}");
    }
    assert!(app.sources(&org.id).expect("sources").is_empty());
    assert!(app.drawn_files(&org.id).expect("drawn").0.is_empty());

    // A project that also added it by hand reads it once, as its own choice.
    app.draw_on(&one.id, &org.id).expect("added");
    let sources = app.sources(&one.id).expect("sources");
    assert_eq!(sources.len(), 1);
    assert!(!sources[0].organisation);
    assert!(app.stop_drawing_on(&one.id, &org.id).expect("removed"));

    // Removed in the settings: no project draws on it, and its project stays.
    assert!(app.clear_organisation().expect("cleared"));
    assert!(!app.clear_organisation().expect("nothing to clear"));
    assert!(drawn_in(app.person(), &two.id).expect("drawn").is_empty());
    assert!(
        app.projects()
            .expect("projects")
            .iter()
            .any(|p| p.id == org.id)
    );
}

#[test]
fn a_folder_a_project_already_reads_is_that_project_and_a_private_one_makes_every_turn_private() {
    let t = TempDir::new("app-organisation-existing").expect("temp");
    let app = open_app(&t);
    let dir = folder(&t, "Sales");
    let made = app.new_project("Our sales folder", &dir).expect("project");
    let other = bare_project(&app, "A report");
    assert_eq!(app.ask_level(&other), app.level(&other));

    // The folder is already a project's: that project is the organisation's, and none is made.
    let org = app.set_organisation(&dir).expect("chosen");
    assert_eq!(
        (org.id.as_str(), org.name.as_str()),
        (made.id.as_str(), "Our sales folder")
    );
    assert_eq!(app.projects().expect("projects").len(), 2);

    // Marked Private, it makes a turn in every project that draws on it Private (S158).
    app.set_sharing(&org.id, Sharing::Private).expect("private");
    assert_eq!(app.ask_level(&other), cc_models::Sensitivity::Private);
    app.set_sharing(&org.id, Sharing::Shared).expect("shared");
    assert_eq!(app.ask_level(&other), app.level(&other));

    // A folder whose name a project already has is made as the organisation's, said so.
    let again = folder(&t, "A report");
    app.clear_organisation().expect("cleared");
    let named = app.set_organisation(&again).expect("chosen");
    assert_eq!(named.name, "A report (organisation)");

    // Deleted, it is no longer chosen, and nothing is drawn on in its place.
    app.delete_project(&named.id).expect("deleted");
    assert_eq!(app.organisation().expect("read"), None);
    assert!(app.sources(&other.id).expect("sources").is_empty());

    // Failure: a folder that is not there is refused, and nothing is chosen.
    let missing = app.set_organisation(&t.path().join("nowhere")).unwrap_err();
    assert!(matches!(missing, AppError::NoSuchFolder(_)), "{missing:?}");
    assert_eq!(app.organisation().expect("read"), None);
}
