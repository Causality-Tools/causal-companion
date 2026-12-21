//! The model-host port: the Ollama client, the host pool and measured abilities. The only crate that
//! talks to a model host, and only through the egress gateway ([`cc_egress::Gateway`]): it opens no
//! socket itself.
//!
//! The client uses Ollama's own API (`/api/version`, `/api/tags`, `/api/show`, `/api/ps`,
//! `/api/chat`), never its OpenAI-compatible one. Every chat call sets `options.num_ctx`.
//!
//! Specified on the Causal Companion wiki: Architecture.md, Models-and-Hosts.md.

mod cache;
mod client;
mod decision_roles;
mod decisions;
mod error;
mod hosts;
mod lanes;
mod offsets;
mod openai;
pub mod paths;
mod pool;
mod probe;
mod pull;
mod purpose;
pub mod schema;
mod seen;
mod state;
mod systemone;
pub mod trace;

pub use cache::{
    CACHE_VERSION, CacheCounts, CacheMoved, CacheSize, DEFAULT_LIFE_DAYS, EMBEDDING_ROLE, Embedded,
    LIFE_SETTING, MAX_LIFE_DAYS, MEASURE_ROLE, MIGRATIONS as CACHE_MIGRATIONS, Miss, MissNote,
    ResponseCache, SHARED_FILE, SYSTEM_ONE_ROLE, miss_words,
};
pub use client::{HostKind, ModelClient};
pub use decision_roles::{
    DecisionCapability, DecisionRole, DecisionRoute, Held, ListedModel, Served, listed,
    listed_models, listed_words, must_be_listed, route_decision,
};
pub use decisions::{
    Ask, Capability, Decided, Line, MockDecisions, Outcome, Provenance, ReplayDecisions, Resolved,
    not_trusted, outcomes, request as decision_request,
};
pub use error::ModelsError;
pub use hosts::{
    HostCheck, HostView, Hosts, MIGRATIONS, ModelView, effective_effort, host_id_for,
    plain_http_risk, plain_http_risk_resolved, runtime_words,
};
pub use lanes::{DECISIONS_AT_ONCE, HostQueue, JAMMED_AFTER, Jammed, Lane, PERSON_RUN_MOST, Slot};
pub use offsets::{Placed, Unit, place as place_span, slice as slice_chars};
pub use openai::{DecisionService, OpenAiClient, ServedModel};
pub use pool::{
    Abilities, Effort, MIN_READING_CONTEXT, Pool, Role, Sensitivity, Writing, is_remote_model,
};
pub use probe::{Measure, Probe, probe, probe_telling};
pub use pull::{
    OLLAMA_REGISTRY, PullOffer, licence_limits, licence_name, pull_offer, pull_offer_as,
};
pub use purpose::{Answered, ChatPurpose, Tier, Traced};
pub use state::HostState;
pub use systemone::{
    Answer, Answers, BUSY_RETRIES, DecisionModel, DecisionSpent, MAX_QUESTIONS, OllamaSystemOne,
    Protocol, Question, Reuse, SERVICE_AT_ONCE, SUM_TOLERANCE, Span, checked as checked_answers,
    confidence,
};

use cc_egress::{
    EgressError, Gateway, HostPort, Method, OutboundRequest, OutboundResponse, Purpose,
    StreamingResponse,
};
use futures_util::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

/// The oldest Ollama the app works with: `think` arrived in 0.9.0 (`format` schemas in 0.5.0).
pub const MIN_OLLAMA_VERSION: &str = "0.9.0";
/// How long a host keeps a model loaded after a call, unless set otherwise.
pub const DEFAULT_KEEP_ALIVE: &str = "15m";
/// The longest a call for the host's details may take.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether a server's reason for ending a reply says it ended before the reply was whole, as a
/// Stop of all its work (`abort`), a fault, a filter or a model unloaded mid-answer end it: such a
/// reply is a failure, never an answer to keep. A reply cut at its cap is [`ModelsError::ReplyCut`].
pub(crate) fn ended_early(reason: &str) -> bool {
    matches!(
        reason,
        "abort" | "error" | "cancelled" | "canceled" | "content_filter" | "unload"
    )
}

/// How long the words of a refusal are waited for once its status has come: a host that sends the
/// status and then nothing is refused by its status alone, never waited on.
#[cfg(not(test))]
const REFUSAL_WORDS_WITHIN: Duration = Duration::from_secs(10);
/// A test's host that never sends them is not waited on for long.
#[cfg(test)]
const REFUSAL_WORDS_WITHIN: Duration = Duration::from_millis(300);

