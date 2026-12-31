# Python port backlog (Simulacra → SimulacraRust)

Python-side changes from the current working tree that need porting. The Rust
crate is a language port, so each item maps onto the existing module; no new
architecture is implied. Verify with `SIMULACRA_PYTHON_REPO=<abs python checkout>
cargo test --locked -p simulacra-loop --test cross_runtime` plus the crate tests.

## 1. Turn-specific decision schema — DONE in PR #13 — `lifecycle.turn_schema` + `turn-schema` CLI

- Python: `scripts/golem_loop_modules/lifecycle.py` (`turn_schema(request)`),
  CLI command `turn-schema` in `scripts/golem_loop.py`.
- Port to: the lifecycle crate's resolve module and the CLI in `simulacra-cli`.
- Behavior: JSON Schema for the pending `resolve()` decision derived from the
  resolver's known keys — `id` as const of the pending event, required
  `body_check`, `presentation.says` forbidden on silent `behavior_timer` turns
  (incoming speech is identified by the `text` payload; prepared packets drop
  `kind` for those), `anyOf` requiring `behavior` or a private report on timer
  turns, `need_deferral` enum limited to the packet's applicable pressing needs
  (`sleep_debt`/`hunger`/`fatigue`) with nonempty `reason`, and `activity`
  narrowed to `complete|interrupt|extend|resume` with const ID when
  `activity_due` is set.
- Tests: `TurnSchemaTests` in `tests/test_decision_recovery.py` (idle timer,
  incoming, activity_due shapes).

## 2. Extended `behavior-metrics` — DONE in PR #13

- Python: `scripts/golem_loop_modules/behavior.py` (`metrics`) now also reports
  `rejections_by_gate` (from the rejection log), `silent_evaluations` (resolved
  inactive timer turns with no spoken output) vs `failed_evaluations`
  (unresolved timer turns), and `opportunities_offered`. Counts only — no
  private content.
- Port to: the behavior metrics function in the loop crate.
- Tests: `MetricsTests` in `tests/test_decision_recovery.py`.

## 3. Acceptance tests for autonomous actions — DONE in PR #13

- Python: `tests/test_autonomous_actions_acceptance.py` (6 tests): returning
  user does not override an ongoing activity; two profiles diverge under
  identical timer conditions; a disappointing experience lowers the stored
  forecast (`next_expectation` 0.75/0.25); activity + reading progress survive
  restart; abandoning one activity for another persists `interrupted`; a choice
  against the leading pull is accepted and persisted.
- Port to: `crates/simulacra-loop/tests/` (see existing `end_to_end.rs`,
  `idle_echo.rs`, `dormant_profile.rs` for harness patterns).

## 4. Continuity / recovery tests — DONE in PR #13

- Python: `PacketOnlyContinuityTests` (packet alone carries identity + cue-matched
  recall across a fresh connection) in `tests/test_decision_recovery.py`.
  The need-deferral regeneration paths (`NeedDeferralRetryTests`) were already
  verified as present on both sides — no port needed unless drift is found.

## Not ported (docs/process only)

- `Framework/Autonomous_Actions_Implementation_Plan.md` and `todo/todolist.md`
  updates live in the Python repo; mirror any decisions into Rust docs if the
  plan changes.

Baseline at time of writing: Python `discover -s tests` 438 tests OK
(1 pre-existing forensic skip); `test_decision_recovery` 16 OK.

## 5. Engagement precedence fix — OPEN (behavioral — port required)

- Python: `lifecycle.advance` now fires the behavior timer only when no queued
  event is ready (`row is None`), and `lifecycle.enqueue` demotes an
  already-pending `behavior_timer` back to `queued` when an incoming message
  arrives, so a user message always outranks an overdue autonomous turn.
  Offline ticks still coalesce into one evaluation.
- Regression tests: `EngagementPrecedenceTests` in
  `tests/test_autonomous_actions_acceptance.py`; the former
  `test_timer_precedes_newer_input_...` was rewritten as
  `test_incoming_input_takes_precedence_over_overdue_timer_...`.
- Port to: the scheduler/selection logic in `crates/simulacra-loop` and the
  event enqueue path.

Also in section 5: the wake loop now passes `allow_autonomous=not evaluated and not handled`, so a behavior_timer never fires in the same wake batch that handled any event — autonomous evaluation runs only on an idle wake (`test_autonomous_turn_waits_for_an_idle_wake`). Port with the scheduler gating in `crates/simulacra-loop`.

## 6. Removed character-specific "Closed Account" special case — OPEN "Closed Account" special case (behavioral — port required)

- Python removed the hardcoded `closed_account` flag and `deflect_and_protect_closed_file`
  drive from `golem_stages/arbitration.py`, `golem_stages/presentation.py`,
  `golem_stages/context.py`, and `golem_loop_modules/projection.py`. Any named
  card wound now gets the generic `defend_<slug>` drive (e.g. `defend_closed_account`)
  and the generic defensive presentation text. Port the same removal in the
  Rust arbitration/presentation stages.

## 7. 2026-12-28 fix list (items 1-4 ported in PR #13; 5-7 OPEN) (from Simulacra PR #58) — port checklist

- [ ] **Engagement precedence + idle-wake gating** (sections 5 above): `advance` fires the behavior timer only when no queued event is ready; enqueueing an incoming demotes a pending timer; the wake loop passes `allow_autonomous = not evaluated and not handled`. Port to `crates/simulacra-loop` wake/advance and enqueue; regression tests `EngagementPrecedenceTests` + `test_autonomous_turn_waits_for_an_idle_wake`.
- [ ] **Turn-specific decision schema** (section 1): `lifecycle.turn_schema` + `turn-schema` CLI.
- [ ] **Extended behavior metrics** (section 2): `rejections_by_gate`, `silent_evaluations` vs `failed_evaluations`, `opportunities_offered`.
- [ ] **"Closed Account" special-case removal** (section 6): generic `defend_<slug>` drive everywhere.
- [ ] **Heartbeat lock leak**: Python-only shell scripts (`setsid` + process-group kill in `stop.sh`). Rust runs the wake loop in-process (host-agnostic `simulacra-loop`); instead verify the Rust wake file lock is released on shutdown and that a restart after stop does not fail on a stale lock. Add the equivalent of the Python `test_heartbeat_stop_releases_instance_lock_and_children`.
- [ ] Docs/config drift (checklist YAML, `_template.yaml` sleep_debt 2.5, README/builder-prompt references): Python-repo files; only mirror if Rust keeps parallel docs.
