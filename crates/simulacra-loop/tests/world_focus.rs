//! World tools, foreground focus, and autonomy drives
//! (port of Simulacra@4ffa0a6 tests/test_endogenous_behavior.py additions).

use rusqlite::Connection;
use serde_json::json;
use simulacra_loop::{drives, focus, world, Json};

fn test_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE runtime (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
         CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT);",
    )
    .unwrap();
    let config = json!({
        "character_id": "ava",
        "history": {"activity": "awake", "last_event_at": "2026-12-22T00:00:00+00:00"},
        "behavior_settings": {"capabilities": ["write", "read"], "contacts": {}},
    });
    conn.execute("INSERT INTO runtime VALUES (1, ?)", rusqlite::params![serde_json::to_string(&config).unwrap()]).unwrap();
    conn
}

fn config_of(conn: &Connection) -> Json {
    let data: String = conn.query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get(0)).unwrap();
    serde_json::from_str(&data).unwrap()
}

fn save_config(conn: &Connection, config: &Json) {
    conn.execute("UPDATE runtime SET data=? WHERE id=1", rusqlite::params![serde_json::to_string(config).unwrap()]).unwrap();
}

fn insert_resolved_event(conn: &Connection, id: &str, request: &Json, decision: &Json) {
    conn.execute(
        "INSERT INTO events (id, due, input, status, request, decision) VALUES (?, 0, '{}', 'resolved', ?, ?)",
        rusqlite::params![id, serde_json::to_string(request).unwrap(), serde_json::to_string(decision).unwrap()],
    )
    .unwrap();
}

#[test]
fn world_inventory_validates_shape() {
    assert!(world::inventory(&json!({"tools": [], "observations": []})).is_ok());
    assert!(world::inventory(&json!({"tools": []})).is_ok());
    assert!(world::inventory(&json!({"tools": [], "extra": 1})).is_err());
    assert!(world::inventory(&json!({"tools": [{"id": "t", "branch": "contact", "description": "x"}]})).is_err());
    assert!(world::inventory(&json!({"tools": [{"id": "t", "branch": "inactive", "description": "x"}]})).is_err());
    assert!(world::inventory(&json!({"tools": [{"id": "t", "branch": "write"}]})).is_err());
    assert!(world::inventory(&json!({"tools": [{"id": "t", "branch": "write", "description": "d"}], "observations": (0..17).map(|i| format!("o{i}")).collect::<Vec<_>>()})).is_err());
    assert!(world::inventory(&json!({"tools": [{"id": "t", "branch": "write", "description": "d"}]})).is_ok());
}

