//! The dispatcher routes [`MfpRequest`]s to registered tools and produces
//! [`MfpResponse`]s, forming the core of a model turn's tool-call loop.

use std::sync::Arc;
use std::time::Instant;

use crate::protocol::{MfpError, MfpErrorCode, MfpRegistry, MfpRequest, MfpResponse};
use crate::tools::MfpTool;

/// Routes MFP requests to tools held in an [`MfpRegistry`].
pub struct MfpDispatcher {
    registry: MfpRegistry,
}

impl MfpDispatcher {
    pub fn new(registry: MfpRegistry) -> Self {
        Self { registry }
    }

    /// Build a dispatcher from a list of tools, registering each in order.
    pub fn with_tools(tools: Vec<Arc<dyn MfpTool>>) -> Result<Self, MfpError> {
        let mut registry = MfpRegistry::new();
        for tool in tools {
            registry.register(tool)?;
        }
        Ok(Self::new(registry))
    }

    pub fn registry(&self) -> &MfpRegistry {
        &self.registry
    }

    /// Dispatch a single request. Never fails at the top level: tool lookup
    /// errors, unknown actions, and tool errors are all encoded as
    /// `MfpResponse { ok: false, .. }`.
    pub async fn dispatch(&self, request: MfpRequest) -> MfpResponse {
        let MfpRequest {
            id,
            tool,
            action,
            payload,
        } = request;
        let Some(handle) = self.registry.get(&tool) else {
            return MfpResponse::err(id, MfpError::unknown_tool(&tool));
        };
        if !handle.actions().iter().any(|a| a.name == action) {
            return MfpResponse::err(id, MfpError::unknown_action(&tool, &action));
        }
        match handle.call(&action, &payload).await {
            Ok(result) => MfpResponse::ok(id, result),
            Err(e) => MfpResponse::err(id, e),
        }
    }

    /// Convenience wrapper: parse a JSON request, dispatch it, and serialize
    /// the response back to JSON. Parse/serialize failures are returned as
    /// `Err` (they are protocol-level, not tool-level, failures).
    pub async fn dispatch_json(&self, request_json: &str) -> Result<String, MfpError> {
        let request: MfpRequest = serde_json::from_str(request_json).map_err(|e| {
            MfpError::new(
                MfpErrorCode::InvalidPayload,
                format!("request is not valid MFP JSON: {e}"),
            )
        })?;
        let response = self.dispatch(request).await;
        serde_json::to_string(&response)
            .map_err(|e| MfpError::new(MfpErrorCode::ToolFailure, e.to_string()))
    }

    /// Time a single dispatch, returning the response plus elapsed wall time.
    /// Useful for logging slow tools during a turn.
    pub async fn dispatch_timed(&self, request: MfpRequest) -> (MfpResponse, std::time::Duration) {
        let start = Instant::now();
        let response = self.dispatch(request).await;
        (response, start.elapsed())
    }

    /// Dispatch many requests sequentially, preserving order.
    pub async fn dispatch_all(&self, requests: Vec<MfpRequest>) -> Vec<MfpResponse> {
        let mut out = Vec::with_capacity(requests.len());
        for req in requests {
            out.push(self.dispatch(req).await);
        }
        out
    }
}

