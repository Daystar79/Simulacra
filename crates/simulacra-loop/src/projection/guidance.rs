//! Rendering guidance: body echo, expression cues, intimacy ceiling
//! (projection.py guidance helpers).

use super::text::resolve_relationship_target;
use crate::db::character_database;
use crate::golem;
use crate::{b, get_s, i, Json};
use serde_json::{json, Map};
use std::path::Path;

pub const HUNGER_GUIDANCE: &str = "Treat low hunger as background state. Bring it into speech or action only if it is salient to the current scene or fits an independent reason to eat. Use current_cues for what the character feels. A maintenance evaluation is a reason to consider the need in context. Check available food and recent meals before choosing another one.";
pub const BODY_FEEDBACK_GUIDANCE: &str = "Before sending the decision, check what actually happened to the character's body this turn. Report food eaten in experience.stimulus.food_intake unless a timed activity already applies it. If the character chooses to fall asleep now, start an activity with state=sleeping and duration_seconds. Report new bodily sensations in experience.stimulus, using physical_pleasure for pleasant bodily sensations, sexual_pleasure for a confirmed adult's distinctly felt sexual enjoyment, and somatic_map for localized observations. Non-sexual comfort has its own channels: social_comfort (being held or reassured), playful_stimulation (tickling, light play), and visceral_comfort (warmth from food or drink); none of them raise sexual arousal. Sexual activity moves both pleasure channels: report distinctly sexual enjoyment under sexual_pleasure and also as physical_pleasure, not one instead of the other. Localized touch uses tactile_contact, a contact event can carry thermal_contact as a signed delta (-100 to 100), and physical strain uses musculoskeletal_soreness, ocular_fatigue, or headache. Use senses for direct sight, hearing, smell, taste, and touch observations. Choose scores from what the character experienced. Omit body input on a turn with no new bodily effect. Send these fields even when the character has no outward reply. Every decision must include body_check: {\"ate\": true or false, \"slept\": true or false, \"sensation\": \"none\" or \"felt\", \"peaked\": true or false} - asserted from what actually happened to the character's body this turn, even when all negative. peaked is true exactly when the body state this turn records a peak (body.orgasm); it is rejected both ways when it contradicts the record. Resolve rejects a decision without it.";
pub const VOICE_DISCIPLINE_GUIDANCE: &str = "In presentation, use does for observable action, emotion for visible feeling, tell for a bodily detail, and says for spoken words. Every field is optional. Include what the listener would notice and leave the rest out. Let vocal changes show in how the words come out. The runtime lays out the reply. Keep private feelings in the structured decision rather than presentation. Turn body readings into lived plain speech; never echo field names, clinical psychology labels, or systems/corporate jargon in spoken dialogue. Obey voice_contract and voice_guidance (how your voice sits right now, how it changes for this person, forbidden openers/phrases, and contractions). A rendered reply gets rejected if machinery terms leak into it, along with banned dialogue markers, markdown/bracketed tells, card-banned openers/phrases, or technical/clinical dialect bleed.";

/// Grade a 0-100 body value into faint (1-19), present (20-39), strong (40+).
pub fn cue_band(value: &Json) -> Option<&'static str> {
    let v = value.as_f64()?;
    if v < 1.0 {
        None
    } else if v >= 40.0 {
        Some("strong")
    } else if v >= 20.0 {
        Some("present")
    } else {
        Some("faint")
    }
}

pub const BODY_ECHO_FIELDS: [&str; 13] = [
    "physical_pleasure", "sexual_pleasure", "sexual_arousal", "physical_pain", "emotional_distress",
    "social_comfort", "playful_stimulation", "visceral_comfort", "tactile_contact", "thermal_contact",
    "musculoskeletal_soreness", "ocular_fatigue", "headache",
];

