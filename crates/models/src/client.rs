//! A host's client, whichever kind of server it is (ADR 0064): Ollama through its own API, or an
//! OpenAI-compatible server (SGLang, vLLM) through `/v1`. Callers chat through one type; only what
//! is Ollama's alone (pulls, System One's `/v1/systemone`, native tool calls) asks for the Ollama
//! client by name.

use crate::cache::{Asking, Caching, CallKey, ResponseCache};
use crate::{
    ChatReply, ChatRequest, ChatStream, HostConfig, ModelDetails, ModelsError, OllamaClient,
    OpenAiClient, StructuredReply,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// What serves at a host's address.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostKind {
    #[default]
    Ollama,
    /// SGLang or vLLM: an OpenAI-compatible server serving the model it was started with.
    OpenAi,
}

impl HostKind {
    /// The registry's word for it.
    pub fn key(self) -> &'static str {
        match self {
            HostKind::Ollama => "ollama",
            HostKind::OpenAi => "openai",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key {
            "openai" => HostKind::OpenAi,
            _ => HostKind::Ollama,
        }
    }

    /// In the person's words.
    pub fn words(self) -> &'static str {
        match self {
            HostKind::Ollama => "Ollama",
            HostKind::OpenAi => "an OpenAI-compatible server (SGLang or vLLM)",
        }
    }
}

/// A host's client, of its kind.
#[derive(Clone)]
pub enum ModelClient {
    Ollama(OllamaClient),
    OpenAi(OpenAiClient),
}

impl ModelClient {
    pub fn kind(&self) -> HostKind {
        match self {
            ModelClient::Ollama(_) => HostKind::Ollama,
            ModelClient::OpenAi(_) => HostKind::OpenAi,
        }
    }

    pub fn host(&self) -> &HostConfig {
        match self {
            ModelClient::Ollama(c) => c.host(),
            ModelClient::OpenAi(c) => c.host(),
        }
    }

    /// The Ollama client, for what only Ollama serves.
    pub fn ollama(&self) -> Option<&OllamaClient> {
        match self {
            ModelClient::Ollama(c) => Some(c),
            ModelClient::OpenAi(_) => None,
        }
    }

    /// The same client, its model thinking at `effort` where the server takes one (an
    /// OpenAI-compatible server's `reasoning_effort`); Ollama's client is unchanged.
    pub fn with_effort(self, effort: crate::Effort) -> Self {
        match self {
            ModelClient::OpenAi(c) => ModelClient::OpenAi(c.with_effort(effort)),
            other => other,
        }
    }

    /// The same client, recording its calls against a project in the outbound log.
    pub fn for_project(self, project: Option<String>) -> Self {
        match self {
            ModelClient::Ollama(c) => ModelClient::Ollama(c.for_project(project)),
            ModelClient::OpenAi(c) => ModelClient::OpenAi(c.for_project(project)),
        }
    }

    /// The same client, its calls answered from `cache` where they can be (S153).
    pub fn with_cache(mut self, cache: ResponseCache) -> Self {
        self.caching_mut().cache = Some(cache);
        self
    }

    /// The same client, its calls kept under `role` (a role's key, such as `planner`), so an
    /// evaluation can ask that role again while the rest are answered from the cache.
    pub fn for_role(mut self, role: impl Into<String>) -> Self {
        self.caching_mut().role = role.into();
        self
    }

    /// The same client, its calls keyed by the model's digest as its host gives it.
    pub fn with_digest(mut self, digest: impl Into<String>) -> Self {
        let digest = digest.into();
        self.caching_mut().digest = (!digest.trim().is_empty()).then_some(digest);
        self
    }

    /// The same client, its calls made for material at `level`: a Private call is kept in its
    /// project's own file, any other in the shared cache (ADR 0082), and is marked to the gateway
    /// as carrying Private material, which it holds from a host reached over plain HTTP through the
    /// app's own tailnet connection until the person has agreed (S132).
    pub fn at_level(mut self, level: crate::Sensitivity) -> Self {
        self.caching_mut().private = level == crate::Sensitivity::Private;
        self
    }

    /// The same client, asking its host every time: for a call whose timing is what is measured. Its
    /// calls are still traced (S398).
    pub fn uncached(mut self) -> Self {
        self.caching_mut().skip_lookup = true;
        self
    }

