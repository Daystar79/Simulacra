//! # simulacra-loop
//!
//! The persistent Golem loop: `wake_character`, `resolve`, `advance`,
//! `pending_request`, decision-context projection, and the CLI facade.
//!
//! Rust port of `scripts/golem_loop.py` and `scripts/golem_loop_modules/`
//! (plus the `golem.py` tick orchestrator and `golem_stages/` pipeline).
//!
//! Payloads (events, decisions, requests, ticks, runtime config) are
//! `serde_json::Value`, mirroring the Python dict-heavy data flow; all
//! persistence goes through `rusqlite`, all time through `chrono`.

pub mod activities;
pub mod behavior;
pub mod cache;
pub mod container;
pub mod db;
pub mod decision_packet;
pub mod dreams;
pub mod drift;
pub mod drives;
pub mod focus;
pub mod golem;
pub mod host_notes;
pub mod initiative;
pub mod lifecycle;
pub mod operator_queue;
pub mod projection;
pub mod reading;
pub mod stages;
pub mod timeline;
pub mod wake;
pub mod world;

use serde_json::{Map, Value};
use std::fmt;

/// Dynamic JSON payload type used across the loop (events, decisions,
/// requests, ticks, runtime config), mirroring the Python dicts.
pub type Json = Value;

/// Result type for loop operations. Python `ValueError` maps to
/// [`LoopError::Invalid`]; SQLite/JSON/YAML/IO errors map to their variants.
pub type Result<T> = std::result::Result<T, LoopError>;

#[derive(thiserror::Error, Debug)]
pub enum LoopError {
    /// Python `ValueError`: invalid input, validation failure, contract breach.
    #[error("{0}")]
    Invalid(String),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Yaml(#[from] serde_yaml::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl LoopError {
    pub fn invalid<S: Into<String>>(msg: S) -> Self {
        LoopError::Invalid(msg.into())
    }
}

impl From<fmt::Error> for LoopError {
    fn from(e: fmt::Error) -> Self {
        LoopError::Invalid(e.to_string())
    }
}

impl From<simulacra_goals::GoalError> for LoopError {
    fn from(e: simulacra_goals::GoalError) -> Self {
        match e {
            simulacra_goals::GoalError::Invalid(m) => LoopError::Invalid(m),
            simulacra_goals::GoalError::Sqlite(e) => LoopError::Db(e),
            simulacra_goals::GoalError::Json(e) => LoopError::Json(e),
        }
    }
}

impl From<simulacra_memory::MemoryError> for LoopError {
    fn from(e: simulacra_memory::MemoryError) -> Self {
        match e {
            simulacra_memory::MemoryError::Invalid(m) => LoopError::Invalid(m),
            simulacra_memory::MemoryError::Sqlite(e) => LoopError::Db(e),
            simulacra_memory::MemoryError::Json(e) => LoopError::Json(e),
        }
    }
}

// ---------------------------------------------------------------------------
// Small JSON accessors that mirror Python dict semantics closely enough for
// the port (`type(x) is int` => integer JSON number, bool excluded).
// ---------------------------------------------------------------------------

/// Borrow the object map of a JSON value (empty view for non-objects).
pub fn obj(v: &Json) -> &Map<String, Json> {
    static EMPTY: std::sync::OnceLock<Map<String, Json>> = std::sync::OnceLock::new();
    v.as_object().unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}

/// `v[k]` for objects.
pub fn get<'a>(v: &'a Json, k: &str) -> Option<&'a Json> {
    v.get(k)
}

/// String view.
pub fn s(v: &Json) -> Option<&str> {
    v.as_str()
}

/// Any numeric view as f64.
pub fn f(v: &Json) -> Option<f64> {
    v.as_f64()
}

/// Integer-only view (excludes floats and bools), mirroring `type(x) is int`.
pub fn i(v: &Json) -> Option<i64> {
    match v {
        Value::Number(n) if n.is_i64() || n.is_u64() => v.as_i64(),
        _ => None,
    }
}

/// Bool view (Python `type(x) is bool`).
pub fn b(v: &Json) -> Option<bool> {
    v.as_bool()
}

/// True when the value is a JSON integer (not float, not bool).
pub fn is_int(v: &Json) -> bool {
    matches!(v, Value::Number(n) if n.is_i64() || n.is_u64())
}

/// Array view (empty slice for non-arrays).
pub fn arr(v: &Json) -> &[Json] {
    v.as_array().map(|a| a.as_slice()).unwrap_or(&[])
}

/// `v[k]` as string, when present and a string.
pub fn get_s<'a>(v: &'a Json, k: &str) -> Option<&'a str> {
    v.get(k).and_then(|x| x.as_str())
}

