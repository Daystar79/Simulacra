# Changelog

## Unreleased

### Added

- **Reusable character host wiring.** `python3 scripts/run.py host-wiring` generates a lock-safe `<id>-chat/` bundle (`common.sh`, `state.sh`, `say.sh`, `resolve.sh`, `status.sh`, `queue.sh`, `audit.sh`) and a free `heartbeat-<id>/` loop. Wiring covers character id, directories, speaker key, lock path, optional `library_root`, optional `adult_partners`, an optional world-poll hook, and heartbeat interval. It does not script personality, and it never re-runs `init` or `bind-context`.

- **Host reliability for external LLMs.** The compact packet now carries `packet_tiers` (`must_respect`, `situational`, `advisory`); Must-respect stays binding under context pressure. Stress or arousal from 40 up to the existing reactive bypass is constrained deliberation (`pressure_band: constrained`, packet regime `constrained_deliberative`, arbitration `constrained_deliberative`): concession stays blocked, mask strain rises faster, secondary drives stay visible at weight 0.35, and speech is shorter. `resolve` stores a decision residue in a new `decision_residue` table (created only if missing; no existing table is altered and no character database is re-initialized) and surfaces the relevant one on later turns without a host `remember`. An omitted or unusable `experience.stimulus` holds active body channels and returns `body_feedback_warnings` instead of clearing them; invalid `body_check` still rejects the turn. Drafting versus live-host strictness is [Framework/Drafting_vs_Live_Host.md](Framework/Drafting_vs_Live_Host.md).
- **Per-person voice lexicon (BUG-5).** Cards gain an optional `voice.lexicon` block: `register_remove` unbans whole registers for that person, `register_add` adds per-register bans, `signature_terms` are never flagged as drift, `comfort_terms` are native comfort phrasing exempt from the affect-congruence check, and `knowledge_domains` maps domains the character knows to their native vocabulary. Enforcement (`voice_consistency_violation`, `analyze_voice_drift`), the voice contract, and drift telemetry all use the per-person lexicon; global lists remain the default floor and thresholds stay global. Regression-tested in `tests/test_voice_enforcement.py` (`TestPerPersonLexicon`).

### Fixed

- **Autonomous behavior never produced visible actions.** `behavior.ensure_default` seeded `capabilities: []`, so on character-ID profiles the behavior timer fired but `behavior.context()` only offered internal/inactive choices — the loop "ran" while the character could never read, write, play, etc. The default capability list is now every simulated activity except `contact` (which still requires an authorized contact entry), and `migrate` / first runtime read backfills it on existing runtimes that still carry the old empty list (reported as `behavior_capabilities_backfilled`), so deployment handles it with no per-profile reconfiguration. Also verified end-to-end: a wake passing `character_id` seeds the timer, and an overdue `behavior_due_at` makes `advance()` prepare a `behavior_timer` turn with real available possibilities. Regression-tested in `tests/test_durable_state.py` and `tests/test_endogenous_behavior.py`.

### Added

- **Automatic database compaction every 48 hours.** Each `advance()` now calls `maybe_compact_database`: once per compaction interval (default 48h, host-tunable via `compaction_interval_hours` in the runtime config) it archives resolved/failed event requests into `request_archive` (zlib), slims the live `events.request` rows to the evidence keys recall needs, checkpoints the WAL (`wal_checkpoint(TRUNCATE)`), and records `last_compaction`/`last_compaction_at` in the runtime config. Scene-time driven, so it follows the event clock, not wall time between wakes. The manual `compact-history` command is unchanged. Regression-tested in `tests/test_durable_state.py`.

### Changed

