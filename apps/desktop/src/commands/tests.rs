//! The window's commands over a temp data folder, keys of the test's own (a `MockKeychain` where the
//! shell's unlock is what is tested) and, for hosts, a stub Ollama. Each
//! asserts what the window is handed, failures by their words.

use super::*;
use crate::core::HOLDER;
use cc_app::IfMissing;
use cc_codex::{Basis, Page, Writer};
use cc_egress::testing::{ChatScript, StubServer};
use cc_graph::{NewEdge, NewEvidence, NewNode, Reason};
use cc_keychain::MockKeychain;
use cc_store::testing::TempDir;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

mod drawn;
mod growth;
mod hosts;
mod telling;
mod wiki_told;

fn demo_folder() -> String {
    crate::testing::demo_folder()
}

/// A copy of the demo folder in `t`, for a second project: a folder is read by one project (S160).
fn demo_in(t: &TempDir, name: &str) -> String {
    let to = t.path().join(name);
    std::fs::create_dir_all(&to).expect("dir");
    for e in std::fs::read_dir(demo_folder()).expect("demo") {
        let e = e.expect("entry");
        std::fs::copy(e.path(), to.join(e.file_name())).expect("copy");
    }
    to.display().to_string()
}

fn core(name: &str) -> (TempDir, Core) {
    let t = TempDir::new(name).expect("temp");
    let root = t.path().join("data");
    let core = Core::start(move || {
        App::open(root, &cc_app::Keys::generate(), IfMissing::Create, HOLDER)
            .map(crate::testing::deep)
            .map_err(open_failure)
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
async fn a_project_is_shared_unless_made_private_and_says_what_changes_before_it_changes() {
    let (t, core) = core("cmd-sharing");
    let shared = new_project(&core, "Open".into(), demo_folder())
        .await
        .expect("made");
    assert!(!shared.private, "Shared by default");
    let private = new_project_as(&core, "Apart".into(), demo_in(&t, "apart"), true)
        .await
        .expect("made");
    assert!(private.private);

    let words = sharing_words(&core, shared.id.clone(), true)
        .await
        .expect("words");
    assert!(
        words.starts_with("Open will be Private: only this computer and the hosts you trust with Private will read it"),
        "{words}"
    );
    // Asking what changes changes nothing.
    assert!(
        !list_projects(&core)
            .await
            .expect("list")
            .iter()
            .any(|p| p.id == shared.id && p.private)
    );
    let now = set_sharing(&core, shared.id.clone(), true)
        .await
        .expect("saved");
    assert!(now.private && now.name == "Open");
    let back = set_sharing(&core, private.id.clone(), false)
        .await
        .expect("saved");
    assert!(!back.private);
    let listed = list_projects(&core).await.expect("list");
    assert_eq!(
        listed
            .iter()
            .map(|p| (p.name.as_str(), p.private))
            .collect::<std::collections::BTreeMap<_, _>>(),
        std::collections::BTreeMap::from([("Apart", false), ("Open", true)])
    );
    let gone = set_sharing(&core, "no-such-project".into(), true)
        .await
        .unwrap_err();
    assert_eq!(gone.problem, "desktop/no-such-project");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_project_draws_on_others_and_its_sources_change_asking_first_for_a_private_one() {
    let (t, core) = core("cmd-sources");
    let company = new_project_as(&core, "Company".into(), demo_folder(), true)
        .await
        .expect("made");
    let other = new_project(&core, "Other".into(), demo_in(&t, "other"))
        .await
        .expect("made");
    let reply = new_project_drawing_on(
        &core,
        "Reply".into(),
        demo_in(&t, "reply"),
        false,
        vec![other.id.clone()],
    )
    .await
    .expect("made");
    let sources = project_sources(&core, reply.id.clone())
        .await
        .expect("sources");
    assert_eq!(
        sources.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        vec!["Other"]
    );
    assert_eq!(
        sources[0].words,
        "Shared · not mapped yet: map it in its own project"
    );
    let warned = draw_on_warning(&core, reply.id.clone(), company.id.clone())
        .await
        .expect("warning");
    assert!(warned.is_some_and(|w| {
        w.starts_with("Company is Private. Answers in Reply that use it become Private too")
    }));
    assert_eq!(
        draw_on_warning(&core, reply.id.clone(), other.id.clone())
            .await
            .expect("none"),
        None
    );
    let sources = draw_on(&core, reply.id.clone(), company.id.clone(), true)
        .await
        .expect("added");
    assert_eq!(sources.len(), 2);
    assert!(sources[1].private);
    let sources = draw_on(&core, reply.id.clone(), other.id.clone(), false)
        .await
        .expect("removed");
    assert_eq!(
        sources.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        vec!["Company"]
    );
    let itself = draw_on(&core, reply.id.clone(), reply.id.clone(), true)
        .await
        .unwrap_err();
    assert_eq!(itself.problem, "app/draws-on-itself");
    // A citation from a project it drew on stays readable after it is removed, titled under its name.
    let doc = cc_ingest::qualify(&other.id, &cc_ingest::doc_id("01-exhibition-plan.md"));
    let other_entry = core
        .call(move |app, _| app.projects().map_err(fail))
        .await
        .expect("projects")
        .into_iter()
        .find(|p| p.name == "Other")
        .expect("listed");
    core.call(move |app, _| app.map(&other_entry, |_| {}).map(|_| ()).map_err(fail))
        .await
        .expect("mapped");
    let text = document_text(&core, reply.id.clone(), doc)
        .await
        .expect("readable");
    assert_eq!(text.title, "Other › 01-exhibition-plan.md");
    let gone = document_text(
        &core,
        reply.id.clone(),
        cc_ingest::qualify("no-such-project", "doc_x"),
    )
    .await
    .unwrap_err();
    assert_eq!(gone.problem, "desktop/no-such-document");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_status_bar_is_told_when_in_app_models_are_off_for_the_session() {
    let t = TempDir::new("cmd-models-off").expect("temp");
    let root = t.path().join("data");
    let models = root.join("models");
    // A stand-in worker that exits at once with a fault.
    let core = Core::start(move || {
        App::open(root, &cc_app::Keys::generate(), IfMissing::Create, HOLDER)
            .map(|app| {
                app.with_model_worker(cc_sandbox::Launch {
                    program: "/usr/bin/false".into(),
                    args: Vec::new(),
                })
            })
            .map_err(open_failure)
    });
    assert_eq!(in_app_models_notice(&core).await, Ok(None));
    // The meaning model's files here at their sizes, holding nothing, so its worker is asked.
    cc_app::stand_in_embedding_model(&models).expect("stand-in files");
    new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let embed = || {
        core.call(|app, _| {
            let entry = app.projects().map_err(fail)?.remove(0);
            app.embed_project(&entry, |_, _| {}, &|| false)
                .map_err(fail)
        })
    };
    let first = embed().await.expect_err("crashed");
    assert_eq!(first.problem, "sandbox/model-worker-crashed");
    assert_eq!(in_app_models_notice(&core).await, Ok(None));
    let second = embed().await.expect_err("off");
    assert_eq!(second.problem, "sandbox/models-off");
    assert_eq!(
        in_app_models_notice(&core).await.expect("read").as_deref(),
        Some("In-app models are off for this session: their worker stopped twice within a minute.")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_is_told_when_the_sandbox_fails_its_check_and_why() {
    let t = TempDir::new("cmd-sandbox-off").expect("temp");
    let root = t.path().join("data");
    // A stand-in trampoline that ignores its profile, so a child reads beside its folder.
    let core = Core::start(move || {
        App::open(root, &cc_app::Keys::generate(), IfMissing::Create, HOLDER)
            .map(|app| {
                app.with_sandbox(cc_sandbox::Launch {
                    program: "/bin/sh".into(),
                    args: ["-c", "shift 2; exec \"$@\"", "sh"]
                        .map(Into::into)
                        .to_vec(),
                })
            })
            .map_err(open_failure)
    });
    let off = sandbox_off(&core).await.expect("read").expect("off");
    assert!(
        off.starts_with("Add-ons and project commands are installed but off: "),
        "{off}"
    );
    if cfg!(target_os = "macos") {
        assert!(
            off.ends_with("the sandbox let a child read a file outside its folder."),
            "{off}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_saved_model_replies_show_their_life_and_size_and_clear() {
    let (t, core) = core("cmd-cache");
    let shared = new_project(&core, "Open".into(), demo_folder())
        .await
        .expect("made");
    let private = new_project_as(&core, "Apart".into(), demo_in(&t, "apart"), true)
        .await
        .expect("made");
    let view = cache_settings(&core).await.expect("settings");
    assert_eq!((view.life_days, view.replies), (60, 0));
    assert_eq!(view.words, "0 replies · 0.0 MB");
    assert_eq!(set_cache_life(&core, 7).await.expect("set").life_days, 7);
    assert_eq!(cache_settings(&core).await.expect("settings").life_days, 7);
    assert_eq!(
        set_cache_life(&core, 0).await.unwrap_err().message,
        "Saved model replies cannot be kept for 0 days."
    );
    let open = project_cache(&core, shared.id.clone())
        .await
        .expect("project");
    assert!(
        open.words
            .starts_with("0 replies · 0.0 MB, in your shared saved replies"),
        "{}",
        open.words
    );
    let apart = project_cache(&core, private.id.clone())
        .await
        .expect("project");
    assert_eq!(
        apart.words,
        "0 replies · 0.0 MB, kept in this project's own file; deleted with it."
    );
    assert_eq!(
        clear_cache(&core, None).await.expect("cleared"),
        "Removed 0 saved replies; each call will be asked of its host again."
    );
    assert_eq!(
        clear_cache(&core, Some(shared.id.clone()))
            .await
            .expect("cleared"),
        "Removed 0 saved replies: those in its own file and those only it used."
    );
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
        Some(JobFrame::Finished {
            words,
            notes,
            short,
            needs_models,
        }) => {
            // With no model set up the files are read and nothing is built, and it says so (S422): never
            // that the folder is mapped.
            assert!(*needs_models);
            assert_eq!(
                short.as_deref(),
                Some(
                    "Read 13 documents. The graph and Wiki wait: no model is set up that may read this project."
                )
            );
            assert!(
                words.contains("Add your model hosts in Settings, Models"),
                "{words}"
            );
            assert!(
                !notes.iter().chain([words]).any(|n| n.contains("harness ")),
                "the window sends no one to a command: {words} {notes:?}"
            );
            assert!(
                words.starts_with("Mapped Demo: 13 files seen, 13 read, 0 unchanged,"),
                "{words}"
            );
            assert!(
                !notes.iter().any(|n| n.contains("Couldn't")),
                "every file is read, PDFs too: {notes:?}"
            );
        }
        other => panic!("expected Finished, got {other:?}"),
    }
    let listed = list_projects(&core).await.expect("list").remove(0);
    assert_eq!(listed.id, p.id);
    assert!(listed.mapped && listed.documents >= 13, "{listed:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_document_s_text_opens_by_its_id_and_a_gone_one_says_so() {
    let (_t, core) = core("cmd-doc");
    let (p, _) = mapped(&core).await;
    let id = p.id.clone();
    let doc = core
        .call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            let docs = cc_ingest::documents(&store).map_err(fail)?;
            Ok(docs
                .into_iter()
                .find(|d| d.kind == "txt")
                .expect("a text file"))
        })
        .await
        .expect("a document");
    let text = document_text(&core, p.id.clone(), doc.id.clone())
        .await
        .expect("text");
    assert_eq!(text.title, doc.path);
    assert!(!text.text.is_empty());
    // A file without pages is one page, so a citation's page is always found (S143).
    let len = u32::try_from(text.text.chars().count()).expect("short");
    assert_eq!(
        text.pages,
        [cc_ipc::PageMark {
            number: 1,
            start: 0,
            end: len
        }]
    );

    let gone = document_text(&core, p.id.clone(), "doc_nope".into())
        .await
        .unwrap_err();
    assert_eq!(
        gone.message,
        "That document is not in this project any more."
    );
    let no_project = document_text(&core, "nope".into(), doc.id)
        .await
        .unwrap_err();
    assert_eq!(
        no_project.message,
        "That project is not in your list any more."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_graph_slice_carries_each_edge_s_reason_and_the_spans_behind_it() {
    let (_t, core) = core("cmd-graph");
    let (p, _) = mapped(&core).await;
    let empty = graph_slice(&core, p.id.clone(), None, 50)
        .await
        .expect("slice");
    assert_eq!(
        empty,
        GraphSlice {
            nodes: vec![],
            edges: vec![]
        }
    );

    let id = p.id.clone();
    let (a, doc, path) = core
        .call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            let doc = cc_ingest::documents(&store)
                .map_err(fail)?
                .into_iter()
                .find(|d| d.kind == "txt")
                .expect("txt");
            let text = cc_ingest::parsed(&store, &doc.id)
                .map_err(fail)?
                .expect("parsed")
                .text;
            let snippet: String = text.chars().take(12).collect();
            let ev = NewEvidence {
                doc_id: doc.id.clone(),
                start: 0,
                end: 12,
                snippet,
            };
            let g = Graph::new(&store).map_err(fail)?;
            let a = g
                .add_node(NewNode::new("EVENT", "The delay").occurred_at("2026-03"))
                .map_err(fail)?;
            let b = g
                .add_node(NewNode::new("EVENT", "Move the launch"))
                .map_err(fail)?;
            g.add_edge(NewEdge {
                from: b.clone(),
                kind: "CAUSED".into(),
                to: a.clone(),
                reason: Reason::new("the launch moved, so the work slipped").map_err(fail)?,
                deterministic: false,
                evidence: vec![ev],
            })
            .map_err(fail)?;
            Ok((a.to_string(), doc.id, doc.path))
        })
        .await
        .expect("graph rows");

    for slice in [
        graph_slice(&core, p.id.clone(), None, 50)
            .await
            .expect("overview"),
        graph_slice(&core, p.id.clone(), Some(a.clone()), 50)
            .await
            .expect("around"),
    ] {
        assert_eq!(slice.nodes.len(), 2, "{slice:?}");
        assert!(
            slice
                .nodes
                .iter()
                .any(|n| n.label == "The delay" && n.kind == "EVENT")
        );
        let e = &slice.edges[0];
        assert_eq!(e.reason, "the launch moved, so the work slipped");
        assert_eq!(e.to, a);
        assert_eq!(e.evidence.len(), 1);
        assert_eq!(
            (
                e.evidence[0].doc.as_str(),
                e.evidence[0].start,
                e.evidence[0].end
            ),
            (doc.as_str(), 0, 12)
        );
        assert_eq!(
            e.evidence[0].title.as_deref(),
            Some(path.as_str()),
            "the span names its document by its path in the folder"
        );
    }
    let missing = graph_slice(&core, p.id.clone(), Some("nope".into()), 50)
        .await
        .unwrap_err();
    assert!(!missing.message.is_empty() && !missing.next_step.is_empty());
}

/// S061: the work view hands the window each step with its number in its turn's step list, each edge
/// with its reason and where it is drawn, and the thing and link in the map a step used with the link's
/// reason and spans, so they are drawn where the map's slice leaves them out; the work view is kept as
/// the project's graph choice like 2D and 3D.
#[tokio::test(flavor = "multi_thread")]
async fn the_work_view_carries_steps_and_what_they_used_in_the_map() {
    let (_t, core) = core("cmd-work-graph");
    let (p, _) = mapped(&core).await;
    let empty = work_graph(&core, p.id.clone()).await.expect("view");
    assert!(empty.nodes.is_empty() && empty.edges.is_empty() && empty.used.nodes.is_empty());

    let id = p.id.clone();
    let (a, link) = core
        .call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            let doc = cc_ingest::documents(&store).map_err(fail)?.remove(0);
            let g = Graph::new(&store).map_err(fail)?;
            let a = g
                .add_node(NewNode::new("EVENT", "The delay"))
                .map_err(fail)?;
            let b = g
                .add_node(NewNode::new("EVENT", "Move the launch"))
                .map_err(fail)?;
            let snippet: String = cc_ingest::parsed(&store, &doc.id)
                .map_err(fail)?
                .expect("parsed")
                .text
                .chars()
                .take(12)
                .collect();
            g.add_edge(NewEdge {
                from: b.clone(),
                kind: "CAUSED".into(),
                to: a.clone(),
                reason: Reason::new("the launch moved, so the work slipped").map_err(fail)?,
                deterministic: false,
                evidence: vec![NewEvidence {
                    doc_id: doc.id.clone(),
                    start: 0,
                    end: 12,
                    snippet,
                }],
            })
            .map_err(fail)?;
            let link = format!("{b}|CAUSED|{a}");
            let w = cc_graph::WorkGraph::new(&store).map_err(fail)?;
            let why = Reason::new("look up the delay").map_err(fail)?;
            let first = w
                .add(
                    "ask-9",
                    cc_graph::WorkKind::Step,
                    "Plan (step 1)",
                    &why,
                    &serde_json::json!({"step": 1}),
                )
                .map_err(fail)?;
            let second = w
                .add(
                    "ask-9",
                    cc_graph::WorkKind::Step,
                    "Look up (step 2)",
                    &why,
                    &serde_json::json!({"step": 2}),
                )
                .map_err(fail)?;
            w.link(
                first,
                cc_graph::WorkLink::LedTo,
                &cc_graph::WorkTarget::Work(second),
                &why,
            )
            .map_err(fail)?;
            for to in [
                cc_graph::WorkTarget::Node(a.to_string()),
                cc_graph::WorkTarget::Edge(link.clone()),
                cc_graph::WorkTarget::Evidence("span:doc:0:12".into()),
            ] {
                w.link(second, cc_graph::WorkLink::Used, &to, &why)
                    .map_err(fail)?;
            }
            Ok((a.to_string(), link))
        })
        .await
        .expect("rows");

    let view = work_graph(&core, p.id.clone()).await.expect("view");
    let steps: Vec<(&str, Option<u32>)> = view
        .nodes
        .iter()
        .map(|n| (n.kind.as_str(), n.step))
        .collect();
    assert_eq!(steps, [("step", Some(1)), ("step", Some(2))]);
    assert!(
        view.nodes
            .iter()
            .all(|n| n.run == "ask-9" && n.id.starts_with('w'))
    );
    assert!(view.edges.iter().all(|e| e.reason == "look up the delay"));
    let to: Vec<(&str, Option<&str>, &str)> = view
        .edges
        .iter()
        .map(|e| (e.link.as_str(), e.to.as_deref(), e.far.as_str()))
        .collect();
    let second = view.nodes[1].id.as_str();
    assert_eq!(
        to,
        [
            ("LED_TO", Some(second), "Look up (step 2)"),
            ("USED", Some(a.as_str()), "The delay"),
            (
                "USED",
                Some(link.as_str()),
                "Move the launch CAUSED The delay"
            ),
            ("USED", None, "a quoted source"),
        ]
    );
    let mut used: Vec<&str> = view.used.nodes.iter().map(|n| n.label.as_str()).collect();
    used.sort_unstable();
    assert_eq!(used, ["Move the launch", "The delay"]);
    assert_eq!(view.used.edges.len(), 1);
    assert_eq!(view.used.edges[0].id, link);
    assert_eq!(
        view.used.edges[0].reason,
        "the launch moved, so the work slipped"
    );
    assert_eq!(view.used.edges[0].evidence.len(), 1);
    assert_eq!(view.runs_left_out, 0);

    // With no choice kept the graph opens in 3D (S294, ADR 0115); a choice of 2D is kept like any other.
    let unchosen = graph_view(&core, p.id.clone()).await.expect("read");
    assert_eq!(
        (unchosen.mode.as_str(), unchosen.layout.as_str()),
        ("3d", "gravity")
    );
    set_graph_view(
        &core,
        p.id.clone(),
        cc_ipc::GraphViewChoice {
            mode: "2d".into(),
            layout: "gravity".into(),
        },
    )
    .await
    .expect("kept");
    let kept = graph_view(&core, p.id.clone()).await.expect("read");
    assert_eq!(
        (kept.mode.as_str(), kept.layout.as_str()),
        ("2d", "gravity")
    );

    // The work view is kept as the project's graph choice, as 2D and 3D are.
    set_graph_view(
        &core,
        p.id.clone(),
        cc_ipc::GraphViewChoice {
            mode: "work".into(),
            layout: "time".into(),
        },
    )
    .await
    .expect("kept");
    let kept = graph_view(&core, p.id.clone()).await.expect("read");
    assert_eq!((kept.mode.as_str(), kept.layout.as_str()), ("work", "time"));
}

#[tokio::test(flavor = "multi_thread")]
async fn with_nothing_dated_the_overview_still_shows_every_link_among_what_it_holds() {
    let (_t, core) = core("cmd-graph-overview");
    let (p, _) = mapped(&core).await;
    let id = p.id.clone();
    let acme = core
        .call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            let doc = cc_ingest::documents(&store).map_err(fail)?.remove(0);
            let g = Graph::new(&store).map_err(fail)?;
            let [acme, bolt, corva] = ["Acme", "Bolt", "Corva"].map(|name| {
                g.add_node(NewNode::new("ORGANISATION", name))
                    .expect("node")
            });
            g.add_node(NewNode::new("PLACE", "The café"))
                .map_err(fail)?;
            for (i, (from, to)) in [(&acme, &bolt), (&acme, &corva), (&bolt, &corva)]
                .into_iter()
                .enumerate()
            {
                g.add_edge(NewEdge {
                    from: from.clone(),
                    kind: "CONCERNS".into(),
                    to: to.clone(),
                    reason: Reason::new("they trade").map_err(fail)?,
                    deterministic: false,
                    evidence: vec![NewEvidence {
                        doc_id: doc.id.clone(),
                        start: i,
                        end: i + 1,
                        snippet: "x".into(),
                    }],
                })
                .map_err(fail)?;
            }
            Ok(acme.to_string())
        })
        .await
        .expect("graph rows");

    let overview = graph_slice(&core, p.id.clone(), None, 50)
        .await
        .expect("overview");
    assert_eq!((overview.nodes.len(), overview.edges.len()), (4, 3));

    // Around Acme: its two neighbours, and the link between them that does not touch Acme.
    let around = graph_slice(&core, p.id.clone(), Some(acme), 50)
        .await
        .expect("around");
    assert_eq!((around.nodes.len(), around.edges.len()), (3, 3));

    // The best-connected come first when the limit bites; the unlinked café is left out.
    let two = graph_slice(&core, p.id.clone(), None, 3)
        .await
        .expect("limited");
    assert!(two.nodes.iter().all(|n| n.label != "The café"), "{two:?}");
    assert_eq!(two.edges.len(), 3);
}

/// S336: a project the window makes keeps its Wiki as a folder in its Working Folder from the start;
/// a page written is a file there at once, and opening the Wiki reads back what another editor did.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_the_window_makes_keeps_its_wiki_as_a_folder_and_opening_it_reads_the_folder() {
    let (_t, core) = core("cmd-wiki-folder");
    let (p, _) = mapped(&core).await;
    let wiki = Path::new(&demo_folder()).join("wiki");
    let kept = wiki_folder(&core, p.id.clone()).await.expect("folder");
    assert_eq!(
        kept.folder.as_deref(),
        Some(wiki.display().to_string().as_str())
    );
    assert!(
        kept.words.starts_with("The Wiki is the folder "),
        "{}",
        kept.words
    );
    assert!(kept.notes.is_empty() && !kept.changed);

    let id = p.id.clone();
    core.call(move |app, _| {
        let store = app.open_project(&id).map_err(fail)?;
        let page = Page {
            path: "entities/the-delay.md".into(),
            title: "The delay".into(),
            description: "What slipped, and why.".into(),
            body_md: "# The delay\n\nThe work slipped.\n".into(),
            written_by_run: "run-1".into(),
            as_of: "run-1".into(),
            basis: Basis::None,
            ..Page::default()
        };
        Codex::new(&store)
            .map_err(fail)?
            .at("2026-11-05T01:02:03Z")
            .write(Writer::Wiki, &page)
            .map_err(fail)
    })
    .await
    .expect("written");
    assert!(wiki.join("entities/the-delay.md").is_file());
    // The Wiki's own files are no documents of the project.
    let again = map_project(
        &core,
        2,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        |_| true,
    )
    .await
    .expect("mapped again");
    assert!(matches!(again, JobFrame::Finished { .. }), "{again:?}");
    let id = p.id.clone();
    let documents = core
        .call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            Ok(cc_ingest::documents(&store)
                .map_err(fail)?
                .into_iter()
                .map(|d| d.path)
                .collect::<Vec<_>>())
        })
        .await
        .expect("documents");
    assert_eq!(documents.len(), 13, "{documents:?}");
    assert!(
        documents.iter().all(|d| !d.starts_with("wiki/")),
        "{documents:?}"
    );

    // The person writes a page of their own in another editor: opening the Wiki lists it.
    std::fs::write(
        wiki.join("house-style.md"),
        "# House style\n\nShort sentences.\n",
    )
    .expect("theirs");
    let kept = wiki_folder(&core, p.id.clone()).await.expect("folder");
    assert!(kept.changed);
    let tree = codex_tree(&core, p.id.clone()).await.expect("tree");
    let titles: Vec<&str> = tree
        .folders
        .iter()
        .flat_map(|f| f.pages.iter().map(|p| p.title.as_str()))
        .collect();
    assert!(titles.contains(&"House style"), "{titles:?}");
    assert!(titles.contains(&"The delay"), "{titles:?}");

    // S439: the person's own pages stand as their folders do: a page's folder is under the page, in the
    // order of the names, and a folder with no page of its own holds its pages and opens none.
    for (path, title) in [
        ("How-We-Work.md", "How we work"),
        ("How-We-Work/Budgets.md", "Budgets"),
        ("How-We-Work/Budgets/Spring.md", "The spring budget"),
        ("How-We-Work/Tours.md", "Tours"),
        ("How-We-Work/Forms/Loan.md", "Loan form"),
        ("Visits/First.md", "The first visit"),
    ] {
        let at = wiki.join(path);
        std::fs::create_dir_all(at.parent().expect("parent")).expect("dir");
        std::fs::write(at, format!("# {title}\n\nOurs.\n")).expect("theirs");
    }
    wiki_folder(&core, p.id.clone()).await.expect("folder");
    let tree = codex_tree(&core, p.id.clone()).await.expect("tree");
    let folder = |name: &str| {
        let found = tree.folders.iter().find(|f| f.name == name);
        found.unwrap_or_else(|| panic!("{name}: {tree:?}"))
    };
    let paths = |pages: &[cc_ipc::CodexEntryView]| -> Vec<(String, bool)> {
        pages.iter().map(|p| (p.path.clone(), p.folder)).collect()
    };
    let ours = folder("Pages")
        .pages
        .iter()
        .find(|p| p.path == "How-We-Work.md")
        .expect("the page its folder is under");
    assert_eq!(ours.title, "How we work");
    assert_eq!(
        paths(&ours.pages),
        [
            ("How-We-Work/Budgets.md".to_string(), false),
            ("How-We-Work/Forms".to_string(), true),
            ("How-We-Work/Tours.md".to_string(), false),
        ]
    );
    assert_eq!(
        paths(&ours.pages[0].pages),
        [("How-We-Work/Budgets/Spring.md".to_string(), false)]
    );
    assert_eq!(ours.pages[1].title, "Forms");
    assert_eq!(
        paths(&ours.pages[1].pages),
        [("How-We-Work/Forms/Loan.md".to_string(), false)]
    );
    assert_eq!(
        paths(&folder("Visits").pages),
        [("Visits/First.md".to_string(), false)]
    );
    assert!(!tree.folders.iter().any(|f| f.name == "How-We-Work"));
    let deep = codex_page(
        &core,
        p.id.clone(),
        "How-We-Work/Budgets/Spring.md".to_string(),
    )
    .await
    .expect("opens");
    assert_eq!(deep.title, "The spring budget");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_codex_lists_pages_in_folders_and_draws_a_page_as_blocks() {
    let (_t, core) = core("cmd-codex");
    let (p, _) = mapped(&core).await;
    assert_eq!(
        codex_tree(&core, p.id.clone()).await.expect("tree"),
        CodexTree {
            folders: vec![],
            front: None
        }
    );

    let id = p.id.clone();
    core.call(move |app, _| {
        let store = app.open_project(&id).map_err(fail)?;
        let page = Page {
            path: "entities/the-delay.md".into(),
            title: "The delay".into(),
            description: "What slipped, and why.".into(),
            body_md: "# The delay\n\nThe work slipped.\n\n- a month".into(),
            written_by_run: "run-1".into(),
            as_of: "run-1".into(),
            basis: Basis::None,
            ..Page::default()
        };
        Codex::new(&store)
            .map_err(fail)?
            .at("2026-11-05T01:02:03Z")
            .write(Writer::Wiki, &page)
            .map_err(fail)
    })
    .await
    .expect("written");

    let tree = codex_tree(&core, p.id.clone()).await.expect("tree");
    assert_eq!(tree.folders.len(), 1);
    assert_eq!(tree.folders[0].name, "entities");
    assert_eq!(tree.folders[0].pages[0].title, "The delay");
    assert!(!tree.folders[0].pages[0].stale);

    let page = codex_page(&core, p.id.clone(), "entities/the-delay.md".into())
        .await
        .expect("page");
    assert_eq!(page.description.as_deref(), Some("What slipped, and why."));
    assert_eq!(page.written_by_run.as_deref(), Some("run-1"));
    assert_eq!(
        page.as_of, "2026-11-05T01:02:03Z",
        "a date and time, never the page's mark"
    );
    assert_eq!(
        page.blocks,
        vec![
            CodexBlock::Heading {
                level: 1,
                text: "The delay".into()
            },
            CodexBlock::Paragraph {
                text: "The work slipped.".into()
            },
            CodexBlock::ListItem {
                text: "a month".into()
            },
        ]
    );
    assert_eq!(page.stale, None);
    let none = codex_page(&core, p.id.clone(), "entities/nobody.md".into())
        .await
        .unwrap_err();
    assert_eq!(none.message, "The Wiki has no page entities/nobody.md.");

    // S098: the project's harness page is in a folder of its own, and opens as blocks like any page.
    let id = p.id.clone();
    core.call(move |app, _| {
        let store = app.open_project(&id).map_err(fail)?;
        let rows = cc_codex::HarnessRows {
            unresolved: [("Mina Okoro".to_string(), 1)].into_iter().collect(),
            ..cc_codex::HarnessRows::default()
        };
        Codex::new(&store)
            .map_err(fail)?
            .at("2026-11-05T01:02:03Z")
            .write_harness(&rows, "ask-1")
            .map(|_| ())
            .map_err(fail)
    })
    .await
    .expect("written");
    let tree = codex_tree(&core, p.id.clone()).await.expect("tree");
    let folders: Vec<&str> = tree.folders.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(folders, ["entities", "harness"]);
    assert_eq!(
        tree.folders[1].pages[0].title,
        "How the harness has worked here"
    );
    assert!(!tree.folders[1].pages[0].stale);
    let page = codex_page(&core, p.id.clone(), cc_codex::HARNESS_PATH.into())
        .await
        .expect("page");
    assert_eq!(page.written_by_run.as_deref(), Some("ask-1"));
    assert!(page.blocks.contains(&CodexBlock::Heading {
        level: 2,
        text: "Unresolved names".into()
    }));
    assert!(page.blocks.contains(&CodexBlock::ListItem {
        text: "Mina Okoro: 1 run.".into()
    }));
}

/// S062: once the living wiki is written, its front page leads the pages at the Wiki's top, and a
/// graph node opens its thing's page; a thing with no page of its own opens none.
#[tokio::test(flavor = "multi_thread")]
async fn a_graph_node_opens_its_wiki_page_and_the_front_page_leads_the_tree() {
    let (_t, core) = core("cmd-node-page");
    let (p, _) = mapped(&core).await;
    let id = p.id.clone();
    let (acme, cafe) = core
        .call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            let doc = cc_ingest::documents(&store).map_err(fail)?.remove(0);
            let g = Graph::new(&store).map_err(fail)?;
            let [acme, bolt, corva, delta] = ["Acme", "Bolt", "Corva", "Delta"].map(|name| {
                g.add_node(NewNode::new("ORGANISATION", name))
                    .expect("node")
            });
            let cafe = g
                .add_node(NewNode::new("PLACE", "The café"))
                .map_err(fail)?;
            for (i, to) in [&bolt, &corva, &delta].into_iter().enumerate() {
                g.add_edge(NewEdge {
                    from: acme.clone(),
                    kind: "CONCERNS".into(),
                    to: to.clone(),
                    reason: Reason::new("they trade").map_err(fail)?,
                    deterministic: false,
                    evidence: vec![NewEvidence {
                        doc_id: doc.id.clone(),
                        start: i,
                        end: i + 1,
                        snippet: "x".into(),
                    }],
                })
                .map_err(fail)?;
            }
            Ok((acme.to_string(), cafe.to_string()))
        })
        .await
        .expect("graph rows");
    // Before the wiki is written, no page.
    assert_eq!(
        codex_node_page(&core, p.id.clone(), acme.clone())
            .await
            .expect("asked"),
        None
    );
    let id = p.id.clone();
    core.call(move |app, _| {
        let store = app.open_project(&id).map_err(fail)?;
        let plan = cc_codex::plan_wiki(&cc_codex::gather_wiki(&store).map_err(fail)?);
        Codex::new(&store)
            .map_err(fail)?
            .at("2026-11-05T01:02:03Z")
            .write_wiki("map-1", &plan, &[], &BTreeMap::new())
            .map(|_| ())
            .map_err(fail)
    })
    .await
    .expect("wiki written");

    let page = codex_node_page(&core, p.id.clone(), acme)
        .await
        .expect("asked")
        .expect("a page");
    assert_eq!(page.path, "entities/acme.md");
    assert_eq!(page.title, "Acme");
    assert_eq!(
        codex_node_page(&core, p.id.clone(), cafe)
            .await
            .expect("asked"),
        None,
        "an unlinked thing has no page of its own"
    );

    let tree = codex_tree(&core, p.id.clone()).await.expect("tree");
    let top = tree
        .folders
        .iter()
        .find(|f| f.name == "Pages")
        .expect("the top pages");
    assert_eq!(top.pages[0].path, cc_codex::WIKI_OVERVIEW_PATH, "{top:?}");
    assert_eq!(tree.front.as_deref(), Some(cc_codex::WIKI_OVERVIEW_PATH));
    assert!(top.pages.len() > 1, "{top:?}");
}

