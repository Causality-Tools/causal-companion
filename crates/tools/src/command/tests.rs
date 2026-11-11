//! Story S071 (the command tool): `run_command` is class (b) and a command known only to read is
//! class (a); a call is a list of words whose program is one of the system's own tools or a file
//! inside the project's folder; what a command wrote is capped to its first and last 200 lines with
//! the count between; and a command that did not end well shows its exit code and its last lines.
//! Nothing here starts a process.

use super::*;
use cc_core::{EffectId, ToolClass, ToolOffer};
use cc_store::testing::TempDir;

fn call(args: Value) -> ToolCall {
    ToolCall {
        id: EffectId(1),
        name: RUN_COMMAND.into(),
        args,
    }
}

fn command(words: &[&str]) -> ToolCall {
    call(json!({ "command": words }))
}

fn why(e: ToolError) -> String {
    e.correction()
}

/// The tool's class is fixed in code, class (b): each call asks, and it carries nothing off this
/// computer. The run's input carries which calls never ask, and by it a known read-only command is
/// class (a) and any other command class (b).
#[test]
fn run_command_is_class_b_and_a_known_read_only_command_class_a() {
    let spec = run_command_tool();
    assert_eq!(spec.class, ApprovalClass::B);
    assert!(!spec.outward);
    assert_eq!(command_tools(), vec![spec.clone()]);
    let mut input = cc_core::RunInput::new(cc_core::TaskKind::Answer, "Is the tree clean?");
    input.tools = vec![ToolOffer::from(&spec)];
    assert_eq!(input.tools[0].class, ToolClass::B);
    // Without the rule every call asks.
    assert_eq!(
        input.class_of(RUN_COMMAND, &json!({"command": ["ls"]})),
        ToolClass::B
    );
    input.read_only = vec![read_only_commands()];
    for read in [
        &["ls"][..],
        &["ls", "-la", "notes"],
        &["cat", "notes/plan.md"],
        &["head", "-n", "5", "notes/plan.md"],
        &["tail", "-n", "5", "notes/plan.md"],
        &["wc", "-l", "notes/plan.md"],
        &["grep", "-rn", "beacon", "."],
        &["find", ".", "-name", "*.md"],
        &["git", "status"],
        &["git", "diff", "--stat"],
        &["git", "log", "--oneline", "-5"],
        &["git", "show", "HEAD"],
    ] {
        let c = command(read);
        assert_eq!(
            input.class_of(RUN_COMMAND, &c.args),
            ToolClass::A,
            "{read:?}"
        );
        assert!(read_only_command(&c), "{read:?}");
    }
    for asks in [
        &["rm", "notes/plan.md"][..],
        &["make", "test"],
        &["sh", "-c", "ls"],
        &["/bin/ls"],
        &["scripts/ls"],
        &["find", ".", "-delete"],
        &["find", ".", "-name", "*.md", "-exec", "rm", "{}", ";"],
        &["find", ".", "-execdir", "rm", "{}", ";"],
        &["find", ".", "-ok", "rm", "{}", ";"],
        &["git"],
        &["git", "commit", "-m", "x"],
        &["git", "push"],
        &["git", "-c", "core.pager=x", "log"],
        &["git", "diff", "--output=notes/plan.md"],
        &["git", "diff", "--ext-diff"],
    ] {
        let c = command(asks);
        assert_eq!(
            input.class_of(RUN_COMMAND, &c.args),
            ToolClass::B,
            "{asks:?}"
        );
        assert!(!read_only_command(&c), "{asks:?}");
    }
    // A known command that asks to write the project's folder, or for the network, asks.
    for flag in ["write_project", "network"] {
        let c = call(json!({"command": ["ls"], flag: true}));
        assert_eq!(input.class_of(RUN_COMMAND, &c.args), ToolClass::B, "{flag}");
        assert!(!read_only_command(&c));
        let c = call(json!({"command": ["ls"], flag: false}));
        assert_eq!(input.class_of(RUN_COMMAND, &c.args), ToolClass::A, "{flag}");
    }
    // Another tool's call is never one, whatever its words.
    let other = ToolCall {
        id: EffectId(2),
        name: "write_file".into(),
        args: json!({"command": ["ls"]}),
    };
    assert!(!read_only_command(&other));
}

