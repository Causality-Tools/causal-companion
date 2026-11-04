//! Spike S1 (story S002): does one encrypted SQLite file hold a project at the scale target?
//!
//! ```sh
//! cargo run --release -p cc-store --example spike_s1 -- <chunks> <f32|int8|bit> [page-size]
//! ```
//!
//! Builds a synthetic project (documents, chunks in FTS5, vectors in sqlite-vec, a graph with a reason on
//! every edge) in one SQLCipher file under `.spike/s1/`, then measures: the build time and file size, a cold
//! open, a hybrid query (full text, the 20 nearest vectors, a three-hop walk) at the 95th percentile, a
//! migration on a copy, and whether the file holds a plaintext SQLite header. Pass criteria: ADR 0052.

use rusqlite::{Connection, params};
use std::io::Read;
use std::time::Instant;

const DIMS: usize = 1024; // bge-m3
const CHUNKS_PER_DOC: usize = 50; // 20,000 files is about a million chunks

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0
    }
}

fn vector_bytes(rng: &mut Rng, kind: &str) -> Vec<u8> {
    let v: Vec<f32> = (0..DIMS).map(|_| rng.unit()).collect();
    match kind {
        "f32" => v.iter().flat_map(|x| x.to_le_bytes()).collect(),
        "int8" => v.iter().map(|x| ((x * 127.0) as i8) as u8).collect(),
        _ => v
            .chunks(8)
            .map(|c| {
                c.iter()
                    .enumerate()
                    .fold(0u8, |b, (i, x)| b | (u8::from(*x > 0.0) << i))
            })
            .collect(),
    }
}

fn vec_sql(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "f32" => ("float[1024]", "?"),
        "int8" => ("int8[1024]", "vec_int8(?)"),
        _ => ("bit[1024]", "vec_bit(?)"),
    }
}

