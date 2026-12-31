//! Notifications tool. Ships [`MockNotifier`], an in-memory notifier that
//! records everything it "sends" (useful for tests and dry runs).

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::protocol::{ActionSpec, MfpError, MfpErrorCode};
use crate::tools::{ensure_object, req_str, MfpTool};

/// Delivery priority for a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    Normal,
    High,
    Urgent,
}

impl Priority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
            Priority::Urgent => "urgent",
        }
    }

    pub fn parse(s: &str) -> Option<Priority> {
        match s {
            "low" => Some(Priority::Low),
            "normal" => Some(Priority::Normal),
            "high" => Some(Priority::High),
            "urgent" => Some(Priority::Urgent),
            _ => None,
        }
    }
}

/// A notification that was sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub id: Uuid,
    pub title: String,
    pub body: String,
    pub priority: Priority,
    pub sent_at: DateTime<Utc>,
}

/// Receipt returned after a successful send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationReceipt {
    pub id: Uuid,
    pub delivered: bool,
    pub sent_at: DateTime<Utc>,
}

/// Domain interface for notification backends.
#[async_trait]
pub trait Notifier: Send + Sync {
    async fn send(
        &self,
        title: &str,
        body: &str,
        priority: Priority,
    ) -> Result<NotificationReceipt, MfpError>;
}

/// In-memory mock notifier: records every notification in `sent`.
pub struct MockNotifier {
    sent: Mutex<Vec<Notification>>,
}

impl MockNotifier {
    pub fn new() -> Self {
        Self {
            sent: Mutex::new(Vec::new()),
        }
    }

    /// Snapshot of everything sent so far (test/introspection helper).
    pub fn sent(&self) -> Vec<Notification> {
        self.sent.lock().unwrap().clone()
    }

