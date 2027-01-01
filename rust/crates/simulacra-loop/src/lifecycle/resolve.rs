//! Turn resolution: validate a host decision against the pending request,
//! apply activity/behavior/body effects, record memories and observations,
//! and mark the event resolved (port of `lifecycle.resolve`).

use super::core::{
    apply_appraisal, copied_card_field, enqueue, record_body_check_stats, record_need_deferrals,
    record_voice_drift_stats, render_presentation, require_consistent_reply, states_sleep_onset,
    stabilize_incomplete_stimulus, validated_body_check, BODY_STIMULUS_FIELDS, PRESSING_NEED_BANDS,
};
use crate::activities::{active_activity, apply_activity_decision};
use crate::cache::{cached_identity, load_cached_character, runtime_config};
use crate::db::{completed_event, ensure_activity_schema};
use crate::projection::{is_tuck_in, resolve_relationship_target};
use simulacra_memory::learning::{ensure_episode_index, index_episode};
use crate::topic_key;
use simulacra_memory::golem_memory::cue_keys;
use simulacra_memory::recall::{self, physical_intensity};
use simulacra_memory::residue;
use simulacra_goals::goal_evolution as goals;
use crate::{arr, b, get_f, get_s, i, s, Json, LoopError, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

/// Python truthiness for the private-report check.
fn is_falsy(v: &Json) -> bool {
    match v {
        Json::Null => true,
        Json::Bool(b) => !b,
        Json::Number(n) => n.as_f64().map(|f| f == 0.0).unwrap_or(false),
        Json::String(s) => s.is_empty(),
        Json::Array(a) => a.is_empty(),
        Json::Object(o) => o.is_empty(),
    }
}

fn body_field_set() -> HashSet<&'static str> {
    BODY_STIMULUS_FIELDS.into_iter().collect()
}

fn keys_of(v: &Json) -> HashSet<String> {
    v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

/// Canonical ledger name for a need named in a deferral. The model packet
/// presents `sleep` (the name a person uses and the one resolve accepts);
/// the ledger and thresholds use `sleep_debt`. Both spellings are accepted.
fn canonical_need(name: &str) -> Option<&'static str> {
    match name.trim() {
        "sleep" | "sleep_debt" => Some("sleep_debt"),
        "hunger" => Some("hunger"),
        "fatigue" => Some("fatigue"),
        _ => None,
    }
}

/// The need names as the model sees them in the packet, in plain terms.
fn plain_need_name(need: &str) -> &str {
    if need == "sleep_debt" { "sleep" } else { need }
}

/// True when the value is a present, nonempty JSON object.
fn nonempty_object(v: &Json) -> bool {
    v.as_object().map(|o| !o.is_empty()).unwrap_or(false)
}

const OBJECT_KEYS: &[&str] = &[
    "presentation", "plans", "activity", "learning", "remember", "experience",
    "appraisal", "stimulus", "need_deferral", "dream", "notebook",
    "goal_events", "motivation_events", "behavior",
];

const TEXT_KEYS: &[&str] = &["reply", "action", "outcome", "focus", "dialect", "character_id"];

/// Top-level keys of the decision contract (`lifecycle.KNOWN_DECISION_KEYS`).
/// Anything else is a misfiled channel and is rejected by name so a host can
/// tell it apart from a filed one.
const KNOWN_DECISION_KEYS: &[&str] = &[
    "id", "character_id", "presentation", "reply", "action", "outcome", "focus",
    "plans", "activity", "learning", "remember", "experience", "appraisal",
    "stimulus", "body_check", "need_deferral", "dream", "notebook",
    "goal_events", "motivation_events", "dialect", "behavior",
];

/// Turn-specific JSON Schema for the resolve() decision, derived from the
/// resolver rules (port of `lifecycle.turn_schema`).
pub fn turn_schema(request: &Json) -> Json {
    let event = request.get("event").cloned().unwrap_or(Json::Null);
    let trigger = get_s(&event, "trigger");
    let kind = get_s(&event, "kind")
        .map(|k| k.to_string())
        .or_else(|| if event.get("text").is_some() { Some("incoming".to_string()) } else { None });

    let mut properties = Map::new();
    properties.insert("id".to_string(), json!({"type": "string", "const": event.get("id").cloned().unwrap_or(Json::Null)}));
    properties.insert(
        "body_check".to_string(),
        json!({
            "type": "object", "required": ["ate", "slept", "sensation", "peaked"],
            "properties": {
                "ate": {"type": "boolean"},
                "slept": {"type": "boolean"},
                "sensation": {"enum": ["none", "felt"]},
                "peaked": {"type": "boolean"},
            },
        }),
    );
    for key in OBJECT_KEYS {
        properties.insert(key.to_string(), json!({"type": "object"}));
    }
    for key in TEXT_KEYS {
        properties.insert(key.to_string(), json!({"type": "string"}));
    }
    let mut presentation_props = Map::new();
    presentation_props.insert("does".to_string(), json!({"type": "string"}));
    presentation_props.insert("emotion".to_string(), json!({"type": "string"}));
    presentation_props.insert("tell".to_string(), json!({"type": "string"}));
    presentation_props.insert("says".to_string(), json!({"type": "string"}));
    properties.insert(
        "presentation".to_string(),
        json!({"type": "object", "properties": presentation_props}),
    );

    let mut schema = json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Simulacra resolve() decision",
        "type": "object",
        "required": ["id", "body_check"],
        "additionalProperties": false,
        "properties": properties,
    });

    if trigger == Some("behavior_timer") {
        if let Some(props) = schema["properties"]["presentation"]["properties"].as_object_mut() {
            props.remove("says");
        }
        let report_keys = [
            "activity", "plans", "experience", "appraisal", "need_deferral", "dream",
            "notebook", "remember", "learning", "goal_events", "motivation_events", "focus",
        ];
        let mut any_of = vec![json!({"required": ["behavior"]})];
        for key in &report_keys {
            any_of.push(json!({"required": [key]}));
        }
        schema["anyOf"] = Json::Array(any_of);

        let pressing: Vec<String> = arr(request.get("pressing_needs").unwrap_or(&Json::Null))
            .iter()
            .filter_map(|item| get_s(item, "need"))
            .filter(|n| PRESSING_NEED_BANDS.iter().any(|(band, _, _)| band == n))
            .map(|n| n.to_string())
            .collect();
        if !pressing.is_empty() {
            let pressing_json: Vec<Json> = pressing.iter().map(|n| json!(n)).collect();
            let deferral_entry = json!({
                "type": "object", "required": ["need", "reason"],
                "properties": {
                    "need": {"enum": pressing_json},
                    "reason": {"type": "string", "minLength": 1},
                },
            });
            schema["properties"]["need_deferral"] = json!({
                "oneOf": [
                    deferral_entry,
                    {
                        "type": "array", "minItems": 1,
                        "items": deferral_entry,
                    },
                ],
            });
        }
    }

    if kind.as_deref() == Some("incoming") {
        schema["anyOf"] = json!([
            {"required": ["presentation"]},
            {"required": ["behavior"]},
            {"required": ["activity"]},
            {"required": ["experience"]},
        ]);
    }

    if let Some(activity_due) = event.get("activity_due") {
        schema["properties"]["activity"] = json!({
            "type": "object", "required": ["op", "id"],
            "properties": {
                "op": {"enum": ["complete", "interrupt", "extend", "resume"]},
                "id": {"type": "string", "const": activity_due},
            },
        });
    }

    schema
}