/// The last few self-reported sensations, so a state can build across a scene.
pub fn body_echo(recent: &[Json], at: chrono::DateTime<chrono::Utc>) -> Vec<Json> {
    let mut echoes = Vec::new();
    for entry in recent.iter().rev() {
        if get_s(entry, "status") != Some("resolved") {
            continue;
        }
        let decision = entry.get("decision").cloned().unwrap_or(Json::Object(Map::new()));
        let experience = decision.get("experience").cloned().unwrap_or(Json::Null);
        let stimulus = experience.get("stimulus").cloned().unwrap_or(Json::Null);
        if !stimulus.is_object() {
            continue;
        }
        for field in BODY_ECHO_FIELDS {
            if let Some(value) = stimulus.get(field) {
                if matches!(i(value), Some(n) if n > 0) {
                    let mut item = Map::new();
                    item.insert("field".to_string(), json!(field));
                    item.insert("value".to_string(), value.clone());
                    item.insert("band".to_string(), json!(cue_band(value)));
                    item.insert("at".to_string(), entry.get("at").cloned().unwrap_or(Json::Null));
                    if let Some(at_str) = get_s(entry, "at") {
                        if let Ok(entry_at) = crate::parse_event_time_str(at_str) {
                            let seconds_ago = (at - entry_at).num_seconds().max(0) as f64;
                            item.insert("seconds_ago".to_string(), json!((seconds_ago * 10.0).round() / 10.0));
                        }
                    }
                    echoes.push(Json::Object(item));
                }
            }
        }
        if echoes.len() >= 3 {
            break;
        }
    }
    echoes.truncate(3);
    echoes
}

