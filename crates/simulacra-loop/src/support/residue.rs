//! Port of `golem_loop_modules/residue.py` (automatic decision residue).

use super::*;
use crate::projection::{message_text, resolve_relationship_target};
use lazy_static::lazy_static;
use regex::Regex;
use rusqlite::{params, Connection};
use serde_json::{json, Map};
use std::collections::HashSet;

pub const FRESH_SECONDS: f64 = 30.0 * 60.0;
pub const FADE_SECONDS: f64 = 2.0 * 60.0 * 60.0;
pub const DROP_SECONDS: f64 = 12.0 * 60.0 * 60.0;
pub const RETAIN_SECONDS: f64 = 36.0 * 60.0 * 60.0;
pub const KEEP_ROWS: i64 = 40;

lazy_static! {
    static ref WORD: Regex = Regex::new(r"[a-z0-9']{4,}").unwrap();
}

pub fn ensure_schema(conn: &Connection) -> Result<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS decision_residue (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            event_id TEXT NOT NULL, at TEXT NOT NULL, chosen TEXT NOT NULL,
            available_because TEXT NOT NULL, consequence TEXT NOT NULL,
            drives TEXT NOT NULL DEFAULT '', goals TEXT NOT NULL DEFAULT '[]',
            interlocutor TEXT NOT NULL DEFAULT '', topic TEXT NOT NULL DEFAULT ''
        )",
        [],
    )?;
    conn.execute("CREATE INDEX IF NOT EXISTS decision_residue_at ON decision_residue(at)", [])?;
    Ok(())
}

fn clip(text: &str, limit: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.len() <= limit {
        text
    } else {
        format!("{}…", text[..limit.saturating_sub(1)].trim_end())
    }
}

fn terms(text: &Json) -> HashSet<String> {
    match s(text) {
        Some(t) => WORD.find_iter(&t.to_lowercase()).map(|m| m.as_str().to_string()).collect(),
        None => HashSet::new(),
    }
}

fn deferral_reason(decision: &Json) -> String {
    let deferral = get(decision, "need_deferral").cloned().unwrap_or(Json::Null);
    let items = if deferral.is_array() { arr(&deferral).to_vec() } else { vec![deferral] };
    items
        .iter()
        .filter_map(|item| get_s(item, "reason").map(|r| r.trim().to_string()))
        .filter(|r| !r.is_empty())
        .collect::<Vec<_>>()
        .join("; ")
}

