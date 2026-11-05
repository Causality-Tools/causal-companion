//! Story S007: the headless `harness` command (E01-Foundations.md). Every test uses `MockKeychain`, never
//! the real keychain, and asserts the words a person or a script sees.

use super::*;
use cc_graph::{Graph, NewEdge, NewNode, Reason};
use cc_keychain::{DataDirState, MockKeychain};
use cc_store::{DataDir, Key, PersonStore};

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

// ---- The demo, end to end on a stub host: host add, host list, project new, map ----

use cc_egress::testing::{ChatScript, StubServer};

fn script_probe(stub: &StubServer) {
    stub.script_chat(ChatScript::answer("ready"));
    stub.script_chat(ChatScript::answer("Light scatters.").with_thinking("Rayleigh."));
    stub.script_chat(ChatScript::answer(
        r#"{"surname": "Lovelace", "year": 1815}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"colours": ["red", "white", "green"]}"#,
    ));
    stub.script_chat(ChatScript::raw(&[
        r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"get_weather","arguments":{"city":"Paris"}}}]},"done":true}"#,
    ]));
}

fn demo_folder() -> String {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/demo-folder")
        .canonicalize()
        .expect("the demo folder")
        .display()
        .to_string()
}

/// A stub Ollama on its own runtime's threads, so `run` can make its own runtime on this one.
fn stub_host(model: &str) -> (tokio::runtime::Runtime, StubServer) {
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let stub = rt.block_on(StubServer::ollama(model)).expect("stub");
    (rt, stub)
}

