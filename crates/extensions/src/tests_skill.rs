//! Story S077, skills (E14-Extensions.md): the wiki's invented `chronology` skill and an invented
//! imported one, read, checked as `harness check-skill` checks them, installed with a description the
//! catalogue carries, their body loaded only on use and their scripts off until they can run.

use crate::skill::script_off_why;
use crate::tests::{temp, write};
use crate::*;
use cc_approvals::ApprovalClass;
use cc_catalogue::Catalogued;
use cc_sandbox::{Launch, Sandbox};
use std::path::{Path, PathBuf};

/// The worked example on the wiki's "Add a skill" page.
const CHRONOLOGY: &str = "---\nname: chronology\ndescription: Build a dated chronology of events, each cited.\n\
argument-hint: \"[from date] [to date]\"\n---\n\n# Chronology\n\nUse when the person asks for a chronology.\n\n\
1. Collect every dated event in the project's documents.\n2. Sort by date, oldest first.\n";

/// A skill copied in from another agent, with the fields the loader never honours.
const RELEASE_NOTES: &str = "---\nname: release-notes\ndescription: Draft release notes from recent changes.\n\
allowed-tools: Bash(git log:*)\n---\nRecent changes: !`git log --oneline -20`\nThen also !`git status`.\n";

fn folder(root: &Path, name: &str, skill_md: &str) -> PathBuf {
    let dir = root.join(name);
    write(&dir, SKILL_FILE, skill_md);
    dir
}

fn staged(dir: &Path, ext: &Path) -> Staged {
    stage_local(&Source::parse(dir.to_str().unwrap()).unwrap(), ext).unwrap()
}

fn approval(s: &Staged, short: Option<&str>) -> Approval {
    Approval {
        content: s.inspection.content.clone(),
        hosts: Vec::new(),
        short: short.map(str::to_string),
    }
}

fn failing_sandbox(root: &Path) -> Sandbox {
    Sandbox::new(
        Launch {
            program: root.join("no-such-trampoline"),
            args: Vec::new(),
        },
        Vec::new(),
    )
}

#[test]
fn the_chronology_example_is_read_with_its_honoured_fields_and_passes_the_check() {
    let root = temp("skill-chronology");
    let dir = folder(&root, "chronology", CHRONOLOGY);
    let i = inspect(&dir).unwrap();
    assert_eq!(i.kind, Kind::Skill);
    assert_eq!(
        i.description,
        "Build a dated chronology of events, each cited."
    );
    assert!(i.tools.is_empty() && i.scripts.is_empty() && i.not_used.is_empty());
    let view = i.skill.as_ref().expect("a skill's view");
    assert_eq!(view.honoured, ["name", "description", "argument-hint"]);
    assert_eq!(
        view.fields,
        SkillFields {
            person_only: false,
            paths: Vec::new(),
            argument_hint: Some("[from date] [to date]".into()),
            kind: None,
            checklist: None,
        }
    );
    // 47 characters: the catalogue carries it whole, and no short one is asked for.
    assert_eq!(view.short.as_deref(), Some(i.description.as_str()));
    assert_eq!(view.offered, None);
    assert!(view.not_honoured.is_empty());

    let c = check_skill(&dir);
    assert!(c.passes(), "{:?}", c.problems);
    assert_eq!(c.name.as_deref(), Some("chronology"));
    assert_eq!(c.honoured, view.honoured);
    assert_eq!(c.files, 1);
    // The hash it prints is the one an install approves.
    assert_eq!(c.content.as_deref(), Some(i.content.as_str()));
}