- **Performance pass.** `_term_pattern`/`_opener_pattern` in `golem_voice.py` are now `lru_cache`d (eliminates ~1,000 regex compilations per wake), and the character-cache durable stamp reads `json_extract` fields instead of parsing the full `durable_state` blob on every hydration check. Profiled 25-wake loop: 0.166s → 0.097s. `benchmarks/bench_runtime.py` repaired for the current decision shape (mandatory `body_check`, `experience.stimulus`) and current numbers recorded in `benchmarks/RESULTS.md`.
- **Emitted contract additions.** `endocrine_state` in the snapshot schema now requires the seven regulatory hormone fields, `next_history` carries a `hormones` map, and the reply telemetry-bleed ban list covers the new hormone names (`adrenaline`, `dopamine`, …). Packet shape is otherwise unchanged.
- **Durable character state moved from the YAML log into the runtime database.** The card now holds only authored identity (voice, realms, calibration, seeds); everything mutable lives in SQLite. A new `durable_state` singleton row stores the evolved snapshot, skills, memories, relational baselines, and goal updates. `load_cached_character` hydrates from the database (the row is authoritative), memory mirrors and the `remember`/`commit_goal_updates` commands write it there, and the character cache key includes the durable revision so commits invalidate hydration. A legacy `*_log.yaml` passed via `--log` is imported into `durable_state` exactly once at init and never read or written again; the one-shot `golem` CLI keeps its `--log` flag for stateless manual ticks. Full suite: 216 tests OK (1 expected skip), including new `tests/test_durable_state.py` covering import-once, DB-wins-over-YAML, and durable writes.

### Removed

- Deleted dead documentation and assets: `Characters/Relationships.canvas` (orphaned Obsidian graph of a deleted draft cast), `Framework/source_changes.md` (stub with a broken link), `Framework/psyche_framework.md` (superseded stub), and `Muse.AI/rendering-regressions.md` (orphan). References were removed from `deploy_framework.py`, the drafting docs, and the test suite.
- Removed legacy compatibility surfaces: the `elapsed_minutes` stimulus field (use `elapsed_ms`, or omit it for zero elapsed), the standalone `golem --history-file` CLI flag (carried state belongs to the persistent loop), and the `compact=False` parameter of `wake_character` (callbacks always receive the compact decision context; the full saved request remains available via the `pending` command and SQLite). Database-internal migrations for older SQLite files are unchanged.

### Added

- **Seven regulatory hormones in the golem endocrine state.** `endocrine_state` now carries `adrenaline`, `dopamine`, `serotonin`, `oxytocin`, `vasopressin`, `endorphins`, and `melatonin` alongside the existing estradiol/testosterone/cortisol, each relaxing toward a load-driven target on a card-tunable half-life (carried fractionally in `next_history.hormones`). Behavioral gates: adrenaline forces the reactive bypass and autonomic surge at high levels; serotonin raises the reactive, mask-fracture, and impulse-override thresholds (low serotonin lowers the override bar); oxytocin calms stress above its resting level; dopamine lifts pursuit willingness; vasopressin amplifies defensive drive salience; endorphins raise effective physical pain tolerance; melatonin adds exhaustion load from sleep debt and time awake. Resting levels are the neutral points, so existing cards see no behavior change. Regression-tested in `tests/test_golem_physiology.py` (`TestHormoneRegulation`).

- **body_check instruction in the prepared packet.** The required `body_check` now ships with instruction, not enforcement alone: the body-feedback guidance (which rides in scene stance guidance and non-incoming goal guidance) states the required object, its three channels and value types, and that `resolve` rejects a decision without it; `SKILL.md` documents the same next to `experience.stimulus`. A regression test asserts the instruction appears in both the scene and the idle prepared request, so the guidance cannot silently drop out while the validator stays. A decider given only the prepared packet and `SKILL.md` can now produce a decision that resolves on the first attempt.

- **Clock-anchored physiology (body machinery fix 3).** Maintenance rates are per simulated hour, applied proportionally to the actual elapsed time between event timestamps, with fractional levels carried between integer snapshots: a busy hour and a quiet hour replayed from the same start state now land on the same body (regression-tested). A single tick integrates at most 12 simulated hours (`max_elapsed_hours_per_tick`, down from 24), so offline time cannot fast-forward the body. Sleep recovery is calibrated against her recorded ledger — the observed overnight sleep that cleared debt 46 to 0.4 in 8 hours — setting `sleep_debt_sleep_recovery_per_hour` to 5.7. Rates convert one-to-one at the reference cadence of one tick per 5 minutes, so idle-cadence behavior is preserved and only scene-density distortion changes.

- **Graded cues and a body echo (body machinery fix 4).** Pleasure and arousal cues in `expression_guidance` are graded into bands — faint (1–19), present (20–39), strong (40+) — each with its own language, so a state at 8 reads as a background hum rather than silence. The decision packet gains a `body_echo`: the last few self-reported sensations from the character's own resolved decisions (field, value, band, seconds ago, newest first, capped at three). Sourced only from her decision record; nothing host-authored enters it. A state can build across a scene instead of restarting at zero each turn. Projection only; no state changes.

