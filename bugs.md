# Simulacra bugs

Original list from Dec 2, 2026, reviewed against the current runtime.

## Open

- **Existing databases cannot receive a previously unset birthday (2026-12-29, BUG-15 remainder).** On `00cf431`, a throwaway copy of live `talia_comedy` had no `identity_seed_absent_fields` in its runtime config. Running `migrate` on the copy succeeded but did not add that field. After adding `birthday: '1995-12-29'`, `identity-update --actor operator --reason ...` exited 1 with "Seed identity fields (name, birthday) cannot be changed." `status` and `prepare` also failed with "Character card seed identity (name, birthday) has changed. This cannot be altered through any sanctioned path." `scripts/golem_loop_modules/cache.py` writes `identity_seed_absent_fields` only in `setup()` and in the legacy branch of `runtime_config()` where `identity_seed_hash` is missing (`cache.py:403-410, 457`), and `migrate` does not backfill it. In a diagnostic change on the throwaway copy only, adding `identity_seed_absent_fields: ["birthday"]` allowed the same `identity-update` to return `"authorized": true`. The live character was left unchanged. Fix: backfill `identity_seed_absent_fields` for existing databases, but only when the loaded card still matches the stored `identity_seed_hash`, or otherwise determine absent original seed fields safely during the audited update.
- **Filling an absent seed field skips identity-core verification before authorization (2026-12-29).** In `verify_identity_core()` (`scripts/golem_loop_modules/cache.py:233-239`), a seed difference that only fills a previously absent field causes an immediate `return`, before the identity-core hash is checked. Calling this function with a diagnostic config and a card that added a birthday and also changed `cultural_bias` raised no error. The core hash should still be verified before returning, so an unauthorized core change is not accepted while a birthday fill awaits authorization.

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
8. **`golem loop migrate` leaves authored recall index empty (2026-12-29).** Fixed: `migrate` now calls `recall.sync_authored()` and reports `recall_cards`, `memory_cues`, and `memory_terms` counts.
9. **`configure-behavior` resets the autonomous timer (2026-12-29).** Fixed: `behavior.configure` preserves `behavior_due_at` when the interval is unchanged and behavior was explicitly configured (not default-seeded).
10. **Idle turns say "Emotional safety is unestablished with this person" (2026-12-29).** Fixed: `expression_guidance` now takes a `has_speaker` flag; on idle turns (no speaker) the interlocutor safety/distance cues are omitted.
11. **A blocked reach-out resolves with no visible reason in the receipt (2026-12-29).** Fixed: `completed_event` now includes the full `behavior_resolution` object in the receipt.
12. **An existing character cannot receive a previously unset birthday (2026-12-29).** Fixed: seed-absent fields are tracked in `identity_seed_absent_fields`; filling in a previously-absent birthday is allowed via the audited `identity-update` path.
13. **`identity-update` CLI cannot authorize a changed profile card (2026-12-29).** Fixed: the `identity-update` command now loads the changed card directly, bypassing the old-hash verification via `skip_identity_verify`.
14. **`golem loop remember` does not index the memory it saves (2026-12-29).** Fixed: `remember` calls `recall.sync_authored()` after saving, and the `_memory_version` stamp now includes the durable revision.
15. **`food_intake` has no scale guidance for hosts (2026-12-29).** Fixed: the 1:1 rule and portion guidance (full meal ≈ current hunger, snack 10-25) are now in `BODY_FEEDBACK_GUIDANCE` and `LLM_SLM_CONTRACT.md`.
16. **Idle turn during active sleep demands need_deferral for sleep_debt (2026-12-29).** Fixed: an ongoing sleep/rest activity now counts as addressing `sleep_debt`/`fatigue` on idle turns, mirroring the ongoing-meal rule for hunger.
17. **Idle turn fires mid-conversation because enqueue does not push the idle clock back (2026-12-29).** Fixed: `enqueue` now sets `idle_at = now + idle_seconds` on any queued event, and an incoming message also demotes a *pending idle* event to queued (previously only pending `behavior_timer` events were demoted; idle events carry no `trigger` field, so the old clause missed them).
18. **Signed body assertion can contradict the recorded peak (2026-12-29).** Fixed: `body_check` gains a required `peaked` boolean channel; after the turn's body response is final, `resolve` rejects both ways when `peaked` contradicts the recorded peak (`body.orgasm`). Tracked in `body_check_stats.peaked`. Regression tests in `tests/test_body_check_bidirectional.py`.
19. **`tactile_contact` was zeroed while a `senses.touch` trace was active (2026-12-27).** Fixed: the maintenance stage now mirrors the sensed touch trace onto `tactile_contact` (perceived intensity, falling back to the trace level) instead of annihilating it, in both the Python runtime (`scripts/golem_stages/maintenance.py`) and the Rust port (`crates/simulacra-loop/src/stages/maintenance.rs`), so intimacy/willingness gating sees reported contact. `character_wiring_checklist.yaml` updated to match. Regression test in `tests/test_somatic_expansion.py`.# Simulacra Bugs & Host Integration Issues

