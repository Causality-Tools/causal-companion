//! A host's client, whichever kind of server it is (ADR 0064): Ollama through its own API, or an
//! OpenAI-compatible server (SGLang, vLLM) through `/v1`. Callers chat through one type; only what
//! is Ollama's alone (pulls, System One's `/v1/systemone`, native tool calls) asks for the Ollama
//! client by name.

use crate::{
    ChatReply, ChatRequest, ChatStream, HostConfig, ModelDetails, ModelsError, OllamaClient,
    OpenAiClient, StructuredReply,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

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

    pub async fn chat(&self, req: &ChatRequest) -> Result<ChatStream, ModelsError> {
        match self {
            ModelClient::Ollama(c) => c.chat(req).await,
            ModelClient::OpenAi(c) => c.chat(req).await,
        }
    }

    pub async fn chat_reply(&self, req: &ChatRequest) -> Result<ChatReply, ModelsError> {
        self.chat(req).await?.reply().await
    }

    pub async fn chat_json(
        &self,
        req: &ChatRequest,
        schema: &Value,
    ) -> Result<StructuredReply, ModelsError> {
        match self {
            ModelClient::Ollama(c) => c.chat_json(req, schema).await,
            ModelClient::OpenAi(c) => c.chat_json(req, schema).await,
        }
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
                    })?;
                Ok(ModelDetails {
                    context_length: served.context_length,
                    capabilities: vec!["completion".to_string()],
                    ..ModelDetails::default()
                })
            }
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