/// A call is planned before anything runs: the program is one of the system's own tools, by name, or
/// a file inside the project's folder, by its path; its words are kept as given, and shown quoted
/// where they need it.
#[test]
fn a_command_is_a_list_of_words_whose_program_is_the_systems_or_the_projects() {
    let t = TempDir::new("command-plan").expect("a temp folder");
    let root = t.path();
    std::fs::create_dir_all(root.join("scripts")).expect("folder");
    std::fs::write(root.join("scripts/check.sh"), "#!/bin/sh\necho ok\n").expect("script");

    let planned = plan_command(root, &command(&["ls", "-la", "my notes"])).expect("planned");
    // Found in the first of the system's folders that holds it; /usr/local/bin comes after them all.
    let systems = |program: &Path, name: &str| {
        PROGRAM_FOLDERS[..4]
            .iter()
            .any(|folder| program == Path::new(folder).join(name))
    };
    assert_eq!(
        PROGRAM_FOLDERS,
        ["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/usr/local/bin"]
    );
    assert!(systems(&planned.program, "ls"), "{:?}", planned.program);
    assert_eq!(planned.args, ["-la", "my notes"]);
    assert_eq!(planned.shown, "ls -la 'my notes'");
    assert!(planned.read_only && !planned.writes_project);

    let planned = plan_command(root, &command(&["grep", "-n", "a|b", "notes"])).expect("planned");
    assert!(systems(&planned.program, "grep"), "{:?}", planned.program);
    assert_eq!(planned.shown, "grep -n 'a|b' notes");

    let planned = plan_command(
        root,
        &call(json!({"command": ["scripts/check.sh", "--all"], "write_project": true})),
    )
    .expect("planned");
    assert_eq!(
        planned.program,
        root.canonicalize().expect("root").join("scripts/check.sh")
    );
    assert_eq!(planned.args, ["--all"]);
    assert!(!planned.read_only && planned.writes_project);

    // A program that is known only to read by its name is not when named by a path.
    let planned = plan_command(root, &command(&["./scripts/check.sh"])).expect("planned");
    assert!(!planned.read_only);

    for (args, told) in [
        (
            json!({"command": "ls -la"}),
            "run_command: command must be a list.",
        ),
        (
            json!({"command": []}),
            "run_command: command must list at least 1.",
        ),
        (
            json!({"command": ["ls", 3]}),
            "run_command: command item 2 must be text.",
        ),
        (
            json!({"command": [" "]}),
            "run_command: command's first word, the program, must not be empty.",
        ),
        (
            json!({"command": ["ls", "a\u{0}b"]}),
            "run_command: a word of command holds a NUL character.",
        ),
        (
            json!({"command": ["ls"], "shell": true}),
            "run_command: shell is not an argument.",
        ),
        (
            json!({"command": ["no-such-program-here"]}),
            "run_command: there is no program named no-such-program-here among the system's own \
             tools or in /usr/local/bin; name one of those, or a program by its path inside the \
             project's folder.",
        ),
        (
            json!({"command": ["/bin/ls"]}),
            "run_command: a program named by its path must be inside the project's folder, not an \
             absolute path.",
        ),
        (
            json!({"command": ["../outside/tool"]}),
            "run_command: a program named by its path must stay inside the project's folder: \
             \"..\" is not allowed.",
        ),
        (
            json!({"command": ["scripts/none.sh"]}),
            "run_command: there is no program at scripts/none.sh in the project's folder.",
        ),
        (
            json!({"command": ["scripts"]}),
            "run_command: there is no program named scripts among the system's own tools or in \
             /usr/local/bin; name one of those, or a program by its path inside the project's \
             folder.",
        ),
        (
            json!({"command": ["scripts/"]}),
            "run_command: there is no program at scripts in the project's folder.",
        ),
    ] {
        let e = plan_command(root, &call(args.clone())).expect_err("refused");
        assert_eq!(why(e), told, "{args}");
    }
}