/// `v[k]` as f64, when present and numeric.
pub fn get_f(v: &Json, k: &str) -> Option<f64> {
    v.get(k).and_then(|x| x.as_f64())
}

/// `v[k]` as integer, when present and an integer.
pub fn get_i(v: &Json, k: &str) -> Option<i64> {
    v.get(k).and_then(i)
}

/// `v[k]` as bool, when present and a bool.
pub fn get_b(v: &Json, k: &str) -> Option<bool> {
    v.get(k).and_then(|x| x.as_bool())
}

/// Object view of `v[k]`.
pub fn get_obj<'a>(v: &'a Json, k: &str) -> &'a Map<String, Json> {
    v.get(k).map(obj).unwrap_or_else(|| obj(&Json::Null))
}

/// Build a JSON object from key/value pairs.
#[macro_export]
macro_rules! json_obj {
    () => { serde_json::Value::Object(serde_json::Map::new()) };
    ($($k:expr => $v:expr),* $(,)?) => {{
        let mut m = serde_json::Map::new();
        $( m.insert($k.to_string(), serde_json::json!($v)); )*
        serde_json::Value::Object(m)
    }};
}

/// 0-100 integer clamp, mirroring `golem_physiology.clamp`.
pub fn clamp(val: f64) -> i64 {
    val.round().clamp(0.0, 100.0) as i64
}

/// Unicode scalar count, mirroring Python `len(text)` on a string.
pub fn char_len(text: &str) -> usize {
    text.chars().count()
}

/// Clip `text` to at most `limit` characters (Python `text[:limit]`).
///
/// Byte-index slicing would panic when a multibyte character sits exactly on
/// the clip boundary (an em dash in real dialogue does this), so every clip
/// of human-readable text goes through here.
pub fn clip_chars(text: &str, limit: usize) -> String {
    if char_len(text) <= limit {
        text.to_string()
    } else {
        text.chars().take(limit).collect()
    }
}

/// Adapter over `simulacra_memory::learning::topic_key` that accepts the
/// loop's JSON-typed topic values (missing/null/non-string -> "").
pub fn topic_key(v: &Json) -> Result<String> {
    simulacra_memory::learning::topic_key(s(v).unwrap_or("")).map_err(LoopError::from)
}

/// Sub-additive summation of parallel 0-100 inputs (see golem_physiology).
pub fn combine_levels(levels: &[f64]) -> f64 {
    let mut retained = 1.0f64;
    for level in levels {
        retained *= 1.0 - level.clamp(0.0, 100.0) / 100.0;
    }
    (100.0 * (1.0 - retained) * 1e9).round() / 1e9
}

/// Current UTC time.
pub fn now_utc() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}

/// Seconds since the epoch as a float with microsecond precision, matching
/// Python's `datetime.timestamp()` (chrono's `timestamp()` truncates to whole
/// seconds).
pub fn py_timestamp(dt: chrono::DateTime<chrono::Utc>) -> f64 {
    dt.timestamp_micros() as f64 / 1_000_000.0
}

/// Format a UTC time exactly like Python's `datetime.isoformat()` for aware
/// UTC datetimes: `+00:00` offset (not `Z`), microseconds only when nonzero.
/// Used wherever a timestamp is stored or compared across runtimes, so Rust
/// and Python produce identical strings.
pub fn py_isoformat(dt: chrono::DateTime<chrono::Utc>) -> String {
    if chrono::Timelike::nanosecond(&dt) == 0 {
        dt.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
    } else {
        dt.format("%Y-%m-%dT%H:%M:%S.%6f+00:00").to_string()
    }
}

/// Parse an ISO 8601 timestamp with a timezone into UTC (golem_time.parse_event_time).
pub fn parse_event_time(value: &Json) -> Result<chrono::DateTime<chrono::Utc>> {
    let text = s(value).ok_or_else(|| LoopError::invalid("event_at must be an ISO 8601 timestamp with a timezone"))?;
    parse_event_time_str(text)
}

/// String variant of [`parse_event_time`].
pub fn parse_event_time_str(text: &str) -> Result<chrono::DateTime<chrono::Utc>> {
    let normalized = text.trim().replace('Z', "+00:00").replace('z', "+00:00");
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&normalized) {
        return Ok(dt.with_timezone(&chrono::Utc));
    }
    // Tolerate a space separator, as Python's fromisoformat does.
    let spaced = normalized.replacen(' ', "T", 1);
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&spaced) {
        return Ok(dt.with_timezone(&chrono::Utc));
    }
    for fmt in ["%Y-%m-%dT%H:%M:%S%.f%z", "%Y-%m-%dT%H:%M:%S%z"] {
        if let Ok(dt) = chrono::DateTime::parse_from_str(&spaced, fmt) {
            return Ok(dt.with_timezone(&chrono::Utc));
        }
    }
    Err(LoopError::invalid("event_at must include a timezone"))
}