#[test]
fn world_tool_call_flows_pending_to_claimed_to_completed() {
    let conn = test_db();
    let mut config = config_of(&conn);
    let inventory = json!({"tools": [{"id": "draft", "branch": "write", "description": "Save a private draft"}],
                            "observations": ["The private notebook is available."]});
    let request = json!({
        "event": {"id": "world:1", "kind": "world"},
        "world": inventory,
        "tick": {"next_history": {"activity": "awake"}},
    });
    let decision = json!({"behavior": {"choice": "select", "branch": "write",
        "tool_call": {"id": "draft", "arguments": {"text": "A rough verse."}}}});
    let resolution = world::select(&config, &request, &decision).unwrap().expect("tool_pending");
    assert_eq!(resolution["status"], json!("tool_pending"));
    assert_eq!(resolution["action_id"], "ava:world:1");

    // Not selected: no tool_call means no world action.
    assert!(world::select(&config, &request, &json!({"behavior": {"choice": "inactive"}})).unwrap().is_none());
    // Unknown tool rejected.
    let bad = json!({"behavior": {"choice": "select", "branch": "write",
        "tool_call": {"id": "nope", "arguments": {}}}});
    assert!(world::select(&config, &request, &bad).is_err());
    // Extra decision fields rejected while a tool is pending.
    let extra = json!({"behavior": {"choice": "select", "branch": "write",
        "tool_call": {"id": "draft", "arguments": {}}}, "action": "did it"});
    assert!(world::select(&config, &request, &extra).is_err());

    // Queue the pending event, claim once, record the verified result.
    insert_resolved_event(&conn, "world:1", &json!({}), &decision);
    conn.execute(
        "UPDATE events SET request=json_set('{}', '$.behavior_resolution', ?) WHERE id='world:1'",
        rusqlite::params![serde_json::to_string(&resolution).unwrap()],
    )
    .unwrap();
    world::queue(&conn, &mut config, "world:1").unwrap();
    save_config(&conn, &config);
    assert!(world::pending(&conn, &config_of(&conn)).unwrap());

    let now = chrono::Utc::now();
    let claim = world::claim(&conn, &mut config, &inventory, now).unwrap().expect("claim");
    assert_eq!(claim["tool"], "draft");
    assert_eq!(claim["arguments"]["text"], "A rough verse.");
    // A second claim finds nothing pending.
    save_config(&conn, &config);
    assert!(world::claim(&conn, &mut config, &inventory, now).unwrap().is_none());

    let ack = world::acknowledge(&conn, &mut config, &json!({"id": "ava:world:1", "status": "completed", "result": "Saved draft.md."}), now).unwrap();
    assert_eq!(ack["status"], "completed");
    save_config(&conn, &config);
    let cfg = config_of(&conn);
    assert_eq!(cfg["world_results"][0]["status"], "completed");
    assert!(cfg["world_action_queue"].as_array().unwrap().is_empty());
    // A verified result queues a world receipt event.
    let receipt: Option<String> = conn
        .query_row("SELECT id FROM events WHERE id LIKE 'world-result:%'", [], |r| r.get(0))
        .ok();
    assert!(receipt.unwrap().starts_with("world-result:world:1:completed"));
    assert!(!world::pending(&conn, &cfg).unwrap());

    // Re-acknowledging the same result is idempotent; unknown actions rejected.
    assert!(world::acknowledge(&conn, &mut config, &json!({"id": "ava:world:1", "status": "completed", "result": "Saved draft.md."}), now).is_ok());
    assert!(world::acknowledge(&conn, &mut config, &json!({"id": "ava:nope", "status": "completed", "result": "x"}), now).is_err());
    // Completed requires an observed result.
    assert!(world::acknowledge(&conn, &mut config, &json!({"id": "ava:world:1", "status": "completed"}), now).is_err());
}

#[test]
fn world_claim_marks_missing_tool_unavailable() {
    let conn = test_db();
    let mut config = config_of(&conn);
    let request = json!({"event": {"id": "world:2", "kind": "world"}, "world": {"tools": []}, "tick": {"next_history": {"activity": "awake"}}});
    let decision = json!({"behavior": {"choice": "select", "branch": "write", "tool_call": {"id": "draft", "arguments": {}}}});
    // select against an empty frozen inventory fails; queue a pending row directly.
    assert!(world::select(&config, &request, &decision).is_err());
    let resolution = json!({"status": "tool_pending", "tool": "draft", "branch": "write", "action_id": "ava:world:2"});
    insert_resolved_event(&conn, "world:2", &json!({"behavior_resolution": resolution}), &decision);
    world::queue(&conn, &mut config, "world:2").unwrap();
    save_config(&conn, &config);
    let now = chrono::Utc::now();
    let empty = json!({"tools": []});
    assert!(world::claim(&conn, &mut config, &empty, now).unwrap().is_none());
    save_config(&conn, &config);
    let cfg = config_of(&conn);
    assert_eq!(cfg["world_results"][0]["status"], "unavailable");
    assert!(cfg["world_action_queue"].as_array().unwrap().is_empty());
}

