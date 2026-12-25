//! Memory recall, retention, learning observations, and decision residue.
//!
//! Port of `golem_memory.py` and `golem_loop_modules/{recall,learning,residue}.py`.
//! Durable memory state lives in SQLite (via rusqlite); flexible event,
//! decision, and config payloads are passed as `serde_json::Value`, mirroring
//! the Python duck-typed dicts.
//!
//! Note: `recall::compress_old_memories` archives full summaries into the
//! `memory_archive` BLOB column as raw zlib streams at level 9 (C1), matching
//! the Python original byte-for-byte in format; legacy RAW1 blobs remain
//! readable.
//! crate is among the workspace dependencies. Recall behavior is unchanged.

use std::collections::{BTreeSet, HashSet};

use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, Utc};
use lazy_static::lazy_static;
use regex::Regex;
use rusqlite::types::{ToSql, Value as SqlValue};
use rusqlite::OptionalExtension;
use serde_json::{json, Map, Value};

/// Errors produced by the memory crate.
#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    #[error("{0}")]
    Invalid(String),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, MemoryError>;

fn invalid(msg: impl Into<String>) -> MemoryError {
    MemoryError::Invalid(msg.into())
}

/// Python `str.casefold()` approximation.
fn casefold(s: &str) -> String {
    s.to_lowercase()
}

/// Round to two decimal places (approximates Python `round(x, 2)`).
fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// Parse an ISO-8601 timestamp (as produced by `datetime.isoformat()`) to a
/// unix timestamp. Naive timestamps are assumed UTC.
fn iso_to_unix(at: &str) -> Option<f64> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(at) {
        return Some(dt.timestamp() as f64 + f64::from(dt.timestamp_subsec_nanos()) / 1e9);
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(at, fmt) {
            return Some(naive.and_utc().timestamp() as f64);
        }
    }
    if let Ok(d) = NaiveDate::parse_from_str(at, "%Y-%m-%d") {
        return d.and_hms_opt(0, 0, 0).map(|n| n.and_utc().timestamp() as f64);
    }
    None
}

/// Format a unix timestamp the way Python
/// `datetime.fromtimestamp(ts, timezone.utc).isoformat()` does.
fn unix_to_iso(ts: f64) -> String {
    let secs = ts.trunc() as i64;
    let nanos = (ts.fract() * 1e9).round() as u32;
    match DateTime::from_timestamp(secs, nanos) {
        Some(dt) => dt.format("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
        None => String::new(),
    }
}

/// Parse an ISO timestamp into a UTC DateTime; naive values assumed UTC.
fn parse_iso_utc(at: &str) -> Option<DateTime<Utc>> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(at) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(at, fmt) {
            return Some(naive.and_utc());
        }
    }
    None
}

fn now_unix() -> f64 {
    let now = Utc::now();
    now.timestamp() as f64 + f64::from(now.timestamp_subsec_nanos()) / 1e9
}

/// Current UTC time formatted like `datetime.now(timezone.utc).isoformat(timespec="seconds")`.
fn now_iso_seconds() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}

/// Approximate Python's unicode `\w` for boundary checks.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Fetch or initialize an object entry in a JSON value.
fn entry_mut<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    let map = value.as_object_mut().expect("value is object");
    map.entry(key.to_string()).or_insert(Value::Null)
}

/// Convert a rusqlite value into a JSON value.
fn sql_to_json(v: SqlValue) -> Value {
    match v {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(i) => json!(i),
        SqlValue::Real(f) => json!(f),
        SqlValue::Text(s) => json!(s),
        SqlValue::Blob(b) => json!(String::from_utf8_lossy(&b)),
    }
}

/// Projection helpers ported from `golem_loop_modules/projection.py`.
pub mod projection {
    use super::*;

    /// Read the utterance from the current transport field or an older alias.
    pub fn message_text(event: &Value) -> String {
        let stimulus_text = event.get("stimulus").and_then(|s| s.get("text"));
        for value in [
            event.get("text"),
            event.get("message"),
            stimulus_text,
            event.get("context"),
        ] {
            if let Some(Value::String(s)) = value {
                if !s.trim().is_empty() {
                    return s.clone();
                }
            }
        }
        String::new()
    }

    /// Casefolded cue haystack over the event's text-bearing fields.
    pub fn memory_cue_text(event: &Value, conversation: &Value) -> String {
        let fields = [
            message_text(event),
            event.get("context").and_then(Value::as_str).unwrap_or("").to_string(),
            event.get("topic").and_then(Value::as_str).unwrap_or("").to_string(),
            conversation.get("open_topic").and_then(Value::as_str).unwrap_or("").to_string(),
        ];
        casefold(&fields.join(" "))
    }

    /// Extract a relationship target from `event.relationship_target` or
    /// `stimulus.caller_or_target`.
    pub fn resolve_relationship_target(event: &Value) -> Option<String> {
        if let Some(explicit) = event.get("relationship_target").and_then(Value::as_str) {
            if !explicit.trim().is_empty() {
                return Some(explicit.trim().to_string());
            }
        }
        if let Some(stim) = event.get("stimulus") {
            if let Some(caller) = stim.get("caller_or_target").and_then(Value::as_str) {
                let trimmed = caller.trim();
                if !trimmed.is_empty() && trimmed != "caller" {
                    return Some(trimmed.to_string());
                }
            }
        }
        None
    }
}

/// Port of `golem_memory.py`: cue validation, in-memory recall, approved
/// memory intake, and conversation intent.
pub mod golem_memory {
    use super::*;

    /// Validate cues as a list of nonempty strings; return casefolded set.
    pub fn cue_keys(cues: &Value) -> Result<BTreeSet<String>> {
        let list = cues
            .as_array()
            .ok_or_else(|| invalid("Memory cues must be a list of nonempty strings"))?;
        for cue in list {
            if !cue.is_string() || cue.as_str().map_or(true, |c| c.trim().is_empty()) {
                return Err(invalid("Memory cues must be a list of nonempty strings"));
            }
        }
        Ok(list.iter().map(|c| casefold(c.as_str().expect("checked").trim())).collect())
    }

