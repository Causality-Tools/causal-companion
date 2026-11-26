//! The per-platform sandbox launcher and its policies. The only crate that starts a process.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md, Product/Security/Approvals-and-Sandboxing.md.

use std::path::Path;

mod confine;
mod launch;
mod policy;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
mod worker;

pub use confine::{confine_model_worker, model_worker_profile};
pub use launch::{
    LaunchError, Limits, MODE, Ran, Refusal, Refused, Sandbox, Sink, TOOL_FOLDERS, sandboxed,
    serve_sandboxed_if_asked,
};
pub use policy::{Policy, profile};
pub use worker::{CRASHES_WITHIN, Launch, ModelWorker, WorkerError};

/// Hands a file to one of the person's own apps through the operating system (macOS's `open`, which asks
/// Launch Services), the named app first and the file's default app if that fails (S090: "Open in Word").
/// It starts no process of the app's own and passes nothing but the file's path.
pub fn open_in_app(path: &Path, app: &str) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if cfg!(target_os = "macos") {
        let run = |args: &[&std::ffi::OsStr]| {
            std::process::Command::new("/usr/bin/open")
                .args(args)
                .status()
                .is_ok_and(|s| s.success())
        };
        if run(&["-a".as_ref(), app.as_ref(), path.as_os_str()]) || run(&[path.as_os_str()]) {
            return Ok(());
        }
        return Err(format!("{app} did not open {}", path.display()));
    }
    Err("opening a file in another app comes with Linux and Windows (E18)".into())
}

/// Opens a file in the app the system gives its kind, as a double-click in the Finder does (S166).
pub fn open_file(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!("{} is not a file", path.display()));
    }
    if cfg!(target_os = "macos") {
        let opened = std::process::Command::new("/usr/bin/open")
            .arg(path)
            .status()
            .is_ok_and(|s| s.success());
        return if opened {
            Ok(())
        } else {
            Err(format!("no app opened {}", path.display()))
        };
    }
    Err("opening a file in another app comes with Linux and Windows (E18)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_is_handed_on() {
        let missing = std::env::temp_dir().join("cc-sandbox-no-such-file.docx");
        assert!(open_in_app(&missing, "Microsoft Word").is_err());
        assert!(open_in_app(&std::env::temp_dir(), "Microsoft Word").is_err());
    }
}
