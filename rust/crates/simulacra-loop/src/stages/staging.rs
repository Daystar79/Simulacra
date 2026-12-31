//! Stage 4 (port of `golem_stages/staging.py`): classify pressure and resolve
//! the active focus for drive arbitration.

use super::psychology::{hit_realm_key, realm_profile};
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
    // Psychology stays with the active focus; a latent hit colors the turn
    // but doesn't hijack her identity for a tick.
    t.hit_realm_key = hit_realm_key(&t.realm_hits, &t.active_realm_key);
    t.psychology_profile = realm_profile(&t.realm_psychology, &t.active_realm_key);
    if t.psychology_profile.is_some() {
        t.rules.push(format!("REALM_PSYCHOLOGY:{}", t.active_realm_key));
    }
    if t.hit_realm_key != t.active_realm_key {
        t.rules.push(format!("LATENT_REALM_ACTIVATED:{}", t.hit_realm_key));
    }
}
