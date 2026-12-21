//! The trace of what the app waits on ([`cc_egress::trace`]), written to with [`crate::trace!`].

pub use cc_egress::trace::{line, on};

/// A line of the trace, formatted as `format!` does, and only where the trace is on.
#[macro_export]
macro_rules! trace {
    ($($arg:tt)*) => {
        if $crate::trace::on() {
            $crate::trace::line(format_args!($($arg)*));
        }
    };
}
