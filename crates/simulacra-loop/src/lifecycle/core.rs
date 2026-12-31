//! Lifecycle core: needs, body-check validation, stimulus stabilization,
//! consistency checks, enqueue, recent_events, body_tick, apply_appraisal.

use crate::behavior;
use crate::cache::{cached_identity, extract_memory_cues, load_cached_character, runtime_config};
use crate::projection::resolve_relationship_target;
use simulacra_memory::learning::{expectation_dimensions, next_expectation, contextual_forecast, record_contextual_expectation, scores};
use crate::topic_key;
use simulacra_memory::recall::physical_intensity;
use simulacra_goals::relationship_memory as relationships;
use simulacra_memory::golem_memory as memory;
use crate::golem;
use crate::{arr, b, get_s, i, s, Json, LoopError, Result};
use chrono::{DateTime, Utc};
use lazy_static::lazy_static;
use regex::Regex;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashSet};

pub const ACTIVE_MEMORY_WINDOW_SECONDS: f64 = 2.0 * 60.0 * 60.0;
pub const MEMORY_FOLLOW_UP_SECONDS: f64 = 5.0 * 60.0;

/// On-page hygiene: framework vocabulary must never leak into rendered dialogue.
pub const SYSTEM_TERMS: [&str; 25] = [
    "polyvagal", "ventral_grounded", "sympathetic_mobilized", "dorsal_freeze", "dissociated_tunnel",
    "defensive_active", "generative_active", "bypassed_reactive", "arbitrated", "mask_fracture",
    "mask_strain", "cognitive_regime", "constrained_deliberative", "pressure_band",
    "autonomic_surge", "internal_friction", "salience",
    "somatic_map", "priority_arbitration", "subconscious_visceral_truth", "conscious_rationalization",
    "sensory_tunneling", "defense_posture", "relational_momentum", "psychosomatic",
];

lazy_static! {
    /// Calm concession markers that a character under acute pressure cannot produce.
    pub static ref CONCESSION_PATTERNS: Vec<Regex> = [
        r"\byou(?:'re| are) right\b", r"\bi was wrong\b", r"\bfair enough\b", r"\bi concede\b",
        r"\byou convinced me\b", r"\bi see your point\b", r"\bthat makes sense\b",
        r"\bi'?ll do what you (?:say|want)\b", r"\bi'?ll go along with (?:it|you|that)\b",
        r"\bi'?ll change my mind\b",
    ]
    .iter()
    .map(|p| Regex::new(p).unwrap())
    .collect();
    pub static ref EMOTION_ASSERTIONS: Vec<(&'static str, Vec<Regex>)> = vec![
        ("joy", vec![
            Regex::new(r"\bi(?:'m| am) (?:overjoyed|ecstatic|delighted|thrilled|over the moon)\b").unwrap(),
            Regex::new(r"\bwhat a (?:joy|great day|wonderful surprise)\b").unwrap(),
        ]),
        ("sadness", vec![
            Regex::new(r"\bi(?:'m| am) (?:devastated|heartbroken|crushed|gutted)\b").unwrap(),
        ]),
    ];
    pub static ref SLEEP_ONSET: Regex =
        Regex::new(r"(?i)(?:I |she |he |they )?(?:falls? asleep|drifts? off(?: to sleep)?|go(?:es)? to sleep)[.!]?").unwrap();
    static ref BLANK_LINE_RUN: Regex = Regex::new(r"\n{3,}").unwrap();
}

pub const OPPOSING_EMOTIONS: [(&str, &str); 3] = [("joy", "sadness"), ("joy", "alarm"), ("joy", "fear")];
/// CognitivePipeline.md §9 anti-sycophancy floor.
pub const REACTIVE_STRESS: i64 = 40;

pub const BODY_STIMULUS_FIELDS: [&str; 25] = [
    "food_intake", "exertion", "physical_pain", "pain", "emotional_distress",
    "cold_exposure", "heat_exposure", "noise_exposure", "bright_light_exposure",
    "threat_level", "social_pressure", "somatic_map", "emotions",
    "physical_pleasure", "sexual_pleasure", "sexual_arousal",
    "social_comfort", "playful_stimulation", "visceral_comfort",
    "tactile_contact", "thermal_contact", "senses",
    "musculoskeletal_soreness", "ocular_fatigue", "headache",
];

/// Needs keep score honestly; pressure makes them felt, never compulsory.
pub const PRESSING_NEED_BANDS: [(&str, i64, i64); 3] = [("sleep_debt", 24, 48), ("hunger", 60, 80), ("fatigue", 60, 80)];

pub const PRESSING_NEED_CUES: [(&str, &str, &str); 3] = [
    ("sleep_debt", "Sleep debt presses on the body; drowsiness rides under every thought.", "Sleep debt is acute; the body demands sleep even if she chooses otherwise."),
    ("hunger", "Hunger sits in the stomach and colors attention; eating would help.", "Hunger is acute and hard to set aside; the body insists."),
    ("fatigue", "Fatigue weighs on the limbs and slows deliberate effort.", "Fatigue is acute; effort costs visibly more than it should."),
];

/// A need pressing longer than this raises a host-side operator flag.
pub const OPERATOR_FLAG_AFTER_HOURS: f64 = 6.0;

/// Render structured character choices into the canonical live reply layout.
/// Presentation fields: `does` (observable action), `emotion` (visible
/// emotion), `tell` (bodily/somatic tell), `says` (spoken words, may span
/// paragraphs). `feels` is the legacy combined field, still accepted until
/// the Python runtime splits it the same way.
pub const PRESENTATION_FIELDS: &[&str] = &["does", "emotion", "tell", "says"];
pub const LEGACY_PRESENTATION_FIELDS: &[&str] = &["feels"];

pub fn render_presentation(presentation: &Json) -> Result<String> {
    let obj = presentation.as_object().ok_or_else(|| {
        LoopError::invalid("presentation must be an object with optional does, emotion, tell, and says text")
    })?;
    if obj
        .keys()
        .any(|k| !PRESENTATION_FIELDS.contains(&k.as_str()) && !LEGACY_PRESENTATION_FIELDS.contains(&k.as_str()))
    {
        return Err(LoopError::invalid(
            "presentation accepts only does, emotion, tell, and says (legacy: feels)",
        ));
    }
    let mut lines: Vec<String> = Vec::new();
    for key in ["does", "emotion", "tell", "feels"] {
        let raw = match obj.get(key) {
            None => "",
            Some(v) => v
                .as_str()
                .ok_or_else(|| LoopError::invalid(format!("presentation.{key} must be text")))?,
        };
        let value = raw.trim().trim_matches(|c: char| c == '*' || c == '_' || c == ' ');
        if value.is_empty()
            || matches!(value.to_ascii_lowercase().as_str(), "none" | "n/a" | "null")
        {
            continue;
        }
        if value.contains('\n') || value.contains('\r') {
            return Err(LoopError::invalid(format!(
                "presentation.{key} must be one line; the runtime owns line breaks"
            )));
        }
        lines.push(format!("*{value}*"));
    }
    let raw_says = match obj.get("says") {
        None => "",
        Some(v) => v
            .as_str()
            .ok_or_else(|| LoopError::invalid("presentation.says must be text"))?,
    };
    // Speech keeps its paragraph breaks; the runtime only normalizes the
    // spacing around them (CRLF, stray trailing spaces, runs of blank lines).
    let normalized = raw_says
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    // The runtime owns marked beat lines ("*...*" / "_..._"); models sometimes
    // emit them inside `says`. Drop whole marked lines so the rendered reply
    // keeps only clean spoken dialogue and stays within stage-placement rules.
    let without_marked_lines = normalized
        .split('\n')
        .filter(|line| {
            let t = line.trim();
            let marked = (t.starts_with('*') && t.ends_with('*') && t.len() > 1)
                || (t.starts_with('_') && t.ends_with('_') && t.len() > 1);
            !marked
        })
        .collect::<Vec<_>>()
        .join("\n");
    let says = BLANK_LINE_RUN
        .replace_all(&without_marked_lines, "\n\n")
        .trim()
        .to_string();
    if !says.is_empty() {
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(says);
    }
    Ok(lines.join("\n"))
}

