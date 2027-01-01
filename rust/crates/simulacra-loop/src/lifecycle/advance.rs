//! Queue advancement: pick the next due event, run the body tick, and build
//! the full host request packet (port of `lifecycle.advance` and the
//! scheduler helpers `next_queued_event`, `behavior_deadline`, `wake_status`,
//! `scheduled_sleep_maintenance`, `maintain_scheduled_sleep`).

use super::core::{
    body_tick, pressing_needs, recent_events, ACTIVE_MEMORY_WINDOW_SECONDS, MEMORY_FOLLOW_UP_SECONDS,
};
use crate::activities::{active_activity, apply_activity_decision, missed_activity_completion, recover_missed_activity_completion};
use crate::cache::build_identity_anchor;
use crate::db::{last_incoming, maybe_compact_database};
use crate::projection::{
    body_echo, compact_recent_events, message_text, repeated_action_pattern, repeated_reply_pattern,
    resolve_relationship_target,
};
use simulacra_memory::learning::{
    contextual_forecast, expectation_dimensions, recall_past_episodes, recall_stored_memories,
    relevant_expectations, relevant_learned_observations, RECENT_LIMIT,
};
use simulacra_memory::recall::{physical_intensity, RECENT_MEMORY_DAYS};
use simulacra_memory::residue;
use simulacra_goals::goal_evolution as goals;
use crate::{arr, get_b, get_f, get_s, human_duration, parse_event_time_str, s, subjective_time_scale, Json, LoopError, Result};
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

/// True when a pending event is not parked by the operator queue.
pub fn has_unparked_pending(conn: &Connection) -> Result<bool> {
    let mut stmt = conn.prepare("SELECT id FROM events WHERE status = 'pending'")?;
    let ids: Vec<String> = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<std::result::Result<_, _>>()?;
    for id in ids {
        if !crate::operator_queue::is_parked(conn, &id)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Next queued event due at or before `now` (incoming first, then rowid).
pub fn next_queued_event(conn: &Connection, now: DateTime<Utc>) -> Result<Option<Json>> {
    let row = conn
        .query_row(
            "SELECT id, due, input, status, request, decision FROM events WHERE status = 'queued' AND due <= ?
             ORDER BY due, CASE WHEN json_extract(input, '$.kind') = 'incoming' THEN 0 ELSE 1 END, rowid LIMIT 1",
            params![crate::py_timestamp(now)],
            |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "due": r.get::<_, f64>(1)?,
                    "input": r.get::<_, String>(2)?,
                    "status": r.get::<_, String>(3)?,
                    "request": r.get::<_, Option<String>>(4)?,
                    "decision": r.get::<_, Option<String>>(5)?,
                }))
            },
        )
        .optional()?;
    Ok(row)
}

/// The behavior timer deadline, floored at the last processed tick.
pub fn behavior_deadline(config: &Json) -> Option<f64> {
    let mut deadline = get_f(config, "behavior_due_at");
    if deadline.is_some() {
        if let Some(last) = get_s(&config["history"], "last_event_at") {
            if let Ok(last_dt) = parse_event_time_str(last) {
                deadline = Some(deadline.unwrap().max(crate::py_timestamp(last_dt)));
            }
        }
    }
    deadline
}

/// Scheduler readiness report without running a tick or preparing a turn.
pub fn wake_status(conn: &Connection, config: &Json, now: DateTime<Utc>) -> Result<Json> {
    if let Some(status) = get_s(config, "lifecycle") {
        return Ok(json!({"status": status, "wake": status == "deleting"}));
    }
    let tables: HashSet<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name IN ('activities','behavior_delivery')")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<_, _>>()?;
    let delivery_due = tables.contains("behavior_delivery")
        && conn
            .query_row("SELECT 1 FROM behavior_delivery WHERE status='pending' LIMIT 1", [], |r| r.get::<_, i64>(0))
            .is_ok();
    let mut dispatch = Map::new();
    dispatch.insert("delivery_due".to_string(), json!(delivery_due));
    if crate::world::pending(conn, config)? {
        dispatch.insert("world_action_due".to_string(), json!(true));
    }
    if has_unparked_pending(conn)? {
        let mut result = json!({"status": "ready", "wake": true, "reason": "pending_decision"});
        result.as_object_mut().unwrap().extend(dispatch.clone());
        return Ok(result);
    }
    // C3: an unconfigured (dormant) profile reports no setup work; seeding
    // happens only through init or an explicit configure/migrate.
    if tables.contains("activities") && missed_activity_completion(conn)?.is_some() {
        let mut result = json!({"status": "ready", "wake": true, "reason": "activity_recovery"});
        result.as_object_mut().unwrap().extend(dispatch.clone());
        return Ok(result);
    }
    let is_dormant = config.get("behavior_settings").is_none() && behavior_deadline(config).is_none();
    let queued: Option<f64> = conn
        .query_row("SELECT min(due) FROM events WHERE status='queued'", [], |r| r.get::<_, Option<f64>>(0))
        .optional()?
        .flatten();
    if is_dormant {
        if let Some(q) = queued {
            if q <= crate::py_timestamp(now) {
                let mut result = json!({"status": "ready", "wake": true, "reason": "scheduled_event"});
                result.as_object_mut().unwrap().extend(dispatch.clone());
                if tables.contains("activities") {
                    let (status, _, _) = scheduled_sleep_maintenance(conn, config, now)?;
                    if status == "ready" {
                        result.as_object_mut().unwrap().insert("maintenance_due".to_string(), json!(true));
                    }
                }
                return Ok(result);
            }
            let next_wake = DateTime::<Utc>::from_timestamp_micros((q * 1_000_000.0).round() as i64)
                .map(|d| crate::py_isoformat(d))
                .unwrap_or_default();
            let mut result = json!({"status": "idle", "wake": false, "reason": "dormant", "next_wake_at": next_wake});
            result.as_object_mut().unwrap().extend(dispatch.clone());
            return Ok(result);
        }
        let mut result = json!({"status": "idle", "wake": false, "reason": "dormant"});
        result.as_object_mut().unwrap().extend(dispatch);
        return Ok(result);
    }
    let (mut deadline, mut reason) = match behavior_deadline(config) {
        Some(d) => (d, "behavior_timer".to_string()),
        None => (get_f(config, "idle_at").unwrap_or(0.0), "idle_timer".to_string()),
    };
    // World and scheduled activity events that are ready take precedence
    // over an overdue periodic evaluation; incoming keeps the timer's priority.
    let ready_event = next_queued_event(conn, now)?;
    let queued = ready_event
        .as_ref()
        .and_then(|r| r.get("due").and_then(|d| d.as_f64()))
        .or(queued);
    let event_precedes_clock = ready_event
        .as_ref()
        .and_then(|r| get_s(r, "input"))
        .and_then(|input| serde_json::from_str::<Json>(input).ok())
        .and_then(|event| event.get("kind").cloned())
        .and_then(|k| k.as_str().map(String::from))
        .map(|kind| kind != "incoming")
        .unwrap_or(false);
    if let Some(q) = queued {
        if event_precedes_clock || q < deadline || (q == deadline && reason == "idle_timer") {
            deadline = q;
            reason = "scheduled_event".to_string();
        }
    }
    if deadline <= crate::py_timestamp(now) {
        let mut result = json!({"status": "ready", "wake": true, "reason": reason});
        result.as_object_mut().unwrap().extend(dispatch.clone());
        if reason == "scheduled_event" && tables.contains("activities") {
            let (status, _, _) = scheduled_sleep_maintenance(conn, config, now)?;
            if status == "ready" {
                result.as_object_mut().unwrap().insert("maintenance_due".to_string(), json!(true));
            }
        }
        return Ok(result);
    }
    let next_wake = DateTime::<Utc>::from_timestamp_micros((deadline * 1_000_000.0).round() as i64)
        .map(|d| crate::py_isoformat(d))
        .unwrap_or_default();
    let mut result = json!({"status": "idle", "wake": false, "next_wake_at": next_wake});
    result.as_object_mut().unwrap().extend(dispatch);
    Ok(result)
}

