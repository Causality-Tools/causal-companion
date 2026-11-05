//! The downloader against an in-memory source: files kept by hash, a cut resumed by range, a source
//! that ignores the range restarted, a stop kept, and a file that does not match never kept or used.

use super::*;
use cc_store::testing::TempDir;
use std::cell::RefCell;

/// Serves byte strings by URL, honouring a range or not, and cutting the first answer short if asked.
struct MemSource {
    files: Vec<(String, Vec<u8>)>,
    ranges: bool,
    cut_first_at: Option<usize>,
    asked: RefCell<Vec<(String, u64)>>,
}

impl Source for MemSource {
    async fn open(&self, url: &str, from: u64) -> Result<Opened, LocalModelsError> {
        let first = self.asked.borrow().is_empty();
        self.asked.borrow_mut().push((url.to_string(), from));
        let bytes = self
            .files
            .iter()
            .find(|(u, _)| u == url)
            .map(|(_, b)| b.clone())
            .ok_or(LocalModelsError::Refused {
                url: url.to_string(),
                status: 404,
            })?;
        let (status, mut body) = if from > 0 && self.ranges {
            (206, bytes[usize::try_from(from).unwrap()..].to_vec())
        } else {
            (200, bytes)
        };
        if first && let Some(cut) = self.cut_first_at {
            body.truncate(cut);
        }
        let chunks: Vec<Result<Vec<u8>, LocalModelsError>> =
            body.chunks(7).map(|c| Ok(c.to_vec())).collect();
        Ok(Opened {
            status,
            chunks: Box::pin(futures_util::stream::iter(chunks)),
        })
    }
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// A two-file model whose files hold `a` and `b`, and a source serving `served_b` as the second.
fn model(a: &[u8], b: &[u8], served_b: &[u8], ranges: bool) -> (ModelManifest, MemSource) {
    let file = |path: &'static str, bytes: &[u8]| ModelFile {
        path,
        size: bytes.len() as u64,
        sha256: leak(format!("{:x}", Sha256::digest(bytes))),
    };
    let files: &'static [ModelFile] =
        Box::leak(vec![file("tokenizer.json", a), file("onnx/model.onnx", b)].into_boxed_slice());
    let manifest = ModelManifest {
        id: "test",
        name: "A test model",
        purpose: "Testing.",
        licence: "Apache-2.0",
        licence_limits: None,
        source: "https://models.example/repo/resolve/abc",
        files,
        embed: None,
    };
    let source = MemSource {
        files: vec![
            (manifest.url(&files[0]), a.to_vec()),
            (manifest.url(&files[1]), served_b.to_vec()),
        ],
        ranges,
        cut_first_at: None,
        asked: RefCell::new(Vec::new()),
    };
    (manifest, source)
}

const A: &[u8] = b"the tokenizer's bytes";
const B: &[u8] = b"the weights, a little longer than the tokenizer";

#[tokio::test(flavor = "current_thread")]
async fn each_file_is_kept_by_its_hash_and_a_second_download_fetches_nothing() {
    let t = TempDir::new("dl-ok").unwrap();
    let (m, source) = model(A, B, B, true);
    let mut seen = Vec::new();
    let got = download(
        &source,
        t.path(),
        &m,
        |f, n| seen.push((f.path, n)),
        &|| false,
    )
    .await
    .unwrap();
    assert_eq!(
        got.files,
        vec![
            t.path().join(m.files[0].sha256),
            t.path().join(m.files[1].sha256)
        ]
    );
    assert_eq!(got.fetched, (A.len() + B.len()) as u64);
    assert_eq!(seen.last(), Some(&("onnx/model.onnx", B.len() as u64)));
    assert_eq!(fs::read(&got.files[1]).unwrap(), B);
    assert_eq!(verify(t.path(), &m).unwrap(), got.files);

    let again = download(&source, t.path(), &m, |_, _| {}, &|| false)
        .await
        .unwrap();
    assert_eq!(again.fetched, 0);
    assert_eq!(
        source.asked.borrow().len(),
        2,
        "nothing asked the second time"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_download_cut_short_is_kept_and_resumes_with_a_range() {
    let t = TempDir::new("dl-resume").unwrap();
    let (m, mut source) = model(A, B, B, true);
    source.cut_first_at = Some(10);
    let e = download(&source, t.path(), &m, |_, _| {}, &|| false)
        .await
        .unwrap_err();
    assert_eq!(e.entry().problem, "local-models/ended-early");
    assert!(
        e.entry().message.contains("ended early, at 10 of 21 bytes"),
        "{}",
        e.entry().message
    );
    let got = download(&source, t.path(), &m, |_, _| {}, &|| false)
        .await
        .unwrap();
    assert_eq!(
        source.asked.borrow()[1],
        (m.url(&m.files[0]), 10),
        "asked from where it stopped"
    );
    assert_eq!(fs::read(&got.files[0]).unwrap(), A);
    assert!(verify(t.path(), &m).is_ok());
}

#[tokio::test(flavor = "current_thread")]
async fn a_source_that_ignores_the_range_starts_the_file_again() {
    let t = TempDir::new("dl-norange").unwrap();
    let (m, mut source) = model(A, B, B, false);
    source.cut_first_at = Some(10);
    download(&source, t.path(), &m, |_, _| {}, &|| false)
        .await
        .unwrap_err();
    let got = download(&source, t.path(), &m, |_, _| {}, &|| false)
        .await
        .unwrap();
    assert_eq!(fs::read(&got.files[0]).unwrap(), A, "whole, not doubled");
}

#[tokio::test(flavor = "current_thread")]
async fn a_file_that_does_not_match_its_hash_is_not_kept_and_never_used() {
    let t = TempDir::new("dl-bad").unwrap();
    let (m, source) = model(
        A,
        B,
        b"the weights, tampered with: longer than the tokenizer",
        true,
    );
    let e = download(&source, t.path(), &m, |_, _| {}, &|| false)
        .await
        .unwrap_err();
    assert!(matches!(e, LocalModelsError::WrongSize { .. }), "{e:?}");
    let (m, source) = model(
        A,
        B,
        b"the weights, a little longer than the tokenizeR",
        true,
    );
    let e = download(&source, t.path(), &m, |_, _| {}, &|| false)
        .await
        .unwrap_err();
    assert_eq!(e.entry().problem, "local-models/hash-mismatch");
    assert_eq!(
        e.entry().message,
        "onnx/model.onnx did not match its expected fingerprint, so it was not kept and will never be loaded."
    );
    assert!(!t.path().join(m.files[1].sha256).exists());
    assert!(
        !t.path()
            .join(format!("{}.part", m.files[1].sha256))
            .exists()
    );
    assert_eq!(
        verify(t.path(), &m).unwrap_err().entry().problem,
        "local-models/missing"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_stop_keeps_what_arrived_and_a_changed_file_is_refused_before_use() {
    let t = TempDir::new("dl-stop").unwrap();
    let (m, source) = model(A, B, B, true);
    let e = download(&source, t.path(), &m, |_, _| {}, &|| true)
        .await
        .unwrap_err();
    assert_eq!(e.entry().problem, "local-models/stopped");
    let got = download(&source, t.path(), &m, |_, _| {}, &|| false)
        .await
        .unwrap();
    let mut changed = fs::read(&got.files[1]).unwrap();
    changed[0] ^= 1;
    fs::write(&got.files[1], changed).unwrap();
    assert_eq!(
        verify(t.path(), &m).unwrap_err().entry().problem,
        "local-models/hash-mismatch"
    );
}
