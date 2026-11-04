//! The agent's state machine: operations that return effects, the harness tree and its pinned core, the
//! ledger and the verifier. It does no I/O: no async runtime, file, socket, process, clock, random
//! source or environment.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md.