/// The words of a streamed reply that refused, or none when they do not come in time.
pub(crate) async fn refusal_body(resp: StreamingResponse) -> Result<cc_egress::Bytes, EgressError> {
    tokio::time::timeout(REFUSAL_WORDS_WITHIN, resp.collect())
        .await
        .unwrap_or_else(|_| Ok(cc_egress::Bytes::new()))
}
/// The longest a decision request may take (S375, `assumption` until it is measured): a request of
/// many questions waits its turn on a service that answers one at a time.
pub const DECISION_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest a chat may go without sending anything; it covers loading a large model cold.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Whether an Ollama version is at least `needed` (`0.34.0` against `0.9.0`; suffixes ignored).
pub fn version_at_least(found: &str, needed: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.trim_start_matches('v')
            .split(['.', '-', '+'])
            .take(3)
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    parts(found) >= parts(needed)
}

/// A structured answer that fits its schema.
#[derive(Debug, Clone, PartialEq)]
pub struct StructuredReply {
    pub value: Value,
    pub reply: ChatReply,
    /// The first answer did not fit, and the retry did.
    pub retried: bool,
}

/// A model host the person added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostConfig {
    /// A short stable id, such as `spark-2`.
    pub id: String,
    /// Where it answers, such as `http://localhost:11434` or a host on the private network.
    pub base_url: String,
    /// The person marked it as allowed to read Private material.
    pub trusted_for_private: bool,
    /// The server's API key, when it was started with one (S133). Never serialised.
    #[serde(skip)]
    pub api_key: Option<ApiKey>,
}

/// A host's API key, for an SGLang or vLLM server started with `--api-key` (S133). It is sent only
/// to its own host, as `Authorization: Bearer`, and kept in the encrypted person file; it is never
/// shown, logged, serialised or printed, so its `Debug` says only that it is hidden.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(pub(crate) String);

impl ApiKey {
    /// A pasted key. Spaces and line breaks around it are dropped; an empty key, or one holding a
    /// space, a line break or anything but printable ASCII, is refused before it is saved.
    pub fn parse(pasted: &str) -> Result<Self, ModelsError> {
        let key = pasted.trim();
        if key.is_empty() || key.len() > 4096 || !key.chars().all(|c| c.is_ascii_graphic()) {
            return Err(ModelsError::ApiKeyUnusable);
        }
        Ok(Self(key.to_string()))
    }

    /// The key itself, for the person file only.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    /// The request with this key's `Authorization` header added.
    pub(crate) fn authorise(key: Option<&Self>, mut out: OutboundRequest) -> OutboundRequest {
        if let Some(k) = key {
            out.headers
                .push(("authorization".into(), format!("Bearer {}", k.0)));
        }
        out
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ApiKey(hidden)")
    }
}

/// A host's address as the app keeps it: trimmed, without a trailing slash, and without the `/v1`
/// an OpenAI-compatible server's address is often given with, since the clients add their paths.
/// An address given without its scheme, such as a tailnet name and port (`gpu-box:11434`), is
/// taken as plain HTTP (`http://gpu-box:11434`); the name is kept, never its address, so it is
/// looked up again on every connection.
pub fn normalise_base_url(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix("/v1").unwrap_or(url).trim_end_matches('/');
    if url.contains("://") {
        url.to_string()
    } else {
        format!("http://{url}")
    }
}

/// A host whose name no lookup found, named as the person gave it.
pub(crate) fn not_found(base: &str) -> ModelsError {
    let name = HostPort::from_url(base).map_or_else(|_| base.to_string(), |hp| hp.host);
    ModelsError::HostNotFound { name }
}

/// A 401 in the person's words: the server needs a key it was not given, or refused the one it was.
pub(crate) fn key_refusal(host: &HostConfig, address: &str) -> ModelsError {
    let (id, address) = (host.id.clone(), address.to_string());
    match host.api_key {
        None => ModelsError::NeedsApiKey { host: id, address },
        Some(_) => ModelsError::ApiKeyRefused { host: id, address },
    }
}

/// A host not answering at `address`, the network's words kept as `detail` where there are any.
pub(crate) fn not_answering(
    host: &HostConfig,
    address: &str,
    detail: Option<String>,
) -> ModelsError {
    ModelsError::HostUnreachable {
        host: host.id.clone(),
        address: address.to_string(),
        last_answered: seen::ago(&host.id),
        detail,
    }
}

impl HostConfig {
    /// The exact `host:port` the egress gateway allows for this host.
    pub fn host_port(&self) -> Result<HostPort, ModelsError> {
        Ok(HostPort::from_url(&self.base_url)?)
    }
}

/// Who said a chat message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Speaker {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Speaker,
    pub content: String,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Speaker::User,
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: Speaker::Assistant,
            content: content.into(),
        }
    }
}

