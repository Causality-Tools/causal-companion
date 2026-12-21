//! Test support (feature `test-support`): a small HTTP server on 127.0.0.1.
//!
//! - Canned responses by path: [`StubServer::respond`], [`StubServer::respond_json`],
//!   [`StubServer::redirect`].
//! - A scripted Ollama: `POST /api/chat` streams NDJSON frames from a queue of [`ChatScript`]s,
//!   one per call. [`StubServer::ollama`] also answers `/api/version`, `/api/tags`, `/api/show`
//!   and `/api/ps` for one model.
//! - Every request is recorded ([`StubServer::requests`]) so a test can check what was sent.
//! - A stand-in for the tailnet library ([`StandInTailnet`]) with somewhere to keep a node's keys
//!   ([`MemoryKeys`]): nodes that are signed in when the test says the person did, peers that are
//!   stub servers here, and the ways the real library fails.
//! - A path held a moment before it is answered ([`StubServer::hold`]), counted while it is held, so
//!   a test can see how many requests a host had at once ([`StubServer::max_in_flight`]).
//! - A path given no HTTP answer: the connection closed ([`StubServer::hang_up`]) or reset
//!   ([`StubServer::reset`]) once the request is read, or answered with bytes that are not HTTP
//!   ([`StubServer::answer_not_http`]).
//!
//! It is reached through the [`crate::Gateway`] like any host: add [`StubServer::host_port`] as a
//! configured model host, or the SSRF guard refuses 127.0.0.1. A test that reads a page or downloads
//! from a stub, as the app does from a public host, tells the gateway the stub stands in for one
//! ([`crate::Gateway::stand_in_for_public`]): the guard then takes that exact host and port as public,
//! and judges the mode, logs and makes the call as it would. Only a build with this module has it.

use crate::{Gateway, HostPort};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

impl Gateway {
    /// Test support: takes `host`, a stand-in on this machine, as the public host a test reads a page
    /// or downloads from. The mode is still judged, the call logged and every other private address
    /// refused; a model call or a search to it is judged as before. A stand-in given by a name
    /// (`localhost` and its port) is reached by that name, so a test has two hosts on one machine.
    pub fn stand_in_for_public(&self, host: HostPort) {
        if let Ok(mut c) = self.inner.cfg.write()
            && !c.stand_ins.contains(&host)
        {
            c.stand_ins.push(host);
        }
    }
}

/// The question ids of the app's test of a decision model (`cc_models::Hosts::probe_decisions`).
const DECISION_TEST: [&str; 4] = ["late", "topic", "clear", "who"];

/// A canned response.
#[derive(Debug, Clone)]
pub struct Canned {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What a refusing chat model answers every chat request with ([`StubServer::refuse_chat`]).
pub const REFUSED: &str = "refused: this chat model refuses every call";

/// One scripted answer from `/api/chat`.
#[derive(Debug, Clone, Default)]
pub struct ChatScript {
    /// Streamed first, as `message.thinking`.
    pub thinking: Option<String>,
    /// Streamed one frame each, as `message.content`.
    pub tokens: Vec<String>,
    /// Reported on the final frame as `prompt_eval_count` and `eval_count`.
    pub tokens_in: u32,
    pub tokens_out: u32,
    /// When set, the call answers with this HTTP status and `{"error": …}` instead.
    pub error: Option<(u16, String)>,
    /// When set, these lines are sent as they are, instead of frames built from the fields above.
    pub raw_lines: Option<Vec<String>>,
    /// When set, the stream sends this many lines, then holds the connection open and silent.
    pub hang_after: Option<usize>,
    /// When set, the stream sends this many lines, then closes the connection part way through the
    /// body, as a network that drops does.
    pub break_after: Option<usize>,
    /// When set, the answer waits this long before it starts, as a model takes time to answer.
    pub delay: Option<std::time::Duration>,
}

/// One answer for each claim of a support check's split of several, each its call's claim 1, beside the
/// words of the claim it answers; none for any other script. The claims are asked about side by side,
/// so where their facts differ each must say its `claim`: whichever is asked first gets its own.
fn split_by_claim(script: &ChatScript) -> Option<Vec<(Option<String>, ChatScript)>> {
    let said: Value = serde_json::from_str(&script.tokens.concat()).ok()?;
    let claims = said["claims"].as_array()?;
    if claims.len() < 2 || claims.iter().any(|c| c["facts"].is_null()) {
        return None;
    }
    let alike = claims.iter().all(|c| c["facts"] == claims[0]["facts"]);
    assert!(
        alike || claims.iter().all(|c| c["claim"].is_string()),
        "a split whose claims state different facts names each one's claim: {said}"
    );
    Some(
        claims
            .iter()
            .map(|c| {
                let one = json!({"claims": [{"n": 1, "facts": c["facts"]}]});
                (
                    c["claim"].as_str().map(str::to_string),
                    ChatScript {
                        tokens: ChatScript::answer(&one.to_string()).tokens,
                        ..script.clone()
                    },
                )
            })
            .collect(),
    )
}

impl ChatScript {
    /// An answer streamed a word at a time.
    pub fn answer(text: &str) -> Self {
        let mut tokens = Vec::new();
        let mut word = String::new();
        for c in text.chars() {
            word.push(c);
            if c == ' ' {
                tokens.push(std::mem::take(&mut word));
            }
        }
        if !word.is_empty() {
            tokens.push(word);
        }
        let tokens_out = tokens.len() as u32;
        Self {
            tokens,
            tokens_in: 42,
            tokens_out,
            ..Self::default()
        }
    }

    /// The same answer, thinking first.
    pub fn with_thinking(mut self, thinking: &str) -> Self {
        self.thinking = Some(thinking.to_string());
        self
    }

    /// An HTTP error with Ollama's `{"error": …}` body.
    pub fn error(status: u16, message: &str) -> Self {
        Self {
            error: Some((status, message.to_string())),
            ..Self::default()
        }
    }

    /// Lines sent exactly as given, for malformed streams.
    pub fn raw(lines: &[&str]) -> Self {
        Self {
            raw_lines: Some(lines.iter().map(|l| l.to_string()).collect()),
            ..Self::default()
        }
    }

    /// The same answer, starting after `millis` milliseconds.
    pub fn delayed(mut self, millis: u64) -> Self {
        self.delay = Some(std::time::Duration::from_millis(millis));
        self
    }

    /// The same answer, falling silent after `lines` lines.
    pub fn hanging_after(mut self, lines: usize) -> Self {
        self.hang_after = Some(lines);
        self
    }

    /// The same answer, its connection breaking after `lines` lines.
    pub fn broken_after(mut self, lines: usize) -> Self {
        self.break_after = Some(lines);
        self
    }

