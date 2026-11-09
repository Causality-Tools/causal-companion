//! System One decisions behind one small interface (Product/Models/In-App-Models.md, The interface).
//! The in-app model worker will implement [`DecisionModel`]; until it matches its reference, the
//! fallback asks an Ollama that serves `/v1/systemone` (ADR 0055's fallback), through the gateway.
//!
//! A request is a `state` and up to 64 named questions: a choice, a yes or no (`noul`), or a score
//! over 2 to 10 levels. Each answer carries probabilities and a confidence of `1 - H(p) / ln N`,
//! which says how peaked the answer is, not how often it is right.

use crate::cache::{CallKey, SYSTEM_ONE_ROLE};
use crate::{ModelsError, OllamaClient};
use serde_json::{Map, Value, json};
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
    /// The state is longer than the model reads: not a failure, and nothing was cut. The use takes
    /// its slower path.
    TooLong,
}

/// Answers by question name.
pub type Answers = BTreeMap<String, Answer>;

/// A System One decision model, in the app or at an Ollama.
pub trait DecisionModel {
    fn decide(
        &self,
        state: &str,
        questions: &BTreeMap<String, Question>,
    ) -> impl Future<Output = Result<Answers, ModelsError>> + Send;
}

/// The fallback: a decision model served by an Ollama's `/v1/systemone`.
#[derive(Clone)]
pub struct OllamaSystemOne {
    client: OllamaClient,
    model: String,
    /// The model's context in tokens, read from its host once; none when the host does not say.
    context: Arc<OnceLock<Option<u32>>>,
}

impl OllamaSystemOne {
    pub fn new(client: OllamaClient, model: impl Into<String>) -> Self {
        Self {
            client,
            model: model.into(),
            context: Arc::new(OnceLock::new()),
        }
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

    /// The request body for these questions.
    pub fn body(&self, state: &str, questions: &BTreeMap<String, Question>) -> Value {
        let mut qs = Map::new();
        for (name, q) in questions {
            let v = match q {
                Question::Choice {
                    instructions,
                    criteria,
                } => json!({"type": "choice", "instructions": instructions, "criteria": criteria}),
                Question::Noul { instructions } => {
                    json!({"type": "noul", "instructions": instructions})
                }
                Question::Score {
                    instructions,
                    levels,
                } => json!({"type": "score", "instructions": instructions, "criteria": levels}),
            };
            qs.insert(name.clone(), v);
        }
        json!({"model": self.model, "state": state, "questions": qs})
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

/// The probabilities as given, made to sum to 1.
fn probabilities(v: &Value) -> BTreeMap<String, f64> {
    let given: BTreeMap<String, f64> = v
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, p)| Some((k.clone(), p.as_f64()?.max(0.0))))
        .collect();
    let sum: f64 = given.values().sum();
    if sum <= 0.0 {
        return given;
    }
    given.into_iter().map(|(k, p)| (k, p / sum)).collect()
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
                    Question::Noul { instructions } => instructions.chars().count(),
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

/// A host's refusal that says the input is past what the model reads.
fn refused_as_too_long(e: &ModelsError) -> bool {
    matches!(e, ModelsError::HostRefused { said, .. }
        if { let s = said.to_lowercase(); s.contains("too long") || (s.contains("context") && s.contains("exceed")) })
}

fn answer(v: &Value) -> Option<Answer> {
    let too_long = v["too_long"] == true
        || v["error"]
            .as_str()
            .is_some_and(|e| e.to_lowercase().contains("too long"));
    if too_long {
        return Some(Answer::TooLong);
    }
    let probs = probabilities(&v["probabilities"]);
    let conf = |given: &Value| {
        given
            .as_f64()
            .unwrap_or_else(|| confidence(&probs.values().copied().collect::<Vec<_>>()))
    };
    match v["type"].as_str()? {
        // The top candidate by the probabilities, where they are given.
        "choice" => Some(Answer::Choice {
            choice: top(&probs).or_else(|| v["choice"].as_str().map(str::to_string))?,
            confidence: conf(&v["confidence"]),
            probabilities: probs.clone(),
        }),
        "noul" => {
            let yes = v["noul"].as_f64()?;
            Some(Answer::Noul {
                yes,
                confidence: confidence(&[yes, 1.0 - yes]),
            })
        }
        "score" => Some(Answer::Score {
            score: v["score"].as_f64()?,
            confidence: conf(&v["confidence"]),
            probabilities: probs.clone(),
        }),
        _ => None,
    }
}

impl DecisionModel for OllamaSystemOne {
    async fn decide(
        &self,
        state: &str,
        questions: &BTreeMap<String, Question>,
    ) -> Result<Answers, ModelsError> {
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
        let body = self.body(state, questions);
        let read = |v: &Value| -> Result<Answers, ModelsError> {
            let mut out = Answers::new();
            for name in questions.keys() {
                let a = answer(&v["answers"][name])
                    .ok_or_else(|| bad(format!("no usable answer to `{name}`")))?;
                out.insert(name.clone(), a);
            }
            Ok(out)
        };
        // A decision is kept once every question has a usable answer (S153).
        let caching = self.client.caching();
        let cached = caching.cache.clone().map(|cache| {
            let key = CallKey {
                call: "decision",
                host_kind: crate::HostKind::Ollama.key(),
                address: &self.client.host().base_url,
                model: &self.model,
                digest: caching.digest.as_deref(),
                request: &body,
            }
            .hash();
            (cache, key)
        });
        let project = self.client.project();
        if let Some((cache, key)) = &cached
            && let Some(v) = cache.get(project, caching.private, SYSTEM_ONE_ROLE, key)
            && let Ok(out) = read(&v)
        {
            return Ok(out);
        }
        if let Some((cache, _)) = &cached {
            cache.asked();
        }
        let v = match self.client.post("/v1/systemone", body).await {
            Ok(v) => v,
            Err(e) if refused_as_too_long(&e) => return Ok(too_long()),
            Err(e) => return Err(e),
        };
        let out = read(&v)?;
        if let Some((cache, key)) = &cached {
            cache.put(project, caching.private, SYSTEM_ONE_ROLE, key, &v);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HostConfig;
    use cc_egress::testing::StubServer;
    use cc_egress::{EgressConfig, Gateway, HostPort, OutboundLog};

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

    /// S020: probabilities sum to 1, the choice is the top candidate, and confidence is `1 - H(p) / ln N`.
    #[tokio::test]
    async fn probabilities_sum_to_one_and_the_choice_is_the_top_candidate() {
        let stub = StubServer::start().await.unwrap();
        stub.respond_json(
            "/v1/systemone",
            200,
            &json!({"answers": {
                "late": {"type": "noul", "noul": 0.75},
                "topic": {"type": "choice", "choice": "weather",
                          "probabilities": {"delivery": 0.6, "weather": 0.2}},
                "clear": {"type": "score", "score": 0.5, "probabilities": {"0": 1.0, "1": 1.0}}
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
        assert!((probabilities.values().sum::<f64>() - 1.0).abs() < 1e-9);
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
