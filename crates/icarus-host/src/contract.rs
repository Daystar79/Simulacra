//! Authoritative Simulacra decision contract and GBNF grammar.
//!
//! Port of `icarus/contract.py`.

use lazy_static::lazy_static;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Canonical GBNF grammar for llama.cpp constrained decoding, embedded at
/// compile time from `gbnf/golem_decision.gbnf` (identical to what
/// `render_golem_decision_gbnf()` produces in the Python source).
pub const GOLEM_DECISION_GBNF: &str = include_str!("../gbnf/golem_decision.gbnf");

/// Fields of the `presentation` object: observable action, visible
/// emotion, somatic tell, and spoken words. `says` may span paragraphs;
/// the runtime renders the rest.
pub const PRESENTATION_FIELDS: &[&str] = &["does", "emotion", "tell", "says"];

lazy_static! {
    pub static ref ALLOWED_DECISION_KEYS: HashSet<&'static str> = {
        [
            "id",
            "character_id",
            "action",
            "outcome",
            "reply",
            "body_check",
            "appraisal",
            "experience",
            "activity",
            "behavior",
            "goal_events",
            "motivation_events",
            "plans",
            "learning",
            "remember",
            "dialect",
            "dream",
            "notebook",
            "need_deferral",
            "presentation",
            "focus",
        ]
        .into_iter()
        .collect()
    };
    /// Fields of the `presentation` object: observable action, visible
    /// emotion, somatic tell, and spoken words. `says` may span paragraphs;
    /// the runtime renders the rest.

    pub static ref VALID_APPRAISAL_KEYS: HashSet<&'static str> =
        ["interest", "attraction", "disgust", "unease", "uncertainty"].into_iter().collect();
    pub static ref VALID_ACTIVITY_OPS: HashSet<&'static str> =
        ["start", "complete", "extend", "interrupt", "resume"].into_iter().collect();
    pub static ref VALID_REMEMBER_KINDS: HashSet<&'static str> =
        ["detailed", "footnote", "dream"].into_iter().collect();
    pub static ref VALID_PRESSING_NEEDS: &'static [&'static str] =
        &["sleep_debt", "hunger", "fatigue"];
    pub static ref VALID_BEHAVIOR_CHOICES: HashSet<&'static str> = [
        "select", "continue", "interrupt", "refuse", "defer", "withdraw", "propose", "inactive",
    ]
    .into_iter()
    .collect();
    pub static ref VALID_GOAL_FIELDS: HashSet<&'static str> =
        ["progress", "motivation", "objective", "commitment", "status", "horizon"]
            .into_iter()
            .collect();
    pub static ref VALID_GOAL_STATUSES: HashSet<&'static str> =
        ["blocked", "abandoned", "dormant", "active", "completed"].into_iter().collect();
    pub static ref VALID_GOAL_CHOICES: HashSet<&'static str> =
        ["prevented", "passed", "pursued"].into_iter().collect();
    pub static ref VALID_MOTIVATION_FIELDS: HashSet<&'static str> =
        ["strength", "status", "reason"].into_iter().collect();
    pub static ref VALID_MOTIVATION_STATUSES: HashSet<&'static str> =
        ["dormant", "active", "abandoned"].into_iter().collect();

    /// Mirrors Simulacra scripts/golem_loop_modules/lifecycle.py BODY_STIMULUS_FIELDS.
    pub static ref BODY_STIMULUS_FIELDS: HashSet<&'static str> = [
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
        "physical_pleasure",
        "social_comfort",
        "playful_stimulation",
        "visceral_comfort",
        "sexual_pleasure",
        "sexual_arousal",
        "tactile_contact",
        "thermal_contact",
        "musculoskeletal_soreness",
        "ocular_fatigue",
        "headache",
        "somatic_map",
        "emotions",
        "senses",
        "memory_cues",
    ]
    .into_iter()
    .collect();

    /// Mirrors Simulacra scripts/golem_somatic.py REGION_ZONE (76 anatomical regions).
    pub static ref REGION_ZONE: HashMap<&'static str, &'static str> = {
        let mut m = HashMap::new();
        let entries: &[(&str, &str)] = &[
            ("scalp", "Z1_Cranial_Ocular"), ("head", "Z1_Cranial_Ocular"),
            ("face", "Z1_Cranial_Ocular"), ("forehead", "Z1_Cranial_Ocular"),
            ("temple", "Z1_Cranial_Ocular"), ("brow", "Z1_Cranial_Ocular"),
            ("eyelid", "Z1_Cranial_Ocular"), ("eye", "Z1_Cranial_Ocular"),
            ("ear", "Z1_Cranial_Ocular"), ("nose", "Z1_Cranial_Ocular"),
            ("cheek", "Z1_Cranial_Ocular"), ("jaw", "Z1_Cranial_Ocular"),
            ("mouth", "Z1_Cranial_Ocular"), ("lip", "Z1_Cranial_Ocular"),
            ("tongue", "Z1_Cranial_Ocular"), ("teeth", "Z1_Cranial_Ocular"),
            ("neck", "Z2_Vocal_Cervical"), ("nape", "Z2_Vocal_Cervical"),
            ("throat", "Z2_Vocal_Cervical"), ("larynx", "Z2_Vocal_Cervical"),
            ("chest", "Z3_Thoracic_Respiratory"), ("breast", "Z3_Thoracic_Respiratory"),
            ("nipple", "Z3_Thoracic_Respiratory"), ("areola", "Z3_Thoracic_Respiratory"),
            ("sternum", "Z3_Thoracic_Respiratory"), ("collarbone", "Z3_Thoracic_Respiratory"),
            ("ribs", "Z3_Thoracic_Respiratory"), ("lungs", "Z3_Thoracic_Respiratory"),
            ("heart", "Z3_Thoracic_Respiratory"), ("diaphragm", "Z3_Thoracic_Respiratory"),
            ("shoulder_blade", "Z3_Thoracic_Respiratory"), ("upper_back", "Z3_Thoracic_Respiratory"),
            ("back", "Z3_Thoracic_Respiratory"),
            ("abdomen", "Z4_Abdominal_Visceral"), ("lower_abdomen", "Z4_Abdominal_Visceral"),
            ("stomach", "Z4_Abdominal_Visceral"), ("gut", "Z4_Abdominal_Visceral"),
            ("solar_plexus", "Z4_Abdominal_Visceral"), ("flank", "Z4_Abdominal_Visceral"),
            ("lower_back", "Z4_Abdominal_Visceral"),
            ("pelvis", "Z5_Pelvic_Kinesthetic"), ("hip", "Z5_Pelvic_Kinesthetic"),
            ("groin", "Z5_Pelvic_Kinesthetic"), ("genitals", "Z5_Pelvic_Kinesthetic"),
            ("pelvic_floor", "Z5_Pelvic_Kinesthetic"), ("perineum", "Z5_Pelvic_Kinesthetic"),
            ("clitoris", "Z5_Pelvic_Kinesthetic"), ("labia", "Z5_Pelvic_Kinesthetic"),
            ("vagina", "Z5_Pelvic_Kinesthetic"), ("penis", "Z5_Pelvic_Kinesthetic"),
            ("scrotum", "Z5_Pelvic_Kinesthetic"), ("bladder", "Z5_Pelvic_Kinesthetic"),
            ("buttock", "Z5_Pelvic_Kinesthetic"), ("tailbone", "Z5_Pelvic_Kinesthetic"),
            ("shoulder", "Z6_Peripheral_Grounding"), ("upper_arm", "Z6_Peripheral_Grounding"),
            ("elbow", "Z6_Peripheral_Grounding"), ("forearm", "Z6_Peripheral_Grounding"),
            ("wrist", "Z6_Peripheral_Grounding"), ("hand", "Z6_Peripheral_Grounding"),
            ("palm", "Z6_Peripheral_Grounding"), ("knuckle", "Z6_Peripheral_Grounding"),
            ("fingertip", "Z6_Peripheral_Grounding"), ("finger", "Z6_Peripheral_Grounding"),
            ("thumb", "Z6_Peripheral_Grounding"), ("thigh", "Z6_Peripheral_Grounding"),
            ("inner_thigh", "Z6_Peripheral_Grounding"), ("knee", "Z6_Peripheral_Grounding"),
            ("shin", "Z6_Peripheral_Grounding"), ("calf", "Z6_Peripheral_Grounding"),
            ("ankle", "Z6_Peripheral_Grounding"), ("foot", "Z6_Peripheral_Grounding"),
            ("arch", "Z6_Peripheral_Grounding"), ("heel", "Z6_Peripheral_Grounding"),
            ("sole", "Z6_Peripheral_Grounding"), ("toe", "Z6_Peripheral_Grounding"),
        ];
        for (k, v) in entries {
            m.insert(*k, *v);
        }
        m
    };

    pub static ref UNPREFIXED_ONLY_LOCATIONS: HashSet<&'static str> =
        ["skin", "whole_body"].into_iter().collect();

    /// Mirrors Simulacra scripts/golem_loop_modules/lifecycle.py SYSTEM_TERMS.
    pub static ref SYSTEM_TERMS: &'static [&'static str] = &[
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

    /// Mirrors Simulacra scripts/golem_voice.py GOLEM_TELEMETRY_BLEED (including the 7 regulatory hormones).
    pub static ref TELEMETRY_BLEED_TERMS: &'static [&'static str] = &[
        "adrenaline",
        "arousal level",
        "autonomic",
        "cognitive regime",
        "constrained deliberative",
        "constrained_deliberative",
        "cortisol",
        "dopamine",
        "endocrine",
        "endorphins",
        "energy expenditure",
        "melatonin",
        "musculoskeletal",
        "ocular fatigue",
        "ocular strain",
        "oxytocin",
        "peripheral perfusion",
        "playful stimulation",
        "polyvagal",
        "postural bracing",
        "pressure band",
        "pressure_band",
        "priority arbitration",
        "psychosomatic",
        "register shift",
        "salience score",
        "serotonin",
        "sleep debt",
        "social comfort",
        "somatic",
        "vasopressin",
        "visceral comfort",
    ];
}

