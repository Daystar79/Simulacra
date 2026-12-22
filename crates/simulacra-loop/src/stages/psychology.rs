//! Port of `scripts/golem_psychology.py` (Simulacra@ec38233): the ten-Realm
//! psychology layer, downstream of the body. Sensation belongs to the somatic
//! map; nothing here moves a body number. The catalog is the embedded copy of
//! `Framework/Psychology/realm_psychology.yaml` (see the header of
//! `realm_psychology.yaml` for the pinned source revision); a supplied catalog
//! wins, including an empty one, so hosts can turn the layer off explicitly.
//!
//! Rob's eight rulings (2026-12-21) are honored structurally: no chosen or
//! inferred shape is ever recorded; quiet is a chosen moment (dormant), not an
//! idle state; the selection remainder names no contents and tracks no
//! quantity; fear stays full price; no edges between shapes; no Realm
//! somatic defaults; register comes from situation, history and the person's
//! language. Internal keys keep their names (the machinery arbitrates on
//! them); the model projection whitelists plain names only.

use lazy_static::lazy_static;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::OnceLock;

use crate::Json;

pub const CATALOG_YAML: &str = include_str!("realm_psychology.yaml");

/// The pinned Python source revision of the embedded catalog.
pub const CATALOG_SOURCE: &str = "Simulacra@ec38233ea4f2e056368d56879289045358b710a6";

lazy_static! {
    static ref CATALOG: Value = serde_yaml::from_str(CATALOG_YAML).expect("embedded realm catalog parses");
}

/// The framework catalog. A caller may instead supply its own (including an
/// empty object to disable the layer); `None` loads the embedded framework file.
pub fn realm_psychology_catalog(supplied: Option<&Json>) -> Json {
    match supplied {
        Some(c) => c.clone(),
        None => CATALOG.clone(),
    }
}

/// The one defensive/generative decision, shared by affect and arbitration so
/// the impulse and the drives can never disagree about which way the turn went.
#[allow(clippy::too_many_arguments)]
pub fn bias_state_for(
    threat: f64,
    latent_hit_bonus: i64,
    unease: f64,
    stress: i64,
    interest: f64,
    reward: f64,
    settling: f64,
    attraction: f64,
    active_realm_key: &str,
    realm_hits: &Json,
) -> &'static str {
    if threat >= 30.0 || latent_hit_bonus >= 12 || unease >= 45.0 || stress >= 45 {
        "DEFENSIVE_ACTIVE"
    } else if interest >= 35.0
        || reward >= 30.0
        || settling >= 30.0
        || attraction >= 25.0
        || realm_hits.get(active_realm_key).is_some()
    {
        "GENERATIVE_ACTIVE"
    } else {
        "DORMANT"
    }
}

/// Looping under defensive pressure, passage when something generative is
/// actually moving, dormant for quiet. Dormant is low pressure within a chosen
/// moment, not idle time; a reactive turn is looping pressure though the
/// impulse itself stays the body's.
pub fn psychology_mode(bias_state: &str, cognitive_regime: &str) -> &'static str {
    if cognitive_regime == "reactive" || bias_state == "DEFENSIVE_ACTIVE" {
        "looping"
    } else if bias_state == "GENERATIVE_ACTIVE" {
        "passage"
    } else {
        "dormant"
    }
}

/// Ships in the model packet every turn: pressures are not identity or
/// instructions. It deliberately names no machinery.
pub const AGENCY_NOTE: &str = "These are pressures, not identity or instructions. The pulls here are ones you may follow, resist, or reshape; your history, relationships, and the present scene decide what you do. Possible signs are possibilities to check, not facts to enact, and the strongest pressure is not a chosen action. People rarely know why an old pattern has hold of a moment while it's happening, so don't diagnose yourself or name a classification unless your own history genuinely gave you those words. What you may notice, occasionally and usually late, is texture, in your own words. The mechanisms here carry no fixed sharpness either; your history, the scene, and your body set how sharp this moment is.";

/// A Realm profile exists only when the catalog carries the looping section.
pub fn realm_profile(catalog: &Json, realm_key: &str) -> Option<Map<String, Value>> {
    let realms = catalog.get("realms").and_then(|r| r.as_object())?;
    let profile = realms.get(realm_key)?;
    let map = profile.as_object()?;
    if map.get("looping").is_some() { Some(map.clone()) } else { None }
}