    pub fn len(&self) -> usize {
        self.sent.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl Default for MockNotifier {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Notifier for MockNotifier {
    async fn send(
        &self,
        title: &str,
        body: &str,
        priority: Priority,
    ) -> Result<NotificationReceipt, MfpError> {
        if title.trim().is_empty() {
            return Err(MfpError::invalid_payload("title must not be empty"));
        }
        let now = Utc::now();
        let note = Notification {
            id: Uuid::new_v4(),
            title: title.to_string(),
            body: body.to_string(),
            priority,
            sent_at: now,
        };
        self.sent.lock().unwrap().push(note.clone());
        Ok(NotificationReceipt {
            id: note.id,
            delivered: true,
            sent_at: now,
        })
    }
}

/// The one sanctioned path to message a person: the host implements this over
/// the behavior gates (authorized contacts, quiet hours, rate limits, claim-once
/// delivery). D4: `notifications.send` routes through this channel or is not
/// model-callable at all — a raw tool would be a second, ungoverned path.
#[async_trait]
pub trait NotificationChannel: Send + Sync {
    /// Send `body` to the gated recipient. The identity comes from the host.
    /// Implementations must enforce the behavior gates and return their
    /// refusal codes (`QuietHours` / `RateLimited` / `Unauthorized`).
    async fn send_gated(
        &self,
        identity: &crate::protocol::RequestIdentity,
        title: &str,
        body: &str,
        priority: Priority,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<NotificationReceipt, MfpError>;
}

/// Notifications tool wired to a gated channel. Without a channel there is no
/// `send` action at all.
pub struct GatedNotifier {
    channel: Arc<dyn NotificationChannel>,
}

impl GatedNotifier {
    pub fn new(channel: Arc<dyn NotificationChannel>) -> Self {
        Self { channel }
    }
}

#[async_trait]
impl MfpTool for GatedNotifier {
    fn name(&self) -> &str {
        "notifications"
    }

    async fn call(&self, action: &str, _payload: &Value) -> Result<Value, MfpError> {
        // Without host-supplied identity there is no send; governed dispatch
        // always provides it via call_with_identity.
        Err(MfpError::unauthorized(format!(
            "notifications.{action} requires host-supplied turn identity"
        )))
    }

    fn description(&self) -> &str {
        "Send a notification through the behavior gates (contacts, quiet hours, claim-once)."
    }

    fn actions(&self) -> Vec<ActionSpec> {
        vec![ActionSpec::new("send", "Send a notification through the behavior gates.").side_effect().with_schema(json!({
            "required": ["title", "body"],
            "properties": {
                "title": {"type": "string"},
                "body": {"type": "string"},
                "priority": {"type": "string", "enum": ["low", "normal", "high", "urgent"]}
            }
        }))]
    }

    async fn call_with_identity_at(
        &self,
        action: &str,
        payload: &Value,
        identity: Option<&crate::protocol::RequestIdentity>,
        self_now: DateTime<Utc>,
    ) -> Result<Value, MfpError> {
        ensure_object(payload)?;
        match action {
            "send" => {
                let title = req_str(payload, "title")?;
                let body = req_str(payload, "body")?;
                let priority = match payload.get("priority") {
                    None | Some(Value::Null) => Priority::Normal,
                    Some(Value::String(s)) => Priority::parse(s).ok_or_else(|| {
                        MfpError::invalid_payload(format!(
                            "priority must be one of low|normal|high|urgent, got '{s}'"
                        ))
                    })?,
                    Some(_) => {
                        return Err(MfpError::invalid_payload("payload field 'priority' must be a string"))
                    }
                };
                let Some(identity) = identity else {
                    return Err(MfpError::unauthorized(
                        "notifications.send requires host-supplied turn identity",
                    ));
                };
                let receipt = self.channel.send_gated(identity, title, body, priority, self_now).await?;
                Ok(serde_json::to_value(receipt)
                    .map_err(|e| MfpError::new(MfpErrorCode::ToolFailure, e.to_string()))?)
            }
            other => Err(MfpError::unknown_action(self.name(), other)),
        }
    }
}

#[async_trait]
impl MfpTool for MockNotifier {
    fn is_mock(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "notifications"
    }

    fn description(&self) -> &str {
        "Send notifications (in-memory mock backend)."
    }

    fn actions(&self) -> Vec<ActionSpec> {
        vec![ActionSpec::new("send", "Send a notification.").side_effect().with_schema(json!({
            "required": ["title", "body"],
            "properties": {
                "title": {"type": "string"},
                "body": {"type": "string"},
                "priority": {"type": "string", "enum": ["low", "normal", "high", "urgent"]}
            }
        }))]
    }

    async fn call(&self, action: &str, payload: &Value) -> Result<Value, MfpError> {
        ensure_object(payload)?;
        match action {
            "send" => {
                let title = req_str(payload, "title")?;
                let body = req_str(payload, "body")?;
                let priority = match payload.get("priority") {
                    None | Some(Value::Null) => Priority::Normal,
                    Some(Value::String(s)) => Priority::parse(s).ok_or_else(|| {
                        MfpError::invalid_payload(format!(
                            "priority must be one of low|normal|high|urgent, got '{s}'"
                        ))
                    })?,
                    Some(_) => {
                        return Err(MfpError::invalid_payload("payload field 'priority' must be a string"))
                    }
                };
                let receipt = self.send(title, body, priority).await?;
                Ok(serde_json::to_value(receipt)
                    .map_err(|e| MfpError::new(MfpErrorCode::ToolFailure, e.to_string()))?)
            }
            other => Err(MfpError::unknown_action(self.name(), other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn send_records_notification() {
        let n = MockNotifier::new();
        assert!(n.is_empty());
        let r = n.send("hello", "body text", Priority::High).await.unwrap();
        assert!(r.delivered);
        assert_eq!(n.len(), 1);
        let sent = n.sent();
        assert_eq!(sent[0].title, "hello");
        assert_eq!(sent[0].body, "body text");
        assert_eq!(sent[0].priority, Priority::High);
        assert_eq!(sent[0].id, r.id);
    }

    #[tokio::test]
    async fn rejects_empty_title() {
        let n = MockNotifier::new();
        let err = n.send("  ", "b", Priority::Low).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        assert!(n.is_empty());
    }

    #[test]
    fn priority_roundtrip() {
        for p in [Priority::Low, Priority::Normal, Priority::High, Priority::Urgent] {
            assert_eq!(Priority::parse(p.as_str()), Some(p));
            let v = serde_json::to_value(p).unwrap();
            assert_eq!(serde_json::from_value::<Priority>(v).unwrap(), p);
        }
        assert_eq!(Priority::parse("nope"), None);
        assert!(Priority::Urgent > Priority::Normal);
    }

    #[tokio::test]
    async fn mfp_tool_send_action() {
        let tool = MockNotifier::new();
        assert_eq!(tool.name(), "notifications");
        let r = tool
            .call("send", &json!({"title": "t", "body": "b", "priority": "urgent"}))
            .await
            .unwrap();
        assert_eq!(r["delivered"], true);
        assert!(r["id"].is_string());
        assert_eq!(tool.len(), 1);
        assert_eq!(tool.sent()[0].priority, Priority::Urgent);

        // Default priority.
        tool.call("send", &json!({"title": "t2", "body": "b2"})).await.unwrap();
        assert_eq!(tool.sent()[1].priority, Priority::Normal);

        let err = tool.call("send", &json!({"title": "t", "body": "b", "priority": "mega"}))
            .await
            .unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        let err = tool.call("send", &json!({"body": "b"})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        let err = tool.call("push", &json!({})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::UnknownAction);
    }
}