    fn lines(&self, model: &str) -> Vec<String> {
        if let Some(raw) = &self.raw_lines {
            return raw.clone();
        }
        let frame = |content: &str, thinking: Option<&str>| {
            let mut message = json!({"role": "assistant", "content": content});
            if let Some(t) = thinking {
                message["thinking"] = json!(t);
            }
            json!({"model": model, "created_at": "2026-11-04T00:00:00Z", "message": message, "done": false})
                .to_string()
        };
        let mut lines = Vec::new();
        if let Some(t) = &self.thinking {
            lines.push(frame("", Some(t)));
        }
        for t in &self.tokens {
            lines.push(frame(t, None));
        }
        lines.push(
            json!({
                "model": model,
                "created_at": "2026-11-04T00:00:01Z",
                "message": {"role": "assistant", "content": ""},
                "done": true,
                "done_reason": "stop",
                "total_duration": 1_500_000_000u64,
                "load_duration": 100_000_000u64,
                "prompt_eval_count": self.tokens_in,
                "prompt_eval_duration": 200_000_000u64,
                "eval_count": self.tokens_out,
                "eval_duration": 1_200_000_000u64
            })
            .to_string(),
        );
        lines
    }
}

impl ChatScript {
    /// The same answer as an OpenAI-compatible server streams it: one server-sent event per piece,
    /// thinking as `reasoning_content`, usage in the last event, then `[DONE]`.
    fn events(&self, model: &str) -> Vec<String> {
        if let Some(raw) = &self.raw_lines {
            return raw.clone();
        }
        let chunk = |delta: Value| {
            json!({"id": "stub", "object": "chat.completion.chunk", "model": model,
                   "choices": [{"index": 0, "delta": delta, "finish_reason": null}]})
            .to_string()
        };
        let mut events = Vec::new();
        if let Some(t) = &self.thinking {
            events.push(chunk(json!({"reasoning_content": t})));
        }
        for t in &self.tokens {
            events.push(chunk(json!({"content": t})));
        }
        events.push(
            json!({"id": "stub", "object": "chat.completion.chunk", "model": model, "choices": [],
                   "usage": {"prompt_tokens": self.tokens_in, "completion_tokens": self.tokens_out}})
            .to_string(),
        );
        events.push("[DONE]".to_string());
        events
    }
}

/// A request the stub received.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    /// What followed the path's `?`, as it was sent; empty when nothing did.
    pub query: String,
    /// The path with its query, as it was sent.
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Recorded {
    /// The body as JSON, or `null`.
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    /// A parameter of the query, decoded: the first of that name.
    pub fn param(&self, name: &str) -> Option<String> {
        url::form_urlencoded::parse(self.query.as_bytes())
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    }

    /// A header's value, by its name in any case: the first of that name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Default)]
struct State {
    canned: HashMap<String, Canned>,
    /// Paths that answer a decision request's own questions ([`StubServer::answer_questions`]).
    answering: HashMap<String, Value>,
    /// A decision request's question that offers this criterion gets this answer, whatever its id
    /// ([`StubServer::answer_offering`]).
    offering: Vec<(String, Value)>,
    /// A decision request's question with this id is answered with the option whose criterion says
    /// these words, at this probability, where its instructions hold the last words, if any
    /// ([`StubServer::answer_choosing`], [`StubServer::answer_choosing_where`]).
    choosing: Vec<(String, String, f64, Option<String>)>,
    /// A decision request's question whose instructions hold these words gets this answer, whatever
    /// its id ([`StubServer::answer_instructed`]).
    instructed: Vec<(String, Value)>,
    /// Words a request holds that is closed unanswered ([`StubServer::hang_up_where`]).
    hanging: Vec<String>,
    /// Words a request holds that is answered with this status ([`StubServer::fail_where`]).
    failing: Vec<(String, u16)>,
    /// The same, only where what the question is asked of holds these words too
    /// ([`StubServer::answer_stating`]): the question's words, the state's, the answer.
    stating: Vec<(String, String, Value)>,
    /// What the texts of a test say led to what ([`StubServer::tells_causes`]).
    causes: Option<Vec<(String, String, String)>>,
    /// The app's test of a decision model is answered and not recorded
    /// ([`StubServer::answers_the_decision_test`]).
    decision_test_unrecorded: bool,
    chats: VecDeque<ChatScript>,
    /// The support check's splits still to be asked for, by the words of the claim each is of.
    splits: Vec<(String, ChatScript)>,
    chat_model: String,
    requests: Vec<Recorded>,
    /// Paths given no HTTP answer, and how the connection ends instead.
    unanswered: HashMap<String, Unanswered>,
    /// Paths whose answer is held this long first, and counted in flight while it is.
    held: HashMap<String, std::time::Duration>,
    /// Requests whose body holds these words, on any path, held this long first ([`StubServer::hold_where`]).
    held_where: Vec<(String, std::time::Duration)>,
    /// Chat answers and held answers being sent now, and the most there have been at once.
    in_flight: usize,
    max_in_flight: usize,
    /// Answers keep their connection open ([`StubServer::keep_alive_closing_as_reused`]).
    keep_alive: bool,
    /// The connections taken.
    connections: usize,
    /// Every chat request is refused, whatever is scripted ([`StubServer::refuse_chat`]).
    refusing: bool,
    /// Chat requests holding any of these words are answered all the same
    /// ([`StubServer::refuse_chat_but`]).
    refusing_but: Vec<String>,
}

/// How a connection given no HTTP answer ends, once its request is read.
#[derive(Clone)]
enum Unanswered {
    /// These bytes are written, none for a hang-up, and the connection closed.
    Closed(Vec<u8>),
    /// The connection is reset.
    Reset,
    /// These bytes are written and nothing more, the connection held open until the other end
    /// closes it.
    Stalled(Vec<u8>),
}

/// A local HTTP server for tests. Stops when dropped, or by the next line with [`StubServer::stop`].
pub struct StubServer {
    addr: SocketAddr,
    state: Arc<Mutex<State>>,
    task: tokio::task::JoinHandle<()>,
    /// The connections it has taken and is answering; a drop leaves them to finish.
    connections: Arc<Mutex<Vec<tokio::task::JoinHandle<()>>>>,
}

impl StubServer {
    /// Starts an empty stub on 127.0.0.1 and a free port, on the current Tokio runtime.
    pub async fn start() -> std::io::Result<Self> {
        let listener = listener_on_a_new_port().await?;
        let addr = listener.local_addr()?;
        let state = Arc::new(Mutex::new(State {
            chat_model: "stub".into(),
            ..State::default()
        }));
        let shared = state.clone();
        let connections = Arc::new(Mutex::new(Vec::new()));
        let taken = connections.clone();
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let state = shared.clone();
                let mut taken = taken.lock().unwrap_or_else(|p| p.into_inner());
                taken.retain(|c: &tokio::task::JoinHandle<()>| !c.is_finished());
                taken.push(tokio::spawn(async move {
                    let _ = serve(socket, state).await;
                }));
            }
        });
        Ok(Self {
            addr,
            state,
            task,
            connections,
        })
    }

    /// A stub Ollama holding one model: version `0.40.13`, the model in `/api/tags` and
    /// `/api/ps`, and `/api/show` with a 32,768-token context and thinking, tools and completion.
    pub async fn ollama(model: &str) -> std::io::Result<Self> {
        let s = Self::start().await?;
        s.with_state(|st| st.chat_model = model.to_string());
        s.respond_json("/api/version", 200, &json!({"version": "0.40.13"}));
        let details =
            json!({"family": "stub", "parameter_size": "1B", "quantization_level": "Q4_K_M"});
        s.respond_json(
            "/api/tags",
            200,
            &json!({"models": [{
                "name": model, "model": model, "size": 1_000_000_000u64,
                "digest": "sha256:0123456789abcdef", "modified_at": "2026-11-04T00:00:00Z",
                "details": details
            }]}),
        );
        s.respond_json(
            "/api/ps",
            200,
            &json!({"models": [{"name": model, "model": model, "size": 1_000_000_000u64,
                "digest": "sha256:0123456789abcdef", "size_vram": 1_000_000_000u64,
                "context_length": 8192, "expires_at": "2026-11-04T01:00:00Z"}]}),
        );
        s.respond_json(
            "/api/show",
            200,
            &json!({
                "license": "Apache-2.0",
                "details": details,
                "model_info": {"general.architecture": "stub", "stub.context_length": 32768},
                "capabilities": ["completion", "tools", "thinking"]
            }),
        );
        Ok(s)
    }

    /// A stub OpenAI-compatible server (as vLLM answers) serving one model: `/v1/models` with a
    /// 32,768-token context, `/version` `0.29.0` and `/health`; `/v1/chat/completions` streams the
    /// queued [`ChatScript`]s as server-sent events. Ollama's paths answer 404.
    pub async fn openai(model: &str) -> std::io::Result<Self> {
        let s = Self::start().await?;
        s.with_state(|st| st.chat_model = model.to_string());
        s.respond_json(
            "/v1/models",
            200,
            &json!({"object": "list", "data": [{"id": model, "object": "model", "max_model_len": 32768}]}),
        );
        s.respond_json("/version", 200, &json!({"version": "0.29.0"}));
        s.respond("/health", 200, "text/plain", "");
        Ok(s)
    }

    /// Stops the stub and leaves its address taking connections that are never answered, as a host
    /// whose server has hung does (S322), for as long as the [`Silent`] is held.
    pub async fn go_silent(self) -> std::io::Result<Silent> {
        let addr = self.addr;
        self.stop().await;
        Ok(Silent {
            _listener: std::net::TcpListener::bind(addr)?,
        })
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn host_port(&self) -> HostPort {
        HostPort::new(self.addr.ip().to_string(), self.addr.port())
    }

    pub fn respond(&self, path: &str, status: u16, content_type: &str, body: impl Into<Vec<u8>>) {
        let canned = Canned {
            status,
            headers: vec![("content-type".into(), content_type.into())],
            body: body.into(),
        };
        self.with_state(|s| {
            s.unanswered.remove(path);
            s.answering.remove(path);
            s.canned.insert(path.to_string(), canned)
        });
    }

    /// Answers a decision request at `path` as a decision model does: with the answers, of
    /// `answers` by question id, to the questions that request asked and to no others. A second call
    /// adds its answers to the first's. [`Self::respond`] replaces it.
    pub fn answer_questions(&self, path: &str, answers: &Value) {
        self.with_state(|s| {
            s.unanswered.remove(path);
            s.canned.remove(path);
            let held = s
                .answering
                .entry(path.to_string())
                .or_insert_with(|| Value::Object(Default::default()));
            if let (Some(held), Some(more)) = (held.as_object_mut(), answers.as_object()) {
                held.extend(more.clone());
            }
        });
    }

    /// Answers a decision request's question that offers `criterion` among its choices with
    /// `answer`, whatever its id: for a test whose model must answer two kinds of question apart.
    /// It comes before [`Self::answer_questions`]' answers by id, on a path that call set up.
    pub fn answer_offering(&self, criterion: &str, answer: &Value) {
        self.with_state(|s| s.offering.push((criterion.to_string(), answer.clone())));
    }

    /// Answers a decision request's question whose instructions hold `words` with `answer`, whatever
    /// its id: for a test whose model must answer questions about named things apart, such as the
    /// kind of each candidate a map's finding step asks about (S407). It comes before every other
    /// way of answering, the first given first.
    pub fn answer_instructed(&self, words: &str, answer: &Value) {
        self.with_state(|s| s.instructed.push((words.to_string(), answer.clone())));
    }

    /// Answers a decision request's question whose instructions hold `words` with `answer`, where the
    /// state it is asked of holds `state` too: for a question asked again once more is known (S433).
    /// It comes before [`Self::answer_instructed`].
    pub fn answer_stating(&self, words: &str, state: &str, answer: &Value) {
        self.with_state(|s| {
            s.stating
                .push((words.to_string(), state.to_string(), answer.clone()));
        });
    }

    /// Answers a decision request's choice question `id` with the option whose criterion says
    /// `saying`, at `probability`, the rest spread over the other options: for a test whose
    /// options are numbered by what the request offered (S376). It comes before
    /// [`Self::answer_questions`]' answers by id, on a path that call set up.
    pub fn answer_choosing(&self, id: &str, saying: &str, probability: f64) {
        self.with_state(|s| {
            s.choosing
                .push((id.to_string(), saying.to_string(), probability, None));
        });
    }

    /// As [`Self::answer_choosing`], only for a question whose instructions hold `words`: for a test
    /// whose passages are each to be answered their own way, such as a cause in one and an order in
    /// time in another (S408). The first given that fits is used.
    pub fn answer_choosing_where(&self, words: &str, id: &str, saying: &str, probability: f64) {
        self.with_state(|s| {
            s.choosing.push((
                id.to_string(),
                saying.to_string(),
                probability,
                Some(words.to_string()),
            ));
        });
    }

    /// Answers, at `/v1/systemone`, the three made-up decisions the app asks a decision model when
    /// its host is measured, as a model that works does. The span it asks for next is not answered:
    /// a stub serves no Locate unless a test gives it one (`who`). Those requests are not recorded, so
    /// a test counts only the requests of what it tests.
    pub fn answers_the_decision_test(&self) {
        self.with_state(|s| s.decision_test_unrecorded = true);
        self.answer_questions(
            "/v1/systemone",
            &json!({
                "late": {"type": "noul", "noul": 0.99},
                "topic": {"type": "choice", "choice": "delivery",
                          "probabilities": {"delivery": 0.98, "weather": 0.01, "unknown": 0.01}},
                "clear": {"type": "score", "score": 1.9,
                          "probabilities": {"0": 0.02, "1": 0.06, "2": 0.92}}
            }),
        );
    }

    /// Answers, at `/v1/systemone`, every question a reader's skim asks of a passage (S362), as a
    /// model that works does: `worth` to the gate's question and to how causal the passage looks,
    /// its importance at the same share of its three levels, the base's kinds of link as topics, and
    /// the three questions about what is known. A test that needs one answer otherwise gives it after.
    pub fn answers_the_skim(&self, worth: f64) {
        let noul = |v: f64| json!({"type": "noul", "noul": v});
        let mut answers = serde_json::Map::new();
        for name in ["worth", "causal", "subject"] {
            answers.insert(name.into(), noul(worth));
        }
        for name in ["neighbours", "unnamed", "deep", "contradicts"] {
            answers.insert(name.into(), noul(0.1));
        }
        for name in ["new", "gap"] {
            answers.insert(name.into(), noul(0.5));
        }
        let level = (worth * 3.0).round().clamp(0.0, 3.0);
        let mut levels = serde_json::Map::new();
        for i in 0..4 {
            levels.insert(
                i.to_string(),
                json!(if f64::from(i) == level { 0.97 } else { 0.01 }),
            );
        }
        answers.insert(
            "importance".into(),
            json!({"type": "score", "score": level, "probabilities": levels}),
        );
        for link in [
            "CAUSED",
            "CONTRIBUTED_TO",
            "PRECEDED",
            "DECIDED",
            "PARTICIPATED_IN",
            "ASSERTED",
            "CONCERNS",
            "PART_OF",
            "LOCATED_AT",
            "ON_DATE",
            "INVOLVES_AMOUNT",
        ] {
            answers.insert(format!("topic_{link}"), noul(0.2));
        }
        self.answer_questions("/v1/systemone", &Value::Object(answers));
        self.with_state(|s| {
            s.causes.get_or_insert_default();
        });
    }

    /// Answers, at `/v1/systemone`, the questions a map's finding step asks of a passage's candidates
    /// (S405), `kind_0` to `kind_23`: each is no thing of its own. What the skim found likely is then
    /// left over for the chat model to read, as before the inversion. A test that needs things found
    /// answers those it needs by id after.
    pub fn finds_no_things(&self) {
        let kinds = [
            "event",
            "person",
            "organisation",
            "place",
            "claim",
            "issue",
            "task",
            "none",
        ];
        let rest = 0.03 / (kinds.len() - 1) as f64;
        let mut p = serde_json::Map::new();
        for k in kinds {
            p.insert(k.into(), json!(if k == "none" { 0.97 } else { rest }));
        }
        let mut answers = serde_json::Map::new();
        for i in 0..24 {
            answers.insert(
                format!("kind_{i}"),
                json!({"type": "choice", "choice": "none", "probabilities": p}),
            );
        }
        self.answer_questions("/v1/systemone", &Value::Object(answers));
        self.tells_causes(&[]);
    }

    /// Answers, at a path that answers questions, what a map's causes step asks (S426), where no
    /// other way of answering does: every statement reports an event, and of `causes`, each a
    /// statement and what it led to, word for word as the step cuts them, the first caused the
    /// second. With none, every statement is only a label, so nothing more is asked.
    pub fn tells_causes(&self, causes: &[(&str, &str)]) {
        let put: Vec<(&str, &str, &str)> = causes.iter().map(|(a, b)| (*a, *b, "cause")).collect();
        self.tells_of_causes(&put);
    }

    /// As [`Self::tells_causes`], each with how the text puts it: the check's own option, such as
    /// "wrong" of a cause the text corrects.
    pub fn tells_of_causes(&self, causes: &[(&str, &str, &str)]) {
        self.with_state(|s| {
            s.causes = Some(
                causes
                    .iter()
                    .map(|(a, b, put)| ((*a).into(), (*b).into(), (*put).into()))
                    .collect(),
            );
        });
    }

    /// Answers `path` by closing the connection without a reply, as a server does that closes an
    /// idle connection just as a request arrives on it; [`Self::respond`] answers it again.
    pub fn hang_up(&self, path: &str) {
        self.unanswer(path, Unanswered::Closed(Vec::new()));
    }

    /// Closes without a reply every request whose body holds `words`, on any path, as a host does
    /// that stops answering one kind of question: for a test where one decision fails and the rest
    /// are answered (S445). The words are matched against the request's JSON as it is written.
    /// [`Self::answer_all_again`] ends it.
    pub fn hang_up_where(&self, words: &str) {
        self.with_state(|s| s.hanging.push(words.to_string()));
    }

    /// Answers with `status` and an error every request whose body holds `words`, on any path, as a
    /// host does whose model is loading or has failed: for a test where one decision fails on the
    /// host's own side and the rest are answered (S445). Empty words fit every request.
    /// [`Self::answer_all_again`] ends it.
    pub fn fail_where(&self, words: &str, status: u16) {
        self.with_state(|s| s.failing.push((words.to_string(), status)));
    }

    /// Ends every [`Self::hang_up_where`] and [`Self::fail_where`].
    pub fn answer_all_again(&self) {
        self.with_state(|s| {
            s.hanging.clear();
            s.failing.clear();
            s.held_where.clear();
        });
    }

    /// Answers `path` by resetting the connection, as a host does whose server is killed with the
    /// request in hand; [`Self::respond`] answers it again.
    pub fn reset(&self, path: &str) {
        self.unanswer(path, Unanswered::Reset);
    }

    /// Answers `path` with `bytes` that are not HTTP, as something other than a web server listening
    /// on the port does, then closes the connection; [`Self::respond`] answers it again.
    pub fn answer_not_http(&self, path: &str, bytes: &[u8]) {
        self.unanswer(path, Unanswered::Closed(bytes.to_vec()));
    }

    /// Answers `path` with `bytes`, then sends nothing more and keeps the connection open, as a
    /// host does that sends an error's status and never its words; [`Self::respond`] answers it
    /// again.
    pub fn answer_then_stall(&self, path: &str, bytes: &[u8]) {
        self.unanswer(path, Unanswered::Stalled(bytes.to_vec()));
    }

    /// Answers keeping the connection open, then closes it unanswered when the next request arrives
    /// on it, as a host does whose idle limit ends just as that request is written; a request on a
    /// connection of its own is answered.
    pub fn keep_alive_closing_as_reused(&self) {
        self.with_state(|s| s.keep_alive = true);
    }

    /// The connections taken so far.
    pub fn connections(&self) -> usize {
        self.with_state(|s| s.connections)
    }

    fn unanswer(&self, path: &str, how: Unanswered) {
        self.with_state(|s| s.unanswered.insert(path.to_string(), how));
    }

    pub fn respond_json(&self, path: &str, status: u16, body: &Value) {
        self.respond(path, status, "application/json", body.to_string());
    }

    /// A `302 Found` to `location`.
    pub fn redirect(&self, path: &str, location: &str) {
        let canned = Canned {
            status: 302,
            headers: vec![("location".into(), location.into())],
            body: Vec::new(),
        };
        self.with_state(|s| s.canned.insert(path.to_string(), canned));
    }

    /// Holds every answer at `path` for `millis` before it is sent, and counts it in flight while it is
    /// held, so requests that reach the stub together are seen together ([`Self::max_in_flight`]).
    pub fn hold(&self, path: &str, millis: u64) {
        self.with_state(|s| {
            s.held
                .insert(path.to_string(), std::time::Duration::from_millis(millis))
        });
    }

    /// Holds for `millis` every answer to a request whose body holds `words`, on any path, as a host
    /// does that is slow on one kind of question: for a test that what waits on it waits alone.
    /// [`Self::answer_all_again`] ends it.
    pub fn hold_where(&self, words: &str, millis: u64) {
        self.with_state(|s| {
            s.held_where
                .push((words.to_string(), std::time::Duration::from_millis(millis)))
        });
    }

    /// The most chat answers and held answers the stub was sending at once.
    pub fn max_in_flight(&self) -> usize {
        self.with_state(|s| s.max_in_flight)
    }

    /// Counts the most chat answers at once afresh, from now.
    pub fn reset_max_in_flight(&self) {
        self.with_state(|s| s.max_in_flight = s.in_flight);
    }

    /// Queues the next chat answer, for `/api/chat` or `/v1/chat/completions`. The support check's split
    /// of several claims is queued as it is asked for, one answer a claim (S435).
    pub fn script_chat(&self, script: ChatScript) {
        let scripts = split_by_claim(&script).unwrap_or_else(|| vec![(None, script)]);
        self.with_state(|s| {
            for (claim, script) in scripts {
                match claim {
                    Some(claim) => s.splits.push((claim, script)),
                    None => s.chats.push_back(script),
                }
            }
        });
    }

    /// Drops the chat answers still queued, so what is asked next meets only those queued after.
    pub fn drop_chat_scripts(&self) {
        self.with_state(|s| {
            s.chats.clear();
            s.splits.clear();
        });
    }

    /// A chat model that refuses every call from now on (S399): each chat request, at `/api/chat` or
    /// `/v1/chat/completions`, is answered 500 with [`REFUSED`], whatever is scripted. What else the
    /// host serves, such as a decision model, answers as before.
    pub fn refuse_chat(&self) {
        self.with_state(|s| s.refusing = true);
    }

    /// A chat model that refuses every call from now on but those whose request holds `words`, which
    /// are answered as scripted (S407): for a path whose one needed chat call is known by its words.
    pub fn refuse_chat_but(&self, words: &str) {
        self.with_state(|s| {
            s.refusing = true;
            s.refusing_but.push(words.to_string());
        });
    }

    /// Every request received so far.
    pub fn requests(&self) -> Vec<Recorded> {
        self.with_state(|s| s.requests.clone())
    }

    /// Stops the stub and waits until it has: its listener is closed, so a connection to its address
    /// is refused from the next line on, and every connection it took is closed unanswered. Dropping
    /// it stops it only once the runtime next runs it, so a request sent just after may still be taken.
    pub async fn stop(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
        let taken =
            std::mem::take(&mut *self.connections.lock().unwrap_or_else(|p| p.into_inner()));
        for c in &taken {
            c.abort();
        }
        for c in taken {
            let _ = c.await;
        }
    }

    fn with_state<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        let mut guard = match self.state.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        f(&mut guard)
    }
}