#[test]
fn enqueue_rejects_host_forged_world_receipts() {
    let conn = test_db();
    let history = json!({"activity": "awake"});
    let now = chrono::Utc::now();
    let forged = json!({"id": "world-result:world:1:completed", "kind": "world", "world_result": {"action_id": "ava:world:1"}});
    assert!(simulacra_loop::lifecycle::enqueue(&conn, &forged, &history, now, None).is_err());
    let smuggled = json!({"id": "world:9", "kind": "world", "world_result": {"action_id": "ava:x"}});
    assert!(simulacra_loop::lifecycle::enqueue(&conn, &smuggled, &history, now, None).is_err());
    let ok_event = json!({"id": "world:10", "kind": "world", "context": "rain started"});
    assert!(simulacra_loop::lifecycle::enqueue(&conn, &ok_event, &history, now, None).is_ok());
}

#[test]
fn focus_prepare_lists_targets_and_capture_shifts_focus() {
    let mut config = json!({"history": {"activity": "awake"}, "character_id": "ava"});
    let mut request = json!({
        "at": "2026-12-22T01:00:00+00:00",
        "event": {"id": "world:5", "kind": "world"},
        "activity": {"id": "book", "kind": "reading"},
        "current_goals": {"g1": {"status": "active", "objective": "Finish the essay"}},
        "behavior_context": {"drives": {"curiosity": [{"target": "book:b1", "label": "Montaigne", "branch": "read", "source": "b1", "level": 30, "band": "present"}]}},
        "tick": {
            "next_history": {"activity": "awake"},
            "psychosomatic_snapshot": {"autonomic_state": {"activity": "awake", "physical_pain": 0}},
            "golem_meta": {"attention_capture": {"id": "body:hearing", "label": "A sudden sound"}},
        },
    });
    focus::prepare(&mut config, &mut request, &[]);
    let attention = &request["attention"];
    assert_eq!(attention["current"]["id"], "body:hearing", "capture shifts focus: {attention}");
    assert_eq!(attention["what_drew_your_attention"], "A sudden sound");
    let ids: Vec<&str> = attention["available"].as_array().unwrap().iter().filter_map(|i| i["id"].as_str()).collect();
    for expected in ["activity:book", "event:world:5", "goal:g1", "book:b1", "body:hearing"] {
        assert!(ids.contains(&expected), "available includes {expected}: {ids:?}");
    }
    assert!(config.get("foreground_focus").is_some());

    // resolve: an unknown focus ID is rejected; a listed one applies; null releases.
    let decision = json!({"focus": "goal:g1"});
    assert!(focus::resolve(&mut config, &request, &decision, None).unwrap());
    assert_eq!(config["foreground_focus"]["id"], "goal:g1");
    assert!(focus::resolve(&mut config, &request, &json!({"focus": "bogus"}), None).is_err());
    assert!(focus::resolve(&mut config, &request, &json!({"focus": null}), None).unwrap());
    assert!(config.get("foreground_focus").is_none());

    // Sleep clears focus on prepare and resolve.
    config["foreground_focus"] = json!({"id": "goal:g1", "label": "Finish the essay"});
    let mut sleep_request = json!({
        "at": "t", "event": {"id": "idle:1", "kind": "idle"},
        "tick": {"next_history": {"activity": "sleeping"}, "psychosomatic_snapshot": {"autonomic_state": {}}, "golem_meta": {}},
    });
    focus::prepare(&mut config, &mut sleep_request, &[]);
    assert!(config.get("foreground_focus").is_none());
    assert!(sleep_request.get("attention").is_none());
}

