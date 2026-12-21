# Simulacra model independence checkpoint

Baseline 2026-12-21 · Python main `1ab04ae` · Codex owns Python and Threshold. Vibe owns Rust parity.

**Resume here.** Add a failing idle-turn test for a malformed need deferral in [test_decision_recovery.py](../tests/test_decision_recovery.py). Then fix the two specific validation paths described below. Python can proceed while Vibe works on Rust.

## Decisions to preserve

Golem owns the entire deterministic body map, including simultaneous and subtle sensations. Simulacra owns memory, identity, relationships, goals and autonomous continuity. The model chooses what was felt, what it meant, what to do or refuse, and what to say. Move clerical work into code. Never invent a sensation, reason, consent or action. Preserve the CLI, callbacks, SQLite compatibility and signed body reports.

Executive v2 (PR #39) was reverted in `0bf64bf`. Keep it reverted. No sensory pruning, sparse reports, suppressed idle opportunities or loss of dreams, notebooks, memories or deferrals. Measure overhead before optimizing.

## Already shipped

- [x] [PR #38](https://github.com/Daystar79/Simulacra/pull/38) separated misplaced private thinking blocks.
- [x] [PR #40](https://github.com/Daystar79/Simulacra/pull/40) added automatic conservative packet repair to the CLI and resident host, plus optional bounded regeneration for selected errors. [Parser](../scripts/golem_loop_modules/decision_packet.py) · [Host API](../scripts/README.md)
- [x] At `30c5555`, 275 Python tests passed and one forensic test skipped for missing specimens. The deployed CLI and Python–Rust interoperability checks passed. These were scripted tests. Live model quality remains unverified.

Read the [host smoothing audit](../Framework/Host_Smoothing_Audit.md) against its original baseline. Its Hestia session recorded 27 need-deferral failures and only 13 of 47 chat jobs resolving anything. Recheck historical findings against current code before changing behavior.

## 1. Python decision reliability

- [ ] In [lifecycle.py](../scripts/golem_loop_modules/lifecycle.py), invalid deferrals and unmet pressing needs raise ordinary ValueError. [wake_character](../scripts/golem_loop.py) regenerates only on PacketError. Give these two paths safe, specific correction messages naming the relevant unmet needs. Keep identity, provider and unexpected database failures outside regeneration.
- [ ] Test unknown or absent needs, empty reasons, two simultaneous needs, and valid activities that address them. Start with pressing hunger. Capture the correction and accept a model-chosen reason. Never supply one automatically.
- [ ] Verify rollback before inference, unchanged request, one advance, one accepted resolution and no duplicate delivery. Test retry exhaustion, restart and resume. Preserve the existing opt-in limit of one correction by default and two maximum. Keep private text out of corrections.
- [ ] Generate turn-specific schemas from resolver rules. Offer applicable needs from sleep_debt, hunger and fatigue. Cover silent behavior timers, incoming speech, interrupt versus complete, goal evidence, plans, learning, notebooks and waking dreams. Preserve complementary fields and reject ambiguity.
- [ ] Add an opt-in adapter to fill omitted IDs from verified context. Reject supplied mismatches. Allocate fresh activity IDs once per logical start and reuse them across retries.

## 2. Python fidelity and observability

- [ ] Count repairs, rejection stage and reason, retries, final status, eligible opportunities and subsystem use. Distinguish voluntary silence from failure. Exclude private content.
- [ ] Test continuity using the packet alone, without chat history or host notes. Check recall, voice, learning, dreams, profile isolation and ledger provenance.
- [ ] Add descriptive cues alongside structured evidence. Compare full, compact and split-cache inputs at the backend. Assert left-hand pressure 6 through retry, with right-hand and no-contact controls. Preserve concurrent sensations and avoid prescribing a response.
- [ ] Review body-check contradictions in both directions while keeping subjective experience self-reported. Separate private emotion from observable expression with backward-compatible presentation rendering.

## 3. Python runtime reliability

- [ ] Fix silent direct CLI invocation, align idle defaults without changing saved profiles, keep dormant reads side-effect free and verify host binding for maintenance.
- [ ] Define typed outcomes for silence, queued speech, failure and parked work. Coordinate locking and queue recovery with Threshold. Prepare already advances history. Never replay an old decision against newer state.
- [ ] Review remaining audit items for routing, disclosure, stimulus provenance, scheduling and untriggered emotional or learning channels. Track unresolved findings separately.

## 4. Rust and Threshold

- [ ] Vibe to check [Rust draft PR #2](https://github.com/Daystar79/SimulacraRust/pull/2) against the [revised plan](https://github.com/Daystar79/SimulacraRust/blob/bb404dc/docs/model-independent-cognition.md). Keep runtime work separate from the audit. Port PR #40 with the [12 parity cases](https://github.com/Daystar79/SimulacraRust/blob/bb404dc/docs/decision-recovery-cases.json), then add the new deferral tests. Verify actual backend corrections, conflicting IDs, speech preservation and resolve-stage rollback.
- [ ] Codex to rebuild Threshold bindings against the accepted Rust revision. Require a matching committed receipt before text or voice delivery. Park and report repeatedly failed idle work so chat can proceed safely. Test restart, redelivery, route isolation and on-device diagnostics.
- [ ] Compare the custom 4B baseline with stock instruction models from two families. Evaluate sensory grounding, continuity, agency, voice, latency and correction rate. Test optional per-person LoRA isolation after stock-model trials.

## Verification for the next change

From Simulacra run `python3 -m unittest discover -s tests -p test_decision_recovery.py`, then `python3 -m unittest discover -s tests -v`. From SimulacraRust set `SIMULACRA_PYTHON_REPO` to the absolute Python checkout and run `cargo test --locked -p simulacra-loop --test cross_runtime`. Record revisions, results and remaining failures here at each handoff.