/// Translate measured body constraints into options for the host's rendering.
pub fn expression_guidance(snapshot: &Json, medium: Option<&str>) -> Option<String> {
    let body = snapshot.get("autonomic_state")?;
    let telemetry = body.get("somatic_telemetry")?;
    if telemetry.is_null() || telemetry.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        return None;
    }
    if get_s(body, "activity") == Some("sleeping") {
        return Some("Use the sleeping posture and breathing. Deliberate gaze, speech and approach require waking.".to_string());
    }
    let bond = snapshot
        .get("relational_vectors")
        .and_then(|v| v.as_object())
        .and_then(|o| o.values().next())
        .cloned()
        .unwrap_or(Json::Object(Map::new()));
    let get_bond = |k: &str| bond.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let tel = |k: &str| telemetry.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let mut cue = if get_s(body, "involuntary_response") == Some("freeze") {
        "Let stillness or a delayed answer carry the moment.".to_string()
    } else if tel("postural_bracing") >= 40.0 {
        "Consider a held stance, a delayed step, or the effort it takes to sustain eye contact.".to_string()
    } else if tel("energy_expenditure") >= 40.0 || tel("register_shift") >= 56.0 {
        "Consider where breath interrupts a phrase or effort shifts the speaker’s usual register.".to_string()
    } else if get_bond("emotional_safety") < 35.0 {
        "Consider preserving distance, looking back to the task, or letting a question go unanswered.".to_string()
    } else if body.get("lingering_arousal").and_then(b).unwrap_or(false) {
        "Residual warmth can stay private while attention returns to the current topic or task.".to_string()
    } else if tel("peripheral_perfusion") >= 62.0 && get_bond("intimacy") >= 50.0 {
        "Consider whether the character feels at ease enough to relax their stance or voice.".to_string()
    } else if tel("peripheral_perfusion") >= 62.0 {
        "Consider whether warmth is felt privately or becomes visible in the scene.".to_string()
    } else {
        "An ordinary pause or an unremarked movement can be enough.".to_string()
    };
    if medium == Some("text") {
        if get_s(body, "involuntary_response") == Some("freeze") || tel("postural_bracing") >= 40.0 {
            cue = "In text, pressure might shorten an answer or leave the message unanswered.".to_string();
        } else if get_bond("emotional_safety") < 35.0 {
            cue = "Keep private details off the page if the character would answer only the practical question.".to_string();
        } else {
            cue = "In text, a specific remembered detail or a second question can carry interest when it fits.".to_string();
        }
    } else if medium == Some("voice") {
        if tel("energy_expenditure") >= 40.0 || tel("register_shift") >= 56.0 {
            cue = "On a voice call, breath may break a phrase early or shift its pitch.".to_string();
        } else {
            cue = "On a voice call, use a pause, a change of subject, or an unhurried reply if it fits.".to_string();
        }
    }
    if get_bond("emotional_safety") == 0.0 {
        cue += " Emotional safety is unestablished with this person. Curiosity can support a conversation while private disclosures and intimacy wait for evidence of trust.";
    }
    let band = cue_band(&snapshot.pointer("/affective_state/emotions/pleasure").cloned().unwrap_or(Json::Null));
    match band {
        Some("faint") => cue += " A faint enjoyment can hum under the scene without being named.",
        Some("present") => cue += " If enjoyment matters here, it can quietly color what the character savors or returns to.",
        Some("strong") => cue += " If enjoyment matters here, let it show in what the character savors or returns to.",
        _ => {}
    }
    match cue_band(&body.get("physical_pleasure").cloned().unwrap_or(Json::Null)) {
        Some("faint") => cue += " A faint bodily comfort can sit in the background of how the character moves.",
        Some("present") | Some("strong") => {
            cue += " Bodily comfort may show in how the character settles into the current activity."
        }
        _ => {}
    }
    match cue_band(&body.get("social_comfort").cloned().unwrap_or(Json::Null)) {
        Some("faint") => cue += " A quiet ease from being near someone trusted can stay unspoken.",
        Some("present") | Some("strong") => {
            cue += " Non-sexual comfort from closeness or reassurance may soften posture or breath without turning sexual."
        }
        _ => {}
    }
    match cue_band(&body.get("playful_stimulation").cloned().unwrap_or(Json::Null)) {
        Some("present") | Some("strong") => {
            cue += " Playful lightness can show in a quick laugh, shift, or teasing reply without implying sexual intent."
        }
        _ => {}
    }
    match cue_band(&body.get("visceral_comfort").cloned().unwrap_or(Json::Null)) {
        Some("present") | Some("strong") => {
            cue += " Internal warmth from food or drink can settle tension quietly in the background."
        }
        _ => {}
    }
    match cue_band(&body.get("musculoskeletal_soreness").cloned().unwrap_or(Json::Null)) {
        Some("present") | Some("strong") => {
            cue += " Physical soreness is body load, not mood; it may show in how the character shifts or paces effort."
        }
        _ => {}
    }
    match cue_band(&body.get("ocular_fatigue").cloned().unwrap_or(Json::Null)) {
        Some("present") | Some("strong") => {
            cue += " Tired eyes are physical strain, not emotion; they may shorten focus on dense detail."
        }
        _ => {}
    }
    match cue_band(&body.get("headache").cloned().unwrap_or(Json::Null)) {
        Some("present") | Some("strong") => {
            cue += " A headache is physical load, not mood; it may clip patience for long explanations."
        }
        _ => {}
    }
    if let Some(temp) = body.get("body_temperature").and_then(|v| v.as_f64()) {
        if temp >= 70.0 {
            cue += " Flushed warmth sits on the skin and may show in restlessness or seeking cool air.";
        } else if temp <= 30.0 {
            cue += " Chill pulls posture inward and may shorten phrasing.";
        }
    }
    match cue_band(&body.get("sexual_pleasure").cloned().unwrap_or(Json::Null)) {
        Some("faint") => cue += " A faint private spark can color attention without being named.",
        Some("present") | Some("strong") => {
            cue += " Sexual enjoyment is private. The character chooses whether to communicate it."
        }
        _ => {}
    }
    if body.get("orgasm").and_then(b).unwrap_or(false) {
        cue += " A brief involuntary peak may interrupt a movement or breath. Choose what is perceptible here.";
    } else if body.get("orgasm_recovery").and_then(b).unwrap_or(false) {
        cue += " Let the recovery affect pacing only as far as the character and scene warrant.";
    }
    if body.get("lingering_arousal").and_then(b).unwrap_or(false) {
        cue += " Carryover can outlast its original cue or listener. Let the current relationship and purpose guide the reply.";
    }
    Some(cue + " The cue named under pressing_body_cue is the one pressing hardest; decide whether to show it or keep it private. Use only cues the listener could perceive. Decide what the character would say or leave unsaid. For welcome flirting or affection, let a particular action carry the subtext. Use a pet name only when established for this speaker and listener. Choose any intimate action from the character’s values, commitments and present willingness with the specific people involved. Each participant's willingness must be established in the scene. A bodily response alone establishes neither intent nor consent.")
}

