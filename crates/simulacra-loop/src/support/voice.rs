//! Functional subset of `golem_voice.py` used by the loop.
//!
//! The authoritative port lives in the `simulacra-voice` crate; these are the
//! loop-facing entry points (`build_voice_contract`, `build_voice_guidance`,
//! `validate_dialect_choice`, `voice_consistency_violation`,
//! `analyze_voice_drift`) implemented over the card's `voice` profile.

use super::*;
use lazy_static::lazy_static;
use regex::Regex;
use serde_json::{json, Map};

lazy_static! {
    static ref MARKDOWN_RE: Regex = Regex::new(r"(\*\*|__|~~|```|\[/?[a-zA-Z]+\])").unwrap();
}

/// resolve_voice_profile: the card's voice section with neutral defaults.
pub fn resolve_voice_profile(card: &Json) -> Json {
    let voice = get(card, "voice").cloned().unwrap_or(Json::Object(Map::new()));
    let defaults = json!({
        "register": "", "banned_registers": [], "allowed_terms": [], "signature_terms": [],
        "knowledge_domains": [], "comfort_terms": [], "lexicon_register_add": [], "lexicon_register_remove": [],
        "forbidden_phrases": [], "forbidden_openers": [], "contractions": "allow", "typical_words": [],
        "sentence_style": "", "max_words_reactive": null, "hard_bans": [],
    });
    let mut profile = Map::new();
    let voice_obj = voice.as_object().cloned().unwrap_or_default();
    let defaults_obj = defaults.as_object().unwrap();
    for (k, v) in defaults_obj {
        profile.insert(k.clone(), voice_obj.get(k).cloned().unwrap_or(v.clone()));
    }
    for (k, v) in &voice_obj {
        profile.insert(k.clone(), v.clone());
    }
    Json::Object(profile)
}

fn is_emptyish(v: &Json) -> bool {
    v.as_array().map(|a| a.is_empty()).unwrap_or_else(|| v.as_str().map(|s| s.is_empty()).unwrap_or(v.is_null()))
}

/// build_voice_contract: static, timestamp-free voice contract.
pub fn build_voice_contract(card: &Json) -> Json {
    let profile = resolve_voice_profile(card);
    let mut contract = Map::new();
    contract.insert(
        "identity_lock".to_string(),
        json!("Speak strictly as the character in identity_anchor, never as an AI assistant, therapist, or systems analyst. Translate Golem physiology and telemetry numbers into lived plain speech; never echo field names or clinical jargon."),
    );
    contract.insert(
        "action_before_words".to_string(),
        json!("Open reply with separate optional *marked lines* for an observable action, visible emotion, and a bodily tell, in that order. Give each its own line and use only the lines the scene needs. Put dialogue on its own line after them. Keep private thoughts and bodily readings off-page."),
    );
    contract.insert(
        "rules_enforced_at_resolve".to_string(),
        json!("Resolve rejects off-page/Golem terminology leaks, psychological labels, banned dialogue markers, markdown/bracketed tells, stage placement and unmarked narration, reactive concession or speech overflow, card forbidden openers/phrases, and technical/clinical dialect bleed."),
    );
    for key in [
        "register", "banned_registers", "allowed_terms", "signature_terms", "knowledge_domains", "comfort_terms",
        "lexicon_register_add", "lexicon_register_remove", "forbidden_phrases", "forbidden_openers",
        "typical_words", "sentence_style", "hard_bans",
    ] {
        if let Some(v) = profile.get(key) {
            if !is_emptyish(v) {
                contract.insert(key.to_string(), v.clone());
            }
        }
    }
    if let Some(c) = profile.get("contractions") {
        if c.as_str() != Some("allow") {
            contract.insert("contractions".to_string(), c.clone());
        }
    }
    if let Some(max) = profile.get("max_words_reactive") {
        if !max.is_null() {
            contract.insert("max_words_reactive".to_string(), max.clone());
        }
    }
    Json::Object(contract)
}

/// build_voice_guidance: per-turn rendering guidance.
pub fn build_voice_guidance(
    card: &Json, snapshot: &Json, relationship_target: Option<&str>, drift: Option<&Json>,
) -> Json {
    let profile = resolve_voice_profile(card);
    let mut guidance = Map::new();
    let voice = get(card, "voice").cloned().unwrap_or(Json::Object(Map::new()));
    if let Some(stance) = get_s(&voice, "conversational_stance") {
        if !stance.is_empty() {
            guidance.insert("conversational_stance".to_string(), json!(stance));
        }
    }
    if let Some(register) = get_s(&profile, "register") {
        if !register.is_empty() {
            guidance.insert("register".to_string(), json!(register));
        }
    }
    if let Some(max) = get_i(&profile, "max_words_reactive") {
        guidance.insert("max_words_reactive".to_string(), json!(max));
        let body = get(snapshot, "autonomic_state").cloned().unwrap_or(Json::Object(Map::new()));
        if get_s(&body, "cognitive_regime") == Some("reactive") {
            guidance.insert(
                "reactive_brevity".to_string(),
                json!(format!("Under reactive pressure keep the spoken reply under about {max} words.")),
            );
        }
    }
    if let Some(target) = relationship_target {
        guidance.insert("relationship_target".to_string(), json!(target));
    }
    if let Some(d) = drift {
        if d.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
            guidance.insert("voice_drift".to_string(), d.clone());
        }
    }
    Json::Object(guidance)
}

/// validate_dialect_choice: dialect must be descriptive text or null.
pub fn validate_dialect_choice(dialect: Option<&str>, _card: &Json) -> Result<()> {
    if let Some(d) = dialect {
        if d.trim().is_empty() {
            return Err(LoopError::invalid("Decision dialect must be descriptive text or null"));
        }
        if d.len() > 400 {
            return Err(LoopError::invalid("Dialect description is too long"));
        }
    }
    Ok(())
}

