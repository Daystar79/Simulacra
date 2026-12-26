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

### 1. `intimacy_render` silently falls back to `sfw` for human/operator partners (`scripts/golem_loop_modules/projection.py`, lines 412–452)
- **What happens:** When an incoming event sets `depiction: "explicit"` and `relationship_target: "Robert"`, `intimacy_render()` requires `relationship_target` to be listed in `scene_characters` and then calls `character_database(characters_dir, key)` for every non-actor entry in `scene_characters`. `character_database()` (`scripts/golem_loop_modules/db.py`, line 313) enforces lowercase `[a-z0-9][a-z0-9_-]*` and expects a physical `<characters_dir>/<key>/character.yaml` card. For a human partner (e.g. `"Robert"`, uppercase and no character card), it raises `ValueError`, which `intimacy_render()` catches on line 450 and silently returns `{"depiction": "sfw"}`.
- **Body impact:** `app_render` is dropped/downgraded to `sfw`, so the prepared turn never carries the `explicit` ceiling or the adult pleasure channel rules (`physical_pleasure` + `sexual_pleasure`), causing fade-to-black drift and risking intimate turns not passing sensation/pleasure back into her body.
- **Expected:** Support verified adult human/operator partners (or speaker keys declared as adult in host config) without requiring a lowercase `character.yaml` profile for the human, while keeping the `canon_adult: true` + `age >= 18` invariant strict for all character cards.

### 2. `intimacy_render` still loads `Framework/Mechanics/erotica.md` instead of `Framework/Mechanics/erotica.yaml` (`scripts/golem_loop_modules/projection.py`, line 442)
- **What happens:** Line 442 hardcodes `module = "Framework/Mechanics/erotica.md"` instead of loading the structured `Framework/Mechanics/erotica.yaml` (invariants, willingness state machine, body channel mappings).
- **Expected:** Load and integrate `Framework/Mechanics/erotica.yaml` directly (since `.md` is deprecated outside of writing).

### 3. Host `say.sh` wrapper does not pass `depiction` / `scene_characters` metadata
- **What happens:** The copied host helper `say.sh` sends `{"id", "kind", "context", "relationship_target"}` without `depiction` or `scene_characters`, so `request["app_render"]` is never populated on incoming turns.
- **Dependency:** Blocked on Bug #1 for human partners (`relationship_target: "Robert"`); once Bug #1 is fixed, `say.sh` can pass `depiction` and `scene_characters` natively.

### 4. Hardcoded absolute paths in `reading_shelf` break `golem run --once` after host migration
- **What happens:** Restoring a backup onto a machine with a different workspace root (`/workspace/talia-bot/library/` vs `/home/hatch/workspace/simulacra/library/`) causes `golem run --once` to exit 1 with `FileNotFoundError` when a reading activity is active, unless symlinks exist or `configure-reading` is re-run.
- **Expected:** Either support relative/base-dir-resolved shelf paths (e.g. relative to a configured library root) or degrade gracefully with a structured warning instead of crashing the entire tick.

### 5. `golem loop ... run` cannot receive a world inventory, so heartbeat-prepared idle turns carry no world tools
- **What happens:** `Framework/Endogenous_Behavior.md` says the host polls the character's authorized tools when preparing a decision prompted by a clock check, via `prepare --world inventory.json`. The CLI `run` subcommand (the documented free heartbeat, `run --once`) accepts only `--once` and calls `advance(...)` without `world_snapshot`. An idle or due event that the heartbeat prepares is stored without `request.world`, and because the inventory is frozen with the event, a later `prepare --world` returns the already-pending request unchanged. On Talia's profile, 31 of the last 32 idle turns had no `world.tools`, so she could never emit `behavior.tool_call`.
- **Expected:** `run` should accept `--world <inventory>` (or a configured inventory path) so heartbeat-prepared idle/due events carry the current world inventory, matching `prepare --world`.
- **Host workaround (2026-12-26):** Talia's `heartbeat-talia/tick.sh` now calls `prepare --world <world-poll.sh --golem --skip-web>` instead of `run --once` (falls back to `run --once` if the inventory cannot be built). No engine code changed.

### 6. CLI `resolve` reports `database is locked` instead of the real validation error
- **What happens:** In `scripts/golem_loop.py` (around lines 376–388), the `resolve` command runs inside `with transaction(db)`, which holds `BEGIN IMMEDIATE`. When `resolve()` raises a `ValueError` (schema/validation errors, including `PacketError`, which subclasses `ValueError`), the `except` block opens a **second** connection and calls `operator_queue.record_failure(...)` before re-raising. That second `BEGIN IMMEDIATE` waits on the still-open outer transaction until `busy_timeout` (5 s) and fails with `database is locked`, which replaces the original message.
- **Observed (throwaway copy, 2026-12-26):** rejected decisions such as an unknown appraisal key, a plan without a timezone, an unlisted focus, missing goal evidence, `relationship_change` with the wrong target, and a bad touch region all came back to the host as only `database is locked`. Tracing showed the real errors underneath (e.g. `Appraisal must map known signals to integer scores from 0 to 100`). Errors raised before the transaction (e.g. `Conflicting says fields`) and some others (e.g. dream validation) still surfaced normally. The failure is also never recorded in the operator queue.
- **Host impact:** The host cannot see why a turn was rejected, so it cannot correct and re-resolve it reliably.
- **Expected:** Record the failure after the outer transaction has rolled back (or on the same connection), and always re-raise the original validation error.

### 7. Unknown or misplaced decision channels are silently ignored
- **What happens:** Unknown top-level decision keys are accepted and dropped without warning. A top-level `relationship_change` (the contract key is `experience.relationship_change`), `goal_updates`, `goal_event`, and `relationship_changes` all resolved successfully but changed nothing.
- **Expected:** Reject unknown top-level keys, or return a warning naming them, so a host can tell a misfiled channel from a filed one.

### 8. Out-of-range `tactile_contact` and invalid `thermal_contact` are silently dropped
- **What happens:** `experience.stimulus.tactile_contact: -5` and `thermal_contact` values of `8.5`, `150`, or `"warm"` were accepted. The tactile value was dropped by `stabilize_incomplete_stimulus`, and the thermal value was ignored by the maintenance stage. No warning reached the stored request or the receipt.
- **Also by design but easy to miss:** while a `senses.touch` trace is still active (a sustained touch lingers), `tactile_contact` is zeroed, so recorded touch has no effect.
- **Expected:** Reject invalid bodily values, or surface the warning in the resolve result.

### 9. A `reading` activity with an unknown or missing `data.book` is accepted but never serves a passage
- **What happens:** Starting `{"kind": "reading", "data": {"book": "no-such-book"}}`, or a reading activity with no `data.book`, resolved successfully. The activity became active, but later turns carried no `request.reading`, and nothing told the host why.
- **Expected:** Reject a reading start whose book cannot be resolved to a shelf id/title, or include a warning in the request.
