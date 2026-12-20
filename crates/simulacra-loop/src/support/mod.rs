//! Loop-local support ports.
//!
//! Faithful ports of the small cross-module helpers the loop calls
//! (`golem_memory`, `goal_evolution`, `relationship_memory`, and the
//! `recall` / `learning` / `residue` loop modules), plus a functional subset
//! of the `golem_voice` surface the lifecycle uses. These live here so
//! `simulacra-loop` compiles standalone; the dedicated `simulacra-memory`,
//! `simulacra-goals` and `simulacra-voice` crates own the authoritative ports.

pub mod goals;
pub mod learning;
pub mod memory;
pub mod recall;
pub mod relationships;
pub mod residue;
pub mod voice;

use crate::Json;
use serde_json::Value;

/// Coerce a missing/null value to an empty JSON array (mirrors Python's
/// `entry.get("cues", [])` over a missing key).
pub trait OrEmptyArray {
    fn or_empty_array(self) -> Json;
}
impl OrEmptyArray for Json {
    fn or_empty_array(self) -> Json {
        if self.is_null() {
            Json::Array(vec![])
        } else {
            self
        }
    }
}

/// Borrow an optional nested object as a map (empty map for non-objects).
pub fn obj_of(v: &Json) -> &serde_json::Map<String, Json> {
    v.as_object().map(|m| m.as_ref()).unwrap_or_else(|| {
        static EMPTY: std::sync::OnceLock<serde_json::Map<String, Json>> = std::sync::OnceLock::new();
        EMPTY.get_or_init(serde_json::Map::new)
    })
}

/// Re-export for submodules.
pub(crate) use crate::{arr, b, get, get_b, get_f, get_i, get_obj, get_s, i, is_int, obj, s, LoopError, Result};

#[allow(unused_imports)]
pub(crate) use Value;
