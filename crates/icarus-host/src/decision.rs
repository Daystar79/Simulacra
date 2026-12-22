//! Prompt assembly, request compaction, and decision JSON parsing for Simulacra.
//!
//! Port of `icarus/decision.py`.

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use lazy_static::lazy_static;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

use crate::contract::{
    is_valid_somatic_location, ALLOWED_DECISION_KEYS, BODY_STIMULUS_FIELDS, PRESENTATION_FIELDS,
    SYSTEM_TERMS, TELEMETRY_BLEED_TERMS, VALID_ACTIVITY_OPS, VALID_APPRAISAL_KEYS,
    VALID_BEHAVIOR_CHOICES, VALID_GOAL_CHOICES, VALID_GOAL_FIELDS, VALID_GOAL_STATUSES,
    VALID_MOTIVATION_FIELDS, VALID_MOTIVATION_STATUSES, VALID_PRESSING_NEEDS, VALID_REMEMBER_KINDS,
};
use crate::slm_client::ChatMessage;

pub const SYSTEM_PROMPT_COMPACT: &str = concat!(
    "You are the Simulacra cognitive decision engine. ",
    "Always obey packet_tiers.must_respect even under context pressure. ",
    "Read identity_anchor, voice_contract, voice_guidance, body, emotions, maintenance_needs, ",
    "pressing_needs, scene_time, decision_residue, reading, reading_shelf, behavior_context, and recent context. ",
    "When pressure has narrowed your thinking, keep choosing without calm concession, stay under the word cap pressure sets, and use at most 2 marked opening lines. ",
    "Never invent physiological numbers or leak engine/hormone jargon. Output a single valid Simulacra resolve() JSON object ",
    "(the host fills \"id\" and \"character_id\") containing: ",
    "required \"body_check\" ({\"ate\": bool, \"slept\": bool, \"sensation\": \"none\"|\"felt\"}); ",
    "\"presentation\" (object with optional one-line \"does\" action, \"emotion\" visible feeling, \"tell\" bodily tell, and \"says\" in-character dialogue that may span paragraphs; the runtime renders the format — never emit marked lines yourself; required for incoming events unless the turn is silent beats only; \"says\" is forbidden on behavior_timer turns); ",
    "and optional \"appraisal\" (0..100 for interest|attraction|disgust|unease|uncertainty), ",
    "\"outcome\", \"experience\", \"activity\" (op: start|complete|extend|interrupt|resume), ",
    "\"behavior\" (choice: select|continue|interrupt|refuse|defer|withdraw|propose|inactive; with select, optional branch and behavior.tool_call {id, arguments} for an advertised world tool), ",
    "optional \"focus\" (one ID from attention.available, the started activity, or null), ",
    "\"need_deferral\" (need: sleep_debt|hunger|fatigue, non-empty reason), ",
    "\"goal_events\" (choice: pursued|passed|prevented; status: active|blocked|abandoned|dormant|completed), ",
    "\"motivation_events\" (status: active|dormant|abandoned), \"plans\", ",
    "\"learning\", \"remember\" (kind: detailed|footnote|dream), \"dialect\", \"dream\", \"notebook\"."
);

