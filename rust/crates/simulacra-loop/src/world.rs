//! Trusted host inventory and receipts for effects outside the simulation
//! (port of `golem_loop_modules/world.py`, Simulacra@4ffa0a6).

use crate::behavior::{identifier, short_text, BASE};
use crate::{arr, get_s, Json, LoopError, Result};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Map};
use std::collections::BTreeSet;

pub const RESULTS: &[&str] = &["completed", "unavailable", "blocked", "failed", "unknown"];
pub const QUEUE_LIMIT: usize = 16;
pub const RECEIPT_PREFIX: &str = "world-result:";

fn invalid(msg: &str) -> LoopError {
    LoopError::invalid(msg)
}

/// Validate a host world snapshot: tools plus optional observations.
pub fn inventory(snapshot: &Json) -> Result<Json> {
    let Some(obj) = snapshot.as_object() else {
        return Err(invalid("World inventory requires tools and optional observations"));
    };
    let extra: Vec<&String> = obj.keys().filter(|k| !["tools", "observations"].contains(&k.as_str())).collect();
    if !extra.is_empty() {
        return Err(invalid("World inventory requires tools and optional observations"));
    }
    let observations_default = Json::Array(vec![]);
    let observations = snapshot.get("observations").unwrap_or(&observations_default);
    let tools_default = Json::Array(vec![]);
    let tools = snapshot.get("tools").unwrap_or(&tools_default);
    let obs_arr = observations.as_array().ok_or_else(|| invalid("World observations must be a list of at most 16 items"))?;
    if obs_arr.len() > 16 {
        return Err(invalid("World observations must be a list of at most 16 items"));
    }
    let tool_arr = tools.as_array().ok_or_else(|| invalid("World tools must be a list of at most 32 items"))?;
    if tool_arr.len() > 32 {
        return Err(invalid("World tools must be a list of at most 32 items"));
    }
    let mut registered: Vec<Json> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for tool in tool_arr {
        let Some(tobj) = tool.as_object() else {
            return Err(invalid("Each world tool needs id, branch, and description"));
        };
        if tobj.keys().map(|k| k.as_str()).collect::<BTreeSet<_>>() != ["branch", "description", "id"].into_iter().collect() {
            return Err(invalid("Each world tool needs id, branch, and description"));
        }
        let tool_id = identifier(tool.get("id").unwrap_or(&Json::Null), "World tool")?;
        let branch = get_s(tool, "branch").ok_or_else(|| invalid("World tools need a unique ID and an ordinary action branch"))?;
        if !seen.insert(tool_id.clone())
            || !BASE.contains_key(branch)
            || branch == "contact"
            || branch == "inactive"
        {
            return Err(invalid("World tools need a unique ID and an ordinary action branch"));
        }
        short_text(tool.get("description").unwrap_or(&Json::Null), "World tool description", 500)?;
        registered.push(tool.clone());
    }
    let mut out = Map::new();
    out.insert("tools".to_string(), Json::Array(registered));
    out.insert(
        "observations".to_string(),
        Json::Array(
            obs_arr
                .iter()
                .map(|item| short_text(item, "World observation", 500))
                .collect::<Result<Vec<String>>>()?
                .into_iter()
                .map(Json::String)
                .collect(),
        ),
    );
    Ok(Json::Object(out))
}

