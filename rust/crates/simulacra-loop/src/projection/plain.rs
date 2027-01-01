//! Plain-language model projection (port of the whitelist half of
//! `scripts/golem_loop_modules/projection.py`, Simulacra@ec38233).
//!
//! The packet whitelists plain names rather than blacklisting known labels,
//! so a new internal field can't ship by accident. Realm, mode, bias state,
//! impulse, drive, shape, arbitration status, band weights, cognitive regime,
//! pressure band, defense posture, facade, voice mode, hard-ban codes and event
//! kinds stay in the stored snapshot (contract §2.6) and never reach a model.

use serde_json::{json, Map};

use super::text::inactive_idle;
use crate::{arr, b, get_b, get_s, obj, s, Json};

pub fn words(identifier: &str) -> String {
    identifier.replace(['_', '-'], " ").trim().to_string()
}

/// Python truthiness: None, False, 0, 0.0, "", [], and {} are all falsy.
pub fn py_truthy(v: &Json) -> bool {
    match v {
        Json::Null => false,
        Json::Bool(b) => *b,
        Json::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Json::String(s) => !s.is_empty(),
        Json::Array(a) => !a.is_empty(),
        Json::Object(o) => !o.is_empty(),
    }
}

pub const THINKING_PLAIN_DELIBERATIVE: &str = "Thinking has its usual room. You can weigh things, hold more than one pull at once, and choose at your own pace.";
pub const THINKING_PLAIN_CONSTRAINED: &str = "Pressure has narrowed your thinking. The strongest pull carries more weight, and you are still the one choosing.";
pub const THINKING_PLAIN_REACTIVE: &str = "Your body has taken the lead. Deliberation, calm debate, and concession aren't available right now; what comes out comes as reflex, bluntness, or silence, and reasoning with yourself won't talk your body down in this moment.";

/// Packet label for the circuit (stored snapshot keeps deliberative|reactive).
pub fn host_cognitive_regime(body: &Json) -> String {
    let body_obj = obj(body);
    if simulacra_voice::pressure_is_acute(body_obj) {
        return "reactive".to_string();
    }
    if simulacra_voice::pressure_is_constrained(body_obj) {
        return "constrained_deliberative".to_string();
    }
    let band = get_s(body, "pressure_band");
    if band == Some("open") {
        let regime = get_s(body, "cognitive_regime").unwrap_or("deliberative");
        return if regime != "reactive" { "deliberative".to_string() } else { regime.to_string() };
    }
    get_s(body, "cognitive_regime").unwrap_or("deliberative").to_string()
}

/// One sentence for the circuit and the pressure band together.
pub fn plain_thinking(body: &Json) -> Option<String> {
    match host_cognitive_regime(body).as_str() {
        "deliberative" => Some(THINKING_PLAIN_DELIBERATIVE.to_string()),
        "constrained_deliberative" => Some(THINKING_PLAIN_CONSTRAINED.to_string()),
        "reactive" => Some(THINKING_PLAIN_REACTIVE.to_string()),
        _ => None,
    }
}

pub const STATUS_PLAIN: &[(&str, &str)] = &[
    ("dominant", "You tend to hold the upper hand with this person, and both of you know it."),
    ("yielding", "You tend to give ground with this person, more often than you'd like to admit."),
    ("equals", "You meet this person as equals; neither of you has to win the room."),
    ("deference", "You defer to this person, checking their weather before you settle your own."),
];

pub const MOMENTUM_PLAIN: &[(&str, &str)] = &[
    ("building", "This bond is still being built, and recent contact has been adding to it."),
    ("deepening", "This bond has been deepening; you're more known to each other than you were."),
    ("stable", "This bond is steady just now, neither growing nor wearing away."),
    ("eroding", "This bond has been wearing away, a little at a time."),
    ("brittle", "This bond feels brittle; it holds, but it wouldn't take much."),
    ("suspended", "This bond is suspended, neither ended nor alive in the ordinary way."),
    ("fractured", "This bond has cracked, and the crack is part of every contact now."),
];

/// Relational numbers stay; the stance and the direction get sentences.
pub fn plain_bond(vector: &Json) -> Json {
    let Some(v) = vector.as_object() else { return vector.clone() };
    let mut plain = Map::new();
    for (k, val) in v {
        if k == "status_dynamic" || k == "relational_momentum" {
            continue;
        }
        plain.insert(k.clone(), val.clone());
    }
    if let Some(st) = get_s(vector, "status_dynamic") {
        if let Some((_, text)) = STATUS_PLAIN.iter().find(|(k, _)| *k == st) {
            plain.insert("how_you_stand_with_each_other".to_string(), json!(text));
        }
    }
    if let Some(m) = get_s(vector, "relational_momentum") {
        if let Some((_, text)) = MOMENTUM_PLAIN.iter().find(|(k, _)| *k == m) {
            plain.insert("where_this_bond_is_going".to_string(), json!(text));
        }
    }
    Json::Object(plain)
}

pub const FACADE_PLAIN: &[(&str, &str)] = &[
    ("cool_politeness", "People usually meet a cool politeness from you, correct and a little distant, whatever is happening underneath."),
    ("cheerful_competence", "People usually meet cheerful competence from you, capable and bright, whatever it costs to keep up."),
    ("aloof_neutrality", "People usually meet an aloof neutrality from you, as if very little could reach you either way."),
    ("cool_professional_detachment", "People usually meet a cool professional detachment from you, all business and no visible seams."),
];

pub fn plain_facade(value: &str) -> Option<String> {
    if value.trim().is_empty() || value == "none" {
        return None;
    }
    if let Some((_, text)) = FACADE_PLAIN.iter().find(|(k, _)| *k == value) {
        return Some(text.to_string());
    }
    Some(format!("People usually meet {} from you, whatever is happening underneath.", words(value)))
}

pub const DEFENSE_PLAIN: &[(&str, &str)] = &[
    ("intellectualize", "When something lands, you tend to move it into your head and take it apart there, where it can't touch you directly."),
    ("fawn_placate", "When something lands, you tend to smooth the other person first, agreeing and soothing before you've checked what you actually think."),
    ("deflect_banter", "When something lands, you tend to turn it aside with humor, keeping the room light enough that nothing has to be faced yet."),
    ("cold_withdrawal", "When something lands, you tend to go cool and step back inside yourself, giving people less of you to reach."),
    ("preemptive_strike", "When something lands, you tend to strike first, before anyone else can get their blow in."),
    ("brace_stonewall", "When something lands, you tend to brace and go still behind your own wall, letting it break against you rather than answering it."),
];

/// Her habitual protection as behavior, or None when none is up.
pub fn plain_defense(value: &Json) -> Option<String> {
    let v = s(value)?;
    if v.is_empty() || v == "none" {
        return None;
    }
    if let Some((_, text)) = DEFENSE_PLAIN.iter().find(|(k, _)| *k == v) {
        return Some(text.to_string());
    }
    Some(format!("When something lands, you tend to {}.", words(v)))
}

/// The face she keeps on, what it's costing, and where it shows.
/// Scene time ships only Golem's humanized readings; raw seconds and the
/// scale factor stay in the stored request, because models misjudge raw
/// durations.
pub fn plain_scene_time(scene_time: &Json) -> Json {
    let Some(obj) = scene_time.as_object() else { return scene_time.clone() };
    let renames: &[(&str, &str)] = &[
        ("since_last_incoming", "since_someone_last_spoke"),
        ("subjective_since_last_incoming", "how_long_that_felt"),
        ("subjective_elapsed", "how_long_it_felt"),
        ("now_local", "now_where_you_are"),
        ("local_weekday", "weekday"),
        ("local_date", "date"),
        ("local_time", "time"),
    ];
    let dropped = ["elapsed_seconds", "seconds_since_last_incoming", "time_scale"];
    let mut plain = Map::new();
    for (key, value) in obj {
        if dropped.contains(&key.as_str()) {
            continue;
        }
        if key == "previous_contact" {
            if let Some(contact) = value.as_object() {
                let inner: Map<String, Json> = contact
                    .iter()
                    .filter(|(k, _)| !["event_id", "elapsed_seconds"].contains(&k.as_str()))
                    .map(|(k, v)| {
                        let new_key = renames.iter().find(|(old, _)| old == k).map(|(_, new)| new.to_string()).unwrap_or_else(|| k.clone());
                        (new_key, v.clone())
                    })
                    .collect();
                plain.insert("last_time_with_this_person".to_string(), Json::Object(inner));
            }
            continue;
        }
        let new_key = renames.iter().find(|(old, _)| old == key).map(|(_, new)| new.to_string()).unwrap_or_else(|| key.clone());
        plain.insert(new_key, value.clone());
    }
    Json::Object(plain)
}