#[test]
fn the_demo_adds_a_host_lists_it_makes_a_project_and_maps_it() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    script_probe(&stub);
    let t = TempDir::new("demo");
    let kc = MockKeychain::new();
    let url = stub.url();
    let id = format!("127-0-0-1-{}", stub.host_port().port);

    let r = harness(&["host", "add", &url], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    assert_eq!(
        lines[0],
        format!("Ollama 0.40.13 answers at {url}, holding 1 model.")
    );
    assert_eq!(lines[1], "Measuring qwen3.8:27b: a few short calls...");
    assert_eq!(
        lines[2],
        format!("{id}  {url}  (on this computer)  Ollama 0.40.13")
    );
    assert!(
        lines[3].starts_with(
            "  qwen3.8:27b  chat model: thinks yes, structured outputs yes, tool calls yes, reads 32768 tokens, first output after "
        ),
        "{}",
        lines[3]
    );
    assert!(
        lines[3]
            .ends_with("; fits: planner and answerer, part reader, extractor, summariser, checker"),
        "{}",
        lines[3]
    );
    assert_eq!(lines.len(), 4);

    let r = harness(&["host", "list"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.starts_with(&format!(
            "{id}  {url}  (on this computer)  Ollama 0.40.13\n  qwen3.8:27b  chat model: thinks yes"
        )),
        "{}",
        r.out
    );

    let r = harness(&["host", "list", "--json"], &kc, Some(&t));
    let lines = json_lines(&r.out);
    assert_eq!(lines[0]["kind"], "host");
    assert_eq!(lines[0]["transport"], "this_machine");
    assert_eq!(lines[1]["kind"], "model");
    assert_eq!(lines[1]["model_kind"], "chat");
    assert_eq!(lines[1]["abilities"]["format_schemas"], true);
    assert_eq!(lines[1]["fits"][0], "planner");

    let folder = demo_folder();
    let r = harness(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(r.out.starts_with("Made the project Demo ("), "{}", r.out);
    assert!(r.out.ends_with(&format!(") over {folder}.\n")), "{}", r.out);

    let r = harness(&["map", "demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    assert_eq!(lines[0], format!("Mapping Demo from {folder}"));
    assert_eq!(lines[1], "  [1/13] 01-exhibition-plan.md");
    assert_eq!(lines[13], "  [13/13] 13-fire-safety-reinspection.pdf");
    assert_eq!(
        lines[14],
        "  07-fire-safety-inspection.pdf: Couldn't open this file: .pdf files are not read yet."
    );
    assert!(
        lines[16].starts_with("Mapped 13 files: 11 parsed, 0 unchanged, "),
        "{}",
        lines[16]
    );
    assert!(
        lines[16].ends_with(" chunks indexed, 2 not read."),
        "{}",
        lines[16]
    );
    assert_eq!(
        lines[17],
        "Extraction: not yet run (graph extraction joins mapping in a later step)."
    );

    let r = harness(&["map", "Demo", "--json"], &kc, Some(&t));
    let lines = json_lines(&r.out);
    let kinds: Vec<&str> = lines.iter().filter_map(|l| l["kind"].as_str()).collect();
    assert_eq!(kinds[0], "mapping");
    assert_eq!(kinds.iter().filter(|k| **k == "map_progress").count(), 13);
    let note = lines
        .iter()
        .find(|l| l["kind"] == "file_note")
        .expect("a note");
    assert_eq!(note["read"], "not_read");
    assert_eq!(note["problem"], "ingest/not-read-yet");
    let mapped = lines
        .iter()
        .find(|l| l["kind"] == "mapped")
        .expect("mapped");
    assert_eq!(
        mapped["unchanged"], 11,
        "the second mapping skips what is unchanged"
    );
    assert_eq!(lines.last().expect("last")["kind"], "extraction");
    assert_eq!(lines.last().expect("last")["state"], "not_run");
}

#[test]
fn a_host_of_system_one_models_says_so_and_does_not_fail() {
    let (_rt, stub) = stub_host("d1:2b");
    stub.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision", "vision"]}),
    );
    let t = TempDir::new("s1");
    let r = harness(
        &["host", "add", &stub.url()],
        &MockKeychain::new(),
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let id = format!("127-0-0-1-{}", stub.host_port().port);
    assert!(
        r.out.ends_with(&format!(
            "  d1:2b  System One decision model: answers choices, yes or no and scores, not chat; not measured\n\
             {id} holds System One decision models only, so it will not plan, read or answer. Add a host with a chat model for that.\n"
        )),
        "{}",
        r.out
    );
}

#[test]
fn host_failures_print_their_catalogue_words() {
    let t = TempDir::new("hostfail");
    let kc = MockKeychain::new();
    let r = harness(
        &["host", "add", "http://93.184.216.34:11434"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        "93.184.216.34:11434 is reached over plain HTTP, and the app cannot tell it is on your private network. \
         Ollama has no sign-in and its traffic is not encrypted, so anyone along the way could read or use it.\n\
         Add it only if it is on a network you trust, such as Tailscale or your own LAN: run the command again with --accept-plain-http.\n"
    );

    let gone = cc_egress::testing::unused_local_url().expect("a free port");
    let r = harness(&["host", "add", &gone, "--json"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    let lines = json_lines(&r.out);
    assert_eq!(lines[0]["problem"], "models/host-unreachable");
    assert_eq!(
        lines[0]["next_step"],
        "Check it is running and that this computer can reach it."
    );

    let r = harness(&["host", "list"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "No model hosts yet. Add one with `harness host add <address>`.\n"
    );
}

#[test]
fn project_and_map_failures_print_their_catalogue_words() {
    let t = TempDir::new("projfail");
    let kc = MockKeychain::new();
    let missing = t.0.join("nowhere");
    let r = harness(
        &[
            "project",
            "new",
            "X",
            "--folder",
            &missing.display().to_string(),
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        format!(
            "The folder {} could not be found.\nCheck the path, then try again.\n",
            missing.display()
        )
    );
    let folder = demo_folder();
    let r = harness(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(
        &["project", "new", "DEMO", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(
        r.err,
        "There is already a project called DEMO.\nChoose another name, or open that project.\n"
    );
    let r = harness(&["map", "Nope"], &kc, Some(&t));
    assert_eq!(
        r.err,
        "There is no project called Nope.\nSee the projects with `harness projects`.\n"
    );

    let empty = TempDir::new("mapempty");
    let r = harness(
        &["map", "Demo"],
        &MockKeychain::refusing("not asked"),
        Some(&empty),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.starts_with("There is no Causal Companion data in "),
        "{}",
        r.err
    );
}
