//! External decider wire protocol v1 (newline-delimited JSON).
//!
//! Lets an external process (script, mock, or agent) supply one decision per
//! attempt behind the exact same `parse_decision_with_repairs`, validation,
//! resolve-aware retry loop, and `AttemptStats` used by HTTP and embedded
//! llama.cpp backends.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::slm_client::{ChatCompletionResult, ChatMessage, Timings, Usage};

pub const WIRE_PROTOCOL_NAME: &str = "threshold-decider";
pub const WIRE_PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_MAX_WIRE_LINE_BYTES: usize = 4 * 1024 * 1024; // 4 MiB

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WireError {
    #[error("wire version skew: expected {expected}, got {got}")]
    VersionSkew { expected: u32, got: u32 },
    #[error("wire protocol mismatch: expected {expected:?}, got {got:?}")]
    ProtocolMismatch { expected: String, got: String },
    #[error("wire malformed JSON: {0}")]
    MalformedJson(String),
    #[error("wire wrong request_id: expected {expected:?}, got {got:?}")]
    WrongRequestId { expected: String, got: String },
    #[error("wire wrong event_id: expected {expected:?}, got {got:?}")]
    WrongEventId { expected: String, got: String },
    #[error("wire response missing both decision and raw")]
    MissingPayload,
    #[error("wire response must contain exactly one of decision or raw, not both")]
    AmbiguousPayload,
    #[error("wire message exceeded max size of {max_bytes} bytes")]
    Oversized { max_bytes: usize },
    #[error("wire timeout after {0}ms")]
    Timeout(u64),
    #[error("wire pipe closed: {0}")]
    ClosedPipe(String),
}

