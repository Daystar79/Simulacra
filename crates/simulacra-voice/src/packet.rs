//! Packet-facing voice contract and guidance builders.
//!
//! Moved here from the loop's `support/voice.rs` so the `simulacra-voice`
//! crate owns the whole voice surface: profile resolution, consistency
//! enforcement, drift analysis, dialect validation, and the static
//! contract/guidance the host packet carries.

use serde_json::{json, Map, Value};

use crate::resolve_voice_profile;

/// `build_voice_contract`: static, timestamp-free voice contract.
pub fn build_voice_contract(card: &Value) -> Value {
    let profile = resolve_voice_profile(Some(card));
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
    if let Some(register) = profile.register.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        contract.insert("register".to_string(), json!(register));
    }
    if !profile.banned_registers.is_empty() {
        contract.insert("banned_registers".to_string(), json!(profile.banned_registers));
    }
    if !profile.allowed_terms.is_empty() {
        let mut terms: Vec<&String> = profile.allowed_terms.iter().collect();
        terms.sort();
        contract.insert("allowed_terms".to_string(), json!(terms));
    }
    if !profile.signature_terms.is_empty() {
        contract.insert("signature_terms".to_string(), json!(profile.signature_terms));
    }
    if !profile.knowledge_domains.is_empty() {
        contract.insert("knowledge_domains".to_string(), json!(profile.knowledge_domains));
    }
    if !profile.comfort_terms.is_empty() {
        contract.insert("comfort_terms".to_string(), json!(profile.comfort_terms));
    }
    if !profile.lexicon_register_add.is_empty() {
        contract.insert("lexicon_register_add".to_string(), json!(profile.lexicon_register_add));
    }
    if !profile.lexicon_register_remove.is_empty() {
        contract.insert("lexicon_register_remove".to_string(), json!(profile.lexicon_register_remove));
    }
    if !profile.forbidden_phrases.is_empty() {
        contract.insert("forbidden_phrases".to_string(), json!(profile.forbidden_phrases));
    }
    if !profile.forbidden_openers.is_empty() {
        contract.insert("forbidden_openers".to_string(), json!(profile.forbidden_openers));
    }
    if let Some((lo, hi)) = profile.typical_words {
        contract.insert("typical_words".to_string(), json!([lo, hi]));
    }
    if let Some(style) = profile.sentence_style.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        contract.insert("sentence_style".to_string(), json!(style));
    }
    if !profile.hard_bans.is_empty() {
        contract.insert("hard_bans".to_string(), json!(profile.hard_bans));
    }
    if profile.contractions != "allow" {
        contract.insert("contractions".to_string(), json!(profile.contractions));
    }
    if let Some(max) = profile.max_words_reactive {
        contract.insert("max_words_reactive".to_string(), json!(max));
    }
    Value::Object(contract)
}

/// `build_voice_guidance`: per-turn rendering guidance.
pub fn build_voice_guidance(
    card: &Value,
    snapshot: &Value,
    relationship_target: Option<&str>,
    drift: Option<&Value>,
) -> Value {
    let profile = resolve_voice_profile(Some(card));
    let mut guidance = Map::new();
    if let Some(stance) = card
        .get("voice")
        .and_then(|v| v.get("conversational_stance"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        guidance.insert("conversational_stance".to_string(), json!(stance));
    }
    if let Some(register) = profile.register.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
        guidance.insert("register".to_string(), json!(register));
    }
    if let Some(max) = profile.max_words_reactive {
        guidance.insert("max_words_reactive".to_string(), json!(max));
        let body = snapshot
            .get("autonomic_state")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if body.get("cognitive_regime").and_then(Value::as_str) == Some("reactive") {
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
    Value::Object(guidance)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn contract_carries_only_nonempty_fields() {
        let card = json!({"voice": {"register": "literary", "forbidden_phrases": ["i understand"], "hard_bans": ["jargon"]}});
        let contract = build_voice_contract(&card);
        assert_eq!(contract["register"], json!("literary"));
        assert_eq!(contract["forbidden_phrases"], json!(["i understand"]));
        assert!(contract.get("banned_registers").is_none());
        assert!(contract.get("identity_lock").is_some());
        // plain/colloquial default bans appear for a plain register card
        let plain = build_voice_contract(&json!({"voice": {"register": "plain"}}));
        assert_eq!(plain["banned_registers"], json!(["clinical", "systems_tech", "corporate_ops"]));
    }

    #[test]
    fn guidance_carries_stance_register_and_reactive_brevity() {
        let card = json!({"voice": {"register": "plain", "conversational_stance": "easy", "max_words_reactive": 40}});
        let snapshot = json!({"autonomic_state": {"cognitive_regime": "reactive"}});
        let g = build_voice_guidance(&card, &snapshot, Some("mira"), Some(&json!({"abstract_register_drift": {}})));
        assert_eq!(g["conversational_stance"], json!("easy"));
        assert_eq!(g["register"], json!("plain"));
        assert_eq!(g["max_words_reactive"], json!(40));
        assert!(g["reactive_brevity"].as_str().unwrap().contains("40"));
        assert_eq!(g["relationship_target"], json!("mira"));
        assert!(g.get("voice_drift").is_some());
        // Non-reactive snapshot: no brevity line; empty drift omitted.
        let calm = json!({"autonomic_state": {"cognitive_regime": "deliberative"}});
        let g2 = build_voice_guidance(&card, &calm, None, Some(&json!({})));
        assert!(g2.get("reactive_brevity").is_none());
        assert!(g2.get("voice_drift").is_none());
        assert!(g2.get("relationship_target").is_none());
    }
}