#[test]
fn an_imported_skill_has_allowed_tools_and_each_command_reported_never_honoured() {
    let root = temp("skill-imported");
    let dir = folder(&root, "release-notes", RELEASE_NOTES);
    let c = check_skill(&dir);
    assert!(c.passes(), "{:?}", c.problems);
    assert_eq!(
        c.not_honoured,
        [
            "allowed-tools",
            "line 6: !`git log --oneline -20`",
            "line 7: !`git status`"
        ]
    );
    let i = inspect(&dir).unwrap();
    assert_eq!(i.not_used, ["allowed-tools"]);
    assert_eq!(i.skill.unwrap().not_honoured, c.not_honoured);

    // Installed, its body loads as written: the command is text for the model, never run.
    let ext = root.join("extensions");
    let s = staged(&dir, &ext);
    let record = install(&s, &approval(&s, None), &ext).unwrap();
    let body = Skill::of(&record).unwrap().body().unwrap();
    assert_eq!(
        body,
        "Recent changes: !`git log --oneline -20`\nThen also !`git status`."
    );
}

#[test]
fn the_check_reports_every_problem_at_once() {
    let root = temp("skill-problems");
    let dir = folder(
        &root,
        "wrong-folder",
        "---\ndescription: \"\"\nsandbox: off\ndisable-model-invocation: maybe\nwhen: always\n---\nBody\n",
    );
    write(&dir, MCP_MANIFEST, "{}");
    let c = check_skill(&dir);
    assert!(!c.passes());
    let all = c.problems.join("\n");
    for says in [
        "mcp-server.json",
        "sandbox: refused, as add-ons always run in the sandbox",
        "name: missing",
        "description: missing",
        "disable-model-invocation",
    ] {
        assert!(all.contains(says), "{says} not in:\n{all}");
    }
    assert_eq!(c.problems.len(), 5, "{all}");
    assert_eq!(c.not_used, ["sandbox", "when"]);
    assert!(c.content.is_some(), "the file set is still hashed");

    // A name that breaks the rule, or is not its folder's, is a problem; a long description is
    // reported with the short form the install would offer.
    let dir = folder(
        &root,
        "notes",
        "---\nname: Notes_Tidy\ndescription: Tidies every note in a folder into one house style. Use when asked.\n---\n",
    );
    let c = check_skill(&dir);
    assert!(
        c.problems[0].starts_with("name: names it \"Notes_Tidy\""),
        "{:?}",
        c.problems
    );
    assert_eq!(
        c.offered.as_deref(),
        Some("Tidies every note in a folder into one house style.")
    );
    let dir = folder(
        &root,
        "elsewhere",
        "---\nname: notes\ndescription: Tidies notes.\n---\n",
    );
    let c = check_skill(&dir);
    assert_eq!(
        c.problems,
        [
            "name: \"notes\" is not its folder's name, \"elsewhere\", as the agentskills.io core requires"
        ]
    );
    // An unreadable SKILL.md stops the read there, and says so.
    let dir = folder(&root, "broken", "no front matter\n");
    assert_eq!(
        check_skill(&dir).problems,
        ["SKILL.md: does not start with front matter between --- lines"]
    );
}

#[test]
fn a_skill_named_otherwise_than_its_folder_is_not_installed() {
    let root = temp("skill-folder-name");
    let dir = folder(
        &root,
        "elsewhere",
        "---\nname: notes\ndescription: Tidies notes.\n---\n",
    );
    let e = stage_local(
        &Source::parse(dir.to_str().unwrap()).unwrap(),
        &root.join("extensions"),
    )
    .unwrap_err();
    assert!(e.to_string().contains("named as its folder is"), "{e}");
}

#[test]
fn the_short_form_offered_is_the_first_sentence_trimmed_to_fit() {
    assert_eq!(
        short_offer("Tidies notes. Use when the person asks for tidy notes."),
        "Tidies notes."
    );
    let long = short_offer(
        "Builds a dated chronology of every event in the project's documents, each one cited, oldest first.",
    );
    assert!(long.chars().count() <= CATALOGUE_CHARS, "{long}");
    assert_eq!(
        long,
        "Builds a dated chronology of every event in the project's…"
    );
    let word = short_offer(&"x".repeat(80));
    assert_eq!(word.chars().count(), CATALOGUE_CHARS);
    // A full stop inside a word, as in a version, does not end the sentence.
    assert_eq!(short_offer("Reads v1.2 files.\nMore."), "Reads v1.2 files.");
}