/// Resolve a host's depiction ceiling using only card identities and ages.
/// The structured intimacy mechanics module (the vendored
/// `framework/Mechanics/erotica.yaml`; the .md writing companion is
/// drafting-only). Deployments can point SIMULACRA_EROTICA_MODULE at their
/// own copy.
fn erotica_module_guide() -> Option<String> {
    if let Ok(path) = std::env::var("SIMULACRA_EROTICA_MODULE") {
        return std::fs::read_to_string(path).ok();
    }
    Some(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/framework/Mechanics/erotica.yaml")).to_string())
}

/// Resolve a host's depiction ceiling using card identities/ages plus
/// host-declared adult humans. `adult_partners` lists verified adult
/// human/operator speaker keys (host config `adult_partners`, e.g. "Robert");
/// those need no character card, while every card partner still requires
/// canon_adult: true and age >= 18.
pub fn intimacy_render(request: &Json, profile: bool, adult_partners: &[String]) -> Json {
    let fallback = json!({"depiction": "sfw"});
    let event = &request["event"];
    let mode = get_s(event, "depiction").unwrap_or("");
    if mode != "fade_to_black" && mode != "explicit" {
        return fallback;
    }
    let roster = event.get("scene_characters").cloned().unwrap_or(Json::Null);
    let tick = &request["tick"];
    let rules = tick.pointer("/golem_meta/triggered_rules").and_then(|r| r.as_array()).cloned().unwrap_or_default();
    if !rules.contains(&json!("ADULT_GATE:ELIGIBLE")) {
        return fallback;
    }
    let snapshot = &tick["psychosomatic_snapshot"];
    let source = &request["character"];
    let actor = get_s(source, "slug")
        .map(|s| s.to_string())
        .unwrap_or_else(|| get_s(snapshot, "character_id").unwrap_or("").to_string());
    let roster_list = match roster.as_array() {
        Some(r) if !r.is_empty() && r.iter().all(|k| k.is_string()) && r.contains(&json!(actor)) => r.clone(),
        _ => return fallback,
    };
    if let Some(target) = resolve_relationship_target(event, None) {
        if !roster_list.iter().any(|k| k.as_str() == Some(target.as_str())) {
            return fallback;
        }
    }
    // Profile databases resolve sibling cards from their own directory; the
    // actor's own adult status is carried by the ADULT_GATE rule above.
    let card_path = Path::new(get_s(source, "card").unwrap_or(""));
    if profile {
        let dir = card_path.parent().and_then(|p| p.parent()).unwrap_or_else(|| Path::new("."));
        for key in &roster_list {
            if key.as_str() == Some(actor.as_str()) {
                continue;
            }
            if let Some(k) = key.as_str() {
                // Verified adult human/operator partner declared in host config;
                // no character card exists for a human, and none is required.
                if adult_partners.iter().any(|p| p == k) {
                    continue;
                }
                match character_database(dir, k) {
                    Ok(db_path) => {
                        let card_file = db_path.with_file_name("character.yaml");
                        match golem::load_character(&card_file, None) {
                            Ok(card) if get_s(&card, "character_id") == Some(k) && golem::canon_adult(&card) => {}
                            _ => return fallback,
                        }
                    }
                    Err(_) => return fallback,
                }
            }
        }
    }
    let Some(guide) = erotica_module_guide() else { return fallback };
    json!({"depiction": mode, "guide": guide})
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use serde_json::json;

    #[test]
    fn cue_band_thresholds() {
        assert_eq!(cue_band(&json!(0)), None);
        assert_eq!(cue_band(&json!(5)), Some("faint"));
        assert_eq!(cue_band(&json!(25)), Some("present"));
        assert_eq!(cue_band(&json!(80)), Some("strong"));
        assert_eq!(cue_band(&json!("x")), None);
    }

    #[test]
    fn body_echo_reads_self_reports() {
        use chrono::TimeZone;
        let at = Utc.with_ymd_and_hms(2024, 1, 1, 1, 0, 0).unwrap();
        let recent = vec![json!({
            "status": "resolved",
            "at": "2024-01-01T00:30:00+00:00",
            "decision": {"experience": {"stimulus": {"physical_pleasure": 55, "headache": 30}}}
        })];
        let echo = body_echo(&recent, at);
        assert_eq!(echo.len(), 2);
        assert_eq!(echo[0]["field"], json!("physical_pleasure")); // BODY_ECHO_FIELDS order
        assert_eq!(echo[0]["band"], json!("strong")); // 55 >= 40
        assert_eq!(echo[0]["seconds_ago"], json!(1800.0));
        assert_eq!(echo[1]["field"], json!("headache"));
        assert_eq!(echo[1]["band"], json!("present")); // 30 in 20-39
    }

    #[test]
    fn expression_guidance_sleeping_short_circuits() {
        let snap = json!({"autonomic_state": {"activity": "sleeping", "somatic_telemetry": {"hrv": 50}}});
        assert!(expression_guidance(&snap, None).unwrap().contains("sleeping posture"));
        let empty = json!({"autonomic_state": {"activity": "awake"}});
        assert!(expression_guidance(&empty, None).is_none());
    }

    #[test]
    fn intimacy_render_falls_back_without_gate() {
        let request = json!({
            "event": {"depiction": "explicit", "scene_characters": ["ava"]},
            "tick": {"golem_meta": {"triggered_rules": []}, "psychosomatic_snapshot": {"character_id": "ava"}},
            "character": {"card": "/tmp/x.yaml", "slug": null},
        });
        assert_eq!(intimacy_render(&request, false, &[])["depiction"], json!("sfw"));
        let request2 = json!({
            "event": {"depiction": "bogus"},
            "tick": {"golem_meta": {"triggered_rules": []}, "psychosomatic_snapshot": {"character_id": "ava"}},
            "character": {"card": "/tmp/x.yaml"},
        });
        assert_eq!(intimacy_render(&request2, false, &[])["depiction"], json!("sfw"));
    }

    #[test]
    fn intimacy_render_accepts_host_declared_adult_human_partner() {
        // A human/operator partner (uppercase key, no character card) declared in
        // the host config adult_partners list renders explicit without a card.
        let request = json!({
            "event": {"depiction": "explicit", "relationship_target": "Robert",
                      "scene_characters": ["ava", "Robert"]},
            "tick": {"golem_meta": {"triggered_rules": ["ADULT_GATE:ELIGIBLE"]},
                     "psychosomatic_snapshot": {"character_id": "ava"}},
            "character": {"card": "/tmp/nonexistent-dir/x.yaml", "slug": null},
        });
        let adults = vec!["Robert".to_string()];
        let render = intimacy_render(&request, true, &adults);
        assert_eq!(render["depiction"], json!("explicit"));
        // The structured mechanics module (erotica.yaml), not the .md draft.
        assert!(render["guide"].as_str().unwrap().contains("willingness_state_machine"));
        // Undeclared human partner still falls back to sfw.
        assert_eq!(intimacy_render(&request, true, &[])["depiction"], json!("sfw"));
    }

    #[test]
    fn voice_discipline_guidance_uses_emotion_and_tell() {
        assert!(!VOICE_DISCIPLINE_GUIDANCE.contains("feels"));
        assert!(VOICE_DISCIPLINE_GUIDANCE.contains("emotion for visible feeling"));
        assert!(VOICE_DISCIPLINE_GUIDANCE.contains("tell for a bodily detail"));
        assert!(!VOICE_DISCIPLINE_GUIDANCE.contains("reactive brevity"));
    }
}
