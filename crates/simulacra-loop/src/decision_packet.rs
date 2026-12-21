//! Split model-only reasoning before decoding a decision. Never parse a
//! JSON example inside a private block as the decision itself.
//!
//! [`parse_decision_packet`] is the shared first stage every entry point
//! (CLI, host) runs before host-specific validation: it separates private
//! blocks, repairs unambiguous syntax, rejects duplicate keys and non-finite
//! numbers, and normalizes legacy shapes. Mirrors Simulacra
//! `scripts/golem_loop_modules/decision_packet.py` (`parse_decision_packet`).
use lazy_static::lazy_static;
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashSet;

use crate::lifecycle::BODY_STIMULUS_FIELDS;

/// Private-use delimiter marking a think block that landed inside a string.
pub const INLINE: char = '\u{E000}';

lazy_static! {
    static ref TAG: Regex = Regex::new(r"(?i-u)\[/?think\]|</?think>").unwrap();
    static ref FENCE: Regex = Regex::new(r"(?is)^```(?:json)?\s*(.*?)\s*```$").unwrap();
    static ref TOKEN: Regex =
        Regex::new(r#""(?:[^"\\]|\\.)*"|[{}\[\],:]|[^\s"{}\[\],:]+|\S"#).unwrap();
    static ref KEY: Regex = Regex::new(r"[A-Za-z_][A-Za-z_0-9]*").unwrap();
    static ref ESCAPED_CHAR: Regex = Regex::new(r"\\.").unwrap();
}

#[derive(Debug)]
pub struct Packet {
    pub body: String,
    pub think: Option<String>,
    pub misplaced: bool,
}

pub fn split_packet(raw: &str) -> Result<Packet, &'static str> {
    let raw = raw.trim();
    let mut body = String::with_capacity(raw.len());
    let mut notes = Vec::new();
    let mut tags = TAG.find_iter(raw);
    let mut cursor = 0;
    let mut misplaced = false;
    let mut quoted = false;
    let mut escaped = false;
    while let Some(open) = tags.next() {
        if open.as_str().contains('/') {
            return Err("Unexpected closing [THINK] tag");
        }
        let close = tags.next().ok_or(if open.start() == 0 {
            "Unclosed [THINK] block"
        } else {
            "Unclosed [THINK] block (expected only at the start of the turn)"
        })?;
        if !close.as_str().contains('/') || close.as_str().as_bytes()[0] != open.as_str().as_bytes()[0] {
            return Err("Nested or mismatched [THINK] tags");
        }
        misplaced |= open.start() != 0;
        notes.push(raw[open.end()..close.start()].trim());
        let part = &raw[cursor..open.start()];
        body.push_str(part);
        // Outside strings a removed block must not fuse two numbers or tokens.
        for c in part.chars() {
            if escaped {
                escaped = false;
            } else if c == '"' {
                quoted = !quoted;
            } else if quoted && c == '\\' {
                escaped = true;
            }
        }
        if escaped {
            return Err("[THINK] interrupts a JSON escape");
        }
        if !quoted {
            body.push(' ');
        }
        cursor = close.end();
    }
    body.push_str(&raw[cursor..]);
    Ok(Packet {
        body: body.trim().to_owned(),
        think: (!notes.is_empty()).then(|| notes.join("\n")),
        misplaced,
    })
}

/// Model-safe decode failure. The text never echoes model output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PacketError(pub &'static str);

impl std::fmt::Display for PacketError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// One decoded model decision: the normalized object plus the private
/// reasoning channel (never part of the decision) and deterministic repair
/// notes for host telemetry.
#[derive(Debug)]
pub struct ParsedDecision {
    pub decision: Value,
    pub think: Option<String>,
    pub repairs: Vec<&'static str>,
}

