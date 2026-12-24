//! # Host API — unified contracts and hooks for host applications
//!
//! This module is the single entry point for host AI / SLM / Phone / Desktop
//! applications to wire into the SimulacraRust runtime. It re-exports the
//! decision contract, the loop driving primitives, the SLM client, the MFP
//! tool hooks, and the GBNF grammar for llama.cpp constrained decoding.
//!
//! ## Quick start
//!
//! ```no_run
//! use icarus_host::host_api::*;
//!
//! // 1. Configure the host
//! let config = HostConfig::default();
//!
//! // 2. Get the decision contract (for prompt engineering)
//! let gbnf = decision_grammar();
//! let keys = allowed_decision_keys();
//!
//! // 3. Drive the loop: prepare -> decide -> resolve
//! //    (see LoopHost for the full driver)
//! ```

use serde_json::Value;

// ---------------------------------------------------------------------------
// Decision contract
// ---------------------------------------------------------------------------

pub use crate::contract::{
    render_golem_decision_gbnf, GOLEM_DECISION_GBNF, PRESENTATION_FIELDS,
    ALLOWED_DECISION_KEYS, VALID_APPRAISAL_KEYS, VALID_ACTIVITY_OPS,
    VALID_REMEMBER_KINDS, VALID_PRESSING_NEEDS, VALID_BEHAVIOR_CHOICES,
    BODY_STIMULUS_FIELDS, SYSTEM_TERMS, TELEMETRY_BLEED_TERMS,
    is_valid_somatic_location,
};

/// The canonical GBNF grammar for llama.cpp constrained decoding.
pub fn decision_grammar() -> &'static str {
    GOLEM_DECISION_GBNF
}

/// All top-level keys a decision JSON may contain.
pub fn allowed_decision_keys() -> &'static std::collections::HashSet<&'static str> {
    &ALLOWED_DECISION_KEYS
}

// ---------------------------------------------------------------------------
// Loop driving primitives
// ---------------------------------------------------------------------------

pub use crate::decision::{
    build_messages, compact_request, parse_decision, parse_decision_with_repairs,
    ParseDecisionOptions, SYSTEM_PROMPT_COMPACT, SYSTEM_PROMPT_FULL,
};
pub use crate::loop_host::{
    LoopHost, DecideCallback, TurnStats, AttemptStats, build_client,
    format_chat_reply, issue_category, validate_init_files,
};
pub use crate::config::IcarusConfig as HostConfig;

// ---------------------------------------------------------------------------
// SLM client (llama.cpp / Ollama / LM Studio / vLLM / Grok)
// ---------------------------------------------------------------------------

pub use crate::slm_client::{
    OpenAICompatibleSlmClient, SlmBackend, ChatCompletionOptions,
    ChatCompletionResult, ChatMessage, SlmError, Timings, Usage,
};

/// SLM client options that expose llama.cpp-specific features.
pub fn llama_cpp_options() -> ChatCompletionOptions {
    ChatCompletionOptions {
        grammar: Some(GOLEM_DECISION_GBNF.to_string()),
        cache_prompt: Some(true),
        dry_multiplier: Some(1.5),
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------
// MFP tool hooks (external tooling for the SLM)
// ---------------------------------------------------------------------------

pub use mfp::{
    MfpDispatcher, MfpRequest, MfpResponse, MfpRegistry, MfpTool,
    ActionSpec, ToolSpec, RequestIdentity, MfpError, MfpErrorCode,
    ActionGrant, GrantPolicy, InMemoryLedger, ToolCallRecord, ToolLedger,
};

/// Create a dispatcher with an empty registry; register tools individually.
pub fn default_dispatcher() -> MfpDispatcher {
    MfpDispatcher::new(MfpRegistry::new())
}

// ---------------------------------------------------------------------------
// Wire protocol (external decider over newline-delimited JSON)
// ---------------------------------------------------------------------------

pub use crate::wire::{WIRE_PROTOCOL_NAME, WIRE_PROTOCOL_VERSION};

// ---------------------------------------------------------------------------
// Stream helpers (SSE / NDJSON streaming of model output)
// ---------------------------------------------------------------------------

pub use crate::stream;
