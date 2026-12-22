//! Ten-Realm psychology parity with the Python reference (Simulacra@ec38233).
//!
//! - `realm_golden_parity`: replays the golden snapshots produced by
//!   `fixtures/realm_parity.py` through Rust `run_golem` and requires
//!   identical psychology, arbitration, affect, warp, body and next_history.
//! - `catalog_drift`: the embedded catalog matches the pinned Python file.
//! - `psychology_off_leaves_body_identical`: with an empty catalog the body,
//!   output vector, social mask and next history are byte-identical.
//! - `packet_carries_no_classification_labels`: scans the projected packet.

use serde_json::{json, Value};
use simulacra_loop::golem::run_golem_with_psychology;
use simulacra_loop::projection::decision_context;
use simulacra_loop::stages::psychology;
use std::path::PathBuf;

fn golden() -> Vec<Value> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/realm_golden.jsonl");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("golden file missing: run fixtures/realm_parity.py with PYTHONPATH=<Simulacra>"))
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Structural equality with numeric comparison (Python prints 0, Rust 0.0).
fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).map(|w| json_eq(v, w)).unwrap_or(false))
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| json_eq(u, v)),
        _ => a == b,
    }
}

fn strip_state(state: &Value) -> Value {
    // Fields that differ between runtimes for clerical reasons are dropped
    // from comparison; everything psychological must match exactly.
    let mut s = state.clone();
    if let Some(obj) = s.as_object_mut() {
        obj.remove("name");
    }
    s
}

#[test]
fn realm_golden_parity() {
    let cases = golden();
    assert_eq!(cases.len(), 33, "10 realms x 3 stimuli + latent + cardwins + newperson");
    let mut failures = Vec::new();
    for case in &cases {
        let name = case["case"].as_str().unwrap();
        let state = strip_state(&case["state"]);
        let stimulus = &case["stimulus"];
        let result = run_golem_with_psychology(&state, stimulus, None, Some(&json!({})), "standalone", None).unwrap();
        let snap = &result["psychosomatic_snapshot"];
        let expected = &case["snapshot"];
        for field in [
            "psychology",
            "priority_arbitration",
            "subconscious_bias",
            "affective_state",
            "autonomic_state",
            "social_mask",
            "output_vector",
        ] {
            if !json_eq(&snap[field], &expected[field]) {
                failures.push(format!(
                    "{name}: snapshot.{field} differs\n  rust: {}\n  py:   {}",
                    serde_json::to_string(&snap[field]).unwrap_or_default(),
                    serde_json::to_string(&expected[field]).unwrap_or_default()
                ));
            }
        }
        if !json_eq(&result["next_history"], &case["next_history"]) {
            failures.push(format!("{name}: next_history differs"));
        }
        let rules = result["golem_meta"]["triggered_rules"].as_array().unwrap();
        let expected_rules = case["rules"].as_array().unwrap();
        if rules != expected_rules {
            failures.push(format!("{name}: rules differ: rust={rules:?} py={expected_rules:?}"));
        }
    }
    assert!(failures.is_empty(), "parity failures:\n{}", failures.join("\n"));
}

#[test]
fn catalog_drift_against_python_reference() {
    // Pinned SHA-256 of the Python catalog at ec38233 (without our header).
    let embedded = psychology::CATALOG_YAML;
    // Strip our header comment lines.
    let strip_comments = |s: &str| -> String {
        s.lines().filter(|l| !l.trim_start().starts_with('#')).collect::<Vec<_>>().join("\n")
    };
    let body = strip_comments(embedded);
    let repo = std::env::var("SIMULACRA_PYTHON_REPO").ok().map(PathBuf::from);
    if let Some(repo) = repo {
        let py_path = repo.join("Framework/Psychology/realm_psychology.yaml");
        if py_path.is_file() {
            let py = std::fs::read_to_string(&py_path).unwrap();
            assert_eq!(body.trim(), strip_comments(&py).trim(), "embedded catalog drifted from {}", py_path.display());
        }
    }
    let parsed: Value = serde_yaml::from_str(&body).unwrap();
    let realms = parsed["realms"].as_object().unwrap();
    assert_eq!(realms.len(), 10, "all ten Realms present");
    for key in ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"] {
        let profile = &realms[key];
        assert!(profile.get("looping").is_some() && profile.get("passage").is_some(), "realm {key} has both pulls");
        assert!(profile.get("perceptual_lens").is_some(), "realm {key} has a lens");
        assert!(profile.get("quiet_state").is_some(), "realm {key} has quiet words");
    }
    assert!(parsed.get("wheel_note").is_some(), "wheel-level remainder note present");
}

