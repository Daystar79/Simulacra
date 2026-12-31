//! Web search tool. Ships [`MockWebSearcher`], a deterministic stub returning
//! canned hits derived from the query (no network access).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::protocol::{ActionSpec, MfpError};
use crate::tools::{ensure_object, opt_u64, req_str, MfpTool};

pub const DEFAULT_MAX_RESULTS: u64 = 5;
pub const HARD_MAX_RESULTS: u64 = 20;

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub rank: u32,
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// Domain interface for web search backends.
#[async_trait]
pub trait WebSearcher: Send + Sync {
    async fn search(&self, query: &str, max_results: usize) -> Result<Vec<SearchHit>, MfpError>;
}

/// Deterministic mock searcher: synthesizes hits from the query text.
pub struct MockWebSearcher;

#[async_trait]
impl WebSearcher for MockWebSearcher {
    async fn search(&self, query: &str, max_results: usize) -> Result<Vec<SearchHit>, MfpError> {
        if query.trim().is_empty() {
            return Err(MfpError::invalid_payload("query must not be empty"));
        }
        if max_results == 0 {
            return Err(MfpError::invalid_payload("max_results must be >= 1"));
        }
        let max_results = max_results.min(HARD_MAX_RESULTS as usize);
        let q = query.trim();
        Ok((1..=max_results as u32)
            .map(|rank| SearchHit {
                rank,
                title: format!("Mock result #{rank} for \"{q}\""),
                url: format!("https://mock.invalid/search?q={}&rank={rank}", urlencode(q)),
                snippet: format!("Snippet {rank}: the mock backend found '{q}' in a pretend index."),
            })
            .collect())
    }
}

/// Minimal percent-encoding for the mock URLs (spaces and a few symbols).
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[async_trait]
impl MfpTool for MockWebSearcher {
    fn is_mock(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "web_search"
    }

    fn description(&self) -> &str {
        "Web search (mock backend, no network)."
    }

    fn actions(&self) -> Vec<ActionSpec> {
        vec![ActionSpec::new("search", "Search the web for a query.").with_schema(json!({
            "type": "object",
            "required": ["query"],
            "properties": {
                "query": {"type": "string"},
                "max_results": {"type": "integer", "minimum": 1, "maximum": HARD_MAX_RESULTS}
            }
        }))]
    }

    async fn call(&self, action: &str, payload: &Value) -> Result<Value, MfpError> {
        match action {
            "search" => {
                ensure_object(payload)?;
                let query = req_str(payload, "query")?;
                let max_results = opt_u64(payload, "max_results", DEFAULT_MAX_RESULTS)?;
                let hits = self.search(query, max_results as usize).await?;
                Ok(json!({"query": query, "hits": hits}))
            }
            other => Err(MfpError::unknown_action(self.name(), other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::MfpErrorCode;

    #[tokio::test]
    async fn mock_search_returns_ranked_hits() {
        let s = MockWebSearcher;
        let hits = s.search("rust async", 3).await.unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].rank, 1);
        assert_eq!(hits[2].rank, 3);
        assert!(hits[0].title.contains("rust async"));
        assert!(hits[0].url.contains("rust%20async"));
    }

    #[tokio::test]
    async fn mock_search_caps_max_results() {
        let s = MockWebSearcher;
        let hits = s.search("q", 1000).await.unwrap();
        assert_eq!(hits.len(), HARD_MAX_RESULTS as usize);
    }

    #[tokio::test]
    async fn mock_search_validates_input() {
        let s = MockWebSearcher;
        assert_eq!(
            s.search("  ", 5).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
        assert_eq!(
            s.search("q", 0).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
    }

    #[tokio::test]
    async fn mfp_tool_search_action() {
        let tool = MockWebSearcher;
        assert_eq!(tool.name(), "web_search");
        let resp = tool
            .call("search", &json!({"query": "mfp", "max_results": 2}))
            .await
            .unwrap();
        assert_eq!(resp["query"], "mfp");
        assert_eq!(resp["hits"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn mfp_tool_search_defaults_and_errors() {
        let tool = MockWebSearcher;
        let resp = tool.call("search", &json!({"query": "mfp"})).await.unwrap();
        assert_eq!(
            resp["hits"].as_array().unwrap().len(),
            DEFAULT_MAX_RESULTS as usize
        );
        let err = tool.call("search", &json!({})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        let err = tool.call("fetch", &json!({})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::UnknownAction);
    }

    #[test]
    fn urlencode_handles_specials() {
        assert_eq!(urlencode("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(urlencode("plain-1.0~ok"), "plain-1.0~ok");
    }
}