pub fn plain_mask(mask: &Json) -> Json {
    let Some(m) = mask.as_object() else { return Json::Object(Map::new()) };
    if m.is_empty() {
        return Json::Object(Map::new());
    }
    let mut plain = Map::new();
    if let Some(face) = get_s(mask, "facade_type").and_then(plain_facade) {
        plain.insert("face_people_usually_meet".to_string(), json!(face));
    }
    if let Some(strain) = mask.get("mask_strain").and_then(|v| v.as_f64()) {
        plain.insert("effort_it_is_taking".to_string(), json!(strain));
    }
    if mask.get("mask_fracture").is_some() {
        plain.insert("it_is_slipping".to_string(), json!(b(&mask["mask_fracture"]).unwrap_or(false)));
    }
    if let Some(tell) = get_s(mask, "fracture_tell") {
        if !tell.is_empty() && tell != "none" {
            plain.insert("where_it_shows".to_string(), json!(tell.replace('_', " ")));
        }
    }
    Json::Object(plain)
}

pub const EVENT_PLAIN: &[(&str, &str)] = &[
    ("incoming", "Someone has spoken to you, and this turn answers them."),
    ("idle", "This is your own time. Nobody new has arrived, and the moment is yours to spend or leave quiet."),
    ("plan", "Something you planned has come due."),
    ("world", "Something has happened around you."),
    ("daylight", "A note has been left for you in daylight, disclosing something done on your behalf."),
];

pub const RESPONSE_PLAIN: &[(&str, &str)] = &[
    ("accepted", "They accepted what you reached out with."),
    ("declined", "They declined what you reached out with."),
    ("deferred", "They put off what you reached out with; it isn't a no, and it isn't a yes."),
    ("withdrawn", "What you reached out with was withdrawn."),
];

/// The scene, with the turn's kind said plainly. Unknown host fields and IDs
/// stay; the machinery around them goes.
pub fn plain_event(scene: &Json) -> Json {
    let Some(obj) = scene.as_object() else { return scene.clone() };
    let mut plain = Map::new();
    for (k, v) in obj {
        match k.as_str() {
            "kind" | "trigger" | "depiction" => {}
            "scene_characters" => {
                plain.insert("who_is_in_the_scene".to_string(), v.clone());
            }
            "interpersonal_response" => {
                let text = RESPONSE_PLAIN
                    .iter()
                    .find(|(code, _)| Some(*code) == get_s(v, "").or_else(|| v.as_str()))
                    .map(|(_, t)| t.to_string())
                    .unwrap_or_else(|| v.to_string());
                plain.insert("how_they_answered_you".to_string(), json!(text));
            }
            "activity_due" => {
                plain.insert("activity_that_came_due".to_string(), v.clone());
            }
            "world_result" => {
                plain.insert("observed_world_change".to_string(), plain_world_result(v));
            }
            _ => {
                plain.insert(k.clone(), v.clone());
            }
        }
    }
    if scene.get("world_result").is_some() {
        plain.insert("what_this_turn_is".to_string(), json!(WORLD_RESULT_SENTENCE));
    } else if get_s(scene, "trigger") == Some("behavior_timer") {
        plain.insert(
            "what_this_turn_is".to_string(),
            json!("This is your own time, and a moment has come to decide whether you want to do anything with it. Doing nothing is a real choice."),
        );
    } else if let Some(kind) = get_s(scene, "kind") {
        let text = EVENT_PLAIN
            .iter()
            .find(|(k, _)| *k == kind)
            .map(|(_, t)| t.to_string())
            .unwrap_or_else(|| format!("This turn is {}.", words(kind)));
        plain.insert("what_this_turn_is".to_string(), json!(text));
    }
    Json::Object(plain)
}

pub const DELIVERY_PLAIN: &[(&str, &str)] = &[
    ("pending", "It's waiting to be sent."),
    ("in_flight", "It's on its way; nobody knows yet whether it landed."),
    ("sent", "It was sent."),
    ("blocked", "It couldn't go out then, so nothing reached them."),
    ("unavailable", "That wasn't available, so it didn't happen."),
    ("failed", "Sending it failed."),
    ("unknown", "Nobody knows whether it landed."),
    ("withdrawn", "You withdrew it before it went anywhere."),
    ("selected", "You chose it, and it was there to choose."),
    ("completed", "It happened and it's finished."),
    ("ongoing", "It's still underway."),
    ("refuse", "You refused."),
    ("defer", "You put it off."),
    ("withdraw", "You withdrew."),
    ("continue", "You kept going with what was already underway."),
    ("interrupt", "You interrupted what was underway."),
    ("propose", "You proposed something new."),
    ("inactive", "You chose to do nothing with that moment."),
    ("accept", "You accepted."),
];

fn delivery_plain(value: &str) -> String {
    DELIVERY_PLAIN
        .iter()
        .find(|(k, _)| *k == value)
        .map(|(_, t)| t.to_string())
        .unwrap_or_else(|| words(value))
}

pub const WORLD_OUTCOMES: &[(&str, &str)] = &[
    ("tool_pending", "The action is waiting for the host."),
    ("tool_in_flight", "An attempt is underway. Its result is unconfirmed."),
    ("completed", "The host confirmed the action completed."),
    ("unavailable", "The tool was unavailable. The action did not happen."),
    ("blocked", "The action was blocked."),
    ("failed", "The attempt failed."),
    ("unknown", "The attempt's outcome is unknown."),
];

pub fn world_outcome(value: &str) -> String {
    WORLD_OUTCOMES
        .iter()
        .find(|(k, _)| *k == value)
        .map(|(_, t)| t.to_string())
        .unwrap_or_else(|| words(value))
}

/// A verified world result, said plainly.
pub fn plain_world_result(entry: &Json) -> Json {
    let mut plain = Map::new();
    if let Some(status) = get_s(entry, "status") {
        plain.insert("how_it_came_out".to_string(), json!(world_outcome(status)));
    }
    if let Some(result) = entry.get("result") {
        plain.insert("observed_world_result".to_string(), result.clone());
    }
    if let Some(expected) = entry.pointer("/initiative/expected") {
        plain.insert("what_you_expected".to_string(), expected.clone());
    }
    Json::Object(plain)
}

/// The frozen world inventory for this turn, with results said plainly.
pub fn plain_world(world: &Json) -> Json {
    let Some(obj) = world.as_object() else { return world.clone() };
    let mut plain = obj.clone();
    if let Some(results) = plain.get("results").and_then(|r| r.as_array()) {
        plain.insert(
            "results".to_string(),
            Json::Array(results.iter().map(plain_world_result).collect()),
        );
    }
    Json::Object(plain)
}

/// behavior_context in model terms: drives lose their band codes and sources.
pub fn plain_behavior(context: &Json) -> Json {
    let Some(obj) = context.as_object() else { return context.clone() };
    let mut plain = obj.clone();
    if let Some(drives) = plain.get("drives").cloned() {
        if drives.is_object() {
            let mut plain_drives = Map::new();
            if let Some(boredom) = drives.get("boredom") {
                let mut b = Map::new();
                if let Some(b_obj) = boredom.as_object() {
                    for (k, v) in b_obj {
                        b.insert(if k == "band" { "how_strong".to_string() } else { k.clone() }, v.clone());
                    }
                }
                plain_drives.insert("boredom".to_string(), Json::Object(b));
            }
            if let Some(curiosity) = drives.get("curiosity").and_then(|c| c.as_array()) {
                let items: Vec<Json> = curiosity
                    .iter()
                    .map(|target| {
                        let mut t = Map::new();
                        if let Some(t_obj) = target.as_object() {
                            for (k, v) in t_obj {
                                if k == "source" {
                                    continue;
                                }
                                t.insert(if k == "band" { "how_strong".to_string() } else { k.clone() }, v.clone());
                            }
                        }
                        Json::Object(t)
                    })
                    .collect();
                plain_drives.insert("curiosity".to_string(), Json::Array(items));
            }
            plain.insert("drives".to_string(), Json::Object(plain_drives));
        }
    }
    if let Some(possibilities) = plain.get("possibilities").and_then(|p| p.as_array()) {
        let items: Vec<Json> = possibilities
            .iter()
            .map(|item| {
                let mut p = Map::new();
                for key in ["id", "available"] {
                    if let Some(v) = item.get(key) {
                        p.insert(key.to_string(), v.clone());
                    }
                }
                Json::Object(p)
            })
            .collect();
        plain.insert("possibilities".to_string(), Json::Array(items));
    }
    if let Some(acquired) = plain.remove("acquired").and_then(|v| v.as_array().cloned()) {
        let items: Vec<Json> = acquired
            .iter()
            .map(|item| {
                if let Some(obj) = item.as_object() {
                    let mut p = Map::new();
                    for key in ["id", "description", "available"] {
                        if let Some(v) = obj.get(key) {
                            p.insert(key.to_string(), v.clone());
                        }
                    }
                    Json::Object(p)
                } else {
                    item.clone()
                }
            })
            .collect();
        plain.insert("possibilities_you_discovered".to_string(), Json::Array(items));
    }
    if let Some(recent_delivery) = plain.remove("recent_delivery").and_then(|v| v.as_array().cloned()) {
        let mut deliveries = Vec::new();
        for item in recent_delivery {
            let Some(obj) = item.as_object() else { continue };
            let mut entry = Map::new();
            for key in ["id", "recipient"] {
                if let Some(v) = obj.get(key) {
                    entry.insert(key.to_string(), v.clone());
                }
            }
            if let Some(status) = get_s(&item, "status") {
                entry.insert("how_it_came_out".to_string(), json!(delivery_plain(status)));
            }
            deliveries.push(Json::Object(entry));
        }
        plain.insert("messages_you_recently_sent".to_string(), Json::Array(deliveries));
    }
    if let Some(previous) = plain.remove("previous_judgment") {
        if let Some(choice) = previous.get("choice").and_then(s) {
            if py_truthy(&previous["choice"]) {
                plain.insert(
                    "what_you_decided_about_this_before".to_string(),
                    json!(format!("{} That decision stands until circumstances change or you actually revise it.", delivery_plain(choice))),
                );
            }
        }
    }
    Json::Object(plain)
}