/// One chat call.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatRequest {
    /// Why the chat model is called (S398): every request names one, for the trace.
    pub purpose: ChatPurpose,
    pub model: String,
    /// Sent as the first message when set.
    pub system: Option<String>,
    pub messages: Vec<ChatMessage>,
    /// A JSON Schema the answer must keep to (Ollama's `format`).
    pub format: Option<Value>,
    pub think: bool,
    /// The context size, always set: never Ollama's default. Zero is refused.
    pub num_ctx: u32,
    /// The most this call's reply may run to, when its answer is short by nature (S242): a check of one
    /// fact. Past it, the reply is cut and the call fails as cut, so one call that runs on holds up
    /// nothing. None leaves the cap to the context.
    pub max_reply: Option<u32>,
}

/// The most a reply may run to, thinking included, in tokens (S140, an `assumption`): on the sales
/// folder's trial, qwen3.8-flash-next at medium effort wrote at most 4,451 tokens in a normal call (two
/// profiled asks, 19 calls), while three asks in five once ran on without end, past 8,000. A reply cut
/// at the cap is asked once more without thinking.
pub const MAX_REPLY_TOKENS: u32 = 8_192;

/// The least room a reply is given, whatever its prompt.
pub const MIN_REPLY_TOKENS: u32 = 1_024;

impl ChatRequest {
    /// The cap on this call's reply, thinking included, in tokens (S140): what its context leaves after
    /// its prompt (at three characters a token, as prompts are sized), at most [`MAX_REPLY_TOKENS`] and
    /// at least [`MIN_REPLY_TOKENS`].
    pub fn reply_cap(&self) -> u32 {
        let chars = self.system.as_ref().map_or(0, |s| s.chars().count())
            + self
                .messages
                .iter()
                .map(|m| m.content.chars().count())
                .sum::<usize>()
            + self
                .format
                .as_ref()
                .map_or(0, |f| f.to_string().chars().count());
        let prompt = u32::try_from(chars / 3).unwrap_or(u32::MAX);
        let fits = self
            .num_ctx
            .saturating_sub(prompt)
            .clamp(MIN_REPLY_TOKENS, MAX_REPLY_TOKENS);
        self.max_reply.map_or(fits, |most| fits.min(most.max(1)))
    }

    /// The `/api/chat` body.
    pub fn body(&self) -> Value {
        let mut messages = Vec::new();
        if let Some(s) = &self.system {
            messages.push(json!({"role": "system", "content": s}));
        }
        for m in &self.messages {
            messages.push(json!(m));
        }
        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "stream": true,
            "think": self.think,
            "options": {"num_ctx": self.num_ctx, "num_predict": self.reply_cap()},
        });
        if let Some(f) = &self.format {
            body["format"] = f.clone();
        }
        body
    }
}

/// What one call cost.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub tokens_in: u32,
    pub tokens_out: u32,
    pub total_ms: u64,
    pub load_ms: u64,
    /// The reply came from the response cache: no call was made, and the tokens are those the call
    /// spent when it was made (S153).
    #[serde(default)]
    pub cached: bool,
    /// The time to the reply's first token, thinking included, where it is known (S326): by this
    /// computer's clock on an OpenAI-compatible server, by the server's own count of loading and
    /// reading the prompt on Ollama. With `total_ms` it tells a slow host from a long reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_ms: Option<u64>,
}

/// One piece of a streamed chat answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatFrame {
    Thinking(String),
    Token(String),
    /// The last frame: the whole answer text and what it cost.
    Done {
        text: String,
        usage: Usage,
    },
}

/// A whole chat answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatReply {
    pub text: String,
    pub thinking: String,
    pub usage: Usage,
}

/// A streamed chat answer: a [`Stream`] of [`ChatFrame`]s ending with [`ChatFrame::Done`].
pub struct ChatStream {
    inner: Pin<Box<dyn Stream<Item = Result<ChatFrame, ModelsError>> + Send>>,
}

impl ChatStream {
    /// A stream that replays a stored reply: its thinking, its text in one piece, then `Done` marked
    /// as answered from the cache.
    pub(crate) fn replay(reply: ChatReply) -> Self {
        let mut frames = Vec::new();
        if !reply.thinking.is_empty() {
            frames.push(Ok(ChatFrame::Thinking(reply.thinking)));
        }
        if !reply.text.is_empty() {
            frames.push(Ok(ChatFrame::Token(reply.text.clone())));
        }
        frames.push(Ok(ChatFrame::Done {
            text: reply.text,
            usage: Usage {
                total_ms: 0,
                load_ms: 0,
                cached: true,
                ..reply.usage
            },
        }));
        Self {
            inner: Box::pin(futures_util::stream::iter(frames)),
        }
    }

