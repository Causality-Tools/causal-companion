//! The response cache against the stub Ollama, over real encrypted files (S153).

use super::*;
use crate::{ChatFrame, ChatMessage, ChatRequest, HostConfig, ModelClient, OllamaClient};
use crate::{DecisionModel, OllamaSystemOne, Question};
use cc_catalogue::Catalogued;
use cc_egress::testing::{ChatScript, StubServer};
use cc_egress::{EgressConfig, Gateway, Mode, OutboundLog};
use cc_store::testing::TempDir;
use cc_store::{DataDir, Key};
use futures_util::StreamExt;
use std::collections::BTreeMap;

struct Setup {
    _dir: TempDir,
    data: DataDir,
    key: Key,
    person: PersonStore,
    stub: StubServer,
    cache: ResponseCache,
    client: ModelClient,
}

const SALT: [u8; 32] = [7; 32];

async fn setup() -> Setup {
    let dir = TempDir::new("response-cache").unwrap();
    let data = DataDir::new(dir.path().join("data"));
    let key = Key::generate();
    let person = PersonStore::open(&data, &key, &SALT).unwrap();
    let cache = ResponseCache::open(person.reopen().unwrap(), "a test").unwrap();
    let stub = StubServer::ollama("stub:1b").await.unwrap();
    let (log, _) = OutboundLog::memory();
    let gw = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![stub.host_port()],
        },
        log,
    )
    .unwrap();
    let host = HostConfig {
        id: "stub".into(),
        base_url: stub.url(),
        trusted_for_private: true,
        api_key: None,
    };
    let client = ModelClient::Ollama(OllamaClient::new(gw, host))
        .with_cache(cache.clone())
        .for_role("planner")
        .with_digest("sha256:0123456789abcdef");
    Setup {
        _dir: dir,
        data,
        key,
        person,
        stub,
        cache,
        client,
    }
}

fn request(prompt: &str) -> ChatRequest {
    ChatRequest {
        purpose: crate::ChatPurpose::Write,
        model: "stub:1b".into(),
        system: Some("Answer briefly.".into()),
        messages: vec![ChatMessage::user(prompt)],
        format: None,
        think: true,
        num_ctx: 8192,
        max_reply: None,
    }
}

fn chats(stub: &StubServer) -> usize {
    stub.requests()
        .iter()
        .filter(|r| r.path == "/api/chat")
        .count()
}

fn rows(db: cc_store::Db<'_>) -> i64 {
    db.rows("SELECT count(*) FROM response_cache", &[]).unwrap()[0]
        .int(0)
        .unwrap()
}

/// The entries in the shared cache.
fn shared(person: &PersonStore) -> i64 {
    rows(person.open_shared(SHARED_FILE).unwrap().db())
}

#[tokio::test]
async fn a_call_made_again_is_answered_from_the_cache_with_no_call_and_says_so() {
    let s = setup().await;
    s.stub
        .script_chat(ChatScript::answer("It was the supplier.").with_thinking("Let me see."));
    let first = s.client.chat_reply(&request("Who?")).await.unwrap();
    assert!(!first.usage.cached);
    assert_eq!(chats(&s.stub), 1);

    let mut stream = s.client.chat(&request("Who?")).await.unwrap();
    let mut frames = Vec::new();
    while let Some(f) = stream.next().await {
        frames.push(f.unwrap());
    }
    assert_eq!(chats(&s.stub), 1, "no second call");
    assert_eq!(frames[0], ChatFrame::Thinking("Let me see.".into()));
    assert_eq!(frames[1], ChatFrame::Token("It was the supplier.".into()));
    let Some(ChatFrame::Done { text, usage }) = frames.last() else {
        panic!("no Done frame: {frames:?}");
    };
    assert_eq!(text, "It was the supplier.");
    assert!(usage.cached, "the reply says it came from the cache");
    assert_eq!(usage.tokens_out, first.usage.tokens_out);
    assert_eq!(
        s.cache.counts(),
        CacheCounts {
            asked: 1,
            answered: 1
        }
    );
    assert_eq!(
        s.cache.counts().words(),
        "2 model calls: 1 asked of a host, 1 answered from the cache"
    );
}

/// S153 and S395: the key is the whole request and the model with its digest, never the host: the
/// same call to the same model at another address, or through a recording proxy, is answered from
/// the cache.
#[tokio::test]
async fn the_key_is_the_request_and_the_model_never_the_host() {
    let s = setup().await;
    for _ in 0..5 {
        s.stub.script_chat(ChatScript::answer("An answer."));
    }
    s.client.chat_reply(&request("Who?")).await.unwrap();
    // Another prompt, thinking off, another context size, another digest: each is a new call.
    s.client.chat_reply(&request("Why?")).await.unwrap();
    let mut no_think = request("Who?");
    no_think.think = false;
    s.client.chat_reply(&no_think).await.unwrap();
    let mut smaller = request("Who?");
    smaller.num_ctx = 4096;
    s.client.chat_reply(&smaller).await.unwrap();
    let other_digest = s.client.clone().with_digest("sha256:fedcba");
    other_digest.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!(chats(&s.stub), 5);
    // The role it is kept under is not part of the key: the same call for another role is a hit.
    s.client
        .clone()
        .for_role("checker")
        .chat_reply(&request("Who?"))
        .await
        .unwrap();
    assert_eq!(chats(&s.stub), 5);

    // The same model at an address nothing listens on: answered from the cache, so never sent.
    let (log, _) = OutboundLog::memory();
    let nowhere = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![],
        },
        log,
    )
    .unwrap();
    let elsewhere = ModelClient::Ollama(OllamaClient::new(
        nowhere,
        HostConfig {
            id: "elsewhere".into(),
            base_url: "http://127.0.0.1:9".into(),
            trusted_for_private: true,
            api_key: None,
        },
    ))
    .with_cache(s.cache.clone())
    .for_role("planner")
    .with_digest("sha256:0123456789abcdef");
    let r = elsewhere.chat_reply(&request("Who?")).await.unwrap();
    assert!(r.usage.cached);
    assert_eq!(chats(&s.stub), 5);

    let a = CallKey {
        call: "chat",
        model: "m",
        digest: None,
        quantisation: None,
        request: &json!({"a": 1}),
        host_kind: "ollama",
        address: "http://localhost:11434",
        decision: None,
    };
    let b = CallKey {
        address: "http://10.0.0.2:11434",
        ..a
    };
    let c = CallKey {
        call: "decision",
        ..a
    };
    let d = CallKey {
        host_kind: "openai",
        ..a
    };
    let e = CallKey {
        quantisation: Some("q8"),
        ..a
    };
    assert_eq!(a.hash().len(), 64);
    assert_eq!(a.hash(), b.hash(), "another address");
    assert_eq!(a.hash(), d.hash(), "another kind of host");
    assert_ne!(a.hash(), c.hash());
    assert_ne!(a.hash(), e.hash(), "another quantisation is another model");
    // The key before S395 held the host.
    assert_ne!(a.old_hash(), b.old_hash());
    assert_ne!(a.hash(), a.old_hash());
}