impl Drop for StubServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(mut socket: TcpStream, state: Arc<Mutex<State>>) -> std::io::Result<()> {
    state.lock().unwrap_or_else(|p| p.into_inner()).connections += 1;
    let mut reused = false;
    while serve_one(&mut socket, &state, reused).await? {
        reused = true;
    }
    Ok(())
}

/// Reads and answers one request; whether the connection is kept for another.
async fn serve_one(
    socket: &mut TcpStream,
    state: &Arc<Mutex<State>>,
    reused: bool,
) -> std::io::Result<bool> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        let n = socket.read(&mut chunk).await?;
        if n == 0 {
            return Ok(false);
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > 1 << 20 {
            return Ok(false);
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let method = first.next().unwrap_or("").to_string();
    let target = first.next().unwrap_or("/");
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query.to_string()),
        None => (target.to_string(), String::new()),
    };
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < length {
        let n = socket.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }

    // Kept beside this request, never in the shared state: another request may arrive before it is
    // answered, and each must be answered for what it asked.
    let this: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let unanswered = {
        let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
        // The app's own test of a decision model: answered, and kept out of what a test counts.
        let the_test = st.decision_test_unrecorded
            && path == "/v1/systemone"
            && this["questions"].as_object().is_some_and(|q| {
                !q.is_empty() && q.keys().all(|k| DECISION_TEST.contains(&k.as_str()))
            });
        if !the_test {
            st.requests.push(Recorded {
                method: method.clone(),
                path: path.clone(),
                query,
                target: target.to_string(),
                headers,
                body,
            });
        }
        let hung = !st.hanging.is_empty() && {
            let asked = this.to_string();
            st.hanging.iter().any(|w| asked.contains(w.as_str()))
        };
        if reused || hung {
            // Only a kept connection is reused: closed as the request arrives.
            Some(Unanswered::Closed(Vec::new()))
        } else {
            st.unanswered.get(&path).cloned()
        }
    };
    match unanswered {
        Some(Unanswered::Closed(bytes)) => return socket.write_all(&bytes).await.map(|()| false),
        Some(Unanswered::Reset) => return socket.set_zero_linger().map(|()| false),
        Some(Unanswered::Stalled(bytes)) => {
            socket.write_all(&bytes).await?;
            let mut buf = [0u8; 1024];
            while socket.read(&mut buf).await? > 0 {}
            return Ok(false);
        }
        None => {}
    }
    let (canned, chat, model, held, keep) = {
        let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
        let excepted = !st.refusing_but.is_empty() && {
            let asked = this.to_string();
            st.refusing_but.iter().any(|w| asked.contains(w.as_str()))
        };
        let refused = (st.refusing && !excepted && (path == "/api/chat" || path == OPENAI_CHAT))
            .then(|| Canned {
                status: 500,
                headers: vec![("content-type".into(), "application/json".into())],
                body: json!({ "error": REFUSED }).to_string().into_bytes(),
            });
        let failed = (!st.failing.is_empty())
            .then(|| {
                let asked = this.to_string();
                st.failing
                    .iter()
                    .find(|(w, _)| asked.contains(w.as_str()))
                    .map(|(_, status)| *status)
            })
            .flatten()
            .map(|status| Canned {
                status,
                headers: vec![("content-type".into(), "application/json".into())],
                body: json!({ "error": "the model is not loaded" })
                    .to_string()
                    .into_bytes(),
            });
        let canned = refused
            .or(failed)
            .or_else(|| st.canned.get(&path).cloned())
            .or_else(|| {
                let answers = st.answering.get(&path)?;
                let said: serde_json::Map<String, Value> = this["questions"]
                    .as_object()?
                    .iter()
                    .filter_map(|(asked_as, question)| {
                        // Questions of several pairs asked together carry the pair's name before
                        // their own (S427).
                        let id = &asked_as
                            .rsplit_once("__")
                            .map_or_else(|| asked_as.clone(), |(_, own)| own.to_string());
                        let instructed = st
                            .instructed
                            .iter()
                            .find(|(words, _)| {
                                question.as_object().is_some_and(|q| {
                                    q.values().any(|v| {
                                        v.as_str().is_some_and(|t| t.contains(words.as_str()))
                                    })
                                })
                            })
                            .map(|(_, answer)| answer.clone());
                        let holds = |words: &str| {
                            question.as_object().is_some_and(|q| {
                                q.values()
                                    .any(|v| v.as_str().is_some_and(|t| t.contains(words)))
                            })
                        };
                        let stated = st
                            .stating
                            .iter()
                            .find(|(words, state, _)| {
                                holds(words)
                                    && this["state"]
                                        .as_str()
                                        .is_some_and(|s| s.contains(state.as_str()))
                            })
                            .map(|(_, _, answer)| answer.clone());
                        let chosen = st
                            .choosing
                            .iter()
                            .filter(|(asked, _, _, words)| {
                                asked == id && words.as_deref().is_none_or(holds)
                            })
                            .find_map(|(_, saying, p, _)| {
                                choosing(question, &this["state"], saying, *p)
                            });
                        let offered = st
                            .offering
                            .iter()
                            .find(|(criterion, _)| question["criteria"].get(criterion).is_some())
                            .map(|(_, answer)| answer.clone());
                        Some((
                            asked_as.clone(),
                            stated
                                .or(instructed)
                                .or(chosen)
                                .or(offered)
                                .or_else(|| answers.get(id).cloned())
                                // Each pair of a page of events is answered as one pair is.
                                .or_else(|| {
                                    let (kind, number) = id.split_once('_')?;
                                    number.parse::<usize>().ok()?;
                                    (kind == "same").then(|| answers.get(kind).cloned())?
                                })
                                .or_else(|| {
                                    told(id, question, &this["state"], st.causes.as_ref()?)
                                })?,
                        ))
                    })
                    .collect();
                Some(Canned {
                    status: 200,
                    headers: vec![("content-type".into(), "application/json".into())],
                    body: serde_json::json!({ "answers": said })
                        .to_string()
                        .into_bytes(),
                })
            });
        let chat = if canned.is_none() && (path == "/api/chat" || path == OPENAI_CHAT) {
            // A split scripted for one claim goes to the call that asks about that claim.
            let asked = this["messages"]
                .as_array()
                .and_then(|m| m.last())
                .and_then(|m| m["content"].as_str())
                .unwrap_or_default()
                .to_string();
            let at = (st.splits.iter())
                .position(|(claim, _)| asked == format!("The claims:\n\n1. {claim}\n"));
            Some(match at {
                Some(i) => Some(st.splits.remove(i).1),
                None => st.chats.pop_front(),
            })
        } else {
            None
        };
        let held = st.held.get(&path).copied().or_else(|| {
            let asked = this.to_string();
            st.held_where
                .iter()
                .find(|(w, _)| asked.contains(w.as_str()))
                .map(|(_, d)| *d)
        });
        (canned, chat, st.chat_model.clone(), held, st.keep_alive)
    };

    let scripted = matches!(chat, Some(Some(_))) || held.is_some();
    if scripted {
        let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
        st.in_flight += 1;
        st.max_in_flight = st.max_in_flight.max(st.in_flight);
    }
    if let Some(Some(script)) = &chat
        && let Some(d) = script.delay
    {
        tokio::time::sleep(d).await;
    }
    if let Some(d) = held {
        tokio::time::sleep(d).await;
    }
    let sent = answer(socket, canned, chat, &path, &model, keep).await;
    if scripted {
        let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
        st.in_flight -= 1;
    }
    sent.map(|()| keep)
}

