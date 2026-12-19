//! Chunks embedded once, found by meaning, and fused with full-text hits, with a fake model that puts
//! synonyms in the same dimension.

use super::*;
use crate::map_folder;
use cc_store::testing::{TempDir, temp_project};

/// Each known word lights one dimension; synonyms share one. Unit length.
struct Fake {
    calls: usize,
}

const WORDS: &[(&str, usize)] = &[
    ("delay", 0),
    ("delayed", 0),
    ("postponed", 0),
    ("late", 0),
    ("cases", 1),
    ("display", 1),
    ("rates", 2),
    ("price", 2),
    ("café", 3),
    ("lunch", 3),
];

fn vector(text: &str) -> Vec<f32> {
    let mut v = [0f32; 4];
    for w in text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != 'é')
    {
        if let Some((_, d)) = WORDS.iter().find(|(k, _)| *k == w) {
            v[*d] += 1.0;
        }
    }
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
    v.iter().map(|x| x / n).collect()
}

impl Embed for Fake {
    fn model(&self) -> &str {
        "fake-4"
    }
    fn documents(&mut self, texts: &[String]) -> std::result::Result<Vec<Vec<f32>>, Entry> {
        self.calls += 1;
        Ok(texts.iter().map(|t| vector(t)).collect())
    }
}

fn project() -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new("meaning-folder").unwrap();
    for (name, text) in [
        (
            "opening.md",
            "The opening was postponed to May because the display cases came late.",
        ),
        ("rates.md", "The rates for each role are on the card."),
        ("cafe.md", "The café serves lunch from noon."),
    ] {
        std::fs::write(folder.path().join(name), text).unwrap();
    }
    let (data, store) = temp_project("meaning").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    (folder, data, store)
}

#[test]
fn every_chunk_is_embedded_once_and_a_changed_one_again() {
    let (folder, _data, store) = project();
    let mut fake = Fake { calls: 0 };
    let r = embed_chunks(&store, &mut fake, |_, _| {}, &|| false).unwrap();
    assert_eq!((r.embedded, r.already, r.stopped), (3, 0, false));
    let again = embed_chunks(&store, &mut fake, |_, _| {}, &|| false).unwrap();
    assert_eq!((again.embedded, again.already), (0, 3));

    std::fs::write(
        folder.path().join("rates.md"),
        "The price of each role is on the card.",
    )
    .unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    let changed = embed_chunks(&store, &mut fake, |_, _| {}, &|| false).unwrap();
    assert_eq!(
        (changed.embedded, changed.already),
        (1, 2),
        "only the changed file's chunk"
    );
    let left: i64 = store
        .db()
        .rows("SELECT count(*) FROM chunk_vector", &[])
        .unwrap()[0]
        .int(0)
        .unwrap();
    assert_eq!(left, 3, "the old chunk's vector went with it");
}

#[test]
fn a_stop_embeds_nothing_more_and_the_next_run_goes_on() {
    let (_folder, _data, store) = project();
    let mut fake = Fake { calls: 0 };
    let r = embed_chunks(&store, &mut fake, |_, _| {}, &|| true).unwrap();
    assert!(r.stopped);
    assert_eq!((r.embedded, fake.calls), (0, 0));
    assert_eq!(
        embed_chunks(&store, &mut fake, |_, _| {}, &|| false)
            .unwrap()
            .embedded,
        3
    );
}

#[test]
fn meaning_finds_what_words_miss_and_the_fusion_keeps_both() {
    let (_folder, _data, store) = project();
    let mut fake = Fake { calls: 0 };
    embed_chunks(&store, &mut fake, |_, _| {}, &|| false).unwrap();

    // "delay" is in no document's words; "postponed" and "late" mean it.
    assert!(search(&store, "delay", 5).unwrap().is_empty());
    let q = vector("delay");
    let near = search_by_meaning(&store, "fake-4", &q, 3).unwrap();
    assert!(
        near[0].0.text.starts_with("The opening was postponed"),
        "{near:?}"
    );
    assert!(near[0].1 > near[1].1);

    let words_only = search_hybrid(&store, "delay", 5, None).unwrap();
    assert!(words_only.is_empty());
    let fused = search_hybrid(&store, "delay", 5, Some(("fake-4", &q))).unwrap();
    assert!(fused[0].chunk.text.starts_with("The opening was postponed"));
    assert!(
        fused[0].snippet.starts_with("The opening was postponed"),
        "a meaning hit's snippet is its text"
    );

    // Found by both, a chunk ranks above one found by meaning alone.
    let q = vector("rates");
    let fused = search_hybrid(&store, "rates", 5, Some(("fake-4", &q))).unwrap();
    assert!(
        fused[0].chunk.text.starts_with("The rates"),
        "{:?}",
        fused.iter().map(|h| &h.chunk.text).collect::<Vec<_>>()
    );
    assert!(
        fused[0].rank < fused[1].rank,
        "best first, lower rank better"
    );
}