    /// The same stream, handing its reply to `keep` when it reaches `Done`: a stream that fails, or
    /// is dropped before its end, hands nothing.
    pub(crate) fn keeping(self, keep: impl FnOnce(&ChatReply) + Send + 'static) -> Self {
        let mut thinking = String::new();
        let mut keep = Some(keep);
        Self {
            inner: Box::pin(self.inner.map(move |frame| {
                match &frame {
                    Ok(ChatFrame::Thinking(t)) => thinking.push_str(t),
                    Ok(ChatFrame::Done { text, usage }) => {
                        if let Some(keep) = keep.take() {
                            keep(&ChatReply {
                                text: text.clone(),
                                thinking: std::mem::take(&mut thinking),
                                usage: usage.clone(),
                            });
                        }
                    }
                    _ => {}
                }
                frame
            })),
        }
    }

    /// Reads the stream to its end.
    pub async fn reply(mut self) -> Result<ChatReply, ModelsError> {
        let mut reply = ChatReply::default();
        while let Some(frame) = self.inner.next().await {
            match frame? {
                ChatFrame::Thinking(t) => reply.thinking.push_str(&t),
                ChatFrame::Token(_) => {}
                ChatFrame::Done { text, usage } => {
                    reply.text = text;
                    reply.usage = usage;
                }
            }
        }
        Ok(reply)
    }
}

impl Stream for ChatStream {
    type Item = Result<ChatFrame, ModelsError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.get_mut().inner.as_mut().poll_next(cx)
    }
}

/// A model on a host (`/api/tags`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub details: ModelFamily,
}

/// The family, size and quantisation Ollama reports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFamily {
    #[serde(default)]
    pub family: String,
    #[serde(default)]
    pub parameter_size: String,
    #[serde(default)]
    pub quantization_level: String,
}

/// A model's details (`/api/show`): what its host declares, before it is measured.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDetails {
    pub context_length: Option<u32>,
    pub capabilities: Vec<String>,
    pub family: ModelFamily,
    pub license: Option<String>,
    /// The engine under the runtime, where the host says (`details.runner`, such as "mlx").
    pub runner: Option<String>,
}

/// A model loaded on a host now (`/api/ps`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadedModel {
    pub name: String,
    #[serde(default)]
    pub size_vram: u64,
    #[serde(default)]
    pub context_length: Option<u32>,
}

/// Ollama's own API on one host, through the egress gateway.
#[derive(Clone)]
pub struct OllamaClient {
    gateway: Gateway,
    host: HostConfig,
    base: String,
    project: Option<String>,
    keep_alive: String,
    idle: Duration,
    caching: cache::Caching,
}

impl OllamaClient {
    pub fn new(gateway: Gateway, host: HostConfig) -> Self {
        let base = host.base_url.trim_end_matches('/').to_string();
        Self {
            gateway,
            host,
            base,
            project: None,
            keep_alive: DEFAULT_KEEP_ALIVE.to_string(),
            idle: IDLE_TIMEOUT,
            caching: cache::Caching::default(),
        }
    }

    /// How this client's calls are cached.
    pub(crate) fn caching(&self) -> &cache::Caching {
        &self.caching
    }

    pub(crate) fn caching_mut(&mut self) -> &mut cache::Caching {
        &mut self.caching
    }