/// Classify maintenance needs into pressure bands without ordering any action.
pub fn pressing_needs(body: &Json) -> Vec<Json> {
    let mut needs = Vec::new();
    for (need, pressing_at, acute_at) in PRESSING_NEED_BANDS {
        let level = body.get(need).and_then(|v| v.as_f64()).unwrap_or(0.0);
        if level > pressing_at as f64 {
            let band = if level >= acute_at as f64 { 1 } else { 0 };
            let cues = PRESSING_NEED_CUES.iter().find(|c| c.0 == need).unwrap();
            needs.push(json!({
                "need": need, "level": level, "band": band,
                "cue": if band == 1 { cues.2 } else { cues.1 },
            }));
        }
    }
    needs.sort_by(|a, b| {
        let a_band = -a["band"].as_i64().unwrap_or(0);
        let b_band = -b["band"].as_i64().unwrap_or(0);
        a_band
            .cmp(&b_band)
            .then((-a["level"].as_f64().unwrap_or(0.0)).partial_cmp(&-b["level"].as_f64().unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal))
            .then(a["need"].as_str().unwrap_or("").cmp(b["need"].as_str().unwrap_or("")))
    });
    needs
}

/// Surface needs that have stayed pressing too long, for the operator only.
pub fn operator_flags(conn: &Connection, now: Option<DateTime<Utc>>) -> Result<Vec<Json>> {
    let config = runtime_config(conn, None)?;
    let at = match now {
        Some(n) => n,
        None => match config.get("history").and_then(|h| get_s(h, "last_event_at")) {
            Some(anchor) => crate::parse_event_time_str(anchor)?,
            None => crate::now_utc(),
        },
    };
    let mut flags = Vec::new();
    let mut since: Vec<(&String, &Json)> = config
        .get("pressing_since")
        .and_then(|p| p.as_object())
        .map(|o| o.iter().collect())
        .unwrap_or_default();
    since.sort_by(|a, b| a.0.cmp(b.0));
    for (need, since_str) in since {
        let hours = (at - crate::parse_event_time_str(s(since_str).unwrap_or(""))?).num_seconds().max(0) as f64 / 3600.0;
        if hours >= OPERATOR_FLAG_AFTER_HOURS {
            flags.push(json!({"need": need, "pressing_since": since_str, "hours": (hours * 100.0).round() / 100.0}));
        }
    }
    Ok(flags)
}

/// Record an explicit, chosen deferral of a pressing need in the ledger.
pub fn record_need_deferrals(conn: &Connection, entries: &[Json]) -> Result<()> {
    let mut config = runtime_config(conn, None)?;
    let ledger = config
        .as_object_mut()
        .unwrap()
        .entry("need_deferrals".to_string())
        .or_insert(Json::Array(vec![]));
    for entry in entries {
        ledger.as_array_mut().unwrap().push(json!({
            "need": get_s(entry, "need").unwrap_or(""),
            "reason": get_s(entry, "reason").unwrap_or("").trim(),
            "at": get_s(entry, "at").unwrap_or(""),
            "event_id": get_s(entry, "event_id").unwrap_or(""),
        }));
    }
    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
    Ok(())
}

/// Require a signed body assertion on every decision, even when all negative.
pub fn validated_body_check(decision: &Json) -> Result<Json> {
    let Some(body_check) = decision.get("body_check") else {
        return Err(LoopError::invalid(
            "Decision requires a signed body_check: {\"ate\": bool, \"slept\": bool, \"sensation\": \"none\"|\"felt\", \"peaked\": bool}"
                .to_string(),
        ));
    };
    if !body_check.is_object() {
        return Err(LoopError::invalid(
            "Decision requires a signed body_check: {\"ate\": bool, \"slept\": bool, \"sensation\": \"none\"|\"felt\", \"peaked\": bool}"
                .to_string(),
        ));
    }
    let keys: BTreeSet<&String> = body_check.as_object().unwrap().keys().collect();
    let expected: BTreeSet<&str> = ["ate", "slept", "sensation", "peaked"].into_iter().collect();
    if keys.iter().map(|k| k.as_str()).collect::<BTreeSet<_>>() != expected {
        return Err(LoopError::invalid("body_check requires exactly the ate, slept, sensation, and peaked channels"));
    }
    if b(&body_check["ate"]).is_none() || b(&body_check["slept"]).is_none() || b(&body_check["peaked"]).is_none() {
        return Err(LoopError::invalid("body_check ate, slept, and peaked must be booleans"));
    }
    match get_s(&body_check, "sensation") {
        Some("none") | Some("felt") => {}
        _ => return Err(LoopError::invalid("body_check sensation must be \"none\" or \"felt\"")),
    }
    Ok(body_check.clone())
}

/// Channels a missing or unusable experience.stimulus must not silently zero.
const CARRIED_BODY_CHANNELS: [&str; 13] = [
    "physical_pleasure", "sexual_pleasure", "social_comfort", "playful_stimulation",
    "visceral_comfort", "tactile_contact", "physical_pain", "emotional_distress",
    "musculoskeletal_soreness", "ocular_fatigue", "headache", "exertion", "sexual_arousal",
];

/// Positive body levels already on the pending tick. Explicit zeroes are not carried.
fn active_body_carry(request: &Json) -> Map<String, Json> {
    let snapshot = request.pointer("/tick/psychosomatic_snapshot").cloned().unwrap_or(Json::Object(Map::new()));
    let body = snapshot.get("autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
    let mut carried = Map::new();
    for key in CARRIED_BODY_CHANNELS {
        if let Some(value) = body.get(key) {
            if matches!(i(value), Some(n) if n > 0) {
                carried.insert(key.to_string(), value.clone());
            }
        }
    }
    let emotions = snapshot.pointer("/affective_state/emotions").cloned().unwrap_or(Json::Object(Map::new()));
    let kept: Map<String, Json> = emotions
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(name, v)| !name.trim().is_empty() && matches!(i(v), Some(n) if n > 0))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    if !kept.is_empty() {
        carried.insert("emotions".to_string(), Json::Object(kept));
    }
    carried
}

