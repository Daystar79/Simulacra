//! The dispatcher routes [`MfpRequest`]s to registered tools and produces
//! [`MfpResponse`]s, forming the core of a model turn's tool-call loop.
//!
//! D1/D2/D3 policy: a governed dispatcher holds a [`GrantPolicy`] (default
//! deny), enforces quiet hours and rate limits with distinct error codes,
//! stamps runtime provenance through a [`ToolLedger`], queues side-effecting
//! actions until acceptance (idempotent by request id), wraps every call in a
//! timeout, and marks mock results so they can't pass as real observation.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use crate::policy::{ActionGrant, GrantPolicy};
use crate::protocol::{
    MfpError, MfpErrorCode, MfpRegistry, MfpRequest, MfpResponse, RequestIdentity,
};
use crate::provenance::{ToolCallRecord, ToolLedger};
use crate::tools::MfpTool;

/// Keys stripped from the payload before a tool sees it: identity is
/// host-supplied only and must never be model-spoofable from the payload.
const STRIPPED_PAYLOAD_KEYS: &[&str] = &["character_id", "event_id", "turn_id", "source", "provenance"];

/// Routes MFP requests to tools held in an [`MfpRegistry`].
pub struct MfpDispatcher {
    registry: MfpRegistry,
    policy: Option<GrantPolicy>,
    timeout: Option<Duration>,
    ledger: Option<Arc<dyn ToolLedger>>,
    /// (character, tool, action) -> call timestamps for rate limiting.
    rate_state: Mutex<HashMap<(String, String, String), VecDeque<DateTime<Utc>>>>,
}

impl MfpDispatcher {
    pub fn new(registry: MfpRegistry) -> Self {
        Self {
            registry,
            policy: None,
            timeout: None,
            ledger: None,
            rate_state: Mutex::new(HashMap::new()),
        }
    }

    /// Build a dispatcher from a list of tools, registering each in order.
    pub fn with_tools(tools: Vec<Arc<dyn MfpTool>>) -> Result<Self, MfpError> {
        let mut registry = MfpRegistry::new();
        for tool in tools {
            registry.register(tool)?;
        }
        Ok(Self::new(registry))
    }

    /// Attach the host-supplied grant policy. Once set, every dispatch must
    /// carry a host-supplied identity (`dispatch_as`); bare `dispatch` refuses
    /// with `Unauthorized`.
    pub fn with_policy(mut self, policy: GrantPolicy) -> Self {
        self.policy = Some(policy);
        self
    }

    pub fn set_policy(&mut self, policy: GrantPolicy) {
        self.policy = Some(policy);
    }

