//! Port of `golem_memory.py` (cue keys, recall, add_memory, conversation intent).

use super::*;
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashSet};

/// cue_keys: normalized set of memory cues.
pub fn cue_keys(cues: &Json) -> Result<HashSet<String>> {
    if !matches!(cues, Value::Array(_)) {
        return Err(LoopError::invalid("Memory cues must be a list of nonempty strings"));
    }
    let mut out = HashSet::new();
    for cue in arr(cues) {
        match s(cue) {
            Some(c) if !c.trim().is_empty() => {
                out.insert(c.trim().to_lowercase());
            }
            _ => return Err(LoopError::invalid("Memory cues must be a list of nonempty strings")),
        }
    }
    Ok(out)
}

/// recall_memories: cue-matched authored memories.
pub fn recall_memories(memories: &Json, cues: &Json) -> Result<Vec<Json>> {
    let keys = cue_keys(cues)?;
    let mut out = Vec::new();
    for kind in ["detailed", "footnote", "dream"] {
        if let Some(entries) = get(memories, kind).and_then(|v| v.as_array()) {
            for entry in entries {
                if !matches!(entry, Value::Object(_)) {
                    continue;
                }
                if entry.get("id").is_none() || entry.get("summary").is_none() {
                    continue;
                }
                let entry_cues = cue_keys(&entry.get("cues").cloned().unwrap_or(Value::Null).or_empty_array())?;
                if !keys.is_disjoint(&entry_cues) {
                    out.push(json!({
                        "id": entry["id"], "summary": entry["summary"], "kind": kind,
                    }));
                }
            }
        }
    }
    Ok(out)
}