/// Coarse simulation sleep phase (golem_time.sleep_stage).
pub fn sleep_stage(minutes_asleep: f64) -> &'static str {
    if minutes_asleep % 90.0 >= 65.0 {
        "REM"
    } else {
        "NREM"
    }
}

/// Render a duration the way a person would say it (golem_time.human_duration).
pub fn human_duration(seconds: f64) -> String {
    let seconds = seconds.max(0.0);
    if seconds < 45.0 {
        return "moments".to_string();
    }
    let minutes = seconds / 60.0;
    if minutes < 1.5 {
        return "about a minute".to_string();
    }
    if minutes < 45.0 {
        return format!("{} minutes", minutes.round());
    }
    let hours = minutes / 60.0;
    if hours < 1.5 {
        return "about an hour".to_string();
    }
    if hours < 10.0 {
        return format!("{} hours", hours.round());
    }
    if hours < 20.0 {
        return format!("about {} hours", hours.round());
    }
    if hours < 36.0 {
        return "about a day".to_string();
    }
    let days = hours / 24.0;
    if days >= 1.5 {
        format!("{} days", days.round())
    } else {
        "about a day".to_string()
    }
}

/// The wall clock where the character lives (golem_time.local_clock).
///
/// `timezone_name` is an IANA name from the runtime config or the card; an
/// unknown name is a configuration error. Conversion goes through the system
/// tz database via libc (the same database Python's ZoneInfo reads), with
/// the TZ environment variable swapped under a lock and restored after.
pub fn local_clock(at: chrono::DateTime<chrono::Utc>, timezone_name: &str) -> Result<Map<String, Json>> {
    use serde_json::json;
    let name = timezone_name.trim();
    if name.is_empty() {
        return Err(LoopError::invalid("timezone must be an IANA timezone name"));
    }
    if name.contains("..") || name.starts_with('/') {
        return Err(LoopError::invalid(format!("unknown timezone: {name:?}")));
    }
    let zone_file = std::path::Path::new("/usr/share/zoneinfo").join(name);
    if !zone_file.is_file() {
        return Err(LoopError::invalid(format!("unknown timezone: {name:?}")));
    }
    static TZ_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = TZ_LOCK.lock().unwrap();
    let old_tz = std::env::var("TZ").ok();
    let tz_c = std::ffi::CString::new(name).map_err(|_| LoopError::invalid(format!("unknown timezone: {name:?}")))?;
    // SAFETY: TZ is only mutated under TZ_LOCK and restored before the guard
    // drops; localtime_r reads the zone database for the TZ just set.
    unsafe {
        libc::setenv(c"TZ".as_ptr(), tz_c.as_ptr(), 1);
        libc::tzset();
    }
    let secs = at.timestamp();
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::localtime_r(&secs, &mut tm).is_null() };
    match old_tz {
        Some(old) => {
            if let Ok(old_c) = std::ffi::CString::new(old) {
                unsafe { libc::setenv(c"TZ".as_ptr(), old_c.as_ptr(), 1) };
            }
        }
        None => unsafe {
            libc::unsetenv(c"TZ".as_ptr());
        },
    }
    unsafe { libc::tzset() };
    if ok {
        return Err(LoopError::invalid(format!("unknown timezone: {name:?}")));
    }
    let year = tm.tm_year + 1900;
    let month = tm.tm_mon + 1;
    let day = tm.tm_mday;
    let hour = tm.tm_hour;
    let min = tm.tm_min;
    let sec = tm.tm_sec;
    let gmtoff = tm.tm_gmtoff;
    let sign = if gmtoff < 0 { '-' } else { '+' };
    let abs = gmtoff.abs();
    let weekday = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"][tm.tm_wday as usize];
    let part_of_day = if hour < 5 || hour >= 22 {
        "night"
    } else if hour < 12 {
        "morning"
    } else if hour < 17 {
        "afternoon"
    } else {
        "evening"
    };
    let mut clock = Map::new();
    clock.insert(
        "now_local".to_string(),
        json!(format!(
            "{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}{sign}{:02}:{:02}",
            abs / 3600,
            (abs % 3600) / 60
        )),
    );
    clock.insert("local_weekday".to_string(), json!(weekday));
    clock.insert("local_date".to_string(), json!(format!("{year:04}-{month:02}-{day:02}")));
    let hour12 = hour % 12;
    let hour12 = if hour12 == 0 { 12 } else { hour12 };
    clock.insert(
        "local_time".to_string(),
        json!(format!("{hour12}:{min:02} {}", if hour < 12 { "AM" } else { "PM" })),
    );
    clock.insert("timezone".to_string(), json!(name));
    clock.insert("part_of_day".to_string(), json!(part_of_day));
    Ok(clock)
}