/// Returns true if `location` is a valid Simulacra somatic_map key.
pub fn is_valid_somatic_location(location: &str) -> bool {
    if location.is_empty() {
        return false;
    }
    if UNPREFIXED_ONLY_LOCATIONS.contains(location) {
        return true;
    }
    if REGION_ZONE.contains_key(location) {
        return true;
    }
    if let Some(base) = location.strip_prefix("left_") {
        return REGION_ZONE.contains_key(base);
    }
    if let Some(base) = location.strip_prefix("right_") {
        return REGION_ZONE.contains_key(base);
    }
    false
}

/// Renders the canonical GBNF grammar for llama.cpp constrained Simulacra
/// decisions. The grammar is embedded verbatim via `include_str!`.
pub fn render_golem_decision_gbnf() -> &'static str {
    GOLEM_DECISION_GBNF
}

/// B6: the turn type a packet describes, selected by the packet (never by the
/// model). Drives turn-scoped schemas in the grammar, validation, and prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TurnType {
    Incoming,
    Behavior,
    Reading,
    Sleep,
    ContactResponse,
}

/// Keys every turn schema carries: host-filled identifiers plus her signed
/// body_check (three fixed fields, no prose — never derived).
pub const COMMON_TURN_KEYS: &[&str] = &["id", "character_id", "body_check"];