/// Past turns keep her words and lose their bookkeeping.
pub fn plain_recent(recent: &[Json]) -> Vec<Json> {
    let mut out = Vec::new();
    for entry in recent {
        let Some(obj) = entry.as_object() else {
            out.push(entry.clone());
            continue;
        };
        let mut plain = Map::new();
        for (k, v) in obj {
            if matches!(k.as_str(), "kind" | "status" | "behavior_resolution" | "behavior" | "interpersonal_response") {
                continue;
            }
            if matches!(k.as_str(), "action" | "outcome")
                && inactive_idle(get_s(entry, "kind"), entry.get("behavior").unwrap_or(&Json::Null), entry.get("behavior_resolution").unwrap_or(&Json::Null))
            {
                // An inactive turn's wording never echoes; see compact_recent_events.
                continue;
            }
            plain.insert(k.clone(), v.clone());
        }
        if let Some(kind) = get_s(entry, "kind") {
            let text = EVENT_PLAIN
                .iter()
                .find(|(k, _)| *k == kind)
                .map(|(_, t)| t.to_string())
                .unwrap_or_else(|| format!("That turn was {}.", words(kind)));
            plain.insert("what_that_turn_was".to_string(), json!(text));
        }
        if let Some(resp) = get_s(entry, "interpersonal_response") {
            let text = RESPONSE_PLAIN
                .iter()
                .find(|(code, _)| *code == resp)
                .map(|(_, t)| t.to_string())
                .unwrap_or_else(|| resp.to_string());
            plain.insert("how_they_answered_you".to_string(), json!(text));
        }
        if let Some(behavior) = entry.get("behavior").and_then(|b| b.as_object()) {
            if let Some(choice) = get_s(&Json::Object(behavior.clone()), "choice") {
                let mut chose = delivery_plain(choice);
                if choice == "select" {
                    if let Some(branch) = behavior.get("branch").and_then(|v| v.as_str()) {
                        chose = format!("You chose to {}.", words(branch));
                    }
                }
                plain.insert("what_you_chose".to_string(), json!(chose));
                if let Some(reason) = behavior.get("reason").and_then(|v| v.as_str()) {
                    plain.insert("why_you_chose_it".to_string(), json!(reason));
                }
            }
        }
        if let Some(resolution) = entry.get("behavior_resolution").and_then(|r| r.as_object()) {
            let outcome = resolution
                .get("delivery_status")
                .or_else(|| resolution.get("status"))
                .and_then(|v| v.as_str());
            if resolution.get("action_id").is_some() {
                if let Some(o) = outcome {
                    plain.insert("how_it_came_out".to_string(), json!(world_outcome(o)));
                }
                if let Some(result) = resolution.get("result").and_then(|v| v.as_str()) {
                    plain.insert("observed_world_result".to_string(), json!(result));
                }
            } else if let Some(o) = outcome {
                plain.insert("how_it_came_out".to_string(), json!(delivery_plain(o)));
            }
            for key in ["delivery_id", "acquired_branch"] {
                if let Some(v) = resolution.get(key) {
                    if py_truthy(v) {
                        plain.insert(key.to_string(), v.clone());
                    }
                }
            }
        }
        out.push(Json::Object(plain));
    }
    out
}

pub const MEMORY_PLAIN: &[(&str, &str)] = &[
    ("detailed", "You remember this in detail, because it mattered."),
    ("footnote", "This comes back as a fragment; something had to cue it."),
    ("episode", "This is an approximate recollection. Leave uncertain wording and details open."),
    ("dream", "This is something you dreamed, not something that happened."),
];

pub fn plain_memory(memory: &Json) -> Json {
    let Some(obj) = memory.as_object() else { return memory.clone() };
    let mut plain = Map::new();
    for (k, v) in obj {
        if matches!(k.as_str(), "kind" | "detail" | "source") {
            continue;
        }
        plain.insert(k.clone(), v.clone());
    }
    if let Some(kind) = get_s(memory, "kind") {
        if let Some((_, text)) = MEMORY_PLAIN.iter().find(|(k, _)| *k == kind) {
            plain.insert("how_it_comes_back".to_string(), json!(text));
        }
    }
    if get_s(memory, "detail") == Some("key_point") {
        plain.insert("what_survived".to_string(), json!("The key point survived; the rest didn't, so don't invent it."));
    }
    Json::Object(plain)
}

pub fn plain_sleep(value: &Json) -> Option<String> {
    match s(value)? {
        "dreaming" | "rem" => Some("You are in the dreaming part of sleep.".to_string()),
        "light" => Some("You are in the lighter part of sleep.".to_string()),
        "deep" => Some("You are in the deeper, quieter part of sleep.".to_string()),
        other => Some(format!("You are {} in sleep.", words(other))),
    }
}

/// A drive as the model may see it: the pull in plain words and its weight.
/// Band weights crown the stored winner, so on a dormant turn they don't ship.
pub fn plain_drive(drive: &Json, dormant: bool) -> Json {
    let name = get_s(drive, "drive_name").unwrap_or("");
    let mut plain = get_s(drive, "plain").unwrap_or("").to_string();
    if plain.is_empty() && name.ends_with("_containment") {
        plain = "One pull is toward containing what this pressure stirs up.".to_string();
    }
    if plain.is_empty() && name.starts_with("defend_") {
        plain = "One pull is toward defending the place this actually lands.".to_string();
    }
    if plain.is_empty() {
        plain = FALLBACK_DRIVE_PLAIN
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, t)| t.to_string())
            .unwrap_or_default();
    }
    let mut item = Map::new();
    item.insert("plain".to_string(), json!(plain));
    if let Some(sal) = drive.get("salience") {
        item.insert("salience".to_string(), sal.clone());
    }
    if !dormant {
        if let Some(w) = drive.get("band_weight") {
            item.insert("how_much_it_weighs_now".to_string(), w.clone());
        }
    }
    Json::Object(item)
}

pub const FALLBACK_DRIVE_PLAIN: &[(&str, &str)] = &[
    ("broadcast_entertainment_control", "One pull is toward keeping the broadcast shaped and entertaining."),
    ("warm_presence_and_intake", "One pull is toward warmth, presence, and taking something in."),
    ("self_protection", "One pull is toward protecting yourself from what is landing."),
];

pub const MACHINERY_IMPULSES: &[&str] = &[
    "no_realm_pull_claimed", "reframe_and_deflect", "lean_in_and_steer", "none", "freeze", "brace",
];

/// The strongest pressure in plain words, or None on a dormant turn (the
/// stored winner stays in the snapshot for band weights and telemetry).
pub fn leading_pull(snapshot: &Json) -> Option<String> {
    if snapshot.pointer("/psychology/mode").and_then(|v| v.as_str()) == Some("dormant") {
        return None;
    }
    let arbitration = snapshot.get("priority_arbitration").cloned().unwrap_or(Json::Null);
    if get_s(&arbitration, "arbitration_status") == Some("impulse_override") {
        return get_s(&snapshot["affective_state"], "impulse").map(|s| s.to_string());
    }
    let winner = get_s(&arbitration, "winning_drive").unwrap_or("");
    let dormant = snapshot.pointer("/psychology/mode").and_then(|v| v.as_str()) == Some("dormant");
    for drive in arr(arbitration.get("competing_drives").unwrap_or(&Json::Null)) {
        if get_s(drive, "drive_name") == Some(winner) {
            let plain = plain_drive(drive, dormant);
            return get_s(&plain, "plain").map(|s| s.to_string()).filter(|p| !p.is_empty());
        }
    }
    None
}

