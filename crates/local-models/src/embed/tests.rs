//! Pooling and finishing, and, with `CC_LIVE_EMBED_MODELS` naming a `models/` folder that holds the
//! downloaded model, Qwen3-Embedding itself.

use super::*;
use crate::QWEN3_EMBEDDING_0_6B_FP16;

#[test]
fn pooling_reads_only_the_attended_tokens() {
    // Three tokens, two wide; the third is padding.
    let states = [1.0, 2.0, 3.0, 4.0, 100.0, 100.0];
    let mask = [1, 1, 0];
    assert_eq!(pool(&states, &mask, 2, Pooling::Mean), vec![2.0, 3.0]);
    assert_eq!(pool(&states, &mask, 2, Pooling::Last), vec![3.0, 4.0]);
}

#[test]
fn finishing_truncates_then_normalises() {
    assert_eq!(finish(vec![3.0, 4.0, 12.0], 2).unwrap(), vec![0.6, 0.8]);
    assert!(finish(vec![1.0], 2).is_err());
    assert_eq!(finish(vec![0.0, 0.0], 2).unwrap(), vec![0.0, 0.0]);
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[test]
fn live_qwen3_embedding_ranks_the_passage_that_answers_first() {
    let Ok(dir) = std::env::var("CC_LIVE_EMBED_MODELS") else {
        eprintln!("skipped: set CC_LIVE_EMBED_MODELS to a models/ folder holding the model");
        return;
    };
    let started = std::time::Instant::now();
    let mut e = Embedder::load(&QWEN3_EMBEDDING_0_6B_FP16, Path::new(&dir), 4).expect("loaded");
    let loaded = started.elapsed();
    let docs: Vec<String> = [
        "The opening of the exhibition was postponed to May because the display cases were late.",
        "Rate cards list the day rates for each role and seniority.",
        "The museum's café serves lunch from noon.",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let started = std::time::Instant::now();
    let d = e.embed(&docs, Kind::Document).expect("documents");
    let q = e
        .embed(
            &["Why was the exhibition delayed?".to_string()],
            Kind::Query,
        )
        .expect("query");
    let took = started.elapsed();
    assert_eq!(d.len(), 3);
    assert_eq!(q[0].len(), 1024);
    let norm: f32 = q[0].iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-3, "unit length, {norm}");
    let scores: Vec<f32> = d.iter().map(|v| dot(&q[0], v)).collect();
    eprintln!("loaded in {loaded:?}; 4 texts in {took:?}; scores {scores:?}");
    assert!(scores[0] > scores[1] && scores[0] > scores[2], "{scores:?}");
}
