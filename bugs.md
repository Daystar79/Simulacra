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
