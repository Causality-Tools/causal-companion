//! The model worker's sandbox (S017): the worker puts itself in it before it reads a request. On macOS it is
//! a Seatbelt profile applied through libSystem's `sandbox_init`, never the deprecated `sandbox-exec`
//! command: no network, nothing written, the model files read, and never the home folder or the app's
//! data folder. Everything else (the system's own libraries and services) stays as it is: the worker is
//! trusted code, kept apart for stability rather than for trust (ADR 0055).

use crate::policy::{quoted, resolved};
use std::path::{Path, PathBuf};

/// The Seatbelt profile for the model worker reading the model files under `models`, with `never_read`
/// (the home folder and the app's data folder) refused even where `models` sits inside them. Each path is
/// given as the system resolves it (`/private/var`, not `/var`). The last rule that matches wins, so the
/// models' own folder is allowed after the folders around it are refused.
pub fn model_worker_profile(models: &Path, never_read: &[PathBuf]) -> String {
    let mut p = String::from(
        "(version 1)\n\
         (allow default)\n\
         (deny network*)\n\
         (deny file-write*)\n\
         (allow file-write-data (literal \"/dev/null\"))\n\
         (deny process-fork)\n\
         (deny process-exec*)\n",
    );
    for never in never_read {
        p.push_str(&format!("(deny file-read* (subpath {}))\n", quoted(never)));
    }
    p.push_str(&format!(
        "(allow file-read* (subpath {}))\n",
        quoted(models)
    ));
    // The folders above the models' may be looked at, so their path resolves, but not listed or read.
    for above in models.ancestors().skip(1) {
        p.push_str(&format!(
            "(allow file-read-metadata (literal {}))\n",
            quoted(above)
        ));
    }
    p
}

/// Puts this process in the model worker's sandbox for the rest of its life: the model files under
/// `models` readable, the home folder and `data` (the app's data folder) never. What failed, in words,
/// when it could not; the worker then runs as a plain child and says so.
pub fn confine_model_worker(models: &Path, data: Option<&Path>) -> Result<(), String> {
    let mut never: Vec<PathBuf> = std::env::home_dir().into_iter().collect();
    never.extend(data.map(Path::to_path_buf));
    let never: Vec<PathBuf> = never.iter().map(|p| resolved(p)).collect();
    if !cfg!(target_os = "macos") {
        return Err(
            "the model worker's sandbox on this system comes with Linux and Windows (E18)".into(),
        );
    }
    apply(&model_worker_profile(&resolved(models), &never))
        .map_err(|why| format!("the system refused the model worker's sandbox: {why}"))
}

/// Puts this process in the Seatbelt sandbox `profile` describes, for the rest of its life and every
/// process it starts; the system's words when it refuses. The model worker's and the trampoline's (S063).
#[cfg(target_os = "macos")]
pub(crate) fn apply(profile: &str) -> Result<(), String> {
    use std::ffi::{CStr, CString, c_char, c_int};
    #[allow(unsafe_code)]
    unsafe extern "C" {
        // libSystem's `sandbox.h`: with flags 0 the profile is Seatbelt's own language.
        fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> c_int;
        fn sandbox_free_error(errorbuf: *mut c_char);
    }
    let profile = CString::new(profile).map_err(|_| "the profile holds a NUL".to_string())?;
    let mut error: *mut c_char = std::ptr::null_mut();
    #[allow(unsafe_code)]
    // SAFETY: `profile` is a NUL-terminated string that outlives the call, which does not keep it; `error`
    // is either left null or set to a string the call allocated, read here once and given back with
    // `sandbox_free_error`, as `sandbox.h` asks.
    let why = unsafe {
        if sandbox_init(profile.as_ptr(), 0, &mut error) == 0 {
            return Ok(());
        }
        if error.is_null() {
            "the system refused the sandbox".to_string()
        } else {
            let why = CStr::from_ptr(error).to_string_lossy().trim().to_string();
            sandbox_free_error(error);
            why
        }
    };
    Err(why)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn apply(_profile: &str) -> Result<(), String> {
    Err("the sandbox on this system comes with Linux and Windows (E18)".into())
}

#[cfg(test)]
mod tests;