/// S439: the documents' pages stand in the documents' own folders, each document by its file's name with
/// its other pages under it.
#[test]
fn the_documents_pages_stand_in_the_folders_the_documents_are_in() {
    let page = |path: &str, title: &str| cc_ipc::CodexEntryView {
        path: path.into(),
        title: title.into(),
        stale: false,
        pages: Vec::new(),
        folder: false,
    };
    let tree = documents_in_folders(vec![
        page(
            "documents/d1/extraction.md",
            "Extraction of letters/2026/loan.md",
        ),
        page("documents/d1/source.md", "letters/2026/loan.md"),
        page("documents/d2/source.md", "Budget.md"),
        page("documents/d3/source.md", "letters/first.md"),
        // Its source page was not written: what there is of it is listed all the same.
        page(
            "documents/d4/extraction.md",
            "Extraction of letters/lost.md",
        ),
    ]);
    let shape = |pages: &[cc_ipc::CodexEntryView]| -> Vec<String> {
        fn walk(pages: &[cc_ipc::CodexEntryView], depth: usize, out: &mut Vec<String>) {
            for p in pages {
                let mark = if p.folder { "/" } else { "" };
                out.push(format!("{}{}{mark}", "  ".repeat(depth), p.title));
                walk(&p.pages, depth + 1, out);
            }
        }
        let mut out = Vec::new();
        walk(pages, 0, &mut out);
        out
    };
    assert_eq!(
        shape(&tree),
        [
            "Budget.md",
            "Extraction of letters/lost.md",
            "letters/",
            "  2026/",
            "    loan.md",
            "      Extraction",
            "  first.md",
        ]
    );
    assert_eq!(tree[2].path, "documents/letters");
    assert_eq!(tree[2].pages[0].pages[0].path, "documents/d1/source.md");
}

/// S057: the person's typed act is kept beside a page, by them and when, without editing it, and a
/// rewrite of the page keeps it; a note that says nothing is refused, saying why.
#[tokio::test(flavor = "multi_thread")]
async fn a_typed_act_is_kept_beside_a_codex_page_and_a_rewrite_keeps_it() {
    let (_t, core) = core("cmd-annotate");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let write = |body: &'static str| {
        let id = p.id.clone();
        core.call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            let page = Page {
                path: "entities/the-delay.md".into(),
                title: "The delay".into(),
                description: "What slipped, and why.".into(),
                body_md: body.into(),
                written_by_run: "run-1".into(),
                as_of: "run-1".into(),
                ..Page::default()
            };
            Codex::new(&store)
                .map_err(fail)?
                .at("2026-11-05T01:02:03Z")
                .write(Writer::Wiki, &page)
                .map_err(fail)
        })
    };
    write("The work slipped.").await.expect("written");
    let path = "entities/the-delay.md".to_string();

    let read = annotate_codex_page(
        &core,
        p.id.clone(),
        path.clone(),
        CodexAct::Dispute,
        "It slipped for the budget.".into(),
    )
    .await
    .expect("kept");
    assert_eq!(read.body_md, "The work slipped.", "the page is not edited");
    assert_eq!(read.annotations.len(), 1);
    let note = &read.annotations[0];
    assert_eq!(note.act, CodexAct::Dispute);
    assert_eq!(note.author, "You");
    assert_eq!(note.text, "It slipped for the budget.");
    assert!(
        note.at.ends_with('Z') && note.at.contains('T'),
        "{}",
        note.at
    );

    write("The work slipped by a month.")
        .await
        .expect("rewritten");
    let page = codex_page(&core, p.id.clone(), path.clone())
        .await
        .expect("page");
    assert_eq!(page.body_md, "The work slipped by a month.");
    assert_eq!(page.annotations, read.annotations, "a rewrite keeps it");

    let refused = annotate_codex_page(
        &core,
        p.id.clone(),
        path.clone(),
        CodexAct::Note,
        " ".into(),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.problem, "codex/empty-annotation");
    let gone = annotate_codex_page(
        &core,
        p.id.clone(),
        "entities/nobody.md".into(),
        CodexAct::Confirm,
        "Yes.".into(),
    )
    .await
    .unwrap_err();
    assert_eq!(gone.problem, "codex/no-page");
}

