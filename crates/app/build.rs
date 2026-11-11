//! Embeds every module under the workspace's `modules/` folder (a folder holding a `module.json`), so
//! the binary carries the modules it ships with and names none of them in its code (S139). Each
//! module's prompt and prose files (`.md`) are carried as text, and every file in its folder by path and
//! size, so the validator checks a carried module as it checks one on disk (S116).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const MANIFEST: &str = "module.json";

/// Every file under `dir`, a few levels deep, by its path inside the folder (with `/`), sorted.
fn files_in(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    if depth > 8 {
        return;
    }
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            files_in(root, &p, depth + 1, out);
        } else if p.is_file() {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, p));
        }
    }
}

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"))
        .join("../../modules");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join(MANIFEST).is_file())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    found.sort();
    let mut out = String::from(
        "/// A module's file: its path in the folder and its text.\n\
         type File = (&'static str, &'static str);\n\
         /// Each module the binary carries: its folder's name, its manifest, its text files, and every\n\
         /// file in its folder with its size in bytes.\n\
         pub(crate) static MODULES: &[Carried] = &[\n",
    );
    for (name, dir) in &found {
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut files = Vec::new();
        files_in(dir, dir, 0, &mut files);
        files.sort();
        let manifest = dir.join(MANIFEST);
        let _ = write!(
            out,
            "    ({name:?}, include_str!({:?}), &[",
            manifest.display().to_string()
        );
        for (rel, f) in files.iter().filter(|(rel, _)| rel.ends_with(".md")) {
            println!("cargo:rerun-if-changed={}", f.display());
            let _ = write!(
                out,
                "({rel:?}, include_str!({:?})), ",
                f.display().to_string()
            );
        }
        out.push_str("], &[");
        for (rel, f) in &files {
            println!("cargo:rerun-if-changed={}", f.display());
            let size = std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
            let _ = write!(out, "({rel:?}, {size}), ");
        }
        out.push_str("]),\n");
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").expect("out dir")).join("modules.rs");
    std::fs::write(dest, out).expect("modules.rs written");
}
