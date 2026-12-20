//! Port of `golem_loop_modules/recall.py` (persistent cue lookup and salience).

use super::*;
use lazy_static::lazy_static;
use regex::Regex;
use rusqlite::{params, Connection};
use serde_json::{json, Map};
use std::collections::{BTreeSet, HashSet};

pub const RECENT_MEMORY_DAYS: f64 = 14.0;

lazy_static! {
    pub static ref STOPWORDS: HashSet<&'static str> = HashSet::from([
        "about","after","again","before","being","between","could","first","from","have","into","just","like","make","more",
        "only","other","over","same","some","still","than","that","their","them","then","there","these","they","this","those",
        "through","under","very","what","when","where","which","while","with","would","should","remember","recalling",
        "recalled","yesterday","today","tomorrow","earlier","later","always","really","think","thought","know","going",
        "said","told","asked","something","anything","everything","nothing","someone","anyone","everyone","here",
        "doing","done","having","been","were","will","might","want","wanted","need","needed","feel","felt",
    ]);
    static ref WORD_RE: Regex = Regex::new(r"[^\W_]{3,}").unwrap();
    static ref CUE_WORD_RE: Regex = Regex::new(r"\w+").unwrap();
    static ref CUE_RE_CACHE: std::sync::Mutex<std::collections::HashMap<String, Regex>> =
        std::sync::Mutex::new(std::collections::HashMap::new());
}

