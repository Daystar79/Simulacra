//! Private dream opportunities and waking recall for one character's runtime
//! (port of `golem_loop_modules/dreams.py`).

use crate::projection::{message_text, resolve_relationship_target};
use crate::{arr, b, get_i, get_s, i, s, Json, LoopError, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map};
use std::collections::BTreeSet;

pub fn opportunity_due(config: &Json, minutes_asleep: f64) -> bool {
    config.get("sleep_dream").is_none() && minutes_asleep >= 20.0
}

/// Offer one scene per sustained sleep, including a sparsely sampled wake.
pub fn opportunity(conn: &Connection, config: &Json, tick: &Json, authored: &Json) -> Result<Option<Json>> {
    let history = &tick["next_history"];
    let mut minutes = history.get("minutes_asleep").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let previous = &config["history"];
    if history.get("activity").and_then(|v| v.as_str()) != Some("sleeping")
        && previous.get("activity").and_then(|v| v.as_str()) == Some("sleeping")
    {
        minutes = previous.get("minutes_asleep").and_then(|v| v.as_f64()).unwrap_or(0.0)
            + tick.pointer("/golem_meta/elapsed_ms").and_then(|v| v.as_f64()).unwrap_or(0.0) / 60000.0;
    }
    if !opportunity_due(config, minutes) {
        return Ok(None);
    }
    // A prior conversation can matter long after it leaves the active memory window.
    let row = conn.query_row(
        "SELECT input FROM events WHERE status='resolved' AND json_extract(input, '$.kind')='incoming' ORDER BY due DESC, rowid DESC LIMIT 1",
        [],
        |r| r.get::<_, String>(0),
    ).optional()?;
    let mut seed = Map::new();
    if let Some(input) = row {
        let event: Json = serde_json::from_str(&input)?;
        seed.insert("event_id".to_string(), event.get("id").cloned().unwrap_or(Json::Null));
        seed.insert(
            "speaker".to_string(),
            json!(resolve_relationship_target(&event, None).unwrap_or_default()),
        );
        let text = message_text(&event);
        seed.insert("text".to_string(), json!(if text.len() > 320 { text[..320].to_string() } else { text }));
    }
    let saved = conn
        .query_row(
            "SELECT id, kind, summary FROM memories WHERE kind IN ('detailed','footnote') ORDER BY rowid DESC LIMIT 1",
            [],
            |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "kind": r.get::<_, String>(1)?,
                    "summary": r.get::<_, String>(2)?,
                }))
            },
        )
        .optional()?;
    let mut memory = saved;
    if memory.is_none() {
        for kind in ["detailed", "footnote"] {
            for entry in arr(authored.get(kind).unwrap_or(&Json::Null)).iter().rev() {
                if let Some(summary) = get_s(entry, "summary") {
                    memory = Some(json!({"kind": kind, "summary": summary}));
                    break;
                }
            }
            if memory.is_some() {
                break;
            }
        }
    }
    if let Some(m) = &mut memory {
        if let Some(summary) = get_s(m, "summary") {
            let clipped = if summary.len() > 320 { summary[..320].to_string() } else { summary.to_string() };
            m.as_object_mut().unwrap().insert("summary".to_string(), json!(clipped));
        }
    }
    let mut out = Map::new();
    out.insert("stage".to_string(), json!(crate::sleep_stage(minutes)));
    if !seed.is_empty() {
        out.insert("conversation".to_string(), Json::Object(seed));
    }
    if let Some(m) = memory {
        out.insert("memory".to_string(), m);
    }
    out.insert("guidance".to_string(), json!(
        "Imagine a private dream from this character's concerns, memories, goals, or bodily feelings. Return dream.scene in your decision. For an image retained on waking, add dream.fragment and dream.cues (a short list of recall words). For lingering affect, add dream.mood as one emotion mapped to an intensity from 1 to 100. Omit both for forgotten dreams. Keep imagined events in the dream field, separate from speech, actions and factual learning."
    ));
    Ok(Some(Json::Object(out)))
}

