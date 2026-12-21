//! An OpenAI-compatible server's chat API on one host (SGLang, vLLM), through the egress gateway
//! (ADR 0064): `/v1/chat/completions` streamed as server-sent events, the step's JSON Schema in
//! `response_format`, thinking turned on or off through the chat template. Its frames are the Ollama
//! client's, so a caller reads one kind of stream whichever server answers.
//!
//! Both servers refuse a prompt longer than the context they were started with, with an error, where
//! Ollama would cut it: that refusal reaches the person as the host's words.

use crate::{
    ApiKey, CALL_TIMEOUT, ChatFrame, ChatReply, ChatRequest, ChatStream, Effort, HostConfig,
    IDLE_TIMEOUT, ModelsError, StructuredReply, Usage, is_remote_model, key_refusal, not_answering,
    structured,
};
use cc_egress::{
    EgressError, Gateway, Method, OutboundRequest, OutboundResponse, Purpose, StreamingResponse,
};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// A model an OpenAI-compatible server serves (`/v1/models`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServedModel {
    pub id: String,
    /// The context it was started with, where the server says (`max_model_len`).
    pub context_length: Option<u32>,
    /// What runs the model, where the server says (`meta.engine`: a decision server's "mlx").
    pub engine: Option<String>,
    /// The kinds of decision question it says it answers (`capabilities`: "choice", "noul",
    /// "score", "locate"): a decision service of its own, asked at `/v1/decisions` (S360). Empty
    /// for every other server.
    pub decides: Vec<String>,
}

/// What a decision service says of itself at `/health` (S360): the model it serves and the pinned
/// revision of it, and where it says, the precision it loaded at, what it reads and what runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionService {
    pub model: String,
    pub revision: String,
    /// The precision the weights were loaded at (`dtype`, such as "bfloat16").
    pub precision: Option<String>,
    /// The most tokens it reads (`max_length`).
    pub context_length: Option<u32>,
    /// What runs the model (`torch`: "torch 2.14.0").
    pub engine: Option<String>,
    /// How many requests it takes at once (`at_once`), where it says: one that reads those that
    /// wait together in one pass over its model.
    pub at_once: Option<usize>,
}

impl DecisionService {
    /// Read from a `/health` reply: none unless it names a model and its revision.
    fn read(body: &[u8]) -> Option<DecisionService> {
        let v: Value = serde_json::from_slice(body).ok()?;
        let text = |key: &str| {
            v[key]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        Some(DecisionService {
            model: text("model")?,
            revision: text("revision")?,
            precision: text("dtype"),
            context_length: v["max_length"].as_u64().and_then(|n| u32::try_from(n).ok()),
            engine: text("torch").map(|t| format!("torch {t}")),
            at_once: v["at_once"].as_u64().and_then(|n| usize::try_from(n).ok()),
        })
    }

    /// The service in the person's words: "a decision service on torch 2.14.0".
    pub fn runtime(&self) -> String {
        match &self.engine {
            Some(engine) => format!("a decision service on {engine}"),
            None => "a decision service".to_string(),
        }
    }
}

/// An OpenAI-compatible server's API on one host, through the egress gateway.
#[derive(Clone)]
pub struct OpenAiClient {
    gateway: Gateway,
    host: HostConfig,
    base: String,
    project: Option<String>,
    idle: Duration,
    /// Sent as `chat_template_kwargs.reasoning_effort` on a thinking call, when set.
    effort: Option<&'static str>,
    caching: crate::cache::Caching,
}

impl OpenAiClient {
    pub fn new(gateway: Gateway, host: HostConfig) -> Self {
        let base = host.base_url.trim_end_matches('/').to_string();
        Self {
            gateway,
            host,
            base,
            project: None,
            idle: IDLE_TIMEOUT,
            effort: None,
            caching: crate::cache::Caching::default(),
        }
    }

    /// How this client's calls are cached.
    pub(crate) fn caching(&self) -> &crate::cache::Caching {
        &self.caching
    }

    pub(crate) fn caching_mut(&mut self) -> &mut crate::cache::Caching {
        &mut self.caching
    }