    /// The project its calls are made for, if any.
    pub(crate) fn project(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// The `/api/chat` body this client sends for `req`, less what does not change the reply.
    pub(crate) fn sent_body(req: &ChatRequest) -> Value {
        req.body()
    }

    /// How long the host keeps the model loaded after each chat (Ollama's `keep_alive`, such as
    /// `15m`, or `0` to unload at once).
    pub fn with_keep_alive(mut self, keep_alive: impl Into<String>) -> Self {
        self.keep_alive = keep_alive.into();
        self
    }

    /// The longest a chat may go without sending anything.
    pub fn with_idle_timeout(mut self, idle: Duration) -> Self {
        self.idle = idle;
        self
    }

    /// The version, refused when it is not Ollama or older than [`MIN_OLLAMA_VERSION`].
    pub async fn check_version(&self) -> Result<String, ModelsError> {
        let found = self.version().await?;
        if version_at_least(&found, MIN_OLLAMA_VERSION) {
            Ok(found)
        } else {
            Err(ModelsError::VersionTooOld {
                host: self.host.id.clone(),
                found,
                needed: MIN_OLLAMA_VERSION.to_string(),
            })
        }
    }

    /// A chat whose answer must fit `schema` (sent as `format`). An answer that is not JSON or
    /// does not fit is retried once with the validator's words; a second miss fails.
    pub async fn chat_json(
        &self,
        req: &ChatRequest,
        schema: &Value,
    ) -> Result<StructuredReply, ModelsError> {
        self.chat_json_fitting(req, schema, &fits_as_is).await
    }

    /// [`OllamaClient::chat_json`] with a further check on an answer that fits the schema: what
    /// `fits` finds wrong is told to the model on its one retry, as the validator's words are.
    pub async fn chat_json_fitting(
        &self,
        req: &ChatRequest,
        schema: &Value,
        fits: Fits<'_>,
    ) -> Result<StructuredReply, ModelsError> {
        structured(req, schema, fits, async |r: &ChatRequest| {
            self.chat_reply(r).await
        })
        .await
    }

    /// The same client, recording its calls against a project in the outbound log.
    pub fn for_project(mut self, project: Option<String>) -> Self {
        self.project = project;
        self
    }

    pub fn host(&self) -> &HostConfig {
        &self.host
    }

    /// Ollama's version; anything that does not answer as Ollama is refused.
    pub async fn version(&self) -> Result<String, ModelsError> {
        let resp = self.call(Method::Get, "/api/version", None).await?;
        let v: Value = serde_json::from_slice(&resp.body).map_err(|_| self.not_ollama())?;
        v["version"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| self.not_ollama())
    }

    /// The models on the host.
    pub async fn tags(&self) -> Result<Vec<ModelInfo>, ModelsError> {
        #[derive(Deserialize)]
        struct Tags {
            #[serde(default)]
            models: Vec<ModelInfo>,
        }
        let resp = self.call(Method::Get, "/api/tags", None).await?;
        let t: Tags = self.parse(&resp.body)?;
        Ok(t.models)
    }

    /// The models loaded now.
    pub async fn ps(&self) -> Result<Vec<LoadedModel>, ModelsError> {
        #[derive(Deserialize)]
        struct Ps {
            #[serde(default)]
            models: Vec<LoadedModel>,
        }
        let resp = self.call(Method::Get, "/api/ps", None).await?;
        let p: Ps = self.parse(&resp.body)?;
        Ok(p.models)
    }

    /// A model's details.
    pub async fn show(&self, model: &str) -> Result<ModelDetails, ModelsError> {
        let resp = self
            .call(Method::Post, "/api/show", Some(json!({ "model": model })))
            .await
            .map_err(|e| self.missing_model(e, model))?;
        let v: Value = self.parse(&resp.body)?;
        let info = &v["model_info"];
        let arch = info["general.architecture"].as_str().unwrap_or("");
        let context_length = info[format!("{arch}.context_length")]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok());
        Ok(ModelDetails {
            context_length,
            capabilities: v["capabilities"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c.as_str().map(str::to_string))
                .collect(),
            family: serde_json::from_value(v["details"].clone()).unwrap_or_default(),
            license: v["license"].as_str().map(str::to_string),
            runner: v["details"]["runner"].as_str().map(str::to_string),
        })
    }

    /// A streamed chat call. Refused before sending when `num_ctx` is zero or the model is
    /// served remotely.
    pub async fn chat(&self, req: &ChatRequest) -> Result<ChatStream, ModelsError> {
        if req.num_ctx == 0 {
            return Err(ModelsError::NoContextSet {
                model: req.model.clone(),
            });
        }
        if is_remote_model(&req.model) {
            return Err(ModelsError::RemoteModelRefused {
                model: req.model.clone(),
            });
        }
        let mut body = req.body();
        body["keep_alive"] = json!(self.keep_alive);
        let resp = self.open_stream(&body, &req.model).await?;
        Ok(ChatStream {
            inner: Box::pin(frames(resp, body, req.model.clone(), self.clone())),
        })
    }

    /// Sends a request to this host as a stream, with its key and project, whatever its status (S015).
    async fn stream_request(&self, out: OutboundRequest) -> Result<StreamingResponse, ModelsError> {
        let out = out
            .for_project(self.project.clone())
            .carrying_private(self.caching.private);
        let out = ApiKey::authorise(self.host.api_key.as_ref(), out);
        let resp = self.gateway.stream(out).await.map_err(|e| self.egress(e))?;
        seen::answered(&self.host.id);
        Ok(resp)
    }