/// record_decision: store what was chosen, why, and the consequence.
pub fn record_decision(conn: &Connection, request: &Json, decision: &Json, blocked: bool) -> Result<()> {
    ensure_schema(conn)?;
    let event = get(request, "event").cloned().unwrap_or(Json::Object(Map::new()));
    let tick = request.get("tick").cloned().unwrap_or(Json::Object(Map::new()));
    let snapshot = get(&tick, "psychosomatic_snapshot").cloned().unwrap_or(Json::Object(Map::new()));
    let body = get(&snapshot, "autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
    let arbitration = get(&snapshot, "priority_arbitration").cloned().unwrap_or(Json::Object(Map::new()));
    let mut pieces: Vec<String> = Vec::new();
    for key in ["action", "outcome", "reply"] {
        if let Some(t) = get_s(decision, key) {
            if !t.trim().is_empty() {
                pieces.push(t.trim().to_string());
            }
        }
    }
    let behavior = decision.get("behavior").cloned().unwrap_or(Json::Object(Map::new()));
    if let Some(choice) = get_s(&behavior, "choice") {
        pieces.push(format!("behavior {choice}"));
    }
    let reason = get_s(&behavior, "reason").unwrap_or("");
    let deferral = deferral_reason(decision);
    if !deferral.is_empty() {
        pieces.push(format!("need deferred: {deferral}"));
    }
    let chosen = clip(
        &(if pieces.is_empty() { "no outward action".to_string() } else { pieces.join(" | ") }),
        400,
    );
    let drive = get_s(&arbitration, "winning_drive").unwrap_or("");
    let mut available = format!(
        "winning_drive={drive}; arbitration={}; regime={}; pressure_band={}",
        get_s(&arbitration, "arbitration_status").unwrap_or(""),
        get_s(&body, "cognitive_regime").unwrap_or(""),
        get_s(&body, "pressure_band").unwrap_or("open"),
    );
    let extra = [reason.trim().to_string(), deferral.clone()]
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if !extra.is_empty() {
        available = clip(&format!("{available}; {extra}"), 400);
    }
    let consequence = if blocked {
        "blocked; body and goals unchanged".to_string()
    } else {
        let mut parts: Vec<String> = Vec::new();
        if let Some(activity) = decision.get("activity").and_then(|a| a.as_object()) {
            if let Some(op) = activity.get("op").and_then(s) {
                let id = activity.get("id").and_then(s).unwrap_or("");
                parts.push(format!("activity {op} {id}").trim().to_string());
            }
        }
        if let Some(outcome) = get_s(decision, "outcome") {
            if !outcome.trim().is_empty() {
                parts.push(outcome.trim().to_string());
            }
        } else if let Some(reply) = get_s(decision, "reply") {
            if !reply.trim().is_empty() {
                parts.push("reply sent".to_string());
            }
        }
        if !deferral.is_empty() {
            parts.push("pressing need deferred".to_string());
        }
        clip(
            &(if parts.is_empty() { "no immediate outward consequence".to_string() } else { parts.join("; ") }),
            400,
        )
    };
    let goals: Vec<String> = get(request, "current_goals")
        .and_then(|g| g.as_object())
        .map(|o| o.keys().take(8).cloned().collect())
        .unwrap_or_default();
    let interlocutor = resolve_relationship_target(&event, None).unwrap_or_default();
    let topic = get_s(&event, "topic").unwrap_or("").to_string();
    let at = get_s(request, "at").unwrap_or("").to_string();
    conn.execute(
        "INSERT INTO decision_residue (event_id, at, chosen, available_because, consequence, drives, goals, interlocutor, topic) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            get_s(&event, "id").unwrap_or(""),
            at,
            chosen,
            available,
            consequence,
            drive,
            serde_json::to_string(&goals)?,
            interlocutor,
            topic,
        ],
    )?;
    prune(conn, &at)?;
    Ok(())
}