- **Signed body assertion on every decision (body machinery fix 1).** The decision schema gains a required `body_check` object — `{"ate": false, "slept": false, "sensation": "none"}` — asserted by the decider every turn, even when all negative. `resolve` raises when it is absent, and cross-checks structured fields against structured records only: `ate: false` while food intake is recorded (completed meal activity or `experience.stimulus.food_intake`) raises; `slept: true` without a sleeping activity raises (extending the sleep-onset validator); `sensation: "felt"` without a bodily field in `experience.stimulus` raises. Assertion rates per channel are recorded in `body_check_stats` (runtime ledger and `status` output), making a decider that asserts nothing through every scene visible in the numbers. No prose judging anywhere; a scene that reads complete as prose can no longer beat the bookkeeping by silence.

- **Need pressure, not compulsion.** Maintenance needs now exert force instead of only keeping score. A need past a threshold (sleep debt > 24, hunger > 60, fatigue > 60) is *pressing*: the decision packet carries `pressing_needs` (need, level, band, cue) with salience escalating at the acute bands (48 / 80), and `maintenance_needs.suggested_evaluation` is wired to mean "a need is being felt now" instead of a flag that never fired. On idle turns with a pressing need, a decision must either address the need (sleeping/resting activity, meal activity or `experience.stimulus.food_intake`) or carry an explicit `need_deferral` with a reason; deferrals are recorded in the runtime ledger (`need_deferrals`) as decisions, never treated as errors. A need pressing for over 6 hours raises an `operator_flags` entry in the `status` output — visible at the desk, never injected into the character's room. Machinery still never starts, completes, or chooses an activity for the character.

- Added GUID-checked, per-profile continuity and Daylight records through `context-notes`. The shared Muse charter stays in the repository.

- Added optional host context GUID binding. Bound profiles check the active context manifest before preparation and resolution. The model packet and snapshot schema stay unchanged.
- Added two fictional test cards and an interactive `build-card` command for creating private profiles.


- Character-consistency guard on rendered replies. `wake_character` now rejects a `reply` that contradicts the pending tick's live psychosomatic snapshot — calm concession under acute pressure (`reactive_anti_concession`), an asserted emotion opposing the dominant feeling at ≥ 70 (`emotion_contradiction`), or leaked framework terminology (`off_page_matrix`). A violating reply raises `ValueError` and leaves the event pending for a revised draft without advancing the clock. Hosts can pre-check drafts with `golem_loop.character_consistency_violation(request, reply)`, mirroring `copied_card_field`.

### Changed

- Muse host instructions use explicit Simulacra checkout and character profile paths, with a separate context manifest and continuity notes per character.


- Failed turns leave the durable YAML log untouched. Accepted memory batches mirror after SQLite commits and can be retried after an interrupted write. Cue-free turns skip the stored-memory lookup.
- Golem selects somatic cues from measured or inferred body state and scene observations across the six anatomical zones. New locations include the temple, sternum, shoulder blade, knuckles, and fingertips. Realm focus continues to shape appraisal.

