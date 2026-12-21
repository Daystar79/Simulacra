//! Persistent loop host binding Simulacra to an SLM.
//!
//! Port of `icarus/loop_host.py`. The daemon/CLI entry points that drive
//! `golem_loop.wake_character()` are stubbed behind `run_daemon`/`main` TODOs
//! until the `simulacra-loop` crate lands its sources.

use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;

use crate::config::IcarusConfig;
use crate::decision::{
    build_messages, extract_event_id, extract_event_kind, extract_identity_anchor,
    extract_recent_replies, parse_decision, parse_decision_with_repairs, ParseDecisionOptions,
};
use crate::slm_client::{
    ChatCompletionOptions, ChatMessage, OpenAICompatibleSlmClient, SlmBackend,
};

#[derive(Debug, Error)]
pub enum LoopHostError {
    #[error("{0}")]
    Message(String),
    #[error("SLM failed to produce a valid Simulacra decision after {attempts} attempts: {issues}")]
    DecisionFailed { attempts: i64, issues: String },
    #[error("SLM error: {0}")]
    Slm(#[from] crate::slm_client::SlmError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("YAML error: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("loop error: {0}")]
    Loop(#[from] simulacra_loop::LoopError),
}

/// Character IDs discovered by [`validate_init_files`].
#[derive(Debug, Clone, Default)]
pub struct InitCharacterIds {
    pub card_character_id: Option<String>,
    pub log_character_id: Option<String>,
}

fn load_yaml_dict(path: &Path, label: &str) -> Result<serde_yaml::Value, LoopHostError> {
    let text = std::fs::read_to_string(path)?;
    let data: serde_yaml::Value = serde_yaml::from_str(&text)?;
    if !data.is_mapping() {
        return Err(LoopHostError::Message(format!(
            "Malformed YAML in {label} ({path:?}): expected a mapping"
        )));
    }
    Ok(data)
}

fn yaml_str(value: &serde_yaml::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
}

/// Pre-flight validation for character card and optional legacy YAML log before DB init.
pub fn validate_init_files(card: &Path, log: Option<&Path>) -> Result<InitCharacterIds, LoopHostError> {
    let card_data = load_yaml_dict(card, "card")?;
    let card_cid_str = yaml_str(&card_data, "character_id");

    let mut log_cid_str = None;
    if let Some(log_path) = log {
        let log_data = load_yaml_dict(log_path, "log")?;
        log_cid_str = yaml_str(&log_data, "character_id");
        if let (Some(card_cid), Some(log_cid)) = (&card_cid_str, &log_cid_str) {
            if card_cid != log_cid {
                return Err(LoopHostError::Message(format!(
                    "character_id mismatch between card ({card_cid:?}) and log ({log_cid:?})"
                )));
            }
        }
    }

    Ok(InitCharacterIds {
        card_character_id: card_cid_str,
        log_character_id: log_cid_str,
    })
}

/// Greedy word wrap mirroring `textwrap.fill(seg, width, break_long_words=False, break_on_hyphens=False)`.
fn wrap_segment(seg: &str, width: usize) -> String {
    let width = width.max(10);
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in seg.split_whitespace() {
        if cur.is_empty() {
            cur = word.to_string();
        } else if cur.len() + 1 + word.len() <= width {
            cur.push(' ');
            cur.push_str(word);
        } else {
            lines.push(std::mem::take(&mut cur));
            // break_long_words=False: a word longer than width gets its own line as-is
            cur = word.to_string();
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines.join("\n")
}

/// Formats a character reply for terminal chat, splitting *stage* beats and wrapping lines.
pub fn format_chat_reply(reply: &str, action: Option<&str>, width: usize) -> String {
    let text = reply.trim();
    let has_somatic = text.contains('*') && {
        // any *...* span on a single line
        let mut in_star = false;
        let mut found = false;
        for ch in text.chars() {
            if ch == '*' {
                if in_star {
                    found = true;
                    break;
                }
                in_star = true;
            }
        }
        found
    };
    let mut segments: Vec<String> = Vec::new();
    if !has_somatic {
        if let Some(action) = action {
            if !action.trim().is_empty() {
                segments.push(format!("*{}*", action.trim()));
            }
        }
    }

    // split on /(\*[^*\n]+\*)/ keeping the delimiters
    let mut parts: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('*') {
        let (before, after) = rest.split_at(start);
        if let Some(close_rel) = after[1..].find('*') {
            let close = 1 + close_rel;
            if !after[1..close].contains('\n') && close >= 2 {
                if !before.is_empty() {
                    parts.push(before.to_string());
                }
                parts.push(after[..=close].to_string());
                rest = &after[close + 1..];
                continue;
            }
        }
        // no valid closing star; emit remainder and stop
        parts.push(rest.to_string());
        rest = "";
        break;
    }
    if !rest.is_empty() {
        parts.push(rest.to_string());
    }

    for part in parts {
        let cleaned = part.split_whitespace().collect::<Vec<_>>().join(" ");
        if !cleaned.is_empty() {
            segments.push(cleaned);
        }
    }

    segments
        .iter()
        .map(|seg| wrap_segment(seg, width))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// B4: coarse category for one validation issue, used for retry-by-reason
/// counts. Categories only — never the issue text, which can quote model output.
pub fn issue_category(issue: &str) -> &'static str {
    if issue.contains("does not match expected") || issue.contains("\"id\"") {
        "id_mismatch"
    } else if issue.contains("body_check") {
        "body_check"
    } else if issue.contains("truncated") {
        "truncation"
    } else if issue.contains("Jargon") || issue.contains("off_page") {
        "jargon"
    } else if issue.contains("repeats phrase") || issue.contains("repeats opener") {
        "repetition"
    } else if issue.contains("requires a presentation") || issue.contains("reply string") {
        "missing_response"
    } else if issue.contains("must not speak") || issue.contains("behavior contact") {
        "behavior_timer"
    } else if issue.contains("not both") {
        "presentation_and_reply"
    } else if issue.contains("presentation") {
        "presentation"
    } else if issue.contains("senses") || issue.contains("somatic") {
        "senses"
    } else {
        "other"
    }
}

/// B4: measurement record for one SLM attempt. Token/timing fields are `None`
/// when the server didn't report them (unknown, not zero). Never contains
/// private reasoning text.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct AttemptStats {
    pub attempt: i64,
    pub valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_prefill_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefill_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode_tokens_per_second: Option<f64>,
    pub elapsed_ms: i64,
    pub retry_reasons: Vec<&'static str>,
}

/// B4: per-turn summary accumulated from its attempts.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct TurnStats {
    pub event_id: String,
    pub first_try_valid: bool,
    /// B6: deterministic repairs applied by the host (ids, misplaced stimulus,
    /// dropped legacy reply) — counted, not retried.
    pub repairs: Vec<String>,
    pub attempts: Vec<AttemptStats>,
    pub retries_by_reason: std::collections::BTreeMap<String, u64>,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub prefill_ms: f64,
    pub decode_ms: f64,
    pub total_elapsed_ms: i64,
}

/// A Simulacra `wake_character()` `decide(request)` callback backed by an SLM.
///
/// Mirrors `make_decide_callback()` in `loop_host.py`: builds chat messages,
/// retries with adjusted sampling parameters on validation failures, and
/// appends the failed output + error as follow-up messages. Records B4 stats.
pub struct DecideCallback {
    client: Arc<dyn SlmBackend>,
    config: IcarusConfig,
    character_id: Option<String>,
    on_think: Option<Arc<dyn Fn(String) + Send + Sync>>,
    grammar_text: Option<String>,
    turn_stats: Arc<std::sync::Mutex<Vec<TurnStats>>>,
}

impl DecideCallback {
    pub fn new(
        client: OpenAICompatibleSlmClient,
        config: IcarusConfig,
        character_id: Option<String>,
        on_think: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> Self {
        Self::with_backend(Arc::new(client), config, character_id, on_think)
    }

    pub fn with_backend(
        client: Arc<dyn SlmBackend>,
        config: IcarusConfig,
        character_id: Option<String>,
        on_think: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> Self {
        let grammar_text = config.grammar_text();
        DecideCallback {
            client,
            config,
            character_id,
            on_think,
            grammar_text,
            turn_stats: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    /// B4: per-turn measurement records so far (attempts, retries by reason
    /// category, tokens, prefill/decode ms). Reasoning text is never included.
    pub fn stats(&self) -> Vec<TurnStats> {
        self.turn_stats.lock().unwrap().clone()
    }

    /// B4: the same records as a JSON value, for collection across a run.
    pub fn stats_json(&self) -> Value {
        serde_json::to_value(self.stats()).unwrap_or(Value::Null)
    }

    pub fn character_id(&self) -> Option<String> {
        self.character_id.clone()
    }

    /// Runs one decide turn against the SLM, retrying up to `config.max_retries` times.
    pub async fn decide(&self, payload: &Value) -> Result<Value, LoopHostError> {
        self.decide_with_feedback(payload, None).await
    }

    /// Runs one decide turn against the SLM, optionally seeding the conversation
    /// with a prior `resolve()` rejection so the model can correct it.
    pub async fn decide_with_feedback(
        &self,
        payload: &Value,
        resolve_feedback: Option<&str>,
    ) -> Result<Value, LoopHostError> {
        let mut budget = self.config.max_retries.max(0) as usize + 1;
        self.decide_with_feedback_budgeted(payload, resolve_feedback, &mut budget)
            .await
    }

    /// Like [`decide_with_feedback`], but draws inference calls from a shared
    /// per-event budget: `remaining` is decremented once per backend call, so
    /// parse-stage and resolve-stage retries together never exceed one budget
    /// per event. When the budget is exhausted the turn fails without another
    /// call and the pending event stays intact.
    pub async fn decide_with_feedback_budgeted(
        &self,
        payload: &Value,
        resolve_feedback: Option<&str>,
        remaining: &mut usize,
    ) -> Result<Value, LoopHostError> {
        let max_attempts = (*remaining).max(1);
        let event_id = extract_event_id(payload)
            .map_err(LoopHostError::Message)?;
        let require_response = extract_event_kind(payload).as_deref() == Some("incoming");
        // B6: the turn type comes from the packet, and selects the schema
        // (grammar + allowed keys), never from the model.
        let turn_type = crate::contract::turn_type_of(payload);
        let turn_grammar = self.grammar_text.as_ref().map(|_| crate::contract::render_turn_gbnf(turn_type));
        let identity_anchor = extract_identity_anchor(payload);
        let recent_replies = if self.config.check_repetition {
            Some(extract_recent_replies(payload, 6))
        } else {
            None
        };
        let mut messages = build_messages(payload, self.config.compact_request);
        if let Some(err) = resolve_feedback {
            messages.push(ChatMessage::user(format!(
                "Your previous decision was rejected by the runtime: {err}. Respond with ONLY one valid JSON object fixing this issue."
            )));
        }
        let mut last_issues: Vec<String> = Vec::new();
        let mut turn = TurnStats { event_id: event_id.clone(), ..Default::default() };
        let turn_started = std::time::Instant::now();
        // B5: one total bound across nested HTTP retries x decision retries, so
        // a down model admits it within config.timeout_seconds, not minutes.
        let deadline = turn_started + std::time::Duration::from_secs_f64(self.config.timeout_seconds);

        for attempt in 0..max_attempts {
            if *remaining == 0 {
                self.turn_stats.lock().unwrap().push(turn);
                return Err(LoopHostError::DecisionFailed {
                    attempts: attempt as i64,
                    issues: "retry budget for this event exhausted".to_string(),
                });
            }
            *remaining -= 1;
            if std::time::Instant::now() >= deadline {
                turn.total_elapsed_ms = turn_started.elapsed().as_millis() as i64;
                self.turn_stats.lock().unwrap().push(turn);
                return Err(LoopHostError::DecisionFailed {
                    attempts: attempt as i64,
                    issues: format!("deadline of {}s exceeded before attempt {attempt}", self.config.timeout_seconds),
                });
            }
            let repetition_retry = attempt > 0
                && !last_issues.is_empty()
                && last_issues.iter().all(|i| {
                    i.contains("repeats phrase") || i.contains("repeats opener")
                });
            let temperature = if attempt == 0 {
                self.config.temperature
            } else if repetition_retry {
                (self.config.temperature + 0.15 * attempt as f64).min(1.0)
            } else {
                (self.config.temperature - 0.3).max(0.2)
            };

            let freq_pen = self.config.frequency_penalty
                + if repetition_retry { 0.25 * attempt as f64 } else { 0.0 };
            let pres_pen = self.config.presence_penalty
                + if repetition_retry { 0.25 * attempt as f64 } else { 0.0 };
            // Disable DRY on hard schema/ID retries so it never mutates verbatim event.id strings.
            let use_dry =
                self.config.dry_multiplier > 0.0 && (attempt == 0 || repetition_retry);

            let opts = ChatCompletionOptions {
                temperature: Some(temperature),
                max_tokens: Some(self.config.max_tokens),
                grammar: turn_grammar.clone().or_else(|| self.grammar_text.clone()),
                cache_prompt: if self.config.split_cache { Some(true) } else { None },
                frequency_penalty: Some(freq_pen.min(2.0)),
                presence_penalty: Some(pres_pen.min(2.0)),
                dry_multiplier: if use_dry { Some(self.config.dry_multiplier) } else { None },
                dry_allowed_length: if use_dry {
                    Some(self.config.dry_allowed_length)
                } else {
                    None
                },
            };

            let attempt_started = std::time::Instant::now();
            let remaining = deadline.saturating_duration_since(attempt_started);
            let full = match tokio::time::timeout(
                remaining,
                self.client.chat_completion_full(&messages, &opts),
            )
            .await
            {
                Ok(res) => res?,
                Err(_) => {
                    turn.total_elapsed_ms = turn_started.elapsed().as_millis() as i64;
                    self.turn_stats.lock().unwrap().push(turn);
                    return Err(LoopHostError::DecisionFailed {
                        attempts: attempt as i64 + 1,
                        issues: format!(
                            "deadline of {}s exceeded during attempt {attempt}",
                            self.config.timeout_seconds
                        ),
                    });
                }
            };
            let attempt_elapsed_ms = attempt_started.elapsed().as_millis() as i64;
            let raw = full.content;
            let (decision, think, mut issues, attempt_repairs) = parse_decision_with_repairs(
                &raw,
                &event_id,
                &ParseDecisionOptions {
                    character_id: self.character_id.as_deref(),
                    identity_anchor: identity_anchor.as_ref(),
                    recent_replies: recent_replies.as_deref(),
                    request_payload: Some(payload),
                    require_response,
                    require_body_check: true,
                    turn: Some(turn_type),
                    ..ParseDecisionOptions::new()
                },
            );
            turn.repairs.extend(attempt_repairs);
            // B5: a length-truncated output is blamed on truncation, not JSON.
            if full.finish_reason.as_deref() == Some("length") && decision.is_none() {
                issues.push(
                    "output truncated (finish_reason=length); emit a shorter, complete decision".to_string(),
                );
            }
            // B4: record the attempt (measurement only, never reasoning text).
            let reasons: Vec<&'static str> = issues.iter().map(|i| issue_category(i)).collect();
            for r in &reasons {
                *turn.retries_by_reason.entry(r.to_string()).or_insert(0) += 1;
            }
            turn.attempts.push(AttemptStats {
                attempt: attempt as i64,
                valid: decision.is_some(),
                finish_reason: full.finish_reason.clone(),
                prompt_tokens: full.usage.and_then(|u| u.prompt_tokens),
                cached_tokens: full.timings.and_then(|t| t.cache_n),
                new_prefill_tokens: full.timings.and_then(|t| t.prompt_n),
                completion_tokens: full.usage.and_then(|u| u.completion_tokens),
                total_tokens: full.usage.and_then(|u| u.total_tokens),
                prefill_ms: full.timings.and_then(|t| t.prompt_ms),
                decode_ms: full.timings.and_then(|t| t.predicted_ms),
                decode_tokens_per_second: full.timings.and_then(|t| t.predicted_per_second),
                elapsed_ms: attempt_elapsed_ms,
                retry_reasons: reasons,
            });
            if let Some(u) = &full.usage {
                turn.prompt_tokens += u.prompt_tokens.unwrap_or(0);
                turn.completion_tokens += u.completion_tokens.unwrap_or(0);
                turn.total_tokens += u.total_tokens.unwrap_or(0);
            }
            if let Some(t) = &full.timings {
                turn.prefill_ms += t.prompt_ms.unwrap_or(0.0);
                turn.decode_ms += t.predicted_ms.unwrap_or(0.0);
            }
            turn.total_elapsed_ms = turn_started.elapsed().as_millis() as i64;
            if let Some(decision) = decision {
                turn.first_try_valid = attempt == 0;
                self.turn_stats.lock().unwrap().push(turn);
                if let (Some(think), Some(on_think)) = (&think, &self.on_think) {
                    on_think(think.clone());
                }
                return Ok(decision);
            }

            // If only a soft cross-turn repetition warning remains on the final attempt,
            // accept the otherwise schema-valid decision rather than failing the turn.
            if attempt + 1 == max_attempts
                && !issues.is_empty()
                && issues.iter().all(|i| {
                    i.contains("repeats phrase") || i.contains("repeats opener")
                })
            {
                let (fallback_decision, fallback_think, fallback_issues) = parse_decision(
                    &raw,
                    &event_id,
                    &ParseDecisionOptions {
                        character_id: self.character_id.as_deref(),
                        identity_anchor: identity_anchor.as_ref(),
                        recent_replies: None,
                        request_payload: Some(payload),
                        require_response,
                        require_body_check: true,
                        ..ParseDecisionOptions::new()
                    },
                );
                if let Some(fallback_decision) = fallback_decision {
                    if fallback_issues.is_empty() {
                        turn.first_try_valid = false;
                        self.turn_stats.lock().unwrap().push(turn);
                        if let (Some(think), Some(on_think)) = (&fallback_think, &self.on_think) {
                            on_think(think.clone());
                        }
                        return Ok(fallback_decision);
                    }
                }
            }

            // A supplied foreign event/character id fails closed: no
            // regeneration, no reassignment, no effects. The pending turn
            // stays intact for a later, correctly bound attempt.
            if issues.iter().any(|i| i.contains("does not match expected")) {
                self.turn_stats.lock().unwrap().push(turn);
                return Err(LoopHostError::DecisionFailed {
                    attempts: attempt as i64 + 1,
                    issues: issues.join("; "),
                });
            }

            last_issues = issues;
            // The correction carries the validation guidance only: the failed
            // output itself (rejected prose, private blocks) is never echoed
            // back into the conversation.
            messages.push(ChatMessage::user(format!(
                "Your previous JSON failed validation: {}. Respond with ONLY one valid JSON object whose \"id\" is \"{event_id}\".",
                last_issues.join("; ")
            )));
        }

        self.turn_stats.lock().unwrap().push(turn);
        Err(LoopHostError::DecisionFailed {
            attempts: max_attempts as i64,
            issues: last_issues.join("; "),
        })
    }
}

/// Builds an SLM client from the config (mirrors `_build_client`).
pub fn build_client(config: &IcarusConfig) -> OpenAICompatibleSlmClient {
    OpenAICompatibleSlmClient::new(
        &config.slm_base_url,
        &config.slm_model,
        &config.slm_api_key,
        config.timeout_seconds,
        2,
        0.5,
    )
}

/// B3 bridge: owns the tokio runtime and drives `simulacra_loop::wake_character`
/// (which stays synchronous) with the async [`DecideCallback`].
///
/// The runtime is owned here — never inside the loop — and `block_on` is only
/// called from the synchronous `decide` closure, so there is no
/// runtime-in-runtime panic. A scheduled daemon on top of [`LoopHost::wake`]
/// is the follow-up; this lands health + single wake.
pub struct LoopHost {
    runtime: tokio::runtime::Runtime,
    callback: DecideCallback,
    character_id: Option<String>,
    config: IcarusConfig,
    /// B9: per-character memory streams, keyed by character id.
    streams: std::sync::Mutex<std::collections::HashMap<String, crate::stream::StreamState>>,
}

impl LoopHost {
    pub fn new(
        config: IcarusConfig,
        character_id: Option<String>,
        on_think: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> Result<Self, LoopHostError> {
        let client: Arc<dyn SlmBackend> = Arc::new(build_client(&config));
        Self::with_backend(client, config, character_id, on_think)
    }

    pub fn with_backend(
        backend: Arc<dyn SlmBackend>,
        config: IcarusConfig,
        character_id: Option<String>,
        on_think: Option<Arc<dyn Fn(String) + Send + Sync>>,
    ) -> Result<Self, LoopHostError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let callback = DecideCallback::with_backend(backend, config.clone(), character_id.clone(), on_think);
        Ok(LoopHost {
            runtime,
            callback,
            character_id,
            streams: std::sync::Mutex::new(std::collections::HashMap::new()),
            config,
        })
    }

    pub fn config(&self) -> &IcarusConfig {
        &self.config
    }

    /// B4: per-turn stats recorded by the decide callback so far.
    pub fn stats(&self) -> Vec<TurnStats> {
        self.callback.stats()
    }

    /// B4: stats as a JSON value for collection across a run.
    pub fn stats_json(&self) -> Value {
        self.callback.stats_json()
    }

    pub fn character_id(&self) -> Option<String> {
        self.character_id.clone()
    }

    /// Health probe against the configured backend.
    pub fn health(&self, timeout_seconds: Option<f64>) -> bool {
        self.runtime
            .block_on(self.callback.client.health_check_with_timeout(timeout_seconds))
    }

    /// Run one host heartbeat. The SLM is health-checked first so a down model
    /// fails in seconds instead of after nested retries.
    pub fn wake(&self, db: &Path, event: Option<Value>) -> Result<Value, LoopHostError> {
        self.wake_with_context(db, event, None)
    }

    /// Run one host heartbeat with an optional host context manifest binding.
    pub fn wake_with_context(
        &self,
        db: &Path,
        event: Option<Value>,
        context_file: Option<simulacra_loop::wake::ContextFile>,
    ) -> Result<Value, LoopHostError> {
        if !self.health(Some(5.0)) {
            return Err(LoopHostError::Message(format!(
                "SLM backend {} failed its health check; not running a turn",
                self.callback.client.describe()
            )));
        }
        let callback = &self.callback;
        let runtime = &self.runtime;
        let mut decider = |payload: &Value, feedback: Option<&str>, budget: &mut usize| -> simulacra_loop::Result<Value> {
            runtime
                .block_on(callback.decide_with_feedback_budgeted(payload, feedback, budget))
                .map_err(|e| simulacra_loop::LoopError::invalid(e.to_string()))
        };
        let mut options = simulacra_loop::wake::WakeOptions {
            event,
            split_cache: self.config.split_cache,
            character_id: self.character_id.clone(),
            context_file,
            ..Default::default()
        };
        let max_resolve_retries = self.config.max_retries.max(0) as usize;
        let result = simulacra_loop::wake::wake_character_with_feedback(
            db,
            &mut decider,
            &mut options,
            max_resolve_retries,
        )?;
        self.record_stream_turn(db, &result);
        Ok(result)
    }

    /// B9: fold the finished turn into the character's memory stream —
    /// morning reload on a new sleep epoch, deltas only, retries as errors,
    /// current-state block last, compaction at the configured trigger.
    fn record_stream_turn(&self, db: &Path, result: &Value) {
        let Some(cid) = self.character_id.clone() else { return };
        let Ok(conn) = rusqlite::Connection::open(db) else { return };
        let epoch = conn
            .query_row("SELECT json_extract(data,'$.history.sleep_epochs') FROM runtime WHERE id=1", [], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .ok()
            .flatten()
            .map(|v| v as u64)
            .unwrap_or(0);
        let mut streams = self.streams.lock().unwrap();
        let mut st = crate::stream::load(&conn, &cid).unwrap_or_default();
        if st.last_sleep_epoch != epoch {
            st.morning_reload();
            st.last_sleep_epoch = epoch;
        }
        // retries enter the stream as errors only — never a resent packet;
        // only fold turns not recorded yet (stats accumulate across wakes)
        let stats = self.callback.stats();
        for turn in stats.iter().skip(st.recorded_turns) {
            for attempt in &turn.attempts {
                if !attempt.valid {
                    st.append_retry_error(&format!("attempt {} rejected", attempt.attempt));
                }
            }
        }
        st.recorded_turns = stats.len();
        let empty = Value::Array(vec![]);
        for ev in result.get("events").unwrap_or(&empty).as_array().unwrap_or(&vec![]) {
            let payload = ev.clone();
            let changed = ev.get("resolved").and_then(Value::as_bool).unwrap_or(false)
                || ev.get("status").and_then(Value::as_str) == Some("failed");
            let sensations = crate::stream::threshold_sensations(&payload, None);
            let state = crate::stream::current_state_block(&payload, ev.get("decision"));
            st.append_turn(ev.get("event").unwrap_or(&Value::Null), sensations, ev.get("decision").cloned(), state, changed);
        }
        let at_sleep = false;
        st.compact_cold_sets(at_sleep, self.config.stream_compaction_trigger_bytes);
        let _ = crate::stream::save(&conn, &cid, &st);
        streams.insert(cid, st);
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wrap_segment_wraps_long_text() {
        let out = wrap_segment("aaa bbb ccc ddd eee fff ggg hhh iii jjj kkk", 10);
        assert!(out.lines().all(|l| l.len() <= 10));
        assert!(out.contains("aaa bbb"));
    }

    #[test]
    fn format_chat_reply_prepends_action_when_no_stage_beats() {
        let out = format_chat_reply("Hello there friend.", Some("leans in"), 80);
        assert!(out.starts_with("*leans in*"));
        assert!(out.contains("Hello there friend."));
    }

    #[test]
    fn format_chat_reply_splits_stage_beats() {
        let out = format_chat_reply("*sighs* You again.", None, 80);
        assert!(out.contains("*sighs*"));
        assert!(out.contains("You again."));
        // stage beat and dialogue are separate wrapped segments
        let segs: Vec<&str> = out.split("\n\n").collect();
        assert_eq!(segs.len(), 2);
    }

    #[test]
    fn validate_init_files_reads_card_and_log() {
        let dir = std::env::temp_dir().join(format!(
            "icarus-host-test-{}-{}",
            std::process::id(),
            "a"
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let card = dir.join("card.yaml");
        let log = dir.join("log.yaml");
        std::fs::write(&card, "character_id: golem_1\nname: Test\n").unwrap();
        std::fs::write(&log, "character_id: golem_1\n").unwrap();
        let ids = validate_init_files(&card, Some(&log)).unwrap();
        assert_eq!(ids.card_character_id.as_deref(), Some("golem_1"));
        assert_eq!(ids.log_character_id.as_deref(), Some("golem_1"));

        // mismatch is an error
        std::fs::write(&log, "character_id: other\n").unwrap();
        assert!(validate_init_files(&card, Some(&log)).is_err());

        // malformed yaml is an error
        std::fs::write(&log, "- just\n- a\n- list\n").unwrap();
        assert!(validate_init_files(&card, Some(&log)).is_err());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn decide_callback_constructs_with_grammar() {
        let mut config = IcarusConfig::from_env();
        config.use_grammar = true;
        let client = build_client(&config);
        let cb = DecideCallback::new(client, config, Some("golem_1".to_string()), None);
        assert!(cb.grammar_text.is_some());
        assert_eq!(cb.character_id.as_deref(), Some("golem_1"));
    }

    #[tokio::test]
    async fn decide_fails_cleanly_when_slm_unreachable() {
        let mut config = IcarusConfig::from_env();
        config.slm_base_url = "http://127.0.0.1:1/v1".to_string();
        config.timeout_seconds = 5.0;
        config.max_retries = 0;
        let client = build_client(&config);
        let cb = DecideCallback::new(client, config, None, None);
        let payload = json!({"event": {"id": "evt_1", "kind": "behavior_timer"}});
        let err = cb.decide(&payload).await.unwrap_err();
        assert!(matches!(err, LoopHostError::Slm(_)));
    }

    #[tokio::test]
    async fn step3_mock_model_receives_constrained_need_deferral_grammar() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = Arc::new(std::sync::Mutex::new(String::new()));
        let captured_srv = captured.clone();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            *captured_srv.lock().unwrap() = req;
            let body = r#"{"choices":[{"message":{"content":"{\"body_check\":{\"ate\":false,\"slept\":false,\"sensation\":\"none\"},\"presentation\":{\"says\":\"Hi.\"}}"},"finish_reason":"stop"}]}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            sock.write_all(resp.as_bytes()).await.unwrap();
        });
        let mut config = IcarusConfig::from_env();
        config.slm_base_url = format!("http://{addr}/v1");
        config.max_retries = 0;
        // Grammar is on by default — do not flip it manually
        assert!(config.use_grammar);
        let client = build_client(&config);
        let cb = DecideCallback::new(client, config, Some("syn_1".to_string()), None);
        let payload = json!({"event": {"id": "evt_g", "kind": "incoming"}});
        let decision = cb.decide(&payload).await.unwrap();
        server.await.unwrap();
        assert_eq!(decision.get("id"), Some(&json!("evt_g")));
        let req_body = captured.lock().unwrap();
        assert!(req_body.contains("pressing-need-val"), "need_deferral must be constrained in sent grammar");
        assert!(req_body.contains("sleep_debt"), "pressing need enum must be in sent grammar");
    }

    #[tokio::test]
    async fn step3_forced_first_failure_retries_with_exact_error_not_identical() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let reqs_srv = requests.clone();
        let server = tokio::spawn(async move {
            for i in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 65536];
                let n = sock.read(&mut buf).await.unwrap();
                reqs_srv.lock().unwrap().push(String::from_utf8_lossy(&buf[..n]).to_string());
                let body = if i == 0 {
                    r#"{"choices":[{"message":{"content":"<think>private-secret-thought</think>{\"body_check\":{\"ate\":false,\"slept\":false,\"sensation\":\"none\"},\"need_deferral\":{\"need\":\"bogus_need\",\"reason\":\"later\"}}"},"finish_reason":"stop"}]}"#
                } else {
                    r#"{"choices":[{"message":{"content":"{\"body_check\":{\"ate\":false,\"slept\":false,\"sensation\":\"none\"},\"presentation\":{\"says\":\"Okay.\"}}"},"finish_reason":"stop"}]}"#
                };
                let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });
        let mut config = IcarusConfig::from_env();
        config.slm_base_url = format!("http://{addr}/v1");
        config.max_retries = 1;
        let cb = DecideCallback::new(build_client(&config), config, Some("syn_1".to_string()), None);
        let payload = json!({"event": {"id": "evt_retry", "kind": "incoming"}});
        let decision = cb.decide(&payload).await.unwrap();
        server.await.unwrap();
        assert_eq!(decision.get("id"), Some(&json!("evt_retry")));
        let captured = requests.lock().unwrap();
        assert_eq!(captured.len(), 2);
        assert_ne!(captured[0], captured[1], "retry must not be token-identical");
        assert!(captured[1].contains("sleep_debt") && captured[1].contains("hunger") && captured[1].contains("fatigue"), "retry must state allowed values");
        assert!(!captured[1].contains("private-secret-thought"), "retry must not echo private reasoning");
        let stats_json = cb.stats_json().to_string();
        assert!(!stats_json.contains("private-secret-thought"), "stats must not store private reasoning");
    }

    #[tokio::test]
    async fn step3_truncation_reported_and_think_excluded_from_stats() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let _ = sock.read(&mut buf).await.unwrap();
            let body = r#"{"choices":[{"message":{"content":"<think>hidden-note</think>{\"presentation\":{\"says\":\"cut off"},"finish_reason":"length"}]}"#;
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
            sock.write_all(resp.as_bytes()).await.unwrap();
        });
        let mut config = IcarusConfig::from_env();
        config.slm_base_url = format!("http://{addr}/v1");
        config.max_retries = 0;
        let cb = DecideCallback::new(build_client(&config), config, Some("syn_1".to_string()), None);
        let payload = json!({"event": {"id": "evt_trunc", "kind": "incoming"}});
        let err = cb.decide(&payload).await.unwrap_err().to_string();
        server.await.unwrap();
        assert!(err.contains("truncated") && err.contains("length"), "error must report truncation: {err}");
        let stats = cb.stats();
        assert_eq!(stats[0].attempts[0].finish_reason.as_deref(), Some("length"));
        assert!(!cb.stats_json().to_string().contains("hidden-note"));
    }

    #[tokio::test]
    async fn step3_stuck_mock_hits_total_deadline() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let _server = tokio::spawn(async move {
            if let Ok((_sock, _)) = listener.accept().await {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        });
        let mut config = IcarusConfig::from_env();
        config.slm_base_url = format!("http://{addr}/v1");
        config.timeout_seconds = 0.25;
        config.max_retries = 2;
        let cb = DecideCallback::new(build_client(&config), config, Some("syn_1".to_string()), None);
        let payload = json!({"event": {"id": "evt_stuck", "kind": "incoming"}});
        let start = std::time::Instant::now();
        let err = cb.decide(&payload).await.unwrap_err().to_string();
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "must abort near deadline");
        assert!(err.contains("deadline"), "error must mention deadline: {err}");
    }

    #[test]
    fn step3_grammar_permits_silence_multiparagraph_and_enums() {
        let g = crate::contract::render_turn_gbnf(crate::contract::TurnType::Incoming);
        assert!(g.contains(r#"pressing-need-val ::= "\"sleep_debt\"" | "\"hunger\"" | "\"fatigue\"""#));
        assert!(g.contains(r#"remember-kind  ::= "\"detailed\"" | "\"footnote\"" | "\"dream\"""#));
        assert!(g.contains(r#"goal-choice      ::= "\"pursued\"" | "\"passed\"" | "\"prevented\"""#));
        assert!(g.contains("bfnrt"), "JSON string rule must permit escaped newlines for multi-paragraph says");
        assert!(
            g.contains(r#"presentation-obj  ::= "{" ws presentation-pair ( ws "," ws presentation-pair )* ws "}""#),
            "Incoming grammar must require a non-empty presentation object (silent beats via does/emotion/tell remain allowed)"
        );
        assert!(g.contains(r#"\"does\""#) && g.contains(r#"\"says\""#));
    }
}