    /// Opens one `/api/chat` stream, sent once; a status other than success is the host's refusal. A
    /// host that takes the chat and closes or resets the connection before any reply, as a proxy whose
    /// model server is down does, is not answering, as one that refuses the connection is: it is not
    /// sent the chat again, since it may have it and be running it.
    async fn open_stream(
        &self,
        body: &Value,
        model: &str,
    ) -> Result<StreamingResponse, ModelsError> {
        let out = OutboundRequest::post_json(self.url("/api/chat"), Purpose::ModelCall, body)
            .for_project(self.project.clone())
            .carrying_private(self.caching.private);
        let out = ApiKey::authorise(self.host.api_key.as_ref(), out);
        let resp = tokio::time::timeout(self.idle, self.gateway.stream(out))
            .await
            .map_err(|_| self.timed_out(self.idle))?
            .map_err(|e| match e {
                EgressError::Transfer {
                    unanswered: true,
                    detail,
                    ..
                } => not_answering(&self.host, &self.base, Some(detail)),
                e => self.egress(e),
            })?;
        seen::answered(&self.host.id);
        if !resp.is_success() {
            let status = resp.status;
            let body = refusal_body(resp).await.map_err(|e| self.egress(e))?;
            return Err(self.missing_model(self.refused(status, &body), model));
        }
        Ok(resp)
    }