/// Validate the host-authored scene and retain only what can reach waking.
pub fn waking_trace(dream: &Json, event_id: &str) -> Result<Json> {
    let Some(dream_obj) = dream.as_object() else {
        return Err(LoopError::invalid("dream must contain a scene and optional fragment, cues or mood"));
    };
    if dream_obj.keys().any(|k| !["scene", "fragment", "cues", "mood"].contains(&k.as_str())) {
        return Err(LoopError::invalid("dream must contain a scene and optional fragment, cues or mood"));
    }
    let scene = get_s(dream, "scene").unwrap_or("");
    if !(1..=2000).contains(&scene.trim().len()) {
        return Err(LoopError::invalid("dream.scene requires 1–2000 characters"));
    }
    let mut trace = Map::new();
    trace.insert("event_id".to_string(), json!(event_id));
    if dream.get("fragment").is_some() || dream.get("cues").is_some() {
        let fragment = get_s(dream, "fragment").unwrap_or("");
        let cues = dream.get("cues").cloned().unwrap_or(Json::Null);
        if !(1..=320).contains(&fragment.trim().len()) {
            return Err(LoopError::invalid("dream.fragment requires 1–320 characters"));
        }
        let cues_list = arr(&cues);
        if !(1..=8).contains(&cues_list.len())
            || cues_list.iter().any(|c| !matches!(s(c), Some(t) if (1..=60).contains(&t.trim().len())))
        {
            return Err(LoopError::invalid("dream.cues requires 1–8 short recall words or phrases"));
        }
        let cue_set: BTreeSet<String> = cues_list.iter().filter_map(|c| s(c).map(|x| x.trim().to_lowercase())).collect();
        trace.insert("fragment".to_string(), json!(fragment.trim()));
        trace.insert("cues".to_string(), json!(cue_set.into_iter().collect::<Vec<_>>()));
    }
    if let Some(mood) = dream.get("mood") {
        let mood_obj = mood.as_object().ok_or_else(|| LoopError::invalid("dream.mood requires one emotion and intensity"))?;
        if mood_obj.len() != 1 {
            return Err(LoopError::invalid("dream.mood requires one emotion and intensity"));
        }
        let (name, strength) = mood_obj.iter().next().unwrap();
        if name.trim().is_empty() || name.len() > 60 || !matches!(i(strength), Some(n) if (1..=100).contains(&n)) {
            return Err(LoopError::invalid("dream.mood requires an emotion name and integer intensity from 1 to 100"));
        }
        let mut mood_map = Map::new();
        mood_map.insert(name.trim().to_string(), strength.clone());
        trace.insert("mood".to_string(), Json::Object(mood_map));
    }
    Ok(Json::Object(trace))
}

/// Only what can reach waking: fragment and mood.
pub fn recollection(trace: &Json) -> Json {
    let mut out = Map::new();
    for key in ["fragment", "mood"] {
        if let Some(v) = trace.get(key) {
            out.insert(key.to_string(), v.clone());
        }
    }
    Json::Object(out)
}

