//! Port of `relationship_memory.py` (per-character SQLite relationship records).

use super::*;
use rusqlite::{params, Connection};
use serde_json::{json, Map};

pub const SAFETY_ALIASES: [(&str, &str); 2] = [("trust", "emotional_safety"), ("emotional_safety", "trust")];

pub fn initialize(conn: &Connection, config: &mut Json) -> Result<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS relationships (target TEXT PRIMARY KEY NOT NULL, data TEXT NOT NULL)",
        [],
    )?;
    if let Some(rel) = config.as_object_mut().unwrap().remove("relationships") {
        if let Some(rel_obj) = rel.as_object() {
            for (target, entry) in rel_obj {
                conn.execute(
                    "INSERT INTO relationships(target, data) VALUES (?, ?)",
                    params![target, serde_json::to_string(entry)?],
                )?;
            }
        }
    }
    config
        .as_object_mut()
        .unwrap()
        .insert("relationship_store_version".to_string(), json!(1));
    Ok(())
}

pub fn validate_target(target: &Json) -> Result<String> {
    match s(target) {
        Some(t) if !t.trim().is_empty() && t.len() <= 160 => Ok(t.to_string()),
        _ => Err(LoopError::invalid(
            "relationship target must be a nonempty identifier of at most 160 characters",
        )),
    }
}

fn safety_alias(key: &str) -> &str {
    for (a, b) in SAFETY_ALIASES {
        if a == key {
            return b;
        }
    }
    key
}

/// state_at: read one target, projecting drift from the last recorded change.
pub fn state_at(conn: &Connection, target: &str, at: Option<&str>, baselines: &Json) -> Result<Json> {
    validate_target(&json!(target))?;
    let row = conn.query_row("SELECT data FROM relationships WHERE target=?", params![target], |r| {
        r.get::<_, String>(0)
    });
    match row {
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            let authored = get(baselines, target).map(obj).unwrap_or(obj(&Json::Null));
            let mut base = Map::new();
            for (k, v) in authored {
                if let Some(n) = v.as_f64() {
                    if (0.0..=100.0).contains(&n) {
                        base.insert(k.clone(), v.clone());
                    }
                }
            }
            for (a, alias) in SAFETY_ALIASES {
                let v = base.get(a).cloned();
                if let Some(v) = v {
                    base.entry(alias.to_string()).or_insert(v);
                }
            }
            Ok(json!({
                "baseline": Json::Object(base.clone()),
                "values": Json::Object(base),
                "drift_per_day": {},
                "updated_at": at,
            }))
        }
        Err(e) => Err(e.into()),
        Ok(data) => {
            let mut entry: Map<String, Json> =
                serde_json::from_str::<Json>(&data)?.as_object().cloned().unwrap_or_default();
            let last = entry.get("updated_at").and_then(s).map(|x| x.to_string());
            if let (Some(last), Some(at), Some(drift)) = (
                last,
                at.map(|x| x.to_string()),
                entry.get("drift_per_day").cloned(),
            ) {
                if let (Some(drift_obj), Ok(last_dt), Ok(at_dt)) = (
                    drift.as_object(),
                    crate::parse_event_time_str(&last),
                    crate::parse_event_time_str(&at),
                ) {
                    let days = (at_dt - last_dt).num_seconds().max(0) as f64 / 86400.0;
                    let baseline = entry.get("baseline").cloned().unwrap_or(Json::Object(Map::new()));
                    let values = entry.entry("values".to_string()).or_insert(Json::Object(Map::new()));
                    let values_obj = values.as_object_mut().unwrap();
                    let baseline_obj = baseline.as_object().cloned().unwrap_or_default();
                    let keys: Vec<String> = drift_obj.keys().cloned().collect();
                    for key in keys {
                        let rate = drift_obj[&key].as_f64().unwrap_or(0.0);
                        if let Some(value) = values_obj.get(&key).and_then(|v| v.as_f64()) {
                            let baseline_v = baseline_obj.get(&key).and_then(|v| v.as_f64()).unwrap_or(0.0);
                            let step = rate.abs() * days;
                            let projected = if value < baseline_v {
                                baseline_v.min(value + step)
                            } else {
                                baseline_v.max(value - step)
                            };
                            values_obj.insert(key, json!((projected * 100.0).round() / 100.0));
                        }
                    }
                }
            }
            if let Some(at) = at {
                entry.insert("updated_at".to_string(), json!(at));
            }
            Ok(Json::Object(entry))
        }
    }
}

