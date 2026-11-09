//! Pulling a model onto an Ollama host with the person's consent (S015): first what it is (its size from the
//! registry's manifest, its licence from the licence layer, and whether that licence limits use, in plain words),
//! then the pull itself, its progress streamed and stoppable. Ollama keeps what arrived, so pulling again resumes.

use crate::{ModelsError, OllamaClient};
use cc_egress::{Gateway, Method, OutboundRequest, Purpose};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Ollama's own registry.
pub const OLLAMA_REGISTRY: &str = "https://registry.ollama.ai";

/// What a model is, before it is pulled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullOffer {
    pub model: String,
    /// Bytes to download: the manifest's layers and config together.
    pub size: u64,
    /// The licence's own text, when the model carries one.
    pub licence: Option<String>,
    /// What the licence limits, in plain words; none for Apache-2.0 or MIT.
    pub limits: Option<String>,
}

/// `qwen3:8b` as the registry names it: `library/qwen3` and `8b`; a name with a slash keeps its namespace.
fn reference(model: &str) -> (String, String) {
    let (name, tag) = model.split_once(':').unwrap_or((model, "latest"));
    let repo = if name.contains('/') {
        name.to_string()
    } else {
        format!("library/{name}")
    };
    (repo, tag.to_string())
}

/// Whether a licence's text is Apache-2.0's.
fn is_apache(t: &str) -> bool {
    t.contains("apache license") && t.contains("version 2.0")
}

/// Whether a licence's text is MIT's.
fn is_mit(t: &str) -> bool {
    t.contains("mit license") || t.contains("permission is hereby granted, free of charge")
}

/// A licence's name: "Apache-2.0" or "MIT" when it is one, else its first line of text ("LLAMA 3.1 COMMUNITY
/// LICENSE AGREEMENT").
pub fn licence_name(text: &str) -> String {
    let t = text.to_lowercase();
    if is_apache(&t) {
        return "Apache-2.0".into();
    }
    if is_mit(&t) {
        return "MIT".into();
    }
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map_or_else(
            || "a licence with no text".into(),
            |l| l.chars().take(120).collect(),
        )
}

/// What a licence limits, in so many words; none when it is Apache-2.0 or MIT.
pub fn licence_limits(text: &str) -> Option<String> {
    let t = text.to_lowercase();
    if is_apache(&t) || is_mit(&t) {
        return None;
    }
    let mut said = Vec::new();
    if t.contains("monthly active users") {
        said.push("it limits use by organisations above a number of monthly active users");
    }
    if t.contains("acceptable use") {
        said.push("it binds every use to an acceptable use policy");
    }
    if t.contains("non-commercial") || t.contains("noncommercial") {
        said.push("it forbids commercial use");
    }
    if said.is_empty() {
        said.push("it is neither Apache-2.0 nor MIT, and may limit how the model is used, by whom or for what");
    }
    Some(format!(
        "Its licence limits use: {}. Read it before pulling.",
        said.join("; ")
    ))
}

/// What `model` is, from `registry`'s manifest and licence layer, read through the gateway as a download.
pub async fn pull_offer(
    gateway: &Gateway,
    registry: &str,
    model: &str,
) -> Result<PullOffer, ModelsError> {
    pull_offer_as(gateway, registry, Purpose::Download, model).await
}

/// [`pull_offer`] read for `purpose`: a registry served by a configured model host, as a test's stub host is,
/// is reached as a model call, since a download must reach a public address.
pub async fn pull_offer_as(
    gateway: &Gateway,
    registry: &str,
    purpose: Purpose,
    model: &str,
) -> Result<PullOffer, ModelsError> {
    let fetch = async |url: String, accept: Option<&str>| -> Result<(u16, Vec<u8>), String> {
        let mut req = OutboundRequest::get(url, purpose);
        if let Some(a) = accept {
            req.headers.push(("Accept".into(), a.into()));
        }
        let resp = gateway.send(req).await.map_err(|e| e.to_string())?;
        Ok((resp.status, resp.body.to_vec()))
    };
    offer_from(fetch, registry, model).await
}

