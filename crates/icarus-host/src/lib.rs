//! Icarus: SLM host binding and persistent loop for Simulacra / Golem.
//!
//! Rust port of the Python `icarus` package:
//! - [`config`] — `icarus/config.py`
//! - [`contract`] — `icarus/contract.py` (+ embedded GBNF grammar)
//! - [`decision`] — `icarus/decision.py`
//! - [`loop_host`] — `icarus/loop_host.py`
//! - [`slm_client`] — `icarus/slm_client.py`

pub mod config;
pub mod contract;
pub mod decision;
pub mod host_api;
pub mod loop_host;
pub mod slm_client;
pub mod stream;
pub mod wire;

pub use config::IcarusConfig;
pub use contract::{render_golem_decision_gbnf, GOLEM_DECISION_GBNF};
pub use decision::{
    build_messages, compact_request, parse_decision, ParseDecisionOptions,
};
pub use loop_host::{
    build_client, format_chat_reply, issue_category, validate_init_files, AttemptStats, DecideCallback,
    LoopHost, TurnStats,
};
pub use slm_client::{
    ChatCompletionOptions, ChatCompletionResult, ChatMessage, OpenAICompatibleSlmClient, SlmBackend,
    SlmError, Timings, Usage,
};