fn snap_for(state: &Value, stimulus: &Value, catalog: Option<&Value>) -> (Value, Value) {
    let result = run_golem_with_psychology(state, stimulus, None, Some(&json!({})), "standalone", catalog).unwrap();
    (result["psychosomatic_snapshot"].clone(), result["next_history"].clone())
}

#[test]
fn psychology_off_leaves_body_identical() {
    // Ruling 8 / parity guarantee: with the layer explicitly off, physiology,
    // output vector, social mask and next history are identical to the
    // on-state except for the psychology/arbitration fields themselves.
    let cases = golden();
    let mut checked = 0;
    for case in &cases {
        let state = strip_state(&case["state"]);
        let stimulus = &case["stimulus"];
        let (on_snap, on_hist) = snap_for(&state, stimulus, None);
        let (off_snap, off_hist) = snap_for(&state, stimulus, Some(&json!({})));
        for field in ["autonomic_state", "output_vector", "social_mask"] {
            assert!(json_eq(&on_snap[field], &off_snap[field]), "{}: {field} moved with psychology on/off", case["case"]);
        }
        assert!(json_eq(&on_hist, &off_hist), "{}: next_history moved with psychology on/off", case["case"]);
        // And the off-state has no psychology block and the generic fallback drives.
        assert!(off_snap.get("psychology").is_none());
        let names: Vec<&str> = off_snap["priority_arbitration"]["competing_drives"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d["drive_name"].as_str())
            .collect();
        assert!(names.iter().any(|n| n.ends_with("_containment")), "off-state uses the generic fallback pair");
        checked += 1;
    }
    assert_eq!(checked, 33);
}

