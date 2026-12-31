//! Text-to-speech / speech-to-text tool. Ships [`MockSpeechEngine`], a
//! deterministic stub: "audio" is just the base64 of the text (TTS) and the
//! transcript is the decoded text (STT).

use async_trait::async_trait;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::protocol::{ActionSpec, MfpError, MfpErrorCode};
use crate::tools::{ensure_object, opt_str, req_str, MfpTool};

pub const DEFAULT_VOICE: &str = "mock-default";
pub const AUDIO_FORMAT: &str = "wav";

/// Synthesized speech output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynthesizedSpeech {
    pub text: String,
    pub voice: String,
    pub format: String,
    /// Base64-encoded audio bytes.
    pub audio_base64: String,
    /// Mock duration estimate in milliseconds (≈ 60 ms per word).
    pub duration_ms: u64,
}

/// Speech-to-text output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcription {
    pub text: String,
    pub language: String,
    pub confidence: f64,
}

/// Domain interface for speech engines.
#[async_trait]
pub trait SpeechEngine: Send + Sync {
    async fn synthesize(&self, text: &str, voice: Option<&str>) -> Result<SynthesizedSpeech, MfpError>;
    async fn transcribe(&self, audio_base64: &str) -> Result<Transcription, MfpError>;
}

/// Deterministic mock speech engine.
pub struct MockSpeechEngine;

#[async_trait]
impl SpeechEngine for MockSpeechEngine {
    async fn synthesize(&self, text: &str, voice: Option<&str>) -> Result<SynthesizedSpeech, MfpError> {
        if text.trim().is_empty() {
            return Err(MfpError::invalid_payload("text must not be empty"));
        }
        let words = text.split_whitespace().count() as u64;
        Ok(SynthesizedSpeech {
            text: text.to_string(),
            voice: voice.unwrap_or(DEFAULT_VOICE).to_string(),
            format: AUDIO_FORMAT.to_string(),
            audio_base64: base64::engine::general_purpose::STANDARD.encode(text.as_bytes()),
            duration_ms: words * 60,
        })
    }

    async fn transcribe(&self, audio_base64: &str) -> Result<Transcription, MfpError> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(audio_base64)
            .map_err(|e| MfpError::invalid_payload(format!("audio_base64 is not valid base64: {e}")))?;
        let text = String::from_utf8(bytes)
            .map_err(|_| MfpError::invalid_payload("decoded audio is not valid UTF-8 text"))?;
        if text.trim().is_empty() {
            return Err(MfpError::invalid_payload("audio contained no speech"));
        }
        Ok(Transcription {
            text,
            language: "en".to_string(),
            confidence: 1.0,
        })
    }
}

#[async_trait]
impl MfpTool for MockSpeechEngine {
    fn is_mock(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "tts_stt"
    }

    fn description(&self) -> &str {
        "Text-to-speech and speech-to-text (mock backend)."
    }

    fn actions(&self) -> Vec<ActionSpec> {
        vec![
            ActionSpec::new("tts", "Synthesize speech from text.").with_schema(json!({
                "required": ["text"],
                "properties": {"text": {"type": "string"}, "voice": {"type": "string"}}
            })),
            ActionSpec::new("stt", "Transcribe base64 audio to text.").with_schema(json!({
                "required": ["audio_base64"]
            })),
        ]
    }

    async fn call(&self, action: &str, payload: &Value) -> Result<Value, MfpError> {
        ensure_object(payload)?;
        match action {
            "tts" => {
                let text = req_str(payload, "text")?;
                let voice = opt_str(payload, "voice")?;
                let speech = self.synthesize(text, voice).await?;
                Ok(serde_json::to_value(speech)
                    .map_err(|e| MfpError::new(MfpErrorCode::ToolFailure, e.to_string()))?)
            }
            "stt" => {
                let audio = req_str(payload, "audio_base64")?;
                let t = self.transcribe(audio).await?;
                Ok(serde_json::to_value(t)
                    .map_err(|e| MfpError::new(MfpErrorCode::ToolFailure, e.to_string()))?)
            }
            other => Err(MfpError::unknown_action(self.name(), other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tts_produces_decodable_audio() {
        let eng = MockSpeechEngine;
        let s = eng.synthesize("hello there world", None).await.unwrap();
        assert_eq!(s.voice, DEFAULT_VOICE);
        assert_eq!(s.format, AUDIO_FORMAT);
        assert_eq!(s.duration_ms, 180);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&s.audio_base64)
            .unwrap();
        assert_eq!(bytes, b"hello there world");
    }

    #[tokio::test]
    async fn stt_roundtrips_tts() {
        let eng = MockSpeechEngine;
        let s = eng.synthesize("round trip", Some("voice-b")).await.unwrap();
        assert_eq!(s.voice, "voice-b");
        let t = eng.transcribe(&s.audio_base64).await.unwrap();
        assert_eq!(t.text, "round trip");
        assert_eq!(t.language, "en");
        assert!((t.confidence - 1.0).abs() < f64::EPSILON);
    }

    #[tokio::test]
    async fn validates_inputs() {
        let eng = MockSpeechEngine;
        assert_eq!(
            eng.synthesize(" ", None).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
        assert_eq!(
            eng.transcribe("!!!not-base64!!!").await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
        // Valid base64 but empty payload.
        let empty = base64::engine::general_purpose::STANDARD.encode("");
        assert_eq!(
            eng.transcribe(&empty).await.unwrap_err().code,
            MfpErrorCode::InvalidPayload
        );
    }

    #[tokio::test]
    async fn mfp_tool_actions() {
        let tool = MockSpeechEngine;
        assert_eq!(tool.name(), "tts_stt");
        let tts = tool.call("tts", &json!({"text": "hi", "voice": "v1"})).await.unwrap();
        assert_eq!(tts["voice"], "v1");
        let stt = tool.call("stt", &json!({"audio_base64": tts["audio_base64"]})).await.unwrap();
        assert_eq!(stt["text"], "hi");
        let err = tool.call("speak", &json!({})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::UnknownAction);
        let err = tool.call("tts", &json!({"text": 5})).await.unwrap_err();
        assert_eq!(err.code, MfpErrorCode::InvalidPayload);
    }
}