/// Validate a model choice against the inventory frozen with this turn.
pub fn select(config: &Json, request: &Json, decision: &Json) -> Result<Option<Json>> {
    let choice = decision.get("behavior").cloned().unwrap_or(Json::Null);
    let choice_obj = choice.as_object().cloned().unwrap_or_default();
    if !choice_obj.contains_key("tool_call") {
        return Ok(None);
    }
    let call = &choice_obj["tool_call"];
    let call_keys: BTreeSet<&str> = call.as_object().map(|o| o.keys().map(|k| k.as_str()).collect()).unwrap_or_default();
    let choice_keys: BTreeSet<&str> = choice_obj.keys().map(|k| k.as_str()).collect();
    let allowed_choice_keys: BTreeSet<&str> = ["branch", "choice", "reason", "tool_call", "opportunity", "expectation"].into_iter().collect();
    if get_s(&choice, "choice") != Some("select")
        || get_s(&request["tick"]["next_history"], "activity") == Some("sleeping")
        || choice_keys.difference(&allowed_choice_keys).next().is_some()
        || !call.is_object()
        || call_keys != ["arguments", "id"].into_iter().collect()
        || !call.get("id").map(|v| v.is_string()).unwrap_or(false)
        || !call.get("arguments").map(|v| v.is_object()).unwrap_or(false)
    {
        return Err(invalid("While awake, select an available world tool using its branch, ID, and arguments"));
    }
    let world_tools = request.get("world").and_then(|w| w.get("tools")).cloned().unwrap_or(Json::Array(vec![]));
    let available = arr(&world_tools);
    let call_id = get_s(call, "id").unwrap_or("");
    let branch = get_s(&choice, "branch").unwrap_or("");
    if !available.iter().any(|t| get_s(t, "id") == Some(call_id) && get_s(t, "branch") == Some(branch)) {
        return Err(invalid("Choose an available world tool and its matching branch"));
    }
    let arguments = serde_json::to_string(call.get("arguments").unwrap_or(&Json::Null))
        .map_err(|_| invalid("World tool arguments must be finite JSON"))?;
    if arguments.len() > 16000 {
        return Err(invalid("World tool arguments exceed 16000 bytes"));
    }
    let mut allowed: BTreeSet<&str> = ["behavior", "body_check", "character_id", "focus", "id", "need_deferral"].into_iter().collect();
    if get_s(&request["event"], "kind") == Some("incoming") {
        allowed.extend(["presentation", "reply"]);
    }
    let decision_keys: BTreeSet<&str> = decision.as_object().map(|o| o.keys().map(|k| k.as_str()).collect()).unwrap_or_default();
    if decision_keys.difference(&allowed).next().is_some() {
        return Err(invalid("Report world effects only after the host confirms the result"));
    }
    let character_id = get_s(config, "character_id").unwrap_or("");
    let queue_len = config.get("world_action_queue").and_then(|q| q.as_array()).map(|a| a.len()).unwrap_or(0);
    if character_id.is_empty() || queue_len >= QUEUE_LIMIT {
        return Err(invalid("The private world action queue is unavailable. Choose another way to proceed."));
    }
    let event_id = get_s(&request["event"], "id").unwrap_or("");
    Ok(Some(json!({
        "status": "tool_pending",
        "tool": call_id,
        "branch": branch,
        "action_id": format!("{character_id}:{event_id}"),
    })))
}

pub fn queue(db: &Connection, config: &mut Json, event_id: &str) -> Result<()> {
    let mut pending = config.get("world_action_queue").cloned().unwrap_or(Json::Array(vec![]));
    if let Some(arr) = pending.as_array_mut() {
        arr.push(json!(event_id));
    }
    db.execute(
        "UPDATE runtime SET data=json_set(data, '$.world_action_queue', json(?)) WHERE id=1",
        params![serde_json::to_string(&pending)?],
    )?;
    if let Some(obj) = config.as_object_mut() {
        obj.insert("world_action_queue".to_string(), pending);
    }
    Ok(())
}

fn rows(db: &Connection, config: &Json) -> Result<Vec<(String, Json, Json)>> {
    let queue = config.get("world_action_queue").cloned().unwrap_or(Json::Array(vec![]));
    let mut out = Vec::new();
    for event_id in arr(&queue) {
        let Some(event_id) = event_id.as_str() else { continue };
        let row = db.query_row(
            "SELECT decision, json_extract(request, '$.behavior_resolution') FROM events WHERE id=?",
            params![event_id],
            |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)),
        );
        let Ok((decision, resolution)) = row else { continue };
        if let (Some(decision), Some(resolution)) = (decision, resolution) {
            out.push((event_id.to_string(), serde_json::from_str(&decision)?, serde_json::from_str(&resolution)?));
        }
    }
    Ok(out)
}

