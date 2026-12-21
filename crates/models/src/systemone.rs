//! System One decisions behind one small interface (System-One-First.md, The interface).
//! A decision model answers at a model host, through the gateway: Ollama's `/v1/systemone`, or a
//! decision service of its own at `/v1/decisions` (ADR 0125, ADR 0129). None runs in the app's own
//! model worker: that was parked, and no code for it was written.
//!
//! A request is a `state` and up to 64 named questions: a choice, a yes or no (`noul`), a score
//! over 2 to 10 levels, or a `locate`, which asks for the exact spans that answer. Each decision carries
//! probabilities and a confidence of `1 - H(p) / ln N`, which says how peaked the answer is, not how
//! often it is right.
//!
//! Every reply is checked before anything reads it (S359, System-One-First.md, The interface):
//! the ids asked for and no others, options that were offered, finite probabilities that sum to 1,
//! spans inside the state and equal to its text there, a reply within its size. A reply that fails a
//! check is an error, never a "no".

use crate::cache::{Asking, CallKey, SYSTEM_ONE_ROLE};
use crate::decisions::Provenance;
use crate::lanes::{HostQueue, Lane};
use crate::offsets;
use crate::{ModelClient, ModelsError, OllamaClient};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, OnceLock};

/// Characters a token, as the run fits its prompts (S122's `assumption`): a state over the model's context at
/// this rate is too long.
const CHARS_PER_TOKEN: usize = 3;
/// Tokens kept for the request's own framing beside the state and questions.
const FRAMING_TOKENS: usize = 256;

/// The most questions one request may ask.
pub const MAX_QUESTIONS: usize = 64;

/// How far a question's probabilities may be from summing to 1 (`assumption`): a host's own rounding and
/// no more. Past it the reply is refused, never made to fit.
pub const SUM_TOLERANCE: f64 = 1e-3;

/// A reply's size is bounded by its request's: the keys and legends it repeats, and this much beside.
const REPLY_ROOM_BYTES: usize = 16 * 1024;
/// How many times a request's own size its reply may run to, beside [`REPLY_ROOM_BYTES`].
const REPLY_TIMES_REQUEST: usize = 4;

/// One question about a state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// Pick one option; `criteria` maps each option's key to what it means.
    Choice {
        instructions: String,
        criteria: BTreeMap<String, String>,
    },
    /// Yes or no.
    Noul { instructions: String },
    /// A level on an ordered scale of 2 to 10 descriptions.
    Score {
        instructions: String,
        levels: Vec<String>,
    },
    /// The exact spans of the state that answer: what to find, in plain words. A capability of its
    /// own, asked in a request of its own ([`Capability::Locate`](crate::Capability)).
    Locate { instructions: String },
}

impl Question {
    /// Whether this asks for spans, which a host serves apart from decisions or not at all.
    pub fn is_locate(&self) -> bool {
        matches!(self, Question::Locate { .. })
    }

    fn kind(&self) -> &'static str {
        match self {
            Question::Choice { .. } => "choice",
            Question::Noul { .. } => "noul",
            Question::Score { .. } => "score",
            Question::Locate { .. } => "locate",
        }
    }
}

/// A verbatim span of the state. Offsets count characters, the project's own unit
/// ([`offsets`](crate::offsets) translates a host's), and `text` is the state's text there.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub score: f64,
    /// The unit its host counted the offsets in, as they were given: characters where the units
    /// agree. `start` and `end` are in characters whatever it is.
    pub unit: offsets::Unit,
}

/// One answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Choice {
        choice: String,
        probabilities: BTreeMap<String, f64>,
        confidence: f64,
    },
    /// The probability of yes, and its confidence.
    Noul { yes: f64, confidence: f64 },
    /// The expected level (0-based), its probabilities by level, and confidence.
    Score {
        score: f64,
        probabilities: BTreeMap<String, f64>,
        confidence: f64,
    },
    /// The spans that answer, best first as the host gave them; none when nothing in the state does.
    Locate { spans: Vec<Span> },
    /// The state is longer than the model reads: not a failure, and nothing was cut. The use takes
    /// its slower path.
    TooLong,
}

/// Answers by question name.
pub type Answers = BTreeMap<String, Answer>;

/// A System One decision model: at a model host, a mock or a replay.
pub trait DecisionModel {
    /// Every question's checked answer, or an error: never an answer made up for one that is missing.
    fn decide(
        &self,
        state: &str,
        questions: &BTreeMap<String, Question>,
    ) -> impl Future<Output = Result<Answers, ModelsError>> + Send;

    /// Who answers: the host, the model and its digest, the runtime, and whether it is a mock. Each
    /// request's own id is added to it as the request is made ([`Provenance::for_request`]).
    fn provenance(&self) -> Provenance;
}

/// The interface a host's decision model is asked through (S360). Found when the host is tested
/// and kept on its record, never tried a request at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Protocol {
    /// `/v1/systemone`, the model named in the request: Ollama's, and a decision server's beside it.
    #[default]
    SystemOne,
    /// `/v1/decisions`: a decision service of its own, which serves one model and takes no model's
    /// name in a request. It answers a few requests at once and refuses the next as one too many.
    Decisions,
}

impl Protocol {
    /// The address a request is posted to.
    pub fn path(self) -> &'static str {
        match self {
            Protocol::SystemOne => "/v1/systemone",
            Protocol::Decisions => "/v1/decisions",
        }
    }

    /// The protocol a record names by its path.
    pub fn from_path(path: &str) -> Option<Protocol> {
        [Protocol::SystemOne, Protocol::Decisions]
            .into_iter()
            .find(|p| p.path() == path)
    }
}

/// How many requests a decision service of its own is sent at once where its health address does not
/// say (`assumption`: what the first one deployed answered before it refused the next). A refusal
/// narrows it further.
pub const SERVICE_AT_ONCE: usize = 2;

/// How long the first request waits for a decision service to say how many it takes: a short
/// look, since it waits alone, and a host that could not say is asked again later.
const HEALTH_ASKED_WITHIN: std::time::Duration = std::time::Duration::from_secs(5);

/// How many times a request refused as one too many is sent again, each after a longer wait.
pub const BUSY_RETRIES: u32 = 4;

/// The wait before a refused request is sent again, times the tries so far.
const BUSY_WAIT: std::time::Duration = std::time::Duration::from_millis(250);

