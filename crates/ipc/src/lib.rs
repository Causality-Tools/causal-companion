//! The typed data the window and the core exchange: command inputs and outputs, event payloads and channel
//! frames. The window's TypeScript is generated from these types (`apps/ui/src/bindings.ts`), so the two
//! sides cannot drift: a change here that the window does not follow fails its typecheck.
//!
//! Specified on the Causal Companion wiki: Product/Architecture.md (The IPC surface).

use serde::{Deserialize, Serialize};
use specta::Type;

/// What the app says about itself.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
}

/// One frame of a long job's progress, sent over a channel.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub done: u32,
    pub total: u32,
}

/// A failure as the window shows it: the catalogue's problem type, plain words and the next step.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub problem: String,
    pub message: String,
    pub next_step: String,
}
