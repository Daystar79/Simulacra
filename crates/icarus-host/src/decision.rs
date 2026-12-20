//! Prompt assembly, request compaction, and decision JSON parsing for Simulacra.
//!
//! Port of `icarus/decision.py`.

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use lazy_static::lazy_static;
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashSet;

use crate::contract::{
    is_valid_somatic_location, ALLOWED_DECISION_KEYS, BODY_STIMULUS_FIELDS, SYSTEM_TERMS,
    TELEMETRY_BLEED_TERMS, VALID_ACTIVITY_OPS, VALID_APPRAISAL_KEYS, VALID_BEHAVIOR_CHOICES,
    VALID_GOAL_CHOICES, VALID_GOAL_FIELDS, VALID_GOAL_STATUSES, VALID_MOTIVATION_FIELDS,
    VALID_MOTIVATION_STATUSES, VALID_PRESSING_NEEDS, VALID_REMEMBER_KINDS,
};
use crate::slm_client::ChatMessage;

pub const SYSTEM_PROMPT_COMPACT: &str = concat!(
    "You are the Simulacra cognitive decision engine. ",
    "Always obey packet_tiers.must_respect even under context pressure. ",
    "Read identity_anchor, voice_contract, voice_guidance, body, emotions, maintenance_needs, ",
    "pressing_needs, scene_time, decision_residue, reading, reading_shelf, behavior_context, and recent context. ",
    "In constrained deliberation (constrained_deliberative / voice_guidance.active_mode == 'constrained'), keep choosing without calm concession, stay under the constrained word cap, and use at most 2 marked opening lines. ",
    "Never invent physiological numbers or leak engine/hormone jargon. Output a single valid Simulacra resolve() JSON object ",
    "(with optional leading [THINK]...[/THINK] reasoning) containing: ",
    "required \"id\" matching event.id; required \"body_check\" ({\"ate\": bool, \"slept\": bool, \"sensation\": \"none\"|\"felt\"}); ",
    "\"action\" (brief physical beat); ",
    "\"reply\" (in-character dialogue/prose with optional separate *...* opening lines before dialogue; required for incoming events, forbidden on behavior_timer turns); ",
    "and optional \"appraisal\" (0..100 for interest/attraction/disgust/unease/uncertainty), ",
    "\"outcome\", \"experience\", \"activity\", \"behavior\", \"need_deferral\", \"goal_events\", \"motivation_events\", \"plans\", ",
    "\"learning\", \"remember\", \"dialect\", \"dream\", \"notebook\"."
);

pub const SYSTEM_PROMPT_FULL: &str = concat!(
    "You are the Simulacra cognitive decision engine. ",
    "Always obey packet_tiers.must_respect even under context pressure. ",
    "Start from identity_anchor (voice, hard_bans, conversational_stance, cognitive_bias, cognitive_gift) and voice_contract. ",
    "Use body, emotions, tick.psychosomatic_snapshot, maintenance_needs, pressing_needs, body_echo, decision_residue, reading, reading_shelf, and behavior_context as ground truth—never invent bodily numbers. ",
    "Keep host_notes and recalled_memories private unless this character has reason to disclose them. ",
    "Obey voice_guidance (including constrained deliberation caps and non-concession), behavior_guidance, goal_guidance, and reply_guidance. Output a single valid Simulacra resolve() JSON object ",
    "(with optional leading [THINK]...[/THINK] reasoning) containing: ",
    "required \"id\" matching event.id; required \"body_check\" ({\"ate\": bool, \"slept\": bool, \"sensation\": \"none\"|\"felt\"}); ",
    "\"action\" (brief physical beat); ",
    "\"reply\" (in-character dialogue/prose with optional separate *...* opening lines before dialogue; required for incoming events, forbidden on behavior_timer turns); ",
    "and optional \"appraisal\" (0..100 for interest/attraction/disgust/unease/uncertainty), ",
    "\"outcome\", \"experience\", \"activity\", \"behavior\", \"need_deferral\", \"goal_events\", \"motivation_events\", \"plans\", ",
    "\"learning\", \"remember\", \"dialect\", \"dream\", \"notebook\"."
);

pub const STATIC_GUIDANCE_KEYS: &[&str] = &[
    "identity_first_rule",
    "enforcement_rules",
    "body_pressure_is_not_an_action_order",
    "avoid_automatic_echo_or_repetition",
];

pub const FORBIDDEN_CONTROL_TOKENS: &[&str] = &[
    "[INST]",
    "[/INST]",
    "[SYSTEM_PROMPT]",
    "[/SYSTEM_PROMPT]",
    "<s>",
    "</s>",
    "<think>",
    "</think>"];

lazy_static! {
    static ref BANNED_PROSE_JARGON_RES: Vec<Regex> = BANNED_PROSE_JARGON
        .iter()
        .map(|p| Regex::new(&format!("(?i){p}")).unwrap())
        .collect();
    static ref CONCESSION_RES: Vec<Regex> = CONCESSION_PATTERNS
        .iter()
        .map(|p| Regex::new(&format!("(?i){p}")).unwrap())
        .collect();
    static ref FENCE_RE: Regex =
        Regex::new(r"(?s)```(?:json)?\s*(\{.*?\})\s*```").unwrap();
}

pub const BANNED_PROSE_JARGON: &[&str] = &[
    r"\bpolyvagal\b",
    r"\bZ[1-6]\b",
    r"\bsomatic zone",
    r"\breactive regime\b",
    r"\bdeliberative regime\b",
    r"\bcognitive_regime\b",
    r"\bconstrained_deliberative\b",
    r"\bconstrained deliberative\b",
    r"\bpressure_band\b",
    r"\bpressure band\b",
    r"\bcognitive bias\b",
    r"\barbitration_status\b",
    r"\bbypassed_reactive\b",
    r"\bmask_strain\b",
    r"\bmask strain\b",
    r"\bmask_fracture\b",
    r"\binner split\b",
    r"\bsubconscious_visceral_truth\b",
    r"\bconscious_rationalization\b",
    r"\bpolyvagal_mode\b",
    r"\bDEFENSIVE_ACTIVE\b",
    r"\bGENERATIVE_ACTIVE\b",
    r"\bventral_grounded\b",
    r"\bsympathetic_mobilized\b",
    r"\bdorsal_freeze\b",
    r"\bdissociated_tunnel\b",
    r"\barbitrated\b",
    r"\bautonomic_surge\b",
    r"\binternal_friction\b",
    r"\bsalience\b",
    r"\bsomatic_map\b",
    r"\bpriority_arbitration\b",
    r"\bsensory_tunneling\b",
    r"\bdefense_posture\b",
    r"\brelational_momentum\b",
    r"\bpsychosomatic\b",
];

/// Mirrors Simulacra scripts/golem_loop_modules/lifecycle.py character_consistency_violation().
pub const CONCESSION_PATTERNS: &[&str] = &[
    r"\byou(?:'re| are) right\b",
    r"\bi was wrong\b",
    r"\bfair enough\b",
    r"\bi concede\b",
    r"\byou convinced me\b",
    r"\bi see your point\b",
    r"\bthat makes sense\b",
    r"\bi'?ll do what you (?:say|want)\b",
    r"\bi'?ll go along with (?:it|you|that)\b",
    r"\bi'?ll change my mind\b",
];

pub const EMOTION_ASSERTIONS: &[(&str, &[&str])] = &[
    (
        "joy",
        &[
            r"\bi(?:'m| am) (?:overjoyed|ecstatic|delighted|thrilled|over the moon)\b",
            r"\bwhat a (?:joy|great day|wonderful surprise)\b",
        ],
    ),
    (
        "sadness",
        &[r"\bi(?:'m| am) (?:devastated|heartbroken|crushed|gutted)\b"],
    ),
];