    /// The project its calls are made for, if any.
    pub(crate) fn project(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// The body this client sends for `req`: [`OpenAiClient::body`] with its thinking effort.
    pub(crate) fn sent_body(&self, req: &ChatRequest) -> Value {
        let mut body = Self::body(req);
        if req.think
            && let Some(effort) = self.effort
        {
            body["chat_template_kwargs"]["reasoning_effort"] = json!(effort);
        }
        body
    }

    /// The same client, asking its model to think at `effort` on each thinking call.
    pub fn with_effort(mut self, effort: Effort) -> Self {
        self.effort = effort.sent();
        self
    }

    /// The longest a chat may go without sending anything.
    pub fn with_idle_timeout(mut self, idle: Duration) -> Self {
        self.idle = idle;
        self
    }

    /// The same client, recording its calls against a project in the outbound log.
    pub fn for_project(mut self, project: Option<String>) -> Self {
        self.project = project;
        self
    }

    pub fn host(&self) -> &HostConfig {
        &self.host
    }

    /// The `/v1/chat/completions` body: streamed, with usage in the last event, thinking through the
    /// chat template, the schema as `response_format` when there is one, and the reply's cap as
    /// `max_tokens`, thinking included (S140). The context is the one the server was started with, so
    /// `num_ctx` is not sent.
    pub fn body(req: &ChatRequest) -> Value {
        let mut messages = Vec::new();
        if let Some(s) = &req.system {
            messages.push(json!({"role": "system", "content": s}));
        }
        for m in &req.messages {
            messages.push(json!(m));
        }
        let mut body = json!({
            "model": req.model,
            "messages": messages,
            "stream": true,
            "stream_options": {"include_usage": true},
            "chat_template_kwargs": {"enable_thinking": req.think},
            "max_tokens": req.reply_cap(),
        });
        if let Some(f) = &req.format {
            body["response_format"] = json!({
                "type": "json_schema",
                "json_schema": {"name": "answer", "schema": f},
            });
        }
        body
    }

    /// The server and its version, in the person's words: "vLLM 0.29.0" from vLLM's `/version`,
    /// "SGLang 0.5.14" from SGLang's `/get_server_info`, else "an OpenAI-compatible server".
    pub async fn version(&self) -> Result<String, ModelsError> {
        for (path, server) in [("/version", "vLLM"), ("/get_server_info", "SGLang")] {
            match self.call(Method::Get, path, None).await {
                Ok(resp) => {
                    if let Ok(v) = serde_json::from_slice::<Value>(&resp.body)
                        && let Some(found) = v["version"].as_str()
                    {
                        return Ok(format!("{server} {found}"));
                    }
                }
                // A host that gave no connection gives none to its next address either: it is said
                // not to answer after one wait, not one for each address tried (S321).
                Err(
                    e @ (ModelsError::HostUnreachable { .. }
                    | ModelsError::HostNotFound { .. }
                    | ModelsError::TimedOut { .. }),
                ) => return Err(e),
                Err(_) => {}
            }
        }
        // A decision service of its own says what it is where the others say only that they are up.
        let resp = self.call(Method::Get, "/health", None).await?;
        Ok(match DecisionService::read(&resp.body) {
            Some(service) => service.runtime(),
            None => "an OpenAI-compatible server".to_string(),
        })
    }

    /// What a decision service says of itself (`/health`); none for any other server, and none
    /// where it does not answer.
    pub async fn decision_service(&self) -> Option<DecisionService> {
        self.decision_service_said(CALL_TIMEOUT)
            .await
            .ok()
            .flatten()
    }

    /// The same, within `limit`, with why where the address could not be read: none is then a
    /// reply that is no decision service's.
    pub async fn decision_service_said(
        &self,
        limit: std::time::Duration,
    ) -> Result<Option<DecisionService>, ModelsError> {
        let resp = self
            .call_within(limit, Method::Get, "/health", None)
            .await?;
        Ok(DecisionService::read(&resp.body))
    }

    /// The thinking efforts the server takes, where it says (S134): asked for one no server takes, it
    /// answers with those it does ("Supported types are xhigh (default), medium, and low"). None when it
    /// takes the call or says nothing readable.
    pub async fn accepted_efforts(&self, model: &str) -> Option<Vec<String>> {
        let body = json!({
            "model": model,
            "messages": [{"role": "user", "content": "Reply with the single word: ready."}],
            "max_tokens": 1,
            "stream": false,
            "chat_template_kwargs": {"enable_thinking": true, "reasoning_effort": "no-such-level"},
        });
        match self
            .call(Method::Post, "/v1/chat/completions", Some(body))
            .await
        {
            Err(ModelsError::HostRefused { said, .. }) => efforts_in(&said),
            _ => None,
        }
    }

    /// The server's metrics page, as text (S141).
    pub async fn metrics(&self) -> Result<String, ModelsError> {
        let resp = self.call(Method::Get, "/metrics", None).await?;
        Ok(String::from_utf8_lossy(&resp.body).into_owned())
    }

    /// Asks SGLang to stop every request it runs (S141).
    pub async fn abort_all(&self) -> Result<(), ModelsError> {
        self.call(
            Method::Post,
            "/abort_request",
            Some(json!({"rid": "", "abort_all": true})),
        )
        .await
        .map(|_| ())
    }

    /// The server is up (`/health`).
    pub async fn health(&self) -> Result<(), ModelsError> {
        self.call(Method::Get, "/health", None).await.map(|_| ())
    }

    /// The models it serves, with their context where it says.
    pub async fn models(&self) -> Result<Vec<ServedModel>, ModelsError> {
        #[derive(Deserialize)]
        struct List {
            data: Vec<Entry>,
        }
        #[derive(Deserialize)]
        struct Entry {
            id: String,
            #[serde(default)]
            max_model_len: Option<u32>,
            #[serde(default)]
            meta: Value,
            #[serde(default)]
            capabilities: Value,
        }
        let resp = self.call(Method::Get, "/v1/models", None).await?;
        let list: List = serde_json::from_slice(&resp.body).map_err(|e| self.bad(e.to_string()))?;
        Ok(list
            .data
            .into_iter()
            .map(|e| ServedModel {
                engine: e.meta["engine"].as_str().map(str::to_string),
                id: e.id,
                context_length: e.max_model_len,
                decides: e
                    .capabilities
                    .as_array()
                    .map(|kinds| {
                        kinds
                            .iter()
                            .filter_map(Value::as_str)
                            .filter(|k| ["choice", "noul", "score", "locate"].contains(k))
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
            })
            .collect())
    }

    /// A JSON request that is answered whole within `limit`: a decision server's `/v1/systemone`, a
    /// decision service's `/v1/decisions` (S360, S375).
    pub(crate) async fn post_within(
        &self,
        limit: std::time::Duration,
        path: &str,
        body: Value,
    ) -> Result<Value, ModelsError> {
        let resp = self
            .call_within(limit, Method::Post, path, Some(body))
            .await?;
        serde_json::from_slice(&resp.body).map_err(|e| self.bad(e.to_string()))
    }

    /// A streamed chat call. Refused before sending when `num_ctx` is zero (the caller must know
    /// the context it fits its prompt to) or the model is served remotely.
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
        let body = self.sent_body(req);
        let started = Instant::now();
        let resp = self.open(&body, &req.model).await?;
        Ok(ChatStream {
            inner: Box::pin(events(
                resp,
                body,
                req.model.clone(),
                req.reply_cap(),
                self.clone(),
                started,
            )),
        })
    }

    /// Sends a chat body once and opens its stream. A server that takes the chat and closes or resets
    /// the connection before any reply is not answering, and is not sent it again, as Ollama's client
    /// says.
    async fn open(&self, body: &Value, model: &str) -> Result<StreamingResponse, ModelsError> {
        let out =
            OutboundRequest::post_json(self.url("/v1/chat/completions"), Purpose::ModelCall, body)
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
        crate::seen::answered(&self.host.id);
        if !resp.is_success() {
            let status = resp.status;
            let said = crate::refusal_body(resp)
                .await
                .map_err(|e| self.egress(e))?;
            return Err(self.missing_model(self.refused(status, &said), model));
        }
        Ok(resp)
    }

    /// Reads a whole chat answer.
    pub async fn chat_reply(&self, req: &ChatRequest) -> Result<ChatReply, ModelsError> {
        self.chat(req).await?.reply().await
    }

    /// A chat whose answer must fit `schema`: retried once with the validator's words, then failed.
    pub async fn chat_json(
        &self,
        req: &ChatRequest,
        schema: &Value,
    ) -> Result<StructuredReply, ModelsError> {
        self.chat_json_fitting(req, schema, &crate::fits_as_is)
            .await
    }

    /// [`OpenAiClient::chat_json`] with a further check on an answer that fits the schema.
    pub async fn chat_json_fitting(
        &self,
        req: &ChatRequest,
        schema: &Value,
        fits: crate::Fits<'_>,
    ) -> Result<StructuredReply, ModelsError> {
        structured(req, schema, fits, async |r: &ChatRequest| {
            self.chat_reply(r).await
        })
        .await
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
        limit: std::time::Duration,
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
        crate::seen::answered(&self.host.id);
        if resp.is_success() {
            Ok(resp)
        } else {
            Err(self.refused(resp.status, &resp.body))
        }
    }

    fn bad(&self, detail: impl Into<String>) -> ModelsError {
        ModelsError::BadAnswer {
            host: self.host.id.clone(),
            detail: detail.into(),
        }
    }

    fn egress(&self, e: EgressError) -> ModelsError {
        match e {
            EgressError::Unreachable { detail, .. } => {
                not_answering(&self.host, &self.base, Some(detail))
            }
            EgressError::TimedOut { .. } => not_answering(&self.host, &self.base, None),
            EgressError::NotFound { .. } => crate::not_found(&self.base),
            other => ModelsError::Egress(other),
        }
    }

    fn timed_out(&self, after: Duration) -> ModelsError {
        ModelsError::TimedOut {
            host: self.host.id.clone(),
            secs: after.as_secs(),
        }
    }

    /// The server's own words: `{"error": {"message": …}}`, `{"message": …}` or the body's start.
    fn refused(&self, status: u16, body: &[u8]) -> ModelsError {
        if status == 401 {
            return key_refusal(&self.host, &self.base);
        }
        let said = error_words(&serde_json::from_slice::<Value>(body).unwrap_or(Value::Null))
            .unwrap_or_else(|| String::from_utf8_lossy(body).chars().take(200).collect());
        ModelsError::HostRefused {
            host: self.host.id.clone(),
            status,
            said,
        }
    }

    /// Both servers answer 404 "The model `…` does not exist" for a model they do not serve.
    fn missing_model(&self, e: ModelsError, model: &str) -> ModelsError {
        match &e {
            ModelsError::HostRefused {
                status: 404, said, ..
            } if said.contains("does not exist") || said.contains("not found") => {
                ModelsError::ModelMissing {
                    model: model.to_string(),
                    host: self.host.id.clone(),
                    role: None,
                }
            }
            _ => e,
        }
    }
}

/// The message in an OpenAI-style error: `{"error": {"message": …}}`, `{"error": "…"}` or
/// `{"object": "error", "message": …}`.
fn error_words(v: &Value) -> Option<String> {
    match &v["error"] {
        Value::String(s) => Some(s.clone()),
        Value::Object(o) => o.get("message").and_then(Value::as_str).map(str::to_string),
        _ => (v["object"] == "error")
            .then(|| v["message"].as_str().map(str::to_string))
            .flatten(),
    }
}

/// One server-sent event's data.
#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<Choice>,
    #[serde(default)]
    usage: Option<ChunkUsage>,
}

#[derive(Deserialize)]
struct Choice {
    #[serde(default)]
    delta: Delta,
    /// Why the answer ended: "length" when it reached `max_tokens`.
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Default, Deserialize)]
struct Delta {
    #[serde(default)]
    content: Option<String>,
    /// The thinking, where the server was started with a reasoning parser.
    #[serde(default)]
    reasoning_content: Option<String>,
}

#[derive(Deserialize)]
struct ChunkUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
}

