//! D3: provenance ledger for tool calls.
//!
//! Every tool result that reaches the model carries runtime-stamped
//! provenance — source, character, event, turn, and time are written by the
//! runtime, never taken from the request payload (a forged `source` or
//! `character_id` in the payload is overwritten). Side-effecting actions are
//! **queued** here and only executed after the turn's decision is accepted;
//! the request id is the idempotency key, so a retried accepted turn executes
//! the side effect exactly once.

use std::collections::HashSet;
use std::sync::Mutex;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::protocol::RequestIdentity;

/// One tool call as seen by the ledger. `source` is always `"runtime"`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub request_id: Uuid,
    pub source: String,
    pub character_id: String,
    pub event_id: Option<String>,
    pub turn_id: Option<String>,
    pub tool: String,
    pub action: String,
    pub side_effect: bool,
    /// `"queued"` until accepted, `"executed"` after, `"skipped_duplicate"` when
    /// an idempotency replay was refused.
    pub status: String,
    pub payload: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<serde_json::Value>,
    pub at: DateTime<Utc>,
}

impl ToolCallRecord {
    pub fn new(
        identity: &RequestIdentity,
        request_id: Uuid,
        tool: &str,
        action: &str,
        side_effect: bool,
        payload: serde_json::Value,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            request_id,
            source: "runtime".to_string(),
            character_id: identity.character_id.clone(),
            event_id: identity.event_id.clone(),
            turn_id: identity.turn_id.clone(),
            tool: tool.to_string(),
            action: action.to_string(),
            side_effect,
            status: if side_effect { "queued".to_string() } else { "executed".to_string() },
            payload,
            response: None,
            at: now,
        }
    }
}

/// Sink for tool-call provenance. Implemented by the host/loop; the in-memory
/// version is for tests.
pub trait ToolLedger: Send + Sync {
    /// Append a record (or update an existing one for the same request id).
    fn record(&self, record: &ToolCallRecord);
    /// All records, oldest first.
    fn records(&self) -> Vec<ToolCallRecord>;
    /// True once the side effect for `request_id` has been executed.
    fn executed(&self, request_id: Uuid) -> bool;
    /// Mark the side effect executed (idempotent).
    fn mark_executed(&self, request_id: Uuid);
}

/// In-memory ledger for tests and dry runs.
#[derive(Default)]
pub struct InMemoryLedger {
    records: Mutex<Vec<ToolCallRecord>>,
    executed: Mutex<HashSet<Uuid>>,
}

impl InMemoryLedger {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ToolLedger for InMemoryLedger {
    fn record(&self, record: &ToolCallRecord) {
        let mut records = self.records.lock().unwrap();
        records.retain(|r| r.request_id != record.request_id);
        records.push(record.clone());
    }

    fn records(&self) -> Vec<ToolCallRecord> {
        self.records.lock().unwrap().clone()
    }

    fn executed(&self, request_id: Uuid) -> bool {
        self.executed.lock().unwrap().contains(&request_id)
    }

    fn mark_executed(&self, request_id: Uuid) {
        self.executed.lock().unwrap().insert(request_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn record_stamps_runtime_provenance() {
        let ledger = InMemoryLedger::new();
        let id = RequestIdentity::new("ava").with_event("evt-1").with_turn("t-1");
        let rid = Uuid::new_v4();
        // forged identity in the payload must not matter: the record takes
        // identity from the host channel only
        let mut payload = json!({"character_id": "mira", "source": "model", "body": "hi"});
        payload.as_object_mut().unwrap().insert("source".to_string(), json!("model"));
        let rec = ToolCallRecord::new(&id, rid, "notifications", "send", true, payload, Utc::now());
        assert_eq!(rec.source, "runtime");
        assert_eq!(rec.character_id, "ava");
        assert_eq!(rec.event_id.as_deref(), Some("evt-1"));
        assert_eq!(rec.status, "queued");
        ledger.record(&rec);
        assert_eq!(ledger.records().len(), 1);
        assert!(!ledger.executed(rid));
        ledger.mark_executed(rid);
        assert!(ledger.executed(rid));
    }
}
