# Maintenance — Cleanup Record & Human-Likeness Tuning

**Audience:** maintainers and downstream hosts.
**Scope:** (1) a record of dead paths and legacy surfaces removed from the repository, and (2) how to calibrate the runtime toward more human-like behavior and physiology without forking the engine.

## Preventing regressions

When a fix changes a shared runtime path, verify the other features that use it before merging. Test the transition between features as well as each feature on its own. For example, changes to idle activities must cover awake downtime, scheduled sleep, and the return to awake idle after waking. Use the normal host entry points and run the full regression suite before merging.

---

## 1. Cleanup record (applied)

The runtime is lean: every file under `scripts/` is imported and shipped by `deploy_framework.py`, and the full test suite passes. The dead weight that was found and removed:

### 1.1 Deleted files

| Path | What it was | Why removed |
|:---|:---|:---|
| `Characters/Relationships.canvas` | Obsidian node graph of a six-character draft cast (`reed`, `helen`, `cass`, `lior`, `nora`, `wren`) whose Markdown cards were deleted in `53d3961` | Orphan: zero references; the cast no longer exists. Relationship modeling lives on as data — card `relationships[]`, log `relational_baselines`, snapshot `relational_vectors`, per-speaker SQLite records |
| `Framework/source_changes.md` | Stub linking to a nonexistent `OPTIMIZATION_SUMMARY.md` | Broken link; release history lives in `CHANGELOG.md` |
| `Framework/psyche_framework.md` | Self-labeled "SUPERSEDED" stub | Redundant with `CognitivePipeline.md` |
| `Muse.AI/rendering-regressions.md` | Orphan regression notes | Zero references |

All references were removed from `deploy_framework.py`, `Framework/Main.md`, `Framework/degradation_protocol.yaml`, `Framework/Design_QA_Protocol.md`, `Framework/Drafting_Prompt.md`, `Framework/formatting_rules.md`, `Framework/Prompts/improvement_pass_prompt.md`, and the test suite.

### 1.2 Removed legacy surfaces (breaking for old hosts)

| Surface | Replacement |
|:---|:---|
| `elapsed_minutes` stimulus field | `elapsed_ms` only; omit it for an immediate appraisal (zero elapsed). The timestamped loop (`event_at`) is unchanged |
| `golem --history-file` CLI flag | Stateless standalone ticks; carried state belongs to the persistent loop's SQLite history |
| `wake_character(..., compact=False)` | The compact decision context is now the only callback view; the full saved request (including `request["tick"]`) remains available via the `pending` command and SQLite |

### 1.3 Design decision: prose style is person-set, not defaulted

The prose/style layer is **not force-defaulted**. Per `Framework/Mechanics/prose.yaml` (PRS-02/03/05), a session starts at Style = `llm`, Lock = `UNLOCKED`; the writer sets the style explicitly via the movement brief or `/style <id>`, which locks immediately (auto-lock after the first movement if still unlocked). `Framework/Main.md` previously said "default `LOCKED` to project style" — aligned to the prose protocol. Rationale: psychology and voice are switchless and per-character (card + dialect), while narrative prose style is an authoring choice of the person running the session; switching characters never changes the active style (PRS-01).

### 1.4 Deliberately retained data migrations

These are not user-facing surfaces; they protect existing databases on upgrade and stay:

- Legacy embedded character cache in the `runtime` row → moved to `character_cache` on first read (`golem_loop_modules/cache.py`).
- Legacy sleep events that resolved without closing the activity → requeued once (`golem_loop_modules/activities.py`).
- Legacy topic-only expectation estimates and legacy event payload fields (`golem_loop_modules/learning.py`, `golem_loop_modules/db.py`).

---

## 2. Balancing toward human-like behavior and physiology

Simulacra's defaults already encode several deliberate departures from "video-game NPC" behavior. Tune toward (or away from) human realism through the mechanisms below — all are card- or host-level, none require editing the engine.

### 2.1 The realism defaults already in place

- **Body before mind.** Autonomic and somatic stages run before cognition in every tick; bodily state shapes urgency but never commands action (`SKILL.md` responsibility boundary).
- **Dual-circuit cognition.** Below stress/arousal 40 the character deliberates openly. From 40 up to the bypass, deliberation continues under constraint (`constrained_deliberative`: concession blocked, faster mask strain, secondary goals down-weighted, shorter speech). At stress ≥ 70, arousal ≥ 75, or an autonomic surge, the reactive circuit bypasses deliberation, collapses the social mask, and discharges raw impulse — concession is impossible in reactive mode (`CognitivePipeline.md` §6, §9).
- **Anti-sycophancy floor.** From stress/arousal ≥ 40, characters never concede to pure logic; proud or controlling characters execute defensive reflexes instead (`CognitivePipeline.md` §9).
- **Sub-additive adult-response summation.** Several moderate excitatory or inhibitory signals outweigh any single one, with saturation — matching how real concurrent stressors compound (`CHANGELOG.md`, `golem.combine_levels`).
- **Realistic stress timing.** Cortisol rises with a ~15-minute half-life and clears over ~45 minutes, so a crisis outlasts its scene; moderate threat proportionally suppresses arousal before acute threat cuts it outright (`shock_ceiling_multiplier`, default 1.5).
- **Realistic fatigue.** Sleep debt accrues at 2.5/hour awake; exhaustion onset is a fatigue *load* (`exhaustion_onset_load`, default 45), so a full day without sleep registers as exhausting while a normal day does not.
- **Concurrent, decaying emotions.** Emotions carry independent 0–100 intensities with per-emotion half-lives (interest/loss 24 h; anticipation 3 h; delight/relief 1 h; attraction/frustration/unease/uncertainty 30 min; disgust 5 min) rather than a single mood dial (`SKILL.md`).