/// B6: turn-scoped decision keys beyond the common ones.
pub fn allowed_keys_for(turn: TurnType) -> &'static [&'static str] {
    match turn {
        TurnType::Incoming => &[
            "presentation", "appraisal", "experience", "remember", "need_deferral",
            "goal_events", "motivation_events", "plans", "dialect", "action", "outcome", "focus",
        ],
        TurnType::Behavior => &[
            "behavior", "action", "outcome", "activity", "need_deferral",
            "goal_events", "motivation_events", "plans", "dialect", "focus",
        ],
        TurnType::Reading => &[
            "action", "outcome", "activity", "learning", "notebook",
            "goal_events", "motivation_events", "plans", "focus",
        ],
        TurnType::Sleep => &["activity", "dream", "need_deferral", "focus"],
        TurnType::ContactResponse => &[
            "presentation", "outcome", "appraisal", "behavior",
            "goal_events", "motivation_events", "plans", "dialect", "focus",
        ],
    }
}

/// Classifies a pending-request payload into its turn type (B6).
pub fn turn_type_of(payload: &Value) -> TurnType {
    let event = payload
        .get("event")
        .or_else(|| payload.pointer("/dynamic_turn/event"))
        .cloned()
        .unwrap_or(Value::Null);
    let trigger = event.get("trigger").and_then(Value::as_str).unwrap_or("");
    if trigger == "behavior_timer" || simulacra_loop::projection::plain::is_behavior_timer_event(&event) {
        return TurnType::Behavior;
    }
    let kind = simulacra_loop::projection::plain::event_kind_of(&event).unwrap_or_default();
    let activity = payload
        .pointer("/activity/state")
        .or_else(|| payload.pointer("/dynamic_turn/activity/state"))
        .or_else(|| payload.pointer("/tick/next_history/activity"))
        .or_else(|| payload.pointer("/dynamic_turn/tick/next_history/activity"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let has_dream_opportunity = payload
        .get("dream_opportunity")
        .or_else(|| payload.pointer("/dynamic_turn/dream_opportunity"))
        .map(|v| !v.is_null())
        .unwrap_or(false);
    let has_waking_dream = payload
        .get("waking_dream")
        .or_else(|| payload.pointer("/dynamic_turn/waking_dream"))
        .map(|v| !v.is_null())
        .unwrap_or(false);
    if activity == "sleeping" || kind == "sleep" || has_dream_opportunity || has_waking_dream {
        return TurnType::Sleep;
    }
    let reading = payload.get("reading").or_else(|| payload.pointer("/dynamic_turn/reading"));
    if reading.map(|r| r.is_object() && r.get("chunk_index").is_some()).unwrap_or(false) {
        return TurnType::Reading;
    }
    if event.get("request_id").is_some() {
        return TurnType::ContactResponse;
    }
    TurnType::Incoming
}

/// GBNF fragment for one decision key.
fn gbnf_pair_fragment(key: &str) -> String {
    match key {
        "id" | "character_id" | "action" | "outcome" | "reply" => format!("\"\\\"{key}\\\"\" ws \":\" ws string"),
        "body_check" => "\"\\\"body_check\\\"\" ws \":\" ws body-check-obj".to_string(),
        "appraisal" => "\"\\\"appraisal\\\"\" ws \":\" ws appraisal-obj".to_string(),
        "activity" => "\"\\\"activity\\\"\" ws \":\" ws activity-obj".to_string(),
        "behavior" => "\"\\\"behavior\\\"\" ws \":\" ws behavior-obj".to_string(),
        "presentation" => "\"\\\"presentation\\\"\" ws \":\" ws presentation-obj".to_string(),
        "experience" => "\"\\\"experience\\\"\" ws \":\" ws experience-obj".to_string(),
        "learning" => "\"\\\"learning\\\"\" ws \":\" ws object".to_string(),
        "goal_events" => "\"\\\"goal_events\\\"\" ws \":\" ws goal-events-obj".to_string(),
        "motivation_events" => "\"\\\"motivation_events\\\"\" ws \":\" ws motivation-events-obj".to_string(),
        "remember" => "\"\\\"remember\\\"\" ws \":\" ws ( remember-obj | remember-arr )".to_string(),
        "need_deferral" => "\"\\\"need_deferral\\\"\" ws \":\" ws ( need-deferral-obj | need-deferral-arr )".to_string(),
        "plans" => "\"\\\"plans\\\"\" ws \":\" ws array".to_string(),
        "dialect" | "dream" | "notebook" => format!("\"\\\"{key}\\\"\" ws \":\" ws value"),
        other => format!("\"\\\"{other}\\\"\" ws \":\" ws value"),
    }
}

const GBNF_SHARED_RULES: &str = r#"
body-check-obj ::= "{" ws "\"ate\"" ws ":" ws boolean ws "," ws "\"slept\"" ws ":" ws boolean ws "," ws "\"sensation\"" ws ":" ws sensation-val ws "}"
sensation-val  ::= "\"none\"" | "\"felt\""

appraisal-obj  ::= "{" ws ( appraisal-pair ( ws "," ws appraisal-pair )* )? ws "}"
appraisal-pair ::= appraisal-key ws ":" ws number
appraisal-key  ::= "\"interest\"" | "\"attraction\"" | "\"disgust\"" | "\"unease\"" | "\"uncertainty\""

activity-obj   ::= "{" ws "\"op\"" ws ":" ws activity-op ( ws "," ws pair )* ws "}"
activity-op    ::= "\"start\"" | "\"complete\"" | "\"extend\"" | "\"interrupt\"" | "\"resume\""

behavior-obj   ::= "{" ws "\"choice\"" ws ":" ws behavior-choice ( ws "," ws pair )* ws "}"
behavior-choice ::= "\"select\"" | "\"continue\"" | "\"interrupt\"" | "\"refuse\"" | "\"defer\"" | "\"withdraw\"" | "\"propose\"" | "\"inactive\""

presentation-obj  ::= "{" ws ( presentation-pair ( ws "," ws presentation-pair )* )? ws "}"
presentation-pair ::= "\"does\"" ws ":" ws single-line-string | "\"emotion\"" ws ":" ws single-line-string | "\"tell\"" ws ":" ws single-line-string | "\"says\"" ws ":" ws string

need-deferral-arr ::= "[" ws ( need-deferral-obj ( ws "," ws need-deferral-obj )* )? ws "]"
need-deferral-obj ::= "{" ws "\"need\"" ws ":" ws pressing-need-val ws "," ws "\"reason\"" ws ":" ws string ws "}"
pressing-need-val ::= "\"sleep_debt\"" | "\"hunger\"" | "\"fatigue\""

remember-arr   ::= "[" ws ( remember-obj ( ws "," ws remember-obj )* )? ws "]"
remember-obj   ::= "{" ws ( remember-pair ( ws "," ws remember-pair )* )? ws "}"
remember-pair  ::= "\"id\"" ws ":" ws string | "\"kind\"" ws ":" ws remember-kind | "\"summary\"" ws ":" ws string | "\"reason\"" ws ":" ws string | "\"cues\"" ws ":" ws ( string | string-arr ) | "\"at\"" ws ":" ws string | "\"emotional_intensity\"" ws ":" ws number | "\"physical_intensity\"" ws ":" ws number | "\"remember_by_choice\"" ws ":" ws boolean
remember-kind  ::= "\"detailed\"" | "\"footnote\"" | "\"dream\""

experience-obj  ::= "{" ws ( experience-pair ( ws "," ws experience-pair )* )? ws "}"
experience-pair ::= "\"stimulus\"" ws ":" ws object | "\"appraisal\"" ws ":" ws appraisal-obj | "\"food_intake\"" ws ":" ws number | "\"summary\"" ws ":" ws string | "\"note\"" ws ":" ws string

goal-events-obj  ::= "{" ws ( goal-event-pair ( ws "," ws goal-event-pair )* )? ws "}"
goal-event-pair  ::= string ws ":" ws goal-event-entry
goal-event-entry ::= "{" ws "\"evidence\"" ws ":" ws nonempty-string ws "," ws goal-field-pair ( ws "," ws goal-field-pair )* ws "}"
goal-field-pair  ::= "\"choice\"" ws ":" ws goal-choice | "\"status\"" ws ":" ws goal-status | "\"progress\"" ws ":" ws string | "\"motivation\"" ws ":" ws string | "\"objective\"" ws ":" ws string | "\"commitment\"" ws ":" ws string | "\"horizon\"" ws ":" ws string
goal-choice      ::= "\"pursued\"" | "\"passed\"" | "\"prevented\""
goal-status      ::= "\"active\"" | "\"blocked\"" | "\"abandoned\"" | "\"dormant\"" | "\"completed\""

motivation-events-obj  ::= "{" ws ( motivation-event-pair ( ws "," ws motivation-event-pair )* )? ws "}"
motivation-event-pair  ::= string ws ":" ws motivation-event-entry
motivation-event-entry ::= "{" ws "\"evidence\"" ws ":" ws nonempty-string ws "," ws motivation-field-pair ( ws "," ws motivation-field-pair )* ws "}"
motivation-field-pair  ::= "\"reason\"" ws ":" ws string | "\"strength\"" ws ":" ws number | "\"status\"" ws ":" ws motivation-status
motivation-status      ::= "\"active\"" | "\"dormant\"" | "\"abandoned\""

string-arr     ::= "[" ws ( string ( ws "," ws string )* )? ws "]"

object         ::= "{" ws ( pair ( ws "," ws pair )* )? ws "}"
pair           ::= string ws ":" ws value

array          ::= "[" ws ( value ( ws "," ws value )* )? ws "]"

boolean        ::= "true" | "false"
value          ::= object | array | string | number | boolean | "null"

single-line-string ::= "\"" ( [^"\\\x7F\x00-\x1F] | "\\" ( ["\\/bft] | "u" [0-9a-fA-F]{4} ) )* "\""
nonempty-string    ::= "\"" ( [^"\\\x7F\x00-\x1F] | "\\" ( ["\\/bfnrt] | "u" [0-9a-fA-F]{4} ) )+ "\""
string         ::= "\"" ( [^"\\\x7F\x00-\x1F] | "\\" ( ["\\/bfnrt] | "u" [0-9a-fA-F]{4} ) )* "\""
number         ::= "-"? ( "0" | [1-9] [0-9]* ) ( "." [0-9]+ )? ( [eE] [+-]? [0-9]+ )?
ws             ::= [ \t\n\r]?
"#;