/// A program named without a path is the one in the first folder that holds it, so the system's own
/// comes before one of the same name the person installed; and a command known only to read is looked
/// for among the developer tools first, so `git status` runs the tool itself and not the system's
/// stand-in for it, which the policy that writes nothing leaves nowhere to keep its lookup.
#[test]
fn a_program_is_found_in_the_first_folder_that_holds_it_and_a_read_only_one_among_the_tools_first()
{
    let t = TempDir::new("command-folders").expect("a temp folder");
    let at = |folder: &str| t.path().join(folder).display().to_string();
    for (folder, name) in [
        ("system", "git"),
        ("system", "ls"),
        ("local", "git"),
        ("local", "node"),
        ("tools", "git"),
    ] {
        std::fs::create_dir_all(t.path().join(folder)).expect("folder");
        std::fs::write(t.path().join(folder).join(name), "").expect("program");
    }
    std::fs::create_dir_all(t.path().join("local/make")).expect("a folder, no program");
    let (system, local, tools) = (at("system"), at("local"), at("tools"));
    let found = |name: &str, folders: &[&str]| program_in(name, folders.iter().copied());
    let file = |folder: &str, name: &str| Some(Path::new(folder).join(name));
    assert_eq!(found("git", &[&system, &local]), file(&system, "git"));
    assert_eq!(found("node", &[&system, &local]), file(&local, "node"));
    assert_eq!(
        found("git", &[&tools, &system, &local]),
        file(&tools, "git")
    );
    assert_eq!(found("ls", &[&tools, &system, &local]), file(&system, "ls"));
    assert_eq!(
        found("make", &[&system, &local]),
        None,
        "a folder is no program"
    );
    assert_eq!(found("cargo", &[&system, &local]), None);

    // On this computer: a known read-only git is the developer tools' own where they are installed,
    // and any other git command the system's stand-in.
    let read = plan_command(t.path(), &command(&["git", "status"])).expect("planned");
    let other = plan_command(t.path(), &command(&["git", "commit", "-m", "x"])).expect("planned");
    assert!(read.read_only && !other.read_only);
    if cfg!(target_os = "macos") {
        assert_eq!(other.program, Path::new("/usr/bin/git"));
        match Path::new(DEVELOPER_TOOLS).join("git").is_file() {
            true => assert_eq!(read.program, Path::new(DEVELOPER_TOOLS).join("git")),
            false => assert_eq!(read.program, Path::new("/usr/bin/git")),
        }
    }
}

/// No command is given the network yet: a call that asks for it is not run, and says so in the
/// catalogue's words.
#[test]
fn a_command_that_asks_for_the_network_is_not_run() {
    let t = TempDir::new("command-network").expect("a temp folder");
    let e = plan_command(t.path(), &call(json!({"command": ["ls"], "network": true})))
        .expect_err("refused");
    let entry = cc_catalogue::Catalogued::entry(&e);
    assert_eq!(entry.problem, "tools/command-network-off");
    assert_eq!(
        why(e),
        "run_command could not run: Commands reach no network yet, so the command was not run."
    );
    // Asked for as false, it is an ordinary call.
    assert!(
        plan_command(
            t.path(),
            &call(json!({"command": ["ls"], "network": false}))
        )
        .is_ok()
    );
}

fn numbered(n: usize) -> String {
    (1..=n).map(|i| format!("line {i}\n")).collect()
}

/// What a command wrote is kept whole up to 400 lines; past that its first and last 200 lines are
/// kept, with the count of lines and bytes left out between them. A line over 2,000 characters is
/// cut, with the count of characters left out.
#[test]
fn output_is_capped_to_its_first_and_last_200_lines_with_the_counts_between() {
    let (kept, lines) = cap_output(&numbered(400));
    assert_eq!(lines, 400);
    assert_eq!(kept, numbered(400).trim_end());

    let (kept, lines) = cap_output(&numbered(1000));
    assert_eq!(lines, 1000);
    let kept: Vec<&str> = kept.lines().collect();
    assert_eq!(kept.len(), 401);
    assert_eq!(kept[0], "line 1");
    assert_eq!(kept[199], "line 200");
    // Lines 201 to 800: 600 lines, each "line nnn" and its line end, 9 bytes.
    assert_eq!(kept[200], "[600 lines (5400 bytes) left out]");
    assert_eq!(kept[201], "line 801");
    assert_eq!(kept[400], "line 1000");

    let (kept, lines) = cap_output(&numbered(401));
    assert_eq!(lines, 401);
    assert!(kept.contains("\nline 200\n[1 lines (9 bytes) left out]\nline 202\n"));

    let long = "x".repeat(OUTPUT_LINE_MAX + 250);
    let (kept, lines) = cap_output(&format!("{long}\nshort\n"));
    assert_eq!(lines, 2);
    assert_eq!(
        kept,
        format!(
            "{} [250 characters left out]\nshort",
            "x".repeat(OUTPUT_LINE_MAX)
        )
    );
    assert_eq!(cap_output(""), (String::new(), 0));
}

fn planned(words: &[&str]) -> PlannedCommand {
    // A program of the system's own: the project's folder is not looked at.
    plan_command(&std::env::temp_dir(), &command(words)).expect("planned")
}