/// add_memory: append an approved memory to a durable log mapping.
pub fn add_memory(log_data: &mut Json, memory: &Json) -> Result<bool> {
    for field in ["id", "kind", "summary", "reason"] {
        match get(memory, field).and_then(s) {
            Some(v) if !v.trim().is_empty() => {}
            _ => {
                return Err(LoopError::invalid(
                    "An approved memory requires nonempty id, kind, summary, and reason strings",
                ))
            }
        }
    }
    let kind = get_s(memory, "kind").unwrap().trim().to_string();
    if !["detailed", "footnote", "dream"].contains(&kind.as_str()) {
        return Err(LoopError::invalid("Memory kind must be detailed, footnote, or dream"));
    }
    let cue_set = cue_keys(&memory.get("cues").cloned().unwrap_or(Value::Null).or_empty_array())?;
    let cues: Vec<String> = cue_set.into_iter().collect::<BTreeSet<_>>().into_iter().collect();
    if cues.is_empty() {
        return Err(LoopError::invalid("An approved memory requires at least one recall cue"));
    }
    let mem_id = get_s(memory, "id").unwrap().trim().to_string();
    let log_obj = log_data
        .as_object_mut()
        .ok_or_else(|| LoopError::invalid("durable state must be an object"))?;
    let memories = log_obj.entry("memories".to_string()).or_insert(Json::Object(Map::new()));
    let memories_obj = memories.as_object_mut().unwrap();
    for bucket in ["detailed", "footnote", "dream"] {
        if let Some(existing_list) = memories_obj.get_mut(bucket).and_then(|v| v.as_array_mut()) {
            for existing in existing_list.iter() {
                if get_s(existing, "id") == Some(mem_id.as_str()) {
                    let same = *bucket == kind
                        && get_s(existing, "summary") == get_s(memory, "summary")
                        && get_s(existing, "reason") == get_s(memory, "reason")
                        && cue_keys(&existing.get("cues").cloned().unwrap_or(Value::Null).or_empty_array())
                            .map(|c| c.into_iter().collect::<BTreeSet<_>>())
                            .unwrap_or_default()
                            == cues.iter().cloned().collect::<BTreeSet<_>>();
                    if same {
                        return Ok(false);
                    }
                    return Err(LoopError::invalid(format!("Memory ID already exists: {mem_id}")));
                }
            }
        }
    }
    let mut entry = Map::new();
    for field in ["id", "summary", "reason"] {
        entry.insert(field.to_string(), json!(get_s(memory, field).unwrap().trim()));
    }
    entry.insert("cues".to_string(), json!(cues));
    for field in ["at", "emotional_intensity", "physical_intensity", "remember_by_choice", "key_point"] {
        if let Some(v) = get(memory, field) {
            entry.insert(field.to_string(), v.clone());
        }
    }
    let bucket_list = memories_obj.entry(kind).or_insert(Json::Array(vec![]));
    bucket_list.as_array_mut().unwrap().push(Json::Object(entry));
    let rev = log_obj.get("revision").and_then(|v| v.as_i64()).unwrap_or(0) + 1;
    log_obj.insert("revision".to_string(), json!(rev));
    log_obj.insert(
        "updated_at".to_string(),
        json!(crate::now_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
    );
    log_obj.insert("last_commit_id".to_string(), json!(mem_id.trim()));
    Ok(true)
}

/// conversation_intent (golem_memory.conversation_intent).
#[allow(clippy::too_many_arguments)]
pub fn conversation_intent(
    conversation: &Json, interest: f64, guarded: bool, activated: bool,
    target: &str, recent_inquiries: &[Json],
) -> Result<Option<Json>> {
    if !matches!(conversation, Value::Object(_)) {
        return Err(LoopError::invalid("Conversation must be a JSON object"));
    }
    let conflict = get_s(conversation, "conflict");
    let conflict_ok = conflict.is_none()
        || matches!(conflict, Some("boundary") | Some("goal") | Some("claim"));
    let topic_ok = get(conversation, "open_topic").map(|v| v.is_string()).unwrap_or(true);
    if !conflict_ok || !topic_ok {
        return Err(LoopError::invalid(
            "Conversation accepts a boundary, goal, or claim conflict and a text open_topic",
        ));
    }
    if let Some(willing) = get(conversation, "willing_to_help") {
        let w = b(willing).ok_or_else(|| LoopError::invalid("willing_to_help must be a boolean"))?;
        if !w {
            return Ok(Some(json!({
                "intent": "decline",
                "delivery": if activated { "brief" } else { "deliberate" },
            })));
        }
    }
    if let Some(c) = conflict {
        return Ok(Some(json!({
            "intent": "push_back",
            "conflict": c,
            "delivery": if activated { "brief" } else { "deliberate" },
        })));
    }
    let topic = get_s(conversation, "open_topic").unwrap_or("").trim();
    if !topic.is_empty()
        && interest >= 60.0
        && !guarded
        && !recent_inquiries.iter().any(|r| {
            arr(r).len() == 2 && s(&r[0]) == Some(target) && s(&r[1]) == Some(&topic.to_lowercase())
        })
    {
        return Ok(Some(json!({ "intent": "ask", "topic": topic })));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cue_keys_normalizes() {
        let keys = cue_keys(&json!([" Apple ", "BANANA"])).unwrap();
        assert!(keys.contains("apple"));
        assert!(keys.contains("banana"));
        assert!(cue_keys(&json!("nope")).is_err());
        assert!(cue_keys(&json!(["  "])).is_err());
    }

    #[test]
    fn recall_memories_matches_cues() {
        let memories = json!({"detailed": [{"id": "m1", "summary": "Rainy day", "cues": ["rain"]}]});
        let hits = recall_memories(&memories, &json!(["Rain"])).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(recall_memories(&memories, &json!(["sun"])).unwrap().is_empty());
    }

    #[test]
    fn add_memory_validates_and_appends() {
        let mut log = json!({"schema_version": 2, "revision": 0, "memories": {}});
        let mem = json!({"id": "m1", "kind": "detailed", "summary": "A thing", "reason": "why", "cues": ["rain"]});
        assert!(add_memory(&mut log, &mem).unwrap());
        assert!(!add_memory(&mut log, &mem).unwrap()); // identical replay is a no-op
        let conflicting =
            json!({"id": "m1", "kind": "detailed", "summary": "Different", "reason": "why", "cues": ["rain"]});
        assert!(add_memory(&mut log, &conflicting).is_err());
        assert!(
            add_memory(&mut log, &json!({"id": "m2", "kind": "weird", "summary": "x", "reason": "y", "cues": ["z"]})).is_err()
        );
        assert!(
            add_memory(&mut log, &json!({"id": "m3", "kind": "detailed", "summary": "x", "reason": "y", "cues": []})).is_err()
        );
    }

    #[test]
    fn conversation_intent_rules() {
        let recent = vec![json!(["host", "weather"])];
        let ask = conversation_intent(&json!({"open_topic": "rain"}), 70.0, false, false, "host", &recent).unwrap();
        assert_eq!(ask.unwrap()["intent"], json!("ask"));
        let decline =
            conversation_intent(&json!({"willing_to_help": false}), 0.0, false, true, "host", &recent).unwrap();
        assert_eq!(decline.unwrap()["intent"], json!("decline"));
        assert!(conversation_intent(&json!({"conflict": "bogus"}), 0.0, false, false, "host", &recent).is_err());
    }
}
