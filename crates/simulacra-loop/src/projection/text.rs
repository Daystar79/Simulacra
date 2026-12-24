//! Event text extraction, relationship targets, recent-event compaction, and
//! repetition signals (projection.py text helpers).

use super::MaxNull;
use crate::{get_s, Json};
use lazy_static::lazy_static;
use regex::Regex;
use serde_json::{json, Map};
use std::collections::HashSet;

lazy_static! {
    static ref TUCK_IN: Regex = Regex::new(r"(?i)\btuck(?:s|ed|ing)?\s+(?:(?:me|you|him|her|them)\s+)?in\b").unwrap();
    static ref NONWORD: Regex = Regex::new(r"\W+").unwrap();
    static ref NOTEBOOK: Regex = Regex::new(r"(?i)\b(?:notebook|journal)\b").unwrap();
    static ref STAGE: Regex = Regex::new(r"^\*([^*]+)\*").unwrap();
    static ref VOICE_LABEL: Regex = Regex::new(r"(?i)^(?:her|his|their|my|your) voice (?:is|sounds|stays|comes out)\b").unwrap();
    static ref WORDS: Regex = Regex::new(r"[a-z0-9']+").unwrap();
}

/// Read the utterance from the current transport field or an older alias.
pub fn message_text(event: &Json) -> String {
    for value in [
        get_s(event, "text"),
        get_s(event, "message"),
        event.get("stimulus").and_then(|st| get_s(st, "text")),
        get_s(event, "context"),
    ] {
        if let Some(v) = value {
            if !v.trim().is_empty() {
                return v.to_string();
            }
        }
    }
    String::new()
}

pub fn is_tuck_in(event: &Json) -> bool {
    get_s(event, "kind") == Some("incoming") && TUCK_IN.is_match(&message_text(event))
}

pub fn memory_cue_text(event: &Json, conversation: &Json) -> String {
    [
        message_text(event),
        get_s(event, "context").unwrap_or("").to_string(),
        get_s(event, "topic").unwrap_or("").to_string(),
        get_s(conversation, "open_topic").unwrap_or("").to_string(),
    ]
    .iter()
    .filter(|t| !t.trim().is_empty())
    .cloned()
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase()
}

/// Extract a relationship target from event.relationship_target or stimulus.caller_or_target.
pub fn resolve_relationship_target(event: &Json, stimulus: Option<&Json>) -> Option<String> {
    if let Some(explicit) = get_s(event, "relationship_target") {
        if !explicit.trim().is_empty() {
            return Some(explicit.trim().to_string());
        }
    }
    let stim = stimulus.cloned().or_else(|| event.get("stimulus").cloned()).unwrap_or(Json::Object(Map::new()));
    if let Some(caller) = get_s(&stim, "caller_or_target") {
        let trimmed = caller.trim();
        if !trimmed.is_empty() && trimmed != "caller" {
            return Some(trimmed.to_string());
        }
    }
    None
}

/// Character-boundary clip (Python `text[:limit]`); see [`crate::clip_chars`].
fn clip(text: &str, limit: usize) -> String {
    crate::clip_chars(text, limit)
}

/// An "idle" turn whose behavior choice (or resolution) was `inactive`.
/// Most idle turns are her actually doing something; only an inactive one
/// loses its wording downstream.
pub fn inactive_idle(kind: Option<&str>, behavior: &Json, resolution: &Json) -> bool {
    kind == Some("idle")
        && (get_s(behavior, "choice") == Some("inactive") || get_s(resolution, "status") == Some("inactive"))
}