    /// Recall `{id, summary, kind}` refs whose cues intersect the given cues.
    pub fn recall_memories(memories: &Value, cues: &Value) -> Result<Vec<Value>> {
        let keys = cue_keys(cues)?;
        let mut out = Vec::new();
        for kind in ["detailed", "footnote", "dream"] {
            if let Some(entries) = memories.get(kind).and_then(Value::as_array) {
                for entry in entries {
                    if let (Some(id), Some(summary)) = (
                        entry.get("id").and_then(Value::as_str),
                        entry.get("summary").and_then(Value::as_str),
                    ) {
                        let entry_cues = cue_keys(entry.get("cues").unwrap_or(&Value::Array(vec![])))?;
                        if !keys.is_disjoint(&entry_cues) {
                            out.push(json!({"id": id, "summary": summary, "kind": kind}));
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Add an approved memory to the log data. Returns Ok(false) when the
    /// identical entry already exists in the same bucket.
    pub fn add_memory(log_data: &mut Value, memory: &Value) -> Result<bool> {
        let fields = ["id", "kind", "summary", "reason"];
        if !memory.is_object() {
            return Err(invalid(
                "An approved memory requires nonempty id, kind, summary, and reason strings",
            ));
        }
        for key in fields {
            match memory.get(key).and_then(Value::as_str) {
                Some(s) if !s.trim().is_empty() => {}
                _ => {
                    return Err(invalid(
                        "An approved memory requires nonempty id, kind, summary, and reason strings",
                    ))
                }
            }
        }
        let kind = memory.get("kind").and_then(Value::as_str).expect("checked").trim();
        if !["detailed", "footnote", "dream"].contains(&kind) {
            return Err(invalid("Memory kind must be detailed, footnote, or dream"));
        }
        if memory.get("cues").is_none() {
            return Err(invalid("An approved memory requires at least one recall cue"));
        }
        let cues: Vec<String> = cue_keys(&memory["cues"])?.into_iter().collect();
        if cues.is_empty() {
            return Err(invalid("An approved memory requires at least one recall cue"));
        }
        let mut entry = Map::new();
        for key in ["id", "summary", "reason"] {
            entry.insert(
                key.to_string(),
                json!(memory.get(key).and_then(Value::as_str).expect("checked").trim()),
            );
        }
        entry.insert("cues".to_string(), json!(cues));
        let memories = entry_mut(log_data, "memories");
        for bucket in ["detailed", "footnote", "dream"] {
            if let Some(existing_list) = memories.get(bucket).and_then(Value::as_array) {
                for existing in existing_list {
                    if existing.get("id").and_then(Value::as_str) == entry.get("id").and_then(Value::as_str) {
                        let same = bucket == kind
                            && ["id", "summary", "reason", "cues"].iter().all(|k| existing.get(*k) == entry.get(*k));
                        if same {
                            return Ok(false);
                        }
                        return Err(invalid(format!(
                            "Memory ID already exists: {}",
                            entry.get("id").and_then(Value::as_str).unwrap_or("")
                        )));
                    }
                }
            }
        }
        for key in ["at", "emotional_intensity", "physical_intensity", "remember_by_choice", "key_point"] {
            if let Some(v) = memory.get(key) {
                entry.insert(key.to_string(), v.clone());
            }
        }
        let bucket = entry_mut(memories, kind);
        if !bucket.is_array() {
            *bucket = Value::Array(vec![]);
        }
        bucket.as_array_mut().expect("array").push(Value::Object(entry.clone()));
        *entry_mut(log_data, "revision") = json!(log_data.get("revision").and_then(Value::as_i64).unwrap_or(0) + 1);
        *entry_mut(log_data, "updated_at") = json!(now_iso_seconds());
        *entry_mut(log_data, "last_commit_id") = json!(entry["id"]);
        Ok(true)
    }

    /// Decide the conversation intent for a turn, if any.
    pub fn conversation_intent(
        conversation: &Value,
        interest: f64,
        guarded: bool,
        acute: bool,
        target: &str,
        recent_inquiries: &[Vec<String>],
    ) -> Result<Option<Value>> {
        if !conversation.is_object() {
            return Err(invalid("Conversation must be a JSON object"));
        }
        let conflict = conversation.get("conflict");
        let topic = conversation.get("open_topic").and_then(Value::as_str).unwrap_or("");
        let conflict_str = conflict.and_then(Value::as_str);
        let conflict_ok =
            conflict.is_none() || ["boundary", "goal", "claim"].contains(&conflict_str.unwrap_or(""));
        if !conflict_ok {
            return Err(invalid(
                "Conversation accepts a boundary, goal, or claim conflict and a text open_topic",
            ));
        }
        if let Some(willing) = conversation.get("willing_to_help") {
            if !willing.is_boolean() {
                return Err(invalid("willing_to_help must be a boolean"));
            }
            if !willing.as_bool().unwrap_or(true) {
                return Ok(Some(json!({
                    "intent": "decline",
                    "delivery": if acute { "brief" } else { "deliberate" },
                })));
            }
        }
        if let Some(conflict) = conflict_str {
            return Ok(Some(json!({
                "intent": "push_back",
                "conflict": conflict,
                "delivery": if acute { "brief" } else { "deliberate" },
            })));
        }
        let topic = topic.trim();
        let already_asked = recent_inquiries
            .iter()
            .any(|pair| pair.len() == 2 && pair[0] == target && pair[1] == casefold(topic));
        if !topic.is_empty() && interest >= 60.0 && !guarded && !already_asked {
            return Ok(Some(json!({"intent": "ask", "topic": topic})));
        }
        Ok(None)
    }
}

/// Port of `golem_loop_modules/recall.py`: persistent cue lookup and
/// salience over the SQLite recall store.
pub mod recall {
    use super::*;
    use rusqlite::Connection;

    pub const RECENT_MEMORY_DAYS: i64 = 14;

    lazy_static! {
        static ref WORD_RE: Regex = Regex::new(r"[^\W_]{3,}").expect("valid regex");
        static ref CUE_WORD_RE: Regex = Regex::new(r"\w+").expect("valid regex");
        static ref ANCHOR_RE: Regex = Regex::new(r"\w+|[^\w\s]").expect("valid regex");
        static ref STOPWORDS: HashSet<&'static str> = {
            "about after again before being between could first from have into just like make more
             only other over same some still than that their them then there these they this those
             through under very what when where which while with would should remember recalling
             recalled yesterday today tomorrow earlier later always really think thought know going
             said told asked something anything everything nothing someone anyone everyone here
             doing done having been were will might want wanted need needed feel felt"
            .split_whitespace()
            .collect()
        };
    }

    /// Normalize light word variation without making up semantic matches.
    pub fn content_terms(text: &str) -> BTreeSet<String> {
        let words: HashSet<String> = WORD_RE
            .find_iter(&casefold(text))
            .map(|m| m.as_str().to_string())
            .collect();
        words
            .into_iter()
            .filter(|w| !STOPWORDS.contains(w.as_str()))
            .map(|word| {
                let len = word.chars().count();
                if len >= 5
                    && word.ends_with('s')
                    && !word.ends_with("ss")
                    && !word.ends_with("us")
                    && !word.ends_with("is")
                {
                    word.chars().take(len - 1).collect()
                } else {
                    word
                }
            })
            .collect()
    }

    /// Match a normalized cue at word boundaries in normalized text.
    pub fn cue_occurs(cue: &str, text: &str) -> bool {
        if cue.is_empty() {
            return false;
        }
        let re = match Regex::new(&regex::escape(cue)) {
            Ok(re) => re,
            Err(_) => return false,
        };
        for m in re.find_iter(text) {
            let before_ok = m.start() == 0
                || text[..m.start()].chars().last().map_or(true, |c| !is_word_char(c));
            let after_ok = m.end() == text.len()
                || text[m.end()..].chars().next().map_or(true, |c| !is_word_char(c));
            if before_ok && after_ok {
                return true;
            }
        }
        false
    }

    /// First sentence, clipped to `limit` characters at a word boundary.
    pub fn key_point(summary: &str, limit: usize) -> String {
        let s = summary.trim();
        let bytes = s.as_bytes();
        let mut end = s.len();
        for (i, &b) in bytes.iter().enumerate() {
            match b {
                b'\n' => {
                    end = i;
                    break;
                }
                b'.' | b'!' | b'?' => {
                    if s[i + 1..].chars().next().map_or(false, |c| c.is_whitespace()) {
                        end = i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let sentence = &s[..end];
        if sentence.chars().count() <= limit {
            return sentence.to_string();
        }
        let truncated: String = sentence.chars().take(limit - 1).collect();
        match truncated.rfind(' ') {
            Some(pos) => format!("{}…", &truncated[..pos]),
            None => format!("{}…", truncated),
        }
    }

    /// Validate and extract optional retention fields from a memory entry.
    pub fn retention_fields(entry: &Value) -> Result<Map<String, Value>> {
        let mut result = Map::new();
        for field in ["emotional_intensity", "physical_intensity"] {
            if let Some(weight) = entry.get(field) {
                let w = weight
                    .as_i64()
                    .ok_or_else(|| invalid(format!("Memory {field} must be an integer from 0 to 100")))?;
                if !(0..=100).contains(&w) {
                    return Err(invalid(format!("Memory {field} must be an integer from 0 to 100")));
                }
                result.insert(field.to_string(), json!(w));
            }
        }
        if let Some(choice) = entry.get("remember_by_choice") {
            if !choice.is_boolean() {
                return Err(invalid("Memory remember_by_choice must be boolean"));
            }
            result.insert("remember_by_choice".to_string(), choice.clone());
        }
        if let Some(point) = entry.get("key_point") {
            let p = point
                .as_str()
                .ok_or_else(|| invalid("Memory key_point must contain 1–240 characters"))?;
            let len = p.trim().chars().count();
            if !(1..=240).contains(&len) {
                return Err(invalid("Memory key_point must contain 1–240 characters"));
            }
            result.insert("key_point".to_string(), json!(p.trim()));
        }
        Ok(result)
    }

    /// Salience of the strongest registered sensation at encoding.
    pub fn physical_intensity(body: &Value) -> f64 {
        let mut candidates = vec![
            body.get("physical_pain").and_then(Value::as_f64).unwrap_or(0.0),
            body.get("physical_pleasure").and_then(Value::as_f64).unwrap_or(0.0),
            body.get("sexual_pleasure").and_then(Value::as_f64).unwrap_or(0.0),
            body.get("social_comfort").and_then(Value::as_f64).unwrap_or(0.0),
            body.get("playful_stimulation").and_then(Value::as_f64).unwrap_or(0.0),
            body.get("visceral_comfort").and_then(Value::as_f64).unwrap_or(0.0),
            body.get("musculoskeletal_soreness").and_then(Value::as_f64).unwrap_or(0.0),
            body.get("ocular_fatigue").and_then(Value::as_f64).unwrap_or(0.0),
            body.get("headache").and_then(Value::as_f64).unwrap_or(0.0),
        ];
        if let Some(map) = body.get("somatic_map").and_then(Value::as_object) {
            for sensations in map.values() {
                if let Some(levels) = sensations.as_object() {
                    for level in levels.values() {
                        candidates.push(level.as_f64().unwrap_or(0.0));
                    }
                }
            }
        }
        candidates.into_iter().fold(0.0, f64::max)
    }

    fn index_memory_terms(db: &Connection, ident: &str, summary: &str, point: &str, cues: &[String]) -> Result<()> {
        let mut text = String::from(summary);
        text.push(' ');
        text.push_str(point);
        for cue in cues {
            text.push(' ');
            text.push_str(cue);
        }
        let terms = content_terms(&text);
        let mut stmt = db.prepare("INSERT OR IGNORE INTO memory_terms (term, memory_id) VALUES (?, ?)")?;
        for term in &terms {
            stmt.execute([term.as_str(), ident])?;
        }
        Ok(())
    }

    /// Create `memory_terms` when missing and backfill from existing cards.
    pub fn ensure_memory_terms(db: &Connection) -> Result<()> {
        let exists: bool = db.query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='memory_terms'",
            [],
            |r| r.get::<_, i64>(0),
        ).optional()?.is_some();
        if exists {
            return Ok(());
        }
        db.execute(
            "CREATE TABLE memory_terms (
                term TEXT NOT NULL, memory_id TEXT NOT NULL, PRIMARY KEY (term, memory_id)
            ) WITHOUT ROWID",
            [],
        )?;
        db.execute("CREATE INDEX memory_terms_by_id ON memory_terms(memory_id)", [])?;
        let mut stmt = db.prepare(
            "SELECT c.id, c.summary, c.point,
                    (SELECT json_group_array(cue) FROM memory_cues WHERE memory_id=c.id)
             FROM recall_cards c",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut backfill = Vec::new();
        for row in rows {
            let (id, summary, point, cues_json) = row?;
            let cues: Vec<String> = serde_json::from_str(&cues_json)?;
            backfill.push((id, summary, point, cues));
        }
        for (id, summary, point, cues) in backfill {
            index_memory_terms(db, &id, &summary, &point, &cues)?;
        }
        Ok(())
    }

    /// Insert or replace one recall card plus its cue and term indexes.
    pub fn index_entry(db: &Connection, entry: &Value, source: &str, recorded: Option<f64>) -> Result<()> {
        let ident = entry.get("id").and_then(Value::as_str).unwrap_or("");
        let summary = entry.get("summary").and_then(Value::as_str).unwrap_or("");
        let point = entry
            .get("key_point")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| key_point(summary, 160));
        db.execute("DELETE FROM memory_cues WHERE memory_id=?", [ident])?;
        db.execute("DELETE FROM memory_terms WHERE memory_id=?", [ident])?;
        db.execute(
            "INSERT OR REPLACE INTO recall_cards
             (id,source,kind,summary,point,emotional_intensity,recorded,physical_intensity,remember_by_choice)
             VALUES(?,?,?,?,?,?,?,?,?)",
            rusqlite::params![
                ident,
                source,
                entry.get("kind").and_then(Value::as_str).unwrap_or(""),
                summary,
                point,
                entry.get("emotional_intensity").and_then(Value::as_i64).unwrap_or(50),
                recorded,
                entry.get("physical_intensity").and_then(Value::as_i64).unwrap_or(0),
                entry.get("remember_by_choice").and_then(Value::as_bool).unwrap_or(false),
            ],
        )?;
        let mut rows: Vec<(String, String, String)> = Vec::new();
        if let Some(cues) = entry.get("cues").and_then(Value::as_array) {
            for cue in cues {
                if let Some(cue) = cue.as_str() {
                    let cue = casefold(cue.trim());
                    if !cue.is_empty() {
                        let words: Vec<&str> = CUE_WORD_RE.find_iter(&cue).map(|m| m.as_str()).collect();
                        let mut anchor = words.first().map_or("", |w| *w).to_string();
                        for w in &words {
                            if w.len() > anchor.len() {
                                anchor = w.to_string();
                            }
                        }
                        if words.is_empty() {
                            anchor = cue.chars().next().map(|c| c.to_string()).unwrap_or_default();
                        }
                        rows.push((ident.to_string(), cue, anchor));
                    }
                }
            }
        }
        {
            let mut stmt = db.prepare("INSERT OR IGNORE INTO memory_cues VALUES(?,?,?)")?;
            for row in &rows {
                stmt.execute(rusqlite::params![row.0, row.1, row.2])?;
            }
        }
        let cue_strings: Vec<String> = rows.iter().map(|r| r.1.clone()).collect();
        index_memory_terms(db, ident, summary, &point, &cue_strings)?;
        Ok(())
    }

    /// Create or migrate the recall schema, indexing any stored memories.
    pub fn ensure_schema(db: &Connection) -> Result<()> {
        let exists: bool = db.query_row(
            "SELECT 1 FROM sqlite_master WHERE name='recall_cards'",
            [],
            |r| r.get::<_, i64>(0),
        ).optional()?.is_some();
        if exists {
            let mut stmt = db.prepare("PRAGMA table_info(recall_cards)")?;
            let columns: HashSet<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<std::result::Result<_, _>>()?;
            for name in ["physical_intensity", "remember_by_choice"] {
                if !columns.contains(name) {
                    db.execute(
                        &format!("ALTER TABLE recall_cards ADD COLUMN {name} INTEGER NOT NULL DEFAULT 0"),
                        [],
                    )?;
                    db.execute("DELETE FROM authored_recall_version", [])?;
                }
            }
            ensure_memory_terms(db)?;
            return Ok(());
        }
        db.execute(
            "CREATE TABLE recall_cards(id TEXT PRIMARY KEY, source TEXT, kind TEXT,
             summary TEXT, point TEXT, emotional_intensity INTEGER, recorded REAL,
             physical_intensity INTEGER DEFAULT 0, remember_by_choice INTEGER DEFAULT 0)",
            [],
        )?;
        db.execute(
            "CREATE TABLE memory_cues(memory_id TEXT, cue TEXT, anchor TEXT,
             PRIMARY KEY(memory_id,cue))",
            [],
        )?;
        db.execute("CREATE INDEX cue_anchors ON memory_cues(anchor,cue)", [])?;
        db.execute("CREATE INDEX cue_matches ON memory_cues(cue,memory_id)", [])?;
        db.execute("CREATE TABLE authored_recall_version(id INTEGER PRIMARY KEY, stamp TEXT)", [])?;
        db.execute(
            "CREATE TABLE notebook(event_id TEXT PRIMARY KEY, at TEXT, note TEXT, searchable TEXT)",
            [],
        )?;
        ensure_memory_terms(db)?;
        let has_events: bool = db.query_row(
            "SELECT 1 FROM sqlite_master WHERE name='events'",
            [],
            |r| r.get::<_, i64>(0),
        ).optional()?.is_some();
        let timestamp = "CASE WHEN typeof(m.created_at) IN ('integer','real') THEN m.created_at ELSE unixepoch(m.created_at) END";
        let query = if has_events {
            format!(
                "SELECT m.*,coalesce(e.due,{timestamp}) AS recorded, \
                 coalesce(json_extract(e.request,'$.emotional_intensity'),json_extract(e.request,'$.tick.psychosomatic_snapshot.affective_state.emotional_intensity')) AS intensity \
                 FROM memories m LEFT JOIN events e ON e.id=m.event_id"
            )
        } else {
            format!("SELECT m.*,{timestamp} AS recorded,NULL AS intensity FROM memories m")
        };
        let mut stmt = db.prepare(&query)?;
        let col_names: Vec<String> = stmt.column_names().iter().map(|s| s.to_string()).collect();
        let rows = stmt.query_map([], |r| {
            let mut map = Map::new();
            for (i, name) in col_names.iter().enumerate() {
                map.insert(name.clone(), sql_to_json(r.get::<_, SqlValue>(i)?));
            }
            Ok(map)
        })?;
        let mut entries = Vec::new();
        for row in rows {
            let mut map = row?;
            let recorded = map.get("recorded").and_then(Value::as_f64);
            let intensity = map.get("intensity").and_then(Value::as_f64);
            let cues_json = map.get("cues").cloned().unwrap_or(json!("[]"));
            let cues: Vec<String> = serde_json::from_value(cues_json)?;
            map.insert(
                "emotional_intensity".to_string(),
                json!(intensity.map(|v| v as i64).unwrap_or(50)),
            );
            map.insert("cues".to_string(), json!(cues));
            entries.push((Value::Object(map), recorded));
        }
        for (entry, recorded) in entries {
            index_entry(db, &entry, "stored", recorded)?;
        }
        Ok(())
    }

    /// Sync authored (yaml) memories into the recall store when the stamp changes.
    pub fn sync_authored(db: &Connection, memories: &Value, stamp: &str) -> Result<()> {
        let prior: Option<String> = db
            .query_row("SELECT stamp FROM authored_recall_version WHERE id=1", [], |r| r.get(0))
            .optional()?;
        if prior.as_deref() == Some(stamp) {
            return Ok(());
        }
        db.execute(
            "DELETE FROM memory_cues WHERE memory_id IN (SELECT id FROM recall_cards WHERE source='yaml')",
            [],
        )?;
        db.execute(
            "DELETE FROM memory_terms WHERE memory_id IN (SELECT id FROM recall_cards WHERE source='yaml')",
            [],
        )?;
        db.execute("DELETE FROM recall_cards WHERE source='yaml'", [])?;
        let has_memories: bool = db.query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='memories'",
            [],
            |r| r.get::<_, i64>(0),
        ).optional()?.is_some();
        let stored: HashSet<String> = if has_memories {
            let mut stmt = db.prepare("SELECT id FROM memories")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        } else {
            HashSet::new()
        };
        for kind in ["detailed", "footnote", "dream"] {
            if let Some(entries) = memories.get(kind).and_then(Value::as_array) {
                for entry in entries {
                    let id_ok = entry.get("id").and_then(Value::as_str).is_some();
                    let summary_ok = entry.get("summary").and_then(Value::as_str).is_some();
                    if id_ok && summary_ok {
                        let id = entry.get("id").and_then(Value::as_str).unwrap_or("");
                        if !stored.contains(id) {
                            let recorded = entry.get("at").and_then(Value::as_str).and_then(iso_to_unix);
                            let mut full = entry.clone();
                            let obj = full.as_object_mut().expect("entry is object");
                            obj.insert("kind".to_string(), json!(kind));
                            if let Some(cues) = entry.get("cues") {
                                obj.insert("cues".to_string(), cues.clone());
                            } else {
                                obj.insert("cues".to_string(), json!([]));
                            }
                            index_entry(db, &full, "yaml", recorded)?;
                        }
                    }
                }
            }
        }
        db.execute("INSERT OR REPLACE INTO authored_recall_version VALUES(1,?)", [stamp])?;
        Ok(())
    }

    /// Rank recall cards against a haystack, explicit cues, and sensory cues.
    pub fn ranked(
        db: &Connection,
        haystack: &str,
        explicit: &BTreeSet<String>,
        at: Option<&str>,
        limit: usize,
        sensory_cues: &[String],
    ) -> Result<Vec<Value>> {
        if haystack.is_empty() && explicit.is_empty() && sensory_cues.is_empty() {
            return Ok(vec![]);
        }
        let mut text = casefold(haystack);
        for cue in explicit {
            text.push(' ');
            text.push_str(cue);
        }
        let terms = content_terms(&text);
        let anchors: BTreeSet<String> = ANCHOR_RE.find_iter(haystack).map(|m| m.as_str().to_string()).collect();
        let now = at.and_then(iso_to_unix).unwrap_or_else(now_unix);
        let terms_json = serde_json::to_string(&terms)?;
        let anchors_json = serde_json::to_string(&anchors)?;
        let explicit_json = serde_json::to_string(explicit)?;
        let sensory_terms = content_terms(&sensory_cues.join(" "));
        let sensory_json = serde_json::to_string(&sensory_terms)?;
        let params: &[(&str, &dyn ToSql)] = &[
            (":now", &now),
            (":terms", &terms_json),
            (":anchors", &anchors_json),
            (":explicit", &explicit_json),
            (":sensory_terms", &sensory_json),
        ];
        let mut stmt = db.prepare(
            "WITH overlap AS (
                SELECT memory_id, count(*) AS shared FROM memory_terms
                WHERE term IN (SELECT value FROM json_each(:terms))
                GROUP BY memory_id
            ), candidates AS (
                SELECT memory_id FROM overlap WHERE shared >= 2
                UNION SELECT memory_id FROM memory_cues
                    WHERE anchor IN (SELECT value FROM json_each(:anchors))
                UNION SELECT memory_id FROM memory_cues
                    WHERE cue IN (SELECT value FROM json_each(:explicit))
                UNION SELECT memory_id FROM memory_terms
                    WHERE term IN (SELECT value FROM json_each(:sensory_terms))
            )
            SELECT c.*, max(emotional_intensity,physical_intensity,85*remember_by_choice) AS strength,
                   max(0,(:now - recorded)/86400.0) AS days, coalesce(o.shared, 0) AS overlap,
                   (SELECT json_group_array(cue) FROM memory_cues WHERE memory_id=c.id) AS cues
            FROM candidates JOIN recall_cards c ON c.id=candidates.memory_id
            LEFT JOIN overlap o ON o.memory_id=c.id
            ORDER BY strength DESC, recorded DESC, c.rowid DESC",
        )?;
        #[allow(clippy::type_complexity)]
        type RowTuple = (String, String, String, String, i64, Option<f64>, i64, i64, f64, Option<f64>, i64, String);
        let rows = stmt.query_map(params, |r| {
            Ok((
                r.get::<_, String>("id")?,
                r.get::<_, String>("kind")?,
                r.get::<_, String>("summary")?,
                r.get::<_, String>("point")?,
                r.get::<_, i64>("emotional_intensity")?,
                r.get::<_, Option<f64>>("recorded")?,
                r.get::<_, i64>("physical_intensity")?,
                r.get::<_, i64>("remember_by_choice")?,
                r.get::<_, f64>("strength")?,
                r.get::<_, Option<f64>>("days")?,
                r.get::<_, i64>("overlap")?,
                r.get::<_, String>("cues")?,
            ))
        })?;
        let mut matches: Vec<((bool, i64), RowTuple, bool)> = Vec::new();
        for row in rows {
            let (id, kind, summary, point, emo, recorded, phys, rbc, strength, days, overlap, cues_json) = row?;
            let cues: Vec<String> = serde_json::from_str(&cues_json)?;
            let requested = cues.iter().any(|c| explicit.contains(c));
            let sensed = sensory_cues.iter().any(|c| cue_occurs(c, &casefold(&summary)));
            let exact = requested || sensed || cues.iter().any(|c| cue_occurs(c, haystack));
            if exact || overlap >= 2 {
                matches.push(((requested || sensed, overlap + i64::from(exact)), (id, kind, summary, point, emo, recorded, phys, rbc, strength, days, overlap, cues_json), exact));
            }
        }
        matches.sort_by(|a, b| b.0.cmp(&a.0));
        let mut result = Vec::new();
        for (_, row, exact) in matches.into_iter().take(limit) {
            let (id, kind, summary, point, emo, recorded, phys, rbc, strength, days, _overlap, _cues) = row;
            let brief = !exact || (days.map_or(true, |d| d >= RECENT_MEMORY_DAYS as f64) && strength < 80.0);
            let mut obj = Map::new();
            obj.insert("id".to_string(), json!(id));
            obj.insert("kind".to_string(), json!(kind));
            obj.insert("summary".to_string(), json!(if brief { point.clone() } else { summary }));
            obj.insert("emotional_intensity".to_string(), json!(emo));
            obj.insert("physical_intensity".to_string(), json!(phys));
            obj.insert("remember_by_choice".to_string(), json!(rbc != 0));
            obj.insert("strength".to_string(), json!(strength));
            obj.insert("at".to_string(), recorded.map_or(Value::Null, |ts| json!(unix_to_iso(ts))));
            if brief {
                obj.insert("detail".to_string(), json!("key_point"));
            }
            result.push(Value::Object(obj));
        }
        Ok(result)
    }

    /// Summary of a `compress_old_memories` run.
    #[derive(Debug, Clone, serde::Serialize)]
    pub struct CompressReport {
        pub candidates: usize,
        pub compressed: usize,
        pub bytes_saved: usize,
        pub note: String,
    }

    /// Gist stored memories older than the recent window, archiving the full
    /// text (stored zlib-compressed in `memory_archive`; see crate docs).
    /// C1: compress with zlib at level 9, matching Python byte-format.
    pub fn zlib_compress(data: &[u8]) -> Vec<u8> {
        use flate2::{write::ZlibEncoder, Compression};
        use std::io::Write;
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::best());
        enc.write_all(data).expect("zlib write to Vec cannot fail");
        enc.finish().expect("zlib finish")
    }

    /// C1: decompress a memory_archive blob; accepts raw zlib (Python and
    /// current Rust) and legacy RAW1-framed plain bytes from earlier Rust.
    pub fn zlib_decompress(blob: &[u8]) -> Result<Vec<u8>> {
        use flate2::read::ZlibDecoder;
        use std::io::Read;
        if blob.starts_with(b"RAW1") {
            return Ok(blob[4..].to_vec());
        }
        let mut out = Vec::new();
        ZlibDecoder::new(blob)
            .read_to_end(&mut out)
            .map_err(|e| invalid(format!("archive blob is neither zlib nor RAW1: {e}")))?;
        Ok(out)
    }

    pub fn compress_old_memories(db: &Connection, at: Option<&str>, days: i64) -> Result<CompressReport> {
        db.execute(
            "CREATE TABLE IF NOT EXISTS memory_archive (
                memory_id TEXT PRIMARY KEY, compressed BLOB NOT NULL)",
            [],
        )?;
        let now = at.and_then(iso_to_unix).unwrap_or_else(now_unix);
        let cutoff = now - days as f64 * 86400.0;
        let mut stmt = db.prepare(
            "SELECT id, summary, recorded, emotional_intensity, physical_intensity,
                    remember_by_choice FROM recall_cards
             WHERE recorded IS NOT NULL AND recorded < ?",
        )?;
        let rows = stmt.query_map([cutoff], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?;
        let mut all = Vec::new();
        for row in rows {
            all.push(row?);
        }
        let candidates = all.len();
        let mut compressed = 0usize;
        let mut bytes_saved = 0usize;
        let has_memories: bool = db.query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='memories'",
            [],
            |r| r.get::<_, i64>(0),
        ).optional()?.is_some();
        for (id, summary, emo, phys, rbc) in all {
            let strength = emo.max(phys).max(85 * rbc);
            if strength >= 80 {
                continue;
            }
            let point = key_point(&summary, 160);
            if point == summary {
                continue;
            }
            // C1: raw zlib stream at level 9, matching Python's
            // zlib.compress(summary.encode("utf-8"), level=9).
            db.execute(
                "INSERT OR REPLACE INTO memory_archive VALUES (?, ?)",
                rusqlite::params![id, zlib_compress(summary.as_bytes())],
            )?;
            db.execute("UPDATE recall_cards SET summary=?, point=? WHERE id=?", rusqlite::params![point, point, id])?;
            if has_memories {
                db.execute("UPDATE memories SET summary=? WHERE id=?", rusqlite::params![point, id])?;
            }
            bytes_saved += summary.len().saturating_sub(point.len());
            compressed += 1;
        }
        Ok(CompressReport {
            candidates,
            compressed,
            bytes_saved,
            note: "Full text stays retrievable from memory_archive; run VACUUM after a backup to reclaim file space".to_string(),
        })
    }

    /// Notebook write/read helper.
    pub fn use_notebook(db: &Connection, command: &Value, event_id: &str, at: &str) -> Result<Option<Value>> {
        let keys: BTreeSet<&str> = command
            .as_object()
            .map(|m| m.keys().map(String::as_str).collect())
            .ok_or_else(|| invalid("notebook requires either write (note text) or read (search text)"))?;
        let write_only: BTreeSet<&str> = ["write"].into_iter().collect();
        let read_only: BTreeSet<&str> = ["read"].into_iter().collect();
        if keys == write_only {
            let note = command.get("write").and_then(Value::as_str).unwrap_or("");
            if note.trim().is_empty() || note.chars().count() > 4000 {
                return Err(invalid("Notebook entry must contain 1–4000 characters"));
            }
            db.execute(
                "INSERT INTO notebook VALUES(?,?,?,?)",
                rusqlite::params![event_id, at, note, casefold(note)],
            )?;
            return Ok(None);
        }
        if keys == read_only {
            let query = command.get("read").and_then(Value::as_str).unwrap_or("");
            if query.chars().count() > 200 {
                return Err(invalid("Notebook search must be text of at most 200 characters"));
            }
            let mut stmt = db.prepare(
                "SELECT event_id,at,note FROM notebook WHERE instr(searchable,?)>0
                 ORDER BY at DESC,rowid DESC LIMIT 5",
            )?;
            let rows = stmt.query_map([casefold(query.trim())], |r| {
                Ok(json!({
                    "event_id": r.get::<_, String>(0)?,
                    "at": r.get::<_, String>(1)?,
                    "note": r.get::<_, String>(2)?,
                }))
            })?;
            let mut entries = Vec::new();
            for row in rows {
                entries.push(row?);
            }
            return Ok(Some(json!({"query": query, "entries": entries})));
        }
        Err(invalid("notebook requires either write (note text) or read (search text)"))
    }
}

/// Port of `golem_loop_modules/learning.py`: learned observations, contextual
/// expectations, and episode recall.
pub mod learning {
    use super::recall;
    use super::*;
    use rusqlite::Connection;

