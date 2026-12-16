//! Help's words (S429).

use super::*;

/// The window's source files, but for its tests.
fn window() -> String {
    fn read(dir: &std::path::Path, out: &mut String) {
        for e in std::fs::read_dir(dir)
            .expect("the window's source")
            .flatten()
        {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                read(&p, out);
            } else if name.ends_with(".tsx") && !name.contains(".test.") {
                out.push_str(&std::fs::read_to_string(&p).expect("a source file"));
            }
        }
    }
    let mut out = String::new();
    let src = concat!(env!("CARGO_MANIFEST_DIR"), "/../ui/src");
    read(std::path::Path::new(src), &mut out);
    out
}

/// S429: Help covers what a new person does, in the order they do it.
#[test]
fn help_goes_from_what_is_needed_to_what_to_do_when_something_fails() {
    let headings: Vec<String> = help().into_iter().map(|s| s.heading).collect();
    assert_eq!(
        headings,
        [
            "What you need",
            "Set up the models",
            "Make a project",
            "The first map",
            "Ask, and check the answer",
            "Causes to check",
            "When something fails"
        ]
    );
    assert!(help().iter().all(|s| !s.lines.is_empty()));
}

/// S429: a button Help names is one the window has, by that name, so renaming one fails here.
#[test]
fn every_button_help_names_is_in_the_window() {
    let window = window();
    let mut named = 0;
    for line in help().into_iter().flat_map(|s| s.lines) {
        for part in line.split('“').skip(1) {
            let name = part.split('”').next().expect("a closing quote");
            assert!(window.contains(name), "no {name:?} in the window");
            named += 1;
        }
    }
    assert!(named >= 10, "{named}");
}
