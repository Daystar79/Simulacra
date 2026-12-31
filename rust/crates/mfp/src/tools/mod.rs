//! Tool families exposed over MFP. Each module defines a domain trait plus a
//! deterministic mock implementation that also satisfies [`MfpTool`].

pub mod calendar;
pub mod file_io;
pub mod imaging;
pub mod notifications;
pub mod tts_stt;
pub mod web_search;

use async_trait::async_trait;
use serde_json::Value;

use crate::protocol::{ActionSpec, MfpError, ToolSpec};

/// Common interface for every MFP tool. Implementations must be cheap to
/// clone-handle (shared via `Arc`) and safe to call concurrently.
#[async_trait]
pub trait MfpTool: Send + Sync {
    /// Unique tool name used in [`crate::protocol::MfpRequest::tool`].
    fn name(&self) -> &str;

    /// Human-readable description (surfaced to the model).
    fn description(&self) -> &str;

    /// Actions this tool exposes, used for dispatch validation and introspection.
    fn actions(&self) -> Vec<ActionSpec>;

    /// Full introspection spec; default composes `name`/`description`/`actions`.
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.name().to_string(),
            description: self.description().to_string(),
            actions: self.actions(),
        }
    }

    /// Execute `action` with a JSON `payload`. Unknown actions must return
    /// [`crate::protocol::MfpErrorCode::UnknownAction`].
    async fn call(&self, action: &str, payload: &Value) -> Result<Value, MfpError>;

    /// Execute with the host-supplied turn identity. The default ignores it;
    /// tools that need identity (e.g. gated notifications) override this.
    /// Identity never arrives inside `payload`.
    async fn call_with_identity(
        &self,
        action: &str,
        payload: &Value,
        identity: Option<&crate::protocol::RequestIdentity>,
    ) -> Result<Value, MfpError> {
        self.call_with_identity_at(action, payload, identity, chrono::Utc::now()).await
    }

    /// Like [`MfpTool::call_with_identity`], with an explicit evaluation time
    /// (quiet hours and rate gates are judged at the turn's time, not wall now).
    async fn call_with_identity_at(
        &self,
        action: &str,
        payload: &Value,
        identity: Option<&crate::protocol::RequestIdentity>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<Value, MfpError> {
        let _ = (identity, now);
        self.call(action, payload).await
    }

    /// True for mock/stub backends. The dispatcher stamps their results with
    /// `_mock: true` so mock data can never pass as a direct observation.
    fn is_mock(&self) -> bool {
        false
    }
}

/// Extract a required string field from a payload object.
pub(crate) fn req_str<'a>(payload: &'a Value, key: &str) -> Result<&'a str, MfpError> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| MfpError::invalid_payload(format!("payload field '{key}' must be a string")))
}

/// Extract an optional string field from a payload object.
pub(crate) fn opt_str<'a>(payload: &'a Value, key: &str) -> Result<Option<&'a str>, MfpError> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(MfpError::invalid_payload(format!(
            "payload field '{key}' must be a string"
        ))),
    }
}

/// Extract a required unsigned integer field from a payload object.
/// Currently exercised by tests; kept for tool authors.
#[allow(dead_code)]
pub(crate) fn req_u64(payload: &Value, key: &str) -> Result<u64, MfpError> {
    payload
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| MfpError::invalid_payload(format!("payload field '{key}' must be a u64")))
}

/// Extract an optional unsigned integer field with a default.
pub(crate) fn opt_u64(payload: &Value, key: &str, default: u64) -> Result<u64, MfpError> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .ok_or_else(|| MfpError::invalid_payload(format!("payload field '{key}' must be a u64"))),
    }
}

/// Payload must be a JSON object for the helpers above to make sense.
pub(crate) fn ensure_object(payload: &Value) -> Result<(), MfpError> {
    if payload.is_object() || payload.is_null() {
        Ok(())
    } else {
        Err(MfpError::invalid_payload("payload must be a JSON object"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn req_str_ok_and_err() {
        let p = json!({"a": "x", "b": 3});
        assert_eq!(req_str(&p, "a").unwrap(), "x");
        assert!(req_str(&p, "b").is_err());
        assert!(req_str(&p, "missing").is_err());
    }

    #[test]
    fn opt_str_variants() {
        let p = json!({"a": "x", "b": null, "c": 1});
        assert_eq!(opt_str(&p, "a").unwrap(), Some("x"));
        assert_eq!(opt_str(&p, "b").unwrap(), None);
        assert_eq!(opt_str(&p, "missing").unwrap(), None);
        assert!(opt_str(&p, "c").is_err());
    }

    #[test]
    fn u64_helpers() {
        let p = json!({"n": 42, "big": 5, "s": "no"});
        assert_eq!(req_u64(&p, "n").unwrap(), 42);
        assert!(req_u64(&p, "s").is_err());
        assert!(req_u64(&p, "missing").is_err());
        assert_eq!(opt_u64(&p, "missing", 7).unwrap(), 7);
        assert_eq!(opt_u64(&p, "big", 7).unwrap(), 5);
        assert!(opt_u64(&p, "s", 7).is_err());
    }

    #[test]
    fn ensure_object_accepts_object_and_null() {
        assert!(ensure_object(&json!({})).is_ok());
        assert!(ensure_object(&Value::Null).is_ok());
        assert!(ensure_object(&json!([1])).is_err());
        assert!(ensure_object(&json!("x")).is_err());
    }
}