- Modularized `scripts/golem_loop.py` (2,073 → 595 lines) into a thin facade over six focused modules in `scripts/golem_loop_modules/` (`db`, `activities`, `projection`, `cache`, `learning`, `lifecycle`). Public imports, SQLite transactions, resident cache behavior, and `bench_runtime.py` metrics are unchanged; `deploy_framework.py` ships and updates `golem_loop_modules/`.
- Converted six structured framework specifications from Markdown to YAML (`Framework/modules.yaml`, `Framework/rules_index.yaml`, `Framework/degradation_protocol.yaml`, and `Framework/Mechanics/{voices,humanity,prose}.yaml`). `intimacy_render` now loads `Framework/modules.yaml` via `yaml.safe_load` instead of splitting Markdown pipe tables, and `Framework/linter.py` loads its psychological labels, banned dialogue markers, and filler watchlist directly from `Framework/rules_index.yaml`.
- Host-facing packets are substantially smaller with no loss of decision information. `wake_character` now delivers the compact decision context by default (`compact=True`); callbacks that need the full saved request pass `compact=False`. In the compact context, body fields at their resting value (`0`, `false`, `none`, empty `somatic_map`) are omitted, so absent means resting; `body.activity` always names the current activity. Older recent-episode entries are capped at 120 characters of context/reply text while the current turn keeps the full 320. CLI `prepare`/`resolve` output is serialized with tight JSON separators. Together this cuts the prepared-turn payload roughly 56–70% (benchmark median 5,499 bytes versus the 12,549-byte stored request; tracked as `compact_request_bytes_median`). The stored request in SQLite, the `pending` diagnostic command, and all snapshot/physiology semantics are unchanged.
- `scripts/golem.py` is now a thin facade over dedicated modules: physiology constants and helpers (`golem_physiology.py`), card loading and overlay (`golem_cards.py`), memory (`golem_memory.py`), log writers (`golem_logs.py`), time parsing (`golem_time.py`), somatic tables (`golem_somatic.py`), paths (`golem_paths.py`), and the eight tick stages (`golem_stages/`). The split is a mechanical, behavior-identical extraction: `run_golem(state, stimulus, realm_data, history)`, the stage order, snapshot format, rules, and `next_history` are unchanged, verified byte-identical against baseline tick fixtures and the runtime benchmark (`benchmarks/RESULTS.md`).
- `deploy_framework.py` ships and updates the new Golem modules alongside `golem.py`; `deploy --update` creates `golem_stages/` in existing installations.
- Characters are now resident between wakes: the hydrated character is memoized per host process (keyed by card/log mtimes, character id, slug, and pending goal changes) and shared read-only with Golem ticks, eliminating the per-tick deep copy and the per-reply card re-parse.
- The hydrated character snapshot moved from the `runtime` row into a `character_cache` table written only when hydration changes. The `runtime` row, rewritten on every event, no longer carries the full character state. Legacy databases migrate transparently on first read.
- `wake_character` uses one SQLite connection per heartbeat with per-stage committed transactions (event/tick, resolve) instead of one connection per stage; durability guarantees are unchanged.
- Character databases now use WAL journal mode with `synchronous=NORMAL`, removing the rollback-journal fsync from every commit. Multi-host file locking is unaffected.
- `ensure_activity_schema` runs its idempotent migration once per database per process instead of on every transaction.
- Adult dual-control inputs now summate sub-additively instead of being max-gated (`golem.combine_levels`): several moderate excitatory or inhibitory signals add up with saturation, and a single input keeps its exact value. Concurrent moderate stressors therefore inhibit more than the strongest single one, and combined cues excite more than the strongest single cue.
- Residual sympathetic activation now transfers into sexual excitation in appetitive contexts (excitation transfer, default gain `excitation_transfer_gain` 0.35, gated on an attraction appraisal). Threat remains purely inhibitory through the shock ceiling, and interest alone stays cognitive.
- Direct tactile/genital stimulation (`sexual_pleasure`) now raises excitation on its own (default gain `tactile_excitation_gain` 0.5) without requiring an interpersonal attraction appraisal. An explicit host-supplied `sexual_arousal` reading remains authoritative and is not inflated on top of the tactile estimate.
- During post-orgasm recovery, carried excitation now clears several times faster (`resolution_half_life_divisor`, default 4) instead of following the ordinary arousal half-life.
- Sleep-related excitation now scales with the resting drive (`0.5 + drive/200`) instead of a fixed amplitude, and post-coital fatigue now scales with the intensity of the peak instead of a flat +4.
- Cortisol now follows realistic timing (`cortisol_rise_half_life_minutes`, default 15; `cortisol_decay_half_life_minutes`, default 45) instead of hardcoded 8/20-minute half-lives: a stressor peaks tens of minutes in and the hormonal aftermath can outlast the scene.
- The excitation shock ceiling now clips proportionally (`shock_ceiling_multiplier`, default 1.5) instead of only biting above shock 67, so a moderate threat already suppresses the adult response before acute threat cuts it completely.
- Sleep debt now accrues at 2.5/hour awake (was 1.5) and exhaustion sets in at `exhaustion_onset_load` (default 45) instead of a fixed 60: a full day without sleep is now substantially exhausting, while a normal active day stays clear of it.

### Added

- Sleeping characters can dream on an ordinary host heartbeat or scheduled waking event. Waking can preserve a cue-linked dream fragment, a lingering emotion, both, or neither.

