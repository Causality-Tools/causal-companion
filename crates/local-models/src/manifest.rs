//! What each in-app model is and the files it is made of, each with its size and SHA-256 (as
//! causality-tools' `packages/embed/src/models.ts` lists them). A file is fetched from its source at
//! a pinned revision and kept under `models/` by its hash.

use crate::{EmbedSpec, Pooling};

/// One file of a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    /// Its path in the source repository, such as `onnx/model_fp16.onnx`.
    pub path: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// An in-app model, as the person is told before it downloads (S018).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelManifest {
    pub id: &'static str,
    pub name: &'static str,
    /// What the app uses it for, in plain words.
    pub purpose: &'static str,
    pub licence: &'static str,
    /// What the licence limits, in plain words, when it limits use.
    pub licence_limits: Option<&'static str>,
    /// Where the files come from: a repository's file URL with the pinned revision, before the path.
    pub source: &'static str,
    pub files: &'static [ModelFile],
    /// How it embeds, for an embedding model.
    pub embed: Option<EmbedSpec>,
}

impl ModelManifest {
    /// Every file's size together.
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The file's URL at the pinned revision.
    pub fn url(&self, file: &ModelFile) -> String {
        format!("{}/{}", self.source, file.path)
    }
}

/// Qwen3-Embedding-0.6B at fp16, the default embedding model (ADR 0062), as onnx-community converted
/// it to ONNX. Revision `c25a394` of 3 April 2026.
pub const QWEN3_EMBEDDING_0_6B_FP16: ModelManifest = ModelManifest {
    id: "qwen3-embedding-0.6b-fp16",
    name: "Qwen3-Embedding-0.6B (fp16)",
    purpose: "Compares your documents by meaning on this computer, so search finds what words alone miss.",
    licence: "Apache-2.0 (the Qwen3-Embedding-0.6B model; the ONNX conversion states no licence of its own)",
    licence_limits: None,
    source: "https://huggingface.co/onnx-community/Qwen3-Embedding-0.6B-ONNX/resolve/c25a394dd583836952667c12f008335071b3f43d",
    files: &[
        ModelFile {
            path: "tokenizer.json",
            size: 11_423_705,
            sha256: "def76fb086971c7867b829c23a26261e38d9d74e02139253b38aeb9df8b4b50a",
        },
        ModelFile {
            path: "onnx/model_fp16.onnx",
            size: 583_522,
            sha256: "f376cf065d912675dd559270e19361367ebc28c938b9811dd61d5834c78d0834",
        },
        ModelFile {
            path: "onnx/model_fp16.onnx_data",
            size: 1_199_927_296,
            sha256: "06fbfded30166e3a33fe5252d7002ed1c370a4ec1bf45aba778cdf6cf7d31439",
        },
    ],
    embed: Some(EmbedSpec {
        graph: "onnx/model_fp16.onnx",
        tokenizer: "tokenizer.json",
        output: "last_hidden_state",
        pooling: Pooling::Last,
        dimensions: 1024,
        max_tokens: 8192,
        // The model card's instruction for retrieval; documents are embedded as they are.
        query_prompt: "Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery:",
    }),
};

/// Qwen3-Embedding-0.6B at fp32, as Qdrant exported it to ONNX for FastEmbed: an embedding graph with
/// no cache inputs, so Core ML may take it where it refuses the onnx-community export's. Pooling and
/// normalising are the app's, as for the fp16 model. Revision `af95f2c` of 18 August 2026.
pub const QWEN3_EMBEDDING_0_6B_QDRANT: ModelManifest = ModelManifest {
    id: "qwen3-embedding-0.6b-qdrant",
    name: "Qwen3-Embedding-0.6B (fp32, Qdrant's export)",
    purpose: "Compares your documents by meaning on this computer, so search finds what words alone miss.",
    licence: "Apache-2.0",
    licence_limits: None,
    source: "https://huggingface.co/Qdrant/Qwen3-Embedding-0.6B-onnx/resolve/af95f2c416ffe9379369ad64f9113e865db6112c",
    files: &[
        ModelFile {
            path: "tokenizer.json",
            size: 11_423_705,
            sha256: "def76fb086971c7867b829c23a26261e38d9d74e02139253b38aeb9df8b4b50a",
        },
        ModelFile {
            path: "onnx/model.onnx",
            size: 4_031_521,
            sha256: "754d6ba1c7a323d7b3af0d85b8268f8b716b0cd362ce73295e0f71d3dd831639",
        },
        ModelFile {
            path: "onnx/model.onnx_data",
            size: 2_383_106_048,
            sha256: "15d02a315e3b95296700c73d72a436e79facf4e17d919345bed730e98433bcb4",
        },
    ],
    embed: Some(EmbedSpec {
        graph: "onnx/model.onnx",
        tokenizer: "tokenizer.json",
        output: "last_hidden_state",
        pooling: Pooling::Last,
        dimensions: 1024,
        max_tokens: 8192,
        query_prompt: "Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery:",
    }),
};