    /// Reads a whole chat answer.
    pub async fn chat_reply(&self, req: &ChatRequest) -> Result<ChatReply, ModelsError> {
        self.chat(req).await?.reply().await
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<OutboundResponse, ModelsError> {
        self.call_within(CALL_TIMEOUT, method, path, body).await
    }

    async fn call_within(
        &self,
        limit: Duration,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<OutboundResponse, ModelsError> {
        let out = match body {
            Some(b) => OutboundRequest::post_json(self.url(path), Purpose::ModelCall, &b),
            None => OutboundRequest::get(self.url(path), Purpose::ModelCall),
        };
        let out = OutboundRequest { method, ..out }
            .for_project(self.project.clone())
            .carrying_private(self.caching.private);
        let out = ApiKey::authorise(self.host.api_key.as_ref(), out);
        let resp = tokio::time::timeout(limit, self.gateway.send(out))
            .await
            .map_err(|_| self.timed_out(limit))?
            .map_err(|e| self.egress(e))?;
        seen::answered(&self.host.id);
        if resp.is_success() {
            Ok(resp)
        } else {
            Err(self.refused(resp.status, &resp.body))
        }
    }

    fn parse<T: serde::de::DeserializeOwned>(&self, body: &[u8]) -> Result<T, ModelsError> {
        serde_json::from_slice(body).map_err(|e| ModelsError::BadAnswer {
            host: self.host.id.clone(),
            detail: e.to_string(),
        })
    }

    fn egress(&self, e: EgressError) -> ModelsError {
        match e {
            EgressError::Unreachable { detail, .. } => {
                not_answering(&self.host, &self.base, Some(detail))
            }
            EgressError::TimedOut { .. } => not_answering(&self.host, &self.base, None),
            EgressError::NotFound { .. } => not_found(&self.base),
            other => ModelsError::Egress(other),
        }
    }

    fn timed_out(&self, after: Duration) -> ModelsError {
        ModelsError::TimedOut {
            host: self.host.id.clone(),
            secs: after.as_secs(),
        }
    }

    /// Sends a raw call through the gateway with this client's project, for the probe.
    pub(crate) async fn post(&self, path: &str, body: Value) -> Result<Value, ModelsError> {
        let resp = tokio::time::timeout(self.idle, self.call(Method::Post, path, Some(body)))
            .await
            .map_err(|_| self.timed_out(self.idle))??;
        self.parse(&resp.body)
    }

    /// A decision request, answered whole within `limit` (S375).
    pub(crate) async fn post_within(
        &self,
        limit: Duration,
        path: &str,
        body: Value,
    ) -> Result<Value, ModelsError> {
        let resp = self
            .call_within(limit, Method::Post, path, Some(body))
            .await?;
        self.parse(&resp.body)
    }

    fn not_ollama(&self) -> ModelsError {
        ModelsError::NotOllama {
            address: self.base.clone(),
        }
    }

    fn refused(&self, status: u16, body: &[u8]) -> ModelsError {
        if status == 401 {
            return key_refusal(&self.host, &self.base);
        }
        let said = serde_json::from_slice::<Value>(body)
            .ok()
            .and_then(|v| v["error"].as_str().map(str::to_string))
            .unwrap_or_else(|| String::from_utf8_lossy(body).chars().take(200).collect());
        ModelsError::HostRefused {
            host: self.host.id.clone(),
            status,
            said,
        }
    }

    /// Ollama answers 404 "model … not found" for a model it does not hold, and "model requires more
    /// system memory (24.3 GiB) than is available (12.1 GiB)" for one it cannot load.
    fn missing_model(&self, e: ModelsError, model: &str) -> ModelsError {
        match &e {
            ModelsError::HostRefused {
                status: 404, said, ..
            } if said.contains("not found") => ModelsError::ModelMissing {
                model: model.to_string(),
                host: self.host.id.clone(),
                role: None,
            },
            ModelsError::HostRefused { said, .. } => match memory_sizes(said) {
                Some((needs, free)) => ModelsError::TooBigForMemory {
                    model: model.to_string(),
                    host: self.host.id.clone(),
                    needs,
                    free,
                },
                None => e,
            },
            _ => e,
        }
    }
}

/// The two sizes in Ollama's "model requires more system memory (24.3 GiB) than is available (12.1 GiB)".
fn memory_sizes(said: &str) -> Option<(String, String)> {
    let rest = &said[said.find("requires more system memory")?..];
    let inside = |s: &str| -> Option<(String, usize)> {
        let open = s.find('(')?;
        let close = open + s[open..].find(')')?;
        Some((s[open + 1..close].trim().to_string(), close + 1))
    };
    let (needs, after) = inside(rest)?;
    let (free, _) = inside(&rest[after..])?;
    Some((needs, free))
}

/// A further check on a structured answer that fits its schema, for what a schema cannot say: what
/// is wrong with the answer, in plain words ready to send to the model; empty when it will do.
pub type Fits<'a> = &'a (dyn Fn(&Value) -> Vec<String> + Sync);

/// The check that finds nothing wrong: the schema alone decides.
pub(crate) fn fits_as_is(_: &Value) -> Vec<String> {
    Vec::new()
}

/// A chat whose answer must fit `schema`, whichever server answers: the schema goes with the request,
/// an answer that is not JSON, does not fit or does not pass `fits` is asked again once with the
/// validator's words, and a second miss fails.
pub(crate) async fn structured(
    req: &ChatRequest,
    schema: &Value,
    fits: Fits<'_>,
    chat: impl AsyncFn(&ChatRequest) -> Result<ChatReply, ModelsError>,
) -> Result<StructuredReply, ModelsError> {
    let mut req = ChatRequest {
        format: Some(schema.clone()),
        ..req.clone()
    };
    let mut retried = false;
    loop {
        let reply = chat(&req).await?;
        let problems = match serde_json::from_str::<Value>(reply.text.trim()) {
            Ok(value) => {
                let mut p = schema::check(&value, schema);
                if p.is_empty() {
                    p = fits(&value);
                }
                if p.is_empty() {
                    return Ok(StructuredReply {
                        value,
                        reply,
                        retried,
                    });
                }
                p.join("; ")
            }
            Err(e) => format!("the answer is not JSON ({e})"),
        };
        if retried {
            return Err(ModelsError::MalformedAnswer {
                model: req.model.clone(),
                problems,
            });
        }
        retried = true;
        req.messages.push(ChatMessage::assistant(reply.text));
        req.messages.push(ChatMessage::user(format!(
            "Your answer did not fit the required JSON Schema: {problems}. \
             Answer again with JSON only, fitting the schema exactly."
        )));
    }
}

/// One NDJSON frame from `/api/chat`.
#[derive(Deserialize)]
struct Frame {
    #[serde(default)]
    message: Option<FrameMessage>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    prompt_eval_count: u32,
    #[serde(default)]
    eval_count: u32,
    #[serde(default)]
    total_duration: u64,
    #[serde(default)]
    load_duration: u64,
    #[serde(default)]
    prompt_eval_duration: u64,
    /// Why the answer ended: "length" when it reached `num_predict`.
    #[serde(default)]
    done_reason: Option<String>,
}

#[derive(Deserialize)]
struct FrameMessage {
    #[serde(default)]
    content: String,
    #[serde(default)]
    thinking: Option<String>,
}

struct Parse {
    body: StreamingResponse,
    host: String,
    model: String,
    client: OllamaClient,
    /// The request, sent again once if the answer fails part way.
    request: Value,
    retried: bool,
    buf: Vec<u8>,
    text: String,
    pending: VecDeque<ChatFrame>,
    done: bool,
    ended: bool,
}

impl Parse {
    /// A failed answer (an error inside the stream, a stream that ends unfinished, a reply cut at its
    /// cap while thinking, or a connection that breaks part way) is asked again once; anything else, or a second failure, is the error. The retry is the same
    /// request with thinking off: measured on Ollama 0.34 with qwen3.8, a thinking model that ends
    /// its thinking by starting a native tool call breaks the host's tool-call parser mid-stream
    /// (about one planner call in five), and never did with thinking off. Frames from the failed
    /// attempt may already have been seen; `Done` carries the answer that finished, whole.
    async fn retry_or(&mut self, e: ModelsError) -> Result<(), ModelsError> {
        let failed = matches!(
            e,
            ModelsError::FailedMidAnswer { .. }
                | ModelsError::StoppedMidStream { .. }
                | ModelsError::ReplyCut { .. }
                | ModelsError::Egress(EgressError::Transfer { .. })
        );
        // A reply cut at its cap with thinking off already would be cut the same way again.
        let cut_unthinking =
            matches!(e, ModelsError::ReplyCut { .. }) && self.request["think"] != true;
        if !failed || self.retried || cut_unthinking {
            return Err(e);
        }
        self.retried = true;
        if self.request["think"] == true {
            self.request["think"] = json!(false);
        }
        self.body = self.client.open_stream(&self.request, &self.model).await?;
        self.buf.clear();
        self.text.clear();
        self.pending.clear();
        Ok(())
    }

    fn bad(&self, detail: impl Into<String>) -> ModelsError {
        ModelsError::BadAnswer {
            host: self.host.clone(),
            detail: detail.into(),
        }
    }

    fn take_line(&mut self, line: &[u8]) -> Result<(), ModelsError> {
        if line.iter().all(u8::is_ascii_whitespace) {
            return Ok(());
        }
        let f: Frame = serde_json::from_slice(line).map_err(|e| self.bad(e.to_string()))?;
        if let Some(said) = f.error {
            return Err(ModelsError::FailedMidAnswer {
                host: self.host.clone(),
                model: self.model.clone(),
                said,
            });
        }
        if let Some(m) = f.message {
            if let Some(t) = m.thinking.filter(|t| !t.is_empty()) {
                self.pending.push_back(ChatFrame::Thinking(t));
            }
            if !m.content.is_empty() {
                self.text.push_str(&m.content);
                self.pending.push_back(ChatFrame::Token(m.content));
            }
        }
        if f.done {
            if let Some(why) = f.done_reason.as_deref().filter(|r| ended_early(r)) {
                return Err(ModelsError::FailedMidAnswer {
                    host: self.host.clone(),
                    model: self.model.clone(),
                    said: format!("the server ended the answer before it was whole ({why})"),
                });
            }
            if f.done_reason.as_deref() == Some("length") {
                return Err(ModelsError::ReplyCut {
                    host: self.host.clone(),
                    model: self.model.clone(),
                    cap: u32::try_from(
                        self.request["options"]["num_predict"].as_u64().unwrap_or(0),
                    )
                    .unwrap_or(u32::MAX),
                });
            }
            self.done = true;
            self.pending.push_back(ChatFrame::Done {
                text: std::mem::take(&mut self.text),
                usage: Usage {
                    tokens_in: f.prompt_eval_count,
                    tokens_out: f.eval_count,
                    total_ms: f.total_duration / 1_000_000,
                    load_ms: f.load_duration / 1_000_000,
                    cached: false,
                    first_ms: (f.prompt_eval_duration > 0)
                        .then(|| (f.load_duration + f.prompt_eval_duration) / 1_000_000),
                },
            });
        }
        Ok(())
    }
}

/// Turns the body's chunks into frames, across chunk boundaries.
fn frames(
    body: StreamingResponse,
    request: Value,
    model: String,
    client: OllamaClient,
) -> impl Stream<Item = Result<ChatFrame, ModelsError>> + Send {
    let state = Parse {
        body,
        host: client.host.id.clone(),
        model,
        client,
        request,
        retried: false,
        buf: Vec::new(),
        text: String::new(),
        pending: VecDeque::new(),
        done: false,
        ended: false,
    };
    futures_util::stream::unfold(state, |mut s| async move {
        loop {
            if let Some(f) = s.pending.pop_front() {
                return Some((Ok(f), s));
            }
            if s.done || s.ended {
                return None;
            }
            if let Some(i) = s.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = s.buf.drain(..=i).collect();
                if let Err(e) = s.take_line(&line)
                    && let Err(e) = s.retry_or(e).await
                {
                    s.ended = true;
                    return Some((Err(e), s));
                }
                continue;
            }
            let idle = s.client.idle;
            let Ok(next) = tokio::time::timeout(idle, s.body.next()).await else {
                s.ended = true;
                let err = s.client.timed_out(idle);
                return Some((Err(err), s));
            };
            match next {
                Some(Ok(chunk)) => s.buf.extend_from_slice(&chunk),
                Some(Err(e)) => {
                    let err = s.client.egress(e);
                    if let Err(e) = s.retry_or(err).await {
                        s.ended = true;
                        return Some((Err(e), s));
                    }
                }
                None => {
                    let rest = std::mem::take(&mut s.buf);
                    let finished = s.take_line(&rest).and_then(|()| {
                        if s.done {
                            Ok(())
                        } else {
                            Err(ModelsError::StoppedMidStream {
                                host: s.host.clone(),
                                model: s.model.clone(),
                            })
                        }
                    });
                    if let Err(e) = finished
                        && let Err(e) = s.retry_or(e).await
                    {
                        s.ended = true;
                        return Some((Err(e), s));
                    }
                }
            }
        }
    })
}

#[cfg(test)]
mod live;
#[cfg(test)]
mod tests;
