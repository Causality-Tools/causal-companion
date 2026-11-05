//! The window's commands over a temp data folder, `MockKeychain` and, for hosts, a stub Ollama. Each
//! asserts what the window is handed, failures by their words.

use super::*;
use crate::core::HOLDER;
use cc_app::IfMissing;
use cc_keychain::MockKeychain;
use cc_store::testing::TempDir;
use std::path::Path;
use std::sync::Mutex;

fn demo_folder() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../samples/demo-folder")
        .display()
        .to_string()
}

fn core(name: &str) -> (TempDir, Core) {
    let t = TempDir::new(name).expect("temp");
    let root = t.path().join("data");
    let core = Core::start(move || {
        App::open(root, &MockKeychain::new(), IfMissing::Create, HOLDER).map_err(open_failure)
    });
    (t, core)
}

async fn mapped(core: &Core) -> (ProjectSummary, Vec<JobFrame>) {
    let p = new_project(core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    let last = map_project(
        core,
        1,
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
    assert_eq!(frames.last(), Some(&last));
    (p, frames)
}

#[tokio::test(flavor = "multi_thread")]
async fn projects_are_made_over_a_folder_and_listed_with_it() {
    let (_t, core) = core("cmd-projects");
    assert_eq!(list_projects(&core).await.expect("list"), vec![]);
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    assert_eq!(p.name, "Demo");
    assert!(
        p.folder
            .as_deref()
            .is_some_and(|f| f.ends_with("samples/demo-folder"))
    );
    assert_eq!((p.documents, p.mapped), (0, false));
    assert_eq!(list_projects(&core).await.expect("list"), vec![p]);

    let again = new_project(&core, "demo".into(), demo_folder())
        .await
        .unwrap_err();
    assert_eq!(again.message, "There is already a project called demo.");
    let nowhere = new_project(&core, "Elsewhere".into(), "/no/such/folder".into())
        .await
        .unwrap_err();
    assert_eq!(
        nowhere.message,
        "The folder /no/such/folder could not be found."
    );
    assert_eq!(nowhere.next_step, "Check the path, then try again.");
}

#[tokio::test(flavor = "multi_thread")]
async fn mapping_streams_a_frame_per_file_and_ends_with_each_file_s_note() {
    let (_t, core) = core("cmd-map");
    let (p, frames) = mapped(&core).await;
    assert!(
        matches!(&frames[0], JobFrame::Started { job: 1, words, total: 13 } if words == "mapping Demo")
    );
    assert_eq!(
        frames[13],
        JobFrame::Progress {
            done: 13,
            total: 13
        }
    );
    match frames.last() {
        Some(JobFrame::Finished { words, notes }) => {
            assert!(
                words.starts_with("Mapped Demo: 13 files seen, 11 read, 0 unchanged,"),
                "{words}"
            );
            assert!(
                notes.iter().any(|n| n.ends_with(": Couldn't open this file: .pdf files are not read yet.")),
                "{notes:?}"
            );
        }
        other => panic!("expected Finished, got {other:?}"),
    }
    let listed = list_projects(&core).await.expect("list").remove(0);
    assert_eq!(listed.id, p.id);
    assert!(listed.mapped && listed.documents >= 11, "{listed:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_data_cannot_be_opened_every_command_says_why() {
    let t = TempDir::new("cmd-locked").expect("temp");
    let root = t.path().join("data");
    App::open(&root, &MockKeychain::new(), IfMissing::Create, HOLDER).expect("made with one key");
    let core = Core::start(move || {
        App::open(root, &MockKeychain::new(), IfMissing::Create, HOLDER).map_err(open_failure)
    });
    let e = list_projects(&core).await.unwrap_err();
    assert_eq!(e.problem, "keychain/missing");
    assert!(
        e.message
            .starts_with("This computer can't unlock your data")
    );
    assert_eq!(
        new_project(&core, "Demo".into(), demo_folder())
            .await
            .unwrap_err(),
        e
    );
}
