//! Story S048: Shared projects feed the person-wide graph (E07-Ingest-and-Graph.md). Each map of a
//! Shared project puts its things, links and evidence in the person's file under the project's id; a
//! Private project gives nothing; marking a project Private, or deleting it, takes out what it gave.
//! System One is a stub on this machine.

use super::*;
use crate::person_wide::feed_person_wide;
use crate::{PersonWideFed, PersonWideJoining, Sharing};
use cc_graph::{NodeId, PERSON_WIDE_QUESTION};

/// How often System One was asked whether two things in two projects are the same.
fn same_asked(s1: &StubServer) -> usize {
    s1.requests()
        .iter()
        .filter(|q| q.path == "/v1/systemone")
        .filter(|q| q.json()["questions"]["same"]["instructions"] == PERSON_WIDE_QUESTION)
        .count()
}

fn folder_with(t: &TempDir, name: &str, text: &str) -> PathBuf {
    let folder = t.path().join(name);
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("note.md"), text).expect("note");
    folder
}

async fn mapped(app: &App, stub: &StubServer, id: &str, answer: &str) -> ExtractionRan {
    let entry = app
        .projects()
        .expect("list")
        .into_iter()
        .find(|p| p.id == id)
        .expect("listed");
    app.map(&entry, |_| {}).expect("mapped");
    stub.script_chat(ChatScript::answer(answer));
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    match app.extract(&entry, &routes, |_| {}).await.expect("ran") {
        Extraction::Ran(ran) => *ran,
        Extraction::NoChatModel => panic!("a chat model routes to the extractor"),
    }
}

/// The projects that feed the person-wide graph, by name, in the order the projects are listed.
fn feeds(app: &App) -> Vec<String> {
    let state = app.person_wide().expect("state");
    let listed: Vec<String> = app
        .projects()
        .expect("list")
        .into_iter()
        .map(|p| p.name)
        .filter(|n| state.feeds.iter().any(|f| &f.project_name == n))
        .collect();
    let fed: Vec<String> = state.feeds.into_iter().map(|f| f.project_name).collect();
    assert_eq!(fed, listed, "in the projects' own order");
    let mut fed = fed;
    fed.sort();
    fed
}

