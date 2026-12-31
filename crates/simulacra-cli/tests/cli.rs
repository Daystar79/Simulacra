//! Binary-level tests for the simulacra-cli executable (Track A1).
//!
//! Every test drives the real binary against a synthetic profile in a
//! temporary directory. No live or dormant character database is ever opened.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_simulacra-cli")
}

fn tmpdir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("simulacra-cli-a1-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write_card(dir: &Path, cid: &str) -> PathBuf {
    let card = dir.join("card.yaml");
    std::fs::write(
        &card,
        format!("character_id: {cid}\nname: Test {cid}\nage: 30\nvoice:\n  baseline: Plain and calm.\n  conversational_stance: easy\n"),
    )
    .unwrap();
    card
}

fn run(args: &[&str]) -> Output {
    Command::new(bin()).args(args).output().unwrap()
}

fn stdout_json(out: &Output) -> serde_json::Value {
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(text.trim()).unwrap_or_else(|e| panic!("stdout is not JSON: {e}\n{text}"))
}

/// Init a synthetic profile; returns (characters_dir, character_id, card).
fn init_profile(dir: &Path, cid: &str) -> PathBuf {
    let card = write_card(dir, cid);
    let out = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "init", "--card", card.to_str().unwrap(),
    ]);
    assert!(out.status.success(), "init failed: {}", String::from_utf8_lossy(&out.stderr));
    card
}

fn db_path(dir: &Path, cid: &str) -> PathBuf {
    dir.join(cid).join("runtime.sqlite3")
}

fn runtime_config(dir: &Path, cid: &str) -> serde_json::Value {
    let conn = rusqlite::Connection::open(db_path(dir, cid)).unwrap();
    let data: String = conn
        .query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get(0))
        .unwrap();
    serde_json::from_str(&data).unwrap()
}

