//! Calendar tool. Ships [`MockCalendar`], an in-memory calendar backend.

use std::sync::Mutex;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::protocol::{ActionSpec, MfpError, MfpErrorCode};
use crate::tools::{ensure_object, opt_str, req_str, MfpTool};

/// A calendar event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub id: Uuid,
    pub title: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub description: Option<String>,
}

/// Domain interface for calendar backends.
#[async_trait]
pub trait CalendarBackend: Send + Sync {
    async fn list_events(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<CalendarEvent>, MfpError>;
    async fn create_event(
        &self,
        title: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        description: Option<&str>,
    ) -> Result<CalendarEvent, MfpError>;
    async fn delete_event(&self, id: Uuid) -> Result<(), MfpError>;
}

/// In-memory mock calendar.
pub struct MockCalendar {
    events: Mutex<Vec<CalendarEvent>>,
}

impl MockCalendar {
    pub fn new() -> Self {
        Self {
            events: Mutex::new(Vec::new()),
        }
    }

    /// Number of stored events (test/introspection helper).
    pub fn len(&self) -> usize {
        self.events.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Default for MockCalendar {
    fn default() -> Self {
        Self::new()
    }
}

/// Parse an RFC 3339 timestamp from a payload field.
fn parse_ts(payload: &Value, key: &str) -> Result<DateTime<Utc>, MfpError> {
    let raw = req_str(payload, key)?;
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|_| MfpError::invalid_payload(format!("field '{key}' must be an RFC 3339 timestamp, got '{raw}'")))
}

#[async_trait]
impl CalendarBackend for MockCalendar {
    async fn list_events(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<CalendarEvent>, MfpError> {
        if to < from {
            return Err(MfpError::invalid_payload("'to' must not be before 'from'"));
        }
        let events = self.events.lock().unwrap();
        let mut hits: Vec<CalendarEvent> = events
            .iter()
            .filter(|e| e.start < to && e.end > from)
            .cloned()
            .collect();
        hits.sort_by(|a, b| a.start.cmp(&b.start));
        Ok(hits)
    }

    async fn create_event(
        &self,
        title: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        description: Option<&str>,
    ) -> Result<CalendarEvent, MfpError> {
        if title.trim().is_empty() {
            return Err(MfpError::invalid_payload("title must not be empty"));
        }
        if end <= start {
            return Err(MfpError::invalid_payload("event end must be after start"));
        }
        let event = CalendarEvent {
            id: Uuid::new_v4(),
            title: title.to_string(),
            start,
            end,
            description: description.map(str::to_string),
        };
        self.events.lock().unwrap().push(event.clone());
        Ok(event)
    }

    async fn delete_event(&self, id: Uuid) -> Result<(), MfpError> {
        let mut events = self.events.lock().unwrap();
        let before = events.len();
        events.retain(|e| e.id != id);
        if events.len() == before {
            return Err(MfpError::not_found(format!("no calendar event with id {id}")));
        }
        Ok(())
    }
}

#[async_trait]
impl MfpTool for MockCalendar {
    fn is_mock(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "calendar"
    }

    fn description(&self) -> &str {
        "Calendar events (in-memory mock backend)."
    }

    fn actions(&self) -> Vec<ActionSpec> {
        vec![
            ActionSpec::new("list", "List events overlapping [from, to).").with_schema(json!({
                "required": ["from", "to"],
                "properties": {"from": {"type": "string", "format": "date-time"}, "to": {"type": "string", "format": "date-time"}}
            })),
            ActionSpec::new("create", "Create an event.").side_effect().with_schema(json!({
                "required": ["title", "start", "end"],
                "properties": {"title": {"type": "string"}, "start": {"type": "string"}, "end": {"type": "string"}, "description": {"type": "string"}}
            })),
            ActionSpec::new("delete", "Delete an event by id.").with_schema(json!({"required": ["id"]})),
        ]
    }

