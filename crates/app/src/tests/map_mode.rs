//! Arc F3: Fast or Deep, each project's own (S485). The folder is the demo's, the models stubs, and
//! nothing here leaves this computer.

use super::*;
use crate::Extraction;

/// S485: a project with no choice of its own is mapped as the app's `deep-map` lever says. Chosen
/// Deep, it is mapped Deep and its reading said as the deep map's, with the lever off; chosen Fast,
/// it stays Fast with the lever on. A choice steers only its own project.
#[tokio::test(flavor = "current_thread")]
async fn a_project_is_mapped_and_read_the_way_chosen_for_it_whatever_the_lever() {
    let t = TempDir::new("app-f3-mode").expect("temp");
    let (app, entry, _stub, _s1) = super::fast_prep::fast(&t, true).await;
    let routes = app.routes(app.level(&entry)).await.expect("routes");
    assert!(!app.maps_deep(&entry.id).expect("mode"), "the lever's way");
    super::fast_prep::fast_map(&app, &entry).await;
    let read = app.reading_state(&entry, &routes).expect("reading");
    assert!(read.fast.is_some(), "read as the fast map's");

    app.set_maps_deep(&entry.id, true).expect("chosen");
    assert!(app.maps_deep(&entry.id).expect("mode"));
    assert!(!app.levers().deep_map, "the lever is left as it was");
    let read = app.reading_state(&entry, &routes).expect("reading");
    assert!(read.fast.is_none(), "read as the deep map's");
    match app.extract(&entry, &routes, |_| {}).await.expect("mapped") {
        Extraction::Ran(_) => {}
        other => panic!("not the deep map: {other:?}"),
    }

    app.set_deep_map(true);
    app.set_maps_deep(&entry.id, false).expect("chosen");
    assert!(!app.maps_deep(&entry.id).expect("mode"), "the choice wins");
    super::fast_prep::fast_map(&app, &entry).await;
    assert!(
        app.maps_deep("another-project").expect("mode"),
        "a project with no choice follows the lever"
    );
}
