//! Arc F3: Fast or Deep, each project's own (S485). The folder is the demo's, the models stubs, and
//! nothing here leaves this computer.

use super::*;
use crate::Extraction;

/// S485: a project with no choice of its own is mapped as the app's `deep-map` lever says. Chosen
/// Deep, its next map is Deep, with the lever off; its questions read it as the deep map's only once
/// a deep map has run to its end, not when chosen, not after one stopped and not after the app's
/// own map, which reads it the way it was last mapped. Chosen Fast, it stays
/// Fast with the lever on, and is read as the fast map's once a fast map has run. A choice steers
/// only its own project, and an eval's arm maps and reads as its levers say.
#[tokio::test(flavor = "current_thread")]
async fn a_project_is_mapped_the_way_chosen_and_read_the_way_last_mapped_whatever_the_lever() {
    let t = TempDir::new("app-f3-mode").expect("temp");
    let (app, entry, _stub, _s1) = super::fast_prep::persons_fast(&t, true).await;
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    let read_fast = |why: &str| {
        let read = app.reading_state(&entry, &routes).expect("reading");
        assert!(read.fast.is_some(), "read as the fast map's: {why}");
        assert!(!app.reads_deep(&entry.id).expect("reads"), "{why}");
    };
    assert!(!app.maps_deep(&entry.id).expect("mode"), "the lever's way");
    super::fast_prep::fast_map(&app, &entry).await;
    read_fast("mapped Fast");

    app.set_maps_deep(&entry.id, true).expect("chosen");
    assert!(app.maps_deep(&entry.id).expect("mode"));
    assert!(!app.levers().deep_map, "the lever is left as it was");
    read_fast("chosen Deep, not yet mapped Deep");
    // The app's own map, as the project opens, reads it the way it was last mapped whole: the
    // choice waits for the person's Update map, and nothing new is there for the fast map.
    assert!(app.nothing_to_read(&entry).expect("to read"));
    match app
        .extract_on_its_own(&entry, &routes, |_| {}, &|| false)
        .await
        .expect("its own map")
    {
        Extraction::Fast(_) => {}
        other => panic!("the app's own map went Deep: {other:?}"),
    }
    read_fast("the app's own map");
    match app
        .extract_until(&entry, &routes, |_| {}, &|| true)
        .await
        .expect("stopped")
    {
        Extraction::Ran(ran) => assert!(ran.stopped, "stopped"),
        other => panic!("not the deep map: {other:?}"),
    }
    read_fast("a deep map stopped");
    match app.extract(&entry, &routes, |_| {}).await.expect("mapped") {
        Extraction::Ran(ran) => assert!(!ran.stopped),
        other => panic!("not the deep map: {other:?}"),
    }
    let read = app.reading_state(&entry, &routes).expect("reading");
    assert!(read.fast.is_none(), "read as the deep map's once it ran");
    assert!(app.reads_deep(&entry.id).expect("reads"));

    app.set_deep_map(true);
    app.set_maps_deep(&entry.id, false).expect("chosen");
    assert!(!app.maps_deep(&entry.id).expect("mode"), "the choice wins");
    assert!(
        app.reads_deep(&entry.id).expect("reads"),
        "not yet mapped Fast"
    );
    super::fast_prep::fast_map(&app, &entry).await;
    assert!(!app.reads_deep(&entry.id).expect("reads"), "mapped Fast");
    assert!(
        app.maps_deep("another-project").expect("mode"),
        "a project with no choice follows the lever"
    );
    assert!(app.reads_deep("another-project").expect("reads"));

    let arm = Levers {
        deep_map: false,
        ..app.levers()
    };
    app.set_maps_deep(&entry.id, true).expect("chosen");
    app.set_levers(arm);
    assert!(!app.maps_deep(&entry.id).expect("mode"), "an arm's lever");
    assert!(
        !app.reads_deep("another-project").expect("reads"),
        "an arm's lever"
    );
}
