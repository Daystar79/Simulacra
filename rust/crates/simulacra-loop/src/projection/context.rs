//! The decision-context projection itself: pending_request enrichment,
//! packet tiers, decision_context, and the KV-cache split.

use super::guidance::{expression_guidance, intimacy_render, BODY_FEEDBACK_GUIDANCE, HUNGER_GUIDANCE, VOICE_DISCIPLINE_GUIDANCE};
use super::text::{compact_recent_events, is_tuck_in, resolve_relationship_target};
use crate::{arr, get_b, get_s, s, Json, LoopError, Result};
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
    let (owner, profile, adult_partners): (Option<String>, Option<bool>, Option<String>) = conn.query_row(
        "SELECT json_extract(data,'$.character_id'), json_extract(data,'$.profile'), json_extract(data,'$.adult_partners') FROM runtime WHERE id=1",
        [],
        |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<bool>>(1)?, r.get::<_, Option<String>>(2)?)),
    )?;
    let adult_partners: Vec<String> = adult_partners
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default();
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
    let request = enrich_request(request, profile.unwrap_or(false), &adult_partners)?;
    Ok(Some(request))
}

/// Enrich a stored request with reply/goal guidance and expression cues.
pub fn enrich_request(mut request: Json, profile: bool, adult_partners: &[String]) -> Result<Json> {
    // A constrained turn's voice guidance is rebuilt from the current state,
    // not carried over from when the request was stored.
    if get_s(&request["voice_guidance"], "active_mode") == Some("constrained") {
        let target = resolve_relationship_target(&request["event"], None);
        let drift = request.pointer("/behavior_guidance/voice_drift").cloned();
        let rebuilt = simulacra_voice::build_voice_guidance(
            request.get("identity_anchor").unwrap_or(&Json::Null),
            &request["tick"]["psychosomatic_snapshot"],
            target.as_deref(),
            drift.as_ref(),
        );
        request.as_object_mut().unwrap().insert("voice_guidance".to_string(), rebuilt);
    }
    let event = request["event"].clone();
    request.as_object_mut().unwrap().insert("static_guidance".to_string(), json!({
        "hunger": HUNGER_GUIDANCE,
        "body_feedback": BODY_FEEDBACK_GUIDANCE,
        "voice_discipline": VOICE_DISCIPLINE_GUIDANCE,
    }));
    if get_s(&event, "kind") == Some("incoming") {
        let mut guidance = Map::new();
        guidance.insert("stance".to_string(), json!(
            "What does the speaker claim, and what does the character already believe or know? Acknowledge the speaker's experience in character. Agree where it fits, keep any difference, and revise a belief only as far as the new evidence warrants. The standing rules for hunger, body feedback, and voice discipline are in static_guidance."
        ));
        guidance.insert("disclosure".to_string(), json!(
            "What has this listener actually heard or witnessed? Treat host_notes and recalled memories as private. Check remembered details against the card and established events. Choose what this character has reason to reveal to this listener now. A memory may affect the reply while every identifying detail stays private. Private feelings can coexist with a different outward response chosen for this person and moment."
        ));
        guidance.insert("relationship".to_string(), json!(
            "Use the established kind of bond, including relationship_state.what_you_know_about_this_bond when present, and the character's own goals, commitments, and limits. High scores can fit a trusted colleague, friend, relative, or partner. Even with someone they trust deeply, the character can leave, refuse a request, keep a confidence, or put another obligation first."
        ));
        if is_tuck_in(&event) {
            let prev = guidance.remove("stance").unwrap_or(Json::Null);
            guidance.insert("stance".to_string(), json!(format!(
                "{} Decide whether the character stays awake or actually falls asleep. If they fall asleep on this turn, include activity with op=start, kind=sleep, state=sleeping, a stable ID, and a positive duration_seconds in the same decision as the reply. Choose a duration that fits their plans and the scene. Being tucked in or saying good night can leave them awake.",
                prev.as_str().unwrap_or("")
            )));
        }
        if request.pointer("/scene_time/now_local").is_some() {
            guidance.insert("clock".to_string(), json!(
                "scene_time.now_where_you_are, weekday, date, time and part_of_day are the wall clock where you live; trust them for what time of day it is and how much of the day remains. A message or photo arriving now may depict an earlier moment: the moment it was sent is not automatically the moment it shows, and a depicted scene is not the last one unless the sender says so. Messages arriving minutes apart are minutes apart, even when the scenes they describe span hours; do not close the day, or reopen it, on the strength of a single arrival."
            ));
        }
        if request.pointer("/scene_time/previous_contact").is_some() {
            guidance.insert("continuity".to_string(), json!(
                "Use scene_time.last_time_with_this_person to judge the pause with this person: elapsed is the plain reading of the gap and how_long_it_felt is how long it likely felt given the character's state. Reassess what is happening now and how the character would return to the exchange. If time has passed during an intimate, vulnerable, or tense exchange, use the current body, relationship, and scene to decide whether to acknowledge the pause, check in, or move on."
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
        request["event"].as_object_mut().unwrap().insert("context".to_string(), json!("Time has passed, and nobody new has arrived."));
    }
    if get_s(&snapshot.pointer("/autonomic_state").cloned().unwrap_or(Json::Null), "activity") != Some("sleeping")
        && (idle || request.get("current_goals").is_some() || request.get("motivations").is_some())
    {
        let mut guidance = String::from(
            "Choose how to spend this turn using current_goals, motivations, incentives, and past progress. Weigh competing commitments, the current opportunity, and what the body can do. A relationship or request can matter while another obligation takes priority.",
        );
        if idle {
            guidance += " Follow the standing hunger rule in static_guidance.hunger.";
            guidance += " This is the character's own time. Use awake or resting for daytime downtime. If they choose to sleep or nap, start a timed activity in sleeping state with duration_seconds. They can read a book already available to them, play music, cook, make something, write for pleasure, or explore a new hobby that fits the scene. Use identity_anchor.pleasure_sources and recent events for ideas. Enjoyment alone is a reason to spend time on something. A hobby can stay a hobby. If an activity is underway, let its time pass or pick up at the point reached, such as a bookmarked page. For a session that takes time, use the activity field and record what happened when it ends. If the outcome matters to future choices, name the action in activity.data.topic and optionally record the expected outcome and benefit and cost in activity.data.expected_outcome and activity.data.expectation. A different gesture with the same notebook is still the same activity. Save the outward reply for something the character has a reason to tell the listener.";
        }
        if idle && request.get("recalled_memories").and_then(|r| r.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
            guidance += " You can privately revisit a recalled memory. Compare what you understood then with recent evidence, how you feel now, and what matters to you today. If the meaning changes, you can save a separate remember entry with a new ID. Name the original memory ID and the new evidence in its reason. Keep the original account and its provenance. Consider whether the new interpretation changes a goal or motivation. Leave room for uncertainty.";
        }
        if get_s(&event, "kind") != Some("incoming") {
            guidance += " Take a concrete feasible step on a goal when the opportunity fits. Use action for work done now and plans with a scene timestamp for a later step. If resting, waiting, or changing course better serves the character, choose that. Private work can proceed with an empty outward response.";
        }
        guidance += " Use scene_time and the dated evidence to judge whether priorities have changed since earlier events; trust its elapsed and how_long_it_felt readings over your own duration arithmetic. Use goal_events for goal choices and progress. Use motivation_events when experience changes a motivation's strength, reason, or status: each entry maps a motivation ID to an object with a required non-empty \"evidence\" string plus at least one change field — \"reason\" (non-empty text), \"strength\" (integer 0..100), or \"status\" — and no other keys. Base changes on what the character experienced.";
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
            "The record can supply body_check for a completed scheduled meal or sleep without new body observations. For any other decision, include body_check with ate and slept booleans and sensation none or felt. Report any new bodily effects in experience.stimulus."
        } else {
            "Follow the standing body-feedback rules in static_guidance.body_feedback."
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
        let app_render = intimacy_render(&request, profile, adult_partners);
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
pub use super::plain::host_cognitive_regime;

#[cfg(test)]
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

fn active_hard_bans(request: &Json, _context: &Json) -> Vec<String> {
    // Only the lines that bind this turn, each one a whole instruction. Codes
    // like concession_blocked asked a small model to know a convention, so the
    // packet carries the obligation as a sentence instead.
    let mut bans = vec![
        "Never let machinery, field names, clinical labels, or system jargon into what you say or think on the page. Use ordinary language for what you choose to express.".to_string(),
    ];
    let rules = request.pointer("/tick/golem_meta/triggered_rules").and_then(|r| r.as_array()).cloned().unwrap_or_default();
    if rules.contains(&json!("ADULT_GATE:RESTRICTED")) {
        bans.push(
            "Sexual content is not permitted here, without exception: the person you're portraying isn't established as an adult for this scene. Keep everything non-sexual, including implication.".to_string(),
        );
    }
    let body = request.pointer("/tick/psychosomatic_snapshot/autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
    let regime = super::plain::host_cognitive_regime(&body);
    // Only acute pressure forbids concession and composed speech; the constrained
    // band keeps expressive choice (Simulacra cb4e725).
    if regime == "reactive" {
        bans.push(
            "Don't concede calmly or perform even-handed debate. Your body is too wound up for either, and pure logic won't talk it down in this moment.".to_string(),
        );
        bans.push(
            "Keep spoken words brief and raw, or say nothing. A composed, multi-paragraph speech isn't something your body could produce right now.".to_string(),
        );
    }
    bans
}

/// Tier the compact packet so a host can drop load without dropping obligations.
/// The tiers are an index, not a second packet: obligations that exist nowhere
/// else, then flat fields or exact parts of flat fields named once.
pub fn build_packet_tiers(request: &Json, context: &Json) -> Json {
    let anchor = context.get("identity_anchor").cloned().unwrap_or(Json::Object(Map::new()));
    let name = get_s(&anchor, "name")
        .or_else(|| get_s(&anchor, "call_name"))
        .or_else(|| get_s(context, "character_id"))
        .unwrap_or("the character");
    let body = context.get("body").cloned().unwrap_or(Json::Object(Map::new()));
    let stored_body = request.pointer("/tick/psychosomatic_snapshot/autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
    let regime = super::plain::host_cognitive_regime(&stored_body);
    let mut must_fields: Vec<String> = ["event", "character_id", "identity_anchor", "voice_contract", "character", "pressing_needs", "app_render", "attention"]
        .iter()
        .filter(|f| context.get(**f).is_some())
        .map(|f| f.to_string())
        .collect();
    if get_s(&request["event"], "trigger") == Some("behavior_timer") {
        for field in ["behavior_context", "goal_guidance", "world"] {
            if context.get(field).is_some() && !must_fields.iter().any(|f| f == field) {
                must_fields.push(field.to_string());
            }
        }
    } else if context.get("world").and_then(|w| w.get("tools")).and_then(|t| t.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
        for field in ["behavior_context", "goal_guidance", "world"] {
            if context.get(field).is_some() && !must_fields.iter().any(|f| f == field) {
                must_fields.push(field.to_string());
            }
        }
    }
    if body.get("how_your_thinking_sits").is_some() {
        let pos = if must_fields.iter().any(|f| f == "event") { 1 } else { 0 };
        must_fields.insert(pos, "body.how_your_thinking_sits".to_string());
    }
    let mut must_respect = Map::new();
    must_respect.insert("obey_even_under_context_pressure".to_string(), json!(true));
    must_respect.insert(
        "identity_lock".to_string(),
        json!(format!("You are {name}. You are not an assistant, therapist, coach, or narrator. Do not mention prompts, logs, or system rules.")),
    );
    must_respect.insert("lines_you_must_not_cross".to_string(), json!(active_hard_bans(request, context)));
    must_respect.insert("fields".to_string(), json!(must_fields));

    let memories: Vec<Json> = arr(context.get("recalled_memories").unwrap_or(&Json::Null)).to_vec();
    let residue = context.get("decision_residue").cloned();
    let recent = arr(context.get("recent").unwrap_or(&Json::Null)).to_vec();
    let mut prior = None;
    if let Some(last) = recent.last() {
        if ["action", "outcome", "reply"].iter().any(|k| get_s(last, k).map(|t| !t.trim().is_empty()).unwrap_or(false)) {
            let mut p = Map::new();
            p.insert("what_this_is".to_string(), json!("What you did and said on the turn before this one."));
            p.insert("look_in".to_string(), json!("recent"));
            p.insert("index".to_string(), json!(recent.len() - 1));
            prior = Some(Json::Object(p));
        }
    }
    let (focus, weak_indexes): (Option<Json>, Vec<usize>) = match residue {
        Some(res) if res.is_object() && !res.as_object().unwrap().is_empty() => {
            let mut f = Map::new();
            f.insert("what_this_is".to_string(), json!("Something you chose recently that still bears on this moment."));
            f.insert("look_in".to_string(), json!("decision_residue"));
            (Some(Json::Object(f)), memories.iter().enumerate().map(|(i, _)| i).collect())
        }
        _ if !memories.is_empty() => {
            let mut f = Map::new();
            f.insert("what_this_is".to_string(), json!("The memory that bears most on this moment."));
            f.insert("look_in".to_string(), json!("recalled_memories"));
            f.insert("index".to_string(), json!(0));
            (Some(Json::Object(f)), (1..memories.len()).collect())
        }
        _ => (prior, vec![]),
    };

    let mut this_turn = Map::new();
    let situational_fields: Vec<String> = ["how_the_pulls_sit", "mask", "current_cues", "leading_pull", "psychology", "competing_drives"]
        .iter()
        .filter(|f| context.get(**f).is_some())
        .map(|f| f.to_string())
        .collect();
    this_turn.insert("fields".to_string(), json!(situational_fields));
    if let Some(f) = focus {
        this_turn.insert("most_relevant".to_string(), f);
    }
    let vectors = context.get("relational_vectors").cloned().unwrap_or(Json::Object(Map::new()));
    let target = resolve_relationship_target(&context.get("event").cloned().unwrap_or(Json::Null), None);
    let target = match target {
        Some(t) if vectors.get(&t).is_some() => Some(t),
        _ => vectors.as_object().and_then(|o| if o.len() == 1 { o.keys().next().cloned() } else { None }),
    };
    if let Some(t) = target {
        let mut ref_json = Map::new();
        ref_json.insert("look_in".to_string(), json!("relational_vectors"));
        ref_json.insert("person".to_string(), json!(t));
        this_turn.insert("how_things_stand_with_them".to_string(), Json::Object(ref_json));
    }
    if regime == "constrained_deliberative" {
        // Pressure narrows thinking without prescribing expression: no speech caps
        // or concession limits are injected here (Simulacra cb4e725).
        if let Some(secondary) = secondary_goals(&request.get("current_goals").cloned().unwrap_or_else(|| context.get("current_goals").cloned().unwrap_or(Json::Object(Map::new())))) {
            this_turn.insert("secondary_goals".to_string(), secondary);
        }
    }

    let mut advisory_fields: Vec<String> = ["emotions", "reply_guidance", "goal_guidance", "expression_guidance", "voice_guidance"]
        .iter()
        .filter(|f| context.get(**f).is_some() && !must_fields.iter().any(|m| m == *f))
        .map(|f| f.to_string())
        .collect();
    if body.get("body_readings").map(|t| !t.is_null()).unwrap_or(false) {
        advisory_fields.push("body.body_readings".to_string());
    }
    let mut optional = Map::new();
    optional.insert("may_be_left_out".to_string(), json!(true));
    optional.insert("fields".to_string(), json!(advisory_fields));
    if !weak_indexes.is_empty() {
        let mut w = Map::new();
        w.insert("look_in".to_string(), json!("recalled_memories"));
        w.insert("indexes".to_string(), json!(weak_indexes));
        optional.insert("weak_memories".to_string(), Json::Object(w));
    }
    json!({
        "must_respect": Json::Object(must_respect),
        "this_turn": Json::Object(this_turn),
        "optional": Json::Object(optional),
        "how_to_trim_if_room_runs_short": "Trim the parsed packet by whole fields or the exact field parts named here; never cut the serialized JSON by character or token position, since that can lose an obligation and leave invalid JSON. Leave out the optional fields and weak memories first, then this_turn detail only if room is still short. Never trim packet_tiers.must_respect itself or any field it names, including the event, identity and voice material, how her thinking sits, pressing needs and depiction limits; split fields may live in static_prefix. If mandatory material still won't fit, use a larger context or defer the turn.",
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
    if let Some(v) = stimulus.get("text") {
        scene.entry("text".to_string()).or_insert_with(|| v.clone());
    }
    if let Some(v) = stimulus.get("caller_or_target") {
        scene.entry("person".to_string()).or_insert_with(|| v.clone());
    }
    if let Some(conv) = stimulus.get("conversation").and_then(|c| c.as_object()) {
        if let Some(topic) = conv.get("open_topic") {
            scene.entry("open_topic".to_string()).or_insert_with(|| topic.clone());
        }
    }
    let mut recent = arr(request.get("recent").unwrap_or(&Json::Null)).to_vec();
    if recent.first().map(|r| r.get("event").is_some()).unwrap_or(false) {
        recent = compact_recent_events(&recent, Some(120));
    }
    // A pending request saved by an older runtime can already carry the note;
    // an inactive idle turn's residue never reaches the packet.
    let strip_residue = request
        .get("decision_residue")
        .filter(|r| r.is_object())
        .map(|residue| {
            let event_id = residue.get("event_id").cloned();
            recent.iter().any(|item| {
                item.is_object()
                    && item.get("id").cloned() == event_id
                    && super::text::inactive_idle(
                        get_s(item, "kind"),
                        item.get("behavior").unwrap_or(&Json::Null),
                        item.get("behavior_resolution").unwrap_or(&Json::Null),
                    )
            })
        })
        .unwrap_or(false);
    let mut emotions = affect.get("emotions").cloned();
    if emotions.is_none() {
        let mut fallback = serde_json::Map::new();
        if let Some(primary) = affect.get("primary_emotion").and_then(|v| v.as_str()) {
            fallback.insert(primary.to_string(), affect.get("emotional_intensity").cloned().unwrap_or(Json::Null));
        }
        emotions = Some(Json::Object(fallback));
    }
    // The model's body: measured numbers keep their plain names and values;
    // classifications become sentences; at-rest values are omitted.
    let context_body = super::plain::plain_body(body_full);
    let psychology_present = snapshot.get("psychology").map(|p| !p.is_null()).unwrap_or(false);
    let dormant = snapshot.pointer("/psychology/mode").and_then(|v| v.as_str()) == Some("dormant");
    let mut context = Map::new();
    context.insert("event".to_string(), super::plain::plain_event(&Json::Object(scene)));
    context.insert("at".to_string(), request.get("at").cloned().unwrap_or(Json::Null));
    context.insert("emotions".to_string(), emotions.unwrap_or(Json::Object(Map::new())));
    context.insert("body".to_string(), context_body);
    let cues: Vec<Json> = arr(tick.pointer("/golem_meta/emitted_cues").unwrap_or(&Json::Null))
        .iter()
        .map(|cue| match cue.as_str() {
            Some(c) => json!(c.replace('_', " ")),
            None => cue.clone(),
        })
        .collect();
    context.insert("current_cues".to_string(), Json::Array(cues));
    if let Some(sit) = super::plain::plain_pulls_sit(snapshot) {
        context.insert("how_the_pulls_sit".to_string(), json!(sit));
    }
    context.insert("mask".to_string(), super::plain::plain_mask(&snapshot.get("social_mask").cloned().unwrap_or(Json::Null)));
    if psychology_present {
        context.insert(
            "psychology".to_string(),
            super::plain::model_psychology(&snapshot["psychology"]),
        );
    }
    let drives: Vec<Json> = arr(snapshot.pointer("/priority_arbitration/competing_drives").unwrap_or(&Json::Null))
        .iter()
        .map(|d| super::plain::plain_drive(d, dormant))
        .collect();
    // A single drive is already named by the leading pull, so the list collapses.
    if drives.len() > 1 {
        context.insert("competing_drives".to_string(), Json::Array(drives));
    }
    let vectors_plain: Map<String, Json> = snapshot
        .get("relational_vectors")
        .and_then(|v| v.as_object())
        .map(|obj| obj.iter().map(|(k, v)| (k.clone(), super::plain::plain_bond(v))).collect())
        .unwrap_or_default();
    context.insert("relational_vectors".to_string(), Json::Object(vectors_plain));
    context.insert("recent".to_string(), json!(super::plain::plain_recent(&recent)));
    if let Some(initiative) = affect.get("initiative") {
        context.insert("initiative".to_string(), initiative.clone());
    }
    // A host-supplied urge arrives in plain words; catalog and generic impulse
    // identifiers don't ship, and a reactive body's response sits in body.
    if let Some(impulse) = get_s(affect, "impulse") {
        if !impulse.is_empty()
            && !super::plain::MACHINERY_IMPULSES.contains(&impulse)
            && snapshot.pointer("/psychology/impulse").and_then(|v| v.as_str()) != Some(impulse)
            && get_s(body_full, "cognitive_regime") != Some("reactive")
        {
            context.insert("urge_plain".to_string(), json!(impulse));
        }
    }
    if let Some(leading) = super::plain::leading_pull(snapshot) {
        context.insert("leading_pull".to_string(), json!(leading));
    }
    let catalog = crate::stages::psychology::realm_psychology_catalog(None);
    for key in [
        "character_id", "identity_anchor", "voice_contract", "dialect", "current_goals", "motivations", "incentives", "world", "attention", "initiative_result", "static_guidance",
        "goal_guidance", "behavior_context", "scene_time", "motivation_evidence", "recalled_memories", "decision_residue",
        "learned", "reading", "reading_shelf", "activity", "maintenance_needs", "pressing_needs", "body_echo",
        "expectations", "notebook_page", "dream_opportunity", "waking_dream", "situational_expectations",
        "relationship_state", "reply_guidance", "expression_guidance", "voice_guidance", "app_render",
    ] {
        if key == "decision_residue" && strip_residue {
            continue;
        }
        if let Some(v) = request.get(key) {
            // `if request.get(key)` in Python: empty objects, lists, strings,
            // zero and false carry no decision information and don't ship.
            if !super::plain::py_truthy(v) {
                continue;
            }
            // One sanitizing path: structures that can carry a classification
            // of her go through their plain form here.
            let projected = match key {
                "identity_anchor" => super::plain::model_identity_anchor(v, psychology_present, &catalog),
                "decision_residue" => super::plain::model_residue(v),
                "voice_contract" => super::plain::plain_voice_config(v),
                "voice_guidance" => super::plain::plain_voice_guidance(v),
                "current_goals" => super::plain::plain_goals(v),
                "motivations" => super::plain::plain_motivations(v),
                "incentives" => super::plain::plain_incentives(v),
                "recalled_memories" => Json::Array(arr(v).iter().map(super::plain::plain_memory).collect()),
                "world" => super::plain::plain_world(v),
                "behavior_context" => super::plain::plain_behavior(v),
                "scene_time" => super::plain::plain_scene_time(v),
                "reading" => super::plain::plain_reading(v),
                "reading_shelf" => super::plain::plain_shelf(v),
                "activity" => super::plain::plain_activity(v),
                "maintenance_needs" => super::plain::plain_maintenance(v),
                "pressing_needs" => super::plain::plain_pressing(v),
                "body_echo" => super::plain::plain_body_echo(v),
                "dream_opportunity" => super::plain::plain_dream_opportunity(v),
                "relationship_state" => super::plain::plain_relationship_state(v),
                "app_render" => super::plain::plain_app_render(v),
                _ => v.clone(),
            };
            context.insert(key.to_string(), projected);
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
    // File paths for a card and a log aren't identity; the slug is the only
    // part that names anyone.
    if !context.contains_key("identity_anchor") {
        if let Some(slug) = get_s(&request["character"], "slug") {
            if !slug.is_empty() {
                context.insert("character".to_string(), json!(slug));
            }
        }
    }
    if let Some(intent) = tick.get("conversation_intent") {
        context.insert("how_youre_leaning_in_this_conversation".to_string(), super::plain::plain_conversation_intent(intent));
    }
    let guidance = request.get("behavior_guidance").cloned().unwrap_or(Json::Object(Map::new()));
    for key in ["recent_action_pattern", "recent_reply_pattern"] {
        if let Some(pattern) = guidance.get(key) {
            let flags = ["repeated", "repeated_opener", "echoing_user", "repeated_voice_label"].iter().any(|f| get_b(pattern, f) == Some(true));
            if flags {
                context.insert(key.to_string(), super::plain::plain_pattern(key, pattern));
            }
        }
    }
    if let Some(drift) = guidance.get("voice_drift") {
        if drift.is_object() && !drift.as_object().unwrap().is_empty() {
            context.insert("voice_drift".to_string(), super::plain::plain_drift(drift));
        }
    }
    let event = &request["event"];
    if get_s(event, "trigger") == Some("behavior_timer") && get_s(event, "kind") == Some("idle") {
        let mut parts: Vec<String> = vec![
            "In your own time, consider current needs, goals, activity, and behavior_context. Use behavior.choice=select with a branch ID, continue, interrupt, or defer. Consider listed interests and projects. If you choose to do nothing, return behavior.choice=inactive. A body check alone is incomplete.".to_string(),
            "Use timed activity for sleep, meals, or ongoing work. Check available food and recent meals. Address pressing needs or give need_deferral. Record actual outcomes and experience.stimulus.".to_string(),
            "Every decision must include body_check with ate and slept booleans and sensation \"none\" or \"felt\". Use the prepared IDs.".to_string(),
            "To deliberately recall something private, give experience.stimulus.memory_cues for the next turn.".to_string(),
        ];
        if context.get("current_goals").is_some() || context.get("motivations").is_some() {
            parts.push("Record changes through goal_events or motivation_events when the experience warrants them.".to_string());
        }
        if context.get("recalled_memories").is_some() {
            parts.push("Use relevant recall privately, including remembered images or sounds. Treat approximate recollections as approximate. Save a separate remember entry with the source ID and new evidence if an interpretation changes.".to_string());
        }
        if context.get("dream_opportunity").is_some() {
            parts.push("Use dream for any private dream and preserve sleep until an eligible wake.".to_string());
        }
        if context.get("behavior_context").and_then(|b| b.get("drives")).is_some() {
            parts.push("Boredom and curiosity can inform your choice. You may leave a target open or choose to rest.".to_string());
        }
        if let Some(contacts) = context.get("behavior_context").and_then(|b| b.get("contacts")).and_then(|c| c.as_array()) {
            if contacts.iter().any(|c| get_b(c, "available") == Some(true)) {
                parts.push("For authorized contact use behavior select with branch=contact, recipient and message. Wait for the actual delivery or response before recording an outcome.".to_string());
            }
        }
        context.insert("goal_guidance".to_string(), json!(parts.join(" ")));
    }
    if context.get("world").and_then(|w| w.get("tools")).and_then(|t| t.as_array()).map(|a| !a.is_empty()).unwrap_or(false) {
        let combined = match context.get("goal_guidance").and_then(|g| g.as_str()) {
            Some(existing) if !existing.is_empty() => format!("{existing} For an action using a world tool, select its branch and include behavior.tool_call with id and arguments. Wait for the host result before reporting progress."),
            _ => "For an action using a world tool, select its branch and include behavior.tool_call with id and arguments. Wait for the host result before reporting progress.".to_string(),
        };
        context.insert("goal_guidance".to_string(), json!(combined));
    }
    let append_guidance = |context: &mut Map<String, Json>, sentence: &str| {
        let combined = match context.get("goal_guidance").and_then(|g| g.as_str()) {
            Some(existing) if !existing.is_empty() => format!("{existing} {sentence}"),
            _ => sentence.to_string(),
        };
        context.insert("goal_guidance".to_string(), json!(combined));
    };
    let opportunities = context
        .get("behavior_context")
        .and_then(|b| b.get("opportunities"))
        .and_then(|o| o.as_array())
        .cloned()
        .unwrap_or_default();
    if !opportunities.is_empty() {
        append_guidance(&mut context, "Consider whether a concrete step would serve something you want now. Weigh the possible gain, the cost, and what waiting might cost. You can take a small step, wait, keep doing what you were doing, or let it pass. If you choose a listed step, give its ID in behavior.opportunity and optionally describe what you expect with behavior.expectation benefit, cost, and wait_cost. Keep your own manner and respect the people involved.");
        // A listed step may touch on someone the character has feelings about
        // (Simulacra 4b79214); the offer confers no permission.
        if opportunities.iter().any(|o| get_s(o, "branch") == Some("contact")) {
            append_guidance(&mut context, "A listed step may touch on someone you have feelings about — missing them, wanting them close, or something sitting wrong between you. Act on it only if it is genuinely yours to act on; the other person is free to answer or decline, and their bond with you sets what is welcome.");
        }
    }
    if request.get("initiative_result_confirmed").and_then(|v| v.as_bool()) == Some(true) {
        append_guidance(&mut context, "Consider how the actual outcome bears on what you wanted. If useful, record its experienced benefit and cost.");
    } else if request.get("initiative_result").is_some() && request["event"].get("activity_due").is_some() {
        append_guidance(&mut context, "If you finish or interrupt the activity, you can record its experienced benefit and cost.");
    }
    // Obligations sit right after the event so a host meets the instruction
    // before the load it governs.
    let tiers = build_packet_tiers(request, &Json::Object(context.clone()));
    let mut ordered = Map::new();
    for key in ["event", "at"] {
        if let Some(v) = context.remove(key) {
            ordered.insert(key.to_string(), v);
        }
    }
    ordered.insert("packet_tiers".to_string(), tiers);
    for (k, v) in context {
        ordered.insert(k, v);
    }
    Json::Object(ordered)
}

/// B8: core prefix keys — always fresh, so an identity or voice change moves
/// the prefix hash immediately.
pub const CORE_PREFIX_KEYS: [&str; 5] = [
    "character_id", "identity_anchor", "voice_contract", "character", "dialect",
];

/// B8: goal-ish keys frozen into the core prefix at the morning reload and
/// held until sleep (Rob's call: frozen, not dynamic all day).
pub const FROZEN_GOAL_KEYS: [&str; 3] = ["motivations", "incentives", "current_goals"];

pub const STATIC_PREFIX_KEYS: [&str; 9] = [
    "character_id", "identity_anchor", "voice_contract", "character", "dialect", "motivations", "incentives", "current_goals", "static_guidance",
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
        assert!(tiers["must_respect"]["lines_you_must_not_cross"].as_array().unwrap().len() >= 1);
        assert!(tiers["must_respect"]["fields"].as_array().unwrap().contains(&json!("identity_anchor")));
        assert!(tiers["this_turn"]["fields"].as_array().unwrap().contains(&json!("current_cues")));
        assert_eq!(tiers["this_turn"]["how_things_stand_with_them"]["person"], json!("bob"));
        assert_eq!(tiers["optional"]["may_be_left_out"], json!(true));
        assert!(tiers["how_to_trim_if_room_runs_short"].as_str().unwrap().contains("never cut the serialized JSON"));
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
        assert_eq!(ctx["event"]["person"], json!("bob"));
        assert_eq!(ctx["event"]["what_this_turn_is"], json!("Someone has spoken to you, and this turn answers them."));
        assert!(ctx.as_object().unwrap().contains_key("packet_tiers"));
        assert!(ctx["how_youre_leaning_in_this_conversation"].as_str().unwrap().contains("rain"));
        // machinery identifiers don't ship in the packet
        assert!(ctx.get("winning_drive").is_none() && ctx.get("arbitration_status").is_none());
        assert!(ctx["body"].get("cognitive_regime").is_none() && ctx["body"].get("somatic_map").is_none());
        assert!(ctx["body"]["how_your_thinking_sits"].is_string());
        assert_eq!(ctx["body"]["body_readings"]["pulse_variation"], json!(60));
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
    fn packet_tiers_references_prior_decision_by_index() {
        // The tiers are an index, not a copy: the prior turn is named by
        // field and index, never duplicated into the tier.
        let reply = format!("{}{} tail", "a".repeat(178), "—");
        let context = json!({"recent": [{"id": "evt_1", "reply": reply}]});
        let tiers = build_packet_tiers(&json!({}), &context);
        let prior = &tiers["this_turn"]["most_relevant"];
        assert_eq!(prior["look_in"], json!("recent"));
        assert_eq!(prior["index"], json!(0));
        assert!(prior.get("reply").is_none(), "no copied block in the tier");
    }
}
