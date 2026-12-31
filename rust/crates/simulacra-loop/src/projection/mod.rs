//! Host decision-context projection, repetition signals, and rendering
//! guidance (port of `golem_loop_modules/projection.py`).

pub mod context;
pub mod plain;
pub mod guidance;
pub mod text;

pub use context::{
    build_packet_tiers, decision_context, enrich_request, host_cognitive_regime, pending_request,
    prompt_cache_split, prompt_cache_split_latched, STATIC_PREFIX_KEYS,
};
pub use guidance::{
    body_echo, cue_band, expression_guidance, intimacy_render, BODY_ECHO_FIELDS, BODY_FEEDBACK_GUIDANCE,
    HUNGER_GUIDANCE, VOICE_DISCIPLINE_GUIDANCE,
};
pub use text::{
    compact_recent_events, is_tuck_in, memory_cue_text, message_text, repeated_action_pattern,
    repeated_reply_pattern, resolve_relationship_target,
};

use crate::Json;
use serde_json::Map;

pub(crate) trait MaxNull {
    fn max_null(self) -> Json;
}
impl MaxNull for Json {
    fn max_null(self) -> Json {
        if self.is_null() { Json::Object(Map::new()) } else { self }
    }
}