    /// Adds a chat call to the trace of the cache this client was given, if any (S398), and a line
    /// to the trace of waits ([`crate::trace!`]): how long the call took to begin its reply, or to
    /// fail, since `began`.
    fn trace_chat(&self, req: &ChatRequest, answered: crate::Answered, began: std::time::Instant) {
        let caching = self.caching();
        crate::trace!(
            "chat {} ({}): {} after {} ms",
            req.purpose.name(),
            caching.role,
            match answered {
                crate::Answered::Cache => "answered from the cache",
                crate::Answered::Host => "answered",
                crate::Answered::Failed => "failed",
            },
            began.elapsed().as_millis()
        );
        if let Some(cache) = &caching.cache {
            cache.traced(crate::Traced::chat(
                &caching.role,
                req.purpose,
                &req.model,
                answered,
            ));
        }
    }

    pub(crate) fn caching(&self) -> &Caching {
        match self {
            ModelClient::Ollama(c) => c.caching(),
            ModelClient::OpenAi(c) => c.caching(),
        }
    }

    fn caching_mut(&mut self) -> &mut Caching {
        match self {
            ModelClient::Ollama(c) => c.caching_mut(),
            ModelClient::OpenAi(c) => c.caching_mut(),
        }
    }

    pub(crate) fn project(&self) -> Option<&str> {
        match self {
            ModelClient::Ollama(c) => c.project(),
            ModelClient::OpenAi(c) => c.project(),
        }
    }

    /// The body this client sends for `req`.
    fn sent_body(&self, req: &ChatRequest) -> Value {
        match self {
            ModelClient::Ollama(_) => OllamaClient::sent_body(req),
            ModelClient::OpenAi(c) => c.sent_body(req),
        }
    }

    /// The cache and this call as it sees it, when the client has a cache. A chat's step is its
    /// role, and it is about its last message (S394).
    fn cached(
        &self,
        call: &'static str,
        body: &Value,
        model: &str,
    ) -> Option<(ResponseCache, Asking)> {
        let caching = self.caching();
        if caching.skip_lookup {
            return None;
        }
        let cache = caching.cache.clone()?;
        let key = CallKey {
            call,
            model,
            digest: caching.digest.as_deref(),
            quantisation: None,
            request: body,
            host_kind: self.kind().key(),
            address: &self.host().base_url,
            decision: None,
        };
        let role = caching.role.as_str();
        let asking = Asking::of(&key, self.project(), caching.private, role, role, None);
        Some((cache, asking))
    }

    /// A streamed chat. With a cache, a call made before is replayed from it, marked as answered from
    /// the cache; a new call's reply is kept once it ends whole.
    pub async fn chat(&self, req: &ChatRequest) -> Result<ChatStream, ModelsError> {
        let began = std::time::Instant::now();
        let Some((cache, asking)) = self.cached("chat", &self.sent_body(req), &req.model) else {
            let sent = self.chat_uncached(req).await;
            self.trace_chat(req, answered_by(&sent), began);
            return sent;
        };
        if let Some(v) = cache.reply(&asking)
            && let Ok(reply) = serde_json::from_value::<ChatReply>(v)
        {
            cache.answered_from(&asking);
            self.trace_chat(req, crate::Answered::Cache, began);
            return Ok(ChatStream::replay(reply));
        }
        cache.missed(&asking);
        let sent = self.chat_uncached(req).await;
        self.trace_chat(req, answered_by(&sent), began);
        Ok(sent?.keeping(move |reply| {
            if let Ok(v) = serde_json::to_value(reply) {
                cache.keep(&asking, &v);
            }
        }))
    }

    async fn chat_uncached(&self, req: &ChatRequest) -> Result<ChatStream, ModelsError> {
        match self {
            ModelClient::Ollama(c) => c.chat(req).await,
            ModelClient::OpenAi(c) => c.chat(req).await,
        }
        .map_err(|e| self.naming_role(e))
    }

    /// A missing model named with the role this client calls it for, when the client is a role's (S014).
    fn naming_role(&self, e: ModelsError) -> ModelsError {
        match e {
            ModelsError::ModelMissing {
                model,
                host,
                role: None,
            } => ModelsError::ModelMissing {
                model,
                host,
                role: crate::Role::from_key(&self.caching().role),
            },
            other => other,
        }
    }

    pub async fn chat_reply(&self, req: &ChatRequest) -> Result<ChatReply, ModelsError> {
        self.chat(req).await?.reply().await
    }

    /// A chat whose answer must fit `schema`. With a cache, it is kept whole once its answer fits:
    /// an answer that never fits is not kept, so the call is asked again next time.
    pub async fn chat_json(
        &self,
        req: &ChatRequest,
        schema: &Value,
    ) -> Result<StructuredReply, ModelsError> {
        self.chat_json_fitting(req, schema, &crate::fits_as_is)
            .await
    }

