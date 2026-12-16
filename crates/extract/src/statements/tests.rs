use super::*;
use serde_json::Value;
use std::path::PathBuf;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/causes")
}

fn golden() -> Value {
    let read = std::fs::read_to_string(fixtures().join("golden.json")).expect("the golden file");
    serde_json::from_str(&read).expect("its JSON")
}

fn as_rows(text: &str) -> Value {
    statements(text)
        .iter()
        .map(|s| serde_json::json!([s.start, s.end, s.words]))
        .collect()
}

/// The port cuts what the rules were proven with: sixteen invented documents and a few sentences
/// made to be awkward, statement by statement, where each lies and its words.
#[test]
fn the_statements_are_those_the_method_was_proven_with() {
    let golden = golden();
    for (name, rows) in golden["statements"].as_object().expect("documents") {
        if name == "edge" {
            let texts = golden["edge_texts"].as_array().expect("texts");
            for (t, rows) in texts.iter().zip(rows.as_array().expect("rows")) {
                let t = t.as_str().expect("text");
                assert_eq!(&as_rows(t), rows, "{t}");
            }
            continue;
        }
        let text = std::fs::read_to_string(fixtures().join("documents").join(name)).expect(name);
        let said = as_rows(&text);
        let (said, rows) = (said.as_array().expect("a"), rows.as_array().expect("b"));
        for (a, b) in said.iter().zip(rows) {
            assert_eq!(a, b, "{name}");
        }
        assert_eq!(said.len(), rows.len(), "{name}");
    }
}

#[test]
fn the_phrases_are_those_the_method_was_proven_with() {
    for (statement, expected) in golden()["phrases"].as_object().expect("phrases") {
        assert_eq!(
            &serde_json::json!(phrases(statement)),
            expected,
            "{statement}"
        );
    }
}

/// Where a statement's words lie is exact, but for a table's row, whose words name its columns.
#[test]
fn a_statement_lies_where_its_words_are() {
    let text =
        "Minutes\n\nThe café shut because the drains failed. The fair moved, so we lost £40.";
    let chars: Vec<char> = text.chars().collect();
    let said: Vec<String> = statements(text)
        .iter()
        .map(|s| {
            assert_eq!(string(&chars[s.start..s.end]), s.words);
            s.words.clone()
        })
        .collect();
    assert_eq!(
        said,
        [
            "The café shut",
            "the drains failed",
            "The fair moved",
            "we lost £40"
        ]
    );
}

#[test]
fn a_tables_row_is_one_statement_and_a_logs_row_is_its_entry() {
    let text = "| Line | Plan | Comment |\n| --- | --- | --- |\n| Mowers | 780 | Sold out |\n\n\
                | Day | Entry |\n| --- | --- |\n| Mon 3 | The pump stopped so the cellar flooded |";
    let said: Vec<String> = statements(text).into_iter().map(|s| s.words).collect();
    assert_eq!(
        said,
        [
            "Mowers; Plan: 780; Comment: Sold out",
            "The pump stopped so the cellar flooded"
        ]
    );
}