/// Decision-context projection of the recent ledger; the full ledger stays in SQLite.
pub fn compact_recent_events(events: &[Json], older_limit: Option<usize>) -> Vec<Json> {
    let mut compact = Vec::new();
    let len = events.len();
    for (index, entry) in events.iter().enumerate() {
        let event = entry.get("event").cloned().unwrap_or(Json::Object(Map::new()));
        let decision = entry.get("decision").cloned().unwrap_or(Json::Object(Map::new()));
        let mut item = Map::new();
        item.insert("id".to_string(), event.get("id").cloned().unwrap_or(Json::Null));
        item.insert("kind".to_string(), event.get("kind").cloned().unwrap_or(Json::Null));
        item.insert("at".to_string(), entry.get("at").cloned().unwrap_or(Json::Null));
        item.insert("status".to_string(), entry.get("status").cloned().unwrap_or(Json::Null));
        if let Some(target) = resolve_relationship_target(&event, None) {
            item.insert("relationship_target".to_string(), json!(target));
        }
        if let Some(topic) = get_s(&event, "topic") {
            item.insert("topic".to_string(), json!(topic));
        }
        if let Some(rd) = get_s(&event, "related_delivery_id") {
            item.insert("related_delivery_id".to_string(), json!(rd));
            if let Some(ir) = get_s(&event, "interpersonal_response") {
                item.insert("interpersonal_response".to_string(), json!(ir));
            }
        }
        let limit = if older_limit.is_none() || index == len - 1 { 320 } else { older_limit.unwrap() };
        let utterance = message_text(&event);
        let raw_context = get_s(&event, "context").unwrap_or("").to_string();
        let context = if raw_context.is_empty() { utterance.clone() } else { raw_context };
        if !context.is_empty() {
            item.insert("context".to_string(), json!(clip(&context, limit)));
        }
        if !utterance.is_empty() && utterance != context {
            item.insert("text".to_string(), json!(clip(&utterance, limit)));
        }
        let resolution = entry.get("behavior_resolution").cloned();
        if let Some(res) = &resolution {
            let mut res_map = res.as_object().cloned().unwrap_or_default();
            res_map.remove("next_wake_at");
            item.insert("behavior_resolution".to_string(), Json::Object(res_map));
            if let Some(selected) = decision.get("behavior") {
                let mut beh = Map::new();
                for key in ["choice", "branch", "reason"] {
                    if let Some(v) = selected.get(key) {
                        beh.insert(key.to_string(), v.clone());
                    }
                }
                item.insert("behavior".to_string(), Json::Object(beh));
            }
        }
        let blocked = resolution
            .as_ref()
            .and_then(|r| get_s(r, "status"))
            .map(|st| ["blocked", "unavailable", "pending"].contains(&st))
            .unwrap_or(false);
        // An inactive idle turn hands only its choice and reason onward; its
        // exact quiet sentence stays in the private ledger.
        let quiet = inactive_idle(get_s(&event, "kind"), &decision, resolution.as_ref().unwrap_or(&Json::Null));
        let keys: &[&str] = if blocked || quiet { &["reply"] } else { &["action", "outcome", "reply"] };
        for key in keys {
            if let Some(text) = get_s(&decision, key) {
                if !text.is_empty() {
                    item.insert(key.to_string(), json!(clip(text, limit)));
                }
            }
        }
        if let Some(assessment) = entry.get("assessment").and_then(|a| a.as_object()) {
            for key in ["topic", "forecast", "observed", "next_expectation"] {
                if let Some(v) = assessment.get(key) {
                    item.insert(key.to_string(), v.clone());
                }
            }
        }
        compact.push(Json::Object(item));
    }
    compact
}

/// Describe repeated actions and routine notebook beats on idle turns.
pub fn repeated_action_pattern(events: &[Json], window: usize) -> Json {
    let mut actions: Vec<(String, String, Option<String>)> = Vec::new();
    let start = events.len().saturating_sub(window);
    for entry in &events[start..] {
        let decision = entry.get("decision").cloned().unwrap_or(Json::Null).max_null();
        let action = get_s(&decision, "action").unwrap_or("").to_string();
        let normalized = NONWORD.replace_all(&action.to_lowercase(), " ").trim().to_string();
        if !normalized.is_empty() {
            let choice = get_s(&decision["behavior"].clone().max_null(), "choice").map(|s| s.to_string());
            actions.push((normalized, get_s(&entry["event"].clone().max_null(), "kind").unwrap_or("").to_string(), choice));
        }
    }
    if actions.len() < 2 {
        return json!({"repeated": false, "consecutive_count": 0});
    }
    let pattern_key = |item: &(String, String, Option<String>)| -> String {
        let (action, kind, _choice) = item;
        if kind == "idle" && NOTEBOOK.is_match(action) {
            "idle notebook activity".to_string()
        } else {
            action.clone()
        }
    };
    let latest = pattern_key(actions.last().unwrap());
    let mut count = 1;
    for item in actions[..actions.len() - 1].iter().rev() {
        if pattern_key(item) != latest {
            break;
        }
        count += 1;
    }
    let mut out = Map::new();
    out.insert("repeated".to_string(), json!(count >= 2));
    out.insert("consecutive_count".to_string(), json!(count));
    // An inactive streak's sentence is the echo itself, so the pattern reports
    // the count without handing the wording back.
    if count >= 2 && actions.last().unwrap().2.as_deref() != Some("inactive") {
        out.insert("action".to_string(), json!(latest));
    }
    Json::Object(out)
}