    /// [`ModelClient::chat_json`] with a further check on an answer that fits the schema, for what a
    /// schema cannot say: what `fits` finds wrong is told to the model on its one retry. An answer
    /// it never passes is not kept, and a kept one it does not pass is not replayed: the call is
    /// asked again.
    pub async fn chat_json_fitting(
        &self,
        req: &ChatRequest,
        schema: &Value,
        fits: crate::Fits<'_>,
    ) -> Result<StructuredReply, ModelsError> {
        let began = std::time::Instant::now();
        let sent = ChatRequest {
            format: Some(schema.clone()),
            ..req.clone()
        };
        let Some((cache, asking)) = self.cached("structured", &self.sent_body(&sent), &req.model)
        else {
            let answer = self.chat_json_uncached(req, schema, fits).await;
            self.trace_chat(req, answered_by(&answer), began);
            return answer;
        };
        if let Some(v) = cache.reply(&asking)
            && fits(&v["value"]).is_empty()
            && let Ok(mut reply) = serde_json::from_value::<ChatReply>(v["reply"].clone())
        {
            cache.answered_from(&asking);
            self.trace_chat(req, crate::Answered::Cache, began);
            reply.usage.cached = true;
            reply.usage.total_ms = 0;
            reply.usage.load_ms = 0;
            return Ok(StructuredReply {
                value: v["value"].clone(),
                reply,
                retried: v["retried"] == true,
            });
        }
        cache.missed(&asking);
        let answer = self.chat_json_uncached(req, schema, fits).await;
        self.trace_chat(req, answered_by(&answer), began);
        let answer = answer?;
        if let Ok(reply) = serde_json::to_value(&answer.reply) {
            let kept = json!({"value": answer.value, "reply": reply, "retried": answer.retried});
            cache.keep(&asking, &kept);
        }
        Ok(answer)
    }

    async fn chat_json_uncached(
        &self,
        req: &ChatRequest,
        schema: &Value,
        fits: crate::Fits<'_>,
    ) -> Result<StructuredReply, ModelsError> {
        match self {
            ModelClient::Ollama(c) => c.chat_json_fitting(req, schema, fits).await,
            ModelClient::OpenAi(c) => c.chat_json_fitting(req, schema, fits).await,
        }
        .map_err(|e| self.naming_role(e))
    }

    /// What the host declares about a model before it is measured. An OpenAI-compatible server
    /// declares only its context; what it serves is a chat model.
    pub async fn show(&self, model: &str) -> Result<ModelDetails, ModelsError> {
        match self {
            ModelClient::Ollama(c) => c.show(model).await,
            ModelClient::OpenAi(c) => {
                let served = c
                    .models()
                    .await?
                    .into_iter()
                    .find(|m| m.id == model)
                    .ok_or_else(|| ModelsError::ModelMissing {
                        model: model.to_string(),
                        host: c.host().id.clone(),
                        role: None,
                    })?;
                // A server that lists one of the app's decision models serves decisions, not chat
                // (S360); what it does serve is what a probe of it finds.
                let ability = match crate::listed(model) {
                    Some(_) => "decision",
                    None => "completion",
                };
                // A decision service of its own says what it reads and what runs it at its health
                // address, not in its list of models.
                let service = match served.decides.is_empty() {
                    true => None,
                    false => c.decision_service().await.filter(|s| s.model == model),
                };
                Ok(ModelDetails {
                    context_length: served
                        .context_length
                        .or(service.as_ref().and_then(|s| s.context_length)),
                    capabilities: vec![ability.to_string()],
                    runner: served.engine.or(service.and_then(|s| s.engine)),
                    ..ModelDetails::default()
                })
            }
        }
    }

    /// A JSON request answered whole within `limit`, as a decision is (S375).
    pub(crate) async fn post_within(
        &self,
        limit: std::time::Duration,
        path: &str,
        body: serde_json::Value,
    ) -> Result<serde_json::Value, ModelsError> {
        match self {
            ModelClient::Ollama(c) => c.post_within(limit, path, body).await,
            ModelClient::OpenAi(c) => c.post_within(limit, path, body).await,
        }
    }

    /// The server's version: Ollama's, refused when too old, or the OpenAI-compatible server's.
    pub async fn check_version(&self) -> Result<String, ModelsError> {
        match self {
            ModelClient::Ollama(c) => c.check_version().await,
            ModelClient::OpenAi(c) => c.version().await,
        }
    }
}

/// Where a call that went to its host got its answer: the host, or none.
fn answered_by<T>(sent: &Result<T, ModelsError>) -> crate::Answered {
    match sent {
        Ok(_) => crate::Answered::Host,
        Err(_) => crate::Answered::Failed,
    }
}
