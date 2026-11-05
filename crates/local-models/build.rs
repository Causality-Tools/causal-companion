//! On macOS, ONNX Runtime's prebuilt library asks at run time which CoreML it has (`@available`), and
//! that check lives in clang's own runtime, which Rust does not link: link `libclang_rt.osx.a` from
//! the newest clang in Xcode or its command-line tools. Found by looking, never by running clang:
//! only `crates/sandbox` starts a process. Carried over from causality-tools' `native/embed`.

use std::path::PathBuf;

const TOOLCHAINS: &[&str] = &[
    "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/clang",
    "/Library/Developer/CommandLineTools/usr/lib/clang",
];

/// The `lib/darwin` folder holding `libclang_rt.osx.a` under the newest clang version found.
fn clang_runtime() -> Option<PathBuf> {
    let mut found: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    for root in TOOLCHAINS {
        let Ok(versions) = std::fs::read_dir(root) else {
            continue;
        };
        for v in versions.flatten() {
            let dir = v.path().join("lib/darwin");
            if dir.join("libclang_rt.osx.a").exists() {
                let version = v
                    .file_name()
                    .to_string_lossy()
                    .split('.')
                    .map(|p| p.parse().unwrap_or(0))
                    .collect();
                found.push((version, dir));
            }
        }
    }
    found.sort();
    found.pop().map(|(_, dir)| dir)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    match clang_runtime() {
        Some(dir) => {
            println!("cargo:rustc-link-search=native={}", dir.display());
            println!("cargo:rustc-link-lib=static=clang_rt.osx");
        }
        None => println!(
            "cargo:warning=no libclang_rt.osx.a under {}: install Xcode's command-line tools",
            TOOLCHAINS.join(" or ")
        ),
    }
}