/// A decision model served at a host's `/v1/systemone` or `/v1/decisions`: Ollama's, a decision
/// server's beside it, or a decision service of its own (S360).
#[derive(Clone)]
pub struct OllamaSystemOne {
    client: ModelClient,
    model: String,
    /// The interface its host speaks, where its record says; none asks the host once.
    protocol: Option<Protocol>,
    /// The model's context in tokens, read from its host once; none when the host does not say.
    context: Arc<OnceLock<Option<u32>>>,
    /// What serves it, as its host's record says ("ollama 0.40.22"); none when not given.
    runtime: Option<String>,
    /// Whose work its requests are, on its host's queue (S363).
    lane: Lane,
    /// What its answers are reused on beyond the request itself (S363).
    reuse: Reuse,
    /// What the step asks about, where it names it (S394): a miss is told against its last call.
    about: Option<String>,
    /// The unit its host counts a span's offsets in, where a probe found it (S364); none tries each.
    unit: Option<offsets::Unit>,
    /// A test of the host itself: sent whatever the record of whether the model answers says, and
    /// leaving that record as it was (S372).
    testing: bool,
    /// The longest one request may take (S375): past it the request has no answer.
    limit: std::time::Duration,
    /// Where its requests' time goes (S449), counted wherever a clone of it is asked.
    spent: Arc<DecisionSpent>,
}

/// Where a decision model's requests spent their time (S449): waiting for a place on their host's
/// queue, and being answered by the host, in milliseconds, summed over the requests sent. A reply
/// from the cache adds to neither. Two counts: no request, reply, address or key is kept.
#[derive(Debug, Default)]
pub struct DecisionSpent {
    queued: std::sync::atomic::AtomicU64,
    answered: std::sync::atomic::AtomicU64,
}

impl DecisionSpent {
    /// Milliseconds its requests waited for their turn on a host's queue.
    pub fn queued_ms(&self) -> u64 {
        self.queued.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Milliseconds its hosts took to answer the requests sent.
    pub fn answered_ms(&self) -> u64 {
        self.answered.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn add(count: &std::sync::atomic::AtomicU64, since: std::time::Instant) {
        let took = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
        count.fetch_add(took, std::sync::atomic::Ordering::Relaxed);
    }
}

/// What a decision is asked under beyond its request (S363). Since S395 (ADR 0131) only the
/// quantisation is in its key, with the request and the model's digest: the same request to the same
/// model is answered from the cache whatever the task, source revision, ontology or lines. The task
/// names the step a miss is counted under (S394); the rest find a reply kept before S395.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reuse {
    /// The use that asks: "skim", "rerank".
    pub task: Option<String>,
    /// The revision of the source the state was taken from.
    pub source: Option<String>,
    /// The version of the ontology the questions were built from.
    pub ontology: Option<String>,
    /// The lines the answer is read at.
    pub calibration: Option<String>,
    /// The model's quantisation, as its host's record says.
    pub quantisation: Option<String>,
}

impl OllamaSystemOne {
    pub fn new(client: OllamaClient, model: impl Into<String>) -> Self {
        Self::over(ModelClient::Ollama(client), model)
    }

    /// The same over a host of either kind.
    pub fn over(client: ModelClient, model: impl Into<String>) -> Self {
        Self {
            client,
            model: model.into(),
            protocol: None,
            context: Arc::new(OnceLock::new()),
            runtime: None,
            lane: Lane::default(),
            reuse: Reuse::default(),
            about: None,
            unit: None,
            testing: false,
            limit: crate::DECISION_TIMEOUT,
            spent: Arc::default(),
        }
    }

    /// The same, the time of its requests counted into `spent` (S449): what a run reads to tell a
    /// step's wait for the host from the host's own time.
    pub fn counting_into(mut self, spent: Arc<DecisionSpent>) -> Self {
        self.spent = spent;
        self
    }

    /// The same, giving each request at most `limit`.
    pub fn within(mut self, limit: std::time::Duration) -> Self {
        self.limit = limit;
        self
    }

    /// The same, asked through the interface its host's record names (S360), so the host is not
    /// asked which it speaks.
    pub fn speaking(mut self, protocol: Protocol) -> Self {
        self.protocol = Some(protocol);
        self
    }

    /// The interface the host speaks: its record's, else Ollama's own for an Ollama, else what the
    /// host's list of models says, asked once a process for each model on each host.
    async fn protocol(&self) -> Protocol {
        static FOUND: OnceLock<
            std::sync::Mutex<std::collections::HashMap<(String, String), Protocol>>,
        > = OnceLock::new();
        if let Some(p) = self.protocol {
            return p;
        }
        let ModelClient::OpenAi(c) = &self.client else {
            return Protocol::SystemOne;
        };
        let key = (self.client.host().base_url.clone(), self.model.clone());
        let found = FOUND.get_or_init(Default::default);
        if let Some(p) = found.lock().unwrap_or_else(|p| p.into_inner()).get(&key) {
            return *p;
        }
        // A host that cannot be read just now is asked again by the next request.
        let Ok(models) = c.models().await else {
            return Protocol::SystemOne;
        };
        let protocol = match models.iter().find(|m| m.id == self.model) {
            Some(m) if !m.decides.is_empty() => Protocol::Decisions,
            _ => Protocol::SystemOne,
        };
        found
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key, protocol);
        protocol
    }

    /// The same, for a test of the host itself (S372): a request is sent whether or not the model
    /// was marked as not answering, and what it hears changes no record.
    pub fn testing_the_host(mut self) -> Self {
        self.testing = true;
        self
    }

    /// The same, its host known to count a span's offsets in `unit` (S364): a span is placed in that
    /// unit alone, so a repeat of the same words is never taken for another.
    pub fn counting(mut self, unit: offsets::Unit) -> Self {
        self.unit = Some(unit);
        self
    }

    /// The same, its requests a map's: on its host's queue a person's question goes ahead of them.
    pub fn for_mapping(mut self) -> Self {
        self.lane = Lane::Mapping;
        self
    }

    /// The same, asked for one use: its answers are reused for that use alone.
    pub fn for_task(mut self, task: impl Into<String>) -> Self {
        self.reuse.task = Some(task.into());
        self
    }

    /// The same, asked about a source at one revision.
    pub fn at_revision(mut self, source: impl Into<String>) -> Self {
        self.reuse.source = Some(source.into());
        self
    }

    /// The same, its questions built from one version of the ontology.
    pub fn under_ontology(mut self, version: impl Into<String>) -> Self {
        self.reuse.ontology = Some(version.into());
        self
    }