### 2.2 Card-level tuning: `physiology_calibration`

Every rate below is overridable per character in the card's `physiology_calibration` block. Unknown keys are rejected, so the surface is safe to hand to authors. Defaults (`scripts/golem_physiology.py`):

| Key | Default | Human-balancing effect |
|:---|:---:|:---|
| `hunger_awake_per_hour` / `hunger_sleeping_per_hour` | 4.0 / 2.0 | Faster rates → more frequent hunger-driven choices |
| `fatigue_awake_per_hour` / `fatigue_exertion_per_hour` | 0.8 / 0.04 | Raise exertion cost for a character who tires quickly under effort |
| `fatigue_resting_recovery_per_hour` / `fatigue_sleep_recovery_per_hour` | 2.0 / 5.0 | Lower recovery → longer-lasting exhaustion |
| `sleep_debt_awake_per_hour` / `sleep_debt_resting_per_hour` / `sleep_debt_sleep_recovery_per_hour` | 2.5 / 0.5 / 12.0 | Controls how quickly sleep pressure builds and clears |
| `max_elapsed_hours_per_tick` | 24.0 | Upper bound on restart-gap progression |
| `exhaustion_onset_load` | 45.0 | Lower → character hits exhaustion sooner (more fragile) |
| `cortisol_rise_half_life_minutes` / `cortisol_decay_half_life_minutes` | 15 / 45 | Slower decay → stress lingers across scenes |
| `shock_ceiling_multiplier` | 1.5 | Higher → threat suppresses adult response earlier and harder |
| `sexual_arousal_half_life_minutes` | 12.0 | Longer → lingering arousal spans more turns |
| `excitation_transfer_gain` | 0.35 | How much residual excitement transfers into arousal in appetitive contexts |
| `tactile_excitation_gain` | 0.5 | Contribution of direct stimulation independent of attraction appraisal |
| `orgasm_threshold` | 85 | Peak threshold on the 0–100 pleasure scale |
| `orgasm_recovery_minutes` | 10.0 | Base refractory interval (scaled by testosterone/estradiol balance) |
| `resolution_half_life_divisor` | 4.0 | How much faster excitation clears during post-peak recovery |

Card-level identity fields also shape physiology: `biological_sex` selects reference estradiol/testosterone/vocal baselines (female 65/30/62, male 35/70/38, intersex/unspecified 50/50/50), and `somatic_baselines` overrides individual axes 0–100. `arousal_regions` selects additional adult response sites. See `CognitivePipeline.md` §1.

### 2.3 Behavioral tuning at the host / Simulacra layer

- **Salience arbitration** — `Salience = Internal Intensity × Context Multiplier × Character Baseline Weight`; `internal_friction` (0–100) between competing drives drives hesitation and mixed signals. Vary card baseline weights to make a character more single-minded or more conflicted.
- **Mask strain and fracture** — `mask_strain` 0–100 with `mask_fracture` leaking a physical tell under pressure; raise the pressure sensitivity by emphasizing defense postures in the card.
- **Multi-zone somatic cascades** — every state shift engages 2+ of zones Z1–Z6; `somatic_map` localizes sensations at named sites (left/right preserved). Feed scene observations as localized stimuli for sharper, more embodied beats.
- **Dreams and recall** — sleep produces `dream_opportunity` after 20 simulated minutes (REM from minute 65 of each 90-minute cycle); cue-matched memories rank by encoding strength, with `remember_by_choice: true` giving a strength floor of 85/100 and ≥80/100 memories retaining full summaries at 14 days.
- **Goal and relationship evolution** — goals transition via `goal_events` (pursued/passed/prevented evidence); relationships persist per speaker with host-supplied deltas and optional daily drift toward authored baselines. Neither grows automatically from elapsed time — the host supplies the qualifying events, which is what keeps the change earned rather than clock-driven.

### 2.4 Practical recipes

| Goal | Where to adjust |
|:---|:---|
| More volatile, reactive character | Lower the card's stress tolerance implicitly via higher baseline `bias_strength`/defense posture emphasis; rely on the ≥70 reactive threshold — do not hardcode mood switches |
| Slower-burn anxiety | Raise `cortisol_decay_half_life_minutes` (e.g. 90) so stress outlasts scenes |
| More physically grounded prose | Use `humanity.yaml` invariants (2+ zones per tell, body before interpretation) and localized `somatic_map` stimuli |
| More consequential memory | Encourage `remember_by_choice` and key-point memories for consequential beats; keep chatter transient |
| More fatigued, human pacing | Raise `sleep_debt_awake_per_hour` and lower `exhaustion_onset_load` for a character who needs real rest |

**Rule of thumb:** humans in this architecture are produced by *continuous state math plus earned, event-driven change* — not by switches. Tune rates, thresholds, and baselines; never add a mode that turns humanity on or off (`PROJECT_SCOPE.md` §6).

---

*See [PROJECT_SCOPE.md](PROJECT_SCOPE.md) for the product boundary, [SKILL.md](SKILL.md) for runtime calibration reference, and [CHANGELOG.md](CHANGELOG.md) for release history.*
