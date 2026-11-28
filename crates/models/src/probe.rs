//! The light probe (S012, ADR 0053): measures a model on its host instead of trusting its card.
//!
//! - **Thinking:** a short chat with `think` on; thinking frames mean it thinks.
//! - **Speed:** time to the first frame and tokens a second, from the same chat (warm: the
//!   model is loaded by a first call that is not timed).
//! - **Structured outputs:** two short extractions held to a schema; both must fit and be right.
//! - **Tool calls:** one call with one tool offered; the call must name it with the right argument.
//! - **Context:** what `/api/show` declares, capped at [`CONTEXT_CEILING`] until the
//!   facts-at-depth measure lands; the cap keeps `num_ctx`, and so the host's memory, in bounds.

use crate::{
    Abilities, ChatFrame, ChatMessage, ChatRequest, HostKind, ModelClient, ModelsError,
    OllamaClient,
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::Instant;

/// The most context the probe reports until usable context is measured at depth.
pub const CONTEXT_CEILING: u32 = 32_768;
/// The context the probe's own calls use.
const PROBE_CTX: u32 = 4096;

/// What a probe found, and how, in plain words.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    pub abilities: Abilities,
    /// What the host declares in `/api/show`, before the ceiling.
    pub declared_context: Option<u32>,
    /// One line per measure, for "more".
    pub notes: Vec<String>,
}

fn request(model: &str, prompt: &str, think: bool) -> ChatRequest {
    ChatRequest {
        model: model.to_string(),
        system: None,
        messages: vec![ChatMessage::user(prompt)],
        format: None,
        think,
        num_ctx: PROBE_CTX,
        max_reply: None,
    }
}

/// Measures one model on the client's host. Takes a few calls; a model that cannot answer at all
/// fails the probe with the call's own error.
///
/// The structured-output checks are answered from the response cache where the client has one; the
/// timed calls (loading the model, speed and thinking, parallel slots) always go to the host, since a
/// reply from the cache has no timing (S153).
pub async fn probe(client: &ModelClient, model: &str) -> Result<Probe, ModelsError> {
    let mut notes = Vec::new();
    let details = client.show(model).await?;
    let declares = |c: &str| details.capabilities.iter().any(|x| x == c);
    let timed = client.clone().uncached();

    // Load the model (untimed), then time a warm call.
    timed
        .chat_reply(&request(model, "Reply with the single word: ready.", false))
        .await?;
    // An OpenAI-compatible server does not declare thinking; asking shows whether it parses it out.
    let think_asked = declares("thinking") || client.kind() == HostKind::OpenAi;
    let started = Instant::now();
    let mut stream = timed
        .chat(&request(
            model,
            "In one short sentence: why is the sky blue?",
            think_asked,
        ))
        .await?;
    let (mut first, mut thought, mut tokens_out, mut finished) = (None, false, 0u32, None);
    while let Some(frame) = stream.next().await {
        let frame = frame?;
        first.get_or_insert_with(|| started.elapsed());
        match frame {
            ChatFrame::Thinking(_) => thought = true,
            ChatFrame::Token(_) => {}
            ChatFrame::Done { usage, .. } => {
                tokens_out = usage.tokens_out;
                finished = Some(started.elapsed());
            }
        }
    }
    let first_token_ms = first.map(|d| d.as_millis() as u64);
    let tokens_per_second = match (first, finished) {
        (Some(f), Some(e)) if e > f && tokens_out > 0 => {
            Some(tokens_out as f32 / (e - f).as_secs_f32())
        }
        _ => None,
    };
    notes.push(format!(
        "thinking: {} (declared {})",
        if thought { "yes" } else { "no" },
        if think_asked { "yes" } else { "no" }
    ));
    notes.push(format!(
        "speed: first output after {} ms, {:.1} tokens a second",
        first_token_ms.unwrap_or(0),
        tokens_per_second.unwrap_or(0.0)
    ));

    let schema_ok = schema_tasks(client, model, &mut notes).await?;
    let tools_ok = match client.ollama() {
        Some(ollama) if declares("tools") => tool_task(ollama, model, &mut notes).await?,
        Some(_) => {
            notes.push("tool calls: not offered by the host".into());
            false
        }
        None => {
            notes.push(
                "tool calls: not measured on this kind of server; steps do not use them".into(),
            );
            false
        }
    };
    let parallel_slots = parallel_slots(&timed, model, &mut notes).await;
    // How it writes at length, last, so a model that cannot is still measured for everything else.
    let writing = writing(&timed, model, &mut notes).await;
    // Which thinking efforts the server takes, where it says (S134): a level it refuses would fail
    // every call that asks for it.
    let efforts = match client {
        crate::ModelClient::OpenAi(c) if thought => c.accepted_efforts(model).await,
        _ => None,
    };
    if let Some(e) = &efforts {
        notes.push(format!(
            "thinking efforts the server takes: {}",
            e.join(", ")
        ));
    }
    let context_length = details.context_length.unwrap_or(2048).min(CONTEXT_CEILING);
    notes.push(format!(
        "context: {} tokens declared, {context_length} used until measured at depth",
        details
            .context_length
            .map_or("no".to_string(), |c| c.to_string())
    ));
    Ok(Probe {
        abilities: Abilities {
            think: thought,
            format_schemas: schema_ok,
            tool_calls: tools_ok,
            context_length,
            first_token_ms,
            tokens_per_second,
            parallel_slots,
            efforts,
            writing: Some(writing),
            // A server of one fixed size serves what it declares, whatever a call asks for (S325).
            served_context: match client {
                crate::ModelClient::OpenAi(_) => details.context_length,
                crate::ModelClient::Ollama(_) => None,
            },
        },
        declared_context: details.context_length,
        notes,
    })
}