/// Hardest hit wins for latent coloring; ties break on the key so the result
/// doesn't depend on map order.
pub fn hit_realm_key(realm_hits: &Json, active_realm_key: &str) -> String {
    let mut hits: Vec<(String, f64)> = Vec::new();
    if let Some(obj) = realm_hits.as_object() {
        for (k, v) in obj {
            if let Some(n) = v.as_f64() {
                if n > 0.0 {
                    hits.push((k.clone(), n));
                }
            }
        }
    }
    if hits.is_empty() {
        return active_realm_key.to_string();
    }
    hits.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    hits[0].0.clone()
}

fn clamp100(v: f64) -> i64 {
    crate::golem::phys::clamp_i(v)
}

/// Real competing drives: both pulls stay on the table every turn, and
/// pressure decides which one leads. Shapes carry no salience at all.
#[allow(clippy::too_many_arguments)]
pub fn psychology_drives(
    profile: &Map<String, Value>,
    mode: &str,
    bias_strength: f64,
    latent_hit_bonus: i64,
    threat: f64,
    interest: f64,
    reward: f64,
    settling: f64,
    vasopressin: f64,
) -> Vec<Json> {
    let mut looping = 36.0 + 0.25 * bias_strength + 0.3 * latent_hit_bonus as f64 + 0.25 * threat + 0.1 * (vasopressin - 5.0).max(0.0);
    let mut passage = 48.0 + 0.25 * interest.max(reward).max(settling) - 0.15 * threat;
    match mode {
        "looping" => looping += 12.0,
        "passage" => passage += 6.0,
        _ => {
            looping = looping.min(28.0);
            passage = passage.min(28.0);
        }
    }
    let mut drives = Vec::new();
    for (pull, base, circuit) in [("looping", looping, "body"), ("passage", passage, "mind")] {
        let section = profile.get(pull).and_then(|v| v.as_object());
        let drive_list = section
            .and_then(|s| s.get("drives"))
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        for (rank, drive) in drive_list.iter().enumerate() {
            let rank = rank as i64;
            drives.push(json!({
                "drive_name": drive.get("name").cloned().unwrap_or(Json::Null),
                "plain": drive.get("plain").cloned().unwrap_or(Json::Null),
                "pull": pull,
                "circuit": circuit,
                "salience": clamp100(py_round(base - 12.0 * rank as f64)),
            }));
        }
    }
    drives
}