fn update(db: &Connection, event_id: &str, result: &Json, status: &str, now: DateTime<Utc>, detail: Option<&str>) -> Result<Json> {
    let mut recorded = result.as_object().cloned().unwrap_or_default();
    recorded.insert("status".to_string(), json!(status));
    recorded.insert("changed_at".to_string(), json!(crate::py_isoformat(now)));
    if let Some(detail) = detail {
        recorded.insert("result".to_string(), json!(detail));
    }
    let recorded = Json::Object(recorded);
    db.execute(
        "UPDATE events SET request=json_set(request, '$.behavior_resolution', json(?)) WHERE id=?",
        params![serde_json::to_string(&recorded)?, event_id],
    )?;
    Ok(recorded)
}

fn remove(db: &Connection, config: &mut Json, event_id: &str) -> Result<()> {
    let remaining: Vec<Json> = arr(&config.get("world_action_queue").cloned().unwrap_or(Json::Array(vec![])))
        .into_iter()
        .filter(|item| item.as_str() != Some(event_id))
        .cloned()
        .collect();
    if let Some(obj) = config.as_object_mut() {
        obj.insert("world_action_queue".to_string(), Json::Array(remaining.clone()));
    }
    db.execute(
        "UPDATE runtime SET data=json_set(data, '$.world_action_queue', json(?)) WHERE id=1",
        params![serde_json::to_string(&remaining)?],
    )?;
    Ok(())
}

fn record_result(db: &Connection, config: &mut Json, result: &Json, event_id: &str, now: DateTime<Utc>) -> Result<()> {
    let action_id = get_s(result, "action_id").unwrap_or("");
    let history: Vec<Json> = arr(&config.get("world_results").cloned().unwrap_or(Json::Array(vec![])))
        .into_iter()
        .filter(|entry| get_s(entry, "action_id") != Some(action_id))
        .cloned()
        .collect();
    let mut kept = history;
    kept.truncate(7);
    kept.push(result.clone());
    if let Some(obj) = config.as_object_mut() {
        obj.insert("world_results".to_string(), Json::Array(kept.clone()));
    }
    db.execute(
        "UPDATE runtime SET data=json_set(data, '$.world_results', json(?)) WHERE id=1",
        params![serde_json::to_string(&Json::Array(kept))?],
    )?;
    // Work can finish while the character sleeps. Keep the result for the
    // next natural wake without interrupting a sleep she already chose.
    if get_s(&config["history"], "activity") == Some("sleeping") {
        return Ok(());
    }
    let last = get_s(&config["history"], "last_event_at");
    let due = match last {
        Some(last) => match crate::parse_event_time_str(last) {
            Ok(dt) => (dt.timestamp() as f64).max(crate::py_timestamp(now)),
            Err(_) => crate::py_timestamp(now),
        },
        None => crate::py_timestamp(now),
    };
    let status = get_s(result, "status").unwrap_or("");
    let receipt_id = format!("{RECEIPT_PREFIX}{event_id}:{status}");
    let receipt = json!({
        "id": receipt_id,
        "kind": "world",
        "at": crate::py_isoformat(chrono::DateTime::<Utc>::from_timestamp(due as i64, 0).unwrap_or(now)),
        "world_result": result,
    });
    db.execute(
        "INSERT OR IGNORE INTO events (id, due, input) VALUES (?, ?, ?)",
        params![receipt_id, due, serde_json::to_string(&receipt)?],
    )?;
    Ok(())
}

pub fn pending(db: &Connection, config: &Json) -> Result<bool> {
    Ok(rows(db, config)?.iter().any(|(_, _, result)| get_s(result, "status") == Some("tool_pending")))
}

pub fn outstanding(db: &Connection, config: &Json) -> Result<Vec<Json>> {
    Ok(rows(db, config)?.into_iter().map(|(_, _, result)| result).collect())
}