#[test]
fn attention_capture_finds_sudden_senses_pain_and_reflex() {
    use simulacra_loop::stages::TickContext;
    let mut t = TickContext::new(json!({}), json!({}), json!({}));
    t.activity = "awake".to_string();
    // Sudden sense in stimulus.
    t.stimulus = json!({"senses": {"hearing": {"intensity": 90}}});
    t.sensory_perception.insert("hearing".to_string(), json!({"intensity": 92.0, "provenance": {"kind": "world"}}));
    let capture = focus::attention_capture(&t).unwrap();
    assert_eq!(capture["id"], "body:hearing");
    assert_eq!(capture["label"], "A sudden sound");

    // A sustained trace with the same provenance does not re-capture.
    let mut t2 = TickContext::new(json!({}), json!({}), json!({"senses": {"hearing": {"sustained": true, "provenance": {"kind": "world"}}}}));
    t2.activity = "awake".to_string();
    t2.stimulus = json!({"senses": {"hearing": {"intensity": 90}}});
    t2.sensory_perception.insert("hearing".to_string(), json!({"intensity": 92.0, "provenance": {"kind": "world"}}));
    assert!(focus::attention_capture(&t2).is_none());

    // Sharp pain rise captures.
    let mut t3 = TickContext::new(json!({}), json!({"physical_pain": 1}), json!({"physical_pain": 5.0}));
    t3.activity = "awake".to_string();
    t3.physical_pain_level = 60.0;
    t3.pain_baseline = 5.0;
    let capture = focus::attention_capture(&t3).unwrap();
    assert_eq!(capture["id"], "body:pain");

    // New protective reflex captures; a continuing one does not.
    let mut t4 = TickContext::new(json!({}), json!({}), json!({}));
    t4.activity = "awake".to_string();
    t4.involuntary_response = "freeze".to_string();
    assert_eq!(focus::attention_capture(&t4).unwrap()["id"], "body:reflex");
    let mut t5 = TickContext::new(json!({}), json!({}), json!({"attention_reflex": "freeze"}));
    t5.activity = "awake".to_string();
    t5.involuntary_response = "freeze".to_string();
    assert!(focus::attention_capture(&t5).is_none());

    // Sleeping captures nothing.
    let mut t6 = TickContext::new(json!({}), json!({"physical_pain": 1}), json!({}));
    t6.activity = "sleeping".to_string();
    t6.physical_pain_level = 90.0;
    assert!(focus::attention_capture(&t6).is_none());
}

#[test]
fn drives_track_boredom_and_curiosity_targets() {
    let mut config = json!({"history": {"activity": "awake", "appraisal_effects": {}}});
    let mut request = json!({
        "event": {"id": "world:1", "kind": "world", "topic": "rain"},
        "activity": {"id": "book", "kind": "reading"},
        "reading_shelf": {"books": [{"id": "b1", "title": "Montaigne", "finished": false, "next_chunk": 3}]},
        "current_goals": {"g1": {"status": "active", "objective": "Finish the essay"}},
        "tick": {"golem_meta": {"elapsed_ms": 3_600_000.0}, "psychosomatic_snapshot": {"autonomic_state": {"activity": "awake"}}},
        "behavior_context": {},
    });
    let snapshot = request["tick"]["psychosomatic_snapshot"].clone();
    drives::advance(&mut config, &mut request, &snapshot, None);
    let before = config["autonomy_drives"]["boredom"].as_f64().unwrap();
    assert!(before > 0.0, "repetition builds boredom: {before}");
    let drives_out = request["behavior_context"]["drives"].clone();
    assert!(drives_out["boredom"]["level"].as_f64().unwrap() > 0.0);
    assert!(drives_out["boredom"]["band"].is_string());
    let targets: Vec<&str> = drives_out["curiosity"].as_array().unwrap().iter().filter_map(|t| t["target"].as_str()).collect();
    assert!(targets.contains(&"book:b1") && targets.contains(&"goal:g1"), "targets: {targets:?}");
    // A cue-matched target gains curiosity.
    let book_target = drives_out["curiosity"].as_array().unwrap().iter().find(|t| t["target"] == "book:b1").unwrap();
    assert!(book_target["level"].as_f64().unwrap() >= 20.0);

    // A novel observation eases boredom back down.
    drives::advance(&mut config, &mut request, &snapshot, Some(vec!["rain on the window".to_string()]));
    assert!(config["autonomy_drives"]["boredom"].as_f64().unwrap() < before);

    // Sleeping pauses boredom and hides the drives block.
    let mut config2 = json!({"history": {"activity": "sleeping", "appraisal_effects": {}}});
    let mut request2 = json!({
        "event": {"id": "idle:1", "kind": "idle"},
        "tick": {"golem_meta": {"elapsed_ms": 3_600_000.0}, "psychosomatic_snapshot": {"autonomic_state": {"activity": "sleeping"}}},
        "behavior_context": {},
    });
    let snapshot2 = request2["tick"]["psychosomatic_snapshot"].clone();
    drives::advance(&mut config2, &mut request2, &snapshot2, None);
    assert_eq!(config2["autonomy_drives"]["boredom"], json!(0.0));
    assert!(request2["behavior_context"].get("drives").is_none());
}