    /// The same, asking about one thing the step names, such as a passage or a pair: a miss is told
    /// against the step's last call about it (S394). Kept as a hash, never as text.
    pub fn about(mut self, subject: impl Into<String>) -> Self {
        self.about = Some(subject.into());
        self
    }

    /// The same, its answers read at these lines.
    pub fn calibrated(mut self, lines: impl Into<String>) -> Self {
        self.reuse.calibration = Some(lines.into());
        self
    }

    /// The same, saying the model's quantisation.
    pub fn quantised(mut self, quantisation: impl Into<String>) -> Self {
        self.reuse.quantisation = Some(quantisation.into());
        self
    }

    /// What an answer was reused on beyond the request, the model and its digest before S395 (S363):
    /// now only in the key a reply kept before S395 is found by.
    fn reused_on(&self) -> Value {
        let caching = self.client.caching();
        serde_json::json!({
            "task": self.reuse.task,
            "source": self.reuse.source,
            "ontology": self.reuse.ontology,
            "calibration": self.reuse.calibration,
            "quantisation": self.reuse.quantisation,
            "runtime": self.runtime.as_deref().unwrap_or(self.client.kind().key()),
            "project": self.client.project(),
            "private": caching.private,
        })
    }

    /// The same, saying what serves the model, for each outcome's record.
    pub fn served_by(mut self, runtime: impl Into<String>) -> Self {
        self.runtime = Some(runtime.into());
        self
    }

    /// The model asked.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// The same, with the model's context known, so its host is not asked.
    pub fn with_context(self, tokens: u32) -> Self {
        let context = OnceLock::new();
        let _ = context.set(Some(tokens));
        Self {
            context: Arc::new(context),
            ..self
        }
    }

    /// The model's context in tokens, asked of its host the first time.
    async fn context(&self) -> Option<u32> {
        if let Some(c) = self.context.get() {
            return *c;
        }
        let read = self
            .client
            .show(&self.model)
            .await
            .ok()
            .and_then(|d| d.context_length);
        *self.context.get_or_init(|| read)
    }

    /// The request body for these questions, as Ollama's interface takes it.
    pub fn body(&self, state: &str, questions: &BTreeMap<String, Question>) -> Value {
        self.body_for(Protocol::SystemOne, state, questions)
    }

    /// The request body as `protocol` takes it: a decision service of its own serves one model
    /// and refuses a request that names one.
    fn body_for(
        &self,
        protocol: Protocol,
        state: &str,
        questions: &BTreeMap<String, Question>,
    ) -> Value {
        let mut body = crate::decisions::request(&self.model, state, questions);
        if protocol == Protocol::Decisions
            && let Some(fields) = body.as_object_mut()
        {
            fields.remove("model");
        }
        body
    }
}

/// `1 - H(p) / ln N`: 1 when one candidate has it all, 0 when all are equal.
pub fn confidence(probabilities: &[f64]) -> f64 {
    let n = probabilities.len();
    if n < 2 {
        return 1.0;
    }
    let h: f64 = probabilities
        .iter()
        .filter(|p| **p > 0.0)
        .map(|p| -p * p.ln())
        .sum();
    1.0 - h / (n as f64).ln()
}

/// The candidate with the most probability; the first by name when two tie.
fn top(probabilities: &BTreeMap<String, f64>) -> Option<String> {
    probabilities
        .iter()
        .fold(None::<(&String, f64)>, |best, (k, p)| match best {
            Some((_, b)) if b >= *p => best,
            _ => Some((k, *p)),
        })
        .map(|(k, _)| k.clone())
}

/// Whether the state and its questions run past `context` tokens at [`CHARS_PER_TOKEN`].
fn reads_past(state: &str, questions: &BTreeMap<String, Question>, context: u32) -> bool {
    let asked: usize = questions
        .iter()
        .map(|(name, q)| {
            name.chars().count()
                + match q {
                    Question::Choice {
                        instructions,
                        criteria,
                    } => {
                        instructions.chars().count()
                            + criteria
                                .iter()
                                .map(|(k, v)| k.chars().count() + v.chars().count())
                                .sum::<usize>()
                    }
                    Question::Noul { instructions } | Question::Locate { instructions } => {
                        instructions.chars().count()
                    }
                    Question::Score {
                        instructions,
                        levels,
                    } => {
                        instructions.chars().count()
                            + levels.iter().map(|l| l.chars().count()).sum::<usize>()
                    }
                }
        })
        .sum();
    let tokens = (state.chars().count() + asked).div_ceil(CHARS_PER_TOKEN) + FRAMING_TOKENS;
    tokens > context as usize
}

/// A host's refusal that says the input is past what the model reads: its words, or the status Ollama
/// gives a request over its size (413).
fn refused_as_too_long(e: &ModelsError) -> bool {
    matches!(e, ModelsError::HostRefused { status, said, .. }
        if *status == 413 || { let s = said.to_lowercase(); s.contains("too long") || s.contains("exceeds max_length") || s.contains("-token limit") || (s.contains("context") && s.contains("exceed")) })
}

/// A host's refusal of a kind of question it does not serve (Ollama: `type must be choice, noul, or
/// score`; a decision service: the request "violates the model schema"), as against a request it
/// could not read. Read only of a request for spans, whose other questions are none.
fn refused_the_kind(e: &ModelsError) -> bool {
    matches!(e, ModelsError::HostRefused { status: 400, said, .. }
        if { let s = said.to_lowercase(); s.contains("type must be") || s.contains("violates the model schema") })
}

/// A host's refusal of a request as one too many for it just now (429): it is answering, and the
/// request may be sent again.
fn refused_as_busy(e: &ModelsError) -> bool {
    matches!(e, ModelsError::HostRefused { status: 429, .. })
}

/// A probability as the reply gave it: a finite number from 0 to 1.
fn probability(v: &Value, what: &str) -> Result<f64, String> {
    let p = v
        .as_f64()
        .filter(|p| p.is_finite())
        .ok_or_else(|| format!("{what} is not a finite number"))?;
    if !(-SUM_TOLERANCE..=1.0 + SUM_TOLERANCE).contains(&p) {
        return Err(format!("{what} is {p}, outside 0 to 1"));
    }
    Ok(p.clamp(0.0, 1.0))
}