/// Flag consecutive duplicate reply openers/somatic beats or user-echoing.
pub fn repeated_reply_pattern(events: &[Json], window: usize) -> Json {
    let mut replies: Vec<(String, Json)> = Vec::new();
    let start = events.len().saturating_sub(window);
    for entry in &events[start..] {
        let decision = entry.get("decision").cloned().unwrap_or(Json::Null).max_null();
        if let Some(reply) = get_s(&decision, "reply") {
            if !reply.trim().is_empty() {
                replies.push((reply.trim().to_string(), entry.get("event").cloned().unwrap_or(Json::Object(Map::new()))));
            }
        }
    }
    let mut out = Map::new();
    if replies.is_empty() {
        out.insert("repeated_opener".to_string(), json!(false));
        out.insert("consecutive_count".to_string(), json!(0));
        out.insert("echoing_user".to_string(), json!(false));
        return Json::Object(out);
    }
    let opener_key = |text: &str| -> String {
        if let Some(caps) = STAGE.captures(text) {
            return NONWORD.replace_all(&caps[1].to_lowercase(), " ").trim().to_string();
        }
        WORDS
            .find_iter(&text.to_lowercase())
            .take(4)
            .map(|m| m.as_str().to_string())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let openers: Vec<String> = replies.iter().map(|(t, _)| opener_key(t)).collect();
    let mut count = 1;
    if openers.len() >= 2 && !openers.last().unwrap().is_empty() {
        for k in openers[..openers.len() - 1].iter().rev() {
            if *k != *openers.last().unwrap() {
                break;
            }
            count += 1;
        }
    }
    let (latest_reply, latest_event) = replies.last().unwrap();
    // Describing the voice outright ("Her voice is ...") across the last two
    // replies is its own echo pattern (Simulacra cb4e725).
    let repeated_voice_label = replies.len() >= 2 && replies[replies.len() - 2..].iter().all(|(reply, _)| {
        simulacra_voice::stage_spans(reply).iter().any(|(_, _, inner)| VOICE_LABEL.is_match(inner))
    });
    let user_text = message_text(latest_event);
    let user_words: HashSet<String> = WORDS
        .find_iter(&user_text.to_lowercase())
        .map(|m| m.as_str().to_string())
        .filter(|w| w.len() >= 4)
        .collect();
    let reply_head: Vec<String> =
        WORDS.find_iter(&latest_reply.to_lowercase()).take(16).map(|m| m.as_str().to_string()).collect();
    let mut echoing = false;
    if user_words.len() >= 3 && !reply_head.is_empty() {
        let overlap: HashSet<&String> = user_words.iter().filter(|w| reply_head.contains(w)).collect();
        echoing = (overlap.len() as f64 / user_words.len() as f64) >= 0.6;
    }
    lazy_static! {
        static ref VOICE_LABEL: Regex = Regex::new(
            r"(?i)^(?:her|his|their|my|your) voice (?:is|sounds|stays|comes out)\b"
        ).unwrap();
    }
    let repeated_voice_label = replies.len() >= 2 && {
        let last_two: Vec<&String> = replies.iter().rev().take(2).map(|(r, _)| r).collect();
        last_two.iter().all(|reply| {
            simulacra_voice::stage_spans(reply).iter().any(|(_, _, beat)| VOICE_LABEL.is_match(beat))
        })
    };
    out.insert("repeated_opener".to_string(), json!(count >= 2));
    out.insert("consecutive_count".to_string(), json!(if count >= 2 { count } else { 0 }));
    if count >= 2 {
        out.insert("opener".to_string(), json!(openers.last().unwrap()));
    }
    out.insert("echoing_user".to_string(), json!(echoing));
    if repeated_voice_label {
        out.insert("repeated_voice_label".to_string(), json!(true));
    }
    Json::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn message_text_prefers_text_then_aliases() {
        assert_eq!(message_text(&json!({"text": "hi", "message": "m"})), "hi");
        assert_eq!(message_text(&json!({"message": "m"})), "m");
        assert_eq!(message_text(&json!({"stimulus": {"text": "s"}})), "s");
        assert_eq!(message_text(&json!({"context": "c"})), "c");
        assert_eq!(message_text(&json!({"text": "  "})), "");
    }

    #[test]
    fn relationship_target_resolution() {
        assert_eq!(resolve_relationship_target(&json!({"relationship_target": " bob "}), None), Some("bob".to_string()));
        assert_eq!(resolve_relationship_target(&json!({"stimulus": {"caller_or_target": "alice"}}), None), Some("alice".to_string()));
        assert_eq!(resolve_relationship_target(&json!({"stimulus": {"caller_or_target": "caller"}}), None), None);
        assert_eq!(
            resolve_relationship_target(&json!({"stimulus": {"caller_or_target": "ignored"}}), Some(&json!({"caller_or_target": "stim"}))),
            Some("stim".to_string())
        );
    }

    #[test]
    fn tuck_in_detection() {
        assert!(is_tuck_in(&json!({"kind": "incoming", "text": "tuck me in"})));
        assert!(!is_tuck_in(&json!({"kind": "idle", "text": "tuck me in"})));
        assert!(!is_tuck_in(&json!({"kind": "incoming", "text": "hello"})));
    }

    #[test]
    fn compact_recent_events_caps_older_entries() {
        let events = vec![
            json!({"event": {"id": "e1", "kind": "incoming", "context": "x".repeat(500)}, "decision": {"reply": "r".repeat(500)}, "at": "t1", "status": "resolved"}),
            json!({"event": {"id": "e2", "kind": "idle", "context": "short"}, "decision": {"action": "waited"}, "at": "t2", "status": "resolved"}),
        ];
        let compact = compact_recent_events(&events, Some(50));
        assert_eq!(compact[0]["context"].as_str().unwrap().len(), 50);
        assert_eq!(compact[0]["reply"].as_str().unwrap().len(), 50);
        assert_eq!(compact[1]["context"].as_str().unwrap().len(), 5);
    }

    #[test]
    fn repeated_patterns() {
        let events = vec![
            json!({"event": {"kind": "idle"}, "decision": {"action": "Writes in the notebook."}}),
            json!({"event": {"kind": "idle"}, "decision": {"action": "writes in the notebook!"}}),
        ];
        let pattern = repeated_action_pattern(&events, 5);
        assert_eq!(pattern["repeated"], json!(true));
        assert_eq!(pattern["action"], json!("idle notebook activity"));
        let replies = vec![
            json!({"event": {"kind": "incoming", "text": "the weather is nice today friend"}, "decision": {"reply": "*smiles* the weather is nice today friend"}}),
            json!({"event": {"kind": "incoming", "text": "the weather is nice today friend"}, "decision": {"reply": "*nods* the weather is nice today friend indeed"}}),
        ];
        let pattern = repeated_reply_pattern(&replies, 5);
        assert_eq!(pattern["repeated_opener"], json!(false)); // "smiles" vs "nods" differ
        assert_eq!(pattern["echoing_user"], json!(true));
    }

    #[test]
    fn repeated_voice_label_detected_with_different_actions() {
        let replies = vec![
            json!({"event": {"kind": "incoming"}, "decision": {"reply": "*She sets the mug down.*\n*Her voice is soft.*\n\nCome sit."}}),
            json!({"event": {"kind": "incoming"}, "decision": {"reply": "*She stretches out her hand.*\n*Her voice sounds tired.*\n\nI missed you."}}),
        ];
        let pattern = repeated_reply_pattern(&replies, 5);
        assert_eq!(pattern["repeated_opener"], json!(false));
        assert_eq!(pattern["repeated_voice_label"], json!(true));
        // A single labeled reply, or labels on only one of the last two, is not a pattern.
        let single = vec![replies[0].clone()];
        assert!(repeated_reply_pattern(&single, 5).get("repeated_voice_label").is_none());
        let mixed = vec![
            json!({"event": {"kind": "incoming"}, "decision": {"reply": "*She shrugs.*\n\nCome sit."}}),
            replies[1].clone(),
        ];
        assert!(repeated_reply_pattern(&mixed, 5).get("repeated_voice_label").is_none());
    }

    #[test]
    fn clip_handles_multibyte_on_boundary() {
        // Emoji occupies bytes 10-13; the old `text[..10]` panicked.
        let text = format!("{}{}zz", "a".repeat(9), "🙂");
        assert_eq!(clip(&text, 10), format!("{}🙂", "a".repeat(9)));
        assert_eq!(clip(&text, 100), text);
    }
}