pub const SYSTEM_PROMPT_FULL: &str = concat!(
    "You are the Simulacra cognitive decision engine. ",
    "Always obey packet_tiers.must_respect even under context pressure. ",
    "Start from identity_anchor (voice, hard_bans, conversational_stance, cognitive_bias, cognitive_gift) and voice_contract. ",
    "Use body, emotions, tick.psychosomatic_snapshot, maintenance_needs, pressing_needs, body_echo, decision_residue, reading, reading_shelf, and behavior_context as ground truth—never invent bodily numbers. ",
    "Keep host_notes and recalled_memories private unless this character has reason to disclose them. ",
    "Obey voice_guidance (including constrained deliberation caps and non-concession), behavior_guidance, goal_guidance, and reply_guidance. Output a single valid Simulacra resolve() JSON object ",
    "(the host fills \"id\" and \"character_id\") containing: ",
    "required \"body_check\" ({\"ate\": bool, \"slept\": bool, \"sensation\": \"none\"|\"felt\"}); ",
    "\"presentation\" (object with optional one-line \"does\" action, \"emotion\" visible feeling, \"tell\" bodily tell, and \"says\" in-character dialogue that may span paragraphs; the runtime renders the format — never emit marked lines yourself; required for incoming events unless the turn is silent beats only; \"says\" is forbidden on behavior_timer turns); ",
    "and optional \"appraisal\" (0..100 for interest|attraction|disgust|unease|uncertainty), ",
    "\"outcome\", \"experience\", \"activity\" (op: start|complete|extend|interrupt|resume), ",
    "\"behavior\" (choice: select|continue|interrupt|refuse|defer|withdraw|propose|inactive; with select, optional branch and behavior.tool_call {id, arguments} for an advertised world tool), ",
    "optional \"focus\" (one ID from attention.available, the started activity, or null), ",
    "\"need_deferral\" (need: sleep_debt|hunger|fatigue, non-empty reason), ",
    "\"goal_events\" (choice: pursued|passed|prevented; status: active|blocked|abandoned|dormant|completed), ",
    "\"motivation_events\" (status: active|dormant|abandoned), \"plans\", ",
    "\"learning\", \"remember\" (kind: detailed|footnote|dream), \"dialect\", \"dream\", \"notebook\"."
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
/// B7: clinical/telemetry field names that must never reach model-facing text.
/// Their numbers are translated to lived cues instead (see [`lived_body_cues`]).
const CLINICAL_BODY_KEYS: &[&str] = &[
    "cortisol", "hormones", "hormone_targets", "somatic_telemetry", "adrenaline", "dopamine",
    "serotonin", "oxytocin", "vasopressin", "endorphins", "melatonin", "estradiol", "testosterone",
    "arousal", "sexual_arousal", "sexual_drive", "sexual_excitation", "sexual_inhibition",
    "stress", "exertion", "physical_pain", "ocular_fatigue", "headache", "musculoskeletal_soreness",
    "cold_exposure", "heat_exposure", "noise_exposure", "bright_light_exposure",
    "cold_discomfort", "heat_discomfort", "noise_discomfort", "bright_light_discomfort",
    "body_temperature", "emotional_distress", "release_state", "appraisal_effects",
];

/// B7: turn body numbers into lived cue text ("hunger is acute and hard to set
/// aside"), the way the loop's PRESSING_NEED_CUES phrase them. Numbers survive
/// only where a threshold decision needs them (pressing_needs bands).
pub fn lived_body_cues(body: &Value) -> Vec<String> {
    let mut cues: Vec<String> = Vec::new();
    let num = |k: &str| body.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let bands: [(&str, f64, f64, &str, &str); 3] = [
        ("sleep_debt", 24.0, 48.0, "Sleep debt presses on the body; drowsiness rides under every thought.", "Sleep debt is acute; the body demands sleep even if she chooses otherwise."),
        ("hunger", 60.0, 80.0, "Hunger sits in the stomach and colors attention; eating would help.", "Hunger is acute and hard to set aside; the body insists."),
        ("fatigue", 60.0, 80.0, "Fatigue weighs on the limbs and slows deliberate effort.", "Fatigue is acute; effort costs visibly more than it should."),
    ];
    for (key, pressing, acute, mild, severe) in bands {
        let v = num(key);
        if v >= acute {
            cues.push(severe.to_string());
        } else if v >= pressing {
            cues.push(mild.to_string());
        }
    }
    if num("physical_pain") >= 60.0 {
        cues.push("Pain is acute; every movement asks for it.".to_string());
    } else if num("physical_pain") >= 25.0 {
        cues.push("A steady ache sits in the body.".to_string());
    }
    if num("ocular_fatigue") >= 60.0 {
        cues.push("Her eyes are burning and tired.".to_string());
    }
    if let Some(temp) = body.get("body_temperature").and_then(Value::as_f64) {
        if temp >= 60.0 {
            cues.push("She is overheated; sweat and flush.".to_string());
        } else if temp <= 40.0 {
            cues.push("A chill runs through her.".to_string());
        }
    }
    let extra_bands: [(&str, f64, f64, &str, &str); 6] = [
        ("stress", 30.0, 60.0, "Tension sits in the jaw and shoulders; her nerves are pulled taut.", "Stress runs hot and tight through her chest and breath; poise costs effort."),
        ("arousal", 30.0, 60.0, "Her pulse sits higher than usual; attention sharpens.", "Arousal surges through her; her pulse pounds and thoughts narrow."),
        ("exertion", 30.0, 60.0, "Recent effort lingers in her breath and muscles.", "Exertion sits heavy in her chest; her muscles burn and shake."),
        ("headache", 25.0, 60.0, "A dull pressure presses behind her eyes and temples.", "Her head throbs sharply; light and noise dig in."),
        ("musculoskeletal_soreness", 25.0, 60.0, "A low soreness lingers in her joints and muscles.", "Every joint and muscle aches deeply when she moves."),
        ("emotional_distress", 30.0, 60.0, "A raw weight sits behind her ribs.", "Distress overwhelms her throat and chest; holding steady is hard."),
    ];
    for (key, mild_at, severe_at, mild, severe) in extra_bands {
        let v = num(key);
        if v >= severe_at {
            cues.push(severe.to_string());
        } else if v >= mild_at {
            cues.push(mild.to_string());
        }
    }
    cues
}

/// B7: strip clinical numeric fields from a body-ish object and attach the
/// lived cues. Non-clinical fields (activity, etc.) pass through.
fn translate_body(obj: &mut Map<String, Value>) {
    // cues from the whole body object, then drop the clinical fields
    let whole = Value::Object(obj.clone());
    let mut cues = lived_body_cues(&whole);
    for key in CLINICAL_BODY_KEYS {
        obj.remove(*key);
    }
    // nested clinical containers: merge their cues up, drop the container keys
    for key in ["autonomic_state", "endocrine_state", "hormones", "somatic_telemetry", "release_state"] {
        if let Some(sub) = obj.remove(key) {
            if let Some(sub_obj) = sub.as_object() {
                cues.extend(lived_body_cues(&Value::Object(sub_obj.clone())));
            }
        }
    }
    cues.dedup();
    if !cues.is_empty() {
        obj.insert("lived_cues".to_string(), json!(cues));
    }
}

/// B7/Step 4: compact a model-facing packet without thinning the character's
/// life. Standing `behavior_guidance` boilerplate is stripped; `goal_guidance`,
/// full `recalled_memories`, `pressing_needs`, `relational_vectors`, and
/// `current_cues` survive alongside `packet_tiers`; clinical telemetry becomes
/// lived cues so no body channel is silently deleted.
pub fn compact_request(req: &Value) -> Value {
    let mut out = req.clone();
    if let Some(obj) = out.as_object_mut() {
        // moment-triggered reply_guidance (stance, continuity, tuck-in) stays
        if let Some(rg) = obj.get_mut("reply_guidance").and_then(Value::as_object_mut) {
            if rg.is_empty() {
                obj.remove("reply_guidance");
            }
        }
        if let Some(bg) = obj.get_mut("behavior_guidance").and_then(Value::as_object_mut) {
            for key in STATIC_GUIDANCE_KEYS {
                bg.remove(*key);
            }
            if bg.is_empty() {
                obj.remove("behavior_guidance");
            }
        }
        // clinical telemetry -> lived cues, at every body-ish level
        if let Some(body) = obj.get_mut("body").and_then(Value::as_object_mut) {
            translate_body(body);
        }
        // rename the clinical container key itself, then translate its contents
        if let Some(tick) = obj.get_mut("tick").and_then(Value::as_object_mut) {
            if let Some(snap) = tick.remove("psychosomatic_snapshot") {
                let mut snap = snap;
                if let Some(o) = snap.as_object_mut() {
                    translate_body(o);
                }
                tick.insert("body_snapshot".to_string(), snap);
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
    if let Some(dyn_event) = payload.get("dynamic_turn").and_then(Value::as_object).and_then(|d| d.get("event")) {
        if let Some(kind) = dyn_event.get("kind").and_then(Value::as_str) {
            return Some(kind.to_string());
        }
        if let Some(kind) = simulacra_loop::projection::plain::event_kind_of(dyn_event) {
            return Some(kind);
        }
    }
    payload
        .get("event")
        .and_then(Value::as_object)
        .and_then(|e| e.get("kind"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            payload
                .get("event")
                .and_then(simulacra_loop::projection::plain::event_kind_of)
        })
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

/// Python-style round-half-to-even for a float, used when coercing numeric
/// fields the SLM supplied as floats or strings.
fn round_half_even(x: f64) -> i64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 && (r as i64) % 2 != 0 {
        (r - x.signum()) as i64
    } else {
        r as i64
    }
}

/// Diagnostics allow one leading block only.
pub fn split_think_and_body(raw_text: &str) -> (Option<String>, String, Vec<String>) {
    split_think_and_body_mode(raw_text, false, &mut Vec::new())
}

/// Separate complete private blocks wherever the model placed them.
pub fn split_think_and_body_repair(raw_text: &str) -> (Option<String>, String, Vec<String>) {
    split_think_and_body_mode(raw_text, true, &mut Vec::new())
}

fn split_think_and_body_mode(
    raw_text: &str,
    repair: bool,
    repairs: &mut Vec<String>,
) -> (Option<String>, String, Vec<String>) {
    match simulacra_loop::decision_packet::split_packet(raw_text) {
        Err(e) => (None, String::new(), vec![e.to_string()]),
        Ok(packet) if packet.misplaced && !repair => (
            None,
            packet.body,
            vec!["[THINK] tag must appear only at the start of the turn".to_string()],
        ),
        Ok(packet) => {
            if packet.misplaced {
                repairs.push("stripped misplaced [THINK] blocks".to_string());
            }
            (packet.think, packet.body, Vec::new())
        }
    }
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
#[derive(Default, Clone)]
pub struct ParseDecisionOptions<'a> {
    pub character_id: Option<&'a str>,
    pub identity_anchor: Option<&'a Value>,
    pub recent_replies: Option<&'a [String]>,
    pub request_payload: Option<&'a Value>,
    /// Incoming turns must carry a response: a `presentation` (beats are
    /// enough — silence is allowed) or a non-empty legacy `reply`.
    pub require_response: bool,
    pub require_body_check: bool,
    pub check_jargon: bool,
    /// B6: turn type from the packet; when set, keys outside that turn's
    /// schema are rejected instead of silently accepted.
    pub turn: Option<crate::contract::TurnType>,
    /// Diagnostics (validate-decision) set this: a wrong id is an issue,
    /// not a repair. Live turns leave it off — the host fills ids.
    pub strict_ids: bool,
    /// Live parsing sets this (via [`parse_decision_with_repairs`]): structure
    /// the model got wrong is repaired deterministically (stray [THINK]
    /// tags stripped, unknown keys dropped, known aliases mapped) instead of
    /// rejecting the turn. Semantics are still validated strictly after
    /// repair; diagnostics (`parse_decision`) leave this off and stay strict.
    pub repair: bool,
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
    let mut repairs = Vec::new();
    let (d, t, i) = parse_decision_inner(raw_text, expected_event_id, opts, &mut repairs);
    let _ = repairs;
    (d, t, i)
}

/// B6: like [`parse_decision`], but also records deterministic repairs
/// (host-filled IDs, misplaced stimulus fields, dropped legacy reply) and
/// enforces the turn-scoped schema when `opts.turn` is set.
pub fn parse_decision_with_repairs(
    raw_text: &str,
    expected_event_id: &str,
    opts: &ParseDecisionOptions,
) -> (Option<Value>, Option<String>, Vec<String>, Vec<String>) {
    let mut repairs = Vec::new();
    let opts = ParseDecisionOptions { repair: true, ..opts.clone() };
    let (d, t, i) = parse_decision_inner(raw_text, expected_event_id, &opts, &mut repairs);
    (d, t, i, repairs)
}

fn parse_decision_inner(
    raw_text: &str,
    expected_event_id: &str,
    opts: &ParseDecisionOptions,
    repairs: &mut Vec<String>,
) -> (Option<Value>, Option<String>, Vec<String>) {
    // Shared decision parsing runs first, before any host-specific
    // validation: private-block separation, syntax repair, duplicate-key and
    // non-finite-number rejection, and legacy-shape normalization all live in
    // `simulacra_loop::decision_packet::parse_decision_packet` so the CLI and
    // host paths cannot diverge.
    let parsed = match simulacra_loop::decision_packet::parse_decision_packet(raw_text) {
        Ok(p) => p,
        Err(e) => {
            return (None, None, vec![e.to_string()]);
        }
    };
    let think = parsed.think;
    repairs.extend(parsed.repairs.iter().map(|r| r.to_string()));
    let body = serde_json::to_string(&parsed.decision).unwrap_or_default();
    let mut issues: Vec<String> = Vec::new();
    // The delimiters themselves are control tokens. Check both separated
    // channels so accepting a balanced block cannot hide any other tokens.
    issues.extend(check_forbidden_tokens(&body, "output"));
    if let Some(note) = &think {
        issues.extend(check_forbidden_tokens(note, "output"));
    }

    let mut obj = parsed.decision;
    let obj_map = obj.as_object_mut().unwrap();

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

    // Distinguish an omitted ID from a supplied conflict before any
    // normalization or filtering. An omitted id is host-filled from the
    // verified pending-event context; a supplied foreign id fails closed in
    // every mode — never repaired, reassigned or retried — so the pending
    // turn stays intact. Diagnostics (strict_ids) also reject an omission.
    match obj_map.get("id").and_then(Value::as_str) {
        Some(id) if id == expected_event_id => {}
        Some(other) => {
            issues.push(format!(
                "Decision id {other:?} does not match expected {expected_event_id:?}"
            ));
        }
        None => {
            if opts.strict_ids {
                issues.push(format!("Decision id is missing; expected {expected_event_id:?}"));
            } else {
                repairs.push("id".to_string());
                obj_map.insert("id".to_string(), Value::String(expected_event_id.to_string()));
            }
        }
    }

    let is_behavior_timer = opts
        .request_payload
        .map(|p| {
            [p.get("event").cloned(), p.pointer("/dynamic_turn/event").cloned()]
                .into_iter()
                .flatten()
                .any(|e| simulacra_loop::projection::plain::is_behavior_timer_event(&e))
        })
        .unwrap_or(false);

    // Behavior-timer silence is respected before any turn-scoped filtering can
    // drop the speech-bearing field: any speech on a behavior_timer turn is a
    // rejection, whether it arrived as a legacy reply or presentation.says.
    if is_behavior_timer {
        let reply_speech = obj_map
            .get("reply")
            .and_then(Value::as_str)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let says_speech = obj_map
            .get("presentation")
            .and_then(|p| p.get("says"))
            .and_then(Value::as_str)
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if reply_speech || says_speech {
            issues.push("behavior_timer turns must not speak: omit reply and presentation.says".to_string());
        }
    }

    // Complementary speech: a legacy top-level `reply` alongside presentation
    // beats becomes `presentation.says` (the shared parser already moved it
    // when a presentation object existed, and rejects a reply that competes
    // with an existing `says` — competing speech goes back for correction,
    // it is never dropped). Here only a standalone reply remains.
    if opts.repair {
        if let Some(legacy_reply) = obj_map.get("reply").cloned() {
            if legacy_reply.as_str().is_some() {
                if !is_behavior_timer {
                    let pres = obj_map.entry("presentation".to_string()).or_insert_with(|| Value::Object(Map::new()));
                    if let Some(pmap) = pres.as_object_mut() {
                        if pmap.get("says").and_then(Value::as_str).is_none() {
                            pmap.insert("says".to_string(), legacy_reply);
                            obj_map.remove("reply");
                            repairs.push("converted legacy reply to presentation.says".to_string());
                        }
                    }
                }
            }
        }
    }

    let mut unknown: Vec<String> = obj_map
        .keys()
        .filter(|k| !ALLOWED_DECISION_KEYS.contains(k.as_str()) && !BODY_STIMULUS_FIELDS.contains(k.as_str()))
        .cloned()
        .collect();
    if let Some(turn) = opts.turn {
        let allowed: std::collections::HashSet<&str> = crate::contract::COMMON_TURN_KEYS
            .iter()
            .copied()
            .chain(crate::contract::allowed_keys_for(turn).iter().copied())
            .collect();
        unknown.extend(
            obj_map
                .keys()
                .filter(|k| ALLOWED_DECISION_KEYS.contains(k.as_str()) && !allowed.contains(k.as_str()))
                .cloned(),
        );
    }
    if !unknown.is_empty() {
        unknown.sort();
        unknown.dedup();
        if opts.repair {
            // Paperwork, not meaning: drop keys the contract doesn't know and
            // record the repair instead of rejecting the whole turn.
            for k in &unknown {
                obj_map.remove(k);
            }
            repairs.push(format!("dropped unknown decision keys: {}", unknown.join(", ")));
        } else {
            issues.push(format!("Unexpected decision keys: {}", unknown.join(", ")));
        }
    }

    // Misplaced stimulus fields were already relocated into
    // experience.stimulus by the shared parser (gated on the explicit
    // body_check report), so only genuinely unknown keys remain here.

    for text_key in ["action", "outcome", "reply"] {
        if let Some(v) = obj_map.get(text_key) {
            if !v.is_string() {
                issues.push(format!("{text_key} must be a string"));
            }
        }
    }

    // presentation: structured beats + speech; the loop renders it. Never
    // together with a legacy reply.
    if let Some(presentation) = obj_map.get_mut("presentation") {
        match presentation.as_object_mut() {
            None => issues.push("presentation must be an object".to_string()),
            Some(map) => {
                // Convert legacy `feels` into `emotion` only when `emotion` is absent.
                // Never invent `tell` text from legacy `feels` when `emotion` is already set.
                if opts.repair && map.contains_key("feels") {
                    let feels_val = map.remove("feels").unwrap();
                    if let Value::String(s) = &feels_val {
                        if !s.is_empty() {
                            if map.get("emotion").map(Value::is_null).unwrap_or(true) {
                                map.insert("emotion".to_string(), feels_val);
                                repairs.push("converted legacy presentation.feels to presentation.emotion".to_string());
                            } else {
                                repairs.push("dropped legacy presentation.feels (emotion already present; never invent tell)".to_string());
                            }
                        }
                    }
                }
                let bad: Vec<String> = map.keys().filter(|k| !PRESENTATION_FIELDS.contains(&k.as_str())).cloned().collect();
                if !bad.is_empty() {
                    if opts.repair {
                        for k in &bad {
                            map.remove(k);
                        }
                        repairs.push(format!("dropped unknown presentation keys: {}", bad.join(", ")));
                    } else {
                        issues.push(format!(
                            "presentation accepts only {} (got {})",
                            PRESENTATION_FIELDS.join(", "),
                            map.keys().cloned().collect::<Vec<_>>().join(", ")
                        ));
                    }
                }
                for key in ["does", "emotion", "tell"] {
                    match map.get(key).cloned() {
                        None | Some(Value::Null) => {}
                        Some(Value::String(s)) => {
                            if s.contains('\n') || s.contains('\r') {
                                if opts.repair {
                                    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
                                    map.insert(key.to_string(), Value::String(collapsed));
                                    repairs.push(format!("collapsed newlines in presentation.{key}"));
                                } else {
                                    issues.push(format!(
                                        "presentation.{key} must be one line; the runtime owns line breaks"
                                    ));
                                }
                            }
                        }
                        Some(_) => issues.push(format!("presentation.{key} must be text")),
                    }
                }
                match map.get("says") {
                    None | Some(Value::Null) => {}
                    Some(Value::String(_)) => {
                        if is_behavior_timer {
                            issues.push(
                                "behavior_timer turns must not speak: omit presentation.says"
                                    .to_string(),
                            );
                        }
                    }
                    Some(_) => issues.push("presentation.says must be text".to_string()),
                }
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

    let activity_op = obj_map
        .get("activity")
        .and_then(|a| a.get("op"))
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(activity) = obj_map.get_mut("activity") {
        if !activity.is_object() {
            issues.push("activity must be an object".to_string());
        } else if let Some(act_map) = activity.as_object_mut() {
            if let Some(op) = act_map.get("op").and_then(Value::as_str) {
                if !VALID_ACTIVITY_OPS.contains(op) {
                    issues.push(format!("Invalid activity.op: {op:?}"));
                } else if opts.repair && op == "start" {
                    let missing_id = act_map
                        .get("id")
                        .and_then(Value::as_str)
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true);
                    if missing_id {
                        act_map.insert("id".to_string(), Value::String(format!("act:{expected_event_id}")));
                        repairs.push("host-filled activity.id".to_string());
                    }
                }
            } else {
                issues.push(format!("Invalid activity.op: {:?}", act_map.get("op")));
            }
        }
    }
    let activity = obj_map.get("activity").cloned();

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
                        if let Some(senses) = stim.get("senses") {
                            if !senses.is_null() {
                                match senses.as_object() {
                                    None => {
                                        issues.push("experience.stimulus.senses must be an object".to_string())
                                    }
                                    Some(sm) => {
                                        const KNOWN_SENSES: &[&str] =
                                            &["sight", "hearing", "smell", "taste", "touch"];
                                        for (sense, obs) in sm {
                                            if !KNOWN_SENSES.contains(&sense.as_str()) {
                                                issues.push(format!(
                                                    "Invalid senses key: {sense:?} (must be one of {})",
                                                    KNOWN_SENSES.join(", ")
                                                ));
                                                continue;
                                            }
                                            match obs.as_object() {
                                                None => issues.push(format!(
                                                    "senses.{sense} must be an observation object"
                                                )),
                                                Some(o) => {
                                                    if let Some(intensity) = o.get("intensity") {
                                                        match intensity.as_i64() {
                                                            Some(n) if (0..=100).contains(&n) => {}
                                                            _ => issues.push(format!(
                                                                "senses.{sense}.intensity must be an integer 0..100"
                                                            )),
                                                        }
                                                    }
                                                    if sense == "touch" {
                                                        if let Some(region) = o.get("region") {
                                                            match region.as_str() {
                                                                Some(r)
                                                                    if is_valid_somatic_location(r) => {}
                                                                _ => issues.push(format!(
                                                                    "senses.touch.region must name a known body region"
                                                                )),
                                                            }
                                                        }
                                                        if let Some(contact) = o.get("contact") {
                                                            match contact.as_str() {
                                                                Some(c)
                                                                    if ["person", "object", "unspecified"]
                                                                        .contains(&c) => {}
                                                                _ => issues.push(format!(
                                                                    "senses.touch.contact must be person, object, or unspecified"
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
                                    == "sleeping"
                                    || p.pointer("/activity/state")
                                        .and_then(Value::as_str)
                                        == Some("sleeping")
                                    || p.pointer("/dynamic_turn/activity/state")
                                        .and_then(Value::as_str)
                                        == Some("sleeping")
                            })
                            .unwrap_or(false);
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
    const NEED_NAME_ALIASES: &[(&str, &str)] = &[
        ("sleep", "sleep_debt"),
        ("sleepy", "sleep_debt"),
        ("tired", "fatigue"),
        ("exhausted", "fatigue"),
        ("weary", "fatigue"),
        ("hungry", "hunger"),
        ("starving", "hunger"),
    ];
    if let Some(need_def) = obj_map.get_mut("need_deferral") {
        let mut def_items: Vec<&mut Map<String, Value>> = match need_def {
            Value::Object(m) => vec![m],
            Value::Array(arr) if arr.iter().all(Value::is_object) => {
                arr.iter_mut().filter_map(Value::as_object_mut).collect()
            }
            _ => {
                issues.push("need_deferral must be an object or array of objects".to_string());
                Vec::new()
            }
        };
        for (idx, item) in def_items.iter_mut().enumerate() {
            if opts.repair {
                // map a supplied need-name alias onto the contract name
                if let Some(n) = item.get("need").and_then(Value::as_str).map(str::to_string) {
                    if !VALID_PRESSING_NEEDS.contains(&n.as_str()) {
                        if let Some((_, canon)) = NEED_NAME_ALIASES.iter().find(|(a, _)| *a == n.to_lowercase()) {
                            item.insert("need".to_string(), Value::String(canon.to_string()));
                            repairs.push(format!("need_deferral[{idx}]: mapped alias need {n} -> {canon}"));
                        }
                    }
                }
                if let Some(r) = item.get("why").cloned() {
                    if !item.contains_key("reason") {
                        item.insert("reason".to_string(), r);
                        repairs.push(format!("need_deferral[{idx}]: mapped alias why -> reason"));
                    }
                }
                item.remove("why");
                for k in ["note", "notes", "comment", "comments"].iter() {
                    if item.contains_key(*k) && !item.contains_key("reason") {
                        let v = item.remove(*k).unwrap();
                        item.insert("reason".to_string(), v);
                        repairs.push(format!("need_deferral[{idx}]: mapped alias {k} -> reason"));
                    } else {
                        item.remove(*k);
                    }
                }
            }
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

    /// Known-alias tables: keys the SLM commonly invents mapped onto
    /// contract fields. Only values the model actually supplied are mapped;
    /// nothing is invented.
    const MOTIVATION_KEY_ALIASES: &[(&str, &str)] = &[
        ("why", "reason"),
        ("cause", "reason"),
        ("note", "evidence"),
        ("notes", "evidence"),
        ("grounding", "evidence"),
        ("level", "strength"),
        ("intensity", "strength"),
        ("value", "strength"),
        ("state", "status"),
        ("phase", "status"),
    ];
    const GOAL_KEY_ALIASES: &[(&str, &str)] = &[
        ("note", "evidence"),
        ("notes", "evidence"),
        ("grounding", "evidence"),
        ("target", "objective"),
        ("state", "status"),
        ("why", "motivation"),
    ];

    /// Deterministic structural repair of one event entry (repair mode only):
    /// map known aliases onto contract fields, drop unknown keys, and coerce a
    /// supplied `strength` to an integer 0..=100. Returns repair notes.
    fn repair_event_entry(
        change_map: &mut Map<String, Value>,
        valid_keys: &HashSet<&str>,
        aliases: &[(&str, &str)],
        label: &str,
    ) -> Vec<String> {
        let mut notes = Vec::new();
        let keys: Vec<String> = change_map.keys().cloned().collect();
        for k in keys {
            if valid_keys.contains(k.as_str()) {
                continue;
            }
            match aliases.iter().find(|(a, _)| *a == k) {
                Some((_, canon)) if !change_map.contains_key(*canon) => {
                    if let Some(v) = change_map.remove(&k) {
                        change_map.insert(canon.to_string(), v);
                        notes.push(format!("{label}: mapped alias {k} -> {canon}"));
                    }
                }
                _ => {
                    change_map.remove(&k);
                    notes.push(format!("{label}: dropped unknown key {k}"));
                }
            }
        }
        if let Some(v) = change_map.get("strength").cloned() {
            let coerced: Option<i64> = match &v {
                Value::Number(n) => n
                    .as_i64()
                    .or_else(|| n.as_f64().map(|f| round_half_even(f).clamp(0, 100))),
                Value::String(s) => s.trim().parse::<f64>().ok().map(|f| round_half_even(f).clamp(0, 100)),
                _ => None,
            };
            if let Some(n) = coerced {
                if change_map.get("strength") != Some(&Value::from(n)) {
                    change_map.insert("strength".to_string(), Value::from(n));
                    notes.push(format!("{label}: coerced strength to integer {n}"));
                }
            }
        }
        notes
    }

    if let Some(goal_events) = obj_map.get_mut("goal_events") {
        match goal_events.as_object_mut() {
            None => issues.push("goal_events must be an object keyed by goal ID".to_string()),
            Some(events) => {
                let valid_goal_keys: HashSet<&str> = VALID_GOAL_FIELDS
                    .iter()
                    .copied()
                    .chain(["evidence", "choice"])
                    .collect();
                for (gid, change) in events.iter_mut() {
                    let Some(change_map) = change.as_object_mut() else {
                        issues.push(
                            "each goal_events entry must map a non-empty goal ID to an object"
                                .to_string(),
                        );
                        continue;
                    };
                    if opts.repair {
                        let notes = repair_event_entry(change_map, &valid_goal_keys, GOAL_KEY_ALIASES, &format!("goal_events.{gid}"));
                        repairs.extend(notes);
                    }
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

    if let Some(motivation_events) = obj_map.get_mut("motivation_events") {
        match motivation_events.as_object_mut() {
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
                for (mid, change) in events.iter_mut() {
                    let Some(change_map) = change.as_object_mut() else {
                        issues.push(
                            "each motivation_events entry must map a non-empty ID to an object"
                                .to_string(),
                        );
                        continue;
                    };
                    if opts.repair {
                        let notes = repair_event_entry(change_map, &valid_mot_keys, MOTIVATION_KEY_ALIASES, &format!("motivation_events.{mid}"));
                        repairs.extend(notes);
                    }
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

    const REMEMBER_KEY_ALIASES: &[(&str, &str)] = &[
        ("text", "summary"),
        ("content", "summary"),
        ("note", "summary"),
        ("memory", "summary"),
        ("cue", "cues"),
        ("tag", "cues"),
        ("tags", "cues"),
        ("keywords", "cues"),
        ("type", "kind"),
        ("memory_id", "id"),
        ("why", "reason"),
    ];
    if let Some(raw_rem) = obj_map.get_mut("remember") {
        let rem_items: Vec<&mut Map<String, Value>> = match raw_rem {
            Value::Object(m) => vec![m],
            Value::Array(arr) if arr.iter().all(Value::is_object) => {
                arr.iter_mut().filter_map(Value::as_object_mut).collect()
            }
            _ => {
                issues.push("remember must be a memory object or array of memory objects".to_string());
                Vec::new()
            }
        };
        for item in rem_items {
            if opts.repair {
                let valid: HashSet<&str> = [
                    "id", "kind", "summary", "reason", "cues", "at",
                    "emotional_intensity", "physical_intensity", "remember_by_choice",
                ]
                .iter().copied().collect();
                let notes = repair_event_entry(item, &valid, REMEMBER_KEY_ALIASES, "remember");
                repairs.extend(notes);
            }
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

    // Voice/jargon/repetition checks read the text the character will actually
    // be shown: the rendered presentation (via the loop's own renderer), or a
    // legacy reply for compatibility.
    let spoken: Option<String> = if let Some(p) = obj_map.get("presentation") {
        simulacra_loop::lifecycle::render_presentation(p)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| obj_map.get("reply").and_then(Value::as_str).map(|s| s.to_string()))
    } else {
        obj_map.get("reply").and_then(Value::as_str).map(|s| s.to_string())
    };
    let reply = obj_map.get("reply").and_then(Value::as_str);
    let has_presentation = obj_map
        .get("presentation")
        .and_then(Value::as_object)
        .map(|m| !m.is_empty())
        .unwrap_or(false);
    if opts.require_response && !has_presentation && reply.map(|r| r.trim().is_empty()).unwrap_or(true) {
        issues.push(
            "incoming event requires a presentation (silent beats are allowed) or a non-empty reply string"
                .to_string(),
        );
    }
    if is_behavior_timer && reply.map(|r| !r.trim().is_empty()).unwrap_or(false) {
        issues.push("behavior_timer turns must not include a reply; use behavior contact".to_string());
    }
    if let Some(reply) = spoken.as_deref() {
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

    // Same omitted-vs-conflict rule as the event id: an omitted
    // character_id is host-filled from the bound character (verified
    // context); a supplied foreign character_id fails closed in every mode.
    if let Some(cid) = opts.character_id {
        match obj_map.get("character_id").and_then(Value::as_str) {
            Some(s) if s == cid => {}
            Some(supplied) => {
                issues.push(format!(
                    "Decision character_id {supplied:?} does not match expected {cid:?}"
                ));
            }
            None => {
                obj_map.insert("character_id".to_string(), Value::String(cid.to_string()));
                repairs.push("character_id".to_string());
            }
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
        // B7: moment-triggered reply_guidance survives compact mode.
        let rg = out.get("reply_guidance").unwrap();
        assert_eq!(rg.get("style").unwrap(), "terse");
        // standing goal guidance moves to the cached core.
        assert!(out.get("goal_guidance").is_none());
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
        // B7: moment-triggered reply_guidance survives compact mode.
        assert!(msgs[1].content.contains("reply_guidance"));

        let split = json!({
            "static_prefix": {"identity_anchor": {"voice": {}}},
            "dynamic_turn": {"event": {"id": "e9"}, "reply_guidance": {"x": 1}}
        });
        let msgs = build_messages(&split, true);
        assert!(msgs[0].content.contains("identity_anchor"));
        assert!(msgs[1].content.contains("reply_guidance"));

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
    fn private_blocks_never_become_decision_fields() {
        let raw = r#"[Think]{"action":"wrong"}[/Think]{"id":"e",<think>note</think>
            "body_check":{"ate":false,"slept":false,"sensation":"none"},
            "reply":"Hi[THINK]private[/THINK]!"}[think]late[/think]"#;
        let (decision, think, issues, repairs) =
            parse_decision_with_repairs(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "{issues:?}");
        let d = decision.unwrap();
        assert_eq!(d["presentation"]["says"], "Hi!");
        assert!(d.get("action").is_none());
        assert_eq!(think.unwrap(), "{\"action\":\"wrong\"}\nnote\nprivate\nlate");
        assert!(repairs.iter().any(|r| r.contains("misplaced")));
        assert!(!d.to_string().contains("private"));
    }

    #[test]
    fn ambiguous_private_blocks_reject_even_if_they_contain_valid_json() {
        for raw in [
            r#"[Think]{"id":"e"}"#,
            r#"{"id":"e"}[/Think]"#,
            r#"[think]{"id":"e"}</think>"#,
            r#"[think][think]{"id":"e"}[/think][/think]"#,
            r#"{"id":"e","n":1[think]x[/think]2}"#,
        ] {
            let (d, _, issues, _) =
                parse_decision_with_repairs(raw, "e", &ParseDecisionOptions::new());
            assert!(d.is_none() && !issues.is_empty(), "{raw}");
        }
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
                require_response: true,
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
    fn parse_decision_repairs_id_and_drops_unknown_keys() {
        // A supplied foreign id fails closed in every mode — never repaired,
        // reassigned or retried. An omitted id is host-filled from the
        // verified pending-event context. Unknown keys are paperwork:
        // dropped with a recorded repair in live mode, still a hard issue in
        // diagnostics mode (parse_decision).
        let raw = r#"{"id": "wrong", "bogus_key": 1, "body_check": {"ate": false, "slept": false, "sensation": "none"}}"#;
        let (decision, _think, issues, _repairs) = parse_decision_with_repairs(raw, "evt_1", &ParseDecisionOptions::new());
        assert!(decision.is_none(), "a supplied conflicting id is never repaired");
        assert!(issues.iter().any(|i| i.contains("does not match expected")), "issues: {issues:?}");
        let (decision, _t, issues) = parse_decision(raw, "evt_1", &ParseDecisionOptions::new());
        assert!(decision.is_none(), "diagnostics stay strict");
        assert!(issues.iter().any(|i| i.contains("does not match expected")));
        assert!(issues.iter().any(|i| i.contains("Unexpected decision keys: bogus_key")));
        // Omitted id: host-filled, unknown key dropped with a recorded repair.
        let raw = r#"{"bogus_key": 1, "body_check": {"ate": false, "slept": false, "sensation": "none"}}"#;
        let (decision, _t, issues, repairs) = parse_decision_with_repairs(raw, "evt_1", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "issues: {issues:?}");
        let d = decision.unwrap();
        assert_eq!(d["id"], "evt_1", "omitted id filled from verified context");
        assert!(d.get("bogus_key").is_none(), "unknown key was dropped");
        assert!(repairs.iter().any(|r| r == "id"), "id repair recorded: {repairs:?}");
        assert!(repairs.iter().any(|r| r.contains("dropped unknown decision keys: bogus_key")), "repair recorded: {repairs:?}");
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
    fn parse_decision_repairs_misplaced_think_and_motivation_structure() {
        // Misplaced [THINK] mid-turn: stripped with a repair, turn survives.
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}} [THINK] oops late [/THINK]"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert!(d.is_some(), "misplaced [THINK] no longer rejects the turn");
        assert!(repairs.iter().any(|r| r.contains("stripped misplaced [THINK]")), "repairs: {repairs:?}");
        // Shared parsing strips a closed misplaced block in diagnostics mode too;
        // only unbalanced blocks reject (see decision_recovery_cases).
        let (_d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "closed misplaced block is stripped, not flagged: {issues:?}");
    }

    #[test]
    fn parse_decision_repairs_need_deferral_aliases() {
        // Live failure shape: need named "sleep" instead of sleep_debt,
        // reason under "why". Both repairable from supplied values.
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"},
            "need_deferral": [{"need": "sleep", "why": "long day"}],
            "presentation": {"does": "rubs her eyes"}}"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "issues: {issues:?}");
        let nd = d.unwrap()["need_deferral"][0].clone();
        assert_eq!(nd["need"], json!("sleep_debt"));
        assert_eq!(nd["reason"], json!("long day"));
        assert!(repairs.iter().any(|r| r.contains("mapped alias need sleep -> sleep_debt")), "repairs: {repairs:?}");
        // unmappable need name stays a specific issue (meaning, not paperwork)
        let raw2 = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"},
            "need_deferral": [{"need": "boredom", "reason": "nothing to do"}],
            "presentation": {"does": "sighs"}}"#;
        let (d, _t, issues, _r) = parse_decision_with_repairs(raw2, "e", &ParseDecisionOptions::new());
        assert!(d.is_none());
        assert!(issues.iter().any(|i| i.contains("need_deferral[0].need must be one of")), "issues: {issues:?}");
    }

    #[test]
    fn parse_decision_repairs_remember_entries_and_late_think() {
        // The live failure shape: misplaced [THINK] plus a remember entry whose
        // summary arrived under an alias key. Both are paperwork -> repaired.
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"},
            "remember": [{"memory_id": "m1", "type": "footnote", "text": "met a stranger at the market", "tags": ["market"], "extra": 1}]}
            [THINK] late stray [/THINK]"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "issues: {issues:?}");
        let rem = d.unwrap()["remember"][0].clone();
        assert_eq!(rem["id"], json!("m1"));
        assert_eq!(rem["kind"], json!("footnote"));
        assert_eq!(rem["summary"], json!("met a stranger at the market"), "alias text -> summary");
        assert_eq!(rem["cues"], json!(["market"]), "alias tags -> cues");
        assert!(rem.get("extra").is_none(), "unknown key dropped");
        assert!(repairs.iter().any(|r| r.contains("stripped misplaced [THINK]")), "repairs: {repairs:?}");
        assert!(repairs.iter().any(|r| r.contains("mapped alias text -> summary")), "repairs: {repairs:?}");

        // summary genuinely absent: specific issue, never invented
        let raw2 = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"},
            "remember": [{"id": "m1", "cues": ["market"]}]}"#;
        let (d, _t, issues, _r) = parse_decision_with_repairs(raw2, "e", &ParseDecisionOptions::new());
        assert!(d.is_none());
        assert!(issues.iter().any(|i| i.contains("remember.summary must be a non-empty string")), "issues: {issues:?}");
    }

    #[test]
    fn parse_decision_repairs_motivation_event_entries() {
        let payload = json!({"motivations": {"belonging": {"strength": 50}}});
        // unknown keys dropped, aliases mapped, strength coerced — turn survives
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"},
            "motivation_events": {"belonging": {"evidence": "the text said so", "why": "it hurt", "level": 72.5, "junk": true}}}"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(
            raw,
            "e",
            &ParseDecisionOptions { request_payload: Some(&payload), ..ParseDecisionOptions::new() },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        let entry = d.unwrap()["motivation_events"]["belonging"].clone();
        assert_eq!(entry["evidence"], json!("the text said so"));
        assert_eq!(entry["reason"], json!("it hurt"), "alias why -> reason");
        assert_eq!(entry["strength"], json!(72), "float strength coerced half-even and clamped");
        assert!(entry.get("junk").is_none(), "unknown key dropped");
        assert!(repairs.iter().any(|r| r.contains("mapped alias why -> reason")), "repairs: {repairs:?}");
        assert!(repairs.iter().any(|r| r.contains("dropped unknown key junk")), "repairs: {repairs:?}");

        // meaning missing (no evidence, no change field): still a specific
        // issue so the host retries — never invented, never a blanket reject
        let raw2 = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"},
            "motivation_events": {"belonging": {"whatever": "x"}}}"#;
        let (d, _t, issues, _r) = parse_decision_with_repairs(
            raw2,
            "e",
            &ParseDecisionOptions { request_payload: Some(&payload), ..ParseDecisionOptions::new() },
        );
        assert!(d.is_none());
        assert!(issues.iter().any(|i| i.contains("belonging") && i.contains("evidence")), "issues: {issues:?}");
        assert!(
            issues.iter().any(|i| i.contains("belonging") && i.contains("at least one change field")),
            "issues: {issues:?}"
        );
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
                require_response: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.iter().any(|i| i.contains("Jargon leak")));

        let raw = r#"{"id": "e"}"#;
        let (_d, _t, issues) = parse_decision(
            raw,
            "e",
            &ParseDecisionOptions {
                require_response: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.iter().any(|i| i.contains("requires a presentation")));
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

    #[test]
    fn prompts_ask_for_presentation_not_marked_reply_lines() {
        for prompt in [SYSTEM_PROMPT_COMPACT, SYSTEM_PROMPT_FULL] {
            assert!(prompt.contains("\"presentation\""), "prompt asks for presentation: {prompt}");
            assert!(prompt.contains("\"does\"") && prompt.contains("\"emotion\"") && prompt.contains("\"tell\"") && prompt.contains("\"says\""));
            assert!(!prompt.contains("*...*"), "prompt must not ask for marked lines inside a reply");
            // B5: live prompts never invite private reasoning.
            assert!(!prompt.contains("[THINK]"), "prompt must not invite thinking: {prompt}");
        }
    }

    #[test]
    fn parse_decision_presentation_valid_and_not_with_reply() {
        let opts = ParseDecisionOptions { require_response: true, ..ParseDecisionOptions::new() };
        // presentation with beats + speech parses clean
        let (d, _t, issues) = parse_decision(
            r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "presentation": {"does": "nods", "emotion": "uneasy", "tell": "jaw tight", "says": "Hi."}}"#,
            "e",
            &opts,
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert!(d.is_some());
        // presentation.says and a legacy reply compete: rejected for correction
        // in every mode — competing speech is never silently dropped.
        let (d, _t, issues, _repairs) = parse_decision_with_repairs(
            r#"{"id": "e", "reply": "Hi.", "presentation": {"says": "Hi."}}"#,
            "e",
            &opts,
        );
        assert!(d.is_none(), "competing speech must reject, not drop the reply");
        assert!(issues.iter().any(|i| i.contains("Conflicting")), "issues: {issues:?}");
        let (d, _t, issues) = parse_decision(
            r#"{"id": "e", "reply": "Hi.", "presentation": {"says": "Hi."}}"#,
            "e",
            &opts,
        );
        assert!(d.is_none(), "diagnostics mode rejects competing speech too");
        assert!(issues.iter().any(|i| i.contains("Conflicting")), "issues: {issues:?}");
        // legacy reply still parses for compatibility
        let (d, _t, issues) = parse_decision(
            r#"{"id": "e", "reply": "Hi there."}"#,
            "e",
            &opts,
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert!(d.is_some());
    }

    #[test]
    fn parse_decision_reply_presentation_interactions() {
        let opts = ParseDecisionOptions {
            require_response: true,
            turn: Some(crate::contract::TurnType::Incoming),
            ..ParseDecisionOptions::new()
        };
        // reply alone is preserved (converted to presentation.says in repair mode)
        let (d, _t, issues, repairs) = parse_decision_with_repairs(
            r#"{"id": "e", "reply": "Just a moment."}"#,
            "e",
            &opts,
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(d.as_ref().unwrap()["presentation"]["says"], json!("Just a moment."));
        assert!(repairs.iter().any(|r| r.contains("converted legacy reply")));
        // reply + presentation.does is complementary: speech is preserved as says
        let (d, _t, issues, repairs) = parse_decision_with_repairs(
            r#"{"id": "e", "reply": "Not now.", "presentation": {"does": "shakes head"}}"#,
            "e",
            &opts,
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        let pres = &d.as_ref().unwrap()["presentation"];
        assert_eq!(pres["says"], json!("Not now."), "complementary speech preserved: {pres}");
        assert_eq!(pres["does"], json!("shakes head"));
        assert!(d.as_ref().unwrap().get("reply").is_none());
        assert!(
            repairs.iter().any(|r| r.contains("converted legacy reply") || r.contains("moved reply into presentation.says")),
            "repairs: {repairs:?}"
        );
        // reply conflicting with presentation.says: rejected for correction,
        // the reply is never silently dropped
        let (d, _t, issues, _repairs) = parse_decision_with_repairs(
            r#"{"id": "e", "reply": "Different words.", "presentation": {"says": "Hi."}}"#,
            "e",
            &opts,
        );
        assert!(d.is_none(), "competing speech rejects instead of dropping the reply");
        assert!(issues.iter().any(|i| i.contains("Conflicting")), "issues: {issues:?}");
        // behavior_timer turns must not speak even via a moved reply
        let (d, _t, issues, _repairs) = parse_decision_with_repairs(
            r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "reply": "hi", "presentation": {"does": "waves"}}"#,
            "e",
            &ParseDecisionOptions {
                require_response: false,
                turn: Some(crate::contract::TurnType::Behavior),
                request_payload: Some(&json!({"event": {"id": "e", "trigger": "behavior_timer"}})),
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.iter().any(|i| i.contains("must not speak")), "issues: {issues:?}");
        assert!(d.is_none());
    }

    #[test]
    fn parse_decision_wrong_character_id_repaired_or_strict() {
        // A supplied foreign character_id fails closed in every mode — never
        // reassigned, never retried.
        let (d, _t, issues, _repairs) = parse_decision_with_repairs(
            r#"{"id": "e", "character_id": "someone_else", "body_check": {"ate": false, "slept": false, "sensation": "none"}}"#,
            "e",
            &ParseDecisionOptions { character_id: Some("ava"), ..ParseDecisionOptions::new() },
        );
        assert!(d.is_none(), "foreign character_id is never repaired");
        assert!(issues.iter().any(|i| i.contains("character_id") && i.contains("does not match expected")), "issues: {issues:?}");
        let (d, _t, issues) = parse_decision(
            r#"{"id": "e", "character_id": "someone_else"}"#,
            "e",
            &ParseDecisionOptions { character_id: Some("ava"), strict_ids: true, ..ParseDecisionOptions::new() },
        );
        assert!(d.is_none());
        assert!(issues.iter().any(|i| i.contains("character_id")), "issues: {issues:?}");
        // An omitted character_id is host-filled from the bound character.
        let (d, _t, issues, repairs) = parse_decision_with_repairs(
            r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}}"#,
            "e",
            &ParseDecisionOptions { character_id: Some("ava"), ..ParseDecisionOptions::new() },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(d.as_ref().unwrap()["character_id"], json!("ava"));
        assert!(repairs.iter().any(|r| r == "character_id"), "repairs: {repairs:?}");
    }

    #[test]
    fn parse_decision_silent_incoming_turn_validates() {
        // beats without says is a valid silent incoming turn
        let (d, _t, issues) = parse_decision(
            r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "presentation": {"does": "looks away"}}"#,
            "e",
            &ParseDecisionOptions { require_response: true, ..ParseDecisionOptions::new() },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert!(d.is_some());
        // but an empty incoming turn is not
        let (_d, _t, issues) = parse_decision(
            r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}}"#,
            "e",
            &ParseDecisionOptions { require_response: true, ..ParseDecisionOptions::new() },
        );
        assert!(issues.iter().any(|i| i.contains("requires a presentation")));
    }

    #[test]
    fn parse_decision_multi_paragraph_says_survives_render() {
        let raw = r#"{"id": "e", "presentation": {"does": "She sets the mug down.", "says": "First para.\n\nSecond para, after a breath.\n\nThird."}}"#;
        let (d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "issues: {issues:?}");
        let rendered = simulacra_loop::lifecycle::render_presentation(&d.unwrap()["presentation"]).unwrap();
        assert!(rendered.contains("First para.\n\nSecond para, after a breath.\n\nThird."), "paragraphs intact: {rendered:?}");
        assert!(rendered.starts_with("*She sets the mug down.*"));
    }

    #[test]
    fn parse_decision_senses_with_localized_touch_validates() {
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "felt"},
            "experience": {"stimulus": {"senses": {"touch": {"intensity": 40, "region": "left_hand", "quality": "pressure", "contact": "person"}}}}}"#;
        let (_d, _t, issues) = parse_decision(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "issues: {issues:?}");
        // unknown region rejected
        let raw_bad = r#"{"id": "e", "experience": {"stimulus": {"senses": {"touch": {"intensity": 40, "region": "left_brain", "contact": "person"}}}}}"#;
        let (_d, _t, issues) = parse_decision(raw_bad, "e", &ParseDecisionOptions::new());
        assert!(issues.iter().any(|i| i.contains("senses.touch.region")), "issues: {issues:?}");
        // unknown contact kind rejected
        let raw_bad2 = r#"{"id": "e", "experience": {"stimulus": {"senses": {"touch": {"intensity": 40, "region": "hand", "contact": "alien"}}}}}"#;
        let (_d, _t, issues) = parse_decision(raw_bad2, "e", &ParseDecisionOptions::new());
        assert!(issues.iter().any(|i| i.contains("senses.touch.contact")), "issues: {issues:?}");
    }

    #[test]
    fn parse_decision_behavior_timer_forbids_speech() {
        let payload = json!({"event": {"id": "e", "kind": "idle", "trigger": "behavior_timer"}});
        let opts = ParseDecisionOptions {
            request_payload: Some(&payload),
            require_response: false,
            ..ParseDecisionOptions::new()
        };
        let (_d, _t, issues) = parse_decision(
            r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "presentation": {"does": "stirs", "says": "hello?"}}"#,
            "e",
            &opts,
        );
        assert!(issues.iter().any(|i| i.contains("must not speak")), "issues: {issues:?}");
        // beats without says are fine on a behavior_timer turn
        let (d, _t, issues) = parse_decision(
            r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "presentation": {"does": "stirs"}}"#,
            "e",
            &opts,
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert!(d.is_some());
    }

    #[test]
    fn compact_packet_dedups_telemetry_to_cues_and_keeps_moment_guidance() {
        // Step 4 fixture: tiers beside full flat fields, clinical telemetry,
        // moment-triggered tuck-in stance, and goal_guidance.
        let fixture = json!({
            "event": {"id": "evt_7", "kind": "incoming"},
            "packet_tiers": {
                "must_respect": {"pressing_needs": {"hunger": 82}},
                "situational": {"most_relevant": {"source": "memory", "summary": "The argument last Tuesday"}, "relational_stance": {"target": "friend", "vector": {"trust": 70}}},
                "advisory": {"fields": ["recalled_memories"], "weak_memories": [{"summary": "The argument last Tuesday"}]}
            },
            "recalled_memories": [{"id": "m1", "summary": "The argument last Tuesday", "details": "she slammed the notebook shut"}],
            "pressing_needs": {"hunger": 82},
            "relational_vectors": {"friend": {"trust": 70}},
            "current_cues": ["hunger (stomach)"],
            "reply_guidance": {"stance": "You are being tucked in. Decide whether she actually falls asleep."},
            "goal_guidance": "standing guidance text that must survive compact mode",
            "body": {
                "activity": "awake",
                "hunger": 82.0,
                "cortisol": 40.0,
                "hormones": {"cortisol": 40},
                "somatic_telemetry": {"hrv": 30},
                "ocular_fatigue": 65.0,
                "stress": 70.0,
                "arousal": 50.0,
                "exertion": 45.0,
                "headache": 65.0
            },
            "tick": {"psychosomatic_snapshot": {"activity": "awake", "autonomic_state": {"stress": 70.0, "cortisol": 40.0}, "endocrine_state": {"hormones": {"cortisol": 40}}}}
        });
        let out = compact_request(&fixture);
        let text = serde_json::to_string(&out).unwrap();

        // Step 4: full memories, pressing needs, relational vectors, current cues,
        // and goal_guidance ALL survive alongside packet_tiers.
        assert!(out.get("recalled_memories").is_some(), "full recalled_memories kept in compact mode");
        assert!(text.contains("she slammed the notebook shut"), "full memory details kept");
        assert!(out.get("pressing_needs").is_some(), "pressing_needs kept in compact mode");
        assert!(out.get("relational_vectors").is_some(), "relational_vectors kept in compact mode");
        assert!(out.get("current_cues").is_some(), "current_cues kept in compact mode");
        assert!(out.get("goal_guidance").is_some(), "goal_guidance kept in compact mode");

        // moment-triggered tuck-in guidance survives compact
        assert!(text.contains("being tucked in"), "tuck-in survives: {text}");

        // no clinical field names or raw telemetry in model-facing text
        for term in crate::contract::TELEMETRY_BLEED_TERMS.iter() {
            assert!(!text.to_lowercase().contains(&term.to_lowercase()), "clinical term {term:?} leaked: {text}");
        }
        assert!(!text.contains("somatic_telemetry") && !text.contains("cortisol") && !text.contains("\"hrv\""));
        // every body channel gets a lived cue instead of being silently deleted
        assert!(text.contains("Hunger is acute"), "hunger cue present: {text}");
        assert!(text.contains("eyes are burning"), "ocular cue present: {text}");
        assert!(text.contains("Stress runs hot"), "stress cue present: {text}");
        assert!(text.contains("pulse sits higher"), "arousal cue present: {text}");
        assert!(text.contains("Recent effort lingers"), "exertion cue present: {text}");
        assert!(text.contains("head throbs sharply"), "headache cue present: {text}");
        // non-clinical body fields pass through
        assert_eq!(out.pointer("/body/activity"), Some(&json!("awake")));
    }

    #[test]
    fn turn_scoped_schema_drops_cross_type_fields_in_live_mode() {
        use crate::contract::TurnType;
        // a sleep turn cannot carry presentation or behavior: in live mode the
        // cross-type keys are dropped with a recorded repair, not a rejection;
        // diagnostics mode still flags them.
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "presentation": {"does": "snores"}, "behavior": {"choice": "inactive"}}"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(
            raw,
            "e",
            &ParseDecisionOptions { turn: Some(TurnType::Sleep), ..ParseDecisionOptions::new() },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        let d = d.unwrap();
        assert!(d.get("presentation").is_none() && d.get("behavior").is_none());
        assert!(repairs.iter().any(|r| r.contains("presentation")), "repairs: {repairs:?}");
        let (_d, _t, issues) = parse_decision(
            raw,
            "e",
            &ParseDecisionOptions { turn: Some(TurnType::Sleep), ..ParseDecisionOptions::new() },
        );
        let joined = issues.join("; ");
        assert!(joined.contains("presentation"), "issues: {joined}");
        assert!(joined.contains("behavior"), "issues: {joined}");
        // but the same fields are fine on an incoming turn
        let (_d, _t, issues, _r) = parse_decision_with_repairs(
            r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "presentation": {"does": "nods"}}"#,
            "e",
            &ParseDecisionOptions { turn: Some(TurnType::Incoming), ..ParseDecisionOptions::new() },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
    }

    #[test]
    fn misplaced_stimulus_fields_are_repaired_not_retried() {
        let raw = r#"{"id": "e", "body_check": {"ate": true, "slept": false, "sensation": "felt"}, "food_intake": 30, "experience": {"stimulus": {"senses": {"taste": {"intensity": 50}}}}}"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(raw, "e", &ParseDecisionOptions::new());
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(d.as_ref().unwrap().pointer("/experience/stimulus/food_intake"), Some(&json!(30)));
        assert!(d.as_ref().unwrap().get("food_intake").is_none());
        assert!(repairs.iter().any(|r| r.contains("moved stimulus field into experience.stimulus")), "repairs: {repairs:?}");
        // The relocation is gated on the explicit report: without ate=true or
        // sensation="felt" the field is not promoted into an effect.
        let raw = r#"{"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "food_intake": 30}"#;
        let (d, _t, issues, _r) = parse_decision_with_repairs(raw, "e", &ParseDecisionOptions::new());
        assert!(d.as_ref().unwrap().get("food_intake").is_some(), "ungated field stays put for resolve to reject");
        assert!(issues.is_empty(), "issues: {issues:?}");
    }

    #[test]
    fn grammar_emits_presentation_and_excludes_reply_with_it() {
        let g = crate::contract::GOLEM_DECISION_GBNF;
        assert!(g.contains("presentation-decision"));
        assert!(g.contains("plain-decision"));
        assert!(g.contains("presentation-obj"));
        // plain decisions may still carry a legacy reply; presentation decisions may not
        assert!(g.contains("plain-pair ::= core-pair |"));
        assert!(g.contains("reply"));
    }

    #[test]
    fn step2_reply_only_incoming_turn_preserves_speech() {
        use crate::contract::TurnType;
        let raw = r#"{"id": "e1", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "reply": "I kept the light on for you."}"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(
            raw,
            "e1",
            &ParseDecisionOptions {
                turn: Some(TurnType::Incoming),
                require_response: true,
                require_body_check: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        let d = d.expect("decision should survive repair");
        assert_eq!(d.pointer("/presentation/says"), Some(&json!("I kept the light on for you.")));
        assert!(d.get("reply").is_none());
        assert!(repairs.iter().any(|r| r.contains("converted legacy reply")), "repairs: {repairs:?}");
    }

    #[test]
    fn step2_legacy_feels_converts_to_emotion_or_tell() {
        use crate::contract::TurnType;
        let raw = r#"{"id": "e1", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "presentation": {"does": "nods", "feels": "steady warmth"}}"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(
            raw,
            "e1",
            &ParseDecisionOptions { turn: Some(TurnType::Incoming), ..ParseDecisionOptions::new() },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        let d = d.unwrap();
        assert_eq!(d.pointer("/presentation/emotion"), Some(&json!("steady warmth")));
        assert!(d.pointer("/presentation/feels").is_none());
        assert!(repairs.iter().any(|r| r.contains("converted legacy presentation.feels")), "repairs: {repairs:?}");

        // If emotion is already present, legacy feels is dropped with a repair note;
        // never invent somatic tell text from legacy feels.
        let raw2 = r#"{"id": "e1", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "presentation": {"emotion": "wary", "feels": "shoulders tight"}}"#;
        let (d2, _t, issues2, repairs2) = parse_decision_with_repairs(
            raw2,
            "e1",
            &ParseDecisionOptions { turn: Some(TurnType::Incoming), ..ParseDecisionOptions::new() },
        );
        assert!(issues2.is_empty(), "issues: {issues2:?}");
        let d2 = d2.unwrap();
        assert_eq!(d2.pointer("/presentation/emotion"), Some(&json!("wary")));
        assert!(d2.pointer("/presentation/tell").is_none(), "repair must not invent tell text");
        assert!(d2.pointer("/presentation/feels").is_none());
        assert!(
            repairs2.iter().any(|r| r.contains("never invent tell")),
            "repairs: {repairs2:?}"
        );
    }

    #[test]
    fn step2_sleep_turn_classifies_real_packet_and_keeps_dream() {
        use crate::contract::{turn_type_of, TurnType};
        // Real packet shape: activity.state == "sleeping", NO tick key
        let pkt_activity = json!({"event": {"id": "e1"}, "activity": {"state": "sleeping"}});
        assert_eq!(turn_type_of(&pkt_activity), TurnType::Sleep);
        let pkt_dream_opp = json!({"event": {"id": "e2"}, "dream_opportunity": {"depth": "rem"}});
        assert_eq!(turn_type_of(&pkt_dream_opp), TurnType::Sleep);
        let pkt_waking = json!({"event": {"id": "e3"}, "waking_dream": {"summary": "shoreline"}});
        assert_eq!(turn_type_of(&pkt_waking), TurnType::Sleep);

        let raw = r#"{"id": "e1", "body_check": {"ate": false, "slept": true, "sensation": "none"}, "dream": "salt wind and a wooden pier"}"#;
        let (d, _t, issues, _repairs) = parse_decision_with_repairs(
            raw,
            "e1",
            &ParseDecisionOptions {
                turn: Some(turn_type_of(&pkt_activity)),
                request_payload: Some(&pkt_activity),
                require_body_check: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(d.unwrap().get("dream"), Some(&json!("salt wind and a wooden pier")));
    }

    #[test]
    fn step2_goal_motivation_plans_dialect_survive_repair() {
        use crate::contract::TurnType;
        let raw = r#"{
            "id": "e1",
            "body_check": {"ate": false, "slept": false, "sensation": "none"},
            "presentation": {"says": "Okay."},
            "goal_events": {"g1": {"choice": "pursued", "evidence": "spoke up"}},
            "motivation_events": {"m1": {"strength": 60, "evidence": "steady resolve"}},
            "plans": [{"id": "p1", "at": "2026-12-21T10:00:00Z", "context": "call back"}],
            "dialect": {"register": "warm"}
        }"#;
        let (d, _t, issues, _repairs) = parse_decision_with_repairs(
            raw,
            "e1",
            &ParseDecisionOptions {
                turn: Some(TurnType::Incoming),
                require_response: true,
                require_body_check: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        let d = d.unwrap();
        assert!(d.get("goal_events").is_some());
        assert!(d.get("motivation_events").is_some());
        assert!(d.get("plans").is_some());
        assert!(d.get("dialect").is_some());
    }

    #[test]
    fn step3_activity_id_host_filled_and_prompts_state_enums() {
        for p in [SYSTEM_PROMPT_COMPACT, SYSTEM_PROMPT_FULL] {
            assert!(p.contains("behavior") && p.contains("select|continue|interrupt|refuse|defer|withdraw|propose|inactive"), "prompt missing behavior.choice enums: {p}");
            assert!(!p.contains("required \"id\""), "prompt should not demand host-filled id: {p}");
            assert!(p.contains("sleep_debt|hunger|fatigue"), "prompt missing pressing_needs enums: {p}");
        }
        let raw = r#"{"body_check": {"ate": false, "slept": false, "sensation": "none"}, "activity": {"op": "start", "kind": "meal", "state": "awake", "duration_seconds": 900}}"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(
            raw,
            "evt_42",
            &ParseDecisionOptions {
                turn: Some(crate::contract::TurnType::Behavior),
                require_body_check: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        let d = d.unwrap();
        assert_eq!(d.get("id"), Some(&json!("evt_42")));
        assert_eq!(d.pointer("/activity/id"), Some(&json!("act:evt_42")));
        assert!(repairs.iter().any(|r| r.contains("host-filled activity.id")), "repairs: {repairs:?}");
    }

    #[test]
    fn presentation_beat_newlines_collapsed_in_repair_rejected_in_strict() {
        let raw = r#"{"id": "e1", "body_check": {"ate": false, "slept": false, "sensation": "none"}, "presentation": {"does": "She turns\ntoward the door.", "says": "One.\n\nTwo."}}"#;
        let (d, _t, issues, repairs) = parse_decision_with_repairs(
            raw,
            "e1",
            &ParseDecisionOptions {
                turn: Some(crate::contract::TurnType::Incoming),
                require_response: true,
                require_body_check: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(issues.is_empty(), "issues: {issues:?}");
        let d = d.unwrap();
        assert_eq!(d.pointer("/presentation/does"), Some(&json!("She turns toward the door.")));
        assert_eq!(d.pointer("/presentation/says"), Some(&json!("One.\n\nTwo.")));
        assert!(repairs.iter().any(|r| r.contains("collapsed newlines in presentation.does")));

        // Strict diagnostics mode still flags newlines in single-line beats
        let (_d, _t, strict_issues) = parse_decision(
            raw,
            "e1",
            &ParseDecisionOptions {
                turn: Some(crate::contract::TurnType::Incoming),
                require_response: true,
                require_body_check: true,
                ..ParseDecisionOptions::new()
            },
        );
        assert!(strict_issues.iter().any(|i| i.contains("presentation.does must be one line")));

        // Grammar requires non-empty evidence in goal_events and motivation_events, and forbids \n in beats
        let g = crate::contract::render_turn_gbnf(crate::contract::TurnType::Incoming);
        assert!(g.contains(r#"goal-event-entry ::= "{" ws "\"evidence\"" ws ":" ws nonempty-string ws "," ws goal-field-pair"#));
        assert!(g.contains(r#"motivation-event-entry ::= "{" ws "\"evidence\"" ws ":" ws nonempty-string ws "," ws motivation-field-pair"#));
        assert!(g.contains("single-line-string"));
    }
}
