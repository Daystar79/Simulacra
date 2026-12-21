//! Imaging tool: image generation. Ships [`MockImageGenerator`], a
//! deterministic stub that returns placeholder image bytes.

use async_trait::async_trait;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::protocol::{ActionSpec, MfpError, MfpErrorCode};
use crate::tools::{ensure_object, opt_u64, req_str, MfpTool};

pub const MIN_DIM: u64 = 16;
pub const MAX_DIM: u64 = 4096;

/// A generated image plus the prompt metadata that produced it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeneratedImage {
    pub prompt: String,
    pub revised_prompt: Option<String>,
    pub width: u32,
    pub height: u32,
    /// Container format, e.g. `"png"`.
    pub format: String,
    /// Base64-encoded image bytes.
    pub data_base64: String,
    pub seed: u64,
}

/// Domain interface for image generation backends.
#[async_trait]
pub trait ImageGenerator: Send + Sync {
    async fn generate_image(
        &self,
        prompt: &str,
        width: u32,
        height: u32,
        seed: Option<u64>,
    ) -> Result<GeneratedImage, MfpError>;
}

/// Deterministic mock: "image bytes" are a base64 encoding of a descriptive
/// placeholder string, so tests can verify round-tripping without a model.
pub struct MockImageGenerator;

#[async_trait]
impl ImageGenerator for MockImageGenerator {
    async fn generate_image(
        &self,
        prompt: &str,
        width: u32,
        height: u32,
        seed: Option<u64>,
    ) -> Result<GeneratedImage, MfpError> {
        if prompt.trim().is_empty() {
            return Err(MfpError::invalid_payload("prompt must not be empty"));
        }
        let w = u64::from(width);
        let h = u64::from(height);
        if !(MIN_DIM..=MAX_DIM).contains(&w) || !(MIN_DIM..=MAX_DIM).contains(&h) {
            return Err(MfpError::invalid_payload(format!(
                "width/height must be within {MIN_DIM}..={MAX_DIM}, got {w}x{h}"
            )));
        }
        let seed = seed.unwrap_or_else(|| {
            // Deterministic "random" seed derived from the prompt.
            prompt.bytes().fold(0u64, |acc, b| acc.wrapping_mul(31).wrapping_add(u64::from(b)))
        });
        let placeholder = format!("MOCK-PNG:{prompt}:{w}x{h}:seed={seed}");
        Ok(GeneratedImage {
            prompt: prompt.to_string(),
            revised_prompt: None,
            width,
            height,
            format: "png".to_string(),
            data_base64: base64::engine::general_purpose::STANDARD.encode(placeholder),
            seed,
        })
    }
}

#[async_trait]
impl MfpTool for MockImageGenerator {
    fn is_mock(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "imaging"
    }

    fn description(&self) -> &str {
        "Image generation (mock backend)."
    }

    fn actions(&self) -> Vec<ActionSpec> {
        vec![ActionSpec::new("generate", "Generate an image from a text prompt.").with_schema(json!({
            "type": "object",
            "required": ["prompt"],
            "properties": {
                "prompt": {"type": "string"},
                "width": {"type": "integer", "minimum": MIN_DIM, "maximum": MAX_DIM},
                "height": {"type": "integer", "minimum": MIN_DIM, "maximum": MAX_DIM},
                "seed": {"type": "integer"}
            }
        }))]
    }

    async fn call(&self, action: &str, payload: &Value) -> Result<Value, MfpError> {
        match action {
            "generate" => {
                ensure_object(payload)?;
                let prompt = req_str(payload, "prompt")?;
                let width = opt_u64(payload, "width", 1024)? as u32;
                let height = opt_u64(payload, "height", 1024)? as u32;
                let seed = match payload.get("seed") {
                    Some(Value::Null) | None => None,
                    Some(v) => Some(v.as_u64().ok_or_else(|| {
                        MfpError::invalid_payload("payload field 'seed' must be a u64")
                    })?),
                };
                let img = self.generate_image(prompt, width, height, seed).await?;
                Ok(serde_json::to_value(img).map_err(|e| {
                    MfpError::new(MfpErrorCode::ToolFailure, e.to_string())
                })?)
            }
            other => Err(MfpError::unknown_action(self.name(), other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[tokio::test]
    async fn mock_generate_roundtrip() {
        let gen = MockImageGenerator;
        let img = gen.generate_image("a red cube", 512, 256, Some(7)).await.unwrap();
        assert_eq!(img.width, 512);
        assert_eq!(img.height, 256);
        assert_eq!(img.seed, 7);
        assert_eq!(img.format, "png");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(&img.data_base64)
            .unwrap();
        let text = String::from_utf8(decoded).unwrap();
        assert!(text.contains("a red cube"));
        assert!(text.contains("512x256"));
        assert!(text.contains("seed=7"));
    }

    #[tokio::test]
    async fn mock_generate_default_seed_is_deterministic() {
        let gen = MockImageGenerator;
        let a = gen.generate_image("same prompt", 64, 64, None).await.unwrap();
        let b = gen.generate_image("same prompt", 64, 64, None).await.unwrap();
        assert_eq!(a.seed, b.seed);
        assert_eq!(a.data_base64, b.data_base64);
        let c = gen.generate_image("other prompt", 64, 64, None).await.unwrap();
        assert_ne!(a.seed, c.seed);
    }

    #[tokio::test]
    async fn mock_rejects_empty_prompt_and_bad_dims() {
        let gen = MockImageGenerator;
        assert_eq!(
            gen.generate_image("  ", 64, 64, None).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
        assert_eq!(
            gen.generate_image("x", 8, 64, None).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
        assert_eq!(
            gen.generate_image("x", 64, 99999, None).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
    }

    #[tokio::test]
    async fn mfp_tool_generate_action() {
        let tool = MockImageGenerator;
        assert_eq!(tool.name(), "imaging");
        let resp = tool
            .call("generate", &json!({"prompt": "sky", "width": 128, "height": 128, "seed": 3}))
            .await
            .unwrap();
        assert_eq!(resp["width"], 128);
        assert_eq!(resp["seed"], 3);
        assert_eq!(resp["prompt"], "sky");
    }

    #[tokio::test]
    async fn mfp_tool_generate_defaults() {
        let tool = MockImageGenerator;
        let resp = tool.call("generate", &json!({"prompt": "sky"})).await.unwrap();
        assert_eq!(resp["width"], 1024);
        assert_eq!(resp["height"], 1024);
    }

    #[tokio::test]
    async fn mfp_tool_rejects_bad_payload_and_action() {
        let tool = MockImageGenerator;
        let err = tool.call("generate", &json!({"width": 64})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        let err = tool.call("generate", &json!([1, 2])).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
        let err = tool.call("paint", &json!({})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::UnknownAction);
    }

    #[test]
    fn spec_lists_generate_action() {
        let tool = MockImageGenerator;
        let spec = tool.spec();
        assert_eq!(spec.name, "imaging");
        assert_eq!(spec.actions.len(), 1);
        assert_eq!(spec.actions[0].name, "generate");
    }
}