/// S395, criterion 3: a reply kept under the key before S395 still answers, and is kept again under
/// its new key with its age, so landing the change asks nothing.
#[tokio::test]
async fn a_reply_kept_under_the_old_key_answers_and_is_kept_under_the_new() {
    let s = setup().await;
    s.stub.script_chat(ChatScript::answer("Kept before."));
    s.client.chat_reply(&request("Who?")).await.unwrap();
    // As the store held it before S395: under the old key, made ten days ago.
    let shared = s.person.open_shared(SHARED_FILE).unwrap();
    let key = |old: bool| {
        let body = OllamaClient::sent_body(&request("Who?"));
        let k = CallKey {
            call: "chat",
            model: "stub:1b",
            digest: Some("sha256:0123456789abcdef"),
            quantisation: None,
            request: &body,
            host_kind: "ollama",
            address: &s.stub.url(),
            decision: None,
        };
        if old { k.old_hash() } else { k.hash() }
    };
    let ten_days_ago = now_ms() - 10 * DAY_MS;
    let made = shared
        .db()
        .exec(
            "UPDATE response_cache SET key = ?1, made_at = ?2 WHERE key = ?3",
            &[
                Val::from(key(true)),
                Val::Int(ten_days_ago),
                Val::from(key(false)),
            ],
        )
        .unwrap();
    assert_eq!(made, 1, "the entry moved to its old key");
    let fresh = ResponseCache::open(s.person.reopen().unwrap(), "a test").unwrap();
    let client = s.client.clone().with_cache(fresh.clone());
    let r = client.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!((r.text.as_str(), r.usage.cached), ("Kept before.", true));
    assert_eq!(chats(&s.stub), 1, "nothing asked");
    let rows = shared
        .db()
        .rows(
            "SELECT made_at FROM response_cache WHERE key = ?1",
            &[Val::from(key(false))],
        )
        .unwrap();
    assert_eq!(rows[0].int(0).unwrap(), ten_days_ago, "kept with its age");
    assert!(fresh.misses().is_empty());
}

#[tokio::test]
async fn only_a_complete_reply_is_kept() {
    let s = setup().await;
    // An error.
    s.stub
        .script_chat(ChatScript::error(500, "the model crashed"));
    assert!(s.client.chat_reply(&request("Who?")).await.is_err());
    // A reply cut at its cap, and cut again when asked once more.
    let cut = r#"{"message":{"role":"assistant","content":"and so on"},"done":true,"done_reason":"length","eval_count":4096}"#;
    s.stub.script_chat(ChatScript::raw(&[cut]));
    s.stub.script_chat(ChatScript::raw(&[cut]));
    let err = s.client.chat_reply(&request("Who?")).await.unwrap_err();
    assert_eq!(err.entry().problem, "models/reply-cut");
    // A call given up part way: its stream dropped after its first frame.
    s.stub
        .script_chat(ChatScript::answer("It was the supplier."));
    let mut stream = s.client.chat(&request("Who?")).await.unwrap();
    stream.next().await.unwrap().unwrap();
    drop(stream);
    assert_eq!(shared(&s.person), 0, "nothing kept");

    // So the call is asked again, and kept once it ends whole.
    s.stub
        .script_chat(ChatScript::answer("It was the supplier."));
    let before = chats(&s.stub);
    s.client.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!(chats(&s.stub), before + 1);
    assert_eq!(shared(&s.person), 1);
}

