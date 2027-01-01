//! Decision-contract validation for `golem_loop_modules/lifecycle.py::resolve()`.
//!
//! Ports the resolve-time validators (body_check, appraisal, need_deferral,
//! goal_events, motivation_events, plans, learning, remember, behavior,
//! dream), the misplaced-stimulus checks, the behavior_timer reply ban, and
//! the on-page consistency checks from the LATEST Simulacra Python.
//! Vocabulary constants (ALLOWED_DECISION_KEYS, FORBIDDEN_CONTROL_TOKENS,
//! BANNED_PROSE_JARGON) mirror the Simulacra resolve() contract.

use std::collections::HashSet;

use lazy_static::lazy_static;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Bodily stimulus fields accepted inside `experience.stimulus`
/// (`lifecycle.BODY_STIMULUS_FIELDS`, including `"senses"`).
pub const BODY_STIMULUS_FIELDS: &[&str] = &[
    "food_intake",
    "exertion",
    "physical_pain",
    "pain",
    "emotional_distress",
    "cold_exposure",
    "heat_exposure",
    "noise_exposure",
    "bright_light_exposure",
    "threat_level",
    "social_pressure",
    "somatic_map",
    "emotions",
    "physical_pleasure",
    "sexual_pleasure",
    "sexual_arousal",
    "social_comfort",
    "playful_stimulation",
    "visceral_comfort",
    "tactile_contact",
    "thermal_contact",
    "senses",
    "musculoskeletal_soreness",
    "ocular_fatigue",
    "headache",
];

/// Full 22-key `resolve()` decision contract (`lifecycle.KNOWN_DECISION_KEYS`).
pub const ALLOWED_DECISION_KEYS: &[&str] = &[
    "id",
    "character_id",
    "presentation",
    "reply",
    "action",
    "outcome",
    "focus",
    "plans",
    "activity",
    "learning",
    "remember",
    "experience",
    "appraisal",
    "stimulus",
    "body_check",
    "need_deferral",
    "dream",
    "notebook",
    "goal_events",
    "motivation_events",
    "dialect",
    "behavior",
];

/// Valid appraisal channels (`APPRAISAL_SIGNALS` subset accepted by the host).
pub const VALID_APPRAISAL_KEYS: &[&str] =
    &["interest", "attraction", "disgust", "unease", "uncertainty"];

pub const VALID_ACTIVITY_OPS: &[&str] = &["start", "complete", "extend", "interrupt", "resume"];

/// Needs that can be deferred on an idle turn (`lifecycle.PRESSING_NEED_BANDS` keys).
pub const VALID_PRESSING_NEEDS: &[&str] = &["sleep_debt", "hunger", "fatigue"];

/// (pressing_at, acute_at) per maintenance need.
pub const PRESSING_NEED_BANDS: &[(&str, i64, i64)] =
    &[("sleep_debt", 24, 48), ("hunger", 60, 80), ("fatigue", 60, 80)];

pub const VALID_REMEMBER_KINDS: &[&str] = &["detailed", "footnote", "dream"];

pub const VALID_BEHAVIOR_CHOICES: &[&str] = &[
    "select", "continue", "interrupt", "refuse", "defer", "withdraw", "propose", "inactive",
];

pub const VALID_REQUEST_CHOICES: &[&str] = &["accept", "refuse", "defer", "withdraw"];

pub const VALID_GOAL_STATUSES: &[&str] = &["active", "blocked", "dormant", "completed", "abandoned"];
pub const VALID_GOAL_CHOICES: &[&str] = &["pursued", "passed", "prevented"];
pub const VALID_GOAL_FIELDS: &[&str] =
    &["objective", "motivation", "horizon", "progress", "status", "commitment"];
pub const VALID_MOTIVATION_FIELDS: &[&str] = &["reason", "strength", "status"];
pub const VALID_MOTIVATION_STATUSES: &[&str] = &["active", "dormant", "abandoned"];

pub const VALID_PLAN_KINDS: &[&str] = &["incoming", "plan", "world"];

/// Valid `presentation` split keys (`lifecycle.render_presentation`): does,
/// emotion, tell, says. `feels` is a legacy alias and is rejected — the
/// contract never emits `feels`.
pub const PRESENTATION_KEYS: &[&str] = &["does", "emotion", "tell", "says"];

/// Mistral/XML control tokens that must never appear in raw model output.
pub const FORBIDDEN_CONTROL_TOKENS: &[&str] = &[
    "[INST]",
    "[/INST]",
    "[SYSTEM_PROMPT]",
    "[/SYSTEM_PROMPT]",
    "<s>",
    "</s>",
    "<think>",
    "</think>",
];

/// On-page hygiene: framework vocabulary must never leak into rendered dialogue
/// (`lifecycle.SYSTEM_TERMS`, substring match on casefolded text).
pub const SYSTEM_TERMS: &[&str] = &[
    "polyvagal",
    "ventral_grounded",
    "sympathetic_mobilized",
    "dorsal_freeze",
    "dissociated_tunnel",
    "defensive_active",
    "generative_active",
    "bypassed_reactive",
    "arbitrated",
    "mask_fracture",
    "mask_strain",
    "cognitive_regime",
    "constrained_deliberative",
    "pressure_band",
    "autonomic_surge",
    "internal_friction",
    "salience",
    "somatic_map",
    "priority_arbitration",
    "subconscious_visceral_truth",
    "conscious_rationalization",
    "sensory_tunneling",
    "defense_posture",
    "relational_momentum",
    "psychosomatic",
];

/// Case-insensitive word-boundary jargon patterns banned from rendered replies
/// (`decision_packet`/`lifecycle` BANNED_PROSE_JARGON regex sources).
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

/// Calm concession markers a character under acute pressure cannot produce.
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