    pub const RECENT_LIMIT: usize = 12;

    lazy_static! {
        static ref OBS_STOPWORDS: HashSet<&'static str> = [
            "about", "after", "again", "before", "being", "between", "both", "Could", "could",
            "every", "first", "from", "have", "into", "just", "like", "made", "make", "more",
            "most", "Never", "never", "only", "other", "over", "same", "some", "still", "such",
            "than", "that", "their", "them", "then", "there", "these", "they", "this", "those",
            "through", "under", "very", "what", "when", "where", "which", "while", "with", "would",
        ]
        .into_iter()
        .collect();
        static ref OBS_WORD_RE: Regex = Regex::new(r"[a-z0-9']+").expect("valid regex");
        static ref TOPIC_DASH_RE: Regex = Regex::new(r"[-_]+").expect("valid regex");
    }

    fn word_boundary_match(needle: &str, haystack: &str) -> bool {
        recall::cue_occurs(needle, haystack)
    }

    /// Surface matching learned topics, not the entire expectation map.
    pub fn relevant_expectations(expectations: &Value, event: &Value, recent: &Value, limit: usize) -> Value {
        let mut topics: Vec<String> = Vec::new();
        let mut candidates: Vec<Option<String>> =
            vec![event.get("topic").and_then(Value::as_str).map(str::to_string)];
        if let Some(recent_items) = recent.as_array() {
            for item in recent_items.iter().rev() {
                candidates.push(item.get("topic").and_then(Value::as_str).map(str::to_string));
            }
        }
        for candidate in candidates {
            if let Some(c) = candidate {
                let key = casefold(c.trim());
                if !key.is_empty() && !topics.contains(&key) && expectations.get(&key).is_some() {
                    topics.push(key);
                }
            }
            if topics.len() >= limit {
                break;
            }
        }
        if topics.len() < limit {
            let haystack_parts = [
                projection::message_text(event),
                event.get("context").and_then(Value::as_str).unwrap_or("").to_string(),
            ];
            let haystack = casefold(&haystack_parts.join(" "));
            if !haystack.is_empty() {
                if let Some(exp_map) = expectations.as_object() {
                    for key in exp_map.keys() {
                        if !topics.contains(key) && word_boundary_match(key, &haystack) {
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
            if let Some(v) = expectations.get(&key) {
                out.insert(key, v.clone());
            }
        }
        Value::Object(out)
    }

    pub fn topic_key(topic: &str) -> Result<String> {
        if topic.trim().is_empty() {
            return Err(invalid("A learning topic must be nonempty text"));
        }
        Ok(casefold(topic.trim()))
    }

    /// Observations recorded for an exact topic, oldest first.
    pub fn learned_observations(db: &Connection, topic: &str, limit: i64) -> Result<Vec<Value>> {
        let key = topic_key(topic)?;
        let mut stmt = db.prepare(
            "SELECT events.id, observations.data FROM observations
             JOIN events ON events.id = observations.event_id
             WHERE observations.topic = ? ORDER BY events.due DESC, events.rowid DESC LIMIT ?",
        )?;
        let rows = stmt.query_map(rusqlite::params![key, limit], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (event_id, data) = row?;
            let mut value: Value = serde_json::from_str(&data)?;
            if let Some(obj) = value.as_object_mut() {
                obj.insert("event_id".to_string(), json!(event_id));
            }
            out.push(value);
        }
        out.reverse();
        Ok(out)
    }

    /// Exact-topic observations when `event.topic` is set, otherwise
    /// utterance-relevant observations.
    pub fn relevant_learned_observations(db: &Connection, event: &Value, limit: usize) -> Result<Vec<Value>> {
        if event.get("topic").is_some() {
            return learned_observations(db, event.get("topic").and_then(Value::as_str).unwrap_or(""), limit as i64);
        }
        let haystack_parts = [
            projection::message_text(event),
            event.get("context").and_then(Value::as_str).unwrap_or("").to_string(),
        ];
        let haystack = casefold(&haystack_parts.join(" "));
        if haystack.is_empty() {
            return Ok(vec![]);
        }
        let haystack_words: HashSet<String> = OBS_WORD_RE
            .find_iter(&haystack)
            .map(|m| m.as_str().to_string())
            .filter(|w| w.chars().count() >= 4 && !OBS_STOPWORDS.contains(w.as_str()))
            .collect();
        if haystack_words.is_empty() {
            return Ok(vec![]);
        }
        let mut topic_scores: Map<String, Value> = Map::new();
        let mut stmt = db.prepare("SELECT DISTINCT topic FROM observations")?;
        let topics = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for obs_topic in topics {
            if obs_topic.is_empty() {
                continue;
            }
            let normalized = TOPIC_DASH_RE.replace_all(&obs_topic, " ").trim().to_string();
            let score: i64 = if normalized.chars().count() >= 4 && word_boundary_match(&normalized, &haystack) {
                100
            } else {
                let topic_words: HashSet<String> = OBS_WORD_RE
                    .find_iter(&normalized)
                    .map(|m| m.as_str().to_string())
                    .filter(|w| w.chars().count() >= 4 && !OBS_STOPWORDS.contains(w.as_str()))
                    .collect();
                if topic_words.is_empty() {
                    continue;
                }
                let overlap = topic_words.iter().filter(|w| haystack_words.contains(*w)).count() as i64;
                let required = if topic_words.len() == 1 { 1 } else { 2 };
                if overlap < required {
                    continue;
                }
                overlap * 10 + 10 * overlap / topic_words.len() as i64
            };
            topic_scores.insert(obs_topic, json!(score));
        }
        if topic_scores.is_empty() {
            return Ok(vec![]);
        }
        let scores_json = serde_json::to_string(&Value::Object(topic_scores))?;
        let mut stmt = db.prepare(
            "SELECT id, data FROM (
               SELECT events.id, observations.data, events.due, events.rowid AS sequence
               FROM json_each(?) AS scores
               JOIN observations ON observations.topic = scores.key
               JOIN events ON events.id = observations.event_id
               ORDER BY scores.value DESC, events.due DESC, events.rowid DESC LIMIT ?
           ) ORDER BY due, sequence",
        )?;
        let rows = stmt.query_map(rusqlite::params![scores_json, limit as i64], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (event_id, data) = row?;
            let mut value: Value = serde_json::from_str(&data)?;
            if let Some(obj) = value.as_object_mut() {
                obj.insert("event_id".to_string(), json!(event_id));
            }
            out.push(value);
        }
        Ok(out)
    }

    /// Validate a benefit/cost score pair.
    pub fn scores(value: &Value) -> Result<Map<String, Value>> {
        let benefit = value.get("benefit").and_then(Value::as_i64);
        let cost = value.get("cost").and_then(Value::as_i64);
        match (benefit, cost) {
            (Some(b), Some(c)) if (0..=100).contains(&b) && (0..=100).contains(&c) => {
                let mut m = Map::new();
                m.insert("benefit".to_string(), json!(b));
                m.insert("cost".to_string(), json!(c));
                Ok(m)
            }
            _ => Err(invalid("Benefit and cost must each be integer scores from 0 to 100")),
        }
    }

    /// Blend a prior expectation with an observed one (75/25).
    pub fn next_expectation(prior: Option<&Value>, observed: &Value) -> Value {
        let observed = observed.as_object().cloned().unwrap_or_default();
        match prior.and_then(Value::as_object) {
            None => Value::Object(observed),
            Some(prior) => {
                let mut out = Map::new();
                for (key, value) in &observed {
                    let v = value.as_f64().unwrap_or(0.0);
                    let p = prior.get(key).and_then(Value::as_f64).unwrap_or(0.0);
                    out.insert(key.clone(), json!(round2(0.75 * p + 0.25 * v)));
                }
                Value::Object(out)
            }
        }
    }

    /// Relational, situational and contextual cues; no static relationship assumptions.
    pub fn expectation_dimensions(event: &Value, experience: Option<&Value>) -> Result<Value> {
        let experience = experience.unwrap_or(&Value::Null);
        let supplied = experience
            .get("expectation_context")
            .unwrap_or_else(|| event.get("expectation_context").unwrap_or(&Value::Null));
        if !supplied.is_object() && !supplied.is_null() {
            return Err(invalid("expectation_context must be a mapping"));
        }
        let mut result = Map::new();
        for dimension in ["relationship", "situation", "context"] {
            match supplied.get(dimension) {
                Some(Value::String(s)) => {
                    let v: String = casefold(s.trim()).chars().take(120).collect();
                    if !v.is_empty() {
                        result.insert(dimension.to_string(), json!(v));
                    }
                }
                Some(v @ (Value::Number(_) | Value::Bool(_))) => {
                    let s: String = casefold(v.to_string().trim()).chars().take(120).collect();
                    result.insert(dimension.to_string(), json!(s));
                }
                Some(Value::Object(map)) => {
                    let mut inner = Map::new();
                    let mut pairs: Vec<(&String, &Value)> = map.iter().collect();
                    pairs.sort_by(|a, b| a.0.cmp(b.0));
                    for (k, v) in pairs {
                        let key: String = k.chars().take(60).collect();
                        match v {
                            Value::String(s) => {
                                let val: String = casefold(s.trim()).chars().take(120).collect();
                                inner.insert(key, json!(val));
                            }
                            v @ (Value::Number(_) | Value::Bool(_)) => {
                                let val: String = casefold(v.to_string().trim()).chars().take(120).collect();
                                inner.insert(key, json!(val));
                            }
                            _ => {}
                        }
                    }
                    if !inner.is_empty() {
                        result.insert(dimension.to_string(), Value::Object(inner));
                    }
                }
                Some(Value::Null) | None => {}
                Some(_) => {
                    return Err(invalid(format!(
                        "expectation_context.{dimension} must be a scalar or mapping"
                    )))
                }
            }
        }
        Ok(Value::Object(result))
    }

    /// Rank matching situational evidence without treating past relationship
    /// states as current.
    pub fn expectation_matches(entry: &Value, dimensions: &Value) -> f64 {
        let old = entry.get("dimensions").and_then(Value::as_object);
        let new = dimensions.as_object();
        let (Some(old), Some(new)) = (old, new) else {
            return 0.0;
        };
        if old.is_empty() || new.is_empty() {
            return 0.0;
        }
        let mut score = 0.0;
        for (dimension, weight) in [("relationship", 4.0), ("situation", 3.0), ("context", 2.0)] {
            let (Some(prior), Some(current)) = (old.get(dimension), new.get(dimension)) else {
                continue;
            };
            match (prior, current) {
                (Value::Object(p), Value::Object(c)) => {
                    let overlap: Vec<&String> = p.keys().filter(|k| c.contains_key(*k)).collect();
                    if !overlap.is_empty() {
                        let matches = overlap.iter().filter(|k| p.get(k.as_str()) == c.get(k.as_str())).count();
                        score += weight * matches as f64 / overlap.len() as f64;
                    }
                }
                _ => {
                    if prior == current {
                        score += weight;
                    }
                }
            }
        }
        score
    }

    /// Return matching observed evidence, falling back to legacy topic estimates.
    pub fn contextual_forecast(config: &Value, topic: &str, dimensions: &Value) -> Option<Value> {
        let records = config
            .get("contextual_expectations")
            .and_then(|c| c.get(topic))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut ranked: Vec<&Value> = records.iter().filter(|e| e.is_object()).collect();
        ranked.sort_by(|a, b| {
            expectation_matches(b, dimensions).total_cmp(&expectation_matches(a, dimensions))
        });
        if let Some(first) = ranked.first() {
            if expectation_matches(first, dimensions) > 0.0 {
                return first.get("predicted").cloned();
            }
        }
        config.get("expectations").and_then(|e| e.get(topic)).cloned()
    }

    /// Bounded evidence per topic, retaining the relationship state at
    /// observation time.
    pub fn record_contextual_expectation(
        config: &mut Value,
        topic: &str,
        dimensions: &Value,
        observed: &Value,
        at: &str,
    ) -> Option<Value> {
        if dimensions.as_object().map_or(true, |m| m.is_empty()) {
            return None;
        }
        let all_records = entry_mut(config, "contextual_expectations");
        let records = entry_mut(all_records, topic);
        if !records.is_array() {
            *records = Value::Array(vec![]);
        }
        let records_arr = records.as_array_mut().expect("array");
        for entry in records_arr.iter_mut() {
            if entry.get("dimensions") == Some(dimensions) {
                let predicted = next_expectation(entry.get("predicted"), observed);
                let count = entry.get("observations").and_then(Value::as_i64).unwrap_or(0) + 1;
                let obj = entry.as_object_mut().expect("entry object");
                obj.insert("predicted".to_string(), predicted.clone());
                obj.insert("observations".to_string(), json!(count));
                obj.insert("last_observed_at".to_string(), json!(at));
                return Some(predicted);
            }
        }
        let mut entry = Map::new();
        entry.insert("dimensions".to_string(), dimensions.clone());
        entry.insert("predicted".to_string(), observed.clone());
        entry.insert("observations".to_string(), json!(1));
        entry.insert("last_observed_at".to_string(), json!(at));
        records_arr.push(Value::Object(entry));
        if records_arr.len() > 24 {
            records_arr.sort_by(|a, b| {
                let la = a.get("last_observed_at").and_then(Value::as_str).unwrap_or("");
                let lb = b.get("last_observed_at").and_then(Value::as_str).unwrap_or("");
                la.cmp(lb)
            });
            let keep = 24;
            records_arr.drain(..records_arr.len() - keep);
        }
        Some(observed.clone())
    }

    /// Replay recorded outcome scores, retaining each topic's original
    /// starting forecast and contextual dimensions.
    pub fn recalculate_expectations(db: &Connection, config: &mut Value) -> Result<Value> {
        let mut rebuilt: Map<String, Value> = Map::new();
        let mut contextual_scratch = Value::Object(Map::new());
        let mut stmt = db.prepare(
            "SELECT json_extract(request, '$.assessment'), json_extract(request, '$.at') FROM events
             WHERE status = 'resolved' AND json_type(request, '$.assessment') = 'object'
             ORDER BY due, rowid",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?;
        let mut assessments = Vec::new();
        for row in rows {
            assessments.push(row?);
        }
        for (data, event_at) in assessments {
            let assessment: Value = serde_json::from_str(&data)?;
            let topic = assessment.get("topic").and_then(Value::as_str).unwrap_or("").to_string();
            let observed = scores(&assessment.get("observed").cloned().unwrap_or(Value::Null))?;
            let prior = rebuilt
                .get(&topic)
                .cloned()
                .unwrap_or_else(|| assessment.get("forecast").cloned().unwrap_or(Value::Object(observed.clone())));
            let next = next_expectation(Some(&prior), &Value::Object(observed.clone()));
            rebuilt.insert(topic.clone(), next);
            if let Some(dims) = assessment.get("dimensions") {
                if dims.is_object() && !dims.as_object().expect("object").is_empty() {
                    record_contextual_expectation(
                        &mut contextual_scratch,
                        &topic,
                        dims,
                        &Value::Object(observed.clone()),
                        event_at.as_deref().unwrap_or(""),
                    );
                }
            }
        }
        if !rebuilt.is_empty() {
            let estimates = entry_mut(config, "expectations");
            if !estimates.is_object() {
                *estimates = Value::Object(Map::new());
            }
            if let Some(est_map) = estimates.as_object_mut() {
                for (k, v) in rebuilt {
                    est_map.insert(k, v);
                }
            }
            if let Some(ctx) = contextual_scratch.get("contextual_expectations") {
                if !ctx.is_null() {
                    config
                        .as_object_mut()
                        .expect("config object")
                        .insert("contextual_expectations".to_string(), ctx.clone());
                }
            }
            let config_json = serde_json::to_string(config)?;
            db.execute("UPDATE runtime SET data=? WHERE id=1", [config_json])?;
            let pending: Option<(String, String, String)> = db
                .query_row("SELECT id, input, request FROM events WHERE status='pending'", [], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?;
            if let Some((id, input, request)) = pending {
                if !request.is_empty() {
                    let active_event: Value = serde_json::from_str(&input)?;
                    let mut active_request: Value = serde_json::from_str(&request)?;
                    let estimates = config.get("expectations").cloned().unwrap_or(Value::Object(Map::new()));
                    let recent = active_request.get("recent").cloned().unwrap_or(json!([]));
                    let relevant = relevant_expectations(&estimates, &active_event, &recent, RECENT_LIMIT);
                    active_request
                        .as_object_mut()
                        .expect("request object")
                        .insert("expectations".to_string(), relevant.clone());
                    let mut dimensions = expectation_dimensions(&active_event, None)?;
                    if let Some(relation) = active_request.get("relationship_state") {
                        let mut dims = dimensions.as_object().cloned().unwrap_or_default();
                        if let Some(values) = relation.get("values").and_then(Value::as_object) {
                            for (k, v) in values {
                                dims.insert(k.clone(), v.clone());
                            }
                        }
                        dims.insert(
                            "target".to_string(),
                            json!(projection::resolve_relationship_target(&active_event).unwrap_or_default()),
                        );
                        dims.insert("relationship".to_string(), Value::Object(dims.clone()));
                        dimensions = Value::Object(dims);
                    }
                    let mut situational = Map::new();
                    if let Some(exp_map) = relevant.as_object() {
                        for topic in exp_map.keys() {
                            situational.insert(
                                topic.clone(),
                                contextual_forecast(config, topic, &dimensions).unwrap_or(Value::Null),
                            );
                        }
                    }
                    if let Some(event_exp) = active_event.get("expectation") {
                        if let Some(t) = active_event.get("topic").and_then(Value::as_str) {
                            situational.insert(topic_key(t)?, event_exp.clone());
                        }
                    }
                    active_request.as_object_mut().expect("request object").insert(
                        "situational_expectations".to_string(),
                        Value::Object(situational),
                    );
                    let request_json = serde_json::to_string(&active_request)?;
                    db.execute("UPDATE events SET request=? WHERE id=?", rusqlite::params![request_json, id])?;
                }
            }
        }
        let mut out = Map::new();
        out.insert("expectations".to_string(), config.get("expectations").cloned().unwrap_or(Value::Object(Map::new())));
        out.insert(
            "contextual_expectations".to_string(),
            config.get("contextual_expectations").cloned().unwrap_or(Value::Object(Map::new())),
        );
        Ok(Value::Object(out))
    }

    /// Recall cue-matched durable memories stored in the SQLite memories table.
    pub fn recall_stored_memories(
        db: &Connection,
        event: &Value,
        stimulus: Option<&Value>,
        limit: usize,
        authored: Option<(&Value, &str)>,
        at: Option<&str>,
        sensory_cues: &[String],
    ) -> Result<Vec<Value>> {
        let null = Value::Null;
        let stim = stimulus.unwrap_or_else(|| event.get("stimulus").unwrap_or(&null));
        let stim = if stim.is_object() { stim } else { &null };
        let mut explicit_cues: BTreeSet<String> = BTreeSet::new();
        if let Some(cues) = stim.get("memory_cues").and_then(Value::as_array) {
            for c in cues {
                if let Some(c) = c.as_str() {
                    if !c.trim().is_empty() {
                        explicit_cues.insert(casefold(c.trim()));
                    }
                }
            }
        }
        for cue in sensory_cues {
            explicit_cues.insert(casefold(cue.trim()));
        }
        let conv = stim.get("conversation").unwrap_or(&null);
        let conv = if conv.is_object() { conv } else { &null };
        let haystack = projection::memory_cue_text(event, conv);
        if haystack.is_empty() && explicit_cues.is_empty() {
            return Ok(vec![]);
        }
        recall::ensure_schema(db)?;
        if let Some((authored_memories, stamp)) = authored {
            recall::sync_authored(db, authored_memories, stamp)?;
        }
        recall::ranked(db, &haystack, &explicit_cues, at.or(event.get("at").and_then(Value::as_str)), limit, sensory_cues)
    }

    pub fn episode_topic(event: &Value) -> String {
        event.get("topic").and_then(Value::as_str).map_or(String::new(), |t| casefold(t.trim()))
    }

    /// Nonempty text lines tying an episode's decision to the event.
    pub fn episode_details(event: &Value, decision: &Value) -> Vec<String> {
        let mut out = Vec::new();
        let message = projection::message_text(event);
        for line in [
            decision.get("outcome").and_then(Value::as_str),
            decision.get("action").and_then(Value::as_str),
            if message.is_empty() { None } else { Some(message.as_str()) },
            event.get("context").and_then(Value::as_str),
            decision.get("reply").and_then(Value::as_str),
        ] {
            if let Some(s) = line {
                if !s.trim().is_empty() {
                    out.push(s.to_string());
                }
            }
        }
        out
    }

    /// Index one episode's terms for later recall.
    pub fn index_episode(db: &Connection, event: &Value, decision: &Value, sensory_cues: &[String]) -> Result<()> {
        if event.get("kind").and_then(Value::as_str) == Some("idle") && sensory_cues.is_empty() {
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
        let event_id = event.get("id").and_then(Value::as_str).unwrap_or("");
        let mut stmt = db.prepare("INSERT OR IGNORE INTO episode_terms (term, event_id) VALUES (?, ?)")?;
        for term in &terms {
            stmt.execute(rusqlite::params![term, event_id])?;
        }
        Ok(())
    }

    /// Create `episode_terms` when missing and backfill from resolved events.
    pub fn ensure_episode_index(db: &Connection) -> Result<()> {
        let exists: bool = db.query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='episode_terms'",
            [],
            |r| r.get::<_, i64>(0),
        ).optional()?.is_some();
        if exists {
            return Ok(());
        }
        db.execute(
            "CREATE TABLE episode_terms (
                term TEXT NOT NULL, event_id TEXT NOT NULL, PRIMARY KEY (term, event_id)
            ) WITHOUT ROWID",
            [],
        )?;
        let mut stmt = db.prepare(
            "SELECT id, input, decision,
                    json_extract(request, '$.behavior_resolution.status') AS behavior_status,
                    json_extract(request, '$.sensory_memory_cues') AS sensory_cues FROM events
             WHERE status='resolved' AND (coalesce(json_extract(input, '$.kind'), 'incoming') != 'idle'
                 OR json_extract(request, '$.sensory_memory_cues') IS NOT NULL)",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut backfill = Vec::new();
        for row in rows {
            let (id, input, decision, behavior_status, sensory) = row?;
            let mut event: Value = serde_json::from_str(&input)?;
            if let Some(obj) = event.as_object_mut() {
                obj.insert("id".to_string(), json!(id));
            }
            let decision = if matches!(behavior_status.as_deref(), Some("blocked") | Some("unavailable")) {
                Value::Object(Map::new())
            } else {
                serde_json::from_str(&decision.unwrap_or_else(|| "{}".to_string()))?
            };
            let sensory_cues: Vec<String> = serde_json::from_str(&sensory.unwrap_or_else(|| "[]".to_string()))?;
            backfill.push((event, decision, sensory_cues));
        }
        for (event, decision, sensory_cues) in backfill {
            index_episode(db, &event, &decision, &sensory_cues)?;
        }
        Ok(())
    }

    /// Retrieve cue-matched episodes, retaining more context for recent ones.
    #[allow(clippy::too_many_arguments)]
    pub fn recall_past_episodes(
        db: &Connection,
        event: &Value,
        before_timestamp: f64,
        recent_after: Option<f64>,
        target: Option<&str>,
        limit: usize,
        scan_limit: usize,
        sensory_cues: &[String],
    ) -> Result<Vec<Value>> {
        let null = Value::Null;
        let stim = event.get("stimulus").unwrap_or(&null);
        let stim = if stim.is_object() { stim } else { &null };
        let conv = stim.get("conversation").unwrap_or(&null);
        let conv = if conv.is_object() { conv } else { &null };
        let topic = episode_topic(event);
        let mut query_parts: Vec<String> = vec![
            projection::message_text(event),
            event.get("context").and_then(Value::as_str).unwrap_or("").to_string(),
            topic.clone(),
            conv.get("open_topic").and_then(Value::as_str).unwrap_or("").to_string(),
        ];
        if let Some(cues) = stim.get("memory_cues").and_then(Value::as_array) {
            for c in cues {
                if let Some(c) = c.as_str() {
                    query_parts.push(c.to_string());
                }
            }
        }
        query_parts.extend(sensory_cues.iter().cloned());
        let terms = recall::content_terms(&query_parts.join(" "));
        if terms.is_empty() && topic.is_empty() && sensory_cues.is_empty() {
            return Ok(vec![]);
        }
        ensure_episode_index(db)?;
        let topic_term = if !topic.is_empty() { format!("topic:{topic}") } else { String::new() };
        let sensory_terms: BTreeSet<String> = sensory_cues.iter().map(|c| format!("sense:{c}")).collect();
        let mut single_terms: BTreeSet<String> = BTreeSet::new();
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
        let search_json = serde_json::to_string(&search)?;
        let sensory_all: BTreeSet<String> = sensory_terms.union(&single_terms).cloned().collect();
        let sensory_json = serde_json::to_string(&sensory_all)?;
        let minimum = if terms.len() >= 2 { 2i64 } else { 1i64 };
        let params: &[(&str, &dyn ToSql)] = &[
            (":topic", &topic_term),
            (":terms", &search_json),
            (":before", &before_timestamp),
            (":sensory_terms", &sensory_json),
            (":recent_after", &recent_after),
            (":minimum", &minimum),
            (":candidates", &(scan_limit as i64)),
        ];
        let mut stmt = db.prepare(
            "WITH matches AS (
               SELECT t.event_id, count(*) AS overlap, max(t.term = :topic) AS topic_match,
                      max(t.term IN (SELECT value FROM json_each(:sensory_terms))) AS sensory_match
               FROM episode_terms t
               WHERE t.term IN (SELECT value FROM json_each(:terms))
               GROUP BY t.event_id
           )
           SELECT e.id, e.due, e.input, e.decision, m.overlap, m.topic_match,
                  e.due > :recent_after AS within_recent_memory,
                  json_extract(e.request,'$.behavior_resolution.status') AS behavior_status,
                  json_extract(e.request,'$.sensory_memory_cues') AS sensory_cues,
                  coalesce(json_extract(e.request,'$.emotional_intensity'),
                           json_extract(e.request,'$.tick.psychosomatic_snapshot.affective_state.emotional_intensity'),
                           50) AS intensity,
                  coalesce(json_extract(e.request,'$.physical_intensity'),0) AS physical
           FROM matches m JOIN events e ON e.id=m.event_id
           WHERE e.status='resolved' AND e.due < :before
                 AND (m.topic_match OR m.sensory_match OR m.overlap >= :minimum)
           ORDER BY (m.overlap + 3 * m.topic_match) DESC,
                    within_recent_memory DESC, max(intensity, physical) DESC,
                    e.due DESC, e.rowid DESC LIMIT :candidates",
        )?;
        let rows = stmt.query_map(params, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, f64>(9)?,
                r.get::<_, f64>(10)?,
            ))
        })?;
        let mut scored: Vec<(i64, bool, bool, f64, f64, Value)> = Vec::new();
        for row in rows {
            let (id, due, input, decision, overlap, topic_match, within_recent, behavior_status, sensory_json, intensity, physical) = row?;
            let past_event: Value = serde_json::from_str(&input)?;
            let decision = if matches!(behavior_status.as_deref(), Some("blocked") | Some("unavailable")) {
                Value::Object(Map::new())
            } else {
                serde_json::from_str(&decision.unwrap_or_else(|| "{}".to_string()))?
            };
            let mut details = episode_details(&past_event, &decision);
            if details.is_empty() {
                if let Some(sensory) = &sensory_json {
                    let cues: Vec<String> = serde_json::from_str(sensory)?;
                    if !cues.is_empty() {
                        details.push(format!("Noticed {}.", cues.join(", ")));
                    }
                }
            }
            let mut sentences = Vec::new();
            for line in &details {
                sentences.extend(split_sentences(line));
            }
            if sentences.is_empty() {
                continue;
            }
            let best_sentence = sentences
                .iter()
                .max_by_key(|s| terms.intersection(&recall::content_terms(s)).count())
                .cloned()
                .unwrap_or_default();
            let mut point = recall::key_point(&best_sentence, 160);
            let outcome = decision.get("outcome").and_then(Value::as_str).unwrap_or("");
            if within_recent != 0 && !outcome.trim().is_empty() {
                let outcome_point = recall::key_point(outcome, 160);
                if outcome_point != point {
                    point = format!("{} {}", point, recall::key_point(outcome, 79));
                }
            }
            let past_target = projection::resolve_relationship_target(&past_event).unwrap_or_default();
            let strength = intensity.max(physical);
            let relevance = overlap + 3 * topic_match;
            let summary = if !past_target.is_empty() {
                format!("with {past_target}: {point}")
            } else {
                point
            };
            scored.push((
                relevance,
                target.map_or(false, |t| {
                    !t.is_empty() && !past_target.is_empty() && casefold(t) == casefold(&past_target)
                }),
                within_recent != 0,
                strength,
                due,
                json!({
                    "id": format!("episode:{id}"),
                    "kind": "episode",
                    "detail": "key_point",
                    "emotional_intensity": intensity,
                    "physical_intensity": physical,
                    "strength": strength,
                    "at": unix_to_iso(due),
                    "summary": summary,
                }),
            ));
        }
        // Stable descending sort on (relevance, same target, within recent,
        // strength, due), mirroring Python's tuple sort.
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(b.1.cmp(&a.1))
                .then(b.2.cmp(&a.2))
                .then(b.3.total_cmp(&a.3))
                .then(b.4.total_cmp(&a.4))
        });
        Ok(scored.into_iter().take(limit).map(|s| s.5).collect())
    }

    fn split_sentences(line: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut current = String::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            current.push(c);
            if matches!(c, '.' | '!' | '?') {
                while chars.peek().map_or(false, |c| c.is_whitespace()) {
                    chars.next();
                }
                let s = current.trim().to_string();
                if !s.is_empty() {
                    out.push(s);
                }
                current.clear();
            } else if c == '\n' {
                let s = current.trim().to_string();
                if !s.is_empty() {
                    out.push(s);
                }
                current.clear();
            }
        }
        let s = current.trim().to_string();
        if !s.is_empty() {
            out.push(s);
        }
        out
    }
}