## 2026-12-26

### 3. Host `say.sh` wrapper does not pass `depiction` / `scene_characters` metadata
- **Status:** Resolved in the generated host bundle. `python3 scripts/run.py host-wiring`
  writes `say.sh` with `--depiction` and `--scene-characters`. Verified adult humans
  still belong in runtime `adult_partners` (`--adult-partners` on the same command).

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

## Open: food_intake has no scale guidance for hosts (2026-12-29)
- `maintenance.py:71` sets `hunger_level = accumulated_hunger - food_intake`, so food_intake is subtracted point-for-point from hunger.
- Neither the decision packet nor LLM_SLM_CONTRACT.md tells the decider that. The only example (`scripts/README.md`) uses `food_intake: 30` for "a meal".
- Live result (talia_comedy, t0u/t1u): at hunger 100 the host recorded a full rib-eye and eggs as 45 + 15. She came out at hunger 41 and kept saying she was still hungry; Cian read it as eating not landing.
- Suggested fix: put the current hunger level and the 1:1 rule next to food_intake in the packet (e.g. "a full meal ≈ current hunger; a snack 10-25"), or let a meal specify `satiety: full|partial|snack` and have the engine compute it.

## Open: `golem loop remember` does not index the memory it saves (2026-12-29)
- `remember` (golem_loop.py ~433) writes the approved memory into `durable_state` only. It does not call `recall.sync_authored`, so the new memory is absent from `recall_cards` / `memory_cues` / `memory_terms` right after saving.
- The authored sync stamp (`state["_memory_version"]`, cache.py) is the `character_log.yaml` path plus its mtime. The durable revision is not part of it, so later turns also skip the re-sync and the remembered memory stays unrecallable until that YAML file's mtime changes.
- Seen while adding recovered family memories to talia_comedy: after `remember`, recall for "Kimber" did not return the new memory. Workaround used: `touch character_log.yaml` (content unchanged), then `recall.sync_authored` with the engine's own stamp, committed. Indexed count went 6 -> 13.
- Suggested fix: have `remember` call `recall.sync_authored`, and include the durable revision/updated_at in the authored stamp.

## 2026-12-29 — idle turn during active sleep demands need_deferral for sleep_debt
- Character: talia_comedy. Sleep activity `sleep:t33u` (state=sleeping, 14400s) started 12:23 PST; heartbeat raised `idle:2026-12-29T20:54:21` at 12:54 while `activity` was "sleeping" (minutes_asleep ~30).
- resolve rejected a plain sleeping idle decision: "Pressing need(s) sleep_debt on an idle turn require an addressing activity or an explicit need_deferral". She is already in the addressing activity; the gate should treat an in-progress sleep activity as addressing sleep_debt.
- Workaround: resolved with a need_deferral noting she was already asleep.

## Open: orgasm registered by the body is invisible to the host until after the reply (2026-12-29)
- talia_comedy t93u (18:02 PST): decision stimulus sexual_pleasure 85 / physical_pleasure 75 crossed the orgasm threshold during resolve; the next packet (idle 18:04) shows `orgasm_recovery` 64 and `orgasm_recovery_minutes_left` 4.6. But the host had already written `says` "I'm close. I'm so close. Please don't stop." because the packet it decided from (pre-resolve) had `orgasm: false`.
- Following turns then narrated "the peak drained off" (t94u) while her body was in refractory recovery; her body and her words diverged for ~5 minutes.
- Suggested fix: return the post-resolve autonomic outcome (orgasm, recovery) in the resolve receipt so the host can see it, or let the decision declare an orgasm outcome and have the engine accept/reject it against the threshold before the reply is finalized.

## Open: incoming turns do not push back the idle deadline (2026-12-29)
- talia_comedy: an idle event fired at 18:04 PST in the middle of an active explicit scene (incoming turns at 18:02 and 18:05). `behavior_due_at` was set at 17:04 + 3600s and incoming messages did not defer it, so the autonomous routine settled an idle turn between two of Cian's messages.
- Suggested fix: reset or defer `behavior_due_at` on each incoming event (e.g. now + interval), or suppress idle while the last incoming is within N minutes.
