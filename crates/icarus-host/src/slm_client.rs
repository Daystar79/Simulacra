//! OpenAI-compatible client for local SLMs (llama-server, LM Studio) and Grok Build (xAI).
//!
//! Port of `icarus/slm_client.py`, using tokio + reqwest.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use thiserror::Error;

/// HTTP status codes that are worth retrying with backoff.
pub const TRANSIENT_HTTP_STATUSES: &[u16] = &[408, 429, 500, 502, 503, 504];

#[derive(Debug, Error)]
pub enum SlmError {
    #[error("SLM HTTP {status} from {url}: {detail}")]
    HttpStatus { status: u16, url: String, detail: String },
    #[error("Could not reach SLM endpoint {url}: {source}")]
    Unreachable {
        url: String,
        #[source]
        source: reqwest::Error,
    },
    #[error("SLM returned invalid JSON from {url}: {detail}")]
    InvalidJson { url: String, detail: String },
    #[error("SLM returned no choices: {0}")]
    NoChoices(String),
    #[error("SLM choice missing message object: {0}")]
    MissingMessage(String),
    #[error("SLM message missing content: {0}")]
    MissingContent(String),
    #[error("SLM request failed for {0}")]
    Failed(String),
}

/// A single chat message in the OpenAI chat-completions format.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        ChatMessage {
            role: "system".to_string(),
            content: content.into(),
        }
    }
    pub fn user(content: impl Into<String>) -> Self {
        ChatMessage {
            role: "user".to_string(),
            content: content.into(),
        }
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        ChatMessage {
            role: "assistant".to_string(),
            content: content.into(),
        }
    }
}

/// Optional per-request sampling/decoding knobs for [`OpenAICompatibleSlmClient::chat_completion`].
#[derive(Debug, Clone, Default)]
pub struct ChatCompletionOptions {
    pub temperature: Option<f64>,
    pub max_tokens: Option<i64>,
    /// GBNF grammar for llama.cpp constrained decoding.
    pub grammar: Option<String>,
    /// llama.cpp KV-cache prefix reuse flag.
    pub cache_prompt: Option<bool>,
    pub frequency_penalty: Option<f64>,
    pub presence_penalty: Option<f64>,
    /// llama.cpp DRY n-gram repetition sampler multiplier.
    pub dry_multiplier: Option<f64>,
    pub dry_allowed_length: Option<i64>,
}

#[derive(Serialize)]
struct ChatCompletionRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grammar: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_prompt: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frequency_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    presence_penalty: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dry_multiplier: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dry_allowed_length: Option<i64>,
}

#[derive(Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<Choice>,
    #[serde(default)]
    finish_reason: Option<String>,
    #[serde(default)]
    usage: Option<Usage>,
    /// llama.cpp-specific timing block; absent on plain OpenAI-compatible servers.
    #[serde(default)]
    timings: Option<Timings>,
}

#[derive(Deserialize)]
struct Choice {
    message: ChoiceMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ChoiceMessage {
    content: Option<String>,
}

/// Token accounting from the response `usage` block (optional in the wild).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Usage {
    #[serde(default)]
    pub prompt_tokens: Option<i64>,
    #[serde(default)]
    pub completion_tokens: Option<i64>,
    #[serde(default)]
    pub total_tokens: Option<i64>,
}

/// llama.cpp `timings` block: prefill (prompt) and decode (predicted) phases.
/// Missing fields degrade to `None` (unknown), never to zeros.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct Timings {
    #[serde(default)]
    pub prompt_n: Option<i64>,
    #[serde(default)]
    pub cache_n: Option<i64>,
    #[serde(default)]
    pub prompt_ms: Option<f64>,
    #[serde(default)]
    pub prompt_per_second: Option<f64>,
    #[serde(default)]
    pub predicted_n: Option<i64>,
    #[serde(default)]
    pub predicted_ms: Option<f64>,
    #[serde(default)]
    pub predicted_per_second: Option<f64>,
}

/// Full result of one chat completion: content plus the measurement data
/// that used to be discarded at the boundary (B4).
#[derive(Debug, Clone, Default, Serialize)]
pub struct ChatCompletionResult {
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timings: Option<Timings>,
}

/// Smallest inference backend interface shared by HTTP (`OpenAICompatibleSlmClient`)
/// and resident in-process runtimes (Threshold `llama-cpp-2`).
pub trait SlmBackend: Send + Sync {
    fn chat_completion_full<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        options: &'a ChatCompletionOptions,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ChatCompletionResult, SlmError>> + Send + 'a>,
    >;

    fn health_check_with_timeout<'a>(
        &'a self,
        timeout_seconds: Option<f64>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>>;

    fn describe(&self) -> String;
}

