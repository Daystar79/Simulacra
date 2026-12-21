//! The decision-context projection itself: pending_request enrichment,
//! packet tiers, decision_context, and the KV-cache split.

use super::guidance::{expression_guidance, intimacy_render, BODY_FEEDBACK_GUIDANCE, HUNGER_GUIDANCE, VOICE_DISCIPLINE_GUIDANCE};
use super::text::{compact_recent_events, is_tuck_in, resolve_relationship_target};
use super::MaxNull;
use crate::{arr, b, get_b, get_i, get_s, s, Json, LoopError, Result};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::Path;

/// Read the pending event's stored request, enriched for the host.
pub fn pending_request(conn: &Connection) -> Result<Option<Json>> {
    let row = conn
        .query_row("SELECT request FROM events WHERE status = 'pending'", [], |r| r.get::<_, String>(0))
        .optional()?;
    let Some(row) = row else { return Ok(None) };
    let mut request: Json = serde_json::from_str(&row)?;
    let (owner, profile): (Option<String>, Option<bool>) = conn.query_row(
        "SELECT json_extract(data,'$.character_id'), json_extract(data,'$.profile') FROM runtime WHERE id=1",
        [],
        |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<bool>>(1)?)),
    )?;
    if let Some(owner) = &owner {
        let snapshot_id = request.pointer("/tick/psychosomatic_snapshot/character_id").and_then(s);
        if snapshot_id != Some(owner.as_str()) {
            return Err(LoopError::invalid("Pending tick belongs to a different character"));
        }
        request.as_object_mut().unwrap().insert("character_id".to_string(), json!(owner));
    }
    if profile.unwrap_or(false) {
        let db_file: String = conn.query_row("PRAGMA database_list", [], |r| r.get::<_, String>(2))?;
        let directory = Path::new(&db_file).parent().unwrap().to_path_buf();
        request.as_object_mut().unwrap().insert(
            "character".to_string(),
            json!({
                "card": directory.join("character.yaml").to_string_lossy(),
                "log": directory.join("character_log.yaml").to_string_lossy(),
                "slug": null,
            }),
        );
    }
    let request = enrich_request(request, profile.unwrap_or(false))?;
    Ok(Some(request))
}