#[test]
fn init_defaults_idle_seconds_to_300() {
    let dir = tmpdir("idle");
    let cid = "idle300";
    init_profile(&dir, cid);
    let config = runtime_config(&dir, cid);
    assert_eq!(config["idle_seconds"], serde_json::json!(300), "house default is 300, not 900");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prepare_then_resolve_synthetic_incoming_turn() {
    let dir = tmpdir("turn");
    let cid = "turner";
    init_profile(&dir, cid);

    let event = dir.join("evt.json");
    std::fs::write(
        &event,
        serde_json::json!({
            "id": "evt_1",
            "kind": "incoming",
            "character_id": cid,
            "stimulus": {"text": "Hello there."}
        })
        .to_string(),
    )
    .unwrap();

    let prep = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "prepare", "--event", event.to_str().unwrap(),
    ]);
    assert!(prep.status.success(), "prepare failed: {}", String::from_utf8_lossy(&prep.stderr));
    let prep_json = stdout_json(&prep);
    assert_eq!(prep_json["status"], "pending", "prepare should leave a pending request: {prep_json}");
    assert!(prep_json["request"]["event"]["id"] == "evt_1");

    let decision = dir.join("dec.json");
    std::fs::write(
        &decision,
        serde_json::json!({
            "id": "evt_1",
            "character_id": cid,
            "action": "nods",
            "outcome": "waits",
            "reply": "Hi.",
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}
        })
        .to_string(),
    )
    .unwrap();

    let res = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "resolve", decision.to_str().unwrap(),
    ]);
    assert!(res.status.success(), "resolve failed: {}", String::from_utf8_lossy(&res.stderr));
    let res_json = stdout_json(&res);
    assert_eq!(res_json["resolved"], true, "turn should resolve: {res_json}");
    assert_eq!(res_json["id"], "evt_1");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn wake_status_and_pending_are_reachable() {
    let dir = tmpdir("status");
    let cid = "watcher";
    init_profile(&dir, cid);

    let ws = run(&["--characters-dir", dir.to_str().unwrap(), "--character-id", cid, "wake-status"]);
    assert!(ws.status.success(), "wake-status failed: {}", String::from_utf8_lossy(&ws.stderr));
    let ws_json = stdout_json(&ws);
    assert!(ws_json.get("status").is_some(), "wake-status should report a status: {ws_json}");

    let pending = run(&["--characters-dir", dir.to_str().unwrap(), "--character-id", cid, "pending"]);
    assert!(pending.status.success(), "pending failed: {}", String::from_utf8_lossy(&pending.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn guid_bound_profile_verifies_with_context_file_and_fails_without() {
    let dir = tmpdir("guid");
    let cid = "boundone";
    init_profile(&dir, cid);
    let guid = "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11";

    let bind = run(&["--characters-dir", dir.to_str().unwrap(), "--character-id", cid, "bind-context", guid]);
    assert!(bind.status.success(), "bind-context failed: {}", String::from_utf8_lossy(&bind.stderr));
    assert_eq!(stdout_json(&bind)["status"], "bound");

    let manifest = dir.join("manifest.json");
    std::fs::write(&manifest, serde_json::json!({"character_id": cid, "context_guid": guid}).to_string()).unwrap();

    // With the context file, status verifies and succeeds.
    let ok = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "--context-file", manifest.to_str().unwrap(),
        "status",
    ]);
    assert!(ok.status.success(), "status with --context-file should succeed: {}", String::from_utf8_lossy(&ok.stderr));

    // context-notes is reachable through the same verification.
    let notes = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "--context-file", manifest.to_str().unwrap(),
        "context-notes", "list",
    ]);
    assert!(notes.status.success(), "context-notes with --context-file should succeed: {}", String::from_utf8_lossy(&notes.stderr));
    assert!(stdout_json(&notes).get("notes").is_some());

    // Without the context file, the same commands must fail.
    let no_ctx = run(&["--characters-dir", dir.to_str().unwrap(), "--character-id", cid, "status"]);
    assert!(!no_ctx.status.success(), "status without --context-file must fail on a GUID-bound profile");
    assert!(String::from_utf8_lossy(&no_ctx.stderr).contains("host context file"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unknown_command_exits_nonzero_and_names_itself() {
    let dir = tmpdir("unknown");
    let cid = "typo";
    init_profile(&dir, cid);
    let out = run(&["--characters-dir", dir.to_str().unwrap(), "--character-id", cid, "bogus-command"]);
    assert!(!out.status.success(), "unknown command must exit non-zero");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("bogus-command"), "error must name the command: {stderr}");
    assert!(stderr.contains("unknown command"), "error must say it is unknown: {stderr}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unknown_flag_still_errors_loudly() {
    let dir = tmpdir("flag");
    let cid = "flagged";
    init_profile(&dir, cid);
    let out = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "status", "--bogus-flag",
    ]);
    assert!(!out.status.success(), "unknown flag must exit non-zero");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--bogus-flag"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn local_helper_commands_still_work() {
    // mfp-tools lists the mock registry.
    let tools = run(&["mfp-tools"]);
    assert!(tools.status.success(), "mfp-tools failed: {}", String::from_utf8_lossy(&tools.stderr));
    let names: Vec<String> = stdout_json(&tools)
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap().to_string())
        .collect();
    assert!(names.contains(&"web_search".to_string()));

    // validate-decision accepts a minimal valid decision and rejects a bad one.
    let dir = tmpdir("validate");
    let good = dir.join("good.json");
    std::fs::write(
        &good,
        serde_json::json!({
            "id": "evt_1",
            "action": "nods",
            "outcome": "waits",
            "reply": "Hi.",
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}
        })
        .to_string(),
    )
    .unwrap();
    let ok = run(&["validate-decision", "--event-id", "evt_1", good.to_str().unwrap()]);
    assert!(ok.status.success(), "valid decision should pass: {}", String::from_utf8_lossy(&ok.stderr));
    assert_eq!(stdout_json(&ok)["valid"], true);

    let bad = dir.join("bad.json");
    std::fs::write(&bad, serde_json::json!({"id": "wrong"}).to_string()).unwrap();
    let err = run(&["validate-decision", "--event-id", "evt_1", bad.to_str().unwrap()]);
    assert!(!err.status.success(), "invalid decision must exit non-zero");
    assert_eq!(stdout_json(&err)["valid"], false);

    // B5: validate-decision never prints private reasoning, even when present.
    let thinky = dir.join("think.json");
    std::fs::write(
        &thinky,
        "[THINK] secret private reasoning about evt_1 [/THINK] {\"id\": \"evt_1\", \"reply\": \"Hi.\", \"body_check\": {\"ate\": false, \"slept\": false, \"sensation\": \"none\", \"peaked\": false}}",
    )
    .unwrap();
    let tk = run(&["validate-decision", "--event-id", "evt_1", thinky.to_str().unwrap()]);
    let out = String::from_utf8_lossy(&tk.stdout).to_string();
    assert!(!out.contains("think"), "no think key in output: {out}");
    assert!(!out.contains("secret private reasoning"), "reasoning text must not be printed: {out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn run_once_with_world_inventory_carries_world_tools() {
    let dir = tmpdir("runworld");
    let cid = "runner";
    init_profile(&dir, cid);

    // Behavior timer configured so prepared turns carry behavior_context and world.
    let settings = dir.join("behavior.json");
    std::fs::write(
        &settings,
        serde_json::json!({"interval_seconds": 3600, "capabilities": ["read", "write"], "contacts": {}}).to_string(),
    )
    .unwrap();
    let cfg = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "configure-behavior", settings.to_str().unwrap(),
    ]);
    assert!(cfg.status.success(), "configure-behavior failed: {}", String::from_utf8_lossy(&cfg.stderr));

    let event = dir.join("evt.json");
    std::fs::write(
        &event,
        serde_json::json!({"id": "evt_w", "kind": "world", "character_id": cid}).to_string(),
    )
    .unwrap();
    let enq = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "enqueue", event.to_str().unwrap(),
    ]);
    assert!(enq.status.success(), "enqueue failed: {}", String::from_utf8_lossy(&enq.stderr));

    let inventory = dir.join("world.json");
    std::fs::write(
        &inventory,
        serde_json::json!({
            "tools": [{"id": "lamp", "branch": "read", "description": "Turn on the lamp"}],
            "observations": ["rain outside"]
        })
        .to_string(),
    )
    .unwrap();

    // run --once without --world: heartbeat-prepared turn carries no world tools.
    let plain = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "run", "--once",
    ]);
    assert!(plain.status.success(), "run failed: {}", String::from_utf8_lossy(&plain.stderr));
    assert_eq!(stdout_json(&plain)["status"], "pending");
    let pending_plain = run(&["--characters-dir", dir.to_str().unwrap(), "--character-id", cid, "pending"]);
    let req_plain = stdout_json(&pending_plain);
    assert!(req_plain.get("world").is_none(), "no world without --world: {req_plain}");

    // Re-queue and run with --world: the prepared turn carries the inventory.
    let event2 = dir.join("evt2.json");
    std::fs::write(
        &event2,
        serde_json::json!({"id": "evt_w2", "kind": "world", "character_id": cid}).to_string(),
    )
    .unwrap();
    // resolve the first pending turn minimally so the second can prepare
    let dec = dir.join("dec.json");
    std::fs::write(
        &dec,
        serde_json::json!({
            "id": "evt_w", "character_id": cid,
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false},
            "behavior": {"choice": "inactive"}
        })
        .to_string(),
    )
    .unwrap();
    let res = run(&["--characters-dir", dir.to_str().unwrap(), "--character-id", cid, "resolve", dec.to_str().unwrap()]);
    assert!(res.status.success(), "resolve failed: {}", String::from_utf8_lossy(&res.stderr));
    let enq2 = run(&["--characters-dir", dir.to_str().unwrap(), "--character-id", cid, "enqueue", event2.to_str().unwrap()]);
    assert!(enq2.status.success());

    let with_world = run(&[
        "--characters-dir", dir.to_str().unwrap(),
        "--character-id", cid,
        "run", "--once", "--world", inventory.to_str().unwrap(),
    ]);
    assert!(with_world.status.success(), "run --world failed: {}", String::from_utf8_lossy(&with_world.stderr));
    assert_eq!(stdout_json(&with_world)["status"], "pending");
    let pending = run(&["--characters-dir", dir.to_str().unwrap(), "--character-id", cid, "pending"]);
    let req = stdout_json(&pending);
    assert_eq!(req["world"]["tools"][0]["id"], "lamp", "run --world must carry world tools: {req}");
    assert_eq!(req["world"]["observations"][0], "rain outside");
    let _ = std::fs::remove_dir_all(&dir);
}