/// S055: a module the project switched on lists its Reference first, front page first, from the person's
/// file; a Reference page opens as blocks like any page.
#[tokio::test(flavor = "multi_thread")]
async fn the_codex_lists_the_reference_of_the_modules_switched_on() {
    let (_t, core) = core("cmd-reference");
    let (p, _) = mapped(&core).await;
    let module = core
        .call(|app, _| app.modules().available().map_err(fail))
        .await
        .expect("modules")[0]
        .name
        .clone();
    let front = format!("reference/{module}/index.md");
    // Off: no Reference folder, though the page is in the person's file and opens by its path.
    assert!(
        codex_tree(&core, p.id.clone())
            .await
            .expect("tree")
            .folders
            .is_empty()
    );
    let id = p.id.clone();
    let on = module.clone();
    core.call(move |app, _| {
        let store = app.open_project(&id).map_err(fail)?;
        app.modules().set(&store, &on, true).map_err(fail)
    })
    .await
    .expect("switched on");
    let tree = codex_tree(&core, p.id.clone()).await.expect("tree");
    assert_eq!(tree.folders[0].name, format!("Reference: {module}"));
    assert_eq!(tree.folders[0].pages[0].path, front);
    assert!(tree.folders[0].pages.len() > 1, "{tree:?}");
    let page = codex_page(&core, p.id.clone(), front.clone())
        .await
        .expect("page");
    assert_eq!(page.path, front);
    assert!(
        page.written_by_run
            .as_deref()
            .is_some_and(|by| by.starts_with(&format!("the module {module} "))),
        "{page:?}"
    );
    assert!(matches!(
        page.blocks.first(),
        Some(CodexBlock::Heading { level: 1, .. })
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_is_added_and_listed_with_what_its_models_are() {
    let stub = StubServer::ollama("d1:2b").await.expect("stub");
    stub.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    let (_t, core) = core("cmd-hosts");
    assert_eq!(list_hosts(&core).await.expect("none"), vec![]);
    let h = add_host(&core, stub.url(), false, None)
        .await
        .expect("added");
    assert!(h.reachable && h.trusted_for_private, "{h:?}");
    assert_eq!(h.models[0].name, "d1:2b");
    // S360: a decision model the app does not list is said to be held, and not used.
    assert_eq!(
        h.models[0].abilities,
        vec![
            "System One decisions".to_string(),
            "not used for decisions: it is not one of the app's decision models, whose licences the app has read"
                .to_string()
        ]
    );
    assert!(h.models[0].roles.is_empty());
    assert_eq!(list_hosts(&core).await.expect("listed"), vec![h]);

    let refused = add_host(&core, "http://93.184.216.34:11434".into(), false, None)
        .await
        .unwrap_err();
    assert!(!refused.message.is_empty() && !refused.next_step.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_role_is_pinned_and_unpinned_from_the_window_and_the_hosts_say_so() {
    let stub = StubServer::ollama("stub:1b").await.expect("stub");
    crate::testing::script_probe(&stub);
    let (_t, core) = core("cmd-pins");
    let h = add_host(&core, stub.url(), false, None)
        .await
        .expect("added");
    let choices = &h.models[0].pins;
    assert_eq!(
        choices.iter().map(|c| c.role.as_str()).collect::<Vec<_>>(),
        [
            "planner",
            "part-reader",
            "extractor",
            "summariser",
            "checker",
            "drafter"
        ]
    );
    assert!(choices.iter().all(|c| !c.pinned));
    assert_eq!(choices[0].words, "planner and answerer");

    let hosts = set_role_pin(&core, "planner".into(), h.id.clone(), "stub:1b".into())
        .await
        .expect("pinned");
    let pinned: Vec<&str> = hosts[0].models[0]
        .pins
        .iter()
        .filter(|c| c.pinned)
        .map(|c| c.role.as_str())
        .collect();
    assert_eq!(pinned, ["planner"]);

    let hosts = clear_role_pin(&core, "planner".into())
        .await
        .expect("unpinned");
    assert!(hosts[0].models[0].pins.iter().all(|c| !c.pinned));

    let e = set_role_pin(&core, "answerer".into(), h.id.clone(), "stub:1b".into())
        .await
        .unwrap_err();
    assert_eq!(e.problem, "models/no-such-role");
    assert_eq!(e.message, "No role is called answerer.");
    let e = set_role_pin(&core, "planner".into(), h.id, "not-there:1b".into())
        .await
        .unwrap_err();
    assert_eq!(e.problem, "models/pin-unmeasured");
}

/// S420: the Hosts screen pins System One's roles too. A decision model on the app's list is offered
/// the three roles, a pin is kept and said in the list, and unpinning lets the list decide again; a
/// decision model off the list is offered none, and pinning to one is refused in plain words.
#[tokio::test(flavor = "multi_thread")]
async fn a_decision_role_is_pinned_and_unpinned_from_the_window() {
    let stub = StubServer::ollama("pplx-decider-flash:4b")
        .await
        .expect("stub");
    stub.respond_json(
        "/api/show",
        200,
        &serde_json::json!({"details": {}, "model_info": {}, "capabilities": ["decision"]}),
    );
    stub.answers_the_decision_test();
    let (_t, core) = core("cmd-decision-pins");
    let h = add_host(&core, stub.url(), false, None)
        .await
        .expect("added");
    let choices = &h.models[0].pins;
    assert_eq!(
        choices
            .iter()
            .map(|c| (c.role.as_str(), c.words.as_str(), c.pinned))
            .collect::<Vec<_>>(),
        [
            ("decision", "decision model", false),
            ("decision-fallback", "decision model's fallback", false),
            ("locate", "Locate", false),
        ]
    );
    let pinned = |hosts: &[HostView]| -> Vec<String> {
        hosts[0].models[0]
            .pins
            .iter()
            .filter(|c| c.pinned)
            .map(|c| c.role.clone())
            .collect()
    };
    let hosts = set_role_pin(
        &core,
        "decision".into(),
        h.id.clone(),
        "pplx-decider-flash:4b".into(),
    )
    .await
    .expect("pinned");
    assert_eq!(pinned(&hosts), ["decision"]);
    assert_eq!(
        pinned(&list_hosts(&core).await.expect("listed")),
        ["decision"]
    );
    let hosts = clear_role_pin(&core, "decision".into())
        .await
        .expect("unpinned");
    assert!(pinned(&hosts).is_empty());
    // A model off the app's list is never pinned to a role of System One.
    let e = set_role_pin(&core, "locate".into(), h.id, "d1:2b".into())
        .await
        .unwrap_err();
    assert!(!e.message.is_empty() && !e.next_step.is_empty(), "{e:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_models_thinking_effort_is_offered_and_set_from_the_window() {
    let stub = StubServer::openai("qwen3.8-flash-next")
        .await
        .expect("stub");
    crate::testing::script_probe(&stub);
    let (_t, core) = core("cmd-effort");
    let h = add_host(&core, stub.url(), false, None)
        .await
        .expect("added");
    assert!(!h.can_pull, "an SGLang or vLLM server never pulls (S015)");
    let chosen = |hs: &[HostView]| -> Vec<String> {
        hs[0].models[0]
            .efforts
            .iter()
            .filter(|e| e.chosen)
            .map(|e| e.effort.clone())
            .collect()
    };
    assert_eq!(
        h.models[0]
            .efforts
            .iter()
            .map(|e| e.words.as_str())
            .collect::<Vec<_>>(),
        ["low", "medium", "high", "extra high", "the model's own"]
    );
    assert_eq!(chosen(std::slice::from_ref(&h)), ["medium"]);
    let hosts = set_model_effort(
        &core,
        h.id.clone(),
        "qwen3.8-flash-next".into(),
        "low".into(),
    )
    .await
    .expect("set");
    assert_eq!(chosen(&hosts), ["low"]);
    let e = set_model_effort(&core, h.id, "qwen3.8-flash-next".into(), "max".into())
        .await
        .unwrap_err();
    assert_eq!(e.problem, "models/no-such-effort");
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_data_cannot_be_opened_every_command_says_why() {
    let t = TempDir::new("cmd-locked").expect("temp");
    let root = t.path().join("data");
    // The shell unlocks the keys (S106): made with one keychain's, then opened with a keychain that has
    // none, which is refused there, never given new keys.
    let guard = crate::keys::KeyGuard::default();
    drop(crate::keys::open(&root, &MockKeychain::new(), None, &guard).expect("made with one key"));
    let core = {
        let guard = crate::keys::KeyGuard::default();
        Core::start(move || crate::keys::open(root, &MockKeychain::new(), None, &guard))
    };
    let e = list_projects(&core).await.unwrap_err();
    assert_eq!(e.problem, "keychain/missing");
    assert!(
        e.message
            .starts_with("This computer can't unlock your data")
    );
    assert_eq!(list_hosts(&core).await.unwrap_err(), e);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_open_in_the_harness_command_is_listed_saying_so() {
    let t = TempDir::new("cmd-locked-one").expect("temp");
    let root = t.path().join("data");
    let keys = cc_app::Keys::generate();
    let core = {
        let (root, keys) = (root.clone(), keys.clone());
        Core::start(move || App::open(root, &keys, IfMissing::Create, HOLDER).map_err(open_failure))
    };
    let demo = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let other = new_project(&core, "Other".into(), t.path().display().to_string())
        .await
        .expect("made");

    let harness = App::open(&root, &keys, IfMissing::Refuse, "the harness command")
        .expect("the harness command opens the same data");
    let held = harness.open_project(&demo.id).expect("and holds Demo");

    // Made in the same second, so listed in either order.
    let find = |all: &[ProjectSummary], id: &str| {
        all.iter().find(|p| p.id == id).cloned().expect("listed")
    };
    let listed = list_projects(&core).await.expect("every project is listed");
    assert_eq!(listed.len(), 2);
    let held_one = find(&listed, &demo.id);
    assert_eq!(held_one.name, "Demo");
    assert_eq!(
        held_one.unavailable.as_deref(),
        Some("Open in the harness command.")
    );
    assert_eq!(find(&listed, &other.id), other, "the others as usual");

    drop(held);
    let listed = list_projects(&core).await.expect("listed");
    assert_eq!(
        find(&listed, &demo.id),
        demo,
        "free once the harness command lets it go"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mapping_goes_on_to_extract_the_map_and_says_what_it_added() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("ask-map").expect("temp");
    let core = crate::testing::core(&t);
    let (_, frames) = crate::testing::mapped_with_a_model(&core, &stub).await;

    let starts: Vec<&JobFrame> = frames
        .iter()
        .filter(|f| matches!(f, JobFrame::Started { .. }))
        .collect();
    assert_eq!(
        starts.len(),
        3,
        "parsing, then extraction, then the steps with no count"
    );
    assert_eq!(
        starts[2],
        &JobFrame::Started {
            job: 7,
            words: "finishing the map: summaries, the same events and the Wiki".into(),
            total: 0
        }
    );
    match starts[1] {
        JobFrame::Started { job, words, total } => {
            assert_eq!((*job, *total), (7, 13));
            assert!(
                words.starts_with(
                    "extracting the map: 13 documents to read, 13 model calls on qwen3.8:27b at 127.0.0.1:"
                ),
                "{words}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(frames.contains(&JobFrame::Progress {
        done: 13,
        total: 13
    }));
    match frames.last() {
        Some(JobFrame::Finished { words, .. }) => {
            // What the map did, then how long it took and where the reading stands (S369).
            let (did, stands) = words
                .split_once(" The map took ")
                .expect("the time it took");
            assert!(
                did.ends_with(" Extracted 13 parts (0 unchanged): 2 things and 1 links added, 0 links merged, 0 dropped. Summaries: 13 written, 0 unchanged. Folder summaries: 1 written, 0 unchanged. Same events not joined: no System One model. Chapters: 1, 2 links and events newly placed. Digests: 1 written, 0 unchanged. Wiki: 4 pages, with 0 entity pages and 0 theme pages. Overviews: 1 written, 0 unchanged. No passage was skimmed: no host this project may use holds a System One decision model, so every passage is read as before."),
                "{words}"
            );
            let (_took, stands) = stands.split_once(". ").expect("then the reading");
            assert!(stands.starts_with("16 passages in 13 documents are indexed by their words. 0 of 16 passages are embedded: the meaning model is not downloaded, so search is by words alone. No passage is skimmed. 16 of 16 passages are read closely, for the things and links each holds. Nothing is put off for a later map. No passage waits to be read closely. No host this project may use holds a System One decision model: every passage is read with the chat model."), "{stands}");
        }
        other => panic!("expected Finished, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_stops_answering_stops_the_map_and_says_why_once() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("map-lost-host").expect("temp");
    let core = crate::testing::core(&t);
    crate::testing::script_probe(&stub);
    add_host(&core, stub.url(), false, None)
        .await
        .expect("host added");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    drop(stub);
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    map_project(
        &core,
        8,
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
    match frames.last() {
        Some(JobFrame::Stopped { total, words, .. }) => {
            assert_eq!(*total, 13);
            let words = words.as_deref().unwrap_or_default();
            assert!(
                words.starts_with("Extraction stopped: The model host ")
                    && words.contains(" is not answering at ")
                    && words.ends_with(
                        ". No parts were extracted before it stopped. Check it is running and that this computer can reach it. Then update the map to go on."
                    ),
                "{words}"
            );
        }
        other => panic!("expected Stopped, got {other:?}"),
    }
}

/// The shipping map (ADR 0153), with no model host at all: cards, a graph and a Wiki, each step
/// timed, and the short line counting what the graph holds, never "no things added".
#[tokio::test(flavor = "multi_thread")]
async fn a_fast_map_needs_no_model_and_its_short_line_counts_the_graph_it_built() {
    let t = TempDir::new("cmd-fast-map").expect("temp");
    let root = t.path().join("data");
    let core = Core::start(move || {
        App::open(root, &cc_app::Keys::generate(), IfMissing::Create, HOLDER).map_err(open_failure)
    });
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let last = map_project(
        &core,
        8,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        |_| true,
    )
    .await
    .expect("mapped");
    match last {
        JobFrame::Finished {
            words,
            short,
            needs_models,
            ..
        } => {
            assert!(!needs_models, "{words}");
            assert!(
                words.contains(" Fast prep: 13 documents, cards made, 0 labelled by System One")
                    && words.contains(" Steps: cards "),
                "{words}"
            );
            let short = short.unwrap_or_default();
            assert!(
                short.starts_with("Mapped Demo: 13 documents, ")
                    && short.contains(" things, ")
                    && !short.contains("no things"),
                "{short}"
            );
        }
        other => panic!("expected Finished, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_map_cancelled_after_one_file_stops_before_the_second_and_says_what_it_did() {
    let (_t, core) = core("cmd-map-stop");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let cancel = Arc::new(AtomicBool::new(false));
    let frames = Arc::new(Mutex::new(Vec::new()));
    let (sink, flag) = (frames.clone(), cancel.clone());
    let last = map_project(&core, 2, p.id.clone(), cancel, move |f| {
        if matches!(f, JobFrame::Progress { done: 1, .. }) {
            flag.store(true, Ordering::Relaxed);
        }
        sink.lock().expect("frames").push(f);
        true
    })
    .await
    .expect("stopped, not failed");
    assert_eq!(
        last,
        JobFrame::Stopped {
            done: 1,
            total: 13,
            words: Some(
                "Stopped after mapping 1 of 13 files. What was mapped is kept; update the map to go on."
                    .into()
            ),
        }
    );
    assert!(
        !frames
            .lock()
            .expect("frames")
            .contains(&JobFrame::Progress { done: 2, total: 13 }),
        "the second file was never mapped"
    );
    let listed = list_projects(&core).await.expect("list").remove(0);
    assert_eq!(listed.documents, 1);
}

#[test]
fn a_map_note_names_what_was_left_out_in_words_not_codes() {
    assert_eq!(
        drop_note("dangling-end", 3),
        "A link to something the passage never named: 3 left out."
    );
    assert_eq!(
        drop_note("quote-not-found", 1),
        "A quote not found in the document: 1 left out."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_measurement_shows_on_the_model_and_measure_again_fixes_it() {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    stub.script_chat(ChatScript::error(503, "server busy"));
    let (_t, core) = core("cmd-remeasure");
    let h = add_host(&core, stub.url(), false, None)
        .await
        .expect("added");
    let not_measured = vec![
        "chat".to_string(),
        "not measured: the host refused it with status 503; measure it again".to_string(),
    ];
    assert_eq!(h.models[0].abilities, not_measured);
    assert!(h.models[0].roles.is_empty(), "never routed unmeasured");
    let listed = list_hosts(&core).await.expect("listed");
    assert_eq!(
        listed[0].models[0].abilities, not_measured,
        "kept, not shown once"
    );

    crate::testing::script_probe(&stub);
    let again = remeasure_host(&core, h.id.clone(), |_| {})
        .await
        .expect("measured");
    assert!(
        again.models[0]
            .roles
            .contains(&"planner and answerer".to_string())
    );
    assert!(
        !again.models[0]
            .abilities
            .iter()
            .any(|a| a.starts_with("not measured")),
        "{:?}",
        again.models[0].abilities
    );
    assert_eq!(list_hosts(&core).await.expect("listed"), vec![again]);

    let e = remeasure_host(&core, "nowhere-1".into(), |_| {})
        .await
        .unwrap_err();
    assert_eq!(e.problem, "models/no-such-host");
}

// ---- S116, S117 Settings › Add-ons lists every module, carried or added, with its state ----

#[tokio::test(flavor = "multi_thread")]
async fn add_ons_list_every_module_the_app_carries_with_its_state() {
    let (t, core) = core("cmd-add-ons");
    let listed = add_on_modules(&core).await.expect("listed");
    let org = listed
        .iter()
        .find(|m| m.name == "org")
        .expect("the org module");
    assert_eq!(org.tier, "D");
    assert_eq!(org.version, "1.0.0");
    assert!(org.refused.is_empty(), "{org:?}");
    assert!(org.kinds.iter().any(|k| k == "org.SELLS"), "{org:?}");
    assert!(org.off.is_none() && !org.added, "{org:?}");

    // S117: a tier X module added to the data folder while the app runs is listed at once, installed
    // but off, and is not offered to a project.
    let dir = t.path().join("data/modules/probe");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(
        dir.join("module.json"),
        r#"{"id":"probe","version":"0.1.0","tier":"X","publisher":"An invented publisher","title":"Probe","about":"An invented module.","server":{"command":["./serve"]}}"#,
    )
    .expect("manifest");
    std::fs::write(dir.join("serve"), "#!/bin/sh\n").expect("server");
    let listed = add_on_modules(&core).await.expect("listed");
    let probe = listed.iter().find(|m| m.name == "probe").expect("listed");
    assert!(probe.added && probe.refused.is_empty(), "{probe:?}");
    assert_eq!(probe.off.as_deref(), Some(cc_app::modules::TIER_X_OFF));
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let offered = project_modules(&core, p.id).await.expect("offered");
    assert!(!offered.iter().any(|m| m.name == "probe"), "{offered:?}");
}

// ---- S139 the window lists a project's modules and switches one ----

/// S118: the first pack on is the Main pack; the suggestion card, with no System One model, says
/// "Choose a pack yourself" and what it needs, and is put away; a pack not on the card is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_s_main_pack_and_its_suggestion_card() {
    let (_t, core) = core("cmd-s118");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let on = set_project_module(&core, p.id.clone(), "org".into(), true)
        .await
        .expect("on");
    assert!(
        on.iter().any(|m| m.name == "org" && m.on && m.primary),
        "{on:?}"
    );
    let main = set_main_module(&core, p.id.clone(), "org".into())
        .await
        .expect("main");
    assert_eq!(main, on);
    set_project_module(&core, p.id.clone(), "org".into(), false)
        .await
        .expect("off");

    let card = module_suggestion(&core, p.id.clone()).await.expect("card");
    assert_eq!(card.kind, "nothing");
    let card = suggest_modules(&core, p.id.clone()).await.expect("card");
    assert_eq!(card.kind, "cannot", "{card:?}");
    assert!(
        card.words
            .starts_with("Choose a pack yourself: the suggestion needs"),
        "{card:?}"
    );
    assert_eq!(
        module_suggestion(&core, p.id.clone()).await.expect("card"),
        card
    );
    let refused = accept_modules(&core, p.id.clone(), vec!["org".into()])
        .await
        .unwrap_err();
    assert_eq!(refused.problem, "app/module-not-offered");
    let card = decline_modules(&core, p.id.clone())
        .await
        .expect("put away");
    assert_eq!(card.kind, "nothing");
}

/// S119: the composer's picker lists a project's perspectives, the base one alone with no pack, as its
/// default, and the cap; one not in the library is refused in words; one held is taken in as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_s_perspectives_are_listed_for_the_picker() {
    let (_t, core) = core("cmd-s119");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let view = project_angles(&core, p.id.clone()).await.expect("listed");
    assert_eq!(view.cap, 4);
    assert_eq!(
        view.held,
        [cc_ipc::AngleView {
            id: "general".into(),
            handle: "@general".into(),
            name: "General".into(),
            module: None,
            default: true,
            off: None,
        }]
    );
    assert!(view.library.iter().all(|a| a.id != "general"), "{view:?}");
    let refused = swap_angle(&core, p.id.clone(), "nowhere.else".into(), None)
        .await
        .unwrap_err();
    assert_eq!(refused.problem, "app/no-such-angle");
    let same = swap_angle(&core, p.id.clone(), "general".into(), None)
        .await
        .expect("held already");
    assert_eq!(same, view);
}

/// S120: a project's document types are listed with the rest of the library; one taken in is held and
/// leaves the library's list; a document's type the person chooses outranks the suggestion, and a type
/// the project does not hold is refused in words.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_s_document_types_are_listed_taken_in_and_chosen() {
    let (_t, core) = core("cmd-s120");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    core.call(|app, _| {
        cc_app::doc_types::add(
            app.person(),
            &cc_app::doc_types::NewType {
                name: "Meeting note".into(),
                recognise: "Notes of a meeting.".into(),
                fields: vec![cc_app::doc_types::TypeField {
                    name: "held on".into(),
                    kind: cc_app::doc_types::FieldKind::Date,
                    required: true,
                }],
                ..Default::default()
            },
            None,
        )
        .map_err(fail)?;
        Ok(())
    })
    .await
    .expect("added");
    let view = document_types(&core, p.id.clone()).await.expect("listed");
    assert!(view.held.is_empty());
    assert_eq!(view.library.len(), 1);
    assert_eq!(view.library[0].id, "own.meeting-note");
    assert_eq!(view.library[0].fields[0].kind, "date");
    assert_eq!(view.library[0].sources, "comments");
    assert_eq!(view.library[0].marking, "none");
    let view = take_document_type(&core, p.id.clone(), "own.meeting-note".into())
        .await
        .expect("taken in");
    assert_eq!(view.held.len(), 1);
    assert!(view.library.is_empty());
    assert!(!view.held[0].update);
    let refused = choose_document_type(
        &core,
        p.id.clone(),
        "notes.md".into(),
        Some("own.nothing".into()),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.problem, "app/no-such-document-type");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_s_modules_are_listed_and_one_is_switched_on_and_off() {
    let (_t, core) = core("cmd-modules");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let listed = project_modules(&core, p.id.clone()).await.expect("listed");
    let org = listed
        .iter()
        .find(|m| m.name == "org")
        .expect("the org module");
    assert!(!org.on);
    assert_eq!(org.title, "An organisation's own knowledge");
    assert!(org.kinds.iter().any(|k| k == "org.OFFER"), "{org:?}");

    let on = set_project_module(&core, p.id.clone(), "org".into(), true)
        .await
        .expect("on");
    assert!(on.iter().any(|m| m.name == "org" && m.on), "{on:?}");
    assert_eq!(
        project_modules(&core, p.id.clone()).await.expect("listed"),
        on
    );
    let off = set_project_module(&core, p.id.clone(), "org".into(), false)
        .await
        .expect("off");
    assert!(off.iter().all(|m| !m.on), "{off:?}");

    let none = set_project_module(&core, p.id.clone(), "nonesuch".into(), true)
        .await
        .unwrap_err();
    assert_eq!(
        none.message,
        "There is no module called nonesuch that can run here."
    );
    assert!(none.next_step.starts_with("The modules are: "), "{none:?}");
    let nowhere = project_modules(&core, "no-such-project".into())
        .await
        .unwrap_err();
    assert_eq!(
        nowhere.message,
        "That project is not in your list any more."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_projects_folders_are_listed_with_the_working_folder_and_changed_from_sources() {
    let (t, core) = core("cmd-folders");
    let p = new_project(&core, "Reply".into(), demo_in(&t, "reply"))
        .await
        .expect("made");
    let company = demo_in(&t, "company");
    core.call({
        let (id, company) = (p.id.clone(), company.clone());
        move |app, _| {
            app.add_folder(&id, Path::new(&company)).map_err(fail)?;
            Ok(())
        }
    })
    .await
    .expect("added");
    let listed = project_folders(&core, p.id.clone()).await.expect("folders");
    let words: Vec<(&str, &str)> = listed
        .iter()
        .map(|f| (f.name.as_str(), f.words.as_str()))
        .collect();
    assert_eq!(
        words,
        vec![("reply", "Working Folder"), ("company", "read")]
    );

    let refused = change_folder(&core, p.id.clone(), listed[0].path.clone(), false, false)
        .await
        .unwrap_err();
    assert!(
        refused
            .message
            .ends_with("is the Working Folder, so it can't be removed."),
        "{}",
        refused.message
    );
    let now = change_folder(&core, p.id.clone(), company.clone(), true, false)
        .await
        .expect("working");
    assert!(now[1].working && !now[0].working);
    let now = change_folder(&core, p.id.clone(), listed[0].path.clone(), false, false)
        .await
        .expect("removed");
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].name, "company");
}

#[tokio::test(flavor = "multi_thread")]
async fn add_a_folder_opens_the_dialog_from_the_core_and_cancel_changes_nothing() {
    use crate::pickers::testing::FakePickers;
    let (t, core) = core("cmd-pick");
    let p = new_project(&core, "Reply".into(), demo_in(&t, "reply"))
        .await
        .expect("made");
    let cancel = Arc::new(FakePickers::default());
    let same = add_folder(&core, cancel, p.id.clone())
        .await
        .expect("cancel");
    assert_eq!(same.len(), 1, "Cancel changes nothing");

    let company = demo_in(&t, "company");
    let chosen = Arc::new(FakePickers {
        folder: Some(PathBuf::from(&company)),
        ..FakePickers::default()
    });
    let now = add_folder(&core, chosen.clone(), p.id.clone())
        .await
        .expect("added");
    assert_eq!(now[1].name, "company");
    let again = add_folder(&core, chosen, p.id.clone()).await.unwrap_err();
    assert!(
        again.message.starts_with("The project already reads"),
        "{}",
        again.message
    );

    let picked = pick_folder(Arc::new(FakePickers {
        folder: Some(PathBuf::from(&company)),
        ..FakePickers::default()
    }))
    .await
    .expect("picked")
    .expect("a folder");
    assert_eq!(
        (picked.name.as_str(), picked.path.as_str()),
        ("company", company.as_str())
    );
    assert_eq!(
        pick_folder(Arc::new(FakePickers::default()))
            .await
            .expect("cancel"),
        None
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_dropped_in_are_added_and_a_file_dropped_is_refused_saying_so() {
    let (t, core) = core("cmd-drop");
    let p = new_project(&core, "Reply".into(), demo_in(&t, "reply"))
        .await
        .expect("made");
    let company = PathBuf::from(demo_in(&t, "company"));
    let file = company.join("01-exhibition-plan.md");
    let drops = crate::pickers::Drops::default();
    let id = drops.keep(vec![company.clone(), file.clone()]);
    let added = add_dropped(&core, &drops, p.id.clone(), id)
        .await
        .expect("added");
    assert_eq!(added.folders.len(), 2);
    assert_eq!(added.refused.len(), 1);
    assert_eq!(
        added.refused[0].message,
        format!("{} is a file, not a folder.", file.display())
    );
    let gone = add_dropped(&core, &drops, p.id.clone(), id)
        .await
        .unwrap_err();
    assert_eq!(gone.problem, "desktop/drop-gone", "a drop is added once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_word_file_is_chosen_at_the_working_folder_after_the_backup_warning_every_time() {
    use crate::pickers::{BackupAnswer, testing::FakePickers};
    let (t, core) = core("cmd-document");
    let folder = demo_in(&t, "reply");
    let p = new_project(&core, "Reply".into(), folder.clone())
        .await
        .expect("made");
    let folder = PathBuf::from(folder).canonicalize().expect("absolute");
    let file = folder.join("05-fit-out-handover.docx");
    let answering = |backup: BackupAnswer| {
        Arc::new(FakePickers {
            word_file: Some(file.clone()),
            backup,
            ..FakePickers::default()
        })
    };

    // Cancel at the warning changes nothing; the picker opened at the Working Folder.
    let cancel = answering(BackupAnswer::Cancel);
    let none = choose_working_document(&core, cancel.clone(), p.id.clone())
        .await
        .expect("cancel");
    assert_eq!(none, None);
    assert_eq!(
        *cancel.opened_at.lock().expect("lock"),
        vec![folder.clone()]
    );
    assert_eq!(
        *cancel.asked.lock().expect("lock"),
        vec!["Make a backup of 05-fit-out-handover.docx first".to_string()]
    );

    let made = choose_working_document(&core, answering(BackupAnswer::Make), p.id.clone())
        .await
        .expect("chosen")
        .expect("a document");
    assert_eq!(made.name, "05-fit-out-handover.docx");
    let backup = made.backup.expect("a backup");
    assert!(
        backup.starts_with("05-fit-out-handover (backup "),
        "{backup}"
    );
    assert!(folder.join("Backups").join(&backup).exists());

    // Chosen again, it warns again; "I have a backup" makes none.
    let have = answering(BackupAnswer::Have);
    let again = choose_working_document(&core, have.clone(), p.id.clone())
        .await
        .expect("chosen")
        .expect("a document");
    assert_eq!(again.backup, None);
    assert_eq!(
        have.asked.lock().expect("lock").len(),
        1,
        "warned every time"
    );
    assert_eq!(
        working_document(&core, p.id.clone()).await.expect("read"),
        Some(cc_ipc::WorkingDocumentView {
            backup: None,
            ..again
        })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_from_elsewhere_is_copied_in_only_on_a_yes_and_a_new_one_is_made_blank() {
    use crate::pickers::testing::FakePickers;
    let (t, core) = core("cmd-document-copy");
    let folder = demo_in(&t, "reply");
    let p = new_project(&core, "Reply".into(), folder.clone())
        .await
        .expect("made");
    let elsewhere = PathBuf::from(demo_in(&t, "downloads")).join("Response form.docx");
    std::fs::rename(
        elsewhere.with_file_name("09-steering-group-minutes.docx"),
        &elsewhere,
    )
    .expect("renamed");
    let no = Arc::new(FakePickers {
        word_file: Some(elsewhere.clone()),
        ..FakePickers::default()
    });
    assert_eq!(
        choose_working_document(&core, no.clone(), p.id.clone())
            .await
            .expect("cancel"),
        None
    );
    assert!(no.asked.lock().expect("lock")[0].starts_with(
        "Copy it into the Working Folder? | Response form.docx is outside the Working Folder"
    ));
    let yes = Arc::new(FakePickers {
        word_file: Some(elsewhere.clone()),
        yes: true,
        ..FakePickers::default()
    });
    let copied = choose_working_document(&core, yes, p.id.clone())
        .await
        .expect("copied")
        .expect("a document");
    assert!(
        copied.path.starts_with(&folder) || copied.path.contains("/reply/"),
        "{}",
        copied.path
    );
    assert_eq!(copied.backup, None, "a fresh copy needs no backup");

    let blank = create_working_document(
        &core,
        Arc::new(FakePickers::default()),
        p.id.clone(),
        "Harbour response".into(),
        false,
    )
    .await
    .expect("made")
    .expect("a document");
    assert_eq!(blank.name, "Harbour response.docx");
    let taken = create_working_document(
        &core,
        Arc::new(FakePickers::default()),
        p.id.clone(),
        "Harbour response".into(),
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(taken.problem, "app/name-taken");
    clear_working_document(&core, p.id.clone())
        .await
        .expect("cleared");
    assert_eq!(
        working_document(&core, p.id.clone()).await.expect("read"),
        None
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_working_document_opens_with_its_stamp_saves_into_itself_and_a_change_outside_is_asked_about()
 {
    use crate::pickers::{BackupAnswer, testing::FakePickers};
    let (t, core) = core("cmd-save");
    let folder = demo_in(&t, "reply");
    let p = new_project(&core, "Reply".into(), folder.clone())
        .await
        .expect("made");
    let file = PathBuf::from(&folder)
        .canonicalize()
        .expect("absolute")
        .join("05-fit-out-handover.docx");
    choose_working_document(
        &core,
        Arc::new(FakePickers {
            word_file: Some(file.clone()),
            backup: BackupAnswer::Have,
            ..FakePickers::default()
        }),
        p.id.clone(),
    )
    .await
    .expect("chosen");
    let opened = open_working_document(&core, p.id.clone())
        .await
        .expect("opened");
    assert_eq!(opened.name, "05-fit-out-handover.docx");
    assert_eq!(
        working_document_stamp(&core, p.id.clone())
            .await
            .expect("stamp"),
        opened.stamp
    );

    let edited = std::fs::read(Path::new(&demo_folder()).join("09-steering-group-minutes.docx"))
        .expect("other");
    let saved = save_working_document(
        &core,
        p.id.clone(),
        edited.clone(),
        opened.stamp.clone(),
        None,
    )
    .await
    .expect("saved");
    assert_eq!(std::fs::read(&file).expect("read"), edited, "into itself");
    assert_eq!(saved.kept, None);

    // Saved again from the old stamp: the file changed since, so the person is asked.
    let refused = save_working_document(
        &core,
        p.id.clone(),
        opened.bytes.clone(),
        opened.stamp.clone(),
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.problem, "app/changed-outside");
    let mine = save_working_document(
        &core,
        p.id.clone(),
        opened.bytes.clone(),
        opened.stamp,
        Some(cc_ipc::KeepView::Mine),
    )
    .await
    .expect("kept mine");
    assert!(
        mine.kept
            .expect("a copy")
            .starts_with("05-fit-out-handover (changed outside 20")
    );
    assert_eq!(std::fs::read(&file).expect("read"), opened.bytes);

    let asked = Arc::new(FakePickers {
        unsaved: cc_ipc::UnsavedAnswer::DontSave,
        ..FakePickers::default()
    });
    assert_eq!(
        ask_unsaved(asked.clone(), "Response.docx".into())
            .await
            .expect("asked"),
        cc_ipc::UnsavedAnswer::DontSave
    );
    assert_eq!(
        *asked.asked.lock().expect("lock"),
        vec!["Save changes to Response.docx?".to_string()]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_project_pane_lists_the_working_folders_files_and_the_layout_is_kept() {
    use crate::pickers::testing::FakePickers;
    let (t, core) = core("cmd-files");
    let folder = demo_in(&t, "reply");
    std::fs::create_dir_all(Path::new(&folder).join("drafts")).expect("dir");
    std::fs::write(Path::new(&folder).join("drafts/notes.md"), "Notes.").expect("write");
    std::fs::write(Path::new(&folder).join("~$t-out-handover.docx"), "owner").expect("write");
    let p = new_project(&core, "Reply".into(), folder.clone())
        .await
        .expect("made");
    create_working_document(
        &core,
        Arc::new(FakePickers::default()),
        p.id.clone(),
        "Harbour response".into(),
        false,
    )
    .await
    .expect("made");
    let files = working_files(&core, p.id.clone()).await.expect("files");
    assert_eq!(files.folder, "reply");
    assert_eq!(files.files[0].name, "drafts", "folders first");
    assert!(files.files[0].folder);
    assert_eq!(
        (files.files[1].path.as_str(), files.files[1].depth),
        ("drafts/notes.md", 1)
    );
    assert!(
        !files.files.iter().any(|f| f.name.starts_with("~$")),
        "Word's owner files left out"
    );
    let doc = files
        .files
        .iter()
        .find(|f| f.name == "Harbour response.docx")
        .expect("listed");
    assert!(doc.working);
    assert_eq!(doc.doc, None, "not mapped yet");

    // The folder the project keeps its Wiki in is marked, and so is all that is inside it, so the pane
    // lists it closed; no other folder is (S342).
    let wiki = Path::new(&folder).join("wiki");
    std::fs::create_dir_all(wiki.join("How-We-Work")).expect("dir");
    std::fs::write(wiki.join("How-We-Work/Style.md"), "# Style\n").expect("write");
    // A folder named wiki further down is any folder.
    std::fs::create_dir_all(Path::new(&folder).join("drafts/wiki")).expect("dir");
    std::fs::write(Path::new(&folder).join("drafts/wiki/old.md"), "Old.").expect("write");
    let files = working_files(&core, p.id.clone()).await.expect("files");
    let row = |path: &str| {
        files
            .files
            .iter()
            .find(|f| f.path == path)
            .unwrap_or_else(|| panic!("{path} listed"))
    };
    assert!(row("wiki").wiki && row("wiki").inside.is_none());
    assert_eq!(row("wiki/How-We-Work").inside.as_deref(), Some("wiki"));
    assert!(!row("wiki/How-We-Work").wiki);
    assert_eq!(
        row("wiki/How-We-Work/Style.md").inside.as_deref(),
        Some("wiki")
    );
    assert!(!row("drafts").wiki);
    assert_eq!(row("drafts/notes.md").inside, None);
    assert!(!row("drafts/wiki").wiki);
    assert_eq!(row("drafts/wiki/old.md").inside, None);
    // S438: a page's file says which page of the Wiki it is; no other file does.
    assert_eq!(
        row("wiki/How-We-Work/Style.md").page.as_deref(),
        Some("How-We-Work/Style.md")
    );
    assert_eq!(row("wiki/How-We-Work").page, None);
    assert_eq!(row("drafts/wiki/old.md").page, None);
    // S439: the folders below are listed too, down to a depth no one works at, which says it is not.
    let deep: Vec<String> = (1..=13).map(|n| format!("level {n}")).collect();
    std::fs::create_dir_all(Path::new(&folder).join(deep.join("/"))).expect("dir");
    let files = working_files(&core, p.id.clone()).await.expect("files");
    let level = |n: usize| files.files.iter().find(|f| f.path == deep[..n].join("/"));
    assert!(!level(5).expect("listed").unlisted);
    assert!(level(12).expect("listed").unlisted);
    assert!(level(13).is_none());

    let listed = list_projects(&core).await.expect("list");
    assert_eq!(
        listed[0].working_document.as_deref(),
        Some("Harbour response.docx")
    );
    assert_eq!(listed[0].edited.as_deref(), Some("today"));

    let first = window_layout(&core).await.expect("layout");
    assert!(first.project_open && first.companion_open);
    let kept = set_window_layout(
        &core,
        cc_ipc::LayoutView {
            project_open: false,
            companion_open: true,
            project_width: 90,
            companion_width: 420,
        },
    )
    .await
    .expect("kept");
    assert_eq!(kept.project_width, 200, "held to its least");
    assert_eq!(window_layout(&core).await.expect("layout"), kept);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_new_project_sheet_is_checked_step_by_step_and_made_in_one_go() {
    let (t, core) = core("cmd-draft");
    let reply = demo_in(&t, "reply");
    let draft = |name: &str, kind: &str| cc_ipc::NewProjectDraft {
        name: name.into(),
        folders: vec![cc_ipc::DraftFolderView {
            path: reply.clone(),
            keep: false,
        }],
        working: 0,
        draw_on: vec![],
        document: cc_ipc::DraftDocumentView {
            kind: kind.into(),
            path: None,
            backup: None,
            name: Some("Harbour response".into()),
            from: None,
        },
        private: false,
    };
    let c = check_new_project(&core, draft("", "undecided"))
        .await
        .expect("check");
    assert_eq!(
        c.steps[0].missing.as_deref(),
        Some("Give the project a name.")
    );
    assert!(!c.steps[1].complete);
    let made = make_new_project(&core, draft("", "undecided"))
        .await
        .expect("made");
    assert_eq!((made.project, made.step), (None, Some(0)), "nothing made");
    assert!(list_projects(&core).await.expect("list").is_empty());

    let made = make_new_project(&core, draft("Reply", "create"))
        .await
        .expect("made");
    let p = made.project.expect("a project");
    assert_eq!(p.working_document.as_deref(), Some("Harbour response.docx"));

    let drops = crate::pickers::Drops::default();
    let file = PathBuf::from(&reply).join("01-exhibition-plan.md");
    let id = drops.keep(vec![PathBuf::from(&reply), file]);
    let dropped = dropped_folders(&drops, id).expect("dropped");
    assert_eq!(dropped.folders.len(), 1);
    assert!(
        dropped.refused[0]
            .message
            .ends_with("is a file, not a folder.")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cited_documents_file_is_found_in_whichever_folder_holds_it() {
    let (t, core) = core("cmd-open-file");
    let reply = demo_in(&t, "reply");
    let p = new_project(&core, "Reply".into(), reply.clone())
        .await
        .expect("made");
    let company = demo_in(&t, "company");
    core.call({
        let (id, company) = (p.id.clone(), company.clone());
        move |app, _| {
            app.add_folder(&id, Path::new(&company)).map_err(fail)?;
            let entry = app.projects().map_err(fail)?.remove(0);
            app.map(&entry, |_| {}).map_err(fail)?;
            Ok(())
        }
    })
    .await
    .expect("mapped");
    let second = cc_ingest::doc_id("company › 01-exhibition-plan.md");
    let file = document_file(&core, p.id.clone(), second)
        .await
        .expect("found");
    assert_eq!(
        file,
        PathBuf::from(&company)
            .canonicalize()
            .expect("absolute")
            .join("01-exhibition-plan.md")
    );
    std::fs::remove_file(&file).expect("gone");
    let gone = document_file(
        &core,
        p.id.clone(),
        cc_ingest::doc_id("company › 01-exhibition-plan.md"),
    )
    .await
    .unwrap_err();
    assert_eq!(gone.problem, "app/document-gone");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_renamed_and_deleted_only_after_the_native_dialog_naming_who_draws_on_it() {
    use crate::pickers::testing::FakePickers;
    let (t, core) = core("cmd-delete");
    let company = new_project(&core, "Company".into(), demo_in(&t, "company"))
        .await
        .expect("made");
    let reply = new_project_drawing_on(
        &core,
        "Reply".into(),
        demo_in(&t, "reply"),
        false,
        vec![company.id.clone()],
    )
    .await
    .expect("made");
    let taken = rename_project(&core, reply.id.clone(), "company".into())
        .await
        .unwrap_err();
    assert_eq!(taken.message, "There is already a project called company.");
    let renamed = rename_project(&core, reply.id.clone(), "Harbour reply".into())
        .await
        .expect("renamed");
    assert_eq!(renamed.name, "Harbour reply");

    let no = Arc::new(FakePickers::default());
    assert!(
        !delete_project(&core, no.clone(), company.id.clone())
            .await
            .expect("asked")
    );
    assert_eq!(
        no.asked.lock().expect("lock")[0],
        "Delete Company? | Its folders and files are not touched: what goes is its map, its Wiki, its chats and the saved model replies only it used. This cannot be undone. Harbour reply draws on it: its claims that cite it will show their source is gone."
    );
    assert_eq!(
        list_projects(&core).await.expect("list").len(),
        2,
        "Cancel deletes nothing"
    );
    let yes = Arc::new(FakePickers {
        yes: true,
        ..FakePickers::default()
    });
    assert!(
        delete_project(&core, yes, company.id.clone())
            .await
            .expect("deleted")
    );
    assert_eq!(list_projects(&core).await.expect("list").len(), 1);
    let sources = project_sources(&core, reply.id.clone())
        .await
        .expect("sources");
    assert!(sources[0].gone, "shown as gone where it was drawn on");
    assert!(Path::new(&demo_in(&t, "check")).exists());
}

/// S108: Export… checks the passphrase before the system's dialog opens, writes nothing on Cancel, and
/// makes the export's folder where the person says, never inside a folder a project reads.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_is_exported_where_the_folder_dialog_says_under_a_passphrase_typed_twice() {
    use crate::pickers::testing::FakePickers;
    let (t, core) = core("cmd-export");
    let work = demo_in(&t, "company");
    let company = new_project(&core, "Company".into(), work.clone())
        .await
        .expect("made");
    let away = t.path().join("away");
    std::fs::create_dir_all(&away).expect("a place of the person's");
    let pass = "nine lamps over the quay".to_string();
    let export = |pickers: Arc<FakePickers>, passphrase: &str, again: &str| {
        export_project(
            &core,
            pickers,
            company.id.clone(),
            passphrase.to_string(),
            again.to_string(),
        )
    };
    let to = |folder: &Path| {
        Arc::new(FakePickers {
            folder: Some(folder.to_path_buf()),
            ..FakePickers::default()
        })
    };

    // Refused before any dialog: too short, or typed two ways.
    let short = export(to(&away), "short", "short").await.unwrap_err();
    assert_eq!(short.problem, "store/export-passphrase");
    let differ = export(to(&away), &pass, "nine lamps over the quai")
        .await
        .unwrap_err();
    assert_eq!(differ.message, "The two passphrases are not the same.");
    // Cancel in the dialog: nothing is written.
    let cancelled = export(Arc::new(FakePickers::default()), &pass, &pass)
        .await
        .expect("asked");
    assert_eq!(cancelled, None);
    assert_eq!(std::fs::read_dir(&away).expect("away").count(), 0);
    // A folder the project reads is refused in the core's words.
    let inside = export(to(Path::new(&work)), &pass, &pass)
        .await
        .unwrap_err();
    assert_eq!(inside.problem, "app/export-inside-folder");
    assert!(!Path::new(&work).join("manifest.json").exists());

    let out = export(to(&away), &pass, &pass)
        .await
        .expect("exported")
        .expect("a folder was chosen");
    let folder = Path::new(&out.folder);
    assert_eq!(
        folder.parent(),
        Some(away.canonicalize().expect("path").as_path())
    );
    assert!(folder.join("project.db").is_file());
    assert!(folder.join("manifest.json").is_file());
    assert_eq!(
        out.words,
        format!(
            "Company was exported to {}. It opens only with the passphrase you chose, which is kept nowhere: keep it with the export.",
            out.folder
        )
    );
    assert_eq!(
        list_projects(&core).await.expect("list").len(),
        1,
        "the project stays"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_web_address_is_refused_offline_in_the_cores_words_and_fetch_again_asks_first() {
    use crate::pickers::testing::FakePickers;
    let (t, core) = core("cmd-web");
    let p = new_project(&core, "Reply".into(), demo_in(&t, "reply"))
        .await
        .expect("made");
    core.call(|app, _| {
        app.gateway().set_mode(cc_egress::Mode::Offline);
        Ok(())
    })
    .await
    .expect("offline");
    let err = add_web_address(
        &core,
        Arc::new(FakePickers::default()),
        p.id.clone(),
        "https://buyer.example/notices/42".into(),
        false,
    )
    .await
    .unwrap_err();
    assert_eq!(err.problem, "app/web-offline");
    let no = Arc::new(FakePickers::default());
    let pages = add_web_address(
        &core,
        no.clone(),
        p.id.clone(),
        "https://buyer.example/notices/42".into(),
        true,
    )
    .await
    .expect("asked");
    assert!(pages.is_empty(), "Cancel fetches nothing");
    assert!(no.asked.lock().expect("lock")[0].starts_with(
        "Fetch it again? | https://buyer.example/notices/42 is fetched again as it is now"
    ));
}

/// S044: a question is answered on the asker's thread while a long job holds the core's: the job here
/// waits until the question has been answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_answered_while_a_long_job_runs() {
    let t = TempDir::new("cmd-ask-while-mapping").expect("temp");
    let core = crate::testing::core(&t);
    new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let (release, held) = std::sync::mpsc::channel::<()>();
    let job = {
        let core = core.clone();
        tokio::spawn(async move {
            core.call(move |_, _| {
                held.recv_timeout(std::time::Duration::from_secs(20))
                    .map_err(|_| {
                        Failure::from(cc_catalogue::Entry::new(
                            "test/never-released",
                            "never released",
                            "",
                        ))
                    })
            })
            .await
        })
    };
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let projects = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        core.ask_call(|app, _| app.projects().map_err(|e| Failure::from(e.entry()))),
    )
    .await
    .expect("answered while the job holds the core's thread")
    .expect("projects");
    assert_eq!(projects.len(), 1);
    release.send(()).expect("released");
    job.await.expect("joined").expect("the job ends");
}

/// S044: a question's calls go out on connections of the asker's own. A kept connection is driven by the
/// runtime that opened it, and the core's runs only while a command on its thread waits on it: a question
/// that took up the connection the core's thread had just used would wait for the core's next command.
#[tokio::test(flavor = "multi_thread")]
async fn a_questions_call_never_waits_on_a_connection_the_cores_thread_opened() {
    let (hp, connections) = cc_egress::testing::host_that_keeps_its_connections_open()
        .await
        .expect("a host");
    let (_t, core) = core("cmd-ask-own-connections");
    let get = {
        let url = format!("http://{hp}/api/version");
        move || cc_egress::OutboundRequest::get(url.clone(), cc_egress::Purpose::ModelCall)
    };
    // The core's thread calls the host, as a map or a host's check does, and goes on a moment, so its
    // connection is kept for its next call. Then its runtime is idle.
    {
        let get = get.clone();
        core.call(move |app, rt| {
            app.gateway().allow_model_host(hp);
            let answer = rt.block_on(app.gateway().send(get())).map_err(fail)?;
            rt.block_on(async { tokio::time::sleep(std::time::Duration::from_millis(50)).await });
            Ok(answer.text())
        })
        .await
        .expect("the core's call");
    }
    assert_eq!(connections.load(Ordering::SeqCst), 1);
    // The question's call at once: the host is allowed for it too, the settings being one, and it is
    // answered while nothing drives the core's runtime.
    let answer = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        core.ask_call(move |app, rt| {
            rt.block_on(app.gateway().send(get()))
                .map(|r| r.text())
                .map_err(fail)
        }),
    )
    .await
    .expect("answered while the core's runtime is idle")
    .expect("the question's call");
    assert_eq!(answer, "ok");
    assert_eq!(
        connections.load(Ordering::SeqCst),
        2,
        "the question's call opened a connection of its own"
    );
}

/// In a development run the editor asks for a font by its plain name, and the app, holding no built
/// window, reads it from our fork's fonts package; a name that is no font file is given nothing.
#[cfg(debug_assertions)]
#[test]
fn a_development_run_reads_the_editors_fonts_from_the_fork() {
    let font = dev_font("Carlito-Regular.ttf").expect("the fork's fonts package holds Carlito");
    assert_eq!(&font[..4], &[0x00, 0x01, 0x00, 0x00], "a TrueType file");
    assert!(dev_font("Carlito-Nowhere.ttf").is_none());
    assert!(dev_font("../licenses/OFL-Carlito.txt").is_none());
    assert!(dev_font("sources.json").is_none());
}

// ---- S015 a model pulled onto an Ollama host from the window ----

/// A core whose pulls read their offer from `stub` as Ollama's registry, so no test reaches the internet.
fn core_pulling_from(name: &str, stub: &StubServer) -> (TempDir, Core) {
    let t = TempDir::new(name).expect("temp");
    let root = t.path().join("data");
    let registry = stub.url();
    let core = Core::start(move || {
        App::open(root, &cc_app::Keys::generate(), IfMissing::Create, HOLDER)
            .map(|app| app.with_pull_registry(registry))
            .map_err(open_failure)
    });
    (t, core)
}

const TINY_LICENCE: &str = "EXAMPLE MODEL LICENCE\nFor non-commercial research only.";

/// The stub as the registry's `tiny:1b`, a 3 MB model under a licence that forbids commercial use, and as
/// the Ollama host it is pulled onto, measured.
async fn a_host_offering_tiny(name: &str) -> (StubServer, TempDir, Core, HostView) {
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    crate::testing::script_probe(&stub);
    stub.respond_json(
        "/v2/library/tiny/manifests/1b",
        200,
        &serde_json::json!({"config": {"size": 500}, "layers": [
            {"mediaType": "application/vnd.ollama.image.model", "digest": "sha256:aa", "size": 3_000_000},
            {"mediaType": "application/vnd.ollama.image.license", "digest": "sha256:lic", "size": 60}
        ]}),
    );
    stub.respond(
        "/v2/library/tiny/blobs/sha256:lic",
        200,
        "text/plain",
        TINY_LICENCE,
    );
    let (t, core) = core_pulling_from(name, &stub);
    let h = add_host(&core, stub.url(), false, None)
        .await
        .expect("added");
    (stub, t, core, h)
}

/// Ollama's progress lines for the 3 MB layer at each of `completed`, then its success.
fn pull_lines(completed: &[u64]) -> String {
    let mut lines: Vec<String> = completed
        .iter()
        .map(|c| {
            serde_json::json!({"status": "pulling aa", "digest": "sha256:aa", "total": 3_000_000, "completed": c})
                .to_string()
        })
        .collect();
    lines.push(r#"{"status":"success"}"#.into());
    lines.join("\n") + "\n"
}

/// S015: the offer names the model, its size, its licence and what the licence limits, and pulls nothing; only
/// an Ollama host offers a pull.
#[tokio::test(flavor = "multi_thread")]
async fn a_models_size_and_licence_are_said_before_anything_is_pulled() {
    let (stub, _t, core, h) = a_host_offering_tiny("cmd-pull-offer").await;
    assert!(h.can_pull, "an Ollama host pulls");
    let offer = pull_offer(&core, " tiny:1b ".into()).await.expect("offer");
    assert_eq!(
        offer,
        cc_ipc::PullOfferView {
            model: "tiny:1b".into(),
            size: "3 MB".into(),
            mb: 3,
            licence: Some("EXAMPLE MODEL LICENCE".into()),
            licence_text: Some(TINY_LICENCE.into()),
            licence_limits: Some(
                "Its licence limits use: it forbids commercial use. Read it before pulling.".into()
            ),
        }
    );
    assert!(
        !stub.requests().iter().any(|r| r.path == "/api/pull"),
        "nothing pulls before the yes"
    );
    let missing = pull_offer(&core, "nope".into()).await.unwrap_err();
    assert_eq!(missing.problem, "models/pull-failed");
    assert!(
        missing.message.contains("no model of that name"),
        "{missing:?}"
    );
}

/// S015: a pull streams its megabytes against the size its offer said; stopped part way it says what arrived
/// is kept, and pulled again it asks the host again and counts from what the host says it has, ending with the
/// host measured again. That Ollama keeps a stopped pull's bytes and goes on from them is the host's own, so
/// the stub's second count stands for it here; a real pull checks it at the end.
#[tokio::test(flavor = "multi_thread")]
async fn a_pull_streams_its_progress_stops_part_way_and_is_asked_again_when_pulled_again() {
    let (stub, _t, core, h) = a_host_offering_tiny("cmd-pull").await;
    stub.respond(
        "/api/pull",
        200,
        "application/x-ndjson",
        pull_lines(&[1_000_000, 2_000_000, 3_000_000]),
    );
    let pull = async |stop_at_progress: bool| {
        let frames = Arc::new(Mutex::new(Vec::new()));
        let sink = frames.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let last = pull_model(
            &core,
            3,
            h.id.clone(),
            "tiny:1b".into(),
            3,
            cancel,
            move |f| {
                if stop_at_progress && matches!(f, JobFrame::Progress { .. }) {
                    stop.store(true, Ordering::Relaxed);
                }
                sink.lock().expect("frames").push(f);
                true
            },
        )
        .await
        .expect("pulled");
        let frames = frames.lock().expect("frames").clone();
        assert_eq!(frames.last(), Some(&last));
        frames
    };
    let started = JobFrame::Started {
        job: 3,
        words: "Pulling tiny:1b, in MB".into(),
        total: 3,
    };
    assert_eq!(
        pull(true).await,
        [
            started.clone(),
            JobFrame::Progress { done: 1, total: 3 },
            JobFrame::Stopped {
                done: 1,
                total: 3,
                words: Some(
                    "Stopped with 1 of 3 MB on the host. What arrived is kept; pull again to go on."
                        .into()
                ),
            }
        ]
    );

    // A host that kept what arrived counts on from there: the stub says so, as Ollama would.
    stub.respond(
        "/api/pull",
        200,
        "application/x-ndjson",
        pull_lines(&[2_000_000, 3_000_000]),
    );
    crate::testing::script_probe(&stub);
    assert_eq!(
        pull(false).await,
        [
            started,
            JobFrame::Progress { done: 2, total: 3 },
            JobFrame::Progress { done: 3, total: 3 },
            JobFrame::Finished {
                words: format!(
                    "tiny:1b is on {}, measured with the host's other models.",
                    h.base_url
                ),
                notes: Vec::new(),
                short: None,
                needs_models: false,
            }
        ]
    );
    let pulls: Vec<_> = stub
        .requests()
        .into_iter()
        .filter(|r| r.path == "/api/pull")
        .map(|r| r.json()["model"].clone())
        .collect();
    assert_eq!(pulls, ["tiny:1b", "tiny:1b"]);
}

/// S015: while a model of many gigabytes arrives, the core answers the tab's other commands (its hosts, their
/// state, Stop all), since the pull runs beside it; a pull stopped before the host was asked asks nothing.
#[tokio::test(flavor = "multi_thread")]
async fn the_core_answers_while_a_pull_goes_on_and_a_pull_stopped_at_once_asks_nothing() {
    let (stub, _t, core, h) = a_host_offering_tiny("cmd-pull-beside").await;
    stub.respond(
        "/api/pull",
        200,
        "application/x-ndjson",
        pull_lines(&[1_000_000, 3_000_000]),
    );
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let go = Mutex::new(Some(go_rx));
    let pulling = tokio::spawn({
        let core = core.clone();
        let host = h.id.clone();
        async move {
            pull_model(
                &core,
                7,
                host,
                "tiny:1b".into(),
                3,
                Arc::new(AtomicBool::new(false)),
                move |f| {
                    // The pull holds at its first megabyte until the test has asked the core.
                    if matches!(f, JobFrame::Progress { done: 1, .. })
                        && let Some(rx) = go.lock().expect("go").take()
                    {
                        let _ = held_tx.send(());
                        let _ = rx.recv_timeout(std::time::Duration::from_secs(10));
                    }
                    true
                },
            )
            .await
        }
    });
    tokio::task::spawn_blocking(move || held_rx.recv_timeout(std::time::Duration::from_secs(10)))
        .await
        .expect("joined")
        .expect("the pull is under way");
    let hosts = tokio::time::timeout(std::time::Duration::from_secs(5), list_hosts(&core))
        .await
        .expect("the core answers while the pull goes on")
        .expect("hosts");
    assert_eq!(hosts.len(), 1);
    go_tx.send(()).expect("go on");
    assert!(
        matches!(
            pulling.await.expect("joined").expect("pulled"),
            JobFrame::Finished { .. }
        ),
        "the held pull ends"
    );

    let asked = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/api/pull")
        .count();
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    let last = pull_model(
        &core,
        8,
        h.id.clone(),
        "tiny:1b".into(),
        3,
        Arc::new(AtomicBool::new(true)),
        move |f| {
            sink.lock().expect("frames").push(f);
            true
        },
    )
    .await
    .expect("stopped");
    assert_eq!(
        last,
        JobFrame::Stopped {
            done: 0,
            total: 3,
            words: Some(
                "Stopped with 0 of 3 MB on the host. What arrived is kept; pull again to go on."
                    .into()
            ),
        }
    );
    assert_eq!(
        frames.lock().expect("frames").first(),
        Some(&JobFrame::Started {
            job: 8,
            words: "Pulling tiny:1b, in MB".into(),
            total: 3,
        }),
        "the progress shows from the first frame, before the core is reached"
    );
    assert_eq!(
        stub.requests()
            .iter()
            .filter(|r| r.path == "/api/pull")
            .count(),
        asked,
        "a pull stopped before it began asks the host nothing"
    );
}

/// What the dialog shows for a class (c) call, as the core lays it out (S067).
fn destructive_ask() -> cc_app::Confirmation {
    cc_app::Confirmation {
        tool: "send_message".into(),
        action: r#"Use send_message with {"body":"The draft, as agreed.","to":"b@example.org"}."#
            .into(),
        text: "{\n  \"body\": \"The draft, as agreed.\",\n  \"to\": \"b@example.org\"\n}".into(),
        receiver: "b@example.org".into(),
        about: cc_app::About::Call,
    }
}

/// Pickers whose dialog stops before it answers.
struct BrokenDialog;

impl crate::pickers::Pickers for BrokenDialog {
    fn folder(&self, _: &str) -> Option<PathBuf> {
        None
    }
    fn word_file(&self, _: &str, _: &Path) -> Option<PathBuf> {
        None
    }
    fn key_file(&self, _: &str) -> Option<PathBuf> {
        None
    }
    fn backup_warning(&self, _: &str) -> crate::pickers::BackupAnswer {
        crate::pickers::BackupAnswer::Cancel
    }
    fn ask(&self, _: &str, _: &str, _: &str) -> bool {
        false
    }
    fn unsaved(&self, _: &str) -> cc_ipc::UnsavedAnswer {
        cc_ipc::UnsavedAnswer::Cancel
    }
    fn confirm_delete(&self, _: &str, _: &str) -> bool {
        false
    }
    fn destructive(&self, _: &str, _: &str) -> bool {
        panic!("the dialog stopped")
    }
}

/// S353: a change to files is asked as one that can be undone, never as a call that cannot be taken
/// back: its own question, titled with the file, saying what changes.
#[tokio::test(flavor = "multi_thread")]
async fn the_shell_asks_about_a_change_to_a_file_as_one_that_can_be_undone() {
    use cc_app::{Confirm, Confirmed};
    let shown = cc_app::Confirmation {
        tool: "change_file".into(),
        action: "Why: the note should say when.".into(),
        text: "{}".into(),
        receiver: "notes/plan.md in the project's Working Folder".into(),
        about: cc_app::About::File {
            shown: "notes/plan.md".into(),
            creates: false,
            diff: "--- a/notes/plan.md\n+++ b/notes/plan.md\n@@ -1,1 +1,1 @@\n-Open in May.\n+Open in June.\n".into(),
        },
    };
    let yes = Arc::new(crate::pickers::testing::FakePickers {
        yes: true,
        ..Default::default()
    });
    let allowed = crate::pickers::ShellConfirm(yes.clone())
        .confirm(shown)
        .await;
    assert_eq!(allowed, Confirmed::Allowed);
    let asked = yes.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].starts_with("files | Change notes/plan.md? | Why: the note should say when."),
        "{}",
        asked[0]
    );
    assert!(
        asked[0].contains("What changes:\n--- a/notes/plan.md"),
        "{}",
        asked[0]
    );
    assert!(asked[0].contains("it can be undone"), "{}", asked[0]);
    assert!(!asked[0].contains("cannot be taken back"), "{}", asked[0]);
}

/// S067: the shell's dialog for a class (c) call shows the plain action, the exact text and the receiver;
/// only its Allow allows, and "Don't allow", closing it (as Escape does) or a dialog that stops each deny.
#[tokio::test(flavor = "multi_thread")]
async fn the_shells_dialog_shows_the_call_and_only_its_allow_allows() {
    use cc_app::{Confirm, Confirmed};
    let shown = destructive_ask();
    let yes = Arc::new(crate::pickers::testing::FakePickers {
        yes: true,
        ..Default::default()
    });
    let allowed = crate::pickers::ShellConfirm(yes.clone())
        .confirm(shown.clone())
        .await;
    assert_eq!(allowed, Confirmed::Allowed);
    let asked = yes.asked.lock().expect("lock").clone();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].starts_with("Allow send_message? | Use send_message with"));
    assert!(
        asked[0].contains("\"body\": \"The draft, as agreed.\""),
        "{}",
        asked[0]
    );
    assert!(
        asked[0].contains("Who or what receives it: b@example.org"),
        "{}",
        asked[0]
    );
    assert_eq!(cc_app::confirm::BUTTONS[0], "Don't allow", "the default");

    let no = Arc::new(crate::pickers::testing::FakePickers::default());
    let refused = crate::pickers::ShellConfirm(no)
        .confirm(shown.clone())
        .await;
    assert_eq!(refused, Confirmed::NotAllowed);

    let broken = crate::pickers::ShellConfirm(Arc::new(BrokenDialog))
        .confirm(shown)
        .await;
    assert_eq!(
        broken,
        Confirmed::Failed("it stopped before an answer".into())
    );
}

/// S278, superseding S067's "a command from the window alone cannot create a class (c) approval": by the
/// product owner's ruling of 15 November 2026 every ask is answered in the window, the confirmation of a
/// call that cannot be taken back among them, so the window can now say yes to one. What still holds, and
/// what this test keeps: the window answers an ask only by naming it and a choice. Its whole surface,
/// every command and type its bindings carry, has exactly two commands that answer one, the approval
/// card's (S190) and the question's (S278), and no other that approves, allows, confirms or grants. The
/// card's carries whose ask it is, which ask, and yes or no; the question's carries which question and
/// which of its own choices, and any other choice is refused (`a_question_waits_for_one_of_its_own_choices`).
/// The approval itself is signed in the core for exactly the call that asked: no type carries an
/// approval's call hash, signature or expiry, and the capability grants no dialog of the window's own.
#[test]
fn the_window_answers_an_ask_only_by_naming_it_and_a_choice() {
    let fresh = std::env::temp_dir().join(format!("cc-surface-{}.ts", std::process::id()));
    crate::write_bindings(&fresh).expect("bindings");
    let ts = std::fs::read_to_string(&fresh).expect("read");
    let _ = std::fs::remove_file(&fresh);
    let commands: Vec<&str> = ts
        .split("__TAURI_INVOKE")
        .skip(1)
        .filter_map(|rest| rest.split_once("(\"")?.1.split('"').next())
        .collect();
    assert!(commands.len() > 50, "every command read: {commands:?}");
    let answers = ["answer_approval", "answer_question"];
    for c in commands.iter().filter(|c| !answers.contains(*c)) {
        for word in ["approv", "allow", "confirm", "grant", "answer_ask"] {
            assert!(!c.contains(word), "{c} could answer an ask");
        }
        // A command that starts with "answer" answers something: only the two may.
        for word in ["answer_"] {
            if !c.starts_with(word) {
                continue;
            }
            assert!(!c.contains(word), "{c} could answer an ask");
        }
    }
    // Each of the two, once, with nothing of an approval in what it carries.
    for answer in answers {
        assert_eq!(commands.iter().filter(|c| **c == answer).count(), 1);
    }
    assert!(
        ts.contains("answerApproval: (project: string, effect: number, allow: boolean) =>"),
        "the card's answer carries only whose ask, which ask, and yes or no"
    );
    assert!(
        ts.contains("answerQuestion: (id: number, choice: string) =>"),
        "the question's answer carries only which question and which choice"
    );
    for field in [
        "signature",
        "callHash",
        "call_hash",
        "expiresAt",
        "expires_at",
    ] {
        assert!(
            !ts.contains(field),
            "the window could carry an approval's {field}"
        );
    }
    let cap: serde_json::Value =
        serde_json::from_str(include_str!("../../capabilities/main.json")).expect("capability");
    let perms = cap["permissions"].to_string();
    assert!(!perms.contains("dialog"), "{perms}");
}

/// S079: the window lists the search engines, switches them, gives the SearXNG address and hands over
/// Brave's key, which goes to the keychain and is never handed back; a scraped engine cannot be switched
/// on, and an engine the app does not know of is refused in words.
#[tokio::test(flavor = "multi_thread")]
async fn the_search_engines_are_listed_and_set_and_braves_key_is_never_handed_back() {
    const KEY: &str = "BSA-invented-key-0123456789";
    let t = TempDir::new("cmd-search-engines").expect("temp");
    let root = t.path().join("data");
    // As the shell opens it: the keys unlocked from the keychain, and the same keychain behind the
    // search's port for Brave's key.
    let kc = Arc::new(MockKeychain::new());
    let core = {
        let (kc, guard) = (kc.clone(), crate::keys::KeyGuard::default());
        Core::start(move || {
            crate::keys::open(root, kc.as_ref(), None, &guard)
                .map(|a| a.with_search_keys(Arc::new(crate::keys::SearchKeys::new(kc.clone()))))
        })
    };

    let first = search_engines(&core).await.expect("listed");
    let ids: Vec<&str> = first.engines.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "brave",
            "searxng",
            "wikipedia",
            "wikidata",
            "bing",
            "duck-duck-go",
            "google-html"
        ]
    );
    assert!(!first.has_brave_key);
    assert!(
        first.engines[4..]
            .iter()
            .all(|e| e.scraped && !e.on && e.words.contains("at your own risk"))
    );

    let refused = set_search_engine(&core, "bing".into(), true)
        .await
        .unwrap_err();
    assert_eq!(refused.problem, "research/scraped-engine");
    let unknown = set_search_engine(&core, "altavista".into(), true)
        .await
        .unwrap_err();
    assert_eq!(
        unknown.message,
        "The app knows of no search engine called altavista."
    );

    let off = set_search_engine(&core, "wikidata".into(), false)
        .await
        .expect("off");
    assert!(!off.engines[3].on);
    let with = set_searxng(&core, Some("http://localhost:8080/".into()))
        .await
        .expect("kept");
    assert_eq!(with.searxng.as_deref(), Some("http://localhost:8080"));
    assert!(with.engines[1].runs);

    let keyed = set_search_key(&core, Some(KEY.into())).await.expect("kept");
    assert!(keyed.has_brave_key && keyed.engines[0].runs);
    assert!(kc.contains("search-key-brave"), "in the keychain");
    let handed = serde_json::to_string(&keyed).expect("json");
    assert!(!handed.contains(KEY), "never handed back: {handed}");
    let bad = set_search_key(&core, Some("two words".into()))
        .await
        .unwrap_err();
    assert_eq!(bad.problem, "research/bad-key");
    assert!(!format!("{bad:?}").contains("two words"));

    let removed = set_search_key(&core, None).await.expect("removed");
    assert!(!removed.has_brave_key);
    assert!(!kc.contains("search-key-brave"));
    assert_eq!(
        set_searxng(&core, None).await.expect("forgotten").searxng,
        None
    );
}

// ---- S130 the app's own tailnet connection ----

/// A core whose app has the stand-in tailnet library in place of the build's own.
fn core_on_a_tailnet(name: &str) -> (TempDir, Core, cc_egress::testing::StandInTailnet) {
    let t = TempDir::new(name).expect("temp");
    let root = t.path().join("data");
    let lib = cc_egress::testing::StandInTailnet::new();
    let library = lib.clone();
    let core = Core::start(move || {
        App::open(root, &cc_app::Keys::generate(), IfMissing::Create, HOLDER)
            .and_then(|app| app.with_tailnet_library(Arc::new(library)))
            .map_err(open_failure)
    });
    (t, core, lib)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tab_is_handed_the_connections_state_and_joins_by_link_or_key_and_leaves() {
    use cc_egress::testing::StandInTailnet;
    let (_t, core, lib) = core_on_a_tailnet("cmd-tailnet");
    let off = tailnet_status(&core).await.expect("status");
    assert!(off.available && !off.joined);
    assert_eq!(off.state, "off");
    assert!(off.words.starts_with("Not joined."));

    // Join: a link and its code, and nothing more asked of the person here.
    let signing = join_tailnet(&core, None).await.expect("join");
    assert_eq!(signing.state, "signing-in");
    assert_eq!(signing.link.as_deref(), Some(StandInTailnet::LINK));
    let code = signing.code.expect("the link as a code");
    assert!(code.len() == 21 && code.iter().all(|row| row.len() == 21));
    assert!(signing.words.contains("never asks for your password"));

    // Signed in on another device: the tab's next read shows it on, by name and address.
    lib.approve();
    let on = tailnet_status(&core).await.expect("status");
    assert_eq!(on.state, "on");
    assert!(on.joined);
    assert_eq!(on.name.as_deref(), Some(StandInTailnet::NODE_NAME));
    assert_eq!(on.address.as_deref(), Some(StandInTailnet::NODE_ADDRESS));
    assert!(on.link.is_none() && on.code.is_none());

    let left = leave_tailnet(&core).await.expect("leave");
    assert_eq!(left.state, "off");
    assert!(!left.joined);
    assert_eq!(
        left.said.as_deref(),
        Some(
            "Left the tailnet: the app's own connection is stopped and its keys are deleted. This \
             computer stays in your tailnet's list of machines until you remove it there."
        )
    );
    assert_eq!(lib.stops(), 1);

    // A pasted auth key joins at once; the spaces around a paste are not part of it, and a blank
    // field is no key.
    let on = join_tailnet(&core, Some("  tskey-auth-invented-0001\n".into()))
        .await
        .expect("join by key");
    assert_eq!(on.state, "on");
    assert_eq!(
        lib.starts().last().expect("started").1.as_deref(),
        Some("tskey-auth-invented-0001")
    );
    leave_tailnet(&core).await.expect("leave");
    let signing = join_tailnet(&core, Some("   ".into())).await.expect("join");
    assert_eq!(signing.state, "signing-in");
    assert_eq!(lib.starts().last().expect("started").1, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn joining_is_refused_offline_in_the_cores_words() {
    let (_t, core, lib) = core_on_a_tailnet("cmd-tailnet-offline");
    core.call(|app, _| {
        app.gateway().set_mode(cc_egress::Mode::Offline);
        Ok(())
    })
    .await
    .expect("offline");
    let refused = join_tailnet(&core, None).await.expect_err("refused");
    assert_eq!(refused.problem, "egress/tailnet-offline");
    assert_eq!(
        refused.message,
        "Blocked: the app's own Tailscale connection never starts while the app is set to Offline."
    );
    assert!(lib.starts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_without_the_feature_offers_nothing_of_the_connection() {
    // A build with the feature has the real library, which a test never starts.
    if cfg!(feature = "tailnet") {
        return;
    }
    let (_t, core) = core("cmd-tailnet-none");
    let view = tailnet_status(&core).await.expect("status");
    assert!(!view.available && !view.joined);
    assert_eq!(view.state, "off");
    let refused = join_tailnet(&core, None).await.expect_err("refused");
    assert_eq!(refused.problem, "egress/tailnet-not-built");
}

// ---- S132 Private trust through the app's own tailnet connection asks once ----

#[tokio::test(flavor = "multi_thread")]
async fn the_tab_is_handed_the_warning_for_a_host_through_the_apps_own_connection_and_takes_the_yes()
 {
    let (_t, core, lib) = core_on_a_tailnet("cmd-tailnet-private");
    join_tailnet(&core, Some("tskey-auth-invented-0001".into()))
        .await
        .expect("join by key");
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let h = add_host(&core, stub.url(), false, None)
        .await
        .expect("added");
    assert!(
        h.trusted_for_private,
        "on this computer: trusted when added"
    );
    assert_eq!(h.preview_warning, None);

    // Its name is now found only by the app's own connection, as when the Tailscale app is quit.
    let port = stub.host_port().port;
    let name = format!("spark-{port}.invalid");
    let base = format!("http://{name}:{port}");
    core.call(move |app, _| {
        app.person()
            .db()
            .exec(
                "UPDATE model_host SET base_url = ?1",
                &[cc_store::Val::from(base)],
            )
            .map_err(fail)
    })
    .await
    .expect("renamed");
    lib.peer(&name, port, &stub.host_port());

    // The host comes with the warning, in the core's words: Private projects wait for the yes.
    let warning = format!(
        "{name}:{port} is reached over plain HTTP through the app's own Tailscale connection. The library that \
         makes that connection is a preview whose encryption has not been independently checked, so what a \
         Private project sends to this host may not be protected on the way. Say yes only if you accept that for \
         your Private projects. A host behind HTTPS, or one reached through the Tailscale app on this computer, \
         is not asked about."
    );
    let hosts = list_hosts(&core).await.expect("hosts");
    assert!(hosts[0].trusted_for_private && hosts[0].reachable);
    assert_eq!(hosts[0].preview_warning.as_deref(), Some(warning.as_str()));

    // Ticking trust without the yes is refused with the same warning; the yes is taken once.
    let asked = set_host_trust(&core, h.id.clone(), true, false)
        .await
        .expect_err("asked first");
    assert_eq!(asked.problem, "models/preview-connection-risk");
    assert_eq!(format!("{} {}", asked.message, asked.next_step), warning);
    let hosts = set_host_trust(&core, h.id.clone(), true, true)
        .await
        .expect("agreed");
    assert!(hosts[0].trusted_for_private);
    assert_eq!(hosts[0].preview_warning, None);
    let hosts = set_host_trust(&core, h.id.clone(), false, false)
        .await
        .expect("untrusted");
    assert!(!hosts[0].trusted_for_private);
    let hosts = set_host_trust(&core, h.id, true, false)
        .await
        .expect("asked once");
    assert!(hosts[0].trusted_for_private);
    assert_eq!(hosts[0].preview_warning, None);
}

/// S080: a citation of a page read from the web opens the kept page at its span: the document's text
/// is the page as the project holds it, titled with its address, and the span's characters are the
/// sentence cited. It has no file to open, and says so in a page's words.
#[tokio::test(flavor = "multi_thread")]
async fn a_cited_web_page_opens_as_the_kept_page_at_its_span_and_has_no_file() {
    let (t, core) = core("cmd-web-page");
    let (p, _) = mapped(&core).await;
    let address = "https://ports.example.org/lights";
    let sentence = "Leading lights are a pair of beacons that mark a channel.";
    let (id, scratch) = (p.id.clone(), t.path().join("scratch"));
    let doc = core
        .call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            let (doc, _) = cc_ingest::keep_fetched(
                &store,
                &cc_ingest::InProcess,
                &scratch,
                &cc_ingest::FetchedPage {
                    asked: address,
                    address,
                    host: "ports.example.org",
                    kind: "html",
                    query: Some("harbour lighting"),
                    at: 1_794_319_320,
                },
                format!("<h1>Leading lights</h1><p>{sentence}</p>").into_bytes(),
                &cc_ingest::Caps::default(),
            )
            .map_err(fail)?;
            Ok(doc)
        })
        .await
        .expect("kept");

    let text = document_text(&core, p.id.clone(), doc.id.clone())
        .await
        .expect("the kept page");
    assert_eq!(text.title, address);
    let start = text.text.find(sentence).expect("the sentence");
    let at: String = text
        .text
        .chars()
        .skip(start)
        .take(sentence.chars().count())
        .collect();
    assert_eq!(at, sentence, "the span opens on the sentence cited");
    assert_eq!(text.pages.len(), 1);

    let no_file = document_file(&core, p.id.clone(), doc.id)
        .await
        .unwrap_err();
    assert_eq!(no_file.problem, "desktop/web-page-has-no-file");
    assert_eq!(
        no_file.message,
        "https://ports.example.org/lights is a web page read during research: it is kept in the project, not as a file."
    );
}

// ---- S100 Memory lists the lessons waiting for review, and the person keeps or discards one ----

/// A lesson written into a project's file, as a review would: in quarantine when its run had
/// untrusted text in view.
async fn lesson_in(
    core: &Core,
    project: &str,
    rule: &str,
    beside: &[cc_app::Untrusted],
    waiting: bool,
) -> String {
    let (project, rule, beside) = (project.to_string(), rule.to_string(), beside.to_vec());
    core.call(move |app, _| {
        let store = app.open_project(&project).map_err(fail)?;
        let lessons = cc_learning::Lessons::new(&store).map_err(fail)?;
        let cue = "a question about who decided something";
        let id = cc_learning::lesson_id(cue, &rule);
        let lesson = cc_app::Lesson {
            id: id.clone(),
            cue: cue.into(),
            lesson: rule.clone(),
            evidence: vec!["w1".into()],
            confidence: cc_app::Confidence::Medium,
            run: format!("ask-{id}"),
            outcome: format!("w-{id}"),
            quarantined: !beside.is_empty(),
            beside,
            unrecorded: false,
        };
        lessons.add(&lesson, waiting).map_err(fail)?;
        Ok(id)
    })
    .await
    .expect("written")
}

/// S100: Memory lists each project's lessons, those learned beside untrusted text first, each saying
/// where it came from and that it waits for review; one drawn only from the person's own words is
/// not in quarantine. Keep lets it out; Discard takes it off the list; a lesson that is not waiting
/// is not the review's to change.
#[tokio::test(flavor = "multi_thread")]
async fn memory_lists_the_lessons_waiting_for_review_and_the_person_keeps_or_discards_one() {
    let (t, core) = core("cmd-memory");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let empty = new_project(&core, "Other".into(), demo_in(&t, "other"))
        .await
        .expect("made");
    let none = lessons(&core).await.expect("listed");
    assert_eq!(none.projects, vec![]);
    assert!(
        none.note
            .starts_with("Lesson writing is off until it is measured to help"),
        "{}",
        none.note
    );

    const OWN: &str = "plan the lookups before reading, because it saves a round";
    const BESIDE: &str =
        "look the person up in the map before reading, because the link carries the decision";
    const FETCHED: &str = "search before reading, because the answer names where to look";
    use cc_app::Untrusted::{Document, Web};
    let own = lesson_in(&core, &p.id, OWN, &[], false).await;
    let beside = lesson_in(&core, &p.id, BESIDE, &[Document], false).await;
    let fetched = lesson_in(&core, &p.id, FETCHED, &[Document, Web], true).await;

    let listed = lessons(&core).await.expect("listed");
    assert_eq!(
        listed.projects.len(),
        1,
        "a project with no lesson is not listed"
    );
    let demo = &listed.projects[0];
    assert_eq!(
        (demo.project.as_str(), demo.name.as_str()),
        (p.id.as_str(), "Demo")
    );
    assert_eq!(demo.unavailable, None);
    assert!(
        demo.usage.ends_with(" of 2,200 characters"),
        "{}",
        demo.usage
    );
    assert_eq!(
        demo.lessons
            .iter()
            .map(|l| (l.id.as_str(), l.quarantined))
            .collect::<Vec<_>>(),
        vec![
            (beside.as_str(), true),
            (fetched.as_str(), true),
            (own.as_str(), false)
        ],
        "those waiting for review come first"
    );
    assert_eq!(
        demo.lessons[0].cue,
        "a question about who decided something"
    );
    assert_eq!(demo.lessons[0].lesson, BESIDE);
    assert_eq!(demo.lessons[0].confidence, "medium");
    assert_eq!(
        demo.lessons[0].source,
        "Learned with a project document in view."
    );
    assert_eq!(
        demo.lessons[0].standing,
        "Waiting for your review. It steers nothing until you keep it."
    );
    assert_eq!(
        demo.lessons[1].source,
        "Learned with a project document and a web page in view."
    );
    assert_eq!(
        demo.lessons[1].standing,
        "Waiting for your review, and past this project's cap. It steers nothing until you keep it and there is room."
    );
    assert_eq!(demo.lessons[2].source, "Drawn only from your own words.");
    assert_eq!(demo.lessons[2].standing, "Kept.");

    // Keep: out of quarantine, and listed after as any kept lesson is.
    let kept = review_lesson(&core, p.id.clone(), beside.clone(), true)
        .await
        .expect("kept");
    assert_eq!(kept, lessons(&core).await.expect("listed"));
    assert_eq!(
        kept.projects[0]
            .lessons
            .iter()
            .map(|l| (l.id.as_str(), l.quarantined, l.standing.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (
                fetched.as_str(),
                true,
                "Waiting for your review, and past this project's cap. It steers nothing until you keep it and there is room."
            ),
            (own.as_str(), false, "Kept."),
            (beside.as_str(), false, "Kept."),
        ]
    );
    // Where it came from is still said.
    assert_eq!(
        kept.projects[0].lessons[2].source,
        "Learned with a project document in view."
    );

    // A lesson that is not waiting is not the review's to change.
    for id in [&beside, &own] {
        let refused = review_lesson(&core, p.id.clone(), id.clone(), false)
            .await
            .unwrap_err();
        assert_eq!(refused.problem, "learning/not-in-quarantine");
        assert_eq!(
            refused.message,
            "That lesson is not waiting for your review."
        );
    }

    // Discard: off the list, and not there to review again.
    let discarded = review_lesson(&core, p.id.clone(), fetched.clone(), false)
        .await
        .expect("discarded");
    assert_eq!(
        discarded.projects[0]
            .lessons
            .iter()
            .map(|l| l.id.as_str())
            .collect::<Vec<_>>(),
        vec![own.as_str(), beside.as_str()]
    );
    let gone = review_lesson(&core, p.id.clone(), fetched, true)
        .await
        .unwrap_err();
    assert_eq!(gone.problem, "learning/no-such-lesson");
    let nowhere = review_lesson(&core, "no-such-project".into(), own, true)
        .await
        .unwrap_err();
    assert_eq!(
        nowhere.message,
        "That project is not in your list any more."
    );
    drop(empty);
}

// ---- S102 Memory says the harness a project adopted, Go back, and a shared win taken back ----

/// A win adopted in a project, as an improve pass would have adopted it: a walk for answer tasks.
async fn win_in(core: &Core, project: &str, run: &str) {
    let (project, run) = (project.to_string(), run.to_string());
    core.call(move |app, _| {
        let store = app.open_project(&project).map_err(fail)?;
        let adopted = cc_learning::Adopted::new(&store).map_err(fail)?;
        let edit = cc_core::Edit::new()
            .set(
                "approach.md",
                "Look up who the question names before reading.",
            )
            .set(
                "recipes/answer.md",
                "- resolve(name: {name})\n- neighbourhood(node: {found})\n",
            );
        let layer = cc_learning::layer_with(&adopted.layer().map_err(fail)?.tree, &edit);
        adopted
            .adopt(&cc_learning::NewVersion {
                edit,
                layer,
                harness: "c".repeat(64),
                extends: "d".repeat(64),
                h0: cc_core::Tree::default().hash(),
                evidence: cc_app::Win {
                    run: run.clone(),
                    chosen_run: format!("{run}-improve-procedure"),
                    editor: cc_app::Editor::Procedure,
                    kind: "answer".into(),
                    seed: run,
                    label: "B".into(),
                    pool: 2,
                    reasons: Vec::new(),
                    because: Vec::new(),
                    unsupported: 0,
                    lost: Vec::new(),
                    within_ceiling: true,
                },
            })
            .map_err(fail)?;
        Ok(())
    })
    .await
    .expect("adopted")
}

/// S102: Memory says the version of its harness each project works by and what Go back restores; Go
/// back restores it, down to what the project inherits, and is refused with nothing adopted. A win
/// shared across projects is listed with what it rests on; one a Go back left too few wins for says
/// so, and one that reverted itself says which, why, and the run that showed harm.
#[tokio::test(flavor = "multi_thread")]
async fn memory_says_the_adopted_harness_goes_back_and_says_why_a_shared_win_was_reverted() {
    let (t, core) = core("cmd-memory-adopted");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let other = new_project(&core, "Other".into(), demo_in(&t, "other"))
        .await
        .expect("made");
    win_in(&core, &p.id, "ask-1").await;
    win_in(&core, &p.id, "ask-2").await;
    win_in(&core, &other.id, "ask-3").await;
    let promoted = core
        .call(|app, _| app.promote_wins().map_err(fail))
        .await
        .expect("counted")
        .promoted;
    assert_eq!(promoted.len(), 1);

    let listed = lessons(&core).await.expect("listed");
    let named = |view: &cc_ipc::MemoryView, name: &str| {
        view.projects
            .iter()
            .find(|p| p.name == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name} is not listed: {view:#?}"))
    };
    assert_eq!(listed.projects.len(), 2);
    assert_eq!(
        (
            named(&listed, "Demo").lessons,
            named(&listed, "Other").lessons
        ),
        (vec![], vec![]),
        "a project that works by an adopted harness is listed, lessons or none"
    );
    let day = |words: &str| {
        words
            .split("adopted on ")
            .nth(1)
            .and_then(|rest| rest.split(':').next())
            .map(str::to_string)
            .expect("a day")
    };
    let demo = named(&listed, "Demo").adopted.expect("adopted");
    assert_eq!(
        demo.words,
        format!(
            "This project works by version 2 of its harness, adopted on {}: the procedure editor's change to approach.md, recipes/answer.md, chosen blind among 2 answers with the first answer in the pool.",
            day(&demo.words)
        )
    );
    assert_eq!(day(&demo.words).len(), 10, "a date: {}", demo.words);
    assert_eq!(demo.back, "Go back restores version 1.");
    assert_eq!(
        named(&listed, "Other").adopted.map(|a| a.back),
        Some("Go back returns this project to the harness it inherits.".to_string())
    );
    assert_eq!(listed.shared.len(), 1);
    let shared = &listed.shared[0];
    assert_eq!(
        (shared.state.as_str(), shared.why.as_deref()),
        ("promoted", None)
    );
    assert!(
        shared.words.starts_with("Shared with every project since ")
            && shared.words.ends_with(
                ": how an answer task starts from resolve, then neighbourhood, measured in 3 wins across 2 projects (Demo, Other)."
            ) | shared.words.ends_with("across 2 projects (Other, Demo)."),
        "{}",
        shared.words
    );

    // Go back: version 1 is Demo's again; again, and it runs on what it inherits and is listed no
    // more; with nothing adopted, Go back is refused. The win gone back from holds the shared win
    // up no longer: two are left, too few, and Memory says why it is no longer shared.
    let back = go_back(&core, p.id.clone()).await.expect("went back");
    assert_eq!(back, lessons(&core).await.expect("listed"));
    assert_eq!(back.shared.len(), 1);
    assert_eq!(back.shared[0].state, "withdrawn");
    assert!(
        back.shared[0].words.starts_with(
            "No longer shared: how an answer task starts from resolve, then neighbourhood, measured in 3 wins across 2 projects"
        ),
        "{}",
        back.shared[0].words
    );
    assert_eq!(
        back.shared[0].why.as_deref(),
        Some(
            "A win it was measured on was gone back from, and the wins left are too few to share it."
        )
    );
    let demo = named(&back, "Demo").adopted.expect("adopted");
    assert!(
        demo.words
            .starts_with("This project works by version 1 of its harness, adopted on "),
        "{}",
        demo.words
    );
    assert_eq!(
        demo.back,
        "Go back returns this project to the harness it inherits."
    );
    let back = go_back(&core, p.id.clone()).await.expect("went back");
    // Demo runs on what it inherits. It stays listed for its ledger, whose writes can be undone
    // (S103).
    assert_eq!(named(&back, "Demo").adopted, None);
    assert!(!named(&back, "Demo").can_start_fresh);
    assert_eq!(
        named(&back, "Demo").changes[0].words,
        "You went back from version 1 of this project's harness."
    );
    let refused = go_back(&core, p.id.clone()).await.unwrap_err();
    assert_eq!(refused.problem, "learning/nothing-adopted");
    assert_eq!(
        refused.message,
        "This project has adopted no harness to go back from."
    );

    // Measured again in Demo, the win is shared again. It reverts itself on harm: Memory says which,
    // why, and the run that showed it.
    win_in(&core, &p.id, "ask-4").await;
    win_in(&core, &p.id, "ask-5").await;
    let promoted = core
        .call(|app, _| app.promote_wins().map_err(fail))
        .await
        .expect("counted")
        .promoted;
    assert_eq!(promoted.len(), 1);
    let (id, project) = (promoted[0].id, p.id.clone());
    core.call(move |app, _| {
        cc_learning::Promotions::new(app.person())
            .and_then(|promotions| {
                promotions.revert(
                    id,
                    "A later answer that worked by it had 1 claim its sources do not support.",
                    &cc_learning::Harm {
                        project,
                        run: "ask-9".into(),
                    },
                )
            })
            .map_err(fail)
    })
    .await
    .expect("reverted");
    let listed = lessons(&core).await.expect("listed");
    assert_eq!(
        listed
            .shared
            .iter()
            .map(|s| s.state.as_str())
            .collect::<Vec<_>>(),
        ["reverted", "withdrawn"]
    );
    let shared = &listed.shared[0];
    assert!(
        shared.words.starts_with(
            "No longer shared: how an answer task starts from resolve, then neighbourhood, measured in 3 wins across 2 projects"
        ),
        "{}",
        shared.words
    );
    assert_eq!(
        shared.why.as_deref(),
        Some(
            "A later answer that worked by it had 1 claim its sources do not support. The run that showed it: ask-9 in Demo."
        )
    );
}

// ---- S103 Memory pins a lesson, starts a project fresh, and undoes one write of its ledger ----

/// S103: Memory lists each write to what a project has learned, the newest first, saying whether it
/// can be undone, and the lessons archived. Pin exempts a lesson from the curator and brings an
/// archived one back; a stale lesson says so; Start fresh archives every lesson and sets the adopted
/// harness aside in one write, which Undo puts back whole; an undo of what has changed since is
/// refused in words.
#[tokio::test(flavor = "multi_thread")]
async fn memory_pins_a_lesson_starts_a_project_fresh_and_undoes_one_change() {
    let (_t, core) = core("cmd-memory-ledger");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    const OWN: &str = "plan the lookups before reading, because it saves a round";
    const BESIDE: &str =
        "look the person up in the map before reading, because the link carries the decision";
    const WHEN: &str = "when a question about who decided something";
    let own = lesson_in(&core, &p.id, OWN, &[], false).await;
    let beside = lesson_in(&core, &p.id, BESIDE, &[cc_app::Untrusted::Document], false).await;
    win_in(&core, &p.id, "ask-1").await;
    let demo = |view: &cc_ipc::MemoryView| view.projects[0].clone();
    let standing = |view: &cc_ipc::MemoryView, id: &str| {
        let project = demo(view);
        project
            .lessons
            .iter()
            .chain(&project.archived)
            .find(|l| l.id == id)
            .map(|l| (l.standing.clone(), l.pinned))
            .expect("listed")
    };

    // The ledger, the newest write first: who made each, and whether it can be undone now.
    let listed = demo(&lessons(&core).await.expect("listed"));
    assert_eq!(
        listed
            .changes
            .iter()
            .map(|c| (c.words.as_str(), c.can_undo))
            .collect::<Vec<_>>(),
        [
            (
                "An improve pass's win was adopted as version 1 of this project's harness.",
                true
            ),
            (
                format!("The review wrote a lesson: {WHEN}: {BESIDE}").as_str(),
                true
            ),
            (
                format!("The review wrote a lesson: {WHEN}: {OWN}").as_str(),
                true
            ),
        ]
    );
    assert!(
        listed
            .changes
            .iter()
            .all(|c| c.day.len() == 10 && c.id.len() == 64)
    );
    assert_eq!((listed.earlier_changes, listed.can_start_fresh), (0, true));
    assert_eq!(listed.archived, vec![]);

    // Pin: the curator leaves it. It is a write, and undone as one.
    let pinned = pin_lesson(&core, p.id.clone(), own.clone(), true)
        .await
        .expect("pinned");
    assert_eq!(pinned, lessons(&core).await.expect("listed"));
    assert_eq!(
        standing(&pinned, &own),
        (
            "Kept. Pinned: it is never retired for want of use.".to_string(),
            true
        )
    );
    let pin = demo(&pinned).changes.remove(0);
    assert_eq!(
        (pin.words.as_str(), pin.can_undo),
        (format!("You pinned a lesson: {WHEN}: {OWN}").as_str(), true)
    );
    let undone = undo_change(&core, p.id.clone(), pin.id.clone())
        .await
        .expect("undone");
    assert_eq!(standing(&undone, &own), ("Kept.".to_string(), false));
    assert_eq!(
        demo(&undone).changes[0].words,
        format!("You undid this: You pinned a lesson: {WHEN}: {OWN}")
    );
    // The pin no longer stands, so it cannot be undone again: refused in words, nothing changed.
    assert!(!demo(&undone).changes[1].can_undo);
    let refused = undo_change(&core, p.id.clone(), pin.id.clone())
        .await
        .unwrap_err();
    assert_eq!(refused.problem, "learning/changed-since");
    assert_eq!(
        refused.message,
        "That change cannot be undone on its own: what it changed has been changed again since."
    );
    assert_eq!(lessons(&core).await.expect("listed"), undone);
    let none = undo_change(&core, p.id.clone(), "0".repeat(64))
        .await
        .unwrap_err();
    assert_eq!(none.problem, "learning/no-such-write");

    // The curator, as a run with lesson writing on would run it: stale after 30 days without use,
    // archived at 60. Memory says which, and Pin brings the archived one back.
    let curate = |days: i64| {
        let project = p.id.clone();
        core.call(move |app, _| {
            let store = app.open_project(&project).map_err(fail)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            cc_learning::Lessons::new(&store)
                .and_then(|l| {
                    l.curate(
                        i64::try_from(now).unwrap_or(i64::MAX) + days * cc_learning::DAY + 3_600,
                        &cc_app::Curator::default(),
                    )
                })
                .map_err(fail)?;
            Ok(())
        })
    };
    curate(30).await.expect("curated");
    let stale = lessons(&core).await.expect("listed");
    assert_eq!(
        standing(&stale, &own),
        (
            "Kept, and stale: no supported answer was planned with it for 30 days. It still steers, and is archived at 60 unless you pin it.".to_string(),
            false
        )
    );
    assert_eq!(
        standing(&stale, &beside).0,
        "Waiting for your review. It steers nothing until you keep it.",
        "one no run can read is not counted"
    );
    curate(60).await.expect("curated");
    let archived = lessons(&core).await.expect("listed");
    assert_eq!(
        demo(&archived)
            .archived
            .iter()
            .map(|l| (l.id.as_str(), l.standing.as_str()))
            .collect::<Vec<_>>(),
        [(
            own.as_str(),
            "Archived: no run reads it. Pin it to bring it back."
        )]
    );
    assert_eq!(
        demo(&archived).changes[0].words,
        format!("The curator archived a lesson: {WHEN}: {OWN}")
    );
    let back = pin_lesson(&core, p.id.clone(), own.clone(), true)
        .await
        .expect("pinned");
    assert_eq!(demo(&back).archived, vec![]);
    assert_eq!(
        standing(&back, &own),
        (
            "Kept. Pinned: it is never retired for want of use.".to_string(),
            true
        )
    );
    assert_eq!(
        demo(&back).changes[0].words,
        format!("You pinned a lesson, which brought it back: {WHEN}: {OWN}")
    );

    // Start fresh: one write. Every lesson is archived and the adopted harness set aside.
    let before = lessons(&core).await.expect("listed");
    let fresh = start_fresh(&core, p.id.clone())
        .await
        .expect("started fresh");
    assert_eq!(fresh, lessons(&core).await.expect("listed"));
    let project = demo(&fresh);
    assert_eq!(
        (
            project.lessons.len(),
            project.archived.len(),
            &project.adopted
        ),
        (0, 2, &None)
    );
    assert!(!project.can_start_fresh);
    assert_eq!(project.changes.len(), demo(&before).changes.len() + 1);
    assert_eq!(
        (
            project.changes[0].words.as_str(),
            project.changes[0].can_undo
        ),
        (
            "You started this project fresh: 2 lessons archived, and its adopted harness set aside.",
            true
        )
    );
    let nothing = start_fresh(&core, p.id.clone()).await.unwrap_err();
    assert_eq!(nothing.problem, "learning/nothing-learned");
    assert_eq!(
        nothing.message,
        "This project has learned nothing to start fresh from."
    );

    // One undo puts all of it back: each lesson as it stood, and the version the project works by.
    let undone = undo_change(&core, p.id.clone(), project.changes[0].id.clone())
        .await
        .expect("undone");
    let project = demo(&undone);
    assert_eq!(project.lessons, demo(&before).lessons);
    assert_eq!(project.archived, vec![]);
    assert_eq!(project.adopted, demo(&before).adopted);
    assert!(project.adopted.is_some() && project.can_start_fresh);
    assert_eq!(
        project.changes[0].words,
        "You undid this: You started this project fresh: 2 lessons archived, and its adopted harness set aside."
    );

    // The newest twenty writes are listed, and the earlier ones counted.
    let held = project.changes.len();
    for turn in 0..20 {
        pin_lesson(&core, p.id.clone(), beside.clone(), turn % 2 == 0)
            .await
            .expect("pinned");
    }
    let many = demo(&lessons(&core).await.expect("listed"));
    assert_eq!(many.changes.len(), 20);
    assert_eq!(many.earlier_changes as usize, held);

    // The earlier ones are listed when asked for, the newest of them first, and one of them is undone
    // on its own like any other: no write is out of the person's reach.
    let earlier = earlier_changes(&core, p.id.clone()).await.expect("earlier");
    assert_eq!(earlier.len(), held);
    assert_eq!(earlier[0], project.changes[0]);
    assert!(many.changes.iter().all(|c| !earlier.contains(c)));
    // The undo of Start fresh is among them, and still stands: undone, the project is fresh again.
    assert!(earlier[0].can_undo);
    let again = undo_change(&core, p.id.clone(), earlier[0].id.clone())
        .await
        .expect("an earlier write undone");
    assert_eq!(
        (demo(&again).lessons.len(), demo(&again).archived.len()),
        (0, 2)
    );
    assert_eq!(demo(&again).changes[0].words, "You undid an undo.");
    let none = earlier_changes(&core, "no-such-project".into())
        .await
        .unwrap_err();
    assert_eq!(none.message, "That project is not in your list any more.");

    let nowhere = start_fresh(&core, "no-such-project".into())
        .await
        .unwrap_err();
    assert_eq!(
        nowhere.message,
        "That project is not in your list any more."
    );
}

/// S100: a project whose lessons cannot be read is listed saying why, and the other projects'
/// lessons are still listed and reviewed. A lesson written before its run's context was kept says
/// so, waiting and once kept: nothing shows it was drawn from the person's own words.
#[tokio::test(flavor = "multi_thread")]
async fn memory_lists_the_rest_when_one_projects_lessons_cannot_be_read() {
    let (t, core) = core("cmd-memory-unreadable");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let broken = new_project(&core, "Other".into(), demo_in(&t, "other"))
        .await
        .expect("made");
    lesson_in(
        &core,
        &broken.id,
        "search before reading, because the answer names where to look",
        &[],
        false,
    )
    .await;
    // Rows as no review writes them: one naming a source the app does not know, and in the other
    // project one with no record of what its run had in view.
    let write = |project: &str, sql: &'static str| {
        let project = project.to_string();
        core.call(move |app, _| {
            let store = app.open_project(&project).map_err(fail)?;
            cc_learning::Lessons::new(&store).map_err(fail)?;
            store.db().exec(sql, &[]).map_err(fail)?;
            Ok(())
        })
    };
    write(
        &broken.id,
        "UPDATE lesson SET beside = '[\"moon\"]', quarantined = 1",
    )
    .await
    .expect("written");
    write(
        &p.id,
        "INSERT INTO lesson (id, cue, lesson, evidence, confidence, run, outcome)
         VALUES ('0123456789ab', 'a kind of question', 'a rule, because of why', '[\"w1\"]',
                 'low', 'ask-0', 'w3')",
    )
    .await
    .expect("written");

    let listed = lessons(&core).await.expect("listed");
    let of = |view: &cc_ipc::MemoryView, id: &str| {
        view.projects
            .iter()
            .find(|v| v.project == id)
            .cloned()
            .expect("listed")
    };
    assert_eq!(listed.projects.len(), 2);
    let other = of(&listed, &broken.id);
    assert_eq!(other.name, "Other");
    assert_eq!(other.lessons, vec![]);
    assert_eq!(
        other.unavailable.as_deref(),
        Some("One of this project's lessons could not be read (the source moon is none it knows).")
    );
    let demo = of(&listed, &p.id);
    assert_eq!(demo.unavailable, None);
    assert_eq!(demo.lessons.len(), 1);
    assert!(demo.lessons[0].quarantined);
    assert_eq!(
        demo.lessons[0].source,
        "What its run had in view was not kept."
    );

    // The review of the readable project's lesson lands, the other project still listed as it is.
    let kept = review_lesson(&core, p.id.clone(), "0123456789ab".into(), true)
        .await
        .expect("kept");
    assert_eq!(of(&kept, &broken.id), other);
    let demo = of(&kept, &p.id);
    assert_eq!(demo.lessons[0].standing, "Kept.");
    assert_eq!(
        demo.lessons[0].source,
        "What its run had in view was not kept."
    );
}

/// S043: Sources is handed the documents with pages the app couldn't read, each with its pages and why
/// in the core's words; Try again reads one file again, and one that reads now leaves the list. The scans
/// here paint no picture, so no OCR engine is asked: the engine's own reading is held in `cc-ingest`.
#[tokio::test(flavor = "multi_thread")]
async fn pages_the_app_could_not_read_are_listed_and_try_again_reads_the_file_again() {
    let (t, core) = core("cmd-unread");
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/pdf");
    let folder = t.path().join("scans");
    std::fs::create_dir_all(&folder).expect("folder");
    for name in ["terms.pdf", "scan.pdf", "part-scan.pdf"] {
        std::fs::copy(samples.join(name), folder.join(name)).expect("copy");
    }
    let p = new_project(&core, "Scans".into(), folder.display().to_string())
        .await
        .expect("made");
    assert_eq!(
        unread_pages(&core, p.id.clone()).await.expect("unread"),
        [],
        "nothing is listed before the folder is read"
    );
    map_project(
        &core,
        1,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        |_| true,
    )
    .await
    .expect("mapped");
    let listed = unread_pages(&core, p.id.clone()).await.expect("unread");
    let shown: Vec<(&str, &str, &str)> = listed
        .iter()
        .map(|u| (u.path.as_str(), u.name.as_str(), u.pages.as_str()))
        .collect();
    assert_eq!(
        shown,
        [
            ("part-scan.pdf", "part-scan.pdf", "page 2"),
            ("scan.pdf", "scan.pdf", "all 2 pages")
        ]
    );
    assert!(
        listed[0].why.starts_with(
            "Read in part: couldn't read page 2, which has no text the app can read, and "
        ),
        "{}",
        listed[0].why
    );
    assert!(
        listed[1].why.starts_with(
            "Couldn't read this file: none of its 2 pages has text the app can read, and "
        ),
        "{}",
        listed[1].why
    );

    // Try again on a file as it was: it is read again, named again in the same words, and stays listed.
    let same = read_again(&core, p.id.clone(), "part-scan.pdf".into())
        .await
        .expect("read again");
    assert_eq!(same.words, listed[0].why);
    assert_eq!(same.unread, listed);

    // Saved since with a text layer on every page: read again, it leaves the list, and its text is found.
    std::fs::copy(samples.join("terms.pdf"), folder.join("part-scan.pdf")).expect("saved again");
    let read = read_again(&core, p.id.clone(), "part-scan.pdf".into())
        .await
        .expect("read again");
    assert_eq!(
        read.words,
        "Read: every page of it is in the project now. The next map adds it to the graph."
    );
    assert_eq!(read.unread, listed[1..]);
    let now = unread_pages(&core, p.id.clone()).await.expect("unread");
    assert_eq!(now, listed[1..]);

    // A file the project does not list is refused in the core's words.
    let no = read_again(&core, p.id.clone(), "no-such.pdf".into())
        .await
        .expect_err("not listed");
    assert_eq!(
        no.message,
        "no-such.pdf is not a document in this project's folders."
    );
}

// ---- S047 new files within the month's budget ----

/// Everything a job sent, with its last frame.
async fn frames_of<F>(run: impl FnOnce(Box<dyn Fn(JobFrame) -> bool + Send>) -> F) -> Vec<JobFrame>
where
    F: std::future::Future<Output = ()>,
{
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    run(Box::new(move |f| {
        sink.lock().expect("frames").push(f);
        true
    }))
    .await;
    frames.lock().expect("frames").clone()
}

/// Opening a project reads what is new or changed and nothing else: with no file changed it asks no
/// model, joins no events and shows nothing; with one added it shows its reading, then the steps
/// that have no count.
#[tokio::test(flavor = "multi_thread")]
async fn an_opened_project_with_nothing_new_asks_no_model_and_shows_nothing() {
    const NOTHING: &str = r#"{"entities":[],"relations":[]}"#;
    const SUMMARY: &str = r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#;
    const WHOLE: &str = r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#;
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("cmd-own-quiet").expect("temp");
    let core = crate::testing::core(&t);
    crate::testing::script_probe(&stub);
    add_host(&core, stub.url(), false, None)
        .await
        .expect("host added");
    let folder = demo_in(&t, "folder");
    let p = new_project(&core, "Demo".into(), folder.clone())
        .await
        .expect("made");
    let flag = || Arc::new(AtomicBool::new(false));
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(NOTHING));
    }
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(SUMMARY));
    }
    // The folder's summary fails, so the person's map leaves it unwritten, to be tried again.
    stub.script_chat(ChatScript::error(500, "busy"));
    let first = map_project(&core, 1, p.id.clone(), flag(), |_| true)
        .await
        .expect("mapped");
    let JobFrame::Finished { notes, .. } = &first else {
        panic!("expected Finished, got {first:?}");
    };
    assert!(
        notes.iter().any(|n| n.contains("was not written")),
        "the folder's summary waits: {notes:?}"
    );

    // Opened again with nothing changed: no frame reaches the window and no model is asked anything,
    // not even for the summary the earlier map left unwritten, which waits for a map the person starts.
    let asked = stub.requests().len();
    let quiet = frames_of(|send| async {
        let last = map_new_files(&core, 2, p.id.clone(), flag(), send)
            .await
            .expect("answered");
        let Some(JobFrame::Finished { words, .. }) = last else {
            panic!("expected Finished, got {last:?}");
        };
        assert!(
            words.contains("13 files seen, 0 read, 13 unchanged")
                && words.ends_with(" Nothing new to read."),
            "{words}"
        );
    })
    .await;
    assert!(quiet.is_empty(), "{quiet:?}");
    // The host is asked what it holds, as every map asks; no model on it is asked anything.
    let since: Vec<String> = stub.requests()[asked..]
        .iter()
        .map(|r| r.path.clone())
        .collect();
    assert!(
        since
            .iter()
            .all(|p| ["/api/version", "/api/tags", "/api/ps"].contains(&p.as_str())),
        "no model was asked anything: {since:?}"
    );

    // A file added since: its reading is shown, then the steps with no count, then what was done.
    std::fs::write(
        Path::new(&folder).join("14-lighting-order.md"),
        "# Lighting order\n\nThe lighting for the main hall was ordered on 2 March 2026.\n",
    )
    .expect("added");
    stub.script_chat(ChatScript::answer(NOTHING));
    stub.script_chat(ChatScript::answer(SUMMARY));
    stub.script_chat(ChatScript::answer(WHOLE));
    let own = frames_of(|send| async {
        map_new_files(&core, 3, p.id.clone(), flag(), send)
            .await
            .expect("mapped");
    })
    .await;
    let started: Vec<(&str, u32)> = own
        .iter()
        .filter_map(|f| match f {
            JobFrame::Started { words, total, .. } => Some((words.as_str(), *total)),
            _ => None,
        })
        .collect();
    assert_eq!(started.len(), 2, "{own:?}");
    assert!(
        started[0]
            .0
            .starts_with("extracting the map: 1 documents to read, 1 model calls on ")
            && started[0].1 == 14,
        "{started:?}"
    );
    assert_eq!(
        started[1],
        (
            "finishing the map: summaries, the same events and the Wiki",
            0
        )
    );
    let Some(JobFrame::Finished { words, .. }) = own.last() else {
        panic!("expected Finished, got {:?}", own.last());
    };
    assert!(
        words.contains("14 files seen, 1 read, 13 unchanged")
            && words.contains("Same events not joined: they wait for a map you start."),
        "{words}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_opened_project_reads_its_new_files_on_its_own_up_to_the_budget_and_the_rest_wait_for_map_them_now()
 {
    const NOTHING: &str = r#"{"entities":[],"relations":[]}"#;
    const SUMMARY: &str = r#"{"sentences":[{"text":"A document of the demo.","quote":"the"}]}"#;
    const WHOLE: &str = r#"{"sentences":[{"text":"The demo tells one story.","rests_on":["S1"]}]}"#;
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    let t = TempDir::new("cmd-budget").expect("temp");
    let core = crate::testing::core(&t);
    crate::testing::script_probe(&stub);
    add_host(&core, stub.url(), false, None)
        .await
        .expect("host added");
    let folder = demo_in(&t, "folder");
    let p = new_project(&core, "Demo".into(), folder.clone())
        .await
        .expect("made");
    let flag = || Arc::new(AtomicBool::new(false));

    // Never mapped: the first map is the person's, so opening it starts none and says nothing.
    let quiet = frames_of(|send| async {
        let last = map_new_files(&core, 1, p.id.clone(), flag(), send)
            .await
            .expect("answered");
        assert_eq!(last, None);
    })
    .await;
    assert!(quiet.is_empty(), "{quiet:?}");
    assert_eq!(
        list_projects(&core).await.expect("list")[0].documents,
        0,
        "nothing was read"
    );

    // The person maps it.
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(NOTHING));
    }
    for _ in 0..13 {
        stub.script_chat(ChatScript::answer(SUMMARY));
    }
    stub.script_chat(ChatScript::answer(WHOLE));
    let first = map_project(&core, 2, p.id.clone(), flag(), |_| true)
        .await
        .expect("mapped");
    assert!(matches!(first, JobFrame::Finished { .. }), "{first:?}");
    let budget = extraction_budget(&core, Some(p.id.clone()))
        .await
        .expect("budget");
    assert_eq!(budget.tokens, 2_000_000);
    assert!(
        budget.words.starts_with(
            "New and changed files are read on their own up to 2,000,000 tokens a month; this month 0 are used. The maps you started used "
        ),
        "{}",
        budget.words
    );
    assert_eq!((budget.waiting.len(), budget.waiting_words), (0, None));

    // A budget of ten tokens, and two files added since.
    let set = set_extraction_budget(&core, 10).await.expect("set");
    assert_eq!(set.tokens, 10);
    for (name, text) in [
        (
            "14-lighting-order.md",
            "# Lighting order\n\nThe lighting for the main hall was ordered on 2 March 2026.\n",
        ),
        (
            "15-signage-proof.md",
            "# Signage proof\n\nThe signage proof came back from the printer on 4 March 2026.\n",
        ),
    ] {
        std::fs::write(Path::new(&folder).join(name), text).expect("added");
    }
    // Opening it maps it on its own: the first new file is read and summarised, the second waits.
    stub.script_chat(ChatScript::answer(NOTHING));
    stub.script_chat(ChatScript::answer(SUMMARY));
    let chats = |stub: &StubServer| {
        stub.requests()
            .iter()
            .filter(|r| r.path == "/api/chat")
            .count()
    };
    let before = chats(&stub);
    let own = frames_of(|send| async {
        let last = map_new_files(&core, 3, p.id.clone(), flag(), send)
            .await
            .expect("mapped");
        assert!(matches!(last, Some(JobFrame::Finished { .. })), "{last:?}");
    })
    .await;
    assert_eq!(chats(&stub) - before, 2, "one file read, one summary");
    let Some(JobFrame::Finished { words, .. }) = own.last() else {
        panic!("expected Finished, got {:?}", own.last());
    };
    assert!(
        words.contains("15 files seen, 2 read, 13 unchanged")
            && words.contains("Extracted 1 parts (13 unchanged)")
            && words.contains(
                "Same events not joined: the month's extraction budget was reached first."
            )
            && words.ends_with(
                " 1 file waits: this month's extraction budget of 10 tokens is reached. Map them now from Sources, or raise the budget in Settings, under Harness."
            ),
        "{words}"
    );
    let budget = extraction_budget(&core, Some(p.id.clone()))
        .await
        .expect("budget");
    assert_eq!(budget.waiting, ["15-signage-proof.md"]);
    assert_eq!(
        budget.waiting_words.as_deref(),
        Some("1 file waits: this month's extraction budget of 10 tokens is reached.")
    );

    // Map them now is the person's map: it reads the file that waited.
    stub.script_chat(ChatScript::answer(NOTHING));
    stub.script_chat(ChatScript::answer(SUMMARY));
    stub.script_chat(ChatScript::answer(WHOLE));
    let now = map_project(&core, 4, p.id.clone(), flag(), |_| true)
        .await
        .expect("mapped");
    let JobFrame::Finished { words, .. } = &now else {
        panic!("expected Finished, got {now:?}");
    };
    assert!(
        words.contains("Extracted 1 parts (14 unchanged)")
            && !words.contains("file waits")
            && !words.contains("files wait")
            && words.contains("No passage waits to be read closely."),
        "{words}"
    );
    let budget = extraction_budget(&core, Some(p.id.clone()))
        .await
        .expect("budget");
    assert_eq!((budget.waiting.len(), budget.waiting_words), (0, None));

    let gone = extraction_budget(&core, Some("no-such-project".into()))
        .await
        .unwrap_err();
    assert_eq!(gone.problem, "desktop/no-such-project");
}

// ---- S090 a cited deck opens as its slides ----

/// A deck the app wrote: a title slide, then one slide whose claim stands on `source`.
fn written_deck(source: &str) -> Vec<u8> {
    use cc_office::{Anchor, DeckDraft, EvidenceRef, Paragraph, SlideDraft};
    cc_office::write_pptx(
        &DeckDraft {
            title: "Opening update".into(),
            slides: vec![SlideDraft {
                title: "Where we are".into(),
                bullets: vec![
                    Paragraph::claim(
                        "The opening moved to May.",
                        Anchor {
                            id: "c1".into(),
                            evidence: vec![EvidenceRef {
                                doc: source.into(),
                                start: 12,
                                end: 48,
                                snippet_hash: "ab".into(),
                            }],
                        },
                    ),
                    Paragraph::plain("The cases are on order."),
                ],
                notes: Some("Say who decided.".into()),
            }],
            run: None,
            harness: None,
        },
        None,
    )
    .expect("writes")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_decks_slides_are_handed_to_the_window_with_their_notes_and_sources_to_open() {
    let (t, core) = core("cmd-deck");
    let folder = demo_in(&t, "reply");
    std::fs::write(
        Path::new(&folder).join("update.pptx"),
        written_deck("01-exhibition-plan.md"),
    )
    .expect("deck");
    let p = new_project(&core, "Reply".into(), folder)
        .await
        .expect("made");
    core.call({
        let id = p.id.clone();
        move |app, _| {
            let entry = entry_of(app, &id)?;
            app.map(&entry, |_| {}).map_err(fail)?;
            Ok(())
        }
    })
    .await
    .expect("mapped");

    let deck = deck_slides(&core, p.id.clone(), cc_ingest::doc_id("update.pptx"), None)
        .await
        .expect("slides");
    assert_eq!(deck.cited, None, "not opened from a citation");
    assert_eq!(deck.name, "update.pptx");
    assert!(deck.media.is_empty());
    let titles: Vec<_> = deck
        .slides
        .iter()
        .map(|s| (s.number, s.title.as_deref()))
        .collect();
    assert_eq!(
        titles,
        [(1, Some("Opening update")), (2, Some("Where we are"))]
    );
    let slide = &deck.slides[1];
    assert_eq!(
        slide.lines,
        ["The opening moved to May.", "The cases are on order."]
    );
    assert_eq!(
        slide.notes,
        [
            "Say who decided.",
            "Sources:",
            "The opening moved to May. (01-exhibition-plan.md, characters 12 to 48)"
        ]
    );
    // The claim stands, with its words, and its source is the project's document, to open at its span.
    assert_eq!(
        slide.claims,
        [cc_ipc::ClaimStateView {
            id: "c1".into(),
            state: "standing".into(),
            text: Some("The opening moved to May.".into()),
            bookmark: String::new(),
            sources: vec![cc_ipc::CitationView {
                doc: cc_ingest::doc_id("01-exhibition-plan.md"),
                start: 12,
                end: 48,
                snippet: String::new(),
                title: Some("01-exhibition-plan.md".into()),
                number: None,
                found: None,
                place: None,
            }],
        }]
    );

    // Opened from a citation: the slide that holds the cited passage is named, wherever the span starts.
    let text = document_text(&core, p.id.clone(), cc_ingest::doc_id("update.pptx"))
        .await
        .expect("text");
    let chars: Vec<char> = text.text.chars().collect();
    let cases: String = "The cases are on order.".into();
    let at = (0..chars.len())
        .find(|i| chars[*i..].iter().collect::<String>().starts_with(&cases))
        .expect("the second slide's words");
    for (start, slide) in [(0, 1), (at, 2), (chars.len() - 1, 2)] {
        let cited = deck_slides(
            &core,
            p.id.clone(),
            cc_ingest::doc_id("update.pptx"),
            Some(u32::try_from(start).expect("short")),
        )
        .await
        .expect("slides")
        .cited;
        assert_eq!(cited, Some(slide), "character {start}");
    }
    let past = deck_slides(
        &core,
        p.id.clone(),
        cc_ingest::doc_id("update.pptx"),
        Some(u32::MAX),
    )
    .await
    .expect("slides");
    assert_eq!(
        past.cited, None,
        "a span past the deck's text is on no slide"
    );

    let not_a_deck = deck_slides(
        &core,
        p.id.clone(),
        cc_ingest::doc_id("01-exhibition-plan.md"),
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(not_a_deck.problem, "desktop/not-a-deck");
    assert_eq!(
        not_a_deck.message,
        "01-exhibition-plan.md is not a PowerPoint deck, so it has no slides to show."
    );
    let gone = deck_slides(&core, p.id, "doc_nope".into(), None)
        .await
        .unwrap_err();
    assert_eq!(
        gone.message,
        "That document is not in this project any more."
    );
}

#[test]
fn a_decks_pictures_go_to_the_window_once_each_and_one_it_cannot_show_says_why() {
    let picture = |name: &str, media_type: &str, bytes: Vec<u8>| cc_office::SlidePicture {
        name: name.into(),
        media_type: media_type.into(),
        description: Some(format!("What {name} shows")),
        bytes,
    };
    let slide = |number: u32, pictures: Vec<cc_office::SlidePicture>| cc_office::DeckSlide {
        number,
        hidden: number == 2,
        title: None,
        lines: vec![],
        notes: vec![],
        pictures,
        claims: vec![cc_office::SlideClaim {
            state: cc_office::AnchorState::Edited { id: "c9".into() },
            text: None,
            evidence: vec![cc_office::EvidenceRef {
                doc: "elsewhere.md".into(),
                start: 1,
                end: 2,
                snippet_hash: "ab".into(),
            }],
        }],
    };
    let large = |fill: u8| vec![fill; DECK_PICTURES_LIMIT / 2 + 1];
    let view = deck_slides_view(
        None,
        "deck.pptx".into(),
        vec![
            slide(
                1,
                vec![
                    picture("logo.png", "image/png", vec![1, 2, 3]),
                    picture("chart.emf", "image/x-emf", vec![4, 5]),
                    picture("lost.jpeg", "image/jpeg", vec![]),
                ],
            ),
            slide(
                2,
                vec![
                    picture("logo.png", "image/png", vec![1, 2, 3]),
                    picture("photo.jpeg", "image/jpeg", large(7)),
                    picture("scan.jpeg", "image/jpeg", large(8)),
                ],
            ),
        ],
    );
    let media: Vec<(&str, usize)> = view
        .media
        .iter()
        .map(|m| (m.media_type.as_str(), m.bytes.len()))
        .collect();
    assert_eq!(
        media,
        [
            ("image/png", 3),
            ("image/jpeg", DECK_PICTURES_LIMIT / 2 + 1)
        ],
        "the logo once, and no more than the limit"
    );
    let shown = |s: usize| -> Vec<(&str, Option<u32>, Option<&str>)> {
        view.slides[s]
            .pictures
            .iter()
            .map(|p| (p.name.as_str(), p.media, p.left_out.as_deref()))
            .collect()
    };
    assert_eq!(
        shown(0),
        [
            ("logo.png", Some(0), None),
            (
                "chart.emf",
                None,
                Some("the app does not show this kind of picture (image/x-emf)")
            ),
            (
                "lost.jpeg",
                None,
                Some("the deck does not hold it, or it is too large to show")
            ),
        ]
    );
    assert_eq!(
        shown(1),
        [
            ("logo.png", Some(0), None),
            ("photo.jpeg", Some(1), None),
            (
                "scan.jpeg",
                None,
                Some("the deck's pictures are too large to show all of them")
            ),
        ]
    );
    assert_eq!(
        view.slides[0].pictures[0].description.as_deref(),
        Some("What logo.png shows")
    );
    assert!(view.slides[1].hidden && !view.slides[0].hidden);
    // With no project to find it in, a source is named and has nothing to open.
    let claim = &view.slides[0].claims[0];
    assert_eq!((claim.id.as_str(), claim.state.as_str()), ("c9", "edited"));
    assert_eq!(claim.sources[0].doc, "");
    assert_eq!(claim.sources[0].title.as_deref(), Some("elsewhere.md"));
}

// ---- S178 the person's own name on a tracked change ----

#[test]
fn the_window_and_the_core_name_the_persons_own_tracked_changes_alike() {
    // The window names the author to the editor and the core's save guard reads it: one name, or the guard
    // would take the person's own tracked changes for another party's, or theirs for the person's.
    let window = include_str!("../../../ui/src/views/TheirText.tsx");
    let named = format!(
        "export const OWN_AUTHOR = \"{}\";",
        cc_app::working::OWN_AUTHOR
    );
    assert!(window.contains(&named), "the window names {named}");
}

/// S070: Undo on a change the agent made puts the file back as it was and says so; once the person
/// has edited the file since, it is left as it is and the words say why; a number the project keeps
/// no change by fails in words.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_agent_made_is_undone_from_the_window_or_says_why_not() {
    let (t, core) = core("undo-file-change");
    let folder = t.path().join("folder");
    std::fs::create_dir_all(&folder).expect("folder");
    let file = folder.join("plan.md");
    std::fs::write(&file, "The person's plan.\n").expect("plan");
    let p = new_project(&core, "Demo".into(), folder.display().to_string())
        .await
        .expect("made");
    let write = |text: &'static str| {
        let id = p.id.clone();
        core.call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            cc_app::write_as_agent(&store, "ask-1", "plan.md", Some(text)).map_err(fail)
        })
    };

    let first = write("The agent's plan.\n").await.expect("written");
    assert_eq!(
        std::fs::read_to_string(&file).expect("plan"),
        "The agent's plan.\n"
    );
    let id = u32::try_from(first.id).expect("a small number");
    let undone = undo_file_change(&core, p.id.clone(), id)
        .await
        .expect("undo");
    assert!(undone.restored, "{}", undone.words);
    assert_eq!(
        undone.words,
        "Undone: plan.md is as it was before the agent changed it."
    );
    assert_eq!(
        std::fs::read_to_string(&file).expect("plan"),
        "The person's plan.\n"
    );

    let second = write("The agent's plan, again.\n").await.expect("written");
    std::fs::write(&file, "The agent's plan, again.\nWith my own line.\n").expect("edited");
    let id = u32::try_from(second.id).expect("a small number");
    let refused = undo_file_change(&core, p.id.clone(), id)
        .await
        .expect("answered");
    assert!(!refused.restored);
    assert_eq!(
        refused.words,
        "plan.md has changed since the agent wrote it, so it was not undone: undoing would lose what it holds now."
    );
    assert_eq!(
        std::fs::read_to_string(&file).expect("plan"),
        "The agent's plan, again.\nWith my own line.\n"
    );

    let none = undo_file_change(&core, p.id.clone(), 999)
        .await
        .expect_err("no such change");
    assert_eq!(none.problem, "changes/no-such-change");
}

/// S106: the shell unlocks the keys and hands them to the app in memory, and Settings is told what
/// protects the data key: with no hardware key, the keychain alone, in words; with one, the hardware. A
/// later launch reads the same keys, so the data opens again.
#[tokio::test(flavor = "multi_thread")]
async fn the_shell_unlocks_the_keys_and_settings_says_what_protects_the_data_key() {
    use cc_keychain::{DATA_KEY, DATA_KEY_WRAPPED, MockHardwareKey};
    let t = TempDir::new("cmd-key-protection").expect("temp");
    let root = t.path().join("data");
    let kc = Arc::new(MockKeychain::new());
    let launch = |hardware: Option<Arc<MockHardwareKey>>| {
        let (root, kc, guard) = (root.clone(), kc.clone(), crate::keys::KeyGuard::default());
        let found = guard.clone();
        let core = Core::start(move || {
            let hardware = hardware
                .as_deref()
                .map(|h| h as &dyn cc_keychain::HardwareKey);
            crate::keys::open(root, kc.as_ref(), hardware, &found)
        });
        (core, guard)
    };

    // No hardware key: the keychain alone protects the key, and Settings says so.
    let (core, guard) = launch(None);
    let said = crate::keys::key_protection(&core, &guard)
        .await
        .expect("said");
    assert!(!said.hardware);
    assert_eq!(
        said.words,
        "Your data is encrypted, and its key is kept in this computer's keychain, which opens when you log \
         in. No secure hardware key wraps it, so the keychain alone protects it."
    );
    assert!(
        kc.contains(DATA_KEY),
        "the shell made the key in the keychain"
    );
    let made = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    drop(core);

    // The next launch, on a computer with a hardware key: the same data opens, its key now wrapped.
    let hardware = Arc::new(MockHardwareKey::new());
    let (core, guard) = launch(Some(hardware.clone()));
    let listed = list_projects(&core).await.expect("the same data opens");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, made.id);
    let said = crate::keys::key_protection(&core, &guard)
        .await
        .expect("said");
    assert!(said.hardware);
    assert!(
        said.words
            .contains("wrapped by this computer's secure hardware")
    );
    assert!(kc.contains(DATA_KEY_WRAPPED) && !kc.contains(DATA_KEY));
    drop(core);

    // Without that hardware the data cannot be unlocked, and Settings says that instead.
    let (core, guard) = launch(None);
    let refused = crate::keys::key_protection(&core, &guard)
        .await
        .unwrap_err();
    assert_eq!(refused.problem, "keychain/hardware-missing");
    assert_eq!(refused.next_step, "Use your recovery code.");
    assert_eq!(guard.protection(), None);
}

/// S106: the handle the app and the search hold serves a search engine's key and nothing else: the
/// keychain's other items (the data key, wrapped or not, the person file's salt, the approval key) are
/// refused before the keychain is asked, whether read, replaced or deleted, and stay as they were.
#[test]
fn the_search_s_handle_on_the_keychain_reaches_only_a_search_engine_s_key() {
    use cc_app::SearchKeys as _;
    use cc_keychain::{APPROVAL_KEY, DATA_KEY, DATA_KEY_WRAPPED, Keychain as _, PERSON_SALT};
    let kc = Arc::new(MockKeychain::new());
    let others = [DATA_KEY, DATA_KEY_WRAPPED, PERSON_SALT, APPROVAL_KEY];
    for name in others {
        kc.put(name, &[7; 32]).expect("put");
    }
    let handle = crate::keys::SearchKeys::new(kc.clone());

    for name in others.into_iter().chain(["search-key-", "search-key", ""]) {
        let refused = "only a search engine's key is kept or read here";
        assert_eq!(handle.get(name).unwrap_err(), refused, "{name}");
        assert_eq!(handle.put(name, b"other").unwrap_err(), refused, "{name}");
        assert_eq!(handle.delete(name).unwrap_err(), refused, "{name}");
    }
    for name in others {
        let kept = kc.get(name).expect("get").expect("still there");
        assert_eq!(kept.as_slice(), [7; 32], "{name} is as it was");
    }
    assert!(!kc.contains("search-key-") && !kc.contains("search-key") && !kc.contains(""));

    // A search engine's key is kept, read and removed, as before.
    handle.put("search-key-invented", b"a key").expect("kept");
    let read = handle.get("search-key-invented").expect("read");
    assert_eq!(read.expect("there").as_slice(), b"a key");
    handle.delete("search-key-invented").expect("removed");
    assert!(!kc.contains("search-key-invented"));
}

/// S105, criteria 1 and 3: Settings › Harness shows every gate of the Learning page with its default
/// and the value in force; a change is kept, said among the newest changes, and Memory's note follows
/// it. A project's settings offer only values at least as tight as the person's, hold its own value,
/// refuse a loosening in the core's words, and its change is listed in Memory, where it is undone.
#[tokio::test(flavor = "multi_thread")]
async fn the_harness_settings_show_every_gate_and_a_project_tightens_only() {
    let (_t, core) = core("cmd-harness-settings");
    let p = new_project(&core, "Demo".into(), demo_folder())
        .await
        .expect("made");
    let view = harness_settings(&core, None).await.expect("settings");
    assert_eq!(
        view.settings
            .iter()
            .map(|s| (s.label.as_str(), s.words.as_str()))
            .collect::<Vec<_>>(),
        [
            ("Promotion to my level", "Automatic once measured"),
            ("Wins a promotion needs", "3 wins"),
            ("Projects those wins are measured across", "2 projects"),
            ("Revert a promoted win on the first unsupported claim", "On"),
            ("Write lessons", "Off until measured to help"),
            ("Quarantine lessons learned beside untrusted text", "On"),
            ("Curator: a lesson is stale after", "30 days"),
            ("Curator: a lesson is archived after", "60 days"),
            ("The improve pass's budget", "4 times the run's budget"),
            (
                "System One: routing a question by its kind",
                "Acting, on a provisional line"
            ),
            (
                "System One: triage of what tools return",
                "Acting, on a provisional line"
            ),
            ("System One first", "On"),
        ]
    );
    assert!(
        view.settings
            .iter()
            .all(|s| s.words == s.default_words && !s.own && s.inherited.is_none())
    );
    assert_eq!(view.changes, Vec::<String>::new());
    let by = |view: &cc_ipc::HarnessSettingsView, key: &str| {
        view.settings
            .iter()
            .find(|s| s.key == key)
            .cloned()
            .expect("the setting")
    };
    let promotion = by(&view, "promotion");
    assert_eq!(
        promotion
            .choices
            .iter()
            .map(|c| c.value.as_str())
            .collect::<Vec<_>>(),
        ["automatic", "ask_first", "off"]
    );
    let wins = by(&view, "wins");
    assert_eq!(
        (wins.min, wins.max, wins.unit.as_deref()),
        (Some(1), Some(50), Some("wins"))
    );
    assert!(wins.choices.is_empty());
    assert_eq!(by(&view, "quarantine").risk, None);

    // The person's change is kept, shown with its default beside it, and said among the changes.
    let set = set_harness_setting(&core, None, "wins".into(), Some("5".into()))
        .await
        .expect("set");
    assert_eq!(set, harness_settings(&core, None).await.expect("settings"));
    let wins = by(&set, "wins");
    assert_eq!(
        (
            wins.value.as_str(),
            wins.words.as_str(),
            wins.default_words.as_str()
        ),
        ("5", "5 wins", "3 wins")
    );
    assert_eq!(set.changes.len(), 1);
    assert!(
        set.changes[0].ends_with(" You set \"Wins a promotion needs\" to 5 wins."),
        "{}",
        set.changes[0]
    );
    // Turning quarantine off says what it risks; a value that is none of the setting's is refused.
    let off = set_harness_setting(&core, None, "quarantine".into(), Some("off".into()))
        .await
        .expect("set");
    assert!(
        by(&off, "quarantine")
            .risk
            .expect("a risk")
            .contains("an instruction planted in that text can become a habit")
    );
    let refused = set_harness_setting(&core, None, "wins".into(), Some("0".into()))
        .await
        .unwrap_err();
    assert_eq!(refused.problem, "learning/setting-refused");
    assert_eq!(
        set_harness_setting(&core, None, "verifier".into(), Some("off".into()))
            .await
            .unwrap_err()
            .problem,
        "learning/no-such-setting"
    );
    // No value puts the default back.
    let back = set_harness_setting(&core, None, "quarantine".into(), None)
        .await
        .expect("set");
    assert_eq!(by(&back, "quarantine").value, "on");

    // Memory's note follows lesson writing and promotion as the person set them.
    assert!(
        lessons(&core)
            .await
            .expect("listed")
            .note
            .starts_with("Lesson writing is off until it is measured to help")
    );
    set_harness_setting(&core, None, "lessons".into(), Some("on".into()))
        .await
        .expect("set");
    set_harness_setting(&core, None, "promotion".into(), Some("off".into()))
        .await
        .expect("set");
    let note = lessons(&core).await.expect("listed").note;
    assert!(
        note.starts_with("Lesson writing is on, in Settings under Harness")
            && note.ends_with(
                "Promotion to your level is off: no win is shared, and no question works by one shared before."
            ),
        "{note}"
    );

    // The project: what is in force is the person's, and only tighter values are offered.
    let project = harness_settings(&core, Some(p.id.clone()))
        .await
        .expect("settings");
    let wins = by(&project, "wins");
    assert_eq!(
        (wins.value.as_str(), wins.min, wins.max, wins.own),
        ("5", Some(5), Some(50), false)
    );
    assert_eq!(wins.inherited.as_deref(), Some("5 wins"));
    let stale = by(&project, "stale_days");
    assert_eq!((stale.min, stale.max), (Some(1), Some(30)));
    assert_eq!(
        by(&project, "promotion")
            .choices
            .iter()
            .map(|c| c.value.as_str())
            .collect::<Vec<_>>(),
        ["off"]
    );
    assert_eq!(
        by(&project, "lessons")
            .choices
            .iter()
            .map(|c| c.value.as_str())
            .collect::<Vec<_>>(),
        ["off", "on"],
        "lesson writing is on for the person, so a project may turn it off"
    );
    assert!(project.changes.is_empty());

    // Tightened, the project holds its own value; a loosening is refused in the core's words.
    let tightened = set_harness_setting(&core, Some(p.id.clone()), "wins".into(), Some("8".into()))
        .await
        .expect("tightened");
    let wins = by(&tightened, "wins");
    assert_eq!((wins.value.as_str(), wins.own), ("8", true));
    assert_eq!(wins.inherited.as_deref(), Some("5 wins"));
    let refused = set_harness_setting(&core, Some(p.id.clone()), "wins".into(), Some("4".into()))
        .await
        .unwrap_err();
    assert_eq!(
        refused.message,
        "A project can only tighten a setting. Wins a promotion needs is 5 wins in Settings, for all your projects, and 4 wins would loosen it here."
    );
    assert_eq!(
        by(
            &harness_settings(&core, Some(p.id.clone()))
                .await
                .expect("settings"),
            "wins"
        )
        .value,
        "8"
    );
    // The person's own are as they were.
    assert_eq!(
        by(
            &harness_settings(&core, None).await.expect("settings"),
            "wins"
        )
        .value,
        "5"
    );

    // The project's change is in its ledger, listed in Memory, and undone there.
    let memory = lessons(&core).await.expect("listed");
    let change = memory.projects[0].changes[0].clone();
    assert_eq!(
        (change.words.as_str(), change.can_undo),
        ("You set \"Wins a promotion needs\" to 8 wins.", true)
    );
    undo_change(&core, p.id.clone(), change.id)
        .await
        .expect("undone");
    let wins = by(
        &harness_settings(&core, Some(p.id.clone()))
            .await
            .expect("settings"),
        "wins",
    );
    assert_eq!((wins.value.as_str(), wins.own), ("5", false));
    // Cleared with no value, a project's own is gone too.
    set_harness_setting(&core, Some(p.id.clone()), "wins".into(), Some("9".into()))
        .await
        .expect("tightened");
    let cleared = set_harness_setting(&core, Some(p.id.clone()), "wins".into(), None)
        .await
        .expect("cleared");
    assert!(!by(&cleared, "wins").own);

    // With the person's own value at a gate's edge, a project is still offered all that is tighter:
    // fewer times the budget and fewer days down from the most, and more wins never past the most.
    for (key, most) in [
        ("archive_days", "3650"),
        ("stale_days", "3649"),
        ("improve_budget", "10"),
        ("wins", "50"),
    ] {
        set_harness_setting(&core, None, key.into(), Some(most.into()))
            .await
            .expect("set");
    }
    let edge = harness_settings(&core, Some(p.id.clone()))
        .await
        .expect("settings");
    let range = |key: &str| {
        let s = by(&edge, key);
        (s.min, s.max)
    };
    assert_eq!(range("improve_budget"), (Some(1), Some(10)));
    assert_eq!(range("stale_days"), (Some(1), Some(3649)));
    assert_eq!(range("archive_days"), (Some(2), Some(3650)));
    assert_eq!(range("wins"), (Some(50), Some(50)));
    let fewer = set_harness_setting(
        &core,
        Some(p.id.clone()),
        "improve_budget".into(),
        Some("2".into()),
    )
    .await
    .expect("tightened");
    let budget = by(&fewer, "improve_budget");
    assert_eq!(
        (budget.value.as_str(), budget.own, budget.min, budget.max),
        ("2", true, Some(1), Some(10))
    );
}

// ---- S074 add-ons from pinned sources ----

#[tokio::test(flavor = "multi_thread")]
async fn the_install_dialog_is_handed_everything_an_add_on_holds_and_installs_only_that() {
    let (t, core) = core("addon");
    let dir = t.path().join("add-on");
    std::fs::create_dir_all(&dir).expect("folder");
    std::fs::write(
        dir.join("mcp-server.json"),
        r#"{"name": "note-search", "version": "0.1.0", "command": "server.sh",
            "hosts": ["api.example.org"],
            "tools": [{"name": "purge", "description": "Deletes every note.", "destructive": true}]}"#,
    )
    .expect("manifest");
    std::fs::write(dir.join("server.sh"), "echo ready\n").expect("program");
    let given = dir.display().to_string();

    let shown = inspect_addon(&core, given.clone()).await.expect("shown");
    assert_eq!(shown.what, "an MCP server");
    assert_eq!(shown.hosts, ["api.example.org"]);
    assert_eq!(shown.tools[0].class, "c");
    assert_eq!(shown.scripts, ["server.sh"]);
    assert_eq!(shown.files.len(), 2);
    assert!(addons(&core).await.expect("listed").is_empty());

    let refused = install_addon(&core, given.clone(), shown.content.clone(), vec![], None)
        .await
        .unwrap_err();
    assert_eq!(refused.problem, "extensions/host-not-approved");
    let listed = install_addon(
        &core,
        given,
        shown.content.clone(),
        vec!["api.example.org".into()],
        None,
    )
    .await
    .expect("installed");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "note-search");
    assert_eq!((listed[0].tools, listed[0].files), (1, 2));
    assert!(
        t.path()
            .join("data/extensions/note-search")
            .join(&listed[0].pin)
            .join("server.sh")
            .is_file()
    );

    // A skill whose description is too long for the catalogue (S077): the dialog is handed the short one
    // offered, and installs only with a short one that fits.
    let skill = t.path().join("tidy-notes");
    std::fs::create_dir_all(&skill).expect("folder");
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: tidy-notes\ndescription: Tidies every note in a folder into one house style, keeping each link.\nallowed-tools: [Read]\n---\nSteps.\n",
    )
    .expect("skill");
    let given = skill.display().to_string();
    let shown = inspect_addon(&core, given.clone()).await.expect("shown");
    assert_eq!(shown.catalogue, None);
    let offered = shown.offered.clone().expect("a short one offered");
    assert!(offered.chars().count() <= 60, "{offered}");
    assert_eq!(shown.not_honoured, ["allowed-tools"]);
    let refused = install_addon(&core, given.clone(), shown.content.clone(), vec![], None)
        .await
        .unwrap_err();
    assert_eq!(refused.problem, "extensions/short-description");
    let listed = install_addon(&core, given, shown.content.clone(), vec![], Some(offered))
        .await
        .expect("installed");
    assert!(listed.iter().any(|a| a.name == "tidy-notes"));

    let risky = t.path().join("risky");
    std::fs::create_dir_all(&risky).expect("folder");
    std::fs::write(
        risky.join("SKILL.md"),
        "---\nname: a\ndescription: b\nhooks:\n  Stop: x\n---\n",
    )
    .expect("skill");
    let e = inspect_addon(&core, risky.display().to_string())
        .await
        .unwrap_err();
    assert_eq!(e.problem, "extensions/risky");
    assert!(e.message.contains("hooks"), "{}", e.message);
}

/// S058: the first launch's question is due until answered; "Not now" is kept; a folder is chosen in the
/// system's dialog, Cancel changing nothing, proven writable and holding each project's pages.
#[tokio::test(flavor = "multi_thread")]
async fn the_codex_folder_is_asked_until_answered_and_chosen_in_the_systems_dialog() {
    use crate::pickers::testing::FakePickers;
    let (t, core) = core("cmd-codex-folder");
    let asked = codex_folder(&core).await.expect("read");
    assert_eq!(asked.state, cc_ipc::WorkspaceFolderState::NotAsked);
    assert_eq!(asked.folder, None);

    // Cancel in the dialog: still not asked, nothing made.
    let cancelled = set_codex_folder(&core, Arc::new(FakePickers::default()), true)
        .await
        .expect("cancelled");
    assert_eq!(cancelled.state, cc_ipc::WorkspaceFolderState::NotAsked);
    // "Not now".
    let declined = set_codex_folder(&core, Arc::new(FakePickers::default()), false)
        .await
        .expect("not now");
    assert_eq!(declined.state, cc_ipc::WorkspaceFolderState::Declined);

    let chosen = t.path().join("Codex");
    assert!(!chosen.exists());
    let kept = set_codex_folder(
        &core,
        Arc::new(FakePickers {
            folder: Some(chosen.clone()),
            ..FakePickers::default()
        }),
        true,
    )
    .await
    .expect("chosen");
    assert_eq!(kept.state, cc_ipc::WorkspaceFolderState::Chosen);
    assert_eq!(kept.folder, Some(chosen.display().to_string()));
    assert!(chosen.is_dir());
    assert!(!chosen.join(cc_app::codex_folder::PROBE).exists());
    assert_eq!(codex_folder(&core).await.expect("read again"), kept);
    assert_eq!(
        dismiss_codex_folder_notice(&core).await.expect("dismissed"),
        kept
    );
}

/// S288: the organisation's folder is chosen once in the system's dialog, Cancel changing nothing;
/// every project then draws on it, Sources naming it as the organisation's; removed, none does.
#[tokio::test(flavor = "multi_thread")]
async fn the_organisations_folder_is_chosen_once_and_every_project_draws_on_it() {
    use crate::pickers::testing::FakePickers;
    let (t, core) = core("cmd-organisation");
    let p = new_project(&core, "A report".into(), demo_folder())
        .await
        .expect("project");
    let none = organisation(&core).await.expect("read");
    assert_eq!(none.name, None);
    assert_eq!(
        none.words,
        "No folder is chosen. Choose your organisation's folder once, and every project draws on it."
    );

    // Cancel in the dialog: nothing is chosen and nothing made.
    let cancelled = set_organisation(&core, Arc::new(FakePickers::default()), true)
        .await
        .expect("cancelled");
    assert_eq!(cancelled, none);

    let folder = t.path().join("Our company");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("about.md"), "# About us\n\nWe make lighting.\n").expect("file");
    let chosen = set_organisation(
        &core,
        Arc::new(FakePickers {
            folder: Some(folder),
            ..FakePickers::default()
        }),
        true,
    )
    .await
    .expect("chosen");
    assert_eq!(chosen.name.as_deref(), Some("Our company"));
    assert_eq!(
        chosen.words,
        "Not mapped yet: open it from your projects to map it. Every project draws on it once it is."
    );
    let sources = project_sources(&core, p.id.clone()).await.expect("sources");
    assert_eq!(sources.len(), 1, "{sources:?}");
    assert_eq!(
        (sources[0].name.as_str(), sources[0].organisation),
        ("Our company", true)
    );

    // Removed: no project draws on it, and its project stays in the list.
    let removed = set_organisation(&core, Arc::new(FakePickers::default()), false)
        .await
        .expect("removed");
    assert_eq!(removed, none);
    assert!(
        project_sources(&core, p.id.clone())
            .await
            .expect("sources")
            .is_empty()
    );
    assert_eq!(list_projects(&core).await.expect("projects").len(), 2);
}

/// S254: a map ends with one short line: the documents and what the graph holds, as the stage counts
/// it; in a later map what of it is new (arc V3's look); "some left out" when anything was; and
/// without a graph built it says nothing was added.
#[test]
fn a_map_ends_with_a_short_line() {
    let first = |things, links| {
        Some(MapCounts {
            added: (things, links - 5),
            held: (things, links),
            before: (0, 0),
        })
    };
    // A first map counts what the graph holds, joins among it, not only what extraction added.
    assert_eq!(
        map_short("Demo", 15, first(184, 189), 0, false),
        "Mapped Demo: 15 documents, 184 things, 189 links."
    );
    assert_eq!(
        map_short("Demo", 15, first(184, 189), 0, true),
        "Mapped Demo: 15 documents, 184 things, 189 links; some left out."
    );
    assert_eq!(
        map_short("Demo", 1, first(1, 6), 0, false),
        "Mapped Demo: 1 document, 1 thing, 6 links."
    );
    // A later map counts the whole graph, and says what of it is new.
    let later = Some(MapCounts {
        added: (30, 33),
        held: (197, 208),
        before: (167, 174),
    });
    assert_eq!(
        map_short("Demo", 15, later, 0, false),
        "Mapped Demo: 15 documents, 197 things, 208 links (30 things and 34 links new)."
    );
    assert_eq!(
        map_short("Demo", 15, None, 0, false),
        "Mapped Demo: 15 documents; no things or links added."
    );
    let nothing = Some(MapCounts {
        added: (0, 0),
        held: (184, 189),
        before: (184, 189),
    });
    // Mapped again with nothing changed, it never reads as an empty map.
    assert_eq!(
        map_short("Demo", 16, nothing, 0, false),
        "Mapped Demo: 16 documents, nothing new since the last map."
    );
    // Nothing new in the graph, but the Wiki written (a stopped map's pages finished): it says so.
    assert_eq!(
        map_short("Demo", 15, nothing, 27, false),
        "Mapped Demo: 15 documents, no new things or links; 27 Wiki pages written."
    );
    // I2's look: an inverted first map whose chat reading added nothing, the things found by code
    // and System One and the links focus wrote are what it added, never "no new things or links".
    let inverted = Some(MapCounts {
        added: map_added_from((0, 0), 11, 5),
        held: (11, 5),
        before: (0, 0),
    });
    assert_eq!(
        map_short("Harbour Glass", 4, inverted, 10, false),
        "Mapped Harbour Glass: 4 documents, 11 things, 5 links."
    );
}

/// S216: the person writes a page of their own from the Wiki's view and changes it; it is a file in
/// the Wiki's folder, marked as theirs, found by its words; a name already there is refused in the
/// catalogue's words and nothing is written.
#[tokio::test(flavor = "multi_thread")]
async fn the_person_writes_and_changes_a_page_of_their_own_from_the_wikis_view() {
    let (t, core) = core("cmd-wiki-pages");
    let folder = demo_in(&t, "pages");
    let p = new_project(&core, "Pages".into(), folder.clone())
        .await
        .expect("made");
    let page = write_wiki_page(
        &core,
        p.id.clone(),
        "House style".into(),
        "Write dates as 14 March 2026.".into(),
    )
    .await
    .expect("written");
    assert!(page.yours);
    assert_eq!(
        (page.path.as_str(), page.title.as_str()),
        ("House-style.md", "House style")
    );
    let file = Path::new(&folder).join("wiki/House-style.md");
    assert!(file.is_file());

    let source = wiki_page_source(&core, p.id.clone(), page.path.clone())
        .await
        .expect("source");
    assert_eq!(
        source.text,
        "# House style\n\nWrite dates as 14 March 2026.\n"
    );
    let saved = save_wiki_page(
        &core,
        p.id.clone(),
        page.path.clone(),
        "# House style\n\nNo jargon, ever.".into(),
    )
    .await
    .expect("saved");
    assert!(saved.yours && saved.body_md.contains("No jargon, ever."));
    assert_eq!(
        std::fs::read_to_string(&file).expect("file"),
        "# House style\n\nNo jargon, ever.\n"
    );
    let found = codex_search(&core, p.id.clone(), "jargon".into())
        .await
        .expect("search");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, "House-style.md");

    let refused = write_wiki_page(&core, p.id.clone(), "house STYLE".into(), "Again.".into())
        .await
        .unwrap_err();
    assert_eq!(refused.problem, "wiki/page-exists");
    assert!(!refused.message.is_empty() && !refused.next_step.is_empty());
    assert_eq!(
        std::fs::read_to_string(&file).expect("file"),
        "# House style\n\nNo jargon, ever.\n"
    );
}

/// S428: a cause that waits is listed with why and its words, a yes puts it on the graph and stays when
/// the folder is mapped again, and the answer taken back leaves the map as it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_cause_that_waits_is_answered_in_the_window_and_the_answer_outlives_a_map() {
    let (_t, core) = core("cmd-causes-to-check");
    let (p, _) = mapped(&core).await;
    assert!(
        causes_to_check(&core, p.id.clone())
            .await
            .expect("none")
            .is_empty()
    );
    let id = p.id.clone();
    core.call(move |app, _| {
        let store = app.open_project(&id).map_err(fail)?;
        let doc = cc_ingest::documents(&store).map_err(fail)?.remove(0);
        let text = cc_ingest::parsed(&store, &doc.id)
            .map_err(fail)?
            .expect("parsed")
            .text;
        let quote = |start: usize, n: usize| cc_graph::NewEvidence {
            doc_id: doc.id.clone(),
            start,
            end: start + n,
            snippet: text.chars().skip(start).take(n).collect(),
        };
        let ontology = cc_graph::Ontology::base();
        let frozen = cc_graph::Categories::open(&store)
            .and_then(|c| c.freeze(&ontology))
            .map_err(fail)?;
        let node = |name: &str| NewNode::new("EVENT", name).with_evidence(quote(0, 5));
        let (a, b) = (node("The invented flood"), node("The invented delay"));
        let ids = (
            cc_graph::NodeId::of("EVENT", "The invented flood"),
            cc_graph::NodeId::of("EVENT", "The invented delay"),
        );
        let claim = cc_graph::Claim {
            pair: (&ids.0, &ids.1),
            link: "CAUSED",
            decided: cc_graph::Decided {
                fits: 0.9,
                direction: (cc_graph::Way::Forward, 0.9),
                stance: (cc_graph::Stance::Supposed, 0.9),
                speaker: (cc_graph::Speaker::Source, 0.9),
            },
            doc_id: &doc.id,
            item: "cause:test",
            evidence: Some(quote(0, 12)),
        };
        cc_graph::Proposals::open(&store)
            .and_then(|props| {
                props.offer_with(
                    &frozen,
                    &claim,
                    &cc_graph::ClaimBy {
                        model: "decider:test",
                        version: "v1",
                    },
                    cc_graph::Brings {
                        also: &[],
                        ends: Some(([&a, &b], "found:test")),
                    },
                )
            })
            .map_err(fail)?;
        Ok(())
    })
    .await
    .expect("held");

    let waits = causes_to_check(&core, p.id.clone()).await.expect("listed");
    assert_eq!(waits.len(), 1);
    let w = &waits[0];
    assert_eq!(
        (w.cause.as_str(), w.effect.as_str(), w.why.as_str()),
        (
            "The invented flood",
            "The invented delay",
            "The document puts it as a possibility."
        )
    );
    assert!(w.quote.title.is_some() && w.answer.is_none());
    let drawn = async |core: &Core| {
        graph_slice(core, p.id.clone(), None, 500)
            .await
            .expect("slice")
            .edges
            .iter()
            .any(|e| e.from == w.from && e.to == w.to)
    };
    assert!(!drawn(&core).await);
    let after = check_cause(
        &core,
        p.id.clone(),
        w.from.clone(),
        w.to.clone(),
        Some(true),
    )
    .await
    .expect("yes");
    assert_eq!(after[0].answer, Some(true));
    assert!(drawn(&core).await);

    map_project(
        &core,
        2,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        |_| true,
    )
    .await
    .expect("mapped again");
    assert!(drawn(&core).await, "a yes outlives a map");
    let still = causes_to_check(&core, p.id.clone()).await.expect("listed");
    assert_eq!(still[0].answer, Some(true), "and can still be taken back");
    check_cause(&core, p.id.clone(), w.from.clone(), w.to.clone(), None)
        .await
        .expect("taken back");
    assert!(!drawn(&core).await);
}

/// A Wiki page of the map's own in `project`, as the map writes one.
async fn a_map_page(core: &Core, project: String) {
    core.call(move |app, _| {
        let store = app.open_project(&project).map_err(fail)?;
        let page = Page {
            path: "entities/the-delay.md".into(),
            title: "The delay".into(),
            description: "What slipped, and why.".into(),
            body_md: "# The delay\n\nThe work slipped.\n".into(),
            written_by_run: "run-1".into(),
            as_of: "run-1".into(),
            basis: Basis::None,
            ..Page::default()
        };
        Codex::new(&store)
            .map_err(fail)?
            .at("2026-11-05T01:02:03Z")
            .write(Writer::Wiki, &page)
            .map_err(fail)
    })
    .await
    .expect("written");
}

/// S486: Map again takes away what the map made, a Wiki page of the map's among it, file and all,
/// then maps the folder from scratch, saying so as it starts.
#[tokio::test(flavor = "multi_thread")]
async fn map_again_takes_away_the_maps_pages_and_maps_the_folder_from_scratch() {
    let (t, core) = core("cmd-map-again");
    let p = new_project(&core, "Demo".into(), demo_in(&t, "again"))
        .await
        .expect("made");
    map_project(
        &core,
        1,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        |_| true,
    )
    .await
    .expect("mapped");
    a_map_page(&core, p.id.clone()).await;
    let wiki = t.path().join("again").join("wiki");
    assert!(wiki.join("entities/the-delay.md").is_file());
    // Fast, which needs no model: this core has none, and its lever maps Deep.
    set_map_deep(&core, p.id.clone(), false)
        .await
        .expect("chosen");

    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    let last = map_again_told(
        &core,
        2,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        move |f| {
            sink.lock().expect("frames").push(f);
            true
        },
        |_| true,
    )
    .await
    .expect("mapped again");
    assert!(matches!(last, JobFrame::Finished { .. }), "{last:?}");
    let frames = frames.lock().expect("frames").clone();
    assert!(
        frames.iter().any(|f| matches!(
            f,
            JobFrame::Started { words, .. } if words == "mapping Demo again from scratch"
        )),
        "{frames:?}"
    );
    assert!(!wiki.join("entities/the-delay.md").exists());
    let id = p.id.clone();
    let page = core
        .call(move |app, _| {
            let store = app.open_project(&id).map_err(fail)?;
            Codex::new(&store)
                .map_err(fail)?
                .page("entities/the-delay.md")
                .map_err(fail)
        })
        .await
        .expect("read");
    assert!(page.is_none());
}

/// S486: Map again on a project mapped Deep, with no model that may read it, is refused with words
/// before anything goes: the map's page stands, file and all, and nothing is started.
#[tokio::test(flavor = "multi_thread")]
async fn map_again_with_no_model_to_map_deep_is_refused_and_takes_nothing_away() {
    let (t, core) = core("cmd-map-again-refused");
    let p = new_project(&core, "Demo".into(), demo_in(&t, "again"))
        .await
        .expect("made");
    a_map_page(&core, p.id.clone()).await;
    set_map_deep(&core, p.id.clone(), true)
        .await
        .expect("chosen");
    let frames = Arc::new(Mutex::new(Vec::new()));
    let sink = frames.clone();
    let refused = map_again_told(
        &core,
        1,
        p.id.clone(),
        Arc::new(AtomicBool::new(false)),
        move |f| {
            sink.lock().expect("frames").push(f);
            true
        },
        |_| true,
    )
    .await
    .expect_err("refused");
    assert_eq!(refused.problem, "app/no-deep-mapper");
    assert!(
        refused
            .message
            .starts_with("Map again was not started: Demo is mapped Deep"),
        "{}",
        refused.message
    );
    assert!(frames.lock().expect("frames").is_empty(), "nothing started");
    let wiki = t.path().join("again").join("wiki");
    assert!(wiki.join("entities/the-delay.md").is_file());
}

/// S485: a project is Fast until the person chooses, kept as they chose, and a choice for a project
/// that is not there is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_projects_fast_or_deep_is_fast_until_chosen_and_kept_as_chosen() {
    let (t, core) = core("cmd-map-mode");
    let p = new_project(&core, "Demo".into(), demo_in(&t, "mode"))
        .await
        .expect("made");
    assert!(!map_deep(&core, p.id.clone()).await.expect("mode"));
    assert!(set_map_deep(&core, p.id.clone(), true).await.expect("kept"));
    assert!(map_deep(&core, p.id.clone()).await.expect("mode"));
    assert!(
        !set_map_deep(&core, p.id.clone(), false)
            .await
            .expect("kept")
    );
    assert!(!map_deep(&core, p.id.clone()).await.expect("mode"));
    assert!(
        set_map_deep(&core, "no-such-project".into(), true)
            .await
            .is_err()
    );
}
