# cc-local-models

In-app models: embeddings now, System One decision models next. The only crate that links a native inference
runtime (ONNX Runtime, MIT, linked from its prebuilt release; a named native exception, ADR 0060).

## Provenance

The embedder (`src/embed.rs`) and the model manifests (`src/manifest.rs`) were carried over from causality-tools'
`native/embed` crate and its `packages/embed/src/models.ts` list, and relicensed Apache-2.0 by their owner, the
product owner, on 4 November 2026. What changed on the way in:

- Files come down through the app's egress gateway, are kept under `models/` by their SHA-256, and are checked
  against their hashes before anything loads (`src/download.rs`).
- The CPU is the only device used: Core ML refused the model or ran it six times slower.
- Qwen3-Embedding-0.6B is offered as Qdrant's fp32 export, which embeds in a third of the fp16 export's time with
  the same rankings (ADR 0066).
- The model runs in the model worker (`src/worker.rs`, S017): the app's own binary started in model mode, which
  puts itself in its sandbox, loads a model on first use after checking its hashes and exits after five idle
  minutes; `cc-sandbox` starts it and restarts it once after a crash.

Specified on the Causal Companion wiki: Product/Code-Layout.md and Product/Models/In-App-Models.md.