fn prune(conn: &Connection, at: &str) -> Result<()> {
    if at.is_empty() {
        return Ok(());
    }
    let Ok(moment) = crate::parse_event_time_str(at) else {
        return Ok(());
    };
    let cutoff = (moment - chrono::Duration::seconds(RETAIN_SECONDS as i64)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    conn.execute("DELETE FROM decision_residue WHERE at < ?", params![cutoff])?;
    conn.execute(
        "DELETE FROM decision_residue WHERE id NOT IN (SELECT id FROM decision_residue ORDER BY id DESC LIMIT ?)",
        params![KEEP_ROWS],
    )?;
    Ok(())
}

fn age_seconds(at: &str, row_at: &str) -> Option<f64> {
    let current = crate::parse_event_time_str(at).ok()?;
    let previous = crate::parse_event_time_str(row_at).ok()?;
    Some((current - previous).num_seconds().max(0) as f64)
}

/// relevant_for_event: the one recent residue that still bears on this event.
pub fn relevant_for_event(conn: &Connection, event: &Json, goals: &Json, at: &str) -> Result<Option<Json>> {
    if conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='decision_residue'", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_err()
    {
        return Ok(None);
    }
    let mut rows = conn.prepare(
        "SELECT event_id, at, chosen, available_because, consequence, drives, goals, interlocutor, topic FROM decision_residue ORDER BY id DESC LIMIT 8",
    )?;
    let collected: Vec<(String, String, String, String, String, String, String, String, String)> = rows
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    if collected.is_empty() {
        return Ok(None);
    }
    let goal_ids: Vec<&str> = goals.as_object().map(|o| o.keys().map(|k| k.as_str()).collect()).unwrap_or_default();
    let hay = terms(&json!(
        [
            message_text(event),
            get_s(event, "context").unwrap_or("").to_string(),
            get_s(event, "topic").unwrap_or("").to_string(),
            get_s(event, "text").unwrap_or("").to_string(),
            goal_ids.join(" "),
        ]
        .iter()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
    ));
    let target = resolve_relationship_target(event, None).unwrap_or_default();
    let mut best: Option<((i64, i64), usize, f64, i64)> = None;
    for (idx, (event_id, row_at, chosen, available_because, consequence, drives, _goals, interlocutor, topic)) in
        collected.iter().enumerate()
    {
        let _ = event_id;
        let Some(age) = age_seconds(at, row_at) else { continue };
        if age > RETAIN_SECONDS {
            continue;
        }
        let blob = format!("{chosen} {consequence} {topic} {available_because}");
        let overlap = terms(&json!(blob)).intersection(&hay).count();
        let mut score = (8i64).min(2 * overlap as i64);
        let same_person = !target.is_empty() && !interlocutor.is_empty() && target.to_lowercase() == interlocutor.to_lowercase();
        if same_person && age <= FADE_SECONDS {
            score += 4;
        }
        let continuing = matches!(get_s(event, "kind"), Some("idle") | Some("plan")) && age <= FRESH_SECONDS;
        if continuing {
            score = score.max(2);
        }
        if score < 2 {
            continue;
        }
        if age > FADE_SECONDS && score < 4 {
            continue;
        }
        if age > DROP_SECONDS && score < 6 {
            continue;
        }
        let rank = (score, -(age as i64));
        if best.as_ref().map(|(b, _, _, _)| rank > *b).unwrap_or(true) {
            best = Some((rank, idx, age, score));
        }
        let _ = drives;
    }
    let Some((_, idx, age, score)) = best else {
        return Ok(None);
    };
    let (event_id, row_at, chosen, available_because, consequence, drives, _goals, interlocutor, _topic) = &collected[idx];
    let mut surfaced = Map::new();
    surfaced.insert("event_id".to_string(), json!(event_id));
    surfaced.insert("at".to_string(), json!(row_at));
    surfaced.insert("chosen".to_string(), json!(chosen));
    surfaced.insert("available_because".to_string(), json!(available_because));
    surfaced.insert("consequence".to_string(), json!(consequence));
    surfaced.insert("seconds_ago".to_string(), json!((age * 10.0).round() / 10.0));
    surfaced.insert("relevance".to_string(), json!(score));
    if !interlocutor.is_empty() {
        surfaced.insert("interlocutor".to_string(), json!(interlocutor));
    }
    if !drives.is_empty() {
        surfaced.insert("winning_drive".to_string(), json!(drives));
    }
    Ok(Some(Json::Object(surfaced)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tick() -> Json {
        json!({
            "event": {"id": "e1", "kind": "idle"},
            "at": "2024-01-01T01:00:00+00:00",
            "tick": {"psychosomatic_snapshot": {
                "autonomic_state": {"cognitive_regime": "deliberative", "pressure_band": "open"},
                "priority_arbitration": {"winning_drive": "realm_X_containment", "arbitration_status": "arbitrated"},
            }},
            "current_goals": {"g1": {"status": "active"}},
        })
    }

    #[test]
    fn record_and_surface_residue() {
        let conn = Connection::open_in_memory().unwrap();
        let request = tick();
        let decision = json!({"id": "e1", "outcome": "Wrote in the notebook about cooking"});
        record_decision(&conn, &request, &decision, false).unwrap();
        let event = json!({"id": "e2", "kind": "idle", "context": "thinking about cooking"});
        let surfaced = relevant_for_event(&conn, &event, &json!({}), "2024-01-01T01:10:00+00:00").unwrap();
        let surfaced = surfaced.expect("residue should surface");
        assert_eq!(surfaced["event_id"], json!("e1"));
        assert!(surfaced["relevance"].as_i64().unwrap() >= 2);
    }

    #[test]
    fn blocked_decision_records_blocked_consequence() {
        let conn = Connection::open_in_memory().unwrap();
        let request = tick();
        let decision = json!({"id": "e1", "outcome": "claimed to eat"});
        record_decision(&conn, &request, &decision, true).unwrap();
        let rows = conn
            .prepare("SELECT consequence FROM decision_residue")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows[0], "blocked; body and goals unchanged");
    }
}
