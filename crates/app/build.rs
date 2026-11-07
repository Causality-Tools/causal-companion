//! Embeds every module under the workspace's `modules/` folder (a folder holding a `manifest.json`), so
//! the binary carries the modules it ships with and names none of them in its code (S139).

use std::fmt::Write as _;
use std::path::PathBuf;

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"))
        .join("../../modules");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("manifest.json").is_file())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    found.sort();
    let mut out = String::from(
        "/// A module's file: its name and its text.\n\
         type File = (&'static str, &'static str);\n\
         /// Each module the binary carries: its folder's name, its manifest and its files.\n\
         pub(crate) static MODULES: &[(&str, &str, &[File])] = &[\n",
    );
    for (name, dir) in &found {
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .collect();
        files.sort();
        let manifest = dir.join("manifest.json");
        let _ = write!(
            out,
            "    ({name:?}, include_str!({:?}), &[",
            manifest.display().to_string()
        );
        for f in files {
            println!("cargo:rerun-if-changed={}", f.display());
            let file = f
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let _ = write!(
                out,
                "({file:?}, include_str!({:?})), ",
                f.display().to_string()
            );
        }
        out.push_str("]),\n");
    }
    out.push_str("];\n");
    let dest = PathBuf::from(std::env::var("OUT_DIR").expect("out dir")).join("modules.rs");
    std::fs::write(dest, out).expect("modules.rs written");
}