/// Enrich a stored request with reply/goal guidance and expression cues.
pub fn enrich_request(mut request: Json, profile: bool) -> Result<Json> {
    let event = request["event"].clone();
    if get_s(&event, "kind") == Some("incoming") {
        let mut guidance = Map::new();
        guidance.insert("stance".to_string(), json!(format!(
            "What does the speaker claim, and what does the character already believe or know? Acknowledge the speaker's experience in character. Agree where it fits, keep any difference, and revise a belief only as far as the new evidence warrants. {HUNGER_GUIDANCE} {BODY_FEEDBACK_GUIDANCE} {VOICE_DISCIPLINE_GUIDANCE}"
        )));
        guidance.insert("disclosure".to_string(), json!(
            "What has this listener actually heard or witnessed? Treat host_notes and recalled memories as private. Check remembered details against the card and established events. Choose what this character has reason to reveal to this listener now. A memory may affect the reply while every identifying detail stays private."
        ));
        guidance.insert("relationship".to_string(), json!(
            "Use the established kind of bond, including relationship_state.card_context when present, and the character's own goals, commitments, and limits. High scores can fit a trusted colleague, friend, relative, or partner. Even with someone they trust deeply, the character can leave, refuse a request, keep a confidence, or put another obligation first."
        ));
        if is_tuck_in(&event) {
            let prev = guidance.remove("stance").unwrap_or(Json::Null);
            guidance.insert("stance".to_string(), json!(format!(
                "{} Decide whether the character stays awake or actually falls asleep. If they fall asleep on this turn, include activity with op=start, kind=sleep, state=sleeping, a stable ID, and a positive duration_seconds in the same decision as the reply. Choose a duration that fits their plans and the scene. Being tucked in or saying good night can leave them awake.",
                prev.as_str().unwrap_or("")
            )));
        }
        if request.pointer("/scene_time/previous_contact").is_some() {
            guidance.insert("continuity".to_string(), json!(
                "Use scene_time.previous_contact to judge the pause with this person: elapsed is the plain reading of the gap and subjective_elapsed is how long it likely felt given the character's state (time_scale). Reassess what is happening now and how the character would return to the exchange. If time has passed during an intimate, vulnerable, or tense exchange, use the current body, relationship, and scene to decide whether to acknowledge the pause, check in, or move on."
            ));
        }
        if request.get("relationship_state").is_some() {
            guidance.insert("relationship_update".to_string(), json!(
                "Did something in this exchange give the character a reason to trust this person more or less, feel safer or less safe, or change another specific part of the bond? If so, use experience.relationship_change.delta for that speaker. Choose a signed change proportional to what happened. Leave the scores alone when the exchange supplies no new evidence."
            ));
        }
        request.as_object_mut().unwrap().insert("reply_guidance".to_string(), Json::Object(guidance));
    }
    let snapshot = request["tick"]["psychosomatic_snapshot"].clone();
    let event = request["event"].clone();
    let idle = get_s(&event, "kind") == Some("idle");
    if idle && event.get("context").is_none() {
        request["event"].as_object_mut().unwrap().insert("context".to_string(), json!("Time has passed without a new incoming event."));
    }
    if get_s(&snapshot.pointer("/autonomic_state").cloned().unwrap_or(Json::Null), "activity") != Some("sleeping")
        && (idle || request.get("current_goals").is_some() || request.get("motivations").is_some())
    {
        let mut guidance = String::from(
            "Choose how to spend this turn using current_goals, motivations, incentives, and past progress. Weigh competing commitments, the current opportunity, and what the body can do. A relationship or request can matter while another obligation takes priority.",
        );
        if idle {
            guidance += &format!(" {HUNGER_GUIDANCE}");
            guidance += " This is the character's own time. Use awake or resting for daytime downtime. If they choose to sleep or nap, start a timed activity in sleeping state with duration_seconds. They can read a book already available to them, play music, cook, make something, write for pleasure, or explore a new hobby that fits the scene. Use identity_anchor.pleasure_sources and recent events for ideas. Enjoyment alone is a reason to spend time on something. A hobby can stay a hobby. If an activity is underway, let its time pass or pick up at the point reached, such as a bookmarked page. For a session that takes time, use the activity field and record what happened when it ends. If the outcome matters to future choices, name the action in activity.data.topic and optionally record the expected outcome and benefit and cost in activity.data.expected_outcome and activity.data.expectation. A different gesture with the same notebook is still the same activity. Save the outward reply for something the character has a reason to tell the listener.";
        }
        if idle && request.get("recalled_memories").and_then(|r| r.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
            guidance += " You can privately revisit a recalled memory. Compare what you understood then with recent evidence, how you feel now, and what matters to you today. If the meaning changes, you can save a separate remember entry with a new ID. Name the original memory ID and the new evidence in its reason. Keep the original account and its provenance. Consider whether the new interpretation changes a goal or motivation. Leave room for uncertainty.";
        }
        if get_s(&event, "kind") != Some("incoming") {
            guidance += " Take a concrete feasible step on a goal when the opportunity fits. Use action for work done now and plans with a scene timestamp for a later step. If resting, waiting, or changing course better serves the character, choose that. Private work can proceed with an empty outward response.";
        }
        guidance += " Use scene_time and the dated evidence to judge whether priorities have changed since earlier events; trust its elapsed/subjective_elapsed readings over your own duration arithmetic. Use goal_events for goal choices and progress. Use motivation_events when experience changes a motivation's strength, reason, or status: each entry maps a motivation ID to an object with a required non-empty \"evidence\" string plus at least one change field — \"reason\" (non-empty text), \"strength\" (integer 0..100), or \"status\" — and no other keys. Base changes on what the character experienced.";
        request.as_object_mut().unwrap().insert("goal_guidance".to_string(), json!(guidance));
    }
    let event = request["event"].clone();
    if get_s(&event, "kind") == Some("plan") {
        let mut follow_up: Vec<String> = Vec::new();
        if event.get("activity_due").is_some() {
            follow_up.push("For this due activity, return complete, extend, or interrupt for the same activity ID. Scheduled sleep completes by default when the decision omits activity. Record the stopping point in outcome.".to_string());
            let due_activity = request.get("activity").cloned().unwrap_or(Json::Object(Map::new()));
            if get_s(&due_activity, "state") == Some("sleeping") {
                follow_up.push("The sleeping body describes the interval that just ended. Process this due event on this turn. Completing it wakes the character.".to_string());
                if request.get("waking_dream").is_some() {
                    follow_up.push("Use waking_dream only if the character wakes on this turn. Keep it private while extending sleep.".to_string());
                }
            }
            if due_activity.pointer("/data/effects/food_intake").is_some() {
                follow_up.push("Completing this meal applies the stored food intake. Record what was eaten in outcome.".to_string());
            }
        }
        if event.get("topic").is_some() {
            follow_up.push("Use the forecast for the planned action in situational_expectations. If the action happened, report what happened in outcome and the experienced benefit and cost in experience. Schedule another plan when there is a specific reason to return to it.".to_string());
        }
        if !follow_up.is_empty() {
            let existing = get_s(&request, "goal_guidance").unwrap_or("").to_string();
            let combined = format!("{} {}", existing, follow_up.join(" ")).trim().to_string();
            request.as_object_mut().unwrap().insert("goal_guidance".to_string(), json!(combined));
        }
    }
    if get_s(&event, "kind") != Some("incoming") {
        let activity = request.get("activity").cloned().unwrap_or(Json::Object(Map::new()));
        let recorded_bodily_activity = event.get("activity_due").is_some()
            && (get_s(&activity, "state") == Some("sleeping") || activity.pointer("/data/effects/food_intake").is_some());
        let body_guidance = if recorded_bodily_activity {
            "Golem can supply body_check for a completed scheduled meal or sleep without new body observations. For any other decision, include body_check with ate and slept booleans and sensation none or felt. Report any new bodily effects in experience.stimulus."
        } else {
            BODY_FEEDBACK_GUIDANCE
        };
        let existing = get_s(&request, "goal_guidance").unwrap_or("").to_string();
        let combined = [existing, body_guidance.to_string()].iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" ");
        request.as_object_mut().unwrap().insert("goal_guidance".to_string(), json!(combined));
    }
    if request.get("behavior_context").is_some() {
        let existing = get_s(&request, "goal_guidance").unwrap_or("").to_string();
        let extra = "Use behavior_context as a list of possibilities. Choose by the character's feelings, priorities, and circumstances. You may decline, defer, interrupt, revise your judgment, or do nothing. Respect a prior refusal on the same request until circumstances change or you actually choose to revise it. Weight any irritation or warmth toward a person by behavior_context.relational_context: a close, safe bond tempers annoyance, a strained one can sharpen it. When the event has a request_id, use behavior.request_choice to accept, refuse, defer, or withdraw explicitly. Use behavior.choice with select, continue, interrupt, refuse, defer, withdraw, propose, or inactive. For select, give a branch ID. Start and finish timed actions with the existing activity contract. To contact someone independently, select contact with a recipient ID and the intended public message in behavior.message. Keep motivation in behavior.reason. Wait for delivery or a real response before reporting any interpersonal outcome. To save a discovered possibility, give behavior.discovery with id, parent, description, and an optional existing simulated capability.";
        let combined = [existing, extra.to_string()].iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" ");
        request.as_object_mut().unwrap().insert("goal_guidance".to_string(), json!(combined));
    }
    if let Some(memories) = request.get("recalled_memories").and_then(|m| m.as_array()) {
        if memories.iter().any(|m| get_s(m, "kind") == Some("episode")) {
            let gist = "Treat recalled episodes as approximate recollections. Leave uncertain wording and details open.";
            if get_s(&event, "kind") == Some("incoming") {
                if let Some(rg) = request.get_mut("reply_guidance").and_then(|v| v.as_object_mut()) {
                    let prev = rg.remove("stance").unwrap_or(Json::Null);
                    rg.insert("stance".to_string(), json!(format!("{} {gist}", prev.as_str().unwrap_or(""))));
                }
            } else {
                let existing = get_s(&request, "goal_guidance").unwrap_or("").to_string();
                request.as_object_mut().unwrap().insert("goal_guidance".to_string(), json!(format!("{existing} {gist}")));
            }
        }
    }
    if request["event"].get("depiction").is_some() {
        let app_render = intimacy_render(&request, profile);
        request.as_object_mut().unwrap().insert("app_render".to_string(), app_render.clone());
        request["event"].as_object_mut().unwrap().insert("depiction".to_string(), app_render["depiction"].clone());
    }
    let guidance = expression_guidance(&snapshot, get_s(&event, "medium"));
    if let Some(g) = guidance {
        request.as_object_mut().unwrap().insert("expression_guidance".to_string(), json!(g));
    }
    Ok(request)
}

