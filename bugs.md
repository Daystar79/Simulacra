# Simulacra bugs

Original list from Dec 2, 2026, reviewed against the current runtime.

## Open

- **`golem loop migrate` leaves authored recall index empty.** Running `golem loop ... migrate` on an existing database creates `memory_terms` and builds `episode_terms`, but does not invoke `recall.sync_authored`, leaving `recall_cards`, `memory_cues`, and `memory_terms` at 0 until the first turn's `prepare` (or a manual `recall.sync_authored` call). `migrate` should also sync authored memories from `character_log.yaml` so recall is populated immediately after migration.

- **GitHub description and topics.** The repository integration returned HTTP 403 for both metadata updates. Proposed description is “A framework for persistent virtual characters with embodied cognition, memory, and autonomous behavior.” Proposed topics are `virtual-characters`, `embodied-cognition`, `character-simulation`, `python`, and `sqlite`.

- **`configure-behavior` resets the autonomous timer (2026-12-29).** `behavior.configure` always sets `behavior_due_at = now + interval_seconds`, even when only `contacts` change and the interval is unchanged. Adding the Rob contact to talia_comedy moved her next idle from 18:04 to 18:38 PST. Workaround used: restored the previous `behavior_due_at` from the pre-change backup under the character lock. Suggested fix: keep the existing deadline when the interval is unchanged.

- **Idle turns say "Emotional safety is unestablished with this person" (2026-12-29).** On talia_comedy idle packets (no speaker), `expression_guidance` includes "Emotional safety is unestablished with this person. Curiosity can support a conversation while private disclosures and intimacy wait for evidence of trust." projection.py ~331 appends this when the current interlocutor's bond is missing (`if not bond.get("emotional_safety")`), and an idle turn has no interlocutor. Meanwhile `behavior_context.relational_context.Rob` on the same packet shows emotional_safety 98. This is the idle-target gap: her own time is framed as if she were with a stranger. Suggested fix: skip the interlocutor safety cue when the event has no speaker, or use the contact's relational standing.

- **A blocked reach-out resolves with no visible reason in the receipt (2026-12-29).** On a throwaway copy, a second contact to Rob within the default `min_interval_seconds` (3600) was stored as `behavior_delivery.status = blocked`, but `resolve --receipt` returned only `{"status":"resolved"}` and `behavior-claim` returned `{"delivery": null}`. The host cannot tell a paced/blocked reach-out from one that was queued unless it reads the stored request. Suggested fix: include `behavior_resolution` (status, delivery_id) in the receipt.

- **An existing character cannot receive a previously unset birthday (2026-12-29).** `birthday` is an immutable seed field (`scripts/golem_loop_modules/cache.py`, `IDENTITY_SEED_FIELDS`). talia_comedy was created without a birthday; adding the one she chose, `birthday: '1995-12-29'`, on a throwaway copy made `status`, `prepare`, and `identity-update` fail with "Character card seed identity (name, birthday) has changed. This cannot be altered through any sanctioned path." Her live age was updated to 31, but her birthday could not be added. Suggested fix: allow an audited one-time operator authorization to fill in a birthday that was absent, or to apply a correction the character and operator approved.

- **`identity-update` CLI cannot authorize a changed profile card (2026-12-29).** For a profile, changing an evolvable identity field such as `cultural_bias` and then running `golem loop ... identity-update --actor operator --reason ...` fails because the command first loads runtime config and calls `load_cached_character`, both of which verify the old identity hash: "Character card identity core has changed outside the sanctioned path. Use the identity-update command to authorize legitimate identity evolution..." The working route is the internal `authorize_identity_update` function called with the raw runtime config, as in `tests/test_identity_immutability.py`. Suggested fix: let the `identity-update` command read the changed card, enforce immutable seed fields, and record the authorized core change.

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
