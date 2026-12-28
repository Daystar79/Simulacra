# Python port backlog (Simulacra → SimulacraRust)

Python-side changes from the current working tree that need porting. The Rust
crate is a language port, so each item maps onto the existing module; no new
architecture is implied. Verify with `SIMULACRA_PYTHON_REPO=<abs python checkout>
cargo test --locked -p simulacra-loop --test cross_runtime` plus the crate tests.

## 1. Turn-specific decision schema — `lifecycle.turn_schema` + `turn-schema` CLI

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

## 2. Extended `behavior-metrics`

- Python: `scripts/golem_loop_modules/behavior.py` (`metrics`) now also reports
  `rejections_by_gate` (from the rejection log), `silent_evaluations` (resolved
  inactive timer turns with no spoken output) vs `failed_evaluations`
  (unresolved timer turns), and `opportunities_offered`. Counts only — no
  private content.
- Port to: the behavior metrics function in the loop crate.
- Tests: `MetricsTests` in `tests/test_decision_recovery.py`.

## 3. Acceptance tests for autonomous actions

- Python: `tests/test_autonomous_actions_acceptance.py` (6 tests): returning
  user does not override an ongoing activity; two profiles diverge under
  identical timer conditions; a disappointing experience lowers the stored
  forecast (`next_expectation` 0.75/0.25); activity + reading progress survive
  restart; abandoning one activity for another persists `interrupted`; a choice
  against the leading pull is accepted and persisted.
- Port to: `crates/simulacra-loop/tests/` (see existing `end_to_end.rs`,
  `idle_echo.rs`, `dormant_profile.rs` for harness patterns).

## 4. Continuity / recovery tests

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