/// A question's probabilities, each for a candidate that was offered, finite, and summing to 1 within
/// [`SUM_TOLERANCE`]. Nothing is made to fit: a reply that fails is refused.
fn probabilities(v: &Value, offered: &[&str]) -> Result<BTreeMap<String, f64>, String> {
    let given = v.as_object().ok_or("it gives no probabilities")?;
    let mut out = BTreeMap::new();
    for (k, p) in given {
        if !offered.contains(&k.as_str()) {
            return Err(format!("`{k}` was not offered"));
        }
        out.insert(
            k.clone(),
            probability(p, &format!("the probability of `{k}`"))?,
        );
    }
    let sum: f64 = out.values().sum();
    if (sum - 1.0).abs() > SUM_TOLERANCE {
        return Err(format!("its probabilities sum to {sum}, not 1"));
    }
    Ok(out)
}

/// The reply's confidence where it gives one, finite; else `1 - H(p) / ln N` of the probabilities.
fn confidence_of(given: &Value, probs: &BTreeMap<String, f64>) -> Result<f64, String> {
    match given {
        Value::Null => Ok(confidence(&probs.values().copied().collect::<Vec<_>>())),
        v => v
            .as_f64()
            .filter(|c| c.is_finite())
            .ok_or_else(|| "its confidence is not a finite number".to_string()),
    }
}

/// One answer, checked against its question and the state: `Err` says what is wrong with it.
fn answer(
    v: &Value,
    question: &Question,
    state: &str,
    unit: Option<offsets::Unit>,
) -> Result<Answer, String> {
    if !v.is_object() {
        return Err("it has no answer".into());
    }
    let too_long = v["too_long"] == true
        || v["error"]
            .as_str()
            .is_some_and(|e| e.to_lowercase().contains("too long"));
    if too_long {
        return Ok(Answer::TooLong);
    }
    let kind = v["type"].as_str().ok_or("it does not say its type")?;
    if kind != question.kind() {
        return Err(format!(
            "it is a `{kind}`, and a `{}` was asked",
            question.kind()
        ));
    }
    match question {
        Question::Choice { criteria, .. } => {
            let offered: Vec<&str> = criteria.keys().map(String::as_str).collect();
            let probs = probabilities(&v["probabilities"], &offered)?;
            let best = top(&probs).ok_or("it gives no probabilities")?;
            let choice = match v["choice"].as_str() {
                None => best,
                Some(c) if !offered.contains(&c) => {
                    return Err(format!("its choice `{c}` was not offered"));
                }
                // The reply's own choice stands when it is as probable as any: a tie is the host's to break.
                Some(c) if probs.get(c).copied().unwrap_or(0.0) + 1e-9 >= probs[&best] => {
                    c.to_string()
                }
                Some(c) => {
                    return Err(format!("its choice `{c}` is not its most probable option"));
                }
            };
            Ok(Answer::Choice {
                choice,
                confidence: confidence_of(&v["confidence"], &probs)?,
                probabilities: probs,
            })
        }
        Question::Noul { .. } => {
            let yes = probability(&v["noul"], "the probability of yes")?;
            Ok(Answer::Noul {
                yes,
                confidence: confidence(&[yes, 1.0 - yes]),
            })
        }
        Question::Score { levels, .. } => {
            let keys: Vec<String> = (0..levels.len()).map(|i| i.to_string()).collect();
            let offered: Vec<&str> = keys.iter().map(String::as_str).collect();
            let probs = probabilities(&v["probabilities"], &offered)?;
            let score = v["score"]
                .as_f64()
                .filter(|s| s.is_finite())
                .ok_or("its score is not a finite number")?;
            let last = (levels.len() - 1) as f64;
            if !(-SUM_TOLERANCE..=last + SUM_TOLERANCE).contains(&score) {
                return Err(format!("its score is {score}, outside 0 to {last}"));
            }
            Ok(Answer::Score {
                score: score.clamp(0.0, last),
                confidence: confidence_of(&v["confidence"], &probs)?,
                probabilities: probs,
            })
        }
        Question::Locate { .. } => {
            let given = v["spans"].as_array().ok_or("it gives no spans")?;
            let mut spans = Vec::with_capacity(given.len());
            let mut misplaced = None;
            for g in given {
                let at = |key: &str| {
                    g[key]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or_else(|| format!("a span has no whole-number `{key}`"))
                };
                let text = g["text"].as_str().ok_or("a span has no text")?;
                let score = g["score"]
                    .as_f64()
                    .filter(|s| s.is_finite())
                    .ok_or("a span's score is not a finite number")?;
                let (start, end) = (at("start")?, at("end")?);
                // Translated once, here, to the project's characters; a span that is not the state's
                // own text at its place in any unit is dropped (never searched for elsewhere), and
                // only that span (S388): the reply is refused when none of its spans places.
                let Some(placed) = offsets::place_in(state, start, end, text, unit) else {
                    misplaced.get_or_insert((start, end));
                    continue;
                };
                spans.push(Span {
                    start: placed.start,
                    end: placed.end,
                    text: text.to_string(),
                    score,
                    unit: placed.unit,
                });
            }
            if let (true, Some((start, end))) = (spans.is_empty(), misplaced) {
                return Err(format!(
                    "a span at {start} to {end} is outside the text or not equal to it there"
                ));
            }
            Ok(Answer::Locate { spans })
        }
    }
}

/// A reply's answers, checked whole (S359): an answer for every question asked and for no other, each
/// one checked against its question. `Err` is in plain words, for [`ModelsError::BadAnswer`].
pub fn checked(
    reply: &Value,
    state: &str,
    questions: &BTreeMap<String, Question>,
) -> Result<Answers, String> {
    checked_in(reply, state, questions, None)
}

/// [`checked`] for a host whose unit of offsets is known (S364): a span is placed in that unit alone.
pub fn checked_in(
    reply: &Value,
    state: &str,
    questions: &BTreeMap<String, Question>,
    unit: Option<offsets::Unit>,
) -> Result<Answers, String> {
    let answers = reply["answers"].as_object().ok_or("it holds no answers")?;
    if let Some(extra) = answers.keys().find(|k| !questions.contains_key(*k)) {
        return Err(format!("an answer to `{extra}`, which was not asked"));
    }
    let mut out = Answers::new();
    for (name, q) in questions {
        let v = answers
            .get(name)
            .ok_or_else(|| format!("no usable answer to `{name}`"))?;
        let a = answer(v, q, state, unit)
            .map_err(|why| format!("no usable answer to `{name}`: {why}"))?;
        out.insert(name.clone(), a);
    }
    Ok(out)
}

/// The most bytes a reply to this request may run to.
fn reply_limit(body: &Value) -> usize {
    REPLY_ROOM_BYTES + REPLY_TIMES_REQUEST * body.to_string().len()
}