/// Persist sleep and release the trace once, in the event's resolve transaction.
pub fn finish_turn(config: &mut Json, request: &Json, decision: &Json, memories: &mut Vec<Json>) -> Result<()> {
    if let Some(dream) = decision.get("dream") {
        if request.get("dream_opportunity").is_none() {
            return Err(LoopError::invalid("dream requires a sleep opportunity on this turn"));
        }
        let trace = waking_trace(dream, get_s(decision, "id").unwrap_or(""))?;
        config.as_object_mut().unwrap().insert("sleep_dream".to_string(), trace);
    } else if request.get("dream_opportunity").is_some() {
        config.as_object_mut().unwrap().insert("sleep_dream".to_string(), Json::Object(Map::new()));
    }
    config.as_object_mut().unwrap().remove("waking_dream");
    let started_awake = request.pointer("/tick/next_history/activity").and_then(|v| v.as_str()) != Some("sleeping");
    if started_awake || config.pointer("/history/activity").and_then(|v| v.as_str()) != Some("sleeping") {
        let trace = config.as_object_mut().unwrap().remove("sleep_dream").unwrap_or(Json::Object(Map::new()));
        let recall = recollection(&trace);
        if recall.as_object().map(|o| o.is_empty()).unwrap_or(true) {
            return Ok(());
        }
        if request.get("waking_dream").is_none() {
            let mut wd = recall.as_object().cloned().unwrap_or_default();
            wd.insert("at".to_string(), json!(get_s(request, "at").unwrap_or("")));
            config.as_object_mut().unwrap().insert("waking_dream".to_string(), Json::Object(wd));
        }
        if let Some(mood) = trace.get("mood") {
            if request.get("waking_dream").is_none() {
                let cfg = config.as_object_mut().unwrap();
                let history = cfg.entry("history".to_string()).or_insert(Json::Object(Map::new()));
                let felt = history.as_object_mut().unwrap().entry("felt_emotions".to_string()).or_insert(Json::Object(Map::new()));
                let felt_obj = felt.as_object_mut().unwrap();
                if let Some(mood_obj) = mood.as_object() {
                    for (name, strength) in mood_obj {
                        let s = strength.as_i64().unwrap_or(0);
                        let prior = felt_obj.get(name).and_then(|v| v.as_i64()).unwrap_or(0);
                        felt_obj.insert(name.clone(), json!(s.max(prior)));
                    }
                }
            }
        }
        if let Some(fragment) = trace.get("fragment") {
            memories.push(json!({
                "id": format!("dream:{}", get_s(&trace, "event_id").unwrap_or("")),
                "kind": "dream",
                "summary": format!("Dream fragment: {}", get_s(&trace, "fragment").unwrap_or("")),
                "reason": "Recalled on waking",
                "cues": trace.get("cues").cloned().unwrap_or(Json::Array(vec![])),
            }));
            let _ = fragment;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opportunity_due_needs_sleep_and_20_minutes() {
        assert!(opportunity_due(&json!({}), 20.0));
        assert!(!opportunity_due(&json!({}), 19.0));
        assert!(!opportunity_due(&json!({"sleep_dream": {}}), 60.0));
    }

    #[test]
    fn waking_trace_validates_scene_fragment_mood() {
        let trace = waking_trace(
            &json!({"scene": "A red door.", "fragment": "red door", "cues": ["Door", "red"], "mood": {"calm": 40}}),
            "e1",
        )
        .unwrap();
        assert_eq!(trace["event_id"], json!("e1"));
        assert_eq!(trace["cues"], json!(["door", "red"]));
        assert_eq!(trace["mood"], json!({"calm": 40}));
        assert!(waking_trace(&json!({"scene": ""}), "e1").is_err());
        assert!(waking_trace(&json!({"scene": "x", "cues": []}), "e1").is_err());
        assert!(waking_trace(&json!({"scene": "x", "mood": {"a": 1, "b": 2}}), "e1").is_err());
        assert!(waking_trace(&json!({"scene": "x", "mood": {"a": 0}}), "e1").is_err());
        assert!(waking_trace(&json!({"scene": "x", "extra": 1}), "e1").is_err());
    }

    #[test]
    fn recollection_keeps_fragment_and_mood() {
        let trace = json!({"event_id": "e1", "fragment": "f", "cues": ["c"], "mood": {"calm": 10}});
        let recall = recollection(&trace);
        assert_eq!(recall["fragment"], json!("f"));
        assert_eq!(recall["mood"], json!({"calm": 10}));
        assert!(recall.get("cues").is_none());
    }

    #[test]
    fn finish_turn_requires_opportunity_and_releases_trace() {
        let mut config = json!({"history": {"activity": "awake"}});
        let request = json!({"tick": {"next_history": {"activity": "awake"}}, "at": "2024-01-01T00:00:00+00:00"});
        // dream without opportunity fails
        assert!(finish_turn(&mut config, &request, &json!({"id": "e1", "dream": {"scene": "s"}}), &mut vec![]).is_err());
        // with opportunity, stores trace; on awake turn releases waking dream
        let request = json!({
            "tick": {"next_history": {"activity": "awake"}},
            "at": "2024-01-01T00:00:00+00:00",
            "dream_opportunity": {"stage": "REM"},
        });
        let mut memories = vec![];
        finish_turn(
            &mut config,
            &request,
            &json!({"id": "e1", "dream": {"scene": "The sea.", "fragment": "the sea", "cues": ["sea"], "mood": {"longing": 70}}}),
            &mut memories,
        )
        .unwrap();
        assert!(config.get("waking_dream").is_some());
        assert_eq!(config["history"]["felt_emotions"]["longing"], json!(70));
        assert_eq!(memories.len(), 1);
        assert_eq!(memories[0]["id"], json!("dream:e1"));
        assert_eq!(memories[0]["kind"], json!("dream"));
    }
}