struct Events {
    body: StreamingResponse,
    /// The request, sent again once, without thinking, if the reply reaches its cap (S140).
    request: Value,
    retried: bool,
    client: OpenAiClient,
    model: String,
    /// The reply's cap, for the words when it is reached.
    cap: u32,
    started: Instant,
    buf: Vec<u8>,
    text: String,
    usage: Usage,
    pending: VecDeque<ChatFrame>,
    done: bool,
    ended: bool,
    /// The pieces of the answer that have come, and how many of the latest held only blank space.
    pieces: u32,
    blank: usize,
}

/// How many pieces of nothing but blank space in a row end a structured reply (S454, an
/// `assumption`): a model held to a schema may write its answer and then spaces and new lines until
/// its cap, minutes on a busy host. Indented JSON never puts more than a few between two values.
pub const BLANK_RUN: usize = 24;

/// A structured reply that ran on in blank space, closed by code (S454): its text without the blank
/// space, a comma left hanging dropped, and each array and object still open closed in order. None
/// where that is no JSON: the blank space began inside a string, or before a value.
pub(crate) fn closed(text: &str) -> Option<String> {
    let mut out = text.trim_end().to_string();
    let (mut open, mut in_string, mut escaped) = (Vec::new(), false, false);
    for c in out.chars() {
        match (in_string, escaped, c) {
            (true, true, _) => escaped = false,
            (true, false, '\\') => escaped = true,
            (true, false, '"') => in_string = false,
            (true, false, _) => {}
            (false, _, '"') => in_string = true,
            (false, _, '{') => open.push('}'),
            (false, _, '[') => open.push(']'),
            (false, _, '}' | ']') => {
                open.pop();
            }
            _ => {}
        }
    }
    if in_string {
        return None;
    }
    if out.ends_with(',') {
        out.pop();
    }
    out.extend(open.into_iter().rev());
    serde_json::from_str::<Value>(&out).is_ok().then_some(out)
}

