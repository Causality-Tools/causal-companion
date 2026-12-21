//! Story S007: the headless `harness` command (the Backlog's E01). Every test uses `MockKeychain`, never
//! the real keychain, and asserts the words a person or a script sees.

use super::*;
use cc_graph::{Graph, NewEdge, NewNode, Reason};
use cc_keychain::{DataDirState, MockKeychain};
use cc_store::{DataDir, Key, PersonStore};

mod addon;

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
    let keys = cc_keychain::unlock(&kc, None, DataDirState::Empty).expect("keys");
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
    harness_given(args, kc, data, "")
}

/// [`harness`] with `secret` as the line a person pastes or pipes in when asked for a key.
fn harness_given(args: &[&str], kc: &dyn Keychain, data: Option<&TempDir>, secret: &str) -> Ran {
    harness_as(args, kc, data, secret, true)
}

/// [`harness`] with the map a person's run makes (ADR 0153): only what is quick, depth at question
/// time. The other tests were written for the deep map, and pin it.
fn harness_fast(args: &[&str], kc: &dyn Keychain, data: Option<&TempDir>) -> Ran {
    harness_as(args, kc, data, "", false)
}

fn harness_as(
    args: &[&str],
    kc: &dyn Keychain,
    data: Option<&TempDir>,
    secret: &str,
    deep_map: bool,
) -> Ran {
    let secret = secret.to_string();
    let read = move || Ok(secret.clone());
    let env = Env {
        keychain: kc,
        hardware: None,
        default_data_dir: data.map(|t| t.0.clone()),
        read_secret: &read,
        parse_in_worker: false,
        tailnet: None,
        deep_map,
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
            "Project     Demo\nId          {id}\nFile        {file}\nMigrations  1 run\nGraph       1 edge among 2 things: 0 dated, 0 with no link; 1 connected group, the largest 2 things\nLinks       PRECEDED 1\nThings      EVENT 2\n"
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
    assert_eq!(lines[0]["nodes"], 2);
    assert_eq!(lines[0]["largest_group"], 2);
    assert_eq!(lines[0]["edge_kinds"][0][0], "PRECEDED");
}

#[test]
fn with_the_app_holding_the_project_harness_refuses_it_naming_the_app() {
    let (t, kc, id) = fixture("lock");
    let dir = DataDir::new(&t.0);
    let keys = cc_keychain::unlock(&kc, None, DataDirState::HasData).expect("keys");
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

/// S106: the command, a composition root, unlocks the keys itself and hands them to the app in memory.
/// With a hardware key the data key is kept only wrapped by it; the same data opens on the next run, and
/// without that hardware it is refused in words, never given a new key.
#[test]
fn the_command_unlocks_the_keys_and_a_hardware_key_wraps_the_data_key() {
    use cc_keychain::{DATA_KEY, DATA_KEY_WRAPPED, MockHardwareKey};
    let t = TempDir::new("hardware");
    let kc = MockKeychain::new();
    let hardware = MockHardwareKey::new();
    let run_with = |args: &[&str], hardware: Option<&dyn cc_keychain::HardwareKey>| {
        let read = || Ok(String::new());
        let env = Env {
            keychain: &kc,
            hardware,
            default_data_dir: Some(t.0.clone()),
            read_secret: &read,
            parse_in_worker: false,
            tailnet: None,
            deep_map: true,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let argv = std::iter::once("harness").chain(args.iter().copied());
        let code = run(argv, &env, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).expect("utf-8"),
            String::from_utf8(err).expect("utf-8"),
        )
    };

    let (code, _, err) = run_with(
        &["project", "new", "Demo", "--folder", &demo_folder()],
        Some(&hardware),
    );
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(kc.contains(DATA_KEY_WRAPPED));
    assert!(!kc.contains(DATA_KEY), "never kept unwrapped");

    let (code, out, err) = run_with(&["projects"], Some(&hardware));
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(out.contains("Demo"), "{out}");

    let (code, _, err) = run_with(&["projects"], None);
    assert_eq!(code, EXIT_FAILED);
    assert_eq!(
        err,
        "This computer can't unlock your data: its key is wrapped by secure hardware that is not here.\nUse your recovery code.\n"
    );
    assert!(!kc.contains(DATA_KEY));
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
    // An eval's follow-up is on or off, nothing else (S035).
    let r = harness(
        &["eval", "Demo", "--key", "key.md", "--follow-up", "sideways"],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_USAGE);
    assert!(r.err.contains("--follow-up"), "{}", r.err);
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

/// A copy of the repository's demo folder that is this test's own: the same folder each time the test
/// asks, and gone when the test ends. A project keeps its Wiki as a folder in its Working Folder
/// (ADR 0121), so no test works in the repository's own samples.
fn demo_folder() -> String {
    thread_local! {
        static COPY: (TempDir, String) = {
            let t = TempDir::new("demo-copy");
            let to = t.0.join("samples").join("demo-folder");
            std::fs::create_dir_all(&to).expect("dir");
            let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/demo-folder");
            for e in std::fs::read_dir(from).expect("the demo folder") {
                let e = e.expect("entry");
                // A Wiki a person's own window kept in the samples is no part of them (git ignores it).
                if e.path().is_dir() {
                    continue;
                }
                std::fs::copy(e.path(), to.join(e.file_name())).expect("copy");
            }
            let to = to.canonicalize().expect("canonical").display().to_string();
            (t, to)
        };
    }
    COPY.with(|c| c.1.clone())
}

/// A copy of the demo folder beside `t`'s data, for a second project: a folder is read by one project
/// (S160).
fn demo_in(t: &TempDir, name: &str) -> String {
    let to = t.0.join("folders").join(name);
    std::fs::create_dir_all(&to).expect("dir");
    for e in std::fs::read_dir(demo_folder()).expect("demo") {
        let e = e.expect("entry");
        // A Wiki a person's own window kept in the samples is no part of them (git ignores it).
        if e.path().is_dir() {
            continue;
        }
        std::fs::copy(e.path(), to.join(e.file_name())).expect("copy");
    }
    to.canonicalize().expect("absolute").display().to_string()
}

/// A stub Ollama on its own runtime's threads, so `run` can make its own runtime on this one.
fn stub_host(model: &str) -> (tokio::runtime::Runtime, StubServer) {
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let stub = rt.block_on(StubServer::ollama(model)).expect("stub");
    (rt, stub)
}

#[test]
fn an_openai_compatible_server_is_added_named_by_its_server_and_measured() {
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let stub = rt
        .block_on(StubServer::openai("Qwen/Qwen3.8-27B-FP8"))
        .expect("stub");
    stub.script_chat(ChatScript::answer("ready"));
    stub.script_chat(ChatScript::answer("Light scatters.").with_thinking("Rayleigh."));
    stub.script_chat(ChatScript::answer(
        r#"{"surname": "Lovelace", "year": 1815}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"colours": ["red", "white", "green"]}"#,
    ));
    let t = TempDir::new("openai-host");
    let kc = MockKeychain::new();
    let url = stub.url();
    let id = format!("127-0-0-1-{}", stub.host_port().port);

    let r = harness(&["host", "add", &url], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    assert_eq!(
        lines[0],
        format!("vLLM 0.29.0 answers at {url}, holding 1 model.")
    );
    assert_eq!(
        lines[2],
        format!("{id}  {url}  (on this computer)  vLLM 0.29.0")
    );
    assert!(
        lines[3].starts_with(
            "  Qwen/Qwen3.8-27B-FP8  chat model: thinks yes, structured outputs yes, tool calls no, reads 32768 tokens"
        ),
        "{}",
        lines[3]
    );
}

#[test]
fn an_api_key_is_read_from_standard_input_never_printed_and_can_be_changed_or_cleared() {
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let stub = rt
        .block_on(StubServer::openai("qwen3.8-flash-next"))
        .expect("stub");
    script_probe(&stub);
    let t = TempDir::new("keyed-host");
    let kc = MockKeychain::new();
    let url = stub.url();
    let id = format!("127-0-0-1-{}", stub.host_port().port);
    let key = "sk-cli-test-4242";

    let r = harness_given(
        &["host", "add", &format!("{url}/v1"), "--api-key-stdin"],
        &kc,
        Some(&t),
        &format!("{key}\n"),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.contains(&format!(
            "{id}  {url}  (on this computer)  vLLM 0.29.0  API key set"
        )),
        "{}",
        r.out
    );
    assert!(stub.requests().iter().all(|q| {
        q.headers
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("authorization") && v == &format!("Bearer {key}"))
    }));
    let listed = harness(&["--json", "host", "list"], &kc, Some(&t));
    for out in [&r.out, &r.err, &listed.out, &listed.err] {
        assert!(!out.contains(key), "the key was printed: {out}");
    }
    assert!(listed.out.contains(r#""api_key":true"#), "{}", listed.out);

    let r = harness_given(&["host", "key", &id], &kc, Some(&t), "two words\n");
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        "That API key cannot be used: it is empty, or holds a space, a line break or a character a key never has.\n\
         Paste the key alone, on one line.\n"
    );
    let r = harness_given(&["host", "key", &id], &kc, Some(&t), "sk-replaced\n");
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(r.out, format!("{id}'s API key is set.\n"));
    let r = harness(&["host", "key", &id, "--clear"], &kc, Some(&t));
    assert_eq!(r.out, format!("{id} has no API key now.\n"));
    let listed = harness(&["--json", "host", "list"], &kc, Some(&t));
    assert!(listed.out.contains(r#""api_key":false"#), "{}", listed.out);
}

#[test]
fn a_role_is_pinned_shown_in_the_host_list_and_unpinned() {
    let (_rt, stub) = stub_host("stub:1b");
    script_probe(&stub);
    let t = TempDir::new("pins");
    let kc = MockKeychain::new();
    let id = format!("127-0-0-1-{}", stub.host_port().port);
    let r = harness(&["host", "add", &stub.url()], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);

    let r = harness(&["host", "pin", "planner", &id, "stub:1b"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!(
            "The planner and answerer is pinned to stub:1b on {id}: it goes there while that host is allowed.\n"
        )
    );
    let r = harness(&["host", "pin", "extractor", &id, "stub:1b"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let listed = harness(&["host", "list"], &kc, Some(&t));
    let model = listed
        .out
        .lines()
        .find(|l| l.starts_with("  stub:1b"))
        .expect("the model's line");
    assert!(
        model.ends_with("; pinned: planner and answerer, extractor"),
        "{model}"
    );
    let json = harness(&["--json", "host", "list"], &kc, Some(&t));
    assert!(
        json.out.contains(r#""pinned":["planner","extractor"]"#),
        "{}",
        json.out
    );

    let r = harness(&["host", "unpin", "planner"], &kc, Some(&t));
    assert_eq!(
        r.out,
        "The planner and answerer is no longer pinned: it goes to the model that fits best.\n"
    );
    let r = harness(&["host", "unpin", "planner"], &kc, Some(&t));
    assert_eq!(r.out, "The planner and answerer was not pinned.\n");

    let r = harness(&["host", "pin", "answerer", &id, "stub:1b"], &kc, Some(&t));
    assert_ne!(r.code, EXIT_OK);
    assert!(
        r.err.contains("no role is called `answerer`; the roles are planner, part-reader, extractor, summariser, checker"),
        "{}",
        r.err
    );
}

/// S420: one of System One's roles is pinned and unpinned by `harness host pin` and `unpin`, only to a
/// decision model the app lists.
#[test]
fn a_decision_role_is_pinned_and_unpinned_only_to_a_listed_decision_model() {
    let (_rt, stub) = stub_host("pplx-decider-flash:4b");
    let t = TempDir::new("decision-pins");
    let kc = MockKeychain::new();
    let id = format!("127-0-0-1-{}", stub.host_port().port);
    let r = harness(&["host", "add", &stub.url()], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);

    let r = harness(
        &["host", "pin", "decision", &id, "pplx-decider-flash:4b"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!(
            "The decision model is pinned to pplx-decider-flash:4b on {id}: it goes there while that host is allowed.\n"
        )
    );
    let r = harness(&["host", "pin", "locate", &id, "stub:1b"], &kc, Some(&t));
    assert_ne!(r.code, EXIT_OK, "a model off the list is refused");
    let r = harness(&["host", "unpin", "decision"], &kc, Some(&t));
    assert_eq!(
        r.out,
        "The decision model is no longer pinned: it goes by the app's list of decision models.\n"
    );
    let r = harness(&["host", "unpin", "decision"], &kc, Some(&t));
    assert_eq!(r.out, "The decision model was not pinned.\n");
}

#[test]
fn a_models_thinking_effort_is_shown_and_set() {
    let rt = tokio::runtime::Runtime::new().expect("runtime");
    let stub = rt
        .block_on(StubServer::openai("qwen3.8-flash-next"))
        .expect("stub");
    script_probe(&stub);
    let t = TempDir::new("effort");
    let kc = MockKeychain::new();
    let id = format!("127-0-0-1-{}", stub.host_port().port);
    let r = harness(&["host", "add", &stub.url()], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let model_line = |out: &str| {
        out.lines()
            .find(|l| l.starts_with("  qwen3.8-flash-next"))
            .expect("the model's line")
            .to_string()
    };
    assert!(
        model_line(&r.out).ends_with("; thinking effort: medium"),
        "{}",
        r.out
    );

    let r = harness(
        &["host", "effort", &id, "qwen3.8-flash-next", "xhigh"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!("qwen3.8-flash-next on {id} now thinks at extra high effort.\n")
    );
    let listed = harness(&["host", "list"], &kc, Some(&t));
    assert!(
        model_line(&listed.out).ends_with("; thinking effort: extra high"),
        "{}",
        listed.out
    );
    let r = harness(
        &["host", "effort", &id, "qwen3.8-flash-next", "max"],
        &kc,
        Some(&t),
    );
    assert_ne!(r.code, EXIT_OK);
    assert!(
        r.err.contains(
            "no thinking effort is called `max`; the levels are low, medium, high, xhigh, model"
        ),
        "{}",
        r.err
    );
}

#[test]
fn an_in_app_model_is_offered_and_downloads_only_with_a_yes() {
    let t = TempDir::new("models");
    let kc = MockKeychain::new();
    let r = harness(
        &["project", "new", "Demo", "--folder", &demo_folder()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);

    let r = harness(&["model", "list"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    assert!(
        lines[0].starts_with("qwen3-embedding-0.6b-qdrant  Qwen3-Embedding-0.6B (fp32, Qdrant's export), 2.4 GB: Compares your documents by meaning"),
        "{}",
        lines[0]
    );
    assert!(
        lines[1].starts_with("  Licence: Apache-2.0"),
        "{}",
        lines[1]
    );
    assert_eq!(
        lines[2],
        "  Not downloaded: `harness model get qwen3-embedding-0.6b-qdrant --yes` to download it."
    );

    let r = harness(
        &["model", "get", "qwen3-embedding-0.6b-qdrant"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains(
            "Downloading Qwen3-Embedding-0.6B (fp32, Qdrant's export) needs your yes: it is 2.4 GB."
        ),
        "{}",
        r.err
    );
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
    assert!(
        r.out.ends_with(&format!(
            ") over {folder}, Shared; `harness project sharing \"Demo\" private` keeps it apart.\n"
        )),
        "{}",
        r.out
    );

    // Extraction: the first document gives two things and a decision; the other twelve give nothing.
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    // Then the digest of the one chapter the decision and its event make (S052).
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"The director decided the new opening date [c1.2]."}"#,
    ));
    // And the overview of the wiki's front page, the one page with an overview the map gives (S053).
    stub.script_chat(ChatScript::answer(WIKI_OVERVIEW));
    let r = harness(&["map", "demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    assert_eq!(lines[0], format!("Mapping Demo from {folder}"));
    assert_eq!(lines[1], "  [1/13] 01-exhibition-plan.md");
    assert_eq!(lines[13], "  [13/13] 13-fire-safety-reinspection.pdf");
    // Every file is read, its two PDFs included (S143), so no file has a note.
    assert!(
        lines[14].starts_with("Mapped 13 files: 13 parsed, 0 unchanged, "),
        "{}",
        lines[14]
    );
    assert!(lines[14].ends_with(" chunks indexed."), "{}", lines[14]);
    assert_eq!(
        lines[15],
        "Search by meaning waits for its model: `harness model get qwen3-embedding-0.6b-qdrant --yes` downloads it."
    );
    assert!(
        lines[16].starts_with(&format!(
            "Extraction: 13 documents to read, 13 model calls on qwen3.8:27b at 127.0.0.1:{}: ",
            stub.host_port().port
        )),
        "{}",
        lines[16]
    );
    assert_eq!(lines[17], "  [1/1] 01-exhibition-plan.md");
    assert_eq!(
        lines[30],
        "Extracted 13 parts: 2 things and 1 link added, 0 links merged."
    );
    assert_eq!(lines[31], "Summaries: 13 written, 0 unchanged.");
    assert_eq!(lines[32], "Folder summaries: 1 written, 0 unchanged.");
    assert_eq!(
        lines[33],
        "Documents' pages: 13 source pages, 13 extraction pages and the Wiki's index written."
    );
    assert_eq!(lines[34], "Same events not joined: no System One model.");
    assert_eq!(
        lines[35],
        "Chapters: 1, 2 links and events newly placed. Digests: 1 written, 0 unchanged."
    );
    assert_eq!(
        lines[36],
        "Wiki: 4 pages, with 0 entity pages and 0 theme pages. Overviews: 1 written, 0 unchanged."
    );

    let r = harness(&["map", "Demo", "--json"], &kc, Some(&t));
    let lines = json_lines(&r.out);
    let kinds: Vec<&str> = lines.iter().filter_map(|l| l["kind"].as_str()).collect();
    assert_eq!(kinds[0], "mapping");
    assert_eq!(kinds.iter().filter(|k| **k == "map_progress").count(), 13);
    assert!(!lines.iter().any(|l| l["kind"] == "file_note"));
    let mapped = lines
        .iter()
        .find(|l| l["kind"] == "mapped")
        .expect("mapped");
    assert_eq!(
        mapped["unchanged"], 13,
        "the second mapping skips what is unchanged"
    );
    let est = lines
        .iter()
        .find(|l| l["kind"] == "extract_estimate")
        .expect("estimate");
    assert_eq!(est["calls"], 0, "nothing new to extract");
    let ex = lines
        .iter()
        .find(|l| l["kind"] == "extracted")
        .expect("extracted");
    assert_eq!(ex["parts_skipped"], 13);
    let joining = lines
        .iter()
        .find(|l| l["kind"] == "joining")
        .expect("joining");
    assert_eq!(joining["state"], "skipped");
    assert_eq!(
        joining["words"],
        "Same events not joined: no System One model."
    );
    assert_eq!(ex["parts_done"], 0);
    // The chapters' line has a kind of its own, apart from the summaries'.
    let chapters = lines
        .iter()
        .find(|l| l["kind"] == "chapters")
        .expect("chapters");
    assert_eq!(
        chapters["words"],
        "Chapters: 1, 0 links and events newly placed. Digests: 0 written, 1 unchanged."
    );
    // The wiki's too (S053): its front page's facts are as they were, so its overview is not asked.
    let wiki = lines.iter().find(|l| l["kind"] == "wiki").expect("wiki");
    assert_eq!(
        wiki["words"],
        "Wiki: 4 pages, with 0 entity pages and 0 theme pages. Overviews: 0 written, 1 unchanged."
    );
    // Written on demand, nothing has changed, so nothing is asked; the front page is there.
    let chats = || {
        stub.requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .count()
    };
    let before = chats();
    let r = harness(&["wiki", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.starts_with(
            "Wiki: 4 pages, with 0 entity pages and 0 theme pages. Overviews: 0 written, 1 unchanged.\n"
        ),
        "{}",
        r.out
    );
    assert_eq!(chats(), before);
    assert_eq!(
        lines.iter().filter(|l| l["kind"] == "summaries").count(),
        2,
        "the documents' and the folders'"
    );

    // Ask: a plan, two tool rounds, an answer with one claim backed by a link it was shown and one
    // citing a quote it never saw; the repair round keeps it, so it is left out as a caveat.
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &["ask", "Demo", "What led to the delay, and who decided it?"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let out = &r.out;
    assert!(!out.contains("[2]"), "one span, one number:\n{out}");
    assert_eq!(
        out.matches("\n[1] 01-exhibition-plan.md").count(),
        1,
        "listed once:\n{out}"
    );
    for words in [
        "Asking Demo: What led to the delay, and who decided it?\n",
        "Planning (planner and answerer: qwen3.8:27b)\n",
        "  resolve {\"name\":\"Helen Okafor\"}\n",
        "  neighbourhood {\"node\":\"Helen Okafor\"}\n",
        // No reply is scripted for the fact check, so it fails and each claim is said to be open.
        "\nAnswer\n1. Helen Okafor decided the opening date. [1]\n   Not checked against its sources: the check failed (",
        "\n2. The opening date was hers to set. [1]\n   Not checked against its sources: the check failed (",
        "\nSources\n[1] 01-exhibition-plan.md, under Who does what",
        ": \"holds delegated authority to set and change the opening date\"\n",
        "\nCaveats\n- Left out because nothing read backs it (it cited a source the run was never shown): The lens was damaged.\n",
        "\nVerified: each of the 2 claims cites a source the run was shown.\nWarnings\n- Claim 1 names Helen Okafor, but none of the sources it cites mentions that name.\n",
        "Done. One claim was left out because nothing read backs it; it is listed as a caveat.\n",
    ] {
        assert!(out.contains(words), "missing {words:?} in:\n{out}");
    }

    // JSON: the frames and the answer, each a line; the last answer is saved for drafting.
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(&["ask", "Demo", "Who decided?", "--json"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines = json_lines(&r.out);
    assert!(
        lines
            .iter()
            .any(|l| l["kind"] == "frame" && l["frame"]["frame"] == "tool_called")
    );
    let answer = &lines
        .iter()
        .find(|l| l["kind"] == "answer")
        .expect("answer")["answer"];
    assert_eq!(
        answer["claims"][0]["citations"][0]["document"],
        "01-exhibition-plan.md"
    );
    assert_eq!(answer["verified"], true);
    assert!(
        !lines.iter().any(|l| l["frame"]["frame"] == "token"),
        "no token frames without --tokens"
    );
    for reply in [PLAN, ANSWER, ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &["ask", "Demo", "Who decided?", "--json", "--tokens"],
        &kc,
        Some(&t),
    );
    let lines = json_lines(&r.out);
    assert!(
        lines.iter().any(|l| l["frame"]["frame"] == "token"),
        "tokens when asked"
    );

    // Draft: a Word file of the last answer, every claim anchored and standing when read back.
    let file = t.0.join("answer.docx");
    let r = harness(
        &[
            "draft",
            "Demo",
            "--last-answer",
            "--out",
            &file.display().to_string(),
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!(
            "Drafted \"Who decided?\": 2 claims, each anchored to its sources (1 source span), and 1 caveat.\nWritten to {}\n",
            file.display()
        )
    );
    let bytes = std::fs::read(&file).expect("the file");
    let anchors = cc_office::read_anchors(&bytes).expect("anchors");
    assert_eq!(anchors.len(), 2);
    assert!(
        anchors
            .iter()
            .all(|a| matches!(a, cc_office::AnchorState::Standing { .. }))
    );
    let text = cc_office::docx_text(&bytes).expect("text");
    for words in [
        "Who decided?",
        "Helen Okafor decided the opening date. [1]",
        "Caveats",
        "Left out because nothing read backs it",
        "Sources",
        "[1] 01-exhibition-plan.md, characters ",
    ] {
        assert!(text.contains(words), "missing {words:?} in:\n{text}");
    }

    // A chat (S028): asked with --chat, each question is a turn after the newest; --after branches.
    for question in [
        "Who set the date?",
        "And when is it?",
        "And who signed it off?",
    ] {
        for reply in [PLAN, ANSWER, ANSWER] {
            stub.script_chat(ChatScript::answer(reply));
        }
        let args: Vec<&str> = if question.contains("signed") {
            vec!["ask", "Demo", question, "--after", "1"]
        } else {
            vec!["ask", "Demo", question, "--chat"]
        };
        let r = harness(&args, &kc, Some(&t));
        assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
        let kept = match question {
            "Who set the date?" => "Kept as turn 1 of the chat, the first of its line.",
            "And when is it?" => "Kept as turn 2 of the chat, after turn 1.",
            _ => "Kept as turn 3 of the chat, after turn 1.",
        };
        assert!(r.out.contains(kept), "{}", r.out);
    }
    let r = harness(&["chat", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "1. Who set the date?\n2. (after 1) And when is it?\n3. (after 1) And who signed it off?\n"
    );
}

const EXTRACTED: &str = r#"{"entities":[
  {"type":"PERSON","name":"Helen Okafor","quote":"Helen Okafor"},
  {"type":"EVENT","name":"Exhibition opening","quote":"The exhibition opens to the public on Saturday 14 March 2026."}],
 "relations":[
  {"from":"Helen Okafor","type":"DECIDED","to":"Exhibition opening","reason":"She holds the authority to set the opening date.","quote":"holds delegated authority to set and change the opening date"}]}"#;
/// The plan names its two lookups, run at once (S238): the map by name, so no handle is needed first.
const PLAN: &str = r#"{"approach":"Find who decided the opening date.","look_for":["the decision"],"lookups":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"},{"name":"neighbourhood","args":{"node":"Helen Okafor"},"why":"what she decided"}]}"#;
const ANSWER: &str = r#"{"step":"final_answer","claims":[
  {"text":"Helen Okafor decided the opening date.","cites":["E1","E1"]},
  {"text":"The opening date was hers to set.","cites":["E1"]},
  {"text":"The lens was damaged.","cites":["ev_999"]}],"caveats":[]}"#;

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
            "  d1:2b  System One: not used for decisions: it is not one of the app's decision models, whose licences the app has read\n\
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
fn a_host_is_added_by_its_bare_name_and_a_name_not_found_says_to_start_tailscale() {
    let t = TempDir::new("hostname");
    let kc = MockKeychain::new();

    // `.invalid` never resolves, as a tailnet name does not while Tailscale is stopped.
    let r = harness(&["host", "add", "spark-1.invalid:31434"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        "No computer called spark-1.invalid was found.\nStart Tailscale on this computer, or check the name.\n"
    );
    let r = harness(
        &["host", "add", "spark-1.invalid:31434", "--json"],
        &kc,
        Some(&t),
    );
    assert_eq!(json_lines(&r.out)[0]["problem"], "models/host-not-found");

    // A name and port with no scheme is plain HTTP to that name, kept and shown by its name.
    let (_rt, stub) = stub_host("stub:1b");
    script_probe(&stub);
    let port = stub.host_port().port;
    let r = harness(
        &["host", "add", &format!("localhost:{port}")],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out.lines().next(),
        Some(
            format!("Ollama 0.40.13 answers at http://localhost:{port}, holding 1 model.").as_str()
        )
    );
    let r = harness(&["host", "list"], &kc, Some(&t));
    assert!(
        r.out.starts_with(&format!(
            "localhost-{port}  http://localhost:{port}  (on this computer)"
        )),
        "{}",
        r.out
    );

    let r = harness(&["host", "add", "--help"], &kc, None);
    assert_eq!(r.code, EXIT_OK);
    assert!(r.out.contains("such as gpu-box:11434"), "{}", r.out);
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

/// A person's map (ADR 0153) needs no model: cards, a graph and a Wiki, each step timed; reading in
/// depth then waits for System One, and says so.
#[test]
fn a_fast_map_needs_no_model_times_its_steps_and_depth_waits_for_system_one() {
    let t = TempDir::new("fastmap");
    let kc = MockKeychain::new();
    let folder = demo_folder();
    let r = harness_fast(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness_fast(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.contains("\nFast prep: 13 documents, cards made, 0 labelled by System One (13 not: no host this project may use holds a System One decision model), ")
            && r.out.contains("\nSteps: reading the files ")
            && r.out.contains(" s, indexing by meaning ")
            && !r.out.contains("Extraction:"),
        "{}",
        r.out
    );
    let r = harness_fast(&["deepen", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out
            .contains("Reading in depth stopped: no host this project may use holds a System One decision model.\n"),
        "{}",
        r.out
    );
}

/// S485: `--mode deep` maps the project Deep and keeps it so for its later maps, until `--mode fast`.
#[test]
fn a_map_takes_the_way_chosen_for_its_project_and_keeps_it() {
    let t = TempDir::new("mapmode");
    let kc = MockKeychain::new();
    let folder = demo_folder();
    let r = harness_fast(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let fast = "\nFast prep: 13 documents";
    // With no model the deep map's reading is skipped, and says so: the fast map needs none.
    let deep = "\nExtraction: skipped, because no chat model can act as the extractor yet.";
    let r = harness_fast(&["map", "Demo", "--mode", "deep"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(r.out.contains(deep) && !r.out.contains(fast), "{}", r.out);
    let r = harness_fast(&["map", "Demo"], &kc, Some(&t));
    assert!(
        r.out.contains(deep) && !r.out.contains(fast),
        "kept: {}",
        r.out
    );
    let r = harness_fast(&["map", "Demo", "--mode", "fast"], &kc, Some(&t));
    assert!(r.out.contains(fast) && !r.out.contains(deep), "{}", r.out);
}

/// S486: `--again` takes away what the map made, says how much, then maps from scratch; chosen Deep
/// with no model that may read it, it is refused before anything goes.
#[test]
fn map_again_says_what_it_took_away_then_maps_from_scratch() {
    let t = TempDir::new("mapagain");
    let kc = MockKeychain::new();
    let folder = demo_folder();
    let r = harness_fast(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness_fast(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness_fast(&["map", "Demo", "--again"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let took = r.out.find("Map again: took away ").expect("said");
    let mapped = r
        .out
        .find("\nFast prep: 13 documents, cards made")
        .expect("mapped");
    assert!(took < mapped, "{}", r.out);
    assert!(
        r.out
            .contains(" Wiki pages the map had made; your own pages and answers are kept.\n"),
        "{}",
        r.out
    );
    // Deep, with no model that may read it: refused before anything goes, and said why.
    let r = harness_fast(&["map", "Demo", "--again", "--mode", "deep"], &kc, Some(&t));
    assert_ne!(r.code, EXIT_OK, "{}", r.out);
    assert!(
        r.err
            .contains("Map again was not started: Demo is mapped Deep")
            && r.err.contains("What the map made is kept."),
        "{}",
        r.err
    );
    assert!(!r.out.contains("Map again: took away "), "{}", r.out);
}

/// S484: the map's help says what the fast map does and that depth comes with a question, the deep
/// map the person's choice (S485), and the reading of a fast-mapped project is said in documents carded and read in depth, never as passages
/// that wait for a map.
#[test]
fn the_command_says_what_the_fast_map_has_read() {
    let kc = MockKeychain::new();
    let help = harness(&["map", "--help"], &kc, None);
    assert_eq!(help.code, EXIT_OK);
    let said = help.out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        said.contains("code makes each document a card")
            && said.contains("Depth comes with a question")
            && said.contains("a project is mapped Deep where the person chose it"),
        "{}",
        help.out
    );
    let t = TempDir::new("fastreading");
    let folder = demo_folder();
    let r = harness_fast(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness_fast(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness_fast(&["project", "reading", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.contains("13 of 13 documents have a card: a question's documents are chosen by their cards.\n")
            && r.out.contains("0 of 13 documents are read in depth; the rest are read in depth when a question chooses them.\n")
            && !r.out.contains("to be read closely"),
        "{}",
        r.out
    );
}

/// A person's map (ADR 0153), then a question from the command line: the fast-mapped project is
/// asked, as it ships, and answers.
#[test]
fn a_fast_mapped_project_is_asked_from_the_command_line() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("fastask");
    let kc = MockKeychain::new();
    script_probe(&stub);
    let r = harness_fast(&["host", "add", &stub.url()], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let folder = demo_folder();
    let r = harness_fast(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness_fast(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(r.out.contains("\nFast prep: "), "{}", r.out);
    let written = r#"{"step":"final_answer","claims":[],"caveats":["The folder was read."]}"#;
    for _ in 0..4 {
        stub.script_chat(ChatScript::answer(written));
    }
    let r = harness_fast(&["ask", "Demo", "What led to the delay?"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.contains("Asking Demo: What led to the delay?\n")
            && r.out.contains("The folder was read."),
        "{}",
        r.out
    );
}

#[test]
fn with_no_chat_model_map_skips_extraction_and_says_so() {
    let t = TempDir::new("noextract");
    let kc = MockKeychain::new();
    let folder = demo_folder();
    let r = harness(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "skipped, not failed: {}", r.err);
    assert!(
        r.out.ends_with(
            "Extraction: skipped, because no chat model can act as the extractor yet. Add a host with a chat model (harness host add), then update the map.\n"
        ),
        "{}",
        r.out
    );
    let out = t.0.join("a.docx").display().to_string();
    let r = harness(
        &["draft", "Demo", "--last-answer", "--out", &out],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        "The project Demo has no answer to draft from yet.\nAsk it a question first; its answer is kept for drafting.\n"
    );
    let r = harness(&["draft", "Demo", "--out", &out], &kc, Some(&t));
    assert_eq!(
        r.err,
        "Say what to draft from.\nAdd --last-answer to draft the project's last answer.\n"
    );
    let r = harness(&["ask", "Demo", "Who decided?"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err
            .starts_with("No model in your hosts can act as the planner and answerer yet: it needs a model that reads at least 8,192 tokens and gives structured answers."),
        "{}",
        r.err
    );
}

/// S143: `harness map` names a PDF locked with a password and a PDF's scanned page, in words and in JSON.
#[test]
fn map_names_a_locked_pdf_and_a_scanned_page() {
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf");
    let folder = TempDir::new("pdfs");
    for name in ["locked.pdf", "part-scan.pdf"] {
        std::fs::copy(samples.join(name), folder.0.join(name)).expect("copy");
    }
    let folder = folder.0.display().to_string();
    for json in [false, true] {
        let t = TempDir::new("pdf-map");
        let kc = MockKeychain::new();
        let made = harness(
            &["project", "new", "Pdfs", "--folder", &folder],
            &kc,
            Some(&t),
        );
        assert_eq!(made.code, EXIT_OK, "{}", made.err);
        let args: &[&str] = if json {
            &["map", "Pdfs", "--json"]
        } else {
            &["map", "Pdfs"]
        };
        let r = harness(args, &kc, Some(&t));
        assert_eq!(r.code, EXIT_OK, "{}", r.err);
        if json {
            let notes: Vec<(String, String, String)> = json_lines(&r.out)
                .into_iter()
                .filter(|l| l["kind"] == "file_note")
                .map(|l| {
                    let s = |k: &str| l[k].as_str().unwrap_or_default().to_string();
                    (s("path"), s("read"), s("problem"))
                })
                .collect();
            assert_eq!(
                notes,
                [
                    (
                        "part-scan.pdf".into(),
                        "in_part".into(),
                        "ingest/pages-need-ocr".into()
                    ),
                    (
                        "locked.pdf".into(),
                        "not_read".into(),
                        "ingest/locked".into()
                    )
                ]
            );
        } else {
            // The page paints a block and no picture: there is nothing OCR can be given, where there is OCR.
            let page = if cc_ingest::reads_scans() {
                "  part-scan.pdf: Read in part: couldn't read page 2, which has no text the app can read, and it holds no picture OCR can read.\n"
            } else {
                "  part-scan.pdf: Read in part: couldn't read page 2, which has no text the app can read, and the app does not read scans yet.\n"
            };
            for line in [
                page,
                "  locked.pdf: Couldn't open this .pdf file: it is locked with a password.\n",
                "Mapped 2 files: 1 parsed, 0 unchanged, 1 chunk indexed, 1 read in part, 1 not read.\n",
            ] {
                assert!(r.out.contains(line), "missing {line:?} in:\n{}", r.out);
            }
        }
    }
}

// ---- harness eval: an answer key's question asked over and scored ----

const EVAL_KEY: &str = "# A key\n\n## Question\n\nWho set the opening date?\n\n## Expected answer\n\n\
1. Helen Okafor set it. Fen Whitlock was late.\n\n## Supporting quotes\n\n\
| Sentence | File | Verbatim quote |\n| --- | --- | --- |\n\
| 1 | `01-exhibition-plan.md` | holds delegated authority to set and change the opening date |\n\
| 2 | `01-exhibition-plan.md` | The exhibition opens to the public on Saturday 14 March 2026. |\n\
| 3 | `09-steering-group-minutes.docx` | Helen Okafor decided to postpone the opening of Lanterns of the Estuary from Saturday 14 March 2026 to Saturday 16 May 2026. |\n\
| 4 | `locked.pdf` | The museum reopened in May. |\n";

const EVAL_ANSWER: &str = r#"{"step":"final_answer","claims":[
  {"text":"Helen Okafor decided the opening date.","cites":["E1"]},
  {"text":"The exhibition was to open on 14 March.","cites":["N2"]}],"caveats":[]}"#;

/// The checker's judgement of one of [`EVAL_ANSWER`]'s claims: each is one short sentence, checked as
/// the fact it is and never split (S441), and its passages state it.
const EVAL_STATED: &str = r#"{"stated":true,"why":"The passage says so."}"#;

/// A host, and the demo folder with a locked PDF beside its files, mapped as the project "Demo": the
/// folder holds the PDF, but the project cannot read it.
fn mapped_demo(stub: &StubServer, t: &TempDir, kc: &MockKeychain) {
    script_probe(stub);
    assert_eq!(
        harness(&["host", "add", &stub.url()], kc, Some(t)).code,
        EXIT_OK
    );
    let folder = demo_in(t, "demo");
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf");
    std::fs::copy(
        samples.join("locked.pdf"),
        std::path::Path::new(&folder).join("locked.pdf"),
    )
    .expect("copy");
    assert_eq!(
        harness(
            &["project", "new", "Demo", "--folder", &folder],
            kc,
            Some(t)
        )
        .code,
        EXIT_OK
    );
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..10 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    assert_eq!(harness(&["map", "Demo"], kc, Some(t)).code, EXIT_OK);
}

/// Today as `YYYY-MM-DD`, from the clock alone.
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs();
    // Days since 1970 to a civil date (Howard Hinnant's algorithm).
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// S398: `--trace` lists every model call of a map and of an ask, in order, with its tier, role and
/// purpose and where its answer came from; and no text of a call: a marker planted in a document, and
/// the question, reach the model but appear nowhere in the trace.
#[test]
fn trace_lists_each_model_call_of_a_map_and_an_ask_and_no_text_of_them() {
    const MARKER: &str = "Zebrafinch-4417";
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("trace");
    let kc = MockKeychain::new();
    script_probe(&stub);
    assert_eq!(
        harness(&["host", "add", &stub.url()], &kc, Some(&t)).code,
        EXIT_OK
    );
    let folder = demo_in(&t, "demo");
    let log = std::path::Path::new(&folder).join("10-project-log.md");
    let mut text = std::fs::read_to_string(&log).expect("the log");
    text.push_str(&format!("\nThe {MARKER} crate arrived late.\n"));
    std::fs::write(&log, text).expect("marked");
    let made = harness(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(made.code, EXIT_OK, "{}", made.err);
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"The director decided the new opening date [c1.2]."}"#,
    ));
    stub.script_chat(ChatScript::answer(WIKI_OVERVIEW));
    let r = harness(&["--trace", "map", "Demo", "--json"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let traced: Vec<serde_json::Value> = json_lines(&r.out)
        .into_iter()
        .filter(|l| l["kind"] == "traced")
        .map(|l| l["call"].clone())
        .collect();
    let purposes: Vec<&str> = traced
        .iter()
        .map(|c| c["purpose"].as_str().expect("a purpose"))
        .collect();
    for purpose in [
        "extract-part",
        "summarise-document",
        "summarise-folders",
        "wiki-overview",
    ] {
        assert!(purposes.contains(&purpose), "{purpose} in {purposes:?}");
    }
    assert_eq!(
        purposes[0], "extract-part",
        "the map reads before it summarises"
    );
    for c in &traced {
        assert_eq!(c["tier"], "chat", "{c}");
        assert_eq!(c["answered"], "host", "{c}");
        assert!(c["why"].as_str().is_some_and(|w| !w.is_empty()), "{c}");
    }
    let map_trace = traced.len();
    assert!(map_trace >= 16, "{map_trace} calls traced");
    // The settings the map ran with (S401), the same record an answer carries.
    let ran_with = json_lines(&r.out)
        .into_iter()
        .find(|l| l["kind"] == "ran_with")
        .expect("the map says what it ran with");
    assert_eq!(
        ran_with["settings"]["settings"][0],
        serde_json::json!({"setting": "System One first", "value": "on", "by": "default"})
    );

    stub.drop_chat_scripts();
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let question = "What led to the delay, and who decided it?";
    let r = harness(&["--trace", "ask", "Demo", question], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    // The answer ends with the settings it ran with (S401), a line each.
    assert!(r.out.contains("\nRan with\n- System One first: on (default)\n- Reader: defer: a part the skim scores low is put off (default)\n"), "{}", r.out);
    assert!(r.out.contains("\n- planner: qwen3.8:27b on "), "{}", r.out);
    let lines: Vec<&str> = r.out.lines().filter(|l| l.starts_with("Trace: ")).collect();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("Trace: chat · planner · plan · qwen3.8:27b · from the host")),
        "{lines:?}"
    );
    // Each claim is one short sentence, judged as the fact it is and never split (S441).
    assert!(
        lines.iter().any(|l| l.contains(" · judge-fact · "))
            && !lines.iter().any(|l| l.contains(" · split-claims · ")),
        "{lines:?}"
    );

    let sent: String = stub
        .requests()
        .iter()
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .collect();
    assert!(sent.contains(MARKER), "the marker reached the model");
    assert!(
        sent.contains("who decided it"),
        "the question reached the model"
    );
    // Where each step's time went (S449): the reading before the run, each step by its number
    // and what it did, and the checks after it, each a line of counts.
    let spans: Vec<&str> = r.out.lines().filter(|l| l.starts_with("Span: ")).collect();
    assert!(spans.len() >= 4, "{spans:?}");
    assert!(spans[0].starts_with("Span: reading · "), "{spans:?}");
    assert!(
        spans[spans.len() - 1].starts_with("Span: checking · "),
        "{spans:?}"
    );
    assert!(
        spans[1..spans.len() - 1]
            .iter()
            .all(|l| l.starts_with("Span: step ")),
        "{spans:?}"
    );
    for span in &spans {
        assert!(
            span.contains(" ms waiting for the decision host, ")
                && span.contains(" ms in the models, ")
                && span.contains(" ms looking up, ")
                && span.contains(" ms in the database"),
            "{span}"
        );
    }
    let trace_text = format!("{traced:?}{lines:?}{spans:?}");
    for text in [MARKER, "who decided it", "Bearer", "http"] {
        assert!(!trace_text.contains(text), "{text} is in the trace");
    }
}

/// S400: `harness host check` says the level roles are routed at and a line for each role: a role no
/// model takes says why, a chat model that writes passes, and one whose generation comes back empty
/// fails the command.
#[test]
fn host_check_says_each_roles_model_and_fails_on_a_failed_check() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("host-check");
    let kc = MockKeychain::new();
    script_probe(&stub);
    assert_eq!(
        harness(&["host", "add", &stub.url()], &kc, Some(&t)).code,
        EXIT_OK
    );
    stub.script_chat(ChatScript::answer("ready"));
    let r = harness(&["host", "check"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.starts_with("Each role's model, as a new Private project's is routed, checked on its host and never from the cache:\n"),
        "{}",
        r.out
    );
    assert!(r.out.contains("\ndecision: no model. "), "{}", r.out);
    assert!(
        r.out.contains("\nplanner: qwen3.8:27b on ")
            && r.out.contains("; one short generation: passed"),
        "{}",
        r.out
    );

    stub.script_chat(ChatScript::answer(""));
    let r = harness(&["host", "check", "--json"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED, "{}\n{}", r.out, r.err);
    let planner = json_lines(&r.out)
        .into_iter()
        .find(|l| l["kind"] == "role_checked" && l["check"]["role"] == "planner")
        .expect("the planner's line");
    assert_eq!(
        planner["check"]["checked"]["abilities"][0],
        serde_json::json!({"ability": "one short generation", "passed": false, "said": "it came back empty"})
    );
}

/// S394, criterion 3: the sample folder mapped and asked twice sends the second time nothing to a
/// host, and no prompt holds a date finer than its month.
#[test]
fn the_sample_folder_mapped_and_asked_twice_asks_nothing_the_second_time() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("replay");
    let kc = MockKeychain::new();
    script_probe(&stub);
    assert_eq!(
        harness(&["host", "add", &stub.url()], &kc, Some(&t)).code,
        EXIT_OK
    );
    let folder = demo_in(&t, "demo");
    let made = harness(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(made.code, EXIT_OK, "{}", made.err);
    // Every call of the first map answered: extraction, the summaries, the chapter's digest and the
    // wiki's overview, as the map's own test scripts them.
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"The director decided the new opening date [c1.2]."}"#,
    ));
    stub.script_chat(ChatScript::answer(WIKI_OVERVIEW));
    let r = harness(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    stub.drop_chat_scripts();
    // An ask whose every call is answered: the plan, the answer and the support check's split.
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let question = "What led to the delay, and who decided it?";
    let r = harness(&["ask", "Demo", question], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let sent = stub.requests().len();

    for args in [
        vec!["map", "Demo", "--json"],
        vec!["ask", "Demo", question, "--json"],
    ] {
        let r = harness(&args, &kc, Some(&t));
        assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
        for line in json_lines(&r.out)
            .iter()
            .filter(|l| l["kind"] == "cache_calls")
        {
            assert_eq!(line["asked"], 0, "{args:?}: {line}");
            assert_eq!(line["misses"], serde_json::json!([]), "{args:?}: {line}");
        }
    }
    let asked: Vec<String> = stub.requests()[sent..]
        .iter()
        .filter(|q| q.path == "/api/chat")
        .map(|q| String::from_utf8_lossy(&q.body).into_owned())
        .collect();
    assert!(asked.is_empty(), "asked again: {asked:?}");
    let today = today();
    for q in stub.requests() {
        let body = String::from_utf8_lossy(&q.body);
        assert!(
            !body.contains(&today),
            "{} holds today's date: {body}",
            q.path
        );
    }
}

#[test]
fn eval_scores_each_run_against_the_key_and_gives_the_spread() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let key = t.0.join("key.md");
    std::fs::write(&key, EVAL_KEY).expect("key");
    let key = key.display().to_string();

    for _ in 0..2 {
        // Each run's answer is then checked fact by fact (S038): its claims state no figure here.
        for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
            stub.script_chat(ChatScript::answer(reply));
        }
    }
    let r = harness(
        &["eval", "Demo", "--key", &key, "--runs", "2"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let out = &r.out;
    for words in [
        format!("Evaluating Demo against {key}: Who set the opening date?\n"),
        "The key has 4 rows; 3 can be scored. Not scored: 4 (locked.pdf: the project did not read it).\n".into(),
        "Run 1 of 2: asking...\n".into(),
        "Run 1 of 2: 2 of 3 sentences covered (2 of 3 rows), 2 claims, verified, 0 left out, 1 warning, ".into(),
        "  Not covered: 3 (09-steering-group-minutes.docx)\n  Names in the answer: 1 of 2; missing: Fen Whitlock\n".into(),
        "  Unsupported claims: 0 (0 left out by the verifier, 0 withdrawn when checked, 0 marked by the check as not stated); left open, their check not finished: 0; invented evidence: none\n".into(),
        "  Spent: 2 model calls in the run, 0 from the saved replies; ".into(),
        "Run 2 of 2: 2 of 3 sentences covered".into(),
        "Across 2 runs: sentences covered 2.0 of 3 on average (least 2, most 2, deviation 0.0); rows 2.0 of 3 (least 2, most 2, deviation 0.0); claims 2.0 (2 to 2); ".into(),
        "\nUnsupported claims 0.0 a run on average (0 to 0), 0.0 of them marked by the check; invented evidence 0.0 (0 to 0).\n".into(),
        format!(
            "\nModels: {}: qwen3.8:27b at {}; ",
            Role::Planner.words(),
            stub.url().trim_start_matches("http://")
        ),
        format!("The results are kept in {}", t.0.join("eval-log").display()),
        // Why each call went to a host, by step (S394): run 2 re-samples the roles under test.
        " answered from the cache. Asked because: ".into(),
        "re-sampled by an eval".into(),
    ] {
        assert!(out.contains(&words), "missing {words:?} in:\n{out}");
    }

    let r = harness(
        &["eval", "Demo", "--key", &key, "--runs", "1", "--json"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines = json_lines(&r.out);
    let kinds: Vec<&str> = lines.iter().filter_map(|l| l["kind"].as_str()).collect();
    assert_eq!(
        kinds,
        [
            "eval_start",
            "eval_run",
            "eval_summary",
            "eval_log",
            "cache_calls"
        ]
    );
    assert_eq!(lines[1]["covered"], 2);
    assert_eq!(lines[1]["scoreable"], 3);
    assert_eq!(lines[1]["rows"][2]["state"], "not_covered");
    assert_eq!(lines[1]["rows"][3]["state"], "file_not_read");
    assert_eq!(lines[2]["covered"]["mean"], 2.0);
    assert_eq!(lines[1]["sentences_covered"], 2);
    // What the run spent, and where its roles went (S092).
    // Asked again unchanged, every call is answered from the saved replies, their tokens counted as
    // cached: those the calls spent when they were made.
    let spent = &lines[1]["spent"];
    assert!(spent["calls"].as_u64().unwrap_or(0) >= 2, "{spent}");
    assert!(spent["tokens"].as_u64().unwrap_or(0) >= 2 * 42, "{spent}");
    assert_eq!(spent["cached"], spent["calls"], "{spent}");
    assert_eq!(spent["cached_tokens"], spent["tokens"], "{spent}");
    assert_eq!(lines[1]["all_calls"]["asked"], 0);
    assert_eq!(
        lines[1]["all_calls"]["answered"], 4,
        "the two claims' splits too"
    );
    // Nothing went to a host, so no call says why (S394).
    assert_eq!(lines[4]["misses"], serde_json::json!([]));
    assert_eq!(lines[1]["unsupported"], 0);
    assert_eq!(lines[1]["support_checked"], true);
    assert_eq!(lines[2]["support_unchecked"], 0);
    assert_eq!(lines[1]["invented"]["sources"], serde_json::json!([]));
    let planner = lines[1]["models"]
        .as_array()
        .and_then(|m| m.iter().find(|r| r["role"] == Role::Planner.words()))
        .expect("the planner's route");
    assert_eq!(planner["model"], "qwen3.8:27b");
    assert_eq!(
        planner["host"],
        stub.url().trim_start_matches("http://"),
        "{planner}"
    );
    for k in [
        "calls",
        "tokens",
        "cached_calls",
        "cached_tokens",
        "unsupported",
        "invented",
    ] {
        assert!(lines[2][k]["mean"].is_number(), "{k}: {}", lines[2]);
    }
    assert_eq!(lines[2]["models"], lines[1]["models"]);
    // The results kept as JSON in the data folder, each line as --json prints it (S092).
    let kept = lines[3]["path"].as_str().expect("the log's place");
    assert!(kept.starts_with(&t.0.join("eval-log").display().to_string()));
    assert!(
        kept.ends_with("-key-2.json"),
        "the day's first kept too: {kept}"
    );
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(kept).expect("the log")).expect("JSON");
    assert_eq!(log["key"], key.as_str());
    assert_eq!(log["set"], serde_json::Value::Null);
    let logged: Vec<&str> = log["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .filter_map(|l| l["kind"].as_str())
        .collect();
    assert_eq!(logged, ["eval_start", "eval_run", "eval_summary"]);
    assert_eq!(log["lines"][1]["spent"], lines[1]["spent"]);
}

/// S092: a key row whose file no folder of the project holds, or whose read file does not hold its quote,
/// is refused when the key is loaded, each named, before anything is asked.
#[test]
fn eval_refuses_a_key_row_nothing_in_the_folder_holds_naming_each() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-refused");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let key = t.0.join("refused.key.md");
    let md = EVAL_KEY
        .replace(
            "`09-steering-group-minutes.docx`",
            "`14-press-cuttings.pdf`",
        )
        .replace(
            "The exhibition opens to the public on Saturday 14 March 2026.",
            "The exhibition opens on a date nobody wrote.",
        );
    std::fs::write(&key, md).expect("key");
    let r = harness(
        &["eval", "Demo", "--key", &key.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert_eq!(
        r.err,
        format!(
            "The answer key {} has rows that nothing in the project's folders holds: row 2 (01-exhibition-plan.md: its text does not hold the quote); row 3 (14-press-cuttings.pdf: no folder of the project holds it).\nCorrect each row's file or quote to one the folder holds, then run the eval again.\n",
            key.display()
        )
    );
    assert!(r.out.is_empty(), "nothing asked: {}", r.out);
    assert!(!t.0.join("eval-log").exists(), "no result kept");
}

/// S092: a set is a folder of keys, each naming its project; every task runs, each with its summary, then
/// the set's, and the results are kept under the set's name.
#[test]
fn eval_runs_every_task_of_a_set_with_a_summary_for_each_and_the_set() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-set");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let set = t.0.join("opening-set");
    std::fs::create_dir_all(&set).expect("set");
    std::fs::write(
        set.join("a-who.key.md"),
        format!("## Project\n\nDemo\n\n{EVAL_KEY}"),
    )
    .expect("key");
    let second = "## Project\n\n`Demo`\n\n## Question\n\nWhen was the exhibition to open?\n\n\
## Supporting quotes\n\n| Sentence | File | Verbatim quote |\n| --- | --- | --- |\n\
| 1 | `01-exhibition-plan.md` | The exhibition opens to the public on Saturday 14 March 2026. |\n";
    std::fs::write(set.join("b-when.key.md"), second).expect("key");
    std::fs::write(set.join("notes.md"), "Not a key.").expect("notes");
    let when = r#"{"step":"final_answer","claims":[
  {"text":"The exhibition was to open on 14 March.","cites":["N2"]}],"caveats":[]}"#;
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    for reply in [PLAN, when, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &["eval", "--set", &set.display().to_string(), "--runs", "1"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let out = &r.out;
    for words in [
        format!(
            "Task 1 of 2 in the set opening-set. Evaluating Demo against {}: Who set the opening date?\n",
            set.join("a-who.key.md").display()
        ),
        format!(
            "Task 2 of 2 in the set opening-set. Evaluating Demo against {}: When was the exhibition to open?\n",
            set.join("b-when.key.md").display()
        ),
        "The set opening-set, 2 tasks over 2 runs: sentences covered 3.0 of 4 on average; unsupported claims 0.0 and invented evidence 0.0 a run, added over the tasks.\n".into(),
        "\n  a-who (Demo): sentences covered 2.0 of 3, unsupported 0.0, invented 0.0, ".into(),
        "\n  b-when (Demo): sentences covered 1.0 of 1, unsupported 0.0, invented 0.0, ".into(),
        format!("The results are kept in {}", t.0.join("eval-log").display()),
    ] {
        assert!(out.contains(&words), "missing {words:?} in:\n{out}");
    }
    assert_eq!(
        out.matches("\nAcross 1 run: ").count(),
        2,
        "a summary per task:\n{out}"
    );
    let kept = out
        .lines()
        .find_map(|l| l.strip_prefix("The results are kept in "))
        .and_then(|l| l.strip_suffix('.'))
        .expect("the log's place");
    assert!(kept.ends_with("-opening-set.json"), "{kept}");
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(kept).expect("the log")).expect("JSON");
    assert_eq!(log["set"], "opening-set");
    let summary = log["lines"]
        .as_array()
        .and_then(|l| l.iter().find(|l| l["kind"] == "eval_set_summary"))
        .expect("the set's summary");
    assert_eq!(summary["totals"]["tasks"], 2);
    assert_eq!(summary["totals"]["sentences"], 4);
    assert_eq!(summary["tasks"][1]["key"], "b-when");

    // A set's key must name its project; a set and a key cannot be asked at once.
    std::fs::write(
        set.join("c-none.key.md"),
        &second["## Project\n\n`Demo`\n\n".len()..],
    )
    .expect("key");
    let r = harness(
        &["eval", "--set", &set.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        format!(
            "The answer key {} names no project.\nName the project before --key, or add a '## Project' section to the key naming it.\n",
            set.join("c-none.key.md").display()
        )
    );
    // A set's rows nothing holds are refused, each named by its key, before any task is asked.
    std::fs::write(
        set.join("c-none.key.md"),
        second.replace("01-exhibition-plan.md", "16-missing.md"),
    )
    .expect("key");
    let r = harness(
        &["eval", "--set", &set.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(
        r.err,
        format!(
            "The keys of the set {} have a row that nothing in the project's folders holds: c-none.key.md row 1 (16-missing.md: no folder of the project holds it).\nCorrect each row's file or quote to one the folder holds, then run the eval again.\n",
            set.display()
        )
    );
    assert!(r.out.is_empty(), "{}", r.out);
    let r = harness(&["eval", "--set", "x", "--key", "y.md"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_USAGE, "{}", r.err);
    let empty = t.0.join("empty-set");
    std::fs::create_dir_all(&empty).expect("dir");
    let r = harness(
        &["eval", "--set", &empty.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(
        r.err,
        format!(
            "The set {} holds no answer keys.\nPut each task's key in the folder, in a file whose name ends .key.md.\n",
            empty.display()
        )
    );
}

/// S094: a key that is not a public sample is refused inside a git repository, in plain words and before
/// anything is asked; so is a set's, naming each such key, and a folder for answers inside one. Marked
/// public, the key runs there and its answers may be written there.
#[test]
fn eval_refuses_a_key_inside_a_repository_unless_it_is_marked_public() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-in-repo");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let repo = t.0.join("work");
    std::fs::create_dir_all(repo.join(".git")).expect("a repository");
    let real_repo = std::fs::canonicalize(&repo).expect("its real path");
    let set = repo.join("keys");
    std::fs::create_dir_all(&set).expect("keys");
    let key = set.join("opening.key.md");
    std::fs::write(&key, format!("## Project\n\nDemo\n\n{EVAL_KEY}")).expect("key");
    let next = "Keep a private key outside every repository. A public sample, with nothing private in it, carries the line `public: true` above its first section.\n";

    let r = harness(
        &["eval", "Demo", "--key", &key.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert_eq!(
        r.err,
        format!(
            "The answer key {} is inside the repository {}, where it could be committed, and is not marked public.\n{next}",
            key.display(),
            real_repo.display()
        )
    );
    assert!(r.out.is_empty(), "nothing asked: {}", r.out);
    assert!(!t.0.join("eval-log").exists(), "no result kept");

    // A set's keys not marked public are each named; marked both public and private, a key is private.
    std::fs::write(
        set.join("delay.key.md"),
        format!("public: true\n\n## Project\n\nDemo\n\n{EVAL_KEY}"),
    )
    .expect("key");
    std::fs::write(
        set.join("when.key.md"),
        format!("public: true\nprivate: true\n\n## Project\n\nDemo\n\n{EVAL_KEY}"),
    )
    .expect("key");
    let r = harness(
        &["eval", "--set", &set.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert_eq!(
        r.err,
        format!(
            "The set {} is inside the repository {}, where it could be committed, and its keys opening.key.md and when.key.md are not marked public.\n{next}",
            set.display(),
            real_repo.display()
        )
    );
    assert!(r.out.is_empty(), "nothing asked: {}", r.out);

    // Answers are not written inside a repository unless every key is public.
    let outside = t.0.join("outside.key.md");
    std::fs::write(&outside, EVAL_KEY).expect("key");
    let answers = repo.join("answers");
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &outside.display().to_string(),
            "--answers",
            &answers.display().to_string(),
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert_eq!(
        r.err,
        format!(
            "The folder for answers {} is inside the repository {}, where the answers could be committed.\nName a folder outside every repository for --answers; only a public sample's answers are written inside one.\n",
            answers.display(),
            real_repo.display()
        )
    );
    assert!(!answers.exists(), "nothing written");

    // A public sample runs from inside the repository, its answers written there.
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let public = set.join("delay.key.md").display().to_string();
    let r = harness(
        &[
            "eval",
            "--key",
            &public,
            "--runs",
            "1",
            "--answers",
            &answers.display().to_string(),
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.contains("Run 1 of 1: 2 of 3 sentences covered"),
        "{}",
        r.out
    );
    assert!(answers.join("run-1.txt").exists(), "{}", r.out);
}

/// S094: a key marked private, or a project kept Private, keeps the eval's log to its scores: no question,
/// quote, file or name, each task by its number in the set; the printed lines still name the set and
/// each task's place in it.
#[test]
fn eval_of_a_private_key_keeps_its_scores_and_no_question_or_quote_in_its_log() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-private");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let set = t.0.join("trial");
    std::fs::create_dir_all(&set).expect("set");
    let key = set.join("opening.key.md");
    std::fs::write(
        &key,
        format!("private: true\n\n## Project\n\nDemo\n\n{EVAL_KEY}"),
    )
    .expect("key");
    let words = [
        "Who set the opening date",
        "holds delegated authority",
        "opens to the public",
        "14 March",
        "Helen Okafor",
        "Fen Whitlock",
        "01-exhibition-plan",
        "09-steering-group-minutes",
        "locked.pdf",
        "opening",
        "Demo",
    ];
    let log_of = |out: &str| -> (String, serde_json::Value) {
        let kept = out
            .lines()
            .find_map(|l| l.strip_prefix("The results are kept in "))
            .and_then(|l| l.split_once(", their scores only"))
            .map(|(path, _)| path.to_string())
            .unwrap_or_else(|| panic!("the log's place, scores only:\n{out}"));
        let text = std::fs::read_to_string(&kept).expect("the log");
        let log = serde_json::from_str(&text).expect("JSON");
        (text, log)
    };

    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &["eval", "--set", &set.display().to_string(), "--runs", "1"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    for said in [
        format!(
            "Task 1 of 1 in the set trial. Evaluating Demo against {}: Who set the opening date?\n",
            key.display()
        ),
        "Run 1 of 1: 2 of 3 sentences covered".into(),
        ", their scores only, with no question, quote or name, since a key of the set is marked private.\n".into(),
    ] {
        assert!(r.out.contains(&said), "missing {said:?} in:\n{}", r.out);
    }
    let (text, log) = log_of(&r.out);
    for w in words {
        assert!(!text.contains(w), "{w:?} is in the private log:\n{text}");
    }
    assert_eq!(log["set"], "trial");
    assert_eq!(log["private"], true);
    let lines = log["lines"].as_array().expect("lines");
    let of = |kind: &str| {
        lines
            .iter()
            .find(|l| l["kind"] == kind)
            .unwrap_or_else(|| panic!("no {kind} in {text}"))
    };
    let start = of("eval_start");
    assert_eq!(
        (&start["task"], &start["tasks"], &start["key"]),
        (&1.into(), &1.into(), &"task 1".into())
    );
    assert_eq!(
        (&start["rows"], &start["scoreable"]),
        (&4.into(), &3.into())
    );
    let run = of("eval_run");
    assert_eq!(run["covered"], 2);
    assert_eq!(run["sentences_covered"], 2);
    assert_eq!(run["names_missing"], 1, "a list of names as its count");
    assert_eq!(run["rows"][3]["state"], "file_not_read");
    let planner = run["models"]
        .as_array()
        .and_then(|m| m.iter().find(|r| r["role"] == Role::Planner.words()))
        .expect("the planner's route");
    assert_eq!(planner["model"], "qwen3.8:27b");
    assert_eq!(of("eval_summary")["key"], "task 1");
    assert_eq!(of("eval_summary")["covered"]["mean"], 2.0);
    let summary = of("eval_set_summary");
    assert_eq!(summary["set"], "trial");
    assert_eq!(summary["tasks"][0]["key"], "task 1");
    assert_eq!(summary["totals"]["sentences"], 3);

    // Unmarked, the key of a project kept Private is scores only too, named by its name alone.
    let r = harness(&["project", "sharing", "Demo", "private"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let alone = t.0.join("opening.key.md");
    std::fs::write(&alone, EVAL_KEY).expect("key");
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &alone.display().to_string(),
            "--runs",
            "1",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.contains(", their scores only, with no question, quote or name, since the project Demo is Private.\n"),
        "{}",
        r.out
    );
    let (text, log) = log_of(&r.out);
    for w in words.iter().filter(|w| **w != "opening") {
        assert!(!text.contains(w), "{w:?} is in the private log:\n{text}");
    }
    assert_eq!(log["key"], "opening", "its name, never its path");
    assert_eq!(log["private"], true);
}

/// S094: a private key's run that fails keeps how it ended in one word in the log, never the failure's
/// sentence, which quotes the host's reply.
#[test]
fn a_private_keys_failed_run_keeps_no_words_of_the_hosts_reply_in_its_log() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-private-failed");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let key = t.0.join("opening.key.md");
    std::fs::write(
        &key,
        format!("private: true\n\n## Project\n\nDemo\n\n{EVAL_KEY}"),
    )
    .expect("key");
    // The host refuses the plan, its reply echoing the question and a quote.
    let said = "no room for Who set the opening date? Helen Okafor holds delegated authority";
    stub.script_chat(ChatScript::error(400, said));
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key.display().to_string(),
            "--runs",
            "1",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(r.out.contains("Run 1 of 1: no answer ("), "{}", r.out);
    let kept = r
        .out
        .lines()
        .find_map(|l| l.strip_prefix("The results are kept in "))
        .and_then(|l| l.split_once(", their scores only"))
        .map(|(path, _)| path.to_string())
        .unwrap_or_else(|| panic!("the log's place, scores only:\n{}", r.out));
    let text = std::fs::read_to_string(&kept).expect("the log");
    for w in [
        "no room",
        "Who set the opening date",
        "Helen Okafor",
        "delegated",
        "refused",
    ] {
        assert!(!text.contains(w), "{w:?} is in the private log:\n{text}");
    }
    let log: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let run = log["lines"]
        .as_array()
        .and_then(|l| l.iter().find(|l| l["kind"] == "eval_run"))
        .unwrap_or_else(|| panic!("no eval_run in {text}"));
    assert_eq!(run["ending"], "failed");
    assert_eq!(run["delivered"], false);
    assert!(run.get("outcome").is_none(), "{text}");
}

/// S092: a key row counts only when a supported claim carries it. A claim the support check marks as not
/// stated by its sources carries none, and a claim citing what the run was never shown is invented
/// evidence.
#[test]
fn eval_credits_no_row_to_a_claim_marked_not_stated_and_counts_a_source_never_shown() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-unsupported");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let key = t.0.join("key.md");
    std::fs::write(&key, EVAL_KEY).expect("key");
    let invented = r#"{"step":"final_answer","claims":[
  {"text":"Helen Okafor decided the opening date for £7,500.","cites":["E1"]},
  {"text":"The exhibition was to open on 14 March.","cites":["N2"]},
  {"text":"The lens was damaged.","cites":["ev_999"]}],"caveats":[]}"#;
    // The claim citing a passage never shown is left out after the repair round; the first claim, one
    // short sentence checked as the fact it is (S441), states a figure its passage does not hold, and
    // its correction fails, so it is marked; the checker judges the second stated.
    for reply in [PLAN, invented, invented, EVAL_STATED, "not a correction"] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key.display().to_string(),
            "--runs",
            "1",
            "--json",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let lines = json_lines(&r.out);
    let run = lines
        .iter()
        .find(|l| l["kind"] == "eval_run")
        .expect("the run");
    assert_eq!(run["left_out"], 1, "{run}");
    assert_eq!(run["invented"]["sources"], serde_json::json!(["ev_999"]));
    assert_eq!(run["not_stated"], 1, "{run}");
    assert_eq!(run["unsupported"], 2);
    assert_eq!(
        run["rows"][0]["state"], "not_covered",
        "the marked claim carries no row"
    );
    assert_eq!(run["rows"][1]["state"], "covered");
    assert_eq!(run["covered"], 1);
    let summary = lines
        .iter()
        .find(|l| l["kind"] == "eval_summary")
        .expect("the summary");
    // The source never shown, and the figure the first claim gives that is found nowhere.
    assert_eq!(run["invented"]["figures"], serde_json::json!(["£7,500"]));
    assert_eq!(summary["invented"]["mean"], 2.0);
    assert_eq!(summary["unsupported"]["mean"], 2.0);
}

/// S092: only a supported claim is credited, so a run whose support check did not run credits nothing,
/// and says so, in the run and in the summary.
#[test]
fn eval_credits_nothing_when_the_support_check_did_not_run() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-unchecked");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let key = t.0.join("key.md");
    std::fs::write(&key, EVAL_KEY).expect("key");
    let key = key.display().to_string();
    // The checker's split fails, so no claim is checked fact by fact.
    for reply in [PLAN, EVAL_ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    stub.script_chat(ChatScript::error(400, "the checker is down"));
    let r = harness(
        &["eval", "Demo", "--key", &key, "--runs", "1"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    for words in [
        "Run 1 of 1: 0 of 3 sentences covered (0 of 3 rows), 2 claims, verified, ",
        "  Support: Not checked fact by fact: the check failed (",
        "No claim counts as supported, so no row, key line or requirement is credited.\n",
        "\nThe support check did not run in 1 of 1 run, so nothing in it was credited.\n",
    ] {
        assert!(r.out.contains(words), "missing {words:?} in:\n{}", r.out);
    }

    // Asked again, the answer comes from the saved replies and the check fails again.
    stub.script_chat(ChatScript::error(400, "the checker is down"));
    let r = harness(
        &["eval", "Demo", "--key", &key, "--runs", "1", "--json"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let lines = json_lines(&r.out);
    let run = lines
        .iter()
        .find(|l| l["kind"] == "eval_run")
        .expect("the run");
    assert_eq!(run["support_checked"], false, "{run}");
    assert_eq!(run["covered"], 0, "the cited claims are not supported");
    assert_eq!(run["rows"][0]["state"], "not_covered");
    let summary = lines
        .iter()
        .find(|l| l["kind"] == "eval_summary")
        .expect("the summary");
    assert_eq!(summary["support_unchecked"], 1);
    assert_eq!(summary["covered"]["mean"], 0.0);
}

/// One claim of [`EVAL_ANSWER`]'s two, covering one row of [`EVAL_KEY`] where it covers two, naming what it
/// did not find: with the follow-up on, the run is sent to look for it (S035). And its split.
const EVAL_GAP: &str = r#"{"step":"final_answer","claims":[
  {"text":"The exhibition was to open on 14 March.","cites":["N2"]}],"caveats":[],
  "gaps":[{"part":1,"words":"who set the opening date."}]}"#;

/// The further pass's words to the writer (S240), sent only on a run that follows up what its answer named
/// missing.
const FOLLOW_UP_WORDS: &str = "What you named missing was looked for once more";

/// Scripts one run of [`EVAL_KEY`]'s question answered with both claims.
fn script_eval_run(stub: &StubServer) {
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
}

/// Scripts one run of [`EVAL_KEY`]'s question whose first answer, [`EVAL_GAP`], names what it did not find.
/// Asked with the follow-up on, the run is sent to look and answers again with both claims, one more call;
/// asked with it off, the first answer stands. The replies are the same up to where the lever acts, so a
/// difference between two arms is the lever's.
fn script_arm_run(stub: &StubServer, follow_up: bool) {
    let rest: &[&str] = if follow_up {
        &[EVAL_ANSWER, EVAL_STATED, EVAL_STATED]
    } else {
        &[EVAL_STATED]
    };
    for reply in [PLAN, EVAL_GAP].iter().chain(rest) {
        stub.script_chat(ChatScript::answer(reply));
    }
}

/// How many of the planner's prompts so far carried the follow-up's words.
fn follow_ups(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|r| r.path == "/api/chat" && r.json().to_string().contains(FOLLOW_UP_WORDS))
        .count()
}

/// S093: `--noise` asks a task twice on the same harness and keeps each measure's difference as its floor,
/// none when a run is no sample of it; `--pairs N --arm-b` asks arm A and arm B in turn, gives each arm's
/// mean and spread, and marks each difference within or beyond the floor, or says none is stored.
#[test]
fn eval_noise_keeps_a_floor_that_paired_runs_mark_each_difference_against() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-pairs");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    let key = keys.join("opening.key.md");
    std::fs::write(&key, EVAL_KEY).expect("key");
    let floor_file = t.0.join(format!(
        "eval-log/noise/{}/opening.json",
        eval::floor_set(&key)
    ));
    let key = key.display().to_string();

    // A run whose support check did not run is no sample of the harness, so no floor is kept.
    for reply in [PLAN, EVAL_ANSWER] {
        stub.script_chat(ChatScript::answer(reply));
    }
    stub.script_chat(ChatScript::error(400, "the checker is down"));
    script_eval_run(&stub);
    let r = harness(&["eval", "Demo", "--key", &key, "--noise"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.contains("\nIt was not kept: the support check did not run in run 1, so the two runs are not two samples of the harness.\n"),
        "{}",
        r.out
    );
    assert!(!floor_file.exists(), "no floor kept");

    // Paired runs with no floor stored say so, and mark nothing.
    script_arm_run(&stub, true);
    script_arm_run(&stub, false);
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--pairs",
            "1",
            "--arm-b",
            "follow-up=off",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    for words in [
        "Paired runs: arm A (follow-up on) against arm B (follow-up off), 1 run a task on each, asked in turn.\n",
        "Every run asks the planner and answerer, ",
        "Run 1 of 2, arm A: 2 of 3 sentences covered (2 of 3 rows)",
        "Run 2 of 2, arm B: 1 of 3 sentences covered (1 of 3 rows)",
        "Arm A, across 1 run: sentences covered 2.0 of 3",
        "Arm B, across 1 run: sentences covered 1.0 of 3",
        "Arm B (follow-up off) against arm A (follow-up on) on opening, no difference marked: no noise floor is stored for the task; run `harness eval --noise` over the task to measure it first:\n  sentences covered: A 2.0 (2.0 to 2.0), B 1.0 (1.0 to 1.0); difference -1.0\n  rows covered: A 2.0 (2.0 to 2.0), B 1.0 (1.0 to 1.0); difference -1.0\n",
    ] {
        assert!(r.out.contains(words), "missing {words:?} in:\n{}", r.out);
    }

    // Two runs of the same harness: the floor, kept against the key's file.
    script_eval_run(&stub);
    script_eval_run(&stub);
    let r = harness(&["eval", "Demo", "--key", &key, "--noise"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    for words in [
        "Run 1 of 2: 2 of 3 sentences covered".to_string(),
        "Run 2 of 2: 2 of 3 sentences covered".to_string(),
        "The noise floor of opening, how far two runs of the same harness came apart: sentences covered 0.0 (2.0 and 2.0); rows covered 0.0 (2.0 and 2.0); ".to_string(),
        "; unsupported claims 0.0 (0.0 and 0.0); claims left open, their check not finished 0.0 (0.0 and 0.0); invented evidence 0.0 (0.0 and 0.0).\n".to_string(),
        format!(
            "\nIt is kept in {}; paired runs of the task read it until its key changes.\n",
            floor_file.display()
        ),
    ] {
        assert!(r.out.contains(&words), "missing {words:?} in:\n{}", r.out);
    }
    let kept: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&floor_file).expect("the floor"))
            .expect("JSON");
    assert_eq!(
        kept["key_hash"],
        cc_app::working::stamp_of(EVAL_KEY.as_bytes())
    );
    assert_eq!(kept["floor"]["rows"], 0.0);
    assert_eq!(kept["runs"][1]["rows"], 2.0);
    assert_eq!(kept["arm"]["follow_up"], true);

    // Paired runs read it: the arms' difference in rows is beyond a floor of none, in unsupported claims
    // within it; each JSON line carries its arm, and each difference its mark. Each run is asked with its
    // arm's lever: arm A's runs follow up what their first answer named missing, arm B's do not.
    for follow_up in [true, false, true, false] {
        script_arm_run(&stub, follow_up);
    }
    let followed_before = follow_ups(&stub);
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--pairs",
            "2",
            "--arm-b",
            "follow-up=off",
            "--json",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let lines = json_lines(&r.out);
    let of = |kind: &str| -> Vec<&serde_json::Value> {
        lines.iter().filter(|l| l["kind"] == kind).collect()
    };
    let arms = of("eval_arms");
    assert_eq!(arms[0]["a"]["follow_up"], true);
    assert_eq!(arms[0]["b"]["follow_up"], false);
    assert_eq!(arms[0]["runs"], 2);
    let runs: Vec<(&str, u64)> = of("eval_run")
        .iter()
        .map(|l| {
            (
                l["arm"].as_str().unwrap_or("none"),
                l["covered"].as_u64().unwrap_or(9),
            )
        })
        .collect();
    assert_eq!(runs, [("A", 2), ("B", 1), ("A", 2), ("B", 1)]);
    assert_eq!(
        follow_ups(&stub) - followed_before,
        2,
        "arm A's two runs followed up, arm B's two did not"
    );
    let calls: Vec<u64> = of("eval_run")
        .iter()
        .map(|l| l["spent"]["calls"].as_u64().unwrap_or(0))
        .collect();
    assert_eq!(
        (calls[0], calls[2]),
        (calls[1] + 1, calls[3] + 1),
        "each arm A run asked once more than its arm B run: {calls:?}"
    );
    let summaries = of("eval_summary");
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0]["arm"], "A");
    assert_eq!(summaries[0]["covered"]["mean"], 2.0);
    assert_eq!(summaries[1]["arm"], "B");
    assert_eq!(summaries[1]["covered"]["mean"], 1.0);
    let pairs = of("eval_pairs");
    let pairs = pairs[0];
    let measured = kept["date"].as_str().expect("the floor's date");
    assert_eq!(pairs["floor"]["Ok"], measured);
    let measure = |name: &str| {
        pairs["compared"]
            .as_array()
            .and_then(|c| c.iter().find(|c| c["measure"] == name))
            .unwrap_or_else(|| panic!("{name} compared: {pairs}"))
    };
    let rows = measure("rows");
    assert_eq!(rows["a"]["mean"], 2.0);
    assert_eq!(rows["b"]["mean"], 1.0);
    assert_eq!(rows["difference"], -1.0);
    assert_eq!(rows["floor"], 0.0);
    assert_eq!(rows["mark"], "beyond");
    assert_eq!(measure("unsupported")["mark"], "within");
    assert!(pairs.get("floor_models").is_none(), "the same models");

    // The same question in words.
    for follow_up in [true, false, true, false] {
        script_arm_run(&stub, follow_up);
    }
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--pairs",
            "2",
            "--arm-b",
            "follow-up=off",
        ],
        &kc,
        Some(&t),
    );
    for words in [
        format!("Arm B (follow-up off) against arm A (follow-up on) on opening, each difference read against the noise floor measured on {measured}:\n"),
        "\n  rows covered: A 2.0 (2.0 to 2.0), B 1.0 (1.0 to 1.0); difference -1.0, beyond the floor of 0.0\n".into(),
        "\n  unsupported claims: A 0.0 (0.0 to 0.0), B 0.0 (0.0 to 0.0); difference +0.0, within the floor of 0.0".into(),
    ] {
        assert!(r.out.contains(&words), "missing {words:?} in:\n{}", r.out);
    }
}

/// S093: a floor that cannot be written is said and the set goes on; a key asked alone and as a task of its
/// set share one floor; paired runs say when the floor was measured on other models or with another arm,
/// mark nothing once the key has changed, and read no floor kept for another folder of the same name.
#[test]
fn a_floor_is_shared_by_a_key_and_its_set_and_said_when_it_does_not_fit() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-floor-fit");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let key_text = format!("## Project\n\nDemo\n\n{EVAL_KEY}");
    let noise = t.0.join("eval-log").join("noise");
    let pairs = |args: &[&str]| {
        script_arm_run(&stub, true);
        script_arm_run(&stub, false);
        let mut all = vec!["eval"];
        all.extend_from_slice(args);
        all.extend_from_slice(&["--pairs", "1", "--arm-b", "follow-up=off"]);
        let r = harness(&all, &kc, Some(&t));
        assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
        r.out
    };

    // A floor that cannot be written is said; the set's next task is still asked, and its results kept.
    let blocked = t.0.join("blocked");
    std::fs::create_dir_all(&blocked).expect("blocked");
    for task in ["a-who", "b-who"] {
        std::fs::write(blocked.join(format!("{task}.key.md")), &key_text).expect("key");
    }
    let in_the_way = noise.join(eval::floor_set(&blocked.join("a-who.key.md")));
    std::fs::create_dir_all(&noise).expect("noise");
    std::fs::write(&in_the_way, "a file where the floor's folder goes").expect("in the way");
    for _ in 0..4 {
        script_eval_run(&stub);
    }
    let r = harness(
        &["eval", "--set", &blocked.display().to_string(), "--noise"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    for task in ["a-who", "b-who"] {
        let words = format!(
            "\nIt was not kept: it could not be written to {} (",
            in_the_way.join(format!("{task}.json")).display()
        );
        assert!(r.out.contains(&words), "missing {words:?} in:\n{}", r.out);
    }
    assert!(
        r.out.contains("Task 2 of 2 in the set blocked.")
            && r.out.contains("\nThe results are kept in "),
        "{}",
        r.out
    );

    // A floor kept from the key asked alone is the one its set's paired runs read.
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    let key_file = keys.join("opening.key.md");
    std::fs::write(&key_file, &key_text).expect("key");
    let floor_file = noise.join(eval::floor_set(&key_file)).join("opening.json");
    let key = key_file.display().to_string();
    script_eval_run(&stub);
    script_eval_run(&stub);
    let r = harness(&["eval", "--key", &key, "--noise"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let text = std::fs::read_to_string(&floor_file).expect("the floor");
    let mut kept: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    let measured = kept["date"].as_str().expect("its date").to_string();
    let read_against = format!(
        "on opening, each difference read against the noise floor measured on {measured}:\n"
    );
    let out = pairs(&["--set", &keys.display().to_string()]);
    assert!(out.contains(&read_against), "{out}");
    assert!(!out.contains("\nThe floor was measured "), "{out}");

    // A floor measured on other models, or with another arm, is read and said so.
    kept["models"][0]["model"] = "another-model".into();
    kept["arm"]["follow_up"] = false.into();
    std::fs::write(&floor_file, kept.to_string()).expect("the floor");
    let out = pairs(&["--key", &key]);
    for words in [
        read_against.as_str(),
        "\nThe floor was measured on other models: ",
        "another-model",
        "\nThe floor was measured with follow-up off, not with arm A's follow-up on.",
    ] {
        assert!(out.contains(words), "missing {words:?} in:\n{out}");
    }

    // Another folder of the same name, holding the same key, has no floor of its own.
    let elsewhere = t.0.join("elsewhere").join("keys");
    std::fs::create_dir_all(&elsewhere).expect("elsewhere");
    std::fs::write(elsewhere.join("opening.key.md"), &key_text).expect("key");
    let out = pairs(&["--set", &elsewhere.display().to_string()]);
    assert!(
        out.contains("on opening, no difference marked: no noise floor is stored for the task; "),
        "{out}"
    );

    // Once the key's file changes, its floor is not read and nothing is marked.
    std::fs::write(&key_file, format!("{key_text}\n")).expect("changed");
    let out = pairs(&["--key", &key]);
    assert!(
        out.contains(&format!(
            "on opening, no difference marked: the key has changed since its noise floor was measured on {measured}; "
        )),
        "{out}"
    );
    assert!(!out.contains(" the floor of "), "{out}");
}

/// S097: a paired eval with levers off asks arm B's runs with them off: with the orientation off, arm B's
/// planner is not shown the Wiki's index that arm A's is; each arm's answer says which levers it had off; and
/// the arms are named by the levers set apart from their defaults.
#[test]
fn eval_pairs_with_a_lever_off_ask_arm_b_without_it() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-lever");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    let key = keys.join("opening.key.md");
    std::fs::write(&key, EVAL_KEY).expect("key");
    let key = key.display().to_string();
    let answers = t.0.join("answers");
    script_eval_run(&stub);
    script_eval_run(&stub);
    let before = stub.requests().len();
    let r = harness(
        &[
            "eval",
            // The replies scripted here are the usual path's: searched and looked up (S455).
            "--direct",
            "off",
            "Demo",
            "--key",
            &key,
            "--pairs",
            "1",
            "--arm-b",
            "orientation=off,rerank=off",
            "--answers",
            &answers.display().to_string(),
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    for words in [
        "Paired runs: arm A (follow-up on, direct off) against arm B (follow-up on, orientation off, rerank off, direct off), 1 run a task on each, asked in turn.\n",
        "Arm B (follow-up on, orientation off, rerank off, direct off) against arm A (follow-up on, direct off) on opening, ",
    ] {
        assert!(r.out.contains(words), "missing {words:?} in:\n{}", r.out);
    }
    // The orientation goes with a run's first prompt, before its plan: arm A's, never arm B's.
    let oriented: Vec<bool> = stub.requests()[before..]
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| {
            r.json()
                .to_string()
                .contains("What this project holds (orientation only")
        })
        .collect();
    assert!(oriented[0], "arm A's planner was oriented");
    assert_eq!(
        oriented.iter().filter(|o| **o).count(),
        1,
        "arm B's planner was not: {oriented:?}"
    );
    let read =
        |n: u32| std::fs::read_to_string(answers.join(format!("run-{n}.txt"))).expect("answer");
    assert!(
        !read(1).contains("Switched off for this run"),
        "{}",
        read(1)
    );
    assert!(
        read(2).contains(
            "Switched off for this run: the Wiki's index's orientation and System One's reordering of search."
        ),
        "{}",
        read(2)
    );
    // Said once: arm A's search was not reordered, with no System One, and says why; arm B's says only
    // that its reordering was switched off, and never that System One reordered it.
    assert!(read(1).contains("Search's own order: "), "{}", read(1));
    assert!(!read(2).contains("Search's own order"), "{}", read(2));
    assert!(!read(2).contains("reordered by System One"), "{}", read(2));
    assert_eq!(read(2).matches("reordering").count(), 1, "{}", read(2));
}

/// S054: `--orientation both` asks the task's runs with the Wiki's index and as many without, in turn, and
/// compares them: the scores, invented evidence and what each run cost, beside each other. Every run says
/// the orientation it had, or why it had none; and `both` takes no other pairing.
#[test]
fn eval_orientation_both_compares_runs_with_and_without_the_case_index() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-orientation");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    let key = keys.join("opening.key.md");
    std::fs::write(&key, EVAL_KEY).expect("key");
    let key = key.display().to_string();
    script_eval_run(&stub);
    script_eval_run(&stub);
    let before = stub.requests().len();
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--orientation",
            "both",
            "--runs",
            "1",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    for words in [
        "Paired runs: arm A (follow-up on) against arm B (follow-up on, orientation off), 1 run a task on each, asked in turn.\n",
        "Arm B (follow-up on, orientation off) against arm A (follow-up on) on opening, ",
        "\n  Oriented by the Wiki's index: ",
        "\n  No orientation: the Wiki's index's orientation was switched off for this run.",
        "\n  invented evidence: A 0.0 (0.0 to 0.0), B 0.0 (0.0 to 0.0); difference +0.0",
        "\n  model calls a run: A ",
        "\n  tokens a run: A ",
    ] {
        assert!(r.out.contains(words), "missing {words:?} in:\n{}", r.out);
    }
    assert!(
        !r.out.contains("invented evidence, as much as"),
        "{}",
        r.out
    );
    // Arm A's run is said oriented and arm B's not, each in its own run's lines.
    let run_b = r.out.find("Run 2 of 2, arm B").expect("arm B's run");
    let (a_lines, b_lines) = r.out.split_at(run_b);
    assert!(
        a_lines.contains("Oriented by the Wiki's index"),
        "{a_lines}"
    );
    assert!(b_lines.contains("No orientation: "), "{b_lines}");
    // Only arm A's planner was shown the Wiki's index.
    let oriented = stub.requests()[before..]
        .iter()
        .filter(|r| {
            r.path == "/api/chat"
                && r.json()
                    .to_string()
                    .contains("What this project holds (orientation only")
        })
        .count();
    assert_eq!(oriented, 1, "arm A's planner alone was oriented");
    // The log keeps each run's orientation and the arms' cost, in JSON as in words.
    let log = std::fs::read_dir(t.0.join("eval-log"))
        .expect("the eval log")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "json"))
        .expect("a log file");
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(log).expect("read")).expect("JSON");
    let lines = log["lines"].as_array().expect("lines");
    let runs: Vec<&serde_json::Value> = lines.iter().filter(|l| l["kind"] == "eval_run").collect();
    assert_eq!(runs[0]["oriented"]["had"], "given");
    assert_eq!(runs[1]["oriented"]["had"], "none");
    let pairs = lines
        .iter()
        .find(|l| l["kind"] == "eval_pairs")
        .expect("the pairs");
    let cost: Vec<&str> = pairs["cost"]
        .as_array()
        .expect("cost")
        .iter()
        .filter_map(|c| c["measure"].as_str())
        .collect();
    // The waits are compared beside the costs (S452).
    assert_eq!(
        cost,
        [
            "calls",
            "tokens",
            "chat_in",
            "write_in",
            "first_word",
            "seconds"
        ]
    );

    // `both` pairs the runs itself, so it takes no other pairing.
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--orientation",
            "both",
            "--pairs",
            "1",
            "--arm-b",
            "follow-up=off",
        ],
        &kc,
        Some(&t),
    );
    assert_ne!(r.code, EXIT_OK);
    assert!(
        r.err.contains("--orientation both pairs each task's runs with the Wiki's index against as many without it, so it cannot be given with --pairs."),
        "{}",
        r.err
    );
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--orientation",
            "both",
            "--noise",
        ],
        &kc,
        Some(&t),
    );
    assert!(r.err.contains("cannot be given with --noise"), "{}", r.err);

    // Off, every run is asked without it, and says why.
    script_eval_run(&stub);
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--orientation",
            "off",
            "--runs",
            "1",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.contains(
            "No orientation: the Wiki's index's orientation was switched off for this run."
        ),
        "{}",
        r.out
    );
}

/// S054: an arm that invented evidence is said to have, as it must invent none.
#[test]
fn paired_runs_say_an_arm_that_invented_evidence() {
    let spread = |x: f64| eval::spread(&[x]);
    let invented = eval::Compared {
        measure: "invented".into(),
        a: spread(0.0),
        b: spread(2.0),
        difference: 2.0,
        floor: None,
        mark: eval::Mark::NoFloor,
    };
    let line = Line::EvalPairs {
        key: "opening".into(),
        a: eval::Arm::default(),
        b: eval::Arm {
            orientation: false,
            ..eval::Arm::default()
        },
        compared: vec![invented],
        cost: eval::compare_cost(
            &[eval::Measures::from([
                ("calls".into(), 4.0),
                ("tokens".into(), 900.0),
            ])],
            &[eval::Measures::from([
                ("calls".into(), 3.0),
                ("tokens".into(), 600.0),
            ])],
            None,
        ),
        floor: Err("no noise floor is stored for the task".into()),
        floor_models: None,
        floor_arm: None,
    };
    let words = line.plain();
    assert!(
        words.contains("\nArm B invented evidence, as much as 2.0 in a run: it must be none."),
        "{words}"
    );
    assert!(!words.contains("Arm A invented"), "{words}");
    assert!(
        words.contains(
            "\n  model calls a run: A 4.0 (4.0 to 4.0), B 3.0 (3.0 to 3.0); difference -1.0"
        ),
        "{words}"
    );
    assert!(
        words.contains("\n  tokens a run: A 900.0 (900.0 to 900.0), B 600.0 (600.0 to 600.0); difference -300.0"),
        "{words}"
    );
}

/// The first pass's answer for the demo's first document (S046): the two things [`EXTRACTED`] holds.
const THINGS: &str = r#"{"entities":[
  {"type":"PERSON","name":"Helen Okafor","quote":"Helen Okafor"},
  {"type":"EVENT","name":"Exhibition opening","quote":"The exhibition opens to the public on Saturday 14 March 2026."}]}"#;
/// The second pass's: the link between them.
const LINKS: &str = r#"{"relations":[
  {"from":"Helen Okafor","type":"DECIDED","to":"Exhibition opening","reason":"She holds the authority to set the opening date.","quote":"holds delegated authority to set and change the opening date"}]}"#;

/// [`mapped_demo`] with every call of its map answered: each document extracted in one pass and
/// summarised, the folder's summary and its one chapter's digest written, so a later map of it asks
/// nothing.
fn wholly_mapped_demo(stub: &StubServer, t: &TempDir, kc: &MockKeychain) {
    script_probe(stub);
    assert_eq!(
        harness(&["host", "add", &stub.url()], kc, Some(t)).code,
        EXIT_OK
    );
    let folder = demo_in(t, "demo");
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf");
    std::fs::copy(
        samples.join("locked.pdf"),
        std::path::Path::new(&folder).join("locked.pdf"),
    )
    .expect("copy");
    assert_eq!(
        harness(
            &["project", "new", "Demo", "--folder", &folder],
            kc,
            Some(t)
        )
        .code,
        EXIT_OK
    );
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#,
        ));
    }
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    // And the digest of the one chapter its decision and event make (S052).
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"The director decided the new opening date [c1.2]."}"#,
    ));
    // And the overview of the wiki's front page, the one page with an overview the map gives (S053).
    stub.script_chat(ChatScript::answer(WIKI_OVERVIEW));
    let r = harness(&["map", "Demo"], kc, Some(t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out
            .contains("Extracted 13 parts: 2 things and 1 link added"),
        "{}",
        r.out
    );
    assert!(!r.out.contains("two passes"), "{}", r.out);
}

/// Scripts the demo read in two passes: its first document's things and the link between them, and
/// nothing in the other twelve, which have nothing to link and are asked once.
fn script_two_passes(stub: &StubServer) {
    stub.script_chat(ChatScript::answer(THINGS));
    stub.script_chat(ChatScript::answer(LINKS));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[]}"#));
    }
}

/// The extraction calls the stub took from `from` on, by the lists each one's schema holds: things and
/// links together in one pass, things alone and then links alone in two.
fn extraction_calls(stub: &StubServer, from: usize) -> (usize, usize, usize) {
    let lists: Vec<(bool, bool)> = stub.requests()[from..]
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| {
            let lists = &r.json()["format"]["properties"];
            (
                lists["entities"].is_object(),
                lists["relations"].is_object(),
            )
        })
        .collect();
    let count = |l: (bool, bool)| lists.iter().filter(|x| **x == l).count();
    (
        count((true, true)),
        count((true, false)),
        count((false, true)),
    )
}

/// S046: a project is switched to two passes with `harness project passes`, kept with it; its next map
/// says so and reads every document again, each part asked for its things and then for their links; an
/// eval before that map is refused, its documents not yet read as it is set; switched back, its map reads
/// it in one pass again, from the saved replies.
#[test]
fn a_project_switched_to_two_passes_is_read_again_by_its_next_map_which_says_so() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("passes");
    let kc = MockKeychain::new();
    wholly_mapped_demo(&stub, &t, &kc);

    let r = harness(&["project", "passes", "Demo", "one"], &kc, Some(&t));
    assert_eq!(r.out, "Demo is already read in one combined pass.\n");
    let r = harness(&["project", "passes", "Demo", "two"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "Demo is now read in two passes: each part is asked for its things, then for the links between them. The next map reads its documents again.\n"
    );
    let r = harness(&["project", "passes", "Demo", "two"], &kc, Some(&t));
    assert_eq!(
        r.out,
        "Demo is already read in two passes: each part is asked for its things, then for the links between them.\n"
    );
    let r = harness(&["project", "passes", "Demo", "three"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_USAGE, "{}", r.out);

    // Switched and not yet mapped again, its graph is one pass's still: an eval, which asks a project
    // as it is set, would score that as two passes', and is refused before anything is asked.
    let key = t.0.join("key.md");
    std::fs::write(&key, EVAL_KEY).expect("key");
    let before = stub.requests().len();
    let r = harness(
        &["eval", "Demo", "--key", &key.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert_eq!(
        r.err,
        "Demo is set to two passes, and 13 documents of it are still read the other way, so its answers would be scored as a reading it does not hold.\n\
         Read it as it is set with harness map Demo, then run the eval again.\n"
    );
    assert_eq!(stub.requests().len(), before, "nothing was asked");

    // Its map says how it reads, estimates two calls a part, and asks each pass under its own schema.
    script_two_passes(&stub);
    let before = stub.requests().len();
    let r = harness(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    for words in [
        "Reading in two passes: each part is asked for its things, then for the links between them (harness project passes Demo one goes back to one).\n",
        "Extraction: 13 documents to read, 26 model calls on qwen3.8:27b at ",
        "Extracted 13 parts: ",
    ] {
        assert!(r.out.contains(words), "missing {words:?} in:\n{}", r.out);
    }
    assert_eq!(
        extraction_calls(&stub, before),
        (0, 13, 1),
        "every part asked for its things, and the one that kept two for their link"
    );
    let r = harness(&["map", "Demo", "--json"], &kc, Some(&t));
    let est = json_lines(&r.out)
        .into_iter()
        .find(|l| l["kind"] == "extract_estimate")
        .expect("estimate");
    assert_eq!(
        est["calls"], 0,
        "read in two passes, nothing is left to read"
    );

    // Switched back: read again in one pass, every call answered from the saved replies.
    assert_eq!(
        harness(&["project", "passes", "Demo", "one"], &kc, Some(&t)).out,
        "Demo is now read in one combined pass. The next map reads its documents again.\n"
    );
    let before = stub.requests().len();
    let r = harness(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(!r.out.contains("two passes"), "{}", r.out);
    assert!(
        r.out
            .contains("Extraction: 13 documents to read, 13 model calls on "),
        "{}",
        r.out
    );
    assert!(r.out.contains("Extracted 13 parts: "), "{}", r.out);
    assert_eq!(extraction_calls(&stub, before), (0, 0, 0));
}

/// The overview a model writes for the demo's wiki front page (S053), citing the one passage shown.
const WIKI_OVERVIEW: &str =
    r#"{"overview":"The director decided the new opening date of the exhibition [e1]."}"#;

/// Writes [`EVAL_KEY`] as `keys/opening.key.md` under `t`, and gives its path.
fn opening_key(t: &TempDir) -> String {
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    let key = keys.join("opening.key.md");
    std::fs::write(&key, EVAL_KEY).expect("key");
    key.display().to_string()
}

/// `harness eval Demo --key <key> --pairs <pairs> --arm-b <levers>`, with any `more` options.
fn eval_pairs(
    kc: &MockKeychain,
    t: &TempDir,
    key: &str,
    pairs: &str,
    levers: &str,
    more: &[&str],
) -> Ran {
    let mut args = vec![
        "eval", "Demo", "--key", key, "--pairs", pairs, "--arm-b", levers,
    ];
    args.extend(more);
    harness(&args, kc, Some(t))
}

/// Where each of `words` is first said in `out`, which must be in the order given.
fn said_in_order(out: &str, words: &[&str]) {
    let said: Vec<usize> = words
        .iter()
        .map(|words| {
            out.find(words)
                .unwrap_or_else(|| panic!("missing {words:?} in:\n{out}"))
        })
        .collect();
    assert!(said.is_sorted(), "said in this order: {said:?}\n{out}");
}

/// The project's next map has nothing to read, and asks nothing: every document is read as it is set.
fn read_as_set(stub: &StubServer, kc: &MockKeychain, t: &TempDir) {
    let before = stub.requests().len();
    let r = harness(&["map", "Demo", "--json"], kc, Some(t));
    let est = json_lines(&r.out)
        .into_iter()
        .find(|l| l["kind"] == "extract_estimate")
        .expect("estimate");
    assert_eq!(est["calls"], 0, "{}", r.out);
    assert_eq!(extraction_calls(stub, before), (0, 0, 0));
}

/// S046: `--arm-b passes=two` pairs the one combined pass with two. Arm A's runs are asked first, over
/// the project as it is mapped; its documents are then read once in two passes for all of arm B's runs,
/// the reading's estimate and parts said as it goes; and once the results are said they are read as the
/// project is set again, from the saved replies. The project's setting is never changed. A reading is no
/// sample of the roles under test: asked again with the extractor marked fresh, both readings are
/// answered from the saved replies.
#[test]
fn eval_pairs_one_pass_with_two_reading_the_project_once_for_each_arm() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-passes");
    let kc = MockKeychain::new();
    wholly_mapped_demo(&stub, &t, &kc);
    let key = opening_key(&t);
    script_eval_run(&stub);
    script_eval_run(&stub);
    script_two_passes(&stub);
    script_eval_run(&stub);
    script_eval_run(&stub);
    let before = stub.requests().len();
    let r = eval_pairs(&kc, &t, &key, "2", "passes=two", &[]);
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    said_in_order(
        &r.out,
        &[
            "Paired runs: arm A (follow-up on) against arm B (follow-up on, passes two), 2 runs a task on each, arm A's asked first, then arm B's, the project read for each as the arm reads it.\n",
            "Run 1 of 4, arm A: 2 of 3 sentences covered",
            "Run 2 of 4, arm A: 2 of 3 sentences covered",
            "Arm B: reading the project in two passes: 13 documents, 26 model calls on qwen3.8:27b at ",
            "; a call made before is answered from the saved replies.\n  [1/1] ",
            "Arm B: the project is read in two passes: 13 parts read, 14 model calls asked and 0 answered from the saved replies.\n",
            "Run 3 of 4, arm B: 2 of 3 sentences covered",
            "Run 4 of 4, arm B: 2 of 3 sentences covered",
            "Arm B (follow-up on, passes two) against arm A (follow-up on) on opening, ",
            "Reading the project in one pass again, as it is set: 13 documents, 13 model calls on qwen3.8:27b at ",
            "The project is read in one pass again, as it is set: 13 parts read, 0 model calls asked and 13 answered from the saved replies.\n",
            "The results are kept in ",
        ],
    );
    // Arm A asks the project as it is mapped: nothing is read for it.
    assert!(!r.out.contains("Arm A: "), "{}", r.out);
    assert!(!r.out.contains("may differ"), "{}", r.out);
    assert_eq!(
        extraction_calls(&stub, before),
        (0, 13, 1),
        "read in two passes once, for both of arm B's runs; put back from the saved replies"
    );
    // Set as it was all along, and read so again.
    assert_eq!(
        harness(&["project", "passes", "Demo", "one"], &kc, Some(&t)).out,
        "Demo is already read in one combined pass.\n"
    );
    read_as_set(&stub, &kc, &t);

    // Again, the extractor among the roles asked again: neither reading is a new sample of it. The
    // lines say each reading and none of a part's progress, and the log keeps them.
    script_eval_run(&stub);
    script_eval_run(&stub);
    let before = stub.requests().len();
    let r = eval_pairs(
        &kc,
        &t,
        &key,
        "1",
        "passes=two",
        &["--fresh", "extractor,planner,part-reader,checker", "--json"],
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert_eq!(extraction_calls(&stub, before), (0, 0, 0));
    let lines = json_lines(&r.out);
    let read: Vec<&serde_json::Value> = lines.iter().filter(|l| l["kind"] == "eval_read").collect();
    assert_eq!(read.len(), 2, "{}", r.out);
    assert_eq!(
        (
            &read[0]["arm"],
            &read[0]["passes"],
            &read[0]["asked"],
            &read[0]["answered"]
        ),
        (
            &serde_json::json!("B"),
            &serde_json::json!("two"),
            &serde_json::json!(0),
            &serde_json::json!(14)
        )
    );
    assert!(read[1].get("arm").is_none(), "{}", read[1]);
    assert_eq!(
        (
            &read[1]["passes"],
            &read[1]["parts"],
            &read[1]["asked"],
            &read[1]["answered"]
        ),
        (
            &serde_json::json!("one"),
            &serde_json::json!(13),
            &serde_json::json!(0),
            &serde_json::json!(13)
        )
    );
    let reading = lines
        .iter()
        .find(|l| l["kind"] == "eval_reading")
        .expect("the reading's estimate");
    assert_eq!(
        (&reading["arm"], &reading["calls"]),
        (&serde_json::json!("B"), &serde_json::json!(26))
    );
    assert!(
        lines.iter().all(|l| l["kind"] != "extract_part"),
        "{}",
        r.out
    );
    let arms = lines
        .iter()
        .find(|l| l["kind"] == "eval_arms")
        .expect("the arms");
    assert!(
        arms["a"].get("passes").is_none(),
        "arm A reads it as it is set"
    );
    assert_eq!(arms["b"]["passes"], "two");
    read_as_set(&stub, &kc, &t);
}

/// S046: a reading whose calls are not all among the saved replies is asked of the host again, and one
/// put back so is a new reading, which the eval says; when it cannot be put back at all, the eval's
/// results are said and its log kept first, the eval then ends on that, an eval over the project is
/// refused until it is mapped, and its map reads it as set again.
#[test]
fn a_reading_not_among_the_saved_replies_is_asked_again_and_one_not_put_back_loses_no_result() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-passes-uncached");
    let kc = MockKeychain::new();
    wholly_mapped_demo(&stub, &t, &kc);
    let key = opening_key(&t);
    let script_one_pass = || {
        stub.script_chat(ChatScript::answer(EXTRACTED));
        for _ in 0..12 {
            stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
        }
    };

    // The saved replies are gone: the one pass is asked of the host again when it is put back.
    assert_eq!(harness(&["cache", "clear"], &kc, Some(&t)).code, EXIT_OK);
    script_eval_run(&stub);
    script_two_passes(&stub);
    script_eval_run(&stub);
    script_one_pass();
    let before = stub.requests().len();
    let r = eval_pairs(&kc, &t, &key, "1", "passes=two", &[]);
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    said_in_order(
        &r.out,
        &[
            "Run 2 of 2, arm B: 2 of 3 sentences covered",
            "Arm B (follow-up on, passes two) against arm A (follow-up on) on opening, ",
            "The project is read in one pass again, as it is set: 13 parts read, 13 model calls asked and 0 answered from the saved replies. Not every call of it was among the saved replies, so its graph is a new reading and may differ from the one it had before the eval.\n",
        ],
    );
    assert_eq!(extraction_calls(&stub, before), (13, 13, 1));
    read_as_set(&stub, &kc, &t);

    // Gone again, and the host has no answer left once arm B's run is asked: nothing of the eval is
    // lost, and it ends on the reading that was not put back.
    assert_eq!(harness(&["cache", "clear"], &kc, Some(&t)).code, EXIT_OK);
    script_eval_run(&stub);
    script_two_passes(&stub);
    script_eval_run(&stub);
    let r = eval_pairs(&kc, &t, &key, "1", "passes=two", &[]);
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    said_in_order(
        &r.out,
        &[
            "Run 1 of 2, arm A: 2 of 3 sentences covered",
            "Run 2 of 2, arm B: 2 of 3 sentences covered",
            "Arm A, across 1 run: sentences covered 2.0 of 3",
            "Arm B, across 1 run: sentences covered 2.0 of 3",
            "Arm B (follow-up on, passes two) against arm A (follow-up on) on opening, ",
            "Reading the project in one pass again, as it is set: 13 documents, 13 model calls on ",
            "The results are kept in ",
        ],
    );
    assert!(
        r.err.starts_with(
            "Demo could not be read in one pass again, as it is set (none of its 13 parts could be read: "
        ),
        "{}",
        r.err
    );
    assert!(
        r.err.ends_with(
            "), so documents of it are still read as arm B read them.\n\
             Check the model hosts with harness host list, then read it as it is set with harness map Demo. The eval changed no setting of Demo.\n"
        ),
        "{}",
        r.err
    );

    // Still set to one pass, and read in two: an eval over it is refused, and its map reads it back.
    assert_eq!(
        harness(&["project", "passes", "Demo", "one"], &kc, Some(&t)).out,
        "Demo is already read in one combined pass.\n"
    );
    let before = stub.requests().len();
    let r = harness(&["eval", "Demo", "--key", &key], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert_eq!(
        r.err,
        "Demo is set to one pass, and 13 documents of it are still read the other way, so its answers would be scored as a reading it does not hold.\n\
         Read it as it is set with harness map Demo, then run the eval again.\n"
    );
    assert_eq!(stub.requests().len(), before, "nothing was asked");
    script_one_pass();
    let r = harness(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(!r.out.contains("two passes"), "{}", r.out);
    assert!(r.out.contains("Extracted 13 parts: "), "{}", r.out);
    read_as_set(&stub, &kc, &t);
}

/// S046: an arm whose reading of the project cannot be made stops the eval in plain words, the arm not
/// asked; and an eval that ends early once an arm has read the project otherwise reads it as it is set
/// again before it ends. The project's setting is never changed.
#[test]
fn eval_stops_when_an_arm_cannot_read_the_project_and_one_ended_early_reads_it_as_set_again() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-passes-unread");
    let kc = MockKeychain::new();
    wholly_mapped_demo(&stub, &t, &kc);
    let key = opening_key(&t);
    // Arm A's run is answered; the host then has no answer for any part read in two passes.
    script_eval_run(&stub);
    let r = eval_pairs(&kc, &t, &key, "1", "passes=two", &[]);
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert!(
        r.out
            .contains("Run 1 of 2, arm A: 2 of 3 sentences covered"),
        "{}",
        r.out
    );
    assert!(
        r.out
            .contains("Arm B: reading the project in two passes: 13 documents, 26 model calls on "),
        "{}",
        r.out
    );
    assert!(!r.out.contains("Run 2 of 2, arm B"), "{}", r.out);
    assert!(
        r.err.starts_with(
            "Demo could not be read in two passes for arm B (none of its 13 parts could be read: "
        ),
        "{}",
        r.err
    );
    assert!(
        r.err.ends_with(
            "), so arm B was not asked.\n\
             Check the model hosts with harness host list, then run the eval again. The eval changed no setting of Demo.\n"
        ),
        "{}",
        r.err
    );
    // Set as it was, and still read so: what one pass wrote stands, and its next map asks nothing.
    assert_eq!(
        harness(&["project", "passes", "Demo", "one"], &kc, Some(&t)).out,
        "Demo is already read in one combined pass.\n"
    );
    read_as_set(&stub, &kc, &t);

    // Arm B's run cannot keep its answer, so the eval ends there, the project read in two passes: it
    // is read in one again, from the saved replies, before the eval ends on what stopped it.
    let answers = t.0.join("answers");
    std::fs::create_dir_all(answers.join("run-2.txt")).expect("a folder where run 2's answer goes");
    script_eval_run(&stub);
    script_two_passes(&stub);
    script_eval_run(&stub);
    let r = eval_pairs(
        &kc,
        &t,
        &key,
        "1",
        "passes=two",
        &["--answers", &answers.display().to_string()],
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert!(r.err.contains("run-2.txt"), "{}", r.err);
    said_in_order(
        &r.out,
        &[
            "Run 1 of 2, arm A: 2 of 3 sentences covered",
            "Arm B: the project is read in two passes: 13 parts read, 14 model calls asked and 0 answered from the saved replies.\n",
            "The project is read in one pass again, as it is set: 13 parts read, 0 model calls asked and 13 answered from the saved replies.\n",
        ],
    );
    assert!(!r.out.contains("Run 2 of 2, arm B: 2 of 3"), "{}", r.out);
    read_as_set(&stub, &kc, &t);
}

/// S046: a project kept on two passes is evaluated as it is read, by every kind of eval, which says so;
/// `--arm-b passes=one` pairs it with the one pass, reading it in one for arm B and in two again at the
/// end; and an arm B that names only the way it is read already is refused.
#[test]
fn a_project_read_in_two_passes_is_asked_as_it_is_read_and_paired_with_one_pass() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-two-passes");
    let kc = MockKeychain::new();
    wholly_mapped_demo(&stub, &t, &kc);
    let key = opening_key(&t);
    assert_eq!(
        harness(&["project", "passes", "Demo", "two"], &kc, Some(&t)).code,
        EXIT_OK
    );
    script_two_passes(&stub);
    let r = harness(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);

    // A plain eval asks it as it is read, and says how that is.
    script_eval_run(&stub);
    let before = stub.requests().len();
    let r = harness(&["eval", "Demo", "--key", &key], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    said_in_order(
        &r.out,
        &[
            "Demo is read in two passes, and is asked as it is read.\n",
            "2 of 3 sentences covered",
        ],
    );
    assert_eq!(extraction_calls(&stub, before), (0, 0, 0));
    // So does a pairing of another lever, in turn as ever.
    script_eval_run(&stub);
    script_eval_run(&stub);
    let r = eval_pairs(&kc, &t, &key, "1", "rerank=off", &[]);
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    said_in_order(
        &r.out,
        &[
            "1 run a task on each, asked in turn.\n",
            "Demo is read in two passes, and is asked as it is read.\n",
            "Run 2 of 2, arm B: ",
        ],
    );

    // Arm B set to the way it is read already, and to nothing else, is arm A again.
    let before = stub.requests().len();
    let r = eval_pairs(&kc, &t, &key, "1", "passes=two", &[]);
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert_eq!(
        r.err,
        "Demo is read in two passes already, so arm B, which sets nothing else apart, would be arm A again.\n\
         Pair it with the other reading, --arm-b passes=one, or set another lever apart as well.\n"
    );
    assert_eq!(stub.requests().len(), before, "nothing was asked");

    // Paired with one pass: arm A is the project as it is read, arm B the one pass, and it is read in
    // two again at the end, each reading from the saved replies.
    script_eval_run(&stub);
    script_eval_run(&stub);
    let before = stub.requests().len();
    let r = eval_pairs(&kc, &t, &key, "1", "passes=one", &[]);
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    said_in_order(
        &r.out,
        &[
            "Paired runs: arm A (follow-up on) against arm B (follow-up on, passes one), 1 run a task on each, arm A's asked first, then arm B's, the project read for each as the arm reads it.\n",
            "Run 1 of 2, arm A: 2 of 3 sentences covered",
            "Arm B: the project is read in one pass: 13 parts read, 0 model calls asked and 13 answered from the saved replies.\n",
            "Run 2 of 2, arm B: 2 of 3 sentences covered",
            "Arm B (follow-up on, passes one) against arm A (follow-up on) on opening, ",
            "The project is read in two passes again, as it is set: 13 parts read, 0 model calls asked and 14 answered from the saved replies.\n",
        ],
    );
    assert_eq!(extraction_calls(&stub, before), (0, 0, 0));
    assert_eq!(
        harness(&["project", "passes", "Demo", "two"], &kc, Some(&t)).out,
        "Demo is already read in two passes: each part is asked for its things, then for the links between them.\n"
    );
    read_as_set(&stub, &kc, &t);
}

/// How many calls so far asked the reviewer (S099).
fn reviews(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|r| {
            r.path == "/api/chat"
                && r.json()["messages"][0]["content"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("You review one answered question"))
        })
        .count()
}

const LESSON_CUE: &str = "a question about who decided something";
const LESSON_RULE: &str =
    "look the person up in the map before reading, because the link carries the decision";

/// S099: `harness ask` reviews a delivered run only with `--lessons on`, after the answer is said, and
/// says what the review came to: a lesson kept in `cue · lesson · evidence · confidence` form, none, or a
/// lesson refused with why. Without the option no review is asked.
#[test]
fn ask_reviews_the_run_only_with_lessons_on_and_says_what_the_review_came_to() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("ask-lessons");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);

    // A later question's run: the same answer's claims are split from the saved reply, so that call is
    // not asked again.
    let script_again = || {
        for reply in [PLAN, EVAL_ANSWER] {
            stub.script_chat(ChatScript::answer(reply));
        }
    };

    // On: the run, then its review, which cites the run's first step.
    script_eval_run(&stub);
    stub.script_chat(ChatScript::answer(
        &serde_json::json!({"entry": "lesson", "cue": LESSON_CUE, "lesson": LESSON_RULE,
            "evidence": ["w1"], "confidence": "medium"})
        .to_string(),
    ));
    let r = harness(
        &[
            "ask",
            "Demo",
            "Who set the opening date?",
            "--lessons",
            "on",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert_eq!(reviews(&stub), 1);
    // The run read the project's documents, so its lesson is kept in quarantine (S100).
    const KEPT: &str = "The review kept a lesson in quarantine, learned with a project document in view; it steers no run until you review it: ";
    let kept = r
        .out
        .lines()
        .find(|l| l.starts_with(KEPT))
        .unwrap_or_else(|| panic!("the review is said:\n{}", r.out));
    assert!(
        kept.starts_with(&format!("{KEPT}{LESSON_CUE} · {LESSON_RULE} · w1 of ask-"))
            && kept.ends_with(" · medium"),
        "{kept}"
    );
    let answer_at = r.out.find("Helen Okafor decided the opening date.");
    assert!(
        answer_at.is_some() && answer_at < r.out.find(KEPT),
        "the answer is said before its review:\n{}",
        r.out
    );

    // Off, the default: the same kind of run, and no review is asked or said.
    script_again();
    let r = harness(
        &["ask", "Demo", "Who decided when it would open?"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert_eq!(reviews(&stub), 1, "no review without --lessons on");
    assert!(!r.out.contains("review"), "{}", r.out);

    // On again, for scripts: the review answers none, the default, and its line says so. The run's plan
    // was not given the lesson in quarantine, and its reviewer was told of it and not shown it (S100).
    script_again();
    stub.script_chat(ChatScript::answer(r#"{"entry":"none"}"#));
    let r = harness(
        &[
            "ask",
            "Demo",
            "And who could change the opening date?",
            "--lessons",
            "on",
            "--json",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert_eq!(reviews(&stub), 2);
    let lines = json_lines(&r.out);
    let said: Vec<&serde_json::Value> = lines.iter().filter(|l| l["kind"] == "reviewed").collect();
    assert_eq!(said.len(), 1, "{}", r.out);
    assert_eq!(said[0]["state"], "none");
    assert_eq!(said[0]["words"], "The review kept no lesson.");
    let asked = stub.requests().last().expect("the review's call").json();
    assert!(
        asked["messages"][1]["content"]
            .as_str()
            .expect("prompt")
            .contains("(1 more waits for the person's review and is not shown.)\n"),
        "{asked}"
    );
    assert!(
        stub.requests()
            .iter()
            .filter(|q| q.path == "/api/chat")
            .all(|q| !q.json()["messages"].to_string().contains(LESSON_RULE)),
        "no run and no review was shown the quarantined lesson"
    );

    // A lesson citing a step the run did not take is refused, and the answer stands.
    script_again();
    stub.script_chat(ChatScript::answer(
        &serde_json::json!({"entry": "lesson", "cue": LESSON_CUE,
            "lesson": "plan the lookups before reading, because it saves a round",
            "evidence": ["w1"], "confidence": "low"})
        .to_string(),
    ));
    let r = harness(
        &[
            "ask",
            "Demo",
            "Whose was the opening date to set?",
            "--lessons",
            "on",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.contains(
            "The review's lesson was refused: it cites w1, which this run did not take.\n"
        ),
        "{}",
        r.out
    );
    assert_eq!(
        harness(&["ask", "Demo", "x", "--lessons", "maybe"], &kc, Some(&t)).code,
        EXIT_USAGE
    );
}

/// S099: lessons pair as any lever does, off on arm A unless `--lessons on` sets them: with
/// `--arm-b lessons=on` only arm B's delivered run is reviewed.
#[test]
fn eval_pairs_lessons_on_against_off_and_reviews_only_the_arm_with_them_on() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-lessons");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    let key = keys.join("opening.key.md");
    std::fs::write(&key, EVAL_KEY).expect("key");
    let key = key.display().to_string();
    // Arm A's run, then arm B's and its review.
    script_eval_run(&stub);
    script_eval_run(&stub);
    stub.script_chat(ChatScript::answer(r#"{"entry":"none"}"#));
    let before = stub.requests().len();
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--pairs",
            "1",
            "--arm-b",
            "lessons=on",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.contains(
            "Paired runs: arm A (follow-up on) against arm B (follow-up on, lessons on), 1 run a task on each, asked in turn.\n"
        ),
        "{}",
        r.out
    );
    assert_eq!(reviews(&stub), 1, "arm B's run alone is reviewed");
    assert_eq!(
        r.out.matches("The review kept no lesson.").count(),
        1,
        "{}",
        r.out
    );
    // The review is the last call: it came after arm B's run, the second.
    let chats: Vec<bool> = stub.requests()[before..]
        .iter()
        .filter(|r| r.path == "/api/chat")
        .map(|r| {
            r.json()["messages"][0]["content"]
                .as_str()
                .is_some_and(|s| s.starts_with("You review one answered question"))
        })
        .collect();
    assert_eq!(
        chats.iter().rposition(|review| *review),
        Some(chats.len() - 1)
    );
    // The eval's log keeps what the review came to, in a word and in its sentence, after arm B's run.
    let reviewed_in = |lines: &[serde_json::Value]| -> Vec<serde_json::Value> {
        lines
            .iter()
            .filter(|l| l["kind"] == "reviewed")
            .cloned()
            .collect()
    };
    let kept = r
        .out
        .lines()
        .find_map(|l| l.strip_prefix("The results are kept in "))
        .and_then(|l| l.split_once(".json"))
        .map(|(path, _)| format!("{path}.json"))
        .unwrap_or_else(|| panic!("the log's place:\n{}", r.out));
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(kept).expect("the log")).expect("JSON");
    let said = reviewed_in(log["lines"].as_array().expect("lines"));
    assert_eq!(
        said,
        [serde_json::json!({"kind": "reviewed", "state": "none",
            "words": "The review kept no lesson."})]
    );
    // A private eval's log keeps the word and not the sentence, which may carry a lesson's words.
    let mut scores = said[0].clone();
    crate::eval::scores_only(&mut scores, 1);
    assert_eq!(
        scores,
        serde_json::json!({"kind": "reviewed", "state": "none"})
    );

    // With --json the review's line is printed and kept as in words: both arms' runs are asked again,
    // arm B's is reviewed, and this review's lesson is refused.
    script_eval_run(&stub);
    script_eval_run(&stub);
    stub.script_chat(ChatScript::answer(
        &serde_json::json!({"entry": "lesson", "cue": LESSON_CUE, "lesson": LESSON_RULE,
            "evidence": [], "confidence": "low"})
        .to_string(),
    ));
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--pairs",
            "1",
            "--arm-b",
            "lessons=on",
            "--json",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert_eq!(
        reviews(&stub),
        2,
        "arm B's run alone is reviewed: {}",
        r.out
    );
    let lines = json_lines(&r.out);
    let said = reviewed_in(&lines);
    assert_eq!(said.len(), 1, "{}", r.out);
    assert_eq!(said[0]["state"], "refused");
    assert_eq!(
        said[0]["words"],
        "The review's lesson was refused: it cites no step; a lesson that cites no step is not kept."
    );
    let kept = lines
        .iter()
        .find(|l| l["kind"] == "eval_log")
        .and_then(|l| l["path"].as_str())
        .expect("the log's place");
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(kept).expect("the log")).expect("JSON");
    assert_eq!(reviewed_in(log["lines"].as_array().expect("lines")), said);
    // The line is said once arm B's answer is in hand: after arm A's run, and before arm B's scores.
    let kinds: Vec<&str> = lines.iter().filter_map(|l| l["kind"].as_str()).collect();
    let runs: Vec<usize> = kinds
        .iter()
        .enumerate()
        .filter(|(_, k)| **k == "eval_run")
        .map(|(i, _)| i)
        .collect();
    let at = kinds.iter().position(|k| *k == "reviewed").expect("said");
    assert_eq!(runs.len(), 2, "{kinds:?}");
    assert!(runs[0] < at && at < runs[1], "{kinds:?}");

    // `--lessons on` sets arm A's lever: arm B then sets nothing apart from it.
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            &key,
            "--lessons",
            "on",
            "--pairs",
            "1",
            "--arm-b",
            "lessons=on",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert!(
        r.err.starts_with(
            "Arm B sets nothing apart from arm A (follow-up on, lessons on), so there is nothing to pair.\n"
        ),
        "{}",
        r.err
    );
    assert_eq!(reviews(&stub), 2, "nothing more was asked");
}

/// S093: arm B must set something apart from arm A; a lever not known, paired runs without arm B, and noise
/// runs with a count of their own are refused before anything is asked.
#[test]
fn paired_runs_refuse_an_arm_b_that_changes_nothing_or_names_no_lever() {
    let (t, kc, _) = fixture("eval-arms");
    let r = harness(
        &[
            "eval",
            "Demo",
            "--key",
            "k.md",
            "--pairs",
            "2",
            "--arm-b",
            "follow-up=on",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert_eq!(
        r.err,
        "Arm B sets nothing apart from arm A (follow-up on), so there is nothing to pair.\n\
         Set a lever to another value with --arm-b, such as --arm-b follow-up=off; to measure how much the same harness varies, use --noise.\n"
    );
    // S097: a lever not known names those there are; one not built yet, what it waits on; routing that
    // acts, why not.
    for (lever, words) in [
        (
            "depth=off",
            "no lever is called `depth`; the levers are orientation, summaries, meaning, follow-up, after-parts, at-once, material, route, rerank, read-whole, pre-check, correction-thinking, passes, lessons",
        ),
        // S099: lessons are a lever, on or off.
        ("lessons=maybe", "lessons is on or off, not `maybe`"),
        (
            "seed-skills=off",
            "seed-skills cannot be switched yet: a module's seed skills are not built yet (E16, modules and angles)",
        ),
        (
            "chapters=off",
            "chapters cannot be switched yet: a map writes chapters and their digests (S052), but no run reads a chapter's text yet: a run meets them only in the Wiki's index, which orientation switches",
        ),
        (
            "targeted-reading=on",
            "no lever is called `targeted-reading`; the levers are orientation, summaries, meaning, follow-up, after-parts, at-once, material, route, rerank, read-whole, pre-check, correction-thinking, passes, lessons",
        ),
        (
            "native-tools=on",
            "native-tools cannot be switched yet: runs make no native tool calls yet",
        ),
        ("rerank=sideways", "rerank is on or off, not `sideways`"),
    ] {
        let r = harness(
            &[
                "eval", "Demo", "--key", "k.md", "--pairs", "2", "--arm-b", lever,
            ],
            &kc,
            Some(&t),
        );
        assert_eq!(r.code, EXIT_USAGE, "{lever}");
        assert!(r.err.contains(words), "{lever}: {}", r.err);
    }
    // The help names the levers that wait, and none that is no lever.
    let help = harness(&["eval", "--help"], &kc, None);
    assert_eq!(help.code, EXIT_OK);
    assert!(
        help.out
            .contains("Chapters, seed skills and native tool calls are refused"),
        "{}",
        help.out
    );
    assert!(!help.out.contains("targeted"), "{}", help.out);
    for args in [
        &["eval", "Demo", "--key", "k.md", "--pairs", "2"][..],
        &["eval", "Demo", "--key", "k.md", "--arm-b", "follow-up=off"][..],
        &["eval", "Demo", "--key", "k.md", "--noise", "--runs", "3"][..],
        &[
            "eval",
            "Demo",
            "--key",
            "k.md",
            "--noise",
            "--pairs",
            "2",
            "--arm-b",
            "follow-up=off",
        ][..],
    ] {
        let r = harness(args, &kc, Some(&t));
        assert_eq!(r.code, EXIT_USAGE, "{args:?}: {}", r.err);
    }
}

/// S092: a requirement scores only when a supported claim answers it; any claim and a cited claim are said
/// beneath that score.
#[test]
fn a_requirement_scores_only_when_a_supported_claim_answers_it() {
    let req = |n: &str| eval::Requirement {
        n: n.into(),
        text: format!("Requirement {n}."),
        file: "terms.md".into(),
        quote: String::new(),
        limit: None,
    };
    let cand = |text: &str, cited, supported| eval::Candidate {
        text: text.into(),
        cited,
        supported,
    };
    let requirements = [req("1"), req("2"), req("3")];
    let yes = vec![vec![0.9, 0.0], vec![0.0, 0.8], vec![0.0, 0.0]];
    let checked = [
        cand("A supported claim.", true, Some(true)),
        cand("A claim marked not stated.", true, Some(false)),
    ];
    let r = eval::score_requirements("m".into(), &requirements, &checked, &yes, None);
    assert_eq!(
        requirements_words(&Some(Ok(r))),
        "\n  Requirements answered by a supported claim: 1 of 3; by any claim 2 (2 fully), cited 2, committed not checked; not answered: 3"
    );
    let unchecked = [
        cand("A cited claim.", true, None),
        cand("Another.", true, None),
    ];
    let r = eval::score_requirements("m".into(), &requirements, &unchecked, &yes, None);
    assert!(
        requirements_words(&Some(Ok(r))).starts_with(
            "\n  Requirements answered by a supported claim: none of 3, the support check not having run; by any claim 2"
        )
    );
}

#[test]
fn eval_refuses_a_key_it_cannot_read_in_plain_words() {
    let t = TempDir::new("evalkey");
    let kc = MockKeychain::new();
    let folder = demo_folder();
    assert_eq!(
        harness(
            &["project", "new", "Demo", "--folder", &folder],
            &kc,
            Some(&t)
        )
        .code,
        EXIT_OK
    );
    let gone = t.0.join("gone.md");
    let r = harness(
        &["eval", "Demo", "--key", &gone.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.starts_with(&format!(
            "The answer key {} could not be read (",
            gone.display()
        )),
        "{}",
        r.err
    );
    let bad = t.0.join("bad.md");
    std::fs::write(&bad, "# Not a key\n").expect("file");
    let r = harness(
        &["eval", "Demo", "--key", &bad.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(
        r.err,
        format!(
            "The answer key {} has no '## Question' section with a question.\nSee `harness eval --help` for the key's format.\n",
            bad.display()
        )
    );
}

#[test]
fn a_host_not_trusted_with_private_projects_is_refused_with_the_command_that_trusts_it() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    script_probe(&stub);
    let t = TempDir::new("trust");
    let kc = MockKeychain::new();
    let id = format!("127-0-0-1-{}", stub.host_port().port);
    let r = harness(&["host", "add", &stub.url()], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let folder = demo_folder();
    // A Private project: only hosts trusted with Private may read it (a Shared one may use this host).
    let r = harness(
        &["project", "new", "Demo", "--folder", &folder, "--private"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);

    let r = harness(&["host", "trust", &id, "--off"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!("{id} is no longer trusted with Private projects: they will not be sent to it.\n")
    );
    let r = harness(&["host", "list"], &kc, Some(&t));
    assert!(
        r.out.contains(&format!(
            "\n  not trusted with Private projects: `harness host trust {id}` to use it with them\n"
        )),
        "{}",
        r.out
    );
    let r = harness(&["host", "list", "--json"], &kc, Some(&t));
    assert_eq!(json_lines(&r.out)[0]["trusted_for_private"], false);

    let r = harness(&["ask", "Demo", "Who decided?"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err
            .contains("No model host is trusted with Private projects. qwen3.8:27b on "),
        "{}",
        r.err
    );
    assert!(
        r.err.contains("`harness host trust <id>`") && r.err.contains("--trust-private"),
        "{}",
        r.err
    );

    let r = harness(&["host", "trust", &id], &kc, Some(&t));
    assert_eq!(r.out, format!("{id} is trusted with Private projects.\n"));
    let r = harness(&["host", "list", "--json"], &kc, Some(&t));
    assert_eq!(json_lines(&r.out)[0]["trusted_for_private"], true);
}

#[test]
fn with_a_system_one_host_map_says_how_many_same_events_were_joined() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    script_probe(&stub);
    let (_rt1, tev1) = stub_host("pplx-decider-flash:4b");
    tev1.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    tev1.answers_the_decision_test();
    let t = TempDir::new("joining");
    let kc = MockKeychain::new();
    assert_eq!(
        harness(&["host", "add", &stub.url()], &kc, Some(&t)).code,
        EXIT_OK
    );
    assert_eq!(
        harness(&["host", "add", &tev1.url()], &kc, Some(&t)).code,
        EXIT_OK
    );
    let folder = demo_folder();
    assert_eq!(
        harness(
            &["project", "new", "Demo", "--folder", &folder],
            &kc,
            Some(&t)
        )
        .code,
        EXIT_OK
    );
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    let r = harness(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    let address = format!("127.0.0.1:{}", tev1.host_port().port);
    // The last line says how many model calls were asked and answered from the cache (S153), and
    // why each asked of a host was, by step (S394).
    let last = lines[lines.len() - 1];
    assert!(
        last.contains(" answered from the cache. Asked because: ") && last.ends_with(")."),
        "{}",
        r.out
    );
    assert!(last.contains("first asked"), "{last}");
    // Before it, how long the map took and where the reading stands (S369); before those, the
    // gate's line, the wiki's (S053) and the chapters' (S052), and before those the joining's.
    let gate = lines
        .iter()
        .position(|l| l.starts_with("System One (pplx-decider-flash:4b at "))
        .expect("the gate's line");
    assert_eq!(
        lines[gate - 6],
        format!(
            "Same events joined: 0 linked and 0 left for you to decide, of 0 pairs judged; 0 decided by System One (pplx-decider-flash:4b at {address}), 0 by the chat model."
        )
    );
    // The causes' line (S426): this host answers none of the step's questions, so all waits.
    assert!(
        lines[gate - 5].starts_with("Causes found by the decision model: 0 statements read")
            && lines[gate - 5].ends_with("will be tried at the next map."),
        "{}",
        r.out
    );
    // Who, when and where (S427) comes after the causes of the same text, so it waits with them.
    assert!(
        lines[gate - 4].starts_with(
            "Who, when and where, by the decision model: 0 names and dates asked about"
        ),
        "{}",
        r.out
    );
    // How far the passages have come (S410): none skimmed, so every one waits.
    assert_eq!(
        lines[gate - 3],
        "Passages: 16 indexed, 0 skimmed, 0 looked at for things and links, 16 waiting to be looked at.",
        "{}",
        r.out
    );
    // Nothing was skimmed or found, so nothing was read in the decision model's place (S406):
    // the map holds no link or event.
    assert_eq!(
        lines[gate - 2],
        "Chapters: none, as the map holds no link or event.",
        "{}",
        r.out
    );
    assert_eq!(
        lines[gate - 1],
        "Wiki: none, as the map holds nothing.",
        "{}",
        r.out
    );
    // The reader's skim asked System One of every passage (S362); this stub answers only joining's
    // question, so each skim failed and every passage waits for it (S406).
    assert_eq!(
        lines[gate],
        format!(
            "System One (pplx-decider-flash:4b at {address}) has skimmed 0 of 16 passages, 0 of them now, and keeps a card for each. 16 could not be skimmed (16 failed, 0 longer than it reads): they wait for the decision model, and none is read by the chat model in its place."
        )
    );
    assert!(lines[gate + 1].starts_with("The map took "), "{}", r.out);
    // Then the settings the map ran with (S401), before where its reading stands.
    assert_eq!(lines[gate + 2], "Ran with", "{}", r.out);
    let stands = lines
        .iter()
        .position(|l| *l == "Reading of Demo:")
        .expect("where the reading stands");
    assert_eq!(
        lines[stands..lines.len() - 1],
        [
            "Reading of Demo:".to_string(),
            "  16 passages in 13 documents are indexed by their words.".to_string(),
            "  0 of 16 passages are embedded: the meaning model is not downloaded, so search is by words alone.".to_string(),
            "  0 of 16 passages are skimmed.".to_string(),
            "  0 of 16 passages are read closely, for the things and links each holds.".to_string(),
            "  Nothing is put off for a later map.".to_string(),
            "  16 passages wait to be read closely.".to_string(),
            format!("  The decision model is pplx-decider-flash:4b at {address}."),
        ]
    );
}

#[test]
fn system_one_lists_the_gates_passages_to_label_and_says_it_is_learning_from_them() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    script_probe(&stub);
    let (_rt1, s1) = stub_host("pplx-decider-flash:4b");
    s1.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    s1.answers_the_decision_test();
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({"worth": {"type": "noul", "noul": 0.3}}),
    );
    // The gate's question is one of the reader's skim (S362): the stub answers the whole bundle.
    s1.answers_the_skim(0.3);
    let t = TempDir::new("system-one");
    let kc = MockKeychain::new();
    for url in [stub.url(), s1.url()] {
        assert_eq!(harness(&["host", "add", &url], &kc, Some(&t)).code, EXIT_OK);
    }
    let folder = demo_folder();
    assert_eq!(
        harness(
            &["project", "new", "Demo", "--folder", &folder],
            &kc,
            Some(&t)
        )
        .code,
        EXIT_OK
    );
    let r = harness(&["system-one", "status", "Demo"], &kc, Some(&t));
    assert_eq!(
        r.out,
        "System One has not skimmed Demo's passages yet: map it with a decision model first.\n"
    );
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    assert_eq!(harness(&["map", "Demo"], &kc, Some(&t)).code, EXIT_OK);

    let r = harness(&["system-one", "status", "Demo"], &kc, Some(&t));
    assert_eq!(
        r.out,
        "System One (pplx-decider-flash:4b) has answered 16 passages; it is learning from your decisions: of the passages you labelled, you kept 0 and set aside 0; it draws no line until you have kept 40. A map sets none aside: the reader skims every passage.\n"
    );
    let r = harness(
        &["system-one", "review", "Demo", "--limit", "3", "--json"],
        &kc,
        Some(&t),
    );
    let listed = json_lines(&r.out);
    assert_eq!(listed.len(), 3, "{}", r.out);
    assert!(
        listed
            .iter()
            .all(|l| l["kind"] == "to_label" && l["yes"] == 300 && l["would_set_aside"] == false)
    );
    let key = listed[0]["key"].as_str().expect("a key").to_string();
    let r = harness(
        &["system-one", "label", "Demo", &key, "kept"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.starts_with(&format!(
            "Labelled {key} kept.\nSystem One (pplx-decider-flash:4b) has answered 16 passages; it is learning from your decisions: of the passages you labelled, you kept 1 and set aside 0;"
        )),
        "{}",
        r.out
    );
    let r = harness(&["system-one", "status", "Demo", "--json"], &kc, Some(&t));
    let status = &json_lines(&r.out)[0];
    assert_eq!(
        (&status["state"], &status["kept"], &status["line"]),
        (
            &serde_json::json!("learning"),
            &serde_json::json!(1),
            &serde_json::Value::Null
        )
    );
    // A labelled passage is not listed again, and a key no passage has labels nothing.
    let r = harness(&["system-one", "review", "Demo", "--json"], &kc, Some(&t));
    assert!(json_lines(&r.out).iter().all(|l| l["key"] != key.as_str()));
    let r = harness(
        &[
            "system-one",
            "label",
            "Demo",
            "0123456789abcdef",
            "set-aside",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err
            .contains("No passage of Demo has the key 0123456789abcdef, so nothing was labelled."),
        "{}",
        r.err
    );
}

/// S381: with the line drawn by the person's labels, `system-one status` and `review` list what is
/// below it first, and say that a map sets none aside: the labelled gate is removed.
#[test]
fn system_one_says_a_drawn_line_sets_nothing_aside_at_mapping() {
    const S1: &str = "pplx-decider-flash:4b";
    const LISTED: &str = "Back to top";
    let paragraph = |lead: &str, filler: &str| {
        let mut p = lead.to_string();
        while p.chars().count() < 900 {
            p.push(' ');
            p.push_str(filler);
        }
        p
    };
    let t = TempDir::new("system-one-held");
    let kc = MockKeychain::new();
    // The keys as the command unlocks them from this keychain, for opening the app beside it.
    let keys = |state| {
        let unlocked = cc_keychain::unlock(&kc, None, state).expect("keys");
        cc_app::Keys::new(
            *unlocked.data_key.as_bytes(),
            *unlocked.person_salt.as_bytes(),
        )
    };
    let folder = t.0.join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    let notes: Vec<String> = (0..41)
        .map(|i| {
            paragraph(
                &format!("Item {i} was agreed by Ada Byron."),
                "The room was booked for the morning.",
            )
        })
        .collect();
    std::fs::write(folder.join("notes.md"), notes.join("\n\n")).expect("write");
    std::fs::write(
        folder.join("listing.md"),
        paragraph("Contents. See also. Back to top.", "Page one. Page two."),
    )
    .expect("write");
    // System One's answers as the skim keeps them, and the person's labels, which draw its line
    // above the listing.
    {
        let app =
            App::open(&t.0, &keys(DataDirState::Empty), IfMissing::Create, HOLDER).expect("open");
        app.new_project("Demo", &folder).expect("made");
        let entry = app.projects().expect("projects").remove(0);
        app.map(&entry, |_| {}).expect("mapped");
        let store = app.open_project(&entry.id).expect("project");
        store.migrate(cc_extract::MIGRATIONS).expect("migrated");
        for d in cc_ingest::folder_documents(&store).expect("documents") {
            for c in cc_ingest::chunks(&store, &d.id).expect("chunks") {
                let yes = if c.text.contains(LISTED) { 0.02 } else { 0.9 };
                cc_extract::keep_worth(&store, &c.id, S1, yes, &cc_extract::passage_item(&c.text))
                    .expect("kept");
            }
        }
        let state = app.system_one_gate(&entry).expect("gate").expect("ran");
        for p in state
            .passages
            .iter()
            .filter(|p| p.text.starts_with("Item "))
        {
            app.label_passage(&entry, &p.item, cc_core::Label::Kept)
                .expect("label");
        }
    }
    let status = || {
        let r = harness(&["system-one", "status", "Demo", "--json"], &kc, Some(&t));
        assert_eq!(r.code, EXIT_OK, "{}", r.err);
        json_lines(&r.out).remove(0)
    };
    let review = |json: bool| {
        let mut args = vec!["system-one", "review", "Demo"];
        if json {
            args.push("--json");
        }
        let r = harness(&args, &kc, Some(&t));
        assert_eq!(r.code, EXIT_OK, "{}", r.err);
        r.out
    };

    // The line is drawn and the listing is below it, listed first; a map sets it aside no more.
    let drawn = status();
    assert_eq!(
        (&drawn["state"], &drawn["would_set_aside"]),
        (&serde_json::json!("calibrated"), &serde_json::json!(1))
    );
    let words = drawn["words"].as_str().expect("words");
    assert!(
        words.starts_with(&format!("System One ({S1}) has answered 42 passages; it is calibrated"))
            && words.ends_with(
                "1 of them listed first for your review. A map sets none aside: the reader skims every passage."
            ),
        "{words}"
    );
    assert_eq!(json_lines(&review(true))[0]["would_set_aside"], true);
    assert!(
        review(false).contains("listing.md, below the line: "),
        "{}",
        review(false)
    );
}

#[test]
fn harness_map_says_what_was_left_out_in_words_not_codes() {
    let mut drops = std::collections::BTreeMap::new();
    drops.insert("alias-not-found".to_string(), 1);
    drops.insert("dangling-end".to_string(), 2);
    let line = Line::Extracted {
        parts_done: 3,
        parts_skipped: 0,
        parts_by_code: 0,
        parts_split: 0,
        parts_empty: 0,
        parts_cut: 0,
        retracted: (0, 0, 0),
        nodes: 4,
        edges: 2,
        merged: 0,
        drops: drops.clone(),
    };
    assert_eq!(
        line.plain(),
        "Extracted 3 parts: 4 things and 2 links added, 0 links merged; 3 left out: another name not found in the document (1), a link to something the passage never named (2)."
    );
    // A part that answered empty was asked again in halves (S046), and it is said.
    let line = Line::Extracted {
        parts_done: 3,
        parts_skipped: 0,
        parts_by_code: 0,
        parts_split: 2,
        parts_empty: 1,
        parts_cut: 1,
        retracted: (0, 0, 0),
        nodes: 4,
        edges: 2,
        merged: 0,
        drops: std::collections::BTreeMap::new(),
    };
    assert_eq!(
        line.plain(),
        "Extracted 3 parts: 4 things and 2 links added, 0 links merged; 2 parts answered empty and were asked again in halves, 1 still empty; 1 part too long to answer at once was asked again in halves."
    ); // Parts mapped by code and the decision model are said, the chat model having read none (S406).
    let line = Line::Extracted {
        parts_done: 0,
        parts_skipped: 0,
        parts_by_code: 4,
        parts_split: 0,
        parts_empty: 0,
        parts_cut: 0,
        retracted: (0, 0, 0),
        nodes: 0,
        edges: 0,
        merged: 0,
        drops: std::collections::BTreeMap::new(),
    };
    assert_eq!(
        line.plain(),
        "Extracted 0 parts: 0 things and 0 links added, 0 links merged, 4 parts mapped by code and the decision model."
    );
}

#[test]
fn a_failed_measurement_is_listed_named_in_a_refusal_and_measured_again() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    stub.script_chat(ChatScript::error(503, "server busy"));
    let t = TempDir::new("measure");
    let kc = MockKeychain::new();
    let url = stub.url();
    let id = format!("127-0-0-1-{}", stub.host_port().port);
    let address = format!("127.0.0.1:{}", stub.host_port().port);
    assert_eq!(harness(&["host", "add", &url], &kc, Some(&t)).code, EXIT_OK);

    let r = harness(&["host", "list"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.contains(&format!(
            "  qwen3.8:27b  could not be measured: the host refused it with status 503; measure it again with `harness host measure {id}`"
        )),
        "{}",
        r.out
    );

    let folder = demo_folder();
    harness(
        &["project", "new", "Demo", "--folder", &folder],
        &kc,
        Some(&t),
    );
    let r = harness(&["ask", "Demo", "Who decided?"], &kc, Some(&t));
    assert_eq!(r.code, 1, "{}", r.out);
    assert!(
        r.err.replace('\n', " ").contains(&format!(
            "qwen3.8:27b on {address} has not been measured (the host refused it with status 503). Measure it again: Measure again on the host in Settings, Models (`harness host measure {id}` does the same)."
        )),
        "{}",
        r.err
    );

    script_probe(&stub);
    let r = harness(&["host", "measure", &id], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    assert_eq!(lines[1], "Measuring qwen3.8:27b: a few short calls...");
    assert!(
        lines[3].starts_with("  qwen3.8:27b  chat model: thinks yes"),
        "{}",
        r.out
    );

    let r = harness(&["host", "measure", "nowhere-1"], &kc, Some(&t));
    assert_eq!(r.code, 1);
    assert!(
        r.err.contains("There is no model host called nowhere-1."),
        "{}",
        r.err
    );
}

/// S148: a slot's answer is kept within the limit its label states, claim by claim, and what is left out
/// is said.
#[test]
fn a_slots_answer_keeps_to_its_word_limit_and_says_what_it_left_out() {
    let claim = |t: &str| cc_office::ClaimInput {
        text: t.into(),
        evidence: vec![],
    };
    let claims = vec![
        claim("Four gardeners staff the contract."),
        claim("A supervisor visits weekly."),
        claim("Cover comes from the second depot."),
    ];
    let mut left_out = Vec::new();
    let kept = within_limit(claims.clone(), Some("maximum 10 words"), &mut left_out);
    assert_eq!(kept.len(), 2, "5 + 4 words fit; the third would pass 10");
    assert_eq!(left_out.len(), 1);
    assert!(left_out[0].starts_with("past the limit of 10 words"));
    let mut none = Vec::new();
    assert_eq!(
        within_limit(claims.clone(), Some("one page"), &mut none).len(),
        3
    );
    assert_eq!(within_limit(claims, None, &mut none).len(), 3);
    assert!(none.is_empty());
}

/// S148: each slot is asked as a question of its own, a form's in its words with its limit, a template's
/// section by its heading.
#[test]
fn a_slot_is_asked_in_its_own_words() {
    let slot = |kind, label: &str, limit: Option<&str>| cc_office::Slot {
        kind,
        label: label.into(),
        label_paragraph: Some(3),
        answer_paragraphs: vec![4],
        existing: String::new(),
        limit: limit.map(str::to_string),
    };
    let q = slot_question(&slot(
        cc_office::SlotKind::SpaceAfterQuestion,
        "Q1. Describe how you will staff the contract.",
        Some("maximum 500 words"),
    ));
    assert!(q.contains("\"Q1. Describe how you will staff the contract.\""));
    assert!(q.ends_with("Keep the answer within maximum 500 words."));
    let q = slot_question(&slot(cc_office::SlotKind::Section, "2 Approach", None));
    assert!(q.contains("write the section \"2 Approach\""));
}

#[test]
fn a_fill_is_dated_as_word_dates_its_changes() {
    assert_eq!(iso_seconds(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso_seconds(1_794_139_200), "2026-11-08T12:00:00Z");
    assert_eq!(iso_seconds(951_782_400), "2000-02-29T00:00:00Z");
}

#[test]
fn a_project_is_shared_unless_made_private_and_its_sharing_changes_saying_what_changes() {
    let t = TempDir::new("sharing");
    let kc = MockKeychain::new();
    let r = harness(
        &["project", "new", "Open", "--folder", &demo_folder()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out
            .contains(", Shared; `harness project sharing \"Open\" private` keeps it apart."),
        "{}",
        r.out
    );
    let r = harness(
        &[
            "--json",
            "project",
            "new",
            "Apart",
            "--folder",
            &demo_in(&t, "apart"),
            "--private",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(json_lines(&r.out)[0]["private"], true);

    let r = harness(&["projects"], &kc, Some(&t));
    let lines: Vec<&str> = r.out.lines().collect();
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("Apart  (") && l.ends_with(")  Private")),
        "{}",
        r.out
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("Open  (") && l.ends_with(')')),
        "{}",
        r.out
    );

    let r = harness(&["project", "sharing", "Open", "private"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(r.out.starts_with("Open will be Private: only this computer and the hosts you trust with Private will read it"), "{}", r.out);
    assert!(
        r.out.ends_with("Saved: Open is Private now.\n"),
        "{}",
        r.out
    );
    let r = harness(&["project", "sharing", "Open", "private"], &kc, Some(&t));
    assert_eq!(r.out, "Open is already Private; nothing changed.\n");
    let r = harness(&["project", "sharing", "Open", "sealed"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_USAGE);
    assert!(
        r.err
            .contains("a project is shared or private, not `sealed`"),
        "{}",
        r.err
    );
}

#[test]
fn the_saved_model_replies_are_shown_kept_for_a_set_life_and_cleared() {
    let t = TempDir::new("cache");
    let kc = MockKeychain::new();
    let r = harness(
        &["project", "new", "Demo", "--folder", &demo_folder()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(&["cache"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "Saved model replies: 0 replies · 0.0 MB, each kept 60 days. `harness cache clear` removes them.\n"
    );
    let r = harness(&["cache", "life", "0"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err
            .contains("Saved model replies cannot be kept for 0 days."),
        "{}",
        r.err
    );
    let r = harness(&["cache", "life", "7"], &kc, Some(&t));
    assert_eq!(r.out, "Each saved model reply is now kept 7 days.\n");
    let r = harness(&["--json", "cache"], &kc, Some(&t));
    assert_eq!(json_lines(&r.out)[0]["life_days"], 7);
    let r = harness(&["cache", "clear", "--project", "Demo"], &kc, Some(&t));
    assert_eq!(
        r.out,
        "Removed 0 saved replies of Demo: those in its own file and those only it used.\n"
    );
    let r = harness(&["cache", "clear"], &kc, Some(&t));
    assert_eq!(r.out, "Removed every saved model reply: 0.\n");
    let r = harness(
        &["eval", "Demo", "--key", "k.md", "--fresh", "planner,nobody"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_USAGE);
    assert!(r.err.contains("no role is called `nobody`"), "{}", r.err);
}

/// S108: `harness project export` reads the passphrase as one line of standard input and makes the
/// export's folder inside the one named; a passphrase too short, or a folder a project reads, is
/// refused in the core's words with nothing written.
#[test]
fn a_project_is_exported_under_a_passphrase_read_from_standard_input() {
    let t = TempDir::new("export");
    let kc = MockKeychain::new();
    let folder = demo_in(&t, "Reply");
    let r = harness(
        &["project", "new", "Reply", "--folder", &folder],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let away = TempDir::new("export-away");
    let to = away.0.display().to_string();
    let export = ["project", "export", "Reply", "--to", &to];

    let r = harness_given(&export, &kc, Some(&t), "short\n");
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err
            .contains("An export's passphrase needs at least 8 characters"),
        "{}",
        r.err
    );
    let r = harness_given(
        &["project", "export", "Reply", "--to", &folder],
        &kc,
        Some(&t),
        "nine lamps over the quay\n",
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains("an export is never written into your work"),
        "{}",
        r.err
    );
    assert_eq!(std::fs::read_dir(&away.0).expect("away").count(), 0);

    let mut json = export.to_vec();
    json.push("--json");
    let r = harness_given(&json, &kc, Some(&t), "nine lamps over the quay\r\n");
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines = json_lines(&r.out);
    assert_eq!(lines[0]["kind"], "project_exported");
    assert_eq!(lines[0]["name"], "Reply");
    let made = PathBuf::from(lines[0]["folder"].as_str().expect("folder"));
    assert_eq!(
        made.parent(),
        Some(away.0.canonicalize().expect("path").as_path())
    );
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(made.join("manifest.json")).expect("manifest"),
    )
    .expect("JSON");
    assert_eq!(manifest["files"][0]["sha256"], lines[0]["sha256"]);
    assert_eq!(manifest["files"][0]["bytes"], lines[0]["bytes"]);
    // The passphrase is the line without the Return that ended it.
    cc_store::testing::open_export(&made.join("project.db"), "nine lamps over the quay")
        .expect("the passphrase typed opens it");

    let r = harness_given(&export, &kc, Some(&t), "nine lamps over the quay\n");
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.starts_with("Reply was exported to ")
            && r.out.ends_with(
                " 2. It opens only with the passphrase you chose, which is kept nowhere: keep it with the export.\n"
            ),
        "{}",
        r.out
    );
}

#[test]
fn a_project_draws_on_another_asking_first_when_it_is_private_and_deleting_names_who_draws_on_it() {
    let t = TempDir::new("draw-on");
    let kc = MockKeychain::new();
    for (name, private) in [("Reply", false), ("Company", true)] {
        let mut args = vec!["project", "new", name, "--folder"];
        let folder = demo_in(&t, name);
        args.push(&folder);
        if private {
            args.push("--private");
        }
        let r = harness(&args, &kc, Some(&t));
        assert_eq!(r.code, EXIT_OK, "{}", r.err);
    }
    let r = harness(&["project", "draw-on", "Reply", "Company"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.out,
        "Company is Private. Answers in Reply that use it become Private too: only this computer and hosts you trust with Private will read them. Add --yes to draw on it anyway.\n"
    );
    let r = harness(
        &["project", "draw-on", "Reply", "Company", "--yes"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "Reply now draws on Company: its documents are read as they stand, never mapped again.\n"
    );
    let r = harness(&["inspect", "Reply"], &kc, Some(&t));
    assert!(
        r.out.contains(
            "\n  Draws on Company: Private · not mapped yet: map it in its own project\n"
        ),
        "{}",
        r.out
    );
    let r = harness(&["project", "draw-on", "Reply", "Reply"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("Reply cannot draw on itself"), "{}", r.err);

    let r = harness(&["project", "delete", "Company"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.out.contains("Reply draws on it: its claims that cite it will show their source is gone. Add --yes to delete it."),
        "{}",
        r.out
    );
    let r = harness(&["project", "delete", "Company", "--yes"], &kc, Some(&t));
    assert_eq!((r.code, r.out.as_str()), (EXIT_OK, "Deleted Company.\n"));
    let r = harness(&["inspect", "Reply"], &kc, Some(&t));
    assert!(
        r.out
            .contains("\n  Draws on Company: deleted: its documents can no longer be read\n"),
        "{}",
        r.out
    );
    let r = harness(
        &["project", "draw-on", "Reply", "Company", "--off"],
        &kc,
        Some(&t),
    );
    assert_eq!(
        r.code, EXIT_FAILED,
        "a deleted project is no longer found by name"
    );
}

#[test]
fn a_projects_folders_are_added_removed_and_one_made_working_and_inspect_lists_them() {
    let t = TempDir::new("folders");
    let kc = MockKeychain::new();
    let reply = demo_in(&t, "Harbour reply");
    let company = demo_in(&t, "Company");
    let r = harness(
        &["project", "new", "Reply", "--folder", &reply],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(
        &["project", "folder", "Reply", "add", &company],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!("Reply now reads {company}; map it to read what is new (harness map \"Reply\").\n")
    );
    let r = harness(&["inspect", "Reply"], &kc, Some(&t));
    assert!(
        r.out.contains(&format!(
            "\n  Folder {reply}: Working Folder\n  Folder {company}: read\n"
        )),
        "{}",
        r.out
    );

    // The Working Folder can't be removed until another is named.
    let r = harness(
        &["project", "folder", "Reply", "remove", &reply],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains("is the Working Folder, so it can't be removed.\nMake another folder the Working Folder first"),
        "{}",
        r.err
    );
    let r = harness(
        &["project", "folder", "Reply", "working", &company],
        &kc,
        Some(&t),
    );
    assert_eq!(
        (r.code, r.out.clone()),
        (
            EXIT_OK,
            format!("{company} is now Reply's Working Folder.\n")
        )
    );
    let r = harness(
        &["project", "folder", "Reply", "remove", &reply],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(
        &["project", "folder", "Reply", "add", &company],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("The project already reads"), "{}", r.err);

    // Another project's folder is offered as drawing on that project.
    let r = harness(
        &["project", "new", "Other", "--folder", &reply],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(
        &["project", "folder", "Reply", "add", &reply],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err
            .contains("is already the project Other's folder.\nDraw on Other instead"),
        "{}",
        r.err
    );

    // A folder gone is said by inspect and passed over by map.
    std::fs::rename(&company, t.0.join("moved")).expect("moved");
    let r = harness(&["inspect", "Reply"], &kc, Some(&t));
    assert!(
        r.out.contains(&format!(
            "  Folder {company}: can't be read: The folder {company} could not be found.\n"
        )),
        "{}",
        r.out
    );
    let r = harness(&["map", "Reply"], &kc, Some(&t));
    assert!(
        r.out
            .contains(&format!("  {company}: passed over, its documents kept.")),
        "{}{}",
        r.out,
        r.err
    );
}

#[test]
fn another_projects_folder_is_kept_as_a_folder_with_keep() {
    let t = TempDir::new("folders-keep");
    let kc = MockKeychain::new();
    let a = demo_in(&t, "a");
    let b = demo_in(&t, "b");
    for (name, folder) in [("A", &a), ("B", &b)] {
        let r = harness(&["project", "new", name, "--folder", folder], &kc, Some(&t));
        assert_eq!(r.code, EXIT_OK, "{}", r.err);
    }
    let r = harness(
        &["project", "folder", "B", "add", &a, "--keep"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(&["inspect", "B"], &kc, Some(&t));
    assert!(
        r.out.contains(&format!("  Folder {a}: read\n")),
        "{}",
        r.out
    );
}

#[test]
fn a_working_document_is_set_only_after_the_commands_backup_warning_and_created_or_cleared() {
    let t = TempDir::new("document");
    let kc = MockKeychain::new();
    let reply = demo_in(&t, "reply");
    let r = harness(
        &["project", "new", "Reply", "--folder", &reply],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let file = format!("{reply}/05-fit-out-handover.docx");
    let r = harness(&["project", "document", "Reply", &file], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.out,
        "Make a backup of 05-fit-out-handover.docx first: the app saves into it. Add --backup to have a copy made in Backups beside it, or --no-backup if you have one.\n"
    );
    let r = harness(&["project", "document", "Reply"], &kc, Some(&t));
    assert_eq!(
        r.out, "  Reply has no Working Document.\n",
        "nothing changed"
    );

    let r = harness(
        &["project", "document", "Reply", &file, "--backup"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.starts_with(&format!(
            "  Working Document {file}; its backup is {reply}/Backups/05-fit-out-handover (backup 20"
        )),
        "{}",
        r.out
    );
    let r = harness(&["inspect", "Reply"], &kc, Some(&t));
    assert!(
        r.out.contains(&format!("\n  Working Document {file}\n")),
        "{}",
        r.out
    );

    let r = harness(
        &["project", "document", "Reply", "--new", "Harbour response"],
        &kc,
        Some(&t),
    );
    assert_eq!(
        (r.code, r.out.as_str()),
        (
            EXIT_OK,
            format!("  Working Document {reply}/Harbour response.docx\n").as_str()
        )
    );
    let r = harness(
        &["project", "document", "Reply", "--new", "Harbour response"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains("already exists, so nothing was made."),
        "{}",
        r.err
    );

    let r = harness(&["project", "document", "Reply", "--none"], &kc, Some(&t));
    assert_eq!(r.out, "  Reply has no Working Document.\n");
}

#[test]
fn a_project_is_renamed_and_the_working_folder_moves_from_the_document_only_with_yes() {
    let t = TempDir::new("rename");
    let kc = MockKeychain::new();
    let reply = demo_in(&t, "reply");
    let company = demo_in(&t, "company");
    harness(
        &["project", "new", "Reply", "--folder", &reply],
        &kc,
        Some(&t),
    );
    let r = harness(
        &["project", "rename", "Reply", "Harbour reply"],
        &kc,
        Some(&t),
    );
    assert_eq!(
        (r.code, r.out.as_str()),
        (EXIT_OK, "Reply is now called Harbour reply.\n")
    );
    harness(
        &["project", "document", "Harbour reply", "--new", "Response"],
        &kc,
        Some(&t),
    );
    harness(
        &["project", "folder", "Harbour reply", "add", &company],
        &kc,
        Some(&t),
    );
    let r = harness(
        &["project", "folder", "Harbour reply", "working", &company],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains("stop being the Working Document"),
        "{}",
        r.err
    );
    let r = harness(
        &[
            "project",
            "folder",
            "Harbour reply",
            "working",
            &company,
            "--yes",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
}

#[test]
fn a_web_address_that_is_not_one_is_refused_in_plain_words() {
    let t = TempDir::new("web");
    let kc = MockKeychain::new();
    let reply = demo_in(&t, "reply");
    harness(
        &["project", "new", "Reply", "--folder", &reply],
        &kc,
        Some(&t),
    );
    let r = harness(
        &["project", "web", "Reply", "ftp://buyer.example/file"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains(
            "is not a web address the app can fetch.\nGive an address starting http:// or https://."
        ),
        "{}",
        r.err
    );
}

// ---- S155 a long slot answered in parts ----

#[test]
fn a_questions_own_parts_are_read_in_its_series_or_as_its_several_questions() {
    assert_eq!(
        slots::question_parts(
            "3.2 Describe (a) your hosting arrangements; (b) your backup policy; and (c) how restores are tested."
        ),
        [
            "3.2 Describe your hosting arrangements",
            "3.2 Describe your backup policy",
            "3.2 Describe how restores are tested."
        ]
    );
    assert_eq!(
        slots::question_parts(
            "Explain i) the data you hold, ii) who may see it, iii) how long you keep it"
        ),
        [
            "Explain the data you hold",
            "Explain who may see it",
            "Explain how long you keep it"
        ]
    );
    assert_eq!(
        slots::question_parts(
            "What is your approach to security? How will you train the staff who use it?"
        ),
        [
            "What is your approach to security?",
            "How will you train the staff who use it?"
        ]
    );
    assert!(
        slots::question_parts("Describe your approach to delivery.").is_empty(),
        "one part is no parts"
    );
    assert!(
        slots::question_parts("4. Pricing (see annex b) for the form)").is_empty(),
        "a lone mark is not a series"
    );
}

fn answer_of(run: &str, claims: &[&str]) -> cc_app::AnswerReport {
    let cite = || cc_app::Citation {
        number: 1,
        handle: String::new(),
        doc_id: "d".into(),
        document: "d.md".into(),
        start: 0,
        end: 8,
        snippet: "A source.".into(),
        place: None,
    };
    cc_app::AnswerReport {
        coverage: Vec::new(),
        settings: None,
        kind: None,
        written: None,
        open: false,
        drew_on: Default::default(),
        harness: None,
        run: run.into(),
        question: "q".into(),
        claims: claims
            .iter()
            .map(|t| cc_app::CitedClaim {
                text: t.to_string(),
                citations: vec![cite()],
                support: None,
                open: None,
                references: Vec::new(),
            })
            .collect(),
        caveats: vec![],
        verified: true,
        supported: claims.len(),
        unsupported: 0,
        verdict: "Verified.".into(),
        warnings: vec![],
        reading: String::new(),
        routing: None,
        support: None,
    }
}

fn cut() -> Result<cc_app::Asked, AppError> {
    Ok(cc_app::Asked {
        runs: Vec::new(),
        sent: Vec::new(),
        spans: Vec::new(),
        outcome: cc_core::Outcome::Failed {
            failure: cc_core::Failure {
                problem: "models/reply-cut".into(),
                message: "The model wrote past its limit.".into(),
                next_step: "Ask again.".into(),
            },
        },
        answer: None,
        spent: cc_core::Meter::default(),
        taught: cc_app::Taught::default(),
        oriented: cc_core::Oriented::Without {
            why: cc_core::NO_ORIENTATION.into(),
        },
    })
}

#[test]
fn a_slot_cut_at_the_cap_is_written_from_its_parts_in_order_and_left_empty_only_when_they_fail() {
    assert!(cut_at_cap(&cut()));
    let delivered = |run: &str, claims: &[&str]| -> Result<cc_app::Asked, AppError> {
        Ok(cc_app::Asked {
            runs: Vec::new(),
            sent: Vec::new(),
            spans: Vec::new(),
            outcome: cc_core::Outcome::Failed {
                failure: cc_core::Failure {
                    problem: "none".into(),
                    message: String::new(),
                    next_step: String::new(),
                },
            },
            answer: Some(answer_of(run, claims)),
            spent: cc_core::Meter::default(),
            taught: cc_app::Taught::default(),
            oriented: cc_core::Oriented::Without {
                why: cc_core::NO_ORIENTATION.into(),
            },
        })
    };
    assert!(!cut_at_cap(&delivered("r", &["A."])));

    // Asked in two parts, each answered: written together, in the parts' order.
    let joined = join_tries(
        &[
            delivered("r1", &["Hosting is in the UK."]),
            delivered("r2", &["Backups are daily."]),
        ],
        2,
    );
    assert_eq!(
        joined
            .claims
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>(),
        ["Hosting is in the UK.", "Backups are daily."]
    );
    assert_eq!(joined.empty, None);
    assert_eq!(joined.run.as_deref(), Some("r1"));

    // One part answered is enough.
    assert_eq!(
        join_tries(&[cut(), delivered("r2", &["Backups are daily."])], 2)
            .claims
            .len(),
        1
    );

    // Every part failed: left empty, saying so.
    let failed = join_tries(&[cut(), cut()], 2);
    assert!(failed.claims.is_empty());
    assert!(
        failed
            .empty
            .as_deref()
            .unwrap()
            .starts_with("too long to answer at once, and its 2 parts were not answered either")
    );

    // Cut, with no parts of its own to ask it in.
    let unsplit = join_tries(&[cut()], 0);
    assert!(
        unsplit
            .empty
            .as_deref()
            .unwrap()
            .starts_with("too long to answer at once, with no parts of its own to ask it in")
    );
}

/// S445: a run whose chat model did not write delivers the passages found, quoted. A slot never
/// puts those into the person's file: it stays empty and says why. A reply cut at its cap is still
/// seen through such a run, so the slot is asked again in its parts.
#[test]
fn a_slot_the_chat_model_did_not_write_stays_empty_and_a_cut_reply_is_still_seen() {
    let quoted = |problem: &str, message: &str| -> Result<cc_app::Asked, AppError> {
        Ok(cc_app::Asked {
            runs: Vec::new(),
            sent: Vec::new(),
            spans: Vec::new(),
            outcome: cc_core::Outcome::Delivered {
                delivery: cc_core::Delivery::Answer {
                    claims: Vec::new(),
                    caveats: Vec::new(),
                },
                verification: cc_core::Verification {
                    verified: true,
                    checked: true,
                    claims: Vec::new(),
                    judged: None,
                    warnings: Vec::new(),
                },
                dropped: Vec::new(),
                cut_short: None,
                reading: cc_core::Reading {
                    chat_failed: Some(cc_core::Failure {
                        problem: problem.into(),
                        message: message.into(),
                        next_step: "Try again.".into(),
                    }),
                    ..cc_core::Reading::default()
                },
            },
            // The passages found, quoted as claims with their sources.
            answer: Some(answer_of("r", &["A passage of the folder, quoted."])),
            spent: cc_core::Meter::default(),
            taught: cc_app::Taught::default(),
            oriented: cc_core::Oriented::Without {
                why: cc_core::NO_ORIENTATION.into(),
            },
        })
    };
    let away = quoted(
        "models/host-unreachable",
        "The model host is not answering.",
    );
    assert!(!cut_at_cap(&away));
    let joined = join_tries(std::slice::from_ref(&away), 0);
    assert!(joined.claims.is_empty(), "nothing quoted is written");
    assert_eq!(
        joined.empty.as_deref(),
        Some("the chat model did not write an answer (The model host is not answering)")
    );
    assert_eq!(joined.run, None);
    // Cut at its cap and quoted in its place: still a cut, so the slot's parts are asked.
    let cut = quoted("models/reply-cut", "The model wrote past its limit.");
    assert!(cut_at_cap(&cut));
    assert!(
        join_tries(&[cut], 0)
            .empty
            .as_deref()
            .unwrap()
            .starts_with("too long to answer at once, with no parts of its own to ask it in")
    );
}

/// S014: a step whose model call moved to another host says so, under the step.
#[test]
fn a_moved_step_says_where_it_ran() {
    let words =
        "The model host a.local:11434 is not answering, so this step ran on m:1b at b.local:11434.";
    let frame = cc_core::Frame::Moved {
        effect: cc_core::EffectId(1),
        words: words.into(),
    };
    assert_eq!(frame_words(&frame, None), format!("  {words}"));
}

/// S070: a file a tool changed is printed under its step: what happened to it, the number `harness
/// undo` takes, and its diff.
#[test]
fn a_changed_file_is_printed_with_its_number_and_its_diff() {
    let change = |before: Option<&str>, after: Option<&str>| cc_core::Frame::Changed {
        effect: cc_core::EffectId(4),
        change: cc_core::FileChange {
            id: 7,
            path: "notes/plan.md".into(),
            before: before.map(str::to_string),
            after: after.map(str::to_string),
            diff: "--- /dev/null\n+++ b/notes/plan.md\n@@ -0,0 +1,1 @@\n+plan\n".into(),
        },
    };
    assert_eq!(
        frame_words(&change(None, Some("ab")), None),
        "  created notes/plan.md (change 7)\n    --- /dev/null\n    +++ b/notes/plan.md\n    @@ -0,0 +1,1 @@\n    +plan"
    );
    assert!(
        frame_words(&change(Some("ab"), Some("cd")), None)
            .starts_with("  changed notes/plan.md (change 7)\n")
    );
    assert!(
        frame_words(&change(Some("ab"), None), None)
            .starts_with("  deleted notes/plan.md (change 7)\n")
    );
}

/// S070: `harness ask --files` offers the run the file tools, and `harness undo` takes a project and a
/// change's number; a number the project keeps no change by is said, and is no success.
#[test]
fn ask_takes_files_and_undo_takes_a_change_by_its_number() {
    let parsed =
        Args::try_parse_from(["harness", "ask", "Demo", "Write it.", "--files"]).expect("parses");
    assert!(matches!(
        parsed.action,
        Some(Action::Ask { files: true, .. })
    ));
    let parsed = Args::try_parse_from(["harness", "ask", "Demo", "Who?"]).expect("parses");
    assert!(matches!(
        parsed.action,
        Some(Action::Ask { files: false, .. })
    ));
    let parsed = Args::try_parse_from(["harness", "undo", "Demo", "7"]).expect("parses");
    assert!(matches!(
        parsed.action,
        Some(Action::Undo { ref project, change: 7 }) if project == "Demo"
    ));

    let (t, kc, _) = fixture("undo-none");
    let r = harness(&["undo", "Demo", "7"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err
            .starts_with("This project keeps no change numbered 7."),
        "{}",
        r.err
    );
}

/// S071: `harness ask --commands` offers the run the command tool; without it, none.
#[test]
fn ask_takes_commands() {
    let parsed = Args::try_parse_from(["harness", "ask", "Demo", "Run the tests.", "--commands"])
        .expect("parses");
    assert!(matches!(
        parsed.action,
        Some(Action::Ask {
            commands: true,
            files: false,
            ..
        })
    ));
    let parsed = Args::try_parse_from(["harness", "ask", "Demo", "Who?"]).expect("parses");
    assert!(matches!(
        parsed.action,
        Some(Action::Ask {
            commands: false,
            ..
        })
    ));
}

/// S070, end to end through the command: `harness ask --files` on a signed allowlist writes the file
/// the list fixes in full, printing the change with its number and its diff; `harness undo` with that
/// number takes the file away again, and a second undo is said to be none and is no success. The same
/// run asked to write over a file of the person's pauses, and the file is as it was.
#[test]
fn ask_with_files_writes_a_listed_file_prints_the_change_and_undo_takes_it_back() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("ask-files");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let folder = t.0.join("folders/demo");
    let list = t.0.join("list.json").display().to_string();
    let create = r#"{"path":"notes/storm.md","content":"The roof leaked.\nThe hall is closed.\n"}"#;
    let overwrite = r#"{"path":"04-harbour-cafe-notice.txt","content":"Closed for repairs.\n"}"#;
    for args in [create, overwrite] {
        let r = harness(
            &[
                "allowlist",
                "add",
                &list,
                "--tool",
                "write_file",
                "--args",
                args,
            ],
            &kc,
            Some(&t),
        );
        assert_eq!(r.code, EXIT_OK, "{}", r.err);
    }
    let script = |args: &str| {
        for reply in [
            r#"{"approach":"Write the note.","look_for":["the note"],"tools":["write_file"]}"#
                .to_string(),
            format!(
                r#"{{"step":"call_tools","calls":[{{"name":"write_file","args":{args},"why":"keep the note the person asked for"}}]}}"#
            ),
            r#"{"step":"final_answer","claims":[],"caveats":["The note is written."]}"#.to_string(),
        ] {
            stub.script_chat(ChatScript::answer(&reply));
        }
    };

    script(create);
    let r = harness(
        &[
            "ask",
            "Demo",
            "Write a note of the storm damage.",
            "--files",
            "--allowlist",
            &list,
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out.contains(
            "  created notes/storm.md (change 1)\n    --- /dev/null\n    +++ b/notes/storm.md\n    @@ -0,0 +1,2 @@\n    +The roof leaked.\n    +The hall is closed.\n"
        ),
        "{}",
        r.out
    );
    let note = folder.join("notes/storm.md");
    assert_eq!(
        std::fs::read_to_string(&note).expect("written"),
        "The roof leaked.\nThe hall is closed.\n"
    );

    let r = harness(&["undo", "Demo", "1"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "Undone: notes/storm.md, which the agent created, was removed.\n"
    );
    assert!(!note.exists());
    let r = harness(&["undo", "Demo", "1"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(r.out, "The change to notes/storm.md was already undone.\n");

    // A file of the person's: no list allows writing over it, so the run pauses and nothing changes.
    let notice = folder.join("04-harbour-cafe-notice.txt");
    let theirs = std::fs::read(&notice).expect("the person's");
    script(overwrite);
    let r = harness(
        &[
            "ask",
            "Demo",
            "Put up a notice of the repairs.",
            "--files",
            "--allowlist",
            &list,
        ],
        &kc,
        Some(&t),
    );
    assert!(
        r.out
            .contains("only you can allow it, in the app's own dialog"),
        "{}\n{}",
        r.out,
        r.err
    );
    assert!(!r.out.contains("(change 2)"), "{}", r.out);
    assert_eq!(std::fs::read(&notice).expect("the person's"), theirs);
    let r = harness(&["undo", "Demo", "2"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err
            .starts_with("This project keeps no change numbered 2."),
        "{}",
        r.err
    );
}

/// S087: `harness revise` writes the agent's tracked change beside the Word file, saying where.
#[test]
fn revise_writes_a_tracked_change_beside_the_file() {
    let (t, kc, _) = fixture("revise");
    let work = t.0.join("work");
    std::fs::create_dir_all(&work).expect("work");
    let file = work.join("contract.docx");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/docx/editor-spike/structured-marked.docx"),
        &file,
    )
    .expect("copy");
    let path = file.display().to_string();
    let r = harness(
        &[
            "revise",
            &path,
            "--paragraph",
            "2",
            "--text",
            "The supplier delivers in May.",
            "--why",
            "The plan moved it.",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let beside = work.join("contract (agent).docx");
    assert!(beside.exists());
    assert_eq!(
        r.out,
        format!(
            "Paragraph 2 replaced as a tracked change by Causal Companion, its other changes and comments kept: written to {}.\n",
            beside.display()
        )
    );
}

/// S087: `harness revise --bold on --style` writes the agent's tracked formatting change beside the Word
/// file, saying whose text it left; a style the document does not have is refused in the catalogue's words
/// and nothing is written; text and formatting are not asked for together.
#[test]
fn revise_writes_a_tracked_formatting_change_beside_the_file() {
    let (t, kc, _) = fixture("revise-format");
    let work = t.0.join("work");
    std::fs::create_dir_all(&work).expect("work");
    let file = work.join("contract.docx");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/docx/editor-spike/structured-marked.docx"),
        &file,
    )
    .expect("copy");
    let before = std::fs::read(&file).expect("bytes");
    let path = file.display().to_string();
    let beside = work.join("contract (agent).docx");
    let refused = harness(
        &[
            "revise",
            &path,
            "--paragraph",
            "5",
            "--style",
            "No Such Style",
        ],
        &kc,
        Some(&t),
    );
    assert_ne!(refused.code, EXIT_OK);
    assert!(
        refused
            .err
            .contains("this document has no paragraph style named \"No Such Style\"")
            && refused.err.contains("heading 3"),
        "{}",
        refused.err
    );
    assert!(!beside.exists(), "nothing is written for a change refused");
    let both = harness(
        &[
            "revise",
            &path,
            "--paragraph",
            "5",
            "--text",
            "New.",
            "--bold",
            "on",
        ],
        &kc,
        Some(&t),
    );
    assert_ne!(both.code, EXIT_OK, "text and formatting together");
    let neither = harness(&["revise", &path, "--paragraph", "5"], &kc, Some(&t));
    assert_ne!(neither.code, EXIT_OK, "nothing to change");
    assert!(!beside.exists());
    // Paragraph 5's text is the other side's insertion: its style changes, its text is left.
    let r = harness(
        &[
            "revise",
            &path,
            "--paragraph",
            "5",
            "--bold",
            "on",
            "--style",
            "Heading 3",
            "--why",
            "The brief sets it one level down.",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!(
            "The formatting of paragraph 5 changed as a tracked change by Causal Companion, its other changes and comments kept: written to {}. Its text inside tracked changes by Other Side (invented) was left exactly as it was.\n",
            beside.display()
        )
    );
    assert_eq!(
        std::fs::read(&file).expect("bytes"),
        before,
        "the original is untouched"
    );
    let m = cc_office::read_markup(&std::fs::read(&beside).expect("bytes")).expect("markup");
    let ours: Vec<&cc_office::MarkupItem> = m
        .items
        .iter()
        .filter(|i| i.author.as_deref() == Some("Causal Companion"))
        .collect();
    assert_eq!(
        ours.iter().map(|i| i.kind).collect::<Vec<_>>(),
        [
            cc_office::MarkupKind::Formatting,
            cc_office::MarkupKind::Comment
        ]
    );
    assert_eq!(
        m.items.len() - ours.len(),
        cc_office::read_markup(&before).expect("markup").items.len(),
        "the other side's changes and comment are all there"
    );
    // With --into-original the file itself is changed.
    let r = harness(
        &[
            "revise",
            &path,
            "--paragraph",
            "3",
            "--italic",
            "on",
            "--underline",
            "on",
            "--into-original",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_ne!(std::fs::read(&file).expect("bytes"), before);
}

/// S088: `harness revise --slide` replaces a shape's text in a deck and `--add-after` adds a slide in the
/// deck's own layout, written beside the deck with the change in the slide's notes; a deck with no layout
/// gets no slide, a paragraph is not asked of a deck's slide, and nothing is written for a change refused.
#[test]
fn revise_updates_a_deck_beside_the_file() {
    let (t, kc, _) = fixture("revise-deck");
    let work = t.0.join("work");
    std::fs::create_dir_all(&work).expect("work");
    let file = work.join("plan.pptx");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pptx/deck.pptx"),
        &file,
    )
    .expect("copy");
    let before = std::fs::read(&file).expect("bytes");
    let path = file.display().to_string();
    let beside = work.join("plan (agent).pptx");
    // The sample has no layout: no slide is added, and none is invented.
    let refused = harness(
        &[
            "revise",
            &path,
            "--add-after",
            "1",
            "--title",
            "Costs",
            "--text",
            "Four weeks.",
        ],
        &kc,
        Some(&t),
    );
    assert_ne!(refused.code, EXIT_OK);
    assert!(
        refused.err.contains("this deck has no layout"),
        "{}",
        refused.err
    );
    for wrong in [
        vec!["--paragraph", "1", "--slide", "1", "--text", "New."],
        vec!["--slide", "1", "--shape", "footer", "--text", "New."],
        vec!["--slide", "1", "--bold", "on"],
        vec!["--add-after", "1", "--text", "No title."],
    ] {
        let mut args = vec!["revise", path.as_str()];
        args.extend(wrong);
        assert_ne!(harness(&args, &kc, Some(&t)).code, EXIT_OK, "{args:?}");
    }
    assert!(!beside.exists(), "nothing is written for a change refused");
    let r = harness(
        &[
            "revise",
            &path,
            "--slide",
            "1",
            "--text",
            "Three days on site.\nThen a written report.",
            "--why",
            "The plan added a day.",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!(
            "Text replaced in place on slide 1 by Causal Companion, each change listed in its slide's notes and the rest of the deck kept as it was: written to {}.\n",
            beside.display()
        )
    );
    assert_eq!(
        std::fs::read(&file).expect("bytes"),
        before,
        "the original is untouched"
    );
    let slides = cc_office::deck_text(&std::fs::read(&beside).expect("bytes")).expect("deck");
    assert!(
        slides[0].text.contains(
            "## Slide 1: Mobilisation plan\nThree days on site.\nThen a written report.\nDay one: interviews"
        ) && slides[0]
            .text
            .contains("replaced the text of the body.")
            && slides[0].text.contains("Why: The plan added a day."),
        "{}",
        slides[0].text
    );
    // A deck with layouts of its own takes a slide in them; --into-original changes the file itself.
    let own = work.join("own.pptx");
    let draft = cc_office::DeckDraft {
        title: "The plan".into(),
        slides: vec![cc_office::SlideDraft {
            title: "Dates".into(),
            bullets: vec![cc_office::Paragraph::plain("Two days on site.")],
            notes: None,
        }],
        run: None,
        harness: None,
    };
    std::fs::write(&own, cc_office::write_pptx(&draft, None).expect("a deck")).expect("write");
    let r = harness(
        &[
            "revise",
            &own.display().to_string(),
            "--add-after",
            "1",
            "--title",
            "Costs",
            "--text",
            "Four weeks.",
            "--into-original",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!(
            "Slide 2 added in the deck's own layout by Causal Companion, each change listed in its slide's notes and the rest of the deck kept as it was: written to {}.\n",
            own.display()
        )
    );
    let slides = cc_office::deck_text(&std::fs::read(&own).expect("bytes")).expect("deck");
    let titles: Vec<&str> = slides
        .iter()
        .map(|s| s.text.lines().next().unwrap_or(""))
        .collect();
    assert_eq!(
        titles,
        [
            "## Slide 1: The plan",
            "## Slide 2: Costs",
            "## Slide 3: Dates"
        ]
    );
}

/// S029: `harness why` says each recorded change to a file, the person's yes it ran under, the steps that
/// led to it back to the plan, and the decision a step came from, each by its node and from the work graph
/// alone; a file nothing changed says so.
#[test]
fn why_says_each_change_and_what_led_to_it_from_the_record() {
    use cc_graph::{WorkGraph, WorkKind, WorkLink, WorkTarget};
    let (t, kc, id) = fixture("why");
    let file = t.0.join("notes.md");
    std::fs::write(&file, "The opening moved to May.").expect("file");
    let key = file.canonicalize().expect("real").display().to_string();
    {
        let dir = DataDir::new(&t.0);
        let keys = cc_keychain::unlock(&kc, None, DataDirState::HasData).expect("keys");
        let person = PersonStore::open(
            &dir,
            &Key::from_bytes(*keys.data_key.as_bytes()),
            keys.person_salt.as_bytes(),
        )
        .expect("person");
        let store = person.open_project(&id, APP).expect("open");
        let w = WorkGraph::new(&store).expect("work graph");
        let add = |kind, words: &str, reason: &str| {
            w.add(
                "ask-1",
                kind,
                words,
                &Reason::or_none(reason),
                &serde_json::json!({}),
            )
            .expect("added")
        };
        let link = |from, link, to: WorkTarget, reason: &str| {
            w.link(from, link, &to, &Reason::or_none(reason))
                .expect("linked")
        };
        let plan = add(
            WorkKind::Step,
            "Planning (step 1)",
            "a plan first, so every step after it has a reason",
        );
        let decision = add(
            WorkKind::Decision,
            "System One chose answer with confidence 0.900 (answer 0.900)",
            "the kind given stands (answer)",
        );
        link(
            plan,
            WorkLink::DecidedBy,
            WorkTarget::Work(decision),
            "routed",
        );
        let tool = add(
            WorkKind::Step,
            "Reading (step 2)",
            "keep the new date in today's note",
        );
        link(
            plan,
            WorkLink::LedTo,
            WorkTarget::Work(tool),
            "keep the new date in today's note",
        );
        let yes = add(
            WorkKind::Approval,
            "The person allowed write_note({\"path\":\"notes.md\"})",
            "Write notes.md?",
        );
        let action = add(
            WorkKind::Action,
            "Ran write_note({\"path\":\"notes.md\"})",
            "keep the new date in today's note",
        );
        link(
            tool,
            WorkLink::LedTo,
            WorkTarget::Work(action),
            "keep the new date in today's note",
        );
        link(
            action,
            WorkLink::ApprovedBy,
            WorkTarget::Work(yes),
            "it ran under the person's yes",
        );
        link(
            action,
            WorkLink::Changed,
            WorkTarget::File(key.clone()),
            "keep the new date in today's note",
        );
    }
    let path = file.display().to_string();
    let r = harness(&["why", "Demo", &path], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        [
            format!(
                "{key} was changed once, as this project's work graph records it; no model was asked."
            ),
            "1. w5 Ran write_note({\"path\":\"notes.md\"}), because keep the new date in today's note."
                .into(),
            "   under w4: The person allowed write_note({\"path\":\"notes.md\"}).".into(),
            "   after w3: Reading (step 2), because keep the new date in today's note.".into(),
            "   after w1: Planning (step 1), because a plan first, so every step after it has a reason."
                .into(),
            "   decided by w2: System One chose answer with confidence 0.900 (answer 0.900), because the kind given stands (answer)."
                .into(),
            String::new(),
        ]
        .join("\n")
    );
    let json = harness(&["why", "Demo", &path, "--json"], &kc, Some(&t));
    let lines = json_lines(&json.out);
    assert_eq!(lines[0]["kind"], "why");
    assert_eq!(lines[0]["changes"], 1);
    assert_eq!(lines[1]["kind"], "why_change");
    assert_eq!(lines[1]["node"], "w5");
    assert_eq!(lines[2]["how"], "under");
    assert_eq!(lines[2]["reason"], serde_json::Value::Null);

    let other = t.0.join("other.md");
    std::fs::write(&other, "x").expect("file");
    let none = harness(
        &["why", "Demo", &other.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(
        none.out,
        format!(
            "Nothing in this project's work graph changed {}.\n",
            other.canonicalize().expect("real").display()
        )
    );
}

// ---- harness eval: document tasks, the file each run writes reopened in the core (S095) ----

/// A document key over the demo: one requirement the plan places, and its task.
fn document_key(task: &str) -> String {
    format!(
        "# A document key\n\n## Question\n\nWho sets the opening date?\n\n## Requirements\n\n\
| n | requirement | file | quote | limit |\n| --- | --- | --- | --- | --- |\n\
| 1 | Say who sets the opening date. | `01-exhibition-plan.md` | holds delegated authority to set and change the opening date | 50 words |\n\n\
## Task\n\n{task}\n"
    )
}

/// A host serving System One, which says yes to every requirement and commitment it is asked of, added
/// after the project is mapped.
fn system_one_host(t: &TempDir, kc: &MockKeychain) -> (tokio::runtime::Runtime, StubServer) {
    let (rt, s1) = stub_host("pplx-decider-flash:4b");
    s1.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    s1.answers_the_decision_test();
    s1.answer_questions(
        "/v1/systemone",
        &serde_json::json!({
            "makes": {"type": "noul", "noul": 0.9},
            "commits": {"type": "noul", "noul": 0.8}
        }),
    );
    assert_eq!(
        harness(&["host", "add", &s1.url()], kc, Some(t)).code,
        EXIT_OK
    );
    (rt, s1)
}

fn copy_sample(name: &str, to: &std::path::Path) {
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/docx")
            .join(name),
        to,
    )
    .expect("copy");
}

#[test]
fn a_draft_section_task_fills_its_response_document_and_reopens_it_cleanly() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-draft");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let (_rt1, _s1) = system_one_host(&t, &kc);
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    copy_sample("template.docx", &keys.join("response.docx"));
    let key = keys.join("draft.key.md");
    std::fs::write(
        &key,
        document_key("kind: draft-section\nfile: response.docx"),
    )
    .expect("key");
    let answers = t.0.join("answers");
    // The template's one empty section, "4 Price", is asked as a question of its own.
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let key_s = key.display().to_string();
    let r = harness(
        &[
            "eval",
            // The replies scripted here are the usual path's: searched and looked up (S455).
            "--direct",
            "off",
            "Demo",
            "--key",
            &key_s,
            "--runs",
            "1",
            "--answers",
            &answers.display().to_string(),
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let written = answers.join("run-1.docx");
    for words in [
        "Each run's task: fill the response document response.docx; the file it writes is reopened in the core to see that it opens cleanly.\n".to_string(),
        "Requirements answered by a supported claim: 1 of 1; by any claim 1 (1 fully), cited 1, committed 1".into(),
        format!(
            "\n  The file: 1 of 1 empty slot answered; 2 claims anchored to their sources, written to {}; it opens cleanly as Word, all 2 anchors standing.\n",
            written.display()
        ),
        "\nThe file was written in 1 of 1 run and opened cleanly in 1, read whole in the core with every anchor standing.\n".into(),
    ] {
        assert!(r.out.contains(&words), "missing {words:?} in:\n{}", r.out);
    }
    // What the folder holds is the filled response, its claims under the section it was asked for.
    let filled = std::fs::read(&written).expect("the filled response");
    let text = cc_office::docx_text(&filled).expect("text");
    assert!(
        text.contains("Helen Okafor decided the opening date."),
        "{text}"
    );
    assert!(text.find("Price") < text.find("Helen Okafor"), "{text}");
}

/// A response document of the person's own: a section already written, and one to fill within six words.
fn limited_response() -> Vec<u8> {
    cc_office::write_docx(
        &cc_office::DocumentDraft {
            title: "Our response".into(),
            sections: vec![
                cc_office::Section {
                    heading: "Background".into(),
                    paragraphs: vec![cc_office::Paragraph::plain(
                        "We have run the gallery's openings for ten years.",
                    )],
                },
                cc_office::Section {
                    heading: "The opening date (maximum 6 words)".into(),
                    paragraphs: Vec::new(),
                },
            ],
            run: None,
            harness: None,
        },
        None,
    )
    .expect("a response document")
}

#[test]
fn a_draft_section_run_is_credited_only_for_the_claims_its_file_holds() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-draft-limit");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let (_rt1, _s1) = system_one_host(&t, &kc);
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    std::fs::write(keys.join("response.docx"), limited_response()).expect("response");
    // The buyer's limit is ten words: the answer's two claims together pass it, the one the slot's own
    // limit of six words leaves in the file does not.
    let key = keys.join("draft.key.md");
    std::fs::write(
        &key,
        document_key("kind: draft-section\nfile: response.docx")
            .replace("| 50 words |", "| 10 words |"),
    )
    .expect("key");
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let answers = t.0.join("answers");
    let r = harness(
        &[
            "eval",
            // The replies scripted here are the usual path's: searched and looked up (S455).
            "--direct",
            "off",
            "Demo",
            "--key",
            &key.display().to_string(),
            "--runs",
            "1",
            "--answers",
            &answers.display().to_string(),
            "--json",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let lines = json_lines(&r.out);
    let run = &lines[1];
    assert_eq!(run["kind"], "eval_run");
    let d = &run["document"];
    assert_eq!(d["slots"]["answered"], 1, "{d}");
    assert_eq!(
        d["anchored"], 1,
        "the claim past the slot's limit is left out: {d}"
    );
    let text = cc_office::docx_text(&std::fs::read(answers.join("run-1.docx")).expect("file"))
        .expect("text");
    assert!(
        text.contains("Helen Okafor decided the opening date."),
        "{text}"
    );
    assert!(!text.contains("14 March"), "{text}");
    // The requirement is scored on the one claim the file holds: six words, within the buyer's ten.
    let req = &run["requirements"]["Ok"];
    assert_eq!(req["answered"], 1, "{req}");
    assert_eq!(req["rows"][0]["words"], 6, "{req}");
    assert_eq!(req["within"], 1, "{req}");
}

#[test]
fn a_draft_section_slot_whose_ask_fails_is_left_empty_saying_why_and_nothing_is_written() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-draft-failed");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    // A second project over the same files, never mapped. Since S185 its ask is not refused for want of a
    // map; the stub has no answer scripted, so the ask fails at the host.
    let folder = demo_in(&t, "unmapped");
    assert_eq!(
        harness(
            &["project", "new", "Unmapped", "--folder", &folder],
            &kc,
            Some(&t)
        )
        .code,
        EXIT_OK
    );
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    copy_sample("template.docx", &keys.join("response.docx"));
    let key = keys.join("draft.key.md");
    std::fs::write(
        &key,
        document_key("kind: draft-section\nfile: response.docx"),
    )
    .expect("key");
    let before = stub.requests().len();
    let r = harness(
        &[
            "eval",
            // The replies scripted here are the usual path's: searched and looked up (S455).
            "--direct",
            "off",
            "Unmapped",
            "--key",
            &key.display().to_string(),
            "--runs",
            "1",
        ],
        &kc,
        Some(&t),
    );
    let _ = before;
    assert!(
        r.out.contains("Run 1 of 1: no answer (The model host")
            && r.out
                .contains("0 of 1 empty slot answered (left empty: 4 Price (")
            && r.out
                .contains("not written: the run gave no answer to write."),
        "{}\n{}",
        r.out,
        r.err
    );
}

#[test]
fn a_revise_clause_task_replaces_its_paragraph_as_a_tracked_change_and_keeps_a_private_log_to_scores()
 {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-revise");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let (_rt1, _s1) = system_one_host(&t, &kc);
    let keys = t.0.join("keys");
    std::fs::create_dir_all(&keys).expect("keys");
    let contract = keys.join("contract.docx");
    copy_sample("editor-spike/structured-marked.docx", &contract);
    let key = keys.join("revise.key.md");
    std::fs::write(
        &key,
        format!(
            "private: true\n\n{}",
            document_key(&format!(
                "kind: revise-clause\nfile: {}\nparagraph: 2",
                contract.display()
            ))
        ),
    )
    .expect("key");
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let answers = t.0.join("answers");
    let r = harness(
        &[
            "eval",
            // The replies scripted here are the usual path's: searched and looked up (S455).
            "--direct",
            "off",
            "Demo",
            "--key",
            &key.display().to_string(),
            "--runs",
            "1",
            "--answers",
            &answers.display().to_string(),
            "--json",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let lines = json_lines(&r.out);
    assert_eq!(
        lines[0]["makes"],
        serde_json::json!({"kind": "revise-clause", "file": contract.display().to_string(), "paragraph": 2})
    );
    let run = &lines[1];
    assert_eq!(run["kind"], "eval_run");
    assert_eq!(run["requirements"]["Ok"]["supported"], 1, "{run}");
    let d = &run["document"];
    assert_eq!(d["anchored"], 2, "{d}");
    assert_eq!(d["tracked"], true, "{d}");
    assert_eq!(d["check"]["opens"], true, "{d}");
    assert_eq!(d["check"]["lost"], serde_json::json!([]), "{d}");
    assert_eq!(lines[2]["written"], 1);
    assert_eq!(lines[2]["opened_cleanly"], 1);
    // The revised file reads back with the claims as the agent's insertion and the old paragraph as its
    // deletion, the other side's changes and comment kept.
    let revised = std::fs::read(answers.join("run-1.docx")).expect("the revised file");
    let m = cc_office::read_markup(&revised).expect("markup");
    let agent = |k: cc_office::MarkupKind| {
        m.items
            .iter()
            .filter(|i| i.kind == k && i.author.as_deref() == Some("Causal Companion"))
            .map(|i| i.text.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        agent(cc_office::MarkupKind::Insertion),
        ["Helen Okafor decided the opening date. The exhibition was to open on 14 March."]
    );
    assert_eq!(agent(cc_office::MarkupKind::Deletion).len(), 1);
    let comment = agent(cc_office::MarkupKind::Comment).join(" ");
    assert!(
        comment.starts_with("Asked: Who sets the opening date?"),
        "{comment}"
    );
    assert!(
        m.items
            .iter()
            .any(|i| i.author.as_deref() != Some("Causal Companion")),
        "the other side's kept"
    );
    // A private key's log keeps its scores: the file's check by its numbers and marks, never its path.
    let kept = lines
        .iter()
        .find(|l| l["kind"] == "eval_log")
        .and_then(|l| l["path"].as_str())
        .expect("the log");
    let log = std::fs::read_to_string(kept).expect("the log");
    for private in [
        "Who sets the opening date",
        "contract.docx",
        "run-1.docx",
        "Helen Okafor",
    ] {
        assert!(!log.contains(private), "{private} kept in the log:\n{log}");
    }
    let log: serde_json::Value = serde_json::from_str(&log).expect("JSON");
    let run = &log["lines"][1];
    assert_eq!(run["document"]["check"]["opens"], true, "{run}");
    assert_eq!(run["document"]["tracked"], true, "{run}");
    assert_eq!(log["lines"][0]["makes"]["kind"], "revise-clause");
}

#[test]
fn a_revised_paragraph_is_tracked_only_by_the_agents_change_inside_it() {
    let sample = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/docx/editor-spike/structured-marked.docx"),
    )
    .expect("sample");
    let revise = |bytes: &[u8], at: usize| {
        cc_office::replace_paragraph_tracked(
            bytes,
            &cc_office::ParagraphTarget::Index(at),
            "The opening date is the director's to set.",
            &cc_office::Revision::agent("2026-11-10T00:00:00Z"),
            None,
        )
        .expect("revised")
    };
    let m = cc_office::read_markup(&revise(&sample, 1)).expect("markup");
    assert!(tracked_at(&m, 1), "the revised paragraph");
    // The file holds the agent's change, but not in the paragraph a later run was to revise.
    let other = m
        .paragraphs
        .iter()
        .map(|p| p.index as usize)
        .find(|i| *i != 1)
        .expect("another paragraph");
    assert!(
        !tracked_at(&m, other),
        "paragraph {other} was never revised"
    );
    assert!(!tracked_at(&m, 9999), "no such paragraph");
}

#[test]
fn a_deck_task_builds_a_deck_of_the_supported_claims_each_anchored() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-deck");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let key = t.0.join("deck.key.md");
    std::fs::write(&key, document_key("kind: deck")).expect("key");
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &[
            "eval",
            // The replies scripted here are the usual path's: searched and looked up (S455).
            "--direct",
            "off",
            "Demo",
            "--key",
            &key.display().to_string(),
            "--runs",
            "1",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    // With no folder for answers the deck is checked as written, and with no System One the requirement
    // check is said not to have run while the file's own check stands.
    for words in [
        "Each run's task: build a deck; the file it writes is reopened in the core to see that it opens cleanly.\n",
        "\n  The file: 2 claims anchored to their sources; it opens cleanly as PowerPoint, all 2 anchors standing.\n",
        "\nThe file was written in 1 of 1 run and opened cleanly in 1, read whole in the core with every anchor standing.\n",
    ] {
        assert!(r.out.contains(words), "missing {words:?} in:\n{}", r.out);
    }
    // A response written elsewhere, scored with nothing asked, has the file's own check too.
    let response = t.0.join("drafted.docx");
    copy_sample("editor-spike/drafted-answer.docx", &response);
    std::fs::write(&key, document_key("kind: answer")).expect("key");
    let r = harness(
        &[
            "eval",
            // The replies scripted here are the usual path's: searched and looked up (S455).
            "--direct",
            "off",
            "Demo",
            "--key",
            &key.display().to_string(),
            "--response",
            &response.display().to_string(),
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(
        r.out
            .contains("\n  The file: it opens cleanly as Word, all 7 anchors standing.\n"),
        "{}",
        r.out
    );
}

#[test]
fn a_task_whose_file_cannot_be_used_is_refused_before_anything_is_asked() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-taskfile");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let key = t.0.join("missing.key.md");
    std::fs::write(&key, document_key("kind: draft-section\nfile: gone.docx")).expect("key");
    let before = stub.requests().len();
    let r = harness(
        &["eval", "Demo", "--key", &key.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    let gone = t.0.join("gone.docx");
    assert!(
        r.err
            .starts_with(&format!("The key's task cannot use {} (", gone.display())),
        "{}",
        r.err
    );
    assert!(
        r.err.contains("), so nothing was asked.\nCheck the key's '## Task' section names its file beside the key, or by its whole path, and that it is the Word or PowerPoint file the task needs."),
        "{}",
        r.err
    );
    // A revise-clause task whose paragraph the file does not hold.
    copy_sample("form.docx", &t.0.join("short.docx"));
    std::fs::write(
        &key,
        document_key("kind: revise-clause\nfile: short.docx\nparagraph: 999"),
    )
    .expect("key");
    let r = harness(
        &["eval", "Demo", "--key", &key.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert!(
        r.err
            .contains("was not found in the document), so nothing was asked."),
        "{}",
        r.err
    );
    // A draft-section task whose response document has no empty slot to fill, by the rules or by
    // System One's calls: every section of a drafted answer is written already.
    copy_sample(
        "editor-spike/drafted-answer.docx",
        &t.0.join("drafted.docx"),
    );
    std::fs::write(
        &key,
        document_key("kind: draft-section\nfile: drafted.docx"),
    )
    .expect("key");
    let r = harness(
        &["eval", "Demo", "--key", &key.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert!(
        r.err.contains(
            "(every slot it has is answered already, so there is no empty slot to fill), so nothing was asked."
        ),
        "{}",
        r.err
    );
    // An unknown kind is refused when the key is read.
    std::fs::write(&key, document_key("kind: poem")).expect("key");
    let r = harness(
        &["eval", "Demo", "--key", &key.display().to_string()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains("has no task kind it knows ('## Task' kind: answer, research, draft-section, revise-clause or deck)."),
        "{}",
        r.err
    );
    assert_eq!(stub.requests().len(), before, "nothing was asked");
}

// ---- Unattended runs on a signed allowlist (S069) ----

/// S069: `harness allowlist add` signs each entry it adds with the keychain's key, needing no data folder;
/// `show` lists the entries and says the signature holds.
#[test]
fn allowlist_add_signs_each_entry_and_show_lists_them() {
    let t = TempDir::new("allowlist-add");
    let kc = MockKeychain::new();
    let file = t.0.join("nightly.json").display().to_string();

    // Only the app's own tools are added: one whose class cannot be checked is refused, and no list made.
    let r = harness(
        &[
            "allowlist",
            "add",
            &file,
            "--tool",
            "delete_file",
            "--args",
            r#"{"path": "{p}"}"#,
        ],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        "delete_file was not added: it is not one of the app's own tools, so whether it can be undone cannot be checked, and no allowlist covers it.\nName one of the app's own tools, such as search_project. A tool the app gains can be listed once the app knows its class.\n"
    );
    assert!(!std::path::Path::new(&file).exists());
    // A host that is an address is refused; one in capitals is kept as a call's host is read.
    let r = harness(
        &[
            "allowlist",
            "add",
            &file,
            "--tool",
            "resolve",
            "--host",
            "https://search.example.org/",
        ],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("which is not one"), "{}", r.err);
    let r = harness(
        &[
            "allowlist",
            "add",
            &file,
            "--tool",
            "resolve",
            "--host",
            "Search.Example.org",
            "--args",
            r#"{"name": "{topic}", "kind": "person"}"#,
        ],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!(
            "Added to {file}: resolve on search.example.org with {{\"kind\":\"person\",\"name\":\"{{topic}}\"}}. Signed on this computer; it holds 1 entry.\n"
        )
    );
    let r = harness(
        &[
            "allowlist",
            "add",
            &file,
            "--tool",
            "search_project",
            "--args",
            r#"{"query": "{q}"}"#,
        ],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(r.out.ends_with("it holds 2 entries.\n"), "{}", r.out);
    let r = harness(
        &[
            "allowlist",
            "add",
            &file,
            "--tool",
            "search_project",
            "--args",
            r#"{"query": "{q}"}"#,
        ],
        &kc,
        None,
    );
    assert!(
        r.out
            .contains("already allows search_project on this computer"),
        "{}",
        r.out
    );

    assert!(
        kc.contains(cc_keychain::APPROVAL_KEY),
        "signed under the keychain's key, which the command reads and hands over (S106)"
    );
    let r = harness(&["allowlist", "show", &file], &kc, None);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        format!(
            "  resolve on search.example.org with {{\"kind\":\"person\",\"name\":\"{{topic}}\"}}  (the run fills topic)\n  search_project on this computer with {{\"query\":\"{{q}}\"}}  (the run fills q)\n{file}: 2 entries, signed on this computer. A run with nobody present may make these calls; any other pauses it.\n"
        )
    );
    let r = harness(&["allowlist", "show", &file, "--json"], &kc, None);
    let lines = json_lines(&r.out);
    assert_eq!(lines[0]["kind"], "allowlist_entry");
    assert_eq!(lines[0]["slots"], serde_json::json!(["topic"]));
    assert_eq!(lines[2]["kind"], "allowlist");
    assert_eq!(lines[2]["holds"], true);
}

/// S069: an allowlist edited by hand allows nothing: `show` says so and fails, `add` will not sign it
/// again, and `ask --allowlist` refuses before anything is asked.
#[test]
fn an_edited_allowlist_allows_nothing() {
    let (t, kc, _) = fixture("allowlist-edited");
    let file = t.0.join("list.json");
    let path = file.display().to_string();
    let r = harness(
        &[
            "allowlist",
            "add",
            &path,
            "--tool",
            "resolve",
            "--args",
            r#"{"name": "Ada Lovelace"}"#,
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);

    // A run on the list as signed starts with nobody present (and here finds no model to ask).
    let r = harness(
        &["ask", "Demo", "Who decided?", "--allowlist", &path],
        &kc,
        Some(&t),
    );
    assert!(
        r.out.starts_with(&format!(
            "Running with nobody present, on {path} (1 entry): a call outside it pauses the run.\nAsking Demo: Who decided?\n"
        )),
        "{}",
        r.out
    );

    let edited = std::fs::read_to_string(&file)
        .expect("kept")
        .replace("Ada Lovelace", "Ada Lovelacf");
    std::fs::write(&file, &edited).expect("edited");
    let r = harness(&["allowlist", "show", &path], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.out
            .ends_with("1 entry, but its signature does not hold.\n"),
        "{}",
        r.out
    );
    assert_eq!(
        r.err,
        "The allowlist was changed after it was signed, or signed on another computer, so it allows nothing.\nMake a new allowlist on this computer and add its entries again: each one added is signed.\n"
    );
    let r = harness(
        &["allowlist", "add", &path, "--tool", "web_search"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("so it allows nothing"), "{}", r.err);
    assert_eq!(
        std::fs::read_to_string(&file).expect("kept"),
        edited,
        "not signed again"
    );

    let r = harness(
        &["ask", "Demo", "Who decided?", "--allowlist", &path],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(r.out, "", "nothing was asked");
    assert!(r.err.contains("so it allows nothing"), "{}", r.err);

    // A list signed on another computer, under another key, does not hold here either.
    let other = t.0.join("other.json").display().to_string();
    let elsewhere = MockKeychain::new();
    harness(
        &["allowlist", "add", &other, "--tool", "resolve"],
        &elsewhere,
        None,
    );
    let r = harness(&["allowlist", "show", &other], &kc, None);
    assert_eq!(r.code, EXIT_FAILED);
}

/// S106: a list that is missing or cannot be read is said before the keychain is asked for the approval
/// key, by `allowlist show` and by `ask --allowlist`: a locked keychain is not what is reported, and no
/// approval key is made for a list that is not there.
#[test]
fn a_missing_or_unreadable_allowlist_is_said_before_the_approval_key_is_asked_for() {
    let t = TempDir::new("allowlist-order");
    let none = t.0.join("none.json").display().to_string();
    let broken = t.0.join("broken.json");
    std::fs::write(&broken, "not a list").expect("written");
    let broken = broken.display().to_string();

    let locked = MockKeychain::refusing("the keychain must not be asked");
    let r = harness(&["allowlist", "show", &none], &locked, None);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.starts_with("There is no allowlist at"), "{}", r.err);
    let r = harness(&["allowlist", "show", &broken], &locked, None);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("could not be read"), "{}", r.err);

    // On a run, the data's keys are read first, as for any ask; the approval key is not made.
    let (data, kc, _) = fixture("allowlist-order-ask");
    for file in [&none, &broken] {
        let r = harness(
            &["ask", "Demo", "Who decided?", "--allowlist", file],
            &kc,
            Some(&data),
        );
        assert_eq!(r.code, EXIT_FAILED);
        assert_eq!(r.out, "", "nothing was asked");
    }
    let r = harness(&["allowlist", "show", &none], &kc, None);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        !kc.contains(cc_keychain::APPROVAL_KEY),
        "no approval key is made for a list that is not there"
    );
}

/// S069: `harness allowlist` parses: an entry's arguments are a JSON object, the host defaults to this
/// computer, a missing list is said, and `ask` takes `--allowlist FILE`.
#[test]
fn allowlist_commands_parse() {
    let t = TempDir::new("allowlist-parse");
    let kc = MockKeychain::new();
    let file = t.0.join("l.json").display().to_string();
    let r = harness(
        &[
            "allowlist",
            "add",
            &file,
            "--tool",
            "web_search",
            "--args",
            r#"["x"]"#,
        ],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_USAGE);
    assert!(
        r.err.contains("the arguments must be a JSON object"),
        "{}",
        r.err
    );
    let r = harness(
        &[
            "allowlist",
            "add",
            &file,
            "--tool",
            "web_search",
            "--args",
            "nope",
        ],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_USAGE);
    assert!(r.err.contains("the arguments are not JSON"), "{}", r.err);
    let r = harness(&["allowlist", "add", &file], &kc, None);
    assert_eq!(r.code, EXIT_USAGE, "a tool is needed");
    let r = harness(
        &[
            "allowlist",
            "add",
            &file,
            "--tool",
            "resolve",
            "--args",
            r#"{"name": "{not a slot}"}"#,
        ],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err
            .starts_with("resolve was not added: its arguments hold"),
        "{}",
        r.err
    );

    let r = harness(&["allowlist", "add", &file, "--tool", "resolve"], &kc, None);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.contains("resolve on this computer with {}"),
        "{}",
        r.out
    );

    let r = harness(
        &[
            "allowlist",
            "show",
            &t.0.join("none.json").display().to_string(),
        ],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.starts_with("There is no allowlist at"), "{}", r.err);

    let parsed = Args::try_parse_from(["harness", "ask", "Demo", "Who?", "--allowlist", "l.json"])
        .expect("parses");
    assert!(matches!(
        parsed.action,
        Some(Action::Ask { allowlist: Some(ref f), .. }) if f == std::path::Path::new("l.json")
    ));
    let help = harness(&["allowlist", "--help"], &kc, None);
    assert!(
        help.out.contains("add") && help.out.contains("show"),
        "{}",
        help.out
    );
}

#[test]
fn a_map_whose_files_were_read_outside_the_sandbox_says_so_after_what_it_mapped() {
    let said = |report: &MapReport| {
        let mut lines = Vec::new();
        say_report(report, &mut |l| lines.push(l));
        lines
    };
    let why =
        "Files were read in the app itself, outside the sandbox: its parser worker did not start.";
    let lines = said(&MapReport {
        files_seen: 2,
        parsed: 2,
        unconfined: Some(why.into()),
        ..MapReport::default()
    });
    let plain: Vec<String> = lines.iter().map(Line::plain).collect();
    assert_eq!(plain.len(), 2, "{plain:?}");
    assert!(
        plain[0].starts_with("Mapped 2 files: 2 parsed"),
        "{plain:?}"
    );
    assert_eq!(plain[1], why);
    let json = serde_json::to_value(&lines[1]).expect("json");
    assert_eq!(json["kind"], "read_unconfined");
    assert_eq!(json["words"], why);
    // A map read in the sandbox says nothing of it.
    let lines = said(&MapReport {
        files_seen: 2,
        parsed: 2,
        ..MapReport::default()
    });
    assert_eq!(lines.len(), 1);
    assert!(!matches!(lines[0], Line::ReadUnconfined { .. }));
}

// ---- S130 the app's own tailnet connection: `harness tailnet status|join|leave` ----

use cc_egress::testing::StandInTailnet;

/// What the command writes, kept, with the person signing in on another device once the link has
/// been printed.
struct SignsInOnSeeingTheLink {
    lib: StandInTailnet,
    /// Whether the person signs in at all: one who does not leaves the command to give up.
    signs_in: bool,
    seen: Vec<u8>,
}

/// How long a test's `harness tailnet join` waits for a sign-in nobody makes.
const SIGN_IN_GIVEN_UP_MS: u64 = 300;

impl std::io::Write for SignsInOnSeeingTheLink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.seen.extend_from_slice(buf);
        if self.signs_in && String::from_utf8_lossy(&self.seen).contains(StandInTailnet::LINK) {
            self.lib.approve();
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// [`harness_given`] over the stand-in tailnet library, the person signing in once they see the link.
fn harness_on_a_tailnet(
    args: &[&str],
    kc: &dyn Keychain,
    data: &TempDir,
    lib: &StandInTailnet,
    secret: &str,
) -> Ran {
    harness_on_a_tailnet_with(args, kc, data, lib, secret, true)
}

/// [`harness_on_a_tailnet`], with whether the person signs in when the link is shown.
fn harness_on_a_tailnet_with(
    args: &[&str],
    kc: &dyn Keychain,
    data: &TempDir,
    lib: &StandInTailnet,
    secret: &str,
    signs_in: bool,
) -> Ran {
    let secret = secret.to_string();
    let read = move || Ok(secret.clone());
    let env = Env {
        keychain: kc,
        hardware: None,
        default_data_dir: Some(data.0.clone()),
        read_secret: &read,
        parse_in_worker: false,
        tailnet: Some(TailnetEnv {
            library: std::sync::Arc::new(lib.clone()),
            look_every: std::time::Duration::from_millis(10),
            give_up_after: std::time::Duration::from_millis(SIGN_IN_GIVEN_UP_MS),
        }),
        deep_map: true,
    };
    let mut out = SignsInOnSeeingTheLink {
        lib: lib.clone(),
        signs_in,
        seen: Vec::new(),
    };
    let mut err = Vec::new();
    let argv = std::iter::once("harness").chain(args.iter().copied());
    let code = run(argv, &env, &mut out, &mut err);
    Ran {
        code,
        out: String::from_utf8(out.seen).expect("utf-8"),
        err: String::from_utf8(err).expect("utf-8"),
    }
}

#[test]
fn tailnet_join_prints_the_link_and_its_code_waits_for_the_sign_in_and_status_says_on() {
    let (t, kc, _) = fixture("tailnet-join");
    let lib = StandInTailnet::new();
    let r = harness_on_a_tailnet(&["tailnet", "status"], &kc, &t, &lib, "");
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "Not joined. Hosts on a tailnet are reached through the Tailscale app on this computer, while it runs.\n"
    );

    let r = harness_on_a_tailnet(&["tailnet", "join"], &kc, &t, &lib, "");
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.starts_with(
            "Signing in: open the link, or scan the code, on a device already signed in to Tailscale. \
             The app never asks for your password.\n\n  https://login.tailnet.example/a/1a2b3c4d\n\n"
        ),
        "{}",
        r.out
    );
    // The code, two rows of modules to a line inside its clear margin: 21 modules and 4 each side.
    let code: Vec<&str> = r.out.lines().filter(|l| l.contains('█')).collect();
    assert_eq!(code.len(), 15, "{}", r.out);
    assert!(
        code.iter().all(|l| l.chars().count() == 2 + 29),
        "{}",
        r.out
    );
    assert!(code[0].trim().chars().all(|c| c == '█'), "the clear margin");
    assert!(
        r.out
            .trim_end()
            .ends_with("On, as causal-companion at 100.64.0.1."),
        "{}",
        r.out
    );
    assert_eq!(lib.starts().len(), 1);
    assert_eq!(lib.starts()[0].1, None);

    // Another run goes on from the kept keys: on again, nobody signing in.
    let r = harness_on_a_tailnet(&["tailnet", "status", "--json"], &kc, &t, &lib, "");
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines = json_lines(&r.out);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["kind"], "tailnet");
    assert_eq!(lines[0]["state"], "on");
    assert_eq!(lines[0]["available"], true);
    assert_eq!(lines[0]["joined"], true);
    assert_eq!(lines[0]["name"], "causal-companion");
    assert_eq!(lines[0]["address"], "100.64.0.1");
    assert_eq!(lines[0]["words"], "On, as causal-companion at 100.64.0.1.");
    assert_eq!(lib.starts()[1], (lib.starts()[0].0.clone(), None));

    let r = harness_on_a_tailnet(&["tailnet", "leave"], &kc, &t, &lib, "");
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "Left the tailnet: the app's own connection is stopped and its keys are deleted. This computer \
         stays in your tailnet's list of machines until you remove it there.\n"
    );
    let r = harness_on_a_tailnet(&["tailnet", "status"], &kc, &t, &lib, "");
    assert!(r.out.starts_with("Not joined."), "{}", r.out);
    assert_eq!(lib.starts().len(), 2, "nothing starts once left");
}

#[test]
fn tailnet_join_takes_an_auth_key_from_standard_input_and_never_prints_or_keeps_it() {
    let (t, kc, _) = fixture("tailnet-key");
    let lib = StandInTailnet::new();
    let r = harness_on_a_tailnet(
        &["tailnet", "join", "--auth-key-stdin"],
        &kc,
        &t,
        &lib,
        "tskey-auth-invented-0001\n",
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(r.out, "On, as causal-companion at 100.64.0.1.\n");
    assert!(!r.out.contains("tskey") && !r.err.contains("tskey"));
    assert_eq!(
        lib.starts()[0].1.as_deref(),
        Some("tskey-auth-invented-0001"),
        "the key as pasted, without its line end"
    );
    // The next run starts on the kept keys with no auth key: it was used once.
    let r = harness_on_a_tailnet(&["tailnet", "status"], &kc, &t, &lib, "");
    assert_eq!(r.out, "On, as causal-companion at 100.64.0.1.\n");
    assert_eq!(lib.starts()[1].1, None);
}

#[test]
fn tailnet_join_given_up_deletes_no_keys_of_a_connection_joined_before() {
    let (t, kc, _) = fixture("tailnet-again");
    let lib = StandInTailnet::new();
    let join = |signs_in: bool| {
        harness_on_a_tailnet_with(&["tailnet", "join"], &kc, &t, &lib, "", signs_in)
    };

    // A first sign-in nobody makes: the app has not joined and nothing was kept.
    let r = join(false);
    assert_ne!(r.code, EXIT_OK);
    assert!(r.out.contains(StandInTailnet::LINK), "{}", r.out);
    assert_eq!(
        r.err,
        "Nobody signed the app in to the tailnet within five minutes, so it has not joined and nothing \
         was kept.\nRun `harness tailnet join` again and open the link on a device already signed in to \
         Tailscale.\n"
    );
    let r = harness_on_a_tailnet(&["tailnet", "status"], &kc, &t, &lib, "");
    assert!(r.out.starts_with("Not joined."), "{}", r.out);

    // Joined, and then the tailnet asks for this computer to be signed in again.
    let r = join(true);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let kept = lib.starts().last().expect("a start").0.clone();
    lib.expire();
    let r = join(false);
    assert_ne!(r.code, EXIT_OK);
    assert!(
        r.out.starts_with(
            "The tailnet asks for this computer to be signed in again: open the link, or scan the code, \
             on a device already signed in to Tailscale. The app never asks for your password. Its keys \
             are kept until you leave.\n\n  https://login.tailnet.example/a/1a2b3c4d\n\n"
        ),
        "{}",
        r.out
    );
    assert_eq!(
        r.err,
        "Nobody signed the app in to the tailnet again within five minutes. It is still joined: its keys \
         are kept.\nRun `harness tailnet join` again and open the link on a device already signed in to \
         Tailscale, or `harness tailnet leave` to delete its keys.\n"
    );
    // Giving up deleted nothing: the next run starts on the same keys, and signing in goes on as
    // the same node.
    let r = harness_on_a_tailnet(&["tailnet", "status", "--json"], &kc, &t, &lib, "");
    let lines = json_lines(&r.out);
    assert_eq!(lines[0]["joined"], true);
    assert_eq!(lines[0]["state"], "signing-in");
    assert_eq!(lib.starts().last().expect("a start"), &(kept.clone(), None));
    let r = join(true);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.ends_with("On, as causal-companion at 100.64.0.1.\n"),
        "{}",
        r.out
    );
    assert!(lib.starts().iter().skip(1).all(|(keys, _)| keys == &kept));
}

#[test]
fn a_build_without_the_feature_says_it_cannot_join_a_tailnet_itself() {
    // A build with the feature has the real library, which a test never starts.
    if cfg!(feature = "tailnet") {
        return;
    }
    let (t, kc, _) = fixture("tailnet-none");
    let r = harness(&["tailnet", "status"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "This build of the app cannot join a tailnet itself. Hosts on a tailnet are reached through the \
         Tailscale app on this computer.\n"
    );
    let r = harness(&["tailnet", "join"], &kc, Some(&t));
    assert_ne!(r.code, EXIT_OK);
    assert!(
        r.err
            .contains("This build of the app cannot join a tailnet itself."),
        "{}",
        r.err
    );
}

// ---- S132 Private trust through the app's own tailnet connection asks once ----

/// A saved host given a name this computer's own lookup never finds (`.invalid` has no address), as a
/// tailnet name is while the Tailscale app is not running here; the stand-in tailnet has it as a peer,
/// so only the app's own connection reaches it. Returns the name.
fn only_through_the_connection(
    t: &TempDir,
    kc: &MockKeychain,
    lib: &StandInTailnet,
    stub: &StubServer,
) -> String {
    let keys = cc_keychain::unlock(kc, None, DataDirState::HasData).expect("keys");
    let person = PersonStore::open(
        &DataDir::new(&t.0),
        &Key::from_bytes(*keys.data_key.as_bytes()),
        keys.person_salt.as_bytes(),
    )
    .expect("person");
    let port = stub.host_port().port;
    let name = format!("spark-{port}.invalid");
    person
        .db()
        .exec(
            "UPDATE model_host SET base_url = ?1",
            &[cc_store::Val::from(format!("http://{name}:{port}"))],
        )
        .expect("renamed");
    lib.peer(&name, port, &stub.host_port());
    name
}

#[test]
fn trusting_a_host_through_the_apps_own_connection_gives_the_warning_and_takes_the_yes_once() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    script_probe(&stub);
    let t = TempDir::new("preview-trust");
    let kc = MockKeychain::new();
    let lib = StandInTailnet::new();
    let run =
        |args: &[&str]| harness_on_a_tailnet(args, &kc, &t, &lib, "tskey-auth-invented-0001\n");
    let id = format!("127-0-0-1-{}", stub.host_port().port);
    let r = run(&["host", "add", &stub.url()]);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = run(&["tailnet", "join", "--auth-key-stdin"]);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let folder = demo_folder();
    let r = run(&["project", "new", "Demo", "--folder", &folder, "--private"]);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);

    // Trusted when added, on this machine; now only the app's own connection finds it, over plain HTTP.
    let name = only_through_the_connection(&t, &kc, &lib, &stub);
    let address = format!("{name}:{}", stub.host_port().port);
    let warning = format!(
        "{address} is reached over plain HTTP through the app's own Tailscale connection. The library that makes \
         that connection is a preview whose encryption has not been independently checked, so what a Private \
         project sends to this host may not be protected on the way."
    );

    // The host says Private projects wait, with the warning and the way to say yes.
    let r = run(&["host", "list"]);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.contains(&format!(
            "\n  Private projects are not sent to it yet. {warning} Say yes only if you accept that for your Private \
             projects. A host behind HTTPS, or one reached through the Tailscale app on this computer, is not asked \
             about.\n  `harness host trust {id} --accept-preview` to say yes\n"
        )),
        "{}",
        r.out
    );
    let r = run(&["host", "list", "--json"]);
    let host = &json_lines(&r.out)[0];
    assert_eq!(host["trusted_for_private"], true);
    assert_eq!(host["private_waits"], true);

    // A Private project's question is refused, naming the host and the command that says yes.
    let r = run(&["ask", "Demo", "Who decided?"]);
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.err,
        format!(
            "Private projects are not sent to {address} yet, so nothing can act as the planner and answerer. It is \
             reached over plain HTTP through the app's own Tailscale connection, and the library that makes that \
             connection is a preview whose encryption has not been independently checked.\nIf you accept that for \
             your Private projects, run `harness host trust {id} --accept-preview`; or start the Tailscale app on \
             this computer, or use a host behind HTTPS.\n"
        )
    );

    // Trusting it without the yes gives the warning and changes nothing.
    let r = run(&["host", "trust", &id]);
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(r.out, "");
    assert_eq!(
        r.err,
        format!(
            "{warning}\nSay yes only if you accept that for your Private projects: run the command again with \
             --accept-preview. A host behind HTTPS, or one reached through the Tailscale app on this computer, is \
             not asked about.\n"
        )
    );
    let r = run(&["host", "trust", &id, "--json"]);
    assert_eq!(
        json_lines(&r.out)[0]["problem"],
        "models/preview-connection-risk"
    );
    assert_eq!(
        json_lines(&run(&["host", "list", "--json"]).out)[0]["private_waits"],
        true
    );

    // The yes, once: it is kept with the host, so taking the trust away and giving it again asks nothing.
    let r = run(&["host", "trust", &id, "--accept-preview"]);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(r.out, format!("{id} is trusted with Private projects.\n"));
    let host = json_lines(&run(&["host", "list", "--json"]).out)[0].clone();
    assert_eq!(host["trusted_for_private"], true);
    assert_eq!(host["private_waits"], false);
    assert_eq!(run(&["host", "trust", &id, "--off"]).code, EXIT_OK);
    let r = run(&["host", "trust", &id]);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(r.out, format!("{id} is trusted with Private projects.\n"));
    // --off takes no yes with it.
    assert_ne!(
        run(&["host", "trust", &id, "--off", "--accept-preview"]).code,
        EXIT_OK
    );
}

/// S082: `harness ask --research` researches the question: the run is planned as an inquiry, and what it
/// searched, read and took is printed after the answer, as its page in the project's Wiki says it.
/// It is kept in no chat.
#[test]
fn ask_research_plans_an_inquiry_and_prints_its_page_in_the_casebook() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("ask-research");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let chats = |stub: &StubServer| {
        stub.requests()
            .into_iter()
            .filter(|q| q.path == "/api/chat")
            .map(|q| String::from_utf8_lossy(&q.body).into_owned())
            .collect::<Vec<_>>()
    };
    let before = chats(&stub).len();
    let plan = r#"{"approach":"Find who decided the opening date.","look_for":["the decision"],"lookups":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"},{"name":"neighbourhood","args":{"node":"Helen Okafor"},"why":"what she decided"}],"queries":[],"sources":["the exhibition plan"]}"#;
    for reply in [plan, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &["ask", "Demo", "Who set the opening date?", "--research"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let told = chats(&stub);
    assert!(
        told[before].contains("the plan is the plan of an inquiry"),
        "the plan step is the inquiry's"
    );
    assert!(
        told[before + 1].contains("This task is research: an inquiry answered from the project")
    );
    let out = &r.out;
    for words in [
        "\nAnswer\n1. Helen Okafor decided the opening date. [1]\n",
        "\nKept in the project's Wiki as research/who-set-the-opening-date/ask-",
        "\n# Research: Who set the opening date?\n",
        "\n- Sources that bear: the exhibition plan.\n",
        "\n## Searches\n\nNo search of the web was asked for.\n",
        "\n## Pages read\n\nNo page was read from the web.\n",
        "\n### From the web\n\nNothing.\n",
        "\n### From the project's files\n\n- 01-exhibition-plan.md, ",
        ": Helen Okafor decided the opening date.\n",
    ] {
        assert!(out.contains(words), "missing {words:?} in:\n{out}");
    }
    // The answer is said before the page, whatever becomes of the page.
    assert!(
        out.find("\nAnswer\n") < out.find("\nKept in the project's Wiki as research/"),
        "{out}"
    );

    // An answer prints no such page; and research is kept in no chat, so it is refused with one.
    for reply in [PLAN, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(&["ask", "Demo", "Who set the opening date?"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(!r.out.contains("Wiki as research/"), "{}", r.out);
    for with in ["--chat", "--after=1"] {
        assert!(
            Args::try_parse_from(["harness", "ask", "Demo", "Who?", "--research", with]).is_err(),
            "--research with {with}"
        );
    }
    let parsed =
        Args::try_parse_from(["harness", "ask", "Demo", "Who?", "--research"]).expect("parses");
    assert!(matches!(
        parsed.action,
        Some(Action::Ask { research: true, .. })
    ));
}

/// S082: a key whose task is `kind: research` has its question researched, each run planned as an
/// inquiry, and its answer scored against the key as any answer's is.
#[test]
fn eval_researches_a_key_whose_task_is_research_and_scores_its_answer() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("eval-research");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let key = t.0.join("research.key.md");
    std::fs::write(&key, format!("{EVAL_KEY}\n## Task\n\nkind: research\n")).expect("key");
    let key = key.display().to_string();
    let chats = |stub: &StubServer| {
        stub.requests()
            .into_iter()
            .filter(|q| q.path == "/api/chat")
            .map(|q| String::from_utf8_lossy(&q.body).into_owned())
            .collect::<Vec<_>>()
    };
    let before = chats(&stub).len();
    let plan = r#"{"approach":"Find who decided the opening date.","look_for":["the decision"],"lookups":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"},{"name":"neighbourhood","args":{"node":"Helen Okafor"},"why":"what she decided"}],"queries":[],"sources":["the exhibition plan"]}"#;
    for reply in [plan, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &["eval", "Demo", "--key", &key, "--runs", "1"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    for words in [
        "\nEach run's task: research the question; it is planned as an inquiry, and its answer is scored as any answer's. Nobody is present, so a run that asks to search the web or read a page stops there with no answer. Each run's research page is removed once it has run, so no later run reads it.\n",
        "Run 1 of 1: 2 of 3 sentences covered (2 of 3 rows), 2 claims, verified, ",
    ] {
        assert!(r.out.contains(words), "missing {words:?} in:\n{}", r.out);
    }
    assert!(
        !r.out.contains("the file it writes"),
        "a research task writes no file:\n{}",
        r.out
    );
    let told = chats(&stub);
    assert!(
        told[before].contains("the plan is the plan of an inquiry"),
        "the run is planned as an inquiry"
    );
    // The run's research page is not left in the Wiki, where a later run of the spread would be
    // shown what this one took.
    assert!(research_pages(&t, &kc).is_empty());

    // A page a person's own research kept is not the eval's to remove.
    for reply in [plan, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &["ask", "Demo", "Who set the opening date?", "--research"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let kept = research_pages(&t, &kc);
    assert_eq!(kept.len(), 1, "{kept:?}");
    // A run is named by the second it starts in, and these scripted runs take less than one: the
    // eval's run must not be named as the person's was.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    for reply in [plan, EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &["eval", "Demo", "--key", &key, "--runs", "1"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert_eq!(research_pages(&t, &kc), kept);
}

/// The paths of the research pages in the demo project's Wiki.
fn research_pages(t: &TempDir, kc: &MockKeychain) -> Vec<String> {
    let unlocked = cc_keychain::unlock(kc, None, DataDirState::HasData).expect("keys");
    let keys = cc_app::Keys::new(
        *unlocked.data_key.as_bytes(),
        *unlocked.person_salt.as_bytes(),
    );
    let app = App::open(&t.0, &keys, IfMissing::Create, HOLDER).expect("open");
    let project = app.projects().expect("projects").remove(0);
    let store = app.open_project(&project.id).expect("project");
    store
        .db()
        .rows(
            "SELECT path FROM codex_page WHERE path LIKE 'research/%' ORDER BY path",
            &[],
        )
        .expect("pages")
        .iter()
        .map(|r| r.text(0).expect("path").to_string())
        .collect()
}

/// S082: a research run that gives no answer still prints its page, which is written however the run
/// ends; and the answer, when there is one, is said before the page.
#[test]
fn ask_research_prints_its_page_when_the_run_gives_no_answer() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("ask-research-no-answer");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let plan = r#"{"approach":"Find who decided the opening date.","look_for":["the decision"],"lookups":[{"name":"resolve","args":{"name":"Helen Okafor"},"why":"find her"},{"name":"neighbourhood","args":{"node":"Helen Okafor"},"why":"what she decided"}],"queries":[],"sources":["the exhibition plan"]}"#;
    // The plan, then a step that is no step at all, twice: the run fails with no answer.
    for reply in [plan, "neither a step", "nor this"] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &["ask", "Demo", "Who set the opening date?", "--research"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED, "{}\n{}", r.out, r.err);
    let out = &r.out;
    assert!(!out.contains("\nAnswer\n"), "{out}");
    for words in [
        "\nKept in the project's Wiki as research/who-set-the-opening-date/ask-",
        "\n# Research: Who set the opening date?\n",
        "\n- Sources that bear: the exhibition plan.\n",
        "\n## Searches\n\nNo search of the web was asked for.\n",
        "\n### From the project's files\n\nNothing.\n",
    ] {
        assert!(out.contains(words), "missing {words:?} in:\n{out}");
    }
    assert_eq!(research_pages(&t, &kc).len(), 1);
}

/// S048: the person-wide graph is shown with what each Shared project gives it, what was joined and
/// what waits for the person, who joins or parts a pair by its keys.
#[test]
fn the_person_wide_graph_is_shown_and_the_person_decides_a_pair_left_for_them() {
    use cc_graph::{PERSON_WIDE_LINE, PersonWide};
    let t = TempDir::new("person-graph");
    let kc = MockKeychain::new();
    {
        let keys = cc_keychain::unlock(&kc, None, DataDirState::Empty).expect("keys");
        let person = PersonStore::open(
            &DataDir::new(&t.0),
            &Key::from_bytes(*keys.data_key.as_bytes()),
            keys.person_salt.as_bytes(),
        )
        .expect("person");
        let r = harness(&["person-graph"], &kc, Some(&t));
        assert_eq!(r.code, EXIT_OK, "{}", r.err);
        assert_eq!(
            r.out,
            "Your person-wide graph is empty: a Shared project joins it when it is next mapped.\n"
        );
        let pw = PersonWide::open(&person).expect("person-wide");
        for (project, called) in [("One", "Helen Okafor"), ("Two", "Dr Helen Okafor")] {
            let p = person.create_project(project).expect("project");
            let store = person.open_project(&p.id, APP).expect("open");
            let graph = Graph::new(&store).expect("graph");
            graph
                .add_node(NewNode::new("PERSON", called))
                .expect("node");
            graph
                .add_node(NewNode::new("PERSON", "Ana Petrova"))
                .expect("node");
            pw.replace(&p.id, &graph.contribution().expect("read"))
                .expect("fed");
        }
        // System One was not sure of one pair, so it waits for the person; of the other it was
        // fairly sure they are two people, so it is kept and not listed.
        let (pairs, _) = pw.pairs(10).expect("pairs");
        assert_eq!(pairs.len(), 2);
        for p in &pairs {
            let probability = if p.a.name == "Ana Petrova" {
                0.02
            } else {
                0.55
            };
            pw.decide(p, probability, "System One", PERSON_WIDE_LINE)
                .expect("kept");
        }
    }

    let r = harness(&["person-graph"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    assert_eq!(lines.len(), 4, "{}", r.out);
    assert_eq!(
        lines[3],
        "System One judged 1 more pair different: it is not listed here, and not asked about again."
    );
    for project in ["One", "Two"] {
        let line =
            format!("{project} gives your person-wide graph 2 things and 0 links, with 0 quotes.");
        assert!(lines[..2].contains(&line.as_str()), "{}", r.out);
    }
    assert!(
        lines[2].contains(" may be the same: System One gave it a probability of 0.55; ")
            && lines[2].contains("Helen Okafor (person, in One)")
            && lines[2].contains("Dr Helen Okafor (person, in Two)")
            && lines[2].contains(" To decide: harness person-graph same \"")
            && lines[2].ends_with(", or different with the same four."),
        "{}",
        lines[2]
    );
    let r = harness(&["--json", "person-graph"], &kc, Some(&t));
    let unsure = json_lines(&r.out)
        .into_iter()
        .find(|l| l["kind"] == "person_wide_unsure")
        .expect("unsure");
    assert_eq!(unsure["probability"], 550);
    let pair: Vec<String> = ["project_a", "thing_a", "project_b", "thing_b"]
        .iter()
        .map(|k| unsure[*k].as_str().expect("text").to_string())
        .collect();
    let pair: Vec<&str> = pair.iter().map(String::as_str).collect();

    // A mistyped key decides nothing.
    let r = harness(
        &[
            "person-graph",
            "different",
            "One",
            "PERSON:nobody",
            "Two",
            "PERSON:dr helen okafor",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains(
            "Nothing with the key PERSON:nobody is in your person-wide graph from that project."
        ),
        "{}",
        r.err
    );

    // Parted: the pair leaves the list.
    let r = harness(
        &[&["person-graph", "different"], &pair[..]].concat(),
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "They are kept apart, and will not be put forward as the same again.\n"
    );
    let r = harness(&["person-graph"], &kc, Some(&t));
    assert_eq!(r.out.lines().count(), 3, "{}", r.out);

    // Joined by the person after all, and shown with its reason and how to part them.
    let r = harness(
        &[&["person-graph", "same"], &pair[..]].concat(),
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out
            .starts_with("Joined across your projects: joined by you: \""),
        "{}",
        r.out
    );
    let r = harness(&["person-graph"], &kc, Some(&t));
    let last = r.out.lines().nth(2).expect("a line");
    assert!(
        last.contains(" is the same as ")
            && last.contains(": joined by you: ")
            && last.contains(". To part them: harness person-graph different \""),
        "{last}"
    );
}

/// S104: what a chat turn's question taught the person's profile is said after the answer, each
/// thing with where to change it, and why something heard was not kept; for scripts, one object.
#[test]
fn what_a_question_taught_the_profile_is_said_in_plain_words() {
    let line = Line::Remembered {
        remembered: vec![
            "you like short answers".into(),
            "\"Always name the page.\"".into(),
        ],
        not_kept: Some("Not remembered: that sentence is longer than one may be.".into()),
    };
    assert_eq!(
        line.plain(),
        "Remembered: you like short answers. Change or remove it in the app, under Memory, About you.\n\
         Remembered: \"Always name the page.\". Change or remove it in the app, under Memory, About you.\n\
         Not remembered: that sentence is longer than one may be."
    );
    let json = serde_json::to_value(&line).expect("json");
    assert_eq!(json["kind"], "remembered");
    assert_eq!(json["remembered"][0], "you like short answers");
    let none = Line::Remembered {
        remembered: vec!["you like a formal tone".into()],
        not_kept: None,
    };
    assert!(
        serde_json::to_value(&none)
            .expect("json")
            .get("not_kept")
            .is_none()
    );
}

/// S104: `harness ask --chat` says what the turn's question taught the person's profile, after the
/// answer; for scripts it is a line of its own. An ask outside a chat is not heard and says nothing
/// of it.
#[test]
fn a_chat_turn_asked_from_the_command_line_says_what_it_remembered() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("ask-remembered");
    let kc = MockKeychain::new();
    mapped_demo(&stub, &t, &kc);
    let (_rt1, s1) = system_one_host(&t, &kc);
    let choice = |key: &str| serde_json::json!({"type": "choice", "probabilities": {key: 0.95, "none": 0.05}});
    s1.respond_json(
        "/v1/systemone",
        200,
        &serde_json::json!({"answers": {
            "said_1": choice("length_short"), "said_2": choice("other"),
            "said_3": {"type": "choice", "probabilities": {"none": 1.0}}}}),
    );
    let script = || {
        for reply in [PLAN, ANSWER, ANSWER] {
            stub.script_chat(ChatScript::answer(reply));
        }
    };
    script();
    let r = harness(
        &[
            "ask",
            "Demo",
            "Keep answers short. Who decided the opening date?",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    assert!(!r.out.contains("Remembered"), "{}", r.out);

    script();
    let r = harness(
        &[
            "ask",
            "Demo",
            "Keep answers short. Always name the page. Who decided the opening date?",
            "--chat",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let answer = r.out.find("\nAnswer\n").expect("an answer");
    let remembered = r
        .out
        .find(
            "Remembered: you like short answers. Change or remove it in the app, under Memory, About you.\n\
             Remembered: \"Always name the page.\". Change or remove it in the app, under Memory, About you.\n",
        )
        .unwrap_or_else(|| panic!("nothing remembered in:\n{}", r.out));
    assert!(answer < remembered, "after the answer:\n{}", r.out);

    // For scripts: one line, after the answer's. A later value for the same field is what is said.
    s1.respond_json(
        "/v1/systemone",
        200,
        &serde_json::json!({"answers": {"said_1": choice("length_detailed"),
            "said_2": {"type": "choice", "probabilities": {"none": 1.0}}}}),
    );
    script();
    let r = harness(
        &[
            "ask",
            "Demo",
            "Give detailed answers. Who decided the opening date?",
            "--chat",
            "--json",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let lines = json_lines(&r.out);
    let at = |kind: &str| lines.iter().position(|l| l["kind"] == kind);
    let line = at("remembered").unwrap_or_else(|| panic!("no remembered line in:\n{}", r.out));
    assert!(at("answer").expect("an answer") < line);
    assert_eq!(
        lines[line]["remembered"],
        serde_json::json!(["you like detailed answers"])
    );
    assert!(lines[line].get("not_kept").is_none());
}

/// S107: `harness recover` on a new computer, which has the data folder and none of its keys. A wrong
/// code says it doesn't match and changes nothing; the right one, read from standard input, restores the
/// data with its key wrapped under the new computer's hardware, and a new code replaces it, printed this
/// once. A computer that already unlocks the data recovers nothing.
#[test]
fn harness_recover_restores_the_data_on_a_new_computer_and_a_new_code_replaces_the_old() {
    use cc_keychain::{DATA_KEY, DATA_KEY_WRAPPED, MockHardwareKey, recovery};
    // The old computer's data, and the recovery code made for it as the app makes one.
    let (t, old_kc, _) = fixture("recover");
    let old = cc_keychain::unlock(&old_kc, None, DataDirState::HasData).expect("the old keys");
    let old_code = recovery::new_code(&t.0, &old.data_key, &old.person_salt)
        .expect("a code")
        .groups()
        .to_string();

    // The new computer: an empty keychain and a hardware key of its own.
    let (new_kc, hardware) = (MockKeychain::new(), MockHardwareKey::new());
    let run_with = |args: &[&str], typed: &str| {
        let typed = typed.to_string();
        let read = move || Ok(typed.clone());
        let env = Env {
            keychain: &new_kc,
            hardware: Some(&hardware),
            default_data_dir: Some(t.0.clone()),
            read_secret: &read,
            parse_in_worker: false,
            tailnet: None,
            deep_map: true,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let argv = std::iter::once("harness").chain(args.iter().copied());
        let code = run(argv, &env, &mut out, &mut err);
        Ran {
            code,
            out: String::from_utf8(out).expect("utf-8"),
            err: String::from_utf8(err).expect("utf-8"),
        }
    };
    let r = run_with(&["projects"], "");
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("Use your recovery code."), "{}", r.err);

    // A wrong code: mistyped, then one that is well formed and another folder's.
    let other = TempDir::new("recover-other");
    let others = recovery::new_code(
        &other.0,
        &cc_keychain::Secret32::from_bytes([1; 32]),
        &cc_keychain::Secret32::from_bytes([2; 32]),
    )
    .expect("another code")
    .groups()
    .to_string();
    for wrong in ["not a code", others.as_str()] {
        let r = run_with(&["recover"], wrong);
        assert_eq!(r.code, EXIT_FAILED, "{wrong}");
        assert!(r.err.contains("That code doesn't match."), "{}", r.err);
        assert_eq!(r.out, "");
    }
    assert!(!new_kc.contains(DATA_KEY) && !new_kc.contains(DATA_KEY_WRAPPED));
    assert!(
        recovery::open(&t.0, &old_code).is_ok(),
        "the old code still is the code"
    );

    // The right code, as a person types it, with the line's end.
    let typed = format!("{}\n", old_code.to_lowercase());
    let r = run_with(&["recover", "--json"], &typed);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines = json_lines(&r.out);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["kind"], "recovered");
    let new_code = lines[0]["code"].as_str().expect("the new code").to_string();
    assert_eq!(
        new_code.split('-').map(str::len).collect::<Vec<_>>(),
        [5; 7],
        "{new_code}"
    );
    assert_ne!(new_code, old_code);
    // Wrapped under the new computer's hardware, and said so.
    assert!(new_kc.contains(DATA_KEY_WRAPPED) && !new_kc.contains(DATA_KEY));
    assert!(
        lines[0]["protection"]
            .as_str()
            .is_some_and(|w| w.contains("wrapped by this computer's secure hardware")),
        "{}",
        r.out
    );
    // The new code replaced the old.
    assert_eq!(
        recovery::open(&t.0, &old_code),
        Err(recovery::RecoveryError::WrongCode)
    );
    assert!(recovery::open(&t.0, &new_code).is_ok());

    // The data is back on the new computer.
    let r = run_with(&["projects"], "");
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(r.out.starts_with("Demo  ("), "{}", r.out);

    // A computer that unlocks its data recovers nothing: the code is not even read, and stays the code.
    let r = run_with(&["recover"], &new_code);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains("This computer can already unlock your data"),
        "{}",
        r.err
    );
    assert!(recovery::open(&t.0, &new_code).is_ok());
    let r = harness(&["recover"], &old_kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("nothing to recover"), "{}", r.err);
}

/// S107: a computer has one keychain item for the data key, whichever data folder is opened. Where it
/// holds a key that works and opens other data, `harness recover` on a copied folder would leave that
/// data shut: it says so before the code is read and changes nothing, and goes ahead only with --yes.
#[test]
fn harness_recover_asks_before_replacing_a_key_that_opens_other_data() {
    use cc_keychain::{DATA_KEY, recovery};
    // A data folder copied from another computer, with its recovery file and the code kept for it.
    let (copied, old_kc, _) = fixture("recover-replace");
    let old = cc_keychain::unlock(&old_kc, None, DataDirState::HasData).expect("the old keys");
    let code = recovery::new_code(&copied.0, &old.data_key, &old.person_salt)
        .expect("a code")
        .groups()
        .to_string();
    // This computer: data of its own, opened by the key its keychain holds.
    let (own, kc, _) = fixture("recover-replace-own");
    let own_key = kc.get(DATA_KEY).expect("get").expect("its own key");

    let r = harness_given(&["recover"], &kc, Some(&copied), &code);
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(r.out, "");
    assert!(
        r.err
            .contains("already holds a key, and it opens other data")
            && r.err.contains("Nothing was changed.")
            && r.err.contains("`harness recover --yes`"),
        "{}",
        r.err
    );
    assert_eq!(kc.get(DATA_KEY).expect("get").expect("kept"), own_key);
    assert!(
        recovery::open(&copied.0, &code).is_ok(),
        "the code is still the code"
    );
    let r = harness(&["projects"], &kc, Some(&own));
    assert_eq!(r.code, EXIT_OK, "its own data still opens: {}", r.err);

    // With the person's yes the copied folder's key takes the keychain's place.
    let r = harness_given(&["recover", "--yes"], &kc, Some(&copied), &code);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_ne!(kc.get(DATA_KEY).expect("get").expect("kept"), own_key);
    let r = harness(&["projects"], &kc, Some(&copied));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    // What the yes was asked for: this computer's own data no longer opens with its keychain.
    let r = harness(&["projects"], &kc, Some(&own));
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
}

/// S107: in plain text the new code is printed once with what to do with it; a folder with no recovery
/// file, a locked keychain and a folder with no data each say so in their own words.
#[test]
fn harness_recover_says_the_new_code_in_words_and_why_it_cannot_recover() {
    use cc_keychain::recovery;
    let (t, old_kc, _) = fixture("recover-words");
    // No recovery file was ever made for this data: no code can open it.
    let new_kc = MockKeychain::new();
    let r = harness_given(
        &["recover"],
        &new_kc,
        Some(&t),
        "00000-00000-00000-00000-00000-00000-00000",
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("That code doesn't match."), "{}", r.err);
    let old = cc_keychain::unlock(&old_kc, None, DataDirState::HasData).expect("the old keys");
    let spare = TempDir::new("recover-words-spare");
    let well_formed = recovery::new_code(&spare.0, &old.data_key, &old.person_salt)
        .expect("a code")
        .groups()
        .to_string();
    let r = harness_given(&["recover"], &new_kc, Some(&t), &well_formed);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.err.contains("the data folder has no recovery file"),
        "{}",
        r.err
    );

    // A locked keychain is the person's to unlock: no code is read.
    let locked = MockKeychain::refusing("the keychain is locked");
    let r = harness_given(&["recover"], &locked, Some(&t), &well_formed);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("the keychain is locked"), "{}", r.err);

    // A folder with no data has nothing to recover into.
    let empty = TempDir::new("recover-words-empty");
    let r = harness_given(&["recover"], &new_kc, Some(&empty), &well_formed);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("There is no"), "{}", r.err);

    // With its file there, the code restores the data and the new one is said in words, once.
    let code = recovery::new_code(&t.0, &old.data_key, &old.person_salt)
        .expect("a code")
        .groups()
        .to_string();
    let r = harness_given(&["recover"], &new_kc, Some(&t), &code);
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.starts_with("Your data is restored on this computer."),
        "{}",
        r.out
    );
    assert!(
        r.out
            .contains("Your new recovery code, shown only this once: "),
        "{}",
        r.out
    );
    assert!(r.out.contains("The code you typed no longer works."));
    assert!(!r.out.contains(&code), "the old code is never printed");
}

// ---- S116: harness check-module ----

#[test]
fn check_module_runs_the_apps_validator_and_prints_every_problem() {
    let kc = MockKeychain::refusing("checking a module needs no keychain");
    let t = TempDir::new("check-module");
    let manifest = |extra: &str| {
        format!(
            r#"{{"id":"notes","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Notes","about":"An invented module.","overlays":[{{"name":"notes.ITEM","refines":"TASK"}}],"extraction":{{"guidance":"guidance.md"}}{extra}}}"#
        )
    };
    std::fs::write(t.0.join("module.json"), manifest("")).expect("manifest");
    std::fs::write(t.0.join("guidance.md"), "Record each item.").expect("guidance");
    let dir = t.0.to_string_lossy().into_owned();

    // With no data folder at all, a module that passes says so and exits 0.
    let r = harness(&["check-module", &dir], &kc, None);
    assert_eq!(r.code, EXIT_OK, "{}{}", r.out, r.err);
    assert!(
        r.out
            .contains("The module notes 1.0.0 (Notes, tier D) passes"),
        "{}",
        r.out
    );
    let lines = json_lines(&harness(&["check-module", &dir, "--json"], &kc, None).out);
    assert_eq!(lines[0]["kind"], "module_checked");
    assert_eq!(lines[0]["tier"], "D");

    // A redeclared base type, a kind under another apex, a missing file and a field the manifest does
    // not have: each printed, then their count, and exit 1.
    std::fs::write(
        t.0.join("module.json"),
        manifest(r#","sources":[],"reference":{"method":"method.md"}"#)
            .replace(
                r#"{"name":"notes.ITEM","refines":"TASK"}"#,
                r#"{"name":"PERSON","refines":"PERSON"},{"name":"notes.ITEM","refines":"TASK","apex":"IDENTITY"}"#,
            ),
    )
    .expect("manifest");
    let r = harness(&["check-module", &dir], &kc, None);
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert!(
        r.out
            .contains("overlays[0].name: PERSON redeclares a base type"),
        "{}",
        r.out
    );
    assert!(
        r.out.contains("overlays[1].apex: files notes.ITEM under IDENTITY, but its base type TASK is under OBJECT"),
        "{}",
        r.out
    );
    assert!(
        r.out.contains("reference.method: names method.md"),
        "{}",
        r.out
    );
    assert!(r.out.contains("3 problems in"), "{}", r.out);
    let r = harness(&["check-module", &dir, "--json"], &kc, None);
    assert_eq!(r.code, EXIT_FAILED);
    let lines = json_lines(&r.out);
    assert_eq!(lines.len(), 4);
    assert!(lines[..3].iter().all(|l| l["kind"] == "module_problem"));
    assert_eq!(lines[1]["field"], "overlays[1].apex");
    assert_eq!(lines[3]["kind"], "module_refused");
    assert_eq!(lines[3]["problems"], 3);

    // An unknown field is refused by its name; a folder with no manifest says so.
    std::fs::write(t.0.join("module.json"), manifest(r#","colour":"green""#)).expect("manifest");
    let r = harness(&["check-module", &dir], &kc, None);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.out.contains("colour: is not a manifest field"),
        "{}",
        r.out
    );
    let empty = TempDir::new("check-module-empty");
    let r = harness(&["check-module", &empty.0.to_string_lossy()], &kc, None);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.out.contains("module.json: could not be read"),
        "{}",
        r.out
    );
}

#[test]
fn every_module_the_app_carries_passes_check_module() {
    let kc = MockKeychain::refusing("checking a module needs no keychain");
    let modules = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../modules");
    for e in std::fs::read_dir(&modules).expect("modules").flatten() {
        if !e.path().join("module.json").is_file() {
            continue;
        }
        let r = harness(&["check-module", &e.path().to_string_lossy()], &kc, None);
        assert_eq!(r.code, EXIT_OK, "{}: {}", e.path().display(), r.out);
    }
}

// ---- S121: the starter templates, the worked examples and their validators ----

fn templates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates")
}

fn at(rel: &str) -> String {
    templates().join(rel).to_string_lossy().into_owned()
}

/// Every starter template and every build-one page's worked example passes the validator its author
/// runs, so the gate holds them; a folder added to `templates/` without a check here fails.
#[test]
fn every_starter_template_and_worked_example_passes_its_validator() {
    let kc = MockKeychain::refusing("checking a template needs no keychain");
    let checks: &[&[&str]] = &[
        &["check-module", "module"],
        &["check-module", "examples/student-research"],
        &["check-module", "examples/audit"],
        &["check-angle", "angle/angle.json", "--module", "module"],
        &[
            "check-angle",
            "examples/buyers-diligence/angle.json",
            "--module",
            "examples/audit",
        ],
        &["check-document-type", "document-type"],
        &["check-document-type", "examples/contract"],
        &["check-skill", "skill"],
        &["check-skill", "examples/chronology"],
    ];
    let mut checked = std::collections::BTreeSet::new();
    for c in checks {
        let args: Vec<String> = c
            .iter()
            .enumerate()
            .map(|(i, a)| {
                if i == 0 || a.starts_with("--") {
                    (*a).to_string()
                } else {
                    at(a)
                }
            })
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let r = harness(&args, &kc, None);
        assert_eq!(r.code, EXIT_OK, "{c:?}: {}{}", r.out, r.err);
        let depth = if c[1].starts_with("examples/") { 2 } else { 1 };
        checked.insert(c[1].split('/').take(depth).collect::<Vec<_>>().join("/"));
    }
    // The model host's template is a host's own setup, checked by `check-host` against a running host:
    // here, that its drop-in's placeholder is a private address, so a copy never answers everywhere.
    let dropin =
        std::fs::read_to_string(templates().join("model-host/ollama.service.d/override.conf"))
            .expect("the drop-in");
    let address = dropin
        .lines()
        .find_map(|l| l.strip_prefix("Environment=\"OLLAMA_HOST="))
        .and_then(|l| l.strip_suffix('"'))
        .expect("the drop-in sets OLLAMA_HOST");
    assert!(!address.starts_with("0.0.0.0"), "{address}");
    assert!(
        cc_models::plain_http_risk(&format!("http://{address}"))
            .expect("an address")
            .is_none(),
        "{address} is not on a private network"
    );
    assert!(templates().join("model-host/README.md").is_file());
    checked.insert("model-host".into());
    for top in ["", "examples/"] {
        for e in std::fs::read_dir(templates().join(top))
            .expect("templates")
            .flatten()
        {
            let name = format!("{top}{}", e.file_name().to_string_lossy());
            if e.path().is_dir() && name != "examples" {
                assert!(
                    checked.contains(&name),
                    "{name} is in templates/ but no validator checks it"
                );
            }
        }
    }
}

/// S121: `harness check-angle` runs the angle library's validator: every problem at once, against the
/// module given as a folder, or found among the app's own and those added to the data folder.
#[test]
fn check_angle_prints_every_problem_and_finds_the_module_it_sits_over() {
    let kc = MockKeychain::refusing("checking an angle needs no keychain");
    let t = TempDir::new("check-angle");
    let file = t.0.join("angle.json");
    let path = file.to_string_lossy().into_owned();
    let angle = |over: &str, extra: &str| {
        format!(
            r#"{{"id":"second-look","name":"Second look","handle":"@second-look","over":"{over}","chatFraming":"Answer as a second reader."{extra}}}"#
        )
    };

    // Over a module the app carries, found with no folder given and no data folder at all.
    std::fs::write(
        &file,
        angle("org", r#","focusTypes":["org.OFFER","PERSON"]"#),
    )
    .expect("angle");
    let r = harness(&["check-angle", &path], &kc, None);
    assert_eq!(r.code, EXIT_OK, "{}{}", r.out, r.err);
    assert_eq!(
        r.out,
        format!(
            "The angle second-look (@second-look) over org passes the validator: the angle library would take {path}.\n"
        )
    );
    let lines = json_lines(&harness(&["--json", "check-angle", &path], &kc, None).out);
    assert_eq!(lines[0]["kind"], "angle_checked");
    assert_eq!(lines[0]["over"], "org");

    // Every problem at once, then their count, and exit 1: first those of its shape, then those across
    // its fields and its module.
    std::fs::write(&file, angle("org", r#","default":true,"overlays":[]"#)).expect("angle");
    let r = harness(&["check-angle", &path], &kc, None);
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    for words in [
        "overlays: an angle never carries this",
        "default: only a module's own angle is its default",
    ] {
        assert!(r.out.contains(words), "{words}: {}", r.out);
    }
    assert!(
        r.out.ends_with(&format!(
            "2 problems in {path}: the app would refuse this angle.\n"
        )),
        "{}",
        r.out
    );
    std::fs::write(
        &file,
        angle(
            "org",
            r#","arc":"year-end","focusTypes":["org.SELLS","org.NOTHING"]"#,
        )
        .replace("@second-look", "second"),
    )
    .expect("angle");
    let r = harness(&["--json", "check-angle", &path], &kc, None);
    assert_eq!(r.code, EXIT_FAILED);
    let lines = json_lines(&r.out);
    assert_eq!(lines.len(), 5, "{}", r.out);
    assert!(lines[..4].iter().all(|l| l["kind"] == "check_problem"));
    assert_eq!(lines[0]["field"], "handle");
    assert_eq!(lines[1]["field"], "arc");
    assert_eq!(lines[2]["field"], "focusTypes[0]");
    assert_eq!(lines[3]["field"], "focusTypes[1]");
    assert_eq!(lines[4]["kind"], "check_refused");
    assert_eq!(lines[4]["what"], "angle");

    // A module the person added to the data folder is found there; one given as a folder is checked
    // first, and named when it is itself refused.
    let data = TempDir::new("check-angle-data");
    let ledger = data.0.join("modules/ledger");
    std::fs::create_dir_all(&ledger).expect("module folder");
    let manifest = r#"{"id":"ledger","version":"1.0.0","tier":"D","publisher":"An invented publisher","title":"Ledger","about":"An invented module.","arcs":{"review":[{"id":"a","title":"A","brief":"B"}]}}"#;
    std::fs::write(ledger.join("module.json"), manifest).expect("manifest");
    std::fs::write(&file, angle("ledger", r#","arc":"review""#)).expect("angle");
    let r = harness(&["check-angle", &path], &kc, None);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.out
            .contains("over: names ledger, which is not among the modules that load here"),
        "{}",
        r.out
    );
    let r = harness(&["check-angle", &path], &kc, Some(&data));
    assert_eq!(r.code, EXIT_OK, "{}", r.out);
    let r = harness(
        &["check-angle", &path, "--module", &ledger.to_string_lossy()],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.out);
    std::fs::write(ledger.join("module.json"), manifest.replace("1.0.0", "one")).expect("manifest");
    let r = harness(
        &["check-angle", &path, "--module", &ledger.to_string_lossy()],
        &kc,
        None,
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.out
            .contains("is refused, at version: \"one\" is not a version"),
        "{}",
        r.out
    );
}

/// S121: `harness check-document-type` runs the document type library's validator and opens the
/// template as the app opens every template.
#[test]
fn check_document_type_prints_every_problem_and_opens_its_template() {
    let kc = MockKeychain::refusing("checking a document type needs no keychain");
    let t = TempDir::new("check-document-type");
    let dir = t.0.to_string_lossy().into_owned();
    let contract = templates().join("examples/contract");
    std::fs::copy(contract.join("contract.dotx"), t.0.join("house.dotx")).expect("template");
    let entry = |extra: &str| {
        format!(
            r#"{{"name":"Meeting note","recognise":"A note of a meeting: who came, what was decided.","fields":[{{"name":"attendees","kind":{{"entity":"PERSON"}}}}],"template":"house.dotx"{extra}}}"#
        )
    };
    std::fs::write(t.0.join("document-type.json"), entry("")).expect("type");
    let r = harness(&["check-document-type", &dir], &kc, None);
    assert_eq!(r.code, EXIT_OK, "{}{}", r.out, r.err);
    assert_eq!(
        r.out,
        format!(
            "The document type Meeting note (1 field, written in house.dotx) passes the validator: the document type library would take {dir}.\n"
        )
    );

    // A template that does not open, and a field and a level the library refuses: every one, and exit 1.
    std::fs::write(t.0.join("house.dotx"), b"not a template").expect("template");
    std::fs::write(
        t.0.join("document-type.json"),
        entry(r#","sensitivity":"public""#)
            .replace(r#""entity":"PERSON""#, r#""entity":"org.OFFER""#),
    )
    .expect("type");
    let r = harness(&["check-document-type", &dir], &kc, None);
    assert_eq!(r.code, EXIT_FAILED, "{}", r.out);
    assert!(
        r.out
            .contains("sensitivity: \"public\" is not project or a higher level"),
        "{}",
        r.out
    );
    assert!(r.out.contains("1 problem in"), "{}", r.out);
    std::fs::write(
        t.0.join("document-type.json"),
        entry("").replace(r#""entity":"PERSON""#, r#""entity":"org.OFFER""#),
    )
    .expect("type");
    let r = harness(&["--json", "check-document-type", &dir], &kc, None);
    assert_eq!(r.code, EXIT_FAILED);
    let lines = json_lines(&r.out);
    assert_eq!(lines.len(), 2, "{}", r.out);
    assert_eq!(lines[0]["field"], "fields[0].kind");
    assert_eq!(lines[1]["what"], "document type");
    std::fs::write(t.0.join("document-type.json"), entry("")).expect("type");
    let r = harness(&["check-document-type", &dir], &kc, None);
    assert_eq!(r.code, EXIT_FAILED);
    assert!(
        r.out.starts_with("template: This template can't be used"),
        "{}",
        r.out
    );
}

/// S121: `harness check-host` runs the add-host check against a stand-in host and saves nothing; a host
/// already in the pool is refused, one host, one entry.
#[test]
fn check_host_checks_as_adding_does_and_saves_nothing() {
    let (_rt, stub) = stub_host("stub:1b");
    let t = TempDir::new("check-host");
    let kc = MockKeychain::new();
    let url = stub.url();
    let r = harness(&["check-host", &url], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}{}", r.out, r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    assert_eq!(
        lines[0],
        format!(
            "Ollama 0.40.13 answers at {url}, holding 1 model: the app would add it. Nothing was saved or measured."
        )
    );
    assert!(lines[1].starts_with("  stub:1b  "), "{}", lines[1]);
    assert!(lines[1].ends_with("loaded now"), "{}", lines[1]);
    let listed = harness(&["host", "list"], &kc, Some(&t));
    assert_eq!(
        listed.out,
        "No model hosts yet. Add one with `harness host add <address>`.\n"
    );
    let lines = json_lines(&harness(&["--json", "check-host", &url], &kc, Some(&t)).out);
    assert_eq!(lines[0]["kind"], "host_checked");
    assert_eq!(lines[1]["kind"], "host_model");
    assert_eq!(lines[1]["loaded"], true);

    script_probe(&stub);
    let r = harness(&["host", "add", &url], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let id = format!("127-0-0-1-{}", stub.host_port().port);
    let r = harness(&["check-host", &url], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert_eq!(
        r.out,
        format!(
            "{url} is already in the pool, as {id}: one host, one entry. `harness host measure {id}` measures it again.\n"
        )
    );

    // Plain HTTP outside a private network is asked about, as adding is.
    let r = harness(&["check-host", "http://8.8.8.8:11434"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("8.8.8.8:11434"), "{}", r.err);
}

// ---- S120: harness types ----

/// S120: `harness types add` keeps a type in the library with its fields, level, template, sources and
/// marking, a macro-enabled template refused and the type kept without it; `types take` copies one into
/// a project, `types list` gives both, `types correct` refuses a document the project lacks, and
/// `types suggest` with no decision model says "Choose a type".
#[test]
fn harness_types_adds_lists_takes_and_corrects() {
    let (t, kc, _) = fixture("types");
    let docx = cc_office::write_docx(
        &cc_office::DocumentDraft {
            title: "House".into(),
            sections: vec![],
            run: None,
            harness: None,
        },
        None,
    )
    .expect("a document");
    let house = t.0.join("House.docx");
    std::fs::write(&house, &docx).expect("template");
    let r = harness(
        &[
            "types",
            "add",
            "--name",
            "Meeting note",
            "--recognise",
            "Notes of a meeting.",
            "--field",
            "held on:date:required",
            "--field",
            "outcome:oneOf:agreed|deferred",
            "--private",
            "--template",
            &house.to_string_lossy(),
            "--sources",
            "footnotes",
            "--marking",
            "footer",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "Meeting note (own.meeting-note) is in your library.\n"
    );
    let macros = t.0.join("Log.dotm");
    std::fs::write(&macros, &docx).expect("template");
    let r = harness(
        &[
            "types",
            "add",
            "--name",
            "Field log",
            "--recognise",
            "A log kept outdoors.",
            "--template",
            &macros.to_string_lossy(),
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out
            .contains("is in your library, without its template. This template can't be used:"),
        "{}",
        r.out
    );
    let r = harness(
        &[
            "types",
            "add",
            "--name",
            "Bad",
            "--recognise",
            "x",
            "--field",
            "count",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);

    let lines = json_lines(&harness(&["types", "list", "--json"], &kc, Some(&t)).out);
    assert_eq!(lines.len(), 2);
    let note = lines
        .iter()
        .find(|l| l["id"] == "own.meeting-note")
        .expect("listed");
    assert_eq!(note["kind"], "document_type");
    assert_eq!(note["fields"][0], "held on:date:required");
    assert_eq!(note["fields"][1], "outcome:oneOf:agreed|deferred");
    assert_eq!(note["level"], "Private");
    assert_eq!(note["sources"], "footnotes");
    assert_eq!(note["marking"], "footer");
    assert_eq!(note["template"], "House.docx");

    let r = harness(
        &["types", "take", "Demo", "own.meeting-note"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out
            .starts_with("Demo holds Meeting note (own.meeting-note)"),
        "{}",
        r.out
    );
    let lines = json_lines(&harness(&["types", "list", "Demo", "--json"], &kc, Some(&t)).out);
    assert_eq!(lines[0]["id"], "own.meeting-note");
    assert_eq!(lines[0]["held"], true);
    assert_eq!(lines[1]["held"], false);

    let r = harness(
        &["types", "correct", "Demo", "nowhere.md", "own.meeting-note"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_FAILED);
    assert!(r.err.contains("has no document nowhere.md"), "{}", r.err);
    let r = harness(&["types", "suggest", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out
            .starts_with("Demo: Choose a type: the suggestion needs"),
        "{}",
        r.out
    );
}

/// S237: `--kind`, `--open` and `--selection` say what the window says of a task; what cannot be said is
/// refused before anything is asked, naming what to give.
#[test]
fn ask_as_the_window_refuses_a_kind_there_is_not_an_edit_with_no_file_and_a_file_it_cannot_read() {
    let problem = |r: Result<Option<AsWindow>, HarnessError>| match r {
        Err(HarnessError::App(AppError::Work(e))) => e.problem,
        other => panic!("expected a refusal, got {other:?}"),
    };
    assert!(as_window(None, None, None).unwrap().is_none());
    assert_eq!(
        as_window(Some("draft"), None, None).unwrap(),
        Some((Some(cc_core::TaskKind::Draft), None))
    );
    assert_eq!(
        problem(as_window(Some("poem"), None, None)),
        "harness/no-such-kind"
    );
    assert_eq!(
        problem(as_window(Some("edit"), None, None)),
        "harness/edit-needs-open"
    );
    let dir = TempDir::new("ask-as-window");
    let missing = dir.0.join("Missing.docx");
    assert_eq!(
        problem(as_window(Some("edit"), Some(&missing), None)),
        "harness/open-not-read"
    );
    // A Word file reads in the window's words, with what is selected; words it does not hold are refused.
    let report = dir.0.join("Report.docx");
    let draft = cc_office::DocumentDraft {
        title: String::new(),
        sections: vec![cc_office::Section {
            heading: "Risks".into(),
            paragraphs: vec![cc_office::Paragraph::plain("The cases may be late.")],
        }],
        run: None,
        harness: None,
    };
    std::fs::write(&report, cc_office::write_docx(&draft, None).unwrap()).unwrap();
    let (kind, open) = as_window(Some("edit"), Some(&report), Some("The cases may be late."))
        .unwrap()
        .unwrap();
    assert_eq!(kind, Some(cc_core::TaskKind::Edit));
    let open = open.unwrap();
    assert!(
        open.starts_with(
            "File: Report.docx\nOutline: Risks\nThe cursor is in the section: Risks\n"
        )
    );
    assert!(open.contains("Selected, what \"this\" means: The cases may be late.\n"));
    assert_eq!(
        problem(as_window(None, Some(&report), Some("Not in it"))),
        "harness/open-not-read"
    );
}

/// S237: a run's timing reads call by call, a call the host did not count saying so.
#[test]
fn timing_says_each_call_and_not_counted_for_a_host_that_gave_no_count() {
    let call = |role: &str, tokens: Option<(u32, u32)>| cc_app::timing::CallTiming {
        at: 4.0,
        role: role.into(),
        model: "a-model".into(),
        host: "a-host:8888".into(),
        think: true,
        seconds: 31.5,
        tokens_in: tokens.map(|t| t.0),
        tokens_out: tokens.map(|t| t.1),
        cached: false,
        finished: tokens.is_some(),
        system_chars: 100,
        schema_chars: 50,
        prompt_chars: 850,
        sections: vec![("task".into(), 50), ("material".into(), 800)],
    };
    let words = timing_words(
        70.0,
        &[call("Planner", Some((300, 40))), call("Drafter", None)],
    );
    assert!(words.starts_with("Timing: 70 s in all; 2 chat-model calls took 63 s between them.\n"));
    assert!(words.contains("300 tokens in, 40 out, thinking  prompt 1000 chars (task 50, material 800, system 100, schema 50)"));
    assert!(words.contains("Drafter"));
    assert!(words.contains("tokens not counted, thinking, did not finish"));
}

/// S458: the scoreboard counts what the chat model was sent, in all and to write the answer; a host
/// that gave no count leaves it not counted, and a run that asked no chat model sent none.
#[test]
fn what_the_chat_model_was_sent_is_counted_or_said_not_to_be() {
    let call = |what: &str, tokens: Option<u32>| cc_app::ChatSent {
        what: what.into(),
        chars: 900,
        tokens,
    };
    let counted = eval::sent_tokens(&[
        call("plan", Some(700)),
        call("write", Some(300)),
        call("check", Some(120)),
    ]);
    assert_eq!(
        (counted.calls, counted.chat, counted.write),
        (3, Some(1120), Some(300))
    );
    assert_eq!(
        sent_words(counted.calls, counted.chat, counted.write),
        "The chat model was sent 1120 tokens in 3 calls; the writing of the answer, 300 tokens."
    );
    // A check the host did not count leaves the total not counted; the writing's own count stands.
    let partly = eval::sent_tokens(&[call("write", Some(300)), call("check", None)]);
    assert_eq!((partly.chat, partly.write), (None, Some(300)));
    assert_eq!(
        sent_words(partly.calls, partly.chat, partly.write),
        "The chat model was sent tokens not counted in 2 calls; the writing of the answer, 300 tokens."
    );
    let none = eval::sent_tokens(&[]);
    assert_eq!((none.calls, none.chat, none.write), (0, Some(0), Some(0)));
    assert_eq!(
        sent_words(0, Some(0), Some(0)),
        "The chat model was not asked."
    );
}

/// S356: the check that each claim cites a passage the run was shown is named as cited, in the window's
/// words, and never as "checked" or "backed", which is the fact-by-fact check's to say.
#[test]
fn the_citation_check_is_named_as_cited_and_never_as_checked() {
    let line = |supported: u32, unsupported: u32| {
        frame_words(
            &Frame::Verified {
                verified: unsupported == 0,
                supported,
                unsupported,
            },
            None,
        )
    };
    assert_eq!(
        line(10, 0),
        "Sources cited: 10 of 10 claims cite a passage the run was shown."
    );
    assert_eq!(
        line(1, 0),
        "Sources cited: 1 of 1 claim cites a passage the run was shown."
    );
    assert_eq!(
        line(9, 1),
        "Sources cited: 9 of 10 claims cite a passage the run was shown."
    );
}

/// S365: `harness project categories` lists a project's own kinds of link with where each stands,
/// and says so plainly when it has none; `harness project category` takes only the three decisions,
/// and names a category that is not there.
#[test]
fn the_links_classified_by_decision_are_listed_from_the_command_line() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("proposals");
    let kc = MockKeychain::new();
    wholly_mapped_demo(&stub, &t, &kc);
    let r = harness(&["project", "proposals", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "Demo has no link classified by the decision model: a map classifies links where a decision model is set up.\n"
    );
    // A claim kept apart from the map, and a link of it, as they are listed.
    let held = Line::ProposalListed {
        from: "The March flood".into(),
        link: "CAUSED".into(),
        category: None,
        to: "East gallery closure".into(),
        stance: "denied",
        speaker: "by the document itself",
        written: false,
        why: "the source says it is not so".into(),
        quote: Some("the flood did not close the gallery".into()),
        path: "notes/flood.md".into(),
        figures: serde_json::json!({"fits": 0.9, "stance": "denied"}),
    };
    assert_eq!(
        held.plain(),
        "The March flood  CAUSED  East gallery closure\n  A proposal, not a link, because the source says it is not so: denied, by the document itself.\n  In notes/flood.md: \"the flood did not close the gallery\""
    );
    let written = Line::ProposalListed {
        from: "Harbour Board".into(),
        link: "CONCERNS".into(),
        category: Some("RESPONDED_TO".into()),
        to: "The March flood".into(),
        stance: "stated as fact",
        speaker: "by the document itself",
        written: true,
        why: "every check passed".into(),
        quote: None,
        path: "notes/flood.md".into(),
        figures: serde_json::Value::Null,
    };
    assert_eq!(
        written.plain(),
        "Harbour Board  CONCERNS (RESPONDED_TO)  The March flood\n  A link of the map: stated as fact, by the document itself."
    );
    // A script reads the figures the policy read (S376).
    let v = serde_json::to_value(&held).unwrap();
    assert_eq!(v["kind"], "proposal_listed");
    assert_eq!(v["figures"]["fits"], 0.9);
    assert_eq!(v["figures"]["stance"], "denied");
}

#[test]
fn a_projects_own_categories_are_listed_and_decided_from_the_command_line() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    let t = TempDir::new("categories");
    let kc = MockKeychain::new();
    wholly_mapped_demo(&stub, &t, &kc);

    let r = harness(&["project", "categories", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "Demo has no category of its own: its links use the kinds every project has. A map adds one when the folder shows a kind of relationship none of them names.\n"
    );
    let r = harness(
        &["project", "category", "Demo", "SPONSORS", "confirm"],
        &kc,
        Some(&t),
    );
    assert_ne!(r.code, EXIT_OK);
    assert!(
        r.err
            .contains("This project has no category called SPONSORS."),
        "{}",
        r.err
    );
    let r = harness(
        &["project", "category", "Demo", "SPONSORS", "delete"],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_USAGE, "{}", r.out);

    // One that stands, and one that waits, as they are listed.
    let line = Line::CategoryListed {
        name: "SPONSORS".into(),
        state: "provisional",
        parent: "PARTICIPATED_IN".into(),
        family: "structural",
        definition: "An organisation pays towards an event without running it.".into(),
        from: vec!["ORGANISATION".into()],
        to: vec!["EVENT".into()],
        other_names: vec!["SPONSORING".into()],
        waits: None,
        links: 1,
        example: Some("Tidewell Trust paid for the spring opening".into()),
    };
    assert_eq!(
        line.plain(),
        "SPONSORS  provisional: An organisation pays towards an event without running it.\n  A kind of PARTICIPATED_IN (structural), from ORGANISATION to EVENT. 1 link carries it.\n  Also called: SPONSORING.\n  As in: \"Tidewell Trust paid for the spring opening\""
    );
    let line = Line::CategoryListed {
        name: "FUNDED".into(),
        state: "waiting",
        parent: "CONTRIBUTED_TO".into(),
        family: "causal",
        definition: "An organisation's money made an event possible.".into(),
        from: vec![],
        to: vec!["EVENT".into()],
        other_names: vec![],
        waits: Some("it is a kind of cause, and a cause is never added without you".into()),
        links: 0,
        example: None,
    };
    assert_eq!(
        line.plain(),
        "FUNDED  waiting: An organisation's money made an event possible.\n  A kind of CONTRIBUTED_TO (causal), from anything to EVENT. 0 links carry it.\n  Waits for your yes: it is a kind of cause, and a cause is never added without you."
    );
}

/// S369: `harness system-one first` says how the one coarse setting stands and sets it, for every
/// project, in the words Settings uses; a word that is neither on nor off is not understood.
#[test]
fn system_one_first_is_shown_and_switched_from_the_command_line() {
    let t = TempDir::new("s1-first");
    let kc = MockKeychain::new();
    let r = harness(
        &["project", "new", "Demo", "--folder", &demo_folder()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(&["system-one", "first"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert_eq!(
        r.out,
        "System One first is on: each bounded decision goes to the decision model before the chat model.\n"
    );
    let r = harness(&["system-one", "first", "off"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    assert!(
        r.out.starts_with(
            "System One first is off: no decision is asked of the decision model. A map reads every passage with the chat model"
        ),
        "{}",
        r.out
    );
    assert!(
        r.out
            .contains("Nothing is lost from your sources or the map")
    );
    // Kept: the next command reads it as it was left.
    let r = harness(&["--json", "system-one", "first"], &kc, Some(&t));
    let line = &json_lines(&r.out)[0];
    assert_eq!(line["kind"], "system_one_first");
    assert_eq!(line["on"], false);
    let r = harness(&["system-one", "first", "on"], &kc, Some(&t));
    assert!(r.out.starts_with("System One first is on:"), "{}", r.out);
    let r = harness(&["system-one", "first", "sometimes"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_USAGE);
}

/// S369: `harness project reading` says where a project's reading stands, in counts and the app's
/// own words, and whether a decision model serves it: none here, then the setting switched off.
#[test]
fn where_a_projects_reading_stands_is_said_from_the_command_line() {
    let t = TempDir::new("reading-state");
    let kc = MockKeychain::new();
    let r = harness(
        &["project", "new", "Demo", "--folder", &demo_folder()],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(&["project", "reading", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let lines: Vec<&str> = r.out.lines().collect();
    // Before a first map there is nothing to count, and it says so.
    assert_eq!(
        lines,
        [
            "Reading of Demo:",
            "  No document is mapped yet: map the project's folder first.",
            "  No host this project may use holds a System One decision model: every passage is read with the chat model.",
        ]
    );
    let r = harness(&["system-one", "first", "off"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let r = harness(&["--json", "project", "reading", "Demo"], &kc, Some(&t));
    let line = &json_lines(&r.out)[0];
    assert_eq!(line["kind"], "reading_state");
    assert_eq!(line["decision"], "off");
    assert_eq!(line["skimmed"], 0);
}

/// S404: every `harness` line of the README's examples parses as the command takes it; a line that no
/// longer does fails here, named. The words of a line are split as a shell splits them, its comment and
/// any input redirection left off.
#[test]
fn every_harness_line_in_the_readme_parses() {
    let readme = include_str!("../../../README.md");
    let words = |line: &str| {
        let mut out = Vec::new();
        let mut word = String::new();
        let (mut quoted, mut any) = (false, false);
        for c in line.chars() {
            match c {
                '"' => (quoted, any) = (!quoted, true),
                '#' if !quoted && word.is_empty() => break,
                c if c.is_whitespace() && !quoted => {
                    if any {
                        out.push(std::mem::take(&mut word));
                        any = false;
                    }
                }
                c => {
                    word.push(c);
                    any = true;
                }
            }
        }
        if any {
            out.push(word);
        }
        // Input redirection, `< file`, is the shell's, not the command's.
        if let Some(at) = out.iter().position(|w| w == "<") {
            out.truncate(at);
        }
        out
    };
    // The examples' lines, and each command written in the text that gives more than its name.
    let mut lines: Vec<&str> = readme
        .lines()
        .filter_map(|l| l.trim().strip_prefix("npm run harness -- "))
        .collect();
    assert!(lines.len() >= 15, "{} lines", lines.len());
    for l in readme.lines() {
        lines.extend(
            l.split('`')
                .skip(1)
                .step_by(2)
                .filter_map(|span| span.strip_prefix("harness "))
                .filter(|rest| rest.split_whitespace().count() >= 2)
                // A command's general form, such as `harness -- <command>`, is not one to run.
                .filter(|rest| !rest.starts_with(['-', '<'])),
        );
    }
    let failed: Vec<String> = lines
        .iter()
        .filter_map(|line| {
            let args = std::iter::once("harness".to_string()).chain(words(line));
            match Args::try_parse_from(args) {
                Ok(_) => None,
                Err(e) if e.kind() == clap::error::ErrorKind::DisplayHelp => None,
                Err(e) => Some(format!("npm run harness -- {line}\n{e}")),
            }
        })
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// F20 (S418): with a decision model set up, an ordinary question's path in the command is System
/// One's: it reads the task's kind and picks what to look up before the one writing call, and no plan
/// is asked of the chat model. `--trace` shows each call with its tier.
#[test]
fn an_ordinary_question_is_routed_and_picked_by_system_one_and_written_once_with_no_plan() {
    let (_rt, stub) = stub_host("qwen3.8:27b");
    script_probe(&stub);
    let t = TempDir::new("f20-command");
    let kc = MockKeychain::new();
    assert_eq!(
        harness(&["host", "add", &stub.url()], &kc, Some(&t)).code,
        EXIT_OK
    );
    let folder = demo_folder();
    assert_eq!(
        harness(
            &["project", "new", "Demo", "--folder", &folder],
            &kc,
            Some(&t)
        )
        .code,
        EXIT_OK
    );
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(r#"{"entities":[],"relations":[]}"#));
    }
    let r = harness(&["map", "Demo"], &kc, Some(&t));
    assert_eq!(r.code, EXIT_OK, "{}", r.err);
    let (_rt1, s1) = stub_host("pplx-decider-flash:4b");
    s1.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    s1.answers_the_decision_test();
    let sure = |of: &str| serde_json::json!({"type": "choice", "choice": of, "probabilities": {of: 1.0}, "confidence": 0.9});
    s1.answer_offering("research", &sure("answer"));
    s1.answer_offering("look_up", &sure("look_up"));
    s1.answer_offering("take", &sure("take"));
    assert_eq!(
        harness(&["host", "add", &s1.url()], &kc, Some(&t)).code,
        EXIT_OK
    );
    stub.drop_chat_scripts();
    for reply in [EVAL_ANSWER, EVAL_STATED, EVAL_STATED] {
        stub.script_chat(ChatScript::answer(reply));
    }
    let r = harness(
        &[
            "--trace",
            "ask",
            "Demo",
            "Who decided the opening date?",
            "--json",
            // The path of a folder past one reading, which this one is not (S455).
            "--direct",
            "off",
        ],
        &kc,
        Some(&t),
    );
    assert_eq!(r.code, EXIT_OK, "{}\n{}", r.out, r.err);
    let traced: Vec<serde_json::Value> = json_lines(&r.out)
        .into_iter()
        .filter(|l| l["kind"] == "traced")
        .map(|l| l["call"].clone())
        .collect();
    let purposes: Vec<&str> = traced
        .iter()
        .map(|c| c["purpose"].as_str().expect("a purpose"))
        .collect();
    let at = |p: &str| purposes.iter().position(|q| *q == p);
    assert_eq!(at("plan"), None, "no plan: {purposes:?}");
    assert_eq!(
        purposes.iter().filter(|p| **p == "write").count(),
        1,
        "written once: {purposes:?}"
    );
    // Each System One call is traced by what it does, the look-ups' own included (arc I3's smoke).
    assert_eq!(at("run"), None, "none traced as run: {purposes:?}");
    let (route, pick, write) = (at("route"), at("pick"), at("write"));
    assert!(
        route.is_some() && pick.is_some() && route < pick && pick < write,
        "System One reads the kind and picks before the writer: {purposes:?}"
    );
    for c in &traced {
        let tier = c["tier"].as_str().unwrap_or_default();
        match c["purpose"].as_str() {
            Some("route" | "pick") => assert_ne!(tier, "chat", "{c}"),
            Some("write") => assert_eq!(tier, "chat", "{c}"),
            _ => {}
        }
    }
}