/// voice_consistency_violation: card-level voice checks on rendered text.
pub fn voice_consistency_violation(request: &Json, text: &str, card: Option<&Json>) -> Option<Json> {
    let effective_card = card
        .cloned()
        .or_else(|| get(request, "identity_anchor").cloned())
        .unwrap_or(Json::Object(Map::new()));
    let profile = resolve_voice_profile(&effective_card);
    let lowered = text.to_lowercase();
    let words: Vec<&str> = lowered.split_whitespace().collect();
    if let Some(phrases) = profile.get("forbidden_phrases").and_then(|p| p.as_array()) {
        for phrase in phrases {
            if let Some(p) = phrase.as_str() {
                if !p.trim().is_empty() && lowered.contains(&p.to_lowercase()) {
                    return Some(json!({"code": "banned_phrase", "message": format!("Reply uses banned phrase: {p}")}));
                }
            }
        }
    }
    if let Some(openers) = profile.get("forbidden_openers").and_then(|p| p.as_array()) {
        for opener in openers {
            if let Some(o) = opener.as_str() {
                if !o.trim().is_empty() && words.first().map(|w| *w == o.to_lowercase()).unwrap_or(false) {
                    return Some(json!({"code": "banned_opener", "message": format!("Reply opens with banned opener: {o}")}));
                }
            }
        }
    }
    if MARKDOWN_RE.is_match(text) {
        return Some(json!({"code": "banned_marker", "message": "Reply uses markdown or bracketed tell markers"}));
    }
    if let Some(banned) = profile.get("banned_registers").and_then(|p| p.as_array()) {
        for term in banned {
            if let Some(t) = term.as_str() {
                if !t.trim().is_empty() && lowered.contains(&t.to_lowercase()) {
                    return Some(json!({"code": "register_bleed", "message": format!("Reply bleeds banned register term: {t}")}));
                }
            }
        }
    }
    None
}

/// analyze_voice_drift: rolling drift advisory over recent resolved turns.
pub fn analyze_voice_drift(recent: &[Json], card: &Json) -> Option<Json> {
    let profile = resolve_voice_profile(card);
    let replies: Vec<String> = recent
        .iter()
        .rev()
        .take(6)
        .filter_map(|entry| {
            entry
                .get("decision")
                .and_then(|d| get(d, "reply"))
                .and_then(s)
                .map(|r| r.trim().to_string())
        })
        .filter(|r| !r.is_empty())
        .collect();
    if replies.len() < 3 {
        return None;
    }
    let mut drift = Map::new();
    let forbidden: Vec<String> = profile
        .get("forbidden_phrases")
        .and_then(|p| p.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.to_lowercase())).collect())
        .unwrap_or_default();
    let mut banned_hits = 0;
    for reply in &replies {
        let lowered = reply.to_lowercase();
        if forbidden.iter().any(|f| lowered.contains(f)) {
            banned_hits += 1;
        }
    }
    if banned_hits >= 2 {
        drift.insert("banned_phrase_recurrence".to_string(), json!(banned_hits));
    }
    let avg_words = replies.iter().map(|r| r.split_whitespace().count()).sum::<usize>() as f64 / replies.len() as f64;
    if let Some(max) = get_i(&profile, "max_words_reactive") {
        if avg_words > max as f64 * 2.0 {
            drift.insert(
                "register_creep".to_string(),
                json!(format!("average reply length {avg_words:.0} words exceeds reactive budget")),
            );
        }
    }
    if drift.is_empty() {
        None
    } else {
        Some(Json::Object(drift))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn contract_carries_only_nonempty_fields() {
        let card = json!({"voice": {"register": "warm", "forbidden_phrases": ["i understand"], "hard_bans": ["jargon"]}});
        let contract = build_voice_contract(&card);
        assert_eq!(contract["register"], json!("warm"));
        assert_eq!(contract["forbidden_phrases"], json!(["i understand"]));
        assert!(contract.get("banned_registers").is_none());
        assert!(contract.get("identity_lock").is_some());
    }

    #[test]
    fn consistency_violation_detects_banned_phrase_and_markers() {
        let card = json!({"voice": {"forbidden_phrases": ["as an ai"], "forbidden_openers": ["so"]}});
        let req = json!({"identity_anchor": card});
        let v = voice_consistency_violation(&req, "As an AI I cannot help", None).unwrap();
        assert_eq!(v["code"], json!("banned_phrase"));
        let v = voice_consistency_violation(&req, "So **very** happy", None).unwrap();
        assert_eq!(v["code"], json!("banned_opener"));
        assert!(voice_consistency_violation(&req, "*smiles* That is fine.", None).is_none());
    }

    #[test]
    fn drift_needs_three_replies() {
        let card = json!({"voice": {"max_words_reactive": 10}});
        let mk = |r: &str| json!({"decision": {"reply": r}});
        assert!(analyze_voice_drift(&[mk("one two"), mk("three four")], &card).is_none());
        let long = "word ".repeat(40);
        let drift = analyze_voice_drift(&[mk(&long), mk(&long), mk(&long)], &card).unwrap();
        assert_eq!(drift["register_creep"].as_str().unwrap().contains("exceeds"), true);
    }

    #[test]
    fn dialect_validation() {
        assert!(validate_dialect_choice(Some("  "), &json!({})).is_err());
        assert!(validate_dialect_choice(Some("folksy"), &json!({})).is_ok());
        assert!(validate_dialect_choice(None, &json!({})).is_ok());
    }
}
