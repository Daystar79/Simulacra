//! Stage 4 (port of `golem_stages/staging.py`): classify pressure and resolve
//! the active focus for drive arbitration.

use super::TickContext;
use crate::golem::somatic;
use crate::get_s;

pub fn stage_staging(t: &mut TickContext) {
    t.tier = if t.stress >= 65 {
        "macro".to_string()
    } else if t.stress >= 35 {
        "moderate".to_string()
    } else {
        "micro".to_string()
    };
    t.active_realm_key = somatic::parse_realm_num(get_s(&t.state, "active_focus").unwrap_or(""));
}
