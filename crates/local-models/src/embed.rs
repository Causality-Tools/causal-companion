//! Embeddings in the app (S019): text to unit vectors on this computer's CPU, with no model host.
//! Carried over from causality-tools' `native/embed` (relicensed Apache-2.0 by the product owner,
//! 4 November 2026). A model's files are checked against their hashes before anything loads; then
//! the tokenizer, the ONNX graph, pooling, Matryoshka truncation and normalising.

use crate::{LocalModelsError, ModelManifest};
use ort::session::Session;
use ort::session::builder::{AutoDevicePolicy, GraphOptimizationLevel};
use ort::value::{DynValue, Tensor, TensorElementType};
use std::path::Path;
use tokenizers::{Tokenizer, TruncationParams};

/// How a model's token states become one vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pooling {
    /// The mean of the attended tokens' states.
    Mean,
    /// The last attended token's state (decoder embedders, such as Qwen3-Embedding).
    Last,
}

/// What an embedding model needs besides its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbedSpec {
    /// The ONNX graph and the tokenizer, each one of the manifest's files.
    pub graph: &'static str,
    pub tokenizer: &'static str,
    /// The graph output holding each token's state.
    pub output: &'static str,
    pub pooling: Pooling,
    /// The vector length wanted: the model's own, or less (Matryoshka).
    pub dimensions: usize,
    /// Tokens a text is cut to.
    pub max_tokens: usize,
    /// Put before a query; a document is embedded as it is.
    pub query_prompt: &'static str,
}

/// Where the model runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// ONNX Runtime's own CPU kernels.
    Cpu,
    /// Apple's Core ML, on whichever of the GPU, the Neural Engine and the CPU it picks: fp16 runs
    /// natively there, where the CPU kernels convert it.
    #[cfg(target_os = "macos")]
    CoreMl,
}

/// What a text is embedded as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Query,
    Document,
}

/// Texts run through the graph together.
const BATCH: usize = 16;

/// An input the graph asks for.
#[derive(Debug, Clone)]
enum Input {
    Ids,
    Mask,
    TypeIds,
    Positions,
    /// A decoder export's key or value cache, given empty for a text read once: its declared
    /// shape, the batch first and the past length as `-1`, and whether it is fp16.
    Past {
        shape: Vec<i64>,
        fp16: bool,
    },
}

/// An embedding model loaded and ready.
pub struct Embedder {
    spec: EmbedSpec,
    tokenizer: Tokenizer,
    session: Session,
    inputs: Vec<(String, Input)>,
}

fn failed(what: &str, e: impl std::fmt::Display) -> LocalModelsError {
    LocalModelsError::Embed {
        why: format!("{what}: {e}"),
    }
}

