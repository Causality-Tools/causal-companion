//! In-app embeddings. The only crate that links a native inference runtime. System One's decision
//! models answer at model hosts (ADR 0125), not here.
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md and Product/Models/In-App-Models.md.

mod download;
mod embed;
mod error;
mod manifest;
pub mod worker;

pub use download::{Downloaded, GatewaySource, Opened, Source, download, verify};
pub use embed::{Device, EmbedSpec, Embedder, Kind, Pooling, finish, link_files, pool};
pub use error::LocalModelsError;
pub use manifest::{
    ModelFile, ModelManifest, QWEN3_EMBEDDING_0_6B_FP16, QWEN3_EMBEDDING_0_6B_QDRANT,
};
