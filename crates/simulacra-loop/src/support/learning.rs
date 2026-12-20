//! Port of `golem_loop_modules/learning.py` (observations, expectations, episodes).

use super::recall;
use super::*;
use crate::projection::{memory_cue_text, message_text, resolve_relationship_target};
use lazy_static::lazy_static;
use regex::Regex;
use rusqlite::{params, Connection};
use serde_json::{json, Map};
use std::collections::{BTreeSet, HashMap, HashSet};

pub const RECENT_LIMIT: usize = 12;

lazy_static! {
    static ref OBSERVATION_STOPWORDS: HashSet<&'static str> = HashSet::from([
        "about","after","again","before","being","between","both","could","Could","every","first","from","have","into","just","like","made","make","more","most","never","Never","only","other","over","same","some","still","such","than","that","their","them","then","there","these","they","this","those","through","under","very","what","when","where","which","while","with","would",
    ]);
    static ref WORDS4_RE: Regex = Regex::new(r"[a-z0-9']+").unwrap();
    static ref TOPIC_SPLIT_RE: Regex = Regex::new(r"[-_]+").unwrap();
    static ref SENTENCE_SPLIT: Regex = Regex::new(r"(?<=[.!?])\s+|\n").unwrap();
}

pub fn topic_key(topic: &Json) -> Result<String> {
    match s(topic) {
        Some(t) if !t.trim().is_empty() => Ok(t.trim().to_lowercase()),
        _ => Err(LoopError::invalid("A learning topic must be nonempty text")),
    }
}