/// Check whether a sleep completion can run before the next character decision.
/// Returns (status, event, at).
pub fn scheduled_sleep_maintenance(
    conn: &Connection, config: &Json, now: DateTime<Utc>,
) -> Result<(String, Option<Json>, Option<DateTime<Utc>>)> {
    if has_unparked_pending(conn)? {
        return Ok(("waiting_for_host".to_string(), None, None));
    }
    let sleep = active_activity(conn)?;
    let sleeping = get_s(&config["history"], "activity") == Some("sleeping")
        && sleep.as_ref().map(|s| get_s(s, "state") == Some("sleeping") && get_s(s, "status") == Some("active")).unwrap_or(false);
    if !sleeping {
        return Ok(("idle".to_string(), None, None));
    }
    let sleep = sleep.unwrap();
    let Some(event) = next_queued_event(conn, now)? else {
        return Ok(("idle".to_string(), None, None));
    };
    if get_s(&event, "id").unwrap_or("") != get_s(&sleep, "due_event_id").unwrap_or("") {
        return Ok(("waiting_for_host".to_string(), None, None));
    }
    let data = &sleep["data"];
    if data.get("effects").map(|e| e.is_object() && !e.as_object().unwrap().is_empty()).unwrap_or(false)
        || data.get("topic").is_some()
    {
        return Ok(("waiting_for_host".to_string(), None, None));
    }
    if let Some(timer) = behavior_deadline(config) {
        if timer <= event["due"].as_f64().unwrap_or(0.0) {
            return Ok(("waiting_for_host".to_string(), None, None));
        }
    }
    let mut at = DateTime::<Utc>::from_timestamp_micros((event["due"].as_f64().unwrap_or(0.0) * 1_000_000.0).round() as i64).unwrap_or(now);
    let last_str = get_s(&config["history"], "last_event_at").map(|s| s.to_string())
        .unwrap_or_else(|| get_s(&sleep, "started_at").unwrap_or("").to_string());
    let last_at = parse_event_time_str(&last_str)?;
    if at < last_at {
        at = last_at;
    }
    if at > now {
        return Ok(("idle".to_string(), None, None));
    }
    let minutes = get_f(&config["history"], "minutes_asleep").unwrap_or(0.0) + (at - last_at).num_seconds() as f64 / 60.0;
    if crate::dreams::opportunity_due(config, minutes) {
        return Ok(("waiting_for_host".to_string(), None, None));
    }
    let mut event = event;
    event.as_object_mut().unwrap().insert("activity_id".to_string(), json!(get_s(&sleep, "id").unwrap_or("")));
    Ok(("ready".to_string(), Some(event), Some(at)))
}

/// Complete an accepted sleep timer without preparing a character decision.
pub fn maintain_scheduled_sleep(conn: &Connection, config: &mut Json, now: DateTime<Utc>) -> Result<Json> {
    let (status, event, at) = scheduled_sleep_maintenance(conn, config, now)?;
    if status != "ready" {
        return Ok(json!({"status": status}));
    }
    let event = event.unwrap();
    let at = at.unwrap();
    let at_iso = crate::py_isoformat(at);
    // Only the accepted timer drives this transition. No input from the
    // maintenance caller becomes a stimulus, a reply, or a memory.
    let stimulus = json!({"activity": "awake", "event_at": at_iso, "event_label": get_s(&event, "id").unwrap_or("")});
    let (tick, _, _, _) = body_tick(config, &stimulus, None, Some(conn), None, "world_event")?;
    config.as_object_mut().unwrap().insert("history".to_string(), tick["next_history"].clone());
    let dream = crate::dreams::recollection(config.get("sleep_dream").unwrap_or(&Json::Object(Map::new())));
    if dream.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
        let mut trace = dream.as_object().cloned().unwrap();
        trace.insert("at".to_string(), json!(at_iso));
        config.as_object_mut().unwrap().insert("waking_dream".to_string(), Json::Object(trace));
    }
    let activity_id = get_s(&event, "activity_id").unwrap_or("").to_string();
    conn.execute("UPDATE activities SET status='due' WHERE id=?", params![&activity_id])?;
    apply_activity_decision(conn, &json!({"op": "complete", "id": activity_id}), get_s(&event, "id").unwrap_or(""), &at_iso)?;
    conn.execute("UPDATE events SET status='maintained' WHERE id=?", params![get_s(&event, "id").unwrap_or("")])?;
    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&*config)?])?;
    Ok(json!({"status": "woke"}))
}

