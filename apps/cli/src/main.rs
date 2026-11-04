//! `harness`: the headless command, built on the same crates as the app (ADR 0050).

fn main() {
    println!("harness {}", env!("CARGO_PKG_VERSION"));
}