/// What arbitration did, said the way it feels from inside.
pub fn plain_pulls_sit(snapshot: &Json) -> Option<String> {
    if snapshot.pointer("/psychology/mode").and_then(|v| v.as_str()) == Some("dormant") {
        return Some(
            "No pull is claiming you right now. The quiet doesn't owe a winner, and whatever you do with it is yours to choose.".to_string(),
        );
    }
    let status = snapshot.pointer("/priority_arbitration/arbitration_status").and_then(|v| v.as_str());
    match status {
        Some("arbitrated") => Some("One pull is in front, and the others are still on the table.".to_string()),
        Some("constrained_deliberative") => Some(
            "One pull is in front. The others haven't gone anywhere, but pressure has made them weigh less than they usually would.".to_string(),
        ),
        Some("bypassed_reactive") => Some(
            "Your body moved before any pull could be weighed. The pulls are still yours to look at later; they didn't get a vote in this moment.".to_string(),
        ),
        Some("impulse_override") => Some(
            "A sudden urge has moved in front of the slower pulls. It's strong, and it's still yours to follow or refuse.".to_string(),
        ),
        _ => None,
    }
}

/// The whitelist rendering of the stored psychology block: plain names only.
/// Realm, mode, bias state, impulse and shape identifiers stay in the snapshot.
pub fn model_psychology(psychology: &Json) -> Json {
    let mut model = Map::new();
    let fields = [
        ("agency_note", "how_to_hold_this"),
        ("lens", "where_attention_goes_first"),
        ("core_struggle", "what_stays_hard"),
        ("selection_remainder", "what_wasnt_selected"),
        ("pressure", "pressure"),
        ("quiet_state", "this_quiet"),
    ];
    for (internal, plain) in fields {
        if let Some(v) = psychology.get(internal) {
            if !v.is_null() && !(v.as_str().map(|s| s.is_empty()).unwrap_or(false)) {
                model.insert(plain.to_string(), v.clone());
            }
        }
    }
    if let Some(protection) = psychology.get("defense_posture").and_then(plain_defense) {
        // Only when it's actually up: on a quiet turn nothing is being defended.
        model.insert("how_you_protect_yourself_right_now".to_string(), json!(protection));
    }
    if psychology.get("available_transitions").is_some() {
        model.insert(
            "if_something_starts".to_string(),
            json!("Pressure could rise, or something could open up. Neither has happened, and this quiet doesn't owe either one."),
        );
    }
    if psychology.get("impulse_plain").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false) {
        let active = [
            ("meaning", "what_this_can_feel_like"),
            ("impulse_plain", "pull_in_front"),
            ("counter_impulse_plain", "pull_the_other_way"),
            ("outward", "how_it_can_look"),
            ("possible_signs", "things_that_might_show"),
            ("relief_in_the_loop", "relief_that_leaves_things_as_they_are"),
            ("relief_on_passage", "relief_of_the_other_kind"),
            ("relief_caution", "about_relief"),
            ("waiting_note", "about_waiting"),
            ("off_page_available_shape_pulls", "ways_this_pressure_can_come_out"),
            ("shapes_note", "about_these_ways"),
        ];
        for (internal, plain) in active {
            if let Some(v) = psychology.get(internal) {
                if !v.is_null() {
                    model.insert(plain.to_string(), v.clone());
                }
            }
        }
    }
    let answering = psychology.get("answering").cloned().unwrap_or(Json::Null);
    match get_s(&answering, "side") {
        Some("wound") => {
            let name = get_s(&answering, "name").unwrap_or("");
            model.insert(
                "what_is_answering".to_string(),
                json!(if name.is_empty() {
                    "An old hurt is close to the surface in this moment.".to_string()
                } else {
                    format!("An old hurt is close to the surface in this moment, the one you know as {name}.")
                }),
            );
        }
        Some("gift") => {
            let name = get_s(&answering, "name").unwrap_or("");
            model.insert(
                "what_is_answering".to_string(),
                json!(if name.is_empty() {
                    "Something steadier and more generous in you is in reach.".to_string()
                } else {
                    format!("Something steadier and more generous in you is in reach, the part you know as {name}.")
                }),
            );
        }
        Some("none") => {
            model.insert(
                "what_is_answering".to_string(),
                json!("Neither an old hurt nor anything steadier is being called on. This moment is just itself."),
            );
        }
        _ => {}
    }
    if let Some(latent) = psychology.get("latent_activated") {
        if let Some(lens) = get_s(latent, "lens") {
            if !lens.is_empty() {
                let mut stirred = Map::new();
                stirred.insert("where_attention_also_goes".to_string(), json!(lens));
                if let Some(imp) = get_s(latent, "impulse_plain") {
                    if !imp.is_empty() {
                        stirred.insert("pull".to_string(), json!(imp));
                    }
                }
                model.insert("also_stirred".to_string(), Json::Object(stirred));
            }
        }
    }
    Json::Object(model)
}

/// Body region identifiers in the words a person uses for her own body.
pub fn plain_region(region: &str) -> String {
    words(region)
}

pub const BODY_READING_NAMES: &[(&str, &str)] = &[
    ("hrv", "pulse_variation"),
    ("peripheral_perfusion", "circulation_in_hands_and_feet"),
    ("muscle_tension", "muscle_tension"),
    ("postural_bracing", "bracing_in_your_posture"),
    ("vocal_register", "where_your_voice_sits"),
    ("register_shift", "how_far_your_voice_has_moved"),
    ("energy_expenditure", "effort_your_body_is_spending"),
];

/// The whitelisted body fields, in the stored whitelist's order. Anything
/// else in the raw snapshot (endocrine_state, fatigue, hunger, sleep_debt,
/// polyvagal_mode, sexual_drive, tolerance fields, ...) is ledger state, not
/// something a character reads on her own page, and never ships.
const BODY_WHITELIST: &[&str] = &[
    "cognitive_regime",
    "pressure_band",
    "involuntary_response",
    "stress",
    "arousal",
    "sexual_arousal",
    "lingering_arousal",
    "physical_pleasure",
    "sexual_pleasure",
    "social_comfort",
    "playful_stimulation",
    "visceral_comfort",
    "body_temperature",
    "musculoskeletal_soreness",
    "ocular_fatigue",
    "headache",
    "orgasm",
    "orgasm_recovery",
    "somatic_map",
    "somatic_telemetry",
    "emotional_distress",
    "activity",
    "sleep_stage",
    "physical_pain",
    "exertion",
    "cold_exposure",
    "heat_exposure",
    "noise_exposure",
    "bright_light_exposure",
    "cold_discomfort",
    "heat_discomfort",
    "noise_discomfort",
    "bright_light_discomfort",
];

/// Classifications become sentences; only measured numbers ship under their
/// own names.
const BODY_CLASSIFIED: &[&str] = &[
    "cognitive_regime",
    "pressure_band",
    "involuntary_response",
    "sleep_stage",
    "somatic_telemetry",
    "somatic_map",
];

