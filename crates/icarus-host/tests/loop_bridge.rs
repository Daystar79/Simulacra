//! B3 integration test: a synthetic profile driven through
//! `wake_character` by the real `LoopHost` bridge against a mock HTTP server.
//! Covers an incoming turn with one validation retry, an idle turn, and a
//! down endpoint failing fast on the up-front health check. No real model.

use icarus_host::loop_host::LoopHost;
use icarus_host::IcarusConfig;
use serde_json::{json, Value};
use simulacra_loop::wake::initialize_profile;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct MockSlm {
    port: u16,
    chat_calls: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<String>>>,
    shutdown: Arc<Mutex<bool>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockSlm {
    /// `script(call_index, event_id) -> decision JSON string`.
    fn start(script: impl Fn(usize, &str) -> (String, &'static str) + Send + Sync + 'static) -> MockSlm {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let chat_calls = Arc::new(AtomicUsize::new(0));
        let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(Mutex::new(false));
        let calls = chat_calls.clone();
        let bodies = requests.clone();
        let down = shutdown.clone();
        let script = Arc::new(script);
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if *down.lock().unwrap() {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let mut buf = Vec::new();
                let mut chunk = [0u8; 8192];
                // read headers
                let header_end = loop {
                    if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
                        break pos + 4;
                    }
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break buf.len();
                    }
                    buf.extend_from_slice(&chunk[..n]);
                };
                let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let content_length: usize = headers
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            v.trim().parse().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_length {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let body = String::from_utf8_lossy(&buf[header_end..header_end + content_length]).to_string();
                let path = headers.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("/").to_string();

                let (status, payload) = if path == "/health" || path.ends_with("/models") {
                    ("200 OK", json!({"data": []}).to_string())
                } else if path.ends_with("/chat/completions") {
                    let call = calls.fetch_add(1, Ordering::SeqCst);
                    bodies.lock().unwrap().push(body.clone());
                    let event_id = extract_event_id(&body).unwrap_or_else(|| "evt-1".to_string());
                    let (decision, finish_reason) = script(call, &event_id);
                    (
                        "200 OK",
                        json!({
                            "choices": [{"message": {"content": decision}, "finish_reason": finish_reason}],
                            "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15},
                            "timings": {"prompt_n": 10, "prompt_ms": 12.0, "predicted_n": 5, "predicted_ms": 30.0, "predicted_per_second": 166.7}
                        })
                        .to_string(),
                    )
                } else {
                    ("404 Not Found", "{}".to_string())
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    payload.len(),
                    payload
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        MockSlm { port, chat_calls, requests, shutdown, handle: Some(handle) }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    fn chat_calls(&self) -> usize {
        self.chat_calls.load(Ordering::SeqCst)
    }

    /// Full request bodies of every chat completion call, in order.
    fn bodies(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl Drop for MockSlm {
    fn drop(&mut self) {
        *self.shutdown.lock().unwrap() = true;
        // wake the accept loop so the thread can exit
        let _ = std::net::TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn extract_event_id(body: &str) -> Option<String> {
    // The user message embeds the payload as an escaped JSON string inside the
    // request body; unescape first, then find the event id.
    let unescaped = body.replace("\\\"", "\"").replace("\\\\", "\\");
    let re = regex::Regex::new(r#""event"\s*:\s*\{[^{}]*?"id"\s*:\s*"([^"]+)""#).unwrap();
    re.captures(&unescaped).map(|c| c[1].to_string())
}

fn tmpdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("icarus-b3-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn test_config(base_url: String) -> IcarusConfig {
    let mut config = IcarusConfig::from_env();
    config.slm_base_url = base_url;
    config.slm_model = "mock-model".to_string();
    config.slm_api_key = String::new();
    config.timeout_seconds = 5.0;
    config.max_retries = 2;
    config.use_grammar = false;
    config
}

#[test]
fn wake_bridge_incoming_retry_idle_and_down_endpoint() {
    let dir = tmpdir("bridge");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(
        &card,
        "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n",
    )
    .unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");

    let server = MockSlm::start(|call, event_id| {
        match call {
            // first attempt: schema-invalid (no body_check) -> validation retry
            0 => (json!({"id": event_id, "presentation": {"says": "Hi."}}).to_string(), "stop"),
            // retry: valid presentation decision
            _ if event_id.starts_with("idle:") => (json!({
                "id": event_id,
                "character_id": "ava",
                "body_check": {"ate": false, "slept": false, "sensation": "none"},
                "behavior": {"choice": "inactive"},
            })
            .to_string(), "stop"),
            _ => (json!({
                "id": event_id,
                "character_id": "ava",
                "body_check": {"ate": false, "slept": false, "sensation": "none"},
                "presentation": {"does": "looks up", "says": "Hello back.\n\nGlad to see you."},
            })
            .to_string(), "stop"),
        }
    });

    let config = test_config(server.base_url());
    let host = LoopHost::new(config, Some(cid.to_string()), None).unwrap();

    // health gate passes against the mock
    assert!(host.health(Some(2.0)), "mock endpoint should be healthy");

    // incoming turn with one validation retry
    let evt = json!({"id": "evt-1", "kind": "incoming", "character_id": cid,
        "at": simulacra_loop::py_isoformat(chrono::Utc::now()),
        "stimulus": {"text": "Hello?"}});
    let result = host.wake(&db, Some(evt)).unwrap();
    let turn = &result["events"][0];
    assert_eq!(turn["resolved"], true, "incoming turn resolves after retry: {turn}");
    assert!(turn["reply"].as_str().unwrap().contains("Hello back.\n\nGlad to see you."));
    assert_eq!(server.chat_calls(), 2, "exactly one validation retry happened");

    // B4: stats reflect attempts, retry-by-reason, tokens, and timings.
    let stats = host.stats();
    assert_eq!(stats.len(), 1);
    let s = &stats[0];
    assert_eq!(s.event_id, "evt-1");
    assert!(!s.first_try_valid, "first attempt was invalid by script");
    assert_eq!(s.attempts.len(), 2);
    assert_eq!(s.retries_by_reason.get("body_check"), Some(&1), "retry counted by reason category: {:?}", s.retries_by_reason);
    assert_eq!(s.prompt_tokens, 20, "two attempts x 10 prompt tokens");
    assert_eq!(s.completion_tokens, 10);
    assert_eq!(s.total_tokens, 30);
    assert!((s.prefill_ms - 24.0).abs() < 1e-9, "prefill ms accumulated: {}", s.prefill_ms);
    assert!((s.decode_ms - 60.0).abs() < 1e-9);
    assert_eq!(s.attempts[0].finish_reason.as_deref(), Some("stop"));
    assert_eq!(s.attempts[0].decode_tokens_per_second, Some(166.7));
    assert!(!serde_json::to_string(&host.stats_json()).unwrap().contains("Hi."), "stats never embed model output");

    // idle turn (scene time moved into the past via the runtime config)
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        let mut cfg: Value = {
            let data: String = conn.query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get(0)).unwrap();
            serde_json::from_str(&data).unwrap()
        };
        cfg["idle_at"] = json!(0.0);
        cfg["behavior_due_at"] = json!(0.0);
        conn.execute("UPDATE runtime SET data=? WHERE id=1", rusqlite::params![cfg.to_string()]).unwrap();
    }
    let idle = host.wake(&db, None).unwrap();
    assert_eq!(idle["events"][0]["resolved"], true, "idle turn resolves: {idle}");
    assert_eq!(server.chat_calls(), 3);

    // B9: the day accumulated as a stream — deltas plus a current-state block
    // last, and the one validation retry entered as an error only.
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        let state: String = conn
            .query_row("SELECT state FROM host_stream_state WHERE character_id='ava'", [], |r| r.get(0))
            .unwrap();
        let st: serde_json::Value = serde_json::from_str(&state).unwrap();
        let entries = st["entries"].as_array().unwrap();
        assert!(entries.len() >= 3, "stream has entries: {entries:?}");
        assert_eq!(entries.last().unwrap()["kind"], "State", "current-state block ends the stream");
        let errors = entries.iter().filter(|e| e["kind"] == "Error").count();
        assert_eq!(errors, 1, "the one retry is an error entry, not a resent packet: {entries:?}");
    }

    // down endpoint fails fast on the up-front health check
    let down = LoopHost::new(test_config("http://127.0.0.1:1/v1".to_string()), Some(cid.to_string()), None).unwrap();
    let started = std::time::Instant::now();
    let err = down.wake(&db, None).unwrap_err();
    let elapsed = started.elapsed();
    assert!(err.to_string().contains("health check"), "unexpected error: {err}");
    assert!(elapsed.as_secs() < 15, "down endpoint must fail fast, took {elapsed:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn truncation_retries_as_truncation_not_json_complaint() {
    // B5: finish_reason=length with a cut-off body retries as truncation.
    let dir = tmpdir("trunc");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n").unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");

    let server = MockSlm::start(|call, event_id| {
        match call {
            0 => (format!("{{\"id\": \"{event_id}\", \"presentation\": {{\"says\": \"Hello the"), "length"),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": {"ate": false, "slept": false, "sensation": "none"},
                    "presentation": {"says": "Short reply."},
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let host = LoopHost::new(test_config(server.base_url()), Some(cid.to_string()), None).unwrap();
    let evt = json!({"id": "evt-t", "kind": "incoming", "character_id": cid,
        "at": simulacra_loop::py_isoformat(chrono::Utc::now()),
        "stimulus": {"text": "Hi"}});
    let result = host.wake(&db, Some(evt)).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "retry after truncation resolves: {result}");
    let stats = host.stats();
    assert_eq!(stats[0].retries_by_reason.get("truncation"), Some(&1), "truncation counted by category: {:?}", stats[0].retries_by_reason);
    assert_eq!(stats[0].attempts[0].finish_reason.as_deref(), Some("length"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn omitted_id_is_host_filled_and_turn_resolves() {
    // An omitted id is host-filled from the verified pending event; the turn
    // resolves and the fill is recorded.
    let dir = tmpdir("idfill");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n").unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");

    let server = MockSlm::start(|_call, _event_id| {
        (
            json!({
                "body_check": {"ate": true, "slept": false, "sensation": "none"},
                "presentation": {"says": "Still here."},
                "food_intake": 10,
            })
            .to_string(),
            "stop",
        )
    });
    let host = LoopHost::new(test_config(server.base_url()), Some(cid.to_string()), None).unwrap();
    let evt = json!({"id": "evt-9", "kind": "incoming", "character_id": cid,
        "at": simulacra_loop::py_isoformat(chrono::Utc::now()),
        "stimulus": {"text": "Anyone there?"}});
    let result = host.wake(&db, Some(evt)).unwrap();
    let turn = &result["events"][0];
    assert_eq!(turn["resolved"], true, "omitted id filled, turn resolves: {turn}");
    assert_eq!(turn["id"], "evt-9");
    let stats = host.stats();
    assert!(stats[0].repairs.iter().any(|r| r == "id"), "id fill recorded: {:?}", stats[0].repairs);
    assert!(
        stats[0].repairs.iter().any(|r| r.contains("experience.stimulus")),
        "misplaced stimulus repaired: {:?}",
        stats[0].repairs
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn foreign_id_fails_closed_without_regeneration() {
    // A supplied foreign event id fails closed even in repair mode: no
    // regeneration, no reassignment, no effects — and the pending turn
    // stays intact for a later correct attempt.
    let dir = tmpdir("foreignid");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n").unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");

    let server = MockSlm::start(|_call, _event_id| {
        (
            json!({
                "id": "evt_FOREIGN",
                "character_id": "ava",
                "body_check": {"ate": false, "slept": false, "sensation": "none"},
                "presentation": {"says": "Wrong envelope."},
            })
            .to_string(),
            "stop",
        )
    });
    let mut config = test_config(server.base_url());
    config.max_retries = 2;
    let host = LoopHost::new(config, Some(cid.to_string()), None).unwrap();
    let evt = json!({"id": "evt-9", "kind": "incoming", "character_id": cid,
        "at": simulacra_loop::py_isoformat(chrono::Utc::now()),
        "stimulus": {"text": "Anyone there?"}});
    let err = host.wake(&db, Some(evt.clone())).unwrap_err();
    assert!(err.to_string().contains("does not match expected"), "fail closed: {err}");
    assert_eq!(server.chat_calls(), 1, "a foreign id is never regenerated");
    // The pending turn is intact: status pending, no decision, no effects.
    let (count, status, decision) = event_row(&db);
    assert_eq!(count, 1);
    assert_eq!(status, "pending", "event stays pending: {status}");
    assert!(decision.is_none(), "no decision stored from the foreign id");
    // A later wake with the correct id resolves exactly once.
    let server2 = MockSlm::start(|_call, event_id| {
        (
            json!({
                "id": event_id,
                "character_id": "ava",
                "body_check": {"ate": false, "slept": false, "sensation": "none"},
                "presentation": {"says": "Here."},
            })
            .to_string(),
            "stop",
        )
    });
    let host2 = LoopHost::new(test_config(server2.base_url()), Some(cid.to_string()), None).unwrap();
    let result = host2.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "recovered turn resolves: {result}");
    let (_, status, decision) = event_row(&db);
    assert_eq!(status, "resolved");
    assert!(decision.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn foreign_character_id_fails_closed_without_regeneration() {
    // Same fail-closed rule for a supplied foreign character_id.
    let dir = tmpdir("foreigncid");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n").unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");

    let server = MockSlm::start(|_call, event_id| {
        (
            json!({
                "id": event_id,
                "character_id": "someone_else",
                "body_check": {"ate": false, "slept": false, "sensation": "none"},
                "presentation": {"says": "Not me."},
            })
            .to_string(),
            "stop",
        )
    });
    let mut config = test_config(server.base_url());
    config.max_retries = 2;
    let host = LoopHost::new(config, Some(cid.to_string()), None).unwrap();
    let evt = json!({"id": "evt-9", "kind": "incoming", "character_id": cid,
        "at": simulacra_loop::py_isoformat(chrono::Utc::now()),
        "stimulus": {"text": "Anyone there?"}});
    let err = host.wake(&db, Some(evt)).unwrap_err();
    assert!(err.to_string().contains("character_id"), "fail closed: {err}");
    assert_eq!(server.chat_calls(), 1, "a foreign character id is never regenerated");
    let (_, status, decision) = event_row(&db);
    assert_eq!(status, "pending");
    assert!(decision.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Resolve-stage correction end-to-end: an idle turn with pressing needs where
// the model's first decision is rejected by resolve() and the second backend
// request must carry field-level guidance (invalid field + available needs)
// without ever echoing the private block or the rejected prose.
// ---------------------------------------------------------------------------

fn pressing_idle_db(tag: &str, hunger: f64, sleep_debt: Option<f64>) -> (PathBuf, PathBuf) {
    let dir = tmpdir(tag);
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(
        &card,
        "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n",
    )
    .unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        let mut sets = vec![
            format!("'$.history.hunger', {hunger}"),
            "'$.idle_at', 0.0".to_string(),
            "'$.behavior_due_at', 0.0".to_string(),
        ];
        if let Some(sd) = sleep_debt {
            sets.push(format!("'$.history.sleep_debt', {sd}"));
        }
        conn.execute(
            &format!("UPDATE runtime SET data=json_set(data, {}) WHERE id=1", sets.join(", ")),
            [],
        )
        .unwrap();
    }
    (dir, db)
}

fn runtime_data(db: &std::path::Path) -> Value {
    let conn = rusqlite::Connection::open(db).unwrap();
    let data: String = conn.query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get(0)).unwrap();
    serde_json::from_str(&data).unwrap()
}

fn event_row(db: &std::path::Path) -> (i64, String, Option<String>) {
    let conn = rusqlite::Connection::open(db).unwrap();
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0)).unwrap();
    let (status, decision): (String, Option<String>) =
        conn.query_row("SELECT status, decision FROM events LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    (count, status, decision)
}

fn body_check_json() -> Value {
    json!({"ate": false, "slept": false, "sensation": "none"})
}

#[test]
fn idle_unknown_need_second_request_names_field_and_available_need() {
    // Both production prompt modes: full context and compact request.
    for compact in [false, true] {
        let (dir, db) = pressing_idle_db(&format!("unkneed-{compact}"), 70.0, None);
        let server = MockSlm::start(|call, event_id| {
            match call {
                // Unknown need with a reason, wrapped in a private think block.
                0 => (
                    format!(
                        "<think>private-stomach-thought</think>{{\"id\":\"{event_id}\",\"character_id\":\"ava\",\"body_check\":{{\"ate\":false,\"slept\":false,\"sensation\":\"none\"}},\"need_deferral\":{{\"need\":\"food\",\"reason\":\"not hungry really\"}}}}"
                    ),
                    "stop",
                ),
                // Corrected to hunger with a model-chosen reason.
                _ => (
                    json!({
                        "id": event_id,
                        "character_id": "ava",
                        "body_check": body_check_json(),
                        "need_deferral": {"need": "hunger", "reason": "after this page"},
                    })
                    .to_string(),
                    "stop",
                ),
            }
        });
        let mut config = test_config(server.base_url());
        config.compact_request = compact;
        let host = LoopHost::new(config, Some("ava".to_string()), None).unwrap();

        let result = host.wake(&db, None).unwrap();
        let events = result["events"].as_array().unwrap();
        assert_eq!(events.len(), 1, "exactly one event handled (compact={compact}): {result}");
        assert_eq!(events[0]["resolved"], true, "corrected turn resolves (compact={compact}): {events:?}");

        // The actual second backend request identifies the invalid field and
        // names the available need, and carries no private/rejected text.
        let bodies = server.bodies();
        assert_eq!(bodies.len(), 2, "one resolve-stage correction (compact={compact})");
        assert!(bodies[0].contains("hunger"), "first request presents the pressing need");
        let second = &bodies[1];
        assert!(second.contains("need_deferral[0].need"), "second request pinpoints the invalid field: {}", &second[..second.len().min(400)]);
        assert!(second.contains("sleep_debt") && second.contains("hunger") && second.contains("fatigue"),
            "second request names the available needs (compact={compact})");
        assert!(!second.contains("private-stomach-thought"), "private block never enters the correction");
        assert!(!second.contains("not hungry really"), "rejected prose never enters the correction");
        assert!(!second.contains("\"food\""), "the invalid value is not echoed back");

        // One event, one accepted resolution, no failed-attempt writes, no
        // duplicate delivery.
        let (count, status, decision) = event_row(&db);
        assert_eq!(count, 1, "exactly one event row (compact={compact})");
        assert_eq!(status, "resolved");
        assert!(decision.is_some(), "accepted decision is stored");
        let conn = rusqlite::Connection::open(&db).unwrap();
        let failed: i64 = conn.query_row("SELECT COUNT(*) FROM events WHERE status='failed'", [], |r| r.get(0)).unwrap();
        assert_eq!(failed, 0, "no failed-attempt writes (compact={compact})");
        let deliveries: i64 = conn.query_row("SELECT COUNT(*) FROM behavior_delivery", [], |r| r.get(0)).unwrap();
        assert_eq!(deliveries, 0, "no delivery from an idle deferral turn (compact={compact})");
        let cfg = runtime_data(&db);
        let ledger = cfg["need_deferrals"].as_array().unwrap();
        assert_eq!(ledger.len(), 1, "exactly one recorded deferral (compact={compact})");
        assert_eq!(ledger[0]["need"], "hunger");
        assert_eq!(ledger[0]["reason"], "after this page", "the model-chosen reason is kept verbatim");

        // Stats never carry private or rejected text either.
        let stats_json = host.stats_json().to_string();
        assert!(!stats_json.contains("private-stomach-thought"));
        assert!(!stats_json.contains("not hungry really"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn idle_missing_deferral_names_pressing_need_then_accepts() {
    let (dir, db) = pressing_idle_db("missingdef", 70.0, None);
    let server = MockSlm::start(|call, event_id| {
        match call {
            // No deferral at all: the pressing need is silently ignored.
            0 => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "action": "keeps typing",
                    "presentation": {"does": "keeps typing"},
                })
                .to_string(),
                "stop",
            ),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "need_deferral": {"need": "hunger", "reason": "will eat after the deadline"},
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let host = LoopHost::new(test_config(server.base_url()), Some("ava".to_string()), None).unwrap();
    let result = host.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "corrected turn resolves: {result}");

    let bodies = server.bodies();
    assert_eq!(bodies.len(), 2);
    let second = &bodies[1];
    assert!(second.contains("need_deferral"), "missing deferral is named: {}", &second[..second.len().min(400)]);
    assert!(second.contains("hunger"), "the unmet pressing need is named");
    assert!(second.contains("sleep_debt") && second.contains("fatigue"), "allowed need names are listed");
    assert!(!second.contains("keeps typing"), "rejected prose never enters the correction");

    let cfg = runtime_data(&db);
    let ledger = cfg["need_deferrals"].as_array().unwrap();
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0]["need"], "hunger");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn idle_two_pressing_needs_require_two_deferrals() {
    let (dir, db) = pressing_idle_db("twoneeds", 70.0, Some(30.0));
    let server = MockSlm::start(|call, event_id| {
        match call {
            // Defers only hunger; sleep_debt stays unmet.
            0 => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "need_deferral": {"need": "hunger", "reason": "eating soon"},
                })
                .to_string(),
                "stop",
            ),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "need_deferral": [
                        {"need": "hunger", "reason": "eating soon"},
                        {"need": "sleep_debt", "reason": "ferry repairs first"},
                    ],
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let host = LoopHost::new(test_config(server.base_url()), Some("ava".to_string()), None).unwrap();
    let result = host.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "both needs deferred, turn resolves: {result}");

    let bodies = server.bodies();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[1].contains("sleep_debt"), "the still-unmet need is named in the correction");
    let cfg = runtime_data(&db);
    let ledger = cfg["need_deferrals"].as_array().unwrap();
    assert_eq!(ledger.len(), 2, "both deferrals recorded once: {ledger:?}");
    let needs: Vec<&str> = ledger.iter().filter_map(|e| e["need"].as_str()).collect();
    assert!(needs.contains(&"hunger") && needs.contains(&"sleep_debt"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn idle_activity_addressing_need_needs_no_deferral() {
    // A valid activity that addresses the pressing need directly: starting a
    // resting activity while fatigue is pressing needs no deferral.
    let (dir, db) = pressing_idle_db("activity", 0.0, None);
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute("UPDATE runtime SET data=json_set(data, '$.history.fatigue', 70.0) WHERE id=1", []).unwrap();
    }
    let server = MockSlm::start(|_call, event_id| {
        (
            json!({
                "id": event_id,
                "character_id": "ava",
                "body_check": body_check_json(),
                "activity": {"op": "start", "id": "rest1", "kind": "rest", "state": "resting", "duration_seconds": 600},
            })
            .to_string(),
            "stop",
        )
    });
    let host = LoopHost::new(test_config(server.base_url()), Some("ava".to_string()), None).unwrap();
    let result = host.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "addressing activity accepted without a deferral: {result}");
    assert_eq!(server.chat_calls(), 1, "no correction needed");
    let cfg = runtime_data(&db);
    assert!(cfg.get("need_deferrals").is_none() || cfg["need_deferrals"].as_array().unwrap().is_empty(),
        "no deferral recorded when the need is addressed: {cfg}");
    let conn = rusqlite::Connection::open(&db).unwrap();
    let active: i64 = conn.query_row("SELECT COUNT(*) FROM activities WHERE id='rest1' AND status='active'", [], |r| r.get(0)).unwrap();
    assert_eq!(active, 1, "the addressing activity was committed exactly once");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn idle_correction_exhaustion_keeps_event_pending_and_recoverable() {
    let (dir, db) = pressing_idle_db("exhaust", 70.0, None);
    // Every attempt parses cleanly but omits the deferral, so resolve rejects
    // each one; the resolve-stage budget (same max_retries) is exhausted and the
    // wake fails without writing a failed attempt.
    let server = MockSlm::start(|_call, event_id| {
        (
            json!({
                "id": event_id,
                "character_id": "ava",
                "body_check": body_check_json(),
                "action": "keeps working",
                "presentation": {"does": "keeps working"},
            })
            .to_string(),
            "stop",
        )
    });
    let host = LoopHost::new(test_config(server.base_url()), Some("ava".to_string()), None).unwrap();
    let err = host.wake(&db, None).unwrap_err();
    assert!(err.to_string().contains("need_deferral") && err.to_string().contains("hunger"),
        "failure names the field and the unmet need: {err}");
    assert_eq!(server.chat_calls(), 3, "same attempt budget as parse retries (max_retries=2 -> initial + 2 resolve retries)");

    let (count, status, decision) = event_row(&db);
    assert_eq!(count, 1);
    assert!(matches!(status.as_str(), "queued" | "pending"), "pending event stays recoverable: {status}");
    assert!(decision.is_none(), "no failed-attempt decision is written");
    let conn = rusqlite::Connection::open(&db).unwrap();
    let failed: i64 = conn.query_row("SELECT COUNT(*) FROM events WHERE status='failed'", [], |r| r.get(0)).unwrap();
    assert_eq!(failed, 0);
    let cfg = runtime_data(&db);
    assert!(cfg.get("need_deferrals").is_none() || cfg["need_deferrals"].as_array().unwrap().is_empty(),
        "no deferral recorded from rejected attempts");

    // Restart: a fresh host with a corrected decision resolves the same pending event.
    let server2 = MockSlm::start(|_call, event_id| {
        (
            json!({
                "id": event_id,
                "character_id": "ava",
                "body_check": body_check_json(),
                "need_deferral": {"need": "hunger", "reason": "restart correction"},
            })
            .to_string(),
            "stop",
        )
    });
    let host2 = LoopHost::new(test_config(server2.base_url()), Some("ava".to_string()), None).unwrap();
    let result = host2.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "pending event recovered after restart: {result}");
    let (_, status, _) = event_row(&db);
    assert_eq!(status, "resolved");
    let cfg = runtime_data(&db);
    assert_eq!(cfg["need_deferrals"].as_array().unwrap().len(), 1, "exactly one accepted resolution in the ledger");

    // Redelivery: waking again finds no pending work and makes no backend call.
    let calls_before = server2.chat_calls();
    let again = host2.wake(&db, None).unwrap();
    assert!(again["events"].as_array().map(|e| e.is_empty()).unwrap_or(true), "nothing redelivered: {again}");
    assert_eq!(server2.chat_calls(), calls_before, "no duplicate delivery after resolution");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hand_pressure_stimulus_survives_a_correction_retry() {
    // Synthetic stand-in for the PR #2 left-hand pressure 6 case (with a
    // right-hand control): the recorded physical stimulus must reach the
    // model on every attempt, including the correction request.
    let dir = tmpdir("pressure");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(
        &card,
        "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n",
    )
    .unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");

    let cid_owned = cid.to_string();
    let server = MockSlm::start(move |call, event_id| {
        let cid = cid_owned.as_str();
        match call {
            // first attempt omits the signed body_check -> parse-stage retry
            0 => (
                json!({"id": event_id, "character_id": cid, "presentation": {"says": "Ow."}}).to_string(),
                "stop",
            ),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": cid,
                    "body_check": {"ate": false, "slept": false, "sensation": "felt"},
                    "experience": {"stimulus": {"senses": {"touch": {"intensity": 40, "region": "left_hand", "quality": "pressure", "contact": "person"}}}},
                    "presentation": {"does": "flinches", "says": "Watch your hand."},
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let host = LoopHost::new(test_config(server.base_url()), Some(cid.to_string()), None).unwrap();

    let touch = |region: &str| json!({"id": format!("evt-{region}"), "kind": "incoming", "character_id": cid,
        "at": simulacra_loop::py_isoformat(chrono::Utc::now()),
        "stimulus": {"senses": {"touch": {"intensity": 40, "region": region, "quality": "pressure", "contact": "person"}}}});

    // left-hand pressure (the PR #2 case) with a correction retry
    let result = host.wake(&db, Some(touch("left_hand"))).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "pressure turn resolves after retry: {result}");
    let bodies = server.bodies();
    assert_eq!(bodies.len(), 2, "one correction retry");
    for (i, b) in bodies.iter().enumerate() {
        assert!(b.contains("left_hand") && b.contains("pressure"),
            "attempt {i} must carry the recorded hand-pressure stimulus");
    }

    // right-hand control: resolves first try, stimulus present exactly once
    let result2 = host.wake(&db, Some(touch("right_hand"))).unwrap();
    assert_eq!(result2["events"][0]["resolved"], true);
    let bodies = server.bodies();
    assert_eq!(bodies.len(), 3, "control needed no retry");
    assert!(bodies[2].contains("right_hand") && bodies[2].contains("pressure"),
        "control request carries its own stimulus");

    // the felt sensation is recorded against the left-hand event, not the control
    let conn = rusqlite::Connection::open(&db).unwrap();
    let felt: String = conn
        .query_row("SELECT decision FROM events WHERE id='evt-left_hand'", [], |r| r.get(0))
        .unwrap();
    assert!(felt.contains("\"sensation\":\"felt\"") || felt.contains("\"sensation\": \"felt\""), "felt sensation stored: {felt}");

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// One inference budget per event, shared by parse-stage and resolve-stage
// retries: counted by actual backend calls, reset for the next event.
// ---------------------------------------------------------------------------

fn budget_db(tag: &str) -> (PathBuf, PathBuf) {
    pressing_idle_db(tag, 70.0, None)
}

#[test]
fn one_retry_budget_malformed_then_resolve_rejection_stops_after_two_calls() {
    // max_retries=1 -> budget of 2 inference calls for the event. Call 1 is
    // malformed JSON (parse retry), call 2 parses but resolve rejects it
    // (missing deferral). The budget is then exhausted: exactly 2 calls, the
    // event stays pending, nothing is written.
    let (dir, db) = budget_db("budget1");
    let server = MockSlm::start(|call, event_id| {
        match call {
            0 => ("{\"id\": \"broken\"".to_string(), "stop"),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "action": "keeps working",
                    "presentation": {"does": "keeps working"},
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let mut config = test_config(server.base_url());
    config.max_retries = 1;
    let host = LoopHost::new(config, Some("ava".to_string()), None).unwrap();
    let err = host.wake(&db, None).unwrap_err();
    assert!(err.to_string().contains("need_deferral"), "resolve rejection surfaces: {err}");
    assert_eq!(server.chat_calls(), 2, "one budget per event: malformed + resolve rejection = 2 calls");
    let (_, status, decision) = event_row(&db);
    assert!(matches!(status.as_str(), "queued" | "pending"));
    assert!(decision.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn two_retries_allow_a_third_valid_answer_to_succeed() {
    // max_retries=2 -> budget of 3. Call 1 malformed, call 2 resolve-rejected,
    // call 3 valid with the deferral: succeeds on the third call.
    let (dir, db) = budget_db("budget2");
    let server = MockSlm::start(|call, event_id| {
        match call {
            0 => ("{ not json".to_string(), "stop"),
            1 => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                })
                .to_string(),
                "stop",
            ),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "need_deferral": {"need": "hunger", "reason": "after this page"},
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let mut config = test_config(server.base_url());
    config.max_retries = 2;
    let host = LoopHost::new(config, Some("ava".to_string()), None).unwrap();
    let result = host.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "third valid answer succeeds: {result}");
    assert_eq!(server.chat_calls(), 3, "malformed + resolve rejection + valid = 3 calls");
    let (count, status, decision) = event_row(&db);
    assert_eq!(count, 1);
    assert_eq!(status, "resolved");
    assert!(decision.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn budget_resets_for_the_next_event() {
    // First event burns its whole budget and stays pending; a second event
    // gets a fresh budget and resolves on its second call.
    let (dir, db) = budget_db("budgetreset");
    let server = MockSlm::start(|call, event_id| {
        match call {
            // event 1: always missing the deferral
            0..=1 => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                })
                .to_string(),
                "stop",
            ),
            // event 2: malformed once, then valid with deferral
            2 => ("{ broken".to_string(), "stop"),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "need_deferral": {"need": "hunger", "reason": "later"},
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let mut config = test_config(server.base_url());
    config.max_retries = 1;
    let host = LoopHost::new(config, Some("ava".to_string()), None).unwrap();
    // First wake: event 1 exhausts its budget of 2.
    let err = host.wake(&db, None).unwrap_err();
    assert_eq!(server.chat_calls(), 2, "event 1 used its full budget");
    let _ = err;
    // Second wake: the same event is retried with a fresh budget of 2; the
    // script's call 2 is malformed and call 3 supplies the deferral.
    let result = host.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "event resolved on the next wake: {result}");
    assert_eq!(server.chat_calls(), 4, "event 2 got a fresh budget (2 more calls)");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Need spellings: the packet presents `sleep` in plain terms; the ledger uses
// `sleep_debt`; resolve accepts both spellings and records the canonical name.
// ---------------------------------------------------------------------------

fn unescape_body(body: &str) -> String {
    body.replace("\\\"", "\"").replace("\\\\", "\\")
}

#[test]
fn idle_sleep_spelling_accepted_and_recorded_as_ledger_name() {
    for compact in [false, true] {
        // sleep_debt 30 crosses the pressing band (24); hunger 65 also pressing.
        let (dir, db) = pressing_idle_db(&format!("sleepname-{compact}"), 65.0, Some(30.0));
        let server = MockSlm::start(|_call, event_id| {
            (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "need_deferral": [
                        {"need": "hunger", "reason": "eating soon"},
                        {"need": "sleep", "reason": "ferry repairs first"},
                    ],
                })
                .to_string(),
                "stop",
            )
        });
        let mut config = test_config(server.base_url());
        config.compact_request = compact;
        let host = LoopHost::new(config, Some("ava".to_string()), None).unwrap();
        let result = host.wake(&db, None).unwrap();
        assert_eq!(result["events"][0]["resolved"], true, "both spellings accepted (compact={compact}): {result}");
        assert_eq!(server.chat_calls(), 1, "no correction needed (compact={compact})");

        // The model saw the pressing need as plain `sleep` with a plain cue.
        let first = unescape_body(&server.bodies()[0]);
        assert!(first.contains("\"need\":\"sleep\""), "packet presents the plain name: {}", &first[..first.len().min(600)]);
        assert!(first.contains("what_it_feels_like"), "cue presented in plain terms (compact={compact})");

        // The ledger records the canonical name.
        let cfg = runtime_data(&db);
        let ledger = cfg["need_deferrals"].as_array().unwrap();
        assert_eq!(ledger.len(), 2, "both deferrals recorded (compact={compact}): {ledger:?}");
        let needs: Vec<&str> = ledger.iter().filter_map(|e| e["need"].as_str()).collect();
        assert!(needs.contains(&"hunger") && needs.contains(&"sleep_debt"), "ledger uses sleep_debt: {needs:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn idle_sleep_debt_spelling_also_accepted() {
    let (dir, db) = pressing_idle_db("sleeplegacy", 0.0, Some(30.0));
    let server = MockSlm::start(|_call, event_id| {
        (
            json!({
                "id": event_id,
                "character_id": "ava",
                "body_check": body_check_json(),
                "need_deferral": {"need": "sleep_debt", "reason": "long watch"},
            })
            .to_string(),
            "stop",
        )
    });
    let host = LoopHost::new(test_config(server.base_url()), Some("ava".to_string()), None).unwrap();
    let result = host.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "sleep_debt spelling accepted: {result}");
    let cfg = runtime_data(&db);
    let ledger = cfg["need_deferrals"].as_array().unwrap();
    assert_eq!(ledger[0]["need"], "sleep_debt");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn idle_empty_reason_deferral_is_corrected() {
    let (dir, db) = pressing_idle_db("emptyreason", 70.0, None);
    let server = MockSlm::start(|call, event_id| {
        match call {
            0 => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "need_deferral": {"need": "hunger", "reason": "   "},
                })
                .to_string(),
                "stop",
            ),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "need_deferral": {"need": "hunger", "reason": "after the deadline"},
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let host = LoopHost::new(test_config(server.base_url()), Some("ava".to_string()), None).unwrap();
    let result = host.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "empty reason corrected: {result}");
    let bodies = server.bodies();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[1].contains("need_deferral[0].reason"), "the reason field is pinpointed");
    assert!(bodies[1].contains("non-empty"), "the requirement is stated");
    let cfg = runtime_data(&db);
    let ledger = cfg["need_deferrals"].as_array().unwrap();
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger[0]["reason"], "after the deadline", "the model-chosen reason is kept");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn idle_hunger65_sleepdebt30_missing_deferral_names_both_in_plain_terms() {
    // Synthetic own-time turn with hunger 65 and sleep debt 30: a missing
    // deferral is rejected naming both pressing needs in the plain terms the
    // packet uses; the correction request carries the same.
    let (dir, db) = pressing_idle_db("bothneeds", 65.0, Some(30.0));
    let server = MockSlm::start(|call, event_id| {
        match call {
            0 => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "action": "keeps typing",
                    "presentation": {"does": "keeps typing"},
                })
                .to_string(),
                "stop",
            ),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "need_deferral": [
                        {"need": "hunger", "reason": "eating soon"},
                        {"need": "sleep", "reason": "ferry repairs first"},
                    ],
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let host = LoopHost::new(test_config(server.base_url()), Some("ava".to_string()), None).unwrap();
    let result = host.wake(&db, None).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "both needs deferred: {result}");
    let bodies = server.bodies();
    assert_eq!(bodies.len(), 2);
    let second = unescape_body(&bodies[1]);
    assert!(second.contains("hunger"), "hunger named in the correction");
    assert!(second.contains("sleep"), "sleep named in plain terms in the correction");
    assert!(second.contains("Pressing need(s)"), "current needs presented in plain terms");
    let first = unescape_body(&bodies[0]);
    assert!(first.contains("\"need\":\"hunger\"") && first.contains("\"need\":\"sleep\""),
        "first request presents both pressing needs in plain terms: {}", &first[..first.len().min(800)]);
    let cfg = runtime_data(&db);
    let ledger = cfg["need_deferrals"].as_array().unwrap();
    assert_eq!(ledger.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn competing_speech_is_rejected_for_correction_not_dropped() {
    // A legacy reply competing with presentation.says must go back for
    // correction; the reply is never silently dropped.
    let dir = tmpdir("speech");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n").unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");
    let server = MockSlm::start(|call, event_id| {
        match call {
            0 => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "reply": "Different words.",
                    "presentation": {"says": "Hi there."},
                })
                .to_string(),
                "stop",
            ),
            _ => (
                json!({
                    "id": event_id,
                    "character_id": "ava",
                    "body_check": body_check_json(),
                    "presentation": {"says": "Hi there."},
                })
                .to_string(),
                "stop",
            ),
        }
    });
    let host = LoopHost::new(test_config(server.base_url()), Some(cid.to_string()), None).unwrap();
    let evt = json!({"id": "evt-s", "kind": "incoming", "character_id": cid,
        "at": simulacra_loop::py_isoformat(chrono::Utc::now()),
        "stimulus": {"text": "Hello?"}});
    let result = host.wake(&db, Some(evt)).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "corrected decision resolves: {result}");
    let bodies = server.bodies();
    assert_eq!(bodies.len(), 2, "competing speech triggered exactly one correction");
    assert!(bodies[1].contains("Conflicting"), "the correction names the conflict");
    assert!(!bodies[1].contains("Different words"), "the dropped-candidate prose is not echoed");
    let (_, _, decision) = event_row(&db);
    let decision = decision.unwrap();
    assert!(decision.contains("Hi there"), "the corrected speech is what got stored: {decision}");
    assert!(!decision.contains("Different words"), "the competing reply did not reach storage");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn complementary_reply_with_gesture_becomes_says() {
    // A reply alongside a presentation beat (no competing says) is complementary
    // speech and becomes presentation.says without a correction.
    let dir = tmpdir("gesture");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n").unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");
    let server = MockSlm::start(|_call, event_id| {
        (
            json!({
                "id": event_id,
                "character_id": "ava",
                "body_check": body_check_json(),
                "reply": "Not now.",
                "presentation": {"does": "shakes head"},
            })
            .to_string(),
            "stop",
        )
    });
    let host = LoopHost::new(test_config(server.base_url()), Some(cid.to_string()), None).unwrap();
    let evt = json!({"id": "evt-g", "kind": "incoming", "character_id": cid,
        "at": simulacra_loop::py_isoformat(chrono::Utc::now()),
        "stimulus": {"text": "Want tea?"}});
    let result = host.wake(&db, Some(evt)).unwrap();
    assert_eq!(result["events"][0]["resolved"], true, "complementary speech resolves first try: {result}");
    assert_eq!(server.chat_calls(), 1, "no correction for complementary speech");
    let (_, _, decision) = event_row(&db);
    let decision = decision.unwrap();
    assert!(decision.contains("Not now"), "the reply survived as says: {decision}");
    assert!(decision.contains("shakes head"), "the gesture survived: {decision}");
    let _ = std::fs::remove_dir_all(&dir);
}
