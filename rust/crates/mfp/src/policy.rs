//! D1: per-character grants for tool actions.
//!
//! The host supplies a [`GrantPolicy`]; the dispatcher consults it before any
//! tool is called. Default is **deny**: a character can only reach tools and
//! actions someone explicitly granted her. A model asking nicely is not
//! authorization — identity comes from the host, never from the request payload.

use std::collections::HashMap;

use chrono::{DateTime, Timelike, Utc};
use serde::{Deserialize, Serialize};

/// Grant for one (character, tool, action) triple. `"*"` as the action grants
/// every action of the tool.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionGrant {
    /// Optional quiet hours as UTC hour range [start, end); a request inside
    /// the range refuses with `QuietHours` instead of running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_utc: Option<(u8, u8)>,
    /// Optional rate limit: at most `max_calls` in the trailing `window_secs`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_calls: Option<u32>,
    #[serde(default = "default_window", skip_serializing_if = "is_default_window")]
    pub window_secs: u64,
}

fn default_window() -> u64 {
    3600
}

fn is_default_window(v: &u64) -> bool {
    *v == default_window()
}

impl ActionGrant {
    pub fn allow() -> Self {
        Self::default()
    }

    pub fn with_quiet_utc(mut self, start: u8, end: u8) -> Self {
        self.quiet_utc = Some((start, end));
        self
    }

    pub fn with_rate_limit(mut self, max_calls: u32, window_secs: u64) -> Self {
        self.max_calls = Some(max_calls);
        self.window_secs = window_secs;
        self
    }

    /// True when `now` (UTC hour) falls inside the quiet-hours range.
    pub fn in_quiet_hours(&self, now: DateTime<Utc>) -> bool {
        let Some((start, end)) = self.quiet_utc else {
            return false;
        };
        let hour = now.hour() as i64;
        let (start, end) = (start as i64, end as i64);
        if start == end {
            return false;
        }
        if start < end {
            start <= hour && hour < end
        } else {
            hour >= start || hour < end
        }
    }
}

/// Per-character, per-tool, per-action grants. Empty policy = deny everything.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GrantPolicy {
    /// character -> tool -> action -> grant. Action `"*"` covers the tool.
    grants: HashMap<String, HashMap<String, HashMap<String, ActionGrant>>>,
}

impl GrantPolicy {
    pub fn new() -> Self {
        Self::default()
    }

    /// Grant `action` of `tool` to `character`. `"*"` grants all actions.
    pub fn grant(
        &mut self,
        character: impl Into<String>,
        tool: impl Into<String>,
        action: impl Into<String>,
        grant: ActionGrant,
    ) -> &mut Self {
        self.grants
            .entry(character.into())
            .or_default()
            .entry(tool.into())
            .or_default()
            .insert(action.into(), grant);
        self
    }

    /// Look up the grant for (character, tool, action). Exact action first,
    /// then the `"*"` tool-wide grant. `None` means not granted (deny).
    pub fn lookup(&self, character: &str, tool: &str, action: &str) -> Option<&ActionGrant> {
        let tools = self.grants.get(character)?;
        let actions = tools.get(tool)?;
        actions.get(action).or_else(|| actions.get("*"))
    }

    /// True when the character holds any grant for the tool/action.
    pub fn allows(&self, character: &str, tool: &str, action: &str) -> bool {
        self.lookup(character, tool, action).is_some()
    }

    /// All character ids with any grant (introspection/tests).
    pub fn characters(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.grants.keys().map(String::as_str).collect();
        v.sort_unstable();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn default_policy_denies_everything() {
        let p = GrantPolicy::new();
        assert!(!p.allows("ava", "web_search", "search"));
        assert!(p.lookup("ava", "web_search", "search").is_none());
    }

    #[test]
    fn grants_are_per_character_and_do_not_leak() {
        let mut p = GrantPolicy::new();
        p.grant("ava", "web_search", "search", ActionGrant::allow());
        assert!(p.allows("ava", "web_search", "search"));
        assert!(!p.allows("mira", "web_search", "search"), "no cross-character leak");
        assert!(!p.allows("ava", "web_search", "fetch"), "action must match");
        assert!(!p.allows("ava", "imaging", "generate"));
    }

    #[test]
    fn wildcard_action_grant_covers_all_actions() {
        let mut p = GrantPolicy::new();
        p.grant("ava", "file_io", "*", ActionGrant::allow());
        assert!(p.allows("ava", "file_io", "read"));
        assert!(p.allows("ava", "file_io", "write"));
        assert!(!p.allows("ava", "file_io2", "read"));
    }

    #[test]
    fn quiet_hours_detection() {
        let g = ActionGrant::allow().with_quiet_utc(22, 6);
        let at = |h| Utc.with_ymd_and_hms(2026, 12, 20, h, 0, 0).unwrap();
        assert!(g.in_quiet_hours(at(23)));
        assert!(g.in_quiet_hours(at(2)));
        assert!(!g.in_quiet_hours(at(12)));
        assert!(!ActionGrant::allow().in_quiet_hours(at(23)), "no quiet hours configured");
    }

    #[test]
    fn policy_serializes() {
        let mut p = GrantPolicy::new();
        p.grant("ava", "notifications", "send",
                ActionGrant::allow().with_quiet_utc(23, 7).with_rate_limit(1, 3600));
        let s = serde_json::to_string(&p).unwrap();
        let back: GrantPolicy = serde_json::from_str(&s).unwrap();
        assert!(back.allows("ava", "notifications", "send"));
        let g = back.lookup("ava", "notifications", "send").unwrap();
        assert_eq!(g.quiet_utc, Some((23, 7)));
        assert_eq!(g.max_calls, Some(1));
    }
}
