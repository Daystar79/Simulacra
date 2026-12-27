# Simulacra bugs

Original list from Dec 2, 2026, reviewed against the current runtime.

## Open

- **GitHub description and topics.** The repository integration returned HTTP 403 for both metadata updates. Proposed description is “A framework for persistent virtual characters with embodied cognition, memory, and autonomous behavior.” Proposed topics are `virtual-characters`, `embodied-cognition`, `character-simulation`, `python`, and `sqlite`.

## Resolved

1. **Log template datetime crash** — `Characters/_log_template.yaml` now
   quotes `updated_at` as a string, and the cache stores use
   `default=str` in `json.dumps`. First-run init no longer crashes.
2. **Hunger/fatigue nag at low values** — feels-string cues are
   thresholded (inferred narrative cues surface at 40/100, card-tunable),
   and `suggested_evaluation` is wired to the pressing-need bands, so the
   two no longer disagree. A test asserts hunger 35 produces no hunger cue.
3. **Meals and activities missing from continuity** — The runtime records accepted activity transitions and effects. Simulacra can report immediate food intake in `experience.stimulus.food_intake`. An explicit `body_check` that contradicts recorded intake is rejected. Golem can supply the check for a completed scheduled meal or sleep with no new bodily reports.
4. **Tests** — The suite covers runtime, packaging dependencies, and deploy subprocesses.
5. **Packaging and repository hygiene** — `pyproject.toml` defines the Python package, dependencies, framework data, and launcher. The project scope uses portable links. The public license and contact use the pen name, and starter examples use Mira and Rowan.
6. **Idle turns lack possibilities** — The idle packet supplies feasible behaviors, character interests, and active projects. A configured host can also offer books and authorized contact routes. Simulacra chooses whether to act or remain idle.
7. **Card builder** — `scripts/run.py build-card` asks plain-language questions, supports all Ten Realms, and provisions a private character card, initial log, and runtime database.
# Simulacra Bugs & Host Integration Issues

## 2026-12-26

### 3. Host `say.sh` wrapper does not pass `depiction` / `scene_characters` metadata
- **Status:** Open (host-side file, not in this repo). The engine-side blocker
  (former Bug #1) is fixed: `intimacy_render` now accepts human/operator partners
  declared as verified adults in host config (`adult_partners` in the runtime
  config), so `say.sh` can pass `depiction` and `scene_characters` natively.

## Resolved 2026-12-26

1. **`intimacy_render` sfw fallback for human/operator partners** — roster entries
   listed in the host config `adult_partners` are treated as verified adult
   humans and need no `character.yaml`; card partners still require
   `canon_adult: true` + `age >= 18`.
2. **`erotica.yaml` loaded instead of `erotica.md`** — `intimacy_render` now loads
   `Framework/Mechanics/erotica.yaml` (invariants, willingness state machine,
   channel mappings).
4. **Reading shelf survives host migration** — shelf paths resolve relative to a
   configured `library_root` (defaults to the character directory), stored absolute
   paths are re-anchored by file name when missing, and an unavailable book now
   degrades to a structured `available: false` / `unavailable` warning instead
   of crashing the tick.
5. **`run --world <inventory>`** — the `run` subcommand accepts `--world` (or `-`
   for stdin) and passes the inventory to `advance(..., world_snapshot=...)`, so
   heartbeat-prepared turns carry `world.tools` like `prepare --world`.
6. **CLI `resolve` no longer masks validation errors with `database is locked`** —
   the failure is recorded in the operator queue on a fresh connection after the
   outer transaction rolls back, and the original error is re-raised to the host.
7. **Unknown top-level decision keys are rejected by name** (e.g. a top-level
   `relationship_change` or `goal_updates` now fails with a message naming the
   key and the contract channel).
8. **Invalid `thermal_contact` / `tactile_contact` surface warnings** in
   `body_feedback_warnings` on the resolve result and the `--receipt` output.
9. **Reading start with an unresolvable `data.book` is rejected** when a shelf is
   configured and no shelf book matches by id or title.

Regression tests: `tests/test_bugs_2026_12_26.py`.
