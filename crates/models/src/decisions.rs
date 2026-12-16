//! What a decision came to, for the use that asked it (S359, System-One-First.md, The interface):
//! a typed outcome with who answered, and a mock and a replay that answer the same interface in tests.
//!
//! [`DecisionModel::decide`](crate::DecisionModel::decide) gives checked answers or an error. [`outcomes`]
//! turns either into one of five outcomes a use can act on without reading an error: resolved; ambiguous,
//! with its candidates; not enough evidence; capability not supported; unavailable. A use takes its slower
//! path on every outcome but the first, and says so.

use crate::systemone::{Answer, Answers, DecisionModel, Question, Span, checked};
use crate::{ModelsError, Sensitivity};
use cc_catalogue::{Catalogued, Entry};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// What a decision model may be asked for, each served or not by a host apart from the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Capability {
    /// A yes or no, a choice, a score.
    Decisions,
    /// The exact spans that answer.
    Locate,
}

impl Capability {
    pub fn key(self) -> &'static str {
        match self {
            Capability::Decisions => "decisions",
            Capability::Locate => "locate",
        }
    }

    /// The capability in plain words.
    pub fn words(self) -> &'static str {
        match self {
            Capability::Decisions => "decisions",
            Capability::Locate => "finding the exact words (Locate)",
        }
    }
}

/// Who answered a decision: carried by every outcome, and by the step that shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    /// The host's id; "mock" or "replay" for those.
    pub host: String,
    pub model: String,
    /// The model's digest as its host gave it, when known.
    pub digest: Option<String>,
    /// What served it, such as "ollama 0.40.22".
    pub runtime: String,
    /// This request's own id; empty until [`Provenance::for_request`].
    pub request: String,
    /// The answer came from a mock or a replay, never to be taken for the model's behaviour.
    pub mocked: bool,
}

static REQUESTS: AtomicU64 = AtomicU64::new(0);

impl Provenance {
    /// A mock's: for a test double that answers the interface.
    pub fn mock() -> Self {
        Provenance {
            host: "mock".to_string(),
            model: "mock".to_string(),
            digest: None,
            runtime: "mock".to_string(),
            request: String::new(),
            mocked: true,
        }
    }

    /// The same, with an id of its own for one request: unique within this run of the app. Hosts give
    /// none, so it is made here.
    pub fn for_request(mut self) -> Self {
        let n = REQUESTS.fetch_add(1, Ordering::Relaxed);
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.request = format!("d-{secs:x}-{n:x}");
        self
    }

    /// "pplx-decider-flash:4b on local (ollama 0.40.22)", and "a mock" where it is one.
    pub fn words(&self) -> String {
        let who = format!("{} on {} ({})", self.model, self.host, self.runtime);
        if self.mocked {
            format!("a mock, not the model: {who}")
        } else {
            who
        }
    }
}

/// A use's provisional line (`assumption` until the final phase calibrates it): how probable the top
/// candidate must be, and how far ahead of the next, for the decision to stand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub at_least: f64,
    pub margin: f64,
}

impl Line {
    pub const fn new(at_least: f64, margin: f64) -> Self {
        Line { at_least, margin }
    }
}

/// One question as a use asks it: the question, its line, and which of its options mean "unknown",
/// "none" or "not enough evidence" (offered wherever they can be true).
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub question: Question,
    pub line: Line,
    pub unknown: Vec<String>,
}

impl Ask {
    pub fn new(question: Question, line: Line) -> Self {
        Ask {
            question,
            line,
            unknown: Vec::new(),
        }
    }

    /// The same, with these option keys counting as "unknown".
    pub fn unknown(mut self, keys: &[&str]) -> Self {
        self.unknown = keys.iter().map(|k| k.to_string()).collect();
        self
    }
}

/// What a resolved decision says.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolved {
    Choice {
        key: String,
        probability: f64,
    },
    /// Yes, at this probability of yes.
    Yes {
        probability: f64,
    },
    /// No, at this probability of yes.
    No {
        probability: f64,
    },
    /// The expected level, 0-based, with its probabilities by level.
    Level {
        score: f64,
        probabilities: BTreeMap<String, f64>,
    },
    Spans(Vec<Span>),
}

/// What one question came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Over its line: the use acts on it.
    Resolved(Resolved),
    /// Answered, but not over its line: the candidates, most probable first.
    Ambiguous { candidates: Vec<(String, f64)> },
    /// The model chose "unknown" or "none", or found no span.
    NotEnoughEvidence,
    /// The host does not serve this kind of question.
    NotSupported { capability: Capability },
    /// No usable answer: the host is away, timed out or refused, the input is too long for it, or its
    /// reply failed a check. Why, as its catalogue entry.
    Unavailable { why: Entry },
}