impl WireError {
    pub fn reason_code(&self) -> &'static str {
        match self {
            WireError::VersionSkew { .. } => "wire_version_skew",
            WireError::ProtocolMismatch { .. } => "wire_protocol_mismatch",
            WireError::MalformedJson(_) => "wire_malformed_json",
            WireError::WrongRequestId { .. } => "wire_wrong_request_id",
            WireError::WrongEventId { .. } => "wire_wrong_event_id",
            WireError::MissingPayload => "wire_missing_payload",
            WireError::AmbiguousPayload => "wire_ambiguous_payload",
            WireError::Oversized { .. } => "wire_oversized",
            WireError::Timeout(_) => "wire_timeout",
            WireError::ClosedPipe(_) => "wire_closed_pipe",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WireHandshakeRequest {
    pub kind: String,
    pub protocol: String,
    pub version: u32,
}

impl Default for WireHandshakeRequest {
    fn default() -> Self {
        WireHandshakeRequest {
            kind: "handshake".to_string(),
            protocol: WIRE_PROTOCOL_NAME.to_string(),
            version: WIRE_PROTOCOL_VERSION,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WireHandshakeResponse {
    pub protocol: String,
    pub version: u32,
    pub decider: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

impl WireHandshakeResponse {
    pub fn validate(&self) -> Result<(), WireError> {
        if self.protocol != WIRE_PROTOCOL_NAME {
            return Err(WireError::ProtocolMismatch {
                expected: WIRE_PROTOCOL_NAME.to_string(),
                got: self.protocol.clone(),
            });
        }
        if self.version != WIRE_PROTOCOL_VERSION {
            return Err(WireError::VersionSkew {
                expected: WIRE_PROTOCOL_VERSION,
                got: self.version,
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireAttemptRequest {
    pub kind: String,
    pub protocol: String,
    pub version: u32,
    pub request_id: String,
    pub character_id: Option<String>,
    pub event_id: String,
    pub turn_type: String,
    pub attempt: i64,
    pub max_attempts: i64,
    pub deadline_ms: u64,
    pub packet: Value,
    pub messages: Vec<ChatMessage>,
    pub allowed_keys: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grammar: Option<String>,
    #[serde(default)]
    pub issues: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_output: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireAttemptResponse {
    pub request_id: String,
    pub event_id: String,
    #[serde(default)]
    pub decider: Option<String>,
    #[serde(default)]
    pub decision: Option<Value>,
    #[serde(default)]
    pub raw: Option<String>,
    #[serde(default)]
    pub finish_reason: Option<String>,
    #[serde(default)]
    pub usage: Option<Usage>,
    #[serde(default)]
    pub timings: Option<Timings>,
}

pub fn parse_wire_line<T: for<'de> Deserialize<'de>>(
    line: &str,
    max_bytes: usize,
) -> Result<T, WireError> {
    if line.len() > max_bytes {
        return Err(WireError::Oversized { max_bytes });
    }
    serde_json::from_str(line).map_err(|e| WireError::MalformedJson(e.to_string()))
}

impl WireAttemptResponse {
    /// Validate echoed IDs and payload exclusivity, converting into a standard
    /// `ChatCompletionResult` so external decisions pass through the exact same
    /// `parse_decision_with_repairs`, validation, and retry path.
    pub fn validate_and_into_result(
        self,
        expected_request_id: &str,
        expected_event_id: &str,
    ) -> Result<(ChatCompletionResult, Option<String>), WireError> {
        if self.request_id != expected_request_id {
            return Err(WireError::WrongRequestId {
                expected: expected_request_id.to_string(),
                got: self.request_id,
            });
        }
        if self.event_id != expected_event_id {
            return Err(WireError::WrongEventId {
                expected: expected_event_id.to_string(),
                got: self.event_id,
            });
        }
        let content = match (self.decision, self.raw) {
            (Some(_), Some(_)) => return Err(WireError::AmbiguousPayload),
            (None, None) => return Err(WireError::MissingPayload),
            (Some(obj), None) => serde_json::to_string(&obj)
                .map_err(|e| WireError::MalformedJson(e.to_string()))?,
            (None, Some(text)) => text,
        };
        Ok((
            ChatCompletionResult {
                content,
                finish_reason: self.finish_reason.or_else(|| Some("stop".to_string())),
                usage: self.usage,
                timings: self.timings,
            },
            self.decider,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn handshake_round_trips_and_rejects_version_skew() {
        let hs = WireHandshakeResponse {
            protocol: WIRE_PROTOCOL_NAME.to_string(),
            version: WIRE_PROTOCOL_VERSION,
            decider: "mock-scripted".to_string(),
            capabilities: vec!["decision".to_string()],
        };
        let line = serde_json::to_string(&hs).unwrap();
        let parsed: WireHandshakeResponse =
            parse_wire_line(&line, DEFAULT_MAX_WIRE_LINE_BYTES).unwrap();
        assert!(parsed.validate().is_ok());

        let bad = WireHandshakeResponse {
            version: 99,
            ..hs
        };
        assert_eq!(
            bad.validate().unwrap_err(),
            WireError::VersionSkew {
                expected: 1,
                got: 99
            }
        );
    }

    #[test]
    fn response_checks_ids_exclusivity_and_size() {
        let ok_line = r#"{"request_id":"r1","event_id":"e1","decider":"mock","decision":{"body_check":{"ate":false,"slept":false,"sensation":"none"}}}"#;
        let resp: WireAttemptResponse =
            parse_wire_line(ok_line, DEFAULT_MAX_WIRE_LINE_BYTES).unwrap();
        let (res, decider) = resp.validate_and_into_result("r1", "e1").unwrap();
        assert_eq!(decider.as_deref(), Some("mock"));
        assert!(res.content.contains("body_check"));
        assert!(res.usage.is_none(), "absent usage must stay None");

        let wrong_id: WireAttemptResponse = parse_wire_line(ok_line, 1024).unwrap();
        assert!(matches!(
            wrong_id.validate_and_into_result("r2", "e1").unwrap_err(),
            WireError::WrongRequestId { .. }
        ));

        let both = r#"{"request_id":"r1","event_id":"e1","decision":{},"raw":"{}"}"#;
        let resp_both: WireAttemptResponse = parse_wire_line(both, 1024).unwrap();
        assert_eq!(
            resp_both.validate_and_into_result("r1", "e1").unwrap_err(),
            WireError::AmbiguousPayload
        );

        let neither = r#"{"request_id":"r1","event_id":"e1"}"#;
        let resp_none: WireAttemptResponse = parse_wire_line(neither, 1024).unwrap();
        assert_eq!(
            resp_none.validate_and_into_result("r1", "e1").unwrap_err(),
            WireError::MissingPayload
        );

        assert!(matches!(
            parse_wire_line::<WireAttemptResponse>(ok_line, 10).unwrap_err(),
            WireError::Oversized { max_bytes: 10 }
        ));
    }

    #[test]
    fn retry_request_carries_issues_and_previous_output() {
        let req = WireAttemptRequest {
            kind: "attempt".to_string(),
            protocol: WIRE_PROTOCOL_NAME.to_string(),
            version: WIRE_PROTOCOL_VERSION,
            request_id: "r2".to_string(),
            character_id: Some("syn-1".to_string()),
            event_id: "e1".to_string(),
            turn_type: "Incoming".to_string(),
            attempt: 1,
            max_attempts: 3,
            deadline_ms: 5000,
            packet: json!({"event": {"id": "e1"}}),
            messages: vec![ChatMessage::user("hi")],
            allowed_keys: vec!["body_check".to_string(), "presentation".to_string()],
            grammar: None,
            issues: vec!["need_deferral.need must be sleep_debt, hunger, or fatigue".to_string()],
            previous_output: Some("{\"need_deferral\":{\"need\":\"bad\"}}".to_string()),
        };
        let encoded = serde_json::to_string(&req).unwrap();
        let decoded: WireAttemptRequest =
            parse_wire_line(&encoded, DEFAULT_MAX_WIRE_LINE_BYTES).unwrap();
        assert_eq!(decoded.issues.len(), 1);
        assert!(decoded.previous_output.is_some());
    }
}