/// Port of Python `_strip_blocks`: private blocks become a single space
/// outside strings and an [`INLINE`] marker inside them, so a block can
/// never fuse tokens or splice identifiers.
fn strip_blocks(text: &str) -> Result<(String, Option<String>, bool), PacketError> {
    if !TAG.is_match(text) {
        return Ok((text.trim().to_string(), None, false));
    }
    let mut out = String::with_capacity(text.len());
    let mut notes: Vec<&str> = Vec::new();
    let mut cursor = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    let mut misplaced = false;
    let mut tags = TAG.find_iter(text).peekable();
    while let Some(open) = tags.next() {
        let close = match tags.next() {
            Some(c) => c,
            None => return Err(PacketError("Unbalanced or nested [THINK] block. Return only the decision.")),
        };
        if open.as_str().contains('/')
            || !close.as_str().contains('/')
            || open.as_str().as_bytes()[0] != close.as_str().as_bytes()[0]
        {
            return Err(PacketError("Unbalanced or nested [THINK] block. Return only the decision."));
        }
        misplaced |= open.start() != 0;
        let part = &text[cursor..open.start()];
        out.push_str(part);
        for c in part.chars() {
            if escaped {
                escaped = false;
            } else if c == '"' {
                quoted = !quoted;
            } else if quoted && c == '\\' {
                escaped = true;
            }
        }
        if escaped {
            return Err(PacketError("[THINK] interrupts a JSON escape."));
        }
        if quoted {
            // A raw quote inside a private block would cross the string
            // boundary; escaped quotes are fine.
            let private = &text[open.end()..close.start()];
            let stripped = ESCAPED_CHAR.replace_all(private, "");
            if stripped.contains('"') {
                return Err(PacketError("A private block crosses JSON string boundaries."));
            }
            out.push(INLINE);
        } else {
            out.push(' ');
        }
        notes.push(text[open.end()..close.start()].trim());
        cursor = close.end();
    }
    out.push_str(&text[cursor..]);
    let think = if notes.is_empty() { None } else { Some(notes.join("\n")) };
    Ok((out.trim().to_string(), think, misplaced))
}