impl DecisionModel for OllamaSystemOne {
    /// Each request that reaches the cache or its host is traced, with its step (S398).
    async fn decide(
        &self,
        state: &str,
        questions: &BTreeMap<String, Question>,
    ) -> Result<Answers, ModelsError> {
        let from = std::sync::Mutex::new(None);
        let out = self.decided(state, questions, &from).await;
        let from = *from.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(from) = from
            && let Some(cache) = &self.client.caching().cache
        {
            let role = match questions.values().any(|q| q.is_locate()) {
                true => "locate",
                false => SYSTEM_ONE_ROLE,
            };
            let step = self.reuse.task.as_deref().unwrap_or(SYSTEM_ONE_ROLE);
            let answered = match out {
                Ok(_) => from,
                Err(_) => crate::Answered::Failed,
            };
            cache.traced(crate::Traced::decision(role, step, &self.model, answered));
        }
        out
    }

    fn provenance(&self) -> Provenance {
        self.provenance_of()
    }
}

impl OllamaSystemOne {
    /// [`DecisionModel::decide`], saying in `from` where the answer came from once the request
    /// reached the cache or its host.
    async fn decided(
        &self,
        state: &str,
        questions: &BTreeMap<String, Question>,
        from: &std::sync::Mutex<Option<crate::Answered>>,
    ) -> Result<Answers, ModelsError> {
        let came = |answered: crate::Answered| {
            *from.lock().unwrap_or_else(|p| p.into_inner()) = Some(answered);
        };
        let bad = |detail: String| ModelsError::BadAnswer {
            host: self.client.host().id.clone(),
            detail,
        };
        if questions.is_empty() || questions.len() > MAX_QUESTIONS {
            return Err(bad(format!(
                "a decision asks 1 to {MAX_QUESTIONS} questions, not {}",
                questions.len()
            )));
        }
        // Spans are asked in a request of their own: a host that does not serve them refuses the
        // whole request, the decisions with it.
        let locates = questions.values().filter(|q| q.is_locate()).count();
        if locates > 0 && locates < questions.len() {
            return Err(bad(
                "a request asks for spans or for decisions, not both".to_string()
            ));
        }
        // A state past the model's context is "too long" for every question, never sent to be cut.
        let too_long = || {
            questions
                .keys()
                .map(|name| (name.clone(), Answer::TooLong))
                .collect::<Answers>()
        };
        if let Some(context) = self.context().await
            && reads_past(state, questions, context)
        {
            return Ok(too_long());
        }
        let protocol = self.protocol().await;
        let body = self.body_for(protocol, state, questions);
        let read = |v: &Value| -> Result<Answers, ModelsError> {
            let size = v.to_string().len();
            let limit = reply_limit(&body);
            if size > limit {
                return Err(bad(format!(
                    "the reply is {size} bytes, over the {limit} this request allows"
                )));
            }
            checked_in(v, state, questions, self.unit).map_err(bad)
        };
        // A decision is kept once every question has a usable answer (S153).
        let caching = self.client.caching();
        let reused_on = self.reused_on();
        // A decision is keyed by its request and the model with its digest and quantisation alone
        // (S395, ADR 0131); its step is its task, and it is about what the step names, else its state
        // (S394).
        let cached = caching
            .cache
            .clone()
            .filter(|_| !caching.skip_lookup)
            .map(|cache| {
                let key = CallKey {
                    call: "decision",
                    model: &self.model,
                    digest: caching.digest.as_deref(),
                    quantisation: self.reuse.quantisation.as_deref(),
                    request: &body,
                    host_kind: self.client.kind().key(),
                    address: &self.client.host().base_url,
                    decision: Some(&reused_on),
                };
                let step = self.reuse.task.as_deref().unwrap_or(SYSTEM_ONE_ROLE);
                let about = self.about.as_deref();
                let asking = Asking::of(
                    &key,
                    self.client.project(),
                    caching.private,
                    SYSTEM_ONE_ROLE,
                    step,
                    about,
                );
                (cache, asking)
            });
        if let Some((cache, asking)) = &cached
            && let Some(v) = cache.reply(asking)
            && let Ok(out) = read(&v)
        {
            cache.answered_from(asking);
            came(crate::Answered::Cache);
            return Ok(out);
        }
        came(crate::Answered::Host);
        // A model that has failed a run of requests is not asked again for a while (S372): the
        // request fails at once, and what was kept from before has already been served above.
        let queue = HostQueue::of(&self.client.host().base_url);
        let heard = |answered: bool| {
            if !self.testing {
                queue.heard(&self.model, answered);
            }
        };
        if !self.testing && !queue.answers(&self.model) {
            crate::trace!(
                "{}: not sent, {} is marked as not answering",
                self.reuse.task.as_deref().unwrap_or("a decision"),
                self.model
            );
            return Err(ModelsError::DecisionAway {
                host: self.client.host().id.clone(),
                model: self.model.clone(),
            });
        }
        if let Some((cache, asking)) = &cached {
            cache.missed(asking);
        }
        if protocol == Protocol::Decisions {
            queue
                .at_most_as_told(async {
                    match &self.client {
                        ModelClient::OpenAi(c) => {
                            match c.decision_service_said(HEALTH_ASKED_WITHIN).await {
                                Ok(said) => {
                                    Some(said.and_then(|s| s.at_once).unwrap_or(SERVICE_AT_ONCE))
                                }
                                Err(e) => {
                                    crate::trace!(
                                        "queue {}: asking the host how many it takes, {}",
                                        self.client.host().id,
                                        cc_catalogue::Catalogued::entry(&e).problem
                                    );
                                    None
                                }
                            }
                        }
                        ModelClient::Ollama(_) => Some(SERVICE_AT_ONCE),
                    }
                })
                .await;
        }
        // Its turn on the host's queue (S363): a person's question ahead of mapping. Given up here,
        // by a Stop or a deadline, or where the queue is jammed, the request leaves the queue and is
        // never sent. A host that refuses it as one too many has answered, and is not failing: the
        // queue narrows, and the request takes a place again after a wait, a bounded number of
        // times (S360).
        let mut tries = 0;
        let sent = loop {
            let waiting = std::time::Instant::now();
            let place = match queue.enter(self.lane).await {
                Ok(place) => place,
                Err(jammed) => {
                    return Err(ModelsError::QueueJammed {
                        host: self.client.host().id.clone(),
                        // At least as long as a jam takes, also for a request that found
                        // the queue jammed already.
                        secs: jammed.waited.max(crate::JAMMED_AFTER).as_secs(),
                    });
                }
            };
            DecisionSpent::add(&self.spent.queued, waiting);
            let asking = std::time::Instant::now();
            let sent = self
                .client
                .post_within(self.limit, protocol.path(), body.clone())
                .await;
            DecisionSpent::add(&self.spent.answered, asking);
            crate::trace!(
                "{} ({:?}): a place after {} ms, {} in {} ms",
                self.reuse.task.as_deref().unwrap_or("a decision"),
                self.lane,
                asking.duration_since(waiting).as_millis(),
                match &sent {
                    Ok(_) => "answered",
                    Err(e) => cc_catalogue::Catalogued::entry(e).problem,
                },
                asking.elapsed().as_millis()
            );
            drop(place);
            match sent {
                Err(e) if refused_as_busy(&e) && tries < BUSY_RETRIES => {
                    tries += 1;
                    queue.narrow();
                    tokio::time::sleep(BUSY_WAIT * tries).await;
                }
                other => break other,
            }
        };
        let v = match sent {
            Ok(v) => v,
            Err(e) if refused_as_busy(&e) => {
                heard(true);
                return Err(e);
            }
            Err(e) if refused_as_too_long(&e) => {
                heard(true);
                return Ok(too_long());
            }
            Err(e) if locates > 0 && refused_the_kind(&e) => {
                heard(true);
                return Err(ModelsError::DecisionNotServed {
                    host: self.client.host().id.clone(),
                    model: self.model.clone(),
                    capability: crate::Capability::Locate,
                });
            }
            Err(e) => {
                if e.is_no_answer() {
                    heard(false);
                }
                return Err(e);
            }
        };
        heard(true);
        let out = read(&v)?;
        if let Some((cache, asking)) = &cached {
            cache.keep(asking, &v);
        }
        Ok(out)
    }