#[test]
fn plain_projection_covers_world_and_drives() {
    use simulacra_loop::projection::plain::{plain_behavior, plain_event, plain_world};
    let event = plain_event(&json!({"id": "world-result:world:1:completed", "kind": "world",
        "world_result": {"action_id": "ava:world:1", "status": "completed", "result": "Saved draft.md."}}));
    assert_eq!(event["what_this_turn_is"], "The host has reported what happened to something you started.");
    assert_eq!(event["observed_world_change"]["how_it_came_out"], "The host confirmed the action completed.");
    assert_eq!(event["observed_world_change"]["observed_world_result"], "Saved draft.md.");
    assert!(event.get("kind").is_none() && event.get("world_result").is_none());

    let world_plain = plain_world(&json!({"tools": [{"id": "draft", "branch": "write", "description": "d"}],
        "results": [{"action_id": "ava:world:1", "status": "failed"}]}));
    assert_eq!(world_plain["results"][0]["how_it_came_out"], "The attempt failed.");
    assert_eq!(world_plain["tools"][0]["id"], "draft");

    let bc = plain_behavior(&json!({"possibilities": [{"id": "write", "available": true, "description": "secret"}],
        "drives": {"boredom": {"level": 42.0, "band": "strong"}, "curiosity": [{"target": "goal:g1", "label": "Essay", "branch": "investigate", "source": "g1", "level": 20.0, "band": "present"}]}}));
    assert_eq!(bc["possibilities"][0], json!({"id": "write", "available": true}));
    assert_eq!(bc["drives"]["boredom"]["how_strong"], "strong");
    assert_eq!(bc["drives"]["curiosity"][0]["how_strong"], "present");
    assert!(bc["drives"]["curiosity"][0].get("source").is_none());

    // event_kind_of maps the world-result sentence back to "world".
    assert_eq!(
        simulacra_loop::projection::plain::event_kind_of(&event),
        Some("world".to_string())
    );
}

#[test]
fn packet_tiers_promote_attention_and_world() {
    use simulacra_loop::projection::build_packet_tiers;
    let request = json!({"event": {"id": "world:1", "kind": "world"}});
    let context = json!({
        "identity_anchor": {"name": "Ava"},
        "event": {"id": "world:1"},
        "body": {},
        "attention": {"current": {"id": "goal:g1"}, "available": [], "guidance": "..."},
        "world": {"tools": [{"id": "draft"}]},
        "behavior_context": {},
        "goal_guidance": "Do something.",
        "emotions": {},
    });
    let tiers = build_packet_tiers(&request, &context);
    let must = tiers["must_respect"]["fields"].as_array().unwrap();
    assert!(must.contains(&json!("attention")), "attention is mandatory: {tiers}");
    assert!(must.contains(&json!("world")) && must.contains(&json!("behavior_context")) && must.contains(&json!("goal_guidance")),
        "world tools promote the behavior fields: {tiers}");
    assert!(!tiers["optional"]["fields"].as_array().unwrap().contains(&json!("goal_guidance")));

    let timer_request = json!({"event": {"id": "idle:1", "kind": "idle", "trigger": "behavior_timer"}});
    let tiers = build_packet_tiers(&timer_request, &context);
    let must = tiers["must_respect"]["fields"].as_array().unwrap();
    assert!(must.contains(&json!("world")), "world is mandatory on timer turns: {tiers}");
}