/// S306 (ADR 0073): a document no longer in the folder keeps its text and its vectors, but no search
/// finds its passages, by words or by meaning; when its file comes back, they are found again.
#[test]
fn a_missing_document_answers_nothing_until_its_file_comes_back() {
    let (folder, _data, store) = project();
    embed_chunks(&store, &mut Fake { calls: 0 }, |_, _| {}, &|| false).unwrap();
    let rates = folder.path().join("rates.md");
    let text = std::fs::read(&rates).unwrap();
    std::fs::remove_file(&rates).unwrap();
    let report = map_folder(folder.path(), &store, |_| {}).unwrap();
    assert_eq!(report.missing, ["rates.md"]);

    let q = vector("rates");
    assert!(
        search(&store, "rates", 5).unwrap().is_empty(),
        "found by its words"
    );
    let near = search_by_meaning(&store, "fake-4", &q, 5).unwrap();
    assert!(
        near.iter().all(|(c, _)| !c.text.starts_with("The rates")),
        "found by its meaning: {near:?}"
    );
    let fused = search_hybrid(&store, "rates", 5, Some(("fake-4", &q))).unwrap();
    assert!(
        fused.iter().all(|h| !h.chunk.text.starts_with("The rates")),
        "found by the fused search"
    );
    // Its text and its vector are kept.
    let id = crate::doc_id("rates.md");
    assert!(crate::parsed(&store, &id).unwrap().is_some());
    assert_eq!(meaning_of(&store, "fake-4").unwrap().embedded, 3);

    std::fs::write(&rates, text).unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    embed_chunks(&store, &mut Fake { calls: 0 }, |_, _| {}, &|| false).unwrap();
    assert_eq!(
        search(&store, "rates", 5).unwrap().len(),
        1,
        "back by words"
    );
    let near = search_by_meaning(&store, "fake-4", &q, 1).unwrap();
    assert!(
        near[0].0.text.starts_with("The rates"),
        "back by meaning: {near:?}"
    );
}

/// A second model, for a change of the project's embedding model.
struct Other;

impl Embed for Other {
    fn model(&self) -> &str {
        "other-4"
    }
    fn documents(&mut self, texts: &[String]) -> std::result::Result<Vec<Vec<f32>>, Entry> {
        Ok(texts.iter().map(|t| vector(t)).collect())
    }
}

/// S019: a project records the model its passages were all embedded with; after the model changes, it
/// says how far the new one reaches until every passage has its vector.
#[test]
fn a_project_records_its_embedding_model_and_how_far_a_new_one_reaches() {
    let (_folder, _data, store) = project();
    let none = meaning_of(&store, "fake-4").unwrap();
    assert_eq!((none.embedded, none.total, none.recorded), (0, 3, None));
    embed_chunks(&store, &mut Fake { calls: 0 }, |_, _| {}, &|| false).unwrap();
    let all = meaning_of(&store, "fake-4").unwrap();
    assert_eq!((all.embedded, all.total), (3, 3));
    assert_eq!(all.recorded.as_deref(), Some("fake-4"));
    assert!(!all.behind());

    let changed = meaning_of(&store, "other-4").unwrap();
    assert!(changed.behind(), "the new model has embedded nothing yet");
    assert_eq!(changed.recorded.as_deref(), Some("fake-4"));
    let stopped = embed_chunks(&store, &mut Other, |_, _| {}, &|| true).unwrap();
    assert!(stopped.stopped);
    assert_eq!(
        meaning_of(&store, "other-4").unwrap().recorded.as_deref(),
        Some("fake-4"),
        "a stopped pass changes nothing recorded"
    );
    embed_chunks(&store, &mut Other, |_, _| {}, &|| false).unwrap();
    let after = meaning_of(&store, "other-4").unwrap();
    assert_eq!((after.embedded, after.total), (3, 3));
    assert_eq!(after.recorded.as_deref(), Some("other-4"));
}

/// A project of `n` short notes that all match "rates display" by words and by meaning, some more
/// than others and many exactly alike, so both lists run deep and hold ties.
fn deep_project(name: &str, n: usize, salt: usize) -> (TempDir, TempDir, ProjectStore) {
    let folder = TempDir::new(&format!("{name}-folder")).unwrap();
    for i in 0..n {
        let k = i + salt;
        let text = format!(
            "# Note {i}\n\n{}{}{}",
            "The rates are on the display. ".repeat(1 + (k * 7) % 5),
            "Lunch is at the café. ".repeat((k * 3) % 4),
            "Nothing else is said here. ".repeat(k % 6),
        );
        std::fs::write(folder.path().join(format!("note-{i:03}.md")), text).unwrap();
    }
    let (data, store) = temp_project(name).unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    embed_chunks(&store, &mut Fake { calls: 0 }, |_, _| {}, &|| false).unwrap();
    (folder, data, store)
}