lazy_static! {
    pub static ref BANNED_PROSE_JARGON_RE: Vec<Regex> = BANNED_PROSE_JARGON
        .iter()
        .map(|pat| Regex::new(&format!("(?i){pat}")).expect("jargon regex compiles"))
        .collect();
    static ref CONCESSION_RE: Vec<Regex> = CONCESSION_PATTERNS
        .iter()
        .map(|pat| {
            // Sentence-start anchoring on spoken text (Simulacra e29e2b7).
            Regex::new(&format!(r#"(?:^|[.!?]\s+|\n)\s*["“]?{pat}"#)).expect("concession regex compiles")
        })
        .collect();
    static ref IDENTIFIER_RE: Regex =
        Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_.:-]{0,159}$").expect("identifier regex compiles");
}

/// Returns true if `field` is a recognized bodily stimulus field.
pub fn is_body_stimulus_field(field: &str) -> bool {
    BODY_STIMULUS_FIELDS.contains(&field)
}

/// Signed body assertion required on every decision (`lifecycle.validated_body_check`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BodyCheck {
    pub ate: bool,
    pub slept: bool,
    pub sensation: BodySensation,
    pub peaked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BodySensation {
    None,
    Felt,
}

/// Require a signed body assertion: exactly the ate, slept, sensation, and peaked channels.
pub fn validate_body_check(value: &Value) -> Result<BodyCheck, String> {
    let Some(obj) = value.as_object() else {
        return Err("Decision requires a signed body_check: {\"ate\": bool, \"slept\": bool, \"sensation\": \"none\"|\"felt\", \"peaked\": bool}".to_string());
    };
    let keys: HashSet<&str> = obj.keys().map(String::as_str).collect();
    if keys != HashSet::from(["ate", "slept", "sensation", "peaked"]) {
        return Err("body_check requires exactly the ate, slept, sensation, and peaked channels".to_string());
    }
    let (Some(ate), Some(slept), Some(peaked)) =
        (obj["ate"].as_bool(), obj["slept"].as_bool(), obj["peaked"].as_bool())
    else {
        return Err("body_check ate, slept, and peaked must be booleans".to_string());
    };
    let sensation = match obj["sensation"].as_str() {
        Some("none") => BodySensation::None,
        Some("felt") => BodySensation::Felt,
        _ => return Err("body_check sensation must be \"none\" or \"felt\"".to_string()),
    };
    Ok(BodyCheck { ate, slept, sensation, peaked })
}

/// Validate a `presentation` object: only does, emotion, tell, says keys
/// (`lifecycle.render_presentation`). `feels` and any other key are rejected.
pub fn validate_presentation(value: &Value) -> Result<(), String> {
    let Some(obj) = value.as_object() else {
        return Err("presentation must be an object with optional does, emotion, tell, and says text".to_string());
    };
    for key in obj.keys() {
        if !PRESENTATION_KEYS.contains(&key.as_str()) {
            return Err(format!(
                "presentation accepts only does, emotion, tell, and says (got '{key}')"
            ));
        }
    }
    for (key, val) in obj {
        if !val.is_string() {
            return Err(format!("presentation.{key} must be text"));
        }
    }
    Ok(())
}

/// Structured cross-checks from `resolve()`: the signed assertion must agree
/// with the turn's structured records.
pub fn body_check_cross_checks(
    body_check: &BodyCheck,
    meal_recorded: bool,
    sleeping_now: bool,
    stimulus_has_body_field: bool,
    peaked_recorded: bool,
) -> Result<(), String> {
    if meal_recorded && !body_check.ate {
        return Err("Food intake is recorded this turn; body_check.ate contradicts the record".to_string());
    }
    if body_check.slept && !sleeping_now {
        return Err("body_check.slept is asserted without a sleeping activity this turn".to_string());
    }
    if body_check.sensation == BodySensation::Felt && !stimulus_has_body_field {
        return Err("body_check.sensation is \"felt\" without a bodily field in experience.stimulus".to_string());
    }
    if body_check.peaked && !peaked_recorded {
        return Err("body_check.peaked is asserted without a recorded peak this turn".to_string());
    }
    if peaked_recorded && !body_check.peaked {
        return Err("A peak is recorded this turn; body_check.peaked contradicts the record".to_string());
    }
    Ok(())
}

/// Appraisal channels are the five host signals, each a score from 0 to 100.
pub fn validate_appraisal(value: &Value) -> Result<(), String> {
    let Some(obj) = value.as_object() else {
        return Err("appraisal must be an object".to_string());
    };
    for (key, val) in obj {
        if !VALID_APPRAISAL_KEYS.contains(&key.as_str()) {
            return Err(format!("Invalid appraisal key: {key}"));
        }
        match val.as_f64() {
            Some(n) if (0.0..=100.0).contains(&n) => {}
            _ => return Err(format!("Appraisal {key} must be a score from 0 to 100")),
        }
    }
    Ok(())
}

/// A need deferral requires a pressing need and a nonempty reason.
pub fn validate_need_deferral(value: &Value) -> Result<(), String> {
    let items: Vec<&Value> = if value.is_object() {
        vec![value]
    } else if let Some(arr) = value.as_array() {
        if arr.iter().any(|v| !v.is_object()) {
            return Err("need_deferral must be an object or list of objects".to_string());
        }
        arr.iter().collect()
    } else {
        return Err("need_deferral must be an object or list of objects".to_string());
    };
    for item in items {
        let need_ok = item
            .get("need")
            .and_then(Value::as_str)
            .is_some_and(|s| VALID_PRESSING_NEEDS.contains(&s.trim()));
        let reason_ok = item
            .get("reason")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !need_ok || !reason_ok {
            return Err("A need deferral requires a pressing need and a nonempty reason".to_string());
        }
    }
    Ok(())
}

/// Goal events: mapping of nonempty goal ID to a known-fields object with
/// evidence and a choice or amendment (`goal_evolution.record_goal_events`).
pub fn validate_goal_events(value: &Value) -> Result<(), String> {
    let Some(events) = value.as_object() else {
        return Err("goal_events must be a mapping keyed by goal ID".to_string());
    };
    for (id, change_val) in events {
        if id.trim().is_empty() {
            return Err("Each goal event requires a nonempty goal ID and an object".to_string());
        }
        let Some(change) = change_val.as_object() else {
            return Err("Each goal event requires a nonempty goal ID and an object".to_string());
        };
        let allowed: HashSet<&str> = VALID_GOAL_FIELDS
            .iter()
            .copied()
            .chain(["evidence", "choice"])
            .collect();
        if change.keys().any(|k| !allowed.contains(k.as_str())) {
            return Err(format!("Goal events.{id} has unknown fields (allowed: evidence, choice, and goal fields)"));
        }
        if change.values().any(|v| !v.as_str().is_some_and(|s| !s.trim().is_empty())) {
            return Err("Goal events require known fields with nonempty text values".to_string());
        }
        if !change
            .get("evidence")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
        {
            return Err(format!("goal_events.{id} requires a nonempty 'evidence' string"));
        }
        if let Some(status) = change.get("status") {
            if !status.as_str().is_some_and(|s| VALID_GOAL_STATUSES.contains(&s)) {
                return Err(format!("goal_events.{id}.status must be one of {}", VALID_GOAL_STATUSES.join(", ")));
            }
        }
        if let Some(choice) = change.get("choice") {
            if !choice.as_str().is_some_and(|s| VALID_GOAL_CHOICES.contains(&s)) {
                return Err(format!("goal_events.{id}.choice must be pursued, passed, or prevented"));
            }
        }
        if !change.contains_key("choice") && !VALID_GOAL_FIELDS.iter().any(|k| change.contains_key(*k)) {
            return Err(format!("goal_events.{id} requires 'choice' or a goal amendment"));
        }
    }
    Ok(())
}

/// Motivation events: mapping of nonempty motivation ID to evidence plus at
/// least one supported change (`goal_evolution.record_motivation_events`).
pub fn validate_motivation_events(value: &Value) -> Result<(), String> {
    let Some(events) = value.as_object() else {
        return Err("motivation_events must be a mapping keyed by motivation ID".to_string());
    };
    for (id, change_val) in events {
        if id.trim().is_empty() {
            return Err("Each motivation event requires a nonempty ID and an object".to_string());
        }
        let Some(change) = change_val.as_object() else {
            return Err("Each motivation event requires a nonempty ID and an object".to_string());
        };
        let allowed: HashSet<&str> = VALID_MOTIVATION_FIELDS
            .iter()
            .copied()
            .chain(["evidence"])
            .collect();
        if change.keys().any(|k| !allowed.contains(k.as_str())) {
            return Err(format!("motivation_events.{id} has unknown fields"));
        }
        if !change
            .get("evidence")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
        {
            return Err(format!("motivation_events.{id} requires a nonempty 'evidence' string"));
        }
        if !VALID_MOTIVATION_FIELDS.iter().any(|k| change.contains_key(*k)) {
            return Err(format!(
                "motivation_events.{id} requires at least one change field (reason, strength, or status)"
            ));
        }
        if let Some(reason) = change.get("reason") {
            if !reason.as_str().is_some_and(|s| !s.trim().is_empty()) {
                return Err(format!("motivation_events.{id}.reason must be nonempty text"));
            }
        }
        if let Some(strength) = change.get("strength") {
            // `type(x) is not int` rejects booleans and floats.
            if !strength.as_i64().is_some_and(|n| (0..=100).contains(&n)) {
                return Err(format!("motivation_events.{id}.strength must be an integer from 0 to 100"));
            }
        }
        if let Some(status) = change.get("status") {
            if !status.as_str().is_some_and(|s| VALID_MOTIVATION_STATUSES.contains(&s)) {
                return Err(format!(
                    "motivation_events.{id}.status must be one of {}",
                    VALID_MOTIVATION_STATUSES.join(", ")
                ));
            }
        }
    }
    Ok(())

}

/// Plans must be an array of event objects; ids are stable, non-idle identifiers.
pub fn validate_plans(value: &Value) -> Result<(), String> {
    let Some(arr) = value.as_array() else {
        return Err("Decision plans must be an array of event objects".to_string());
    };
    for (idx, plan) in arr.iter().enumerate() {
        let Some(obj) = plan.as_object() else {
            return Err("Decision plans must be an array of event objects".to_string());
        };
        if let Some(id) = obj.get("id") {
            let ok = id
                .as_str()
                .is_some_and(|s| !s.trim().is_empty() && !s.starts_with("idle:"));
            if !ok {
                return Err(format!("plans[{idx}].id must be nonempty and cannot begin with idle:"));
            }
        }
        if let Some(kind) = obj.get("kind") {
            if !kind.as_str().is_some_and(|s| VALID_PLAN_KINDS.contains(&s)) {
                return Err(format!("plans[{idx}].kind must be incoming, plan, or world"));
            }
        }
        if let Some(context) = obj.get("context") {
            if !context.is_string() {
                return Err(format!("plans[{idx}].context must be text"));
            }
        }
    }
    Ok(())
}

/// Learning requires a nonempty topic and observation, plus text sources.
pub fn validate_learning(value: &Value) -> Result<(), String> {
    let Some(obj) = value.as_object() else {
        return Err("Decision learning must be an object".to_string());
    };
    if !obj.get("topic").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()) {
        return Err("A learning topic must be nonempty text".to_string());
    }
    if !obj
        .get("observation")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return Err("Decision learning requires an observation".to_string());
    }
    if let Some(sources) = obj.get("sources") {
        match sources.as_array() {
            Some(arr) if arr.iter().all(Value::is_string) => {}
            _ => return Err("Learning sources must be an array of text references".to_string()),
        }
    }
    Ok(())
}