/// Human time-perception factor for a psychosomatic snapshot (golem_time.subjective_time_scale).
pub fn subjective_time_scale(snapshot: &Json) -> f64 {
    let body = get(snapshot, "autonomic_state").map(obj).unwrap_or(obj(&Json::Null));
    let emotions = get(snapshot, "affective_state")
        .and_then(|a| get(a, "emotions"))
        .map(obj)
        .unwrap_or(obj(&Json::Null));
    let mut scale = 1.0f64;
    if get_f(&Json::Object(emotions.clone()), "interest").unwrap_or(0.0) >= 60.0 {
        scale *= 0.7;
    }
    if body.get("stress").and_then(|v| v.as_f64()).unwrap_or(0.0) >= 60.0
        || emotions.get("unease").and_then(|v| v.as_f64()).unwrap_or(0.0) >= 60.0
    {
        scale *= 1.5;
    }
    (scale.clamp(0.5, 2.0) * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_duration_renders_plainly() {
        assert_eq!(human_duration(10.0), "moments");
        assert_eq!(human_duration(70.0), "about a minute");
        assert_eq!(human_duration(300.0), "5 minutes");
        assert_eq!(human_duration(5400.0), "2 hours"); // Python round(1.5) == 2
        assert_eq!(human_duration(7200.0), "2 hours");
        assert_eq!(human_duration(90000.0), "about a day");
        assert_eq!(human_duration(2.0 * 86400.0), "2 days");
    }

    #[test]
    fn sleep_stage_cycles() {
        assert_eq!(sleep_stage(0.0), "NREM");
        assert_eq!(sleep_stage(70.0), "REM");
        assert_eq!(sleep_stage(90.0), "NREM");
    }

    #[test]
    fn parse_event_time_requires_timezone() {
        assert!(parse_event_time_str("2024-01-01T00:00:00+00:00").is_ok());
        assert!(parse_event_time_str("2024-01-01T00:00:00Z").is_ok());
        assert!(parse_event_time_str("2024-01-01 05:00:00-05:00").is_ok());
        assert!(parse_event_time_str("2024-01-01T00:00:00").is_err());
        assert!(parse_event_time_str("not a time").is_err());
    }

    #[test]
    fn clamp_and_combine() {
        assert_eq!(clamp(-3.0), 0);
        assert_eq!(clamp(55.5), 56);
        assert_eq!(clamp(120.0), 100);
        assert_eq!(combine_levels(&[50.0]), 50.0);
        assert!(combine_levels(&[50.0, 50.0]) < 100.0);
        assert!(combine_levels(&[50.0, 50.0]) > 50.0);
    }

    #[test]
    fn clip_chars_truncates_on_multibyte_boundary_without_panicking() {
        // Em dash (3 bytes), curly quote (3 bytes), emoji (4 bytes) straddling
        // the byte boundary that the old `text[..limit]` slicing would split.
        let em = format!("{}{}", "a".repeat(178), "—"); // byte 179 is inside the em dash
        let clipped = clip_chars(&em, 179);
        assert_eq!(clipped, format!("{}—", "a".repeat(178)));
        assert_eq!(char_len(&clipped), 179);

        let quote = format!("{}{}", "b".repeat(9), "’"); // curly quote at byte 10
        assert_eq!(clip_chars(&quote, 10), format!("{}’", "b".repeat(9)));

        let emoji = format!("{}{}", "c".repeat(6), "🙂"); // 4-byte emoji at byte 7
        assert_eq!(clip_chars(&emoji, 7), format!("{}🙂", "c".repeat(6)));

        // Within the limit: returned unchanged.
        assert_eq!(clip_chars("short — text", 100), "short — text");
        assert_eq!(clip_chars("", 5), "");
        // char_len counts scalars, not bytes.
        assert_eq!(char_len("a—🙂"), 3);
        assert_eq!("a—🙂".len(), 8);
    }

    #[test]
    fn json_int_excludes_bool_and_float() {
        assert!(is_int(&serde_json::json!(5)));
        assert!(is_int(&serde_json::json!(-2)));
        assert!(!is_int(&serde_json::json!(5.0)));
        assert!(!is_int(&serde_json::json!(true)));
        assert_eq!(i(&serde_json::json!(7)), Some(7));
        assert_eq!(i(&serde_json::json!(7.5)), None);
    }
}