/// Port of `golem_loop_modules/residue.py`: automatic decision residue stored
/// when a turn resolves.
pub mod residue {
    use super::*;
    use rusqlite::{params, Connection};

    /// Fresh enough to matter on the next few turns; older notes need a real match.
    pub const FRESH_SECONDS: f64 = 30.0 * 60.0;
    pub const FADE_SECONDS: f64 = 2.0 * 60.0 * 60.0;
    pub const DROP_SECONDS: f64 = 12.0 * 60.0 * 60.0;
    pub const RETAIN_SECONDS: f64 = 36.0 * 60.0 * 60.0;
    pub const KEEP_ROWS: i64 = 40;

    lazy_static! {
        static ref WORD_RE: Regex = Regex::new(r"[a-z0-9']{4,}").expect("valid regex");
    }

    /// Add the residue table when it is not already there.
    pub fn ensure_schema(db: &Connection) -> Result<()> {
        db.execute(
            "CREATE TABLE IF NOT EXISTS decision_residue (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                event_id TEXT NOT NULL,
                at TEXT NOT NULL,
                chosen TEXT NOT NULL,
                available_because TEXT NOT NULL,
                consequence TEXT NOT NULL,
                drives TEXT NOT NULL DEFAULT '',
                goals TEXT NOT NULL DEFAULT '[]',
                interlocutor TEXT NOT NULL DEFAULT '',
                topic TEXT NOT NULL DEFAULT ''
            )",
            [],
        )?;
        db.execute("CREATE INDEX IF NOT EXISTS decision_residue_at ON decision_residue(at)", [])?;
        db.execute(
            "CREATE TABLE IF NOT EXISTS rejection_log (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                event_id TEXT,
                at TEXT NOT NULL,
                gate TEXT NOT NULL,
                reason TEXT NOT NULL DEFAULT '',
                detail TEXT NOT NULL DEFAULT ''
            )",
            [],
        )?;
        db.execute("CREATE INDEX IF NOT EXISTS rejection_log_at ON rejection_log(at)", [])?;
        Ok(())
    }

    /// Record a gate rejection or annulled choice in a queryable log.
    pub fn record_rejection(db: &Connection, event_id: Option<&str>, gate: &str, reason: &str, detail: &str, at: &str) -> Result<()> {
        ensure_schema(db)?;
        db.execute(
            "INSERT INTO rejection_log (event_id, at, gate, reason, detail) VALUES (?, ?, ?, ?, ?)",
            params![event_id, at, gate, reason, detail],
        )?;
        Ok(())
    }

    /// Aggregate rejection log for host review.
    pub fn rejection_summary(db: &Connection, limit: i64) -> Result<Value> {
        ensure_schema(db)?;
        let mut stmt = db.prepare(
            "SELECT gate, reason, count(*) FROM rejection_log GROUP BY gate, reason ORDER BY count(*) DESC",
        )?;
        let by_gate: Vec<Value> = stmt
            .query_map([], |r| {
                Ok(json!({
                    "gate": r.get::<_, String>(0)?,
                    "reason": r.get::<_, String>(1)?,
                    "count": r.get::<_, i64>(2)?,
                }))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let mut rstmt = db.prepare(
            "SELECT event_id, at, gate, reason, detail FROM rejection_log ORDER BY id DESC LIMIT ?",
        )?;
        let recent: Vec<Value> = rstmt
            .query_map([limit.max(1)], |r| {
                Ok(json!({
                    "event_id": r.get::<_, Option<String>>(0)?,
                    "at": r.get::<_, String>(1)?,
                    "gate": r.get::<_, String>(2)?,
                    "reason": r.get::<_, String>(3)?,
                    "detail": r.get::<_, String>(4)?,
                }))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let total: i64 = db.query_row("SELECT count(*) FROM rejection_log", [], |r| r.get(0))?;
        Ok(json!({
            "total_rejections": total,
            "by_gate": by_gate,
            "recent": recent,
        }))
    }

    fn clip(text: &str, limit: usize) -> String {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.chars().count() <= limit {
            return text;
        }
        let truncated: String = text.chars().take(limit - 1).collect();
        format!("{}…", truncated.trim_end())
    }

    fn terms_of(text: &str) -> HashSet<String> {
        WORD_RE.find_iter(&casefold(text)).map(|m| m.as_str().to_string()).collect()
    }

    fn deferral_reason(decision: &Value) -> String {
        let deferral = decision.get("need_deferral");
        let items: Vec<&Value> = match deferral {
            Some(Value::Array(list)) => list.iter().collect(),
            Some(v) => vec![v],
            None => vec![],
        };
        let mut reasons = Vec::new();
        for item in items {
            if let Some(reason) = item.get("reason").and_then(Value::as_str) {
                if !reason.trim().is_empty() {
                    reasons.push(reason.trim().to_string());
                }
            }
        }
        reasons.join("; ")
    }

    /// Store what was chosen, why it was available, and the immediate consequence.
    pub fn record_decision(db: &Connection, request: &Value, decision: &Value, blocked: bool) -> Result<()> {
        ensure_schema(db)?;
        let null = Value::Null;
        let event = request.get("event").unwrap_or(&null);
        let snapshot = request
            .get("tick")
            .and_then(|t| t.get("psychosomatic_snapshot"))
            .ok_or_else(|| invalid("request.tick.psychosomatic_snapshot is required"))?;
        let body = snapshot.get("autonomic_state").unwrap_or(&null);
        let arbitration = snapshot.get("priority_arbitration").unwrap_or(&null);
        let mut pieces: Vec<String> = Vec::new();
        for key in ["action", "outcome", "reply"] {
            if let Some(s) = decision.get(key).and_then(Value::as_str) {
                if !s.trim().is_empty() {
                    pieces.push(s.trim().to_string());
                }
            }
        }
        let behavior = decision.get("behavior").unwrap_or(&null);
        if let Some(choice) = behavior.get("choice").and_then(Value::as_str) {
            if !choice.is_empty() {
                pieces.push(format!("behavior {choice}"));
            }
        }
        let reason = behavior.get("reason").and_then(Value::as_str).unwrap_or("");
        let deferral = deferral_reason(decision);
        if !deferral.is_empty() {
            pieces.push(format!("need deferred: {deferral}"));
        }
        let chosen_raw = clip(&pieces.join(" | "), 400);
        let chosen = if chosen_raw.is_empty() { "no outward action".to_string() } else { chosen_raw };
        let drive = arbitration.get("winning_drive").and_then(Value::as_str).unwrap_or("");
        let mut available = format!(
            "winning_drive={drive}; arbitration={}; regime={}; pressure_band={}",
            arbitration.get("arbitration_status").and_then(Value::as_str).unwrap_or(""),
            body.get("cognitive_regime").and_then(Value::as_str).unwrap_or(""),
            body.get("pressure_band").and_then(Value::as_str).unwrap_or("open"),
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
            let activity = decision.get("activity").unwrap_or(&null);
            if let Some(op) = activity.get("op").and_then(Value::as_str) {
                if !op.is_empty() {
                    let id = activity.get("id").and_then(Value::as_str).unwrap_or("");
                    parts.push(format!("activity {op} {id}").trim().to_string());
                }
            }
            if let Some(outcome) = decision.get("outcome").and_then(Value::as_str) {
                if !outcome.trim().is_empty() {
                    parts.push(outcome.trim().to_string());
                }
            } else if let Some(reply) = decision.get("reply").and_then(Value::as_str) {
                if !reply.trim().is_empty() {
                    parts.push("reply sent".to_string());
                }
            }
            if !deferral.is_empty() {
                parts.push("pressing need deferred".to_string());
            }
            let c = clip(&parts.join("; "), 400);
            if c.is_empty() { "no immediate outward consequence".to_string() } else { c }
        };
        let goals_obj = request.get("current_goals").unwrap_or(&null);
        let mut goals: Vec<String> = Vec::new();
        if let Some(map) = goals_obj.as_object() {
            for key in map.keys() {
                goals.push(key.clone());
            }
        }
        goals.truncate(8);
        let interlocutor = projection::resolve_relationship_target(event).unwrap_or_default();
        let topic = event.get("topic").and_then(Value::as_str).unwrap_or("").to_string();
        let at = request.get("at").and_then(Value::as_str).unwrap_or("").to_string();
        db.execute(
            "INSERT INTO decision_residue
             (event_id, at, chosen, available_because, consequence, drives, goals, interlocutor, topic)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            rusqlite::params![
                event.get("id").and_then(Value::as_str).unwrap_or(""),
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
        prune(db, &at)?;
        Ok(())
    }

    fn prune(db: &Connection, at: &str) -> Result<()> {
        if at.is_empty() {
            return Ok(());
        }
        let Some(moment) = parse_iso_utc(at) else {
            return Ok(());
        };
        let moment = moment - chrono::Duration::seconds(RETAIN_SECONDS as i64);
        // Match Python's plain isoformat(): +00:00 offset, microseconds when nonzero.
        let cutoff = if chrono::Timelike::nanosecond(&moment) == 0 {
            moment.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
        } else {
            moment.format("%Y-%m-%dT%H:%M:%S.%6f+00:00").to_string()
        };
        db.execute("DELETE FROM decision_residue WHERE at < ?", [&cutoff])?;
        db.execute(
            "DELETE FROM decision_residue WHERE id NOT IN (
               SELECT id FROM decision_residue ORDER BY id DESC LIMIT ?
           )",
            [KEEP_ROWS],
        )?;
        Ok(())
    }

    fn age_seconds(at: &str, row_at: &str) -> Option<f64> {
        let current = parse_iso_utc(at)?;
        let previous = parse_iso_utc(row_at)?;
        Some((current - previous).num_seconds() as f64)
    }

    /// The one recent residue that still bears on this event, or None.
    pub fn relevant_for_event(db: &Connection, event: &Value, goals: &Value, at: &str) -> Result<Option<Value>> {
        let exists: bool = db.query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='decision_residue'",
            [],
            |r| r.get::<_, i64>(0),
        ).optional()?.is_some();
        if !exists {
            return Ok(None);
        }
        // Quiet choices and reasons already appear in recent continuity, so an
        // inactive idle turn's residue stays in the ledger and out of the packet.
        let mut stmt = db.prepare(
            "SELECT r.event_id, r.at, r.chosen, r.available_because, r.consequence,
                    r.drives, r.goals, r.interlocutor, r.topic
             FROM decision_residue AS r LEFT JOIN events AS e ON e.id=r.event_id
             WHERE coalesce(json_extract(e.input, '$.kind'), '') != 'idle'
                OR (coalesce(json_extract(e.decision, '$.behavior.choice'), '') != 'inactive'
                    AND coalesce(json_extract(e.request, '$.behavior_resolution.status'), '') != 'inactive')
             ORDER BY r.id DESC LIMIT 8",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })?;
        let mut all = Vec::new();
        for row in rows {
            all.push(row?);
        }
        if all.is_empty() {
            return Ok(None);
        }
        let null = Value::Null;
        let event = if event.is_object() { event } else { &null };
        let goal_ids: Vec<&str> = goals
            .as_object()
            .map(|m| m.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let hay_parts = [
            projection::message_text(event),
            event.get("context").and_then(Value::as_str).unwrap_or("").to_string(),
            event.get("topic").and_then(Value::as_str).unwrap_or("").to_string(),
            event.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
            goal_ids.join(" "),
        ];
        let hay = terms_of(&hay_parts.join(" "));
        let target = projection::resolve_relationship_target(event).unwrap_or_default();
        let mut best: Option<((i64, f64), Value)> = None;
        for (event_id, row_at, chosen, available_because, consequence, drives, interlocutor, topic) in &all {
            let Some(age) = age_seconds(at, row_at).map(|a| a.max(0.0)) else {
                continue;
            };
            if age > RETAIN_SECONDS {
                continue;
            }
            let blob = format!("{chosen} {consequence} {topic} {available_because}");
            let overlap = terms_of(&blob).intersection(&hay).count();
            let mut score = 8.min(2 * overlap as i64);
            let same_person = !target.is_empty()
                && !interlocutor.is_empty()
                && casefold(target.trim()) == casefold(interlocutor.trim());
            if same_person && age <= FADE_SECONDS {
                score += 4;
            }
            let continuing =
                matches!(event.get("kind").and_then(Value::as_str), Some("idle") | Some("plan")) && age <= FRESH_SECONDS;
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
            let rank = (score, -age);
            if best.as_ref().map_or(true, |b| rank > b.0) {
                let mut surfaced = Map::new();
                surfaced.insert("event_id".to_string(), json!(event_id));
                surfaced.insert("at".to_string(), json!(row_at));
                surfaced.insert("chosen".to_string(), json!(chosen));
                surfaced.insert("available_because".to_string(), json!(available_because));
                surfaced.insert("consequence".to_string(), json!(consequence));
                surfaced.insert("seconds_ago".to_string(), json!(round2(age)));
                surfaced.insert("relevance".to_string(), json!(score));
                if !interlocutor.is_empty() {
                    surfaced.insert("interlocutor".to_string(), json!(interlocutor));
                }
                if !drives.is_empty() {
                    surfaced.insert("winning_drive".to_string(), json!(drives));
                }
                best = Some((rank, Value::Object(surfaced)));
            }
        }
        Ok(best.map(|b| b.1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn mem_db() -> Connection {
        let db = Connection::open_in_memory().expect("open db");
        db.execute(
            "CREATE TABLE memories(id TEXT PRIMARY KEY, event_id TEXT, cues TEXT, summary TEXT, created_at REAL)",
            [],
        )
        .expect("create memories");
        db
    }

    #[test]
    fn cue_keys_validates_and_casefolds() {
        let keys = golem_memory::cue_keys(&json!([" Alpha ", "BETA"])).expect("keys");
        assert_eq!(keys, BTreeSet::from(["alpha".to_string(), "beta".to_string()]));
        assert!(golem_memory::cue_keys(&json!("nope")).is_err());
        assert!(golem_memory::cue_keys(&json!(["ok", ""])).is_err());
        assert!(golem_memory::cue_keys(&json!(["  "])).is_err());
    }

    #[test]
    fn recall_memories_matches_cues_across_kinds() {
        let memories = json!({
            "detailed": [
                {"id": "d1", "summary": "first", "cues": ["rain"]},
                {"id": "d2", "summary": "second", "cues": ["other"]},
                {"id": "bad"}
            ],
            "dream": [{"id": "dr1", "summary": "dreamt", "cues": ["Rain"]}]
        });
        let found = golem_memory::recall_memories(&memories, &json!(["rain"])).expect("recall");
        let ids: Vec<&str> = found.iter().map(|v| v["id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["d1", "dr1"]);
        assert_eq!(found[0]["kind"], "detailed");
        assert_eq!(found[1]["kind"], "dream");
    }

    #[test]
    fn add_memory_intake_rules() {
        let mut log = json!({});
        let ok = golem_memory::add_memory(
            &mut log,
            &json!({"id": "m1", "kind": "detailed", "summary": "s", "reason": "r", "cues": ["cue"]}),
        )
        .expect("add");
        assert!(ok);
        assert_eq!(log["revision"], json!(1));
        assert_eq!(log["last_commit_id"], json!("m1"));
        let again = golem_memory::add_memory(
            &mut log,
            &json!({"id": "m1", "kind": "detailed", "summary": "s", "reason": "r", "cues": ["cue"]}),
        )
        .expect("re-add");
        assert!(!again);
        assert!(golem_memory::add_memory(
            &mut log,
            &json!({"id": "m1", "kind": "detailed", "summary": "changed", "reason": "r", "cues": ["cue"]}),
        )
        .is_err());
        assert!(golem_memory::add_memory(
            &mut log,
            &json!({"id": "m2", "kind": "flashback", "summary": "s", "reason": "r", "cues": ["c"]}),
        )
        .is_err());
        assert!(golem_memory::add_memory(
            &mut log,
            &json!({"id": "m3", "kind": "dream", "summary": "s", "reason": "r", "cues": []}),
        )
        .is_err());
    }

    #[test]
    fn conversation_intent_paths() {
        let recent: Vec<Vec<String>> = vec![vec!["mira".to_string(), "weather".to_string()]];
        let decline = golem_memory::conversation_intent(
            &json!({"willing_to_help": false}), 90.0, false, true, "mira", &recent,
        )
        .expect("intent");
        assert_eq!(decline.unwrap()["intent"], "decline");
        let push = golem_memory::conversation_intent(
            &json!({"conflict": "claim"}), 10.0, false, false, "mira", &recent,
        )
        .expect("intent")
        .unwrap();
        assert_eq!(push["intent"], "push_back");
        assert_eq!(push["conflict"], "claim");
        let ask = golem_memory::conversation_intent(
            &json!({"open_topic": "music"}), 75.0, false, true, "mira", &recent,
        )
        .expect("intent")
        .unwrap();
        assert_eq!(ask["intent"], "ask");
        let none = golem_memory::conversation_intent(
            &json!({"open_topic": "Weather"}), 75.0, false, true, "mira", &recent,
        )
        .expect("intent");
        assert!(none.is_none());
        let none = golem_memory::conversation_intent(
            &json!({"open_topic": "music"}), 10.0, false, true, "mira", &recent,
        )
        .expect("intent");
        assert!(none.is_none());
        assert!(golem_memory::conversation_intent(&json!({"conflict": "other"}), 1.0, false, false, "m", &recent).is_err());
        assert!(golem_memory::conversation_intent(&json!({"willing_to_help": "yes"}), 1.0, false, false, "m", &recent).is_err());
    }

    #[test]
    fn content_terms_strips_stopwords_and_stems() {
        let terms = recall::content_terms("The children were running through the rain yesterday");
        assert!(terms.contains("children"));
        assert!(terms.contains("running"));
        assert!(terms.contains("rain"));
        assert!(!terms.contains("through"));
        assert!(!terms.contains("were"));
        assert!(!terms.contains("yesterday"));
        assert!(recall::content_terms("apples").contains("apple"));
        assert!(recall::content_terms("class").contains("class"));
        assert!(recall::content_terms("glass").contains("glass"));
        assert!(recall::content_terms("focus").contains("focus"));
    }

    #[test]
    fn cue_occurs_word_boundaries() {
        assert!(recall::cue_occurs("rain", "it will rain today"));
        assert!(!recall::cue_occurs("rain", "brainstorm"));
        assert!(!recall::cue_occurs("rain", "rainy"));
        assert!(recall::cue_occurs("rain", "rain"));
        assert!(recall::cue_occurs("a.b", "x a.b y"));
        assert!(!recall::cue_occurs("a.b", "xa.by"));
    }

    #[test]
    fn key_point_first_sentence_and_clip() {
        assert_eq!(recall::key_point("One two. Three four.", 160), "One two.");
        assert_eq!(recall::key_point("line one\nline two", 160), "line one");
        let long = "word ".repeat(100);
        let clipped = recall::key_point(&long, 20);
        assert!(clipped.ends_with('…'));
        assert!(clipped.chars().count() <= 20);
    }

    #[test]
    fn retention_fields_validation() {
        let ok = recall::retention_fields(&json!({
            "emotional_intensity": 80, "physical_intensity": 10,
            "remember_by_choice": true, "key_point": "point"
        }))
        .expect("fields");
        assert_eq!(ok["emotional_intensity"], json!(80));
        assert!(recall::retention_fields(&json!({"emotional_intensity": 101})).is_err());
        assert!(recall::retention_fields(&json!({"emotional_intensity": true})).is_err());
        assert!(recall::retention_fields(&json!({"remember_by_choice": "yes"})).is_err());
        assert!(recall::retention_fields(&json!({"key_point": "  "})).is_err());
    }

    #[test]
    fn physical_intensity_picks_max() {
        let body = json!({
            "physical_pain": 10, "headache": 30,
            "somatic_map": {"head": {"pressure": 55}}
        });
        assert_eq!(recall::physical_intensity(&body), 55.0);
        assert_eq!(recall::physical_intensity(&json!({})), 0.0);
    }

    #[test]
    fn recall_schema_sync_and_ranked() {
        let db = mem_db();
        recall::ensure_schema(&db).expect("schema");
        let authored = json!({
            "detailed": [
                {"id": "a1", "summary": "We argued about the broken bicycle in the garage.",
                 "cues": ["bicycle", "garage"], "at": "2024-01-01T10:00:00+00:00",
                 "emotional_intensity": 90},
                {"id": "a2", "summary": "Quiet evening reading by the window.",
                 "cues": ["reading"], "at": "2024-01-02T10:00:00+00:00"}
            ]
        });
        recall::sync_authored(&db, &authored, "v1").expect("sync");
        recall::sync_authored(&db, &authored, "v1").expect("sync again");
        let hits = recall::ranked(
            &db,
            "the bicycle in the garage broke again",
            &BTreeSet::new(),
            Some("2024-01-10T10:00:00+00:00"),
            5,
            &[],
        )
        .expect("ranked");
        assert!(!hits.is_empty());
        assert_eq!(hits[0]["id"], "a1");
        let hits = recall::ranked(
            &db,
            "",
            &BTreeSet::from(["reading".to_string()]),
            None,
            5,
            &[],
        )
        .expect("ranked");
        assert_eq!(hits[0]["id"], "a2");
        let hits = recall::ranked(&db, "", &BTreeSet::new(), None, 5, &[]).expect("ranked");
        assert!(hits.is_empty());
    }

    #[test]
    fn recall_brief_vs_full_and_compress() {
        let db = mem_db();
        recall::ensure_schema(&db).expect("schema");
        let long_summary = "This is a very long memory summary. It has several sentences so the key point differs from the whole text and compression has something to gist away.";
        let authored = json!({
            "detailed": [{
                "id": "old1", "summary": long_summary, "cues": ["longago"],
                "at": "2020-01-01T00:00:00+00:00", "emotional_intensity": 10
            }]
        });
        recall::sync_authored(&db, &authored, "s1").expect("sync");
        let hits = recall::ranked(&db, "", &BTreeSet::from(["longago".to_string()]), Some("2024-06-01T00:00:00+00:00"), 5, &[]).expect("ranked");
        assert_eq!(hits[0]["summary"], recall::key_point(long_summary, 160));
        assert_eq!(hits[0]["detail"], "key_point");
        let report = recall::compress_old_memories(&db, Some("2024-06-01T00:00:00+00:00"), recall::RECENT_MEMORY_DAYS).expect("compress");
        assert_eq!(report.compressed, 1);
        assert!(report.bytes_saved > 0);
        let hits = recall::ranked(&db, "", &BTreeSet::from(["longago".to_string()]), Some("2024-06-01T00:00:00+00:00"), 5, &[]).expect("ranked");
        assert_eq!(hits[0]["id"], "old1");
        let blob: Vec<u8> = db
            .query_row("SELECT compressed FROM memory_archive WHERE memory_id='old1'", [], |r| r.get(0))
            .expect("blob");
        let text = recall::zlib_decompress(&blob).expect("zlib");
        assert_eq!(String::from_utf8(text).expect("utf8"), long_summary);
    }

    #[test]
    fn notebook_write_and_read() {
        let db = mem_db();
        recall::ensure_schema(&db).expect("schema");
        let none = recall::use_notebook(&db, &json!({"write": "met Mira at the market"}), "e1", "2024-01-01T00:00:00+00:00").expect("write");
        assert!(none.is_none());
        let found = recall::use_notebook(&db, &json!({"read": "market"}), "e2", "2024-01-01T01:00:00+00:00")
            .expect("read")
            .expect("some");
        assert_eq!(found["entries"].as_array().unwrap().len(), 1);
        assert_eq!(found["entries"][0]["event_id"], "e1");
        assert!(recall::use_notebook(&db, &json!({"write": "   "}), "e3", "t").is_err());
        assert!(recall::use_notebook(&db, &json!({"write": "x", "read": "y"}), "e3", "t").is_err());
    }

    #[test]
    fn learning_scores_and_expectation_math() {
        let s = learning::scores(&json!({"benefit": 80, "cost": 20})).expect("scores");
        assert_eq!(s["benefit"], json!(80));
        assert!(learning::scores(&json!({"benefit": 80, "cost": 101})).is_err());
        assert!(learning::scores(&json!({"benefit": 80.5, "cost": 1})).is_err());
        let next = learning::next_expectation(None, &json!({"benefit": 80, "cost": 20}));
        assert_eq!(next, json!({"benefit": 80, "cost": 20}));
        let blended = learning::next_expectation(Some(&json!({"benefit": 100, "cost": 0})), &json!({"benefit": 0, "cost": 100}));
        assert_eq!(blended["benefit"], json!(75.0));
        assert_eq!(blended["cost"], json!(25.0));
    }

    #[test]
    fn expectation_dimensions_and_matches() {
        let event = json!({"expectation_context": {
            "relationship": "ally", "situation": {"mood": "tense"}, "context": 5, "bad": [1]
        }});
        let dims = learning::expectation_dimensions(&event, None).expect("dims");
        assert_eq!(dims["relationship"], json!("ally"));
        assert_eq!(dims["situation"]["mood"], json!("tense"));
        assert_eq!(dims["context"], json!("5"));
        assert!(dims.get("bad").is_none());
        // Non-dimension keys are ignored, as in the Python original.
        let dims = learning::expectation_dimensions(&json!({"expectation_context": {"x": [1]}}), None).expect("dims");
        assert!(dims.as_object().unwrap().is_empty());
        assert!(learning::expectation_dimensions(&json!({"expectation_context": {"relationship": [1]}}), None).is_err());
        let entry = json!({"dimensions": {"relationship": "ally", "situation": {"mood": "tense", "place": "home"}}});
        let score = learning::expectation_matches(
            &entry,
            &json!({"relationship": "ally", "situation": {"mood": "tense", "place": "away"}}),
        );
        assert!((score - 5.5).abs() < 1e-9);
    }

    #[test]
    fn contextual_expectation_records_and_forecasts() {
        let mut config = json!({});
        let dims = json!({"situation": "night"});
        let observed = json!({"benefit": 70, "cost": 30});
        let first = learning::record_contextual_expectation(&mut config, "topic-a", &dims, &observed, "t1").expect("rec");
        assert_eq!(first, observed.clone());
        let second = learning::record_contextual_expectation(
            &mut config, "topic-a", &dims, &json!({"benefit": 30, "cost": 70}), "t2",
        )
        .expect("rec");
        assert_eq!(second, json!({"benefit": 60.0, "cost": 40.0}));
        assert!(learning::record_contextual_expectation(&mut config, "t", &json!({}), &observed, "t").is_none());
        let forecast = learning::contextual_forecast(&config, "topic-a", &json!({"situation": "night"}));
        assert_eq!(forecast, Some(json!({"benefit": 60.0, "cost": 40.0})));
        let config2 = json!({"expectations": {"topic-a": {"benefit": 1, "cost": 2}}});
        assert_eq!(
            learning::contextual_forecast(&config2, "topic-a", &json!({"situation": "day"})),
            Some(json!({"benefit": 1, "cost": 2}))
        );
    }

    #[test]
    fn relevant_expectations_prefers_event_and_recent_topics() {
        let expectations = json!({
            "weather": {"benefit": 1}, "music": {"benefit": 2}, "bicycles": {"benefit": 3}
        });
        let event = json!({"topic": "Weather", "text": "let us talk about bicycles today"});
        let recent = json!([{"topic": "music"}]);
        let out = learning::relevant_expectations(&expectations, &event, &recent, 12);
        let keys: BTreeSet<&String> = out.as_object().unwrap().keys().collect();
        assert_eq!(keys, BTreeSet::from([&"weather".to_string(), &"music".to_string(), &"bicycles".to_string()]));
    }

    #[test]
    fn learned_observations_roundtrip() {
        let db = mem_db();
        db.execute("CREATE TABLE events(id TEXT PRIMARY KEY, due REAL, input TEXT, decision TEXT, request TEXT, status TEXT)", []).unwrap();
        db.execute("CREATE TABLE observations(event_id TEXT, topic TEXT, data TEXT)", []).unwrap();
        db.execute("INSERT INTO events VALUES('e1', 100.0, '{}', '{}', '{}', 'resolved')", []).unwrap();
        db.execute("INSERT INTO events VALUES('e2', 200.0, '{}', '{}', '{}', 'resolved')", []).unwrap();
        db.execute("INSERT INTO observations VALUES('e2', 'weather', '{\"note\":\"second\"}')", []).unwrap();
        db.execute("INSERT INTO observations VALUES('e1', 'weather', '{\"note\":\"first\"}')", []).unwrap();
        let obs = learning::learned_observations(&db, "Weather", -1).expect("obs");
        assert_eq!(obs.len(), 2);
        assert_eq!(obs[0]["note"], "first");
        assert_eq!(obs[0]["event_id"], "e1");
        assert_eq!(obs[1]["event_id"], "e2");
        let event = json!({"text": "what is the weather going to be today?"});
        let rel = learning::relevant_learned_observations(&db, &event, 12).expect("rel");
        assert_eq!(rel.len(), 2);
        let event = json!({"topic": "weather"});
        let rel = learning::relevant_learned_observations(&db, &event, 12).expect("rel");
        assert_eq!(rel.len(), 2);
    }

    #[test]
    fn episode_index_and_recall() {
        let db = mem_db();
        db.execute("CREATE TABLE events(id TEXT PRIMARY KEY, due REAL, input TEXT, decision TEXT, request TEXT, status TEXT)", []).unwrap();
        let event = json!({"id": "e1", "kind": "incoming", "text": "Tell me about the harbor festival", "topic": "harbor",
                           "relationship_target": "mira"});
        let decision = json!({"outcome": "We walked the harbor pier at dusk.", "reply": "It was lovely."});
        db.execute(
            "INSERT INTO events VALUES('e1', 1000.0, ?, ?, ?, 'resolved')",
            rusqlite::params![
                serde_json::to_string(&event).unwrap(),
                serde_json::to_string(&decision).unwrap(),
                json!({"behavior_resolution": {"status": "ok"}, "emotional_intensity": 70}).to_string()
            ],
        )
        .unwrap();
        learning::ensure_episode_index(&db).expect("index");
        let query = json!({"text": "the harbor lights at night"});
        let hits = learning::recall_past_episodes(&db, &query, 2000.0, Some(500.0), Some("mira"), 4, 500, &[]).expect("recall");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["id"], "episode:e1");
        assert!(hits[0]["summary"].as_str().unwrap().contains("mira"));
    }

    #[test]
    fn recalculate_expectations_replays_assessments() {
        let db = mem_db();
        db.execute("CREATE TABLE events(id TEXT PRIMARY KEY, due REAL, input TEXT, decision TEXT, request TEXT, status TEXT)", []).unwrap();
        db.execute("CREATE TABLE runtime(id INTEGER PRIMARY KEY, data TEXT)", []).unwrap();
        db.execute("INSERT INTO runtime VALUES(1, '{}')", []).unwrap();
        let request = json!({
            "assessment": {"topic": "weather", "forecast": {"benefit": 50, "cost": 50},
                            "observed": {"benefit": 90, "cost": 10}},
            "at": "2024-01-01T00:00:00+00:00"
        });
        db.execute(
            "INSERT INTO events VALUES('e1', 100.0, '{}', '{}', ?, 'resolved')",
            [serde_json::to_string(&request).unwrap()],
        )
        .unwrap();
        let mut config = json!({});
        let out = learning::recalculate_expectations(&db, &mut config).expect("recalc");
        assert_eq!(out["expectations"]["weather"]["benefit"], json!(60.0));
        assert_eq!(out["expectations"]["weather"]["cost"], json!(40.0));
    }

    fn residue_events_table(db: &Connection) {
        db.execute(
            "CREATE TABLE IF NOT EXISTS events (id TEXT PRIMARY KEY, due REAL NOT NULL, input TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'queued', request TEXT, decision TEXT)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn residue_record_and_relevance() {
        let db = Connection::open_in_memory().unwrap();
        residue_events_table(&db);
        let at = "2024-03-01T12:00:00+00:00";
        let request = json!({
            "event": {"id": "e1", "kind": "incoming", "topic": "weather", "relationship_target": "mira", "text": "how is the weather?"},
            "at": at,
            "current_goals": {"g1": {"objective": "stay calm"}},
            "tick": {"psychosomatic_snapshot": {
                "autonomic_state": {"cognitive_regime": "focused", "pressure_band": "open"},
                "priority_arbitration": {"winning_drive": "bond", "arbitration_status": "resolved"}
            }}
        });
        let decision = json!({
            "action": "answered about the rain", "outcome": "talked about the storm",
            "reply": "It is raining.", "behavior": {"choice": "answer", "reason": "she asked"}
        });
        residue::record_decision(&db, &request, &decision, false).expect("record");
        let event = json!({"kind": "idle", "text": "continuing about the weather and rain", "relationship_target": "mira"});
        let goals = json!({"g1": {}});
        let hit = residue::relevant_for_event(&db, &event, &goals, at).expect("rel").expect("some");
        assert_eq!(hit["event_id"], "e1");
        assert_eq!(hit["winning_drive"], "bond");
        assert!(hit["relevance"].as_i64().unwrap() >= 2);
        let later = residue::relevant_for_event(&db, &event, &goals, "2024-03-03T04:00:00+00:00").expect("rel");
        assert!(later.is_none());
        residue::record_decision(&db, &request, &json!({}), true).expect("blocked");
        let row: String = db
            .query_row("SELECT consequence FROM decision_residue ORDER BY id DESC LIMIT 1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(row, "blocked; body and goals unchanged");
    }

    #[test]
    fn residue_skips_inactive_idle_turns() {
        // Quiet choices and reasons already appear in recent continuity, so an
        // inactive idle turn's residue stays in the ledger, not the packet.
        let db = Connection::open_in_memory().unwrap();
        residue_events_table(&db);
        let at = "2024-03-01T12:00:00+00:00";
        let snapshot = json!({"tick": {"psychosomatic_snapshot": {
            "autonomic_state": {"cognitive_regime": "focused", "pressure_band": "open"},
            "priority_arbitration": {"winning_drive": "bond", "arbitration_status": "resolved"}
        }}});
        let mut incoming_req = json!({
            "event": {"id": "e1", "kind": "incoming", "topic": "weather", "text": "how is the weather?"},
            "at": at,
        });
        incoming_req.as_object_mut().unwrap().extend(snapshot.as_object().unwrap().clone());
        let idle_req = json!({
            "event": {"id": "e2", "kind": "idle", "topic": "weather"},
            "at": at,
        });
        let mut idle_req = idle_req;
        idle_req.as_object_mut().unwrap().extend(snapshot.as_object().unwrap().clone());
        // e1: conversation turn, residue carries. e2: inactive idle turn, filtered out.
        db.execute(
            "INSERT INTO events VALUES('e1', 100.0, ?, 'resolved', ?, ?)",
            rusqlite::params![
                serde_json::to_string(&json!({"id": "e1", "kind": "incoming"})).unwrap(),
                serde_json::to_string(&json!({"behavior_resolution": {"status": "completed"}})).unwrap(),
                serde_json::to_string(&json!({"behavior": {"choice": "select", "branch": "reply"}})).unwrap(),
            ],
        )
        .unwrap();
        db.execute(
            "INSERT INTO events VALUES('e2', 100.0, ?, 'resolved', ?, ?)",
            rusqlite::params![
                serde_json::to_string(&json!({"id": "e2", "kind": "idle"})).unwrap(),
                serde_json::to_string(&json!({"behavior_resolution": {"status": "inactive"}})).unwrap(),
                serde_json::to_string(&json!({"behavior": {"choice": "inactive"}})).unwrap(),
            ],
        )
        .unwrap();
        residue::record_decision(&db, &incoming_req, &json!({"action": "answered about the rain", "behavior": {"choice": "answer"}}), false).expect("record e1");
        residue::record_decision(&db, &idle_req, &json!({"action": "stayed quiet", "behavior": {"choice": "inactive"}}), false).expect("record e2");
        let event = json!({"kind": "idle", "topic": "weather", "text": "thinking about the weather"});
        let hit = residue::relevant_for_event(&db, &event, &json!({}), at).expect("rel").expect("some");
        assert_eq!(hit["event_id"], "e1", "only the non-inactive residue surfaces: {hit}");

        // An idle turn that actually did something still surfaces.
        db.execute(
            "UPDATE events SET decision=? WHERE id='e2'",
            rusqlite::params![serde_json::to_string(&json!({"behavior": {"choice": "select", "branch": "read"}})).unwrap()],
        )
        .unwrap();
        let hit = residue::relevant_for_event(&db, &event, &json!({}), at).expect("rel").expect("some");
        assert!(hit["event_id"] == "e1" || hit["event_id"] == "e2", "active idle residue is eligible again: {hit}");
    }

    #[test]
    fn recall_stored_memories_end_to_end() {
        let db = mem_db();
        let event = json!({
            "at": "2024-05-01T00:00:00+00:00",
            "text": "the old lighthouse on the cliff",
            "stimulus": {"conversation": {"open_topic": "lighthouse"}, "memory_cues": ["cliff"]}
        });
        let authored = json!({"footnote": [{
            "id": "f1", "summary": "She first saw the lighthouse on a stormy cliff night.",
            "cues": ["lighthouse", "cliff"], "at": "2024-04-01T00:00:00+00:00", "emotional_intensity": 85
        }]});
        let hits = learning::recall_stored_memories(&db, &event, None, 8, Some((&authored, "stamp1")), None, &[]).expect("recall");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["id"], "f1");
        assert_eq!(hits[0]["kind"], "footnote");
    }
}