/// Detects duplicate object keys before conversion to `serde_json::Value`
/// (which would silently keep the last value). Keys are quoted strings
/// followed by `:`.
fn has_duplicate_keys(text: &str) -> bool {
    let toks: Vec<&str> = TOKEN.find_iter(text).map(|m| m.as_str()).collect();
    let mut stack: Vec<HashSet<String>> = Vec::new();
    for i in 0..toks.len() {
        let t = toks[i];
        match t {
            "{" => stack.push(HashSet::new()),
            "}" | "]" => {
                stack.pop();
            }
            "[" => stack.push(HashSet::new()),
            _ => {
                if let Some(next) = toks.get(i + 1) {
                    if *next == ":" && t.starts_with('"') {
                        if let Some(top) = stack.last_mut() {
                            let key = t.to_string();
                            if !top.insert(key) {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

/// Strict decode: rejects duplicate keys, non-finite/out-of-range numbers
/// and trailing data (serde_json already refuses the latter two).
fn decode_strict(text: &str) -> Result<Value, PacketError> {
    if has_duplicate_keys(text) {
        return Err(PacketError("Duplicate JSON field. Supply each field exactly once."));
    }
    serde_json::from_str::<Value>(text).map_err(|_| PacketError("Return one complete JSON object. Check quoting and separators."))
}

/// Port of Python `_repair_syntax`: quotes bare keys, drops trailing commas,
/// inserts missing commas between a value and a following key. Strings stay
/// verbatim; never supplies a missing value or closes a fragment.
fn repair_syntax(text: &str) -> Result<String, PacketError> {
    let toks: Vec<&str> = TOKEN.find_iter(text).map(|m| m.as_str()).collect();
    let mut out: Vec<String> = Vec::new();
    for (i, token) in toks.iter().enumerate() {
        let after = toks.get(i + 1).copied();
        let prev = out.last().map(|s| s.as_str());
        let ends_value = prev.is_some() && !matches!(prev, Some("{") | Some("[") | Some(",") | Some(":"));
        if *token == "\"" {
            return Err(PacketError("Unterminated quotation. Return a complete JSON object."));
        }
        if *token == "," && matches!(after, Some("}") | Some("]")) && ends_value {
            continue;
        }
        if after == Some(":") && (KEY.is_match(token) || token.starts_with('"')) {
            if ends_value {
                out.push(",".to_string());
            }
            if !token.starts_with('"') {
                out.push(serde_json::to_string(token).unwrap_or_else(|_| format!("\"{token}\"")));
                continue;
            }
        }
        out.push(token.to_string());
    }
    Ok(out.join(" "))
}

fn as_object_mut<'a>(parent: &'a mut Map<String, Value>, key: &str) -> Result<&'a mut Map<String, Value>, PacketError> {
    let child = parent.entry(key.to_string()).or_insert_with(|| Value::Object(Map::new()));
    match child {
        Value::Object(m) => Ok(m),
        _ => Err(PacketError("Supply the field as one object.")),
    }
}

fn insert_conflict(dst: &mut Map<String, Value>, target: &str, v: Value) -> Result<(), PacketError> {
    if dst.contains_key(target) {
        return Err(PacketError("Conflicting fields. Supply one value."));
    }
    dst.insert(target.to_string(), v);
    Ok(())
}

/// Same-map rename with conflict detection (event_id -> id and friends).
fn move_within(map: &mut Map<String, Value>, from: &str, to: &str) -> Result<(), PacketError> {
    if let Some(v) = map.remove(from) {
        insert_conflict(map, to, v)?;
    }
    Ok(())
}


/// Port of Python `_normalize`: unwrap one named envelope, map legacy
/// aliases, group presentation fields, coerce body_check booleans and
/// relocate misplaced stimulus fields under `experience.stimulus`.
fn normalize(data: &mut Map<String, Value>, repairs: &mut Vec<&'static str>) -> Result<(), PacketError> {
    // A single named envelope may carry binding IDs beside the decision.
    for wrapper in ["decision", "response", "result"] {
        if data.contains_key(wrapper) {
            let inner = data.remove(wrapper).unwrap();
            let Value::Object(mut inner) = inner else {
                return Err(PacketError("Return one decision without competing wrappers or sibling choices."));
            };
            let keys: Vec<String> = data.keys().cloned().collect();
            for key in &keys {
                if !matches!(key.as_str(), "id" | "event_id" | "character_id") {
                    return Err(PacketError("Return one decision without competing wrappers or sibling choices."));
                }
            }
            for key in keys {
                let v = data.remove(&key).unwrap();
                inner.insert(key, v);
            }
            *data = inner;
            repairs.push("unwrapped named envelope");
            break;
        }
    }
    data.remove("_think");
    for banned in ["decision", "response", "result", "decisions", "choices"] {
        if data.contains_key(banned) {
            return Err(PacketError("Return one decision without nested or multiple candidates."));
        }
    }
    for (from, to) in [("event_id", "id"), ("bodyCheck", "body_check"), ("dialogue", "reply")] {
        move_within(data, from, to)?;
    }
    // Only public presentation fields belong at the top level.
    for field in ["does", "says", "feels"] {
        if let Some(v) = data.remove(field) {
            let pres = as_object_mut(data, "presentation")?;
            insert_conflict(pres, field, v)?;
            repairs.push("moved presentation field into presentation");
        }
    }
    if data.contains_key("presentation") {
        let pres_val = data.remove("presentation").unwrap();
        let Value::Object(mut pres) = pres_val else {
            return Err(PacketError("Supply presentation as one object."));
        };
        if let Some(v) = pres.remove("reply") {
            insert_conflict(&mut pres, "says", v).map_err(|_| PacketError("Conflicting speech fields. Supply one value."))?;
            repairs.push("moved presentation.reply to presentation.says");
        }
        if let Some(v) = pres.remove("body_check") {
            insert_conflict(data, "body_check", v)?;
            repairs.push("moved presentation.body_check to body_check");
        }
        if let Some(v) = data.remove("reply") {
            if pres.contains_key("says") {
                return Err(PacketError("Conflicting speech fields. Supply one value."));
            }
            pres.insert("says".to_string(), v);
            repairs.push("moved reply into presentation.says");
        }
        data.insert("presentation".to_string(), Value::Object(pres));
    }
    if data.contains_key("experience") {
        let exp_val = data.remove("experience").unwrap();
        let Value::Object(mut exp) = exp_val else {
            return Err(PacketError("Supply experience as one object."));
        };
        if let Some(v) = exp.remove("body_check") {
            insert_conflict(data, "body_check", v)?;
            repairs.push("moved experience.body_check to body_check");
        }
        if exp.is_empty() {
            data.remove("experience");
        } else {
            data.insert("experience".to_string(), Value::Object(exp));
        }
    }
    for key in ["ate", "slept", "sensation"] {
        if let Some(v) = data.remove(key) {
            let bc = as_object_mut(data, "body_check")?;
            insert_conflict(bc, key, v)?;
        }
    }
    if data.contains_key("body_check") {
        let report = as_object_mut(data, "body_check")?;
        for key in ["ate", "slept"] {
            if let Some(Value::String(s)) = report.get(key) {
                let low = s.trim().to_lowercase();
                if low == "true" || low == "false" {
                    let b = low == "true";
                    report.insert(key.to_string(), Value::Bool(b));
                    repairs.push("coerced body_check string to bool");
                }
            }
        }
    }
    // Snapshot after coercion so the ate/sensation gates see the report
    // the resolver will validate.
    let report_snapshot = match data.get("body_check") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    // Relocate misplaced stimulus fields, gated on the explicit report:
    // food_intake needs ate=true; anything else needs sensation="felt".
    let stimulus_fields: HashSet<&str> = BODY_STIMULUS_FIELDS.iter().copied().collect();
    fn relocate(data: &mut Map<String, Value>, key: &str, report: &Map<String, Value>, stimulus_fields: &HashSet<&str>, repairs: &mut Vec<&'static str>) -> Result<(), PacketError> {
        let fields: Vec<String> = if key == "stimulus" {
            match data.get("stimulus") {
                Some(Value::Object(m)) => m.keys().cloned().collect(),
                _ => vec![],
            }
        } else {
            vec![key.to_string()]
        };
        if fields.is_empty() || fields.iter().any(|f| !stimulus_fields.contains(f.as_str())) {
            return Ok(());
        }
        if fields.iter().any(|f| f == "food_intake") && report.get("ate") != Some(&Value::Bool(true)) {
            return Ok(());
        }
        if fields.iter().any(|f| f != "food_intake") && report.get("sensation").and_then(|v| v.as_str()) != Some("felt") {
            return Ok(());
        }
        let v = data.remove(key).unwrap();
        let exp = as_object_mut(data, "experience")?;
        if key == "stimulus" {
            insert_conflict(exp, "stimulus", v)?;
        } else {
            let stim = as_object_mut(exp, "stimulus")?;
            insert_conflict(stim, key, v)?;
        }
        repairs.push("moved stimulus field into experience.stimulus");
        Ok(())
    }
    if data.contains_key("stimulus") {
        relocate(data, "stimulus", &report_snapshot, &stimulus_fields, repairs)?;
    }
    let top: Vec<String> = stimulus_fields.iter().filter(|k| data.contains_key(**k)).map(|k| k.to_string()).collect();
    for key in top {
        relocate(data, &key, &report_snapshot, &stimulus_fields, repairs)?;
    }
    if data.contains_key("experience") {
        let exp_val = data.remove("experience").unwrap();
        let Value::Object(mut exp) = exp_val else {
            data.insert("experience".to_string(), Value::Object(Map::new()));
            return Err(PacketError("Supply experience as one object."));
        };
        let exp_keys: Vec<String> = exp
            .keys()
            .filter(|k| stimulus_fields.contains(k.as_str()) && k.as_str() != "food_intake")
            .cloned()
            .collect();
        for key in exp_keys {
            let v = exp.remove(&key).unwrap();
            let stim = as_object_mut(&mut exp, "stimulus")?;
            insert_conflict(stim, &key, v)?;
            repairs.push("moved experience stimulus field into experience.stimulus");
        }
        data.insert("experience".to_string(), Value::Object(exp));
    }
    if let Some(Value::Object(exp)) = data.get("experience") {
        if let Some(Value::Object(stim)) = exp.get("stimulus") {
            if exp.contains_key("food_intake") && stim.contains_key("food_intake") {
                return Err(PacketError("Supply food_intake in one place only."));
            }
        }
    }
    Ok(())
}
/// Port of Python `_clean_inline`: a private block may only survive inside
/// reply/presentation text; anywhere else it is a rejection.
fn clean_inline(value: &mut Value, path: &[String]) -> Result<(), PacketError> {
    match value {
        Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            for key in keys {
                if key.contains(INLINE) {
                    return Err(PacketError("Keep private blocks outside JSON keys."));
                }
                let child = map.get_mut(&key).unwrap();
                let mut p = path.to_vec();
                p.push(key);
                clean_inline(child, &p)?;
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                let mut p = path.to_vec();
                p.push("[]".to_string());
                clean_inline(item, &p)?;
            }
        }
        Value::String(s) => {
            if s.contains(INLINE) {
                let allowed = matches!(
                    path,
                    [a] if a == "reply"
                ) || matches!(
                    path,
                    [a, b] if a == "presentation" && matches!(b.as_str(), "does" | "feels" | "says")
                );
                if !allowed {
                    return Err(PacketError("Keep private blocks outside structured values."));
                }
                *s = s.replace(INLINE, "");
            }
        }
        _ => {}
    }
    Ok(())
}

/// Shared decision parsing, run before any host-specific validation: split
/// private blocks, unwrap fences, repair unambiguous syntax, reject
/// duplicate keys and non-finite numbers, then normalize legacy shapes.
/// Mirrors Python `parse_decision_packet`.
pub fn parse_decision_packet(raw: &str) -> Result<ParsedDecision, PacketError> {
    if raw.contains(INLINE) {
        return Err(PacketError("Remove reserved private-use delimiters."));
    }
    let (text, block_think, misplaced) = strip_blocks(raw)?;
    let text = match FENCE.captures(&text) {
        Some(caps) => caps.get(1).map(|m| m.as_str().to_string()).unwrap_or(text),
        None => text,
    };
    let data = match decode_strict(&text) {
        Ok(v) => v,
        Err(_) => {
            let repaired = repair_syntax(&text)?;
            decode_strict(&repaired)?
        }
    };
    let encoded = serde_json::to_string(&data).map_err(|_| PacketError("Return one complete JSON object. Check quoting and separators."))?;
    if TAG.is_match(&encoded) {
        return Err(PacketError("Remove encoded private tags from the decision."));
    }
    let Value::Object(mut obj) = data else {
        return Err(PacketError("Decision must be a JSON object."));
    };
    let mut repairs: Vec<&'static str> = Vec::new();
    // Teacher models may put private reasoning in `_think`; it joins the
    // private channel and never the decision.
    let mut think_parts: Vec<String> = Vec::new();
    if let Some(t) = block_think {
        think_parts.push(t);
    }
    if let Some(Value::String(s)) = obj.remove("_think") {
        think_parts.push(s);
    }
    normalize(&mut obj, &mut repairs)?;
    let mut decision = Value::Object(obj);
    if text.contains(INLINE) {
        clean_inline(&mut decision, &[])?;
    }
    if misplaced {
        repairs.push("stripped misplaced [THINK] block");
    }
    let think = if think_parts.is_empty() { None } else { Some(think_parts.join("\n")) };
    Ok(ParsedDecision { decision, think, repairs })
}