pub fn claim(db: &Connection, config: &mut Json, snapshot: &Json, now: DateTime<Utc>) -> Result<Option<Json>> {
    let available: BTreeSet<(String, String)> = inventory(snapshot)?
        .get("tools")
        .and_then(|t| t.as_array())
        .map(|tools| tools.iter().filter_map(|t| Some((get_s(t, "id")?.to_string(), get_s(t, "branch")?.to_string()))).collect())
        .unwrap_or_default();
    let capabilities: BTreeSet<String> = arr(&config.pointer("/behavior_settings/capabilities").cloned().unwrap_or(Json::Array(vec![])))
        .iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    let mut claimed = None;
    for (event_id, decision, result) in rows(db, config)? {
        if get_s(&result, "status") != Some("tool_pending") {
            continue;
        }
        let branch = get_s(&result, "branch").unwrap_or("").to_string();
        let tool = get_s(&result, "tool").unwrap_or("").to_string();
        if !capabilities.contains(&branch) || !available.contains(&(tool.clone(), branch.clone())) {
            let recorded = update(db, &event_id, &result, "unavailable", now, None)?;
            record_result(db, config, &recorded, &event_id, now)?;
            remove(db, config, &event_id)?;
            continue;
        }
        update(db, &event_id, &result, "tool_in_flight", now, None)?;
        let arguments = decision.pointer("/behavior/tool_call/arguments").cloned().unwrap_or(Json::Object(Map::new()));
        claimed = Some(json!({
            "id": get_s(&result, "action_id").unwrap_or(""),
            "tool": tool,
            "arguments": arguments,
        }));
        break;
    }
    Ok(claimed)
}

pub fn acknowledge(db: &Connection, config: &mut Json, confirmation: &Json, now: DateTime<Utc>) -> Result<Json> {
    let Some(obj) = confirmation.as_object() else {
        return Err(invalid("World result requires a valid action ID and terminal status"));
    };
    let keys: BTreeSet<&str> = obj.keys().map(|k| k.as_str()).collect();
    if !keys.is_subset(&["id", "result", "status"].into_iter().collect()) {
        return Err(invalid("World result requires a valid action ID and terminal status"));
    }
    let action_id = get_s(confirmation, "id").ok_or_else(|| invalid("World result requires a valid action ID and terminal status"))?;
    let status = get_s(confirmation, "status").ok_or_else(|| invalid("World result requires a valid action ID and terminal status"))?;
    let prefix = format!("{}:", get_s(config, "character_id").unwrap_or(""));
    if !action_id.starts_with(&prefix) || !RESULTS.contains(&status) {
        return Err(invalid("World result requires a valid action ID and terminal status"));
    }
    let detail = confirmation.get("result").cloned();
    if obj.contains_key("result") {
        short_text(&detail.clone().unwrap_or(Json::Null), "Observed world result", 1000)?;
    }
    if status == "completed" && detail.is_none() {
        return Err(invalid("A completed world action requires an observed result"));
    }
    let event_id = &action_id[prefix.len()..];
    let row = db.query_row(
        "SELECT json_extract(request, '$.behavior_resolution') FROM events WHERE id=?",
        params![event_id],
        |r| r.get::<_, Option<String>>(0),
    )?;
    let result: Json = match row {
        Some(raw) => serde_json::from_str(&raw)?,
        None => Json::Object(Map::new()),
    };
    if get_s(&result, "action_id") != Some(action_id) {
        return Err(invalid("Unknown world action"));
    }
    let same = get_s(&result, "status") == Some(status) && result.get("result").cloned() == detail;
    if !same {
        let current = get_s(&result, "status").unwrap_or("");
        if !["tool_in_flight", "unknown"].contains(&current) {
            return Err(invalid("Claim a world action before recording its result"));
        }
        let recorded = update(db, event_id, &result, status, now, detail.as_ref().and_then(|v| v.as_str()))?;
        record_result(db, config, &recorded, event_id, now)?;
        if status != "unknown" {
            remove(db, config, event_id)?;
        }
    }
    Ok(json!({"id": action_id, "status": status}))
}