fn open(path: &str, key: &str, page: u32) -> Connection {
    let c = Connection::open(path).expect("open");
    c.pragma_update(None, "key", format!("x'{key}'"))
        .expect("key");
    c.pragma_update(None, "cipher_page_size", page)
        .expect("page size");
    c.pragma_update(None, "journal_mode", "WAL").expect("wal");
    c.pragma_update(None, "synchronous", "NORMAL")
        .expect("sync");
    c
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let chunks: usize = args.first().and_then(|a| a.parse().ok()).unwrap_or(100_000);
    let kind = args.get(1).map_or("f32", String::as_str).to_string();
    let page: u32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(4096);
    cc_store::register_vector_extension();

    std::fs::create_dir_all(".spike/s1").expect("dir");
    let path = format!(".spike/s1/project-{chunks}-{kind}-{page}.db");
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path}{suffix}"));
    }
    let key = "2b7e151628aed2a6abf7158809cf4f3c2b7e151628aed2a6abf7158809cf4f3c";
    let docs = chunks.div_ceil(CHUNKS_PER_DOC);
    let nodes = (chunks / 10).max(10);
    let edges = chunks / 5;
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let words: Vec<String> = (0..20_000).map(|i| format!("w{i:05}")).collect();

    // ---- build
    let t = Instant::now();
    {
        let c = open(&path, key, page);
        let (vtype, _) = vec_sql(&kind);
        c.execute_batch(&format!(
            "CREATE TABLE source_document (id INTEGER PRIMARY KEY, path TEXT NOT NULL);
             CREATE TABLE chunk (id INTEGER PRIMARY KEY, doc_id INTEGER NOT NULL, start_char INTEGER, text TEXT NOT NULL);
             CREATE VIRTUAL TABLE chunk_fts USING fts5(text, content='chunk', content_rowid='id');
             CREATE VIRTUAL TABLE chunk_vec USING vec0(embedding {vtype});
             CREATE TABLE graph_node (id TEXT PRIMARY KEY, type TEXT NOT NULL, props TEXT NOT NULL);
             CREATE TABLE graph_edge (from_id TEXT NOT NULL, type TEXT NOT NULL, to_id TEXT NOT NULL,
                 reason TEXT NOT NULL CHECK (reason <> ''), evidence TEXT, PRIMARY KEY (from_id, type, to_id));
             CREATE INDEX graph_edge_to ON graph_edge (to_id);
             PRAGMA user_version = 1;"
        ))
        .expect("schema");
        let (_, vexpr) = vec_sql(&kind);
        let tx = c.unchecked_transaction().expect("tx");
        {
            let mut d = tx
                .prepare("INSERT INTO source_document (id, path) VALUES (?, ?)")
                .expect("d");
            for i in 0..docs {
                d.execute(params![i as i64, format!("folder/file-{i}.pdf")])
                    .expect("doc");
            }
            let mut ch = tx
                .prepare("INSERT INTO chunk (id, doc_id, start_char, text) VALUES (?, ?, ?, ?)")
                .expect("c");
            let mut ft = tx
                .prepare("INSERT INTO chunk_fts (rowid, text) VALUES (?, ?)")
                .expect("f");
            let mut ve = tx
                .prepare(&format!(
                    "INSERT INTO chunk_vec (rowid, embedding) VALUES (?, {vexpr})"
                ))
                .expect("v");
            for i in 0..chunks {
                // ~120 words a chunk, Zipf-like: low word numbers are common.
                let text: Vec<&str> = (0..120)
                    .map(|_| {
                        let r = rng.below(20_000);
                        words[(r * r) / 20_000].as_str()
                    })
                    .collect();
                let text = text.join(" ");
                ch.execute(params![
                    i as i64,
                    (i / CHUNKS_PER_DOC) as i64,
                    ((i % CHUNKS_PER_DOC) * 800) as i64,
                    &text
                ])
                .expect("chunk");
                ft.execute(params![i as i64, &text]).expect("fts");
                ve.execute(params![i as i64, vector_bytes(&mut rng, &kind)])
                    .expect("vec");
            }
            let mut n = tx
                .prepare("INSERT INTO graph_node (id, type, props) VALUES (?, ?, ?)")
                .expect("n");
            for i in 0..nodes {
                n.execute(params![
                    format!("n{i}"),
                    ["PERSON", "ORGANISATION", "EVENT", "CLAIM"][i % 4],
                    "{}"
                ])
                .expect("node");
            }
            let mut e = tx
                .prepare("INSERT OR IGNORE INTO graph_edge (from_id, type, to_id, reason, evidence) VALUES (?, ?, ?, ?, ?)")
                .expect("e");
            for _ in 0..edges {
                let (a, b) = (rng.below(nodes), rng.below(nodes));
                e.execute(params![
                    format!("n{a}"),
                    "LED_TO",
                    format!("n{b}"),
                    "stated in the source",
                    format!("[{}]", rng.below(chunks))
                ])
                .expect("edge");
            }
        }
        tx.commit().expect("commit");
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .expect("checkpoint");
    }
    let build = t.elapsed().as_secs_f64();
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);

    // ---- plaintext header?
    let mut head = [0u8; 16];
    std::fs::File::open(&path)
        .and_then(|mut f| f.read_exact(&mut head))
        .expect("read header");
    let plaintext = &head == b"SQLite format 3\0";

    // ---- cold open (a fresh connection; the OS page cache may still be warm)
    let t = Instant::now();
    let c = open(&path, key, page);
    let n: i64 = c
        .query_row("SELECT count(*) FROM graph_node", [], |r| r.get(0))
        .expect("count");
    let cold_open_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(n as usize, nodes);

    // ---- a wrong key is refused
    let wrong = Connection::open(&path).expect("open");
    wrong
        .pragma_update(None, "key", format!("x'{}'", "00".repeat(32)))
        .expect("key");
    let refused = wrong
        .query_row("SELECT count(*) FROM graph_node", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_err();
    drop(wrong);

    // ---- hybrid query: text, nearest vectors, a three-hop walk
    let (_, vexpr) = vec_sql(&kind);
    let mut fts = c
        .prepare("SELECT rowid FROM chunk_fts WHERE chunk_fts MATCH ? ORDER BY rank LIMIT 20")
        .expect("fts q");
    let mut knn = c
        .prepare(&format!(
            "SELECT rowid, distance FROM chunk_vec WHERE embedding MATCH {vexpr} AND k = 20"
        ))
        .expect("knn q");
    let mut walk = c
        .prepare(
            "WITH RECURSIVE walk(id, depth) AS (SELECT ?1, 0 UNION SELECT e.to_id, w.depth + 1 FROM walk w \
             JOIN graph_edge e ON e.from_id = w.id WHERE w.depth < 3) SELECT count(*) FROM walk",
        )
        .expect("walk q");
    let mut times = Vec::new();
    let (mut t_fts, mut t_knn, mut t_walk) = (0.0, 0.0, 0.0);
    let queries = 40;
    for q in 0..queries + 3 {
        let term = format!("{} {}", words[rng.below(2000)], words[rng.below(2000)]);
        let v = vector_bytes(&mut rng, &kind);
        let node = format!("n{}", rng.below(nodes));
        let t0 = Instant::now();
        let a: Vec<i64> = fts
            .query_map([&term], |r| r.get(0))
            .expect("fts")
            .filter_map(Result::ok)
            .collect();
        let t1 = Instant::now();
        let b: Vec<i64> = knn
            .query_map([&v], |r| r.get(0))
            .expect("knn")
            .filter_map(Result::ok)
            .collect();
        let t2 = Instant::now();
        let w: i64 = walk.query_row([&node], |r| r.get(0)).expect("walk");
        let t3 = Instant::now();
        assert!(b.len() == 20 && w >= 1 && a.len() <= 20);
        if q >= 3 {
            // the first three warm the caches
            t_fts += (t1 - t0).as_secs_f64();
            t_knn += (t2 - t1).as_secs_f64();
            t_walk += (t3 - t2).as_secs_f64();
            times.push((t3 - t0).as_secs_f64() * 1000.0);
        }
    }
    times.sort_by(f64::total_cmp);
    let p95 = times[(times.len() * 95 / 100).min(times.len() - 1)];
    let p50 = times[times.len() / 2];
    drop((fts, knn, walk));
    drop(c);

    // ---- a migration on a copy
    let copy = format!("{path}.copy");
    std::fs::copy(&path, &copy).expect("copy");
    let m = open(&copy, key, page);
    m.execute_batch("ALTER TABLE chunk ADD COLUMN page INTEGER; PRAGMA user_version = 2;")
        .expect("migrate");
    let v: i64 = m
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("version");
    drop(m);
    let _ = std::fs::remove_file(&copy);

    let q = queries as f64;
    println!(
        "{{\"chunks\":{chunks},\"docs\":{docs},\"nodes\":{nodes},\"edges\":{edges},\"vectors\":\"{kind}\",\"page_size\":{page},\
         \"build_s\":{build:.1},\"file_mb\":{:.0},\"plaintext_header\":{plaintext},\"wrong_key_refused\":{refused},\
         \"cold_open_ms\":{cold_open_ms:.1},\"hybrid_p50_ms\":{p50:.1},\"hybrid_p95_ms\":{p95:.1},\
         \"mean_fts_ms\":{:.1},\"mean_knn_ms\":{:.1},\"mean_walk_ms\":{:.2},\"migrated_to\":{v}}}",
        size as f64 / 1e6,
        t_fts / q * 1000.0,
        t_knn / q * 1000.0,
        t_walk / q * 1000.0
    );
}