/// Remember entries: a memory object or list of memory objects with a summary,
/// a reason, and at least one recall cue. The `dream:` id prefix is reserved.
pub fn validate_remember(value: &Value) -> Result<(), String> {
    let items: Vec<&Value> = if value.is_object() {
        vec![value]
    } else if let Some(arr) = value.as_array() {
        if arr.iter().any(|v| !v.is_object()) {
            return Err("Decision remember must be a memory object or list of memory objects".to_string());
        }
        arr.iter().collect()
    } else {
        return Err("Decision remember must be a memory object or list of memory objects".to_string());
    };
    for item in items {
        if let Some(id) = item.get("id") {
            let Some(id_str) = id.as_str() else {
                return Err("Remembered memory id must be nonempty text".to_string());
            };
            if id_str.trim().is_empty() {
                return Err("Remembered memory id must be nonempty text".to_string());
            }
            if id_str.trim().starts_with("dream:") {
                return Err("The dream: memory ID prefix is reserved for waking recall".to_string());
            }
        }
        if let Some(kind) = item.get("kind") {
            if !kind.as_str().is_some_and(|s| VALID_REMEMBER_KINDS.contains(&s.trim())) {
                return Err("Remembered memory kind must be detailed, footnote, or dream".to_string());
            }
        }
        if !item.get("summary").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()) {
            return Err("Remembered memory requires a nonempty summary".to_string());
        }
        if let Some(reason) = item.get("reason") {
            if !reason.as_str().is_some_and(|s| !s.trim().is_empty()) {
                return Err("Remembered memory reason must be nonempty text".to_string());
            }
        }
        let cues_ok = item.get("cues").and_then(Value::as_array).is_some_and(|arr| {
            !arr.is_empty() && arr.iter().all(|c| c.as_str().is_some_and(|s| !s.trim().is_empty()))
        });
        if !cues_ok {
            return Err("Remembered memory requires at least one recall cue".to_string());
        }
    }
    Ok(())
}

/// Validates a `behavior` decision object (`behavior.validate_choice`).
/// `has_reply` reports whether the same decision carries a top-level `reply`.
pub fn validate_behavior(value: &Value, has_reply: bool) -> Result<(), String> {
    let Some(choice) = value.as_object() else {
        return Err("behavior must be an object".to_string());
    };
    let valid_keys = [
        "choice",
        "branch",
        "reason",
        "discovery",
        "recipient",
        "message",
        "delivery_id",
        "request_choice",
    ];
    if choice.keys().any(|k| !valid_keys.contains(&k.as_str())) {
        return Err("Invalid behavior decision fields".to_string());
    }
    let choice_val = choice.get("choice").and_then(Value::as_str);
    if !choice_val.is_some_and(|c| VALID_BEHAVIOR_CHOICES.contains(&c)) {
        return Err(format!(
            "Unknown behavior choice: {choice_val:?} (must be one of {})",
            VALID_BEHAVIOR_CHOICES.join(", ")
        ));
    }
    if let Some(reason) = choice.get("reason") {
        if !reason.as_str().is_some_and(|s| !s.trim().is_empty() && s.len() <= 500) {
            return Err("Behavior reason requires nonempty text up to 500 characters".to_string());
        }
    }
    if let Some(rc) = choice.get("request_choice") {
        if !rc.as_str().is_some_and(|s| VALID_REQUEST_CHOICES.contains(&s)) {
            return Err("behavior.request_choice must be accept, refuse, defer, or withdraw".to_string());
        }
    }
    if choice_val == Some("select") || choice.contains_key("branch") {
        let branch_ok = choice
            .get("branch")
            .and_then(Value::as_str)
            .is_some_and(|b| IDENTIFIER_RE.is_match(b));
        if !branch_ok {
            return Err("Behavior branch must be a stable identifier".to_string());
        }
    }
    if choice.contains_key("message") || choice.contains_key("recipient") {
        if choice_val != Some("select")
            || choice.get("branch").and_then(Value::as_str) != Some("contact")
            || has_reply
        {
            return Err("An outbound contact uses behavior.message and no ordinary reply".to_string());
        }
        if !choice
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty() && s.len() <= 4000)
        {
            return Err("Contact message requires nonempty text up to 4000 characters".to_string());
        }
        if !choice
            .get("recipient")
            .and_then(Value::as_str)
            .is_some_and(|r| IDENTIFIER_RE.is_match(r))
        {
            return Err("Contact recipient must be a stable identifier".to_string());
        }
    }
    if choice_val == Some("select")
        && choice.get("branch").and_then(Value::as_str) == Some("contact")
        && !choice.contains_key("message")
    {
        return Err("An outbound contact requires a recipient and message".to_string());
    }
    if let Some(did) = choice.get("delivery_id") {
        if choice_val != Some("withdraw") {
            return Err("Only withdrawal may include a delivery ID".to_string());
        }
        if !did.as_str().is_some_and(|s| !s.trim().is_empty() && s.len() <= 400) {
            return Err("Delivery ID requires nonempty text up to 400 characters".to_string());
        }
    }
    Ok(())
}