async fn answer(
    socket: &mut TcpStream,
    canned: Option<Canned>,
    chat: Option<Option<ChatScript>>,
    path: &str,
    model: &str,
    keep: bool,
) -> std::io::Result<()> {
    let connection = Connection(keep);
    match (canned, chat) {
        (Some(c), _) => write_whole(socket, c.status, &c.headers, &c.body, connection).await,
        (None, Some(Some(script))) => match (&script.error, path == OPENAI_CHAT) {
            (Some((status, message)), false) => {
                let body = json!({ "error": message }).to_string();
                write_whole(socket, *status, &json_type(), body.as_bytes(), connection).await
            }
            (Some((status, message)), true) => {
                let body = json!({ "error": { "message": message } }).to_string();
                write_whole(socket, *status, &json_type(), body.as_bytes(), connection).await
            }
            (None, false) => {
                write_ndjson(
                    socket,
                    &script.lines(model),
                    script.hang_after,
                    script.break_after,
                    connection,
                )
                .await
            }
            (None, true) => {
                write_events(
                    socket,
                    &script.events(model),
                    script.hang_after,
                    script.break_after,
                    connection,
                )
                .await
            }
        },
        (None, Some(None)) => {
            let body = json!({"error": "the stub has no scripted answer left"}).to_string();
            write_whole(socket, 500, &json_type(), body.as_bytes(), connection).await
        }
        (None, None) => {
            let body = json!({ "error": format!("the stub has nothing at {path}") }).to_string();
            write_whole(socket, 404, &json_type(), body.as_bytes(), connection).await
        }
    }
}