/// Hold active drives when experience.stimulus is missing or a channel value is unusable.
/// Returns (experience, warnings).
pub fn stabilize_incomplete_stimulus(request: &Json, experience: &Json) -> (Json, Vec<String>) {
    if !experience.is_object() {
        return (experience.clone(), vec![]);
    }
    let carried = active_body_carry(request);
    if experience.get("stimulus").is_none() {
        if carried.is_empty() {
            return (experience.clone(), vec![]);
        }
        let mut names: Vec<&str> = carried.keys().filter(|k| k.as_str() != "emotions").map(|k| k.as_str()).collect();
        names.sort();
        let names_str = if carried.contains_key("emotions") {
            let mut parts: Vec<String> = names.iter().map(|s| s.to_string()).collect();
            parts.push("emotions".to_string());
            parts.join(", ")
        } else {
            names.join(", ")
        };
        let mut exp = experience.as_object().cloned().unwrap();
        exp.insert("stimulus".to_string(), Json::Object(carried));
        return (
            Json::Object(exp),
            vec![format!(
                "experience.stimulus was omitted while body channels were active; held them with no change ({names_str}). body_check was not given a new sensation to apply."
            )],
        );
    }
    let stimulus = experience.get("stimulus").cloned().unwrap_or(Json::Null);
    if !stimulus.is_object() {
        return (experience.clone(), vec![]);
    }
    let mut stimulus = stimulus.as_object().cloned().unwrap();
    let mut notes: Vec<String> = Vec::new();
    for key in CARRIED_BODY_CHANNELS {
        if !stimulus.contains_key(key) {
            continue;
        }
        let value = stimulus[key].clone();
        if matches!(i(&value), Some(n) if (0..=100).contains(&n)) {
            continue;
        }
        let prior = carried.get(key).cloned();
        match prior {
            Some(p) if i(&p).is_some() => {
                let n = i(&p).unwrap();
                stimulus.insert(key.to_string(), json!(n));
                notes.push(format!("{key} held at {n} (unusable value {value})"));
            }
            _ => {
                stimulus.remove(key);
                notes.push(format!("{key} ignored (unusable value {value}; nothing active to hold)"));
            }
        }
    }
    if stimulus.contains_key("emotions") && !stimulus["emotions"].is_object() {
        match carried.get("emotions") {
            Some(prior) if prior.is_object() => {
                stimulus.insert("emotions".to_string(), prior.clone());
                notes.push("emotions held at the pending feelings (stimulus.emotions was not an object)".to_string());
            }
            _ => {
                stimulus.remove("emotions");
                notes.push("emotions ignored (not an object and nothing active to hold)".to_string());
            }
        }
    } else if let Some(emotions) = stimulus.get("emotions").and_then(|e| e.as_object()).cloned() {
        let prior = carried.get("emotions").cloned().unwrap_or(Json::Object(Map::new()));
        let prior_obj = prior.as_object().cloned().unwrap_or_default();
        let mut cleaned = Map::new();
        for (name, intensity) in &emotions {
            let ok = !name.trim().is_empty()
                && name.trim() == name.as_str()
                && matches!(i(intensity), Some(n) if (0..=100).contains(&n));
            if ok {
                cleaned.insert(name.clone(), intensity.clone());
            } else if let Some(p) = prior_obj.get(name) {
                cleaned.insert(name.clone(), p.clone());
                notes.push(format!("emotions.{name} held at {} (unusable value {intensity})", p));
            } else {
                notes.push(format!("emotions.{name} ignored (unusable value {intensity})"));
            }
        }
        if cleaned != emotions {
            stimulus.insert("emotions".to_string(), Json::Object(cleaned));
        }
    }
    if notes.is_empty() {
        return (experience.clone(), vec![]);
    }
    let mut exp = experience.as_object().cloned().unwrap();
    exp.insert("stimulus".to_string(), Json::Object(stimulus));
    (
        Json::Object(exp),
        vec![format!(
            "Incomplete experience.stimulus used a conservative body default (no change where a prior level existed): {}",
            notes.join("; ")
        )],
    )
}

/// Track assertion rates per channel so a decider that asserts nothing is visible.
pub fn record_body_check_stats(conn: &Connection, body_check: &Json) -> Result<Json> {
    let mut config = runtime_config(conn, None)?;
    let stats = config
        .as_object_mut()
        .unwrap()
        .entry("body_check_stats".to_string())
        .or_insert(json!({"turns": 0, "ate": 0, "slept": 0, "felt": 0, "peaked": 0, "all_quiet": 0}));
    let stats_obj = stats.as_object_mut().unwrap();
    stats_obj.insert("turns".to_string(), json!(stats_obj.get("turns").and_then(|v| v.as_i64()).unwrap_or(0) + 1));
    if b(&body_check["ate"]) == Some(true) {
        stats_obj.insert("ate".to_string(), json!(stats_obj.get("ate").and_then(|v| v.as_i64()).unwrap_or(0) + 1));
    }
    if b(&body_check["slept"]) == Some(true) {
        stats_obj.insert("slept".to_string(), json!(stats_obj.get("slept").and_then(|v| v.as_i64()).unwrap_or(0) + 1));
    }
    if get_s(&body_check, "sensation") == Some("felt") {
        stats_obj.insert("felt".to_string(), json!(stats_obj.get("felt").and_then(|v| v.as_i64()).unwrap_or(0) + 1));
    }
    if b(&body_check["peaked"]) == Some(true) {
        stats_obj.insert("peaked".to_string(), json!(stats_obj.get("peaked").and_then(|v| v.as_i64()).unwrap_or(0) + 1));
    }
    if b(&body_check["ate"]) == Some(false)
        && b(&body_check["slept"]) == Some(false)
        && b(&body_check["peaked"]) == Some(false)
        && get_s(&body_check, "sensation") == Some("none")
    {
        stats_obj.insert("all_quiet".to_string(), json!(stats_obj.get("all_quiet").and_then(|v| v.as_i64()).unwrap_or(0) + 1));
    }
    let out = stats.clone();
    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
    Ok(out)
}

/// Track rolling voice-drift advisories so operators can spot register creep.
pub fn record_voice_drift_stats(conn: &Connection, request: &Json, decision: &Json) -> Result<Option<Json>> {
    let drift = request.pointer("/behavior_guidance/voice_drift").cloned();
    let has_reply = get_s(decision, "reply").map(|r| !r.trim().is_empty()).unwrap_or(false);
    if !has_reply && (drift.is_none() || drift.as_ref().and_then(|d| d.as_object()).map(|o| o.is_empty()).unwrap_or(true)) {
        return Ok(None);
    }
    let mut config = runtime_config(conn, None)?;
    let stats = config
        .as_object_mut()
        .unwrap()
        .entry("voice_drift_stats".to_string())
        .or_insert(json!({"reply_turns": 0, "drift_warnings": 0, "register_flags": 0}));
    let stats_obj = stats.as_object_mut().unwrap();
    if has_reply {
        stats_obj.insert("reply_turns".to_string(), json!(stats_obj.get("reply_turns").and_then(|v| v.as_i64()).unwrap_or(0) + 1));
    }
    if let Some(d) = &drift {
        if d.is_object() && !d.as_object().unwrap().is_empty() {
            stats_obj.insert("drift_warnings".to_string(), json!(stats_obj.get("drift_warnings").and_then(|v| v.as_i64()).unwrap_or(0) + 1));
            let has_register = d.get("abstract_register_drift").is_some() || d.get("register_creep").is_some();
            if has_register {
                stats_obj.insert("register_flags".to_string(), json!(stats_obj.get("register_flags").and_then(|v| v.as_i64()).unwrap_or(0) + 1));
            }
        }
    }
    let out = stats.clone();
    conn.execute("UPDATE runtime SET data=? WHERE id=1", params![serde_json::to_string(&config)?])?;
    Ok(Some(out))
}

/// Recognize direct actions and standalone stage directions, including in a reply.
pub fn states_sleep_onset(decision: &Json) -> bool {
    for field in ["action", "outcome", "reply"] {
        if let Some(text) = get_s(decision, field) {
            for line in text.lines() {
                let line = line.trim();
                if field == "reply" && (line.len() < 2 || !"*_".contains(line.chars().next().unwrap_or(' ')) || line.chars().last() != line.chars().next()) {
                    continue;
                }
                let stripped = line.trim_matches(|c| c == '*' || c == '_' || c == ' ');
                if SLEEP_ONSET.is_match(stripped) && SLEEP_ONSET.find(stripped).map(|m| m.as_str() == stripped).unwrap_or(false) {
                    return true;
                }
            }
        }
    }
    false
}