/// relevant_expectations: surface matching learned topics.
pub fn relevant_expectations(expectations: &Json, event: &Json, recent: &[Json], limit: usize) -> Json {
    let expectations_obj = expectations.as_object().cloned().unwrap_or_default();
    let mut topics: Vec<String> = Vec::new();
    let mut candidates: Vec<Option<String>> = vec![get_s(event, "topic").map(|x| x.to_string())];
    for item in recent.iter().rev() {
        candidates.push(get_s(item, "topic").map(|x| x.to_string()));
    }
    for candidate in candidates {
        if let Some(c) = candidate {
            let key = c.trim().to_lowercase();
            if !key.is_empty() && !topics.contains(&key) && expectations_obj.contains_key(&key) {
                topics.push(key);
            }
        }
        if topics.len() >= limit {
            break;
        }
    }
    if topics.len() < limit {
        let haystack = [message_text(event), get_s(event, "context").unwrap_or("").to_string()]
            .iter()
            .filter(|t| !t.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if !haystack.is_empty() {
            for key in expectations_obj.keys() {
                if !topics.contains(key) {
                    if crate::support::recall::cue_occurs(key, &haystack) {
                        topics.push(key.clone());
                        if topics.len() >= limit {
                            break;
                        }
                    }
                }
            }
        }
    }
    let mut out = Map::new();
    for key in topics {
        out.insert(key.clone(), expectations_obj[&key].clone());
    }
    Json::Object(out)
}

/// learned_observations: exact-topic observations.
pub fn learned_observations(conn: &Connection, topic: &Json, limit: i64) -> Result<Vec<Json>> {
    let topic = topic_key(topic)?;
    let mut rows = conn.prepare(
        "SELECT events.id, observations.data FROM observations JOIN events ON events.id = observations.event_id WHERE observations.topic = ? ORDER BY events.due DESC, events.rowid DESC LIMIT ?",
    )?;
    let collected: Vec<(String, String)> = rows
        .query_map(params![topic, limit], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let mut out: Vec<Json> = Vec::new();
    for (id, data) in collected.into_iter().rev() {
        let mut item: Map<String, Json> = serde_json::from_str(&data)?;
        item.insert("event_id".to_string(), json!(id));
        out.push(Json::Object(item));
    }
    Ok(out)
}

/// relevant_learned_observations: topic-exact or utterance-relevant observations.
pub fn relevant_learned_observations(conn: &Connection, event: &Json, limit: usize) -> Result<Vec<Json>> {
    if get(event, "topic").is_some() {
        return learned_observations(conn, &event["topic"], limit as i64);
    }
    let haystack = [message_text(event), get_s(event, "context").unwrap_or("").to_string()]
        .iter()
        .filter(|t| !t.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if haystack.is_empty() {
        return Ok(vec![]);
    }
    let haystack_words: HashSet<String> = WORDS4_RE
        .find_iter(&haystack)
        .map(|m| m.as_str().to_string())
        .filter(|w| w.len() >= 4 && !OBSERVATION_STOPWORDS.contains(w.as_str()))
        .collect();
    if haystack_words.is_empty() {
        return Ok(vec![]);
    }
    let mut topics_rows = conn.prepare("SELECT DISTINCT topic FROM observations")?;
    let obs_topics: Vec<String> = topics_rows
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<_, _>>()?;
    let mut topic_scores: Vec<(String, i64)> = Vec::new();
    for obs_topic in obs_topics {
        if obs_topic.is_empty() {
            continue;
        }
        let normalized = TOPIC_SPLIT_RE.replace_all(&obs_topic, " ").trim().to_string();
        let topic_words: HashSet<String> = WORDS4_RE
            .find_iter(&normalized.to_lowercase())
            .map(|m| m.as_str().to_string())
            .filter(|w| w.len() >= 4 && !OBSERVATION_STOPWORDS.contains(w.as_str()))
            .collect();
        if topic_words.is_empty() {
            continue;
        }
        let score = if normalized.len() >= 4
            && Regex::new(&format!(r"(?<!\w){}(?!\w)", regex::escape(&normalized)))
                .unwrap()
                .is_match(&haystack)
        {
            100i64
        } else {
            let overlap: HashSet<&String> = topic_words.iter().filter(|w| haystack_words.contains(*w)).collect();
            let required = if topic_words.len() == 1 { 1 } else { 2 };
            if overlap.len() < required {
                continue;
            }
            overlap.len() as i64 * 10 + (10 * overlap.len() / topic_words.len()) as i64
        };
        topic_scores.push((obs_topic, score));
    }
    if topic_scores.is_empty() {
        return Ok(vec![]);
    }
    let scores_json = serde_json::to_string(&topic_scores)?;
    let mut rows = conn.prepare(
        "SELECT id, data FROM (
           SELECT events.id, observations.data, events.due, events.rowid AS sequence
           FROM json_each(?1) AS scores
           JOIN observations ON observations.topic = scores.key
           JOIN events ON events.id = observations.event_id
           ORDER BY scores.value DESC, events.due DESC, events.rowid DESC LIMIT ?2
        ) ORDER BY due, sequence",
    )?;
    let collected: Vec<(String, String)> = rows
        .query_map(params![scores_json, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let mut out = Vec::new();
    for (id, data) in collected {
        let mut item: Map<String, Json> = serde_json::from_str(&data)?;
        item.insert("event_id".to_string(), json!(id));
        out.push(Json::Object(item));
    }
    Ok(out)
}

/// scores: validate a {benefit, cost} integer pair.
pub fn scores(value: &Json) -> Result<Json> {
    let obj = value
        .as_object()
        .ok_or_else(|| LoopError::invalid("Benefit and cost must each be integer scores from 0 to 100"))?;
    let mut out = Map::new();
    for key in ["benefit", "cost"] {
        match obj.get(key).and_then(i) {
            Some(n) if (0..=100).contains(&n) => {
                out.insert(key.to_string(), json!(n));
            }
            _ => return Err(LoopError::invalid("Benefit and cost must each be integer scores from 0 to 100")),
        }
    }
    Ok(Json::Object(out))
}

/// next_expectation: exponential blend of prior and observed.
pub fn next_expectation(prior: Option<&Json>, observed: &Json) -> Json {
    let Some(prior) = prior else {
        return observed.clone();
    };
    let mut out = Map::new();
    if let Some(observed_obj) = observed.as_object() {
        for (key, value) in observed_obj {
            let prior_v = prior.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0);
            let v = value.as_f64().unwrap_or(0.0);
            out.insert(key.clone(), json!(((0.75 * prior_v + 0.25 * v) * 100.0).round() / 100.0));
        }
    }
    Json::Object(out)
}

/// expectation_dimensions: relational/situational/contextual cues.
pub fn expectation_dimensions(event: &Json, experience: Option<&Json>) -> Result<Json> {
    let empty_experience = Json::Object(Map::new());
    let experience = experience.unwrap_or(&empty_experience);
    let supplied = get(experience, "expectation_context")
        .or_else(|| get(event, "expectation_context"))
        .cloned()
        .unwrap_or(Json::Object(Map::new()));
    let supplied_obj = supplied.as_object().cloned().unwrap_or_default();
    let mut result = Map::new();
    for dimension in ["relationship", "situation", "context"] {
        match supplied_obj.get(dimension) {
            Some(Value::String(t)) => {
                let clipped = t.trim().to_lowercase();
                let clipped = if clipped.len() > 120 { clipped[..120].to_string() } else { clipped };
                if !clipped.is_empty() {
                    result.insert(dimension.to_string(), json!(clipped));
                }
            }
            Some(Value::Number(_) | Value::Bool(_)) => {
                let text = supplied_obj[dimension].to_string();
                let clipped = text.trim().to_lowercase();
                if !clipped.is_empty() {
                    result.insert(dimension.to_string(), json!(clipped));
                }
            }
            Some(Value::Object(m)) => {
                let mut sub = Map::new();
                let mut pairs: Vec<(&String, &Json)> = m.iter().collect();
                pairs.sort_by(|a, b| a.0.cmp(b.0));
                for (k, v) in pairs {
                    let text = match v {
                        Value::String(t) => t.clone(),
                        other => other.to_string(),
                    };
                    let key = k.trim().to_lowercase();
                    let key = if key.len() > 60 { key[..60].to_string() } else { key };
                    let val = text.trim().to_lowercase();
                    let val = if val.len() > 120 { val[..120].to_string() } else { val };
                    sub.insert(key, json!(val));
                }
                if !sub.is_empty() {
                    result.insert(dimension.to_string(), Json::Object(sub));
                }
            }
            Some(Json::Null) | None => {}
            Some(_) => {
                return Err(LoopError::invalid(format!(
                    "expectation_context.{dimension} must be a scalar or mapping"
                )))
            }
        }
    }
    Ok(Json::Object(result))
}

/// expectation_matches: rank matching situational evidence.
pub fn expectation_matches(entry: &Json, dimensions: &Json) -> f64 {
    let old = get(entry, "dimensions").and_then(|d| d.as_object()).cloned().unwrap_or_default();
    let dims = dimensions.as_object().cloned().unwrap_or_default();
    if old.is_empty() || dims.is_empty() {
        return 0.0;
    }
    let mut score = 0.0;
    for (dimension, weight) in [("relationship", 4.0), ("situation", 3.0), ("context", 2.0)] {
        let (Some(prior), Some(current)) = (old.get(dimension), dims.get(dimension)) else {
            continue;
        };
        if let (Some(p), Some(c)) = (prior.as_object(), current.as_object()) {
            let overlap: HashSet<&String> = p.keys().filter(|k| c.contains_key(*k)).collect();
            if !overlap.is_empty() {
                let matches = overlap.iter().filter(|k| p.get(k.as_str()) == c.get(k.as_str())).count();
                score += weight * matches as f64 / overlap.len() as f64;
            }
        } else if prior == current {
            score += weight;
        }
    }
    score
}

/// contextual_forecast: matching observed evidence or legacy topic estimate.
pub fn contextual_forecast(config: &Json, topic: &str, dimensions: &Json, _at: Option<&str>) -> Option<Json> {
    let records = get(config, "contextual_expectations")
        .and_then(|c| get(c, topic))
        .and_then(|r| r.as_array())
        .cloned()
        .unwrap_or_default();
    let mut ranked: Vec<&Json> = records.iter().filter(|e| e.is_object()).collect();
    ranked.sort_by(|a, b| {
        expectation_matches(b, dimensions)
            .partial_cmp(&expectation_matches(a, dimensions))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if let Some(first) = ranked.first() {
        if expectation_matches(first, dimensions) > 0.0 {
            return get(first, "predicted").cloned();
        }
    }
    get(config, "expectations").and_then(|e| get(e, topic)).cloned()
}

/// record_contextual_expectation: bounded per-topic evidence records.
pub fn record_contextual_expectation(
    config: &mut Json, topic: &str, dimensions: &Json, observed: &Json, at: &str,
) -> Option<Json> {
    if dimensions.as_object().map(|o| o.is_empty()).unwrap_or(true) {
        return None;
    }
    let cfg = config.as_object_mut().unwrap();
    let all_records = cfg
        .entry("contextual_expectations".to_string())
        .or_insert(Json::Object(Map::new()));
    let records = all_records
        .as_object_mut()
        .unwrap()
        .entry(topic.to_string())
        .or_insert(Json::Array(vec![]));
    let records_arr = records.as_array_mut().unwrap();
    for entry in records_arr.iter_mut() {
        if get(entry, "dimensions") == Some(dimensions) {
            let predicted = next_expectation(get(entry, "predicted"), observed);
            let n = get_i(entry, "observations").unwrap_or(1) + 1;
            let entry_obj = entry.as_object_mut().unwrap();
            entry_obj.insert("predicted".to_string(), predicted.clone());
            entry_obj.insert("observations".to_string(), json!(n));
            entry_obj.insert("last_observed_at".to_string(), json!(at));
            return Some(predicted);
        }
    }
    records_arr.push(json!({
        "dimensions": dimensions,
        "predicted": observed,
        "observations": 1,
        "last_observed_at": at,
    }));
    if records_arr.len() > 24 {
        records_arr.sort_by(|a, b| get_s(a, "last_observed_at").unwrap_or("").cmp(get_s(b, "last_observed_at").unwrap_or("")));
        let keep = records_arr.len() - 24;
        records_arr.drain(0..keep);
    }
    Some(observed.clone())
}

/// recall_stored_memories: cue-matched durable memories from SQLite.
pub fn recall_stored_memories(
    conn: &Connection, event: &Json, stimulus: Option<&Json>, limit: usize,
    authored: Option<&Json>, stamp: Option<&str>, at: Option<&str>, sensory_cues: &[String],
) -> Result<Vec<Json>> {
    let stim = stimulus
        .cloned()
        .unwrap_or_else(|| event.get("stimulus").cloned().unwrap_or(Json::Object(Map::new())));
    let mut explicit_cues: HashSet<String> = arr(&stim.get("memory_cues").cloned().unwrap_or(Value::Null).or_empty_array())
        .iter()
        .filter_map(|c| s(c).map(|x| x.trim().to_lowercase()))
        .filter(|c| !c.is_empty())
        .collect();
    explicit_cues.extend(sensory_cues.iter().cloned());
    let conv = stim.get("conversation").cloned().unwrap_or(Json::Object(Map::new()));
    let haystack = memory_cue_text(event, &conv);
    if haystack.is_empty() && explicit_cues.is_empty() {
        return Ok(vec![]);
    }
    recall::ensure_schema(conn)?;
    if let (Some(authored), Some(stamp)) = (authored, stamp) {
        recall::sync_authored(conn, authored, stamp)?;
    }
    recall::ranked(conn, &haystack, &explicit_cues, at.or_else(|| get_s(event, "at")), limit, sensory_cues)
}

pub fn episode_topic(event: &Json) -> String {
    get_s(event, "topic").map(|t| t.trim().to_lowercase()).unwrap_or_default()
}

pub fn episode_details(event: &Json, decision: &Json) -> Vec<String> {
    [
        get_s(decision, "outcome"),
        get_s(decision, "action"),
        Some(message_text(event).as_str()),
        get_s(event, "context"),
        get_s(decision, "reply"),
    ]
    .into_iter()
    .flatten()
    .filter(|t| !t.trim().is_empty())
    .map(|t| t.to_string())
    .collect()
}

/// index_episode: term-index one resolved event.
pub fn index_episode(conn: &Connection, event: &Json, decision: &Json, sensory_cues: &[String]) -> Result<()> {
    if get_s(event, "kind") == Some("idle") && sensory_cues.is_empty() {
        return Ok(());
    }
    let topic = episode_topic(event);
    let mut parts = vec![topic.clone()];
    parts.extend(episode_details(event, decision));
    parts.extend(sensory_cues.iter().cloned());
    let mut terms = recall::content_terms(&parts.join(" "));
    for cue in sensory_cues {
        terms.insert(format!("sense:{cue}"));
    }
    if !topic.is_empty() {
        terms.insert(format!("topic:{topic}"));
    }
    let sorted: BTreeSet<&String> = terms.iter().collect();
    for term in sorted {
        conn.execute(
            "INSERT OR IGNORE INTO episode_terms (term, event_id) VALUES (?, ?)",
            params![term, get_s(event, "id").unwrap_or("")],
        )?;
    }
    Ok(())
}

/// ensure_episode_index: create and backfill the episode term index.
pub fn ensure_episode_index(conn: &Connection) -> Result<()> {
    if conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='episode_terms'", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok()
    {
        return Ok(());
    }
    conn.execute(
        "CREATE TABLE episode_terms (term TEXT NOT NULL, event_id TEXT NOT NULL, PRIMARY KEY (term, event_id)) WITHOUT ROWID",
        [],
    )?;
    let mut rows = conn.prepare(
        "SELECT id, input, decision, json_extract(request, '$.behavior_resolution.status') AS behavior_status, json_extract(request, '$.sensory_memory_cues') AS sensory_cues FROM events WHERE status='resolved' AND (coalesce(json_extract(input, '$.kind'), 'incoming') != 'idle' OR json_extract(request, '$.sensory_memory_cues') IS NOT NULL)",
    )?;
    let collected: Vec<(String, String, String, Option<String>, Option<String>)> = rows
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<std::result::Result<_, _>>()?;
    for (id, input, decision, behavior_status, sensory_cues) in collected {
        let mut event: Json = serde_json::from_str(&input)?;
        event.as_object_mut().unwrap().insert("id".to_string(), json!(id));
        let decision = if matches!(behavior_status.as_deref(), Some("blocked") | Some("unavailable")) {
            Json::Object(Map::new())
        } else {
            serde_json::from_str(&decision).unwrap_or(Json::Object(Map::new()))
        };
        let cues: Vec<String> = serde_json::from_str(&sensory_cues.unwrap_or_else(|| "[]".to_string())).unwrap_or_default();
        index_episode(conn, &event, &decision, &cues)?;
    }
    Ok(())
}

/// recall_past_episodes: cue-matched episodes from the term index.
#[allow(clippy::too_many_arguments)]
pub fn recall_past_episodes(
    conn: &Connection, event: &Json, before_timestamp: f64, recent_after: Option<f64>,
    target: Option<&str>, limit: usize, scan_limit: usize, sensory_cues: &[String],
) -> Result<Vec<Json>> {
    let stim = event.get("stimulus").cloned().unwrap_or(Json::Object(Map::new()));
    let conv = stim.get("conversation").cloned().unwrap_or(Json::Object(Map::new()));
    let topic = episode_topic(event);
    let mut query_parts: Vec<String> = vec![
        message_text(event),
        get_s(event, "context").unwrap_or("").to_string(),
        topic.clone(),
        get_s(&conv, "open_topic").unwrap_or("").to_string(),
    ];
    query_parts.extend(
        arr(&stim.get("memory_cues").cloned().unwrap_or(Value::Null).or_empty_array())
            .iter()
            .filter_map(|c| s(c).map(|x| x.to_string())),
    );
    query_parts.extend(sensory_cues.iter().cloned());
    let terms = recall::content_terms(
        &query_parts.iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join(" "),
    );
    if terms.is_empty() && topic.is_empty() && sensory_cues.is_empty() {
        return Ok(vec![]);
    }
    ensure_episode_index(conn)?;
    let topic_term = if !topic.is_empty() { format!("topic:{topic}") } else { String::new() };
    let sensory_terms: HashSet<String> = sensory_cues.iter().map(|c| format!("sense:{c}")).collect();
    let mut single_terms = HashSet::new();
    for cue in sensory_cues {
        let cue_terms = recall::content_terms(cue);
        if cue_terms.len() == 1 {
            single_terms.extend(cue_terms);
        }
    }
    let mut search = terms.clone();
    search.extend(sensory_terms.iter().cloned());
    if !topic_term.is_empty() {
        search.insert(topic_term.clone());
    }
    let search_json = serde_json::to_string(&search.iter().collect::<BTreeSet<_>>())?;
    let sensory_json = serde_json::to_string(&sensory_terms.union(&single_terms).cloned().collect::<BTreeSet<_>>())?;
    let minimum = if terms.len() >= 2 { 2 } else { 1 };
    let mut rows = conn.prepare(
        r#"WITH matches AS (
           SELECT t.event_id, count(*) AS overlap, max(t.term = ?1) AS topic_match,
                  max(t.term IN (SELECT value FROM json_each(?2))) AS sensory_match
           FROM episode_terms t
           WHERE t.term IN (SELECT value FROM json_each(?3))
           GROUP BY t.event_id
       )
       SELECT e.id, e.due, e.input, e.decision, m.overlap, m.topic_match,
              e.due > ?4 AS within_recent_memory,
              json_extract(e.request,'$.behavior_resolution.status') AS behavior_status,
              json_extract(e.request,'$.sensory_memory_cues') AS sensory_cues,
              coalesce(json_extract(e.request,'$.emotional_intensity'),
                       json_extract(e.request,'$.tick.psychosomatic_snapshot.affective_state.emotional_intensity'),
                       50) AS intensity,
              coalesce(json_extract(e.request,'$.physical_intensity'),0) AS physical
       FROM matches m JOIN events e ON e.id=m.event_id
       WHERE e.status='resolved' AND e.due < ?5
             AND (m.topic_match OR m.sensory_match OR m.overlap >= ?6)
       ORDER BY (m.overlap + 3 * m.topic_match) DESC,
                within_recent_memory DESC, max(intensity, physical) DESC,
                e.due DESC, e.rowid DESC LIMIT ?7"#,
    )?;
    let collected: Vec<(String, f64, String, String, i64, i64, bool, Option<String>, Option<String>, i64, i64)> = rows
        .query_map(
            params![topic_term, sensory_json, search_json, recent_after.unwrap_or(f64::MIN), before_timestamp, minimum, scan_limit as i64],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get::<_, i64>(6)? != 0,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                ))
            },
        )?
        .collect::<std::result::Result<_, _>>()?;
    let mut scored: Vec<(i64, bool, bool, i64, f64, Json)> = Vec::new();
    for (id, due, input, decision, overlap, topic_match, within_recent, behavior_status, sensory_cues, intensity, physical) in
        collected
    {
        let past_event: Json = serde_json::from_str(&input)?;
        let decision = if matches!(behavior_status.as_deref(), Some("blocked") | Some("unavailable")) {
            Json::Object(Map::new())
        } else {
            serde_json::from_str(&decision).unwrap_or(Json::Object(Map::new()))
        };
        let mut details = episode_details(&past_event, &decision);
        if details.is_empty() {
            if let Some(cues) = &sensory_cues {
                let cues: Vec<String> = serde_json::from_str(cues).unwrap_or_default();
                if !cues.is_empty() {
                    details.push(format!("Noticed {}.", cues.join(", ")));
                }
            }
        }
        let mut sentences: Vec<String> = Vec::new();
        for line in &details {
            for sentence in SENTENCE_SPLIT.split(line) {
                let sentence = sentence.trim();
                if !sentence.is_empty() {
                    sentences.push(sentence.to_string());
                }
            }
        }
        if sentences.is_empty() {
            continue;
        }
        let best_sentence = sentences
            .iter()
            .max_by_key(|sentence| terms.intersection(&recall::content_terms(sentence)).count())
            .cloned()
            .unwrap_or_default();
        let mut point = recall::key_point(&best_sentence, 160);
        let outcome = get_s(&decision, "outcome").unwrap_or("");
        if within_recent && !outcome.trim().is_empty() {
            let outcome_point = recall::key_point(outcome, 160);
            if outcome_point != point {
                point = format!("{} {}", point, recall::key_point(outcome, 79));
            }
        }
        let past_target = resolve_relationship_target(&past_event, None);
        let strength = intensity.max(physical);
        let relevance = overlap + 3 * topic_match;
        scored.push((
            relevance,
            target.map(|t| Some(t) == past_target.as_deref()).unwrap_or(false),
            within_recent,
            strength,
            due,
            json!({
                "id": format!("episode:{id}"),
                "kind": "episode",
                "detail": "key_point",
                "emotional_intensity": intensity,
                "physical_intensity": physical,
                "strength": strength,
                "at": chrono::DateTime::<chrono::Utc>::from_timestamp(due as i64, 0)
                    .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)).unwrap_or_default(),
                "summary": match &past_target {
                    Some(t) => format!("with {t}: {point}"),
                    None => point,
                },
            }),
        ));
    }
    scored.sort_by(|a, b| {
        (a.0, a.1, a.2, a.3, a.4)
            .partial_cmp(&(b.0, b.1, b.2, b.3, b.4))
            .unwrap_or(std::cmp::Ordering::Equal)
            .reverse()
    });
    Ok(scored.into_iter().take(limit).map(|s| s.5).collect())
}