/// The passage the writing measure asks a model to rewrite at length (S189).
pub const WRITING_PASSAGE: &str = "The gallery opened late. A storm damaged the roof in February, and the fire doors failed their first inspection. The director moved the opening to May, and the volunteers were told in March.";

/// Common words of English, at least three of which a rewrite in English holds.
const ENGLISH: [&str; 10] = [
    "the", "and", "of", "to", "in", "was", "were", "a", "it", "that",
];

/// The writing measure (S189, `assumption`): the fixed passage rewritten at length, checked in code for
/// its language, its length and a whole ending, with its tokens a second. A measure that fails says why,
/// and never fails the probe.
pub(crate) async fn writing(
    client: &ModelClient,
    model: &str,
    notes: &mut Vec<String>,
) -> crate::Writing {
    let mut ask = request(
        model,
        &format!(
            "Rewrite this as a short report of three paragraphs, in plain British English, keeping every fact and adding none:\n\n{WRITING_PASSAGE}"
        ),
        false,
    );
    ask.num_ctx = PROBE_CTX;
    let started = Instant::now();
    let reply = match client.chat_reply(&ask).await {
        Ok(r) => r,
        Err(e) => {
            let why = format!("Couldn't measure this model: {}", e.measure_failure());
            notes.push(format!("writing: {why}"));
            return crate::Writing {
                passed: false,
                tokens_per_second: None,
                why: Some(why),
            };
        }
    };
    let secs = started.elapsed().as_secs_f32().max(1e-3);
    let tokens_per_second =
        (reply.usage.tokens_out > 0).then(|| reply.usage.tokens_out as f32 / secs);
    let text = reply.text.trim();
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let english = ENGLISH
        .iter()
        .filter(|w| words.iter().any(|x| x == *w))
        .count()
        >= 3;
    let long = text.chars().count() >= WRITING_PASSAGE.chars().count() * 3 / 2;
    let whole = text
        .chars()
        .last()
        .is_some_and(|c| matches!(c, '.' | '!' | '?' | '"' | '\u{201d}' | ')'));
    let why = match (english, long, whole) {
        (false, _, _) => Some("its rewrite was not in English".to_string()),
        (_, false, _) => Some("its rewrite was too short".to_string()),
        (_, _, false) => Some("its rewrite stopped part way".to_string()),
        _ => None,
    };
    notes.push(match &why {
        None => format!(
            "writing: passes, {:.1} tokens a second",
            tokens_per_second.unwrap_or(0.0)
        ),
        Some(w) => format!("writing: fails, {w}"),
    });
    crate::Writing {
        passed: why.is_none(),
        tokens_per_second,
        why,
    }
}