#[tokio::test]
async fn a_structured_call_is_kept_once_its_answer_fits() {
    let s = setup().await;
    let schema = json!({"type": "object", "required": ["who"],
        "properties": {"who": {"type": "string"}}});
    // Two answers that do not fit: the call fails, and nothing is kept.
    s.stub.script_chat(ChatScript::answer("not json"));
    s.stub.script_chat(ChatScript::answer("still not json"));
    assert!(s.client.chat_json(&request("Who?"), &schema).await.is_err());
    assert_eq!(shared(&s.person), 0);

    // One that fits after the retry is kept whole, retry and all.
    s.stub.script_chat(ChatScript::answer("not json"));
    s.stub
        .script_chat(ChatScript::answer(r#"{"who": "the supplier"}"#));
    let made = s.client.chat_json(&request("Who?"), &schema).await.unwrap();
    assert!(made.retried);
    let n = chats(&s.stub);
    let again = s.client.chat_json(&request("Who?"), &schema).await.unwrap();
    assert_eq!(chats(&s.stub), n, "no call");
    assert_eq!(again.value, json!({"who": "the supplier"}));
    assert!(again.retried);
    assert!(again.reply.usage.cached);
    assert_eq!(shared(&s.person), 1, "kept once, as the structured call");
}

#[tokio::test]
async fn an_answer_that_fits_the_schema_and_not_the_further_check_is_asked_again_and_never_kept() {
    let s = setup().await;
    let schema = json!({"type": "object", "required": ["who"],
        "properties": {"who": {"type": "string", "minLength": 5}}});
    // What a schema cannot say: the name must hold more than spaces.
    let named = |v: &serde_json::Value| -> Vec<String> {
        match v["who"].as_str() {
            Some(w) if !w.trim().is_empty() => Vec::new(),
            _ => vec!["`who` should name someone".to_string()],
        }
    };
    // Twice an answer of spaces, which fits the schema: the call fails with the check's words, the
    // model was told them on its retry, and nothing is kept.
    let blank = r#"{"who": "      "}"#;
    s.stub.script_chat(ChatScript::answer(blank));
    s.stub.script_chat(ChatScript::answer(blank));
    let before = chats(&s.stub);
    let err = s
        .client
        .chat_json_fitting(&request("Who?"), &schema, &named)
        .await
        .unwrap_err();
    assert!(
        err.entry().message.contains("(`who` should name someone)"),
        "{}",
        err.entry().message
    );
    assert_eq!(chats(&s.stub), before + 2);
    let retry = s.stub.requests().pop().unwrap();
    assert!(
        String::from_utf8_lossy(&retry.body).contains("`who` should name someone"),
        "the retry is told what was wrong"
    );
    assert_eq!(shared(&s.person), 0, "nothing kept");

    // So the next time it is asked again, and an answer that passes is kept and replayed.
    s.stub
        .script_chat(ChatScript::answer(r#"{"who": "the supplier"}"#));
    s.client
        .chat_json_fitting(&request("Who?"), &schema, &named)
        .await
        .unwrap();
    assert_eq!(shared(&s.person), 1);
    let n = chats(&s.stub);
    let again = s
        .client
        .chat_json_fitting(&request("Who?"), &schema, &named)
        .await
        .unwrap();
    assert_eq!(chats(&s.stub), n, "no call");
    assert!(again.reply.usage.cached);

    // A kept answer the check does not pass is not replayed: the call is asked again.
    let stricter = |v: &serde_json::Value| -> Vec<String> {
        match v["who"].as_str() {
            Some(w) if w.contains("Ltd") => Vec::new(),
            _ => vec!["`who` should give the company's full name".to_string()],
        }
    };
    s.stub
        .script_chat(ChatScript::answer(r#"{"who": "Supplier Ltd"}"#));
    let asked = s
        .client
        .chat_json_fitting(&request("Who?"), &schema, &stricter)
        .await
        .unwrap();
    assert_eq!(chats(&s.stub), n + 1);
    assert_eq!(asked.value, json!({"who": "Supplier Ltd"}));
    assert!(!asked.reply.usage.cached);
}

#[tokio::test]
async fn a_shared_project_s_calls_are_shared_and_a_private_one_s_kept_in_its_file() {
    let s = setup().await;
    let open = s.person.create_project("Open").unwrap();
    let apart = s.person.create_project_as("Apart", true).unwrap();
    let for_open = s.client.clone().for_project(Some(open.id.clone()));
    let for_apart = s
        .client
        .clone()
        .for_project(Some(apart.id.clone()))
        .at_level(crate::Sensitivity::Private);
    s.stub
        .script_chat(ChatScript::answer("For the open project."));
    s.stub
        .script_chat(ChatScript::answer("For the private project."));
    for_open.chat_reply(&request("Who?")).await.unwrap();
    for_apart.chat_reply(&request("Where?")).await.unwrap();
    assert_eq!(shared(&s.person), 1, "the Shared project's call, shared");
    {
        let store = s.person.open_project(&apart.id, "a test").unwrap();
        assert_eq!(
            rows(store.db()),
            1,
            "the Private project's call, in its file"
        );
        let open_store = s.person.open_project(&open.id, "a test").unwrap();
        open_store.migrate(MIGRATIONS).unwrap();
        assert_eq!(rows(open_store.db()), 0);
    }
    // Another Shared project, or a call for no project, is answered from the shared entry.
    let other = s.person.create_project("Other").unwrap();
    s.client
        .clone()
        .for_project(Some(other.id.clone()))
        .chat_reply(&request("Who?"))
        .await
        .unwrap();
    s.client.chat_reply(&request("Who?")).await.unwrap();
    // A Private project reads the shared cache too, and never writes to it.
    for_apart.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!(chats(&s.stub), 2, "made once, for every project");
    assert_eq!(shared(&s.person), 1);
    // The Private project's entry is never answered for a Shared one.
    s.stub
        .script_chat(ChatScript::answer("Asked for the open project."));
    for_open.chat_reply(&request("Where?")).await.unwrap();
    assert_eq!(chats(&s.stub), 3);

    // Deleting the Private project takes its file; the shared entries it never made stay.
    s.person.delete_project(&apart.id).unwrap();
    assert!(
        !s.data.project_db(&apart.id).exists(),
        "its calls went with it"
    );
    assert_eq!(shared(&s.person), 2);
}

#[tokio::test]
async fn deleting_a_project_removes_the_shared_entries_only_it_used() {
    let s = setup().await;
    let one = s.person.create_project("One").unwrap();
    let two = s.person.create_project("Two").unwrap();
    let for_one = s.client.clone().for_project(Some(one.id.clone()));
    let for_two = s.client.clone().for_project(Some(two.id.clone()));
    s.stub.script_chat(ChatScript::answer("Both."));
    s.stub.script_chat(ChatScript::answer("One alone."));
    for_one.chat_reply(&request("Both?")).await.unwrap();
    for_two.chat_reply(&request("Both?")).await.unwrap();
    for_one.chat_reply(&request("Alone?")).await.unwrap();
    assert_eq!(shared(&s.person), 2);
    assert_eq!(s.cache.project_size(&one.id).unwrap().replies, 2);
    assert_eq!(s.cache.project_size(&two.id).unwrap().replies, 1);
    assert_eq!(
        s.cache.forget_project(&one.id).unwrap(),
        1,
        "only the one it alone used"
    );
    assert_eq!(shared(&s.person), 1);
    assert_eq!(
        s.cache.project_size(&two.id).unwrap().replies,
        1,
        "two's entry stays"
    );
    // Clearing a project's replies does the same.
    assert_eq!(s.cache.clear(Some(&two.id)).unwrap(), 1);
    assert_eq!(shared(&s.person), 0);
}

#[tokio::test]
async fn marking_a_project_private_moves_its_entries_and_shared_again_moves_them_back() {
    let s = setup().await;
    let one = s.person.create_project("One").unwrap();
    let two = s.person.create_project("Two").unwrap();
    let for_one = s.client.clone().for_project(Some(one.id.clone()));
    s.stub.script_chat(ChatScript::answer("Both."));
    s.stub.script_chat(ChatScript::answer("One alone."));
    for_one.chat_reply(&request("Both?")).await.unwrap();
    s.client
        .clone()
        .for_project(Some(two.id.clone()))
        .chat_reply(&request("Both?"))
        .await
        .unwrap();
    for_one.chat_reply(&request("Alone?")).await.unwrap();

    s.person.set_private(&one.id, true).unwrap();
    let moved = s.cache.make_private(&one.id).unwrap();
    assert_eq!(
        moved,
        CacheMoved {
            moved: 1,
            copied: 1
        }
    );
    assert_eq!(shared(&s.person), 1, "the entry two also used stays shared");
    {
        let store = s.person.open_project(&one.id, "a test").unwrap();
        assert_eq!(rows(store.db()), 2, "both in its own file now");
    }
    assert_eq!(s.cache.project_size(&one.id).unwrap().replies, 2);
    // Answered from its own file, with no call.
    let private_one = for_one.clone().at_level(crate::Sensitivity::Private);
    private_one.chat_reply(&request("Alone?")).await.unwrap();
    assert_eq!(chats(&s.stub), 2);

    s.person.set_private(&one.id, false).unwrap();
    assert_eq!(s.cache.make_shared(&one.id).unwrap().moved, 2);
    assert_eq!(shared(&s.person), 2);
    assert_eq!(s.cache.project_size(&one.id).unwrap().replies, 2);
    let store = s.person.open_project(&one.id, "a test").unwrap();
    assert_eq!(rows(store.db()), 0, "nothing left in its file");
}

#[tokio::test]
async fn an_embedding_is_kept_once_for_every_shared_project() {
    let s = setup().await;
    let one = s.person.create_project("One").unwrap();
    let apart = s.person.create_project_as("Apart", true).unwrap();
    let v = vec![0.25_f32, -1.5, 3.0];
    assert_eq!(
        s.cache
            .embedding(Some(&one.id), false, "m", Embedded::Passage, "a passage"),
        None
    );
    s.cache.keep_embedding(
        Some(&one.id),
        false,
        "m",
        Embedded::Passage,
        "a passage",
        &v,
    );
    assert_eq!(
        s.cache
            .embedding(None, false, "m", Embedded::Passage, "a passage"),
        Some(v.clone())
    );
    assert_eq!(
        s.cache
            .embedding(Some(&apart.id), true, "m", Embedded::Passage, "a passage"),
        Some(v.clone())
    );
    assert_eq!(
        s.cache
            .embedding(None, false, "another model", Embedded::Passage, "a passage"),
        None
    );
    // S397: the same words embedded as a question are another vector: a passage's never answers
    // for it, nor a question's for a passage.
    assert_eq!(
        s.cache
            .embedding(None, false, "m", Embedded::Question, "a passage"),
        None
    );
    let q = vec![1.0_f32, 0.0, 0.0];
    s.cache.keep_embedding(
        Some(&one.id),
        false,
        "m",
        Embedded::Question,
        "a passage",
        &q,
    );
    assert_eq!(
        s.cache
            .embedding(None, false, "m", Embedded::Question, "a passage"),
        Some(q)
    );
    assert_eq!(
        s.cache
            .embedding(None, false, "m", Embedded::Passage, "a passage"),
        Some(v.clone())
    );
    // A Private project's embedding stays in its file.
    s.cache.keep_embedding(
        Some(&apart.id),
        true,
        "m",
        Embedded::Passage,
        "private text",
        &v,
    );
    assert_eq!(
        s.cache
            .embedding(Some(&one.id), false, "m", Embedded::Passage, "private text"),
        None
    );
    assert_eq!(
        s.cache.embedding(
            Some(&apart.id),
            true,
            "m",
            Embedded::Passage,
            "private text"
        ),
        Some(v)
    );
    assert_eq!(shared(&s.person), 2);
    // Every saved reply, a Private project's file included (once a deadlock: the person's file was
    // still locked while each Private project's was opened).
    assert_eq!(s.cache.size().unwrap().replies, 3);
    assert_eq!(s.cache.project_size(&apart.id).unwrap().replies, 1);
}

#[test]
fn sizes_are_said_in_plain_words() {
    let size = |replies, bytes| CacheSize { replies, bytes };
    assert_eq!(size(4812, 38_400_000).words(), "4,812 replies · 38.4 MB");
    assert_eq!(size(1, 2_000).words(), "1 reply · under 0.1 MB");
    assert_eq!(size(0, 0).words(), "0 replies · 0.0 MB");
}

#[tokio::test]
async fn an_entry_lives_its_life_and_the_cache_clears() {
    let s = setup().await;
    assert_eq!(s.cache.life_days(), DEFAULT_LIFE_DAYS);
    assert_eq!(
        s.cache.set_life_days(0).unwrap_err().entry().message,
        "Saved model replies cannot be kept for 0 days."
    );
    assert!(s.cache.set_life_days(MAX_LIFE_DAYS + 1).is_err());
    s.cache.set_life_days(7).unwrap();
    let reopened = ResponseCache::open(s.person.reopen().unwrap(), "a test").unwrap();
    assert_eq!(reopened.life_days(), 7, "kept in the person's file");

    s.stub.script_chat(ChatScript::answer("Old."));
    s.stub.script_chat(ChatScript::answer("New."));
    s.client.chat_reply(&request("Who?")).await.unwrap();
    // Made eight days ago: past its life, so asked again.
    s.person
        .open_shared(SHARED_FILE)
        .unwrap()
        .db()
        .exec(
            "UPDATE response_cache SET made_at = made_at - ?1",
            &[Val::Int(8 * DAY_MS)],
        )
        .unwrap();
    let r = s.client.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!((r.text.as_str(), chats(&s.stub)), ("New.", 2));

    // Clearing one project's leaves the rest; clearing all of it clears every file. A project's call
    // the no-project call also made stays: it is not the project's alone.
    let p = s.person.create_project("Cache test").unwrap();
    let for_p = s.client.clone().for_project(Some(p.id.clone()));
    for_p.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!(chats(&s.stub), 2, "answered from the shared entry");
    s.stub.script_chat(ChatScript::answer("For the project."));
    for_p.chat_reply(&request("For it?")).await.unwrap();
    assert_eq!(s.cache.clear(Some(&p.id)).unwrap(), 1, "only its own");
    assert_eq!(shared(&s.person), 1);
    s.stub.script_chat(ChatScript::answer("For the project."));
    for_p.chat_reply(&request("For it?")).await.unwrap();
    assert_eq!(s.cache.clear(None).unwrap(), 2);
    assert_eq!(shared(&s.person), 0);
    let store = s.person.open_project(&p.id, "a test").unwrap();
    store.migrate(MIGRATIONS).unwrap();
    assert_eq!(rows(store.db()), 0);
    let _ = (&s.data, &s.key);
}

#[tokio::test]
async fn refreshed_roles_are_asked_again_and_the_rest_answered_from_the_cache() {
    let s = setup().await;
    let checker = s.client.clone().for_role("checker");
    let s1 = s.client.clone().for_role(SYSTEM_ONE_ROLE);
    s.stub.script_chat(ChatScript::answer("Plan one."));
    s.stub.script_chat(ChatScript::answer("Checked."));
    s.stub.script_chat(ChatScript::answer("Decided."));
    s.client.chat_reply(&request("Plan?")).await.unwrap();
    checker.chat_reply(&request("Check?")).await.unwrap();
    s1.chat_reply(&request("Decide?")).await.unwrap();
    assert_eq!(chats(&s.stub), 3);

    s.cache.refresh(["planner", "checker"]);
    s.stub.script_chat(ChatScript::answer("Plan two."));
    s.stub.script_chat(ChatScript::answer("Checked again."));
    let plan = s.client.chat_reply(&request("Plan?")).await.unwrap();
    checker.chat_reply(&request("Check?")).await.unwrap();
    s1.chat_reply(&request("Decide?")).await.unwrap();
    assert_eq!(plan.text, "Plan two.");
    assert_eq!(chats(&s.stub), 5, "only the roles under test were asked");
    // Within the refresh, a reply made since it began is answered from the cache.
    s.client.chat_reply(&request("Plan?")).await.unwrap();
    assert_eq!(chats(&s.stub), 5);

    s.cache.end_refresh();
    let kept = s.client.chat_reply(&request("Plan?")).await.unwrap();
    assert_eq!((kept.text.as_str(), chats(&s.stub)), ("Plan two.", 5));
}

#[tokio::test]
async fn a_cache_that_cannot_be_read_is_passed_over_and_the_person_told_once() {
    let s = setup().await;
    // A Private call for a project the person's file does not list: its file cannot be opened.
    let lost = s
        .client
        .clone()
        .for_project(Some("no-such-project".into()))
        .at_level(crate::Sensitivity::Private);
    s.stub.script_chat(ChatScript::answer("Asked anyway."));
    s.stub.script_chat(ChatScript::answer("Asked anyway."));
    assert_eq!(
        lost.chat_reply(&request("Who?")).await.unwrap().text,
        "Asked anyway."
    );
    lost.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!(chats(&s.stub), 2, "each call went to its host");
    let told = s.cache.take_problem().unwrap();
    assert!(
        told.starts_with("The saved model replies could not be read ("),
        "{told}"
    );
    assert!(told.ends_with("so those calls were asked of their hosts again."));
    assert_eq!(s.cache.take_problem(), None, "told once");
}

#[tokio::test]
async fn a_client_without_its_cache_asks_every_time() {
    let s = setup().await;
    let timed = s.client.clone().uncached();
    s.stub.script_chat(ChatScript::answer("One."));
    s.stub.script_chat(ChatScript::answer("Two."));
    timed.chat_reply(&request("Who?")).await.unwrap();
    timed.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!(chats(&s.stub), 2);
    assert_eq!(shared(&s.person), 0);
}

#[tokio::test]
async fn a_system_one_decision_is_kept_once_every_question_is_answered() {
    let s = setup().await;
    let Some(ollama) = s.client.ollama() else {
        panic!("an Ollama client");
    };
    let s1 = OllamaSystemOne::new(ollama.clone(), "pplx-decider-flash:4b");
    let qs: BTreeMap<String, Question> = [(
        "late".to_string(),
        Question::Noul {
            instructions: "Was something late?".into(),
        },
    )]
    .into_iter()
    .collect();
    let decisions = |stub: &StubServer| {
        stub.requests()
            .iter()
            .filter(|r| r.path == "/v1/systemone")
            .count()
    };
    // An answer with no usable reply to the question is not kept.
    s.stub
        .respond_json("/v1/systemone", 200, &json!({"answers": {}}));
    assert!(s1.decide("The parcel was late.", &qs).await.is_err());
    s.stub.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": {"late": {"type": "noul", "noul": 0.9}}}),
    );
    s1.decide("The parcel was late.", &qs).await.unwrap();
    s1.decide("The parcel was late.", &qs).await.unwrap();
    assert_eq!(
        decisions(&s.stub),
        2,
        "the second decision came from the cache"
    );
    let role = s
        .person
        .open_shared(SHARED_FILE)
        .unwrap()
        .db()
        .rows("SELECT role FROM response_cache", &[])
        .unwrap();
    assert_eq!(role[0].text(0).unwrap(), SYSTEM_ONE_ROLE);
}

/// S363, criterion 6: a decision's answer is reused only for the same question: the same state,
/// questions and options, and the same model with its digest and quantisation. Since S395 (ADR 0131)
/// its task, source revision, ontology version, lines, runtime, project and level are not in its key:
/// none is sent to the model, so the same request is answered from the cache.
#[tokio::test]
async fn a_decision_is_reused_on_its_request_and_model_alone() {
    let s = setup().await;
    s.stub.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": {"late": {"type": "noul", "noul": 0.9}}}),
    );
    let qs: BTreeMap<String, Question> = [(
        "late".to_string(),
        Question::Noul {
            instructions: "Was something late?".into(),
        },
    )]
    .into_iter()
    .collect();
    let decisions = |stub: &StubServer| {
        stub.requests()
            .iter()
            .filter(|r| r.path == "/v1/systemone")
            .count()
    };
    let of = |client: ModelClient| {
        OllamaSystemOne::over(client, "pplx-decider-flash:4b")
            .with_context(8192)
            .served_by("ollama 0.40.22")
            .for_task("skim")
            .at_revision("abc:1")
            .under_ontology("v1")
            .calibrated("lines 500/300")
            .quantised("q4")
    };
    let project = || s.client.clone().for_project(Some("p1".into()));
    let base = of(project());
    base.decide("The parcel was late.", &qs).await.unwrap();
    base.decide("The parcel was late.", &qs).await.unwrap();
    of(project())
        .decide("The parcel was late.", &qs)
        .await
        .unwrap();
    assert_eq!(decisions(&s.stub), 1, "the same key: asked once");
    // The lane is whose work it is, never part of what an answer is reused on.
    base.clone()
        .for_mapping()
        .decide("The parcel was late.", &qs)
        .await
        .unwrap();
    assert_eq!(decisions(&s.stub), 1);

    let other: Vec<(&str, OllamaSystemOne)> = vec![
        ("the task", base.clone().for_task("rerank")),
        ("the source's revision", base.clone().at_revision("def:1")),
        ("the ontology", base.clone().under_ontology("v2")),
        ("the calibration", base.clone().calibrated("lines 600/300")),
        ("the runtime", base.clone().served_by("ollama 0.41.0")),
        (
            "the project",
            of(s.client.clone().for_project(Some("p2".into()))),
        ),
        (
            "the level",
            of(project().at_level(crate::Sensitivity::Private)),
        ),
    ];
    for (what, s1) in other {
        s1.decide("The parcel was late.", &qs).await.unwrap();
        assert_eq!(
            decisions(&s.stub),
            1,
            "{what} changed: answered from the cache"
        );
    }
    // The quantisation names the model: another is asked, then kept.
    let q8 = base.clone().quantised("q8");
    q8.decide("The parcel was late.", &qs).await.unwrap();
    q8.decide("The parcel was late.", &qs).await.unwrap();
    let asked = 2;
    assert_eq!(decisions(&s.stub), asked);
    // And the request itself: another state, or another question.
    base.decide("The parcel was early.", &qs).await.unwrap();
    let mut more = qs.clone();
    more.insert(
        "early".into(),
        Question::Noul {
            instructions: "Was something early?".into(),
        },
    );
    s.stub.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": {"late": {"type": "noul", "noul": 0.9}, "early": {"type": "noul", "noul": 0.1}}}),
    );
    base.decide("The parcel was late.", &more).await.unwrap();
    assert_eq!(decisions(&s.stub), asked + 2);
}

/// S394, criterion 1: each call a host answers is counted by step and cause: first asked, re-sampled
/// by an eval, past its life, its last reply not kept, its saved reply gone, or the part of its key
/// that changed since the step last asked of the same subject.
#[tokio::test]
async fn every_call_asked_of_a_host_says_why() {
    let s = setup().await;
    let causes = |cache: &ResponseCache| {
        cache
            .misses()
            .iter()
            .map(|m| format!("{} {} {}", m.step, m.cause, m.parts.join("+")))
            .map(|w| w.trim_end().to_string())
            .collect::<Vec<_>>()
    };
    s.stub.script_chat(ChatScript::answer("The supplier."));
    s.client.chat_reply(&request("Who?")).await.unwrap();
    s.client.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!(
        causes(&s.cache),
        ["planner first_asked"],
        "a hit is no miss"
    );

    // The same message under other instructions.
    let mut other = request("Who?");
    other.system = Some("Answer in full.".into());
    s.stub
        .script_chat(ChatScript::answer("The supplier, in March."));
    s.client.chat_reply(&other).await.unwrap();
    assert_eq!(causes(&s.cache)[1], "planner changed instructions");

    // A reply not kept, asked again.
    s.stub
        .script_chat(ChatScript::error(500, "the model crashed"));
    assert!(s.client.chat_reply(&request("Why?")).await.is_err());
    s.stub.script_chat(ChatScript::answer("Rain."));
    s.client.chat_reply(&request("Why?")).await.unwrap();
    assert_eq!(
        causes(&s.cache)[2..],
        ["planner first_asked", "planner not_kept"]
    );

    // Re-sampled by an eval, then past its life, then cleared. The refresh begins after the reply
    // was kept, as an eval's second run does.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    s.cache.refresh(["planner"]);
    s.stub.script_chat(ChatScript::answer("Rain again."));
    s.client.chat_reply(&request("Why?")).await.unwrap();
    s.cache.end_refresh();
    let shared = s.person.open_shared(SHARED_FILE).unwrap();
    for table in ["response_cache", "cache_call"] {
        shared
            .db()
            .exec(
                &format!("UPDATE {table} SET made_at = made_at - ?1"),
                &[Val::Int(61 * DAY_MS)],
            )
            .unwrap();
    }
    s.stub.script_chat(ChatScript::answer("The supplier."));
    s.client.chat_reply(&request("Who?")).await.unwrap();
    s.cache.clear(None).unwrap();
    s.stub.script_chat(ChatScript::answer("The supplier."));
    s.client.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!(
        causes(&s.cache)[4..],
        ["planner resampled", "planner past_life", "planner gone"]
    );

    // A decision's step is its task; a passage the step names keeps one subject as its state grows.
    let Some(ollama) = s.client.ollama() else {
        panic!("an Ollama client");
    };
    s.stub.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": {"late": {"type": "noul", "noul": 0.9}}}),
    );
    let qs: BTreeMap<String, Question> = [(
        "late".to_string(),
        Question::Noul {
            instructions: "Was something late?".into(),
        },
    )]
    .into_iter()
    .collect();
    let skim = OllamaSystemOne::new(ollama.clone(), "pplx-decider-flash:4b")
        .for_task("skim")
        .about("Document: a.docx\nPassage: The parcel was late.");
    skim.decide("Document: a.docx\nPassage: The parcel was late.", &qs)
        .await
        .unwrap();
    skim.decide(
        "Already recorded:\n- the parcel\n\nDocument: a.docx\nPassage: The parcel was late.",
        &qs,
    )
    .await
    .unwrap();
    assert_eq!(
        causes(&s.cache)[7..],
        ["skim first_asked", "skim changed state"]
    );
    // As `--json` gives each call: its step, cause and changed parts, and no text of the call.
    let notes = serde_json::to_value(s.cache.misses()).unwrap();
    assert_eq!(notes[0], json!({"step": "planner", "cause": "first_asked"}));
    assert_eq!(
        notes[8],
        json!({"step": "skim", "cause": "changed", "parts": ["state"]})
    );
    assert!(!notes.to_string().contains("parcel"), "no text of the call");
    assert_eq!(
        miss_words(&s.cache.misses()),
        "Asked because: planner 7 (2 first asked, 1 re-sampled by an eval, 1 past its life, 1 its \
         last reply not kept, 1 its saved reply gone or unusable, 1 instructions changed); skim 2 \
         (1 first asked, 1 state changed)"
    );
}

/// S398: every chat call is traced in order with its role, purpose and model and where its answer
/// came from (the host, the cache, or a failure), a client that skips the cache's lookups too, and a
/// decision with its step; a call no cache answered is still counted as before.
#[tokio::test]
async fn every_model_call_is_traced_from_the_host_the_cache_or_failed() {
    use crate::{Answered, ChatPurpose, Tier};
    let s = setup().await;
    s.stub
        .script_chat(ChatScript::answer("It was the supplier."));
    s.client.chat_reply(&request("Who?")).await.unwrap();
    s.client.chat_reply(&request("Who?")).await.unwrap();
    s.stub.script_chat(ChatScript::answer("Asked again."));
    let again = s
        .client
        .clone()
        .uncached()
        .chat_reply(&request("Who?"))
        .await;
    assert_eq!(
        again.unwrap().text,
        "Asked again.",
        "skipping the cache asks the host"
    );
    s.stub.script_chat(ChatScript::error(500, "down"));
    assert!(s.client.chat_reply(&request("Why?")).await.is_err());

    let trace = s.cache.trace();
    let seen: Vec<(&str, &str, Answered)> = trace
        .iter()
        .map(|t| (t.role.as_str(), t.purpose.as_str(), t.answered))
        .collect();
    assert_eq!(
        seen,
        [
            ("planner", "write", Answered::Host),
            ("planner", "write", Answered::Cache),
            ("planner", "write", Answered::Host),
            ("planner", "write", Answered::Failed),
        ]
    );
    assert!(trace.iter().all(|t| t.tier == Tier::Chat
        && t.model == "stub:1b"
        && t.why == Some(ChatPurpose::Write.why())));
    assert_eq!(
        shared(&s.person),
        1,
        "the call that skipped the cache kept nothing"
    );
    assert_eq!(
        s.cache.counts(),
        CacheCounts {
            asked: 2,
            answered: 1
        },
        "a call that skipped the cache is counted as before: not at all"
    );

    let Some(ollama) = s.client.ollama() else {
        panic!("an Ollama client");
    };
    let s1 = OllamaSystemOne::new(ollama.clone(), "pplx-decider-flash:4b").for_task("skim");
    let qs: BTreeMap<String, Question> = [(
        "late".to_string(),
        Question::Noul {
            instructions: "Was something late?".into(),
        },
    )]
    .into_iter()
    .collect();
    s.stub.respond_json(
        "/v1/systemone",
        200,
        &json!({"answers": {"late": {"type": "noul", "noul": 0.9}}}),
    );
    s1.decide("The parcel was late.", &qs).await.unwrap();
    s1.decide("The parcel was late.", &qs).await.unwrap();
    let decided: Vec<_> = s.cache.trace().into_iter().skip(4).collect();
    let seen: Vec<(Tier, &str, &str, Answered)> = decided
        .iter()
        .map(|t| (t.tier, t.role.as_str(), t.purpose.as_str(), t.answered))
        .collect();
    assert_eq!(
        seen,
        [
            (Tier::SystemOne, SYSTEM_ONE_ROLE, "skim", Answered::Host),
            (Tier::SystemOne, SYSTEM_ONE_ROLE, "skim", Answered::Cache),
        ]
    );
    assert!(decided.iter().all(|t| t.why.is_none()));
}

/// S399, criteria 1 and 3: a chat model that refuses every call fails each one, traced with its
/// purpose; a reply saved before is still answered from the cache, and fails the no-chat check as a
/// refused call does, so a saved reply cannot hide the call.
#[tokio::test]
async fn a_refusing_chat_model_fails_every_call_and_a_saved_reply_still_fails_the_check() {
    use crate::{Answered, ChatPurpose, paths};
    let s = setup().await;
    s.stub
        .script_chat(ChatScript::answer("It was the supplier."));
    s.client.chat_reply(&request("Who?")).await.unwrap();
    s.stub.refuse_chat();
    s.stub.script_chat(ChatScript::answer("Never sent."));
    let saved = s.client.chat_reply(&request("Who?")).await.unwrap();
    assert_eq!(
        saved.text, "It was the supplier.",
        "answered from the cache"
    );
    assert!(s.client.chat_reply(&request("Why?")).await.is_err());
    assert_eq!(
        chats(&s.stub),
        2,
        "the saved reply asked no host; the refused call did"
    );

    let trace = s.cache.trace();
    let fault = paths::no_chat(&trace[1..]).expect_err("chat calls");
    let seen: Vec<(&str, Answered)> = fault
        .calls
        .iter()
        .map(|t| (t.purpose.as_str(), t.answered))
        .collect();
    assert_eq!(
        seen,
        [("write", Answered::Cache), ("write", Answered::Failed)]
    );
    assert_eq!(
        paths::chat_only(&trace, &[ChatPurpose::Write]),
        Ok(()),
        "each refused call is traced with its purpose"
    );
}

/// Arc F2's review: a reply the server ended before it was whole, as a Stop of all its work
/// (`abort`) ends it, fails and is never kept, so the same request is asked of the host again and
/// its whole answer is the one kept.
#[tokio::test]
async fn a_reply_the_server_ended_early_is_never_kept() {
    let s = setup().await;
    let stub = StubServer::openai("stub:1b").await.unwrap();
    let gw = Gateway::new(
        EgressConfig {
            mode: Mode::Standard,
            model_hosts: vec![stub.host_port()],
        },
        OutboundLog::memory().0,
    )
    .unwrap();
    let host = HostConfig {
        id: "served".into(),
        base_url: stub.url(),
        trusted_for_private: true,
        api_key: None,
    };
    let client = ModelClient::OpenAi(crate::OpenAiClient::new(gw, host))
        .with_cache(s.cache.clone())
        .for_role("planner");
    let chunk = |delta: serde_json::Value, reason: Option<&str>| {
        serde_json::json!({"id": "stub", "object": "chat.completion.chunk", "model": "stub:1b",
            "choices": [{"index": 0, "delta": delta, "finish_reason": reason}]})
        .to_string()
    };
    let begun = chunk(serde_json::json!({"content": "The answer begins"}), None);
    let aborted = chunk(serde_json::json!({}), Some("abort"));
    stub.script_chat(ChatScript::raw(&[&begun, &aborted, "[DONE]"]));
    stub.script_chat(ChatScript::answer("The whole answer."));
    let asked = |c: &ModelClient| {
        let c = c.clone();
        async move {
            c.chat(&request("What led to the delay?"))
                .await?
                .reply()
                .await
        }
    };
    let first = asked(&client).await;
    assert!(
        matches!(first, Err(crate::ModelsError::FailedMidAnswer { .. })),
        "{first:?}"
    );
    let again = asked(&client).await.expect("answered");
    assert_eq!(again.text, "The whole answer.");
    let kept = asked(&client).await.expect("kept");
    assert_eq!(kept.text, "The whole answer.");
    let sent = stub
        .requests()
        .iter()
        .filter(|r| r.path == "/v1/chat/completions")
        .count();
    assert_eq!(sent, 2, "the cut reply was never kept; the whole one was");
}