    fn provenance_of(&self) -> Provenance {
        Provenance {
            host: self.client.host().id.clone(),
            model: self.model.clone(),
            digest: self.client.caching().digest.clone(),
            runtime: self
                .runtime
                .clone()
                .unwrap_or_else(|| self.client.kind().key().to_string()),
            request: String::new(),
            mocked: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HostConfig;
    use cc_egress::testing::StubServer;
    use cc_egress::{EgressConfig, Gateway, HostPort, OutboundLog};
    use serde_json::json;

    fn questions() -> BTreeMap<String, Question> {
        BTreeMap::from([
            (
                "late".to_string(),
                Question::Noul {
                    instructions: "Was something late?".into(),
                },
            ),
            (
                "topic".to_string(),
                Question::Choice {
                    instructions: "What is this about?".into(),
                    criteria: BTreeMap::from([
                        ("delivery".into(), "Parcels, post and couriers".into()),
                        ("weather".into(), "Weather".into()),
                    ]),
                },
            ),
            (
                "clear".to_string(),
                Question::Score {
                    instructions: "How clear is the cause?".into(),
                    levels: vec!["unclear".into(), "clear".into()],
                },
            ),
        ])
    }

    fn client(url: &str) -> OllamaClient {
        let gw = Gateway::new(
            EgressConfig {
                model_hosts: vec![HostPort::from_url(url).unwrap()],
                ..EgressConfig::default()
            },
            OutboundLog::memory().0,
        )
        .unwrap();
        OllamaClient::new(
            gw,
            HostConfig {
                id: "local".into(),
                base_url: url.to_string(),
                trusted_for_private: true,
                api_key: None,
            },
        )
    }

    #[test]
    fn confidence_is_one_minus_normalised_entropy() {
        assert!((confidence(&[1.0, 0.0]) - 1.0).abs() < 1e-9);
        assert!(confidence(&[0.5, 0.5]).abs() < 1e-9);
        assert!(confidence(&[0.9, 0.1]) > 0.5);
    }

    /// S389: a decision asks 1 to 64 questions, refused before anything is sent.
    #[tokio::test]
    async fn a_decision_asks_one_to_sixty_four_questions() {
        let s1 = OllamaSystemOne::over(
            ModelClient::Ollama(client("http://127.0.0.1:9")),
            "pplx-decider-flash:4b",
        );
        let none = s1.decide("A state.", &BTreeMap::new()).await.unwrap_err();
        assert!(
            matches!(&none, ModelsError::BadAnswer { detail, .. }
                if detail == "a decision asks 1 to 64 questions, not 0"),
            "{none:?}"
        );
        let many: BTreeMap<String, Question> = (0..=MAX_QUESTIONS)
            .map(|i| {
                (
                    format!("q{i}"),
                    Question::Noul {
                        instructions: "Was something late?".into(),
                    },
                )
            })
            .collect();
        let over = s1.decide("A state.", &many).await.unwrap_err();
        assert!(
            matches!(&over, ModelsError::BadAnswer { detail, .. }
                if detail == "a decision asks 1 to 64 questions, not 65"),
            "{over:?}"
        );
    }

    #[tokio::test]
    async fn the_fallback_asks_ollama_and_reads_each_answer() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            200,
            &json!({"model": "d1:2b", "answers": {
                "late": {"type": "noul", "noul": 0.97},
                "topic": {"type": "choice", "choice": "delivery",
                          "probabilities": {"delivery": 0.99, "weather": 0.01}, "confidence": 0.92},
                "clear": {"type": "score", "score": 0.8,
                          "probabilities": {"0": 0.2, "1": 0.8}, "confidence": 0.28}
            }}),
        );
        let s1 = OllamaSystemOne::new(client(&stub.url()), "d1:2b");
        let a = s1
            .decide("The parcel was late.", &questions())
            .await
            .unwrap();
        assert!(matches!(a["late"], Answer::Noul { yes, .. } if yes > 0.9));
        assert!(matches!(&a["topic"], Answer::Choice { choice, .. } if choice == "delivery"));
        assert!(matches!(a["clear"], Answer::Score { score, .. } if score > 0.5));
        let sent = stub
            .requests()
            .into_iter()
            .find(|r| r.path == "/v1/systemone")
            .expect("asked")
            .json();
        assert_eq!(
            sent["questions"]["clear"]["criteria"],
            json!(["unclear", "clear"])
        );
        assert_eq!(sent["questions"]["topic"]["type"], "choice");
    }