#[test]
fn a_long_description_installs_only_with_a_short_one_that_fits() {
    let root = temp("skill-short");
    let ext = root.join("extensions");
    let description = "Tidies every note in a folder into one house style, keeping each note's links. Use when asked to tidy.";
    let dir = folder(
        &root,
        "tidy-notes",
        &format!(
            "---\nname: tidy-notes\ndescription: {description}\npaths:\n  - \"*.md\"\n---\nSteps.\n"
        ),
    );
    let s = staged(&dir, &ext);
    let view = s.inspection.skill.clone().unwrap();
    assert_eq!(view.short, None);
    let offered = view.offered.clone().unwrap();
    assert!(offered.chars().count() <= CATALOGUE_CHARS);

    let e = install(&s, &approval(&s, None), &ext).unwrap_err();
    let entry = e.entry();
    assert_eq!(entry.problem, "extensions/short-description");
    assert!(
        entry.message.contains("no short one was given"),
        "{}",
        entry.message
    );
    assert!(entry.next_step.ends_with(&offered), "{}", entry.next_step);
    let too_long = "x".repeat(CATALOGUE_CHARS + 1);
    let e = install(&s, &approval(&s, Some(&too_long)), &ext).unwrap_err();
    assert!(e.to_string().contains("61 characters"), "{e}");
    assert!(installed(&ext).unwrap().is_empty(), "nothing was installed");

    let record = install(&s, &approval(&s, Some(&offered)), &ext).unwrap();
    let kept = record.skill.clone().unwrap();
    assert_eq!(kept.short, offered);
    assert_eq!(kept.fields.paths, ["*.md"]);
    // The record kept on disk says the same.
    assert_eq!(installed_one(&ext, "tidy-notes", None).unwrap(), record);
    let skill = Skill::of(&record).unwrap();
    assert_eq!(skill.short, offered);
    // The whole description stays with the body, which loads only when the skill is used.
    assert_eq!(skill.body().unwrap(), "Steps.");
}

#[test]
fn a_skill_changed_since_approval_or_an_add_on_that_is_not_one_does_not_load() {
    let root = temp("skill-changed");
    let ext = root.join("extensions");
    let dir = folder(&root, "chronology", CHRONOLOGY);
    let s = staged(&dir, &ext);
    let record = install(&s, &approval(&s, None), &ext).unwrap();
    assert_eq!(
        Skill::of(&record).unwrap().short,
        "Build a dated chronology of events, each cited."
    );
    write(
        &record.folder,
        SKILL_FILE,
        &CHRONOLOGY.replace("oldest", "newest"),
    );
    assert!(matches!(
        Skill::of(&record),
        Err(ExtensionError::NotApproved)
    ));

    let server = crate::tests::server(&root);
    let s = staged(&server, &ext);
    let record = install(&s, &crate::tests::approve(&s), &ext).unwrap();
    let e = Skill::of(&record).unwrap_err();
    assert_eq!(e.entry().problem, "extensions/not-a-skill");
}