/// Prepare the next turn: returns {"status": "pending", "id"} on success.
#[allow(clippy::too_many_lines)]
pub fn advance(
    conn: &Connection, config: &mut Json, now: DateTime<Utc>, allow_idle: bool, allow_autonomous: bool,
    world_snapshot: Option<&Json>,
) -> Result<Json> {
    if has_unparked_pending(conn)? {
        return Ok(json!({"status": "waiting_for_host"}));
    }
    recover_missed_activity_completion(conn, &config["history"])?;
    let row = next_queued_event(conn, now)?;
    let queued_event: Option<Json> = row.as_ref().and_then(|r| get_s(r, "input")).and_then(|input| serde_json::from_str(input).ok());
    let deadline = behavior_deadline(config);
    let row_due = row.as_ref().and_then(|r| r.get("due")).and_then(|d| d.as_f64());
    // A ready queued event always takes precedence over the overdue periodic
    // timer: an autonomous turn must never preempt or coalesce a user message.
    // Missed offline ticks still collapse into this one evaluation.
    let autonomous = allow_autonomous
        && deadline.is_some()
        && deadline.unwrap() <= crate::py_timestamp(now)
        && row.is_none();
    let (event, at) = if let Some(_row) = &row {
        if !autonomous {
            let event: Json = queued_event.clone().unwrap_or_else(|| json!({}));
            let at = DateTime::<Utc>::from_timestamp_micros((row_due.unwrap_or(0.0) * 1_000_000.0).round() as i64).unwrap_or(now);
            (event, at)
        } else {
            idle_event(conn, config, row_due, now, true)?
        }
    } else if autonomous || (allow_idle && deadline.is_none() && crate::py_timestamp(now) >= get_f(config, "idle_at").unwrap_or(f64::MAX)) {
        idle_event(conn, config, row_due, now, autonomous)?
    } else {
        return Ok(json!({"status": "idle"}));
    };

    let mut stimulus = event.get("stimulus").cloned().unwrap_or(Json::Object(Map::new()));
    if stimulus.is_object() {
        stimulus.as_object_mut().unwrap().insert("event_label".to_string(), json!(get_s(&event, "id").unwrap_or("")));
        stimulus.as_object_mut().unwrap().insert("event_at".to_string(), json!(crate::py_isoformat(at)));
    }
    let tick_result = (|| -> Result<(Json, Json, Json, Option<Json>, Json)> {
        let current_dimensions = expectation_dimensions(&event, None)?;
        let (tick, card, durable, state) = body_tick(config, &stimulus, Some(&event), Some(conn), None, "world_event")?;
        Ok((current_dimensions, tick, card, durable, state))
    })();
    let (mut current_dimensions, tick, card, durable, state) = match tick_result {
        Ok(parts) => parts,
        Err(LoopError::Invalid(msg)) => {
            if get_s(&event, "kind") == Some("idle") {
                return Err(LoopError::Invalid(msg));
            }
            conn.execute(
                "UPDATE events SET status = 'failed', decision = ? WHERE id = ?",
                params![serde_json::to_string(&json!({"error": msg}))?, get_s(&event, "id").unwrap_or("")],
            )?;
            return Ok(json!({"status": "failed", "id": get_s(&event, "id").unwrap_or(""), "error": msg}));
        }
        Err(e) => return Err(e),
    };

    let full_recent = recent_events(conn, RECENT_LIMIT, Some(crate::py_timestamp(at) - ACTIVE_MEMORY_WINDOW_SECONDS))?;
    let recent = compact_recent_events(&full_recent, None);
    // The full tick remains available for the physiology/appraisal contract.
    // Recalled memories and current goals already appear at top level.
    let mut compact_tick = tick.clone();
    if let Some(obj) = compact_tick.as_object_mut() {
        obj.remove("recalled_memories");
        obj.remove("current_goals");
    }
    let mut relationship = state.get("relationship_state").cloned();
    if let Some(rel) = relationship.as_mut() {
        if let Some(target) = get_s(rel, "target").map(|t| t.to_string()) {
            let mut rel_dims = rel.get("values").cloned().unwrap_or(Json::Object(Map::new()));
            if let Some(obj) = rel_dims.as_object_mut() {
                obj.insert("target".to_string(), json!(target));
            }
            current_dimensions.as_object_mut().unwrap().insert("relationship".to_string(), rel_dims);
            for bond in arr(card.get("relationships").unwrap_or(&Json::Null)) {
                if bond.is_object() && get_s(bond, "other") == Some(target.as_str()) {
                    let mut ctx = Map::new();
                    for key in ["dynamic", "notes"] {
                        if let Some(v) = bond.get(key) {
                            ctx.insert(key.to_string(), v.clone());
                        }
                    }
                    if !ctx.is_empty() {
                        rel.as_object_mut().unwrap().insert("card_context".to_string(), Json::Object(ctx));
                    }
                    break;
                }
            }
        }
    }
    let rel_expects = relevant_expectations(
        config.get("expectations").unwrap_or(&Json::Object(Map::new())),
        &event,
        &Json::Array(recent.clone()),
        RECENT_LIMIT,
    );
    let mut forecasts = Map::new();
    if let Some(expect_obj) = rel_expects.as_object() {
        for topic in expect_obj.keys() {
            let forecast = contextual_forecast(config, topic, &current_dimensions);
            forecasts.insert(topic.clone(), forecast.unwrap_or(Value::Null));
        }
    }
    if event.get("expectation").is_some() {
        let topic = crate::topic_key(event.get("topic").unwrap_or(&Json::Null))?;
        forecasts.insert(topic, event["expectation"].clone());
    }
    let mut rel_target = relationship.as_ref().and_then(|r| get_s(r, "target").map(|t| t.to_string()));
    if rel_target.is_none() {
        rel_target = resolve_relationship_target(&event, None);
    }
    let mut recall_event = event.clone();
    let mut recall_stimulus = stimulus.clone();
    let reflecting = get_s(&event, "kind") != Some("incoming") && get_s(&tick["next_history"], "activity") != Some("sleeping");
    if reflecting {
        let trigger = full_recent.iter().rev().find(|entry| get_s(entry, "status") == Some("resolved"));
        if let Some(trigger) = trigger {
            if get_s(&trigger["event"], "kind") != Some("idle") {
                let mut rev = trigger["event"].clone();
                let decision = trigger["decision"].clone();
                let mut parts: Vec<String> = Vec::new();
                for text in [get_s(&rev, "context"), get_s(&decision, "action"), get_s(&decision, "outcome")] {
                    if let Some(t) = text.filter(|t| !t.trim().is_empty()) {
                        parts.push(t.to_string());
                    }
                }
                rev.as_object_mut().unwrap().insert("context".to_string(), json!(parts.join(" ")));
                recall_stimulus = rev.get("stimulus").cloned().unwrap_or(Json::Object(Map::new()));
                rel_target = resolve_relationship_target(&rev, None);
                recall_event = rev;
            }
        }
    }
    let sensory_cues: Vec<String> = arr(tick.pointer("/golem_meta/sensory_memory_cues").unwrap_or(&Json::Null))
        .iter()
        .filter_map(|c| s(c).map(|x| x.to_string()))
        .collect();
    let mut search_sensory_cues = sensory_cues.clone();
    if let Some(pending) = config["history"].get("pending_memory_recall") {
        if let Some(pending_at) = get_s(pending, "at") {
            if let Ok(pending_dt) = parse_event_time_str(pending_at) {
                let elapsed = (at - pending_dt).num_seconds() as f64;
                if elapsed <= MEMORY_FOLLOW_UP_SECONDS {
                    let mut merged: Vec<String> = search_sensory_cues.clone();
                    for c in arr(pending.get("sensory_cues").unwrap_or(&Json::Null)).iter().filter_map(|c| s(c).map(|x| x.to_string())) {
                        if !merged.contains(&c) {
                            merged.push(c);
                        }
                    }
                    search_sensory_cues = merged;
                }
            }
        }
        let deliberate: Vec<String> = arr(pending.get("deliberate_cues").unwrap_or(&Json::Null))
            .iter()
            .filter_map(|c| s(c).map(|x| x.to_string()))
            .collect();
        if !deliberate.is_empty() {
            let mut stim_obj = recall_stimulus.as_object().cloned().unwrap_or_default();
            let mut cues: Vec<Value> = arr(stim_obj.get("memory_cues").unwrap_or(&Value::Null)).to_vec();
            for c in deliberate {
                cues.push(json!(c));
            }
            stim_obj.insert("memory_cues".to_string(), Json::Array(cues));
            recall_stimulus = Json::Object(stim_obj);
            let mut rev = recall_event.as_object().cloned().unwrap_or_default();
            rev.insert("stimulus".to_string(), recall_stimulus.clone());
            recall_event = Json::Object(rev);
        }
    }
    let mut merged_memories: Vec<Json> = Vec::new();
    let mut seen_mem_ids: HashSet<String> = HashSet::new();
    let mut recall_parts: Vec<Json> = Vec::new();
    recall_parts.extend(arr(tick.get("recalled_memories").unwrap_or(&Json::Null)).to_vec());
    recall_parts.extend(recall_stored_memories(
        conn,
        &recall_event,
        Some(&recall_stimulus),
        if reflecting { 3 } else { 8 },
        state.get("memories").zip(get_s(&state, "_memory_version")),
        Some(&crate::py_isoformat(at)),
        &search_sensory_cues,
    )?);
    recall_parts.extend(recall_past_episodes(
        conn,
        &recall_event,
        crate::py_timestamp(at) - ACTIVE_MEMORY_WINDOW_SECONDS,
        Some(crate::py_timestamp(at - Duration::days(RECENT_MEMORY_DAYS as i64))),
        rel_target.as_deref(),
        if reflecting { 2 } else { 4 },
        500,
        &search_sensory_cues,
    )?);
    for mem in recall_parts {
        if let Some(id) = get_s(&mem, "id").map(|s| s.to_string()) {
            if !seen_mem_ids.insert(id) {
                continue;
            }
        }
        merged_memories.push(mem);
    }
    let last_contact = last_incoming(conn, crate::py_timestamp(at), None)?;
    let elapsed_seconds = tick.pointer("/golem_meta/elapsed_ms").and_then(|v| v.as_f64()).unwrap_or(0.0) / 1000.0;
    // Exact seconds plus a humanized reading and a subjective estimate: models
    // misjudge raw durations, so the packet carries both ("5 minutes" vs "an hour").
    let time_scale = subjective_time_scale(&tick["psychosomatic_snapshot"]);
    let at_iso = crate::py_isoformat(at);
    let mut scene_time = Map::new();
    scene_time.insert("elapsed_seconds".to_string(), json!(elapsed_seconds));
    scene_time.insert("elapsed".to_string(), json!(human_duration(elapsed_seconds)));
    scene_time.insert("subjective_elapsed".to_string(), json!(human_duration(elapsed_seconds * time_scale)));
    scene_time.insert("time_scale".to_string(), json!(time_scale));
    // A wall clock, when the character's home timezone is known (runtime
    // config wins over the card, so a host can relocate a character without
    // editing her card). Gaps alone collapse a rapid batch of messages
    // describing hours of scenes into "moments" with no time of day.
    let timezone_name = get_s(config, "timezone")
        .map(|s| s.to_string())
        .or_else(|| get_s(&card, "timezone").map(|s| s.to_string()));
    if let Some(tz) = timezone_name {
        let clock = crate::local_clock(at, &tz)?;
        for (k, v) in clock {
            scene_time.insert(k, v);
        }
    }
    if let Some(last) = &last_contact {
        let gap = crate::py_timestamp(at) - last["due"].as_f64().unwrap_or(0.0);
        scene_time.insert("seconds_since_last_incoming".to_string(), json!(gap));
        scene_time.insert("since_last_incoming".to_string(), json!(human_duration(gap)));
        scene_time.insert("subjective_since_last_incoming".to_string(), json!(human_duration(gap * time_scale)));
    }
    if get_s(&event, "kind") == Some("incoming") {
        if let Some(target) = &rel_target {
            if let Some(previous) = last_incoming(conn, crate::py_timestamp(at), Some(target))? {
                let gap = crate::py_timestamp(at) - previous["due"].as_f64().unwrap_or(0.0);
                let mut prev = Map::new();
                prev.insert("event_id".to_string(), previous["id"].clone());
                prev.insert(
                    "at".to_string(),
                    DateTime::<Utc>::from_timestamp_micros((previous["due"].as_f64().unwrap_or(0.0) * 1_000_000.0).round() as i64)
                        .map(|d| crate::py_isoformat(d))
                        .unwrap_or_default()
                        .into(),
                );
                prev.insert("elapsed_seconds".to_string(), json!(gap));
                prev.insert("elapsed".to_string(), json!(human_duration(gap)));
                prev.insert("subjective_elapsed".to_string(), json!(human_duration(gap * time_scale)));
                if let Some(topic) = previous.get("topic").filter(|t| !t.is_null()) {
                    prev.insert("topic".to_string(), topic.clone());
                }
                scene_time.insert("previous_contact".to_string(), Json::Object(prev));
            }
        }
    }
    let drift_map = simulacra_voice::analyze_voice_drift(&full_recent, Some(&card), 6);
    let voice_drift: Option<Json> =
        if drift_map.is_empty() { None } else { Some(Json::Object(drift_map)) };
    let mut request = Map::new();
    if let Some(cid) = get_s(config, "character_id") {
        request.insert("character_id".to_string(), json!(cid));
    }
    if let Some(rel) = &relationship {
        request.insert("relationship_state".to_string(), rel.clone());
    }
    request.insert("identity_anchor".to_string(), build_identity_anchor(&card, &state));
    request.insert("voice_contract".to_string(), simulacra_voice::build_voice_contract(&card));
    request.insert(
        "voice_guidance".to_string(),
        simulacra_voice::build_voice_guidance(&card, &tick["psychosomatic_snapshot"], rel_target.as_deref(), voice_drift.as_ref()),
    );
    if let Some(dialect) = config.get("dialect") {
        request.insert("dialect".to_string(), dialect.clone());
    }
    request.insert("event".to_string(), event.clone());
    request.insert("at".to_string(), json!(at_iso));
    request.insert("scene_time".to_string(), Json::Object(scene_time));
    if !merged_memories.is_empty() {
        request.insert("recalled_memories".to_string(), json!(merged_memories));
    }
    if !sensory_cues.is_empty() {
        request.insert("sensory_memory_cues".to_string(), json!(sensory_cues));
    }
    request.insert("tick".to_string(), compact_tick);
    let mut character = Map::new();
    for key in ["card", "slug", "log"] {
        if let Some(v) = config.get(key) {
            character.insert(key.to_string(), v.clone());
        }
    }
    request.insert("character".to_string(), Json::Object(character));
    request.insert("expectations".to_string(), rel_expects);
    request.insert("situational_expectations".to_string(), Json::Object(forecasts));
    request.insert(
        "motivations".to_string(),
        goals::current_motivations(
            card.get("motivations").unwrap_or(&Json::Object(Map::new())),
            config.get("motivation_changes").unwrap_or(&Json::Object(Map::new())),
        ),
    );
    request.insert("motivation_evidence".to_string(), config.get("motivation_evidence").cloned().unwrap_or(Json::Object(Map::new())));
    request.insert("incentives".to_string(), card.get("incentives").cloned().unwrap_or(Json::Object(Map::new())));
    request.insert("goals".to_string(), card.get("goals").cloned().unwrap_or(Json::Object(Map::new())));
    request.insert(
        "goal_updates".to_string(),
        durable.as_ref().and_then(|d| d.get("goal_updates")).cloned().unwrap_or(Json::Object(Map::new())),
    );
    request.insert("current_goals".to_string(), tick.get("current_goals").cloned().unwrap_or(Json::Object(Map::new())));
    request.insert("goal_evidence".to_string(), config.get("goal_evidence").cloned().unwrap_or(Json::Object(Map::new())));
    request.insert("recent".to_string(), json!(recent));
    request.insert("active_memory_window_seconds".to_string(), json!(ACTIVE_MEMORY_WINDOW_SECONDS));
    if let Some(page) = config.as_object_mut().unwrap().remove("notebook_page") {
        request.insert("notebook_page".to_string(), page);
    }
    request.insert(
        "physical_intensity".to_string(),
        json!(physical_intensity(&tick["psychosomatic_snapshot"]["autonomic_state"])),
    );
    if let Some(dream_offer) = crate::dreams::opportunity(conn, config, &tick, state.get("memories").unwrap_or(&Json::Object(Map::new())))? {
        request.insert("dream_opportunity".to_string(), dream_offer);
    }
    if get_s(&tick["next_history"], "activity") != Some("sleeping") {
        let waking_trace = config
            .get("waking_dream")
            .cloned()
            .filter(|w| w.as_object().map(|o| !o.is_empty()).unwrap_or(false))
            .unwrap_or_else(|| crate::dreams::recollection(config.get("sleep_dream").unwrap_or(&Json::Object(Map::new()))));
        if waking_trace.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
            request.insert("waking_dream".to_string(), waking_trace);
        }
    }
    if let Some(due_id) = get_s(&event, "activity_due") {
        let activity_row = conn
            .query_row("SELECT status FROM activities WHERE id=?", params![due_id], |r| r.get::<_, String>(0))
            .optional()?;
        if matches!(activity_row, Some(status) if status == "active") {
            conn.execute("UPDATE activities SET status='due' WHERE id=?", params![due_id])?;
        }
    }
    let request_activity = active_activity(conn)?;
    request.insert("activity".to_string(), request_activity.clone().unwrap_or(Json::Object(Map::new())));
    if config.get("behavior_settings").is_some() {
        let mut rel_baselines = Map::new();
        for bond in arr(card.get("relationships").unwrap_or(&Json::Null)) {
            if bond.is_object() {
                if let Some(other) = get_s(bond, "other") {
                    let mut values = Map::new();
                    for (k, v) in bond.as_object().unwrap() {
                        if !["other", "dynamic", "notes"].contains(&k.as_str()) {
                            values.insert(k.clone(), v.clone());
                        }
                    }
                    rel_baselines.insert(other.to_string(), Json::Object(values));
                }
            }
        }
        let mut cue_parts: Vec<String> = vec![message_text(&event)];
        for memory in &merged_memories {
            if let Some(summary) = get_s(memory, "summary") {
                cue_parts.push(summary.to_string());
            }
        }
        let cues = cue_parts.join(" ");
        let mut behavior_context = crate::behavior::context(
            conn,
            config,
            &event,
            &tick["psychosomatic_snapshot"]["autonomic_state"],
            request_activity.as_ref(),
            rel_target.as_deref(),
            now,
            &cues,
            Some(&Json::Object(rel_baselines)),
        )?;
        if get_s(&event, "kind") != Some("incoming") && get_s(&tick["next_history"], "activity") != Some("sleeping") {
            let interests: Vec<String> = arr(request.get("identity_anchor").and_then(|a| a.get("pleasure_sources")).unwrap_or(&Json::Null))
                .iter()
                .filter_map(|v| s(v).filter(|t| !t.trim().is_empty()).map(|t| t.to_string()))
                .take(4)
                .collect();
            let mut projects = Vec::new();
            if let Some(goals_obj) = request.get("current_goals").and_then(|g| g.as_object()) {
                for (key, goal) in goals_obj {
                    if goal.get("status").and_then(|s| s.as_str()).unwrap_or("active") == "active" {
                        if let Some(objective) = get_s(goal, "objective") {
                            projects.push(json!({"id": key, "objective": objective}));
                            if projects.len() == 4 {
                                break;
                            }
                        }
                    }
                }
            }
            if !interests.is_empty() {
                behavior_context.as_object_mut().unwrap().insert("interests".to_string(), json!(interests));
            }
            if !projects.is_empty() {
                behavior_context.as_object_mut().unwrap().insert("projects".to_string(), json!(projects));
            }
        }
        request.insert("behavior_context".to_string(), behavior_context);
    }
    let activity = request.get("activity").cloned().unwrap_or(Json::Object(Map::new()));
    if get_s(&tick["next_history"], "activity") == Some("sleeping")
        && get_s(&activity, "state") == Some("sleeping")
        && get_s(&activity, "status") == Some("due")
        && get_s(&activity, "due_event_id") == get_s(&event, "id")
    {
        let trace = crate::dreams::recollection(config.get("sleep_dream").unwrap_or(&Json::Object(Map::new())));
        if trace.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
            let mut trace = trace.as_object().cloned().unwrap();
            trace.insert("at".to_string(), json!(at_iso));
            request.insert("waking_dream".to_string(), Json::Object(trace));
        }
    }
    request.insert(
        "behavior_guidance".to_string(),
        json!({
            "affect_and_action": "Golem has calculated the emotion values. Choose what, if anything, to do or show.",
            "identity_first_rule": "Use identity_anchor as your starting voice. Choose how to speak or show what the body feels. Your dialect is a current preference. Vary your expression for the listener and moment. To adopt or revise a lasting dialect, return dialect as a short description in your decision. Omit it to keep your preference or return null to clear it. Access only recalled_memories surfaced for this turn; do not load full log history into context. Avoid therapist-style paraphrasing, validation fillers, or repeating ambient somatic cues.",
            "enforcement_rules": {
                "identity_lock": [
                    "YOU ARE THE CHARACTER IN identity_anchor. You are NOT an AI assistant, therapist, coach, or narrator.",
                    "DO NOT break character, acknowledge being an AI/model, or reference prompts, logs, snapshots, or system rules.",
                    "DO NOT default to generic helpful, validating, or clinical/therapy language. Speak from the character's voice, motivations, and cognitive_bias.",
                ],
                "hard_bans": [
                    "STRICTLY OBEY every item in identity_anchor.voice.hard_bans. Any violation is NOT ALLOWED.",
                    "If a draft violates hard_bans, stop and rewrite it from voice.baseline and generative_stance before outputting.",
                ],
                "anti_echo_and_presence": [
                    "DO NOT echo, repeat, or paraphrase the user's words back as a conversational crutch.",
                    "DO NOT hold or summarize the whole conversation history. React to what is happening NOW inside the active 2-hour window and current tick.",
                ],
                "memory_and_state_boundaries": [
                    "ONLY reference memories in recent (last 2 hours) or explicitly surfaced recalled_memories for this turn.",
                    "DO NOT load full log history and DO NOT invent or backfill unretrieved memories; if not recalled, admit not recalling or deflect in character.",
                    "DO NOT contradict the current Golem psychosomatic_snapshot or active activities.",
                ],
                "pre_output_check": [
                    "Before finalizing any reply, verify silently:",
                    "1. Does this sound like THIS character specifically, rather than a generic helpful LLM?",
                    "2. Did I avoid echoing the user and instead react from my own stance?",
                    "3. Did I obey all hard_bans and memory/Golem boundaries?",
                    "If any check fails, discard and rewrite.",
                ],
            },
            "body_pressure_is_not_an_action_order": true,
            "avoid_automatic_echo_or_repetition": "Hunger, fatigue, and stress describe bodily pressure; they do not require repeating an action or mirroring the user's words, phrasing, movement, or behavior. Repeat or mirror only when the character has an independent, context-supported reason. If a prior action made no progress, choose a different response, defer, or explain the obstacle.",
            "recent_action_pattern": repeated_action_pattern(&full_recent, RECENT_LIMIT),
            "recent_reply_pattern": repeated_reply_pattern(&full_recent, RECENT_LIMIT),
            "voice_drift": voice_drift.unwrap_or(Value::Null),
        }),
    );
    // Surface needs as observations for Simulacra. These are prompts for
    // appraisal, never automatic action orders or claims about available food.
    let body = &tick["psychosomatic_snapshot"]["autonomic_state"];
    let pressing = pressing_needs(body);
    let mut maintenance = Map::new();
    for key in ["last_wake_at", "last_wake_event_id", "hours_since_wake"] {
        if let Some(v) = tick["next_history"].get(key) {
            maintenance.insert(key.to_string(), v.clone());
        }
    }
    for key in ["hunger", "fatigue", "sleep_debt", "activity"] {
        if let Some(v) = body.get(key) {
            maintenance.insert(key.to_string(), v.clone());
        }
    }
    // Wired to the pressure bands: this flag finally means "a need is being
    // felt now", instead of a value that never fired.
    maintenance.insert("suggested_evaluation".to_string(), json!(!pressing.is_empty()));
    request.insert("maintenance_needs".to_string(), Json::Object(maintenance.clone()));
    let echo = body_echo(&full_recent, at);
    if !echo.is_empty() {
        request.insert("body_echo".to_string(), json!(echo));
    }
    if !pressing.is_empty() {
        request.insert("pressing_needs".to_string(), json!(pressing));
        maintenance.insert("pressing".to_string(), json!(arr(request.get("pressing_needs").unwrap_or(&Json::Null)).iter().filter_map(|p| get_s(p, "need").map(|n| n.to_string())).collect::<Vec<_>>()));
        request.insert("maintenance_needs".to_string(), Json::Object(maintenance));
    }
    // Operator surface: remember when each need became pressing so `status` can
    // flag the ones that stayed pressing too long.
    let mut since: HashMap<String, String> = config
        .get("pressing_since")
        .and_then(|p| p.as_object())
        .map(|o| o.iter().filter_map(|(k, v)| s(v).map(|x| (k.clone(), x.to_string()))).collect())
        .unwrap_or_default();
    for item in &pressing {
        if let Some(need) = get_s(item, "need") {
            since.entry(need.to_string()).or_insert_with(|| at_iso.clone());
        }
    }
    let pressing_names: HashSet<&str> = arr(request.get("pressing_needs").unwrap_or(&Json::Null)).iter().filter_map(|p| get_s(p, "need")).collect();
    since.retain(|need, _| pressing_names.contains(need.as_str()));
    if since.is_empty() {
        config.as_object_mut().unwrap().remove("pressing_since");
    } else {
        config.as_object_mut().unwrap().insert(
            "pressing_since".to_string(),
            Json::Object(since.into_iter().map(|(k, v)| (k, json!(v))).collect()),
        );
    }
    let learned = relevant_learned_observations(conn, &event, RECENT_LIMIT)?;
    if event.get("topic").is_some() || !learned.is_empty() {
        request.insert("learned".to_string(), json!(learned));
    }
    if let Some(shelf) = crate::reading::shelf_payload(config) {
        request.insert("reading_shelf".to_string(), shelf);
    }
    let passage = crate::reading::chunk_for(config, request.get("activity"), get_s(&tick["next_history"], "activity") == Some("sleeping"))?;
    if let Some(passage) = passage {
        request.insert("reading".to_string(), passage);
    }
    let mut request = Json::Object(request);
    if request.get("behavior_context").is_some() {
        let mut observations: Option<Vec<String>> = None;
        if world_snapshot.is_some() || config.get("world_results").is_some() {
            let mut available = crate::world::inventory(world_snapshot.unwrap_or(&Json::Object(Map::new())))?;
            if let Some(snapshot) = world_snapshot {
                let inventory = crate::world::inventory(snapshot)?;
                observations = Some(
                    arr(&inventory.get("observations").cloned().unwrap_or(Json::Array(vec![])))
                        .iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect(),
                );
            }
            let mut branches: std::collections::HashSet<String> = std::collections::HashSet::new();
            if get_s(config, "character_id").is_some() && get_s(&tick["next_history"], "activity") != Some("sleeping") {
                let capabilities: std::collections::HashSet<String> = arr(
                    &config.pointer("/behavior_settings/capabilities").cloned().unwrap_or(Json::Array(vec![])),
                )
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect();
                if let Some(possibilities) = request.pointer("/behavior_context/possibilities").and_then(|p| p.as_array()) {
                    for item in possibilities {
                        if get_b(item, "available") == Some(true) {
                            if let Some(id) = get_s(item, "id") {
                                if capabilities.contains(id) {
                                    branches.insert(id.to_string());
                                }
                            }
                        }
                    }
                }
            }
            if let Some(tools) = available.get("tools").and_then(|t| t.as_array()) {
                let filtered: Vec<Json> = tools
                    .iter()
                    .filter(|tool| get_s(tool, "branch").map(|b| branches.contains(b)).unwrap_or(false))
                    .cloned()
                    .collect();
                available.as_object_mut().unwrap().insert("tools".to_string(), Json::Array(filtered));
            }
            let recent_json = request.get("recent").cloned().unwrap_or(Json::Array(vec![]));
            let mut recent_action_ids: std::collections::HashSet<String> = arr(&recent_json)
                .iter()
                .filter_map(|item| item.pointer("/behavior_resolution/action_id").and_then(|v| v.as_str()).map(String::from))
                .collect();
            if let Some(result) = event.get("world_result") {
                if let Some(id) = get_s(result, "action_id") {
                    recent_action_ids.insert(id.to_string());
                }
            }
            let results: Vec<Json> = arr(&config.get("world_results").cloned().unwrap_or(Json::Array(vec![])))
                .iter()
                .filter(|entry| get_s(entry, "action_id").map(|id| !recent_action_ids.contains(id)).unwrap_or(false))
                .cloned()
                .collect();
            if !results.is_empty() {
                available.as_object_mut().unwrap().insert("results".to_string(), Json::Array(results));
            }
            request.as_object_mut().unwrap().insert("world".to_string(), available);
        }
        crate::drives::advance(config, &mut request, &tick["psychosomatic_snapshot"], observations);
    }
    let actions = crate::world::outstanding(conn, config)?;
    crate::focus::prepare(config, &mut request, &actions);
    crate::initiative::prepare(config, &mut request, &actions);
    if let (Some(pursuit_result), confirmed) = crate::initiative::result(conn, &event, request.get("activity"))? {
        request
            .as_object_mut()
            .unwrap()
            .insert("initiative_result".to_string(), pursuit_result);
        request
            .as_object_mut()
            .unwrap()
            .insert("initiative_result_confirmed".to_string(), json!(confirmed));
    }
    let request_map = request.as_object().cloned().unwrap_or_default();
    let mut request = request_map;
    if let Some(surfaced) = residue::relevant_for_event(
        conn,
        &event,
        request.get("current_goals").unwrap_or(&Json::Object(Map::new())),
        &at_iso,
    )? {
        request.insert("decision_residue".to_string(), surfaced);
    }
    config.as_object_mut().unwrap().insert("history".to_string(), tick["next_history"].clone());
    let idle_seconds = get_f(config, "idle_seconds").unwrap_or(900.0);
    config.as_object_mut().unwrap().insert("idle_at".to_string(), json!(crate::py_timestamp(now + Duration::seconds(idle_seconds as i64))));
    // Periodic database compression: archive resolved requests at most once per
    // compaction interval (default 48h) and checkpoint the WAL.
    maybe_compact_database(conn, config, at)?;
    conn.execute("UPDATE runtime SET data = ? WHERE id = 1", params![serde_json::to_string(&*config)?])?;
    let request = Json::Object(request);
    conn.execute(
        "UPDATE events SET status = 'pending', request = ? WHERE id = ?",
        params![serde_json::to_string(&request)?, get_s(&event, "id").unwrap_or("")],
    )?;
    Ok(json!({"status": "pending", "id": get_s(&event, "id").unwrap_or("")}))
}