impl Events {
    /// Asks once more (S140), as Ollama's stream does: without thinking after a reply cut at its cap
    /// while thinking (one cut without thinking is the call's failure, never sent again unchanged);
    /// unchanged after a connection that broke or a stream that stopped part way. Frames from the failed
    /// attempt may have been seen; `Done` carries the answer that finished, whole. Anything else, or a
    /// second failure, is the call's failure.
    async fn again(&mut self, e: ModelsError) -> Result<(), ModelsError> {
        // A reply cut with thinking off already would be cut the same way again.
        let thinking = self.request["chat_template_kwargs"]["enable_thinking"] != false;
        let cut = matches!(e, ModelsError::ReplyCut { .. }) && thinking;
        let broke = matches!(
            e,
            ModelsError::StoppedMidStream { .. }
                | ModelsError::Egress(EgressError::Transfer { .. })
        );
        if self.retried || !(cut || broke) {
            return Err(e);
        }
        self.retried = true;
        if cut {
            self.request["chat_template_kwargs"] = json!({"enable_thinking": false});
        }
        self.body = self.client.open(&self.request, &self.model).await?;
        self.buf.clear();
        self.text.clear();
        self.pending.clear();
        self.usage = Usage::default();
        self.done = false;
        self.pieces = 0;
        self.blank = 0;
        Ok(())
    }

