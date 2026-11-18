//! About's list of what the app ships with, each under its licence (S090, S302).

use super::*;
use std::collections::BTreeSet;
use std::path::PathBuf;

fn group(heading_starts: &str) -> NoticeGroupView {
    notices()
        .into_iter()
        .find(|g| g.heading.starts_with(heading_starts))
        .unwrap_or_else(|| panic!("no group headed {heading_starts:?}"))
}

fn ui() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../ui")
}

/// S090: each font the editor ships is named with its licence, and the licence's full text travels with the app.
#[test]
fn each_font_the_editor_ships_is_named_with_its_licence_and_its_text() {
    let fonts = group("The Word editor's fonts").notices;
    let names: Vec<&str> = fonts.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Caladea",
            "Carlito",
            "Liberation Mono",
            "Liberation Sans",
            "Liberation Serif",
            "Selawik",
            "TeX Gyre Adventor"
        ]
    );
    for f in &fonts {
        let upper = f.text.to_uppercase();
        match f.licence.as_str() {
            "SIL Open Font Licence 1.1" => {
                assert!(upper.contains("SIL OPEN FONT LICENSE"), "{}", f.name)
            }
            "GUST Font Licence" => assert!(upper.contains("GUST FONT LICENSE"), "{}", f.name),
            other => panic!("{other}"),
        }
    }
}

/// S302 criterion 1: the window's three fonts under the OFL 1.1, each with its copyright line, IBM Plex's with
/// its Reserved Font Name, and the licence's whole text, the same file the bundle carries beside the fonts.
#[test]
fn the_windows_fonts_are_named_with_their_copyright_and_the_ofl_text() {
    let fonts = group("The window's fonts").notices;
    let names: Vec<&str> = fonts.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Inter", "Space Grotesk", "IBM Plex Mono"]);
    for f in &fonts {
        assert_eq!(f.licence, "SIL Open Font Licence 1.1", "{}", f.name);
        let copyright = f.copyright.as_deref().expect("a copyright line");
        assert!(copyright.starts_with("Copyright"), "{copyright}");
        assert!(
            f.text.contains(copyright),
            "{}'s copyright line is in the licence file",
            f.name
        );
        assert!(
            f.text
                .contains("SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007")
        );
        assert!(f.text.contains("PERMISSION & CONDITIONS"));
        assert!(f.text.contains("TERMINATION"));
    }
    let plex = &fonts[2];
    assert_eq!(
        plex.copyright.as_deref(),
        Some("Copyright © 2017 IBM Corp. with Reserved Font Name \"Plex\"")
    );
    let notice =
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../NOTICE"))
            .expect("NOTICE");
    for f in &fonts {
        assert!(
            notice.contains(f.copyright.as_deref().unwrap()),
            "NOTICE credits {} as About does",
            f.name
        );
    }
}

/// S302 criterion 2: three, three-spritetext and the 3D graph libraries are named under MIT, each with its text.
#[test]
fn the_3d_libraries_are_named_under_mit_with_their_text() {
    let libraries = group("The 3D graph's libraries").notices;
    for name in [
        "three",
        "three-spritetext",
        "react-force-graph-3d",
        "3d-force-graph",
        "three-forcegraph",
        "three-render-objects",
    ] {
        let l = libraries
            .iter()
            .find(|l| l.name == name)
            .unwrap_or_else(|| panic!("About names {name}"));
        assert_eq!(l.licence, "MIT Licence", "{name}");
        assert!(
            l.text
                .contains("Permission is hereby granted, free of charge"),
            "{name}"
        );
    }
    for l in &libraries {
        assert!(!l.text.trim().is_empty(), "{}", l.name);
        if let Some(c) = &l.copyright {
            assert!(
                l.text.contains(c.as_str()),
                "{}'s copyright line is in its text",
                l.name
            );
        }
    }
}

/// The packages under the 3D view's roots in the lockfile that the window's build leaves out of the bundle
/// (checked against a production build's source map, 18 November 2026): build-time transforms, the
/// development half of prop-types, and d3 modules no bundled code reaches. `react` is the window's own.
const NOT_BUNDLED: &[&str] = &[
    "d3-format",
    "d3-time",
    "d3-time-format",
    "internmap",
    "js-tokens",
    "loose-envify",
    "object-assign",
    "react-is",
];

/// The list stays whole: every package the 3D view's roots pull in is listed, or named as not bundled, so a new
/// dependency after an upgrade fails here until it is listed with its licence.
#[test]
fn every_package_under_the_3d_view_is_listed_or_named_as_not_bundled() {
    let lock: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(ui().join("package-lock.json")).expect("the window's lockfile"),
    )
    .expect("lockfile JSON");
    let packages = &lock["packages"];
    let mut seen = BTreeSet::new();
    let mut to_visit = vec![
        "react-force-graph-3d".to_string(),
        "three-spritetext".to_string(),
        "three".to_string(),
    ];
    while let Some(name) = to_visit.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let entry = &packages[format!("node_modules/{name}")];
        assert!(entry.is_object(), "{name} is in the lockfile");
        if let Some(deps) = entry["dependencies"].as_object() {
            to_visit.extend(deps.keys().cloned());
        }
    }
    let listed: BTreeSet<String> = LIBRARIES
        .iter()
        .map(|(n, ..)| n.to_string())
        .chain(NOT_BUNDLED.iter().map(|n| n.to_string()))
        .collect();
    assert_eq!(seen, listed);
}

/// Each copied licence is the package's own while the window's packages are installed, and each licence's name
/// is the one its package states. Without `node_modules` (a core-only checkout) there is nothing to compare.
#[test]
fn each_library_licence_is_the_packages_own() {
    let modules = ui().join("node_modules");
    if !modules.join("three").exists() {
        eprintln!("the window's packages are not installed: nothing to compare");
        return;
    }
    for (name, licence, _, text) in LIBRARIES {
        let dir = modules.join(name);
        let package: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.join("package.json")).expect("package.json"),
        )
        .expect("package JSON");
        let stated = package["license"].as_str().unwrap_or_default();
        let expected = match stated {
            "MIT" => "MIT Licence",
            "ISC" => "ISC Licence",
            "BSD-3-Clause" => "BSD 3-Clause Licence",
            other => panic!("{name} states {other}: name it on About"),
        };
        assert!(
            licence.starts_with(expected),
            "{name}: {licence} against {stated}"
        );
        let own = ["LICENSE", "LICENSE.md", "LICENSE.txt", "LICENCE"]
            .iter()
            .map(|f| dir.join(f))
            .find(|p| p.exists());
        match own {
            Some(p) => assert_eq!(
                *text,
                std::fs::read_to_string(&p).expect("licence file"),
                "{name}'s copy in apps/desktop/licences is its package's own"
            ),
            None => assert!(
                text.contains("carries no licence file"),
                "{name} has no licence file: its text says so"
            ),
        }
    }
}
