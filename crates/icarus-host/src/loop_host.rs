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
    extract_recent_replies, parse_decision, ParseDecisionOptions,
};
use crate::slm_client::{ChatCompletionOptions, ChatMessage, OpenAICompatibleSlmClient};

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

/// A Simulacra `wake_character()` `decide(request)` callback backed by an SLM.
///
/// Mirrors `make_decide_callback()` in `loop_host.py`: builds chat messages,
/// retries with adjusted sampling parameters on validation failures, and
/// appends the failed output + error as follow-up messages.
pub struct DecideCallback {
    client: OpenAICompatibleSlmClient,
    config: IcarusConfig,
    character_id: Option<String>,
    on_think: Option<Arc<dyn Fn(String) + Send + Sync>>,
    grammar_text: Option<String>,
}

impl DecideCallback {
    pub fn new(
        client: OpenAICompatibleSlmClient,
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
        }
    }

    /// Runs one decide turn against the SLM, retrying up to `config.max_retries` times.
    pub async fn decide(&self, payload: &Value) -> Result<Value, LoopHostError> {
        let event_id = extract_event_id(payload)
            .map_err(LoopHostError::Message)?;
        let require_reply = extract_event_kind(payload).as_deref() == Some("incoming");
        let identity_anchor = extract_identity_anchor(payload);
        let recent_replies = if self.config.check_repetition {
            Some(extract_recent_replies(payload, 6))
        } else {
            None
        };
        let mut messages = build_messages(payload, self.config.compact_request);
        let mut last_issues: Vec<String> = Vec::new();

        for attempt in 0..=self.config.max_retries {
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
                grammar: self.grammar_text.clone(),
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

            let raw = self.client.chat_completion(&messages, &opts).await?;
            let (decision, think, issues) = parse_decision(
                &raw,
                &event_id,
                &ParseDecisionOptions {
                    character_id: self.character_id.as_deref(),
                    identity_anchor: identity_anchor.as_ref(),
                    recent_replies: recent_replies.as_deref(),
                    request_payload: Some(payload),
                    require_reply,
                    require_body_check: true,
                    ..ParseDecisionOptions::new()
                },
            );
            if let Some(decision) = decision {
                if let (Some(think), Some(on_think)) = (&think, &self.on_think) {
                    on_think(think.clone());
                }
                return Ok(decision);
            }

            // If only a soft cross-turn repetition warning remains on the final attempt,
            // accept the otherwise schema-valid decision rather than failing the turn.
            if attempt == self.config.max_retries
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
                        require_reply,
                        require_body_check: true,
                        ..ParseDecisionOptions::new()
                    },
                );
                if let Some(fallback_decision) = fallback_decision {
                    if fallback_issues.is_empty() {
                        if let (Some(think), Some(on_think)) = (&fallback_think, &self.on_think) {
                            on_think(think.clone());
                        }
                        return Ok(fallback_decision);
                    }
                }
            }

            last_issues = issues;
            messages.push(ChatMessage::assistant(raw.clone()));
            messages.push(ChatMessage::user(format!(
                "Your previous JSON failed validation: {}. Respond with ONLY one valid JSON object whose \"id\" is \"{event_id}\".",
                last_issues.join("; ")
            )));
        }

        Err(LoopHostError::DecisionFailed {
            attempts: self.config.max_retries + 1,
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

// TODO(simulacra-loop): the daemon/CLI entry points below depend on the
// `simulacra-loop` crate (port of golem_loop.py: `wake_character`,
// `initialize_character`, ...), whose sources have not landed yet. They are
// intentionally omitted so this crate compiles standalone:
//
// - `run_daemon(gl, db, decide, config, interval_seconds, character_id, ...)`
//   — scheduled heartbeat loop driving `gl.wake_character(db, decide, ...)`
// - `main(argv)` — clap/argparse CLI with `init` / `wake` / `chat` / `daemon` /
//   `health` subcommands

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
        config.timeout_seconds = 1.0;
        config.max_retries = 0;
        let client = build_client(&config);
        let cb = DecideCallback::new(client, config, None, None);
        let payload = json!({"event": {"id": "evt_1", "kind": "behavior_timer"}});
        let err = cb.decide(&payload).await.unwrap_err();
        assert!(matches!(err, LoopHostError::Slm(_)));
    }
}
