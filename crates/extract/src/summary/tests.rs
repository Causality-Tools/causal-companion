//! Summaries with a scripted model: sentences kept on passages found, others counted out; nothing
//! asked again for an unchanged document; a failure kept with why and tried again; long text in parts.

use super::*;
use cc_ingest::map_folder;
use cc_store::testing::{TempDir, temp_project};
use std::cell::{Cell, RefCell};

const DOC: &str = "The opening of the exhibition was postponed from March to May.\n\nThe display cases arrive on 27 March.";

fn project(text: &str) -> (TempDir, TempDir, ProjectStore, String) {
    let folder = TempDir::new("summary-folder").unwrap();
    std::fs::write(folder.path().join("plan.md"), text).unwrap();
    let (data, store) = temp_project("summary").unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    let doc = cc_ingest::documents(&store).unwrap().remove(0).id;
    (folder, data, store, doc)
}

const ANSWER: &str = r#"{"sentences": [
  {"text": "The opening moved from March to May.", "quote": "postponed from March to May"},
  {"text": "The cases come on 27 March.", "quote": "The display cases arrive on 27 March."},
  {"text": "The director decided it.", "quote": "the director decided"}]}"#;

#[tokio::test(flavor = "current_thread")]
async fn sentences_rest_on_passages_found_and_an_unchanged_document_is_not_asked_again() {
    let (folder, _data, store, doc) = project(DOC);
    let calls = Cell::new(0);
    let call = async |_s: &str, user: &str, _schema: &Value| {
        calls.set(calls.get() + 1);
        assert!(user.contains("postponed from March to May"));
        Ok::<_, Entry>(ANSWER.to_string())
    };
    assert_eq!(summary_owed(&store, &doc).unwrap(), Owed::Untried);
    let Summarised::Written(s) = summarise_document(&store, &doc, &call).await.unwrap() else {
        panic!("written");
    };
    assert_eq!(summary_owed(&store, &doc).unwrap(), Owed::Nothing);
    assert_eq!(s.sentences.len(), 2);
    assert_eq!(s.dropped, 1, "its passage is not in the text");
    let quoted: String = DOC
        .chars()
        .skip(s.sentences[0].start)
        .take(s.sentences[0].end - s.sentences[0].start)
        .collect();
    assert_eq!(quoted, "postponed from March to May");

    assert_eq!(
        summarise_document(&store, &doc, &call).await.unwrap(),
        Summarised::Unchanged
    );
    assert_eq!(calls.get(), 1, "no call for an unchanged document");
    assert_eq!(summaries(&store).unwrap()[0].sentences, s.sentences);

    std::fs::write(
        folder.path().join("plan.md"),
        format!("{DOC}\n\nA new line."),
    )
    .unwrap();
    map_folder(folder.path(), &store, |_| {}).unwrap();
    assert_eq!(
        summary_owed(&store, &doc).unwrap(),
        Owed::Untried,
        "no summary of the text as it now is was tried"
    );
    assert!(matches!(
        summarise_document(&store, &doc, &call).await.unwrap(),
        Summarised::Written(_)
    ));
    assert_eq!(calls.get(), 2, "a changed document is summarised again");
}

#[tokio::test(flavor = "current_thread")]
async fn a_failed_summary_keeps_why_and_is_tried_again() {
    let (_folder, _data, store, doc) = project(DOC);
    let fail = async |_s: &str, _u: &str, _schema: &Value| {
        Err::<String, _>(Entry::new(
            "models/malformed",
            "The answer did not fit its form.",
            "Try again.",
        ))
    };
    let Summarised::Failed(s) = summarise_document(&store, &doc, &fail).await.unwrap() else {
        panic!("failed");
    };
    assert_eq!(
        s.problem.as_deref(),
        Some("The answer did not fit its form.")
    );
    assert_eq!(
        summaries(&store).unwrap()[0].problem.as_deref(),
        Some("The answer did not fit its form.")
    );
    assert_eq!(
        summary_owed(&store, &doc).unwrap(),
        Owed::FailedBefore(vec!["The answer did not fit its form.".to_string()]),
        "tried and failed is not the same as never tried"
    );
    let ok = async |_s: &str, _u: &str, _schema: &Value| Ok::<_, Entry>(ANSWER.to_string());
    assert!(
        matches!(
            summarise_document(&store, &doc, &ok).await.unwrap(),
            Summarised::Written(_)
        ),
        "tried again"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_document_with_no_text_owes_no_summary_and_no_model_is_asked_about_it() {
    let (_folder, _data, store, doc) = project("");
    assert_eq!(
        cc_ingest::parsed(&store, &doc).unwrap().map(|p| p.text),
        Some(String::new()),
        "it is parsed, to nothing"
    );
    assert_eq!(summary_owed(&store, &doc).unwrap(), Owed::Nothing);
    let never = async |_s: &str, _u: &str, _schema: &Value| -> Result<String, Entry> {
        panic!("there is nothing to ask about")
    };
    for _ in 0..2 {
        assert!(matches!(
            summarise_document(&store, &doc, &never).await.unwrap(),
            Summarised::Failed(_)
        ));
        assert_eq!(summary_owed(&store, &doc).unwrap(), Owed::Nothing);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_long_document_is_summarised_in_parts_with_its_places_kept() {
    let filler = "Background that a question will not turn on.\n\n".repeat(1_000);
    let text = format!("{filler}The decision was taken on 24 February.");
    let (_folder, _data, store, doc) = project(&text);
    let seen = RefCell::new(Vec::new());
    let call = async |_s: &str, user: &str, _schema: &Value| {
        seen.borrow_mut().push(user.chars().count());
        if user.contains("24 February") {
            Ok::<_, Entry>(r#"{"sentences": [{"text": "It was decided on 24 February.", "quote": "taken on 24 February"}]}"#.to_string())
        } else {
            Ok(r#"{"sentences": [{"text": "Background.", "quote": "Background that a question"}]}"#.to_string())
        }
    };
    let Summarised::Written(s) = summarise_document(&store, &doc, &call).await.unwrap() else {
        panic!("written");
    };
    assert!(seen.borrow().len() >= 2, "{:?}", seen.borrow());
    let last = s.sentences.last().unwrap();
    let quoted: String = text
        .chars()
        .skip(last.start)
        .take(last.end - last.start)
        .collect();
    assert_eq!(
        quoted, "taken on 24 February",
        "places count from the document's start"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_summary_has_more_sentences_the_longer_its_part_spread_over_its_sections() {
    assert_eq!(sentence_budget(800), MIN_SENTENCES);
    assert_eq!(sentence_budget(14_300), 10);
    assert_eq!(sentence_budget(200_000), MAX_SENTENCES);
    let text = "A section on what we sell, with its detail.\n\n".repeat(320);
    let (_folder, _data, store, doc) = project(&text);
    let asked = RefCell::new(Vec::new());
    let call = async |system: &str, user: &str, schema: &Value| {
        asked.borrow_mut().push((
            system.to_string(),
            schema["properties"]["sentences"]["maxItems"].clone(),
            user.chars().count(),
        ));
        Ok::<_, Entry>(ANSWER.to_string())
    };
    summarise_document(&store, &doc, &call).await.unwrap();
    let (system, max, chars) = asked.borrow()[0].clone();
    let n = sentence_budget(chars - "The document:\n\n".chars().count());
    assert_eq!(max, serde_json::json!(n));
    assert!(system.contains(&format!("Write {n} sentences")), "{system}");
    assert!(system.contains("the last as well as the first"));
}
