# Drafting vs live host

Manuscript drafting (`Framework/Main.md`) and an autonomous live host (the compact packet in `Framework/LLM_SLM_CONTRACT.md`) run the same mind and body. They do not present it the same way, and they are not equally strict about the same surfaces.

## Identical invariants

These do not loosen in either setting:

- Body before insight, and the 4-channel order `Feels` → `Thinks` → `Says` → `Does`.
- The physiology underneath that vector: open deliberation below stress/arousal 40, constrained deliberation from 40 until the bypass, and the full reactive bypass at stress ≥ 70, arousal ≥ 75, or an autonomic surge.
- Concession is blocked from stress/arousal 40 upward, in both the constrained band and the reactive bypass.
- Off-page matrix: no framework, Golem, or clinical-system vocabulary in prose the audience reads or hears.
- Age and `canon_adult`: a minor is never a sexual subject.
- Epistemic gating (what was actually recalled) and competence gating (what the character can actually do).
- Module hooks stay subordinate to the pipeline and `rules_index.yaml`.

## Where they differ

| | Manuscript drafting | Live host |
|---|---|---|
| What the model reads | The full pipeline, card, and log, loaded by the session boot in `Main.md`. | The compact decision packet. `packet_tiers.must_respect` is binding even when optional fields are dropped by name to fit a small window. Drafting does not drop tiers; it was never given the compact packet. |
| How strict the output is | Stricter on prose craft: style locks, paragraph endings, ledger integrity, and the linter. Interiority in `Thinks` can be on the page when the manuscript form allows it. | Stricter on the decision JSON. `resolve` rejects a missing or invalid `body_check`, a voice violation, or a reply that contradicts the tick. An incomplete `experience.stimulus` does not reject the turn: active channels are held and `body_feedback_warnings` says so. |
| Continuity | The author keeps the continuity ledger and chooses what becomes a durable memory. | `resolve` stores a decision residue on its own. The next turns can show it without a perfect `remember`. |
| Pressure presentation | The writer sees the pipeline's snapshot, including `pressure_band`. | The packet labels the intermediate band `constrained_deliberative` and limits spoken length and optional marked lines. Secondary goals stay in view at lower weight. |
| Depiction ceiling | The book decides how explicit the page is. | The host sets a ceiling; Golem can only lower it. |

A live host that starts dropping `must_respect` to save tokens is no longer on this contract. A drafting session that prints regime names, drive scores, or schema vocabulary into the manuscript is not on it either.
