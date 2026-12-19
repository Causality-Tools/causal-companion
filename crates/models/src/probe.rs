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
        purpose: crate::ChatPurpose::Measure,
        model: model.to_string(),
        system: None,
        messages: vec![ChatMessage::user(prompt)],
        format: None,
        think,
        num_ctx: PROBE_CTX,
        max_reply: None,
    }
}

/// What a probe is measuring just now, in order: a person waits minutes for it, so each is told (S423).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    /// The model is loaded and one short answer timed.
    Speed,
    /// The harness's own forms, filled from short passages; and one tool call, where the host offers it.
    Forms,
    /// How many calls the host takes at once, at rising levels: the longest of them.
    AtOnce,
    /// A short passage rewritten at length.
    Writing,
}

impl Measure {
    pub const ALL: [Measure; 4] = [
        Measure::Speed,
        Measure::Forms,
        Measure::AtOnce,
        Measure::Writing,
    ];

    /// What is being measured, as the person sees it.
    pub fn words(self) -> &'static str {
        match self {
            Measure::Speed => "how fast it answers",
            Measure::Forms => "how well it fills in the app's forms",
            Measure::AtOnce => "how many calls it takes at once",
            Measure::Writing => "how it writes at length",
        }
    }
}

/// [`probe_telling`], telling no one.
pub async fn probe(client: &ModelClient, model: &str) -> Result<Probe, ModelsError> {
    probe_telling(client, model, &mut |_| {}).await
}

/// Measures one model on the client's host, telling `tell` each measure as it starts. Takes a few
/// calls; a model that cannot answer at all fails the probe with the call's own error.
///
/// The structured-output checks are answered from the response cache where the client has one; the
/// timed calls (loading the model, speed and thinking, parallel slots) always go to the host, since a
/// reply from the cache has no timing (S153).
pub async fn probe_telling(
    client: &ModelClient,
    model: &str,
    tell: &mut impl FnMut(Measure),
) -> Result<Probe, ModelsError> {
    tell(Measure::Speed);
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

    tell(Measure::Forms);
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
    tell(Measure::AtOnce);
    let (parallel_slots, tokens_per_second_at_once) =
        parallel_slots(&timed, model, &mut notes).await;
    // How it writes at length, last, so a model that cannot is still measured for everything else.
    tell(Measure::Writing);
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
            tokens_per_second_at_once,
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

/// What the measure of calls at once asks for (S326): a reply of a few hundred tokens, as real work
/// writes. A task answered in fifteen tokens gave sixteen to a host whose sixteen long replies finished
/// no sooner than its eight.
const PARALLEL_TASK: &str = "Explain in about 300 words, in plain paragraphs, how a canal lock raises a boat from the lower water to the higher.";

/// The most calls the host takes at once with gain (ADR 0064): one fixed task with a reply of real
/// length (S326) sent 1, 2, 4, 8 and 16 at a time (S323), each level read as the tokens all its calls
/// wrote in a second, and kept by [`slots_by`]'s rule. A measure that fails leaves one slot, with
/// why in the notes, and never fails the probe; the notes give every reading taken.
async fn parallel_slots(
    client: &ModelClient,
    model: &str,
    notes: &mut Vec<String>,
) -> (u32, Option<f32>) {
    let mut task = request(model, PARALLEL_TASK, false);
    task.num_ctx = PROBE_CTX;
    let rate = async |at_once: u32| -> Result<f64, ModelsError> {
        let started = Instant::now();
        let calls = (0..at_once).map(|_| client.chat_reply(&task));
        let mut tokens = 0u64;
        for r in futures_util::future::join_all(calls).await {
            let reply = r?;
            // A server that counts no tokens is read by its words, at four characters a token.
            tokens += match reply.usage.tokens_out {
                0 => (reply.text.chars().count() as u64).div_ceil(4).max(1),
                n => u64::from(n),
            };
        }
        Ok(tokens as f64 / started.elapsed().as_secs_f64().max(1e-3))
    };
    slots_by(rate, notes).await
}

/// Which level is kept, given `rate`, a reading of the tokens a second that many calls at once
/// write together. A level is kept when two readings of it both write a quarter more than the best
/// so far; a first reading with no gain is not taken again. One level with no gain does not end the
/// measure (S279): a model takes a different time over each call, so two at once can look no faster
/// than one on a host that takes eight. Two such levels in a row do end it, so a host that takes one
/// call at a time is sent neither eight nor sixteen. Apart from the clock, so the rule is tested by
/// its readings: a computer's own pauses are as long as a test host's short answers.
pub(crate) async fn slots_by(
    rate: impl AsyncFn(u32) -> Result<f64, ModelsError>,
    notes: &mut Vec<String>,
) -> (u32, Option<f32>) {
    let mut best = match rate(1).await {
        Ok(r) => (1, r),
        Err(e) => {
            notes.push(format!(
                "parallel: not measured ({}); one call at a time",
                e.measure_failure()
            ));
            return (1, None);
        }
    };
    let first = best.1;
    let mut readings = vec![format!("1 at once {first:.0}")];
    let mut misses = 0;
    for at_once in [2, 4, 8, 16] {
        let gains = |r: f64, best: f64| r >= best * 1.25;
        // Two readings, the second only when the first gains: one quick reading is not a gain.
        let read = match rate(at_once).await {
            Ok(a) if gains(a, best.1) => match rate(at_once).await {
                Ok(b) => {
                    readings.push(format!("{at_once} at once {a:.0} and {b:.0}"));
                    Ok(gains(b, best.1).then_some(a.min(b)))
                }
                Err(e) => Err(e),
            },
            Ok(a) => {
                readings.push(format!("{at_once} at once {a:.0}"));
                Ok(None)
            }
            Err(e) => Err(e),
        };
        match read {
            Ok(Some(r)) => {
                best = (at_once, r);
                misses = 0;
            }
            Ok(None) if misses == 0 => misses = 1,
            Ok(None) => break,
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
        "parallel readings, in tokens a second: {}",
        readings.join("; ")
    ));
    notes.push(format!(
        "parallel: {} at once, {:.0} tokens a second against {first:.0} one at a time",
        best.0, best.1
    ));
    (best.0, Some(best.1 as f32))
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