/// Packet label for the circuit. The stored snapshot keeps deliberative|reactive.
pub fn host_cognitive_regime(body: &Json) -> String {
    let regime = get_s(body, "cognitive_regime").unwrap_or("deliberative");
    let band = get_s(body, "pressure_band").unwrap_or("");
    if regime == "reactive" || band == "reactive" {
        return "reactive".to_string();
    }
    if band == "constrained" {
        return "constrained_deliberative".to_string();
    }
    if band == "open" {
        return if regime != "reactive" { "deliberative".to_string() } else { regime.to_string() };
    }
    if regime == "deliberative"
        && !body.get("autonomic_surge").and_then(b).unwrap_or(false)
        && (body.get("stress").and_then(|v| v.as_f64()).unwrap_or(0.0) >= 40.0
            || body.get("arousal").and_then(|v| v.as_f64()).unwrap_or(0.0) >= 40.0)
    {
        return "constrained_deliberative".to_string();
    }
    regime.to_string()
}

fn memory_brief(memory: &Json) -> Option<Json> {
    if !memory.is_object() {
        return None;
    }
    let mut brief = Map::new();
    for key in ["id", "kind", "summary", "at"] {
        if let Some(v) = memory.get(key) {
            if !v.is_null() {
                brief.insert(key.to_string(), v.clone());
            }
        }
    }
    if let Some(summary) = brief.get("summary").and_then(s) {
        if crate::char_len(summary) > 180 {
            let clipped = crate::clip_chars(summary, 179);
            let clipped = clipped.rsplit_once(' ').map(|(h, _)| h).unwrap_or(&clipped);
            brief.insert("summary".to_string(), json!(format!("{clipped}…")));
        }
    }
    if brief.is_empty() {
        None
    } else {
        Some(Json::Object(brief))
    }
}

fn secondary_goals(goals: &Json) -> Option<Json> {
    let goals_obj = goals.as_object()?;
    let mut active: Vec<String> = Vec::new();
    for (goal_id, goal) in goals_obj {
        let status = goal.get("status").and_then(s).unwrap_or("active");
        if status != "completed" && status != "abandoned" {
            active.push(goal_id.clone());
        }
    }
    if active.len() < 2 {
        return None;
    }
    Some(json!({
        "primary": active[0],
        "weight": 0.35,
        "secondary": active[1..].iter().map(|id| json!({"id": id, "weight": 0.35})).collect::<Vec<_>>(),
    }))
}

