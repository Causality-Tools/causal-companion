//! A trace of what the app waits on, for whoever builds or tests it: where each question and each
//! reading in depth spends its time, and every wait for a place on a decision host. Off unless the
//! environment sets `CC_TRACE`: to a file's absolute path, the lines are added to that file; to
//! anything else but `0`, they go to standard error. Each line starts with the seconds since the
//! trace began. A line holds counts, the names of steps and tasks and a host's address: never a
//! document's words, a prompt or a key. Keep a trace file with the run's other local records.
//!
//! It lives in the gateway, the lowest crate that writes to it, so a call's name lookup and connection
//! are said on the same clock as the waits above them; `cc_models::trace!` writes to it too.

use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

enum To {
    Off,
    Stderr(Instant),
    File(Instant, Mutex<std::fs::File>),
}

fn to() -> &'static To {
    static TO: OnceLock<To> = OnceLock::new();
    TO.get_or_init(|| {
        let Some(set) = std::env::var_os("CC_TRACE").filter(|v| !v.is_empty() && v != "0") else {
            return To::Off;
        };
        let path = std::path::Path::new(&set);
        if path.is_absolute() {
            match std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
            {
                Ok(file) => return To::File(Instant::now(), Mutex::new(file)),
                Err(e) => eprintln!(
                    "CC_TRACE: {} could not be opened ({e}): tracing to standard error",
                    path.display()
                ),
            }
        }
        To::Stderr(Instant::now())
    })
}

/// Whether the trace is on.
pub fn on() -> bool {
    !matches!(to(), To::Off)
}

/// One line of the trace, where it is on: use [`crate::trace!`]. After the seconds come the
/// process and the thread: under `cargo test` a test runs on a thread named for it, so a line
/// in a trace a whole test suite shares says which test it is of.
pub fn line(what: std::fmt::Arguments<'_>) {
    let began = match to() {
        To::Off => return,
        To::Stderr(began) | To::File(began, _) => began,
    };
    let thread = std::thread::current();
    let text = format!(
        "[{:9.3} {} {}] {what}\n",
        began.elapsed().as_secs_f64(),
        std::process::id(),
        thread.name().unwrap_or("-")
    );
    match to() {
        To::Off => {}
        To::Stderr(_) => eprint!("{text}"),
        // One write a line, so lines from processes sharing the file never run into each other.
        To::File(_, file) => {
            let mut file = file.lock().unwrap_or_else(|p| p.into_inner());
            let _ = file.write_all(text.as_bytes());
        }
    }
}

/// A line of the trace, formatted as `format!` does, and only where the trace is on.
#[macro_export]
macro_rules! trace {
    ($($arg:tt)*) => {
        if $crate::trace::on() {
            $crate::trace::line(format_args!($($arg)*));
        }
    };
}
