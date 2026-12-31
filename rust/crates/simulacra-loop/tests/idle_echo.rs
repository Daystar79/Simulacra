//! An inactive idle turn's wording must not echo into the next turn's packet
//! (port of Simulacra@e75ecf5 tests/test_idle_recent_echo.py plus the
//! Autonomous Actions naming and packet-tier changes from the same update).

use serde_json::json;
use simulacra_loop::projection::plain::plain_recent;
use simulacra_loop::projection::text::{compact_recent_events, repeated_action_pattern};
use simulacra_loop::projection::{build_packet_tiers, decision_context};

const CANNED: &str = "She stays quiet in her own room and lets the moment pass without manufacturing work.";

fn entry(kind: &str, action: &str) -> serde_json::Value {
    json!({
        "event": {"id": format!("{kind}:1"), "kind": kind},
        "decision": {"action": action, "outcome": "Nothing changed.", "behavior": {"choice": "inactive"}},
        "behavior_resolution": {"status": "inactive"},
        "status": "resolved",
        "at": "2026-12-21T22:00:00+00:00",
    })
}

#[test]
fn compact_recent_drops_inactive_idle_action_and_outcome() {
    let compact = compact_recent_events(&[entry("idle", CANNED)], None);
    assert!(!compact[0].as_object().unwrap().contains_key("action"));
    assert!(!compact[0].as_object().unwrap().contains_key("outcome"));
    assert_eq!(compact[0]["behavior"]["choice"], json!("inactive"));
}

#[test]
fn compact_recent_keeps_conversation_action() {
    let compact = compact_recent_events(&[entry("incoming", "She laughs.")], None);
    assert_eq!(compact[0]["action"], json!("She laughs."));
}

#[test]
fn compact_recent_keeps_an_active_idle_action() {
    let mut active = entry("idle", "She settles in with Montaigne where she left him.");
    active["decision"]["behavior"] = json!({"choice": "select", "branch": "read"});
    active["behavior_resolution"]["status"] = json!("completed");
    let compact = compact_recent_events(&[active], None);
    assert_eq!(compact[0]["action"], json!("She settles in with Montaigne where she left him."));
    assert_eq!(compact[0]["outcome"], json!("Nothing changed."));
}

#[test]
fn plain_recent_keeps_an_active_idle_action() {
    let plain = plain_recent(&[json!({
        "kind": "idle",
        "action": "She settles in with Montaigne.",
        "behavior": {"choice": "select", "branch": "read"},
    })]);
    assert_eq!(plain[0]["action"], json!("She settles in with Montaigne."));
}

#[test]
fn plain_recent_strips_inactive_idle_wording_but_keeps_the_choice() {
    let plain = plain_recent(&[json!({
        "kind": "idle",
        "action": CANNED,
        "outcome": "Nothing changed.",
        "behavior": {"choice": "inactive"},
    })]);
    assert!(!plain[0].as_object().unwrap().contains_key("action"));
    assert!(!plain[0].as_object().unwrap().contains_key("outcome"));
    assert_eq!(plain[0]["what_you_chose"], json!("You chose to do nothing with that moment."));
}

#[test]
fn plain_recent_keeps_conversation_wording() {
    let plain = plain_recent(&[json!({"kind": "incoming", "action": "She laughs."})]);
    assert_eq!(plain[0]["action"], json!("She laughs."));
}

#[test]
fn repeated_action_pattern_withholds_wording_for_an_inactive_streak() {
    let events = vec![
        json!({"event": {"kind": "idle"}, "decision": {"action": CANNED, "behavior": {"choice": "inactive"}}}),
        json!({"event": {"kind": "idle"}, "decision": {"action": CANNED, "behavior": {"choice": "inactive"}}}),
    ];
    let pattern = repeated_action_pattern(&events, 5);
    assert_eq!(pattern["repeated"], json!(true));
    assert_eq!(pattern["consecutive_count"], json!(2));
    assert!(!pattern.as_object().unwrap().contains_key("action"), "inactive streak keeps the count but not the wording: {pattern}");

    let active = vec![
        json!({"event": {"kind": "idle"}, "decision": {"action": "She reads Montaigne.", "behavior": {"choice": "select", "branch": "read"}}}),
        json!({"event": {"kind": "idle"}, "decision": {"action": "She reads Montaigne.", "behavior": {"choice": "select", "branch": "read"}}}),
    ];
    let pattern = repeated_action_pattern(&active, 5);
    assert_eq!(pattern["repeated"], json!(true));
    assert!(pattern.as_object().unwrap().contains_key("action"), "an active streak keeps its name: {pattern}");
}