    fn take_line(&mut self, line: &[u8]) -> Result<(), ModelsError> {
        let line = String::from_utf8_lossy(line);
        let Some(data) = line.trim().strip_prefix("data:") else {
            return Ok(()); // blank lines, comments and other fields carry nothing
        };
        let data = data.trim();
        if data == "[DONE]" {
            self.done = true;
            self.usage.total_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(0);
            self.pending.push_back(ChatFrame::Done {
                text: std::mem::take(&mut self.text),
                usage: std::mem::take(&mut self.usage),
            });
            return Ok(());
        }
        let v: Value = serde_json::from_str(data).map_err(|e| self.client.bad(e.to_string()))?;
        if let Some(said) = error_words(&v) {
            return Err(ModelsError::FailedMidAnswer {
                host: self.client.host.id.clone(),
                model: self.model.clone(),
                said,
            });
        }
        let chunk: Chunk = serde_json::from_value(v).map_err(|e| self.client.bad(e.to_string()))?;
        if chunk
            .choices
            .iter()
            .any(|c| c.finish_reason.as_deref() == Some("length"))
        {
            return Err(ModelsError::ReplyCut {
                host: self.client.host.id.clone(),
                model: self.model.clone(),
                cap: self.cap,
            });
        }
        // Ended by the server before it was whole, as a Stop of all its work ends it: never an
        // answer, so never one the cache keeps.
        if let Some(why) = chunk
            .choices
            .iter()
            .find_map(|c| c.finish_reason.as_deref().filter(|r| crate::ended_early(r)))
        {
            return Err(ModelsError::FailedMidAnswer {
                host: self.client.host.id.clone(),
                model: self.model.clone(),
                said: format!("the server ended the answer before it was whole ({why})"),
            });
        }
        for c in chunk.choices {
            let thought = c.delta.reasoning_content.filter(|t| !t.is_empty());
            let said = c.delta.content.filter(|t| !t.is_empty());
            // The time to the first token, thinking included (S326).
            if (thought.is_some() || said.is_some()) && self.usage.first_ms.is_none() {
                self.usage.first_ms =
                    Some(u64::try_from(self.started.elapsed().as_millis()).unwrap_or(0));
            }
            if let Some(t) = thought {
                self.pending.push_back(ChatFrame::Thinking(t));
            }
            if let Some(t) = said {
                self.pieces += 1;
                self.blank = match t.trim().is_empty() && !self.text.trim().is_empty() {
                    true => self.blank + 1,
                    false => 0,
                };
                self.text.push_str(&t);
                self.pending.push_back(ChatFrame::Token(t));
            }
        }
        if let Some(u) = chunk.usage {
            self.usage.tokens_in = u.prompt_tokens;
            self.usage.tokens_out = u.completion_tokens;
        }
        // A structured answer followed by nothing but blank space is ended here (S454): what was
        // written is closed by code and is the answer, and the stream is let go, which stops the
        // host writing. The host's count of tokens never came, so the pieces read stand for it.
        if self.blank >= BLANK_RUN && self.request.get("response_format").is_some() {
            let Some(text) = closed(&self.text) else {
                return Err(ModelsError::ReplyCut {
                    host: self.client.host.id.clone(),
                    model: self.model.clone(),
                    cap: self.cap,
                });
            };
            self.done = true;
            self.text.clear();
            self.usage.total_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(0);
            if self.usage.tokens_out == 0 {
                self.usage.tokens_out = self.pieces;
            }
            self.pending.push_back(ChatFrame::Done {
                text,
                usage: std::mem::take(&mut self.usage),
            });
        }
        Ok(())
    }
}