#[tokio::test(flavor = "current_thread")]
async fn each_map_of_a_shared_project_feeds_the_person_wide_graph_and_a_private_one_gives_nothing()
{
    let stub = StubServer::ollama("qwen3.8:27b").await.expect("stub");
    script_probe(&stub);
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"same": {"type": "noul", "noul": 0.97}}),
    )
    .await;
    let t = TempDir::new("app-person-wide").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    app.add_host(&stub.url(), false, |_| {})
        .await
        .expect("host");
    app.add_host(&s1.url(), false, |_| {})
        .await
        .expect("System One host");
    let one = app
        .new_project(
            "One",
            &folder_with(
                &t,
                "one",
                "# Note\n\nHelen Okafor runs Brackwater Ltd.\n\nBrackwater Ltd makes the glass.",
            ),
        )
        .expect("one");
    let two = app
        .new_project(
            "Two",
            &folder_with(
                &t,
                "two",
                "# Suppliers\n\nTomas Reyes signs for Brackwater.\n\nBrackwater delivers in March.",
            ),
        )
        .expect("two");
    let apart = app
        .new_project_as(
            "Kept apart",
            &folder_with(
                &t,
                "apart",
                "# Kept apart\n\nBrackwater Ltd owes a payment.\n\nIt is due in May.",
            ),
            Sharing::Private,
        )
        .expect("apart");

    // The first Shared project's map: its things, link and quotes are in the person-wide graph.
    let ran = mapped(
        &app,
        &stub,
        &one.id,
        r#"{"entities":[{"type":"ORGANISATION","name":"Brackwater Ltd","quote":"Brackwater Ltd"},{"type":"PERSON","name":"Helen Okafor","quote":"Helen Okafor"}],"relations":[{"from":"Helen Okafor","type":"PART_OF","to":"Brackwater Ltd","reason":"she runs it","quote":"Helen Okafor runs Brackwater Ltd"}]}"#,
    )
    .await;
    assert_eq!(ran.report.edges_added, 1, "{:?}", ran.report);
    let PersonWideFed::Fed { counts, joining } = &ran.person_wide else {
        panic!("a Shared project feeds it: {:?}", ran.person_wide);
    };
    assert_eq!((counts.nodes, counts.edges), (2, 1));
    assert!(counts.evidence >= 2, "{counts:?}");
    assert_eq!(
        joining,
        &PersonWideJoining::Nothing,
        "one project alone has nothing to join"
    );
    assert_eq!(same_asked(&s1), 0);
    assert_eq!(
        ran.person_wide.note(),
        None,
        "and the map's summary says nothing of it"
    );
    assert!(
        ran.person_wide
            .words()
            .starts_with("Your person-wide graph holds this project's 2 things and 1 links, with "),
        "{}",
        ran.person_wide.words()
    );

    // The second: the same organisation under a shorter name is asked of System One, and joined.
    let ran = mapped(
        &app,
        &stub,
        &two.id,
        r#"{"entities":[{"type":"ORGANISATION","name":"Brackwater","quote":"Brackwater"},{"type":"PERSON","name":"Tomas Reyes","quote":"Tomas Reyes"}],"relations":[]}"#,
    )
    .await;
    let PersonWideFed::Fed { joining, .. } = &ran.person_wide else {
        panic!("a Shared project feeds it: {:?}", ran.person_wide);
    };
    let PersonWideJoining::Ran(j) = joining else {
        panic!("a System One model is there: {joining:?}");
    };
    assert_eq!((j.judged, j.linked, j.unsure, j.waiting), (1, 1, 0, 0));
    assert_eq!(same_asked(&s1), 1);
    assert_eq!(ran.person_wide.note(), Some(joining.words()));
    assert!(
        joining.words().starts_with(
            "The same people and organisations across your Shared projects: 1 joined and 0 left for you to decide, of 1 pairs judged by System One (pplx-decider-flash:4b at 127.0.0.1:"
        ),
        "{}",
        joining.words()
    );
    let state = app.person_wide().expect("state");
    assert_eq!(feeds(&app), ["One", "Two"]);
    assert_eq!(state.joined.len(), 1);
    let join = &state.joined[0];
    // Each end names its project: the provenance the person reads.
    let ends = [join.a.words(), join.b.words()];
    assert!(
        ends.contains(&"Brackwater Ltd (organisation, in One)".to_string())
            && ends.contains(&"Brackwater (organisation, in Two)".to_string()),
        "{ends:?}"
    );
    assert!(
        join.reason
            .starts_with("judged the same organisation by System One: ")
            && join.reason.contains("probability 0.97"),
        "{}",
        join.reason
    );

    // A Private project's map gives nothing, and System One is asked nothing about it.
    let ran = mapped(
        &app,
        &stub,
        &apart.id,
        r#"{"entities":[{"type":"ORGANISATION","name":"Brackwater Ltd","quote":"Brackwater Ltd"}],"relations":[]}"#,
    )
    .await;
    assert_eq!(ran.report.nodes_added, 1, "{:?}", ran.report);
    assert_eq!(ran.person_wide, PersonWideFed::Private);
    assert_eq!(
        ran.person_wide.words(),
        "This project is Private, so nothing of it is in your person-wide graph."
    );
    assert_eq!(ran.person_wide.note(), None);
    assert_eq!(same_asked(&s1), 1);
    let state = app.person_wide().expect("state");
    assert!(state.feeds.iter().all(|f| f.project != apart.id));
    for table in [
        "pw_node",
        "pw_edge",
        "pw_evidence",
        "pw_alias",
        "pw_node_evidence",
    ] {
        let rows = app
            .person()
            .db()
            .rows(
                &format!("SELECT count(*) FROM {table} WHERE project = ?"),
                &[apart.id.as_str().into()],
            )
            .expect("rows");
        assert_eq!(rows[0].int(0).expect("count"), 0, "{table}");
    }

    // Marked Private, the first project's facts and the join that rested on them are taken out.
    app.set_sharing(&one.id, Sharing::Private).expect("private");
    let state = app.person_wide().expect("state");
    assert_eq!(feeds(&app), ["Two"]);
    assert!(state.joined.is_empty() && state.unsure.is_empty());
    let rows = app
        .person()
        .db()
        .rows(
            "SELECT count(*) FROM pw_evidence WHERE snippet LIKE '%Helen Okafor%'",
            &[],
        )
        .expect("rows");
    assert_eq!(rows[0].int(0).expect("count"), 0, "its quotes went too");

    // Shared again, it is back at once, and the next pass joins the two again.
    app.set_sharing(&one.id, Sharing::Shared).expect("shared");
    assert_eq!(feeds(&app), ["One", "Two"]);
    let routes = app
        .routes(cc_models::Sensitivity::Confidential)
        .await
        .expect("routes");
    let again = app
        .join_person_wide(None, &routes)
        .await
        .expect("joined again");
    assert!(
        matches!(&again, PersonWideJoining::Ran(j) if j.linked == 1),
        "{again:?}"
    );
    assert_eq!(app.person_wide().expect("state").joined.len(), 1);

    // Deleted, a project's facts and its joins go with it.
    app.delete_project(&two.id).expect("deleted");
    let state = app.person_wide().expect("state");
    assert_eq!(feeds(&app), ["One"]);
    assert!(state.joined.is_empty());
}