/// S440: a search gathered once, two hundred deep, gives each shorter list exactly as a search of
/// its own gives it, with a project drawn on and without, by words alone and with meaning: the
/// thirty System One reorders and the tool's two hundred are the lists they were.
#[test]
fn a_search_gathered_once_gives_each_list_as_a_search_of_its_own_does() {
    let (_f1, _d1, own) = deep_project("gathered-own", 260, 0);
    let (_f2, _d2, other) = deep_project("gathered-drawn", 230, 3);
    let drawn = [Drawn {
        id: "co",
        name: "Company",
        store: &other,
    }];
    let q = "rates display";
    let v = vector(q);
    assert!(search(&own, q, 300).unwrap().len() > 200, "more than 200");
    for meaning in [Some(("fake-4", v.as_slice())), None] {
        let across = gather_across(&own, &drawn, q, 200, meaning).unwrap();
        let alone = gather_across(&own, &[], q, 200, meaning).unwrap();
        for limit in [5, 30, 50, 120, 200] {
            let (want, passed_over) = search_across(&own, &drawn, q, limit, meaning).unwrap();
            assert_eq!(want.len(), limit);
            assert!(passed_over.is_empty() && across.passed_over().is_empty());
            assert_eq!(
                across.first(&own, &drawn, limit).unwrap(),
                want,
                "across, the first {limit}"
            );
            assert_eq!(
                alone.first(&own, &[], limit).unwrap(),
                search_hybrid(&own, q, limit, meaning).unwrap(),
                "alone, the first {limit}"
            );
        }
        // Asked for more than it was gathered for, it gives what it has: its depth.
        assert_eq!(alone.first(&own, &[], 500).unwrap().len(), alone.depth());
    }
    // A passage both lists hold only past their first fifty: among the two hundred it scores as
    // found by both, and the thirty are fused without it.
    let words = search(&own, q, 200).unwrap();
    let near = search_by_meaning(&own, "fake-4", &v, 200).unwrap();
    let place = |id: &str| {
        Some((
            words.iter().position(|h| h.chunk.id == id)?,
            near.iter().position(|(c, _)| c.id == id)?,
        ))
    };
    let alone = gather_across(&own, &[], q, 200, Some(("fake-4", &v))).unwrap();
    let all = alone.first(&own, &[], 200).unwrap();
    let (hit, (w, n)) = all
        .iter()
        .filter_map(|h| Some((h, place(&h.chunk.id)?)))
        .find(|(_, (w, n))| *w >= 50 && *n >= 50)
        .expect("a passage past fifty in both lists");
    let both = 1.0 / (RRF_K + w as f64 + 1.0) + 1.0 / (RRF_K + n as f64 + 1.0);
    assert!((-hit.rank - both).abs() < 1e-12, "{} {both}", hit.rank);
    assert!(hit.chunk.heading.is_some(), "its heading is read");
}

/// S440: what was gathered stands while every passage is as it was; a passage whose text changed,
/// a document that no longer answers, or another set of projects drawn on, and it does not.
#[test]
fn what_was_gathered_no_longer_stands_once_a_passage_or_the_projects_change() {
    let (folder, _data, store) = project();
    let (_f2, _d2, other) = deep_project("stands-drawn", 3, 0);
    embed_chunks(&store, &mut Fake { calls: 0 }, |_, _| {}, &|| false).unwrap();
    let drawn = [Drawn {
        id: "co",
        name: "Company",
        store: &other,
    }];
    let q = "rates";
    let v = vector(q);
    let gather = || gather_across(&store, &drawn, q, 200, Some(("fake-4", &v))).unwrap();
    let found = gather();
    assert!(found.stands(&store, &drawn));
    assert!(!found.stands(&store, &[]), "a project no longer drawn on");
    assert!(
        found
            .first(&store, &[], 200)
            .unwrap()
            .iter()
            .all(|h| unqualify(&h.chunk.id).0.is_none()),
        "and nothing of it is given"
    );
    assert!(
        !gather_across(&store, &[], q, 200, None)
            .unwrap()
            .stands(&store, &drawn),
        "a project drawn on since"
    );

    // A passage's text changes.
    let rates = folder.path().join("rates.md");
    let text = std::fs::read(&rates).unwrap();
    std::fs::write(&rates, "The rates for each role went up in March.").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    assert!(!found.stands(&store, &drawn), "its text changed");
    std::fs::write(&rates, text).unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    embed_chunks(&store, &mut Fake { calls: 0 }, |_, _| {}, &|| false).unwrap();
    let found = gather();
    assert!(found.stands(&store, &drawn));

    // Its document no longer answers.
    std::fs::remove_file(&rates).unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    assert!(!found.stands(&store, &drawn), "its file is gone");
}
