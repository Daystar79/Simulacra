"""Golden snapshots for the Rust Realm-psychology parity test.

Run with the Simulacra python repo on PYTHONPATH:
    python3 realm_parity.py > realm_golden.jsonl

Each line: {"case": ..., "state": ..., "stimulus": ..., "snapshot": ...,
            "next_history": ...} where snapshot is the psychosomatic_snapshot
of one run_golem tick. Synthetic profiles only; no real character data.
"""
import json
import sys

from scripts import golem

THREAT = {"elapsed_ms": 0, "threat_level": 45, "appraisal": {"unease": 50}}
RELIEF = {"elapsed_ms": 0, "threat_level": 0, "social_pressure": 0, "appraisal": {"relief": 60}}
QUIET = {"elapsed_ms": 0, "threat_level": 0, "social_pressure": 0}
LATENT = {"elapsed_ms": 0, "threat_level": 0, "social_pressure": 0, "realm_hits": {"IX": 20}}

REALMS = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"]
NAMES = {
    "I": "Origin", "II": "Form", "III": "Identity", "IV": "Will", "V": "Sight",
    "VI": "Compassion", "VII": "Thread", "VIII": "Depth", "IX": "Threshold", "X": "The Return",
}


def synthetic(focus, **card):
    state, _ = golem.overlay_log({"name": "Synthetic", "active_focus": focus, **card}, None)
    return state


def main():
    cases = []
    for r in REALMS:
        focus = f"Realm {r} — {NAMES[r]}"
        for label, stimulus in (("quiet", QUIET), ("threat", THREAT), ("relief", RELIEF)):
            cases.append((f"{r}-{label}", synthetic(focus), dict(stimulus)))
    # Latent hit coloring on a different realm.
    cases.append(("III-latentIX", synthetic("Realm III — Identity"), dict(LATENT)))
    # Card contradicting its Realm default (named wound, closed account).
    cases.append((
        "III-cardwins",
        synthetic(
            "Realm III — Identity",
            cognitive_bias="Closed Account — keeps the file shut",
            cognitive_gift="The Ledger",
            defense_posture_default="brace_stonewall",
            voice={"conversational_stance": "dominant"},
            subconscious_visceral_truth="An entry is missing.",
            conscious_rationalization="I want an accurate count.",
        ),
        dict(THREAT),
    ))
    # A new person with neither card contents nor history: shallow well is correct.
    cases.append(("VI-quiet-newperson", synthetic("Realm VI — Compassion"), dict(QUIET)))

    for name, state, stimulus in cases:
        result = golem.run_golem(state, stimulus, history={})
        print(json.dumps({
            "case": name,
            "state": state,
            "stimulus": stimulus,
            "snapshot": result["psychosomatic_snapshot"],
            "next_history": result["next_history"],
            "rules": result["golem_meta"]["triggered_rules"],
        }, ensure_ascii=False))


if __name__ == "__main__":
    main()
