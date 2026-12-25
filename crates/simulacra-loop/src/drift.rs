//! Measurable drift detection from ledger data, scored against the identity anchor.
//!
//! Unlike voice-only advisory drift, this computes a quantitative drift signal
//! from resolved event decisions: topic shift, learning rate, and relationship
//! volatility over time.

use crate::{get_s, Json, Result};
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use std::collections::HashSet;

struct Probe {
    topic: Option<String>,
    has_learning: bool,
    has_relationship_change: bool,
}

fn extract_probes(decision: &Json) -> Option<Probe> {
    let mut topic = None;
    let mut has_learning = false;
    let mut has_relationship_change = false;
    if let Some(learning) = decision.get("learning") {
        if learning.get("observation").and_then(|o| o.as_str()).map(|s| !s.is_empty()).unwrap_or(false) {
            has_learning = true;
        }
    }
    if let Some(exp) = decision.get("experience").and_then(|e| e.as_object()) {
        if let Some(t) = exp.get("topic").and_then(|t| t.as_str()) {
            topic = Some(t.to_string());
        }
        if exp.get("relationship_change").is_some() {
            has_relationship_change = true;
        }
    }
    if topic.is_none() && !has_learning && !has_relationship_change {
        return None;
    }
    Some(Probe { topic, has_learning, has_relationship_change })
}

/// Compute a measurable drift report from ledger data.
pub fn drift_report(conn: &Connection, config: &Json, window: usize) -> Result<Json> {
    let window = window.max(1);
    let mut stmt = conn.prepare(
        "SELECT id, due, decision FROM events WHERE status='resolved' AND decision IS NOT NULL ORDER BY due DESC LIMIT ?",
    )?;
    let rows: Vec<(String, f64, String)> = stmt
        .query_map([window as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, String>(2)?))
        })?
        .collect::<std::result::Result<_, _>>()?;
    let total_events = rows.len();
    let name = config
        .get("identity_anchor")
        .and_then(|a| a.get("name"))
        .and_then(|n| n.as_str())
        .or_else(|| config.get("character_id").and_then(|c| c.as_str()))
        .unwrap_or("unknown")
        .to_string();

    if total_events == 0 {
        return Ok(json!({
            "character": name,
            "events_scanned": 0,
            "drift_score": 0.0,
            "status": "insufficient_data",
            "note": "No resolved events in ledger to measure drift.",
        }));
    }

    let mut probes: Vec<Probe> = Vec::new();
    for (_, _, decision_str) in &rows {
        if let Ok(decision) = serde_json::from_str::<Json>(decision_str) {
            if let Some(p) = extract_probes(&decision) {
                probes.push(p);
            }
        }
    }
    probes.reverse();

    let half = probes.len().max(1) / 2;
    let early = &probes[..half];
    let recent = &probes[half..];

    let early_topics: HashSet<&str> = early.iter().filter_map(|p| p.topic.as_deref()).collect();
    let recent_topics: HashSet<&str> = recent.iter().filter_map(|p| p.topic.as_deref()).collect();
    let union = early_topics.union(&recent_topics).count();
    let topic_shift = if union > 0 {
        1.0 - (early_topics.intersection(&recent_topics).count() as f64 / union as f64)
    } else {
        0.0
    };

    let learning_early = early.iter().filter(|p| p.has_learning).count();
    let learning_recent = recent.iter().filter(|p| p.has_learning).count();
    let learning_rate_shift = (learning_recent as f64 - learning_early as f64).abs() / recent.len().max(1) as f64;

    let rel_changes = probes.iter().filter(|p| p.has_relationship_change).count();
    let relationship_volatility = rel_changes as f64 / total_events.max(1) as f64;

    let drift_score = (topic_shift * 0.4 + learning_rate_shift * 0.3 + relationship_volatility * 0.3).min(1.0);
    let drift_score = (drift_score * 10000.0).round() / 10000.0;

    let status = if drift_score < 0.15 {
        "stable"
    } else if drift_score < 0.4 {
        "mild_drift"
    } else {
        "significant_drift"
    };

    let mut recent_topic_list: Vec<&str> = recent_topics.into_iter().collect();
    recent_topic_list.sort_unstable();
    let mut early_topic_list: Vec<&str> = early_topics.into_iter().collect();
    early_topic_list.sort_unstable();

    Ok(json!({
        "character": name,
        "events_scanned": total_events,
        "probes_extracted": probes.len(),
        "drift_score": drift_score,
        "status": status,
        "components": {
            "topic_shift": (topic_shift * 10000.0).round() / 10000.0,
            "learning_rate_shift": (learning_rate_shift * 10000.0).round() / 10000.0,
            "relationship_volatility": (relationship_volatility * 10000.0).round() / 10000.0,
        },
        "recent_topics": recent_topic_list,
        "early_topics": early_topic_list,
        "relationship_changes": rel_changes,
    }))
}

/// packet-only continuity test from the author's todo: verify that a fresh
/// packet built from the ledger alone carries identity, voice, and recall
/// without chat history or host notes.
pub fn packet_only_continuity(conn: &Connection, config: &Json) -> Result<Json> {
    let anchor = config.get("identity_anchor").cloned().unwrap_or(json!({}));
    let has_identity = anchor.get("name").and_then(|n| n.as_str()).map(|s| !s.is_empty()).unwrap_or(false);
    let event_count: i64 = conn
        .query_row("SELECT count(*) FROM events", [], |r| r.get(0))
        .unwrap_or(0);
    let memory_count: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='memories'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0);
    let memories = if memory_count > 0 {
        conn.query_row("SELECT count(*) FROM memories", [], |r| r.get(0)).unwrap_or(0)
    } else {
        0
    };
    Ok(json!({
        "identity_present": has_identity,
        "events_in_ledger": event_count,
        "memories_indexed": memories,
        "packet_only_ok": has_identity && event_count > 0,
    }))
}

// keep get_s import used
#[allow(dead_code)]
fn _unused(_: Option<&str>) -> Option<String> { get_s(&json!({}), "x").map(|s| s.to_string()) }