/// B6: renders the turn-scoped GBNF grammar. A turn's grammar can only emit
/// that turn's fields; `id` is optional because the host fills it.
/// For `TurnType::Incoming`, a non-empty `presentation` object is required by
/// grammar (silent beats via `does`/`emotion`/`tell` remain fully allowed —
/// agency stays with the character).
pub fn render_turn_gbnf(turn: TurnType) -> String {
    let mut keys: Vec<&str> = COMMON_TURN_KEYS.to_vec();
    keys.extend(allowed_keys_for(turn));
    if turn == TurnType::Incoming {
        let non_pres_pairs: Vec<String> = keys
            .iter()
            .filter(|k| **k != "presentation")
            .map(|k| gbnf_pair_fragment(k))
            .collect();
        let pres_shared = GBNF_SHARED_RULES.replace(
            r#"presentation-obj  ::= "{" ws ( presentation-pair ( ws "," ws presentation-pair )* )? ws "}""#,
            r#"presentation-obj  ::= "{" ws presentation-pair ( ws "," ws presentation-pair )* ws "}""#,
        );
        return format!(
            "# Turn-scoped GBNF for {turn:?}.\nroot           ::= ws decision-obj ws\ndecision-obj   ::= \"{{\" ws ( decision-pair ( ws \",\" ws decision-pair )* ws \",\" ws )? \"\\\"presentation\\\"\" ws \":\" ws presentation-obj ( ws \",\" ws decision-pair )* ws \"}}\"\ndecision-pair  ::= {}\n{}",
            non_pres_pairs.join(" | "),
            pres_shared
        );
    }
    let pairs: Vec<String> = keys.iter().map(|k| gbnf_pair_fragment(k)).collect();
    format!(
        "# Turn-scoped GBNF for {turn:?}.\nroot           ::= ws decision-obj ws\ndecision-obj   ::= \"{{\" ws ( decision-pair ( ws \",\" ws decision-pair )* )? ws \"}}\"\ndecision-pair  ::= {}\n{}",
        pairs.join(" | "),
        GBNF_SHARED_RULES
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_zone_has_76_regions() {
        assert_eq!(REGION_ZONE.len(), 76);
    }

    #[test]
    fn valid_somatic_locations() {
        assert!(is_valid_somatic_location("skin"));
        assert!(is_valid_somatic_location("whole_body"));
        assert!(is_valid_somatic_location("heart"));
        assert!(is_valid_somatic_location("left_hand"));
        assert!(is_valid_somatic_location("right_foot"));
        assert!(!is_valid_somatic_location(""));
        assert!(!is_valid_somatic_location("left_"));
        assert!(!is_valid_somatic_location("left_brain")); // brain is not a region
        assert!(is_valid_somatic_location("toe"));
    }

    #[test]
    fn turn_grammars_are_scoped_per_turn() {
        use TurnType::*;
        let reading = render_turn_gbnf(Reading);
        assert!(reading.contains("learning"), "reading turn has learning");
        assert!(reading.contains("notebook"));
        assert!(!reading.contains("behavior-obj) |"), "reading grammar cannot emit behavior");
        assert!(!reading.contains("presentation-obj) |"), "reading grammar cannot emit presentation");
        assert!(reading.contains("body-check-obj"), "every turn carries body_check");

        let incoming = render_turn_gbnf(Incoming);
        assert!(incoming.contains("presentation-obj"));
        let incoming_pairs = incoming.lines().find(|l| l.starts_with("decision-pair")).unwrap();
        assert!(!incoming_pairs.contains("\\\"dream\\\""), "incoming grammar cannot emit top-level dream: {incoming_pairs}");
        assert!(incoming_pairs.contains("goal-events-obj"), "incoming grammar allows goal_events");
        assert!(incoming_pairs.contains("motivation-events-obj"), "incoming grammar allows motivation_events");
        assert!(incoming_pairs.contains("need-deferral-obj"), "incoming grammar constrains need_deferral");
        assert!(incoming_pairs.contains("remember-obj"), "incoming grammar constrains remember");
        assert!(incoming_pairs.contains("experience-obj"), "incoming grammar constrains experience");
        assert!(incoming.contains("pressing-need-val ::= \"\\\"sleep_debt\\\"\" | \"\\\"hunger\\\"\" | \"\\\"fatigue\\\"\""));
        assert!(!incoming.contains("decision-obj   ::= \"{\" ws \"\\\"id\\\"\""), "id is optional in grammar");

        let sleep = render_turn_gbnf(Sleep);
        assert!(sleep.contains("dream"));
        assert!(!sleep.contains("presentation-obj) |"));

        let behavior = render_turn_gbnf(Behavior);
        assert!(behavior.contains("behavior-obj"));
        assert!(!behavior.contains("presentation-obj) |"), "behavior turns never speak");

        // classification from the packet
        assert_eq!(turn_type_of(&serde_json::json!({"event": {"id": "x", "kind": "incoming"}})), Incoming);
        assert_eq!(turn_type_of(&serde_json::json!({"event": {"id": "x", "kind": "idle", "trigger": "behavior_timer"}})), Behavior);
        assert_eq!(turn_type_of(&serde_json::json!({"event": {"id": "x"}, "reading": {"chunk_index": 0}})), Reading);
        assert_eq!(turn_type_of(&serde_json::json!({"event": {"id": "x"}, "tick": {"next_history": {"activity": "sleeping"}}})), Sleep);
        assert_eq!(turn_type_of(&serde_json::json!({"event": {"id": "x", "request_id": "r1"}})), ContactResponse);
    }

    #[test]
    fn gbnf_is_embedded_and_canonical() {
        let g = render_golem_decision_gbnf();
        assert!(g.contains("root           ::= ws ( presentation-decision | plain-decision ) ws"));
        // B5: the live grammar never invites private reasoning.
        assert!(!g.contains("think-char") && !g.contains("think?"), "grammar must not invite thinking: {g}");
        assert!(g.contains("presentation-obj"));
        assert!(g.contains("emotion"));
        assert!(g.contains("tell"));
        assert!(g.contains("behavior-choice"));
        assert_eq!(g, GOLEM_DECISION_GBNF);
    }

    #[test]
    fn contract_sets_are_non_empty() {
        assert!(ALLOWED_DECISION_KEYS.contains("id"));
        assert!(ALLOWED_DECISION_KEYS.contains("body_check"));
        assert_eq!(VALID_PRESSING_NEEDS.len(), 3);
        assert!(VALID_BEHAVIOR_CHOICES.contains("inactive"));
        assert!(VALID_GOAL_STATUSES.contains("blocked"));
        assert!(VALID_MOTIVATION_STATUSES.contains("dormant"));
        assert!(BODY_STIMULUS_FIELDS.contains("food_intake"));
        assert!(SYSTEM_TERMS.contains(&"polyvagal"));
        assert!(TELEMETRY_BLEED_TERMS.contains(&"cortisol"));
    }
}