/// [`pull_offer`] over any fetch of a URL, with the `Accept` header a manifest needs.
pub(crate) async fn offer_from(
    fetch: impl AsyncFn(String, Option<&str>) -> Result<(u16, Vec<u8>), String>,
    registry: &str,
    model: &str,
) -> Result<PullOffer, ModelsError> {
    let (repo, tag) = reference(model);
    let not_found = |why: String| ModelsError::PullFailed {
        model: model.to_string(),
        why,
    };
    let (status, body) = fetch(
        format!("{registry}/v2/{repo}/manifests/{tag}"),
        Some("application/vnd.docker.distribution.manifest.v2+json"),
    )
    .await
    .map_err(not_found)?;
    if !(200..300).contains(&status) {
        return Err(not_found(format!(
            "the registry has no model of that name (status {status})"
        )));
    }
    let manifest: Value = serde_json::from_slice(&body).map_err(|e| not_found(e.to_string()))?;
    let layers = manifest["layers"].as_array().cloned().unwrap_or_default();
    let size = layers
        .iter()
        .filter_map(|l| l["size"].as_u64())
        .sum::<u64>()
        + manifest["config"]["size"].as_u64().unwrap_or(0);
    let licence = match layers
        .iter()
        .find(|l| l["mediaType"] == "application/vnd.ollama.image.license")
        .and_then(|l| l["digest"].as_str())
    {
        Some(digest) => {
            let (status, body) = fetch(format!("{registry}/v2/{repo}/blobs/{digest}"), None)
                .await
                .map_err(not_found)?;
            (200..300).contains(&status).then(|| {
                String::from_utf8_lossy(&body)
                    .chars()
                    .take(200_000)
                    .collect()
            })
        }
        None => None,
    };
    let limits = licence.as_deref().and_then(licence_limits);
    Ok(PullOffer {
        model: model.to_string(),
        size,
        licence,
        limits,
    })
}