impl Outcome {
    /// The decision, if it stands.
    pub fn resolved(&self) -> Option<&Resolved> {
        match self {
            Outcome::Resolved(r) => Some(r),
            _ => None,
        }
    }

    /// Why the use takes its slower path, in plain words; none when the decision stands.
    pub fn slower_because(&self) -> Option<String> {
        match self {
            Outcome::Resolved(_) => None,
            Outcome::Ambiguous { candidates } => Some(match candidates.first() {
                Some((key, p)) => format!(
                    "System One was not sure (most likely {key}, at {:.0}%)",
                    p * 100.0
                ),
                None => "System One was not sure".to_string(),
            }),
            Outcome::NotEnoughEvidence => Some("System One could not tell from the text".into()),
            Outcome::NotSupported { capability } => Some(format!(
                "the decision model's host does not serve {}",
                capability.words()
            )),
            Outcome::Unavailable { why } => Some(why.message.clone()),
        }
    }
}

/// An outcome and who gave it.
#[derive(Debug, Clone, PartialEq)]
pub struct Decided {
    pub outcome: Outcome,
    pub by: Provenance,
}

/// One answer held to its line.
fn outcome_of(answer: Answer, ask: &Ask, model: &str) -> Outcome {
    match answer {
        Answer::TooLong => Outcome::Unavailable {
            why: ModelsError::DecisionTooLong {
                model: model.to_string(),
            }
            .entry(),
        },
        Answer::Choice {
            choice,
            probabilities,
            ..
        } => {
            if ask.unknown.contains(&choice) {
                return Outcome::NotEnoughEvidence;
            }
            let mut candidates: Vec<(String, f64)> = probabilities.into_iter().collect();
            candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let top = candidates
                .iter()
                .find(|(k, _)| *k == choice)
                .map_or(0.0, |(_, p)| *p);
            let next = candidates
                .iter()
                .find(|(k, _)| *k != choice)
                .map_or(0.0, |(_, p)| *p);
            if top >= ask.line.at_least && top - next >= ask.line.margin {
                Outcome::Resolved(Resolved::Choice {
                    key: choice,
                    probability: top,
                })
            } else {
                Outcome::Ambiguous { candidates }
            }
        }
        Answer::Noul { yes, .. } => {
            let no = 1.0 - yes;
            if yes >= ask.line.at_least && yes - no >= ask.line.margin {
                Outcome::Resolved(Resolved::Yes { probability: yes })
            } else if no >= ask.line.at_least && no - yes >= ask.line.margin {
                Outcome::Resolved(Resolved::No { probability: yes })
            } else {
                let mut candidates = vec![("yes".to_string(), yes), ("no".to_string(), no)];
                candidates.sort_by(|a, b| b.1.total_cmp(&a.1));
                Outcome::Ambiguous { candidates }
            }
        }
        // A level orders and defers; it is the use that draws a line on it.
        Answer::Score {
            score,
            probabilities,
            ..
        } => Outcome::Resolved(Resolved::Level {
            score,
            probabilities,
        }),
        Answer::Locate { spans } => {
            let kept: Vec<Span> = spans
                .into_iter()
                .filter(|s| s.score >= ask.line.at_least)
                .collect();
            if kept.is_empty() {
                Outcome::NotEnoughEvidence
            } else {
                Outcome::Resolved(Resolved::Spans(kept))
            }
        }
    }
}

/// Why a failed request left its questions without an answer.
fn failed(e: &ModelsError) -> Outcome {
    match e {
        ModelsError::DecisionNotServed { capability, .. } => Outcome::NotSupported {
            capability: *capability,
        },
        other => Outcome::Unavailable { why: other.entry() },
    }
}

/// Asks `asks` about `state` and gives every one its outcome: never an error, and never a "no" made from
/// a failure. Questions about the same state go in one request; spans are asked in a request of their own,
/// because a host that does not serve them refuses the whole request.
pub async fn outcomes<M: DecisionModel>(
    model: &M,
    state: &str,
    asks: &BTreeMap<String, Ask>,
) -> BTreeMap<String, Decided> {
    let mut out = BTreeMap::new();
    let (spans, decisions): (Vec<_>, Vec<_>) =
        asks.iter().partition(|(_, a)| a.question.is_locate());
    for group in [decisions, spans] {
        if group.is_empty() {
            continue;
        }
        let questions: BTreeMap<String, Question> = group
            .iter()
            .map(|(name, a)| ((*name).clone(), a.question.clone()))
            .collect();
        let by = model.provenance().for_request();
        let answered = model.decide(state, &questions).await;
        for (name, ask) in group {
            let outcome = match &answered {
                Ok(answers) => match answers.get(name) {
                    Some(a) => outcome_of(a.clone(), ask, &by.model),
                    None => Outcome::Unavailable {
                        why: ModelsError::BadAnswer {
                            host: by.host.clone(),
                            detail: format!("no usable answer to `{name}`"),
                        }
                        .entry(),
                    },
                },
                Err(e) => failed(e),
            };
            out.insert(
                name.clone(),
                Decided {
                    outcome,
                    by: by.clone(),
                },
            );
        }
    }
    out
}