/// The most calls the host takes at once with gain (ADR 0064): one fixed structured task sent 1, 2, 4,
/// 8 and 16 at a time (S323: a server built for many is given sixteen, not held at eight); a level is
/// kept when it finishes a quarter more calls a second than the best so far. One level with no gain
/// does not end the measure (S279): a model that thinks first takes a different time over each call,
/// so two at once can look no faster than one on a host that takes eight. Two such levels in a row do
/// end it, so a host that takes one call at a time is sent neither eight nor sixteen. A measure that
/// fails leaves one slot, with why in the notes, and never fails the probe.
async fn parallel_slots(client: &ModelClient, model: &str, notes: &mut Vec<String>) -> u32 {
    let mut task = request(
        model,
        "List the colours named in: \"The flag is red, white and green.\"",
        false,
    );
    task.format = Some(json!({"type": "object", "required": ["colours"],
        "properties": {"colours": {"type": "array", "items": {"type": "string"}}}}));
    let rate = async |at_once: u32| -> Result<f64, ModelsError> {
        let started = Instant::now();
        let calls = (0..at_once).map(|_| client.chat_reply(&task));
        for r in futures_util::future::join_all(calls).await {
            r?;
        }
        Ok(f64::from(at_once) / started.elapsed().as_secs_f64().max(1e-3))
    };
    let mut best = match rate(1).await {
        Ok(r) => (1, r),
        Err(e) => {
            notes.push(format!(
                "parallel: not measured ({}); one call at a time",
                e.measure_failure()
            ));
            return 1;
        }
    };
    let first = best.1;
    let mut misses = 0;
    for at_once in [2, 4, 8, 16] {
        match rate(at_once).await {
            Ok(r) if r >= best.1 * 1.25 => {
                best = (at_once, r);
                misses = 0;
            }
            Ok(_) if misses == 0 => misses = 1,
            Ok(_) => break,
            Err(e) => {
                notes.push(format!(
                    "parallel: {at_once} at once failed ({}), so measured no further",
                    e.measure_failure()
                ));
                break;
            }
        }
    }
    notes.push(format!(
        "parallel: {} at once, {:.2} calls a second against {first:.2} one at a time",
        best.0, best.1
    ));
    best.0
}

/// A prompt, the schema its answer must fit, and whether the answer is right.
type SchemaTask = (&'static str, Value, fn(&Value) -> bool);

async fn schema_tasks(
    client: &ModelClient,
    model: &str,
    notes: &mut Vec<String>,
) -> Result<bool, ModelsError> {
    let tasks: [SchemaTask; 2] = [
        (
            "From this sentence, give the person's surname and birth year: \
             \"Ada Lovelace was born in London in 1815.\"",
            json!({"type": "object", "required": ["surname", "year"],
                   "properties": {"surname": {"type": "string"}, "year": {"type": "integer"}}}),
            |v| {
                v["surname"]
                    .as_str()
                    .is_some_and(|s| s.contains("Lovelace"))
                    && v["year"] == 1815
            },
        ),
        (
            "List the colours named in: \"The flag is red, white and green.\"",
            json!({"type": "object", "required": ["colours"],
                   "properties": {"colours": {"type": "array", "minItems": 3,
                                  "items": {"type": "string"}}}}),
            |v| {
                v["colours"].as_array().is_some_and(|c| {
                    ["red", "white", "green"].iter().all(|w| {
                        c.iter()
                            .any(|x| x.as_str().is_some_and(|s| s.to_lowercase().contains(w)))
                    })
                })
            },
        ),
    ];
    let mut passed = 0;
    for (prompt, schema, right) in &tasks {
        match client
            .chat_json(&request(model, prompt, false), schema)
            .await
        {
            Ok(r) if right(&r.value) && !r.retried => passed += 1,
            Ok(_) | Err(ModelsError::MalformedAnswer { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    notes.push(format!(
        "structured outputs: {passed} of {} right first time",
        tasks.len()
    ));
    Ok(passed == tasks.len())
}

async fn tool_task(
    client: &OllamaClient,
    model: &str,
    notes: &mut Vec<String>,
) -> Result<bool, ModelsError> {
    let body = json!({
        "model": model,
        "stream": false,
        "think": false,
        "options": {"num_ctx": PROBE_CTX},
        "messages": [{"role": "user", "content": "What is the weather in Paris now? Use the tool."}],
        "tools": [{"type": "function", "function": {
            "name": "get_weather",
            "description": "The current weather in a city",
            "parameters": {"type": "object", "required": ["city"],
                           "properties": {"city": {"type": "string"}}}
        }}]
    });
    let v = client.post("/api/chat", body).await?;
    let call = &v["message"]["tool_calls"][0]["function"];
    let ok = call["name"] == "get_weather"
        && call["arguments"]["city"]
            .as_str()
            .is_some_and(|c| c.contains("Paris"));
    notes.push(format!(
        "tool calls: {}",
        if ok { "valid and correct" } else { "not valid" }
    ));
    Ok(ok)
}