/// apply_change: merge a signed delta into the target's record.
pub fn apply_change(
    conn: &Connection, change: &Json, at: &str, baselines: &Json, speaker: Option<&str>,
) -> Result<Json> {
    if !matches!(change, Value::Object(_)) {
        return Err(LoopError::invalid("relationship_change must be a mapping"));
    }
    let target_raw = match get(change, "target") {
        Some(t) => t.clone(),
        None => match speaker {
            Some(sp) => json!(sp),
            None => Json::Null,
        },
    };
    let target = validate_target(&target_raw)?;
    if let Some(sp) = speaker {
        if target != sp {
            return Err(LoopError::invalid("Incoming relationship change must refer to the current speaker"));
        }
    }
    let deltas = match get(change, "delta").and_then(|d| d.as_object()) {
        Some(d) if (1..=16).contains(&d.len()) => d.clone(),
        _ => return Err(LoopError::invalid("relationship_change.delta must contain 1-16 dimensions")),
    };
    let mut entry = state_at(conn, &target, Some(at), baselines)?;
    {
        let entry_obj = entry.as_object_mut().unwrap();
        let baseline = entry_obj.get("baseline").cloned().unwrap_or(Json::Object(Map::new()));
        let values = entry_obj.entry("values".to_string()).or_insert(Json::Object(Map::new()));
        let values_obj = values.as_object_mut().unwrap();
        let baseline_obj = baseline.as_object().cloned().unwrap_or_default();
        for (key, amount) in &deltas {
            if key.is_empty() || key.len() > 60 {
                return Err(LoopError::invalid("relationship dimensions and finite numeric deltas required"));
            }
            let amount = match amount.as_f64() {
                Some(n) if n.is_finite() => n,
                _ => return Err(LoopError::invalid("relationship dimensions and finite numeric deltas required")),
            };
            let alias = safety_alias(key);
            let prior = values_obj
                .get(key)
                .and_then(|v| v.as_f64())
                .or_else(|| values_obj.get(alias).and_then(|v| v.as_f64()))
                .or_else(|| baseline_obj.get(key).and_then(|v| v.as_f64()))
                .unwrap_or(0.0);
            values_obj.insert(key.clone(), json!(((prior + amount).clamp(0.0, 100.0) * 100.0).round() / 100.0));
        }
        let changed_safety: Vec<&String> = deltas
            .keys()
            .filter(|k| SAFETY_ALIASES.iter().any(|(a, _)| *a == k.as_str()))
            .collect();
        if changed_safety.len() == 1 {
            let changed = changed_safety[0];
            let alias = safety_alias(changed);
            if let Some(v) = values_obj.get(changed.as_str()).cloned() {
                values_obj.insert(alias.to_string(), v);
            }
        }
        if let Some(drift) = get(change, "drift_per_day") {
            if !drift.is_null() {
                let drift_obj = drift
                    .as_object()
                    .ok_or_else(|| LoopError::invalid("drift_per_day must contain nonnegative numeric rates for known dimensions"))?;
                for (k, v) in drift_obj {
                    let rate = v.as_f64().ok_or_else(|| {
                        LoopError::invalid("drift_per_day must contain nonnegative numeric rates for known dimensions")
                    })?;
                    if !values_obj.contains_key(k) || !(0.0..=100.0).contains(&rate) {
                        return Err(LoopError::invalid(
                            "drift_per_day must contain nonnegative numeric rates for known dimensions",
                        ));
                    }
                }
                let entry_drift = entry_obj.entry("drift_per_day".to_string()).or_insert(Json::Object(Map::new()));
                for (k, v) in drift_obj {
                    entry_drift.as_object_mut().unwrap().insert(k.clone(), v.clone());
                }
            }
        }
    }
    conn.execute(
        "INSERT INTO relationships(target, data) VALUES (?, ?) ON CONFLICT(target) DO UPDATE SET data=excluded.data",
        params![target, serde_json::to_string(&entry)?],
    )?;
    Ok(entry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mem_db() -> Connection {
        Connection::open_in_memory().unwrap()
    }

    #[test]
    fn baseline_from_authored_with_trust_alias() {
        let conn = mem_db();
        conn.execute("CREATE TABLE relationships (target TEXT PRIMARY KEY, data TEXT NOT NULL)", []).unwrap();
        let baselines = json!({"host": {"trust": 80, "attraction_physical": 10}});
        let state = state_at(&conn, "host", Some("2024-01-01T00:00:00+00:00"), &baselines).unwrap();
        assert_eq!(state["values"]["emotional_safety"], json!(80));
        assert_eq!(state["values"]["trust"], json!(80));
    }

    #[test]
    fn apply_change_merges_and_aliases() {
        let conn = mem_db();
        conn.execute("CREATE TABLE relationships (target TEXT PRIMARY KEY, data TEXT NOT NULL)", []).unwrap();
        let change = json!({"target": "host", "delta": {"trust": 5}});
        let entry = apply_change(&conn, &change, "2024-01-01T00:00:00+00:00", &json!({}), Some("host")).unwrap();
        assert_eq!(entry["values"]["trust"], json!(5.0));
        assert_eq!(entry["values"]["emotional_safety"], json!(5.0));
        // speaker mismatch is rejected
        assert!(apply_change(&conn, &change, "2024-01-01T00:00:00+00:00", &json!({}), Some("other")).is_err());
        // delta count limits
        let big = json!({"target": "host", "delta": (1..=17).map(|i| (format!("d{i}"), json!(1))).collect::<serde_json::Map<String, Json>>()});
        assert!(apply_change(&conn, &json!(big), "2024-01-01T00:00:00+00:00", &json!({}), None).is_err());
    }
}