/// The outcome for every question when no decision model may be asked at all: none is on a host trusted
/// with material at this level.
pub fn not_trusted(asks: &BTreeMap<String, Ask>, level: Sensitivity) -> BTreeMap<String, Decided> {
    let why = ModelsError::DecisionNotTrusted { level }.entry();
    asks.keys()
        .map(|name| {
            (
                name.clone(),
                Decided {
                    outcome: Outcome::Unavailable { why: why.clone() },
                    by: Provenance {
                        host: String::new(),
                        model: String::new(),
                        digest: None,
                        runtime: String::new(),
                        request: String::new(),
                        mocked: false,
                    },
                },
            )
        })
        .collect()
}

/// The request a decision model is sent: its `state` and its named questions.
pub fn request(model: &str, state: &str, questions: &BTreeMap<String, Question>) -> Value {
    let mut qs = Map::new();
    for (name, q) in questions {
        let v = match q {
            Question::Choice {
                instructions,
                criteria,
            } => {
                // An option its key says whole is sent with no meaning, and reads as the key alone.
                let criteria: BTreeMap<&str, Option<&str>> = criteria
                    .iter()
                    .map(|(k, v)| (k.as_str(), (!v.is_empty()).then_some(v.as_str())))
                    .collect();
                json!({"type": "choice", "instructions": instructions, "criteria": criteria})
            }
            Question::Noul { instructions } => {
                json!({"type": "noul", "instructions": instructions})
            }
            Question::Score {
                instructions,
                levels,
            } => json!({"type": "score", "instructions": instructions, "criteria": levels}),
            Question::Locate { instructions } => {
                json!({"type": "locate", "instructions": instructions})
            }
        };
        qs.insert(name.clone(), v);
    }
    json!({"model": model, "state": state, "questions": qs})
}

type Reply = dyn Fn(&str, &BTreeMap<String, Question>) -> Result<Value, ModelsError> + Send + Sync;

/// A mock decision model for tests: it replies as its closure says, and the reply goes through the same
/// checks as a host's. Everything it answers is marked as mocked.
#[derive(Clone)]
pub struct MockDecisions {
    reply: Arc<Reply>,
    asked: Arc<Mutex<Vec<Value>>>,
}

