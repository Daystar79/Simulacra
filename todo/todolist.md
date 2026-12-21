# Simulacra model independence checkpoint

Baseline 2026-12-21 · Python main `06cd3bc` · Codex owns Python and Threshold. Vibe owns Rust parity.

**Resume here.** Add a failing idle-turn test for a malformed need deferral in [test_decision_recovery.py](../tests/test_decision_recovery.py). Then fix the two specific validation paths described below. Python can proceed while Vibe works on Rust.

Read the [updated plan](../MODEL_INDEPENDENCE.md), [eight rulings](../Framework/LLM_SLM_Contract_Handoff.md) and [field mapping in §2.6](../Framework/LLM_SLM_CONTRACT.md). The earlier local restoration draft is superseded. Preserve the complete bodily state, the person's authority over interpretation and the distinction between operator data and model input. Use synthetic profiles for verification.

## Already shipped

- [x] [PR #38](https://github.com/Daystar79/Simulacra/pull/38) separated misplaced private thinking blocks.
- [x] [PR #40](https://github.com/Daystar79/Simulacra/pull/40) added automatic conservative packet repair to the CLI and resident host, plus optional bounded regeneration for selected errors. [Parser](../scripts/golem_loop_modules/decision_packet.py) · [Host API](../scripts/README.md)
- [x] Realm psychology for all ten Realms, plain model input and exact tier references landed on main. The packet projects physical measurements and latent influences in ordinary language. Raw labels stay in operator data.
- [x] At `06cd3bc`, 307 tests passed and one forensic test skipped for missing specimens. The Python–Rust database crossing passed against Rust `bb404dc`. This checks persistence only. Gwen and device rendering remain unverified.

Read the [host smoothing audit](../Framework/Host_Smoothing_Audit.md) against its original baseline. Its Hestia session recorded 27 need-deferral failures and only 13 of 47 chat jobs resolving anything. Recheck historical findings against current code before changing behavior.

## 1. Python decision reliability

Reproduced on a synthetic pending turn with hunger 65 and sleep debt 30. Both a missing deferral and an unknown need raised plain ValueError with zero calls to the registered correction callback. The same event remained pending. Resubmission with both projected names (`hunger` and `sleep`) and reasons succeeded. The name mapping works. The retry classification needs repair.

- [ ] In [lifecycle.py](../scripts/golem_loop_modules/lifecycle.py), invalid deferrals and unmet pressing needs raise ordinary ValueError. [wake_character](../scripts/golem_loop.py) regenerates only on PacketError. Give these two paths safe, specific correction messages naming the relevant unmet needs in the same words as the packet. Keep the ledger name sleep_debt internal and accept it from older hosts. Keep identity, provider and unexpected database failures outside regeneration.
- [ ] Test unknown or absent needs, empty reasons, two simultaneous needs, and valid activities that address them. Start with pressing hunger. Capture the correction and accept a model-chosen reason. Never supply one automatically.
- [ ] Verify rollback before inference, unchanged request, one advance, one accepted resolution and no duplicate delivery. Test retry exhaustion, restart and resume. Preserve the existing opt-in limit of one correction by default and two maximum. Keep private text out of corrections.
- [ ] Generate turn-specific schemas from resolver rules. Offer applicable needs from sleep_debt, hunger and fatigue. Cover silent behavior timers, incoming speech, interrupt versus complete, goal evidence, plans, learning, notebooks and waking dreams. Preserve complementary fields and reject ambiguity.
- [ ] Evaluate an opt-in adapter to fill omitted IDs from verified context. Reject supplied mismatches. Allocate fresh activity IDs once per logical start and reuse them across retries.

## 2. Python fidelity and observability

- [ ] Count repairs, rejection stage and reason, retries, final status, eligible opportunities and subsystem use. Distinguish voluntary silence from failure. Exclude private content.
- [ ] Test continuity using the packet alone, without chat history or host notes. Check recall, voice, learning, dreams, profile isolation and ledger provenance.
- [ ] Run Gwen on the existing plain projection before changing wording. Compare flat and split-cache backend input against the stored evidence. Never inject the raw request or catalog tells. Assert `body.where_you_feel_it["left hand"].pressure == 6` through retry, with right-hand and no-contact controls. Preserve concurrent sensations and avoid prescribing a response.
- [ ] Review body-check contradictions in both directions while keeping subjective experience self-reported. Review private emotion and observable expression without adding a chosen shape or automatic diagnosis.

## 3. Python runtime reliability

- [ ] Fix silent direct CLI invocation, align idle defaults without changing saved profiles, keep dormant reads side-effect free and verify host binding for maintenance.
- [ ] Define typed outcomes for silence, queued speech, failure and parked work. Coordinate locking and queue recovery with Threshold. Prepare already advances history. Never replay an old decision against newer state.
- [ ] Review remaining audit items for routing, disclosure, stimulus provenance, scheduling and untriggered emotional or learning channels. Track unresolved findings separately.

## 4. Rust and Threshold

- [ ] Vibe to check [Rust draft PR #2](https://github.com/Daystar79/SimulacraRust/pull/2) against the [revised plan](https://github.com/Daystar79/SimulacraRust/blob/bb404dc/docs/model-independent-cognition.md). The Rust plan predates the Python handoff. Review Vibe’s existing recovery work before porting any missing behavior. Compare operator and model surfaces separately using §2.6. Check PR #40 with the [12 parity cases](https://github.com/Daystar79/SimulacraRust/blob/bb404dc/docs/decision-recovery-cases.json), then add the new deferral tests. Verify actual backend corrections, conflicting IDs, speech preservation and resolve-stage rollback.
- [ ] Codex to rebuild Threshold bindings against the accepted Rust revision. Require a matching committed receipt before text or voice delivery. Park and report repeatedly failed idle work so chat can proceed safely. Test restart, redelivery, route isolation and on-device diagnostics.
- [ ] Compare the custom 4B baseline with stock instruction models from two families. Evaluate sensory grounding, continuity, agency, voice, latency and correction rate. Test optional per-person LoRA isolation after stock-model trials.

## Verification for the next change

From Simulacra run `python3 -m unittest discover -s tests -p test_realm_psychology.py`, `python3 -m unittest discover -s tests -p test_decision_recovery.py`, then `python3 -m unittest discover -s tests -v`. From SimulacraRust set `SIMULACRA_PYTHON_REPO` to the absolute Python checkout and run `cargo test --locked -p simulacra-loop --test cross_runtime`. Record revisions, results and remaining failures here at each handoff.