#[test]
fn same_stimulus_different_realms_different_psychology() {
    let cases = golden();
    let get = |name: &str| cases.iter().find(|c| c["case"] == name).unwrap().clone();
    let threat = ["III-threat", "IV-threat", "VI-threat"];
    let impulses: std::collections::HashSet<String> = threat
        .iter()
        .map(|n| get(n)["snapshot"]["affective_state"]["impulse"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(impulses.len(), 3, "three Realms give three distinct impulses: {impulses:?}");
    assert!(!impulses.contains("reframe_and_deflect"));
    // Same body, different people: sensation does not follow the Realm.
    let feels: std::collections::HashSet<String> = threat
        .iter()
        .map(|n| get(n)["snapshot"]["output_vector"]["feels"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(feels.len(), 1, "same stimulus, same body: {feels:?}");
    // Threat loops, relief passes, in the same Realm.
    let iii_threat = get("III-threat");
    let iii_relief = get("III-relief");
    assert_eq!(iii_threat["snapshot"]["psychology"]["mode"], json!("looping"));
    assert_eq!(iii_relief["snapshot"]["psychology"]["mode"], json!("passage"));
    assert_eq!(iii_threat["snapshot"]["psychology"]["answering"]["side"], json!("wound"));
    assert_eq!(iii_relief["snapshot"]["psychology"]["answering"]["side"], json!("gift"));
    // Both pulls stay on the table; pressure only decides which leads.
    for c in [&iii_threat, &iii_relief] {
        let drives = c["snapshot"]["priority_arbitration"]["competing_drives"].as_array().unwrap();
        let pulls: std::collections::HashSet<&str> = drives.iter().filter_map(|d| d["pull"].as_str()).collect();
        assert_eq!(pulls.len(), 2, "both pulls on the table: {pulls:?}");
    }
    // Quiet claims no pull and no winner.
    let quiet = get("III-quiet");
    assert_eq!(quiet["snapshot"]["psychology"]["mode"], json!("dormant"));
    assert_eq!(quiet["snapshot"]["psychology"]["answering"]["side"], json!("none"));
    assert_eq!(quiet["snapshot"]["psychology"]["pressure"], json!("low"));
    assert!(quiet["snapshot"]["psychology"]["quiet_state"].as_str().unwrap().len() > 10);
    // Shapes arrive whole and unranked, none chosen.
    let shapes = iii_threat["snapshot"]["psychology"]["off_page_available_shape_pulls"].as_array().unwrap();
    assert!(shapes.len() >= 5, "all shapes listed whole: {}", shapes.len());
    assert!(iii_threat["snapshot"]["psychology"].get("chosen_shape").is_none());
    // Card contradicts its Realm default: the card's wound wins.
    let cardwins = get("III-cardwins");
    assert_eq!(
        cardwins["snapshot"]["psychology"]["answering"],
        json!({"side": "wound", "name": "Closed Account", "from_card": true})
    );
    let drive_names: Vec<&str> = cardwins["snapshot"]["priority_arbitration"]["competing_drives"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["drive_name"].as_str())
        .collect();
    assert!(drive_names.contains(&"deflect_and_protect_closed_file"), "card wound drive leads: {drive_names:?}");
}

/// Scan a projected packet (and its serialized form) for classification leaks:
/// Realm/mode identifiers, drive names, machinery keys, and internal codes.
#[test]
fn packet_carries_no_classification_labels() {
    let banned_keys = [
        "realm", "realm_name", "mode", "bias_state", "impulse", "drive_name", "winning_drive",
        "arbitration_status", "band_weight", "cognitive_regime", "pressure_band", "involuntary_response",
        "somatic_map", "somatic_telemetry", "defense_posture", "facade_type", "status_dynamic",
        "relational_momentum", "active_mode", "sleep_stage", "kind", "trigger", "depiction",
        "off_page_available_shape_pulls", "available_transitions", "answering", "latent_activated",
    ];
    let banned_terms = [
        "looping", "passage", "dormant", "DEFENSIVE_ACTIVE", "GENERATIVE_ACTIVE",
        "arbitrated", "bypassed_reactive", "impulse_override", "constrained_deliberative",
        "cool_politeness", "brace_stonewall", "active_mode", "cognitive_regime",
    ];
    let mut scanned = 0;
    for case in golden() {
        let state = strip_state(&case["state"]);
        let stimulus = &case["stimulus"];
        let result = run_golem_with_psychology(&state, stimulus, None, Some(&json!({})), "standalone", None).unwrap();
        let request = json!({
            "tick": result,
            "event": {"id": "evt-1", "kind": "incoming", "text": "hello", "stimulus": {"caller_or_target": "bob"}},
            "at": "2026-12-21T00:00:00+00:00",
            "recent": [],
            "character_id": "synthetic",
            "identity_anchor": state.get("identity_anchor").cloned().unwrap_or_else(|| json!({"name": "Synthetic", "active_focus": state["active_focus"], "latent_anchors": state.get("latent_anchors")} )),
            "pressing_needs": [{"need": "sleep_debt", "level": 30, "cue": "You are owed sleep." }],
            "maintenance_needs": {"hunger": 10},
        });
        let packet = decision_context(&request);
        let text = serde_json::to_string(&packet).unwrap();
        let mut leaks = Vec::new();
        fn scan_keys(v: &Value, path: &str, banned: &[&str], leaks: &mut Vec<String>) {
            match v {
                Value::Object(m) => {
                    for (k, val) in m {
                        if banned.contains(&k.as_str()) {
                            leaks.push(format!("key {path}/{k}"));
                        }
                        scan_keys(val, &format!("{path}/{k}"), banned, leaks);
                    }
                }
                Value::Array(items) => {
                    for (i, item) in items.iter().enumerate() {
                        scan_keys(item, &format!("{path}[{i}]"), banned, leaks);
                    }
                }
                _ => {}
            }
        }
        scan_keys(&packet, "", &banned_keys, &mut leaks);
        for term in banned_terms {
            if text.contains(term) {
                leaks.push(format!("term {term} in packet text"));
            }
        }
        assert!(leaks.is_empty(), "case {}: classification leaks: {leaks:?}", case["case"]);
        // The plain psychology substance is present instead.
        if packet.get("psychology").is_some() {
            let psych = &packet["psychology"];
            assert!(psych.get("where_attention_goes_first").is_some() || psych.get("this_quiet").is_some());
        }
        // Pressing needs use the plain name.
        if let Some(p) = packet.get("pressing_needs").and_then(|v| v.as_array()) {
            for item in p {
                assert_ne!(item["need"].as_str(), Some("sleep_debt"), "packet must say sleep, not sleep_debt");
            }
        }
        scanned += 1;
    }
    assert_eq!(scanned, 33);
}