#[test]
fn a_skills_script_is_a_class_b_tool_off_until_it_can_run() {
    let root = temp("skill-script");
    let ext = root.join("extensions");
    let dir = folder(&root, "chronology", CHRONOLOGY);
    write(&dir, "scripts/sort.py", "print('sorted')\n");
    write(&dir, "references/dates.md", "Date formats.\n");
    let s = staged(&dir, &ext);
    // Shown at install: the script, as a tool asking at class (b), and the reference page.
    let tools: Vec<(&str, ApprovalClass)> = s
        .inspection
        .tools
        .iter()
        .map(|t| (t.name.as_str(), t.class))
        .collect();
    assert_eq!(tools, [("scripts/sort.py", ApprovalClass::B)]);
    assert_eq!(
        s.inspection.skill.as_ref().unwrap().references,
        ["references/dates.md"]
    );
    assert_eq!(check_skill(&dir).scripts, ["scripts/sort.py"]);
    let record = install(&s, &approval(&s, None), &ext).unwrap();
    assert_eq!(record.tools.len(), 1);

    let skill = Skill::of(&record).unwrap();
    let sandbox = failing_sandbox(&root);
    let why = sandbox.self_check().unwrap_err();
    let entry = skill
        .run_script("scripts/sort.py", &sandbox)
        .unwrap_err()
        .entry();
    assert_eq!(entry.problem, "extensions/cannot-run-yet");
    assert!(
        entry.message.starts_with(
            "Can't run on this computer yet: chronology's script scripts/sort.py is installed but off, as a skill's script runs only in the add-on sandbox, which does not hold here ("
        ),
        "{}",
        entry.message
    );
    assert!(entry.message.contains(&why));
    // Where the sandbox holds, it is still off: how the model calls a script is not settled.
    assert_eq!(
        script_off_why(None),
        "a skill's script runs only in the add-on sandbox, and the app cannot call one yet"
    );
    let e = skill.run_script("scripts/other.sh", &sandbox).unwrap_err();
    assert_eq!(e.entry().problem, "extensions/no-such-script");
    assert!(!root.join("sorted").exists());
}

#[test]
fn only_the_person_uses_a_skill_that_disables_model_invocation() {
    let root = temp("skill-person-only");
    let dir = folder(
        &root,
        "deploy-notes",
        "---\nname: deploy-notes\ndescription: Notes for a release.\ndisable-model-invocation: true\nargument-hint: [version]\npaths: \"docs/*.md, notes/*.md\"\n---\nBody\n",
    );
    let view = inspect(&dir).unwrap().skill.unwrap();
    assert_eq!(
        view.fields,
        SkillFields {
            person_only: true,
            paths: vec!["docs/*.md".into(), "notes/*.md".into()],
            argument_hint: Some("[version]".into()),
            kind: None,
            checklist: None,
        }
    );
}

/// S220: a skill names the kind of task it starts, by its key; a kind that does not exist is refused, and
/// a skill in the box loads from its folder with no install.
#[test]
fn a_skill_names_the_kind_it_starts_and_an_unknown_kind_is_refused() {
    let root = temp("skill-kind");
    let good = root.join("respond");
    std::fs::create_dir_all(&good).expect("dir");
    std::fs::write(
        good.join("SKILL.md"),
        "---\nname: answer-a-form\ndescription: Answers a form's questions into it.\nkind: fill\n---\nList the form's questions, then answer each in its place.\n",
    )
    .expect("skill");
    let view = inspect(&good).unwrap().skill.unwrap();
    assert_eq!(view.fields.kind.as_deref(), Some("fill"));
    assert!(view.honoured.contains(&"kind".to_string()));
    let skill = crate::Skill::in_the_box(&good).expect("loads");
    assert_eq!(
        (skill.name.as_str(), skill.fields.kind.as_deref()),
        ("answer-a-form", Some("fill"))
    );
    assert!(
        skill
            .body()
            .expect("body")
            .starts_with("List the form's questions")
    );

    let bad = root.join("bad");
    std::fs::create_dir_all(&bad).expect("dir");
    std::fs::write(
        bad.join("SKILL.md"),
        "---\nname: odd\ndescription: Does something.\nkind: sing\n---\nBody\n",
    )
    .expect("skill");
    let check = crate::check_skill(&bad);
    assert!(
        check
            .problems
            .iter()
            .any(|p| p.contains("gives kind as \"sing\", which is not a kind of task: one of answer, research, fill, draft, edit, transform, organise, chat")),
        "{:?}",
        check.problems
    );
    assert!(crate::Skill::in_the_box(&bad).is_err());
}