/// (emotion A, emotion B) pairs that contradict each other.
pub const OPPOSING_EMOTIONS: &[(&str, &str)] =
    &[("joy", "sadness"), ("joy", "alarm"), ("joy", "fear")];

pub const REACTIVE_STRESS: f64 = 40.0;

/// Strips static guidance boilerplate for faster SLM/mobile prefill while keeping live state.
pub fn compact_request(req: &Value) -> Value {
    let mut out = req.clone();
    if let Some(obj) = out.as_object_mut() {
        obj.remove("reply_guidance");
        if let Some(bg) = obj.get_mut("behavior_guidance").and_then(Value::as_object_mut) {
            for key in STATIC_GUIDANCE_KEYS {
                bg.remove(*key);
            }
            if bg.is_empty() {
                obj.remove("behavior_guidance");
            }
        }
    }
    out
}

/// Extracts `event.id` from either a standard/compact request or a split_cache payload.
pub fn extract_event_id(payload: &Value) -> Result<String, String> {
    if let Some(id) = payload
        .get("dynamic_turn")
        .and_then(Value::as_object)
        .and_then(|d| d.get("event"))
        .and_then(Value::as_object)
        .and_then(|e| e.get("id"))
        .and_then(Value::as_str)
    {
        return Ok(id.to_string());
    }
    if let Some(id) = payload
        .get("event")
        .and_then(Value::as_object)
        .and_then(|e| e.get("id"))
        .and_then(Value::as_str)
    {
        return Ok(id.to_string());
    }
    Err("Pending payload does not contain a string event.id".to_string())
}