impl MockDecisions {
    /// A mock whose reply to each request is `reply(state, questions)`: the whole reply as a host would
    /// send it (`{"answers": {...}}`), or the failure the request meets.
    pub fn replying(
        reply: impl Fn(&str, &BTreeMap<String, Question>) -> Result<Value, ModelsError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        MockDecisions {
            reply: Arc::new(reply),
            asked: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// A mock that answers every question one way: yes at `yes`; the first option, or the first level,
    /// at `yes` with the rest shared among the others; no spans.
    pub fn sure(yes: f64) -> Self {
        Self::replying(move |_, questions| {
            let mut answers = Map::new();
            for (name, q) in questions {
                let spread = |keys: Vec<String>| -> Value {
                    let rest = (1.0 - yes) / (keys.len().max(2) - 1) as f64;
                    keys.iter()
                        .enumerate()
                        .map(|(i, k)| (k.clone(), json!(if i == 0 { yes } else { rest })))
                        .collect::<Map<String, Value>>()
                        .into()
                };
                let a = match q {
                    Question::Noul { .. } => json!({"type": "noul", "noul": yes}),
                    Question::Choice { criteria, .. } => {
                        json!({"type": "choice", "probabilities": spread(criteria.keys().cloned().collect())})
                    }
                    Question::Score { levels, .. } => {
                        let keys: Vec<String> = (0..levels.len()).map(|i| i.to_string()).collect();
                        let rest = (1.0 - yes) / (levels.len().max(2) - 1) as f64;
                        let score: f64 = (1..levels.len()).map(|i| i as f64 * rest).sum();
                        json!({"type": "score", "score": score, "probabilities": spread(keys)})
                    }
                    Question::Locate { .. } => json!({"type": "locate", "spans": []}),
                };
                answers.insert(name.clone(), a);
            }
            Ok(json!({ "answers": answers }))
        })
    }

    /// Every request made of it, as a host would have been sent it.
    pub fn asked(&self) -> Vec<Value> {
        self.asked.lock().map(|a| a.clone()).unwrap_or_default()
    }
}

const MOCK_MODEL: &str = "mock";

impl DecisionModel for MockDecisions {
    async fn decide(
        &self,
        state: &str,
        questions: &BTreeMap<String, Question>,
    ) -> Result<Answers, ModelsError> {
        if let Ok(mut asked) = self.asked.lock() {
            asked.push(request(MOCK_MODEL, state, questions));
        }
        let reply = (self.reply)(state, questions)?;
        checked(&reply, state, questions).map_err(|detail| ModelsError::BadAnswer {
            host: MOCK_MODEL.to_string(),
            detail,
        })
    }

    fn provenance(&self) -> Provenance {
        Provenance::mock()
    }
}

/// The key a recorded request is replayed by: its state and questions, whatever model was named.
fn replay_key(state: &str, questions: &BTreeMap<String, Question>) -> String {
    let body = request("", state, questions);
    hex::encode(Sha256::digest(body.to_string().as_bytes()))
}

/// Recorded replies, answered again for the same state and questions: a host's own replies, kept from a
/// run on made-up text, so a test reads what a model really sent without one running. A request that was
/// not recorded fails; it is never answered by a near match. What it answers is marked as mocked.
#[derive(Clone)]
pub struct ReplayDecisions {
    recorded: Arc<BTreeMap<String, Value>>,
    model: String,
    runtime: String,
}

impl ReplayDecisions {
    /// A replay of `[{"request": {...}, "reply": {...}}, ...]`, each request as [`request`] makes it.
    /// `model` and `runtime` say what was recorded.
    pub fn from_json(
        recording: &Value,
        model: impl Into<String>,
        runtime: impl Into<String>,
    ) -> Result<Self, String> {
        let pairs = recording.as_array().ok_or("a recording is a list")?;
        let mut recorded = BTreeMap::new();
        for pair in pairs {
            let state = pair["request"]["state"]
                .as_str()
                .ok_or("a recorded request has no state")?;
            let questions = questions_of(&pair["request"]["questions"])?;
            if pair["reply"].is_null() {
                return Err("a recorded request has no reply".into());
            }
            recorded.insert(replay_key(state, &questions), pair["reply"].clone());
        }
        Ok(ReplayDecisions {
            recorded: Arc::new(recorded),
            model: model.into(),
            runtime: runtime.into(),
        })
    }
}

/// The questions of a recorded request.
fn questions_of(v: &Value) -> Result<BTreeMap<String, Question>, String> {
    let given = v.as_object().ok_or("a recorded request has no questions")?;
    let mut out = BTreeMap::new();
    for (name, q) in given {
        let instructions = q["instructions"].as_str().unwrap_or_default().to_string();
        let question = match q["type"].as_str() {
            Some("noul") => Question::Noul { instructions },
            Some("locate") => Question::Locate { instructions },
            Some("choice") => Question::Choice {
                instructions,
                criteria: q["criteria"]
                    .as_object()
                    .ok_or("a recorded choice has no options")?
                    .iter()
                    .map(|(k, d)| (k.clone(), d.as_str().unwrap_or_default().to_string()))
                    .collect(),
            },
            Some("score") => Question::Score {
                instructions,
                levels: q["criteria"]
                    .as_array()
                    .ok_or("a recorded score has no levels")?
                    .iter()
                    .map(|l| l.as_str().unwrap_or_default().to_string())
                    .collect(),
            },
            other => return Err(format!("a recorded question of type {other:?}")),
        };
        out.insert(name.clone(), question);
    }
    Ok(out)
}

const REPLAY_HOST: &str = "replay";

impl DecisionModel for ReplayDecisions {
    async fn decide(
        &self,
        state: &str,
        questions: &BTreeMap<String, Question>,
    ) -> Result<Answers, ModelsError> {
        let bad = |detail: String| ModelsError::BadAnswer {
            host: REPLAY_HOST.to_string(),
            detail,
        };
        let reply = self
            .recorded
            .get(&replay_key(state, questions))
            .ok_or_else(|| bad("no reply was recorded for this request".to_string()))?;
        checked(reply, state, questions).map_err(bad)
    }

    fn provenance(&self) -> Provenance {
        Provenance {
            host: REPLAY_HOST.to_string(),
            model: self.model.clone(),
            digest: None,
            runtime: format!("a replay of {}", self.runtime),
            request: String::new(),
            mocked: true,
        }
    }
}

#[cfg(test)]
mod tests;
