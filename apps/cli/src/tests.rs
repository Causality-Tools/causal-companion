//! Story S007: the headless `harness` command (E01-Foundations.md). Every test uses `MockKeychain`, never
//! the real keychain, and asserts the words a person or a script sees.

use super::*;
use cc_graph::{Graph, NewEdge, NewNode, Reason};
use cc_keychain::MockKeychain;

/// The holder the app writes into a project's lock.
const APP: &str = "the Causal Companion app";

struct TempDir(PathBuf);
impl TempDir {
    fn new(name: &str) -> Self {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let p = std::env::temp_dir().join(format!("cc-cli-{name}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&p).expect("temp dir");
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A data folder with one project, "Demo", holding two nodes and one edge; and the keychain that opens it.
fn fixture(name: &str) -> (TempDir, MockKeychain, String) {
    let t = TempDir::new(name);
    let kc = MockKeychain::new();
    let keys = cc_keychain::unlock(&kc, DataDirState::Empty).expect("keys");
    let dir = DataDir::new(&t.0);
    let person = PersonStore::open(
        &dir,
        &Key::from_bytes(*keys.data_key.as_bytes()),
        keys.person_salt.as_bytes(),
    )
    .expect("person");
    let p = person.create_project("Demo").expect("project");
    let store = person.open_project(&p.id, APP).expect("open");
    let graph = Graph::new(&store).expect("graph");
    let a = graph.add_node(NewNode::new("EVENT", "a")).expect("node");
    let b = graph.add_node(NewNode::new("EVENT", "b")).expect("node");
    graph
        .add_edge(NewEdge {
            from: a,
            kind: "PRECEDED".into(),
            to: b,
            reason: Reason::new("b followed a").expect("reason"),
            deterministic: true,
            evidence: vec![],
        })
        .expect("edge");
    drop(graph);
    (t, kc, p.id)
}

struct Ran {
    code: u8,
    out: String,
    err: String,
}

fn harness(args: &[&str], kc: &dyn Keychain, data: Option<&TempDir>) -> Ran {
    let env = Env {
        keychain: kc,
        default_data_dir: data.map(|t| t.0.clone()),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let argv = std::iter::once("harness").chain(args.iter().copied());
    let code = run(argv, &env, &mut out, &mut err);
    Ran {
        code,
        out: String::from_utf8(out).expect("utf-8"),
        err: String::from_utf8(err).expect("utf-8"),
    }
}

fn json_lines(text: &str) -> Vec<serde_json::Value> {
    text.lines()
        .map(|l| serde_json::from_str(l).expect("each line is one JSON object"))
        .collect()
}

#[test]
fn version_prints_plain_text_or_a_json_line() {
    let kc = MockKeychain::refusing("the keychain is not needed for the version");
    let r = harness(&["--version"], &kc, None);
    assert_eq!(r.code, EXIT_OK);
    assert_eq!(r.out, format!("harness {}\n", env!("CARGO_PKG_VERSION")));

    let r = harness(&["--version", "--json"], &kc, None);
    let lines = json_lines(&r.out);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["kind"], "version");
    assert_eq!(lines[0]["name"], "harness");
    assert_eq!(lines[0]["version"], env!("CARGO_PKG_VERSION"));
}

#[test]
fn inspect_prints_the_project_its_file_migrations_and_graph() {
    let (t, kc, id) = fixture("inspect");
    let file = DataDir::new(&t.0).project_db(&id).display().to_string();

    let r = harness(&["inspect", "demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!(
            "Project     Demo\nId          {id}\nFile        {file}\nMigrations  1 run\nGraph       1 edge\n"
        )
    );

    let r = harness(&["inspect", &id, "--json"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines = json_lines(&r.out);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["kind"], "inspect");
    assert_eq!(lines[0]["name"], "Demo");
    assert_eq!(lines[0]["id"], id.as_str());
    assert_eq!(lines[0]["file"], file.as_str());
    assert_eq!(lines[0]["migrations"], 1);
    assert_eq!(lines[0]["edges"], 1);
}

#[test]
fn with_the_app_holding_the_project_harness_refuses_it_naming_the_app() {
    let (t, kc, id) = fixture("lock");
    let dir = DataDir::new(&t.0);
    let keys = cc_keychain::unlock(&kc, DataDirState::HasData).expect("keys");
    let person = PersonStore::open(
        &dir,
        &Key::from_bytes(*keys.data_key.as_bytes()),
        keys.person_salt.as_bytes(),
    )
    .expect("person");
    let held = person.open_project(&id, APP).expect("the app opens it");

    let r = harness(&["inspect", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(r.out, "");
    assert_eq!(
        r.err,
        "This project is open in the Causal Companion app.\nClose it there, then try again.\n"
    );

    let r = harness(&["inspect", "Demo", "--json"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    let lines = json_lines(&r.out);
    assert_eq!(lines[0]["kind"], "error");
    assert_eq!(lines[0]["problem"], "store/project-in-use");
    assert_eq!(
        lines[0]["message"],
        "This project is open in the Causal Companion app."
    );
    assert_eq!(lines[0]["next_step"], "Close it there, then try again.");

    drop(held);
    let r = harness(&["inspect", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "free once the app closes it: {}", r.err);
}

#[test]
fn a_missing_data_key_says_this_computer_cannot_unlock_the_data() {
    let (t, _kc, _id) = fixture("nokey");
    let empty = MockKeychain::new();
    let r = harness(&["inspect", "Demo"], &empty, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        "This computer can't unlock your data: its key is missing from the keychain.\nUse your recovery code.\n"
    );
    assert!(
        !empty.contains(cc_keychain::DATA_KEY),
        "harness never makes a key for existing data"
    );
}

#[test]
fn an_empty_data_folder_is_said_before_the_keychain_is_asked() {
    let t = TempDir::new("empty");
    let kc = MockKeychain::refusing("the keychain must not be asked");
    let r = harness(&["projects"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        format!(
            "There is no Causal Companion data in {} yet.\nOpen the app once to set it up, or name another folder with --data-dir.\n",
            t.0.display()
        )
    );
}

#[test]
fn projects_lists_each_by_name_and_id() {
    let (t, kc, id) = fixture("projects");
    let r = harness(&["projects"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(r.out, format!("Demo  ({id})\n"));

    let other = TempDir::new("other");
    let r = harness(
        &[
            "projects",
            "--json",
            "--data-dir",
            &t.0.display().to_string(),
        ],
        &kc,
        Some(&other),
    );
    let lines = json_lines(&r.out);
    assert_eq!(lines[0]["kind"], "project");
    assert_eq!(lines[0]["id"], id.as_str());
}

#[test]
fn an_unknown_project_says_how_to_find_one() {
    let (t, kc, _id) = fixture("unknown");
    let r = harness(&["inspect", "Nope"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        "There is no project called Nope.\nSee the projects with `harness projects`.\n"
    );
}

#[test]
fn a_command_not_understood_exits_2_and_help_exits_0() {
    let kc = MockKeychain::new();
    let r = harness(&["frobnicate"], &kc, None);
    assert_eq!(r.code, EXIT_USAGE);
    assert!(r.err.contains("frobnicate"), "{}", r.err);

    let r = harness(&[], &kc, None);
    assert_eq!(r.code, EXIT_USAGE);
    assert!(r.err.contains("inspect"), "{}", r.err);

    let r = harness(&["--help"], &kc, None);
    assert_eq!(r.code, EXIT_OK);
    assert!(r.out.contains("Exit codes: 0 done"), "{}", r.out);
}