- Automatic on-demand episodic recall over resolved SQLite events older than the 2-hour `recent` window (`recall_past_episodes`), surfacing up to 4 matching past episodes (`kind: "episode"`) in `recalled_memories` without bloating unrelated turns.
- In-turn durable memory promotion via `decision["remember"]`, persisting cue-linked memories atomically to a SQLite `memories` table (migrated non-destructively) and mirroring them to `character_log.yaml` when configured.
- KV-cache-ready prompt partitioning via `prompt_cache_split()` (`wake_character(..., split_cache=True)` and CLI `prepare --split-cache`), returning `{prefix_hash, static_prefix, dynamic_turn}` so hosts can keep `static_prefix` byte-identical in a cached system prompt across turns.
- Relationships now persist by speaker in each character’s SQLite database. Existing relationship records migrate on first access. The host receives the active speaker’s values and authored card notes when choosing a response.
- Added a standalone Markdown assignment for modularizing Golem in Mistral’s cloud workspace. [Mistral cloud assignment](Framework/Prompts/mistral_modularize_golem.md)
- `benchmarks/bench_runtime.py`, a deterministic runtime benchmark (initialization, prepare, resolve, resident wake, request size, SQLite statement counts, memory), and `benchmarks/RESULTS.md` with measured before/after results. Resident wake processing ~37% faster, resolve ~88% faster, runtime row ~59% smaller on the benchmark character, request packet byte-identical.

### Tests
- `tests/test_runtime_cache.py`: resident-instance sharing, card-edit rehydration, tick-immutability of the shared state, legacy-row migration, runtime-row size bounds, WAL conversion, and cross-process hydrate reuse.

### Removed
- Retired the legacy `migrate` launcher tool and its stale `migrate_optimized.py` mapping; the one-shot framework optimization finished in 2026 and the entry points only printed a retirement notice.
- Removed the unused `apply_commit()` helper from `golem.py`; the CLI and loop call `update_log` directly.
- Deleted `OPTIMIZATION_SUMMARY.md`, the historical record of the 2026 optimization sprint. It referenced files deleted in that migration (`realm_index.md`, `Simulator/CharacterRuntime.md`, `Main_optimized.md`, `migrate_optimized.py`) and superseded policy, and the same history lives in this changelog. Also removed its exemption from the prose linter.
- Updated the deployer docstring: the repository ships the framework only; the simulator lives in downstream projects.

### Added

- Added per-character directories with private card and log copies, independent SQLite databases, and character-scoped decisions and receipts. Existing character databases can be imported with pending work intact. Relative Golem paths follow the calling host’s working directory.

- Muse can prepare one compact decision and receive the accepted reply directly on resolution. Golem calculates concurrent emotion intensities on the tick. Simulacra receives their values and chooses how to respond.

- Added `deploy --update INSTALL_DIR` for refreshing copied installations in place and `--check` to preview changed runtime files. Existing character state and host files stay in place.

### Fixed

- `Framework/linter.py --broadcast` now scans all auditable files in a directory (including files with zero standard findings) and `--only-critical` retains `Broadcast Constraint` findings alongside `System Leak`.
- `scripts/golem_somatic.py` (`select_somatic_cues`) now prefers fresh cues from the current stress tier before expanding to other tiers when the current tier's fresh cues are exhausted.
- `scripts/validate_state.py` now catches malformed JSON cleanly in single-file mode (returning exit code `1`) to match directory mode.
- Incoming message text now reaches memory recall, echo detection, and recent conversation context across supported transport fields. Older free-text memory entries can coexist with cue-linked records.
- Malformed expectation context can no longer stall later turns. Python retries recover the accepted reply by event ID, and Golem CLI results can be parsed directly as JSON.
- Character deletion clears activity records and archived requests. Opening an older deleted runtime also clears residual rows in those tables.

- Incoming host requests now carry guidance for deciding what a character believes and what they will disclose to the current listener. Hosts can pass a private memory cue separately from the visitor's words in `event.host_notes`.

- Topic expectations learn from reported outcomes. Interest and stress changes are recorded separately, preventing an intense reaction from inflating both scores.

- General activation now responds to sleep, rest, exertion and sensory load. Both activation fields persist their computed response and recover over scene time. Eligible adult snapshots expose separate sexual excitation and inhibition. A cue can produce different bodily responses under calm and stressful conditions, and sustained sleep can produce a response without an interpersonal cue. Hosts can return an appraisal on an ordinary decision and inspect the immediate bodily change.

### License · November 19, 2026