/// The effort levels a server's refusal names, in the order it names them: "Supported types are xhigh
/// (default), medium, and low" gives xhigh, medium and low.
pub(crate) fn efforts_in(said: &str) -> Option<Vec<String>> {
    let (_, list) = said.split_once("upported types are")?;
    let found: Vec<String> = list
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| crate::Effort::from_key(w).is_some() && *w != "model")
        .map(str::to_string)
        .fold(Vec::new(), |mut v, w| {
            if !v.contains(&w) {
                v.push(w);
            }
            v
        });
    (!found.is_empty()).then_some(found)
}

/// Turns the event stream's chunks into frames, across chunk boundaries.
fn events(
    body: StreamingResponse,
    request: Value,
    model: String,
    cap: u32,
    client: OpenAiClient,
    started: Instant,
) -> impl Stream<Item = Result<ChatFrame, ModelsError>> + Send {
    let state = Events {
        body,
        request,
        retried: false,
        client,
        model,
        cap,
        started,
        buf: Vec::new(),
        text: String::new(),
        usage: Usage::default(),
        pending: VecDeque::new(),
        done: false,
        ended: false,
        pieces: 0,
        blank: 0,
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
                    && let Err(e) = s.again(e).await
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
                    if let Err(e) = s.again(err).await {
                        s.ended = true;
                        return Some((Err(e), s));
                    }
                }
                None => {
                    // A last line with no newline, then the end: an answer without [DONE] stopped.
                    let rest = std::mem::take(&mut s.buf);
                    let finished = if rest.is_empty() {
                        Ok(())
                    } else {
                        s.take_line(&rest)
                    }
                    .and_then(|()| {
                        if s.done {
                            Ok(())
                        } else {
                            Err(ModelsError::StoppedMidStream {
                                host: s.client.host.id.clone(),
                                model: s.model.clone(),
                            })
                        }
                    });
                    if let Err(e) = finished
                        && let Err(e) = s.again(e).await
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
mod tests;