/// Validates a `dream` decision object (`dreams.waking_trace`).
pub fn validate_dream(value: &Value) -> Result<(), String> {
    let Some(dream) = value.as_object() else {
        return Err("dream must contain a scene and optional fragment, cues or mood".to_string());
    };
    let valid_keys = ["scene", "fragment", "cues", "mood"];
    if dream.keys().any(|k| !valid_keys.contains(&k.as_str())) {
        return Err("dream must contain only scene, fragment, cues, or mood".to_string());
    }
    let scene_ok = dream
        .get("scene")
        .and_then(Value::as_str)
        .is_some_and(|s| (1..=2000).contains(&s.trim().chars().count()));
    if !scene_ok {
        return Err("dream.scene requires 1-2000 characters".to_string());
    }
    if dream.contains_key("fragment") || dream.contains_key("cues") {
        let frag_ok = dream
            .get("fragment")
            .and_then(Value::as_str)
            .is_some_and(|s| (1..=320).contains(&s.trim().chars().count()));
        if !frag_ok {
            return Err("dream.fragment requires 1-320 characters".to_string());
        }
        let cues_ok = dream.get("cues").and_then(Value::as_array).is_some_and(|arr| {
            (1..=8).contains(&arr.len())
                && arr
                    .iter()
                    .all(|c| c.as_str().is_some_and(|s| (1..=60).contains(&s.trim().chars().count())))
        });
        if !cues_ok {
            return Err("dream.cues requires 1-8 short recall words or phrases (1-60 chars each)".to_string());
        }
    }
    if let Some(mood) = dream.get("mood") {
        let mood_ok = mood.as_object().is_some_and(|m| {
            m.len() == 1
                && m.iter().all(|(name, strength)| {
                    (1..=60).contains(&name.trim().chars().count())
                        && strength.as_i64().is_some_and(|n| (1..=100).contains(&n))
                })
        });
        if !mood_ok {
            return Err("dream.mood requires one emotion name (1-60 chars) and integer intensity 1-100".to_string());
        }
    }
    Ok(())
}

/// Misplaced stimulus check from `resolve()`: bodily stimulus fields belong
/// under `experience.stimulus`, never at the decision root, inside a top-level
/// `stimulus` object, or directly under `experience` (except `food_intake`).
/// Returns the sorted offending field names.
pub fn misplaced_stimulus_fields(decision: &Value) -> Vec<String> {
    let Some(obj) = decision.as_object() else {
        return Vec::new();
    };
    let mut misplaced: HashSet<&str> = HashSet::new();
    misplaced.extend(obj.keys().map(String::as_str).filter(|k| is_body_stimulus_field(k)));
    if let Some(top) = obj.get("stimulus").and_then(Value::as_object) {
        misplaced.extend(
            top.keys()
                .map(String::as_str)
                .filter(|k| is_body_stimulus_field(k) || *k == "activity"),
        );
    }
    if let Some(exp) = obj.get("experience").and_then(Value::as_object) {
        misplaced.extend(
            exp.keys()
                .map(String::as_str)
                .filter(|k| (is_body_stimulus_field(k) && *k != "food_intake") || *k == "activity"),
        );
    }
    let mut out: Vec<String> = misplaced.into_iter().map(str::to_string).collect();
    out.sort();
    out
}

/// The behavior timer is managed by the runtime: a behavior_timer event must
/// never carry a `reply` or `presentation.says` (`lifecycle.turn_schema`
/// pops `says` from the presentation schema on behavior_timer turns).
pub fn check_behavior_timer_reply(event_trigger: Option<&str>, decision: &Value) -> Result<(), String> {
    if event_trigger != Some("behavior_timer") {
        return Ok(());
    }
    let Some(obj) = decision.as_object() else {
        return Ok(());
    };
    if obj.contains_key("reply") {
        return Err("Use behavior contact to send an autonomous message".to_string());
    }
    if let Some(pres) = obj.get("presentation").and_then(Value::as_object) {
        if pres.get("says").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty()) {
            return Err("behavior_timer turns must never emit presentation.says".to_string());
        }
    }
    Ok(())
}

/// Checks raw model output for forbidden control tokens.
pub fn check_forbidden_tokens(text: &str) -> Vec<String> {
    FORBIDDEN_CONTROL_TOKENS
        .iter()
        .filter(|tok| text.contains(**tok))
        .map(|tok| format!("Forbidden control token {tok} in output"))
        .collect()
}

/// Checks rendered reply text for leaked framework jargon.
pub fn check_reply_jargon(reply: &str) -> Vec<String> {
    BANNED_PROSE_JARGON_RE
        .iter()
        .zip(BANNED_PROSE_JARGON.iter())
        .filter(|(re, _)| re.is_match(reply))
        .map(|(_, pat)| format!("Jargon leak in reply: '{pat}'"))
        .collect()
}

/// Returns a rule id when rendered text contradicts what the character would
/// think, feel, or say (`lifecycle.character_consistency_violation`, minus the
/// voice-profile layer owned by `golem_voice`): `off_page_matrix` or
/// `reactive_anti_concession`. Felt emotion never vetoes word choice
/// (Simulacra e29e2b7).
pub fn character_consistency_violation(request: &Value, text: &str) -> Option<&'static str> {
    let lowered = text.to_lowercase();
    for term in SYSTEM_TERMS {
        if lowered.contains(term) {
            return Some("off_page_matrix");
        }
    }
    let snapshot = request
        .pointer("/tick/psychosomatic_snapshot")
        .cloned()
        .unwrap_or_else(|| request.clone());
    let body = snapshot.get("autonomic_state").cloned().unwrap_or(Value::Object(Map::new()));
    let body_obj = body.as_object();
    // Mirrors golem_voice.pressure_is_acute: only acute pressure blocks concession;
    // the constrained band keeps expressive choice (Simulacra cb4e725).
    let acute = body_obj
        .and_then(|b| b.get("cognitive_regime"))
        .and_then(Value::as_str)
        == Some("reactive")
        || body_obj
            .and_then(|b| b.get("pressure_band"))
            .and_then(Value::as_str)
            == Some("reactive")
        || body_obj
            .and_then(|b| b.get("involuntary_response"))
            .and_then(Value::as_str)
            == Some("freeze")
        || body_obj
            .and_then(|b| b.get("autonomic_surge"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if acute {
        // Concession is judged on spoken words at sentence starts only, so
        // stage directions and mid-sentence clauses stay the character's choice.
        let spoken = simulacra_voice::split_reply_segments(text).spoken.to_lowercase();
        if CONCESSION_RE.iter().any(|re| re.is_match(&spoken)) {
            return Some("reactive_anti_concession");
        }
    }
    None
}

/// Context the host supplies for cross-checks that need the pending turn.
#[derive(Debug, Clone, Default)]
pub struct DecisionContext<'a> {
    /// The pending event (its `trigger` drives the behavior_timer reply ban).
    pub event: Option<&'a Value>,
    /// A meal was recorded this turn (activity effects or experience.food_intake).
    pub meal_recorded: bool,
    /// The character is sleeping this turn (activity state or history).
    pub sleeping_now: bool,
    /// The turn's final body state records a peak (orgasm).
    pub peaked_recorded: bool,
    /// Require the signed body_check (defaults to true, matching resolve()).
    pub require_body_check: bool,
}

