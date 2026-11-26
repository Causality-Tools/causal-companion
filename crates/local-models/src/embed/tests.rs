//! Pooling and finishing, and, with `CC_LIVE_EMBED_MODELS` naming a `models/` folder that holds the
//! downloaded model, Qwen3-Embedding itself.

use super::*;
use crate::{ModelManifest, QWEN3_EMBEDDING_0_6B_FP16, QWEN3_EMBEDDING_0_6B_QDRANT};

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
    let device = match std::env::var("CC_EMBED_DEVICE").as_deref() {
        #[cfg(target_os = "macos")]
        Ok("coreml") => Device::CoreMl,
        _ => Device::Cpu,
    };
    let model: &ModelManifest = match std::env::var("CC_EMBED_MODEL").as_deref() {
        Ok("qdrant") => &QWEN3_EMBEDDING_0_6B_QDRANT,
        _ => &QWEN3_EMBEDDING_0_6B_FP16,
    };
    let mut e = Embedder::load(model, Path::new(&dir), 4, device).expect("loaded");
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

    // A map's work: 32 passages of about 1,200 characters, the chunker's size.
    let passage = "The steering group met on Tuesday and agreed to postpone the opening, because the cases \
        from the glass laminator would not arrive until late March and the gallery had failed its fire \
        inspection. ";
    let passages: Vec<String> = (0..32)
        .map(|i| format!("{i}: {}", passage.repeat(4)))
        .collect();
    let started = std::time::Instant::now();
    e.embed(&passages, Kind::Document).expect("passages");
    let each = started.elapsed().as_secs_f32() / 32.0;
    eprintln!(
        "{device:?}: {each:.3} s a passage of {} characters",
        passages[0].len()
    );

    // A second model in the same process (the runtime allows one environment), on the CPU, must
    // give this device's vectors, near enough to search the same.
    let mut cpu = Embedder::load(model, Path::new(&dir), 4, Device::Cpu).expect("a second load");
    let on_cpu = cpu.embed(&docs, Kind::Document).expect("cpu documents");
    let agree: Vec<f32> = d.iter().zip(&on_cpu).map(|(a, b)| dot(a, b)).collect();
    eprintln!("{device:?} against the CPU: cosine {agree:?}");
    assert!(agree.iter().all(|c| *c >= 0.99), "{agree:?}");
}