impl OllamaClient {
    /// Pulls `model` onto this host, telling `progress` the bytes so far and in all, and asking `stop` as each
    /// line of progress comes. A stop leaves what arrived on the host, so the next pull goes on from there.
    pub async fn pull(
        &self,
        model: &str,
        mut progress: impl FnMut(u64, u64),
        stop: &dyn Fn() -> bool,
    ) -> Result<(), ModelsError> {
        let failed = |why: String| ModelsError::PullFailed {
            model: model.to_string(),
            why,
        };
        let req = OutboundRequest {
            method: Method::Post,
            ..OutboundRequest::post_json(
                self.url("/api/pull"),
                Purpose::ModelCall,
                &json!({"model": model, "stream": true}),
            )
        };
        let mut resp = self.stream_request(req).await?;
        if !resp.is_success() {
            let body = resp.by_ref().collect::<Vec<_>>().await;
            let said: Vec<u8> = body.into_iter().flatten().flatten().collect();
            return Err(failed(
                String::from_utf8_lossy(&said).chars().take(200).collect(),
            ));
        }
        // Each layer's bytes, by its digest; the progress is their sum.
        let mut layers: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        let mut pending = String::new();
        while let Some(chunk) = resp.next().await {
            if stop() {
                return Err(ModelsError::PullStopped {
                    model: model.to_string(),
                });
            }
            let chunk = chunk.map_err(|e| failed(e.to_string()))?;
            pending.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(at) = pending.find('\n') {
                if stop() {
                    return Err(ModelsError::PullStopped {
                        model: model.to_string(),
                    });
                }
                let line: String = pending.drain(..=at).collect();
                let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
                    continue;
                };
                if let Some(e) = v["error"].as_str() {
                    return Err(failed(e.to_string()));
                }
                if let (Some(d), Some(total)) = (v["digest"].as_str(), v["total"].as_u64()) {
                    layers.insert(d.to_string(), (v["completed"].as_u64().unwrap_or(0), total));
                    let (done, all) = layers
                        .values()
                        .fold((0, 0), |(a, b), (c, t)| (a + c, b + t));
                    progress(done, all);
                }
                if v["status"] == "success" {
                    return Ok(());
                }
            }
        }
        Err(failed("the host stopped before the pull finished".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HostConfig;
    use cc_egress::testing::StubServer;
    use cc_egress::{EgressConfig, Mode, OutboundLog};

    fn gateway(stub: &StubServer) -> Gateway {
        Gateway::new(
            EgressConfig {
                mode: Mode::Standard,
                model_hosts: vec![stub.host_port()],
            },
            OutboundLog::memory().0,
        )
        .unwrap()
    }

    #[test]
    fn a_licence_that_limits_use_is_said_in_so_many_words() {
        assert_eq!(
            licence_limits("Apache License\nVersion 2.0, January 2004"),
            None
        );
        assert_eq!(
            licence_limits("MIT License\n\nPermission is hereby granted, free of charge"),
            None
        );
        assert_eq!(
            licence_limits(
                "... more than 700 million monthly active users ... the Acceptable Use Policy ..."
            )
            .as_deref(),
            Some(
                "Its licence limits use: it limits use by organisations above a number of monthly active users; it \
                 binds every use to an acceptable use policy. Read it before pulling."
            )
        );
        assert!(
            licence_limits("Some licence of its own.")
                .expect("limits")
                .contains("neither Apache-2.0 nor MIT")
        );
    }

    #[test]
    fn a_licence_is_named_by_its_kind_or_its_first_line() {
        assert_eq!(
            licence_name("\n      Apache License\n  Version 2.0, January 2004"),
            "Apache-2.0"
        );
        assert_eq!(licence_name("MIT License\n\nCopyright"), "MIT");
        assert_eq!(
            licence_name("\n  EXAMPLE COMMUNITY LICENSE AGREEMENT\nVersion 1"),
            "EXAMPLE COMMUNITY LICENSE AGREEMENT"
        );
        assert_eq!(licence_name("  \n"), "a licence with no text");
    }

    /// S015: a model's size and licence are read from the registry before anything is pulled.
    #[tokio::test]
    async fn a_models_size_and_licence_are_read_before_it_is_pulled() {
        let fetch = async |url: String, _: Option<&str>| -> Result<(u16, Vec<u8>), String> {
            Ok(match url.as_str() {
                "https://r/v2/library/tiny/manifests/1b" => (
                    200,
                    json!({"config": {"size": 500}, "layers": [
                        {"mediaType": "application/vnd.ollama.image.model", "digest": "sha256:aa", "size": 1_000_000},
                        {"mediaType": "application/vnd.ollama.image.license", "digest": "sha256:lic", "size": 40}
                    ]})
                    .to_string()
                    .into_bytes(),
                ),
                "https://r/v2/library/tiny/blobs/sha256:lic" => (200, b"Apache License\nVersion 2.0".to_vec()),
                _ => (404, Vec::new()),
            })
        };
        let offer = offer_from(fetch, "https://r", "tiny:1b").await.unwrap();
        assert_eq!(offer.size, 1_000_540);
        assert_eq!(
            offer.licence.as_deref(),
            Some("Apache License\nVersion 2.0")
        );
        assert_eq!(offer.limits, None);
        let missing = offer_from(fetch, "https://r", "nope").await.unwrap_err();
        assert_eq!(
            cc_catalogue::Catalogued::entry(&missing).problem,
            "models/pull-failed"
        );
    }

    fn client(stub: &StubServer) -> OllamaClient {
        OllamaClient::new(
            gateway(stub),
            HostConfig {
                id: "local".into(),
                base_url: stub.url(),
                trusted_for_private: true,
                api_key: None,
            },
        )
    }

    /// S015: a pull's progress is the sum of its layers; it ends at success; a stop keeps what arrived.
    #[tokio::test]
    async fn a_pull_streams_its_progress_and_can_be_stopped() {
        let stub = StubServer::start().await.unwrap();
        let lines = [
            r#"{"status":"pulling manifest"}"#,
            r#"{"status":"pulling aa","digest":"sha256:aa","total":100,"completed":40}"#,
            r#"{"status":"pulling bb","digest":"sha256:bb","total":20,"completed":20}"#,
            r#"{"status":"pulling aa","digest":"sha256:aa","total":100,"completed":100}"#,
            r#"{"status":"success"}"#,
        ]
        .join("\n")
            + "\n";
        stub.respond("/api/pull", 200, "application/x-ndjson", lines);
        let mut seen = Vec::new();
        client(&stub)
            .pull("tiny:1b", |d, t| seen.push((d, t)), &|| false)
            .await
            .unwrap();
        assert_eq!(seen, [(40, 100), (60, 120), (120, 120)]);
        let stopped = client(&stub)
            .pull("tiny:1b", |_, _| {}, &|| true)
            .await
            .unwrap_err();
        assert_eq!(
            cc_catalogue::Catalogued::entry(&stopped).problem,
            "models/pull-stopped"
        );
        // A stop part way is heard at the next line, though the lines came together.
        let told = std::cell::Cell::new(0);
        let part_way = client(&stub)
            .pull("tiny:1b", |_, _| told.set(told.get() + 1), &|| {
                told.get() > 0
            })
            .await
            .unwrap_err();
        assert_eq!(told.get(), 1, "stopped after its first progress");
        assert_eq!(
            cc_catalogue::Catalogued::entry(&part_way).problem,
            "models/pull-stopped"
        );
        stub.respond(
            "/api/pull",
            200,
            "application/x-ndjson",
            "{\"error\":\"pull model manifest: file does not exist\"}\n",
        );
        let failed = client(&stub)
            .pull("nope", |_, _| {}, &|| false)
            .await
            .unwrap_err();
        assert_eq!(
            failed.to_string(),
            "nope could not be pulled (pull model manifest: file does not exist). Check the model's name on ollama.com \
             and that the host can reach the internet, then pull again."
        );
    }
}