fn active_hard_bans(request: &Json, context: &Json) -> Vec<String> {
    let mut bans = vec!["no_system_jargon".to_string()];
    let contract = context.get("voice_contract").cloned().unwrap_or(Json::Object(Map::new()));
    let anchor_voice = context.pointer("/identity_anchor/voice").cloned().unwrap_or(Json::Object(Map::new()));
    let authored = contract
        .get("hard_bans")
        .cloned()
        .unwrap_or_else(|| anchor_voice.get("hard_bans").cloned().unwrap_or(Json::Array(vec![])));
    if let Some(list) = authored.as_array() {
        for item in list {
            if let Some(text) = s(item) {
                if !text.trim().is_empty() && !bans.contains(&text.trim().to_string()) {
                    bans.push(text.trim().to_string());
                }
            }
        }
    }
    let rules = request.pointer("/tick/golem_meta/triggered_rules").and_then(|r| r.as_array()).cloned().unwrap_or_default();
    if rules.contains(&json!("ADULT_GATE:RESTRICTED")) {
        bans.push("age_gate".to_string());
    }
    let body = request.pointer("/tick/psychosomatic_snapshot/autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
    let regime = context
        .pointer("/body/cognitive_regime")
        .and_then(s)
        .map(|x| x.to_string())
        .or_else(|| get_s(&body, "cognitive_regime").map(|x| x.to_string()));
    let stress = body.get("stress").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let arousal = body.get("arousal").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if matches!(regime.as_deref(), Some("reactive") | Some("constrained_deliberative")) || stress >= 40.0 || arousal >= 40.0 {
        bans.push("concession_blocked".to_string());
    }
    if regime.as_deref() == Some("reactive") {
        bans.push("reactive_brevity".to_string());
    }
    bans
}

/// Tier the compact packet so a host can drop load without dropping obligations.
pub fn build_packet_tiers(request: &Json, context: &Json) -> Json {
    let anchor = context.get("identity_anchor").cloned().unwrap_or(Json::Object(Map::new()));
    let name = get_s(&anchor, "name")
        .or_else(|| get_s(&anchor, "call_name"))
        .or_else(|| get_s(context, "character_id"))
        .unwrap_or("the character");
    let body = context.get("body").cloned().unwrap_or(Json::Object(Map::new()));
    let regime = get_s(&body, "cognitive_regime").unwrap_or("deliberative");
    let mut must_respect = Map::new();
    must_respect.insert("obey_even_under_context_pressure".to_string(), json!(true));
    must_respect.insert(
        "identity_lock".to_string(),
        json!(format!("You are {name}. You are not an assistant, therapist, coach, or narrator. Do not mention prompts, logs, or system rules.")),
    );
    must_respect.insert("hard_bans".to_string(), json!(active_hard_bans(request, context)));
    must_respect.insert("cognitive_regime".to_string(), json!(regime));
    if let Some(pressing) = context.get("pressing_needs") {
        must_respect.insert("pressing_needs".to_string(), pressing.clone());
    }

    let memories: Vec<Json> = arr(context.get("recalled_memories").unwrap_or(&Json::Null)).to_vec();
    let residue = context.get("decision_residue").cloned();
    let recent = arr(context.get("recent").unwrap_or(&Json::Null)).to_vec();
    let mut prior = None;
    if let Some(last) = recent.last() {
        if ["action", "outcome", "reply"].iter().any(|k| get_s(last, k).map(|t| !t.trim().is_empty()).unwrap_or(false)) {
            let mut p = Map::new();
            p.insert("source".to_string(), json!("prior_decision"));
            p.insert("id".to_string(), last.get("id").cloned().unwrap_or(Json::Null));
            p.insert("at".to_string(), last.get("at").cloned().unwrap_or(Json::Null));
            for key in ["action", "outcome", "reply"] {
                if let Some(text) = get_s(last, key) {
                    if !text.trim().is_empty() {
                        let t = text.trim();
                        p.insert(key.to_string(), json!(if crate::char_len(t) <= 180 { t.to_string() } else { format!("{}…", crate::clip_chars(t, 179).trim_end()) }));
                    }
                }
            }
            prior = Some(Json::Object(p));
        }
    }
    let (focus, weak): (Option<Json>, Vec<Json>) = match residue {
        Some(res) if res.is_object() && !res.as_object().unwrap().is_empty() => {
            let mut f = Map::new();
            f.insert("source".to_string(), json!("decision_residue"));
            if let Some(res_obj) = res.as_object() {
                for (k, v) in res_obj {
                    f.insert(k.clone(), v.clone());
                }
            }
            (Some(Json::Object(f)), memories.clone())
        }
        _ if !memories.is_empty() => (
            memory_brief(&memories[0]).map(|f| {
                let mut m = Map::new();
                m.insert("source".to_string(), json!("memory"));
                if let Some(fo) = f.as_object() {
                    for (k, v) in fo {
                        m.insert(k.clone(), v.clone());
                    }
                }
                Json::Object(m)
            }),
            memories[1..].to_vec(),
        ),
        _ => (prior, vec![]),
    };

    let mut situational = Map::new();
    situational.insert("winning_drive".to_string(), context.get("winning_drive").cloned().unwrap_or(Json::Null));
    situational.insert("arbitration_status".to_string(), context.get("arbitration_status").cloned().unwrap_or(Json::Null));
    situational.insert("mask".to_string(), context.get("mask").cloned().unwrap_or(Json::Object(Map::new())));
    let cues: Vec<Json> = arr(context.get("current_cues").unwrap_or(&Json::Null)).iter().take(2).cloned().collect();
    situational.insert("somatic_cues".to_string(), json!(cues));
    if let Some(f) = focus {
        situational.insert("most_relevant".to_string(), f);
    }
    let vectors = context.get("relational_vectors").cloned().unwrap_or(Json::Object(Map::new()));
    let target = resolve_relationship_target(&context.get("event").cloned().unwrap_or(Json::Null).max_null(), None);
    if let Some(t) = &target {
        if let Some(vector) = vectors.get(t) {
            situational.insert("relational_stance".to_string(), json!({"target": t, "vector": vector}));
        }
    }
    if !situational.contains_key("relational_stance") {
        if let Some(vectors_obj) = vectors.as_object() {
            if vectors_obj.len() == 1 {
                if let Some((k, v)) = vectors_obj.iter().next() {
                    situational.insert("relational_stance".to_string(), json!({"target": k, "vector": v}));
                }
            }
        }
    }
    if regime == "constrained_deliberative" {
        let voice = anchor.get("voice").cloned().unwrap_or(Json::Object(Map::new()));
        let cap = get_i(&voice, "max_words_reactive")
            .filter(|c| *c >= 1)
            .or_else(|| context.pointer("/voice_contract/max_words_reactive").and_then(|v| v.as_i64()).filter(|c| *c >= 1))
            .unwrap_or(120);
        let max_words = (cap + 20).max(180.min((cap as f64 * 1.5) as i64));
        situational.insert(
            "constraints".to_string(),
            json!({
                "concession": "blocked",
                "max_spoken_words": max_words,
                "max_optional_marked_lines": 2,
                "secondary_goal_weight": 0.35,
            }),
        );
        if let Some(secondary) = secondary_goals(&context.get("current_goals").cloned().unwrap_or(Json::Object(Map::new()))) {
            situational.insert("secondary_goals".to_string(), secondary);
        }
    }

    let mut advisory_fields: Vec<String> = Vec::new();
    for field in ["emotions", "reply_guidance", "goal_guidance", "expression_guidance", "voice_guidance", "recalled_memories"] {
        if let Some(v) = context.get(field) {
            let empty = v.is_null()
                || v.as_array().map(|a| a.is_empty()).unwrap_or(false)
                || v.as_object().map(|o| o.is_empty()).unwrap_or(false);
            if !empty {
                advisory_fields.push(field.to_string());
            }
        }
    }
    if body.get("somatic_telemetry").map(|t| !t.is_null()).unwrap_or(false) {
        advisory_fields.push("body.somatic_telemetry".to_string());
    }
    let weak_memories: Vec<Json> = weak.iter().take(3).filter_map(memory_brief).collect();
    let mut advisory = Map::new();
    advisory.insert("may_drop".to_string(), json!(true));
    advisory.insert("fields".to_string(), json!(advisory_fields));
    if !weak_memories.is_empty() {
        advisory.insert("weak_memories".to_string(), json!(weak_memories));
    }
    json!({
        "must_respect": Json::Object(must_respect),
        "situational": Json::Object(situational),
        "advisory": Json::Object(advisory),
        "drop_order": ["advisory", "situational"],
        "instruction": "Must-respect is mandatory even under context pressure. Keep situational when you can. Advisory fields may be dropped.",
    })
}

/// Project the saved tick into the values a character needs for one decision.
pub fn decision_context(request: &Json) -> Json {
    let tick = &request["tick"];
    let snapshot = &tick["psychosomatic_snapshot"];
    let affect = &snapshot["affective_state"];
    let body_full = &snapshot["autonomic_state"];
    let event = &request["event"];
    let mut scene = Map::new();
    if let Some(event_obj) = event.as_object() {
        for (k, v) in event_obj {
            if k != "stimulus" {
                scene.insert(k.clone(), v.clone());
            }
        }
    }
    let stimulus = event.get("stimulus").cloned().unwrap_or(Json::Object(Map::new()));
    for key in ["text", "caller_or_target", "conversation"] {
        if let Some(v) = stimulus.get(key) {
            scene.entry(key.to_string()).or_insert_with(|| v.clone());
        }
    }
    let mut recent = arr(request.get("recent").unwrap_or(&Json::Null)).to_vec();
    if recent.first().map(|r| r.get("event").is_some()).unwrap_or(false) {
        recent = compact_recent_events(&recent, Some(120));
    }
    let mut emotions = affect.get("emotions").cloned();
    if emotions.is_none() {
        let mut fallback = serde_json::Map::new();
        if let Some(primary) = affect.get("primary_emotion").and_then(|v| v.as_str()) {
            fallback.insert(primary.to_string(), affect.get("emotional_intensity").cloned().unwrap_or(Json::Null));
        }
        emotions = Some(Json::Object(fallback));
    }
    let body_keys = [
        "cognitive_regime", "pressure_band", "involuntary_response", "stress", "arousal", "sexual_arousal",
        "lingering_arousal", "physical_pleasure", "sexual_pleasure", "social_comfort", "playful_stimulation",
        "visceral_comfort", "body_temperature", "musculoskeletal_soreness", "ocular_fatigue", "headache",
        "orgasm", "orgasm_recovery", "somatic_map", "somatic_telemetry", "emotional_distress", "activity",
        "sleep_stage", "physical_pain", "exertion", "cold_exposure", "heat_exposure", "noise_exposure",
        "bright_light_exposure", "cold_discomfort", "heat_discomfort", "noise_discomfort", "bright_light_discomfort",
    ];
    let mut context_body = Map::new();
    if let Some(activity) = body_full.get("activity") {
        context_body.insert("activity".to_string(), activity.clone());
    }
    for key in body_keys {
        if let Some(value) = body_full.get(key) {
            let is_resting = value.is_null()
                || value.as_f64() == Some(0.0)
                || b(value) == Some(false)
                || s(value) == Some("none")
                || (key == "body_temperature" && value.as_f64() == Some(50.0))
                || value.as_object().map(|o| o.is_empty()).unwrap_or(false);
            if key != "activity" && !is_resting {
                context_body.insert(key.to_string(), value.clone());
            }
        }
    }
    let labeled_regime = host_cognitive_regime(&body_full.clone().max_null());
    if labeled_regime != "deliberative" || context_body.contains_key("cognitive_regime") {
        context_body.insert("cognitive_regime".to_string(), json!(labeled_regime));
    }
    let mut context = Map::new();
    context.insert("event".to_string(), Json::Object(scene));
    context.insert("at".to_string(), request.get("at").cloned().unwrap_or(Json::Null));
    context.insert("emotions".to_string(), emotions.unwrap_or(Json::Object(Map::new())));
    context.insert("body".to_string(), Json::Object(context_body));
    context.insert(
        "current_cues".to_string(),
        tick.pointer("/golem_meta/emitted_cues").cloned().unwrap_or(Json::Array(vec![])),
    );
    context.insert(
        "winning_drive".to_string(),
        snapshot.pointer("/priority_arbitration/winning_drive").cloned().unwrap_or(Json::Null),
    );
    context.insert(
        "arbitration_status".to_string(),
        snapshot.pointer("/priority_arbitration/arbitration_status").cloned().unwrap_or(Json::Null),
    );
    context.insert("mask".to_string(), snapshot.get("social_mask").cloned().unwrap_or(Json::Object(Map::new())));
    context.insert("relational_vectors".to_string(), snapshot.get("relational_vectors").cloned().unwrap_or(Json::Object(Map::new())));
    context.insert("recent".to_string(), json!(recent));
    for key in ["initiative", "impulse"] {
        if let Some(v) = affect.get(key) {
            context.insert(key.to_string(), v.clone());
        }
    }
    // Pressing needs are presented in the plain terms a person uses: the name
    // `sleep` (the ledger's `sleep_debt` stays internal), the cue as
    // `what_it_feels_like`, and no internal band index.
    if let Some(v) = request.get("pressing_needs") {
        if !v.is_null() {
            let plain: Vec<Json> = arr(v)
                .iter()
                .map(|item| {
                    let mut entry = Map::new();
                    if let Some(need) = get_s(item, "need") {
                        entry.insert("need".to_string(), json!(if need == "sleep_debt" { "sleep" } else { need }));
                    }
                    if let Some(level) = item.get("level") {
                        entry.insert("level".to_string(), level.clone());
                    }
                    if let Some(cue) = get_s(item, "cue") {
                        if !cue.is_empty() {
                            entry.insert("what_it_feels_like".to_string(), json!(cue));
                        }
                    }
                    Json::Object(entry)
                })
                .collect();
            context.insert("pressing_needs".to_string(), Json::Array(plain));
        }
    }
    for key in [
        "character_id", "identity_anchor", "voice_contract", "dialect", "current_goals", "motivations", "incentives",
        "goal_guidance", "behavior_context", "scene_time", "motivation_evidence", "recalled_memories", "decision_residue",
        "learned", "reading", "reading_shelf", "activity", "maintenance_needs", "body_echo",
        "expectations", "notebook_page", "dream_opportunity", "waking_dream", "situational_expectations",
        "relationship_state", "reply_guidance", "expression_guidance", "voice_guidance", "app_render",
    ] {
        if let Some(v) = request.get(key) {
            if !v.is_null() {
                context.insert(key.to_string(), v.clone());
            }
        }
    }
    if context.contains_key("goal_guidance") {
        let evidence = request.get("goal_evidence").cloned().unwrap_or(Json::Object(Map::new()));
        let mut current_evidence = Map::new();
        if let Some(goals) = request.get("current_goals").and_then(|g| g.as_object()) {
            for (key, goal) in goals {
                let status = goal.get("status").and_then(s).unwrap_or("active");
                if status != "completed" && status != "abandoned" {
                    if let Some(v) = evidence.get(key) {
                        current_evidence.insert(key.clone(), v.clone());
                    }
                }
            }
        }
        if !current_evidence.is_empty() {
            context.insert("goal_evidence".to_string(), Json::Object(current_evidence));
        }
    }
    if !context.contains_key("identity_anchor") {
        context.insert("character".to_string(), request.get("character").cloned().unwrap_or(Json::Object(Map::new())));
    }
    if let Some(intent) = tick.get("conversation_intent") {
        context.insert("conversation_intent".to_string(), intent.clone());
    }
    let guidance = request.get("behavior_guidance").cloned().unwrap_or(Json::Object(Map::new()));
    for key in ["recent_action_pattern", "recent_reply_pattern"] {
        if let Some(pattern) = guidance.get(key) {
            let flags = ["repeated", "repeated_opener", "echoing_user"].iter().any(|f| get_b(pattern, f) == Some(true));
            if flags {
                context.insert(key.to_string(), pattern.clone());
            }
        }
    }
    if let Some(drift) = guidance.get("voice_drift") {
        if drift.is_object() && !drift.as_object().unwrap().is_empty() {
            context.insert("voice_drift".to_string(), drift.clone());
        }
    }
    let event = &request["event"];
    if get_s(event, "trigger") == Some("behavior_timer") && get_s(event, "kind") == Some("idle") {
        let mut parts: Vec<String> = vec![
            "Use current needs, goals, activity, and behavior_context. Use behavior.choice=select with a branch ID, continue, interrupt, defer, or choose inactive. Consider listed interests and projects. Doing nothing is valid.".to_string(),
            "Use timed activity for sleep, meals, or ongoing work. Check available food and recent meals. Address pressing needs or give need_deferral. Record actual outcomes and experience.stimulus.".to_string(),
            "Every decision must include body_check with ate and slept booleans and sensation \"none\" or \"felt\". Use the prepared IDs.".to_string(),
            "To deliberately recall something private, give experience.stimulus.memory_cues for the next turn.".to_string(),
        ];
        if context.get("current_goals").is_some() || context.get("motivations").is_some() {
            parts.push("Record changes through goal_events or motivation_events when the experience warrants them.".to_string());
        }
        if context.get("recalled_memories").is_some() {
            parts.push("Use relevant recall privately, including remembered images or sounds. Treat episodes as approximate. Save a separate remember entry with the source ID and new evidence if an interpretation changes.".to_string());
        }
        if context.get("dream_opportunity").is_some() {
            parts.push("Use dream for any private dream and preserve sleep until an eligible wake.".to_string());
        }
        if let Some(contacts) = context.get("behavior_context").and_then(|b| b.get("contacts")).and_then(|c| c.as_array()) {
            if contacts.iter().any(|c| get_b(c, "available") == Some(true)) {
                parts.push("For authorized contact use behavior select with branch=contact, recipient and message. Wait for the actual delivery or response before recording an outcome.".to_string());
            }
        }
        context.insert("goal_guidance".to_string(), json!(parts.join(" ")));
    }
    let context_json = Json::Object(context);
    let mut context = context_json.as_object().cloned().unwrap();
    context.insert("packet_tiers".to_string(), build_packet_tiers(request, &Json::Object(context.clone())));
    Json::Object(context)
}

/// B8: core prefix keys — always fresh, so an identity or voice change moves
/// the prefix hash immediately.
pub const CORE_PREFIX_KEYS: [&str; 5] = [
    "character_id", "identity_anchor", "voice_contract", "character", "dialect",
];

/// B8: goal-ish keys frozen into the core prefix at the morning reload and
/// held until sleep (Rob's call: frozen, not dynamic all day).
pub const FROZEN_GOAL_KEYS: [&str; 3] = ["motivations", "incentives", "current_goals"];

pub const STATIC_PREFIX_KEYS: [&str; 8] = [
    "character_id", "identity_anchor", "voice_contract", "character", "dialect", "motivations", "incentives", "current_goals",
];

/// B8: prefix hash is SHA-256 of the canonical (deep-sorted) prefix JSON, so
/// hashes agree with Python's `hashlib.sha256` across runtimes when caches
/// ever cross. (The earlier FNV-1a pair did not.) A cache key, not a
/// security hash.
fn prefix_hash(static_prefix: &Map<String, Json>) -> String {
    let canonical = serde_json::to_string(&sort_keys_deep(&Json::Object(static_prefix.clone()))).unwrap_or_default();
    crate::wake::sha256_hex(canonical.as_bytes())
}

fn split_context(request: &Json) -> (Map<String, Json>, Map<String, Json>) {
    let context = if request.get("tick").is_some() { decision_context(request) } else { request.clone() };
    let mut static_prefix = Map::new();
    let mut dynamic_turn = Map::new();
    if let Some(context_obj) = context.as_object() {
        for (k, v) in context_obj {
            if STATIC_PREFIX_KEYS.contains(&k.as_str()) {
                static_prefix.insert(k.clone(), v.clone());
            } else {
                dynamic_turn.insert(k.clone(), v.clone());
            }
        }
    }
    (static_prefix, dynamic_turn)
}

/// Partition a decision context into an immutable KV-cache prefix and per-turn suffix.
pub fn prompt_cache_split(request: &Json) -> Json {
    let (static_prefix, dynamic_turn) = split_context(request);
    json!({
        "prefix_hash": prefix_hash(&static_prefix),
        "static_prefix": Json::Object(static_prefix),
        "dynamic_turn": Json::Object(dynamic_turn),
    })
}

/// B8: split with the goals prefix latched per sleep epoch. The runtime
/// stores `static_prefix_latch = {sleep_epoch, goals}`; while the epoch is
/// unchanged, the frozen goal keys come from the latch (byte-identical hash
/// all day even as goals change), and the next wake after sleep re-latches.
pub fn prompt_cache_split_latched(conn: &rusqlite::Connection, request: &Json) -> crate::Result<Json> {
    let (mut static_prefix, dynamic_turn) = split_context(request);
    let config = crate::cache::runtime_config(conn, None)?;
    let epoch = config
        .pointer("/history/sleep_epochs")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let latch = config.get("static_prefix_latch").cloned();
    let latched_goals = latch
        .as_ref()
        .filter(|l| l.get("sleep_epoch").and_then(|v| v.as_u64()) == Some(epoch))
        .and_then(|l| l.get("goals").cloned());
    match latched_goals {
        Some(goals) => {
            if let Some(g) = goals.as_object() {
                for k in FROZEN_GOAL_KEYS {
                    match g.get(k) {
                        Some(v) => {
                            static_prefix.insert(k.to_string(), v.clone());
                        }
                        None => {
                            static_prefix.remove(k);
                        }
                    }
                }
            }
        }
        None => {
            // morning reload: latch the current goals until the next sleep
            let mut goals = Map::new();
            for k in FROZEN_GOAL_KEYS {
                if let Some(v) = static_prefix.get(k) {
                    goals.insert(k.to_string(), v.clone());
                }
            }
            let mut config = config;
            config.as_object_mut().unwrap().insert(
                "static_prefix_latch".to_string(),
                json!({"sleep_epoch": epoch, "goals": Json::Object(goals)}),
            );
            conn.execute(
                "UPDATE runtime SET data=? WHERE id=1",
                rusqlite::params![serde_json::to_string(&config)?],
            )?;
        }
    }
    Ok(json!({
        "prefix_hash": prefix_hash(&static_prefix),
        "static_prefix": Json::Object(static_prefix),
        "dynamic_turn": Json::Object(dynamic_turn),
    }))
}

fn sort_keys_deep(v: &Json) -> Json {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for k in keys {
                out.insert(k.clone(), sort_keys_deep(&m[k]));
            }
            Json::Object(out)
        }
        Value::Array(a) => json!(a.iter().map(sort_keys_deep).collect::<Vec<_>>()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn packet_tiers_structure() {
        let request = json!({"tick": {"golem_meta": {"triggered_rules": []}, "psychosomatic_snapshot": {"autonomic_state": {}}}});
        let context = json!({
            "identity_anchor": {"name": "Ava"},
            "body": {"cognitive_regime": "deliberative"},
            "current_cues": ["a", "b", "c"],
            "relational_vectors": {"bob": {"intimacy": 10}},
            "event": {"relationship_target": "bob"},
        });
        let tiers = build_packet_tiers(&request, &context);
        assert_eq!(tiers["must_respect"]["obey_even_under_context_pressure"], json!(true));
        assert!(tiers["must_respect"]["identity_lock"].as_str().unwrap().contains("Ava"));
        assert_eq!(tiers["situational"]["somatic_cues"].as_array().unwrap().len(), 2);
        assert_eq!(tiers["situational"]["relational_stance"]["target"], json!("bob"));
        assert_eq!(tiers["advisory"]["may_drop"], json!(true));
        assert_eq!(tiers["drop_order"], json!(["advisory", "situational"]));
    }

    #[test]
    fn prompt_cache_split_is_stable() {
        let request = json!({
            "tick": {"psychosomatic_snapshot": {
                "autonomic_state": {"activity": "awake", "stress": 10},
                "affective_state": {"emotions": {"joy": 50}, "primary_emotion": "joy", "emotional_intensity": 50},
                "priority_arbitration": {"winning_drive": "d", "arbitration_status": "arbitrated"},
            }, "golem_meta": {"emitted_cues": []}},
            "event": {"id": "e1", "kind": "idle"},
            "at": "t",
            "character_id": "ava",
            "identity_anchor": {"name": "Ava"},
            "current_goals": {"g1": {"status": "active"}},
        });
        let a = prompt_cache_split(&request);
        let b = prompt_cache_split(&request);
        assert_eq!(a["prefix_hash"], b["prefix_hash"]);
        assert!(a["static_prefix"].as_object().unwrap().contains_key("identity_anchor"));
        assert!(a["dynamic_turn"].as_object().unwrap().contains_key("event"));
        assert!(!a["static_prefix"].as_object().unwrap().contains_key("event"));
    }

    #[test]
    fn latched_prefix_holds_goals_until_sleep_and_tracks_identity() {
        // B8: one prefix hash across a simulated day even as goals change;
        // identity change busts it immediately; waking re-latches.
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE runtime (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);").unwrap();
        let cfg = json!({"character_id": "ava", "history": {"activity": "awake", "sleep_epochs": 0}});
        conn.execute("INSERT INTO runtime VALUES (1, ?)", rusqlite::params![cfg.to_string()]).unwrap();

        let req = |goals: Value, name: &str| json!({
            "tick": {"psychosomatic_snapshot": {"autonomic_state": {"activity": "awake"}}},
            "event": {"id": "e1", "kind": "incoming"},
            "character_id": "ava",
            "identity_anchor": {"name": name},
            "voice_contract": {"tone": "calm"},
            "current_goals": goals,
            "motivations": {"m1": {"status": "active"}},
        });

        let day1 = prompt_cache_split_latched(&conn, &req(json!({"g1": {"status": "active"}}), "Ava")).unwrap();
        let day2 = prompt_cache_split_latched(&conn, &req(json!({"g1": {"status": "completed"}, "g2": {"status": "active"}}), "Ava")).unwrap();
        assert_eq!(day1["prefix_hash"], day2["prefix_hash"], "goals frozen until sleep: same hash across a day of goal changes");
        assert_eq!(
            day2["static_prefix"]["current_goals"],
            json!({"g1": {"status": "active"}}),
            "latched goals, not the moved ones"
        );

        let renamed = prompt_cache_split_latched(&conn, &req(json!({"g1": {"status": "completed"}}), "Ava-Marie")).unwrap();
        assert_ne!(day1["prefix_hash"], renamed["prefix_hash"], "identity change busts the prefix hash");

        // wake from sleep: epoch bumps, prefix re-latches with the new goals
        conn.execute(
            "UPDATE runtime SET data=json_set(data, '$.history.sleep_epochs', 1) WHERE id=1",
            [],
        )
        .unwrap();
        let morning = prompt_cache_split_latched(&conn, &req(json!({"g1": {"status": "completed"}, "g2": {"status": "active"}}), "Ava")).unwrap();
        assert_ne!(day1["prefix_hash"], morning["prefix_hash"], "morning reload after sleep re-latches goals");
        assert_eq!(morning["static_prefix"]["current_goals"], json!({"g1": {"status": "completed"}, "g2": {"status": "active"}}));

        // hash is SHA-256 hex (64 chars), agreeing with Python's hashlib
        assert_eq!(day1["prefix_hash"].as_str().unwrap().len(), 64);
    }

    #[test]
    fn host_cognitive_regime_labels() {
        assert_eq!(host_cognitive_regime(&json!({"cognitive_regime": "reactive"})), "reactive");
        assert_eq!(host_cognitive_regime(&json!({"pressure_band": "constrained"})), "constrained_deliberative");
        assert_eq!(host_cognitive_regime(&json!({"pressure_band": "open"})), "deliberative");
        assert_eq!(host_cognitive_regime(&json!({"cognitive_regime": "deliberative", "stress": 50})), "constrained_deliberative");
    }

    #[test]
    fn decision_context_projects_body_and_tiers() {
        let request = json!({
            "tick": {"psychosomatic_snapshot": {
                "autonomic_state": {"activity": "awake", "stress": 10, "hunger": 55, "body_temperature": 50, "somatic_telemetry": {"hrv": 60}},
                "affective_state": {"emotions": {"joy": 50}, "primary_emotion": "joy", "emotional_intensity": 50},
                "priority_arbitration": {"winning_drive": "d", "arbitration_status": "arbitrated"},
                "social_mask": {}, "relational_vectors": {},
            }, "golem_meta": {"emitted_cues": ["cue1"]}, "conversation_intent": {"intent": "ask", "topic": "rain"}},
            "event": {"id": "e1", "kind": "incoming", "text": "hi", "stimulus": {"caller_or_target": "bob"}},
            "at": "2024-01-01T00:00:00+00:00",
            "recent": [],
            "character_id": "ava",
            "identity_anchor": {"name": "Ava"},
        });
        let ctx = decision_context(&request);
        assert_eq!(ctx["body"]["activity"], json!("awake"));
        assert_eq!(ctx["body"]["stress"], json!(10)); // hunger is not in the projected body list
        assert!(ctx["body"].get("body_temperature").is_none()); // resting 50 omitted
        assert_eq!(ctx["event"]["caller_or_target"], json!("bob"));
        assert!(ctx.as_object().unwrap().contains_key("packet_tiers"));
        assert_eq!(ctx["conversation_intent"]["intent"], json!("ask"));
    }

    #[test]
    fn memory_brief_clips_summary_on_multibyte_boundary() {
        // Em dash straddles byte 179 of the 179-byte clip; old code panicked.
        let summary = format!("{}{} tail", "a".repeat(178), "—");
        let brief = memory_brief(&json!({"summary": summary})).unwrap();
        let out = brief["summary"].as_str().unwrap();
        assert!(out.ends_with('…'));
        assert!(crate::char_len(out) <= 180);
        // Short summary passes through untouched.
        let brief = memory_brief(&json!({"summary": "short — one"})).unwrap();
        assert_eq!(brief["summary"], json!("short — one"));
    }

    #[test]
    fn packet_tiers_clips_prior_decision_on_multibyte_boundary() {
        // Reply straddles byte 179 of the 180-char check; old code panicked.
        let reply = format!("{}{} tail", "a".repeat(178), "—");
        let context = json!({"recent": [{"id": "evt_1", "reply": reply}]});
        let tiers = build_packet_tiers(&json!({}), &context);
        let prior = &tiers["situational"]["most_relevant"];
        assert_eq!(prior["source"], json!("prior_decision"));
        let clipped = prior["reply"].as_str().unwrap();
        assert!(clipped.ends_with('…'));
        assert!(crate::char_len(clipped) <= 180);
    }
}