/// content_terms: normalized word set without semantic matching.
pub fn content_terms(text: &str) -> HashSet<String> {
    WORD_RE
        .find_iter(&text.to_lowercase())
        .map(|m| m.as_str().to_string())
        .filter(|w| !STOPWORDS.contains(w.as_str()))
        .map(|word| {
            if word.len() >= 5
                && word.ends_with('s')
                && !word.ends_with("ss")
                && !word.ends_with("us")
                && !word.ends_with("is")
            {
                word[..word.len() - 1].to_string()
            } else {
                word
            }
        })
        .collect()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// cue_occurs: word-boundary cue match in normalized text. The `regex` crate
/// has no look-around, so boundaries are checked by hand around each match.
pub fn cue_occurs(cue: &str, text: &str) -> bool {
    let mut cache = CUE_RE_CACHE.lock().unwrap();
    let re = cache
        .entry(cue.to_string())
        .or_insert_with(|| Regex::new(&regex::escape(cue)).unwrap());
    for m in re.find_iter(text) {
        let before_ok = m.start() == 0 || !text[..m.start()].chars().last().map(is_word_char).unwrap_or(false);
        let after_ok = m.end() == text.len() || !text[m.end()..].chars().next().map(is_word_char).unwrap_or(false);
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

/// Split off the first sentence at `.!?` + whitespace or a newline, keeping
/// the punctuation (Python: `re.split(r"(?<=[.!?])\s+|\n", ...)`).
fn first_sentence(s: &str) -> &str {
    let mut iter = s.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if c == '\n' {
            return &s[..i];
        }
        if matches!(c, '.' | '!' | '?') {
            if let Some(&(ni, nc)) = iter.peek() {
                if nc.is_whitespace() {
                    let _ = ni;
                    return &s[..i + c.len_utf8()];
                }
            }
        }
    }
    s
}

/// key_point: first sentence clipped to a limit.
pub fn key_point(summary: &str, limit: usize) -> String {
    let trimmed = summary.trim();
    let first = first_sentence(trimmed);
    if first.len() <= limit {
        return first.to_string();
    }
    let clipped = &first[..limit.saturating_sub(1)];
    match clipped.rsplit_once(' ') {
        Some((head, _)) => format!("{head}…"),
        None => format!("{clipped}…"),
    }
}

/// retention_fields: validated optional memory metadata fields.
pub fn retention_fields(entry: &Json) -> Result<Json> {
    let mut result = Map::new();
    for field in ["emotional_intensity", "physical_intensity"] {
        if let Some(v) = get(entry, field) {
            match i(v) {
                Some(n) if (0..=100).contains(&n) => {
                    result.insert(field.to_string(), json!(n));
                }
                _ => return Err(LoopError::invalid(format!("Memory {field} must be an integer from 0 to 100"))),
            }
        }
    }
    if let Some(v) = get(entry, "remember_by_choice") {
        match b(v) {
            Some(bv) => {
                result.insert("remember_by_choice".to_string(), json!(bv));
            }
            None => return Err(LoopError::invalid("Memory remember_by_choice must be boolean")),
        }
    }
    if let Some(point) = get(entry, "key_point").and_then(s) {
        if !(1..=240).contains(&point.trim().len()) {
            return Err(LoopError::invalid("Memory key_point must contain 1–240 characters"));
        }
        result.insert("key_point".to_string(), json!(point.trim()));
    }
    Ok(Json::Object(result))
}

/// physical_intensity: strongest registered sensation at encoding.
pub fn physical_intensity(body: &Json) -> i64 {
    let regional = get(body, "somatic_map")
        .map(obj)
        .unwrap_or(obj(&Json::Null))
        .values()
        .flat_map(|sensations| {
            sensations
                .as_object()
                .map(|o| o.values().filter_map(|v| v.as_i64()).collect::<Vec<_>>())
                .unwrap_or_default()
        })
        .max()
        .unwrap_or(0);
    let base = [
        "physical_pain",
        "physical_pleasure",
        "sexual_pleasure",
        "social_comfort",
        "playful_stimulation",
        "visceral_comfort",
        "musculoskeletal_soreness",
        "ocular_fatigue",
        "headache",
    ]
    .iter()
    .filter_map(|k| get_i(body, k))
    .max()
    .unwrap_or(0);
    base.max(regional)
}

pub fn ensure_memory_terms(db: &Connection) -> Result<()> {
    if db
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='memory_terms'", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok()
    {
        return Ok(());
    }
    db.execute(
        "CREATE TABLE memory_terms (term TEXT NOT NULL, memory_id TEXT NOT NULL, PRIMARY KEY (term, memory_id)) WITHOUT ROWID",
        [],
    )?;
    db.execute("CREATE INDEX memory_terms_by_id ON memory_terms(memory_id)", [])?;
    let mut rows = db.prepare(
        "SELECT c.id, c.summary, c.point, (SELECT json_group_array(cue) FROM memory_cues WHERE memory_id=c.id) FROM recall_cards c",
    )?;
    let collected: Vec<(String, String, String, String)> = rows
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<std::result::Result<_, _>>()?;
    for (ident, summary, point, cues) in collected {
        index_memory_terms(db, &ident, &summary, &point, &serde_json::from_str::<Vec<String>>(&cues)?)?;
    }
    Ok(())
}

fn index_memory_terms(db: &Connection, ident: &str, summary: &str, point: &str, cues: &[String]) -> Result<()> {
    let mut parts = vec![summary.to_string(), point.to_string()];
    parts.extend(cues.iter().cloned());
    let terms = content_terms(&parts.join(" "));
    for term in terms.iter().collect::<BTreeSet<_>>() {
        db.execute("INSERT OR IGNORE INTO memory_terms (term, memory_id) VALUES (?, ?)", params![term, ident])?;
    }
    Ok(())
}

/// index_entry: (re)index one memory in the recall tables.
pub fn index_entry(db: &Connection, entry: &Json, source: &str, recorded: f64) -> Result<()> {
    let ident = get_s(entry, "id").unwrap_or("");
    let point = get_s(entry, "key_point")
        .map(|x| x.to_string())
        .unwrap_or_else(|| key_point(get_s(entry, "summary").unwrap_or(""), 160));
    db.execute("DELETE FROM memory_cues WHERE memory_id=?", params![ident])?;
    db.execute("DELETE FROM memory_terms WHERE memory_id=?", params![ident])?;
    db.execute(
        "INSERT OR REPLACE INTO recall_cards (id,source,kind,summary,point,emotional_intensity,recorded,physical_intensity,remember_by_choice) VALUES(?,?,?,?,?,?,?,?,?)",
        params![
            ident,
            source,
            get_s(entry, "kind").unwrap_or(""),
            get_s(entry, "summary").unwrap_or(""),
            point,
            get_i(entry, "emotional_intensity").unwrap_or(50),
            recorded,
            get_i(entry, "physical_intensity").unwrap_or(0),
            get_b(entry, "remember_by_choice").unwrap_or(false),
        ],
    )?;
    let mut rows = Vec::new();
    for cue in arr(&entry.get("cues").cloned().unwrap_or(Value::Null).or_empty_array()) {
        let cue = s(cue).unwrap_or("").trim().to_lowercase();
        if cue.is_empty() {
            continue;
        }
        let words: Vec<&str> = CUE_WORD_RE.find_iter(&cue).map(|m| m.as_str()).collect();
        let anchor = words
            .iter()
            .max_by_key(|w| w.len())
            .map(|w| w.to_string())
            .unwrap_or_else(|| cue.chars().next().unwrap().to_string());
        rows.push((ident.to_string(), cue, anchor));
    }
    for (ident, cue, anchor) in &rows {
        db.execute("INSERT OR IGNORE INTO memory_cues VALUES(?,?,?)", params![ident, cue, anchor])?;
    }
    index_memory_terms(
        db,
        ident,
        get_s(entry, "summary").unwrap_or(""),
        &point,
        &rows.iter().map(|r| r.1.clone()).collect::<Vec<_>>(),
    )?;
    Ok(())
}

/// ensure_schema: create recall tables and backfill from the memories table.
pub fn ensure_schema(db: &Connection) -> Result<()> {
    let exists = db
        .query_row("SELECT 1 FROM sqlite_master WHERE name='recall_cards'", [], |r| r.get::<_, i64>(0))
        .is_ok();
    if exists {
        let cols: HashSet<String> = db
            .prepare("PRAGMA table_info(recall_cards)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<_, _>>()?;
        for name in ["physical_intensity", "remember_by_choice"] {
            if !cols.contains(name) {
                db.execute(&format!("ALTER TABLE recall_cards ADD COLUMN {name} INTEGER NOT NULL DEFAULT 0"), [])?;
                let _ = db.execute("DELETE FROM authored_recall_version", []);
            }
        }
        ensure_memory_terms(db)?;
        return Ok(());
    }
    db.execute(
        "CREATE TABLE recall_cards(id TEXT PRIMARY KEY, source TEXT, kind TEXT, summary TEXT, point TEXT, emotional_intensity INTEGER, recorded REAL, physical_intensity INTEGER DEFAULT 0, remember_by_choice INTEGER DEFAULT 0)",
        [],
    )?;
    db.execute("CREATE TABLE memory_cues(memory_id TEXT, cue TEXT, anchor TEXT, PRIMARY KEY(memory_id,cue))", [])?;
    db.execute("CREATE INDEX cue_anchors ON memory_cues(anchor,cue)", [])?;
    db.execute("CREATE INDEX cue_matches ON memory_cues(cue,memory_id)", [])?;
    db.execute("CREATE TABLE authored_recall_version(id INTEGER PRIMARY KEY, stamp TEXT)", [])?;
    db.execute("CREATE TABLE notebook(event_id TEXT PRIMARY KEY, at TEXT, note TEXT, searchable TEXT)", [])?;
    ensure_memory_terms(db)?;
    let has_events = db
        .query_row("SELECT 1 FROM sqlite_master WHERE name='events'", [], |r| r.get::<_, i64>(0))
        .is_ok();
    let timestamp = "CASE WHEN typeof(m.created_at) IN ('integer','real') THEN m.created_at ELSE unixepoch(m.created_at) END";
    let query = if has_events {
        format!("SELECT m.*,coalesce(e.due,{timestamp}) AS recorded, coalesce(json_extract(e.request,'$.emotional_intensity'),json_extract(e.request,'$.tick.psychosomatic_snapshot.affective_state.emotional_intensity')) AS intensity FROM memories m LEFT JOIN events e ON e.id=m.event_id")
    } else {
        format!("SELECT m.*,{timestamp} AS recorded,NULL AS intensity FROM memories m")
    };
    let mut rows = db.prepare(&query)?;
    let collected: Vec<(String, String, String, String, Option<i64>, Option<f64>, Option<f64>)> = rows
        .query_map([], |r| {
            Ok((
                r.get::<_, String>("id")?,
                r.get::<_, String>("summary")?,
                r.get::<_, String>("cues")?,
                r.get::<_, String>("kind")?,
                r.get::<_, Option<i64>>("intensity").ok().flatten(),
                r.get::<_, Option<f64>>("recorded").ok().flatten(),
                r.get::<_, Option<f64>>("physical_intensity").ok().flatten(),
            ))
        })?
        .collect::<std::result::Result<_, _>>()?;
    for (id, summary, cues, kind, intensity, recorded, physical) in collected {
        let entry = json!({
            "id": id,
            "kind": kind,
            "summary": summary,
            "cues": serde_json::from_str::<Vec<String>>(&cues).unwrap_or_default(),
            "emotional_intensity": intensity.unwrap_or(50),
            "physical_intensity": physical.map(|p| p as i64).unwrap_or(0),
        });
        index_entry(db, &entry, "stored", recorded.unwrap_or(0.0))?;
    }
    Ok(())
}

/// sync_authored: index authored YAML memories not present in the store.
pub fn sync_authored(db: &Connection, memories: &Json, stamp: &str) -> Result<()> {
    let prior = db.query_row("SELECT stamp FROM authored_recall_version WHERE id=1", [], |r| {
        r.get::<_, String>(0)
    }).ok();
    if prior.as_deref() == Some(stamp) {
        return Ok(());
    }
    db.execute("DELETE FROM memory_cues WHERE memory_id IN (SELECT id FROM recall_cards WHERE source='yaml')", [])?;
    db.execute("DELETE FROM memory_terms WHERE memory_id IN (SELECT id FROM recall_cards WHERE source='yaml')", [])?;
    db.execute("DELETE FROM recall_cards WHERE source='yaml'", [])?;
    let stored: HashSet<String> = db
        .prepare("SELECT id FROM memories")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<_, _>>()?;
    for kind in ["detailed", "footnote", "dream"] {
        if let Some(entries) = get(memories, kind).and_then(|v| v.as_array()) {
            for entry in entries.iter().rev() {
                if let (Some(id), Some(summary)) = (get_s(entry, "id"), get_s(entry, "summary")) {
                    if !stored.contains(id) {
                        let recorded = match get_s(entry, "at").and_then(|a| crate::parse_event_time_str(a).ok()) {
                            Some(dt) => dt.timestamp() as f64,
                            None => 0.0,
                        };
                        let mut e = entry.clone();
                        let e_obj = e.as_object_mut().unwrap();
                        e_obj.insert("kind".to_string(), json!(kind));
                        e_obj.insert("cues".to_string(), entry.get("cues").cloned().unwrap_or(Json::Array(vec![])));
                        let _ = summary;
                        index_entry(db, &e, "yaml", recorded)?;
                    }
                }
            }
        }
    }
    db.execute("INSERT OR REPLACE INTO authored_recall_version VALUES(1,?)", params![stamp])?;
    Ok(())
}

/// ranked: cue/term-matched recall over the recall tables.
pub fn ranked(
    db: &Connection, haystack: &str, explicit: &HashSet<String>, at: Option<&str>, limit: usize,
    sensory_cues: &[String],
) -> Result<Vec<Json>> {
    if haystack.is_empty() && explicit.is_empty() && sensory_cues.is_empty() {
        return Ok(vec![]);
    }
    let explicit_list: Vec<String> = explicit.iter().cloned().collect();
    let terms = content_terms(&format!("{} {}", haystack, explicit_list.join(" ")));
    let anchors: HashSet<String> = Regex::new(r"\w+|[^\w\s]")
        .unwrap()
        .find_iter(haystack)
        .map(|m| m.as_str().to_string())
        .collect();
    let now = match at {
        Some(a) => crate::parse_event_time_str(a)?.timestamp() as f64,
        None => crate::now_utc().timestamp() as f64,
    };
    let terms_json = serde_json::to_string(&terms.iter().collect::<BTreeSet<_>>())?;
    let anchors_json = serde_json::to_string(&anchors.iter().collect::<BTreeSet<_>>())?;
    let explicit_json = serde_json::to_string(&explicit_list.iter().collect::<BTreeSet<_>>())?;
    let sensory_json = serde_json::to_string(&content_terms(&sensory_cues.join(" ")).iter().collect::<BTreeSet<_>>())?;
    let mut stmt = db.prepare_cached(
        r#"WITH overlap AS (
            SELECT memory_id, count(*) AS shared FROM memory_terms
            WHERE term IN (SELECT value FROM json_each(?1))
            GROUP BY memory_id
        ), candidates AS (
            SELECT memory_id FROM overlap WHERE shared >= 2
            UNION SELECT memory_id FROM memory_cues
                WHERE anchor IN (SELECT value FROM json_each(?2))
            UNION SELECT memory_id FROM memory_cues
                WHERE cue IN (SELECT value FROM json_each(?3))
            UNION SELECT memory_id FROM memory_terms
                WHERE term IN (SELECT value FROM json_each(?4))
        )
        SELECT c.id, c.kind, c.summary, c.point, c.emotional_intensity, c.physical_intensity,
               c.remember_by_choice, c.recorded,
               max(c.emotional_intensity,c.physical_intensity,85*c.remember_by_choice) AS strength,
               max(0,(?5 - c.recorded)/86400.0) AS days, coalesce(o.shared, 0) AS overlap,
               (SELECT json_group_array(cue) FROM memory_cues WHERE memory_id=c.id) AS cues
        FROM candidates JOIN recall_cards c ON c.id=candidates.memory_id
        LEFT JOIN overlap o ON o.memory_id=c.id
        ORDER BY strength DESC, c.recorded DESC, c.rowid DESC"#,
    )?;
    let rows = stmt
        .query_map(
            params![terms_json, anchors_json, explicit_json, sensory_json, now],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)? != 0,
                    r.get::<_, Option<f64>>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, f64>(9)?,
                    r.get::<_, i64>(10)?,
                    r.get::<_, String>(11)?,
                ))
            },
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let mut matches: Vec<(bool, i64, Row, bool)> = Vec::new();
    for (id, kind, summary, point, emo, phys, rbc, recorded, strength, days, overlap, cues_json) in rows {
        let cues: Vec<String> = serde_json::from_str(&cues_json).unwrap_or_default();
        let requested = cues.iter().any(|c| explicit.contains(c));
        let sensed = sensory_cues
            .iter()
            .any(|sc| cues.iter().any(|c| c == sc && cue_occurs(sc, &summary.to_lowercase())));
        let exact = requested
            || sensed
            || cues.iter().any(|c| cue_occurs(c, &haystack.to_lowercase()));
        if exact || overlap >= 2 {
            matches.push((
                requested || sensed,
                overlap + if exact { 1 } else { 0 },
                Row {
                    id,
                    kind,
                    summary,
                    point,
                    emo,
                    phys,
                    rbc,
                    recorded,
                    strength,
                    days,
                },
                exact,
            ));
        }
    }
    matches.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).reverse());
    let mut result = Vec::new();
    for (_, _, row, exact) in matches.into_iter().take(limit) {
        let brief = !exact || (row.days >= RECENT_MEMORY_DAYS && row.strength < 80);
        let mut item = Map::new();
        item.insert("id".to_string(), json!(row.id));
        item.insert("kind".to_string(), json!(row.kind));
        item.insert("summary".to_string(), json!(if brief { row.point.clone() } else { row.summary }));
        item.insert("emotional_intensity".to_string(), json!(row.emo));
        item.insert("physical_intensity".to_string(), json!(row.phys));
        item.insert("remember_by_choice".to_string(), json!(row.rbc));
        item.insert("strength".to_string(), json!(row.strength));
        item.insert(
            "at".to_string(),
            match row.recorded {
                Some(ts) => json!(chrono::DateTime::<chrono::Utc>::from_timestamp(ts as i64, 0)
                    .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
                    .unwrap_or_default()),
                None => Json::Null,
            },
        );
        if brief {
            item.insert("detail".to_string(), json!("key_point"));
        }
        result.push(Json::Object(item));
    }
    Ok(result)
}