/// Whether an answer keeps its connection open for another request, or closes it once sent.
#[derive(Clone, Copy)]
struct Connection(bool);

impl Connection {
    fn header(self) -> &'static str {
        if self.0 { "keep-alive" } else { "close" }
    }

    /// Ends an answer sent whole: the connection closed unless it is kept.
    async fn end(self, socket: &mut TcpStream) -> std::io::Result<()> {
        if self.0 {
            socket.flush().await
        } else {
            socket.shutdown().await
        }
    }
}

fn json_type() -> Vec<(String, String)> {
    vec![("content-type".into(), "application/json".into())]
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        302 => "Found",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Status",
    }
}

async fn write_whole(
    socket: &mut TcpStream,
    status: u16,
    headers: &[(String, String)],
    body: &[u8],
    connection: Connection,
) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {status} {}\r\n", reason(status));
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!(
        "content-length: {}\r\nconnection: {}\r\n\r\n",
        body.len(),
        connection.header()
    ));
    socket.write_all(head.as_bytes()).await?;
    socket.write_all(body).await?;
    connection.end(socket).await
}

/// An OpenAI-compatible server's chat path.
const OPENAI_CHAT: &str = "/v1/chat/completions";

/// Streams server-sent events as HTTP chunks, one event per chunk, as SGLang and vLLM do.
async fn write_events(
    socket: &mut TcpStream,
    events: &[String],
    hang_after: Option<usize>,
    break_after: Option<usize>,
    connection: Connection,
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\nconnection: {}\r\n\r\n",
        connection.header()
    );
    socket.write_all(head.as_bytes()).await?;
    for (i, event) in events.iter().enumerate() {
        if hang_after == Some(i) {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
        if break_after == Some(i) {
            // No closing chunk: the body ends part way, as a dropped connection's does.
            return socket.shutdown().await;
        }
        let data = format!("data: {event}\n\n");
        socket
            .write_all(format!("{:x}\r\n{data}\r\n", data.len()).as_bytes())
            .await?;
        socket.flush().await?;
    }
    socket.write_all(b"0\r\n\r\n").await?;
    connection.end(socket).await
}