/// The model is told how the command ended, with its exit code, then what it wrote, capped, with its
/// braces kept literal; a command that wrote nothing says so.
#[test]
fn the_model_is_told_the_exit_code_and_the_capped_output() {
    let p = planned(&["ls", "notes"]);
    let ran = CommandRan {
        code: Some(0),
        stdout: b"plan.md\n{draft}.md\n".to_vec(),
        ..CommandRan::default()
    };
    let out = p.output(&ran);
    assert_eq!(
        out.text,
        "{0}: `ls notes` ended with exit code 0.\nOutput (2 lines):\nplan.md\n{{draft}}.md"
    );
    // It shows one thing, its own output, which a change cites to show it worked (S073).
    assert_eq!(out.shown.len(), 1);
    assert_eq!(out.shown[0].kind, cc_core::HandleKind::Output);
    assert!(
        out.shown[0].key.starts_with("ls notes #"),
        "{:?}",
        out.shown
    );
    assert_eq!(
        p.note(&ran),
        None,
        "a command that ended well says nothing more"
    );

    let ran = CommandRan {
        code: Some(0),
        ..CommandRan::default()
    };
    assert_eq!(
        p.output(&ran).text,
        "{0}: `ls notes` ended with exit code 0.\nIt wrote nothing."
    );
    // The same command to another end is another output, with a key of its own.
    assert_ne!(p.output(&ran).shown, out.shown);

    let ran = CommandRan {
        code: Some(0),
        stdout: numbered(1000).into_bytes(),
        ..CommandRan::default()
    };
    let text = p.output(&ran).text;
    assert!(
        text.starts_with("{0}: `ls notes` ended with exit code 0.\nOutput (1000 lines):\nline 1\n")
    );
    assert!(text.contains("\nline 200\n[600 lines (5400 bytes) left out]\nline 801\n"));
    assert!(text.ends_with("\nline 1000"));
}

/// A command that ended with another exit code than 0 shows that code and its last lines: to the
/// model in what the tool returns, and on the step, where the last ten lines of its error output are
/// shown, or of its output when it wrote no error output.
#[test]
fn a_non_zero_exit_shows_its_code_and_its_tail() {
    let p = planned(&["grep", "-c", "beacon", "notes"]);
    let ran = CommandRan {
        code: Some(2),
        stdout: b"0\n".to_vec(),
        stderr: (1..=14)
            .map(|i| format!("grep: problem {i}\n"))
            .collect::<String>()
            .into_bytes(),
        ..CommandRan::default()
    };
    let text = p.output(&ran).text;
    assert!(
        text.starts_with(
            "{0}: `grep -c beacon notes` ended with exit code 2.\nOutput (1 line):\n0\nError output (14 lines):\ngrep: problem 1\n"
        ),
        "{text}"
    );
    assert!(text.ends_with("\ngrep: problem 14"));
    let note = p.note(&ran).expect("a note");
    let tail: String = (5..=14).map(|i| format!("\ngrep: problem {i}")).collect();
    assert_eq!(
        note,
        format!("`grep -c beacon notes` ended with exit code 2. Its last 10 lines:{tail}")
    );

    // No error output: the tail is its output's.
    let ran = CommandRan {
        code: Some(1),
        stdout: b"3 passed\n1 failed\n".to_vec(),
        ..CommandRan::default()
    };
    assert_eq!(
        p.note(&ran).as_deref(),
        Some(
            "`grep -c beacon notes` ended with exit code 1. Its last 2 lines:\n3 passed\n1 failed"
        )
    );
    // Nothing written at all: the code alone.
    let ran = CommandRan {
        code: Some(1),
        ..CommandRan::default()
    };
    assert_eq!(
        p.note(&ran).as_deref(),
        Some("`grep -c beacon notes` ended with exit code 1.")
    );
}

/// A command stopped at its limit, and one the sandbox refused something, each say so to the model
/// and on the step.
#[test]
fn a_stopped_command_and_a_refusal_are_said() {
    let p = planned(&["cat", "notes/plan.md"]);
    let ran = CommandRan {
        code: None,
        stdout: b"partial\n".to_vec(),
        stopped: Some("stopped at its limit of 300 seconds".into()),
        ..CommandRan::default()
    };
    assert_eq!(
        p.output(&ran).text,
        "{0}: `cat notes/plan.md` was stopped at its limit of 300 seconds.\nOutput (1 line):\npartial"
    );
    assert_eq!(
        p.note(&ran).as_deref(),
        Some(
            "`cat notes/plan.md` was stopped at its limit of 300 seconds. Its last 1 line:\npartial"
        )
    );

    let ran = CommandRan {
        code: Some(0),
        refused: vec!["tried to write /p/made, outside its scratch folder".into()],
        ..CommandRan::default()
    };
    let refused = "The sandbox refused it, by its own report: it tried to write /p/made, outside its scratch folder.";
    assert_eq!(
        p.output(&ran).text,
        format!("{{0}}: `cat notes/plan.md` ended with exit code 0.\nIt wrote nothing.\n{refused}")
    );
    assert_eq!(
        p.note(&ran),
        Some(format!(
            "`cat notes/plan.md` ended with exit code 0. {refused}"
        ))
    );

    let ran = CommandRan::default();
    assert_eq!(
        p.note(&ran).as_deref(),
        Some("`cat notes/plan.md` was ended by a signal.")
    );
}
