//! Wire types for the Model Function Protocol: requests, responses, errors,
//! tool specs, and the registry that maps tool names to tool handles.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::tools::MfpTool;

/// Stable machine-readable error codes returned inside [`MfpResponse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MfpErrorCode {
    /// The request named a tool that is not registered.
    UnknownTool,
    /// The tool is registered but does not expose the requested action.
    UnknownAction,
    /// The payload failed validation (missing field, wrong type, ...).
    InvalidPayload,
    /// The tool ran but failed internally.
    ToolFailure,
    /// A sandboxed tool refused the operation (e.g. path escapes the root).
    SandboxViolation,
    /// The addressed entity (file, event, notification, ...) does not exist.
    NotFound,
    /// The request's host-supplied identity has no grant for this tool/action
    /// (default deny), or no identity was supplied to a governed dispatcher.
    Unauthorized,
    /// The grant exists but the recipient's quiet hours cover the current time.
    QuietHours,
    /// The grant's rate limit for this tool/action is exhausted.
    RateLimited,
    /// The tool did not finish within the dispatcher's timeout; the turn is intact.
    Timeout,
}

/// Error payload carried by a failed [`MfpResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Error)]
#[error("{code:?}: {message}")]
pub struct MfpError {
    pub code: MfpErrorCode,
    pub message: String,
}

impl MfpError {
    pub fn new(code: MfpErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn unknown_tool(tool: &str) -> Self {
        Self::new(
            MfpErrorCode::UnknownTool,
            format!("no tool registered under name '{tool}'"),
        )
    }

    pub fn unknown_action(tool: &str, action: &str) -> Self {
        Self::new(
            MfpErrorCode::UnknownAction,
            format!("tool '{tool}' has no action '{action}'"),
        )
    }

    pub fn invalid_payload(message: impl Into<String>) -> Self {
        Self::new(MfpErrorCode::InvalidPayload, message)
    }

    pub fn tool_failure(message: impl Into<String>) -> Self {
        Self::new(MfpErrorCode::ToolFailure, message)
    }

    pub fn sandbox_violation(message: impl Into<String>) -> Self {
        Self::new(MfpErrorCode::SandboxViolation, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(MfpErrorCode::NotFound, message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(MfpErrorCode::Unauthorized, message)
    }

    pub fn quiet_hours(message: impl Into<String>) -> Self {
        Self::new(MfpErrorCode::QuietHours, message)
    }

    pub fn rate_limited(message: impl Into<String>) -> Self {
        Self::new(MfpErrorCode::RateLimited, message)
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self::new(MfpErrorCode::Timeout, message)
    }
}

/// Host-supplied identity of the turn a request belongs to. The dispatcher
/// only trusts this channel: identity fields inside the request payload are
/// stripped before the tool ever sees them, so a model cannot spoof whose
/// room it is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestIdentity {
    pub character_id: String,
    #[serde(default)]
    pub event_id: Option<String>,
    #[serde(default)]
    pub turn_id: Option<String>,
}

impl RequestIdentity {
    pub fn new(character_id: impl Into<String>) -> Self {
        Self {
            character_id: character_id.into(),
            event_id: None,
            turn_id: None,
        }
    }

    pub fn with_event(mut self, event_id: impl Into<String>) -> Self {
        self.event_id = Some(event_id.into());
        self
    }

    pub fn with_turn(mut self, turn_id: impl Into<String>) -> Self {
        self.turn_id = Some(turn_id.into());
        self
    }
}

/// A single tool invocation requested by the model during a turn.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MfpRequest {
    /// Unique id of this request; echoed back in the response. For side-effecting
    /// actions this doubles as the idempotency key.
    pub id: Uuid,
    /// Name of the registered tool to invoke (e.g. `"imaging"`).
    pub tool: String,
    /// Action within the tool (e.g. `"generate"`, `"search"`).
    pub action: String,
    /// Free-form JSON payload; each action defines its expected shape.
    #[serde(default)]
    pub payload: serde_json::Value,
    /// Optional identity on the wire. Governed dispatch overwrites this from
    /// the host-supplied [`RequestIdentity`]; values arriving inside `payload`
    /// are stripped before the tool runs. Never trust model-supplied identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<RequestIdentity>,
}

impl MfpRequest {
    pub fn new(tool: impl Into<String>, action: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            id: Uuid::new_v4(),
            tool: tool.into(),
            action: action.into(),
            payload,
            context: None,
        }
    }
}

/// Outcome of dispatching an [`MfpRequest`]. Exactly one of `result` / `error`
/// is set, mirrored by `ok`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MfpResponse {
    pub request_id: Uuid,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub result: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub error: Option<MfpError>,
}

impl MfpResponse {
    pub fn ok(request_id: Uuid, result: serde_json::Value) -> Self {
        Self {
            request_id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(request_id: Uuid, error: MfpError) -> Self {
        Self {
            request_id,
            ok: false,
            result: None,
            error: Some(error),
        }
    }
}

/// Description of one action a tool exposes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionSpec {
    pub name: String,
    pub description: String,
    /// JSON-Schema-ish description of the expected payload (informational).
    #[serde(default)]
    pub payload_schema: serde_json::Value,
    /// True when the action mutates outside state (send, write, delete...).
    /// Side-effecting actions are queued and only executed after the turn's
    /// decision is accepted (see the provenance ledger).
    #[serde(default)]
    pub side_effect: bool,
}

impl ActionSpec {
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            payload_schema: serde_json::Value::Object(Default::default()),
            side_effect: false,
        }
    }

    /// Mark this action as side-effecting (queued until acceptance).
    pub fn side_effect(mut self) -> Self {
        self.side_effect = true;
        self
    }

    pub fn with_schema(mut self, schema: serde_json::Value) -> Self {
        self.payload_schema = schema;
        self
    }
}