/// Streams NDJSON lines as HTTP chunks, one frame per chunk, as Ollama does.
async fn write_ndjson(
    socket: &mut TcpStream,
    lines: &[String],
    hang_after: Option<usize>,
    break_after: Option<usize>,
    connection: Connection,
) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ntransfer-encoding: chunked\r\nconnection: {}\r\n\r\n",
        connection.header()
    );
    socket.write_all(head.as_bytes()).await?;
    for (i, line) in lines.iter().enumerate() {
        if hang_after == Some(i) {
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
        if break_after == Some(i) {
            // No closing chunk: the body ends part way, as a dropped connection's does.
            return socket.shutdown().await;
        }
        let data = format!("{line}\n");
        socket
            .write_all(format!("{:x}\r\n{data}\r\n", data.len()).as_bytes())
            .await?;
        socket.flush().await?;
    }
    socket.write_all(b"0\r\n\r\n").await?;
    connection.end(socket).await
}

/// A host on 127.0.0.1 that keeps its connections open, as Ollama, SGLang and vLLM do, answering every
/// request `ok`; with how many connections it has taken.
pub async fn host_that_keeps_its_connections_open()
-> std::io::Result<(HostPort, Arc<std::sync::atomic::AtomicUsize>)> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = listener_on_a_new_port().await?;
    let port = listener.local_addr()?.port();
    let connections = Arc::new(AtomicUsize::new(0));
    let counted = connections.clone();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                loop {
                    let mut head = Vec::new();
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => head.extend_from_slice(&buf[..n]),
                        }
                    }
                    let reply = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok";
                    if socket.write_all(reply).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    Ok((HostPort::new("127.0.0.1", port), connections))
}

/// `http://127.0.0.1:<port>` where nothing listens: a port bound and released at once, one no
/// stub of this process has had or will have.
pub fn unused_local_url() -> std::io::Result<String> {
    let mut seen_again = Vec::new();
    for _ in 0..PORT_TRIES {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        if first_time(port) {
            return Ok(format!("http://127.0.0.1:{port}"));
        }
        seen_again.push(listener);
    }
    Err(no_new_port())
}

/// A listener on 127.0.0.1 at a port no stub of this process has had. The code under test keeps
/// records by a host's address (its queue, whether it answers): a later test's stub given an
/// earlier one's port would start with that stub's records. A port seen again is held until a
/// new one is found, so it is not given straight back.
async fn listener_on_a_new_port() -> std::io::Result<TcpListener> {
    let mut seen_again = Vec::new();
    for _ in 0..PORT_TRIES {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        if first_time(listener.local_addr()?.port()) {
            return Ok(listener);
        }
        seen_again.push(listener);
    }
    Err(no_new_port())
}

/// How many ports are tried for one no stub has had.
const PORT_TRIES: usize = 64;

/// Whether no stub or unused address of this process had `port` before, noting that it has now.
fn first_time(port: u16) -> bool {
    static HAD: std::sync::OnceLock<Mutex<std::collections::HashSet<u16>>> =
        std::sync::OnceLock::new();
    HAD.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(port)
}

fn no_new_port() -> std::io::Error {
    std::io::Error::other(format!(
        "no port found in {PORT_TRIES} tries that no stub of this process had"
    ))
}

// ---------------------------------------------------------------------------------------------
// A stand-in for the tailnet library (S130)
// ---------------------------------------------------------------------------------------------

use crate::tailnet::{Auth, Fut, Io, KeyStore, Library, Node, Own};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};

/// Somewhere to keep a node's keys in a test: memory. Clones share it.
#[derive(Clone, Default)]
pub struct MemoryKeys {
    kept: Arc<Mutex<Option<Vec<u8>>>>,
    failing: Arc<AtomicBool>,
}

impl MemoryKeys {
    pub fn new() -> Self {
        Self::default()
    }

    /// The keys kept now.
    pub fn kept(&self) -> Option<Vec<u8>> {
        self.kept.lock().ok().and_then(|k| k.clone())
    }

    /// Makes every later save fail (or succeed again).
    pub fn fail_saves(&self, failing: bool) {
        self.failing.store(failing, Ordering::SeqCst);
    }
}

