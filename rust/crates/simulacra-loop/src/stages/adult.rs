//! Stage 7 (port of `golem_stages/adult.py`): adult eligibility and the
//! dual-control adult physiology, plus the relational bond for the target.

use super::{hist_f, stim_f, TickContext};
use crate::golem::phys;
use crate::{get_s, Json, Result};
use serde_json::json;

pub fn stage_adult(t: &mut TickContext) -> Result<()> {
    t.drive_level = 0.0;
    t.sexual_response = 0.0;
    t.excitation = 0.0;
    t.inhibition = 0.0;
    t.sexual_arousal = 0;
    t.lingering_arousal = false;
    if t.adult_eligible {
        t.baseline_drive = t.state.get("sexual_drive_baseline").and_then(|v| v.as_f64()).unwrap_or(50.0);
        t.previous_drive = hist_f(t, "sexual_drive", t.baseline_drive);
        t.bodily_load = t.physical_pain_level.max(t.emotional_distress_level).max(t.fatigue_load);
        t.target_drive = t.baseline_drive * (1.0 - t.bodily_load / 200.0);
        t.remaining = 2f64.powf(-t.elapsed_minutes / 30.0);
        t.drive_level = t.target_drive + (t.previous_drive - t.target_drive) * t.remaining;
        if t.recovery_fraction > 0.0 {
            t.drive_level = t.drive_level.min(t.baseline_drive * (1.0 - 0.6 * t.recovery_fraction));
        }
        t.new_attraction = t.appraisal.get("attraction").and_then(|v| v.as_f64()).unwrap_or(0.0);
        t.cue_excitation = (t.new_attraction * (0.5 + 0.5 * t.drive_level / 100.0) * t.adrenergic_gain).min(100.0);
        t.prior_excitation = t
            .history
            .get("sexual_excitation")
            .and_then(|v| v.as_f64())
            .or_else(|| t.history.get("sexual_arousal").and_then(|v| v.as_f64()))
            .unwrap_or(0.0);
        t.half_life = t.calibration["sexual_arousal_half_life_minutes"].as_f64().unwrap_or(12.0) * t.recovery_scale;
        if t.recovery_fraction > 0.0 {
            let divisor = t.calibration["resolution_half_life_divisor"].as_f64().unwrap_or(4.0);
            t.half_life /= 1.0 + (divisor - 1.0) * t.recovery_fraction;
        }
        t.recovery = 2f64.powf(-t.elapsed_minutes / t.half_life);
        t.residual = t.prior_excitation * t.recovery;
        if t.stimulus.get("sexual_arousal").is_some() {
            t.residual = phys::clamp_i(stim_f(t, "sexual_arousal", 0.0)) as f64;
        }
        t.sleep_pulse = phys::sleep_excitation(t.minutes_asleep) * (0.5 + t.drive_level / 200.0);
        t.shock = t.threat.max(t.physical_pain as f64).max(t.disgust);
        t.excitation_ceiling =
            (t.calibration["shock_ceiling_multiplier"].as_f64().unwrap_or(1.5) * (100.0 - t.shock)).min(100.0);
        t.tactile_excitation = if t.stimulus.get("sexual_arousal").is_some() {
            0.0
        } else {
            t.calibration["tactile_excitation_gain"].as_f64().unwrap_or(0.5) * t.sexual_pleasure
        };
        t.positive_appraisal = (t.appraisal.get("attraction").and_then(|v| v.as_f64()).unwrap_or(0.0) / 60.0).min(1.0);
        t.transfer_excitation = t.calibration["excitation_transfer_gain"].as_f64().unwrap_or(0.35)
            * (t.arousal as f64 - 40.0).max(0.0)
            * t.positive_appraisal;
        t.excitation = t.excitation_ceiling.min(phys::combine_levels(&[
            t.residual,
            t.cue_excitation,
            t.sleep_pulse,
            t.tactile_excitation,
            t.transfer_excitation,
        ]));
        t.inhibition = phys::combine_levels(&[
            t.disgust,
            t.unease,
            0.75 * t.physical_load,
            0.75 * t.emotional_load,
            t.stress as f64 - 25.0,
            0.5 * t.exhaustion as f64,
            70.0 * t.recovery_fraction * (1.0 - t.peak_pulse),
        ])
        .min(100.0);
        t.sexual_response = t.excitation * (1.0 - t.inhibition / 100.0);
        t.sexual_arousal = phys::clamp_i(t.sexual_response);
        t.lingering_arousal = t.sexual_arousal > 0
            && t.residual > t.cue_excitation
            && t.residual > t.sleep_pulse
            && t.residual > t.tactile_excitation
            && t.residual > t.transfer_excitation
            && t.stimulus.get("sexual_arousal").is_none()
            && t.new_attraction == 0.0;
    } else {
        t.appraisal_effects.insert("attraction".to_string(), json!(0.0));
    }
    t.phys_attr = if t.adult_eligible {
        phys::clamp_i(t.bond.get("attraction_physical").and_then(|v| v.as_f64()).unwrap_or(0.0))
    } else {
        0
    };
    t.emot_attr = phys::clamp_i(t.bond.get("attraction_emotional").and_then(|v| v.as_f64()).unwrap_or(0.0));
    let bond_json = Json::Object(t.bond.clone());
    t.status_dynamic = get_s(&bond_json, "status_dynamic").unwrap_or("dominant").to_string();
    if !["dominant", "yielding", "equals", "deference"].contains(&t.status_dynamic.as_str()) {
        t.status_dynamic = "dominant".to_string();
    }
    t.momentum = get_s(&bond_json, "relational_momentum").unwrap_or("stable").to_string();
    if !["building", "deepening", "stable", "eroding", "brittle", "suspended", "fractured"].contains(&t.momentum.as_str()) {
        t.momentum = "stable".to_string();
    }
    t.rules.push(format!("ADULT_GATE:{}", if t.adult_eligible { "ELIGIBLE" } else { "RESTRICTED" }));
    Ok(())
}