/// Resolve one pending event with the host's decision.
pub fn resolve(conn: &Connection, decision: &Json, history: &Json, now: DateTime<Utc>) -> Result<Json> {
    let mut config = runtime_config(conn, None)?;
    let owner = get_s(&config, "character_id").map(|s| s.to_string());
    if let Some(owner) = &owner {
        if decision.get("character_id").and_then(s) != Some(owner.as_str()) {
            return Err(LoopError::invalid("Decision must include the pending character_id"));
        }
    } else if decision.get("character_id").is_some() {
        if decision.get("character_id").and_then(s) != cached_identity(conn).as_deref() {
            return Err(LoopError::invalid("Decision belongs to a different character"));
        }
    }
    let event_id = match get_s(decision, "id") {
        Some(id) => id.to_string(),
        None => return Err(LoopError::invalid("Decision requires an event id")),
    };
    let mut decision_owned = decision.clone();
    if let Some(presentation) = decision_owned.get("presentation").cloned() {
        let rendered = render_presentation(&presentation)?;
        if decision_owned.get("reply").is_some() {
            return Err(LoopError::invalid("Return presentation or legacy reply, not both"));
        }
        // An empty presentation renders no reply at all (Simulacra e29e2b7).
        if !rendered.is_empty() {
            decision_owned.as_object_mut().unwrap().insert("reply".to_string(), json!(rendered));
        }
    }
    for key in ["action", "outcome"] {
        if let Some(v) = decision_owned.get(key) {
            if !v.is_string() {
                return Err(LoopError::invalid("Decision action and outcome must be text"));
            }
        }
    }
    if let Some(focus) = decision_owned.get("focus") {
        if !focus.is_null() && !focus.is_string() {
            return Err(LoopError::invalid("Supply one focus ID or null"));
        }
    }
    let blank_reply = match decision_owned.get("reply") {
        Some(reply) => {
            if !reply.is_string() {
                return Err(LoopError::invalid("Character reply must be text"));
            }
            reply.as_str().map(|r| r.trim().is_empty()).unwrap_or(false)
        }
        None => false,
    };
    if blank_reply {
        decision_owned.as_object_mut().unwrap().remove("reply");
    }
    let decision = &decision_owned;
    let plans_val = decision.get("plans").cloned().unwrap_or(Json::Array(vec![]));
    if !plans_val.is_array() || arr(&plans_val).iter().any(|p| !p.is_object()) {
        return Err(LoopError::invalid("Decision plans must be an array of event objects"));
    }
    if let Some(activity) = decision.get("activity") {
        if !activity.is_object() {
            return Err(LoopError::invalid("Decision activity must be an object"));
        }
    }
    let mut learning: Option<Json> = None;
    if let Some(learn) = decision.get("learning") {
        if !learn.is_object() {
            return Err(LoopError::invalid("Decision learning must be an object"));
        }
        topic_key(learn.get("topic").unwrap_or(&Json::Null))?;
        match learn.get("observation") {
            Some(obs) if matches!(s(obs), Some(t) if !t.trim().is_empty()) => {}
            _ => return Err(LoopError::invalid("Decision learning requires an observation")),
        }
        let sources = learn.get("sources").cloned().unwrap_or(Json::Array(vec![]));
        if !sources.is_array() || arr(&sources).iter().any(|x| !x.is_string()) {
            return Err(LoopError::invalid("Learning sources must be an array of text references"));
        }
        learning = Some(learn.clone());
    }
    let mut remember_entries: Vec<Json> = Vec::new();
    if let Some(raw_rem) = decision.get("remember") {
        let raw_list: Vec<Json> = if raw_rem.is_object() {
            vec![raw_rem.clone()]
        } else if raw_rem.is_array() && arr(raw_rem).iter().all(|x| x.is_object()) {
            arr(raw_rem).to_vec()
        } else {
            return Err(LoopError::invalid("Decision remember must be a memory object or list of memory objects"));
        };
        for (idx, item) in raw_list.iter().enumerate() {
            let fallback_id = if raw_list.len() == 1 {
                format!("mem:{event_id}")
            } else {
                format!("mem:{event_id}:{}", idx + 1)
            };
            let mem_id = match item.get("id") {
                None | Some(Value::Null) => fallback_id,
                Some(Value::String(st)) if st.is_empty() => fallback_id,
                Some(Value::String(st)) => st.clone(),
                Some(_) => return Err(LoopError::invalid("Remembered memory id must be nonempty text")),
            };
            if mem_id.trim().is_empty() {
                return Err(LoopError::invalid("Remembered memory id must be nonempty text"));
            }
            if mem_id.trim().starts_with("dream:") {
                return Err(LoopError::invalid("The dream: memory ID prefix is reserved for waking recall"));
            }
            let kind = match item.get("kind") {
                Some(v) if v.is_string() => s(v).unwrap_or("").trim().to_string(),
                _ => String::new(),
            };
            let kind = if item.get("kind").is_none() { "detailed".to_string() } else { kind };
            if !["detailed", "footnote", "dream"].contains(&kind.as_str()) {
                return Err(LoopError::invalid("Remembered memory kind must be detailed, footnote, or dream"));
            }
            let summary = match item.get("summary") {
                Some(v) if matches!(s(v), Some(t) if !t.trim().is_empty()) => s(v).unwrap().trim().to_string(),
                _ => return Err(LoopError::invalid("Remembered memory requires a nonempty summary")),
            };
            let reason = match item.get("reason") {
                None | Some(Value::Null) => "Saved during turn".to_string(),
                Some(Value::String(st)) if st.is_empty() => "Saved during turn".to_string(),
                Some(Value::String(st)) if !st.trim().is_empty() => st.trim().to_string(),
                _ => return Err(LoopError::invalid("Remembered memory reason must be nonempty text")),
            };
            let mut cues: Vec<String> = cue_keys(item.get("cues").unwrap_or(&Json::Null))?.into_iter().collect();
            cues.sort();
            if cues.is_empty() {
                return Err(LoopError::invalid("Remembered memory requires at least one recall cue"));
            }
            let mut entry = Json::Object(recall::retention_fields(item)?);
            let entry_obj = entry.as_object_mut().unwrap();
            entry_obj.insert("id".to_string(), json!(mem_id.trim()));
            entry_obj.insert("kind".to_string(), json!(kind));
            entry_obj.insert("summary".to_string(), json!(summary));
            entry_obj.insert("reason".to_string(), json!(reason));
            entry_obj.insert("cues".to_string(), json!(cues));
            remember_entries.push(entry);
        }
    }
    let row = conn
        .query_row(
            "SELECT status, decision, request FROM events WHERE id = ?",
            params![&event_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?)),
        )
        .optional()?;
    if let Some((status, saved_decision, _)) = &row {
        if status == "resolved" {
            let mut accepted: Json = serde_json::from_str(saved_decision.as_deref().unwrap_or("null"))?;
            // A blank stored reply is not part of the decision identity (e29e2b7).
            if accepted.get("reply").and_then(|r| r.as_str()).map(|r| r.trim().is_empty()).unwrap_or(false) {
                accepted.as_object_mut().unwrap().remove("reply");
            }
            if let Some(owner) = &owner {
                accepted
                    .as_object_mut()
                    .unwrap()
                    .entry("character_id".to_string())
                    .or_insert(json!(owner));
            }
            if accepted == *decision {
                let mut out = json!({"id": event_id, "resolved": false});
                if let Some(receipt) = completed_event(conn, &event_id)? {
                    if let Some(next) = receipt.get("next_wake_at") {
                        out.as_object_mut().unwrap().insert("next_wake_at".to_string(), next.clone());
                    }
                }
                return Ok(out);
            }
        }
    }
    if !matches!(&row, Some((status, _, Some(_))) if status == "pending") {
        return Err(LoopError::invalid("Decision must refer to the pending event"));
    }
    let request_str = row.as_ref().unwrap().2.clone().unwrap();
    let mut request: Json = serde_json::from_str(&request_str)?;

    let fields = body_field_set();
    let mut misplaced: HashSet<String> = keys_of(decision).into_iter().filter(|k| fields.contains(k.as_str())).collect();
    if let Some(top) = decision.get("stimulus") {
        if top.is_object() {
            for k in keys_of(top) {
                if fields.contains(k.as_str()) || k == "activity" {
                    misplaced.insert(k);
                }
            }
        }
    }
    if let Some(exp) = decision.get("experience") {
        if exp.is_object() {
            for k in keys_of(exp) {
                if (fields.contains(k.as_str()) && k != "food_intake") || k == "activity" {
                    misplaced.insert(k);
                }
            }
        }
    }
    if !misplaced.is_empty() {
        let mut paths: Vec<String> = misplaced.into_iter().collect();
        paths.sort();
        let paths = paths.iter().map(|k| format!("experience.stimulus.{k}")).collect::<Vec<_>>().join(", ");
        return Err(LoopError::invalid(format!("Move misplaced stimulus fields to {paths}")));
    }
    let unknown_keys: Vec<&str> = decision
        .as_object()
        .map(|o| {
            let mut keys: Vec<&str> = o.keys().map(String::as_str).filter(|k| !KNOWN_DECISION_KEYS.contains(k)).collect();
            keys.sort_unstable();
            keys
        })
        .unwrap_or_default();
    if !unknown_keys.is_empty() {
        return Err(LoopError::invalid(format!(
            "Unknown top-level decision key(s): {}. Use the contract channels (e.g. experience.relationship_change, goal_events, experience.stimulus.*) instead of misfiled top-level names.",
            unknown_keys.join(", ")
        )));
    }

    let choice = crate::behavior::validate_choice(decision, &request)?;
    let pursuit = crate::initiative::selected(&request, choice.as_ref(), decision)?;
    if get_s(&request["event"], "trigger") == Some("behavior_timer") && choice.is_none() {
        let has_report = ["action", "outcome"]
            .iter()
            .any(|key| get_s(decision, key).map(|t| !t.trim().is_empty()).unwrap_or(false))
            || [
                "activity", "plans", "experience", "appraisal", "need_deferral", "dream", "notebook",
                "remember", "learning", "goal_events", "motivation_events",
            ]
            .iter()
            .any(|key| decision.get(key).map(|v| !is_falsy(v)).unwrap_or(false));
        if !has_report && !decision.as_object().map(|o| o.contains_key("focus")).unwrap_or(false) {
            return Err(LoopError::invalid(
                "An autonomous turn needs behavior.choice or a private report of what happened. \
                 Use behavior.choice=inactive if the character chose to do nothing.",
            ));
        }
    }
    let mut resolution: Option<Json> = None;
    if let Some(choice) = &choice {
        let speaker = resolve_relationship_target(&request["event"], None);
        let mut res = crate::world::select(&config, &request, decision)?
            .unwrap_or(crate::behavior::record_choice(conn, &config, &request, choice, speaker.as_deref(), now)?);
        if let Some(pursuit) = &pursuit {
            if let Some(res_obj) = res.as_object_mut() {
                res_obj.insert("initiative".to_string(), pursuit.clone());
            }
        }
        request.as_object_mut().unwrap().insert("behavior_resolution".to_string(), res.clone());
        resolution = Some(res);
    }
    let original_decision = decision.clone();
    let mut decision = decision.clone();
    let mut raw_experience = decision.get("experience").cloned().unwrap_or(Json::Object(Map::new()));
    let mut remember_entries = remember_entries;
    let mut learning = learning;
    if let Some(res) = &resolution {
        if get_s(res, "status") == Some("blocked") || get_s(res, "status") == Some("unavailable") {
            let status = get_s(res, "status").unwrap_or("").to_string();
            let choice_id = choice.as_ref().and_then(|c| get_s(c, "id").map(|s| s.to_string())).unwrap_or_default();
            let _ = residue::record_rejection(
                conn, Some(&event_id), "behavior_gate", &status,
                &format!("choice={choice_id}"), &crate::py_isoformat(chrono::Utc::now()),
            );
            // Keep the attempted choice in the ledger. Its claimed consequences
            // cannot change the body or persist as accomplished work.
            let stripped: Map<String, Json> = decision
                .as_object()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|(k, _)| {
                    !["action", "outcome", "activity", "experience", "appraisal", "goal_events", "motivation_events", "learning", "remember", "dream", "notebook", "reply", "presentation"]
                        .contains(&k.as_str())
                })
                .collect();
            decision = Json::Object(stripped);
            decision.as_object_mut().unwrap().insert(
                "body_check".to_string(),
                json!({"ate": false, "slept": false, "sensation": "none",
                    "peaked": request.pointer("/tick/psychosomatic_snapshot/autonomic_state/orgasm").map(|v| !is_falsy(v)).unwrap_or(false)}),
            );
            raw_experience = Json::Object(Map::new());
            remember_entries = Vec::new();
            learning = None;
        }
    }
    if get_s(&request["event"], "trigger") == Some("behavior_timer") && decision.get("reply").is_some() {
        return Err(LoopError::invalid("Use behavior contact to send an autonomous message"));
    }
    let mut draft_reply: Option<String> = get_s(&decision, "reply").map(|s| s.to_string());
    if let Some(res) = &resolution {
        if get_s(res, "status") == Some("pending") {
            draft_reply = get_s(&choice.clone().unwrap_or(Json::Null), "message").map(|s| s.to_string());
            let contact_stimulus = if raw_experience.is_object() {
                raw_experience.get("stimulus").cloned().unwrap_or(Json::Object(Map::new()))
            } else {
                Json::Null
            };
            let decision_keys = keys_of(&decision);
            let bad = ["action", "activity", "outcome"].iter().any(|k| decision_keys.contains(*k))
                || !raw_experience.is_object()
                || keys_of(&raw_experience).iter().any(|k| !["appraisal", "stimulus"].contains(&k.as_str()))
                || !contact_stimulus.is_object()
                || keys_of(&contact_stimulus).iter().any(|k| k != "emotions");
            if bad {
                return Err(LoopError::invalid("Resolve the contact outcome after the host reports delivery or a response"));
            }
        }
    }
    let mut card: Option<Json> = None;
    if draft_reply.is_some() || decision.get("dialect").is_some() {
        let (_, c, _) = load_cached_character(&config, Some(conn))?;
        card = Some(c);
    }
    if let Some(reply) = &draft_reply {
        if let Some(field) = copied_card_field(card.as_ref().unwrap_or(&Json::Null), reply)? {
            return Err(LoopError::invalid(format!(
                "Draft reply copies card field {field}. Render this beat in the character's own words."
            )));
        }
    }
    let mut result = json!({"id": event_id, "resolved": true});
    let mut activity_transition: Option<Json> = None;
    let mut activity: Option<Json> = decision.get("activity").cloned();
    let mut due_sleep = false;
    if let Some(due_event) = get_s(&request["event"], "activity_due") {
        let due = conn
            .query_row(
                "SELECT id, state FROM activities WHERE due_event_id=? AND status='due'",
                params![due_event],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((due_id, due_state)) = due {
            due_sleep = due_state == "sleeping";
            if activity.as_ref().map(|a| !nonempty_object(a)).unwrap_or(true) && due_sleep {
                activity = Some(json!({"op": "complete", "id": due_id}));
            }
            let ok = match &activity {
                Some(a) if nonempty_object(a) => {
                    get_s(a, "id") == Some(due_id.as_str())
                        && ["complete", "extend", "interrupt"].contains(&get_s(a, "op").unwrap_or(""))
                }
                _ => false,
            };
            if !ok {
                return Err(LoopError::invalid("A due activity decision must complete, extend, or interrupt that activity"));
            }
        }
    }
    let observed_activity = request.pointer("/event/stimulus/activity").and_then(s).map(|s| s.to_string());
    if activity.as_ref().map(|a| !nonempty_object(a)).unwrap_or(true)
        && matches!(observed_activity.as_deref(), Some("awake") | Some("resting"))
    {
        let sleep = active_activity(conn)?;
        if let Some(sleep) = sleep {
            if get_s(&sleep, "state") == Some("sleeping") {
                activity = Some(json!({"op": "interrupt", "id": get_s(&sleep, "id").unwrap_or(""), "state": observed_activity.as_deref().unwrap_or("")}));
            }
        }
    }
    if let Some(act) = &activity {
        if nonempty_object(act) {
            let mut act = act.clone();
            if get_s(&act, "op") == Some("start") {
                if let Some(action) = get_s(&decision, "action").filter(|a| !a.is_empty()) {
                    if act.get("data").map(|d| d.is_object()).unwrap_or(true) {
                        let mut data = act.get("data").cloned().unwrap_or(Json::Object(Map::new()));
                        let mut data_obj = Map::new();
                        data_obj.insert("action".to_string(), json!(action));
                        if let Some(existing) = data.as_object() {
                            for (k, v) in existing {
                                data_obj.insert(k.clone(), v.clone());
                            }
                        }
                        data = Json::Object(data_obj);
                        act.as_object_mut().unwrap().insert("data".to_string(), data);
                    }
                }
            }
            // A reading start must resolve to a shelf book; otherwise no passage
            // could ever be served and the host would never learn why.
            if get_s(&act, "op") == Some("start")
                && get_s(&act, "kind") == Some("reading")
                && config.pointer("/reading/books").and_then(|b| b.as_object()).map(|b| !b.is_empty()).unwrap_or(false)
                && crate::reading::book_for_activity(&config, Some(&act)).is_none()
            {
                return Err(LoopError::invalid(
                    "Reading activity data.book must name a book on the reading shelf (by id or title); the shelf has no such book, so no passage could ever be served",
                ));
            }
            activity_transition = Some(apply_activity_decision(conn, &act, &event_id, get_s(&request, "at").unwrap_or(""))?);
            if request.get("initiative_result").is_some()
                && get_s(&request["event"], "activity_due").is_some()
                && matches!(activity_transition.as_ref().and_then(|t| get_s(t, "op")), Some("complete") | Some("interrupt"))
            {
                request
                    .as_object_mut()
                    .unwrap()
                    .insert("initiative_result_confirmed".to_string(), json!(true));
            }
        }
    }
    if request.get("initiative_result").is_some()
        && request["event"].get("activity_due").is_some()
        && activity_transition
            .as_ref()
            .and_then(|t| get_s(t, "op"))
            .map(|op| ["complete", "interrupt"].contains(&op))
            .unwrap_or(false)
    {
        request.as_object_mut().unwrap().insert("initiative_result_confirmed".to_string(), json!(true));
    }
    if get_s(&config["history"], "activity") != Some("sleeping")
        && is_tuck_in(&request["event"])
        && states_sleep_onset(&decision)
        && activity_transition.as_ref().and_then(|t| get_s(t, "state")) != Some("sleeping")
    {
        return Err(LoopError::invalid("If the character falls asleep, include a timed sleeping activity in the decision"));
    }
    // Cross-checks compare structured fields against structured records only;
    // the host never grades her feelings, only the paperwork and its contradictions.
    let experience_fields = if raw_experience.is_object() { raw_experience.clone() } else { Json::Object(Map::new()) };
    let observed_fields = experience_fields.get("stimulus").cloned().unwrap_or(Json::Object(Map::new()));
    let observed_keys = keys_of(&observed_fields);
    let scheduled_intake = activity_transition
        .as_ref()
        .and_then(|t| t.get("effects"))
        .map(|e| e.get("food_intake").is_some())
        .unwrap_or(false);
    let meal_recorded = scheduled_intake || experience_fields.get("food_intake").is_some() || observed_fields.get("food_intake").is_some();
    let slept_during_tick = get_s(&request["tick"]["next_history"], "activity") == Some("sleeping");
    let completed_bodily_activity = get_s(&request["event"], "activity_due").is_some()
        && activity_transition.as_ref().and_then(|t| get_s(t, "op")) == Some("complete")
        && (scheduled_intake || due_sleep);
    let body_check = if decision.get("body_check").is_none()
        && completed_bodily_activity
        && !(experience_fields.get("food_intake").is_some() || observed_keys.iter().any(|k| fields.contains(k.as_str())))
    {
        json!({"ate": scheduled_intake, "slept": slept_during_tick, "sensation": "none",
            "peaked": request.pointer("/tick/psychosomatic_snapshot/autonomic_state/orgasm").map(|v| !is_falsy(v)).unwrap_or(false)})
    } else {
        validated_body_check(&decision)?
    };
    if meal_recorded && b(&body_check["ate"]) == Some(false) {
        return Err(LoopError::invalid("Food intake is recorded this turn; body_check.ate contradicts the record"));
    }
    if b(&body_check["ate"]) == Some(true) && !meal_recorded {
        return Err(LoopError::invalid("body_check.ate is asserted without food intake this turn"));
    }
    let sleeping_now = activity_transition.as_ref().and_then(|t| get_s(t, "state")) == Some("sleeping") || slept_during_tick;
    if b(&body_check["slept"]) == Some(true) && !sleeping_now {
        return Err(LoopError::invalid("body_check.slept is asserted without a sleeping activity this turn"));
    }
    if get_s(&body_check, "sensation") == Some("felt") && !observed_keys.iter().any(|k| fields.contains(k.as_str())) {
        return Err(LoopError::invalid("body_check.sensation is \"felt\" without a bodily field in experience.stimulus"));
    }
    // Verification contract (documented per finish-list item 8):
    // - ate=False with recorded food: rejected (above)
    // - ate=True without food: rejected (above)
    // - slept=True without sleeping activity: rejected (above)
    // - sensation="felt" without bodily stimulus: rejected (above)
    // - slept=False during sleep and sensation="none" with bodily stimulus are
    //   NOT rejected: the host may legitimately override these, and the body
    //   tick already integrates stimulus independently of the assertion.
    let pressing = request.get("pressing_needs").cloned().unwrap_or(Json::Array(vec![]));
    if !arr(&pressing).is_empty() && get_s(&request["event"], "kind") == Some("idle") {
        let deferral_val = decision.get("need_deferral").cloned().unwrap_or(Json::Null);
        let deferrals: Vec<Json> = if deferral_val.is_object() {
            vec![deferral_val]
        } else if deferral_val.is_array() && arr(&deferral_val).iter().all(|x| x.is_object()) {
            arr(&deferral_val).to_vec()
        } else {
            vec![]
        };
        // Field-level, model-safe guidance: name the offending field and the
        // available need names in the plain terms the packet uses, but never
        // echo the model-supplied value back. Both `sleep` and `sleep_debt`
        // spellings are accepted and canonicalized to the ledger name.
        let available_needs = PRESSING_NEED_BANDS
            .iter()
            .map(|band| plain_need_name(band.0))
            .collect::<Vec<_>>()
            .join(", ");
        let pressing_now: Vec<String> = arr(&pressing)
            .iter()
            .filter_map(|item| get_s(item, "need").map(|n| plain_need_name(n).to_string()))
            .collect();
        let pressing_note = if pressing_now.is_empty() {
            String::new()
        } else {
            format!("; pressing on this turn: {}", pressing_now.join(", "))
        };
        for (idx, item) in deferrals.iter().enumerate() {
            let need = s(item.get("need").unwrap_or(&Json::Null)).map(|n| n.trim());
            let canonical = need.and_then(canonical_need);
            if canonical.is_none() {
                return Err(LoopError::invalid(format!(
                    "need_deferral[{idx}].need must be one of the available needs ({available_needs}){pressing_note}"
                )));
            }
            if !matches!(s(item.get("reason").unwrap_or(&Json::Null)), Some(r) if !r.trim().is_empty()) {
                return Err(LoopError::invalid(format!(
                    "need_deferral[{idx}].reason must be a non-empty string when deferring {}{pressing_note}",
                    plain_need_name(canonical.unwrap_or(""))
                )));
            }
        }
        let mut addressed: HashSet<String> = HashSet::new();
        if let Some(t) = &activity_transition {
            match get_s(t, "state") {
                Some("sleeping") => {
                    addressed.insert("sleep_debt".to_string());
                    addressed.insert("fatigue".to_string());
                }
                Some("resting") => {
                    addressed.insert("fatigue".to_string());
                }
                _ => {}
            }
        }
        // Hunger is addressed by actual or planned intake, not by merely naming
        // the field (Simulacra e29e2b7).
        let positive_int = |v: Option<&Json>| v.and_then(|v| v.as_i64()).map(|n| n > 0).unwrap_or(false);
        let intake = experience_fields.get("food_intake").or_else(|| observed_fields.get("food_intake"));
        if arr(&pressing).iter().any(|item| get_s(item, "need") == Some("hunger")) {
            let ongoing = if activity_transition.is_some() {
                active_activity(conn)?.unwrap_or(Json::Null)
            } else {
                request.get("activity").cloned().unwrap_or(Json::Null)
            };
            let planned_intake = ongoing.pointer("/data/effects/food_intake");
            let completed_intake = activity_transition.as_ref().and_then(|t| t.pointer("/effects/food_intake"));
            if positive_int(intake) || positive_int(planned_intake) || positive_int(completed_intake) {
                addressed.insert("hunger".to_string());
            }
        }
        let deferred: HashSet<String> = deferrals
            .iter()
            .filter_map(|item| s(item.get("need").unwrap_or(&Json::Null)).and_then(canonical_need).map(|n| n.to_string()))
            .collect();
        let pressing_needs: HashSet<String> = arr(&pressing).iter().filter_map(|item| get_s(item, "need").map(|n| n.to_string())).collect();
        let unmet: Vec<String> = arr(&pressing)
            .iter()
            .filter_map(|item| get_s(item, "need"))
            .filter(|need| !addressed.contains(*need) && !deferred.contains(*need))
            .map(|s| plain_need_name(s).to_string())
            .collect();
        if !unmet.is_empty() {
            return Err(LoopError::invalid(format!(
                "Pressing need(s) {} on an idle turn require an addressing activity or an explicit need_deferral (need must be one of {available_needs}) with a reason; the choice stays hers",
                unmet.join(", ")
            )));
        }
        if !deferrals.is_empty() {
            let entries: Vec<Json> = deferrals
                .iter()
                .filter(|item| {
                    get_s(item, "need")
                        .and_then(canonical_need)
                        .map(|n| pressing_needs.contains(n))
                        .unwrap_or(false)
                })
                .map(|item| {
                    json!({
                        // The ledger always uses the canonical name.
                        "need": canonical_need(s(item.get("need").unwrap_or(&Json::Null)).unwrap_or("")).unwrap_or(""),
                        "reason": get_s(item, "reason").unwrap_or(""),
                        "at": get_s(&request, "at").unwrap_or(""),
                        "event_id": event_id,
                    })
                })
                .collect();
            record_need_deferrals(conn, &entries)?;
            config = runtime_config(conn, None)?;
        }
    }
    if decision.get("experience").is_some() || decision.get("appraisal").is_some() || activity_transition.is_some() {
        if !raw_experience.is_object() {
            return Err(LoopError::invalid("Experience must be an object"));
        }
        let (mut experience, feedback_warnings) = stabilize_incomplete_stimulus(&request, &raw_experience);
        if !feedback_warnings.is_empty() {
            result.as_object_mut().unwrap().insert("body_feedback_warnings".to_string(), json!(feedback_warnings));
        }
        let stimulus_effects = experience.get("stimulus").cloned().unwrap_or(Json::Object(Map::new()));
        if !stimulus_effects.is_object() {
            return Err(LoopError::invalid("Experience stimulus must be an object"));
        }
        // Surface an invalid thermal delta in the resolve result instead of
        // letting the maintenance stage silently zero it on the next tick.
        if let Some(thermal) = stimulus_effects.get("thermal_contact") {
            let valid = thermal.as_i64().map(|v| (-100..=100).contains(&v)).unwrap_or(false);
            if !valid {
                let warnings = result.as_object_mut().unwrap()
                    .entry("body_feedback_warnings".to_string())
                    .or_insert_with(|| json!([]));
                if let Some(arr) = warnings.as_array_mut() {
                    arr.push(json!(format!(
                        "thermal_contact ignored: must be an integer delta from -100 to 100, got {thermal}")));
                }
            }
        }
        let observed_activity = get_s(&stimulus_effects, "activity").map(|s| s.to_string());
        if activity_transition.is_none() && matches!(observed_activity.as_deref(), Some("awake") | Some("resting")) {
            let sleep = active_activity(conn)?;
            if let Some(sleep) = sleep {
                if get_s(&sleep, "state") == Some("sleeping") {
                    activity_transition = Some(apply_activity_decision(
                        conn,
                        &json!({"op": "interrupt", "id": get_s(&sleep, "id").unwrap_or(""), "state": observed_activity.as_deref().unwrap_or("")}),
                        &event_id,
                        get_s(&request, "at").unwrap_or(""),
                    )?);
                }
            }
        }
        if let Some(t) = &activity_transition {
            if get_s(t, "op") == Some("start") && (experience.get("food_intake").is_some() || stimulus_effects.get("food_intake").is_some()) {
                return Err(LoopError::invalid("Duration activity effects apply at completion, not at start"));
            }
        }
        if let Some(t) = &activity_transition {
            let mut stim_obj = stimulus_effects.as_object().cloned().unwrap_or_default();
            stim_obj.insert("activity".to_string(), json!(get_s(t, "state").unwrap_or("")));
            experience.as_object_mut().unwrap().insert("stimulus".to_string(), Json::Object(stim_obj));
            if let Some(effects) = t.get("effects").and_then(|e| e.as_object()) {
                for (k, v) in effects {
                    experience.as_object_mut().unwrap().insert(k.clone(), v.clone());
                }
            }
        }
        if decision.get("appraisal").is_some() && experience.get("appraisal").is_some() {
            return Err(LoopError::invalid("Supply the turn appraisal once"));
        }
        if let Some(food) = experience.get("food_intake") {
            if !matches!(i(food), Some(n) if (0..=100).contains(&n)) {
                return Err(LoopError::invalid("Food intake must be an integer score from 0 to 100"));
            }
        }
        let appraisal = decision
            .get("appraisal")
            .cloned()
            .or_else(|| experience.get("appraisal").cloned())
            .unwrap_or(Json::Object(Map::new()));
        let draft = if let Some(reply) = &draft_reply {
            let mut d = decision.clone();
            d.as_object_mut().unwrap().insert("reply".to_string(), json!(reply));
            d
        } else {
            decision.clone()
        };
        let body_response = apply_appraisal(conn, &mut request, &appraisal, Some(&experience), Some(&draft))?;
        result.as_object_mut().unwrap().insert("body_response".to_string(), body_response);
    } else if let Some(reply) = &draft_reply {
        require_consistent_reply(&request["tick"], reply, Some(&request), card.as_ref())?;
    }
    // The body response is now final (the prepare tick's response, updated by this
    // decision's own stimulus). peaked is checked both ways against the turn's
    // recorded peak so the signed assertion and the body cannot drift apart.
    let final_body = result
        .get("body_response")
        .or_else(|| request.get("body_response"))
        .and_then(|b| b.get("after"))
        .cloned()
        .unwrap_or_else(|| Json::Object(Map::new()));
    let prepare_peaked = request
        .pointer("/tick/psychosomatic_snapshot/autonomic_state/orgasm")
        .map(|v| !is_falsy(v))
        .unwrap_or(false);
    let peaked_recorded = prepare_peaked || final_body.get("orgasm").map(|v| !is_falsy(v)).unwrap_or(false);
    if b(&body_check["peaked"]) == Some(true) && !peaked_recorded {
        return Err(LoopError::invalid("body_check.peaked is asserted without a recorded peak this turn"));
    }
    if peaked_recorded && b(&body_check["peaked"]) != Some(true) {
        return Err(LoopError::invalid("A peak is recorded this turn; body_check.peaked contradicts the record"));
    }
    if ["goal_events", "motivation_events", "dialect"].iter().any(|k| decision.get(k).is_some()) {
        config = runtime_config(conn, None)?;
        if let Some(changes) = decision.get("goal_events") {
            goals::record_goal_events(&mut config, &request, changes)?;
        }
        if let Some(changes) = decision.get("motivation_events") {
            goals::record_motivation_events(&mut config, &request, changes)?;
        }
        if let Some(dialect) = decision.get("dialect") {
            let clean = match dialect {
                Value::Null => None,
                Value::String(st) if !st.trim().is_empty() => Some(st.trim().to_string()),
                _ => return Err(LoopError::invalid("Decision dialect must be descriptive text or null")),
            };
            simulacra_voice::validate_dialect_choice(clean.as_deref(), card.as_ref())
                .map_err(|e| LoopError::invalid(e.to_string()))?;
            config.as_object_mut().unwrap().insert(
                "dialect".to_string(),
                clean.map(Value::String).unwrap_or(Value::Null),
            );
        }
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
    }
    if decision.get("dream").is_some()
        || get_s(history, "activity") == Some("sleeping")
        || config.get("sleep_dream").is_some()
        || config.get("waking_dream").is_some()
    {
        // Appraisal may just have completed or interrupted a sleep activity.
        config = runtime_config(conn, None)?;
        crate::dreams::finish_turn(&mut config, &request, &decision, &mut remember_entries)?;
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
    }
    // B8: waking from sleep ends the frozen-prefix day — bump the sleep epoch
    // so the next split latches a fresh goals prefix (morning reload).
    {
        let prev_sleeping = get_s(&config["history"], "activity") == Some("sleeping");
        let now_sleeping = get_s(&request["tick"]["next_history"], "activity") == Some("sleeping");
        if prev_sleeping && !now_sleeping {
            config = runtime_config(conn, None)?;
            if let Some(h) = config.pointer_mut("/history").and_then(Value::as_object_mut) {
                let n = h.get("sleep_epochs").and_then(Value::as_u64).unwrap_or(0) + 1;
                h.insert("sleep_epochs".to_string(), json!(n));
            }
            conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
        }
    }
    for plan in arr(&plans_val) {
        let mut follow_up = plan.as_object().cloned().unwrap_or_default();
        follow_up.insert("kind".to_string(), json!("plan"));
        if !follow_up.contains_key("context") && ["idle", "plan"].contains(&get_s(&request["event"], "kind").unwrap_or("")) {
            let context = get_s(&decision, "outcome").filter(|c| !c.is_empty()).or_else(|| get_s(&decision, "action").filter(|c| !c.is_empty()));
            if let Some(context) = context {
                follow_up.insert("context".to_string(), json!(context));
            }
        }
        enqueue(conn, &Json::Object(follow_up), history, now, None)?;
    }
    if let Some(learn) = &learning {
        conn.execute(
            "INSERT INTO observations VALUES (?, ?, ?)",
            params![&event_id, topic_key(learn.get("topic").unwrap_or(&Json::Null))?, serde_json::to_string(learn)?],
        )?;
    }
    if let Some(reading) = request.get("reading") {
        if reading.is_object() && reading.get("chunk_index").is_some() && crate::focus::reading_has_attention(&request, &decision) {
            let mut cfg = runtime_config(conn, None)?;
            crate::reading::advance_progress(conn, &mut cfg, &request, now)?;
        }
    }
    if let Some(command) = decision.get("notebook") {
        let page = recall::use_notebook(conn, command, &event_id, get_s(&request, "at").unwrap_or(""))?;
        if let Some(page) = page {
            config = runtime_config(conn, None)?;
            config.as_object_mut().unwrap().insert("notebook_page".to_string(), page.clone());
            result.as_object_mut().unwrap().insert("notebook_page".to_string(), page);
            conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
        }
    }
    if !remember_entries.is_empty() {
        ensure_activity_schema(conn)?;
        let created_at = get_s(&request, "at").unwrap_or("").to_string();
        let affect = request.pointer("/tick/psychosomatic_snapshot/affective_state").cloned().unwrap_or(Json::Object(Map::new()));
        let emotions = result
            .pointer("/body_response/after/emotions")
            .cloned()
            .or_else(|| affect.get("emotions").cloned())
            .unwrap_or(Json::Object(Map::new()));
        let max_emotion = emotions
            .as_object()
            .map(|o| o.values().filter_map(|v| v.as_f64()).fold(0.0f64, f64::max))
            .unwrap_or(0.0);
        let mut new_entries: Vec<Json> = Vec::new();
        for mut entry in remember_entries {
            let existing = conn
                .query_row(
                    "SELECT kind, summary, reason, cues FROM memories WHERE id=?",
                    params![get_s(&entry, "id").unwrap_or("")],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)),
                )
                .optional()?;
            if let Some((kind, summary, reason, cues)) = existing {
                let same_memory = kind == get_s(&entry, "kind").unwrap_or("")
                    && summary == get_s(&entry, "summary").unwrap_or("")
                    && reason == get_s(&entry, "reason").unwrap_or("");
                let stored_cues: Vec<String> = cue_keys(&serde_json::from_str::<Json>(&cues)?)?.into_iter().collect();
                let mut stored_sorted = stored_cues;
                stored_sorted.sort();
                let entry_cues: Vec<String> = arr(entry.get("cues").unwrap_or(&Json::Null))
                    .iter()
                    .filter_map(|c| s(c).map(|x| x.to_string()))
                    .collect();
                if !same_memory || stored_sorted != entry_cues {
                    return Err(LoopError::invalid(format!("Memory ID already exists: {}", get_s(&entry, "id").unwrap_or(""))));
                }
                continue;
            }
            conn.execute(
                "INSERT INTO memories (id, kind, summary, reason, cues, created_at, event_id) VALUES (?, ?, ?, ?, ?, ?, ?)",
                params![
                    get_s(&entry, "id").unwrap_or(""),
                    get_s(&entry, "kind").unwrap_or(""),
                    get_s(&entry, "summary").unwrap_or(""),
                    get_s(&entry, "reason").unwrap_or(""),
                    serde_json::to_string(entry.get("cues").unwrap_or(&Json::Null))?,
                    &created_at,
                    &event_id,
                ],
            )?;
            let emotional_default = get_f(&affect, "emotional_intensity").unwrap_or(0.0).max(max_emotion);
            entry
                .as_object_mut()
                .unwrap()
                .entry("emotional_intensity".to_string())
                .or_insert(json!(emotional_default));
            let body = request.pointer("/tick/psychosomatic_snapshot/autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
            let after_body = result.pointer("/body_response/after").cloned().unwrap_or(Json::Object(Map::new()));
            let physical_default = physical_intensity(&body).max(physical_intensity(&after_body));
            entry
                .as_object_mut()
                .unwrap()
                .entry("physical_intensity".to_string())
                .or_insert(json!(physical_default));
            entry.as_object_mut().unwrap().insert("at".to_string(), json!(created_at));
            recall::index_entry(conn, &entry, "stored", Some(crate::py_timestamp(crate::parse_event_time_str(&created_at)?)))?;
            new_entries.push(entry);
        }
        for entry in &new_entries {
            conn.execute(
                "INSERT OR IGNORE INTO memory_log_queue (id, entry) VALUES (?, ?)",
                params![get_s(entry, "id").unwrap_or(""), serde_json::to_string(entry)?],
            )?;
        }
        if !new_entries.is_empty() {
            result.as_object_mut().unwrap().insert(
                "remembered".to_string(),
                json!(new_entries.iter().filter_map(|e| get_s(e, "id").map(|s| s.to_string())).collect::<Vec<_>>()),
            );
        }
    }
    result.as_object_mut().unwrap().insert("body_check_stats".to_string(), record_body_check_stats(conn, &body_check)?);
    // A pending contact message belongs to the delivery queue alone. Putting
    // it in the result too would let a host dispatch it twice.
    if let Some(reply) = &draft_reply {
        if !matches!(resolution, Some(ref r) if get_s(r, "status") == Some("pending")) {
            result.as_object_mut().unwrap().insert("reply".to_string(), json!(reply));
        }
    }
    if let Some(voice_stats) = record_voice_drift_stats(conn, &request, &decision)? {
        result.as_object_mut().unwrap().insert("voice_drift_stats".to_string(), voice_stats);
    }
    if let Some(res) = &mut resolution {
        if get_s(res, "status") == Some("selected") {
            let op = activity_transition.as_ref().and_then(|t| get_s(t, "op")).unwrap_or("");
            if ["start", "resume", "extend"].contains(&op) {
                res.as_object_mut().unwrap().insert("status".to_string(), json!("ongoing"));
            } else if op == "complete" || decision.get("outcome").is_some() {
                res.as_object_mut().unwrap().insert("status".to_string(), json!("completed"));
            }
        }
        let status = get_s(res, "status").unwrap_or("").to_string();
        result.as_object_mut().unwrap().insert("behavior_status".to_string(), json!(status));
        if status == "inactive" && get_s(&request["event"], "trigger") == Some("behavior_timer") {
            let queued: Option<f64> = conn
                .query_row("SELECT min(due) FROM events WHERE status='queued'", [], |r| r.get::<_, Option<f64>>(0))
                .optional()?
                .flatten();
            let timer = get_f(&config, "behavior_due_at").unwrap_or_else(|| get_f(&config, "idle_at").unwrap_or(0.0));
            let due = match queued {
                Some(q) => timer.min(q),
                None => timer,
            };
            let next_wake = DateTime::<Utc>::from_timestamp_micros((due * 1_000_000.0).round() as i64)
                .map(|d| crate::py_isoformat(d))
                .unwrap_or_default();
            res.as_object_mut().unwrap().insert("next_wake_at".to_string(), json!(next_wake));
            result.as_object_mut().unwrap().insert("next_wake_at".to_string(), json!(next_wake));
        }
        if get_s(&res, "status") == Some("tool_pending") {
            crate::world::queue(conn, &mut config, &event_id)?;
        }
        request.as_object_mut().unwrap().insert("behavior_resolution".to_string(), res.clone());
        conn.execute("UPDATE events SET request=? WHERE id=?", params![serde_json::to_string(&request)?, &event_id])?;
    }
    if decision.as_object().map(|o| o.contains_key("focus")).unwrap_or(false)
        || request.get("attention_after_body_tick").is_some()
        || request.get("attention").and_then(|a| a.get("current")).map(|c| !c.is_null()).unwrap_or(false)
    {
        let mut live_config = runtime_config(conn, None)?;
        if crate::focus::resolve(&mut live_config, &request, &decision, active_activity(conn)?.as_ref())? {
            request.as_object_mut().unwrap().insert("focus_after".to_string(), live_config.get("foreground_focus").cloned().unwrap_or(Json::Null));
            conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&live_config)?])?;
            conn.execute("UPDATE events SET request=? WHERE id=?", params![serde_json::to_string(&request)?, &event_id])?;
        }
    }
    let sensory_cues: Vec<String> = arr(request.get("sensory_memory_cues").unwrap_or(&Json::Null))
        .iter()
        .filter_map(|c| s(c).map(|x| x.to_string()))
        .collect();
    if get_s(&request["event"], "kind") != Some("idle") || !sensory_cues.is_empty() {
        ensure_episode_index(conn)?;
        index_episode(conn, &request["event"], &decision, &sensory_cues)?;
    }
    conn.execute(
        "UPDATE events SET status = 'resolved', decision = ? WHERE id = ?",
        params![serde_json::to_string(&original_decision)?, &event_id],
    )?;
    residue::record_decision(
        conn,
        &request,
        &original_decision,
        matches!(resolution, Some(ref r) if ["blocked", "unavailable"].contains(&get_s(r, "status").unwrap_or(""))),
    )?;
    crate::operator_queue::record_success(conn, &event_id)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use serde_json::json;

    /// Minimal runtime DB: runtime row + events + the tables touched by
    /// runtime_config's lazy migrations.
    fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE runtime (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
             CREATE TABLE events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT);
             CREATE TABLE observations (event_id TEXT PRIMARY KEY, topic TEXT NOT NULL, data TEXT NOT NULL);",
        )
        .unwrap();
        db::ensure_activity_schema(&conn).unwrap();
        let config = json!({
            "card": "card.yaml", "log": Value::Null, "slug": Value::Null,
            "character_id": "ava", "idle_seconds": 900, "idle_at": 0.0,
            "history": {"activity": "awake", "last_event_at": "2024-01-01T00:00:00Z"},
            "relationship_store_version": 1,
        });
        conn.execute("INSERT INTO runtime VALUES (1, ?)", params![serde_json::to_string(&config).unwrap()])
            .unwrap();
        conn
    }

    fn pending_event(conn: &Connection, id: &str) {
        let event = json!({"id": id, "kind": "world", "stimulus": {}});
        let request = json!({"event": event, "at": "2024-01-01T00:10:00Z", "tick": {"next_history": {"activity": "awake"}, "psychosomatic_snapshot": {"autonomic_state": {}, "affective_state": {}}}});
        conn.execute(
            "INSERT INTO events (id, due, input, status, request) VALUES (?, 0, ?, 'pending', ?)",
            params![id, serde_json::to_string(&event).unwrap(), serde_json::to_string(&request).unwrap()],
        )
        .unwrap();
    }

    #[test]
    fn resolve_rejects_reading_start_with_unknown_book_when_shelf_configured() {
        let conn = test_conn();
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        // Configure a shelf with one book.
        let mut config: Json = conn
            .query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get::<_, String>(0))
            .map(|s| serde_json::from_str(&s).unwrap())
            .unwrap();
        config.as_object_mut().unwrap().insert(
            "reading".to_string(),
            json!({"books": {"tokens": {"id": "tokens", "title": "Book of Tokens", "path": "/tmp/x.txt", "chunk_words": 100}}, "progress": {}}),
        );
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config).unwrap()]).unwrap();
        pending_event(&conn, "e1");
        let err = resolve(&conn, &json!({
            "id": "e1", "character_id": "ava",
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false},
            "activity": {"op": "start", "id": "r1", "kind": "reading", "state": "awake",
                         "duration_seconds": 3600, "data": {"book": "no-such-book"}},
        }), &json!({"activity": "awake"}), now);
        let msg = err.unwrap_err().to_string();
        assert!(msg.contains("reading shelf"), "err: {msg}");
    }

    #[test]
    fn resolve_surfaces_invalid_thermal_contact_as_a_warning() {
        let conn = test_conn();
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let card_path = std::env::temp_dir().join(format!("simulacra_thermal_{}.yaml", std::process::id()));
        std::fs::write(&card_path, "character_id: ava\nname: Ava\nage: 28\n").unwrap();
        let mut cfg: Json = conn
            .query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get::<_, String>(0))
            .map(|s| serde_json::from_str(&s).unwrap())
            .unwrap();
        cfg.as_object_mut().unwrap().insert("card".to_string(), json!(card_path.to_str().unwrap()));
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&cfg).unwrap()]).unwrap();
        pending_event(&conn, "e1");
        let out = resolve(&conn, &json!({
            "id": "e1", "character_id": "ava",
            "body_check": {"ate": false, "slept": false, "sensation": "felt", "peaked": false},
            "experience": {"stimulus": {"thermal_contact": "warm", "tactile_contact": -5}},
        }), &json!({"activity": "awake"}), now).unwrap();
        let warnings = out["body_feedback_warnings"].as_array().cloned().unwrap_or_default();
        let joined = warnings.iter().filter_map(|w| w.as_str()).collect::<Vec<_>>().join(" ");
        assert!(joined.contains("thermal_contact"), "warnings: {joined}");
        assert!(joined.contains("tactile_contact"), "warnings: {joined}");
    }

    #[test]
    fn resolve_requires_event_id_and_pending_status() {
        let conn = test_conn();
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        assert!(resolve(&conn, &json!({}), &json!({}), now).is_err());
        assert!(resolve(&conn, &json!({"id": "nope"}), &json!({}), now).is_err());
        pending_event(&conn, "e1");
        // Wrong character id is rejected.
        let err = resolve(&conn, &json!({"id": "e1", "character_id": "bob"}), &json!({}), now);
        assert!(err.is_err());
        // Valid shape but no body_check -> validation error, event stays pending.
        let err = resolve(&conn, &json!({"id": "e1", "character_id": "ava"}), &json!({}), now);
        assert!(err.is_err());
        let status: String = conn.query_row("SELECT status FROM events WHERE id='e1'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "pending");
    }

    #[test]
    fn resolve_rejects_misplaced_stimulus_fields() {
        let conn = test_conn();
        pending_event(&conn, "e2");
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let decision = json!({"id": "e2", "character_id": "ava", "pain": 20});
        let err = resolve(&conn, &decision, &json!({}), now).unwrap_err();
        assert!(err.to_string().contains("Move misplaced stimulus fields to experience.stimulus.pain"));
    }

    #[test]
    fn resolve_accepts_minimal_body_check_only_decision() {
        let conn = test_conn();
        pending_event(&conn, "e3");
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let decision = json!({"id": "e3", "character_id": "ava", "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}});
        let out = resolve(&conn, &decision, &json!({"activity": "awake"}), now).unwrap();
        assert_eq!(out["resolved"], json!(true));
        let status: String = conn.query_row("SELECT status FROM events WHERE id='e3'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "resolved");
    }

    #[test]
    fn resolve_is_idempotent_for_embodied_events() {
        let conn = test_conn();
        pending_event(&conn, "e3");
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let decision = json!({"id": "e3", "character_id": "ava", "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}});
        let first = resolve(&conn, &decision, &json!({"activity": "awake"}), now).unwrap();
        assert_eq!(first["resolved"], json!(true));
        let obs_after_first: i64 = conn
            .query_row("SELECT COUNT(*) FROM observations WHERE event_id='e3'", [], |r| r.get(0))
            .unwrap();
        // Re-submitting the same decision must not duplicate physiological effects.
        let second = resolve(&conn, &decision, &json!({"activity": "awake"}), now).unwrap();
        assert_eq!(second["resolved"], json!(false));
        let obs_after_second: i64 = conn
            .query_row("SELECT COUNT(*) FROM observations WHERE event_id='e3'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(obs_after_first, obs_after_second);
    }

    #[test]
    fn resolve_timer_turn_needs_choice_or_private_report() {
        let conn = test_conn();
        let event = json!({"id": "idle:1", "kind": "idle", "trigger": "behavior_timer", "stimulus": {}});
        let request = json!({"event": event, "at": "2024-01-01T00:10:00Z", "tick": {"next_history": {"activity": "awake"}, "psychosomatic_snapshot": {"autonomic_state": {}, "affective_state": {}}}});
        conn.execute(
            "INSERT INTO events (id, due, input, status, request) VALUES ('idle:1', 0, ?, 'pending', ?)",
            params![serde_json::to_string(&event).unwrap(), serde_json::to_string(&request).unwrap()],
        )
        .unwrap();
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let body_check = json!({"ate": false, "slept": false, "sensation": "none", "peaked": false});
        // A body check alone is incomplete on an autonomous turn.
        let err = resolve(&conn, &json!({"id": "idle:1", "character_id": "ava", "body_check": body_check}), &json!({}), now).unwrap_err();
        assert!(err.to_string().contains("needs behavior.choice or a private report"), "fail-closed error: {err}");
        // An explicit inactive choice satisfies the requirement.
        let out = resolve(
            &conn,
            &json!({"id": "idle:1", "character_id": "ava", "body_check": body_check, "behavior": {"choice": "inactive"}}),
            &json!({}),
            now,
        );
        assert!(out.is_ok() || !out.as_ref().unwrap_err().to_string().contains("private report"), "inactive choice passes the report check");
        // A private report (action text) also satisfies it.
        conn.execute("UPDATE events SET status='pending', decision=NULL WHERE id='idle:1'", []).unwrap();
        let out = resolve(
            &conn,
            &json!({"id": "idle:1", "character_id": "ava", "body_check": body_check, "action": "waits quietly"}),
            &json!({}),
            now,
        );
        assert!(out.is_ok() || !out.as_ref().unwrap_err().to_string().contains("private report"), "a private report passes the report check");
        let status: String = conn.query_row("SELECT status FROM events WHERE id='idle:1'", [], |r| r.get(0)).unwrap();
        assert_ne!(status, "failed", "rejected attempts never mark the event failed");
    }

    #[test]
    fn resolve_renders_presentation_and_rejects_with_legacy_reply() {
        let conn = test_conn();
        conn.execute(
            "CREATE TABLE IF NOT EXISTS character_cache (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL)",
            [],
        )
        .unwrap();
        let card_path = std::env::temp_dir().join(format!("simulacra_test_card_{}.yaml", std::process::id()));
        std::fs::write(&card_path, "character_id: ava\nname: Ava\nage: 28\n").unwrap();
        let config = json!({
            "card": card_path.to_str().unwrap(), "log": Value::Null, "slug": Value::Null,
            "character_id": "ava", "idle_seconds": 900, "idle_at": 0.0,
            "history": {"activity": "awake", "last_event_at": "2024-01-01T00:00:00Z"},
            "relationship_store_version": 1,
        });
        conn.execute("UPDATE runtime SET data = ? WHERE id = 1", params![serde_json::to_string(&config).unwrap()]).unwrap();
        pending_event(&conn, "e4");
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let both = json!({
            "id": "e4",
            "character_id": "ava",
            "presentation": {"says": "Hello."},
            "reply": "Hello.",
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}
        });
        let err = resolve(&conn, &both, &json!({"activity": "awake"}), now).unwrap_err();
        assert!(err.to_string().contains("not both"));

        let decision = json!({
            "id": "e4",
            "character_id": "ava",
            "presentation": {"does": "looks up", "says": "Hello."},
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}
        });
        let out = resolve(&conn, &decision, &json!({"activity": "awake"}), now).unwrap();
        let _ = std::fs::remove_file(&card_path);
        assert_eq!(out["resolved"], json!(true));
        assert_eq!(out["reply"], json!("*looks up*\n\nHello."));
    }

    // -- A4: loop-level tests proving each restored voice rule fires through resolve --

    /// Connection with a real card file carrying the given voice YAML, plus a
    /// pending event whose request carries the given psychosomatic snapshot.
    fn voice_conn(tag: &str, voice_yaml: &str, co_residents: &str, snapshot: serde_json::Value, event_text: &str) -> Connection {
        let conn = test_conn();
        conn.execute(
            "CREATE TABLE IF NOT EXISTS character_cache (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL)",
            [],
        )
        .unwrap();
        let card_path = std::env::temp_dir().join(format!("simulacra_voice_{}_{}.yaml", std::process::id(), tag));
        std::fs::write(
            &card_path,
            format!("character_id: ava\nname: Ava\nage: 28\n{co_residents}\nvoice:\n{voice_yaml}"),
        )
        .unwrap();
        let mut config: Json = conn
            .query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get::<_, String>(0))
            .map(|s| serde_json::from_str(&s).unwrap())
            .unwrap();
        config.as_object_mut().unwrap().insert("card".to_string(), json!(card_path.to_str().unwrap()));
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config).unwrap()]).unwrap();

        let event = json!({"id": "ev", "kind": "incoming", "text": event_text, "stimulus": {"text": event_text}});
        let request = json!({
            "event": event,
            "at": "2024-01-01T00:10:00Z",
            "tick": {"next_history": {"activity": "awake"}, "psychosomatic_snapshot": snapshot}
        });
        conn.execute(
            "INSERT INTO events (id, due, input, status, request) VALUES ('ev', 0, ?, 'pending', ?)",
            params![serde_json::to_string(&event).unwrap(), serde_json::to_string(&request).unwrap()],
        )
        .unwrap();
        conn
    }

    fn assert_rejected_stays_pending(conn: &Connection, err: &LoopError, code: &str) {
        let msg = err.to_string();
        assert!(msg.contains(code), "expected {code} in error: {msg}");
        let status: String = conn.query_row("SELECT status FROM events WHERE id='ev'", [], |r| r.get(0)).unwrap();
        assert_eq!(status, "pending", "rejected decision must leave the event pending");
        let data: String = conn.query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get(0)).unwrap();
        let config: Json = serde_json::from_str(&data).unwrap();
        assert_eq!(
            config["history"]["last_event_at"], json!("2024-01-01T00:00:00Z"),
            "rejected decision must not move the clock"
        );
    }

    fn voice_decision(reply: &str) -> Json {
        json!({"id": "ev", "character_id": "ava", "reply": reply, "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}})
    }

    #[test]
    fn resolve_enforces_stage_placement_and_unmarked_narration() {
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let snap = json!({"autonomic_state": {}, "affective_state": {}});
        // Too many stage beats (four marked lines, cap is three).
        let conn = voice_conn("stage", "  register: plain\n", "", snap.clone(), "hi");
        let err = resolve(&conn, &voice_decision("*glances over*\n*jaw tightens*\n*swallows hard*\n*exhales*\nHello there."), &json!({"activity": "awake"}), now).unwrap_err();
        assert_rejected_stays_pending(&conn, &err, "stage_placement");
        // Unmarked third-person narration inside a mixed reply.
        let conn = voice_conn("narr", "  register: plain\n", "", snap, "hi");
        let err = resolve(&conn, &voice_decision("*nods* She looks away from me."), &json!({"activity": "awake"}), now).unwrap_err();
        assert_rejected_stays_pending(&conn, &err, "unmarked_narration");
    }

    #[test]
    fn resolve_enforces_banned_markers_and_dialect_bleed_with_user_exemption() {
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let snap = json!({"autonomic_state": {}, "affective_state": {}});
        // AI-assistant phrasing.
        let conn = voice_conn("marker", "  register: plain\n", "", snap.clone(), "hi");
        let err = resolve(&conn, &voice_decision("I hear what you're saying, and that is valid."), &json!({"activity": "awake"}), now).unwrap_err();
        assert_rejected_stays_pending(&conn, &err, "dialogue_banned_marker");
        // Clinical high-precision term on a plain card.
        let conn = voice_conn("bleed", "  register: plain\n", "", snap.clone(), "hi");
        let err = resolve(&conn, &voice_decision("I feel very affective about this."), &json!({"activity": "awake"}), now).unwrap_err();
        assert_rejected_stays_pending(&conn, &err, "technical_dialect_bleed");
        // Same term introduced by the user is exempt.
        let conn = voice_conn("exempt", "  register: plain\n", "", snap, "you seem affective today");
        let out = resolve(&conn, &voice_decision("I feel very affective about this."), &json!({"activity": "awake"}), now).unwrap();
        assert_eq!(out["resolved"], json!(true));
    }

    #[test]
    fn resolve_enforces_per_person_lexicon_and_contractions() {
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let snap = json!({"autonomic_state": {}, "affective_state": {}});
        // Card-added register term.
        let conn = voice_conn(
            "lexicon",
            "  register: plain\n  lexicon:\n    register_add:\n      clinical: [\"kerfuffle\"]\n",
            "",
            snap.clone(),
            "hi",
        );
        let err = resolve(&conn, &voice_decision("What a kerfuffle this is."), &json!({"activity": "awake"}), now).unwrap_err();
        assert_rejected_stays_pending(&conn, &err, "technical_dialect_bleed");
        // Contractions banned on the card.
        let conn = voice_conn("contr", "  register: plain\n  contractions: never\n", "", snap, "hi");
        let err = resolve(&conn, &voice_decision("I don't think so."), &json!({"activity": "awake"}), now).unwrap_err();
        assert_rejected_stays_pending(&conn, &err, "voice_contractions");
    }

    #[test]
    fn resolve_enforces_reactive_overflow_but_not_constrained() {
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let card = "  register: plain\n  max_words_reactive: 10\n";
        // Reactive: cognitive_regime reactive, 30-word reply over the 10-word cap.
        let conn = voice_conn("react", card, "", json!({"autonomic_state": {"stress": 80, "cognitive_regime": "reactive"}, "affective_state": {}}), "hi");
        let long = "word ".repeat(30);
        let err = resolve(&conn, &voice_decision(&long), &json!({"activity": "awake"}), now).unwrap_err();
        assert_rejected_stays_pending(&conn, &err, "reactive_speech_overflow");
        // Constrained: moderate pressure keeps expressive choice, so the same
        // long reply resolves instead of overflowing (Simulacra cb4e725).
        let conn = voice_conn(
            "constr",
            card,
            "",
            json!({"autonomic_state": {"stress": 50, "pressure_band": "constrained"}, "affective_state": {}}),
            "hi",
        );
        let long = "word ".repeat(40);
        let out = resolve(&conn, &voice_decision(&long), &json!({"activity": "awake"}), now).unwrap();
        assert_eq!(out["resolved"], json!(true));
    }

    #[test]
    fn resolve_enforces_co_resident_leak_and_clean_reply_passes() {
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let snap = json!({"autonomic_state": {}, "affective_state": {}});
        let residents = "co_residents:\n  - id: golem_2\n    name: Other\n";
        let conn = voice_conn("leak", "  register: plain\n", residents, snap.clone(), "hi");
        let err = resolve(&conn, &voice_decision("I told golem_2 about it."), &json!({"activity": "awake"}), now).unwrap_err();
        assert_rejected_stays_pending(&conn, &err, "foreign_identity_leak");
        // A clean plain-register reply resolves.
        let conn = voice_conn("clean", "  register: plain\n", "", snap, "hi");
        let out = resolve(&conn, &voice_decision("Fine. I'll wait by the door."), &json!({"activity": "awake"}), now).unwrap();
        assert_eq!(out["resolved"], json!(true));
    }
}