    /// S449: the time a request's host takes to answer is counted for whoever reads it, wherever
    /// a clone of the client asks; the counts hold two numbers and nothing of the request.
    #[tokio::test]
    async fn a_requests_time_on_its_host_is_counted() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            200,
            &json!({"answers": {"late": {"type": "noul", "noul": 0.9}}}),
        );
        stub.hold("/v1/systemone", 40);
        let spent = Arc::new(DecisionSpent::default());
        let s1 = OllamaSystemOne::new(client(&stub.url()), "d1:2b").counting_into(spent.clone());
        let asked: BTreeMap<String, Question> = [(
            "late".to_string(),
            Question::Noul {
                instructions: "Was something late?".into(),
            },
        )]
        .into();
        assert_eq!((spent.queued_ms(), spent.answered_ms()), (0, 0));
        s1.clone()
            .decide("The parcel was late.", &asked)
            .await
            .unwrap();
        let once = spent.answered_ms();
        assert!(once >= 40, "the host's time: {once} ms");
        s1.decide("The parcel was late again.", &asked)
            .await
            .unwrap();
        assert!(spent.answered_ms() >= once + 40, "summed over requests");
        assert_eq!(format!("{spent:?}").matches("late").count(), 0);
    }

    /// S020, S359: probabilities that sum to 1 are read as given, the choice is the top candidate, and
    /// confidence is `1 - H(p) / ln N` where the host gives none.
    #[tokio::test]
    async fn probabilities_are_read_as_given_and_the_choice_is_the_top_candidate() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            200,
            &json!({"answers": {
                "late": {"type": "noul", "noul": 0.75},
                "topic": {"type": "choice", "probabilities": {"delivery": 0.75, "weather": 0.25}},
                "clear": {"type": "score", "score": 0.5, "probabilities": {"0": 0.5, "1": 0.5}}
            }}),
        );
        let a = OllamaSystemOne::new(client(&stub.url()), "d1:2b")
            .decide("The parcel was late.", &questions())
            .await
            .unwrap();
        let Answer::Choice {
            choice,
            probabilities,
            confidence: c,
        } = &a["topic"]
        else {
            panic!("a choice");
        };
        assert_eq!(choice, "delivery", "the top candidate");
        assert!((probabilities["delivery"] - 0.75).abs() < 1e-9);
        assert!((c - confidence(&[0.75, 0.25])).abs() < 1e-9);
        let Answer::Score {
            probabilities,
            confidence: c,
            ..
        } = &a["clear"]
        else {
            panic!("a score");
        };
        assert!((probabilities.values().sum::<f64>() - 1.0).abs() < 1e-9);
        assert!(c.abs() < 1e-9, "two equal levels: no confidence");
    }

    /// S359: probabilities that do not sum to 1 are refused, never made to fit (S020 made them fit).
    #[tokio::test]
    async fn probabilities_that_do_not_sum_are_refused_not_made_to_fit() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            200,
            &json!({"answers": {
                "late": {"type": "noul", "noul": 0.75},
                "topic": {"type": "choice", "choice": "weather",
                          "probabilities": {"delivery": 0.6, "weather": 0.2}},
                "clear": {"type": "score", "score": 0.5, "probabilities": {"0": 0.5, "1": 0.5}}
            }}),
        );
        let err = OllamaSystemOne::new(client(&stub.url()), "d1:2b")
            .decide("The parcel was late.", &questions())
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("no usable answer to `topic`: its probabilities sum to 0.8"),
            "{err}"
        );
    }

    /// S359: a host that serves no spans refuses the kind of question; that is "Locate is not served",
    /// its own failure, and a request never mixes spans with decisions.
    #[tokio::test]
    async fn a_host_that_serves_no_spans_says_locate_is_not_served() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            400,
            &json!({"error": "question \"who\": type must be choice, noul, or score"}),
        );
        let s1 = OllamaSystemOne::new(client(&stub.url()), "d1:2b").with_context(8192);
        let who = BTreeMap::from([(
            "who".to_string(),
            Question::Locate {
                instructions: "The person who signed".into(),
            },
        )]);
        let err = s1.decide("Maria Keller signed.", &who).await.unwrap_err();
        assert!(
            matches!(&err, ModelsError::DecisionNotServed { capability, .. } if *capability == crate::Capability::Locate),
            "{err:?}"
        );
        let mut mixed = questions();
        mixed.extend(who);
        let before = stub.requests().len();
        let err = s1.decide("Maria Keller signed.", &mixed).await.unwrap_err();
        assert!(
            err.to_string().contains("spans or for decisions, not both"),
            "{err}"
        );
        assert_eq!(stub.requests().len(), before, "nothing sent");
    }

    /// S359: Ollama answers 413 to a request over its size; that is "too long", as its words are.
    #[tokio::test]
    async fn a_request_over_the_hosts_size_answers_too_long() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            413,
            &json!({"error": "request body too large"}),
        );
        let a = OllamaSystemOne::new(client(&stub.url()), "d1:2b")
            .with_context(8192)
            .decide("The parcel was late.", &questions())
            .await
            .unwrap();
        assert!(a.values().all(|x| *x == Answer::TooLong), "{a:?}");
    }

    /// S359: a reply far larger than its request allows is refused before it is read.
    #[tokio::test]
    async fn a_reply_over_its_size_is_refused() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            200,
            &json!({"answers": {
                "late": {"type": "noul", "noul": 0.75},
                "topic": {"type": "choice", "probabilities": {"delivery": 0.75, "weather": 0.25}},
                "clear": {"type": "score", "score": 0.5, "probabilities": {"0": 0.5, "1": 0.5}}
            }, "padding": "x".repeat(64 * 1024)}),
        );
        let err = OllamaSystemOne::new(client(&stub.url()), "d1:2b")
            .with_context(8192)
            .decide("The parcel was late.", &questions())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("bytes, over the"), "{err}");
    }

    /// S020: a state longer than the model's context is "too long" for every question, and nothing is
    /// sent to be cut; the context is read from the host once.
    #[tokio::test]
    async fn a_state_past_the_models_context_is_too_long_and_never_sent() {
        let stub = StubServer::start().await.unwrap();
        let s1 = OllamaSystemOne::new(client(&stub.url()), "d1:2b").with_context(512);
        let long = "The parcel was late. ".repeat(100);
        let a = s1.decide(&long, &questions()).await.unwrap();
        assert!(a.values().all(|x| *x == Answer::TooLong), "{a:?}");
        assert!(stub.requests().is_empty(), "nothing sent");

        stub.respond_json(
            "/api/show",
            200,
            &json!({"model_info": {"general.architecture": "qwen3", "qwen3.context_length": 512}}),
        );
        let read = OllamaSystemOne::new(client(&stub.url()), "d1:2b");
        let a = read.decide(&long, &questions()).await.unwrap();
        assert!(a.values().all(|x| *x == Answer::TooLong));
        let _ = read.decide(&long, &questions()).await.unwrap();
        let paths: Vec<String> = stub.requests().into_iter().map(|r| r.path).collect();
        assert_eq!(
            paths,
            ["/api/show"],
            "the context is asked once, the state never sent"
        );
    }

    /// S020: a host that refuses the state as too long answers "too long", not a failure.
    #[tokio::test]
    async fn a_host_refusing_the_state_as_too_long_answers_too_long() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            400,
            &json!({"error": "input too long for the model's context"}),
        );
        let a = OllamaSystemOne::new(client(&stub.url()), "d1:2b")
            .decide("The parcel was late.", &questions())
            .await
            .unwrap();
        assert!(a.values().all(|x| *x == Answer::TooLong), "{a:?}");
    }

    /// S375: a decision request has a time limit of its own, longer than a call for a host's details.
    /// At a scaled-down limit: a reply slower than the shorter limit is answered inside the longer
    /// one, and a request that runs out of time has no answer, so three in a row mark the model away.
    #[tokio::test]
    async fn a_slow_decision_is_waited_for_and_one_past_its_limit_counts_as_no_answer() {
        const { assert!(crate::DECISION_TIMEOUT.as_secs() == 60) };
        const { assert!(crate::CALL_TIMEOUT.as_secs() == 30) };
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            200,
            &json!({"answers": {
                "late": {"type": "noul", "noul": 0.97},
                "topic": {"type": "choice", "choice": "delivery",
                          "probabilities": {"delivery": 0.99, "weather": 0.01}, "confidence": 0.92},
                "clear": {"type": "score", "score": 0.8,
                          "probabilities": {"0": 0.2, "1": 0.8}, "confidence": 0.28}
            }}),
        );
        stub.hold("/v1/systemone", 300);
        let unhurried = OllamaSystemOne::new(client(&stub.url()), "d1:slow")
            .within(std::time::Duration::from_secs(5));
        let a = unhurried.decide("x", &questions()).await.unwrap();
        assert!(matches!(a["late"], Answer::Noul { yes, .. } if yes > 0.9));

        let hasty = OllamaSystemOne::new(client(&stub.url()), "d1:hasty")
            .within(std::time::Duration::from_millis(60));
        for _ in 0..crate::lanes::AWAY_AFTER {
            let err = hasty.decide("y", &questions()).await.unwrap_err();
            assert!(matches!(err, ModelsError::TimedOut { .. }), "{err:?}");
            assert!(err.is_no_answer());
        }
        let err = hasty.decide("y", &questions()).await.unwrap_err();
        assert!(matches!(err, ModelsError::DecisionAway { .. }), "{err:?}");
    }

    /// S372, criterion 3: after a run of requests its host failed, the decision model is not asked:
    /// the next request fails at once, typed, and is never sent. A reply that fails its checks is
    /// an answer and marks nothing, and a test of the host itself is always sent.
    #[tokio::test]
    async fn a_model_that_stops_answering_fails_at_once_and_is_not_sent() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json("/v1/systemone", 200, &json!({"answers": {}}));
        let s1 = OllamaSystemOne::new(client(&stub.url()), "d1:2b");
        for _ in 0..crate::lanes::AWAY_AFTER + 1 {
            let err = s1.decide("x", &questions()).await.unwrap_err();
            assert!(matches!(err, ModelsError::BadAnswer { .. }), "{err:?}");
        }
        stub.respond_json("/v1/systemone", 503, &json!({"error": "loading"}));
        for _ in 0..crate::lanes::AWAY_AFTER {
            let err = s1.decide("x", &questions()).await.unwrap_err();
            assert!(
                matches!(err, ModelsError::HostRefused { status: 503, .. }),
                "{err:?}"
            );
        }
        let sent = || {
            stub.requests()
                .iter()
                .filter(|r| r.path == "/v1/systemone")
                .count()
        };
        let before = sent();
        let err = s1.decide("x", &questions()).await.unwrap_err();
        assert!(matches!(err, ModelsError::DecisionAway { .. }), "{err:?}");
        assert_eq!(
            cc_catalogue::Catalogued::entry(&err).problem,
            cc_catalogue::DECISION_AWAY
        );
        assert_eq!(sent(), before, "never sent");
        // The host's own test is sent, and leaves the record as it was.
        let err = s1
            .clone()
            .testing_the_host()
            .decide("x", &questions())
            .await
            .unwrap_err();
        assert!(matches!(err, ModelsError::HostRefused { .. }), "{err:?}");
        assert_eq!(sent(), before + 1);
        assert!(matches!(
            s1.decide("x", &questions()).await.unwrap_err(),
            ModelsError::DecisionAway { .. }
        ));
    }

    #[tokio::test]
    async fn a_missing_answer_fails_in_plain_words() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json("/v1/systemone", 200, &json!({"answers": {}}));
        let s1 = OllamaSystemOne::new(client(&stub.url()), "d1:2b");
        let err = s1.decide("x", &questions()).await.unwrap_err();
        assert_eq!(
            err.to_string(),
            "The answer from local could not be read (no usable answer to `clear`). \
             Try again; if it keeps happening, check the host's Ollama version."
        );
    }

    /// `CC_LIVE_SYSTEMONE=http://localhost:11434` (and `CC_LIVE_SYSTEMONE_MODEL`, default
    /// `d1:2b`); passes without calling anything otherwise.
    #[tokio::test]
    async fn live_system_one() {
        let Ok(url) = std::env::var("CC_LIVE_SYSTEMONE") else {
            return;
        };
        let model = std::env::var("CC_LIVE_SYSTEMONE_MODEL").unwrap_or_else(|_| "d1:2b".into());
        let s1 = OllamaSystemOne::new(client(&url), model);
        let started = std::time::Instant::now();
        let a = s1
            .decide(
                "The parcel arrived late because the courier had the wrong address.",
                &questions(),
            )
            .await
            .unwrap();
        println!("live System One in {:?}: {a:?}", started.elapsed());
        assert!(matches!(&a["topic"], Answer::Choice { choice, .. } if choice == "delivery"));
        assert!(matches!(a["late"], Answer::Noul { yes, .. } if yes > 0.5));
    }
}