/// Introspection record describing a registered tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub actions: Vec<ActionSpec>,
}

/// Registry mapping tool names to shared tool handles.
#[derive(Default)]
pub struct MfpRegistry {
    tools: HashMap<String, Arc<dyn MfpTool>>,
}

impl MfpRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a tool under its `name()`. Fails if the name is taken.
    pub fn register(&mut self, tool: Arc<dyn MfpTool>) -> Result<(), MfpError> {
        let name = tool.name().to_string();
        if self.tools.contains_key(&name) {
            return Err(MfpError::new(
                MfpErrorCode::ToolFailure,
                format!("tool '{name}' is already registered"),
            ));
        }
        self.tools.insert(name, tool);
        Ok(())
    }

    /// Look up a tool by name.
    pub fn get(&self, name: &str) -> Option<Arc<dyn MfpTool>> {
        self.tools.get(name).cloned()
    }

    pub fn contains(&self, name: &str) -> bool {
        self.tools.contains_key(name)
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    /// Sorted list of registered tool names.
    pub fn tool_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.tools.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
    }

    /// Specs for every registered tool, sorted by name.
    pub fn specs(&self) -> Vec<ToolSpec> {
        let mut specs: Vec<ToolSpec> = self.tools.values().map(|t| t.spec()).collect();
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        specs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct DummyTool;

    #[async_trait::async_trait]
    impl MfpTool for DummyTool {
        fn name(&self) -> &str {
            "dummy"
        }
        fn description(&self) -> &str {
            "test dummy"
        }
        fn actions(&self) -> Vec<ActionSpec> {
            vec![ActionSpec::new("ping", "pong")]
        }
        async fn call(
            &self,
            action: &str,
            _payload: &serde_json::Value,
        ) -> Result<serde_json::Value, MfpError> {
            if action == "ping" {
                Ok(json!({"pong": true}))
            } else {
                Err(MfpError::unknown_action("dummy", action))
            }
        }
    }

    #[test]
    fn request_new_assigns_unique_ids() {
        let a = MfpRequest::new("t", "a", json!({}));
        let b = MfpRequest::new("t", "a", json!({}));
        assert_ne!(a.id, b.id);
        assert_eq!(a.tool, "t");
        assert_eq!(a.action, "a");
    }

    #[test]
    fn request_payload_defaults_to_null() {
        let raw = r#"{"id":"00000000-0000-0000-0000-000000000000","tool":"t","action":"a"}"#;
        let req: MfpRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.payload, serde_json::Value::Null);
    }

    #[test]
    fn response_ok_and_err_are_exclusive() {
        let id = Uuid::new_v4();
        let ok = MfpResponse::ok(id, json!(1));
        assert!(ok.ok);
        assert_eq!(ok.result, Some(json!(1)));
        assert!(ok.error.is_none());

        let err = MfpResponse::err(id, MfpError::not_found("gone"));
        assert!(!err.ok);
        assert!(err.result.is_none());
        assert_eq!(err.error.unwrap().code, MfpErrorCode::NotFound);
    }

    #[test]
    fn response_serializes_compactly_when_fields_absent() {
        let id = Uuid::new_v4();
        let err = MfpResponse::err(id, MfpError::unknown_tool("nope"));
        let s = serde_json::to_string(&err).unwrap();
        assert!(!s.contains("result"));
        assert!(s.contains("unknown_tool"));
    }

    #[test]
    fn registry_register_get_and_duplicate() {
        let mut reg = MfpRegistry::new();
        assert!(reg.is_empty());
        reg.register(Arc::new(DummyTool)).unwrap();
        assert_eq!(reg.len(), 1);
        assert!(reg.contains("dummy"));
        assert!(reg.get("dummy").is_some());
        assert!(reg.get("missing").is_none());

        let dup = reg.register(Arc::new(DummyTool));
        assert!(dup.is_err());
    }

    #[test]
    fn registry_names_and_specs_sorted() {
        struct Named(&'static str);
        #[async_trait::async_trait]
        impl MfpTool for Named {
            fn name(&self) -> &str {
                self.0
            }
            fn description(&self) -> &str {
                "n"
            }
            fn actions(&self) -> Vec<ActionSpec> {
                vec![]
            }
            async fn call(
                &self,
                _action: &str,
                _payload: &serde_json::Value,
            ) -> Result<serde_json::Value, MfpError> {
                Ok(serde_json::Value::Null)
            }
        }
        let mut reg = MfpRegistry::new();
        reg.register(Arc::new(Named("zeta"))).unwrap();
        reg.register(Arc::new(Named("alpha"))).unwrap();
        assert_eq!(reg.tool_names(), vec!["alpha", "zeta"]);
        let specs = reg.specs();
        assert_eq!(specs[0].name, "alpha");
        assert_eq!(specs[1].name, "zeta");
    }

    #[test]
    fn error_display_and_constructors() {
        let e = MfpError::unknown_tool("x");
        assert_eq!(e.code, MfpErrorCode::UnknownTool);
        assert!(e.to_string().contains("UnknownTool"));
        assert_eq!(
            MfpError::sandbox_violation("escape").code,
            MfpErrorCode::SandboxViolation
        );
    }

    #[test]
    fn action_spec_builder() {
        let a = ActionSpec::new("generate", "gen an image").with_schema(json!({"type":"object"}));
        assert_eq!(a.payload_schema, json!({"type":"object"}));
        let b = ActionSpec::new("x", "y");
        assert_eq!(b.payload_schema, json!({}));
    }
}