/// Two Shared projects that each know a Helen Okafor, fed as their maps would feed them.
fn two_who_know_her(app: &App) -> (ProjectEntry, ProjectEntry) {
    let made = |name: &str, called: &str| {
        let p = app.person().create_project(name).expect("made");
        let store = app.open_project(&p.id).expect("open");
        Graph::new(&store)
            .expect("graph")
            .add_node(NewNode::new("PERSON", called).with_evidence(NewEvidence {
                doc_id: "d0".into(),
                start: 0,
                end: called.chars().count(),
                snippet: called.into(),
            }))
            .expect("person");
        assert!(
            feed_person_wide(app.person(), &p.id, &store)
                .expect("fed")
                .is_some()
        );
        p
    };
    (made("One", "Helen Okafor"), made("Two", "Dr Helen Okafor"))
}

#[tokio::test(flavor = "current_thread")]
async fn an_unsure_match_is_listed_for_the_person_and_one_they_reject_is_not_asked_again() {
    let t = TempDir::new("app-person-wide-unsure").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    let s1 = system_one_host(
        "pplx-decider-flash:4b",
        serde_json::json!({"same": {"type": "noul", "noul": 0.55}}),
    )
    .await;
    app.add_host(&s1.url(), false, |_| {})
        .await
        .expect("System One host");
    let (one, two) = two_who_know_her(&app);
    let routes = app
        .routes(cc_models::Sensitivity::Confidential)
        .await
        .expect("routes");

    let joining = app
        .join_person_wide(Some(&one.id), &routes)
        .await
        .expect("judged");
    let PersonWideJoining::Ran(j) = &joining else {
        panic!("a System One model is there: {joining:?}");
    };
    assert_eq!((j.judged, j.linked, j.unsure), (1, 0, 1));
    assert_eq!(same_asked(&s1), 1);
    // What System One read names neither project.
    let sent = s1
        .requests()
        .into_iter()
        .find(|q| q.path == "/v1/systemone")
        .expect("asked")
        .json();
    // Which of the two comes first goes by the projects' ids, which are made at random.
    let (hers, titled) = (
        "\"Helen Okafor\" (person). Source says: \"Helen Okafor\".",
        "\"Dr Helen Okafor\" (person). Source says: \"Dr Helen Okafor\".",
    );
    let state_sent = sent["state"].as_str().expect("state");
    assert!(
        state_sent == format!("A: {hers}\n\nB: {titled}")
            || state_sent == format!("A: {titled}\n\nB: {hers}"),
        "{state_sent}"
    );

    let state = app.person_wide().expect("state");
    assert!(state.joined.is_empty());
    assert_eq!(state.unsure.len(), 1);
    let words = state.unsure[0].words();
    assert!(
        words
            == "Helen Okafor (person, in One) and Dr Helen Okafor (person, in Two) may be the same: System One gave it a probability of 0.55; they match on \"helen okafor\", the name of the first and the name without its title or company suffix of the second."
            || words
                == "Dr Helen Okafor (person, in Two) and Helen Okafor (person, in One) may be the same: System One gave it a probability of 0.55; they match on \"helen okafor\", the name without its title or company suffix of the first and the name of the second.",
        "{words}"
    );

    // A second pass asks nothing: the pair waits for the person.
    app.join_person_wide(Some(&one.id), &routes)
        .await
        .expect("again");
    assert_eq!(same_asked(&s1), 1);

    // Rejected, it leaves the list and is never asked again.
    let (a, b) = (
        NodeId::of("PERSON", "Helen Okafor"),
        NodeId::of("PERSON", "Dr Helen Okafor"),
    );
    assert!(
        app.undo_same((&one.id, a.as_str()), (&two.id, b.as_str()))
            .expect("rejected")
    );
    assert!(app.person_wide().expect("state").unsure.is_empty());
    let after = app
        .join_person_wide(Some(&one.id), &routes)
        .await
        .expect("after");
    assert_eq!(after, PersonWideJoining::Nothing);
    assert_eq!(same_asked(&s1), 1, "System One is not asked about it again");

    // Only the person joins what they parted, and it says so.
    let reason = app
        .confirm_same((&two.id, b.as_str()), (&one.id, a.as_str()))
        .expect("joined");
    assert!(
        reason == "joined by you: \"Helen Okafor\" and \"Dr Helen Okafor\""
            || reason == "joined by you: \"Dr Helen Okafor\" and \"Helen Okafor\"",
        "{reason}"
    );
    assert_eq!(app.person_wide().expect("state").joined.len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn with_no_system_one_model_nothing_is_joined_across_projects_and_it_says_so() {
    let t = TempDir::new("app-person-wide-none").expect("temp");
    let app = App::open(
        t.path().join("data"),
        &MockKeychain::new(),
        IfMissing::Create,
        HOLDER,
    )
    .expect("open");
    two_who_know_her(&app);
    let joining = app
        .join_person_wide(None, &Routes::default())
        .await
        .expect("skipped, not failed");
    assert_eq!(
        joining.words(),
        "The same people and organisations across your Shared projects were not joined: no System One model."
    );
    let state = app.person_wide().expect("state");
    assert_eq!(state.feeds.len(), 2, "both still feed it");
    assert!(state.joined.is_empty() && state.unsure.is_empty());
}