impl Embedder {
    /// Checks the model's files under `models` against their hashes, then loads it on `threads` CPU
    /// threads. A file that does not match is never loaded.
    pub fn load(
        manifest: &ModelManifest,
        models: &Path,
        threads: usize,
        device: Device,
    ) -> Result<Self, LocalModelsError> {
        let spec = manifest.embed.ok_or_else(|| LocalModelsError::Embed {
            why: format!("{} is not an embedding model", manifest.name),
        })?;
        let files = crate::verify(models, manifest)?;
        let path_of = |rel: &str| {
            manifest
                .files
                .iter()
                .position(|f| f.path == rel)
                .map(|i| files[i].clone())
                .ok_or_else(|| LocalModelsError::Embed {
                    why: format!("{rel} is not among the model's checked files"),
                })
        };
        let mut tokenizer = Tokenizer::from_file(path_of(spec.tokenizer)?)
            .map_err(|e| failed("the tokenizer did not load", e))?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: spec.max_tokens,
                ..Default::default()
            }))
            .map_err(|e| failed("the tokenizer refused its length", e))?;
        tokenizer.with_padding(None);
        // The graph's weights sit beside it under their own name: ONNX Runtime finds an external
        // data file by the name the graph records, so it is linked in under that name first.
        let graph = path_of(spec.graph)?;
        let graph = link_external_data(manifest, models, &graph)?;
        // The device is chosen here, never left to the runtime: left to choose, it registers Core ML
        // on every Mac, which takes a graph's nodes over unasked.
        let env = environment()?;
        let builder = Session::builder(&env).map_err(|e| failed("the model did not load", e))?;
        let builder = match device {
            Device::Cpu => builder
                .with_auto_device(AutoDevicePolicy::PreferCPU)
                .map_err(|e| failed("the model did not load", e))?,
            #[cfg(target_os = "macos")]
            Device::CoreMl => {
                let cache = models.join(manifest.id).join("coreml");
                std::fs::create_dir_all(&cache).map_err(|e| failed("the model's folder", e))?;
                builder
                    .with_execution_providers([ort::ep::CoreML::default()
                        .with_model_format(ort::ep::coreml::ModelFormat::MLProgram)
                        .with_compute_units(ort::ep::coreml::ComputeUnits::All)
                        .with_model_cache_dir(cache.display())
                        .build()
                        .error_on_failure()])
                    .map_err(|e| failed("Core ML did not take the model", e))?
            }
        };
        let session = builder
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(|e| failed("the model did not load", e))?
            .with_intra_threads(threads.max(1))
            .map_err(|e| failed("the model did not load", e))?
            .commit_from_file(&graph)
            .map_err(|e| failed("the model did not load", e))?;
        let mut inputs = Vec::new();
        for i in session.inputs() {
            let name = i.name().to_string();
            let input = match name.as_str() {
                "input_ids" => Input::Ids,
                "attention_mask" => Input::Mask,
                "token_type_ids" => Input::TypeIds,
                "position_ids" => Input::Positions,
                n if n.starts_with("past_key_values.") => Input::Past {
                    shape: i
                        .dtype()
                        .tensor_shape()
                        .map(|s| s.to_vec())
                        .unwrap_or_default(),
                    fp16: i.dtype().tensor_type() == Some(TensorElementType::Float16),
                },
                other => {
                    return Err(LocalModelsError::Embed {
                        why: format!("the model asks for an input the app does not give: {other}"),
                    });
                }
            };
            inputs.push((name, input));
        }
        Ok(Self {
            spec,
            tokenizer,
            session,
            inputs,
        })
    }

    /// The vector length.
    pub fn dimensions(&self) -> usize {
        self.spec.dimensions
    }

    /// One unit vector per text, in order.
    pub fn embed(
        &mut self,
        texts: &[String],
        kind: Kind,
    ) -> Result<Vec<Vec<f32>>, LocalModelsError> {
        let prompted: Vec<String> = texts
            .iter()
            .map(|t| match kind {
                Kind::Query => format!("{}{t}", self.spec.query_prompt),
                Kind::Document => t.clone(),
            })
            .collect();
        // Texts of like length batched together, so a batch pads little; answers in the texts' order.
        let encodings = self
            .tokenizer
            .encode_batch(prompted, true)
            .map_err(|e| failed("a text did not tokenise", e))?;
        let mut order: Vec<usize> = (0..encodings.len()).collect();
        order.sort_by_key(|&i| encodings[i].get_ids().len());
        let mut out: Vec<Vec<f32>> = vec![Vec::new(); encodings.len()];
        for batch in order.chunks(BATCH) {
            let rows = batch.len();
            let width = batch
                .iter()
                .map(|&i| encodings[i].get_ids().len())
                .max()
                .unwrap_or(0)
                .max(1);
            // A decoder export's cache is given empty: no past tokens. (Core ML refuses an input with
            // no elements, and this export's mask step refuses a masked one-token past, so a model
            // with such a cache runs on the CPU.)
            let past = 0usize;
            let mut ids = vec![0i64; rows * width];
            // The mask covers the past then the text; a past token is masked out.
            let mut mask = vec![0i64; rows * (past + width)];
            for (r, &i) in batch.iter().enumerate() {
                let e = &encodings[i];
                for (c, (&id, &m)) in e.get_ids().iter().zip(e.get_attention_mask()).enumerate() {
                    ids[r * width + c] = i64::from(id);
                    mask[r * (past + width) + past + c] = i64::from(m);
                }
            }
            let shape = [rows as i64, width as i64];
            let mut feed: Vec<(String, DynValue)> = Vec::new();
            for (name, input) in &self.inputs {
                let values = match input {
                    Input::Ids => ids.clone(),
                    Input::Mask => {
                        let t = Tensor::from_array((
                            [rows as i64, (past + width) as i64],
                            mask.clone(),
                        ))
                        .map_err(|e| failed("a tensor", e))?;
                        feed.push((name.clone(), t.into_dyn()));
                        continue;
                    }
                    Input::TypeIds => vec![0i64; rows * width],
                    Input::Positions => (0..rows)
                        .flat_map(|_| past as i64..(past + width) as i64)
                        .collect(),
                    Input::Past {
                        shape: declared,
                        fp16,
                    } => {
                        // The batch, then the declared sizes, with no past tokens.
                        let dims: Vec<i64> = declared
                            .iter()
                            .enumerate()
                            .map(|(k, d)| match (k, *d) {
                                (0, _) => rows as i64,
                                (_, d) if d < 0 => past as i64,
                                (_, d) => d,
                            })
                            .collect();
                        let n = usize::try_from(dims.iter().product::<i64>()).unwrap_or(0);
                        let t = if *fp16 {
                            Tensor::<half::f16>::from_array((dims, vec![half::f16::ZERO; n]))
                                .map_err(|e| failed("a tensor", e))?
                                .into_dyn()
                        } else {
                            Tensor::<f32>::from_array((dims, vec![0f32; n]))
                                .map_err(|e| failed("a tensor", e))?
                                .into_dyn()
                        };
                        feed.push((name.clone(), t));
                        continue;
                    }
                };
                let t = Tensor::from_array((shape, values)).map_err(|e| failed("a tensor", e))?;
                feed.push((name.clone(), t.into_dyn()));
            }
            let outputs = self
                .session
                .run(feed)
                .map_err(|e| failed("the model did not run", e))?;
            let value = outputs
                .get(self.spec.output)
                .ok_or_else(|| LocalModelsError::Embed {
                    why: format!(
                        "the model has no output {}; it has {}",
                        self.spec.output,
                        outputs.keys().collect::<Vec<_>>().join(", ")
                    ),
                })?;
            // An fp16 graph may answer in fp16.
            let (dims, states): (Vec<i64>, Vec<f32>) = match value.try_extract_tensor::<f32>() {
                Ok((d, s)) => (d.to_vec(), s.to_vec()),
                Err(_) => {
                    let (d, s) = value
                        .try_extract_tensor::<half::f16>()
                        .map_err(|e| failed("the model's output", e))?;
                    (d.to_vec(), s.iter().map(|x| x.to_f32()).collect())
                }
            };
            if dims.len() != 3 || dims[0] as usize != rows || dims[1] as usize != width {
                return Err(LocalModelsError::Embed {
                    why: format!("the output has shape {dims:?}, not [texts, tokens, hidden]"),
                });
            }
            let hidden = dims[2] as usize;
            for (r, &i) in batch.iter().enumerate() {
                let row_mask = &mask[r * (past + width) + past..(r + 1) * (past + width)];
                let row = &states[r * width * hidden..(r + 1) * width * hidden];
                out[i] = finish(
                    pool(row, row_mask, hidden, self.spec.pooling),
                    self.spec.dimensions,
                )?;
            }
        }
        Ok(out)
    }
}