impl KeyStore for MemoryKeys {
    fn load(&self) -> Result<Option<Vec<u8>>, String> {
        Ok(self.kept())
    }

    fn save(&self, keys: &[u8]) -> Result<(), String> {
        if self.failing.load(Ordering::SeqCst) {
            return Err("saves are failing".into());
        }
        *self.kept.lock().map_err(|e| e.to_string())? = Some(keys.to_vec());
        Ok(())
    }

    fn forget(&self) -> Result<(), String> {
        *self.kept.lock().map_err(|e| e.to_string())? = None;
        Ok(())
    }
}

#[derive(Default)]
struct StandIn {
    made: u32,
    starts: Vec<(Vec<u8>, Option<String>)>,
    stops: u32,
    connects: u32,
    /// The keys the tailnet knows as its nodes.
    signed_in: Vec<Vec<u8>>,
    peers: Vec<StandInPeer>,
    start_fails: Option<String>,
    start_hangs: bool,
    /// How long each start takes before it answers.
    start_takes: Option<std::time::Duration>,
    /// Nodes started from now on never answer their asks.
    new_nodes_silent: bool,
    connect_hangs: bool,
    nodes: Vec<Arc<StandInNode>>,
    /// The computer's name the node is named after (S320), where a test gives one.
    computer: Option<Option<String>>,
}

/// A peer of the invented tailnet: its name, its tailnet address, and where each of its ports
/// really listens.
struct StandInPeer {
    name: String,
    ip: IpAddr,
    ports: Vec<(u16, SocketAddr)>,
}

/// An address that takes connections and never answers them ([`StubServer::go_silent`]).
pub struct Silent {
    _listener: std::net::TcpListener,
}

/// A stand-in for the tailnet library. Clones share one invented tailnet.
#[derive(Clone, Default)]
pub struct StandInTailnet {
    state: Arc<Mutex<StandIn>>,
}

struct StandInNode {
    tailnet: StandInTailnet,
    keys: Vec<u8>,
    /// Running on with no control connection: asks for its own node fail.
    lost: AtomicBool,
    stopped: AtomicBool,
    /// Its asks never answer, as the library's do while the network is down.
    silent: AtomicBool,
}

impl StandInTailnet {
    /// The name every stand-in node has on its tailnet.
    pub const NODE_NAME: &'static str = "causal-companion";
    /// The address every stand-in node has on its tailnet.
    pub const NODE_ADDRESS: &'static str = "100.64.0.1";
    /// The control server the stand-in names in the log.
    pub const CONTROL: &'static str = "control.tailnet.example:443";
    /// The link a node not yet signed in is given.
    pub const LINK: &'static str = "https://login.tailnet.example/a/1a2b3c4d";

    pub fn new() -> Self {
        Self::default()
    }

    /// Names this computer for the node's name (S320): `None` as one whose name cannot be read.
    pub fn named_after(&self, computer: Option<&str>) {
        self.with(|s| s.computer = Some(computer.map(str::to_string)));
    }

    fn with<T>(&self, f: impl FnOnce(&mut StandIn) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(|p| p.into_inner()))
    }

    /// The person signed in on a device of theirs: every node started so far is now the tailnet's.
    pub fn approve(&self) {
        self.with(|s| {
            let keys: Vec<Vec<u8>> = s.starts.iter().map(|(k, _)| k.clone()).collect();
            s.signed_in.extend(keys);
        });
    }

    /// A peer of the tailnet by its name, one of its ports really listening at `at` (a stub server).
    pub fn peer(&self, name: &str, port: u16, at: &HostPort) {
        let at = SocketAddr::new(at.ip().unwrap_or(IpAddr::from([127, 0, 0, 1])), at.port);
        self.with(|s| {
            let name = name.to_ascii_lowercase();
            match s.peers.iter_mut().find(|p| p.name == name) {
                Some(peer) => peer.ports.push((port, at)),
                None => {
                    let ip = IpAddr::from([100, 64, 0, 2 + s.peers.len() as u8]);
                    s.peers.push(StandInPeer {
                        name,
                        ip,
                        ports: vec![(port, at)],
                    });
                }
            }
        });
    }

    /// Every start so far: the keys the node was started on and the auth key it was given.
    pub fn starts(&self) -> Vec<(Vec<u8>, Option<String>)> {
        self.with(|s| s.starts.clone())
    }

    /// How many nodes were stopped.
    pub fn stops(&self) -> u32 {
        self.with(|s| s.stops)
    }

    /// How many streams were asked for.
    pub fn connects(&self) -> u32 {
        self.with(|s| s.connects)
    }

    /// Makes every later start fail with these words (or succeed again).
    pub fn fail_starts(&self, why: Option<&str>) {
        self.with(|s| s.start_fails = why.map(str::to_string));
    }

    /// Makes every later start wait without end, as the library does with no network.
    pub fn hang_starts(&self, hanging: bool) {
        self.with(|s| s.start_hangs = hanging);
    }

    /// Makes every later start take this long to answer (or answer at once again).
    pub fn slow_starts(&self, takes: Option<std::time::Duration>) {
        self.with(|s| s.start_takes = takes);
    }

    /// Makes the asks of every node started from now on never answer, as the library's do while
    /// its control server cannot be reached (or answer again).
    pub fn silence_new(&self, silent: bool) {
        self.with(|s| s.new_nodes_silent = silent);
    }

    /// The tailnet no longer knows its nodes, as when their keys expire or the computer is removed
    /// there: each is given the sign-in link again until the person signs it in.
    pub fn expire(&self) {
        self.with(|s| s.signed_in.clear());
    }

    /// How many nodes run now: started and not stopped.
    pub fn running(&self) -> usize {
        self.with(|s| {
            s.nodes
                .iter()
                .filter(|n| !n.stopped.load(Ordering::SeqCst))
                .count()
        })
    }

    /// Makes every later stream wait without end to open.
    pub fn hang_connects(&self, hanging: bool) {
        self.with(|s| s.connect_hangs = hanging);
    }

    fn newest(&self) -> Option<Arc<StandInNode>> {
        self.with(|s| s.nodes.last().cloned())
    }

    /// The running node loses its control connection and runs on: asks for its own node fail.
    pub fn lose_control(&self) {
        if let Some(n) = self.newest() {
            n.lost.store(true, Ordering::SeqCst);
        }
    }

    /// The running node stops by itself, as the library's does after its control task fails.
    pub fn stop_newest(&self) {
        if let Some(n) = self.newest() {
            n.stopped.store(true, Ordering::SeqCst);
        }
    }

    /// The running node's asks never answer from now on.
    pub fn silence_newest(&self) {
        if let Some(n) = self.newest() {
            n.silent.store(true, Ordering::SeqCst);
        }
    }
}

impl Library for StandInTailnet {
    fn node_name(&self) -> (String, Option<&'static str>) {
        match self.with(|s| s.computer.clone()) {
            Some(computer) => crate::tailnet::node_name_for(computer.as_deref()),
            None => (crate::tailnet::NODE_BASE.to_string(), None),
        }
    }

    fn new_keys(&self) -> Result<Vec<u8>, String> {
        Ok(self.with(|s| {
            s.made += 1;
            format!("stand-in node keys {}", s.made).into_bytes()
        }))
    }

