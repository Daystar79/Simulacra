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
    shutdown: Arc<Mutex<bool>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MockSlm {
    /// `script(call_index, event_id) -> decision JSON string`.
    fn start(script: impl Fn(usize, &str) -> (String, &'static str) + Send + Sync + 'static) -> MockSlm {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let chat_calls = Arc::new(AtomicUsize::new(0));
        let shutdown = Arc::new(Mutex::new(false));
        let calls = chat_calls.clone();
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
        MockSlm { port, chat_calls, shutdown, handle: Some(handle) }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    fn chat_calls(&self) -> usize {
        self.chat_calls.load(Ordering::SeqCst)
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
fn wrong_id_is_host_repaired_and_turn_resolves() {
    // B6: the model's clerical id typo no longer fails the turn; the host
    // fills id/character_id after parse and records the repair.
    let dir = tmpdir("idrepair");
    let cid = "ava";
    let card = dir.join("card.yaml");
    std::fs::write(&card, "character_id: ava\nname: Ava\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n").unwrap();
    initialize_profile(&dir, cid, Some(&card), None, None, 300, None, None, None).unwrap();
    let db = dir.join(cid).join("runtime.sqlite3");

    let server = MockSlm::start(|_call, _event_id| {
        // model gets the id wrong on purpose
        (
            json!({
                "id": "evt_TYPO",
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
    assert_eq!(turn["resolved"], true, "id typo repaired, turn resolves: {turn}");
    assert_eq!(turn["id"], "evt-9");
    let stats = host.stats();
    assert!(stats[0].repairs.iter().any(|r| r == "id"), "id repair recorded: {:?}", stats[0].repairs);
    assert!(
        stats[0].repairs.iter().any(|r| r.contains("food_intake")),
        "misplaced stimulus repaired: {:?}",
        stats[0].repairs
    );
    let _ = std::fs::remove_dir_all(&dir);
}