/// The model's body: measured numbers keep their plain names and values;
/// classifications become sentences; at-rest values are omitted.
pub fn plain_body(body_full: &Json) -> Json {
    let mut context_body = Map::new();
    if let Some(activity) = body_full.get("activity") {
        context_body.insert("activity".to_string(), activity.clone());
    }
    for key in BODY_WHITELIST {
        if *key == "activity" || BODY_CLASSIFIED.contains(key) {
            continue;
        }
        let Some(value) = body_full.get(*key) else { continue };
        // At-rest values (0, false, none, null, {}, body_temperature 50)
        // carry no guidance, so they are omitted; an absent field means rest.
        let resting = value.is_null()
            || value.as_f64() == Some(0.0)
            || b(value) == Some(false)
            || s(value) == Some("none")
            || (key == &"body_temperature" && value.as_f64() == Some(50.0))
            || value.as_object().map(|o| o.is_empty()).unwrap_or(false);
        if !resting {
            context_body.insert(key.to_string(), value.clone());
        }
    }
    if let Some(map) = body_full.get("somatic_map").and_then(|v| v.as_object()) {
        // Golem picks the one sensation pressing hardest; the model only
        // decides whether to voice it. The full map stays in the stored request.
        let best = map.iter()
            .flat_map(|(region, sensations)| {
                sensations.as_object().into_iter().flatten()
                    .map(move |(sensation, intensity)| (intensity.clone(), region.clone(), sensation.clone()))
            })
            .max_by(|a, b| a.0.as_f64().unwrap_or(0.0).partial_cmp(&b.0.as_f64().unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
        if let Some((intensity, region, sensation)) = best {
            let band = crate::projection::guidance::cue_band(&intensity);
            let band_part = match band {
                Some(band) => format!(" — {band} ({}/100).", intensity.as_f64().unwrap_or(0.0).round() as i64),
                None => format!(" ({}/100).", intensity.as_f64().unwrap_or(0.0).round() as i64),
            };
            context_body.insert("pressing_body_cue".to_string(), json!(format!(
                "What presses on your body hardest right now: {sensation} in your {}{band_part}",
                plain_region(&region))));
        }
    }
    if let Some(telemetry) = body_full.get("somatic_telemetry").and_then(|v| v.as_object()) {
        if !telemetry.is_empty() {
            let mut readings = Map::new();
            for (k, v) in telemetry {
                let name = BODY_READING_NAMES
                    .iter()
                    .find(|(old, _)| *old == k.as_str())
                    .map(|(_, new)| new.to_string())
                    .unwrap_or_else(|| k.clone());
                readings.insert(name, v.clone());
            }
            context_body.insert("body_readings".to_string(), Json::Object(readings));
        }
    }
    if let Some(thinking) = plain_thinking(body_full) {
        context_body.insert("how_your_thinking_sits".to_string(), json!(thinking));
    }
    match get_s(body_full, "involuntary_response") {
        Some("freeze") => {
            context_body.insert(
                "what_your_body_did_on_its_own".to_string(),
                json!("It froze. Stillness arrived before any decision did, and words may come late or not at all."),
            );
        }
        Some("brace") => {
            context_body.insert(
                "what_your_body_did_on_its_own".to_string(),
                json!("It braced. Your shoulders and stance took the impact before you decided anything about it."),
            );
        }
        _ => {}
    }
    if let Some(stage) = plain_sleep(&body_full.get("sleep_stage").cloned().unwrap_or(Json::Null)) {
        context_body.insert("where_you_are_in_sleep".to_string(), json!(stage));
    }
    Json::Object(context_body)
}

lazy_static::lazy_static! {
    static ref REALM_REF: regex::Regex =
        regex::Regex::new(r"\bRealm[\s_]+(VIII|VII|III|II|IV|VI|IX|I|V|X)\b").unwrap();
    static ref REALM_BARE: regex::Regex =
        regex::Regex::new(r"^(VIII|VII|III|II|IV|VI|IX|I|V|X)$").unwrap();
}

/// The Realm a configuration entry points at, or None for authored prose.
pub fn route_key(value: &Json, catalog: &Json) -> Option<String> {
    if let Some(obj) = value.as_object() {
        let raw = obj.get("realm").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if let Some(c) = REALM_REF.captures(&raw) {
            return Some(c[1].to_string());
        }
        if let Some(c) = REALM_BARE.captures(raw.trim()) {
            return Some(c[1].to_string());
        }
        return None;
    }
    if let Some(text) = value.as_str() {
        if let Some(c) = REALM_REF.captures(text) {
            return Some(c[1].to_string());
        }
        if let Some(names) = catalog.get("realms").and_then(|r| r.as_object()) {
            let lookup: std::collections::HashMap<String, String> = names
                .iter()
                .filter_map(|(k, p)| p.get("name").and_then(|n| n.as_str()).map(|n| (n.to_lowercase(), k.clone())))
                .collect();
            return lookup.get(&text.trim().to_lowercase()).cloned();
        }
    }
    None
}

fn plain_route(catalog: &Json, key: &str, weight: Option<&Json>) -> Option<Json> {
    let profile = catalog.get("realms").and_then(|r| r.get(key))?.as_object()?;
    let mut route = Map::new();
    if let Some(lens) = profile.get("perceptual_lens") {
        route.insert("where_attention_goes".to_string(), lens.clone());
    }
    if let Some(struggle) = profile.get("core_struggle") {
        route.insert("what_stays_hard".to_string(), struggle.clone());
    }
    if let Some(w) = weight {
        route.insert("weight".to_string(), w.clone());
    }
    Some(Json::Object(route))
}

/// Card configuration doesn't ship as configuration: the model gets what the
/// routes actually do to attention, in plain words. Authored prose ships
/// as written.
pub fn model_identity_anchor(anchor: &Json, psychology_present: bool, catalog: &Json) -> Json {
    let Some(obj) = anchor.as_object() else { return anchor.clone() };
    let mut model = Map::new();
    for (key, value) in obj {
        match key.as_str() {
            "cognitive_bias" => {
                model.insert("what_pressure_finds_in_you".to_string(), value.clone());
            }
            "cognitive_gift" => {
                model.insert("what_steadies_you".to_string(), value.clone());
            }
            "defense_posture" => {
                if let Some(protection) = plain_defense(value) {
                    model.insert("how_you_tend_to_protect_yourself".to_string(), json!(protection));
                }
            }
            "social_facade" => {
                if let Some(face) = plain_facade(value.as_str().unwrap_or("")) {
                    model.insert("face_people_usually_meet".to_string(), json!(face));
                }
            }
            "voice" => {
                model.insert("voice".to_string(), plain_voice_config(value));
            }
            _ => {
                model.insert(key.clone(), value.clone());
            }
        }
    }
    let focus = model.remove("active_focus");
    if let Some(focus) = focus {
        if !psychology_present {
            if let Some(key) = route_key(&focus, catalog) {
                if let Some(route) = plain_route(catalog, &key, None) {
                    model.insert("where_attention_tends_to_go".to_string(), route);
                }
            }
        }
    }
    let latent = model.remove("latent_anchors");
    if let Some(items) = latent.and_then(|v| v.as_array().cloned()) {
        let mut routes = Vec::new();
        for item in &items {
            let key = route_key(item, catalog);
            let weight = item.get("weight");
            let route = key.as_deref().and_then(|k| plain_route(catalog, k, weight));
            // An entry the machinery can't parse is authored prose; it stays.
            routes.push(route.unwrap_or_else(|| item.clone()));
        }
        if !routes.is_empty() {
            model.insert("other_routes_you_know".to_string(), Json::Array(routes));
        }
    }
    Json::Object(model)
}

pub const RESIDUE_MACHINERY: &[&str] = &[
    "winning_drive", "realm", "realm_name", "mode", "bias_state", "active_focus",
    "latent_activated", "impulse", "drive_name", "arbitration", "regime",
    "pressure_band", "cognitive_regime", "arbitration_status", "defense_posture",
    "social_facade", "facade_type", "active_mode", "relevance",
];

lazy_static::lazy_static! {
    static ref RESIDUE_TELEMETRY: regex::Regex = {
        let assignments = RESIDUE_MACHINERY.join("|");
        regex::Regex::new(&format!(r"\b(?:{assignments})=[^;]*;?\s*")).unwrap()
    };
    static ref BEHAVIOR_CODE: regex::Regex =
        regex::Regex::new(r"\bbehavior (select|continue|interrupt|refuse|defer|withdraw|propose|inactive)\b").unwrap();
    static ref ACTIVITY_CODE: regex::Regex =
        regex::Regex::new(r"\bactivity (start|complete|extend|interrupt|resume)\s*([A-Za-z0-9_.:-]*)").unwrap();
}

/// Residue may surface turns later, so telemetry stored beside it mustn't ride
/// back into a later model packet. What she chose, her reasons, and the
/// consequence are hers and stay.
pub fn model_residue(residue: &Json) -> Json {
    let Some(obj) = residue.as_object() else { return residue.clone() };
    let mut clean = Map::new();
    for (k, v) in obj {
        if RESIDUE_MACHINERY.contains(&k.as_str()) {
            continue;
        }
        clean.insert(k.clone(), v.clone());
    }
    if let Some(avail) = clean.get("available_because").and_then(|v| v.as_str()).map(|s| s.to_string()) {
        let stripped = RESIDUE_TELEMETRY.replace_all(&avail, "").trim_matches(|c| c == ' ' || c == ';').to_string();
        if stripped.is_empty() {
            clean.remove("available_because");
        } else {
            clean.insert("available_because".to_string(), json!(stripped));
        }
    }
    if let Some(chosen) = clean.get("chosen").and_then(|v| v.as_str()).map(|s| s.to_string()) {
        let rewritten = BEHAVIOR_CODE.replace_all(&chosen, |c: &regex::Captures| {
            delivery_plain(&c[1]).to_string()
        });
        clean.insert("chosen".to_string(), json!(rewritten.to_string()));
    }
    if let Some(consequence) = clean.get("consequence").and_then(|v| v.as_str()).map(|s| s.to_string()) {
        let rewritten = ACTIVITY_CODE.replace_all(&consequence, |c: &regex::Captures| {
            let verb = match &c[1] {
                "start" => "you started",
                "complete" => "you finished",
                "extend" => "you gave more time to",
                "interrupt" => "you interrupted",
                "resume" => "you picked back up",
                _ => "you acted on",
            };
            if c[2].is_empty() {
                format!("{verb} an activity")
            } else {
                format!("{verb} {}", &c[2])
            }
        });
        let rewritten = rewritten.replace(
            "blocked; body and goals unchanged",
            "It couldn't happen, so your body and goals stayed as they were",
        );
        clean.insert("consequence".to_string(), json!(rewritten.to_string()));
    }
    Json::Object(clean)
}

/// Contract §2.6: hosts branch on the turn type from these exact sentences
/// when the packet no longer carries `event.kind` (reading it from the stored
/// request is the better habit).
pub const OWN_TIME_SENTENCE: &str = "This is your own time. Nobody new has arrived, and the moment is yours to spend or leave quiet.";
pub const BEHAVIOR_TIMER_SENTENCE: &str = "This is your own time, and a moment has come to decide whether you want to do anything with it. Doing nothing is a real choice.";
pub const WORLD_RESULT_SENTENCE: &str = "The host has reported what happened to something you started.";

/// Map a projected event back to its turn kind: explicit `kind` first (raw
/// payloads), then the documented plain sentences.
pub fn event_kind_of(event: &Json) -> Option<String> {
    if let Some(kind) = get_s(event, "kind") {
        return Some(kind.to_string());
    }
    match get_s(event, "what_this_turn_is") {
        Some(s) if s == BEHAVIOR_TIMER_SENTENCE || s == OWN_TIME_SENTENCE => Some("idle".to_string()),
        Some("Someone has spoken to you, and this turn answers them.") => Some("incoming".to_string()),
        Some("Something you planned has come due.") => Some("plan".to_string()),
        Some("Something has happened around you.") => Some("world".to_string()),
        Some(s) if s == WORLD_RESULT_SENTENCE => Some("world".to_string()),
        Some(s) if s.starts_with("A note has been left for you in daylight") => Some("daylight".to_string()),
        _ => None,
    }
}

/// True when the projected event is a behavior-timer turn (plain sentence or
/// explicit trigger).
pub fn is_behavior_timer_event(event: &Json) -> bool {
    if get_s(event, "trigger") == Some("behavior_timer") || get_s(event, "kind") == Some("behavior_timer") {
        return true;
    }
    get_s(event, "what_this_turn_is") == Some(BEHAVIOR_TIMER_SENTENCE)
}

/// A conversational lean the body and the scene produced, in words.
pub fn plain_conversation_intent(intent: &Json) -> Json {
    let Some(obj) = intent.as_object() else { return intent.clone() };
    let brief = obj.get("delivery").and_then(|v| v.as_str()) == Some("brief");
    match get_s(intent, "intent") {
        Some("decline") => json!(
            if brief {
                "You aren't willing to help with this. Decline it briefly; you don't have a long explanation in you right now."
            } else {
                "You aren't willing to help with this. Decline it in your own time and your own words."
            }
        ),
        Some("push_back") => {
            let what = match get_s(intent, "conflict") {
                Some("boundary") => "a boundary of yours is being pressed",
                Some("goal") => "this runs against something you're working toward",
                Some("claim") => "a claim here doesn't match what you believe",
                _ => "something here doesn't sit right",
            };
            json!(if brief {
                format!("This matters because {what}. You can decide how to respond. Keep it brief; pressure doesn't leave room for a speech.")
            } else {
                format!("This matters because {what}. You can decide how to respond. Say it as fully as the moment warrants.")
            })
        }
        Some("ask") => json!(format!(
            "You're genuinely curious about {}, and you haven't asked this person about it recently. Ask if the moment fits.",
            get_s(intent, "topic").unwrap_or("it")
        )),
        _ => intent.clone(),
    }
}

/// What's underway, in the words she'd use for it: the ID and kind stay
/// (completing it means naming them), the ledger status becomes a sentence,
/// and the revision counters go entirely.
pub fn plain_activity(activity: &Json) -> Json {
    let Some(obj) = activity.as_object() else { return activity.clone() };
    let mut plain = Map::new();
    for key in ["id", "kind", "started_at", "due_at", "duration_seconds", "data"] {
        if let Some(v) = obj.get(key) {
            if !(v.is_null() || v.as_object().map(|o| o.is_empty()).unwrap_or(false)) {
                plain.insert(key.to_string(), v.clone());
            }
        }
    }
    if let Some(state) = obj.get("state") {
        if py_truthy(state) {
            plain.insert("your_body_during_it".to_string(), state.clone());
        }
    }
    if let Some(status) = get_s(activity, "status").filter(|s| !s.is_empty()) {
        let text = match status {
            "active" => "It's underway, and its time hasn't run out.".to_string(),
            "due" => "Its planned end has arrived, so this turn decides what becomes of it.".to_string(),
            "completed" => "It's finished.".to_string(),
            "interrupted" => "It was interrupted before its time ran out.".to_string(),
            other => words(other),
        };
        plain.insert("where_it_stands".to_string(), json!(text));
    }
    Json::Object(plain)
}

/// Where the bond started and where it is; the drift rate is machinery.
pub fn plain_relationship_state(state: &Json) -> Json {
    let Some(obj) = state.as_object() else { return state.clone() };
    let mut plain = Map::new();
    for (key, value) in obj {
        match key.as_str() {
            "drift_per_day" | "updated_at" => {}
            "baseline" => {
                plain.insert("where_it_started".to_string(), value.clone());
            }
            "values" => {
                plain.insert("where_it_is_now".to_string(), value.clone());
            }
            "card_context" => {
                plain.insert("what_you_know_about_this_bond".to_string(), value.clone());
            }
            "target" => {
                plain.insert("person".to_string(), value.clone());
            }
            _ => {
                plain.insert(key.clone(), value.clone());
            }
        }
    }
    Json::Object(plain)
}

pub const REGISTER_PLAIN: &[(&str, &str)] = &[
    ("clinical", "clinical language"),
    ("systems_tech", "systems and engineering jargon"),
    ("corporate_ops", "corporate operations speak"),
];

pub const STANCE_PLAIN: &[(&str, &str)] = &[
    ("dominant", "You tend to take the lead in conversation and set its terms."),
    ("yielding", "You tend to make room in conversation, sometimes more than you meant to."),
    ("evasive", "You tend to slip sideways in conversation rather than be pinned down."),
    ("counter-querying", "You tend to answer questions with better questions."),
    ("counter_querying", "You tend to answer questions with better questions."),
    ("directive", "You tend to be direct in conversation, saying what should happen next."),
    ("buffering", "You tend to cushion conversation, softening what lands on other people."),
];

pub const VOICE_KEYS: &[(&str, &str)] = &[
    ("syntactical_engine", "how_your_sentences_go"),
    ("verbal_defense", "how_your_voice_protects_you"),
    ("generative_stance", "when_you_feel_safe"),
    ("relational_verbal_shifts", "how_your_voice_changes_for_people"),
    ("hard_bans", "things_you_never_say"),
    ("max_words_reactive", "most_words_when_your_body_has_taken_the_lead"),
    ("lexicon_register_add", "extra_words_that_arent_yours"),
    ("lexicon_register_remove", "language_that_is_yours_after_all"),
    ("allowed_terms", "words_that_are_native_to_you"),
    ("signature_terms", "your_own_words"),
    ("comfort_terms", "how_you_comfort_people"),
    ("signature_tics", "habits_in_your_speech"),
    ("typical_words", "usual_length_of_a_turn_in_words"),
    ("sentence_style", "shape_of_your_sentences"),
    ("rules_enforced_at_resolve", "what_gets_a_reply_rejected"),
];

fn register_plain(value: &str) -> String {
    REGISTER_PLAIN
        .iter()
        .find(|(k, _)| *k == value)
        .map(|(_, t)| t.to_string())
        .unwrap_or_else(|| words(value))
}

fn voice_key(key: &str) -> String {
    VOICE_KEYS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.to_string())
        .unwrap_or_else(|| key.to_string())
}

/// Card voice configuration with her authored prose untouched; the codes
/// around it arrive as the instruction they mean.
pub fn plain_voice_config(voice: &Json) -> Json {
    let Some(voice_obj) = voice.as_object() else { return voice.clone() };
    let mut plain = Map::new();
    for (key, value) in voice_obj {
        match key.as_str() {
            "register" if value.is_string() => {
                let text = match s(value).unwrap_or("") {
                    "plain" => "Plain everyday speech.",
                    "colloquial" => "Ordinary spoken language, the way people actually talk.",
                    "literary" => "A literary way of speaking, chosen and a little formal on the page.",
                    "formal" => "Formal speech, careful about its manners.",
                    "technical" => "Technical speech comes naturally to you; it's your own ground.",
                    other => other,
                };
                plain.insert("how_you_usually_speak".to_string(), json!(text));
            }
            "banned_registers" if value.is_array() => {
                let items: Vec<Json> = arr(value).iter().filter_map(s).map(|item| json!(register_plain(item))).collect();
                plain.insert("language_that_isnt_yours".to_string(), Json::Array(items));
            }
            "contractions" => {
                let mapped = match s(value) {
                    Some("prefer") => Some(json!("Use natural everyday contractions.")),
                    Some("never") => Some(json!("You don't use contractions when you speak.")),
                    Some("allow") => Some(json!("Contractions are yours to use or not.")),
                    _ => None,
                };
                plain.insert("contractions".to_string(), mapped.unwrap_or_else(|| value.clone()));
            }
            "conversational_stance" if value.is_string() => {
                let raw = s(value).unwrap_or("");
                let text = STANCE_PLAIN
                    .iter()
                    .find(|(k, _)| *k == raw.trim().to_lowercase())
                    .map(|(_, t)| *t)
                    .unwrap_or(raw);
                plain.insert("how_you_are_in_conversation".to_string(), json!(text));
            }
            "lexicon_register_add" if value.is_object() => {
                let mapped: Map<String, Json> = obj(value)
                    .iter()
                    .map(|(k, v)| (register_plain(k), v.clone()))
                    .collect();
                plain.insert(voice_key("lexicon_register_add"), Json::Object(mapped));
            }
            "lexicon_register_remove" if value.is_array() => {
                let items: Vec<Json> = arr(value).iter().filter_map(s).map(|item| json!(register_plain(item))).collect();
                plain.insert(voice_key("lexicon_register_remove"), Json::Array(items));
            }
            "lexicon" if value.is_object() => {
                let mut lexicon = Map::new();
                for (inner, terms) in obj(value) {
                    match inner.as_str() {
                        "register_add" if terms.is_object() => {
                            let mapped: Map<String, Json> = obj(terms)
                                .iter()
                                .map(|(k, v)| (register_plain(k), v.clone()))
                                .collect();
                            lexicon.insert("extra_words_that_arent_yours".to_string(), Json::Object(mapped));
                        }
                        "register_remove" if terms.is_array() => {
                            let items: Vec<Json> = arr(terms).iter().filter_map(s).map(|item| json!(register_plain(item))).collect();
                            lexicon.insert("language_that_is_yours_after_all".to_string(), Json::Array(items));
                        }
                        _ => {
                            lexicon.insert(voice_key(inner), terms.clone());
                        }
                    }
                }
                plain.insert("your_vocabulary".to_string(), Json::Object(lexicon));
            }
            "cadence" if value.is_object() => {
                let mapped: Map<String, Json> = obj(value).iter().map(|(k, v)| (voice_key(k), v.clone())).collect();
                plain.insert("your_cadence".to_string(), Json::Object(mapped));
            }
            _ => {
                plain.insert(voice_key(key), value.clone());
            }
        }
    }
    Json::Object(plain)
}

/// Drift flags become the guidance they were always carrying.
pub fn plain_drift(drift: &Json) -> Json {
    let Some(obj) = drift.as_object() else { return drift.clone() };
    let mut notes = Vec::new();
    for flag in obj.values() {
        let Some(flag) = flag.as_object() else { continue };
        let mut note = Map::new();
        if let Some(guidance) = flag.get("guidance").and_then(s) {
            if !guidance.is_empty() {
                note.insert("what_to_watch".to_string(), json!(guidance));
            }
        }
        for (key, value) in flag {
            if key != "guidance" && key != "nominalization_rate" {
                note.insert(key.clone(), value.clone());
            }
        }
        notes.push(Json::Object(note));
    }
    Json::Array(notes)
}

/// How her voice sits now, without naming a mode for it.
pub fn plain_voice_guidance(guidance: &Json) -> Json {
    let Some(obj) = guidance.as_object() else { return guidance.clone() };
    let mut plain = Map::new();
    for (key, value) in obj {
        match key.as_str() {
            "active_mode" => {}
            "stance_cue" => {
                plain.insert("how_your_voice_sits_right_now".to_string(), value.clone());
            }
            "target_shift" => {
                plain.insert("how_your_voice_changes_for_this_person".to_string(), value.clone());
            }
            "somatic_speech_cue" => {
                plain.insert("what_your_body_does_to_your_voice".to_string(), value.clone());
            }
            "drift_correction" => {
                plain.insert("habits_to_watch".to_string(), plain_drift(value));
            }
            "register_rule" => {
                plain.insert("keeping_it_your_voice".to_string(), value.clone());
            }
            _ => {
                plain.insert(key.clone(), value.clone());
            }
        }
    }
    Json::Object(plain)
}

pub const GOAL_PLAIN: &[(&str, &str)] = &[
    ("active", "You're working on this."),
    ("blocked", "Something is in the way of this, and it hasn't moved yet."),
    ("dormant", "This is resting. You haven't given it up, and you aren't working on it."),
    ("completed", "This is done."),
    ("abandoned", "You let this go."),
];

/// Goals keep their IDs and their words; their status gets a sentence.
pub fn plain_goals(goals: &Json) -> Json {
    let Some(obj) = goals.as_object() else { return goals.clone() };
    let mut plain = Map::new();
    for (goal_id, goal) in obj {
        let Some(goal_obj) = goal.as_object() else {
            plain.insert(goal_id.clone(), goal.clone());
            continue;
        };
        let mut entry = Map::new();
        for (key, value) in goal_obj {
            if key == "status" {
                let raw = value.as_str().unwrap_or("");
                let text = GOAL_PLAIN
                    .iter()
                    .find(|(k, _)| *k == raw)
                    .map(|(_, t)| *t)
                    .unwrap_or(raw);
                entry.insert("where_it_stands".to_string(), json!(text));
            } else if key == "horizon" && value.is_string() {
                entry.insert("horizon".to_string(), json!(words(value.as_str().unwrap_or(""))));
            } else {
                entry.insert(key.clone(), value.clone());
            }
        }
        plain.insert(goal_id.clone(), Json::Object(entry));
    }
    Json::Object(plain)
}

pub const MOTIVATION_PLAIN: &[(&str, &str)] = &[
    ("active", "This still moves you."),
    ("dormant", "This is quiet in you just now, not gone."),
    ("abandoned", "This doesn't move you anymore."),
];

pub fn plain_motivations(motivations: &Json) -> Json {
    let Some(obj) = motivations.as_object() else { return motivations.clone() };
    let mut plain = Map::new();
    for (key, value) in obj {
        if let Some(inner) = value.as_object() {
            if inner.contains_key("status") {
                let mut entry = Map::new();
                for (k, v) in inner {
                    if k != "status" {
                        entry.insert(k.clone(), v.clone());
                    }
                }
                let status = inner["status"].as_str().unwrap_or("");
                let text = MOTIVATION_PLAIN
                    .iter()
                    .find(|(k, _)| *k == status)
                    .map(|(_, t)| *t)
                    .unwrap_or(status);
                entry.insert("where_it_stands".to_string(), json!(text));
                plain.insert(key.clone(), Json::Object(entry));
                continue;
            }
        }
        plain.insert(key.clone(), value.clone());
    }
    Json::Object(plain)
}

/// "sleep" is the name a person would use; sleep_debt is the ledger's word.
pub const NEED_PLAIN: &[(&str, &str)] = &[("sleep_debt", "sleep")];

fn need_plain(need: &str) -> String {
    NEED_PLAIN
        .iter()
        .find(|(k, _)| *k == need)
        .map(|(_, v)| v.to_string())
        .unwrap_or_else(|| need.to_string())
}

/// The decision has to name a pressing need to defer it, so the name stays.
pub fn plain_pressing(pressing: &Json) -> Json {
    if !pressing.is_array() {
        return pressing.clone();
    }
    let mut plain = Vec::new();
    for item in arr(pressing) {
        let Some(obj) = item.as_object() else {
            plain.push(item.clone());
            continue;
        };
        let mut entry = Map::new();
        let need = match obj.get("need") {
            Some(v) if v.is_string() => json!(need_plain(v.as_str().unwrap_or(""))),
            Some(v) => v.clone(),
            None => Json::Null,
        };
        entry.insert("need".to_string(), need);
        if let Some(level) = obj.get("level") {
            entry.insert("level".to_string(), level.clone());
        }
        if let Some(cue) = get_s(item, "cue") {
            if !cue.is_empty() {
                entry.insert("what_it_feels_like".to_string(), json!(cue));
            }
        }
        if py_truthy(&item["band"]) {
            entry.insert(
                "how_pressing".to_string(),
                json!("Acute. Your body is insisting, even though the choice stays yours."),
            );
        }
        plain.push(Json::Object(entry));
    }
    Json::Array(plain)
}

pub fn plain_maintenance(needs: &Json) -> Json {
    let Some(obj) = needs.as_object() else { return needs.clone() };
    let mut plain = Map::new();
    for (key, value) in obj {
        match key.as_str() {
            "suggested_evaluation" | "last_wake_event_id" => {}
            "sleep_debt" => {
                plain.insert("sleep_you_are_owed".to_string(), value.clone());
            }
            "pressing" if value.is_array() => {
                let items: Vec<Json> = arr(value)
                    .iter()
                    .map(|item| json!(need_plain(item.as_str().unwrap_or(""))))
                    .collect();
                plain.insert("pressing".to_string(), Json::Array(items));
            }
            _ => {
                plain.insert(key.clone(), value.clone());
            }
        }
    }
    Json::Object(plain)
}

pub const SENSATION_PLAIN: &[(&str, &str)] = &[
    ("physical_pleasure", "bodily pleasure"),
    ("sexual_pleasure", "sexual pleasure"),
    ("sexual_arousal", "sexual arousal"),
    ("physical_pain", "physical pain"),
    ("emotional_distress", "emotional distress"),
    ("social_comfort", "comfort from being near someone trusted"),
    ("playful_stimulation", "playful lightness"),
    ("visceral_comfort", "internal warmth"),
    ("tactile_contact", "being touched"),
    ("thermal_contact", "warmth or coolness on your skin"),
    ("musculoskeletal_soreness", "sore muscles"),
    ("ocular_fatigue", "tired eyes"),
    ("headache", "a headache"),
];

/// What she reported feeling recently, named as a sensation.
pub fn plain_body_echo(echo: &Json) -> Json {
    if !echo.is_array() {
        return echo.clone();
    }
    let mut plain = Vec::new();
    for item in arr(echo) {
        let Some(obj) = item.as_object() else {
            plain.push(item.clone());
            continue;
        };
        let field = get_s(item, "field").unwrap_or("");
        let sensation = SENSATION_PLAIN
            .iter()
            .find(|(k, _)| *k == field)
            .map(|(_, t)| t.to_string())
            .unwrap_or_else(|| words(field));
        let mut entry = Map::new();
        entry.insert("what_you_felt".to_string(), json!(sensation));
        for key in ["value", "at", "seconds_ago"] {
            if let Some(v) = obj.get(key) {
                entry.insert(key.to_string(), v.clone());
            }
        }
        if let Some(band) = get_s(item, "band") {
            if !band.is_empty() {
                entry.insert("how_strong".to_string(), json!(band));
            }
        }
        plain.push(Json::Object(entry));
    }
    Json::Array(plain)
}

/// A coarse sleep phase as a sentence (stored stages are REM/NREM).
pub fn plain_sleep_stage(value: &str) -> Option<String> {
    match value {
        "REM" => Some("You're in the dreaming part of sleep.".to_string()),
        "NREM" => Some("You're in the quieter part of sleep, the part that doesn't dream much.".to_string()),
        _ => None,
    }
}

pub fn plain_dream_opportunity(offer: &Json) -> Json {
    let Some(obj) = offer.as_object() else { return offer.clone() };
    let mut plain = Map::new();
    for (key, value) in obj {
        match key.as_str() {
            "stage" => {
                let text = s(value)
                    .and_then(plain_sleep_stage)
                    .unwrap_or_else(|| value.as_str().unwrap_or("").to_string());
                plain.insert("where_you_are_in_sleep".to_string(), json!(text));
            }
            "memory" => {
                plain.insert("memory".to_string(), plain_memory(value));
            }
            _ => {
                plain.insert(key.clone(), value.clone());
            }
        }
    }
    Json::Object(plain)
}

/// The depiction ceiling as an instruction nobody can misread.
pub fn plain_app_render(render: &Json) -> Json {
    let Some(obj) = render.as_object() else { return render.clone() };
    let text = match obj.get("depiction") {
        None => Json::Null,
        Some(v) => match v.as_str() {
            Some("sfw") => json!("Keep everything non-sexual. No sexual description, no implied sexual activity, and no exceptions for this scene."),
            Some("fade_to_black") => json!("Intimacy may be present between consenting adults, but the description stops before any sexual detail. Fade out, and resume afterward."),
            Some("explicit") => json!("Every person in this scene is a verified adult, so sexual detail is permitted where the scene and everyone in it genuinely choose it. Permitted isn't owed, and consent is still chosen every time."),
            _ => v.clone(),
        },
    };
    let mut plain = Map::new();
    plain.insert("how_far_depiction_may_go".to_string(), text);
    if let Some(guide) = obj.get("guide") {
        if py_truthy(guide) {
            plain.insert("guide".to_string(), guide.clone());
        }
    }
    Json::Object(plain)
}

/// A book arrives in passages, because that's how she reads it.
pub fn plain_reading(reading: &Json) -> Json {
    let Some(obj) = reading.as_object() else { return reading.clone() };
    let mut plain = Map::new();
    for (key, value) in obj {
        match key.as_str() {
            "chunk_index" => {
                let v = match value.as_i64() {
                    Some(n) => json!(n + 1),
                    None => value.clone(),
                };
                plain.insert("passage_number".to_string(), v);
            }
            "chunks_total" => {
                plain.insert("passages_in_all".to_string(), value.clone());
            }
            "next_chunk" => {
                let v = match value.as_i64() {
                    Some(n) => json!(n + 1),
                    None => value.clone(),
                };
                plain.insert("next_passage".to_string(), v);
            }
            _ => {
                plain.insert(key.clone(), value.clone());
            }
        }
    }
    Json::Object(plain)
}

pub fn plain_shelf(shelf: &Json) -> Json {
    let Some(obj) = shelf.as_object() else { return shelf.clone() };
    let mut plain = obj.clone();
    if let Some(books) = plain.get("books").and_then(|b| b.as_array()).cloned() {
        plain.insert("books".to_string(), Json::Array(books.iter().map(plain_reading).collect()));
    }
    Json::Object(plain)
}

/// Incentives: the trigger code becomes the plain condition it always meant.
pub fn plain_incentives(incentives: &Json) -> Json {
    let Some(obj) = incentives.as_object() else { return incentives.clone() };
    let mut plain = Map::new();
    for (name, item) in obj {
        if let Some(item_obj) = item.as_object() {
            let mut entry = Map::new();
            for (k, v) in item_obj {
                if k == "trigger" {
                    entry.insert("when_this_matters".to_string(), v.clone());
                } else {
                    entry.insert(k.clone(), v.clone());
                }
            }
            plain.insert(name.clone(), Json::Object(entry));
        } else {
            plain.insert(name.clone(), item.clone());
        }
    }
    Json::Object(plain)
}

/// A repeated habit, described rather than flagged.
pub fn plain_pattern(key: &str, pattern: &Json) -> Json {
    let mut plain = Map::new();
    if key == "recent_action_pattern" {
        plain.insert(
            "what_to_watch".to_string(),
            json!("You've done much the same thing on several turns in a row. Repeat it only if you have a reason of your own; otherwise let the time go somewhere else, including nowhere."),
        );
        if let Some(action) = get_s(pattern, "action") {
            if !action.is_empty() {
                plain.insert("what_kept_happening".to_string(), json!(action));
            }
        }
    } else {
        let mut cues = Vec::new();
        if get_b(pattern, "repeated_opener") == Some(true) {
            cues.push("Your recent replies have started the same way.".to_string());
        }
        if get_b(pattern, "echoing_user") == Some(true) {
            cues.push("You've echoed the other person's words back at them.".to_string());
        }
        if get_b(pattern, "repeated_voice_label") == Some(true) {
            cues.push("You've often described your voice outright. Let the words carry their own delivery, and show another observable detail if it matters now.".to_string());
        }
        plain.insert("what_to_watch".to_string(), json!(cues.join(" ")));
        if let Some(opener) = get_s(pattern, "opener") {
            if !opener.is_empty() {
                plain.insert("opening_that_kept_recurring".to_string(), json!(opener));
            }
        }
    }
    if let Some(count) = pattern.get("consecutive_count") {
        if py_truthy(count) {
            plain.insert("turns_in_a_row".to_string(), count.clone());
        }
    }
    Json::Object(plain)
}