    fn start(
        &self,
        keys: Vec<u8>,
        auth_key: Option<String>,
    ) -> Fut<'static, Result<Arc<dyn Node>, String>> {
        let tailnet = self.clone();
        Box::pin(async move {
            let (hangs, takes, fails, silent) = tailnet.with(|s| {
                s.starts.push((keys.clone(), auth_key.clone()));
                (
                    s.start_hangs,
                    s.start_takes,
                    s.start_fails.clone(),
                    s.new_nodes_silent,
                )
            });
            if hangs {
                std::future::pending::<()>().await;
            }
            if let Some(takes) = takes {
                tokio::time::sleep(takes).await;
            }
            if let Some(why) = fails {
                return Err(why);
            }
            let node = Arc::new(StandInNode {
                tailnet: tailnet.clone(),
                keys: keys.clone(),
                lost: AtomicBool::new(false),
                stopped: AtomicBool::new(false),
                silent: AtomicBool::new(silent),
            });
            tailnet.with(|s| {
                // An auth key signs the node in at once.
                if auth_key.is_some() {
                    s.signed_in.push(keys);
                }
                s.nodes.push(node.clone());
            });
            Ok(node as Arc<dyn Node>)
        })
    }

    fn control(&self) -> String {
        Self::CONTROL.to_string()
    }

    fn code(&self, link: &str) -> Option<Vec<String>> {
        // No QR code: a square of the same shape, different for each link.
        let seed = link
            .bytes()
            .fold(0usize, |a, b| a.wrapping_mul(31) + b as usize);
        Some(
            (0..21)
                .map(|r| {
                    (0..21)
                        .map(|c| {
                            if (seed >> ((r * 21 + c) % 60)) & 1 == 1 {
                                '#'
                            } else {
                                '.'
                            }
                        })
                        .collect()
                })
                .collect(),
        )
    }
}

impl StandInNode {
    async fn answering(&self) -> Result<(), String> {
        if self.silent.load(Ordering::SeqCst) {
            std::future::pending::<()>().await;
        }
        if self.stopped.load(Ordering::SeqCst) {
            return Err("the node has stopped".into());
        }
        Ok(())
    }
}

impl Node for StandInNode {
    fn auth(&self) -> Fut<'_, Result<Auth, String>> {
        Box::pin(async move {
            self.answering().await?;
            let signed_in = self.tailnet.with(|s| s.signed_in.contains(&self.keys));
            Ok(if signed_in {
                Auth::SignedIn
            } else {
                Auth::SignInAt(StandInTailnet::LINK.to_string())
            })
        })
    }

    fn own(&self) -> Fut<'_, Result<Own, String>> {
        Box::pin(async move {
            self.answering().await?;
            if self.lost.load(Ordering::SeqCst) {
                return Err("no control connection".into());
            }
            Ok(Own {
                name: StandInTailnet::NODE_NAME.to_string(),
                address: StandInTailnet::NODE_ADDRESS
                    .parse()
                    .map_err(|_| "no address".to_string())?,
            })
        })
    }

    fn peer<'a>(&'a self, name: &'a str) -> Fut<'a, Result<Option<IpAddr>, String>> {
        Box::pin(async move {
            self.answering().await?;
            let name = name.to_ascii_lowercase();
            Ok(self
                .tailnet
                .with(|s| s.peers.iter().find(|p| p.name == name).map(|p| p.ip)))
        })
    }

    fn connect(&self, to: SocketAddr) -> Fut<'_, Result<Box<dyn Io>, String>> {
        Box::pin(async move {
            self.answering().await?;
            let (hangs, real) = self.tailnet.with(|s| {
                s.connects += 1;
                let real = s
                    .peers
                    .iter()
                    .find(|p| p.ip == to.ip())
                    .and_then(|p| p.ports.iter().find(|(port, _)| *port == to.port()))
                    .map(|(_, at)| *at);
                (s.connect_hangs, real)
            });
            if hangs {
                std::future::pending::<()>().await;
            }
            let real = real.ok_or_else(|| format!("the tailnet has no peer at {to}"))?;
            let stream = TcpStream::connect(real).await.map_err(|e| e.to_string())?;
            Ok(Box::new(stream) as Box<dyn Io>)
        })
    }

    fn stop(&self) -> Fut<'_, ()> {
        Box::pin(async move {
            self.stopped.store(true, Ordering::SeqCst);
            self.tailnet.with(|s| s.stops += 1);
        })
    }
}

/// What the causes step's question `id` is answered about `state`, a page of numbered statements, of
/// texts whose causes are `causes`.
fn told(
    id: &str,
    question: &Value,
    state: &Value,
    causes: &[(String, String, String)],
) -> Option<Value> {
    let asks = question["instructions"].as_str()?;
    let page: Vec<(&str, &str)> = state
        .as_str()?
        .lines()
        .filter_map(|l| l.strip_prefix('[')?.split_once("] "))
        .collect();
    let number = asks.split('[').nth(1)?.split(']').next()?;
    let about = page.iter().find(|(n, _)| *n == number)?.1;
    let sure = |yes: bool| Some(json!({"type": "noul", "noul": if yes { 0.97 } else { 0.03 }}));
    if id.starts_with("holds_") {
        return sure(false);
    }
    if id.starts_with("leads_") {
        return sure(causes.iter().any(|c| c.0 == about));
    }
    if id.starts_with("reasoned_") {
        return sure(causes.iter().any(|c| c.1 == about));
    }
    let quoted = |n: usize| asks.split('"').nth(2 * n + 1).unwrap_or_default();
    let criteria = question["criteria"].as_object()?;
    let numbered = |says: &str| {
        let (n, _) = page.iter().find(|(_, words)| *words == says)?;
        criteria.contains_key(*n).then_some(*n)
    };
    let key = match id {
        _ if id.starts_with("states_") && causes.is_empty() => "label",
        _ if id.starts_with("states_") => "event",
        _ if id.starts_with("check_") => {
            let pair = |c: &&(String, String, String)| c.0 == quoted(0) && c.1 == quoted(1);
            causes.iter().find(pair).map_or("none", |c| c.2.as_str())
        }
        _ if id.starts_with("effects_") => causes
            .iter()
            .filter(|c| c.0 == about)
            .find_map(|c| numbered(&c.1))
            .unwrap_or("none"),
        _ if id.starts_with("reason_") => causes
            .iter()
            .filter(|c| c.1 == about)
            .find_map(|c| numbered(&c.0))
            .unwrap_or("none"),
        // Who, when and where (S427): nothing a test's text says of a name, unless the test answers it.
        _ if id.starts_with("part_") && criteria.contains_key("named") => "named",
        _ if id.starts_with("part_") => "other",
        _ => return None,
    };
    let rest = 0.03 / (criteria.len().max(2) - 1) as f64;
    let probabilities: serde_json::Map<String, Value> = criteria
        .keys()
        .map(|k| (k.clone(), json!(if k == key { 0.97 } else { rest })))
        .collect();
    Some(json!({"type": "choice", "choice": key, "probabilities": probabilities}))
}

/// A choice answer to `question`: the option whose criterion says `saying`, at `p`, the rest spread
/// over the others; `None` when no option says it. Options with no words of their own have them
/// beneath the state, a line each.
fn choosing(question: &Value, state: &Value, saying: &str, p: f64) -> Option<Value> {
    let beneath = |key: &str| {
        let head = format!("- {key}: ");
        state
            .as_str()
            .unwrap_or_default()
            .lines()
            .rev()
            .find_map(|l| l.strip_prefix(head.as_str()))
            .is_some_and(|says| says.contains(saying))
    };
    let criteria = question["criteria"].as_object()?;
    let key = criteria
        .iter()
        .find(|(key, text)| {
            text.as_str()
                .map_or_else(|| beneath(key), |t| t.contains(saying))
        })
        .map(|(k, _)| k.clone())?;
    let rest = (1.0 - p) / (criteria.len().max(2) - 1) as f64;
    let probabilities: serde_json::Map<String, Value> = criteria
        .keys()
        .map(|k| (k.clone(), json!(if *k == key { p } else { rest })))
        .collect();
    Some(json!({"type": "choice", "choice": key, "probabilities": probabilities}))
}
