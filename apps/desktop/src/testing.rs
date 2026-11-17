//! Test support shared by the commands' tests: a stub host with a measured chat model, and the demo
//! project made and mapped with extraction.

use crate::commands::{add_host, map_project, new_project, open_failure};
use crate::core::{Core, HOLDER};
use cc_app::{App, IfMissing};
use cc_egress::testing::{ChatScript, StubServer};
use cc_ipc::JobFrame;
use cc_store::testing::TempDir;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// The first document gives two things and a decision; the other ten give nothing.
pub const EXTRACTED: &str = r#"{"entities":[
  {"type":"PERSON","name":"Helen Okafor","quote":"Helen Okafor"},
  {"type":"EVENT","name":"Exhibition opening","quote":"The exhibition opens to the public on Saturday 14 March 2026."}],
 "relations":[
  {"from":"Helen Okafor","type":"DECIDED","to":"Exhibition opening","reason":"She holds the authority to set the opening date.","quote":"holds delegated authority to set and change the opening date"}]}"#;
pub fn script_probe(stub: &StubServer) {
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

pub fn demo_folder() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/demo-folder")
        .display()
        .to_string()
}

pub fn core(t: &TempDir) -> Core {
    let root = t.path().join("data");
    Core::start(move || {
        App::open(root, &cc_app::Keys::generate(), IfMissing::Create, HOLDER).map_err(open_failure)
    })
}

/// A host with a measured chat model, and the demo project made and mapped with extraction.
pub async fn mapped_with_a_model(core: &Core, stub: &StubServer) -> (String, Vec<JobFrame>) {
    script_probe(stub);
    add_host(core, stub.url(), false, None)
        .await
        .expect("host added");
    let p = new_project(core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    stub.script_chat(ChatScript::answer(EXTRACTED));
    for _ in 0..12 {
        stub.script_chat(ChatScript::answer(NOTHING_EXTRACTED));
    }
    script_finishing(stub);
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    map_project(
        core,
        7,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        move |f| {
            sink.lock().expect("frames").push(f);
            true
        },
    )
    .await
    .expect("mapped");
    let frames = frames.lock().expect("frames").clone();
    (p.id, frames)
}

/// A reading of a document that finds nothing in it.
pub const NOTHING_EXTRACTED: &str = r#"{"entities":[],"relations":[]}"#;

/// The replies the demo's map asks for once its 13 documents are read (see [`EXTRACTED`]).
pub fn script_finishing(stub: &StubServer) {
    // A summary of each of the 13 documents, resting on a word every one of them holds.
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(
            r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#,
        ));
    }
    // Then the whole project's summary, from those.
    stub.script_chat(ChatScript::answer(
        r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#,
    ));
    // Then the digest of the one chapter the decision and its event make (S052).
    stub.script_chat(ChatScript::answer(
        r#"{"summary":"The director decided the new opening date [c1.2]."}"#,
    ));
    // Then the overview of the wiki's front page (S053).
    stub.script_chat(ChatScript::answer(
        r#"{"overview":"The director decided the new opening date of the exhibition [e1]."}"#,
    ));
}