    /// Per-call timeout for tool execution. On elapse the response is a
    /// `Timeout` error and the turn continues.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = Some(timeout);
    }

    /// Attach the provenance ledger. With a ledger, read-only calls are
    /// recorded with runtime-stamped provenance and side-effecting actions are
    /// queued (not executed) until `execute_accepted` runs them.
    pub fn with_ledger(mut self, ledger: Arc<dyn ToolLedger>) -> Self {
        self.ledger = Some(ledger);
        self
    }

    pub fn registry(&self) -> &MfpRegistry {
        &self.registry
    }

    /// Dispatch a single request. Legacy/unauthenticated path: only valid when
    /// no grant policy is attached. Never fails at the top level: tool lookup
    /// errors, unknown actions, and tool errors are all encoded as
    /// `MfpResponse { ok: false, .. }`.
    pub async fn dispatch(&self, request: MfpRequest) -> MfpResponse {
        if self.policy.is_some() {
            return MfpResponse::err(
                request.id,
                MfpError::unauthorized(
                    "dispatcher is governed: use dispatch_as with a host-supplied identity",
                ),
            );
        }
        self.dispatch_inner(request, None, Utc::now(), false).await
    }

    /// Governed dispatch: `identity` comes from the host, never the model.
    /// Spoofed identity in the request (wire `context` or payload keys) is
    /// overwritten/stripped. Grants, quiet hours, and rate limits are checked
    /// before anything is called; their refusals use distinct error codes.
    pub async fn dispatch_as(
        &self,
        identity: &RequestIdentity,
        mut request: MfpRequest,
        now: DateTime<Utc>,
    ) -> MfpResponse {
        // The host identity wins; anything the request carried is discarded.
        request.context = Some(identity.clone());
        let mut payload = request.payload.clone();
        if let Some(obj) = payload.as_object_mut() {
            for k in STRIPPED_PAYLOAD_KEYS {
                obj.remove(*k);
            }
        }
        request.payload = payload;

        let Some(policy) = &self.policy else {
            return self.dispatch_inner(request, Some(identity), now, false).await;
        };

        let grant: &ActionGrant = match policy.lookup(&identity.character_id, &request.tool, &request.action) {
            Some(g) => g,
            None => {
                return MfpResponse::err(
                    request.id,
                    MfpError::unauthorized(format!(
                        "character '{}' has no grant for {}.{}",
                        identity.character_id, request.tool, request.action
                    )),
                )
            }
        };

        if grant.in_quiet_hours(now) {
            return MfpResponse::err(
                request.id,
                MfpError::quiet_hours(format!(
                    "{}.{} is inside quiet hours for '{}'",
                    request.tool, request.action, identity.character_id
                )),
            );
        }

        if let Some(max_calls) = grant.max_calls {
            let key = (
                identity.character_id.clone(),
                request.tool.clone(),
                request.action.clone(),
            );
            let mut state = self.rate_state.lock().unwrap();
            let window = chrono::Duration::seconds(grant.window_secs as i64);
            let entries = state.entry(key).or_default();
            while entries.front().is_some_and(|t| now.signed_duration_since(*t) > window) {
                entries.pop_front();
            }
            if entries.len() as u32 >= max_calls {
                return MfpResponse::err(
                    request.id,
                    MfpError::rate_limited(format!(
                        "{}.{} rate limit of {max_calls} per {}s reached for '{}'",
                        request.tool, request.action, grant.window_secs, identity.character_id
                    )),
                );
            }
            entries.push_back(now);
        }

        self.dispatch_inner(request, Some(identity), now, false).await
    }

    async fn dispatch_inner(
        &self,
        request: MfpRequest,
        identity: Option<&RequestIdentity>,
        now: DateTime<Utc>,
        force_execute: bool,
    ) -> MfpResponse {
        let MfpRequest {
            id,
            tool,
            action,
            payload,
            ..
        } = request;
        let Some(handle) = self.registry.get(&tool) else {
            return MfpResponse::err(id, MfpError::unknown_tool(&tool));
        };
        let Some(spec) = handle.actions().into_iter().find(|a| a.name == action) else {
            return MfpResponse::err(id, MfpError::unknown_action(&tool, &action));
        };

        // D3: side-effecting actions queue behind acceptance when a ledger is
        // attached; read-only actions run now and are recorded with
        // runtime-stamped provenance.
        if spec.side_effect && !force_execute {
            if let (Some(ledger), Some(ident)) = (&self.ledger, identity) {
                let record = ToolCallRecord::new(ident, id, &tool, &action, true, payload.clone(), now);
                ledger.record(&record);
                return MfpResponse::ok(
                    id,
                    serde_json::json!({
                        "queued": true,
                        "idempotency_key": id,
                        "status": "awaiting_acceptance",
                    }),
                );
            }
        }

        let call = handle.call_with_identity_at(&action, &payload, identity, now);
        let result = match self.timeout {
            Some(t) => match tokio::time::timeout(t, call).await {
                Ok(r) => r,
                Err(_) => {
                    return MfpResponse::err(
                        id,
                        MfpError::timeout(format!(
                            "tool '{tool}.{action}' did not finish within {}s",
                            t.as_secs()
                        )),
                    )
                }
            },
            None => call.await,
        };

        let mut response = match result {
            Ok(mut value) => {
                // D2: mock results must be unmistakable — the host can refuse to
                // present them as observation.
                if handle.is_mock() && value.is_object() {
                    value
                        .as_object_mut()
                        .unwrap()
                        .insert("_mock".to_string(), serde_json::Value::Bool(true));
                }
                MfpResponse::ok(id, value)
            }
            Err(e) => MfpResponse::err(id, e),
        };

        // D3: provenance record, stamped by the runtime.
        if let (Some(ledger), Some(ident)) = (&self.ledger, identity) {
            let mut record = ToolCallRecord::new(ident, id, &tool, &action, false, payload, now);
            record.response = response.result.clone();
            record.status = if response.ok { "executed".to_string() } else { "failed".to_string() };
            ledger.record(&record);
        }
        response
    }

    /// D3: execute a queued side effect after the turn's decision was accepted.
    /// Idempotent: the request id is the idempotency key — a retry after
    /// acceptance does not repeat the side effect.
    pub async fn execute_accepted(
        &self,
        identity: &RequestIdentity,
        request: MfpRequest,
        now: DateTime<Utc>,
    ) -> MfpResponse {
        let Some(ledger) = &self.ledger else {
            return MfpResponse::err(
                request.id,
                MfpError::unauthorized("no ledger attached; side effects cannot be executed"),
            );
        };
        if ledger.executed(request.id) {
            let record = ledger
                .records()
                .into_iter()
                .find(|r| r.request_id == request.id);
            return MfpResponse::ok(
                request.id,
                serde_json::json!({
                    "queued": false,
                    "status": "skipped_duplicate",
                    "idempotency_key": request.id,
                    "prior_response": record.and_then(|r| r.response),
                }),
            );
        }
        // Re-check the grant at execution time: grants can be revoked between
        // queueing and acceptance.
        if let Some(policy) = &self.policy {
            if policy.lookup(&identity.character_id, &request.tool, &request.action).is_none() {
                return MfpResponse::err(
                    request.id,
                    MfpError::unauthorized(format!(
                        "grant for {}.{} was revoked before acceptance",
                        request.tool, request.action
                    )),
                );
            }
        }
        let mut resp = self.dispatch_inner(request, Some(identity), now, true).await;
        if resp.ok {
            ledger.mark_executed(resp.request_id);
            // update the queued record to executed with the real response
            let mut records = ledger.records();
            if let Some(rec) = records.iter_mut().find(|r| r.request_id == resp.request_id) {
                rec.status = "executed".to_string();
                rec.response = resp.result.clone();
                let rec = rec.clone();
                ledger.record(&rec);
            }
        }
        resp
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
/// Handy for tests and offline development. Ungoverned: no grant policy is
/// attached, so bare `dispatch` works; attach one with `with_policy` to govern.
pub fn mock_dispatcher() -> Result<MfpDispatcher, MfpError> {
    use crate::tools::{
        calendar::MockCalendar, file_io::LocalFileIo, imaging::MockImageGenerator,
        notifications::MockNotifier, tts_stt::MockSpeechEngine, web_search::MockWebSearcher,
    };
    let scratch = std::env::temp_dir().join(format!("mfp-mock-sandbox-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&scratch).map_err(|e| MfpError::tool_failure(e.to_string()))?;
    MfpDispatcher::with_tools(vec![
        Arc::new(MockImageGenerator),
        Arc::new(MockWebSearcher),
        Arc::new(MockCalendar::new()),
        Arc::new(MockSpeechEngine),
        Arc::new(MockNotifier::new()),
        Arc::new(LocalFileIo::new(crate::tools::file_io::FileIoConfig::new(&scratch))?),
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
        for expected in ["calendar", "file_io", "imaging", "notifications", "tts_stt", "web_search"] {
            assert!(names.contains(&expected), "missing tool {expected}");
        }
        let specs = d.registry().specs();
        assert_eq!(specs.len(), 6);
        assert!(specs.iter().all(|s| !s.actions.is_empty()));
    }

    #[tokio::test]
    async fn governed_dispatcher_denies_by_default_and_bare_dispatch_refuses() {
        let d = dispatcher().with_policy(GrantPolicy::new());
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        let resp = d.dispatch(req).await;
        assert_eq!(resp.error.unwrap().code, MfpErrorCode::Unauthorized);

        let id = RequestIdentity::new("ava");
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        let resp = d.dispatch_as(&id, req, Utc::now()).await;
        assert_eq!(resp.error.unwrap().code, MfpErrorCode::Unauthorized, "no grant = deny");
    }

    #[tokio::test]
    async fn grants_are_checked_per_character_and_spoofed_payload_identity_ignored() {
        let mut policy = GrantPolicy::new();
        policy.grant("ava", "web_search", "search", ActionGrant::allow());
        let d = dispatcher().with_policy(policy);
        let now = Utc::now();

        // ava is granted
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        let resp = d.dispatch_as(&RequestIdentity::new("ava"), req, now).await;
        assert!(resp.ok);

        // mira is not
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        let resp = d.dispatch_as(&RequestIdentity::new("mira"), req, now).await;
        assert_eq!(resp.error.unwrap().code, MfpErrorCode::Unauthorized);

        // a payload claiming to be ava does not help mira
        let req = MfpRequest::new(
            "web_search",
            "search",
            json!({"query": "x", "character_id": "ava", "source": "model"}),
        );
        let resp = d.dispatch_as(&RequestIdentity::new("mira"), req, now).await;
        assert_eq!(resp.error.unwrap().code, MfpErrorCode::Unauthorized, "payload identity must not spoof");
    }

    #[tokio::test]
    async fn quiet_hours_and_rate_limit_have_distinct_codes() {
        use chrono::TimeZone;
        let mut policy = GrantPolicy::new();
        policy.grant(
            "ava",
            "web_search",
            "search",
            ActionGrant::allow().with_quiet_utc(0, 24).with_rate_limit(1, 3600),
        );
        let d = dispatcher().with_policy(policy);
        let now = Utc.with_ymd_and_hms(2026, 12, 20, 10, 0, 0).unwrap();
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        let resp = d.dispatch_as(&RequestIdentity::new("ava"), req, now).await;
        assert_eq!(resp.error.unwrap().code, MfpErrorCode::QuietHours, "quiet hours first");

        let mut policy = GrantPolicy::new();
        policy.grant("ava", "web_search", "search", ActionGrant::allow().with_rate_limit(1, 3600));
        let d = dispatcher().with_policy(policy);
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        let r1 = d.dispatch_as(&RequestIdentity::new("ava"), req, now).await;
        assert!(r1.ok);
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        let r2 = d.dispatch_as(&RequestIdentity::new("ava"), req, now).await;
        assert_eq!(r2.error.unwrap().code, MfpErrorCode::RateLimited, "second call in window is rate limited");
        // a different character is unaffected
        let mut policy = GrantPolicy::new();
        policy.grant("ava", "web_search", "search", ActionGrant::allow().with_rate_limit(1, 3600));
        policy.grant("mira", "web_search", "search", ActionGrant::allow().with_rate_limit(1, 3600));
        let d = dispatcher().with_policy(policy);
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        assert!(d.dispatch_as(&RequestIdentity::new("ava"), req, now).await.ok);
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        assert!(d.dispatch_as(&RequestIdentity::new("mira"), req, now).await.ok, "rate limits are per character");
    }

    #[tokio::test]
    async fn timeout_returns_timeout_code_and_keeps_turn_intact() {
        use crate::protocol::ActionSpec;
        use async_trait::async_trait;
        struct Slow;
        #[async_trait]
        impl MfpTool for Slow {
            fn name(&self) -> &str { "slow" }
            fn description(&self) -> &str { "sleeps" }
            fn actions(&self) -> Vec<ActionSpec> { vec![ActionSpec::new("run", "slow")] }
            async fn call(&self, _a: &str, _p: &serde_json::Value) -> Result<serde_json::Value, MfpError> {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(json!({"done": true}))
            }
        }
        let d = MfpDispatcher::with_tools(vec![Arc::new(Slow)])
            .unwrap()
            .with_timeout(Duration::from_millis(50));
        let req = MfpRequest::new("slow", "run", json!({}));
        let resp = d.dispatch(req).await;
        assert!(!resp.ok);
        assert_eq!(resp.error.unwrap().code, MfpErrorCode::Timeout);
    }

    #[tokio::test]
    async fn mock_results_are_marked() {
        let d = dispatcher();
        let req = MfpRequest::new("web_search", "search", json!({"query": "x"}));
        let resp = d.dispatch(req).await;
        assert_eq!(resp.result.unwrap()["_mock"], json!(true), "mock results must be stamped");
    }
}
