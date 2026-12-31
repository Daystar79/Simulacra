//! Shared decision-parsing parity cases, ported from
//! `docs/decision-recovery-cases.json` (reference Simulacra@30c5555,
//! `parse_decision_packet` stage). These run through the shared parser
//! before any host-specific validation; a null expectation means reject.
use serde_json::Value;
use simulacra_loop::decision_packet::parse_decision_packet;

#[test]
fn decision_recovery_cases() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/decision-recovery-cases.json")).unwrap();
    let cases = fixture["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 12, "fixture must carry all 12 raw cases");
    for (idx, case) in cases.iter().enumerate() {
        let raw = case["raw"].as_str().unwrap();
        let expected = &case["expected"];
        match parse_decision_packet(raw) {
            Ok(parsed) => {
                assert!(
                    !expected.is_null(),
                    "case {idx}: parser accepted a case that must be rejected: {raw}"
                );
                assert_eq!(
                    &parsed.decision, expected,
                    "case {idx}: normalized decision mismatch for {raw}"
                );
            }
            Err(_) => {
                assert!(
                    expected.is_null(),
                    "case {idx}: parser rejected a case that must parse: {raw}"
                );
            }
        }
    }
}

#[test]
fn duplicate_keys_are_caught_before_value_conversion() {
    assert!(parse_decision_packet(r#"{"id":"a","id":"b"}"#).is_err());
    // A duplicate nested deeper is still a rejection.
    assert!(parse_decision_packet(r#"{"id":"a","body_check":{"ate":false,"ate":true}}"#).is_err());
    // Distinct keys are fine.
    assert!(parse_decision_packet(r#"{"id":"a","reply":"hi"}"#).is_ok());
}

#[test]
fn non_finite_numbers_are_rejected() {
    assert!(parse_decision_packet(r#"{"pain":1e999}"#).is_err());
    assert!(parse_decision_packet(r#"{"pain":Infinity}"#).is_err());
    assert!(parse_decision_packet(r#"{"pain":NaN}"#).is_err());
}

#[test]
fn private_blocks_never_splice_identifiers() {
    // Think spliced into the id must reject, not silently sanitize.
    assert!(parse_decision_packet(r#"{"id":"a[think]x[/think]b"}"#).is_err());
    // Unclosed block rejects.
    assert!(parse_decision_packet(r#"[think]private{"id":"hand"}"#).is_err());
    // A block inside reply text is stripped from the spoken line only.
    let parsed = parse_decision_packet(r#"{"id":"hand","reply":"Hi[Think]private[/Think]!"}"#).unwrap();
    assert_eq!(parsed.decision["reply"], "Hi!");
    assert_eq!(parsed.think.as_deref(), Some("private"));
}