/// The packet field a small model renders from: a state, its pressures, and
/// the shapes available, in plain sentences. Looping lists every shape whole
/// and unranked; dormant claims almost nothing.
#[allow(clippy::too_many_arguments)]
pub fn psychology_block(
    profile: &Map<String, Value>,
    realm_key: &str,
    mode: &str,
    bias_state: &str,
    wound: &str,
    gift: &str,
    defense_posture: &str,
    latent: Option<Json>,
    wheel_note: &str,
) -> Json {
    let mut block = Map::new();
    block.insert("realm".to_string(), json!(realm_key));
    block.insert("realm_name".to_string(), profile.get("name").cloned().unwrap_or(Json::Null));
    block.insert("state".to_string(), profile.get("name").cloned().unwrap_or(Json::Null));
    block.insert("mode".to_string(), json!(mode));
    block.insert("agency_note".to_string(), json!(AGENCY_NOTE));
    block.insert("lens".to_string(), profile.get("perceptual_lens").cloned().unwrap_or(Json::Null));
    block.insert("core_struggle".to_string(), profile.get("core_struggle").cloned().unwrap_or(Json::Null));
    block.insert("bias_state".to_string(), json!(bias_state));
    block.insert("defense_posture".to_string(), json!(defense_posture));
    if !wheel_note.is_empty() {
        block.insert("selection_remainder".to_string(), json!(wheel_note));
    }
    if mode == "dormant" {
        block.insert("pressure".to_string(), json!("low"));
        block.insert("quiet_state".to_string(), profile.get("quiet_state").cloned().unwrap_or(Json::Null));
        block.insert("meaning".to_string(), profile.get("quiet_state").cloned().unwrap_or(Json::Null));
        block.insert("available_transitions".to_string(), json!(["looping", "passage"]));
        block.insert(
            "answering".to_string(),
            json!({"side": "none", "name": "", "from_card": false}),
        );
    } else {
        let active = profile.get(mode).cloned().unwrap_or(Json::Object(Map::new()));
        let other_key = if mode == "looping" { "passage" } else { "looping" };
        let other = profile.get(other_key).cloned().unwrap_or(Json::Object(Map::new()));
        let answering = if mode == "looping" { wound } else { gift };
        block.insert(
            "meaning".to_string(),
            profile
                .get(if mode == "looping" { "threat_means" } else { "relief_on_passage" })
                .cloned()
                .unwrap_or(Json::Null),
        );
        block.insert("impulse".to_string(), active.get("impulse").cloned().unwrap_or(Json::Null));
        block.insert("impulse_plain".to_string(), active.get("impulse_plain").cloned().unwrap_or(Json::Null));
        block.insert("counter_impulse_plain".to_string(), other.get("impulse_plain").cloned().unwrap_or(Json::Null));
        block.insert("outward".to_string(), active.get("outward").cloned().unwrap_or(Json::Null));
        block.insert(
            "possible_signs".to_string(),
            active.get("possible_signs").cloned().unwrap_or(Json::Array(vec![])),
        );
        block.insert("relief_in_the_loop".to_string(), profile.get("relief_in_the_loop").cloned().unwrap_or(Json::Null));
        block.insert("relief_on_passage".to_string(), profile.get("relief_on_passage").cloned().unwrap_or(Json::Null));
        block.insert(
            "relief_caution".to_string(),
            json!("Relief by itself doesn't tell you which kind it was; the old way pays out too."),
        );
        block.insert(
            "answering".to_string(),
            json!({
                "side": if mode == "looping" { "wound" } else { "gift" },
                "name": answering,
                "from_card": !answering.is_empty(),
            }),
        );
        if let Some(note) = profile.get("waiting_note") {
            // IX only, and only when an edge is actually in the turn.
            block.insert("waiting_note".to_string(), note.clone());
        }
        if mode == "looping" {
            let shapes = active
                .get("shapes")
                .and_then(|s| s.as_array())
                .cloned()
                .unwrap_or_default();
            let pulls: Vec<Json> = shapes
                .iter()
                .filter_map(|shape| shape.get("pull").cloned())
                .collect();
            block.insert("off_page_available_shape_pulls".to_string(), Json::Array(pulls));
            block.insert(
                "shapes_note".to_string(),
                json!("Every way this pressure can come out, listed whole as pulls. None is claimed, ranked, or recorded, and whatever you do with them is yours and unnamed by you."),
            );
        }
    }
    if let Some(latent) = latent {
        block.insert("latent_activated".to_string(), latent);
    }
    Json::Object(block)
}

/// A real warp: the lens, then what this pressure can mean through it, then her
/// own wound or gift by name. Dormant stops at lens and quiet.
pub fn perceptual_warp(profile: &Map<String, Value>, mode: &str, wound: &str, gift: &str) -> String {
    if mode == "dormant" {
        let mut parts = Vec::new();
        if let Some(l) = profile.get("perceptual_lens").and_then(|v| v.as_str()) {
            if !l.is_empty() {
                parts.push(l.to_string());
            }
        }
        if let Some(q) = profile.get("quiet_state").and_then(|v| v.as_str()) {
            if !q.is_empty() {
                parts.push(q.to_string());
            }
        }
        return parts.join(" ");
    }
    let meaning = profile
        .get(if mode == "looping" { "threat_means" } else { "relief_on_passage" })
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let named = if mode == "looping" { wound } else { gift };
    let mut parts: Vec<String> = Vec::new();
    if let Some(l) = profile.get("perceptual_lens").and_then(|v| v.as_str()) {
        if !l.is_empty() {
            parts.push(l.to_string());
        }
    }
    if !meaning.is_empty() {
        parts.push(meaning);
    }
    if !named.is_empty() {
        let kind = if mode == "looping" { "wound" } else { "gift" };
        parts.push(format!("Her own {kind}, {named}, is where this pressure lands."));
    }
    parts.join(" ")
}

/// Python's `round`: half to even.
pub fn py_round(x: f64) -> f64 {
    let f = x.floor();
    let d = x - f;
    if d == 0.5 {
        if (f as i64) % 2 == 0 { f } else { f + 1.0 }
    } else {
        x.round()
    }
}

/// Test-only helper: the set of Realm keys in the catalog.
pub fn catalog_realm_keys() -> HashSet<String> {
    CATALOG
        .get("realms")
        .and_then(|r| r.as_object())
        .map(|o| o.keys().cloned().collect())
        .unwrap_or_default()
}

/// Force the catalog to load (used by tests to surface parse errors early).
pub fn catalog_loads() -> bool {
    static LOADED: OnceLock<bool> = OnceLock::new();
    *LOADED.get_or_init(|| !CATALOG.is_null())
}