    async fn call(&self, action: &str, payload: &Value) -> Result<Value, MfpError> {
        ensure_object(payload)?;
        match action {
            "list" => {
                let from = parse_ts(payload, "from")?;
                let to = parse_ts(payload, "to")?;
                let events = self.list_events(from, to).await?;
                Ok(json!({"events": events}))
            }
            "create" => {
                let title = req_str(payload, "title")?;
                let start = parse_ts(payload, "start")?;
                let end = parse_ts(payload, "end")?;
                let description = opt_str(payload, "description")?;
                let event = self.create_event(title, start, end, description).await?;
                Ok(serde_json::to_value(event)
                    .map_err(|e| MfpError::new(MfpErrorCode::ToolFailure, e.to_string()))?)
            }
            "delete" => {
                let id_raw = req_str(payload, "id")?;
                let id = Uuid::parse_str(id_raw).map_err(|_| {
                    MfpError::invalid_payload(format!("field 'id' must be a UUID, got '{id_raw}'"))
                })?;
                self.delete_event(id).await?;
                Ok(json!({"id": id, "deleted": true}))
            }
            other => Err(MfpError::unknown_action(self.name(), other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn ts(hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2025, 1, 10, hour, 0, 0).unwrap()
    }

    #[tokio::test]
    async fn create_list_delete_flow() {
        let cal = MockCalendar::new();
        assert!(cal.is_empty());
        let e1 = cal
            .create_event("standup", ts(9), ts(10), Some("daily"))
            .await
            .unwrap();
        let e2 = cal.create_event("lunch", ts(12), ts(13), None).await.unwrap();
        assert_eq!(cal.len(), 2);

        // Window 8..11 overlaps only e1.
        let hits = cal.list_events(ts(8), ts(11)).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, e1.id);
        assert_eq!(hits[0].description.as_deref(), Some("daily"));

        // Wide window returns both, sorted by start.
        let all = cal.list_events(ts(0), ts(23)).await.unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].id, e1.id);
        assert_eq!(all[1].id, e2.id);

        cal.delete_event(e1.id).await.unwrap();
        assert_eq!(cal.len(), 1);
        let err = cal.delete_event(e1.id).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::NotFound);
    }

    #[tokio::test]
    async fn validates_events() {
        let cal = MockCalendar::new();
        assert_eq!(
            cal.create_event(" ", ts(9), ts(10), None).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
        assert_eq!(
            cal.create_event("x", ts(10), ts(9), None).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
        assert_eq!(
            cal.list_events(ts(10), ts(9)).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
    }

    #[tokio::test]
    async fn mfp_tool_actions_end_to_end() {
        let tool = MockCalendar::new();
        assert_eq!(tool.name(), "calendar");
        let created = tool
            .call(
                "create",
                &json!({
                    "title": "dentist",
                    "start": "2025-03-01T14:00:00Z",
                    "end": "2025-03-01T15:00:00Z",
                    "description": "checkup"
                }),
            )
            .await
            .unwrap();
        let id = created["id"].as_str().unwrap().to_string();
        assert_eq!(created["title"], "dentist");

        let listed = tool
            .call(
                "list",
                &json!({"from": "2025-03-01T00:00:00Z", "to": "2025-03-02T00:00:00Z"}),
            )
            .await
            .unwrap();
        assert_eq!(listed["events"].as_array().unwrap().len(), 1);

        let deleted = tool.call("delete", &json!({"id": id})).await.unwrap();
        assert_eq!(deleted["deleted"], true);
        assert!(tool.is_empty());

        let err = tool.call("list", &json!({"from": "nope", "to": "2025-03-02T00:00:00Z"}))
            .await
            .unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        let err = tool.call("delete", &json!({"id": "not-a-uuid"})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        let err = tool.call("sync", &json!({})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::UnknownAction);
    }

    #[test]
    fn event_serializes_without_description() {
        let e = CalendarEvent {
            id: Uuid::new_v4(),
            title: "t".into(),
            start: Utc::now(),
            end: Utc::now() + Duration::hours(1),
            description: None,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert!(v.get("description").is_none());
    }
}