impl SlmBackend for OpenAICompatibleSlmClient {
    fn chat_completion_full<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        options: &'a ChatCompletionOptions,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ChatCompletionResult, SlmError>> + Send + 'a>,
    > {
        Box::pin(self.chat_completion_full(messages, options))
    }

    fn health_check_with_timeout<'a>(
        &'a self,
        timeout_seconds: Option<f64>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        Box::pin(self.health_check_with_timeout(timeout_seconds))
    }

    fn describe(&self) -> String {
        format!("{} ({})", self.base_url, self.model)
    }
}

/// Minimal async HTTP client for `/v1/chat/completions` endpoints.
#[derive(Debug, Clone)]
pub struct OpenAICompatibleSlmClient {
    base_url: String,
    model: String,
    api_key: String,
    timeout: Duration,
    http_retries: u32,
    retry_backoff: Duration,
    client: Client,
}

impl OpenAICompatibleSlmClient {
    pub fn new(
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: impl Into<String>,
        timeout_seconds: f64,
        http_retries: u32,
        retry_backoff_seconds: f64,
    ) -> Self {
        let timeout = Duration::from_secs_f64(timeout_seconds.max(0.0));
        let client = Client::builder()
            .timeout(timeout)
            .build()
            .unwrap_or_else(|_| Client::new());
        OpenAICompatibleSlmClient {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            model: model.into(),
            api_key: api_key.into(),
            timeout,
            http_retries,
            retry_backoff: Duration::from_secs_f64(retry_backoff_seconds.max(0.0)),
            client,
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    fn headers(&self, json_body: bool) -> reqwest::header::HeaderMap {
        let mut headers = reqwest::header::HeaderMap::new();
        if json_body {
            headers.insert(
                reqwest::header::CONTENT_TYPE,
                "application/json".parse().unwrap(),
            );
        }
        if !self.api_key.is_empty() {
            headers.insert(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", self.api_key).parse().unwrap(),
            );
        }
        headers
    }

    fn health_urls(&self) -> Vec<String> {
        let mut urls = Vec::new();
        if let Ok(parsed) = url::Url::parse(&self.base_url) {
            if let Some(host) = parsed.host_str() {
                let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
                // llama-server exposes /health at server root (e.g. http://127.0.0.1:8080/health)
                urls.push(format!("{}://{}{}/health", parsed.scheme(), host, port));
            }
        }
        // OpenAI-compatible servers (LM Studio, vLLM, xAI) expose /v1/models
        urls.push(format!("{}/models", self.base_url));
        urls
    }

    /// Checks whether the configured SLM endpoint is reachable and ready.
    pub async fn health_check(&self) -> bool {
        self.health_check_with_timeout(None).await
    }

    pub async fn health_check_with_timeout(&self, timeout_seconds: Option<f64>) -> bool {
        let timeout = timeout_seconds
            .map(Duration::from_secs_f64)
            .unwrap_or_else(|| self.timeout.min(Duration::from_secs(5)));
        let client = Client::builder()
            .timeout(timeout)
            .build()
            .unwrap_or_else(|_| Client::new());
        let headers = self.headers(false);
        for url in self.health_urls() {
            let mut req = client.get(&url).headers(headers.clone());
            req = req.timeout(timeout);
            match req.send().await {
                Ok(resp) if resp.status().is_success() => return true,
                _ => continue,
            }
        }
        false
    }

    /// Calls `/chat/completions` and returns the first choice's message content,
    /// retrying transient HTTP errors and connection failures with exponential backoff.
    pub async fn chat_completion(
        &self,
        messages: &[ChatMessage],
        opts: &ChatCompletionOptions,
    ) -> Result<String, SlmError> {
        Ok(self.chat_completion_full(messages, opts).await?.content)
    }

    /// Like [`chat_completion`](Self::chat_completion), but also returns
    /// `finish_reason`, `usage`, and llama.cpp `timings` when the server
    /// provides them (B4). Absent fields are `None`, not zeros.
    pub async fn chat_completion_full(
        &self,
        messages: &[ChatMessage],
        opts: &ChatCompletionOptions,
    ) -> Result<ChatCompletionResult, SlmError> {
        let url = format!("{}/chat/completions", self.base_url);
        let body = ChatCompletionRequest {
            model: &self.model,
            messages,
            temperature: opts.temperature,
            max_tokens: opts.max_tokens,
            grammar: opts.grammar.as_deref(),
            cache_prompt: opts.cache_prompt,
            frequency_penalty: opts.frequency_penalty.filter(|p| *p != 0.0),
            presence_penalty: opts.presence_penalty.filter(|p| *p != 0.0),
            dry_multiplier: opts.dry_multiplier.filter(|m| *m > 0.0),
            dry_allowed_length: if opts.dry_multiplier.map(|m| m > 0.0).unwrap_or(false) {
                opts.dry_allowed_length
            } else {
                None
            },
        };

        let mut last_error: Option<SlmError> = None;
        for attempt in 0..=self.http_retries {
            let resp = self
                .client
                .post(&url)
                .headers(self.headers(true))
                .json(&body)
                .send()
                .await;

            match resp {
                Ok(r) => {
                    let status = r.status();
                    let raw = r.text().await.unwrap_or_default();
                    if status.is_success() {
                        let parsed: Result<ChatCompletionResponse, _> =
                            serde_json::from_str(&raw);
                        let data = parsed.map_err(|e| SlmError::InvalidJson {
                            url: url.clone(),
                            detail: e.to_string(),
                        })?;
                        let ChatCompletionResponse { choices, finish_reason, usage, timings } = data;
                        let first = choices.into_iter().next().ok_or_else(|| {
                            SlmError::NoChoices(format!("{raw:.400}"))
                        })?;
                        let content = first.message.content.ok_or_else(|| {
                            SlmError::MissingContent(raw.chars().take(400).collect())
                        })?;
                        return Ok(ChatCompletionResult {
                            content,
                            finish_reason: first.finish_reason.or(finish_reason),
                            usage,
                            timings,
                        });
                    }
                    let err = SlmError::HttpStatus {
                        status: status.as_u16(),
                        url: url.clone(),
                        detail: raw.chars().take(400).collect(),
                    };
                    if TRANSIENT_HTTP_STATUSES.contains(&status.as_u16())
                        && attempt < self.http_retries
                    {
                        last_error = Some(err);
                        self.sleep_backoff(attempt).await;
                        continue;
                    }
                    return Err(err);
                }
                Err(e) => {
                    let err = SlmError::Unreachable {
                        url: url.clone(),
                        source: e,
                    };
                    if attempt < self.http_retries {
                        last_error = Some(err);
                        self.sleep_backoff(attempt).await;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| SlmError::Failed(url)))
    }

    async fn sleep_backoff(&self, attempt: u32) {
        if !self.retry_backoff.is_zero() {
            let factor = 2u32.saturating_pow(attempt);
            let dur = self.retry_backoff.saturating_mul(factor);
            tokio::time::sleep(dur).await;
        }
    }
}

// Minimal URL parsing without adding a dependency beyond reqwest's transitive `url`.
mod url {
    pub struct Url {
        scheme: String,
        host: String,
        port: Option<u16>,
    }
    impl Url {
        pub fn parse(s: &str) -> Result<Url, ()> {
            let (scheme, rest) = s.split_once("://").ok_or(())?;
            let (authority, _) = rest.split_once('/').unwrap_or((rest, ""));
            let (host, port) = match authority.split_once(':') {
                Some((h, p)) => (h.to_string(), p.parse::<u16>().ok()),
                None => (authority.to_string(), None),
            };
            if host.is_empty() {
                return Err(());
            }
            Ok(Url {
                scheme: scheme.to_string(),
                host,
                port,
            })
        }
        pub fn scheme(&self) -> &str {
            &self.scheme
        }
        pub fn host_str(&self) -> Option<&str> {
            Some(&self.host)
        }
        pub fn port(&self) -> Option<u16> {
            self.port
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_client() -> OpenAICompatibleSlmClient {
        OpenAICompatibleSlmClient::new(
            "http://127.0.0.1:1/v1",
            "test-model",
            "sk-test",
            2.0,
            0,
            0.0,
        )
    }

    #[test]
    fn base_url_trailing_slash_stripped() {
        let c = OpenAICompatibleSlmClient::new("http://x:8080/v1/", "m", "", 1.0, 0, 0.0);
        assert_eq!(c.base_url(), "http://x:8080/v1");
    }

    #[test]
    fn health_urls_cover_root_health_and_models() {
        let c = OpenAICompatibleSlmClient::new("http://127.0.0.1:8080/v1", "m", "", 1.0, 0, 0.0);
        let urls = c.health_urls();
        assert!(urls.contains(&"http://127.0.0.1:8080/health".to_string()));
        assert!(urls.contains(&"http://127.0.0.1:8080/v1/models".to_string()));
    }

    #[test]
    fn headers_omit_authorization_without_key_and_use_it_with_key() {
        // B1: no key held means no Authorization header — on any endpoint,
        // health checks included (health_check uses headers(false)).
        let no_key = OpenAICompatibleSlmClient::new("http://127.0.0.1:8080/v1", "m", "", 1.0, 0, 0.0);
        assert!(no_key.headers(false).get(reqwest::header::AUTHORIZATION).is_none());
        assert!(no_key.headers(true).get(reqwest::header::AUTHORIZATION).is_none());

        // An explicitly configured key still authenticates (fake value only;
        // never printed).
        let with_key = OpenAICompatibleSlmClient::new("http://127.0.0.1:8080/v1", "m", "sk-fake", 1.0, 0, 0.0);
        let headers = with_key.headers(false);
        let auth = headers.get(reqwest::header::AUTHORIZATION).unwrap().to_str().unwrap();
        assert!(auth.starts_with("Bearer sk-fake"));
        assert!(with_key.headers(true).get(reqwest::header::AUTHORIZATION).is_some());
    }

    #[test]
    fn response_parses_llamacpp_usage_timings_finish_reason() {
        // B4: a llama.cpp-shaped response round-trips all measurement fields.
        let raw = r#"{
            "choices": [{"message": {"content": "{\"id\": \"e\"}"}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 512, "completion_tokens": 40, "total_tokens": 552},
            "timings": {"prompt_n": 512, "prompt_ms": 120.5, "prompt_per_second": 4248.5,
                        "predicted_n": 40, "predicted_ms": 900.0, "predicted_per_second": 44.4}
        }"#;
        let parsed: ChatCompletionResponse = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.choices[0].finish_reason.as_deref(), Some("stop"));
        let u = parsed.usage.unwrap();
        assert_eq!(u.prompt_tokens, Some(512));
        assert_eq!(u.total_tokens, Some(552));
        let t = parsed.timings.unwrap();
        assert_eq!(t.prompt_ms, Some(120.5));
        assert_eq!(t.predicted_per_second, Some(44.4));
    }

    #[test]
    fn response_without_measurement_fields_degrades_to_none() {
        // B4: a plain OpenAI-compatible response has no usage/timings; they
        // must be unknown (None), not zeros pretending to be measurements.
        let raw = r#"{"choices": [{"message": {"content": "hi"}}]}"#;
        let parsed: ChatCompletionResponse = serde_json::from_str(raw).unwrap();
        assert!(parsed.usage.is_none());
        assert!(parsed.timings.is_none());
        assert!(parsed.choices[0].finish_reason.is_none());
    }

    #[test]
    fn chat_message_constructors() {
        let m = ChatMessage::system("s");
        assert_eq!(m.role, "system");
        assert_eq!(ChatMessage::user("u").role, "user");
        assert_eq!(ChatMessage::assistant("a").role, "assistant");
    }

    #[test]
    fn request_serialization_skips_unset_fields() {
        let msgs = vec![ChatMessage::user("hi")];
        let body = ChatCompletionRequest {
            model: "m",
            messages: &msgs,
            temperature: Some(0.7),
            max_tokens: Some(128),
            grammar: None,
            cache_prompt: None,
            frequency_penalty: None,
            presence_penalty: None,
            dry_multiplier: None,
            dry_allowed_length: None,
        };
        let v = serde_json::to_value(&body).unwrap();
        assert_eq!(v["model"], "m");
        assert_eq!(v["temperature"], 0.7);
        assert!(v.get("grammar").is_none());
        assert!(v.get("dry_multiplier").is_none());
        assert!(v.get("cache_prompt").is_none());
    }

    #[test]
    fn request_serialization_includes_dry_and_grammar() {
        let msgs = vec![ChatMessage::user("hi")];
        let body = ChatCompletionRequest {
            model: "m",
            messages: &msgs,
            temperature: None,
            max_tokens: None,
            grammar: Some("root ::= ..."),
            cache_prompt: Some(true),
            frequency_penalty: Some(0.5),
            presence_penalty: None,
            dry_multiplier: Some(0.5),
            dry_allowed_length: Some(6),
        };
        let v = serde_json::to_value(&body).unwrap();
        assert_eq!(v["grammar"], "root ::= ...");
        assert_eq!(v["cache_prompt"], true);
        assert_eq!(v["frequency_penalty"], 0.5);
        assert_eq!(v["dry_multiplier"], 0.5);
        assert_eq!(v["dry_allowed_length"], 6);
        assert!(v.get("temperature").is_none());
    }

    #[tokio::test]
    async fn health_check_false_on_unreachable_endpoint() {
        let c = test_client();
        assert!(!c.health_check_with_timeout(Some(1.0)).await);
    }

    #[tokio::test]
    async fn chat_completion_errors_on_unreachable_endpoint() {
        let c = test_client();
        let msgs = vec![ChatMessage::user("hello")];
        let opts = ChatCompletionOptions {
            temperature: Some(0.7),
            max_tokens: Some(16),
            ..Default::default()
        };
        let err = c.chat_completion(&msgs, &opts).await.unwrap_err();
        assert!(matches!(err, SlmError::Unreachable { .. }));
    }
}