/// Return a rule id when rendered text contradicts what the character would think, feel, or say.
pub fn character_consistency_violation(request: &Json, text: &str, card: Option<&Json>) -> Result<Option<String>> {
    let snapshot = &request["tick"]["psychosomatic_snapshot"];
    let body = snapshot.get("autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
    let affect = snapshot.get("affective_state").cloned().unwrap_or(Json::Object(Map::new()));
    let lowered = text.to_lowercase();
    for term in SYSTEM_TERMS {
        if lowered.contains(term) {
            return Ok(Some("off_page_matrix".to_string()));
        }
    }
    let stress = body.get("stress").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let arousal = body.get("arousal").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let reactive = get_s(&body, "cognitive_regime") == Some("reactive")
        || body.get("autonomic_surge").and_then(b).unwrap_or(false)
        || stress >= REACTIVE_STRESS as f64
        || arousal >= REACTIVE_STRESS as f64;
    if reactive {
        for pattern in CONCESSION_PATTERNS.iter() {
            if pattern.is_match(&lowered) {
                return Ok(Some("reactive_anti_concession".to_string()));
            }
        }
    }
    let mut emotions = affect.get("emotions").cloned();
    let emotions_empty = emotions
        .as_ref()
        .map(|e| e.as_object().map(|o| o.is_empty()).unwrap_or(true))
        .unwrap_or(true);
    if emotions.is_none() || emotions_empty {
        let mut fallback = Map::new();
        if let Some(primary) = affect.get("primary_emotion").and_then(|v| v.as_str()) {
            fallback.insert(primary.to_string(), affect.get("emotional_intensity").cloned().unwrap_or(json!(0)));
        }
        emotions = Some(Json::Object(fallback));
    }
    let emotions_obj = emotions.as_ref().and_then(|e| e.as_object()).cloned().unwrap_or_default();
    let dominant = emotions_obj
        .iter()
        .max_by(|a, b| a.1.as_f64().unwrap_or(0.0).partial_cmp(&b.1.as_f64().unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
    if let Some((dominant, intensity)) = dominant {
        let intensity = intensity.as_f64().unwrap_or(0.0);
        if intensity >= 70.0 {
            for (name, patterns) in EMOTION_ASSERTIONS.iter() {
                if *name == dominant {
                    for (other, other_patterns) in EMOTION_ASSERTIONS.iter() {
                        if OPPOSING_EMOTIONS.contains(&(dominant.as_str(), other)) || OPPOSING_EMOTIONS.contains(&(other, dominant.as_str())) {
                            for pattern in other_patterns {
                                if pattern.is_match(&lowered) {
                                    return Ok(Some("emotion_contradiction".to_string()));
                                }
                            }
                        }
                    }
                    let _ = patterns;
                }
            }
        }
    }
    let effective_card = card.cloned().or_else(|| request.get("identity_anchor").cloned());
    let voice_issue = simulacra_voice::voice_consistency_violation(request, text, effective_card.as_ref());
    if let Some(issue) = voice_issue {
        return Ok(Some(issue.code));
    }
    Ok(None)
}

/// Reject a draft reply that contradicts the live snapshot or voice contract.
pub fn require_consistent_reply(tick: &Json, reply: &str, request: Option<&Json>, card: Option<&Json>) -> Result<()> {
    let mut ctx = request.cloned().unwrap_or(Json::Object(Map::new()));
    ctx.as_object_mut().unwrap().insert("tick".to_string(), tick.clone());
    let violation = character_consistency_violation(&ctx, reply, card)?;
    let Some(violation) = violation else { return Ok(()) };
    if violation == "reactive_anti_concession" {
        return Err(LoopError::invalid(
            "Draft reply concedes under acute pressure (reactive_anti_concession). Render the character's raw reflex, refusal, or silence instead."
                .to_string(),
        ));
    }
    if violation == "emotion_contradiction" {
        return Err(LoopError::invalid(
            "Draft reply asserts a feeling that contradicts the character's dominant emotion (emotion_contradiction). Render what the body actually feels."
                .to_string(),
        ));
    }
    let effective_card = card.cloned().or_else(|| ctx.get("identity_anchor").cloned());
    let voice_issue = simulacra_voice::voice_consistency_violation(&ctx, reply, effective_card.as_ref());
    if let Some(issue) = &voice_issue {
        if issue.code == violation {
            return Err(LoopError::invalid(format!("{} ({violation})", issue.message)));
        }
    }
    if violation == "off_page_matrix" {
        return Err(LoopError::invalid(
            "Draft reply leaks framework terminology (off_page_matrix). Keep system vocabulary out of the rendered beat.".to_string(),
        ));
    }
    Err(LoopError::invalid(format!("Draft reply failed voice consistency check ({violation}).")))
}

/// Validate and insert one event into the queue.
pub fn enqueue(conn: &Connection, event: &Json, history: &Json, now: DateTime<Utc>, actor_id: Option<&str>) -> Result<Json> {
    if get_s(event, "trigger") == Some("behavior_timer") {
        return Err(LoopError::invalid("The behavior timer is managed by the runtime"));
    }
    if event.get("request_id").is_some() {
        behavior::identifier(&event["request_id"], "External request")?;
    }
    if event.get("character_id").is_some() {
        let config = runtime_config(conn, None)?;
        let owner = get_s(&config, "character_id").map(|s| s.to_string()).or_else(|| cached_identity(conn));
        if get_s(event, "character_id") != owner.as_deref() {
            return Err(LoopError::invalid("Event character ID does not match the selected database"));
        }
    }
    let event_id = get_s(event, "id").unwrap_or("");
    if event_id.trim().is_empty() || event_id.starts_with("idle:") {
        return Err(LoopError::invalid("Event id must be nonempty and cannot begin with idle:"));
    }
    if event_id.starts_with(crate::world::RECEIPT_PREFIX) || event.get("world_result").is_some() {
        return Err(LoopError::invalid("World result events are created from verified host receipts"));
    }
    if !["incoming", "plan", "world"].contains(&get_s(event, "kind").unwrap_or("")) {
        return Err(LoopError::invalid("Event kind must be incoming, plan, or world"));
    }
    let stimulus = event.get("stimulus").cloned().unwrap_or(Json::Object(Map::new()));
    if !stimulus.is_object() || stimulus.get("event_at").is_some() || stimulus.get("elapsed_ms").is_some() {
        return Err(LoopError::invalid("Use the event's at field for timing, outside stimulus"));
    }
    if let Some(context) = event.get("context") {
        if !context.is_string() {
            return Err(LoopError::invalid("Event context must be text"));
        }
    }
    if let Some(hn) = event.get("host_notes") {
        if !hn.is_string() {
            return Err(LoopError::invalid("Event host_notes must be text"));
        }
    }
    if let Some(expectation) = event.get("expectation") {
        topic_key(&event.get("topic").cloned().unwrap_or(Json::Null))?;
        scores(expectation)?;
    }
    if event.get("topic").is_some() {
        topic_key(&event["topic"])?;
    }
    let mut event = event.clone();
    let existing = conn
        .query_row("SELECT input FROM events WHERE id = ?", params![event_id], |r| r.get::<_, String>(0))
        .optional()?;
    let saved = existing.as_ref().map(|s| serde_json::from_str::<Json>(s).ok()).flatten();
    // An exact replay of a pre-migration event retains its original speaker routing.
    if saved.as_ref() != Some(&event)
        && actor_id.is_some()
        && get_s(&event, "kind") == Some("incoming")
        && resolve_relationship_target(&event, None).is_none()
    {
        if let Some(actor) = actor_id {
            let target = relationships::validate_target(&json!(actor))?;
            event.as_object_mut().unwrap().insert("relationship_target".to_string(), json!(target));
        }
    }
    if let Some(rd) = event.get("related_delivery_id") {
        if get_s(&event, "kind") != Some("incoming") || !rd.is_string() {
            return Err(LoopError::invalid("Only an incoming response can reference a delivery"));
        }
        let delivery = conn
            .query_row(
                "SELECT recipient, status FROM behavior_delivery WHERE id=?",
                params![get_s(&event, "related_delivery_id").unwrap_or("")],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        let target = resolve_relationship_target(&event, None);
        match delivery {
            Some((recipient, status)) if recipient == target.unwrap_or_default() && ["sent", "unknown"].contains(&status.as_str()) => {}
            _ => return Err(LoopError::invalid("The response must come from the recipient of an attempted delivery")),
        }
    }
    if let Some(_ir) = event.get("interpersonal_response") {
        let valid = ["accepted", "declined", "deferred", "withdrawn"].contains(&get_s(&event, "interpersonal_response").unwrap_or(""));
        if event.get("related_delivery_id").is_none() || !valid {
            return Err(LoopError::invalid("A structured interpersonal response requires a linked delivery and a valid response"));
        }
    }
    if let Some(saved) = &saved {
        if saved != &event {
            return Err(LoopError::invalid(format!("Event ID already exists with different contents: {event_id}")));
        }
        return Ok(json!({"id": event_id, "queued": false}));
    }
    if event.get("expectation_context").is_some() {
        expectation_dimensions(&event, None)?;
    }
    if get_s(&event, "kind") == Some("plan") && event.get("at").is_none() {
        return Err(LoopError::invalid("A plan requires an at timestamp"));
    }
    let due = match event.get("at") {
        Some(at) => crate::parse_event_time(at)?,
        None => now,
    };
    if let Some(last) = get_s(history, "last_event_at") {
        if due < crate::parse_event_time_str(last)? {
            return Err(LoopError::invalid("Event is earlier than the last processed tick"));
        }
    }
    conn.execute(
        "INSERT INTO events (id, due, input) VALUES (?, ?, ?)",
        params![event_id, crate::py_timestamp(due), serde_json::to_string(&event)?],
    )?;
    if get_s(&event, "kind") == Some("incoming") {
        // A user message always outranks a behavior_timer that was already
        // prepared: demote the timer to queued so the next wake answers the
        // user first. Its prepared request is dropped; re-selection
        // re-prepares it with a fresh tick.
        conn.execute(
            "UPDATE events SET status='queued', request=NULL \
             WHERE status='pending' AND json_extract(input,'$.trigger')='behavior_timer'",
            [],
        )?;
    }
    Ok(json!({"id": event_id, "queued": true}))
}

/// Recent resolved/failed events, oldest first, as (event, decision, ...) entries.
pub fn recent_events(conn: &Connection, limit: usize, since_timestamp: Option<f64>) -> Result<Vec<Json>> {
    let mut sql = String::from(
        "SELECT input, due, decision, status, json_extract(request, '$.assessment') AS assessment, json_extract(request, '$.body_response') AS body_response, json_extract(request, '$.behavior_resolution') AS behavior_resolution FROM events WHERE status IN ('resolved', 'failed')",
    );
    let mut params_vec: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(since) = since_timestamp {
        sql.push_str(" AND due >= ?");
        params_vec.push(Box::new(since));
    }
    sql.push_str(" ORDER BY due DESC, rowid DESC LIMIT ?");
    params_vec.push(Box::new(limit as i64));
    let mut rows = conn.prepare(&sql)?;
    let collected: Vec<(String, f64, String, String, Option<String>, Option<String>, Option<String>)> = rows
        .query_map(rusqlite::params_from_iter(params_vec.iter()), |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let mut out = Vec::new();
    for (input, due, decision, status, assessment, body_response, behavior_resolution) in collected.into_iter().rev() {
        let mut item = Map::new();
        item.insert("event".to_string(), serde_json::from_str(&input)?);
        item.insert(
            "at".to_string(),
            json!(DateTime::<Utc>::from_timestamp(due as i64, 0)
                .map(|d| crate::py_isoformat(d))
                .unwrap_or_default()),
        );
        item.insert("decision".to_string(), serde_json::from_str(&decision)?);
        item.insert("status".to_string(), json!(status));
        if let Some(a) = assessment {
            item.insert("assessment".to_string(), serde_json::from_str(&a)?);
        }
        if let Some(b) = body_response {
            item.insert("body_response".to_string(), serde_json::from_str(&b)?);
        }
        if let Some(b) = behavior_resolution {
            item.insert("behavior_resolution".to_string(), serde_json::from_str(&b)?);
        }
        out.push(Json::Object(item));
    }
    Ok(out)
}

/// Run one body tick over the hydrated character.
#[allow(clippy::type_complexity)]
pub fn body_tick(
    config: &Json, stimulus: &Json, event: Option<&Json>, conn: Option<&Connection>,
    relationship_target: Option<&str>, sensory_source: &str,
) -> Result<(Json, Json, Option<Json>, Json)> {
    let (mut state, card, durable) = load_cached_character(config, conn)?;
    let mut effective_stimulus = stimulus.clone();
    if config.pointer("/history/activity").and_then(|v| v.as_str()) == Some("sleeping")
        && get_s(&effective_stimulus, "activity") != Some("sleeping")
    {
        if let Some(mood) = config.pointer("/sleep_dream/mood") {
            if mood.is_object() {
                let emotions = effective_stimulus.get("emotions").cloned().unwrap_or(Json::Object(Map::new()));
                let mut merged = mood.as_object().cloned().unwrap_or_default();
                if let Some(emotions_obj) = emotions.as_object() {
                    for (k, v) in emotions_obj {
                        merged.insert(k.clone(), v.clone());
                    }
                }
                effective_stimulus.as_object_mut().unwrap().insert("emotions".to_string(), Json::Object(merged));
            }
        }
    }
    let rel_target = relationship_target
        .map(|s| s.to_string())
        .or_else(|| event.and_then(|e| resolve_relationship_target(e, Some(&effective_stimulus))));
    if let Some(rel_target) = &rel_target {
        effective_stimulus.as_object_mut().unwrap().insert("caller_or_target".to_string(), json!(rel_target));
        if let Some(conn) = conn {
            let baselines = state.get("relational_baselines").cloned().unwrap_or(Json::Object(Map::new()));
            let authored = baselines.get(rel_target).cloned().unwrap_or(Json::Object(Map::new()));
            let mut bond = authored.as_object().cloned().unwrap_or_default();
            let relation = relationships::state_at(conn, rel_target, stimulus.get("event_at").and_then(s), &baselines)?;
            let values = relation.get("values").cloned().unwrap_or(Json::Object(Map::new()));
            for key in ["emotional_safety", "attraction_physical", "attraction_emotional", "respect_competence", "resentment_friction"] {
                if let Some(v) = values.get(key) {
                    bond.insert(key.to_string(), v.clone());
                }
            }
            if let Some(trust) = values.get("trust") {
                if !values.get("emotional_safety").is_some() {
                    bond.insert("emotional_safety".to_string(), trust.clone());
                }
            }
            let mut new_state = state.as_object().cloned().unwrap();
            let mut new_baselines = new_state.get("relational_baselines").and_then(|b| b.as_object()).cloned().unwrap_or_default();
            new_baselines.insert(rel_target.clone(), Json::Object(bond));
            new_state.insert("relational_baselines".to_string(), Json::Object(new_baselines));
            let mut relation_obj = relation.as_object().cloned().unwrap_or_default();
            relation_obj.insert("target".to_string(), json!(rel_target));
            new_state.insert("relationship_state".to_string(), Json::Object(relation_obj));
            state = Json::Object(new_state);
        }
    }
    if let (Some(event), None) = (event, conn) {
        let cues = extract_memory_cues(event, &effective_stimulus, &state.get("memories").cloned().unwrap_or(Json::Object(Map::new())));
        if !cues.is_empty() {
            effective_stimulus.as_object_mut().unwrap().insert("memory_cues".to_string(), json!(cues));
        }
    }
    let body_state = if conn.is_some() {
        let mut s = state.as_object().cloned().unwrap();
        s.insert("memories".to_string(), Json::Object(Map::new()));
        Json::Object(s)
    } else {
        state.clone()
    };
    let tick = golem::run_golem(&body_state, &effective_stimulus, None, Some(&config["history"].clone().max_null()), sensory_source)?;
    Ok((tick, card, durable, state))
}

/// Appraise the turn at the same instant, retaining the scene without replaying one-time effects.
#[allow(clippy::too_many_arguments)]
pub fn apply_appraisal(
    conn: &Connection, request: &mut Json, appraisal: &Json, experience: Option<&Json>, decision: Option<&Json>,
) -> Result<Json> {
    let event = request["event"].clone();
    let mut config = runtime_config(conn, None)?;
    let mut stimulus = request["event"].get("stimulus").cloned().unwrap_or(Json::Object(Map::new()));
    if stimulus.is_object() {
        for field in ["food_intake", "conversation", "memory_cues", "sexual_arousal", "urge", "emotions", "physical_pleasure", "sexual_pleasure", "tactile_contact", "senses"] {
            if let Some(stim_obj) = stimulus.as_object_mut() {
                stim_obj.remove(field);
            }
        }
    }
    stimulus.as_object_mut().unwrap().insert("event_label".to_string(), json!(get_s(&event, "id").unwrap_or("")));
    stimulus.as_object_mut().unwrap().insert("event_at".to_string(), json!(get_s(request, "at").unwrap_or("")));
    stimulus.as_object_mut().unwrap().insert("appraisal".to_string(), appraisal.clone());
    if let Some(experience) = experience {
        if !experience.is_object() {
            return Err(LoopError::invalid("Experience must be an object"));
        }
        let observed_stimulus = experience.get("stimulus").cloned().unwrap_or(Json::Object(Map::new()));
        if !observed_stimulus.is_object() {
            return Err(LoopError::invalid("Experience stimulus must be an object"));
        }
        if observed_stimulus.get("event_at").is_some() || observed_stimulus.get("elapsed_ms").is_some() {
            return Err(LoopError::invalid("Experience stimulus cannot override event timing"));
        }
        if let Some(obs_obj) = observed_stimulus.as_object() {
            for (k, v) in obs_obj {
                stimulus.as_object_mut().unwrap().insert(k.clone(), v.clone());
            }
        }
        if let Some(food) = experience.get("food_intake") {
            stimulus.as_object_mut().unwrap().insert("food_intake".to_string(), food.clone());
        }
    }
    stimulus.as_object_mut().unwrap().insert("event_label".to_string(), json!(get_s(&event, "id").unwrap_or("")));
    let prior_sequence = config.pointer("/history/event_sequence").cloned();
    let prior_cues = config.pointer("/history/recent_cues").cloned();
    let target = resolve_relationship_target(&event, None).or_else(|| resolve_relationship_target(&event, Some(&stimulus)));
    let (after, _card, durable, state) = body_tick(&config, &stimulus, None, Some(conn), target.as_deref(), "character_report")?;
    if let Some(capture) = after["golem_meta"].get("attention_capture") {
        if !capture.is_null() {
            request.as_object_mut().unwrap().insert("attention_after_body_tick".to_string(), capture.clone());
        }
    }
    if let Some(decision) = decision {
        if let Some(reply) = get_s(decision, "reply") {
            require_consistent_reply(&after["tick"].clone().max_null(), reply, Some(request), None)?;
        }
    }
    let mut next_history = after["next_history"].clone();
    if let Some(seq) = prior_sequence {
        next_history.as_object_mut().unwrap().insert("event_sequence".to_string(), seq);
    }
    if let Some(cues) = prior_cues {
        next_history.as_object_mut().unwrap().insert("recent_cues".to_string(), cues);
    }
    let newly_noticed: Vec<String> = arr(&after.pointer("/golem_meta/sensory_memory_cues").cloned().unwrap_or(Json::Null))
        .iter()
        .filter_map(|c| s(c).map(|x| x.to_string()))
        .collect();
    let deliberate_cues: Vec<String> = memory::cue_keys(&stimulus.get("memory_cues").cloned().unwrap_or(Json::Null).or_empty_arr())
        .map(|c| c.into_iter().collect::<BTreeSet<_>>().into_iter().take(8).collect())
        .unwrap_or_default();
    if !newly_noticed.is_empty() || !deliberate_cues.is_empty() {
        next_history.as_object_mut().unwrap().insert(
            "pending_memory_recall".to_string(),
            json!({"at": get_s(request, "at").unwrap_or(""), "sensory_cues": newly_noticed, "deliberate_cues": deliberate_cues}),
        );
    }
    if !newly_noticed.is_empty() {
        let mut existing: Vec<String> = arr(&request.get("sensory_memory_cues").cloned().unwrap_or(Json::Null))
            .iter()
            .filter_map(|c| s(c).map(|x| x.to_string()))
            .collect();
        for c in newly_noticed {
            if !existing.contains(&c) {
                existing.push(c);
            }
        }
        request.as_object_mut().unwrap().insert("sensory_memory_cues".to_string(), json!(existing));
    }
    config.as_object_mut().unwrap().insert("history".to_string(), next_history);
    let before = request["tick"].clone();

    let measurements = |tick: &Json| -> Map<String, Json> {
        let body = tick.pointer("/psychosomatic_snapshot/autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
        let fields = ["stress", "arousal", "sexual_drive", "sexual_excitation", "sexual_inhibition", "sexual_arousal", "physical_pleasure", "sexual_pleasure", "orgasm", "orgasm_recovery", "fatigue", "somatic_telemetry", "endocrine_state"];
        let mut out = Map::new();
        for key in fields {
            if let Some(v) = body.get(key) {
                out.insert(key.to_string(), v.clone());
            }
        }
        for key in ["senses", "flavor"] {
            if let Some(v) = tick.pointer(&format!("/golem_meta/{key}")) {
                out.insert(key.to_string(), v.clone());
            }
        }
        out.insert("somatic_map".to_string(), body.get("somatic_map").cloned().unwrap_or(Json::Object(Map::new())));
        out.insert(
            "emotions".to_string(),
            tick.pointer("/psychosomatic_snapshot/affective_state/emotions").cloned().unwrap_or(Json::Object(Map::new())),
        );
        out.insert("interest".to_string(), tick.pointer("/next_history/appraisal_effects/interest").cloned().unwrap_or(json!(0)));
        out
    };
    let initial = measurements(&before);
    let final_meas = measurements(&after);
    let prior_intensity = request.get("physical_intensity").and_then(|v| v.as_f64()).unwrap_or(0.0);
    request.as_object_mut().unwrap().insert(
        "physical_intensity".to_string(),
        json!(prior_intensity.max(physical_intensity(&Json::Object(final_meas.clone())) as f64)),
    );
    request.as_object_mut().unwrap().insert("body_response".to_string(), json!({"before": Json::Object(initial.clone()), "after": Json::Object(final_meas.clone())}));
    if let Some(experience) = experience {
        if experience.get("benefit").is_some() || experience.get("cost").is_some() {
            let observed = Value::Object(scores(experience)?);
            let pursuit = request.get("initiative_result");
            let pursuit_topic: Option<String> = pursuit.map(|p| crate::initiative::assessment_topic(p));
            let expected_topic: Json = experience.get("topic").cloned()
                .or_else(|| event.get("topic").cloned())
                .unwrap_or(Json::Null);
            let topic = topic_key(&expected_topic)?;
            let assessing_pursuit = pursuit_topic.as_ref().is_some_and(|pt| *pt == topic);
            if event.get("topic").is_some() && !assessing_pursuit && topic != topic_key(&event["topic"])? {
                return Err(LoopError::invalid("Experience must refer to the event topic"));
            }
            if assessing_pursuit && !request.get("initiative_result_confirmed").and_then(|v| v.as_bool()).unwrap_or(false) {
                return Err(LoopError::invalid(
                    "The outcome is unconfirmed. Wait for an observed result before appraising it.",
                ));
            }
            let mut dimensions = if assessing_pursuit {
                crate::initiative::dimensions(pursuit.unwrap())
            } else {
                expectation_dimensions(&event, Some(experience))?
            };
            if let Some(target) = &target {
                let mut rel = state.pointer("/relationship_state/values").cloned().unwrap_or(Json::Object(Map::new()));
                if let Some(rel_obj) = rel.as_object_mut() {
                    rel_obj.insert("target".to_string(), json!(target));
                }
                dimensions.as_object_mut().unwrap().insert("relationship".to_string(), rel);
            }
            let chosen_forecast: Option<Json> = if assessing_pursuit {
                pursuit.and_then(|p| p.get("expected")).cloned()
            } else {
                None
            };
            let forecast = match chosen_forecast {
                Some(f) if !f.as_object().map(|o| o.is_empty()).unwrap_or(true) => Some(f),
                _ => event.get("expectation").cloned()
                    .or_else(|| request.pointer("/situational_expectations").and_then(|s| s.get(&topic)).cloned())
                    .or_else(|| contextual_forecast(&config, &topic, &dimensions)),
            };
            let prior = if assessing_pursuit {
                config.get("expectations").and_then(|e| e.get(&topic)).cloned()
            } else {
                config.get("expectations").and_then(|e| e.get(&topic)).cloned().or_else(|| forecast.clone())
            };
            let next = next_expectation(prior.as_ref(), &observed);
            let contextual = record_contextual_expectation(&mut config, &topic, &dimensions, &observed, get_s(request, "at").unwrap_or(""));
            config
                .as_object_mut()
                .unwrap()
                .entry("expectations".to_string())
                .or_insert(Json::Object(Map::new()))
                .as_object_mut()
                .unwrap()
                .insert(topic.clone(), next);
            let activity_data = if event.get("activity_due").is_some() {
                request.get("activity").and_then(|a| a.get("data")).cloned().unwrap_or(Json::Object(Map::new()))
            } else {
                Json::Object(Map::new())
            };
            let decision = decision.cloned().unwrap_or(Json::Object(Map::new()));
            let mut comparison = Map::new();
            let planned_action = activity_data.get("action").cloned().or_else(|| event.get("context").cloned());
            if let Some(v) = planned_action {
                comparison.insert("planned_action".to_string(), v);
            }
            if let Some(v) = activity_data.get("expected_outcome") {
                comparison.insert("expected_outcome".to_string(), v.clone());
            }
            if let Some(v) = decision.get("action") {
                comparison.insert("action".to_string(), v.clone());
            }
            if let Some(v) = decision.get("outcome") {
                comparison.insert("outcome".to_string(), v.clone());
            }
            let mut assessment = Map::new();
            assessment.insert("dimensions".to_string(), dimensions.clone());
            for (k, v) in &comparison {
                if !v.is_null() {
                    assessment.insert(k.clone(), v.clone());
                }
            }
            if let Some(f) = &forecast {
                let mut err = Map::new();
                if let Some(observed_obj) = observed.as_object() {
                    for (k, v) in observed_obj {
                        if let Some(fv) = f.get(k).and_then(|x| x.as_f64()) {
                            err.insert(k.clone(), json!(((v.as_f64().unwrap_or(0.0) - fv) * 100.0).round() / 100.0));
                        }
                    }
                }
                assessment.insert("forecast_error".to_string(), Json::Object(err));
            }
            if let Some(c) = &contextual {
                assessment.insert("contextual_expectation".to_string(), c.clone());
            }
            assessment.insert("topic".to_string(), json!(topic));
            assessment.insert("forecast".to_string(), forecast.clone().unwrap_or(Json::Null));
            assessment.insert("observed".to_string(), observed.clone());
            assessment.insert("before".to_string(), Json::Object(initial.clone()));
            assessment.insert("after".to_string(), Json::Object(final_meas.clone()));
            assessment.insert("evidence".to_string(), observed);
            assessment.insert("next_expectation".to_string(), config.get("expectations").and_then(|e| e.get(&topic)).cloned().unwrap_or(Json::Null));
            request.as_object_mut().unwrap().insert("assessment".to_string(), Json::Object(assessment));
        }
    }
    if let Some(change) = experience.and_then(|e| e.get("relationship_change")) {
        let rel_target = if get_s(&event, "kind") == Some("incoming") { resolve_relationship_target(&event, None) } else { None };
        relationships::apply_change(
            conn,
            change,
            Some(get_s(request, "at").unwrap_or("")),
            &durable.and_then(|d| d.get("relational_baselines").cloned()).unwrap_or(Json::Object(Map::new())),
            rel_target.as_deref(),
        )?;
    }
    conn.execute("UPDATE runtime SET data = ? WHERE id = 1", params![serde_json::to_string(&config)?])?;
    conn.execute(
        "UPDATE events SET request = ? WHERE id = ?",
        params![serde_json::to_string(&*request)?, get_s(&event, "id").unwrap_or("")],
    )?;
    Ok(request["body_response"].clone())
}

/// Return the first descriptive field sharing eight consecutive words with a rendered reply.
pub fn copied_card_field(card: &Json, reply: &str) -> Result<Option<String>> {
    lazy_static! {
        static ref WORD: Regex = Regex::new(r"[^\W_]+").unwrap();
    }
    fn phrases(text: &str) -> HashSet<Vec<String>> {
        let words: Vec<String> = WORD.find_iter(&text.to_lowercase()).map(|m| m.as_str().to_string()).collect();
        (0..words.len().saturating_sub(7)).map(|i| words[i..i + 8].to_vec()).collect()
    }
    fn descriptions(value: &Json, path: &str, out: &mut Vec<(String, String)>) {
        match value {
            Value::String(s) => out.push((path.to_string(), s.clone())),
            Value::Object(m) => {
                for (k, child) in m {
                    if k != "signature_tics" {
                        descriptions(child, &format!("{path}.{k}"), out);
                    }
                }
            }
            Value::Array(list) => {
                for (idx, child) in list.iter().enumerate() {
                    descriptions(child, &format!("{path}[{idx}]"), out);
                }
            }
            _ => {}
        }
    }
    let spoken = phrases(reply);
    if !spoken.is_empty() {
        for field in [
            "physical", "voice", "voice_archetype", "default_somatic_alignment", "cognitive_bias",
            "cognitive_gift", "goals", "motivations", "incentives", "cultural_bias", "history_anchors",
            "relationships", "depth_of_knowledge", "pleasure_sources", "physical_pleasure_sources",
            "sexual_pleasure_sources",
        ] {
            let mut found = Vec::new();
            descriptions(&card[field].clone().max_null(), field, &mut found);
            for (path, description) in found {
                if !phrases(&description).is_disjoint(&spoken) {
                    return Ok(Some(path));
                }
            }
        }
    }
    Ok(None)
}

trait MaxNull {
    fn max_null(self) -> Json;
}
impl MaxNull for Json {
    fn max_null(self) -> Json {
        if self.is_null() { Json::Object(Map::new()) } else { self }
    }
}
trait OrEmptyArr {
    fn or_empty_arr(self) -> Json;
}
impl OrEmptyArr for Json {
    fn or_empty_arr(self) -> Json {
        if self.is_null() { Json::Array(vec![]) } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pressing_needs_bands_and_order() {
        let body = json!({"sleep_debt": 50.0, "hunger": 65.0, "fatigue": 10.0});
        let needs = pressing_needs(&body);
        assert_eq!(needs.len(), 2);
        assert_eq!(needs[0]["need"], json!("sleep_debt")); // acute band first
        assert_eq!(needs[0]["band"], json!(1));
        assert_eq!(needs[1]["need"], json!("hunger"));
        assert_eq!(needs[1]["band"], json!(0));
        assert!(pressing_needs(&json!({"hunger": 10.0})).is_empty());
    }

    #[test]
    fn validated_body_check_contract() {
        assert!(validated_body_check(&json!({})).is_err());
        assert!(validated_body_check(&json!({"body_check": {"ate": 1, "slept": false, "sensation": "none", "peaked": false}})).is_err());
        assert!(validated_body_check(&json!({"body_check": {"ate": true, "slept": false, "sensation": "none"}})).is_err());
        assert!(validated_body_check(&json!({"body_check": {"ate": true, "slept": false, "sensation": "bogus", "peaked": false}})).is_err());
        assert!(validated_body_check(&json!({"body_check": {"ate": true, "slept": false, "sensation": "none", "peaked": 1}})).is_err());
        let ok = validated_body_check(&json!({"body_check": {"ate": false, "slept": true, "sensation": "felt", "peaked": false}})).unwrap();
        assert_eq!(ok["sensation"], json!("felt"));
    }

    #[test]
    fn stabilize_holds_active_channels() {
        let request = json!({"tick": {"psychosomatic_snapshot": {
            "autonomic_state": {"physical_pleasure": 40, "headache": 30},
            "affective_state": {"emotions": {"joy": 60}},
        }}});
        // missing stimulus entirely -> carried
        let (exp, warnings) = stabilize_incomplete_stimulus(&request, &json!({"benefit": 5}));
        assert_eq!(exp["stimulus"]["physical_pleasure"], json!(40));
        assert_eq!(warnings.len(), 1);
        // unusable channel value -> held at prior
        let (exp, warnings) = stabilize_incomplete_stimulus(&request, &json!({"stimulus": {"physical_pleasure": "lots", "headache": 10}}));
        assert_eq!(exp["stimulus"]["physical_pleasure"], json!(40));
        assert_eq!(exp["stimulus"]["headache"], json!(10));
        assert_eq!(warnings.len(), 1);
        // well-typed partial report -> untouched
        let (exp, warnings) = stabilize_incomplete_stimulus(&request, &json!({"stimulus": {"headache": 5}}));
        assert_eq!(exp["stimulus"]["headache"], json!(5));
        assert!(warnings.is_empty());
    }

    #[test]
    fn sleep_onset_detection() {
        assert!(states_sleep_onset(&json!({"action": "She falls asleep."})));
        assert!(states_sleep_onset(&json!({"reply": "*drifts off to sleep*"})));
        assert!(!states_sleep_onset(&json!({"reply": "I am wide awake"})));
        assert!(!states_sleep_onset(&json!({"action": "falls asleep"})) == false);
    }

    #[test]
    fn consistency_violation_catches_system_terms_and_concession() {
        let request = json!({"tick": {"psychosomatic_snapshot": {
            "autonomic_state": {"cognitive_regime": "reactive", "stress": 80, "arousal": 70},
            "affective_state": {"emotions": {"fear": 90}, "primary_emotion": "fear", "emotional_intensity": 90},
        }}});
        assert_eq!(character_consistency_violation(&request, "the polyvagal state shows", None).unwrap(), Some("off_page_matrix".to_string()));
        assert_eq!(character_consistency_violation(&request, "You're right, I was wrong", None).unwrap(), Some("reactive_anti_concession".to_string()));
        // dominant joy >= 70 + sadness assertion -> contradiction
        let request = json!({"tick": {"psychosomatic_snapshot": {
            "autonomic_state": {"cognitive_regime": "deliberative", "stress": 10, "arousal": 10},
            "affective_state": {"emotions": {"joy": 90}, "primary_emotion": "joy", "emotional_intensity": 90},
        }}});
        assert_eq!(character_consistency_violation(&request, "I am devastated", None).unwrap(), Some("emotion_contradiction".to_string()));
        assert_eq!(character_consistency_violation(&request, "*smiles* That is nice.", None).unwrap(), None);
    }

    #[test]
    fn copied_card_field_detects_eight_word_copy() {
        let card = json!({"voice": {"baseline": "She speaks in a low quiet voice always"}});
        let hit = copied_card_field(&card, "He says she speaks in a low quiet voice always today").unwrap();
        assert_eq!(hit, Some("voice.baseline".to_string()));
        assert!(copied_card_field(&card, "totally different words here").unwrap().is_none());
    }

    #[test]
    fn render_presentation_formats_and_validates() {
        let rendered = render_presentation(&json!({
            "does": "*Sets down the mug.*",
            "feels": "_steady breathing_",
            "says": "You made it."
        }))
        .unwrap();
        assert_eq!(rendered, "*Sets down the mug.*\n*steady breathing*\n\nYou made it.");

        assert_eq!(render_presentation(&json!({"says": "Hi."})).unwrap(), "Hi.");
        assert_eq!(render_presentation(&json!({"does": "nods"})).unwrap(), "*nods*");
        assert_eq!(render_presentation(&json!({})).unwrap(), "");
        assert!(render_presentation(&json!("nope")).is_err());
        assert!(render_presentation(&json!({"extra": "x"})).is_err());
        assert!(render_presentation(&json!({"does": "line1\nline2"})).is_err());
        assert!(render_presentation(&json!({"feels": 123})).is_err());

        let paragraphs = render_presentation(&json!({
            "does": "She sets her mug down.",
            "feels": "Her eyes stay on him.",
            "says": "First thought.\n\nSecond thought, after a breath.\n\nThird."
        }))
        .unwrap();
        assert_eq!(
            paragraphs,
            "*She sets her mug down.*\n*Her eyes stay on him.*\n\nFirst thought.\n\nSecond thought, after a breath.\n\nThird."
        );
        assert_eq!(
            render_presentation(&json!({"says": "  One.  \r\n\r\n\r\n\r\nTwo.\n"})).unwrap(),
            "One.\n\nTwo."
        );
        assert_eq!(
            render_presentation(&json!({"does": "She shakes her head."})).unwrap(),
            "*She shakes her head.*"
        );
    }

    #[test]
    fn render_presentation_split_emotion_and_tell() {
        // B2: feels split into visible `emotion` and somatic `tell`.
        let rendered = render_presentation(&json!({
            "does": "She sets the mug down.",
            "emotion": "Her jaw tightens.",
            "tell": "fingers whiten on the rim",
            "says": "First para.\n\nSecond para."
        }))
        .unwrap();
        assert_eq!(
            rendered,
            "*She sets the mug down.*\n*Her jaw tightens.*\n*fingers whiten on the rim*\n\nFirst para.\n\nSecond para."
        );
        // beats without says is a valid silent turn
        assert_eq!(render_presentation(&json!({"does": "nods"})).unwrap(), "*nods*");
        assert!(render_presentation(&json!({"tell": "line1\nline2"})).is_err());
        // Literal placeholder sentinels in optional beats are omitted, never rendered as *none*.
        assert_eq!(
            render_presentation(&json!({
                "does": "She turns toward the door.",
                "emotion": "none",
                "tell": "None",
                "says": "Hello."
            }))
            .unwrap(),
            "*She turns toward the door.*\n\nHello."
        );
        assert!(render_presentation(&json!({"emotion": 5})).is_err());
    }

    #[test]
    fn render_presentation_strips_marked_lines_from_says() {
        // Models sometimes emit marked beat lines inside `says`; the runtime
        // owns beat formatting, so they are dropped and only clean speech
        // remains (otherwise stage_placement would reject the rendered reply).
        let rendered = render_presentation(&json!({
            "does": "She turns toward you.",
            "emotion": "interest",
            "tell": "Her pulse sits a little higher than usual.",
            "says": "*She turns toward you.*\n\"Good evening.\""
        }))
        .unwrap();
        assert_eq!(
            rendered,
            "*She turns toward you.*\n*interest*\n*Her pulse sits a little higher than usual.*\n\n\"Good evening.\""
        );
        // A says made only of marked lines leaves no speech, not stray beats.
        assert_eq!(
            render_presentation(&json!({"does": "nods", "says": "*nods back*"})).unwrap(),
            "*nods*"
        );
    }
}