struct Row {
    id: String,
    kind: String,
    summary: String,
    point: String,
    emo: i64,
    phys: i64,
    rbc: bool,
    recorded: Option<f64>,
    strength: i64,
    days: f64,
}

/// use_notebook: write or read notebook entries.
pub fn use_notebook(db: &Connection, command: &Json, event_id: &str, at: &str) -> Result<Option<Json>> {
    let Some(cmd) = command.as_object() else {
        return Err(LoopError::invalid("notebook requires either write (note text) or read (search text)"));
    };
    let keys: HashSet<&String> = cmd.keys().collect();
    let write_set: HashSet<&str> = ["write"].into_iter().collect();
    let read_set: HashSet<&str> = ["read"].into_iter().collect();
    let key_strs: HashSet<&str> = keys.iter().map(|k| k.as_str()).collect();
    if key_strs != write_set && key_strs != read_set {
        return Err(LoopError::invalid("notebook requires either write (note text) or read (search text)"));
    }
    if let Some(note) = get_s(command, "write") {
        if note.trim().is_empty() || note.len() > 4000 {
            return Err(LoopError::invalid("Notebook entry must contain 1–4000 characters"));
        }
        db.execute("INSERT INTO notebook VALUES(?,?,?,?)", params![event_id, at, note, note.to_lowercase()])?;
        return Ok(None);
    }
    let query = get_s(command, "read")
        .ok_or_else(|| LoopError::invalid("Notebook search must be text of at most 200 characters"))?;
    if query.len() > 200 {
        return Err(LoopError::invalid("Notebook search must be text of at most 200 characters"));
    }
    let mut rows = db.prepare(
        "SELECT event_id,at,note FROM notebook WHERE instr(searchable,?)>0 ORDER BY at DESC,rowid DESC LIMIT 5",
    )?;
    let entries: Vec<Json> = rows
        .query_map(params![query.trim().to_lowercase()], |r| {
            Ok(json!({
                "event_id": r.get::<_, String>(0)?,
                "at": r.get::<_, String>(1)?,
                "note": r.get::<_, String>(2)?,
            }))
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(Some(json!({ "query": query, "entries": entries })))
}

/// compress_old_memories: gist old low-strength memories into key points.
///
/// The Python original stores zlib level-9 blobs in `memory_archive`; this
/// port stores a lossless `RAW1`-prefixed blob (swap in flate2 when the
/// dependency lands) so the archive round-trips exactly.
pub fn compress_old_memories(db: &Connection, at: Option<&str>, days: f64) -> Result<Json> {
    db.execute("CREATE TABLE IF NOT EXISTS memory_archive (memory_id TEXT PRIMARY KEY, compressed BLOB NOT NULL)", [])?;
    let now = match at {
        Some(a) => crate::parse_event_time_str(a)?.timestamp() as f64,
        None => crate::now_utc().timestamp() as f64,
    };
    let cutoff = now - days * 86400.0;
    let mut rows = db.prepare(
        "SELECT id, summary, recorded, emotional_intensity, physical_intensity, remember_by_choice FROM recall_cards WHERE recorded IS NOT NULL AND recorded < ?",
    )?;
    let collected: Vec<(String, String, i64, i64, i64)> = rows
        .query_map(params![cutoff], |r| Ok((r.get(0)?, r.get(1)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
        .collect::<std::result::Result<_, _>>()?;
    let candidates = collected.len() as i64;
    let mut compressed = 0i64;
    let mut bytes_saved = 0i64;
    let has_memories = db
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='memories'", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok();
    for (id, summary, emo, phys, rbc) in collected {
        let strength = emo.max(phys).max(85 * rbc);
        if strength >= 80 {
            continue;
        }
        let point = key_point(&summary, 160);
        if point == summary {
            continue;
        }
        let mut blob = b"RAW1".to_vec();
        blob.extend_from_slice(summary.as_bytes());
        db.execute("INSERT OR REPLACE INTO memory_archive VALUES (?, ?)", params![id, blob])?;
        db.execute("UPDATE recall_cards SET summary=?, point=? WHERE id=?", params![point, point, id])?;
        if has_memories {
            db.execute("UPDATE memories SET summary=? WHERE id=?", params![point, id])?;
        }
        bytes_saved += (summary.len() as i64 - point.len() as i64).max(0);
        compressed += 1;
    }
    Ok(json!({
        "candidates": candidates,
        "compressed": compressed,
        "bytes_saved": bytes_saved,
        "note": "Full text stays retrievable from memory_archive (zlib); run VACUUM after a backup to reclaim file space",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cue_occurs_word_boundaries() {
        assert!(cue_occurs("cat", "the cat sat"));
        assert!(!cue_occurs("cat", "concatenate"));
        assert!(cue_occurs("cat's", "the cat's toy"));
    }

    #[test]
    fn key_point_first_sentence() {
        assert_eq!(key_point("Hello world. More here.", 160), "Hello world.");
        let long = "word ".repeat(100);
        let point = key_point(&long, 20);
        assert!(point.ends_with('…'));
        assert!(point.len() <= 21);
    }

    #[test]
    fn content_terms_strips_stopwords_and_plurals() {
        let terms = content_terms("The cats were running through the house");
        assert!(terms.contains("cats")); // len < 5: no naive plural strip
        assert!(terms.contains("house"));
        assert!(terms.contains("the")); // "the" is not in the Python stopword list
        assert!(!terms.contains("were"));
        assert!(terms.contains("running"));
    }

    #[test]
    fn retention_and_intensity() {
        let entry = json!({"emotional_intensity": 70, "physical_intensity": 200, "remember_by_choice": "yes", "key_point": "  "});
        assert!(retention_fields(&entry).is_err());
        let entry = json!({"emotional_intensity": 70, "remember_by_choice": true, "key_point": "a point"});
        let fields = retention_fields(&entry).unwrap();
        assert_eq!(fields["emotional_intensity"], json!(70));
        assert_eq!(fields["remember_by_choice"], json!(true));
        let body = json!({"physical_pain": 30, "somatic_map": {"jaw": {"tension": 55}}});
        assert_eq!(physical_intensity(&body), 55);
    }
}