#[test]
fn behavior_timer_turn_promotes_behavior_context_and_goal_guidance_to_must_respect() {
    let request = json!({"event": {"id": "idle:1", "kind": "idle", "trigger": "behavior_timer"}});
    let context = json!({
        "identity_anchor": {"name": "Ava"},
        "event": {"id": "idle:1"},
        "body": {},
        "emotions": {"calm": 40},
        "behavior_context": {"capabilities": []},
        "goal_guidance": "For Autonomous Actions, consider current needs.",
        "reply_guidance": "Speak plainly.",
    });
    let tiers = build_packet_tiers(&request, &context);
    let must = tiers["must_respect"]["fields"].as_array().unwrap();
    assert!(must.contains(&json!("behavior_context")), "behavior_context is mandatory on a timer turn: {tiers}");
    assert!(must.contains(&json!("goal_guidance")), "goal_guidance is mandatory on a timer turn: {tiers}");
    let optional = tiers["optional"]["fields"].as_array().unwrap();
    assert!(!optional.contains(&json!("goal_guidance")), "promoted fields leave the optional tier: {tiers}");
    assert!(optional.contains(&json!("emotions")) && optional.contains(&json!("reply_guidance")));

    let plain_request = json!({"event": {"id": "in:1", "kind": "incoming"}});
    let tiers = build_packet_tiers(&plain_request, &context);
    let must = tiers["must_respect"]["fields"].as_array().unwrap();
    assert!(!must.contains(&json!("behavior_context")) && !must.contains(&json!("goal_guidance")));
    let optional = tiers["optional"]["fields"].as_array().unwrap();
    assert!(optional.contains(&json!("goal_guidance")));
}

fn timer_request(recent: serde_json::Value, residue: serde_json::Value) -> serde_json::Value {
    json!({
        "tick": {
            "psychosomatic_snapshot": {
                "autonomic_state": {"activity": "awake"},
                "affective_state": {"emotions": {"calm": 40}},
            },
            "golem_meta": {"emitted_cues": []},
        },
        "event": {"id": "idle:2", "kind": "idle", "trigger": "behavior_timer"},
        "at": "2026-12-21T23:00:00+00:00",
        "character_id": "ava",
        "identity_anchor": {"name": "Ava"},
        "recent": recent,
        "decision_residue": residue,
    })
}

#[test]
fn decision_context_strips_residue_of_an_inactive_idle_turn() {
    let recent = vec![entry("idle", CANNED)];
    let mut with_residue = timer_request(serde_json::Value::Array(recent.clone()), json!({"event_id": "idle:1", "chosen": "did nothing"}));
    let context = decision_context(&with_residue);
    assert!(!context.as_object().unwrap().contains_key("decision_residue"),
        "inactive idle residue never reaches the packet: {context}");

    let mut active = entry("idle", "She reads Montaigne.");
    active["event"]["id"] = json!("idle:1");
    active["decision"]["behavior"] = json!({"choice": "select", "branch": "read"});
    active["behavior_resolution"]["status"] = json!("completed");
    with_residue["recent"] = json!(active);
    let context = decision_context(&with_residue);
    assert!(context.as_object().unwrap().contains_key("decision_residue"),
        "an active turn's residue still surfaces: {context}");
}

#[test]
fn timer_guidance_uses_own_time_naming() {
    let request = timer_request(json!([]), serde_json::Value::Null);
    let context = decision_context(&request);
    let guidance = context["goal_guidance"].as_str().unwrap();
    assert!(guidance.contains("In your own time, consider current needs"), "guidance opens with own-time framing: {guidance}");
    assert!(guidance.contains("If you choose to do nothing, return behavior.choice=inactive. A body check alone is incomplete."),
        "guidance states the inactive rule and the body-check rule: {guidance}");
    assert!(!guidance.contains("choose inactive. Consider listed interests"),
        "the old select-list wording is gone: {guidance}");
}
