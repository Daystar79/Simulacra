# Autonomous Actions — Implementation Plan (Python)

Grounded in the current Python codebase (`scripts/`, `tests/`) against the
architectural intent in this directory's Autonomous Actions requirements.
Baseline: `python -m unittest tests.test_endogenous_behavior` — 39 tests OK.
Scope: Python only; the Rust crate is downstream parity.

## 1. What already exists (no new components needed)

| Requirement | Existing mechanism | Existing tests |
|---|---|---|
| Scheduler gives opportunity, not instruction (§4, §12) | `golem_loop.py: check_character_wake` / `wake-status`, idle-tick coalescing, `behavior_due_at`; `golem_loop_modules/lifecycle.py` | `test_timer_precedes_newer_input_and_coalesces_offline_ticks`, `test_wake_status_checks_due_work_...` |
| Golem/Simulacra separation (§2) | Golem stages in `scripts/golem_stages/` (physiology, autonomic, maintenance, arbitration); Simulacra = the `decide` callback returning `resolve()` JSON, parsed in `golem_loop_modules/decision_packet.py` | whole `tests/test_golem_loop.py` suite |
| Motivation informs, does not determine (§2, §6) | `golem_stages/arbitration.py`: drives sorted by salience, tiebreakers, impulse override — but no drive-to-action mapping; guidance "body_pressure_is_not_an_action_order" | `test_golem_keeps_drive_readings_..._allows_inactivity` |
| User absence is not blocking (§3, §9) | behavior_timer turns with `behavior.choice=inactive` legal, silent presentation, `next_wake_at`; incoming events appraised alongside state | `test_empty_presentation_resolves_as_a_silent_autonomous_choice`, `test_sustained_inactive_evaluations_remain_bounded` |
| Discretionary / intrinsically rewarding action (§5) | `golem_loop_modules/drives.py` boredom/curiosity; `golem_loop_modules/initiative.py` opportunities (goals, motivations, book targets, boredom, relational wants) with gain/cost/wait-cost weighing | `test_boredom_alone_creates_actionable_opportunities_without_goals`, `test_low_boredom_creates_no_opportunities_without_goals` |
| Activity continuity (§7) | `golem_loop_modules/activities.py` durable `activities` table (start/complete/interrupt/resume/extend), `activity_due` events; reading progress in `config["reading"]["progress"]` via `golem_loop_modules/reading.py` | `test_pressing_hunger_allows_a_timed_meal_until_its_intake_is_due`, `test_idle_decision_schedules_a_plan_that_survives_restart`, `test_private_acquisition_and_refusal_survive_restart` |
| Experience shapes preferences (§8) | `golem_loop_modules/learning.py` contextual expectations (`record_contextual_expectation`, `contextual_forecast`, `next_expectation`), episode index, recall | `test_initiative_links_an_available_step_to_a_want_and_learns_from_its_receipt`, `test_timed_pursuit_uses_its_own_forecast_at_completion` |
| Boundaries and resolution (§11) | `behavior.validate_choice` rejects unavailable branches; `delivery_policy` quiet hours/pacing; world tools verified by host claim/result | `test_unavailable_behavior_cannot_apply_its_claimed_outcome`, `test_quiet_hours_apply_again_...`, `test_world_action_uses_a_live_host_tool_...` |
| Host/model independence (§10) | `golem_loop.py` CLI + `wake_character(db, decide, ...)`; decision is a callback, model-agnostic | `test_compact_python_callback_keeps_character_choice` |

## 2. Gaps found (acceptance tests without coverage)

Encoded as executable tests in `tests/test_autonomous_actions_acceptance.py`:

1. **Returning user does not auto-override an ongoing activity** (§3, §9, §13).
2. **Two profiles with different identities/histories diverge under equivalent conditions** (§5, §13 "respond differently").
3. **A disappointing experience measurably lowers the stored forecast** for that topic and raises its cost (§8, §13).
4. **Activity persists across inference cycles and survives a restart; reading progress is not reset** (§7, §13).
5. **A character abandons one activity for another and the interrupt is persisted** (§4 step 6, §13).
6. **A choice against the leading pull is accepted and persisted** — motivation informs, does not determine (§2, §13).

## 3. Increments

- **Increment 1 (this change):** the plan plus the six focused acceptance
  tests. Run them; passing tests close the gap, failing tests become the
  backlog.
- **Increment 2:** fix whatever Increment 1 exposes, smallest first. Favor
  extending `behavior.py` / `activities.py` / `learning.py` over new modules.
- **Increment 3:** re-run the full suite
  (`python -m unittest discover tests`) to confirm no regressions, then
  mirror to the Rust crate downstream.

## 4. Guardrails (from §14–15)

- No new motivational engine, no parallel state machine, no per-character
  prompt patches, no activity quotas or engagement metrics.
- Inactivity stays a first-class persisted choice; silence stays distinct
  from failure in `behavior-metrics`.
- Tests must assert durable state transitions (DB rows, config fields),
  not just generated text.