/// Makes the links a model's graph is loaded through ([`link_external_data`]) without hashing anything:
/// the app makes them before the model worker loads the model, since the worker writes nothing (S017).
pub fn link_files(manifest: &ModelManifest, models: &Path) -> Result<(), LocalModelsError> {
    let spec = manifest.embed.ok_or_else(|| LocalModelsError::Embed {
        why: format!("{} is not an embedding model", manifest.name),
    })?;
    let graph = manifest
        .files
        .iter()
        .find(|f| f.path == spec.graph)
        .ok_or_else(|| LocalModelsError::Embed {
            why: format!("{} is not among the model's files", spec.graph),
        })?;
    // The same path `load` links from, so the worker finds each link already right.
    link_external_data(manifest, models, &models.join(graph.sha256)).map(|_| ())
}

/// The graph's external weights under the name the graph records (`<graph name>_data`), linked from
/// the hash-named file beside it, so the runtime finds them; the graph is linked under its own name
/// too. Both links live in a folder for the model, under `models`.
fn link_external_data(
    manifest: &ModelManifest,
    models: &Path,
    graph: &Path,
) -> Result<std::path::PathBuf, LocalModelsError> {
    let spec = manifest.embed.expect("an embedding model");
    let dir = models.join(manifest.id);
    std::fs::create_dir_all(&dir).map_err(|e| failed("the model's folder", e))?;
    let name = Path::new(spec.graph)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let linked_graph = dir.join(&name);
    for (from, to) in manifest
        .files
        .iter()
        .filter(|f| f.path.starts_with(spec.graph))
        .map(|f| {
            let file = Path::new(f.path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            // Absolute, so the link resolves from the model's folder whatever the current directory.
            let from = models.join(f.sha256);
            (std::path::absolute(&from).unwrap_or(from), dir.join(file))
        })
        .chain(std::iter::once((graph.to_path_buf(), linked_graph.clone())))
    {
        if std::fs::read_link(&to).ok().as_deref() != Some(from.as_path()) {
            let _ = std::fs::remove_file(&to);
            std::os::unix::fs::symlink(&from, &to).map_err(|e| failed("the model's folder", e))?;
        }
    }
    Ok(linked_graph)
}

/// ONNX Runtime's one environment, made the first time a model loads and kept for the process: the
/// runtime refuses a second, so every model after the first shares it.
fn environment() -> Result<ort::environment::Environment, LocalModelsError> {
    static ENV: std::sync::Mutex<Option<ort::environment::Environment>> =
        std::sync::Mutex::new(None);
    let mut env = ENV.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(e) = env.as_ref() {
        return Ok(e.clone());
    }
    let made = ort::init()
        .build()
        .map_err(|e| failed("the runtime did not start", e))?;
    *env = Some(made.clone());
    Ok(made)
}

/// One text's token states, `hidden` wide, pooled to one vector.
pub fn pool(states: &[f32], mask: &[i64], hidden: usize, pooling: Pooling) -> Vec<f32> {
    let attended: Vec<usize> = mask
        .iter()
        .enumerate()
        .filter(|(_, m)| **m != 0)
        .map(|(i, _)| i)
        .collect();
    match pooling {
        Pooling::Last => {
            let at = attended.last().copied().unwrap_or(0);
            states[at * hidden..(at + 1) * hidden].to_vec()
        }
        Pooling::Mean => {
            let mut sum = vec![0f32; hidden];
            for &t in &attended {
                for (s, v) in sum.iter_mut().zip(&states[t * hidden..(t + 1) * hidden]) {
                    *s += v;
                }
            }
            let n = attended.len().max(1) as f32;
            sum.iter().map(|s| s / n).collect()
        }
    }
}

/// Cut to the dimensions wanted (Matryoshka), then to unit length.
pub fn finish(mut v: Vec<f32>, dimensions: usize) -> Result<Vec<f32>, LocalModelsError> {
    if v.len() < dimensions {
        return Err(LocalModelsError::Embed {
            why: format!(
                "the model gives {} dimensions, fewer than the {dimensions} wanted",
                v.len()
            ),
        });
    }
    v.truncate(dimensions);
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm > 0.0 {
        for x in &mut v {
            *x /= norm;
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests;