/// recalculate_expectations: replay recorded outcome scores.
pub fn recalculate_expectations(conn: &Connection, config: &mut Json) -> Result<Json> {
    let mut rebuilt: HashMap<String, Json> = HashMap::new();
    let mut contextual_scratch: Json = json!({});
    let mut rows = conn.prepare(
        "SELECT json_extract(request, '$.assessment'), json_extract(request, '$.at') FROM events WHERE status = 'resolved' AND json_type(request, '$.assessment') = 'object' ORDER BY due, rowid",
    )?;
    let collected: Vec<(String, Option<String>)> = rows
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    for (data, event_at) in collected {
        let assessment: Json = serde_json::from_str(&data)?;
        let topic = get_s(&assessment, "topic").unwrap_or("").to_string();
        let observed = scores(&assessment["observed"])?;
        let prior = rebuilt.get(&topic).cloned().or_else(|| get(&assessment, "forecast").cloned());
        let next = next_expectation(prior.as_ref(), &observed);
        rebuilt.insert(topic.clone(), next);
        if let Some(d) = get(&assessment, "dimensions") {
            if d.is_object() && !d.as_object().unwrap().is_empty() {
                record_contextual_expectation(&mut contextual_scratch, &topic, d, &observed, event_at.as_deref().unwrap_or(""));
            }
        }
    }
    if !rebuilt.is_empty() {
        let cfg = config.as_object_mut().unwrap();
        let estimates = cfg.entry("expectations".to_string()).or_insert(Json::Object(Map::new()));
        for (k, v) in &rebuilt {
            estimates.as_object_mut().unwrap().insert(k.clone(), v.clone());
        }
        if let Some(ce) = get(&contextual_scratch, "contextual_expectations") {
            cfg.insert("contextual_expectations".to_string(), ce.clone());
        }
        let config_str = serde_json::to_string(config)?;
        conn.execute("UPDATE runtime SET data=? WHERE id=1", params![config_str])?;
        if let Ok((id, input, Some(request))) = conn.query_row(
            "SELECT id, input, request FROM events WHERE status='pending'",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?)),
        ) {
            let active_event: Json = serde_json::from_str(&input)?;
            let mut active_request: Json = serde_json::from_str(&request)?;
            let estimates_json = config.get("expectations").cloned().unwrap_or(Json::Object(Map::new()));
            let recent_arr = active_request.get("recent").and_then(|r| r.as_array()).cloned().unwrap_or_default();
            let expectations = relevant_expectations(&estimates_json, &active_event, &recent_arr, 12);
            active_request.as_object_mut().unwrap().insert("expectations".to_string(), expectations.clone());
            let mut dimensions = expectation_dimensions(&active_event, None)?;
            if let Some(relation) = get(&active_request, "relationship_state") {
                let mut dims_obj = dimensions.as_object().cloned().unwrap_or_default();
                let mut rel_dims = relation.get("values").cloned().unwrap_or(Json::Object(Map::new()));
                rel_dims.as_object_mut().unwrap().insert(
                    "target".to_string(),
                    json!(resolve_relationship_target(&active_event, None).unwrap_or_default()),
                );
                dims_obj.insert("relationship".to_string(), rel_dims);
                dimensions = Json::Object(dims_obj);
            }
            let mut forecasts = Map::new();
            if let Some(exp_obj) = expectations.as_object() {
                for topic in exp_obj.keys() {
                    forecasts.insert(
                        topic.clone(),
                        contextual_forecast(config, topic, &dimensions, None).unwrap_or(Json::Null),
                    );
                }
            }
            if let Some(exp) = get(&active_event, "expectation") {
                if let Ok(tk) = topic_key(&active_event["topic"]) {
                    forecasts.insert(tk, exp.clone());
                }
            }
            active_request
                .as_object_mut()
                .unwrap()
                .insert("situational_expectations".to_string(), Json::Object(forecasts));
            conn.execute(
                "UPDATE events SET request=? WHERE id=?",
                params![serde_json::to_string(&active_request)?, id],
            )?;
        }
    }
    Ok(json!({
        "expectations": config.get("expectations").cloned().unwrap_or(Json::Object(Map::new())),
        "contextual_expectations": config.get("contextual_expectations").cloned().unwrap_or(Json::Object(Map::new())),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn topic_key_and_scores_validate() {
        assert_eq!(topic_key(&json!("  Work Stuff ")).unwrap(), "work stuff");
        assert!(topic_key(&json!("   ")).is_err());
        assert_eq!(scores(&json!({"benefit": 10, "cost": 0})).unwrap(), json!({"benefit": 10, "cost": 0}));
        assert!(scores(&json!({"benefit": 10.5, "cost": 0})).is_err());
        assert!(scores(&json!({"benefit": 101, "cost": 0})).is_err());
    }

    #[test]
    fn next_expectation_blends() {
        let prior = json!({"benefit": 80, "cost": 20});
        let observed = json!({"benefit": 40, "cost": 60});
        let next = next_expectation(Some(&prior), &observed);
        assert_eq!(next["benefit"], json!(70.0));
        assert_eq!(next["cost"], json!(30.0));
        assert_eq!(next_expectation(None, &observed), observed);
    }

    #[test]
    fn expectation_dimensions_canonicalizes() {
        let event = json!({"expectation_context": {"situation": " Kitchen ", "relationship": {"Mood": "Calm"}}});
        let dims = expectation_dimensions(&event, None).unwrap();
        assert_eq!(dims["situation"], json!("kitchen"));
        assert_eq!(dims["relationship"], json!({"mood": "calm"}));
        assert!(expectation_dimensions(&json!({"expectation_context": {"situation": [1]}}), None).is_err());
    }

    #[test]
    fn expectation_matches_ranks() {
        let entry = json!({"dimensions": {"situation": "kitchen", "context": "morning"}});
        let dims = json!({"situation": "kitchen", "context": "evening"});
        assert!((expectation_matches(&entry, &dims) - 3.0).abs() < 1e-9);
        assert_eq!(expectation_matches(&entry, &json!({})), 0.0);
    }

    #[test]
    fn contextual_forecast_and_record() {
        let mut config = json!({"expectations": {"cooking": {"benefit": 50, "cost": 10}}});
        let dims = json!({"situation": "kitchen"});
        let observed = json!({"benefit": 80, "cost": 20});
        let predicted = record_contextual_expectation(&mut config, "cooking", &dims, &observed, "2024-01-01T00:00:00+00:00");
        assert_eq!(predicted, Some(observed.clone()));
        let forecast = contextual_forecast(&config, "cooking", &dims, None);
        assert_eq!(forecast, Some(observed));
        // Non-matching dimensions fall back to the legacy topic estimate.
        let other = contextual_forecast(&config, "cooking", &json!({"situation": "garage"}), None);
        assert_eq!(other, Some(json!({"benefit": 50, "cost": 10})));
    }

    #[test]
    fn relevant_expectations_prefers_event_and_recent_topics() {
        let expectations = json!({"cooking": {"benefit": 1}, "cleaning": {"benefit": 2}, "gardening": {"benefit": 3}});
        let event = json!({"topic": "Cooking", "context": "gardening tools everywhere"});
        let recent = vec![json!({"topic": "cleaning"})];
        let rel = relevant_expectations(&expectations, &event, &recent, 12);
        assert!(rel.as_object().unwrap().contains_key("cooking"));
        assert!(rel.as_object().unwrap().contains_key("cleaning"));
        assert!(rel.as_object().unwrap().contains_key("gardening"));
    }
}
