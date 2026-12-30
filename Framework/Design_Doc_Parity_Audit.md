# Design-Doc Parity Audit (Python vs Rust vs Docs)

Generated 2026-12-25 as part of finish-list item 11. Each documented mechanism is
marked: **implemented** (locatable in the Python codebase), **rust-only** (exists
in SimulacraRust but not Python), or **not-implemented** (paper only).

**Standing rule (2026-12-30):** `Simulacra` (Python) and `SimulacraRust` implement one
framework. Every fix, behavior change, or contract change in either repo must be applied
to the other in the same change set, and this audit updated to match. The host-facing
contract itself must remain LLM/SLM-agnostic (see [LLM_SLM_CONTRACT.md](LLM_SLM_CONTRACT.md)).

## Identity_Continuity.md

| Doc section | Mechanism | Status | Python location / note |
|---|---|---|---|
| §1 | Persistent identity core (`build_identity_anchor`) | **implemented** | `scripts/golem_loop_modules/cache.py:build_identity_anchor` |
| §1 | Identity-core immutability hash | **implemented** | `cache.py:identity_core_hash`, `verify_identity_core` (finish-list item 4, profiles only) |
| §2 | `timeline::chronological_events` / `recent_days` | **rust-only** | Rust `simulacra-loop`; Python has `recent_events()` but no windowed chronological reader |
| §2 | `consolidation_log` / `record_consolidation` | **not-implemented** | No `consolidation_log` table in Python; dreams module does gisting only |
| §3 | Fail-closed `resolve` with body_check | **implemented** | `lifecycle.py:resolve`, `validated_body_check` |
| §3 | Idempotent re-submission | **implemented** | `lifecycle.py:resolve` (resolved-event early return) |
| §4 | `container::export/import` | **rust-only** | Rust `simulacra-loop`; Python has no container export/import |

## erotica.yaml

| Mechanism | Status | Note |
|---|---|---|
| `willingness_state_machine` transitions | **rust-only** | Defined in `Framework/Mechanics/erotica.yaml:61-77`; enforced in Rust `stages/affect.rs` and `stages/presentation.rs`. Python references willingness in projection guidance (`projection.py:391`) but has no state machine enforcement. |
| Channel mappings / operator-side enforcement | **rust-only** | Same as above. |

## Ledger contract

| Mechanism | Status | Note |
|---|---|---|
| `PRAGMA foreign_keys=ON` on connections | **implemented** | `golem_loop.py:_runtime_connection` (finish-list item 3) |
| `request_archive` enforced FK | **implemented** | `db.py:compact_event_requests` |
| Cross-table references by convention | **documented** | `db.py:LEDGER_CONTRACT` |
| Append-mostly in-place updates | **documented** | `db.py:LEDGER_CONTRACT` |

## Operator queue

| Mechanism | Status | Note |
|---|---|---|
| `operator_queue` module (park/retry/clear) | **implemented** | `golem_loop_modules/operator_queue.py` |
| Wired into loop lifecycle | **implemented** | `lifecycle.py:has_unparked_pending` (finish-list item 1) |
| CLI commands (operator-queue/retry/clear) | **implemented** | `golem_loop.py` main() |

## Recovery & integrity

| Mechanism | Status | Note |
|---|---|---|
| `recover_characters` module | **implemented** | `scripts/recover_characters.py` (finish-list item 2) |
| `integrity-check` CLI | **implemented** | `golem_loop.py` |
| `rebuild-state` CLI | **implemented** | `golem_loop.py` |
| `reconcile-stores` CLI | **implemented** | `golem_loop.py`, `db.py:reconcile_memory_stores` |

## Drift measurement

| Mechanism | Status | Note |
|---|---|---|
| Voice-only drift advisory | **implemented** | `lifecycle.py:record_voice_drift_stats` (pre-existing) |
| Quantitative drift report | **implemented** | `golem_loop_modules/drift.py` (finish-list item 5) |

## Rejection telemetry

| Mechanism | Status | Note |
|---|---|---|
| `rejection_log` table + summary | **implemented** | `residue.py:record_rejection`, `rejection_summary` (finish-list item 10) |
| `rejection-summary` CLI | **implemented** | `golem_loop.py` |
