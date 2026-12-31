//! # MFP — Model Function Protocol
//!
//! MFP defines the hooks that let the SLM (small language model) call external
//! tools during a turn. A turn may emit one or more [`MfpRequest`]s; the
//! [`MfpDispatcher`] routes each request to a registered [`MfpTool`] and wraps
//! the outcome in an [`MfpResponse`] that is fed back into the model context.
//!
//! ## Tool families
//!
//! * [`tools::imaging`] — image generation
//! * [`tools::web_search`] — web search
//! * [`tools::file_io`] — sandboxed file I/O (path-confined to a root)
//! * [`tools::tts_stt`] — text-to-speech / speech-to-text
//! * [`tools::calendar`] — calendar events
//! * [`tools::notifications`] — push-style notifications
//!
//! Every family ships a domain trait plus a deterministic mock/stub
//! implementation suitable for tests and offline development.

pub mod dispatcher;
pub mod policy;
pub mod protocol;
pub mod provenance;
pub mod tools;

pub use dispatcher::MfpDispatcher;
pub use policy::{ActionGrant, GrantPolicy};
pub use protocol::{
    ActionSpec, MfpError, MfpErrorCode, MfpRegistry, MfpRequest, MfpResponse, RequestIdentity, ToolSpec,
};
pub use provenance::{InMemoryLedger, ToolCallRecord, ToolLedger};
pub use tools::MfpTool;