/// Extracts `event.kind` from either a standard/compact request or a split_cache payload.
pub fn extract_event_kind(payload: &Value) -> Option<String> {
    if let Some(kind) = payload
        .get("dynamic_turn")
        .and_then(Value::as_object)
        .and_then(|d| d.get("event"))
        .and_then(Value::as_object)
        .and_then(|e| e.get("kind"))
        .and_then(Value::as_str)
    {
        return Some(kind.to_string());
    }
    payload
        .get("event")
        .and_then(Value::as_object)
        .and_then(|e| e.get("kind"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Extracts `identity_anchor` from either a standard/compact request or a split_cache payload.
pub fn extract_identity_anchor(payload: &Value) -> Option<Value> {
    if let Some(anchor) = payload
        .get("static_prefix")
        .and_then(Value::as_object)
        .and_then(|sp| sp.get("identity_anchor"))
    {
        if anchor.is_object() {
            return Some(anchor.clone());
        }
    }
    payload
        .get("identity_anchor")
        .filter(|v| v.is_object())
        .cloned()
}

/// Extracts recent resolved character replies from a standard or split_cache payload.
pub fn extract_recent_replies(payload: &Value, limit: usize) -> Vec<String> {
    let mut recent = payload
        .get("dynamic_turn")
        .and_then(Value::as_object)
        .and_then(|d| d.get("recent"))
        .cloned();
    if recent.is_none() {
        recent = payload.get("recent").cloned();
    }
    let Some(Value::Array(items)) = recent else {
        return Vec::new();
    };
    let mut replies: Vec<String> = items
        .iter()
        .filter_map(|item| {
            item.get("reply")
                .and_then(Value::as_str)
                .filter(|r| !r.trim().is_empty())
                .map(|r| r.trim().to_string())
        })
        .collect();
    if limit > 0 && replies.len() > limit {
        replies = replies.split_off(replies.len() - limit);
    }
    replies
}

/// Builds chat messages for the SLM from a Golem pending request or split_cache payload.
pub fn build_messages(payload: &Value, compact: bool) -> Vec<ChatMessage> {
    let system_prompt = if compact {
        SYSTEM_PROMPT_COMPACT
    } else {
        SYSTEM_PROMPT_FULL
    };
    if payload.get("static_prefix").is_some() && payload.get("dynamic_turn").is_some() {
        let system_content = format!(
            "{}\n\n{}",
            system_prompt,
            serde_json::to_string(&payload["static_prefix"]).unwrap()
        );
        let dynamic = if compact {
            compact_request(&payload["dynamic_turn"])
        } else {
            payload["dynamic_turn"].clone()
        };
        let user_content = serde_json::to_string(&dynamic).unwrap();
        return vec![
            ChatMessage::system(system_content),
            ChatMessage::user(user_content),
        ];
    }
    let body = if compact {
        compact_request(payload)
    } else {
        payload.clone()
    };
    vec![
        ChatMessage::system(system_prompt.to_string()),
        ChatMessage::user(serde_json::to_string(&body).unwrap()),
    ]
}

/// Extracts optional leading `[THINK]...[/THINK]` reasoning before the decision JSON.
pub fn split_think_and_body(raw_text: &str) -> (Option<String>, String, Vec<String>) {
    let mut issues = Vec::new();
    let stripped = raw_text.trim();
    if stripped.starts_with("[THINK]") {
        match stripped.find("[/THINK]") {
            None => {
                return (
                    None,
                    stripped.to_string(),
                    vec!["Unclosed [THINK] block".to_string()],
                )
            }
            Some(end_idx) => {
                let think = stripped["[THINK]".len()..end_idx].trim().to_string();
                let body = stripped[end_idx + "[/THINK]".len()..].trim().to_string();
                if think.contains("[THINK]") {
                    issues.push("Nested [THINK] tag inside leading [THINK] block".to_string());
                }
                if body.contains("[THINK]") || body.contains("[/THINK]") {
                    issues.push("Extra [THINK] tag outside leading block".to_string());
                }
                return (Some(think), body, issues);
            }
        }
    }
    if stripped.contains("[THINK]") || stripped.contains("[/THINK]") {
        issues.push("[THINK] tag must appear only at the start of the turn".to_string());
    }
    (None, stripped.to_string(), issues)
}

/// Detects forbidden control tokens that must never appear in assistant output.
pub fn check_forbidden_tokens(text: &str, label: &str) -> Vec<String> {
    FORBIDDEN_CONTROL_TOKENS
        .iter()
        .filter(|tok| text.contains(**tok))
        .map(|tok| format!("Forbidden control token {tok} in {label}"))
        .collect()
}

/// Detects leaked Simulacra engine/hormone jargon in rendered reply text.
pub fn check_reply_jargon(reply: &str) -> Vec<String> {
    let mut issues: Vec<String> = Vec::new();
    for re in BANNED_PROSE_JARGON_RES.iter() {
        if let Some(m) = re.find(reply) {
            issues.push(format!("Jargon leak in reply: {:?}", m.as_str()));
        }
    }
    let lowered = reply.to_lowercase();
    for term in TELEMETRY_BLEED_TERMS.iter() {
        let re = Regex::new(&format!(r"\b{}\b", regex::escape(term))).unwrap();
        if re.is_match(&lowered) {
            let msg = format!("Jargon leak in reply: {term:?}");
            if !issues.contains(&msg) {
                issues.push(msg);
            }
        }
    }
    issues
}

/// Lowercased word tokens matching Python `re.findall(r"[a-z0-9']+", text.lower())`.
fn word_tokens(text: &str) -> Vec<String> {
    let lowered = text.to_lowercase();
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in lowered.chars() {
        if ch.is_ascii_alphanumeric() || ch == '\'' {
            cur.push(ch);
        } else if !cur.is_empty() {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

/// Mirrors golem_loop.copied_card_field: flags 8+ consecutive words copied from card fields.
pub fn check_copied_anchor_words(identity_anchor: &Value, reply: &str) -> Option<String> {
    let reply_words = word_tokens(reply);
    if reply_words.len() < 8 {
        return None;
    }
    let reply_ngrams: HashSet<String> = (0..=reply_words.len() - 8)
        .map(|i| reply_words[i..i + 8].join(" "))
        .collect();

    let mut candidates: Vec<(String, String)> = Vec::new();
    if let Some(anchor) = identity_anchor.as_object() {
        for key in ["cognitive_bias", "cognitive_gift"] {
            if let Some(val) = anchor.get(key).and_then(Value::as_str) {
                candidates.push((key.to_string(), val.to_string()));
            }
        }
        if let Some(voice) = anchor.get("voice").and_then(Value::as_object) {
            for (k, v) in voice {
                if let Some(s) = v.as_str() {
                    candidates.push((format!("voice.{k}"), s.to_string()));
                }
            }
        }
    }

    for (field_name, text) in candidates {
        let words = word_tokens(&text);
        if words.len() < 8 {
            continue;
        }
        for i in 0..=words.len() - 8 {
            if reply_ngrams.contains(&words[i..i + 8].join(" ")) {
                return Some(field_name);
            }
        }
    }
    None
}

/// Extracts (autonomic_body, emotions_map) from decision_context, split_cache, or full request.
pub fn extract_body_and_affect(payload: &Value) -> (Map<String, Value>, Map<String, Value>) {
    let source = payload
        .get("dynamic_turn")
        .and_then(Value::as_object)
        .map(|d| Value::Object(d.clone()))
        .unwrap_or_else(|| payload.clone());
    let source = source.as_object().cloned().unwrap_or_default();

    let mut body = Map::new();
    let mut emotions = Map::new();

    if let Some(snap) = source
        .get("tick")
        .and_then(Value::as_object)
        .and_then(|t| t.get("psychosomatic_snapshot"))
        .and_then(Value::as_object)
    {
        if let Some(autonomic) = snap.get("autonomic_state").and_then(Value::as_object) {
            body = autonomic.clone();
        }
        if let Some(affect) = snap.get("affective_state").and_then(Value::as_object) {
            if let Some(emotions_map) = affect.get("emotions").and_then(Value::as_object) {
                if !emotions_map.is_empty() {
                    emotions = emotions_map.clone();
                }
            } else if let Some(primary) = affect.get("primary_emotion").and_then(Value::as_str) {
                let mut m = Map::new();
                m.insert(
                    primary.to_string(),
                    affect
                        .get("emotional_intensity")
                        .cloned()
                        .unwrap_or(Value::from(0)),
                );
                emotions = m;
            }
        }
        return (body, emotions);
    }

    if let Some(b) = source.get("body").and_then(Value::as_object) {
        body = b.clone();
    }
    if let Some(e) = source.get("emotions").and_then(Value::as_object) {
        emotions = e.clone();
    }
    (body, emotions)
}

/// Mirrors golem_loop.character_consistency_violation() across all request payload shapes.
///
/// Returns one of `off_page_matrix`, `reactive_anti_concession`, `emotion_contradiction`, or None.
pub fn check_character_consistency(payload: &Value, reply: &str) -> Option<&'static str> {
    let lowered = reply.to_lowercase();
    for term in SYSTEM_TERMS.iter() {
        if lowered.contains(term) {
            return Some("off_page_matrix");
        }
    }

    let (body, emotions) = extract_body_and_affect(payload);
    let stress = body.get("stress").and_then(Value::as_f64).unwrap_or(0.0);
    let arousal = body.get("arousal").and_then(Value::as_f64).unwrap_or(0.0);
    let cognitive_regime = body.get("cognitive_regime").and_then(Value::as_str);
    let pressure_band = body.get("pressure_band").and_then(Value::as_str);
    let reactive = cognitive_regime == Some("reactive")
        || cognitive_regime == Some("constrained_deliberative")
        || pressure_band == Some("constrained")
        || pressure_band == Some("reactive")
        || body
            .get("autonomic_surge")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        || stress >= REACTIVE_STRESS
        || arousal >= REACTIVE_STRESS;
    if reactive {
        for re in CONCESSION_RES.iter() {
            if re.is_match(&lowered) {
                return Some("reactive_anti_concession");
            }
        }
    }

    let numeric_emotions: Vec<(&str, f64)> = emotions
        .iter()
        .filter_map(|(k, v)| v.as_f64().map(|n| (k.as_str(), n)))
        .collect();
    if !numeric_emotions.is_empty() {
        let (dominant, intensity) = numeric_emotions
            .iter()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
            .unwrap();
        if *intensity >= 70.0 {
            for &(other_name, other_patterns) in EMOTION_ASSERTIONS {
                if OPPOSING_EMOTIONS.contains(&(*dominant, other_name))
                    || OPPOSING_EMOTIONS.contains(&(other_name, *dominant))
                {
                    for pat in other_patterns {
                        let re = Regex::new(&format!("(?i){pat}")).unwrap();
                        if re.is_match(&lowered) {
                            return Some("emotion_contradiction");
                        }
                    }
                }
            }
        }
    }
    None
}

/// Flags when `reply` recycles a `min_words`+ consecutive phrase from recent turns.
pub fn check_repeated_reply_phrase(
    recent_replies: &[String],
    reply: &str,
    min_words: usize,
) -> Option<String> {
    let reply_words = word_tokens(reply);
    if reply_words.len() < min_words {
        return None;
    }
    let reply_ngrams: HashSet<String> = (0..=reply_words.len() - min_words)
        .map(|i| reply_words[i..i + min_words].join(" "))
        .collect();
    for prev in recent_replies {
        let prev_words = word_tokens(prev);
        if prev_words.len() < min_words {
            continue;
        }
        for i in 0..=prev_words.len() - min_words {
            let phrase = prev_words[i..i + min_words].join(" ");
            if reply_ngrams.contains(&phrase) {
                return Some(phrase);
            }
        }
    }
    None
}

/// Detects a leading `*...*` stage-beat opener copied verbatim from recent replies.
pub fn check_repeated_reply_opener(recent_replies: &[String], reply: &str) -> Option<String> {
    let re = Regex::new(r"^\s*(\*[^*\n]{3,160}\*)").unwrap();
    let opener = re.captures(reply)?.get(1)?.as_str().trim().to_string();
    let opener_norm = opener
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    for prev in recent_replies {
        if let Some(caps) = re.captures(prev) {
            let prev_opener = caps.get(1).unwrap().as_str().trim();
            let prev_norm = prev_opener
                .to_lowercase()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if prev_norm == opener_norm {
                return Some(opener);
            }
        }
    }
    None
}

fn extract_json_object(text: &str) -> Option<Value> {
    let text = text.trim();
    if let Ok(parsed) = serde_json::from_str::<Value>(text) {
        if parsed.is_object() {
            return Some(parsed);
        }
    }
    if let Some(caps) = FENCE_RE.captures(text) {
        if let Ok(parsed) = serde_json::from_str::<Value>(&caps[1]) {
            if parsed.is_object() {
                return Some(parsed);
            }
        }
    }
    if let (Some(start), Some(end)) = (text.find('{'), text.rfind('}')) {
        if end > start {
            if let Ok(parsed) = serde_json::from_str::<Value>(&text[start..=end]) {
                if parsed.is_object() {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

/// Parses a flexible ISO-8601-ish timestamp into UTC (naive values assumed UTC),
/// mirroring Python's `datetime.fromisoformat(ts.replace("Z", "+00:00"))`.
pub fn parse_iso(ts: &str) -> Option<DateTime<Utc>> {
    let ts = ts.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(ts) {
        return Some(dt.with_timezone(&Utc));
    }
    let normalized = ts.replace(' ', "T");
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%dT%H:%M"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(&normalized, fmt) {
            return Some(Utc.from_utc_datetime(&naive));
        }
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(&normalized, "%Y-%m-%d") {
        return date
            .and_hms_opt(0, 0, 0)
            .map(|n| Utc.from_utc_datetime(&n));
    }
    None
}

/// Optional knobs for [`parse_decision`].
#[derive(Default)]
pub struct ParseDecisionOptions<'a> {
    pub character_id: Option<&'a str>,
    pub identity_anchor: Option<&'a Value>,
    pub recent_replies: Option<&'a [String]>,
    pub request_payload: Option<&'a Value>,
    pub require_reply: bool,
    pub require_body_check: bool,
    pub check_jargon: bool,
}

impl<'a> ParseDecisionOptions<'a> {
    pub fn new() -> Self {
        Self {
            check_jargon: true,
            ..Default::default()
        }
    }
}

/// Parses and validates an SLM output into a Simulacra resolve() decision object.
///
/// Returns `(decision, think, issues)`: the decision is `Some` only when no
/// validation issues were found.
pub fn parse_decision(
    raw_text: &str,
    expected_event_id: &str,
    opts: &ParseDecisionOptions,
) -> (Option<Value>, Option<String>, Vec<String>) {
    let (mut think, body, mut issues) = split_think_and_body(raw_text);
    issues.extend(check_forbidden_tokens(raw_text, "output"));

    let mut obj = match extract_json_object(&body) {
        Some(v) => v,
        None => {
            issues.push("Output does not contain a valid JSON object".to_string());
            return (None, think, issues);
        }
    };
    let obj_map = obj.as_object_mut().unwrap();

    // Allow teacher models that put private reasoning in `_think`
    if let Some(inline) = obj_map.remove("_think") {
        if let Some(s) = inline.as_str() {
            if think.is_none() {
                think = Some(s.to_string());
            }
        }
    }

    // Strip explicit JSON null values on optional keys (never strip required id/body_check)
    let null_keys: Vec<String> = obj_map
        .iter()
        .filter(|(k, v)| {
            **k != "id"
                && **k != "body_check"
                && ALLOWED_DECISION_KEYS.contains(k.as_str())
                && v.is_null()
        })
        .map(|(k, _)| k.clone())
        .collect();
    for k in null_keys {
        obj_map.remove(&k);
    }

    if obj_map.get("id").and_then(Value::as_str) != Some(expected_event_id) {
        issues.push(format!(
            "Decision id {:?} does not match expected {expected_event_id:?}",
            obj_map.get("id").and_then(Value::as_str)
        ));
    }

    let mut unknown: Vec<String> = obj_map
        .keys()
        .filter(|k| !ALLOWED_DECISION_KEYS.contains(k.as_str()))
        .cloned()
        .collect();
    if !unknown.is_empty() {
        unknown.sort();
        issues.push(format!("Unexpected decision keys: {}", unknown.join(", ")));
    }

    for text_key in ["action", "outcome", "reply"] {
        if let Some(v) = obj_map.get(text_key) {
            if !v.is_string() {
                issues.push(format!("{text_key} must be a string"));
            }
        }
    }

    if let Some(appraisal) = obj_map.get("appraisal") {
        match appraisal.as_object() {
            None => issues.push("appraisal must be an object".to_string()),
            Some(map) => {
                for (key, val) in map {
                    if !VALID_APPRAISAL_KEYS.contains(key.as_str()) {
                        issues.push(format!("Invalid appraisal key: {key}"));
                    } else if let Some(n) = val.as_f64() {
                        if !(0.0..=100.0).contains(&n) {
                            issues.push(format!("Appraisal {key} out of range 0..100: {val}"));
                        }
                    } else {
                        issues.push(format!("Appraisal {key} out of range 0..100: {val}"));
                    }
                }
            }
        }
    }

    let activity = obj_map.get("activity").cloned();
    let activity_op = activity
        .as_ref()
        .and_then(|a| a.get("op"))
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(activity) = &activity {
        if !activity.is_object() {
            issues.push("activity must be an object".to_string());
        } else if let Some(op) = activity.get("op").and_then(Value::as_str) {
            if !VALID_ACTIVITY_OPS.contains(op) {
                issues.push(format!("Invalid activity.op: {op:?}"));
            }
        } else {
            issues.push(format!("Invalid activity.op: {:?}", activity.get("op")));
        }
    }

    let experience = obj_map.get("experience").cloned();
    let mut stimulus: Option<Map<String, Value>> = None;
    if let Some(experience) = &experience {
        if !experience.is_object() {
            issues.push("experience must be an object".to_string());
        } else if let Some(raw_stim) = experience.get("stimulus") {
            if !raw_stim.is_null() {
                match raw_stim.as_object() {
                    None => issues.push("experience.stimulus must be an object".to_string()),
                    Some(stim) => {
                        stimulus = Some(stim.clone());
                        if let Some(somatic_map) = stim.get("somatic_map") {
                            if !somatic_map.is_null() {
                                match somatic_map.as_object() {
                                    None => {
                                        issues.push(
                                            "experience.stimulus.somatic_map must be an object"
                                                .to_string(),
                                        )
                                    }
                                    Some(map) => {
                                        for (loc, sens_dict) in map {
                                            if !is_valid_somatic_location(loc) {
                                                issues.push(format!(
                                                    "Invalid somatic_map region: {loc:?}"
                                                ));
                                            }
                                            match sens_dict.as_object() {
                                                None => issues.push(format!(
                                                    "somatic_map[{loc:?}] must be an object of sensation: intensity"
                                                )),
                                                Some(sens) => {
                                                    for (s_name, s_val) in sens {
                                                        if s_name.trim().is_empty() {
                                                            issues.push(format!(
                                                                "somatic_map[{loc:?}] has empty sensation name"
                                                            ));
                                                        }
                                                        match s_val.as_f64() {
                                                            Some(n)
                                                                if (0.0..=100.0).contains(&n) => {}
                                                            _ => issues.push(format!(
                                                                "somatic_map[{loc:?}][{s_name:?}] intensity out of range 0..100: {s_val}"
                                                            )),
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if activity_op.as_deref() == Some("start") {
            let has_food = experience.get("food_intake").is_some()
                || stimulus
                    .as_ref()
                    .map(|s| s.contains_key("food_intake"))
                    .unwrap_or(false);
            if has_food {
                issues.push(
                    "food_intake must not be set when activity.op is 'start'".to_string(),
                );
            }
        }
        if obj_map.contains_key("appraisal") && experience.get("appraisal").is_some() {
            issues.push(
                "Supply appraisal once, not in both top-level and experience".to_string(),
            );
        }
    }

    // Signed body_check validation and cross-checks
    let raw_bc = obj_map.get("body_check").cloned();
    match raw_bc {
        None => {
            if opts.require_body_check {
                issues.push(
                    "missing required body_check ({\"ate\": bool, \"slept\": bool, \"sensation\": \"none\"|\"felt\"})"
                        .to_string(),
                );
            }
        }
        Some(bc) if !bc.is_object() => {
            issues.push(
                "body_check must be an object with exact keys ate, slept, sensation".to_string(),
            );
        }
        Some(bc) => {
            let map = bc.as_object().unwrap();
            if map.len() != 3
                || !map.contains_key("ate")
                || !map.contains_key("slept")
                || !map.contains_key("sensation")
            {
                issues.push("body_check requires exact keys: ate, slept, sensation".to_string());
            } else {
                let ate_ok = map["ate"].is_boolean();
                let slept_ok = map["slept"].is_boolean();
                if !ate_ok || !slept_ok {
                    issues.push(
                        "body_check.ate and body_check.slept must be booleans".to_string()
                    );
                }
                let sensation = map["sensation"].as_str().unwrap_or("");
                if sensation != "none" && sensation != "felt" {
                    issues.push("body_check.sensation must be \"none\" or \"felt\"".to_string());
                }
                if ate_ok && slept_ok && (sensation == "none" || sensation == "felt") {
                    let has_food_stim = stimulus
                        .as_ref()
                        .map(|s| s.contains_key("food_intake"))
                        .unwrap_or(false);
                    if has_food_stim && map["ate"].as_bool() == Some(false) {
                        issues.push(
                            "body_check.ate is false while food_intake is recorded in experience.stimulus"
                                .to_string(),
                        );
                    }
                    if map["slept"].as_bool() == Some(true) {
                        let act_sleeping = activity
                            .as_ref()
                            .and_then(|a| a.get("state"))
                            .and_then(Value::as_str)
                            == Some("sleeping");
                        let req_sleeping = opts
                            .request_payload
                            .map(|p| {
                                let (body, _) = extract_body_and_affect(p);
                                body.get("activity")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string()
                            })
                            .unwrap_or_default()
                            == "sleeping";
                        if !act_sleeping && !req_sleeping {
                            issues.push(
                                "body_check.slept is true without a sleeping activity this turn"
                                    .to_string(),
                            );
                        }
                    }
                    if sensation == "felt" {
                        let has_body_field = stimulus
                            .as_ref()
                            .map(|s| s.keys().any(|k| BODY_STIMULUS_FIELDS.contains(k.as_str())))
                            .unwrap_or(false);
                        if !has_body_field {
                            issues.push(
                                "body_check.sensation is \"felt\" without a bodily field in experience.stimulus"
                                    .to_string(),
                            );
                        }
                    }
                }
            }
        }
    }

    // Endogenous behavior validation
    if let Some(behavior_obj) = obj_map.get("behavior") {
        match behavior_obj.as_object() {
            None => issues.push("behavior must be an object".to_string()),
            Some(b) => {
                if let Some(choice) = b.get("choice").and_then(Value::as_str) {
                    if !VALID_BEHAVIOR_CHOICES.contains(choice) {
                        issues.push(format!("Invalid behavior.choice: {choice:?}"));
                    }
                }
            }
        }
    }

    // need_deferral validation
    if let Some(need_def) = obj_map.get("need_deferral") {
        let def_items: Vec<&Map<String, Value>> = match need_def {
            Value::Object(m) => vec![m],
            Value::Array(arr) if arr.iter().all(Value::is_object) => {
                arr.iter().filter_map(Value::as_object).collect()
            }
            _ => {
                issues.push("need_deferral must be an object or array of objects".to_string());
                Vec::new()
            }
        };
        for (idx, item) in def_items.iter().enumerate() {
            let need_name = item.get("need").and_then(Value::as_str).unwrap_or("");
            if !VALID_PRESSING_NEEDS.contains(&need_name) {
                issues.push(format!(
                    "need_deferral[{idx}].need must be one of {}",
                    VALID_PRESSING_NEEDS.join(", ")
                ));
            }
            match item.get("reason").and_then(Value::as_str) {
                Some(r) if !r.trim().is_empty() => {}
                _ => issues.push(format!("need_deferral[{idx}].reason must be a non-empty string")),
            }
        }
    }

    if let Some(goal_events) = obj_map.get("goal_events") {
        match goal_events.as_object() {
            None => issues.push("goal_events must be an object keyed by goal ID".to_string()),
            Some(events) => {
                let valid_goal_keys: HashSet<&str> = VALID_GOAL_FIELDS
                    .iter()
                    .copied()
                    .chain(["evidence", "choice"])
                    .collect();
                for (gid, change) in events {
                    let Some(change_map) = change.as_object() else {
                        issues.push(
                            "each goal_events entry must map a non-empty goal ID to an object"
                                .to_string(),
                        );
                        continue;
                    };
                    if gid.trim().is_empty() {
                        issues.push(
                            "each goal_events entry must map a non-empty goal ID to an object"
                                .to_string(),
                        );
                        continue;
                    }
                    if change_map.keys().any(|k| !valid_goal_keys.contains(k.as_str())) {
                        issues.push(format!(
                            "goal_events.{gid} has unknown keys (allowed: choice, commitment, evidence, horizon, motivation, objective, progress, status)"
                        ));
                    }
                    match change_map.get("evidence").and_then(Value::as_str) {
                        Some(e) if !e.trim().is_empty() => {}
                        _ => issues
                            .push(format!("goal_events.{gid} requires a non-empty 'evidence' string")),
                    }
                    let has_field = VALID_GOAL_FIELDS.iter().any(|f| change_map.contains_key(*f));
                    if !has_field && !change_map.contains_key("choice") {
                        issues.push(format!(
                            "goal_events.{gid} requires 'choice' or a goal amendment (objective, motivation, horizon, progress, status, commitment)"
                        ));
                    }
                    if let Some(status) = change_map.get("status").and_then(Value::as_str) {
                        if !VALID_GOAL_STATUSES.contains(status) {
                            issues.push(format!("goal_events.{gid}.status is invalid"));
                        }
                    }
                    if let Some(choice) = change_map.get("choice").and_then(Value::as_str) {
                        if !VALID_GOAL_CHOICES.contains(choice) {
                            issues.push(format!(
                                "goal_events.{gid}.choice must be pursued, passed, or prevented"
                            ));
                        }
                    }
                    for v in change_map.values() {
                        match v.as_str() {
                            Some(s) if !s.trim().is_empty() => {}
                            _ => {
                                issues.push(format!(
                                    "goal_events.{gid} values must all be non-empty strings"
                                ));
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(motivation_events) = obj_map.get("motivation_events") {
        match motivation_events.as_object() {
            None => issues.push(
                "motivation_events must be an object keyed by motivation ID".to_string(),
            ),
            Some(events) => {
                let valid_mot_keys: HashSet<&str> = VALID_MOTIVATION_FIELDS
                    .iter()
                    .copied()
                    .chain(["evidence"])
                    .collect();
                let mut known_motivations: Option<&Map<String, Value>> = None;
                if let Some(rp) = opts.request_payload {
                    static NULL: Value = Value::Null;
                    for container in [
                        rp,
                        rp.get("static_prefix").unwrap_or(&NULL),
                        rp.get("dynamic_turn").unwrap_or(&NULL),
                    ] {
                        if let Some(m) = container.get("motivations").and_then(Value::as_object) {
                            known_motivations = Some(m);
                            break;
                        }
                    }
                }
                for (mid, change) in events {
                    let Some(change_map) = change.as_object() else {
                        issues.push(
                            "each motivation_events entry must map a non-empty ID to an object"
                                .to_string(),
                        );
                        continue;
                    };
                    if mid.trim().is_empty() {
                        issues.push(
                            "each motivation_events entry must map a non-empty ID to an object"
                                .to_string(),
                        );
                        continue;
                    }
                    if change_map.keys().any(|k| !valid_mot_keys.contains(k.as_str())) {
                        issues.push(format!(
                            "motivation_events.{mid} has unknown keys (allowed: evidence, reason, strength, status)"
                        ));
                    }
                    match change_map.get("evidence").and_then(Value::as_str) {
                        Some(e) if !e.trim().is_empty() => {}
                        _ => issues.push(format!(
                            "motivation_events.{mid} requires a non-empty 'evidence' string"
                        )),
                    }
                    let present_fields: HashSet<&str> = VALID_MOTIVATION_FIELDS
                        .iter()
                        .copied()
                        .filter(|f| change_map.contains_key(*f))
                        .collect();
                    if present_fields.is_empty() {
                        issues.push(format!(
                            "motivation_events.{mid} requires at least one change field (reason, strength, or status)"
                        ));
                    }
                    if let Some(known) = known_motivations {
                        if !known.contains_key(mid) && !present_fields.contains("reason") {
                            issues.push(format!(
                                "motivation_events.{mid} is a new motivation and requires a non-empty 'reason' string"
                            ));
                        }
                    }
                    if let Some(reason) = change_map.get("reason") {
                        match reason.as_str() {
                            Some(r) if !r.trim().is_empty() => {}
                            _ => issues.push(format!(
                                "motivation_events.{mid}.reason must be a non-empty string"
                            )),
                        }
                    }
                    if let Some(strength) = change_map.get("strength") {
                        match strength.as_i64() {
                            Some(n) if (0..=100).contains(&n) => {}
                            _ => issues.push(format!(
                                "motivation_events.{mid}.strength must be an integer 0..100"
                            )),
                        }
                    }
                    if let Some(status) = change_map.get("status").and_then(Value::as_str) {
                        if !VALID_MOTIVATION_STATUSES.contains(status) {
                            issues.push(format!("motivation_events.{mid}.status is invalid"));
                        }
                    }
                }
            }
        }
    }

    if obj_map.get("plans").map(|p| p.is_null()).unwrap_or(false) {
        obj_map.remove("plans");
    }
    if let Some(plans) = obj_map.get("plans") {
        if let Some(plan_arr) = plans.as_array() {
            if plan_arr.iter().any(|p| !p.is_object()) {
                issues.push("plans must be an array of objects".to_string());
            } else {
                let mut req_at_raw: Option<String> = None;
                if let Some(rp) = opts.request_payload {
                    for container in [Some(rp.clone()), rp.get("dynamic_turn").cloned()]
                        .into_iter()
                        .flatten()
                    {
                        if let Some(at) = container.get("at").and_then(Value::as_str) {
                            req_at_raw = Some(at.to_string());
                            break;
                        }
                    }
                }
                let req_at_dt = req_at_raw.as_deref().and_then(parse_iso);
                for (idx, plan) in plan_arr.iter().enumerate() {
                    let plan_map = plan.as_object().unwrap();
                    let pid = plan_map.get("id").and_then(Value::as_str).unwrap_or("");
                    if pid.trim().is_empty() || pid.starts_with("idle:") {
                        issues.push(format!(
                            "plans[{idx}].id must be a non-empty string not starting with 'idle:' (or omit 'plans')"
                        ));
                    }
                    match plan_map.get("at").and_then(Value::as_str) {
                        Some(pat) if !pat.trim().is_empty() => match parse_iso(pat) {
                            None => issues.push(format!(
                                "plans[{idx}].at must be a valid ISO-8601 timestamp (or omit 'plans')"
                            )),
                            Some(plan_dt) => {
                                if let (Some(req_dt), Some(raw)) = (req_at_dt, &req_at_raw) {
                                    if plan_dt < req_dt {
                                        issues.push(format!(
                                            "plans[{idx}].at ({pat}) cannot be earlier than current time {raw} (or omit 'plans')"
                                        ));
                                    }
                                }
                            }
                        },
                        _ => issues.push(format!(
                            "plans[{idx}].at must be a non-empty ISO timestamp string (or omit 'plans')"
                        )),
                    }
                    if let Some(ctx) = plan_map.get("context") {
                        if !ctx.is_string() {
                            issues.push(format!("plans[{idx}].context must be a string"));
                        }
                    }
                }
            }
        } else {
            issues.push("plans must be an array of objects".to_string());
        }
    }

    if let Some(learning) = obj_map.get("learning") {
        if learning.is_null() || learning.as_object().map(|m| m.is_empty()).unwrap_or(false) {
            obj_map.remove("learning");
        }
    }
    if let Some(learning) = obj_map.get("learning") {
        match learning.as_object() {
            None => issues.push(
                "learning must be an object (or omit 'learning' if nothing new was learned)"
                    .to_string(),
            ),
            Some(map) => {
                match map.get("topic").and_then(Value::as_str) {
                    Some(t) if !t.trim().is_empty() => {}
                    _ => issues.push(
                        "learning.topic must be a non-empty string (or omit 'learning')"
                            .to_string(),
                    ),
                }
                match map.get("observation").and_then(Value::as_str) {
                    Some(o) if !o.trim().is_empty() => {}
                    _ => issues.push(
                        "learning.observation must be a non-empty string (or omit 'learning')"
                            .to_string(),
                    ),
                }
                if let Some(sources) = map.get("sources") {
                    if !sources.is_null() {
                        match sources.as_array() {
                            Some(arr) if arr.iter().all(Value::is_string) => {}
                            _ => issues.push("learning.sources must be an array of strings".to_string()),
                        }
                    }
                }
            }
        }
    }

    if let Some(raw_rem) = obj_map.get("remember") {
        let rem_items: Vec<&Map<String, Value>> = match raw_rem {
            Value::Object(m) => vec![m],
            Value::Array(arr) if arr.iter().all(Value::is_object) => {
                arr.iter().filter_map(Value::as_object).collect()
            }
            _ => {
                issues.push("remember must be a memory object or array of memory objects".to_string());
                Vec::new()
            }
        };
        for item in rem_items {
            if let Some(mem_id) = item.get("id") {
                match mem_id.as_str() {
                    Some(id) if !id.trim().is_empty() => {
                        if id.trim().starts_with("dream:") {
                            issues.push(
                                "remember.id cannot start with reserved prefix 'dream:'"
                                    .to_string(),
                            );
                        }
                    }
                    _ => issues.push("remember.id must be a non-empty string".to_string()),
                }
            }
            let kind = item.get("kind").and_then(Value::as_str).unwrap_or("detailed");
            if !VALID_REMEMBER_KINDS.contains(kind.trim()) {
                issues.push("remember.kind must be detailed, footnote, or dream".to_string());
            }
            match item.get("summary").and_then(Value::as_str) {
                Some(s) if !s.trim().is_empty() => {}
                _ => issues.push("remember.summary must be a non-empty string".to_string()),
            }
            let has_cues = match item.get("cues") {
                Some(Value::String(s)) => !s.trim().is_empty(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .any(|c| c.as_str().map(|s| !s.trim().is_empty()).unwrap_or(false)),
                _ => false,
            };
            if !has_cues {
                issues.push("remember.cues must include at least one recall cue".to_string());
            }
        }
    }

    let reply = obj_map.get("reply").and_then(Value::as_str);
    if opts.require_reply && reply.map(|r| r.trim().is_empty()).unwrap_or(true) {
        issues.push("incoming event requires a non-empty reply string".to_string());
    }
    if let Some(reply) = reply {
        if opts.check_jargon {
            issues.extend(check_reply_jargon(reply));
        }
        if let Some(payload) = opts.request_payload {
            match check_character_consistency(payload, reply) {
                Some("reactive_anti_concession") => issues.push(
                    "reply concedes under acute pressure (reactive_anti_concession); render the character's raw reflex, refusal, or silence instead"
                        .to_string(),
                ),
                Some("emotion_contradiction") => issues.push(
                    "reply asserts a feeling contradicting the dominant emotion (emotion_contradiction); render what the body actually feels"
                        .to_string(),
                ),
                Some("off_page_matrix") if !opts.check_jargon => issues.push(
                    "reply leaks framework terminology (off_page_matrix)".to_string(),
                ),
                _ => {}
            }
        }
        if let Some(anchor) = opts.identity_anchor {
            if let Some(copied_field) = check_copied_anchor_words(anchor, reply) {
                issues.push(format!(
                    "reply copies 8+ consecutive words from identity_anchor field {copied_field}"
                ));
            }
        }
        if let Some(recent) = opts.recent_replies {
            if let Some(repeated) = check_repeated_reply_phrase(recent, reply, 7) {
                issues.push(format!(
                    "reply repeats phrase {repeated:?} from recent turns; vary your phrasing"
                ));
            }
            if let Some(repeated_opener) = check_repeated_reply_opener(recent, reply) {
                issues.push(format!(
                    "reply repeats opener {repeated_opener:?} from recent turns; vary your opening beat"
                ));
            }
        }
    }

    if let Some(cid) = opts.character_id {
        if !obj_map.contains_key("character_id") {
            obj_map.insert("character_id".to_string(), Value::String(cid.to_string()));
        }
    }

    let decision = if issues.is_empty() { Some(obj) } else { None };
    (decision, think, issues)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base_payload() -> Value {
        json!({
            "event": {"id": "evt_1", "kind": "incoming", "context": "hello"},
            "identity_anchor": {"voice": {"tone": "dry"}},
            "recent": [{"reply": "I went to the well to draw water for the morning"}],
            "behavior_guidance": {
                "identity_first_rule": "stay in character",
                "enforcement_rules": "never break",
                "dynamic_hint": "keep it short"
            },
            "reply_guidance": {"style": "terse"}
        })
    }

    #[test]
    fn compact_request_strips_static_guidance() {
        let req = base_payload();
        let out = compact_request(&req);
        assert!(out.get("reply_guidance").is_none());
        let bg = out.get("behavior_guidance").unwrap();
        assert!(bg.get("identity_first_rule").is_none());
        assert!(bg.get("enforcement_rules").is_none());
        assert_eq!(bg.get("dynamic_hint").unwrap(), "keep it short");
        // original untouched
        assert!(req.get("reply_guidance").is_some());
    }

    #[test]
    fn compact_request_drops_empty_behavior_guidance() {
        let req = json!({"behavior_guidance": {"identity_first_rule": "x", "enforcement_rules": "y", "body_pressure_is_not_an_action_order": "z", "avoid_automatic_echo_or_repetition": "w"}});
        let out = compact_request(&req);
        assert!(out.get("behavior_guidance").is_none());
    }

    #[test]
    fn extract_event_id_and_kind_standard_and_split() {
        let payload = base_payload();
        assert_eq!(extract_event_id(&payload).unwrap(), "evt_1");
        assert_eq!(extract_event_kind(&payload).unwrap(), "incoming");
        let split = json!({"dynamic_turn": {"event": {"id": "evt_2", "kind": "behavior_timer"}}});
        assert_eq!(extract_event_id(&split).unwrap(), "evt_2");
        assert_eq!(extract_event_kind(&split).unwrap(), "behavior_timer");
        assert!(extract_event_id(&json!({})).is_err());
        assert!(extract_event_kind(&json!({})).is_none());
    }

    #[test]
    fn extract_identity_anchor_and_recent() {
        let payload = base_payload();
        assert!(extract_identity_anchor(&payload).is_some());
        let split = json!({
            "static_prefix": {"identity_anchor": {"voice": {"tone": "warm"}}},
            "dynamic_turn": {"recent": [{"reply": "a"}, {"reply": "  "}, {"reply": "b"}]}
        });
        assert_eq!(
            extract_identity_anchor(&split).unwrap()["voice"]["tone"],
            "warm"
        );
        assert_eq!(extract_recent_replies(&split, 6), vec!["a", "b"]);
        assert_eq!(
            extract_recent_replies(&payload, 6),
            vec!["I went to the well to draw water for the morning"]
        );
    }

    #[test]
    fn build_messages_compact_and_split_cache() {
        let payload = base_payload();
        let msgs = build_messages(&payload, true);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "system");
        assert!(msgs[0].content.contains("cognitive decision engine"));
        assert_eq!(msgs[1].role, "user");
        assert!(msgs[1].content.contains("\"event\""));
        assert!(!msgs[1].content.contains("reply_guidance"));

        let split = json!({
            "static_prefix": {"identity_anchor": {"voice": {}}},
            "dynamic_turn": {"event": {"id": "e9"}, "reply_guidance": {"x": 1}}
        });
        let msgs = build_messages(&split, true);
        assert!(msgs[0].content.contains("identity_anchor"));
        assert!(!msgs[1].content.contains("reply_guidance"));

        let msgs_full = build_messages(&payload, false);
        assert!(msgs_full[0].content.contains("host_notes"));
        assert!(msgs_full[1].content.contains("reply_guidance"));
    }

    #[test]
    fn split_think_and_body_variants() {
        let (think, body, issues) =
            split_think_and_body("[THINK] hmm [/THINK] {\"id\": \"x\"}");
        assert_eq!(think.as_deref(), Some("hmm"));
        assert_eq!(body, "{\"id\": \"x\"}");
        assert!(issues.is_empty());

        let (think, _body, issues) = split_think_and_body("[THINK] never closed");
        assert!(think.is_none());
        assert!(issues.iter().any(|i| i.contains("Unclosed")));

        let (think, _body, issues) = split_think_and_body("{\"id\": \"x\"} [THINK] late");
        assert!(think.is_none());
        assert!(issues.iter().any(|i| i.contains("only at the start")));
    }

    #[test]
    fn forbidden_tokens_detected() {
        let issues = check_forbidden_tokens("hello [/INST] world", "output");
        assert_eq!(issues.len(), 1);
        assert!(issues[0].contains("[/INST]"));
        assert!(check_forbidden_tokens("clean text", "output").is_empty());
    }

    #[test]
    fn jargon_leak_detected() {
        let issues =
            check_reply_jargon("my polyvagal state is dysregulated and cortisol is high");
        assert!(issues.iter().any(|i| i.contains("polyvagal")));
        assert!(issues.iter().any(|i| i.contains("cortisol")));
        assert!(check_reply_jargon("I shivered in the cold wind.").is_empty());
    }

    #[test]
    fn repeated_phrase_and_opener_detected() {
        let recent = vec!["I went to the well to draw water".to_string()];
        assert!(
            check_repeated_reply_phrase(&recent, "Then I went to the well to draw water again", 7)
                .is_some()
        );
        assert!(
            check_repeated_reply_phrase(&recent, "Something entirely different happened", 7)
                .is_none()
        );
        let recent2 = vec!["*sighs heavily* I look away now".to_string()];
        assert!(
            check_repeated_reply_opener(&recent2, "*Sighs heavily* I stare at the floor").is_some()
        );
        assert!(check_repeated_reply_opener(&recent2, "*laughs* I nod instead").is_none());
    }

    #[test]
    fn character_consistency_checks() {
        let payload = json!({"body": {"stress": 80}, "emotions": {}});
        assert_eq!(
            check_character_consistency(&payload, "You are right, I was wrong."),
            Some("reactive_anti_concession")
        );
        assert_eq!(
            check_character_consistency(&payload, "I need to think about polyvagal theory"),
            Some("off_page_matrix")
        );
        let calm = json!({"body": {"stress": 10}, "emotions": {"joy": 90}});
        assert_eq!(
            check_character_consistency(&calm, "I am devastated and heartbroken"),
            Some("emotion_contradiction")
        );
        assert!(check_character_consistency(&calm, "What a wonderful surprise!").is_none());
    }

    #[test]
    fn copied_anchor_words_detected() {
        let anchor = json!({"voice": {"style": "always speaks in a low measured monotone without ever raising the pitch of the voice at all ever"}});
        // reply contains the 8-gram "always speaks in a low measured monotone without ever"
        let reply = "You think I would always speaks in a low measured monotone without ever raising? No.";
        assert_eq!(
            check_copied_anchor_words(&anchor, reply),
            Some("voice.style".to_string())
        );
        assert!(check_copied_anchor_words(&anchor, "Short reply.").is_none());
    }

    #[test]
    fn parse_iso_handles_common_forms() {
        assert!(parse_iso("2025-01-02T03:04:05Z").is_some());
        assert!(parse_iso("2025-01-02T03:04:05+00:00").is_some());
        assert!(parse_iso("2025-01-02 03:04:05").is_some());
        assert!(parse_iso("2025-01-02").is_some());
        assert!(parse_iso("not a date").is_none());
    }

    #[test]
    fn parse_decision_valid_minimal() {
        let raw = r#"{"id": "evt_1", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "reply": "Hello there."}"#;
        let (decision, think, issues) = parse_decision(
            raw,
            "evt_1",
            &ParseDecisionOptions {
                require_reply: true,
                require_body_check: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert!(think.is_none());
        let d = decision.unwrap();
        assert_eq!(d["id"], "evt_1");
    }

    #[test]
    fn parse_decision_with_think_and_character_id() {
        let raw = r#"[THINK] consider options [/THINK] {"id": "evt_1", "body_check": {"ate": true, "slept": false, "sensation": "none"}}"#;
        let (decision, think, issues) = parse_decision(
            raw,
            "evt_1",
            &ParseDecisionOptions {
                character_id: Some("golem_1"),
                require_body_check: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(think.as_deref(), Some("consider options"));
        assert_eq!(decision.unwrap()["character_id"], "golem_1");
    }

    #[test]
    fn parse_decision_rejects_id_mismatch_and_unknown_keys() {
        let raw = r#"{"id": "wrong", "bogus_key": 1, "body_check": {"ate": false, "slept": false, "sensation": "none"}}"#;
        let (decision, _think, issues) = parse_decision(raw, "evt_1", &ParseDecisionOptions::new());
        assert!(decision.is_none());
        assert!(issues.iter().any(|i| i.contains("does not match expected")));
        assert!(
            issues
                .iter()
                .any(|i| i.contains("Unexpected decision keys: bogus_key"))
        );
    }

    #[test]
    fn parse_decision_body_check_cross_checks() {
        // slept=true without sleeping activity
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": true, "sensation": "none"}}"#;
        let (_d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(
            issues
                .iter()
                .any(|i| i.contains("slept is true without a sleeping activity"))
        );

        // sensation felt without bodily stimulus
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "felt"}}"#;
        let (_d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.iter().any(|i| i.contains("without a bodily field")));

        // ate=false while food_intake recorded
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "felt"}, "experience": {"stimulus": {"food_intake": 2, "pain": 10}}}"#;
        let (_d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(
            issues
                .iter()
                .any(|i| i.contains("ate is false while food_intake"))
        );
    }

    #[test]
    fn parse_decision_appraisal_and_somatic_validation() {
        let raw = r#"{"id": "e", "appraisal": {"interest": 150, "bad_key": 5}, "experience": {"stimulus": {"somatic_map": {"left_brain": {"ache": 50}, "heart": {"pounding": 999}}}}}"#;
        let (_d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.iter().any(|i| i.contains("Invalid appraisal key: bad_key")));
        assert!(issues.iter().any(|i| i.contains("interest") && i.contains("out of range")));
        assert!(
            issues
                .iter()
                .any(|i| i.contains("Invalid somatic_map region: \"left_brain\""))
        );
        assert!(
            issues
                .iter()
                .any(|i| i.contains("pounding") && i.contains("out of range"))
        );
    }

    #[test]
    fn parse_decision_food_intake_with_activity_start() {
        let raw = r#"{"id": "e", "activity": {"op": "start"}, "experience": {"stimulus": {"food_intake": 1}}}"#;
        let (_d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.iter().any(|i| i.contains(
            "food_intake must not be set when activity.op is 'start'"
        )));
    }

    #[test]
    fn parse_decision_need_deferral_and_remember() {
        let raw = r#"{"id": "e", "need_deferral": [{"need": "hunger", "reason": "too busy"}], "remember": {"id": "dream:x", "kind": "detailed", "summary": "s", "cues": ["c"]}}"#;
        let (_d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.iter().any(|i| i.contains("reserved prefix 'dream:'")));

        let raw_ok = r#"{"id": "e", "need_deferral": {"need": "fatigue", "reason": "exhausted"}, "remember": [{"kind": "footnote", "summary": "met a stranger", "cues": "market"}]}"#;
        let (d, _t, issues) = parse_decision(raw_ok, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert!(d.is_some());

        let raw_bad = r#"{"id": "e", "need_deferral": [{"need": "boredom", "reason": ""}]}"#;
        let (_d, _t, issues) = parse_decision(raw_bad, "e", &ParseDecisionOptions::new());
        assert!(issues.iter().any(|i| i.contains("need_deferral[0].need")));
        assert!(issues.iter().any(|i| i.contains("need_deferral[0].reason")));
    }

    #[test]
    fn parse_decision_plans_timestamp_validation() {
        let payload = json!({"at": "2025-06-01T12:00:00Z"});
        let raw = r#"{"id": "e", "plans": [{"id": "p1", "at": "2025-05-01T00:00:00Z"}, {"id": "idle:x", "at": "2025-07-01T00:00:00Z"}]}"#;
        let (_d, _t, issues) = parse_decision(
            raw,
            "e",
            &ParseDecisionOptions {
                request_payload: Some(&payload),
                ..ParseDecisionOptions::new()
            },
        );
        assert!(
            issues
                .iter()
                .any(|i| i.contains("cannot be earlier than current time"))
        );
        assert!(issues.iter().any(|i| i.contains("not starting with 'idle:'")));
    }

    #[test]
    fn parse_decision_goal_and_motivation_events() {
        let payload = json!({"motivations": {"m1": {"strength": 50}}});
        let raw = r#"{"id": "e",
            "goal_events": {"g1": {"evidence": "saw it", "choice": "pursued"}},
            "motivation_events": {"m1": {"evidence": "felt it", "strength": 80}, "m2": {"evidence": "new", "status": "active"}}}"#;
        let (_d, _t, issues) = parse_decision(
            raw,
            "e",
            &ParseDecisionOptions {
                request_payload: Some(&payload),
                ..ParseDecisionOptions::new()
            },
        );
        // m2 is new and lacks reason -> issue
        assert!(
            issues
                .iter()
                .any(|i| i.contains("m2") && i.contains("requires a non-empty 'reason'"))
        );

        let raw_ok = r#"{"id": "e",
            "goal_events": {"g1": {"evidence": "saw it", "status": "active"}},
            "motivation_events": {"m1": {"evidence": "felt it", "strength": 80}, "m2": {"evidence": "new", "reason": "curiosity", "status": "active"}}}"#;
        let (d, _t, issues) = parse_decision(
            raw_ok,
            "e",
            &ParseDecisionOptions {
                request_payload: Some(&payload),
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert!(d.is_some());
    }

    #[test]
    fn parse_decision_learning_and_fenced_json() {
        let raw = "```json\n{\"id\": \"e\", \"learning\": {\"topic\": \"locks\", \"observation\": \"they click\"}}\n```";
        let (d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(d.unwrap()["learning"]["topic"], "locks");

        let bad = r#"{"id": "e", "learning": {"topic": "", "observation": "x"}}"#;
        let (_d, _t, issues) = parse_decision(bad, "e", &ParseDecisionOptions::new());
        assert!(issues.iter().any(|i| i.contains("learning.topic")));
    }

    #[test]
    fn parse_decision_require_reply_and_jargon() {
        let raw = r#"{"id": "e", "reply": "my cortisol levels spiked"}"#;
        let (_d, _t, issues) = parse_decision(
            raw,
            "e",
            &ParseDecisionOptions {
                require_reply: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.iter().any(|i| i.contains("Jargon leak")));

        let raw = r#"{"id": "e"}"#;
        let (_d, _t, issues) = parse_decision(
            raw,
            "e",
            &ParseDecisionOptions {
                require_reply: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.iter().any(|i| i.contains("requires a non-empty reply")));
    }

    #[test]
    fn parse_decision_repetition_checks_against_recent() {
        let recent = vec!["I went to the well to draw water for the morning".to_string()];
        let raw =
            r#"{"id": "e", "reply": "I went to the well to draw water for the evening"}"#;
        let (_d, _t, issues) = parse_decision(
            raw,
            "e",
            &ParseDecisionOptions {
                recent_replies: Some(&recent),
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.iter().any(|i| i.contains("repeats phrase")));
    }
}