impl<'a> DecisionContext<'a> {
    pub fn new() -> Self {
        Self { event: None, meal_recorded: false, sleeping_now: false, peaked_recorded: false, require_body_check: true }
    }
}

/// Validates a full decision object against the `resolve()` contract,
/// returning every issue found (empty means valid).
pub fn validate_decision(decision: &Value, ctx: &DecisionContext<'_>) -> Vec<String> {
    let mut issues = Vec::new();
    let Some(obj) = decision.as_object() else {
        return vec!["Decision must be an object".to_string()];
    };

    if !obj.get("id").and_then(Value::as_str).is_some() {
        issues.push("Decision requires an event id".to_string());
    }
    for key in ["action", "outcome"] {
        if let Some(v) = obj.get(key) {
            if !v.is_string() {
                issues.push(format!("Decision {key} must be text"));
            }
        }
    }
    if let Some(reply) = obj.get("reply") {
        if !reply.is_string() {
            issues.push("Character reply must be text".to_string());
        }
    }
    if let Some(dialect) = obj.get("dialect") {
        if !dialect.is_null() && !dialect.as_str().is_some_and(|s| !s.trim().is_empty()) {
            issues.push("Decision dialect must be descriptive text or null".to_string());
        }
    }

    let mut unknown: Vec<&str> = obj
        .keys()
        .map(String::as_str)
        .filter(|k| !ALLOWED_DECISION_KEYS.contains(k))
        .collect();
    unknown.sort_unstable();
    if !unknown.is_empty() {
        issues.push(format!("Unexpected decision keys: {}", unknown.join(", ")));
    }

    // behavior_timer turns must never emit a reply or presentation.says.
    let trigger = ctx
        .event
        .and_then(|e| e.get("trigger"))
        .and_then(Value::as_str);
    if let Err(e) = check_behavior_timer_reply(trigger, decision) {
        issues.push(e);
    }

    // Presentation split keys: does, emotion, tell, says (never feels).
    if let Some(pres) = obj.get("presentation") {
        if let Err(e) = validate_presentation(pres) {
            issues.push(e);
        }
    }

    // Misplaced stimulus fields.
    let misplaced = misplaced_stimulus_fields(decision);
    if !misplaced.is_empty() {
        let paths: Vec<String> = misplaced.iter().map(|k| format!("experience.stimulus.{k}")).collect();
        issues.push(format!("Move misplaced stimulus fields to {}", paths.join(", ")));
    }

    if let Some(plans) = obj.get("plans") {
        if let Err(e) = validate_plans(plans) {
            issues.push(e);
        }
    }
    if let Some(activity) = obj.get("activity") {
        if !activity.is_object() {
            issues.push("Decision activity must be an object".to_string());
        } else if let Some(op) = activity.get("op").and_then(Value::as_str) {
            if !VALID_ACTIVITY_OPS.contains(&op) {
                issues.push(format!("Invalid activity.op: {op}"));
            }
        }
    }

    // Experience / stimulus shape and timing guards.
    let mut experience_has_food = false;
    let mut stimulus_has_body_field = false;
    if let Some(exp) = obj.get("experience") {
        match exp.as_object() {
            None => issues.push("Experience must be an object".to_string()),
            Some(exp_obj) => {
                experience_has_food = exp_obj.contains_key("food_intake");
                if let Some(fi) = exp_obj.get("food_intake") {
                    if !fi.as_i64().is_some_and(|n| (0..=100).contains(&n)) {
                        issues.push("Food intake must be an integer score from 0 to 100".to_string());
                    }
                }
                if obj.contains_key("appraisal") && exp_obj.contains_key("appraisal") {
                    issues.push("Supply the turn appraisal once".to_string());
                }
                if let Some(appraisal) = exp_obj.get("appraisal") {
                    if let Err(e) = validate_appraisal(appraisal) {
                        issues.push(e);
                    }
                }
                match exp_obj.get("stimulus") {
                    None => {}
                    Some(stim) if !stim.is_object() => {
                        issues.push("Experience stimulus must be an object".to_string())
                    }
                    Some(stim) => {
                        let stim_obj = stim.as_object().expect("checked object");
                        if stim_obj.contains_key("event_at") || stim_obj.contains_key("elapsed_ms") {
                            issues.push("Experience stimulus cannot override event timing".to_string());
                        }
                        stimulus_has_body_field =
                            stim_obj.keys().any(|k| is_body_stimulus_field(k));
                        if let Some(fi) = stim_obj.get("food_intake") {
                            if !fi.as_i64().is_some_and(|n| (0..=100).contains(&n)) {
                                issues.push("Food intake must be an integer score from 0 to 100".to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    // Signed body_check plus structured cross-checks.
    match obj.get("body_check") {
        None => {
            if ctx.require_body_check {
                issues.push("Decision requires a signed body_check: {\"ate\": bool, \"slept\": bool, \"sensation\": \"none\"|\"felt\", \"peaked\": bool}".to_string());
            }
        }
        Some(bc_val) => match validate_body_check(bc_val) {
            Ok(bc) => {
                let meal_recorded = ctx.meal_recorded || experience_has_food;
                if let Err(e) = body_check_cross_checks(
                    &bc,
                    meal_recorded,
                    ctx.sleeping_now,
                    stimulus_has_body_field,
                    ctx.peaked_recorded,
                ) {
                    issues.push(e);
                }
            }
            Err(e) => issues.push(e),
        },
    }

    if let Some(v) = obj.get("appraisal") {
        if let Err(e) = validate_appraisal(v) {
            issues.push(e);
        }
    }
    if let Some(v) = obj.get("need_deferral") {
        if let Err(e) = validate_need_deferral(v) {
            issues.push(e);
        }
    }
    if let Some(v) = obj.get("goal_events") {
        if let Err(e) = validate_goal_events(v) {
            issues.push(e);
        }
    }
    if let Some(v) = obj.get("motivation_events") {
        if let Err(e) = validate_motivation_events(v) {
            issues.push(e);
        }
    }
    if let Some(v) = obj.get("learning") {
        if let Err(e) = validate_learning(v) {
            issues.push(e);
        }
    }
    if let Some(v) = obj.get("remember") {
        if let Err(e) = validate_remember(v) {
            issues.push(e);
        }
    }
    if let Some(v) = obj.get("behavior") {
        if let Err(e) = validate_behavior(v, obj.contains_key("reply")) {
            issues.push(e);
        }
    }
    if let Some(v) = obj.get("dream") {
        if let Err(e) = validate_dream(v) {
            issues.push(e);
        }
    }

    // On-page hygiene for rendered replies.
    if let Some(reply) = obj.get("reply").and_then(Value::as_str) {
        issues.extend(check_reply_jargon(reply));
    }

    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn body_stimulus_fields_include_senses_and_count_25() {
        assert_eq!(BODY_STIMULUS_FIELDS.len(), 25);
        assert!(BODY_STIMULUS_FIELDS.contains(&"senses"));
        assert!(is_body_stimulus_field("somatic_map"));
        assert!(!is_body_stimulus_field("activity"));
    }

    #[test]
    fn allowed_decision_keys_are_22() {
        assert_eq!(ALLOWED_DECISION_KEYS.len(), 22);
        assert!(ALLOWED_DECISION_KEYS.contains(&"need_deferral"));
        assert!(ALLOWED_DECISION_KEYS.contains(&"dream"));
        assert!(ALLOWED_DECISION_KEYS.contains(&"presentation"));
        assert!(ALLOWED_DECISION_KEYS.contains(&"focus"));
        assert!(ALLOWED_DECISION_KEYS.contains(&"stimulus"));
    }

    #[test]
    fn system_terms_match_lifecycle() {
        assert_eq!(SYSTEM_TERMS.len(), 25);
        assert!(SYSTEM_TERMS.contains(&"psychosomatic"));
        assert!(SYSTEM_TERMS.contains(&"salience"));
    }

    #[test]
    fn validate_body_check_shape() {
        let ok = validate_body_check(&json!({"ate": true, "slept": false, "sensation": "felt", "peaked": false})).unwrap();
        assert!(ok.ate && !ok.slept && ok.sensation == BodySensation::Felt && !ok.peaked);
        // Missing channel.
        assert!(validate_body_check(&json!({"ate": true, "slept": false, "sensation": "none"})).is_err());
        // Extra channel.
        assert!(validate_body_check(&json!({"ate": true, "slept": false, "sensation": "none", "peaked": false, "x": 1})).is_err());
        // Non-bool.
        assert!(validate_body_check(&json!({"ate": 1, "slept": false, "sensation": "none", "peaked": false})).is_err());
        assert!(validate_body_check(&json!({"ate": true, "slept": false, "sensation": "none", "peaked": 1})).is_err());
        // Bad sensation.
        assert!(validate_body_check(&json!({"ate": false, "slept": false, "sensation": "maybe", "peaked": false})).is_err());
        // Not an object.
        assert!(validate_body_check(&json!([])).is_err());
    }

    #[test]
    fn body_check_cross_checks_enforce_records() {
        let bc = BodyCheck { ate: false, slept: true, sensation: BodySensation::Felt, peaked: false };
        assert!(body_check_cross_checks(&bc, true, true, true, false).is_err()); // ate contradiction
        let bc = BodyCheck { ate: true, slept: true, sensation: BodySensation::None, peaked: false };
        assert!(body_check_cross_checks(&bc, true, false, false, false).is_err()); // slept without sleeping
        let bc = BodyCheck { ate: false, slept: false, sensation: BodySensation::Felt, peaked: false };
        assert!(body_check_cross_checks(&bc, false, false, false, false).is_err()); // felt without stimulus
        let bc = BodyCheck { ate: true, slept: true, sensation: BodySensation::Felt, peaked: false };
        assert!(body_check_cross_checks(&bc, true, true, true, false).is_ok());
        // peaked checked both ways against the recorded peak.
        let bc = BodyCheck { ate: true, slept: false, sensation: BodySensation::None, peaked: true };
        assert!(body_check_cross_checks(&bc, false, false, false, false).is_err()); // asserted without record
        assert!(body_check_cross_checks(&bc, false, false, false, true).is_ok());
        let bc = BodyCheck { ate: true, slept: false, sensation: BodySensation::None, peaked: false };
        assert!(body_check_cross_checks(&bc, false, false, false, true).is_err()); // recorded without assertion
    }

    #[test]
    fn appraisal_keys_and_range() {
        assert!(validate_appraisal(&json!({"interest": 80, "unease": 10})).is_ok());
        assert!(validate_appraisal(&json!({"hunger": 5})).is_err());
        assert!(validate_appraisal(&json!({"interest": 101})).is_err());
        assert!(validate_appraisal(&json!({"interest": "high"})).is_err());
        assert!(validate_appraisal(&json!([])).is_err());
    }

    #[test]
    fn need_deferral_requires_pressing_need_and_reason() {
        assert!(validate_need_deferral(&json!({"need": "hunger", "reason": "not hungry yet"})).is_ok());
        assert!(validate_need_deferral(&json!([{"need": "sleep_debt", "reason": "almost dawn"}])).is_ok());
        assert!(validate_need_deferral(&json!({"need": "thirst", "reason": "x"})).is_err());
        assert!(validate_need_deferral(&json!({"need": "hunger", "reason": "  "})).is_err());
        assert!(validate_need_deferral(&json!({"need": "hunger"})).is_err());
        assert!(validate_need_deferral(&json!(42)).is_err());
        assert!(validate_need_deferral(&json!([{"need": "hunger", "reason": "x"}, 5])).is_err());
    }

    #[test]
    fn goal_events_validation() {
        assert!(validate_goal_events(&json!({"g1": {"evidence": "she kept the promise", "choice": "pursued"}})).is_ok());
        assert!(validate_goal_events(&json!({"g1": {"evidence": "progress noted", "status": "active", "progress": "halfway"}})).is_ok());
        // Missing evidence.
        assert!(validate_goal_events(&json!({"g1": {"choice": "passed"}})).is_err());
        // Neither choice nor amendment.
        assert!(validate_goal_events(&json!({"g1": {"evidence": "x"}})).is_err());
        // Unknown field.
        assert!(validate_goal_events(&json!({"g1": {"evidence": "x", "choice": "pursued", "bogus": "y"}})).is_err());
        // Bad status / choice.
        assert!(validate_goal_events(&json!({"g1": {"evidence": "x", "status": "paused"}})).is_err());
        assert!(validate_goal_events(&json!({"g1": {"evidence": "x", "choice": "maybe"}})).is_err());
        // Non-string value.
        assert!(validate_goal_events(&json!({"g1": {"evidence": "x", "choice": 3}})).is_err());
        // Empty id / non-object change.
        assert!(validate_goal_events(&json!({"  ": {"evidence": "x", "choice": "pursued"}})).is_err());
        assert!(validate_goal_events(&json!({"g1": "pursued"})).is_err());
        assert!(validate_goal_events(&json!([])).is_err());
    }

    #[test]
    fn motivation_events_validation() {
        assert!(validate_motivation_events(&json!({"m1": {"evidence": "felt seen", "strength": 70}})).is_ok());
        assert!(validate_motivation_events(&json!({"m1": {"evidence": "e", "reason": "new drive", "status": "active"}})).is_ok());
        assert!(validate_motivation_events(&json!({"m1": {"strength": 70}})).is_err()); // no evidence
        assert!(validate_motivation_events(&json!({"m1": {"evidence": "e"}})).is_err()); // no change field
        assert!(validate_motivation_events(&json!({"m1": {"evidence": "e", "strength": 101}})).is_err());
        assert!(validate_motivation_events(&json!({"m1": {"evidence": "e", "strength": 50.5}})).is_err());
        assert!(validate_motivation_events(&json!({"m1": {"evidence": "e", "status": "paused"}})).is_err());
        assert!(validate_motivation_events(&json!({"m1": {"evidence": "e", "unknown": "x"}})).is_err());
    }

    #[test]
    fn plans_validation() {
        assert!(validate_plans(&json!([])).is_ok());
        assert!(validate_plans(&json!([{"id": "plan-1", "kind": "plan", "context": "later"}])).is_ok());
        assert!(validate_plans(&json!([{"id": "idle:x"}])).is_err());
        assert!(validate_plans(&json!([{"id": "  "}])).is_err());
        assert!(validate_plans(&json!([{"kind": "world"}])).is_ok());
        assert!(validate_plans(&json!([{"kind": "bogus"}])).is_err());
        assert!(validate_plans(&json!([{"context": 5}])).is_err());
        assert!(validate_plans(&json!([5])).is_err());
        assert!(validate_plans(&json!({})).is_err());
    }

    #[test]
    fn learning_validation() {
        assert!(validate_learning(&json!({"topic": "rain", "observation": "she dislikes sudden rain", "sources": ["evt-1"]})).is_ok());
        assert!(validate_learning(&json!({"topic": "rain", "observation": "x"})).is_ok());
        assert!(validate_learning(&json!({"topic": " ", "observation": "x"})).is_err());
        assert!(validate_learning(&json!({"topic": "rain"})).is_err());
        assert!(validate_learning(&json!({"topic": "rain", "observation": "x", "sources": ["ok", 3]})).is_err());
        assert!(validate_learning(&json!([])).is_err());
    }

    #[test]
    fn remember_validation() {
        let mem = json!({"id": "mem:1", "kind": "detailed", "summary": "The argument", "reason": "Matters", "cues": ["rain", "door"]});
        assert!(validate_remember(&mem).is_ok());
        assert!(validate_remember(&json!([mem.clone()])).is_ok());
        // Reserved dream: prefix.
        assert!(validate_remember(&json!({"id": "dream:abc", "summary": "s", "cues": ["c"]})).is_err());
        // Bad kind.
        assert!(validate_remember(&json!({"kind": "epic", "summary": "s", "cues": ["c"]})).is_err());
        // Missing summary / cues / reason.
        assert!(validate_remember(&json!({"cues": ["c"]})).is_err());
        assert!(validate_remember(&json!({"summary": "s"})).is_err());
        assert!(validate_remember(&json!({"summary": "s", "cues": ["c"], "reason": " "})).is_err());
        // Empty cues list.
        assert!(validate_remember(&json!({"summary": "s", "cues": []})).is_err());
        assert!(validate_remember(&json!({"summary": "s", "cues": ["  "]})).is_err());
        assert!(validate_remember(&json!([mem, 5])).is_err());
    }

    #[test]
    fn behavior_validation() {
        // Simple choice.
        assert!(validate_behavior(&json!({"choice": "inactive"}), false).is_ok());
        assert!(validate_behavior(&json!({"choice": "select", "branch": "social:check_in"}), false).is_ok());
        // Unknown choice / fields.
        assert!(validate_behavior(&json!({"choice": "dance"}), false).is_err());
        assert!(validate_behavior(&json!({"choice": "inactive", "bogus": 1}), false).is_err());
        // Outbound contact requires message + recipient and no reply.
        let contact = json!({"choice": "select", "branch": "contact", "recipient": "mira", "message": "hi"});
        assert!(validate_behavior(&contact, false).is_ok());
        assert!(validate_behavior(&contact, true).is_err());
        let no_msg = json!({"choice": "select", "branch": "contact", "recipient": "mira"});
        assert!(validate_behavior(&no_msg, false).is_err());
        let not_contact = json!({"choice": "refuse", "message": "hi"});
        assert!(validate_behavior(&not_contact, false).is_err());
        // request_choice and delivery_id rules.
        assert!(validate_behavior(&json!({"choice": "inactive", "request_choice": "accept"}), false).is_ok());
        assert!(validate_behavior(&json!({"choice": "inactive", "request_choice": "maybe"}), false).is_err());
        assert!(validate_behavior(&json!({"choice": "withdraw", "delivery_id": "d-1"}), false).is_ok());
        assert!(validate_behavior(&json!({"choice": "select", "branch": "x", "delivery_id": "d-1"}), false).is_err());
        // Bad branch identifier.
        assert!(validate_behavior(&json!({"choice": "select", "branch": "not an id"}), false).is_err());
    }

    #[test]
    fn dream_validation() {
        assert!(validate_dream(&json!({"scene": "A red door in fog."})).is_ok());
        let full = json!({"scene": "s".repeat(10), "fragment": "the door opened", "cues": ["door", "fog"], "mood": {"dread": 80}});
        assert!(validate_dream(&full).is_ok());
        assert!(validate_dream(&json!({"scene": " "})).is_err());
        assert!(validate_dream(&json!({"scene": "x".repeat(2001)})).is_err());
        assert!(validate_dream(&json!({"fragment": "f", "cues": ["c"]})).is_err()); // missing scene
        assert!(validate_dream(&json!({"scene": "s", "cues": ["c"]})).is_err()); // cues without fragment
        assert!(validate_dream(&json!({"scene": "s", "fragment": "f", "cues": []})).is_err());
        assert!(validate_dream(&json!({"scene": "s", "fragment": "f", "cues": ["c"], "mood": {"a": 1, "b": 2}})).is_err());
        assert!(validate_dream(&json!({"scene": "s", "mood": {"dread": 0}})).is_err());
        assert!(validate_dream(&json!({"scene": "s", "bogus": 1})).is_err());
        assert!(validate_dream(&json!([])).is_err());
    }

    #[test]
    fn misplaced_stimulus_fields_detected_in_three_locations() {
        // Root-level body field.
        let d = json!({"id": "e1", "pain": 50});
        assert_eq!(misplaced_stimulus_fields(&d), vec!["pain".to_string()]);
        // Top-level stimulus object.
        let d = json!({"id": "e1", "stimulus": {"pain": 10, "activity": "resting", "note": "ok"}});
        let mut m = misplaced_stimulus_fields(&d);
        m.sort();
        assert_eq!(m, vec!["activity".to_string(), "pain".to_string()]);
        // Directly under experience (food_intake is allowed there).
        let d = json!({"id": "e1", "experience": {"food_intake": 30, "senses": {}, "activity": "awake"}});
        let mut m = misplaced_stimulus_fields(&d);
        m.sort();
        assert_eq!(m, vec!["activity".to_string(), "senses".to_string()]);
        // Clean decision.
        let d = json!({"id": "e1", "experience": {"stimulus": {"hunger": 10}, "food_intake": 5}});
        assert!(misplaced_stimulus_fields(&d).is_empty());
    }

    #[test]
    fn behavior_timer_reply_ban() {
        let event = json!({"trigger": "behavior_timer"});
        let trigger = event.get("trigger").and_then(Value::as_str);
        assert!(check_behavior_timer_reply(trigger, &json!({"reply": "hi"})).is_err());
        assert!(check_behavior_timer_reply(trigger, &json!({"action": "stretches"})).is_ok());
        assert!(check_behavior_timer_reply(Some("other"), &json!({"reply": "hi"})).is_ok());
        assert!(check_behavior_timer_reply(None, &json!({"reply": "hi"})).is_ok());
    }

    #[test]
    fn behavior_timer_presentation_says_ban() {
        let event = json!({"trigger": "behavior_timer"});
        let trigger = event.get("trigger").and_then(Value::as_str);
        // presentation.says on behavior_timer -> banned.
        assert!(check_behavior_timer_reply(trigger, &json!({"presentation": {"says": "hello"}})).is_err());
        // Empty says is fine.
        assert!(check_behavior_timer_reply(trigger, &json!({"presentation": {"says": ""}})).is_ok());
        // presentation without says is fine.
        assert!(check_behavior_timer_reply(trigger, &json!({"presentation": {"does": "stretches"}})).is_ok());
        // Non-behavior_timer with says is fine.
        assert!(check_behavior_timer_reply(Some("incoming"), &json!({"presentation": {"says": "hi"}})).is_ok());
    }

    #[test]
    fn validate_presentation_keys() {
        // Valid split keys pass.
        assert!(validate_presentation(&json!({"does": "nods", "emotion": "calm", "tell": "sighs", "says": "hi"})).is_ok());
        // Empty presentation passes.
        assert!(validate_presentation(&json!({})).is_ok());
        // `feels` is rejected (legacy alias, never in contract).
        assert!(validate_presentation(&json!({"feels": "sad"})).is_err());
        // Unknown key rejected.
        assert!(validate_presentation(&json!({"thinks": "hmm"})).is_err());
        // Non-string value rejected.
        assert!(validate_presentation(&json!({"says": 42})).is_err());
        // Non-object rejected.
        assert!(validate_presentation(&json!("text")).is_err());
    }

    #[test]
    fn validate_decision_with_presentation_passes() {
        let decision = json!({
            "id": "evt-1",
            "presentation": {"does": "nods", "emotion": "warm", "tell": "smiles", "says": "Hey there."},
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}
        });
        let ctx = DecisionContext::new();
        assert!(validate_decision(&decision, &ctx).is_empty());
    }

    #[test]
    fn validate_decision_rejects_feels_in_presentation() {
        let decision = json!({
            "id": "evt-1",
            "presentation": {"feels": "sad"},
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}
        });
        let ctx = DecisionContext::new();
        let issues = validate_decision(&decision, &ctx);
        assert!(issues.iter().any(|i| i.contains("presentation") && i.contains("feels")), "{issues:?}");
    }

    #[test]
    fn validate_decision_behavior_timer_rejects_presentation_says() {
        let decision = json!({
            "id": "evt-1",
            "presentation": {"does": "stretches", "says": "hello"},
            "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}
        });
        let event = json!({"trigger": "behavior_timer"});
        let ctx = DecisionContext { event: Some(&event), ..DecisionContext::new() };
        let issues = validate_decision(&decision, &ctx);
        assert!(issues.iter().any(|i| i.contains("presentation.says")), "{issues:?}");
    }

    #[test]
    fn forbidden_tokens_and_jargon_checks() {
        let issues = check_forbidden_tokens("hello [INST] world");
        assert_eq!(issues.len(), 1);
        assert!(check_forbidden_tokens("clean text").is_empty());
        let jargon = check_reply_jargon("my polyvagal state is ventral_grounded, Z3 tight");
        assert!(jargon.iter().any(|j| j.contains("polyvagal")));
        assert!(jargon.iter().any(|j| j.contains("Z3") || j.contains(r"\bZ[1-6]\b")));
        assert!(check_reply_jargon("a perfectly in-voice line").is_empty());
    }

    #[test]
    fn consistency_violation_detects_system_terms() {
        let request = json!({"tick": {"psychosomatic_snapshot": {"autonomic_state": {"stress": 0, "arousal": 0}, "affective_state": {"emotions": {"calm": 50}}}}});
        assert_eq!(character_consistency_violation(&request, "my salience is high"), Some("off_page_matrix"));
        assert_eq!(character_consistency_violation(&request, "the somatic_map shows"), Some("off_page_matrix"));
        assert_eq!(character_consistency_violation(&request, "just a normal line"), None);
    }

    #[test]
    fn consistency_violation_reactive_anti_concession() {
        let request = json!({"tick": {"psychosomatic_snapshot": {
            "autonomic_state": {"cognitive_regime": "reactive", "stress": 55, "arousal": 10},
            "affective_state": {"emotions": {"anger": 80}}}}});
        assert_eq!(
            character_consistency_violation(&request, "You're right, I was wrong."),
            Some("reactive_anti_concession")
        );
        // Moderate pressure keeps expressive choice: a constrained band may concede (cb4e725).
        let constrained = json!({"tick": {"psychosomatic_snapshot": {
            "autonomic_state": {"pressure_band": "constrained", "stress": 55, "arousal": 10},
            "affective_state": {"emotions": {"anger": 80}}}}});
        assert_eq!(character_consistency_violation(&constrained, "You're right, I was wrong."), None);
        // Below the acute floor the concession is allowed.
        let calm = json!({"tick": {"psychosomatic_snapshot": {
            "autonomic_state": {"stress": 10, "arousal": 5},
            "affective_state": {"emotions": {"calm": 60}}}}});
        assert_eq!(character_consistency_violation(&calm, "You're right, fair enough."), None);
    }

    #[test]
    fn felt_emotion_never_vetoes_word_choice() {
        // Simulacra e29e2b7: bodily signals stay separate from character choices,
        // so asserting a feeling against the dominant emotion is allowed.
        let request = json!({"tick": {"psychosomatic_snapshot": {
            "autonomic_state": {"stress": 0, "arousal": 0},
            "affective_state": {"emotions": {"joy": 90}}}}});
        assert_eq!(character_consistency_violation(&request, "I'm devastated, heartbroken."), None);
    }

    #[test]
    fn validate_decision_minimal_valid() {
        let decision = json!({"id": "evt-1", "action": "sits", "outcome": "waits", "body_check": {"ate": false, "slept": false, "sensation": "none", "peaked": false}});
        let ctx = DecisionContext::new();
        assert!(validate_decision(&decision, &ctx).is_empty());
    }

    #[test]
    fn validate_decision_collects_issues() {
        let decision = json!({
            "id": "evt-1",
            "pain": 50,                         // misplaced stimulus field
            "bogus_key": 1,                     // unknown key
            "reply": "my polyvagal state",      // jargon
            "plans": [5],                       // bad plans
            "appraisal": {"interest": 200},     // out of range
            "remember": {"summary": "s"},       // missing cues
        });
        let event = json!({"trigger": "behavior_timer"});
        let ctx = DecisionContext { event: Some(&event), ..DecisionContext::new() };
        // behavior_timer + reply -> ban fires too.
        let issues = validate_decision(&decision, &ctx);
        let joined = issues.join("\n");
        assert!(joined.contains("misplaced stimulus fields"), "{joined}");
        assert!(joined.contains("Unexpected decision keys: bogus_key"), "{joined}");
        assert!(joined.contains("behavior contact"), "{joined}");
        assert!(joined.contains("plans"), "{joined}");
        assert!(joined.contains("Appraisal interest"), "{joined}");
        assert!(joined.contains("recall cue"), "{joined}");
        assert!(joined.contains("Jargon leak"), "{joined}");
        assert!(joined.contains("body_check"), "{joined}");
    }

    #[test]
    fn validate_decision_body_check_cross_checks() {
        let mut decision = json!({"id": "e", "body_check": {"ate": false, "slept": false, "sensation": "felt", "peaked": false},
                                  "experience": {"stimulus": {"pain": 10}}});
        // sensation "felt" is fine here because a bodily field exists.
        let ctx = DecisionContext::new();
        assert!(validate_decision(&decision, &ctx).is_empty());
        // Without the bodily field, "felt" fails.
        decision["experience"] = json!({"stimulus": {"note": "x"}});
        let issues = validate_decision(&decision, &ctx);
        assert!(issues.iter().any(|i| i.contains("without a bodily field")), "{issues:?}");
    }
}
