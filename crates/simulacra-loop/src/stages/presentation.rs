//! Stage 8 (port of `golem_stages/presentation.py`): body signal mapping,
//! narrative feels, visceral truth, and the psychosomatic snapshot.

use super::psychology::{perceptual_warp, psychology_block, realm_profile};
use super::TickContext;
use crate::golem::{phys, somatic};
use crate::{arr, get_f, get_i, get_s, s, Json, Result};
use serde_json::{json, Map, Value};

fn label_of(value: &Json) -> Json {
    match value {
        Value::Object(m) => json!(m.get("name").cloned().unwrap_or_else(|| value.clone())),
        Value::String(st) => json!(st),
        other => json!(other.to_string()),
    }
}

pub(crate) fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

pub fn stage_presentation(t: &mut TickContext) -> Result<()> {
    t.pressure_tier = if t.stress >= 70 {
        "High".to_string()
    } else if t.stress >= 45 {
        "Medium".to_string()
    } else {
        "Low".to_string()
    };
    t.commit_eligible = matches!(t.pressure_tier.as_str(), "Medium" | "High");
    t.rules.push(format!("COMMIT_GATE:{}", if t.commit_eligible { "ELIGIBLE" } else { "EPHEMERAL_ONLY" }));

    let hunger_cue = if t.hunger >= 40 { t.hunger } else { 0 };
    let fatigue_cue = if t.fatigue >= 40 { t.fatigue } else { 0 };
    let sleep_debt_cue = if t.sleep_debt >= 40 { t.sleep_debt } else { 0 };
    let mut signals: Vec<(String, String, i64)> = vec![
        ("stomach".into(), "hunger".into(), hunger_cue),
        ("gut".into(), "queasiness".into(), t.visceral_revulsion),
        ("eye".into(), "light discomfort".into(), t.exposure_state.get("bright_light_discomfort").and_then(|v| v.as_i64()).unwrap_or(0)),
        ("ear".into(), "noise discomfort".into(), t.exposure_state.get("noise_discomfort").and_then(|v| v.as_i64()).unwrap_or(0)),
        ("skin".into(), "cold discomfort".into(), t.exposure_state.get("cold_discomfort").and_then(|v| v.as_i64()).unwrap_or(0)),
        ("skin".into(), "heat discomfort".into(), t.exposure_state.get("heat_discomfort").and_then(|v| v.as_i64()).unwrap_or(0)),
        ("whole_body".into(), "fatigue".into(), fatigue_cue),
        ("whole_body".into(), "pain".into(), t.physical_pain),
        ("chest".into(), "breathing effort".into(), t.exertion),
        ("jaw".into(), "tension".into(), phys::clamp_i((t.stress as f64 - 35.0) * 0.7)),
        ("shoulder".into(), "bracing".into(), if t.involuntary_response == "brace" { phys::clamp_i(t.stress as f64 - 45.0) } else { 0 }),
        ("eyelid".into(), "heaviness".into(), phys::clamp_i(fatigue_cue as f64 - 35.0)),
        ("thigh".into(), "heaviness".into(), phys::clamp_i(t.exertion as f64 - 40.0)),
        ("shoulder".into(), "easing tension".into(), phys::clamp_i(t.release.get("settling").and_then(|v| v.as_f64()).unwrap_or(0.0) - 25.0)),
        ("whole_body".into(), "physical pleasure".into(), phys::clamp_i(t.physical_pleasure)),
        ("whole_body".into(), "social comfort".into(), phys::clamp_i(t.social_comfort)),
        ("whole_body".into(), "playful lift".into(), phys::clamp_i(t.playful_stimulation)),
        ("stomach".into(), "warm contentment".into(), phys::clamp_i(t.visceral_comfort)),
        ("back".into(), "soreness".into(), t.musculoskeletal_soreness),
        ("eye".into(), "strain".into(), t.ocular_fatigue),
        ("head".into(), "ache".into(), t.headache),
        ("pelvic_floor".into(), "involuntary contractions".into(), phys::clamp_i(85.0 * t.peak_pulse)),
    ];
    signals.extend(somatic::thermal_sensations(t.body_temperature as f64));
    signals.extend(somatic::tactile_sensations(t.sensory_perception.get("touch"), t.tactile_contact, t.touch_comfort));
    let sites: Vec<String> = t
        .state
        .get("arousal_regions")
        .and_then(|a| a.as_array())
        .map(|a| a.iter().filter_map(|v| s(v).map(|x| x.to_string())).collect())
        .unwrap_or_default();
    signals.extend(somatic::arousal_sensations(t.arousal as f64, t.sexual_arousal, &sites));
    let mut warnings = Vec::new();
    t.mapped_body = somatic::somatic_map(&t.stimulus, signals, Some(&mut warnings))?;
    t.stimulus_warnings.extend(warnings);
    let excluded: Vec<String> = arr(&t.state.get("excluded_cues").cloned().unwrap_or(Json::Array(vec![])))
        .iter()
        .filter_map(|c| s(c).map(|x| x.to_string()))
        .collect();
    let (cues, zones) = somatic::body_cues(
        &t.mapped_body,
        &t.recent_cues,
        &excluded,
        &t.stimulus.get("somatic_map").cloned().unwrap_or(Json::Object(Map::new())),
    );
    t.somatic_cues = cues;
    t.zones = zones;
    t.rules.push(format!("SOMATIC_MAP:{}", t.tier));

    t.cue_text = t.somatic_cues.join("; ");
    t.zone_text = t.zones.join(", ");
    t.feels = if t.cue_text.is_empty() {
        "No salient localized cue.".to_string()
    } else {
        format!("{} ({}).", t.cue_text, t.zone_text)
    };
    t.sensory_cues = vec![];
    let mut sense_keys: Vec<&String> = t.sensory_perception.keys().collect();
    sense_keys.sort();
    for sense in sense_keys {
        let perception = &t.sensory_perception[sense];
        let cues_list: Vec<String> = perception
            .get("cues")
            .and_then(|c| c.as_array())
            .map(|a| a.iter().filter_map(|c| s(c).map(|x| x.to_string())).collect())
            .unwrap_or_else(|| match get_s(perception, "quality") {
                Some(q) => vec![q.to_string()],
                None => vec![],
            });
        let mut detail = if !cues_list.is_empty() { format!(" ({})", cues_list.join(", ")) } else { String::new() };
        if let Some(region) = get_s(perception, "region") {
            detail.push_str(&format!(" at {}", region.replace('_', " ")));
        }
        let intensity = get_i(perception, "intensity").unwrap_or(0);
        t.sensory_cues.push(format!("{}{detail}: {intensity}/100", capitalize(sense)));
    }
    if let Some(flavor) = &t.flavor {
        if get_f(flavor, "aroma_intensity").unwrap_or(0.0) >= 5.0 {
            let aroma = flavor
                .get("aroma_cues")
                .and_then(|c| c.as_array())
                .map(|a| a.iter().filter_map(|c| s(c).map(|x| x.to_string())).collect::<Vec<_>>().join(", "))
                .or_else(|| get_s(flavor, "aroma_quality").map(|q| q.to_string()))
                .unwrap_or_default();
            let detail = if !aroma.is_empty() { format!(" ({aroma} aroma)") } else { String::new() };
            t.sensory_cues.push(format!("Flavor{detail}: {}/100", get_i(flavor, "intensity").unwrap_or(0)));
        }
    }
    if !t.sensory_cues.is_empty() {
        t.feels += &format!(" {}.", t.sensory_cues.join("; "));
    }
    if hunger_cue > 0 {
        t.feels += &format!(" Hunger: {hunger_cue}/100.");
    }
    if fatigue_cue > 0 {
        t.feels += &format!(" Physical fatigue: {fatigue_cue}/100.");
    }
    if sleep_debt_cue > 0 {
        t.feels += &format!(" Sleep debt: {sleep_debt_cue}/100.");
    }
    if t.exhaustion > 0 {
        t.feels += &format!(" Exhaustion: {}/100.", t.exhaustion);
    }
    if !t.exposure_feels.is_empty() {
        t.feels += &format!(" {}", t.exposure_feels.join(" "));
    }
    if t.visceral_revulsion >= 50 {
        t.feels += " The stomach turns.";
    }
    if t.body_temperature as f64 >= phys::THERMAL_BASELINE + 20.0 {
        t.feels += &format!(" Flushed warmth: {}/100.", t.body_temperature);
    } else if t.body_temperature as f64 <= phys::THERMAL_BASELINE - 20.0 {
        t.feels += &format!(" Chilled: {}/100.", t.body_temperature);
    }
    if t.musculoskeletal_soreness >= 40 {
        t.feels += &format!(" Sore muscles: {}/100.", t.musculoskeletal_soreness);
    }
    if t.ocular_fatigue >= 40 {
        t.feels += &format!(" Tired eyes: {}/100.", t.ocular_fatigue);
    }
    if t.headache >= 40 {
        t.feels += &format!(" Headache: {}/100.", t.headache);
    }
    if t.sexual_arousal > 0 {
        t.feels += &format!(" Sexual arousal: {}/100.", t.sexual_arousal);
    }
    if t.involuntary_response == "freeze" {
        t.feels = format!("The body freezes involuntarily. {}", t.feels);
    } else if t.involuntary_response == "brace" {
        t.feels = format!("The body braces involuntarily. {}", t.feels);
    }
    let active_focus = get_s(&t.state, "active_focus").unwrap_or("").to_string();
    t.rationalization = format!("I am addressing what is in front of me through {active_focus}.");
    if t.closed_account && t.bias_state == "DEFENSIVE_ACTIVE" {
        t.visceral_truth = "Account stays closed; others' hesitation is read as leverage or weakness.".to_string();
        t.rationalization = "I am simply naming what is obvious and keeping the room moving.".to_string();
    } else if t.bias_state == "DEFENSIVE_ACTIVE" {
        t.visceral_truth = format!(
            "Pressure against {} registers as exposure or loss of footing.",
            if t.wound.is_empty() { "personal boundaries" } else { &t.wound }
        );
    } else if t.bias_state == "GENERATIVE_ACTIVE" {
        t.visceral_truth = format!(
            "Anchored in {}; attention stays clear without forcing control.",
            if t.gift.is_empty() { "the present moment" } else { &t.gift }
        );
    } else {
        t.visceral_truth = format!(
            "Baseline {active_focus} awareness; {} stays unactivated.",
            if t.wound.is_empty() { "the defensive response" } else { &t.wound }
        );
    }

    // Psychology, built after sensation is finished so it can't reach back
    // into the body map or the feels text. No Realm somatic cues join it:
    // the body map owns sensation (ruling 8).
    t.psychology = Json::Object(Map::new());
    if let Some(profile) = &t.psychology_profile {
        let mut latent: Option<Json> = None;
        if t.hit_realm_key != t.active_realm_key {
            if let Some(hit) = realm_profile(&t.realm_psychology, &t.hit_realm_key) {
                let mut l = Map::new();
                l.insert("realm".to_string(), json!(t.hit_realm_key));
                l.insert("realm_name".to_string(), hit.get("name").cloned().unwrap_or(Json::Null));
                l.insert("lens".to_string(), hit.get("perceptual_lens").cloned().unwrap_or(Json::Null));
                // A latent hit on a dormant turn colors attention; it doesn't
                // manufacture a pull the turn itself didn't claim.
                if let Some(section) = hit.get(t.psychology_mode.as_str()) {
                    if let Some(imp) = section.get("impulse_plain") {
                        l.insert("impulse_plain".to_string(), imp.clone());
                    }
                }
                latent = Some(Json::Object(l));
            }
        }
        let wheel_note = t.realm_psychology.get("wheel_note").and_then(|v| v.as_str()).unwrap_or("").to_string();
        t.psychology = psychology_block(
            profile,
            &t.active_realm_key,
            &t.psychology_mode,
            &t.bias_state,
            &t.wound,
            &t.gift,
            &t.defense_posture,
            latent,
            &wheel_note,
        );
        if !t.closed_account {
            // Her own wound or gift stays named; the Realm adds what the
            // pressure means. outward stays in the psychology block as a
            // possibility — the template never dictated what she shows.
            let meaning = t.psychology.get("meaning").and_then(|v| v.as_str()).unwrap_or("");
            if !meaning.is_empty() {
                t.visceral_truth = format!("{} {}", t.visceral_truth, meaning).trim().to_string();
            }
        }
    }

    let safety = phys::clamp_i(
        t.bond.get("emotional_safety").or_else(|| t.bond.get("trust")).and_then(|v| v.as_f64()).unwrap_or(0.0),
    ) as f64;
    let mut intimacy = 0i64;
    if safety > 0.0 {
        let willingness = get_f(&t.stimulus, "willingness_to_be_seen").unwrap_or_else(|| {
            safety - t.threat * 0.5 - t.unease * 0.25 - t.bond.get("resentment_friction").and_then(|v| v.as_f64()).unwrap_or(0.0) * 0.25
        });
        intimacy = phys::clamp_i(willingness);
    }

    let endocrine = json!({
        "estradiol": t.profile.get("estradiol").cloned().unwrap_or(json!(50)),
        "testosterone": t.profile.get("testosterone").cloned().unwrap_or(json!(50)),
        "cortisol": phys::clamp_i(t.cortisol),
        "adrenaline": phys::clamp_i(t.adrenaline),
        "dopamine": phys::clamp_i(t.dopamine),
        "serotonin": phys::clamp_i(t.serotonin),
        "oxytocin": phys::clamp_i(t.oxytocin),
        "vasopressin": phys::clamp_i(t.vasopressin),
        "endorphins": phys::clamp_i(t.endorphins),
        "melatonin": phys::clamp_i(t.melatonin),
    });
    let telemetry = phys::somatic_telemetry(
        &Json::Object(t.profile.clone()),
        t.arousal as f64,
        (t.stress as f64).max(t.cortisol as f64 - 15.0),
        t.cortisol,
        t.exertion as f64,
        t.fatigue as f64,
        t.sexual_arousal
            .max(t.release["reward"].as_i64().unwrap_or(0))
            .max(t.exposure_state.get("heat_discomfort").and_then(|v| v.as_i64()).unwrap_or(0)) as f64,
    );
    let mut autonomic = Map::new();
    autonomic.insert("endocrine_state".to_string(), endocrine);
    autonomic.insert("somatic_telemetry".to_string(), telemetry);
    autonomic.insert("polyvagal_mode".to_string(), json!(t.polyvagal_mode));
    autonomic.insert("cognitive_regime".to_string(), json!(t.cognitive_regime));
    autonomic.insert("pressure_band".to_string(), json!(t.pressure_band));
    autonomic.insert("arousal".to_string(), json!(t.arousal));
    autonomic.insert("sexual_drive".to_string(), json!(phys::clamp_i(t.drive_level)));
    autonomic.insert("sexual_excitation".to_string(), json!(phys::clamp_i(t.excitation)));
    autonomic.insert("sexual_inhibition".to_string(), json!(phys::clamp_i(t.inhibition)));
    autonomic.insert("sexual_arousal".to_string(), json!(t.sexual_arousal));
    autonomic.insert("lingering_arousal".to_string(), json!(t.lingering_arousal));
    autonomic.insert("physical_pleasure".to_string(), json!(phys::clamp_i(t.physical_pleasure)));
    autonomic.insert("social_comfort".to_string(), json!(phys::clamp_i(t.social_comfort)));
    autonomic.insert("playful_stimulation".to_string(), json!(phys::clamp_i(t.playful_stimulation)));
    autonomic.insert("visceral_comfort".to_string(), json!(phys::clamp_i(t.visceral_comfort)));
    autonomic.insert("sexual_pleasure".to_string(), json!(phys::clamp_i(t.sexual_pleasure)));
    autonomic.insert("body_temperature".to_string(), json!(t.body_temperature));
    autonomic.insert("musculoskeletal_soreness".to_string(), json!(t.musculoskeletal_soreness));
    autonomic.insert("ocular_fatigue".to_string(), json!(t.ocular_fatigue));
    autonomic.insert("headache".to_string(), json!(t.headache));
    autonomic.insert("orgasm".to_string(), json!(t.orgasm));
    autonomic.insert("orgasm_recovery".to_string(), json!(phys::clamp_i(100.0 * t.recovery_fraction)));
    autonomic.insert("visceral_revulsion".to_string(), json!(t.visceral_revulsion));
    autonomic.insert("stress".to_string(), json!(t.stress));
    autonomic.insert("fatigue".to_string(), json!(t.fatigue));
    autonomic.insert("sleep_debt".to_string(), json!(t.sleep_debt));
    autonomic.insert("exhaustion".to_string(), json!(t.exhaustion));
    autonomic.insert("activity".to_string(), json!(t.activity));
    if t.activity == "sleeping" {
        autonomic.insert("sleep_stage".to_string(), json!(crate::sleep_stage(t.minutes_asleep)));
    }
    autonomic.insert("exertion".to_string(), json!(t.exertion));
    autonomic.insert("hunger".to_string(), json!(t.hunger));
    for (k, v) in &t.exposure_state {
        autonomic.insert(k.clone(), v.clone());
    }
    autonomic.insert("physical_pain".to_string(), json!(t.physical_pain));
    autonomic.insert("emotional_distress".to_string(), json!(t.emotional_distress));
    autonomic.insert("physical_pain_tolerance".to_string(), json!(t.physical_pain_tolerance));
    autonomic.insert("emotional_distress_tolerance".to_string(), json!(t.emotional_distress_tolerance));
    autonomic.insert("primary_somatic_zones".to_string(), json!(t.zones));
    autonomic.insert("somatic_map".to_string(), t.mapped_body.clone());
    autonomic.insert("autonomic_surge".to_string(), json!(t.autonomic_surge));
    autonomic.insert("involuntary_response".to_string(), json!(t.involuntary_response));

    let mut affective = Map::new();
    affective.insert("initiative".to_string(), json!(phys::clamp_i(t.pursuit - t.exhaustion as f64 * 0.25)));
    let release_state: Map<String, Json> = t
        .release
        .iter()
        .map(|(k, v)| (k.clone(), json!(phys::clamp_i(v.as_f64().unwrap_or(0.0)))))
        .collect();
    affective.insert("release_state".to_string(), Json::Object(release_state));
    affective.insert("emotions".to_string(), Json::Object(t.emotions.clone()));
    affective.insert("primary_emotion".to_string(), json!(t.primary_emotion));
    affective.insert("secondary_emotion".to_string(), json!(t.secondary_emotion));
    affective.insert("emotional_intensity".to_string(), json!(t.emotional_intensity));
    affective.insert("impulse".to_string(), json!(t.impulse));

    let mut bias = Map::new();
    bias.insert("active_wound".to_string(), label_of(&t.state.get("cognitive_bias").cloned().unwrap_or(Json::Null)));
    bias.insert("active_gift".to_string(), label_of(&t.state.get("cognitive_gift").cloned().unwrap_or(Json::Null)));
    bias.insert("bias_state".to_string(), json!(t.bias_state));
    bias.insert(
        "perceptual_warp".to_string(),
        json!(if let Some(profile) = &t.psychology_profile {
            perceptual_warp(profile, &t.psychology_mode, &t.wound, &t.gift)
        } else {
            format!("Filters stimulus through {} ({}).", active_focus, t.bias_state)
        }),
    );
    bias.insert(
        "subconscious_visceral_truth".to_string(),
        t.state.get("subconscious_visceral_truth").cloned().filter(|v| !v.is_null()).unwrap_or_else(|| json!(t.visceral_truth)),
    );
    bias.insert(
        "conscious_rationalization".to_string(),
        t.state.get("conscious_rationalization").cloned().filter(|v| !v.is_null()).unwrap_or_else(|| json!(t.rationalization)),
    );
    bias.insert("defense_posture".to_string(), json!(t.defense_posture));

    let fracture_tell = if t.mask_strain >= (if t.pressure_band == "constrained" { 22 } else { 30 }) && !t.cue_text.is_empty() {
        t.cue_text.clone()
    } else {
        "none".to_string()
    };
    let mut mask = Map::new();
    mask.insert("facade_type".to_string(), json!(get_s(&t.state, "social_facade").unwrap_or("")));
    mask.insert("mask_strain".to_string(), json!(t.mask_strain));
    mask.insert("mask_fracture".to_string(), json!(t.mask_fracture));
    mask.insert("fracture_tell".to_string(), json!(fracture_tell));

    let mut vectors = Map::new();
    vectors.insert(
        t.target.clone(),
        json!({
            "intimacy": intimacy,
            "emotional_safety": safety as i64,
            "attraction_physical": t.phys_attr,
            "attraction_emotional": t.emot_attr,
            "respect_competence": phys::clamp_i(t.bond.get("respect_competence").and_then(|v| v.as_f64()).unwrap_or(0.0)),
            "status_dynamic": t.status_dynamic,
            "resentment_friction": phys::clamp_i(t.bond.get("resentment_friction").and_then(|v| v.as_i64()).unwrap_or(0) as f64),
            "relational_momentum": t.momentum,
        }),
    );

    let mut arbitration = Map::new();
    arbitration.insert("winning_drive".to_string(), json!(t.winning_drive));
    arbitration.insert("salience_score".to_string(), json!(t.salience_score));
    arbitration.insert("arbitration_status".to_string(), json!(t.arbitration_status));
    arbitration.insert("internal_friction".to_string(), json!(t.internal_friction));
    arbitration.insert("competing_drives".to_string(), json!(t.drives));

    let mut snapshot = Map::new();
    snapshot.insert("character_id".to_string(), t.state.get("character_id").cloned().unwrap_or(Json::Null));
    snapshot.insert("timestamp_or_movement".to_string(), json!(t.event_label));
    snapshot.insert("autonomic_state".to_string(), Json::Object(autonomic));
    snapshot.insert("affective_state".to_string(), Json::Object(affective));
    snapshot.insert("subconscious_bias".to_string(), Json::Object(bias));
    snapshot.insert("social_mask".to_string(), Json::Object(mask));
    snapshot.insert("relational_vectors".to_string(), Json::Object(vectors));
    snapshot.insert("priority_arbitration".to_string(), Json::Object(arbitration));
    let mut output = Map::new();
    output.insert("feels".to_string(), json!(t.feels));
    snapshot.insert("output_vector".to_string(), Json::Object(output));
    if !t.psychology.as_object().map(|m| m.is_empty()).unwrap_or(true) {
        snapshot.insert("psychology".to_string(), t.psychology.clone());
    }
    t.snapshot = snapshot;
    Ok(())
}
