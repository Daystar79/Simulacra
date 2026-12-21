//! Stage 6 (port of `golem_stages/arbitration.py`): subconscious bias, social
//! mask strain, and drive priority arbitration with time-based tiebreakers.

use super::psychology::psychology_drives;
use super::TickContext;
use crate::golem::phys;
use crate::{get_s, Json, Result};
use serde_json::json;

pub fn stage_arbitration(t: &mut TickContext) -> Result<()> {
    // bias_state was decided once in stage_affect (shared with the impulse).
    if t.bias_state == "DEFENSIVE_ACTIVE" {
        t.defense_posture = get_s(&t.state, "defense_posture").unwrap_or("").to_string();
    } else {
        t.defense_posture = "none".to_string();
    }
    t.rules.push(format!("BIAS_{}", t.bias_state));

    let strain_gain = if t.pressure_band == "constrained" { 0.85 } else { 0.6 };
    let flexibility = t.state.get("flexibility").and_then(|v| v.as_f64()).unwrap_or(0.0);
    t.mask_strain = phys::clamp_i(
        (strain_gain * t.stress as f64) as i64 as f64
            + (0.25 * t.latent_hit_bonus as f64) as i64 as f64
            - (0.1 * flexibility) as i64 as f64,
    );
    let mut fracture_line = 75.0 + 0.1 * (t.serotonin - 50.0);
    if t.pressure_band == "constrained" {
        fracture_line -= 12.0;
    }
    t.mask_fracture = (t.mask_strain as f64) >= fracture_line || t.cognitive_regime == "reactive";
    if t.mask_fracture {
        t.rules.push("MASK_FRACTURE_TRUE".to_string());
    }

    let mut drives: Vec<Json> = Vec::new();
    let broadcast_persona = t.state.get("broadcast_persona").map(|v| !v.is_null()).unwrap_or(false)
        && t.state.get("broadcast_persona").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(true);
    if t.context == "broadcast" && broadcast_persona {
        drives.push(json!({
            "drive_name": "broadcast_entertainment_control",
            "circuit": "mind",
            "salience": phys::clamp_i(88.0 - (0.45 * t.stress as f64) as i64 as f64),
        }));
    }
    let bias_strength = t.state.get("bias_strength").and_then(|v| v.as_f64()).unwrap_or(60.0);
    t.intake_boost = (0.2 * t.interest.max(t.release["reward"].as_f64().unwrap_or(0.0))) as i64;
    if let Some(profile) = &t.psychology_profile {
        // The Realm's two pulls, in plain language, replace the old generic
        // pair that relabeled a containment drive for everyone.
        drives.extend(psychology_drives(
            profile,
            &t.psychology_mode,
            bias_strength,
            t.latent_hit_bonus,
            t.threat,
            t.interest,
            t.release["reward"].as_f64().unwrap_or(0.0),
            t.release["settling"].as_f64().unwrap_or(0.0),
            t.vasopressin,
        ));
    } else {
        // No catalog, no invented psychology: the generic pair stays only as
        // the explicit fallback for hosts that turn the layer off.
        drives.push(json!({
            "drive_name": format!("realm_{}_containment", t.active_realm_key),
            "circuit": "body",
            "salience": phys::clamp_i(45.0 + (0.4 * bias_strength) as i64 as f64 + (0.3 * t.latent_hit_bonus as f64) as i64 as f64),
        }));
        drives.push(json!({
            "drive_name": "warm_presence_and_intake",
            "circuit": "mind",
            "salience": 74i64.min(phys::clamp_i(62.0 - (0.3 * t.threat) as i64 as f64 + t.intake_boost as f64)),
        }));
    }
    let split_dash = |s: &str| -> String { s.split('—').next().unwrap_or("").trim().trim_end_matches('.').to_string() };
    t.wound = split_dash(get_s(&t.state, "cognitive_bias").unwrap_or(""));
    t.gift = split_dash(get_s(&t.state, "cognitive_gift").unwrap_or(""));
    t.closed_account = t.wound.starts_with("Closed Account");
    if t.bias_state == "DEFENSIVE_ACTIVE" && (!t.wound.is_empty() || t.psychology_profile.is_none()) {
        let slug_re = regex::Regex::new(r"[^a-z0-9]+").unwrap();
        t.wound_slug = slug_re.replace_all(&t.wound.to_lowercase(), "_").trim_matches('_').to_string();
        t.defensive_drive = if !t.wound_slug.is_empty() {
            format!("defend_{}", t.wound_slug)
        } else {
            "self_protection".to_string()
        };
        if t.closed_account {
            t.defensive_drive = "deflect_and_protect_closed_file".to_string();
        }
        let plain = if t.wound.is_empty() {
            "One pull is toward protecting yourself from what is landing.".to_string()
        } else {
            format!("You protect {}, because that is where this actually lands for you.", t.wound)
        };
        drives.push(json!({
            "drive_name": t.defensive_drive,
            "circuit": "body",
            "pull": "card",
            "plain": plain,
            "salience": phys::clamp_i(55.0 + (0.4 * t.threat) as i64 as f64 + 0.3 * (t.vasopressin - 5.0).max(0.0)),
        }));
    }
    drives.sort_by(|a, b| b["salience"].as_i64().unwrap_or(0).cmp(&a["salience"].as_i64().unwrap_or(0)));
    if drives.len() > 1 && (drives[0]["salience"].as_i64().unwrap_or(0) - drives[1]["salience"].as_i64().unwrap_or(0)).abs() <= 5 {
        let c0 = drives[0]["circuit"].as_str().unwrap_or("").to_string();
        let c1 = drives[1]["circuit"].as_str().unwrap_or("").to_string();
        if c0 != c1 {
            if t.time_pressure == "split_second" && c1 == "body" {
                drives.swap(0, 1);
                t.rules.push("TIME_TIEBREAKER:SPLIT_SECOND->BODY".to_string());
            } else if t.time_pressure == "deliberate" && c1 == "mind" {
                drives.swap(0, 1);
                t.rules.push("TIME_TIEBREAKER:DELIBERATE->MIND".to_string());
            }
        }
    }
    for drive in &mut drives {
        if let Some(d) = drive.as_object_mut() {
            d.remove("circuit");
        }
    }
    t.drives = drives.clone();
    t.winning_drive = drives[0]["drive_name"].as_str().unwrap_or("").to_string();
    t.salience_score = drives[0]["salience"].as_i64().unwrap_or(0);
    let second_salience = if drives.len() > 1 { drives[1]["salience"].as_i64().unwrap_or(0) } else { 0 };
    t.internal_friction = if drives.len() > 1 {
        if second_salience >= 60 {
            phys::clamp_i(100.0 - (t.salience_score - second_salience).abs() as f64)
        } else {
            phys::clamp_i((0.4 * t.stress as f64) as i64 as f64 + (0.3 * t.latent_hit_bonus as f64) as i64 as f64)
        }
    } else {
        0
    };
    t.arbitration_status = if t.cognitive_regime == "reactive" {
        "bypassed_reactive".to_string()
    } else if t.pressure_band == "constrained" {
        "constrained_deliberative".to_string()
    } else {
        "arbitrated".to_string()
    };
    if let Some(urge) = &t.urge {
        let strength = urge.get("strength").and_then(|v| v.as_i64()).unwrap_or(0);
        if t.cognitive_regime != "reactive"
            && strength as f64 >= 75.0 + 0.2 * (50.0 - t.serotonin)
            && strength > t.salience_score
            && t.time_pressure != "deliberate"
        {
            t.arbitration_status = "impulse_override".to_string();
            t.winning_drive = t.impulse.clone();
            t.salience_score = strength;
        }
    }
    if t.pressure_band == "constrained" {
        for drive in &mut t.drives {
            if let Some(d) = drive.as_object_mut() {
                let is_winner = d.get("drive_name").and_then(|v| v.as_str()) == Some(t.winning_drive.as_str());
                d.insert("band_weight".to_string(), json!(if is_winner { 1.0 } else { 0.35 }));
            }
        }
        t.rules.push("SECONDARY_DRIVES_DOWNWEIGHTED".to_string());
    }
    t.rules.push(format!("ARBITRATION:{}:{}", t.arbitration_status, t.winning_drive));
    Ok(())
}