/// Build a dispatcher pre-registered with all mock tool backends.
/// Handy for tests and offline development.
pub fn mock_dispatcher() -> Result<MfpDispatcher, MfpError> {
    use crate::tools::{
        calendar::MockCalendar, imaging::MockImageGenerator, notifications::MockNotifier,
        tts_stt::MockSpeechEngine, web_search::MockWebSearcher,
    };
    MfpDispatcher::with_tools(vec![
        Arc::new(MockImageGenerator),
        Arc::new(MockWebSearcher),
        Arc::new(MockCalendar::new()),
        Arc::new(MockSpeechEngine),
        Arc::new(MockNotifier::new()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::imaging::MockImageGenerator;
    use crate::tools::web_search::MockWebSearcher;
    use serde_json::json;

    fn dispatcher() -> MfpDispatcher {
        MfpDispatcher::with_tools(vec![
            Arc::new(MockImageGenerator),
            Arc::new(MockWebSearcher),
        ])
        .unwrap()
    }

    #[tokio::test]
    async fn dispatches_to_registered_tool() {
        let d = dispatcher();
        let req = MfpRequest::new("web_search", "search", json!({"query": "rust", "max_results": 2}));
        let id = req.id;
        let resp = d.dispatch(req).await;
        assert!(resp.ok);
        assert_eq!(resp.request_id, id);
        assert_eq!(resp.result.unwrap()["hits"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn unknown_tool_returns_error_response() {
        let d = dispatcher();
        let req = MfpRequest::new("nope", "search", json!({}));
        let resp = d.dispatch(req).await;
        assert!(!resp.ok);
        assert_eq!(resp.error.unwrap().code, MfpErrorCode::UnknownTool);
    }

    #[tokio::test]
    async fn unknown_action_is_rejected_before_call() {
        let d = dispatcher();
        let req = MfpRequest::new("imaging", "teleport", json!({}));
        let resp = d.dispatch(req).await;
        assert!(!resp.ok);
        assert_eq!(resp.error.unwrap().code, MfpErrorCode::UnknownAction);
    }

    #[tokio::test]
    async fn tool_error_is_wrapped_not_raised() {
        let d = dispatcher();
        let req = MfpRequest::new("imaging", "generate", json!({"prompt": ""}));
        let resp = d.dispatch(req).await;
        assert!(!resp.ok);
        assert_eq!(resp.error.unwrap().code, MfpErrorCode::InvalidPayload);
    }

    #[tokio::test]
    async fn dispatch_json_roundtrip() {
        let d = dispatcher();
        let raw = r#"{"id":"00000000-0000-0000-0000-000000000001","tool":"web_search","action":"search","payload":{"query":"mfp"}}"#;
        let out = d.dispatch_json(raw).await.unwrap();
        let resp: MfpResponse = serde_json::from_str(&out).unwrap();
        assert!(resp.ok);
        assert_eq!(
            resp.request_id,
            uuid::Uuid::parse_str("00000000-0000-0000-0000-000000000001").unwrap()
        );
    }

    #[tokio::test]
    async fn dispatch_json_rejects_garbage() {
        let d = dispatcher();
        let err = d.dispatch_json("not json").await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        let err = d.dispatch_json(r#"{"tool":"x"}"#).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
    }

    #[tokio::test]
    async fn dispatch_all_preserves_order_and_ids() {
        let d = dispatcher();
        let reqs = vec![
            MfpRequest::new("imaging", "generate", json!({"prompt": "a"})),
            MfpRequest::new("missing", "x", json!({})),
            MfpRequest::new("web_search", "search", json!({"query": "b", "max_results": 1})),
        ];
        let ids: Vec<_> = reqs.iter().map(|r| r.id).collect();
        let resps = d.dispatch_all(reqs).await;
        assert_eq!(resps.len(), 3);
        for (resp, id) in resps.iter().zip(ids.iter()) {
            assert_eq!(&resp.request_id, id);
        }
        assert!(resps[0].ok);
        assert!(!resps[1].ok);
        assert!(resps[2].ok);
    }

    #[tokio::test]
    async fn dispatch_timed_returns_elapsed() {
        let d = dispatcher();
        let req = MfpRequest::new("web_search", "search", json!({"query": "t"}));
        let (resp, elapsed) = d.dispatch_timed(req).await;
        assert!(resp.ok);
        assert!(elapsed.as_nanos() > 0);
    }

    #[tokio::test]
    async fn with_tools_rejects_duplicate_names() {
        let res = MfpDispatcher::with_tools(vec![
            Arc::new(MockImageGenerator),
            Arc::new(MockImageGenerator),
        ]);
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn mock_dispatcher_has_core_tools() {
        let d = mock_dispatcher().unwrap();
        let names = d.registry().tool_names();
        for expected in ["calendar", "imaging", "notifications", "tts_stt", "web_search"] {
            assert!(names.contains(&expected), "missing tool {expected}");
        }
        // file_io needs a sandbox root, so it is not in the default mock set;
        // but specs should still be introspectable.
        let specs = d.registry().specs();
        assert_eq!(specs.len(), 5);
        assert!(specs.iter().all(|s| !s.actions.is_empty()));
    }
}
