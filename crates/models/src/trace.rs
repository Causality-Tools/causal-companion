//! A trace of what the app waits on, for whoever builds or tests it: where each question and each
//! reading in depth spends its time, and every wait for a place on a decision host. Off unless the
//! environment sets `CC_TRACE`: to a file's absolute path, the lines are added to that file; to
//! anything else but `0`, they go to standard error. Each line starts with the seconds since the
//! trace began. A line holds counts, the names of steps and tasks and a host's address: never a
//! document's words, a prompt or a key. Keep a trace file with the run's other local records.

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

/// One line of the trace, where it is on: use [`crate::trace!`].
pub fn line(what: std::fmt::Arguments<'_>) {
    match to() {
        To::Off => {}
        To::Stderr(began) => eprintln!("[{:9.3}] {what}", began.elapsed().as_secs_f64()),
        To::File(began, file) => {
            let mut file = file.lock().unwrap_or_else(|p| p.into_inner());
            let _ = writeln!(file, "[{:9.3}] {what}", began.elapsed().as_secs_f64());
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