/// Build and insert the idle/behavior-timer event; returns (event, at).
fn idle_event(conn: &Connection, config: &mut Json, row_due: Option<f64>, now: DateTime<Utc>, autonomous: bool) -> Result<(Json, DateTime<Utc>)> {
    let at = match row_due {
        Some(due) => DateTime::<Utc>::from_timestamp_micros((due * 1_000_000.0).round() as i64).unwrap_or(now),
        None => now,
    };
    let at_iso = crate::py_isoformat(at);
    let mut event = json!({"id": format!("idle:{at_iso}"), "kind": "idle"});
    if autonomous {
        event.as_object_mut().unwrap().insert("trigger".to_string(), json!("behavior_timer"));
        let interval = config
            .pointer("/behavior_settings/interval_seconds")
            .and_then(|v| v.as_i64())
            .unwrap_or(crate::behavior::DEFAULT_INTERVAL_SECONDS as i64);
        config.as_object_mut().unwrap().insert("behavior_due_at".to_string(), json!((crate::py_timestamp(now)) + interval as f64));
    }
    conn.execute(
        "INSERT INTO events (id, due, input) VALUES (?, ?, ?)",
        params![get_s(&event, "id").unwrap_or(""), crate::py_timestamp(at), serde_json::to_string(&event)?],
    )?;
    Ok((event, at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use serde_json::json;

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
            "behavior_settings": {"interval_seconds": 3600},
        });
        conn.execute("INSERT INTO runtime VALUES (1, ?)", params![serde_json::to_string(&config).unwrap()]).unwrap();
        conn
    }

    #[test]
    fn behavior_deadline_floors_at_last_event() {
        let config = json!({"behavior_due_at": 100.0, "history": {"last_event_at": "2024-01-01T01:00:00Z"}});
        let d = behavior_deadline(&config).unwrap();
        assert!(d >= 1704067200.0);
        let none_cfg = json!({"history": {}});
        assert!(behavior_deadline(&none_cfg).is_none());
    }

    #[test]
    fn next_queued_event_orders_incoming_first() {
        let conn = test_conn();
        let now = crate::parse_event_time_str("2024-01-01T01:00:00Z").unwrap();
        let e1 = json!({"id": "world:1", "kind": "world"});
        let e2 = json!({"id": "in:1", "kind": "incoming"});
        conn.execute("INSERT INTO events (id, due, input) VALUES ('world:1', 1704067200, ?)", params![serde_json::to_string(&e1).unwrap()]).unwrap();
        conn.execute("INSERT INTO events (id, due, input) VALUES ('in:1', 1704067200, ?)", params![serde_json::to_string(&e2).unwrap()]).unwrap();
        let row = next_queued_event(&conn, now).unwrap().unwrap();
        assert_eq!(row["id"], json!("in:1"));
        // Nothing due yet.
        let early = crate::parse_event_time_str("2023-12-31T23:59:59Z").unwrap();
        assert!(next_queued_event(&conn, early).unwrap().is_none());
    }

    #[test]
    fn wake_status_reports_idle_and_ready() {
        let conn = test_conn();
        let now = crate::parse_event_time_str("2024-01-01T00:10:00Z").unwrap();
        let config: Json = serde_json::from_str(&conn.query_row("SELECT data FROM runtime WHERE id=1", [], |r| r.get::<_, String>(0)).unwrap()).unwrap();
        // idle_at = 0 -> due now, so ready with idle_timer.
        let status = wake_status(&conn, &config, now).unwrap();
        assert_eq!(status["status"], json!("ready"));
        assert_eq!(status["reason"], json!("idle_timer"));
        // Pending event short-circuits.
        conn.execute("INSERT INTO events (id, due, input, status) VALUES ('p1', 0, '{}', 'pending')", []).unwrap();
        let status = wake_status(&conn, &config, now).unwrap();
        assert_eq!(status["reason"], json!("pending_decision"));
    }
}
