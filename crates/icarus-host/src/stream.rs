//! B9: the per-character memory stream. A day accumulates as deltas inside a
//! 64K ceiling (a ceiling, not a target): new events, threshold-crossing
//! sensations, and her last choice append; idle ticks that changed nothing
//! stay out; every turn ends with a compact current-state block so recency
//! wins. Retries append only the error against the warm cache — never a
//! re-prefilled packet. A working-set registry keyed by memory ID keeps a
//! repeatedly matched memory from being resent. Cold sets compact at sleep
//! (and midday only under real pressure); the morning reload starts a clean
//! stream after rebuilding the core.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
type Json = Value;
use rusqlite::OptionalExtension;
use std::collections::HashMap;

/// Default ceiling: 64K, treated as a ceiling rather than a target.
pub const DEFAULT_STREAM_CEILING_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "data")]
pub enum StreamEntry {
    Event(Value),
    Sensation(Value),
    Choice(Value),
    /// The current-state block. Only the newest one is kept; it always sits
    /// at the end of the stream.
    State(Value),
    /// A validation error appended against the warm cache on retry.
    Error(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StreamState {
    pub entries: Vec<StreamEntry>,
    /// memory ID -> set payload already present in the stream (B9b).
    pub working_set: HashMap<String, Value>,
    pub bytes: usize,
    /// last sleep epoch seen; a new epoch triggers the morning reload
    pub last_sleep_epoch: u64,
    /// how many stat turns have already been folded into this stream
    pub recorded_turns: usize,
}

impl StreamState {
    pub fn new() -> Self {
        Self::default()
    }

    fn recompute_bytes(&mut self) {
        self.bytes = self.entries.iter().map(|e| serde_json::to_string(e).unwrap_or_default().len()).sum();
    }

    /// B9a: append one turn's deltas. `changed` false means the idle tick
    /// changed nothing and must not enter the stream.
    pub fn append_turn(&mut self, event: &Value, sensations: Vec<Value>, choice: Option<Value>, current_state: Value, changed: bool) {
        if changed {
            self.entries.push(StreamEntry::Event(event.clone()));
            for s in sensations {
                self.entries.push(StreamEntry::Sensation(s));
            }
            if let Some(c) = choice {
                self.entries.push(StreamEntry::Choice(c));
            }
        }
        // the current-state block always ends the turn, superseding the last
        self.entries.retain(|e| !matches!(e, StreamEntry::State(_)));
        self.entries.push(StreamEntry::State(current_state));
        self.recompute_bytes();
    }

    /// B9a: a retry appends only the error; the packet is never resent.
    pub fn append_retry_error(&mut self, error: &str) {
        self.entries.push(StreamEntry::Error(error.to_string()));
        self.recompute_bytes();
    }

    /// B9b: returns true when the memory set must enter the stream (first
    /// match); false when it is already in the working set.
    pub fn note_memory_match(&mut self, memory_id: &str, set: Value) -> bool {
        if self.working_set.contains_key(memory_id) {
            return false;
        }
        self.working_set.insert(memory_id.to_string(), set);
        true
    }

    /// B9b: compact cold sets. At sleep always; midday only when the stream
    /// is under real pressure (past `trigger_bytes`).
    pub fn compact_cold_sets(&mut self, at_sleep: bool, trigger_bytes: usize) {
        if !at_sleep && self.bytes <= trigger_bytes {
            return;
        }
        // drop everything except the current-state block; the working set
        // survives so matched memories are not resent after compaction either
        self.entries.retain(|e| matches!(e, StreamEntry::State(_)));
        self.recompute_bytes();
    }

    /// B9b: morning reload — clean stream after the core rebuild.
    pub fn morning_reload(&mut self) {
        self.entries.clear();
        self.working_set.clear();
        self.bytes = 0;
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    pub fn from_json(v: &Value) -> Self {
        serde_json::from_value(v.clone()).unwrap_or_default()
    }
}

/// Persist/load the stream state in the character runtime database. The host
/// owns this table; the loop's schema is untouched.
pub fn load(conn: &rusqlite::Connection, character_id: &str) -> rusqlite::Result<StreamState> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS host_stream_state (character_id TEXT PRIMARY KEY, state TEXT NOT NULL);",
    )?;
    let row: Option<String> = conn
        .query_row(
            "SELECT state FROM host_stream_state WHERE character_id=?",
            [character_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(row
        .map(|s| StreamState::from_json(&serde_json::from_str(&s).unwrap_or(Value::Null)))
        .unwrap_or_default())
}

pub fn save(conn: &rusqlite::Connection, character_id: &str, state: &StreamState) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS host_stream_state (character_id TEXT PRIMARY KEY, state TEXT NOT NULL);",
    )?;
    let text = serde_json::to_string(&state.to_json()).unwrap_or_default();
    conn.execute(
        "INSERT INTO host_stream_state (character_id, state) VALUES (?, ?) ON CONFLICT(character_id) DO UPDATE SET state=excluded.state",
        rusqlite::params![character_id, text],
    )?;
    Ok(())
}

/// Threshold-crossing sensations worth appending (B9a): only cues that
/// crossed a band boundary this turn, read off the packet's pressing needs and
/// lived cues — never raw telemetry.
pub fn threshold_sensations(payload: &Value, prev: Option<&Value>) -> Vec<Value> {
    let needs = payload.pointer("/packet_tiers/must_respect/pressing_needs").cloned().unwrap_or(Value::Null);
    let mut out = Vec::new();
    if let Some(obj) = needs.as_object() {
        for (k, v) in obj {
            let now = v.as_f64().unwrap_or(0.0);
            let before = prev
                .and_then(|p| p.pointer(&format!("/packet_tiers/must_respect/pressing_needs/{k}")))
                .and_then(|p| p.as_f64())
                .unwrap_or(0.0);
            // crossing into the acute band (80+) or out of it is stream-worthy
            let crossed = (before < 80.0) != (now >= 80.0);
            if crossed {
                out.push(json!({"need": k, "now": now}));
            }
        }
    }
    out
}

/// Compact current-state block for the end of every turn (B9a): small, and
/// the only state in the stream — earlier state entries are superseded.
pub fn current_state_block(payload: &Value, decision: Option<&Value>) -> Value {
    let mut m = Map::new();
    if let Some(t) = payload.pointer("/tick/body_snapshot/activity").or_else(|| payload.pointer("/body/activity")) {
        m.insert("activity".to_string(), t.clone());
    }
    if let Some(cues) = payload.pointer("/body/lived_cues").or_else(|| payload.pointer("/tick/body_snapshot/lived_cues")) {
        m.insert("cues".to_string(), cues.clone());
    }
    if let Some(d) = decision {
        let mut choice = Map::new();
        for k in ["action", "outcome"] {
            if let Some(v) = d.get(k) {
                choice.insert(k.to_string(), v.clone());
            }
        }
        if let Some(p) = d.get("presentation") {
            choice.insert("presentation".to_string(), p.clone());
        }
        if !choice.is_empty() {
            m.insert("last_choice".to_string(), Json::Object(choice));
        }
    }
    Json::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload(hunger: f64, activity: &str) -> Value {
        json!({
            "event": {"id": "e1", "kind": "incoming"},
            "body": {"activity": activity, "lived_cues": ["Hunger is acute; the body insists."]},
            "packet_tiers": {"must_respect": {"pressing_needs": {"hunger": hunger}}},
            "tick": {"body_snapshot": {"activity": activity}},
        })
    }

    #[test]
    fn stream_appends_deltas_only_and_state_last() {
        let mut st = StreamState::new();
        let p = payload(82.0, "awake");
        st.append_turn(&p["event"], threshold_sensations(&p, None), Some(json!({"action": "eats"})), current_state_block(&p, Some(&json!({"action": "eats"}))), true);
        let after_first = st.entries.len();
        assert!(st.entries.last().unwrap().matches_state(), "current state ends the turn");

        // an idle tick that changed nothing enters nothing
        let idle = json!({"event": {"id": "idle:1", "kind": "idle"}, "packet_tiers": {"must_respect": {"pressing_needs": {"hunger": 82.0}}}});
        let before = st.entries.len();
        st.append_turn(&idle["event"], vec![], None, current_state_block(&idle, None), false);
        assert_eq!(st.entries.len(), before, "nothing-happened idle tick appends nothing; the state block is replaced in place");
        assert!(st.entries.last().unwrap().matches_state());
        assert!(after_first >= 3, "event + sensation + choice + state");
    }

    #[test]
    fn retry_appends_only_the_error() {
        let mut st = StreamState::new();
        let p = payload(10.0, "awake");
        st.append_turn(&p["event"], vec![], None, current_state_block(&p, None), true);
        let bytes_before = st.bytes;
        st.append_retry_error("Decision id mismatch");
        assert_eq!(st.entries.len(), 3, "event + state + one error");
        assert!(matches!(st.entries.last(), Some(StreamEntry::Error(_))));
        assert!(st.bytes > bytes_before, "error appended against the warm stream; no packet resent");
    }

    #[test]
    fn memory_matched_five_times_enters_once() {
        let mut st = StreamState::new();
        let set = json!({"id": "m1", "summary": "The argument"});
        let mut entered = 0;
        for _ in 0..5 {
            if st.note_memory_match("m1", set.clone()) {
                entered += 1;
            }
        }
        assert_eq!(entered, 1, "a repeatedly matched memory enters the stream once");
        assert_eq!(st.working_set.len(), 1);
    }

    #[test]
    fn sleep_reload_cleans_stream_and_midday_compaction_needs_pressure() {
        let mut st = StreamState::new();
        let p = payload(90.0, "awake");
        for i in 0..50 {
            let mut q = p.clone();
            q["event"]["id"] = json!(format!("e{i}"));
            st.append_turn(&q["event"], vec![json!({"need": "hunger", "now": 90.0})], Some(json!({"action": "waits"})), current_state_block(&q, None), true);
        }
        let chatty_bytes = st.bytes;
        // midday, below the trigger: no compaction at all
        let entries_before = st.entries.len();
        st.compact_cold_sets(false, usize::MAX);
        assert_eq!(st.entries.len(), entries_before, "no emergency midday compaction below the trigger");
        // under real pressure (past the trigger): compact to the state block
        st.compact_cold_sets(false, 100);
        assert!(st.entries.iter().all(|e| matches!(e, StreamEntry::State(_))));
        assert!(st.bytes < chatty_bytes, "compaction shrank the stream: {chatty_bytes} -> {}", st.bytes);
        // sleep: always compact, and morning reload starts clean
        st.morning_reload();
        assert!(st.entries.is_empty() && st.working_set.is_empty() && st.bytes == 0);
        eprintln!("B9 chatty 50-turn day: {chatty_bytes} bytes vs 64K ceiling {}", DEFAULT_STREAM_CEILING_BYTES);
        assert!(chatty_bytes < DEFAULT_STREAM_CEILING_BYTES, "a chatty simulated day fits the ceiling");
    }

    impl StreamEntry {
        fn matches_state(&self) -> bool {
            matches!(self, StreamEntry::State(_))
        }
    }
}