- Relicensed the project under the [PolyForm Shield License 1.0.0](https://polyformproject.org/licenses/shield/1.0.0) (`SPDX-License-Identifier: PolyForm-Shield-1.0.0`). It is free to use, including commercially, in your own projects. You just can't use it to build a product that competes with Simulacra. Questions or other uses: contact cian.didymos@gmail.com. This replaces the PolyForm Noncommercial 1.0.0 terms published earlier the same day.

### Persistent characters · November 19, 2026

- Added a Python host API for one persistent Golem runtime per character. Timestamped events advance bodily state across restarts. The SQLite loop handles incoming messages, scheduled plans, neutral idle wakes, and pending decisions.
- Added selective memory and topic-based learning. An approved memory can persist after a low-pressure turn. A host can record a discovery with its sources and retrieve it when the subject returns.
- Added conversational intents for curiosity, pushback, and declining help. General autonomic activation can accompany curiosity. The host's reply check flags eight consecutive words copied from descriptive character-card fields.
- Added contextual boundary handling. The host can state a limit or end contact. A privately owned character can opt into deletion of registered files and runtime data after two distinct confirmed end-session incidents from the same actor.
- Added independent estimates of expected benefit and cost for each topic. Event assessments preserve the forecast, reported outcome, and bodily response that shaped the next estimates.
- Added evolving goals. The host can record formation, revision, dormancy, resumption, completion, and abandonment, along with evidence of opportunities pursued, passed, or prevented. Changes survive restarts and approved amendments can be merged into the YAML log.
- Added regression tests for memory and rendering, event ordering, host retries and overlapping wakes, boundary handling, deletion recovery, and goal evolution.

### Framework and tooling · July–November 2026

- Renamed CognitiveMiddleware to Simulacra on November 12. The core project supplies character cognition, Python utilities, and drafting guidance. Interactive chat hosts and visual rendering moved downstream. The standalone simulator and image directories were removed from the core repository.
- Expanded the body-first pipeline with deliberative and reactive circuits, autonomic modes, involuntary responses, sensory tunneling, and arbitration bypass under acute pressure. Added the inner split, defensive postures, social mask strain, relational ambivalence, and friction between competing drives.
- Extended the somatic model with a full-body cascade, wound and gift responses, and the Generative Prism. Updated dialogue rules to preserve character agency under pressure and the linter to detect framework vocabulary leaking into prose.
- Documented how character cards, durable YAML logs, and live JSON snapshots fit together. Added the snapshot schema, example, validator, and framework tests. Version 2 of the log template introduced character IDs and relational baselines.
- Defined module hooks and the downstream integration contract. Core handles the interpretation of intimate stimuli. Staging guidance moved downstream, and the legacy adult-mode switches were removed.
- Updated deployment to include the pipeline, modules, schema, and project scope. Deployment preserves Unix executable permissions, excludes caches and private directories, and cleans up retired framework files. Added cross-platform validation wrappers, consolidated realm data into one YAML document, and retired the optimization migration scripts.

## 1.2.0 · July 23, 2026

- Added character voice profiles covering verbal defenses, conversational stance, and shifts in register.
- Added post-movement still-image cues to the then-separate simulator, streamlined its author testing workflow, and excluded its private test directory from Git.

## 1.1.0 · July 17, 2026

- Added full-body somatic responses to the drafting guide and introduced the historical runtime's adult-mode toggle.
- Added relationship maps, scene-design and world-building prompts, and guidance for handling missing or degraded character data.
- Established the division between the drafting framework and the roleplay simulator. Introduced MIT licensing for executable code, CC BY-SA 4.0 for framework materials, and separate terms for author-local character assets.

## 1.0.0 · July 15–16, 2026

- Separated cultural and occupational background from the character's active cognitive bias. Added transformation weights, selective recall, knowledge limits, and decay of repeated somatic tells.
- Added prose linting and cross-platform launchers, historical character import rules, temporal awareness checks, and visual identity verification.
- Converted character cards and realm profiles to YAML to reduce the context required to load them. [Optimization summary](OPTIMIZATION_SUMMARY.md)

## 0.9.0 · July 12–14, 2026

- Established the body-first framework and ten-realm somatic model. Consolidated drafting instructions in `Framework/Main.md` and output rules in `Framework/Rules_Index.md`.
- Renamed PsycheFramework to CognitiveMiddleware, separated the chat playground from the drafting workflow, and added rules for keeping engine terminology out of manuscripts.
