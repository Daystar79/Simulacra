# Simulacra Runtime Skill

## Responsibility boundary

- Golem computes deterministic bodily state and action consequences.
- Simulacra interprets needs with the character card, goals, personality, commitments, and context, then chooses an action or postpones it.
- The host checks capabilities and real resources, executes selected actions, and persists decisions through the runtime.
- A need threshold requests cognitive evaluation; it never forces the character to eat, sleep, or stop working.

The `attraction` stimulus is a short-lived situational appraisal used for immediate response. It decays after the event. Enduring relationship attraction is the target-specific `relational_baselines` bond field and is not modified by elapsed time. The host/Simulacra layer updates it only after a qualifying interpreted relationship event.

Treat a recalled episode as a gist. Use what the character remembers and leave uncertain details open. Quote exact words only when the current scene establishes them.

## Supported execution modes

Run commands from any working directory; resolve paths from this installed directory (the directory containing this file). Keep each character's SQLite database in persistent host storage (it also holds the durable character state; a legacy YAML log is only imported once via `--log`).

### Native Python

When Python 3 and PyYAML are available, invoke the shared runtime directly:

```sh
python3 /absolute/path/to/Simulacra/scripts/run.py golem loop --db /persistent/character.sqlite3 init --card /persistent/card.yaml  # add --log /persistent/log.yaml once to import a legacy YAML log into the database
python3 /absolute/path/to/Simulacra/scripts/run.py golem loop --db /persistent/character.sqlite3 status
```

On Windows, use `python` or the installed Python launcher (`py -3`) in place of `python3`.

### CLI wrapper

The `scripts/run.py` entry point is a Python CLI wrapper. It locates platform wrappers and Python core files relative to its own installation path; it does not require the caller's current directory to be Simulacra. Unix shell and Windows PowerShell/CMD wrappers are convenience launchers around the shared Python implementation. They are not independent Golem runtimes.

Hosts that cannot invoke Python may call this CLI only if they can launch its interpreter/wrapper and capture JSON stdout. If no compatible interpreter or process-launch capability exists, the runtime cannot execute locally: report that capability failure. Do not ask an LLM to invent Golem snapshots or state transitions. An independently executable non-Python runtime is not currently provided.

The Golem and loop commands return JSON objects on stdout. Errors go to stderr and return a nonzero exit status. Use `golem --card ... --stimulus '<JSON>'` for a stateless diagnostic tick; use the persistent loop for character runtime state. The standalone tick does not provide idempotent multi-host scheduling. For a complete field-by-field reference of every output payload, at-rest omission rule, decision schema, retry error, and Small Language Model prompt template, see [Framework/LLM_SLM_CONTRACT.md](Framework/LLM_SLM_CONTRACT.md).

Give observable action, expressed emotion, and bodily tells separate marked opening lines. Put dialogue below them and preserve the accepted line breaks when delivering the reply. [Live reply formatting](Framework/formatting_rules.md#live-reply-formatting)

## Persistent host loop

For multiple characters on one VM, provision a private profile per character. Route every message and heartbeat from its configured character ID, use a separate model conversation per character, and return both the character ID and event ID on each profile decision. The shared checkout contains the code. Each profile directory contains the writable state. [Multi-character setup](README.md#multiple-characters-on-one-machine)

Initialize one database per character. On incoming turns and scheduled heartbeats, invoke `scripts.golem_loop.wake_character(db_path, decide, event=optional_event)` (or pass `split_cache=True` for KV-cached hosts to receive `{prefix_hash, static_prefix, dynamic_turn}`). `decide(request)` must run the Simulacra cognitive decision process and return the same event ID. The compact request carries computed `emotions`, current bodily cues, motivations, goals, recent events (active 2-hour window), `recalled_memories` (cue-matched durable memories and episodes, with more context for episodes within 14 scene days), and `maintenance_needs` (hunger, fatigue, sleep debt, activity, and an evaluation hint). Decisions may also include `remember` (`{"summary": "...", "cues": ["..."]}`) to promote a durable memory in-turn.

Maintenance handoff:

Before resolving each turn, check whether anything the character actually did or felt needs a structured body effect. Include it in the same decision, even on a silent background turn. Bodily inputs cover `physical_pleasure` plus the tagged comfort channels `social_comfort`, `playful_stimulation`, `visceral_comfort`, localized `somatic_map` observations, `tactile_contact`, signed `thermal_contact`, and the strain channels `musculoskeletal_soreness`, `ocular_fatigue`, `headache`. Leave the body inputs empty when the turn supplies no new bodily change. Include `body_check` — `{"ate": true|false, "slept": true|false, "sensation": "none"|"felt", "peaked": true|false}` — asserted from what actually happened to the character's body this turn, even when all negative. `ate` is true when food intake is recorded this turn; `slept` only on a turn with a sleeping activity; `sensation` is `"felt"` only alongside a bodily field in `experience.stimulus`; `peaked` is true only on a turn whose body state records a peak (`orgasm`) and is rejected when it contradicts that record. A completed scheduled meal or sleep without new bodily effects can omit it. Golem derives it from the recorded transition.

1. Treat the request's bodily numbers as needs and consequences, not a command. Decide whether to eat, drink if the host models hydration, rest, sleep, wake, continue work, or do something else.
   Low hunger is background state. Use current felt cues, recent meals, and the scene to judge whether food warrants attention.
   When repetition is detected, use the recent pattern and the character's own motives to decide whether to repeat the behavior. Choose the voice from the supplied identity anchor and dialect.
2. Check actual host-provided resources and constraints before representing an action as executable. Never claim food or water exists based on Golem state.
3. Record the meal in `action` or `outcome` and send its bodily effect in the same decision, for example `{"experience":{"stimulus":{"food_intake":30}}}`. Pass the complete decision to Golem before delivering its accepted reply. The prose records what happened. The structured effect reduces hunger by 30 points. For a timed meal, completing the activity applies any stored `activity.data.effects.food_intake`. Omit intake when a meal is only planned.
4. Represent a duration with the structured `decision.activity` operation. `start` stores its ID, kind, state, start time, duration, and optional completion effects in SQLite and schedules one due event. At the due event, return `complete`, `extend`, or `interrupt` for the same activity ID. Scheduled sleep completes by default when the decision omits `activity`. A later decision can `resume` an interrupted activity. Activity state transitions and Golem consequences commit together. [Activity examples](scripts/README.md#hobbies-between-conversations)
5. Use stable event IDs. The SQLite loop stores pending requests before host work, deduplicates identical enqueues/resolutions, and leaves interrupted host callbacks pending for restart retry. Do not replay effects outside the loop without deduplicating by event ID.

The host owns any scheduler/heartbeat. A plan only runs when `wake_character` or `golem loop run` is called at/after its due time. For a command-line host, `golem loop run --once` is suitable for a scheduler. Failed resource checks should be returned in the character decision context/outcome so Simulacra can reconsider.

### Autonomous Actions

For a host with tools, poll the environment when preparing a decision. Forward observations and tool results as they occur. Pass in the authorized inventory and execute the selected tool through the action claim and result contract. [Host world and Golem drives](Framework/Endogenous_Behavior.md#act-in-the-host-environment)

When `behavior_context.opportunities` is present, consider whether a grounded next step serves a want the character has. If they pursue a listed opportunity, carry its ID and any chosen forecast through the decision. [Wants, opportunities, and outcomes](Framework/Endogenous_Behavior.md#pursue-a-want-when-an-opportunity-arises)

Use the prepared turn's `goal_guidance`, available resources, and the character's priorities to choose how they spend their time. Leisure, rest, goal progress, and private reflection are all valid choices. Record private activity in `action` and `outcome`. Return `reply` only when the character has a reason to share something.

During daytime downtime, the body can remain awake or resting. If the character chooses to sleep or nap, start an `activity` in `sleeping` state with a duration. Resolve its due turn even when the prepared body still reads `sleeping`. Completion wakes the character at the event timestamp. To keep sleeping, return `extend`.

The same rule applies to a tuck-in on an incoming turn. If the character chooses to fall asleep during the scene, send the timed sleep activity and any rendered reply in one decision. Golem accepts the decision before the host delivers its reply. If the character stays awake, the tuck-in needs no sleep activity.

For a timed activity the character wants to assess, set `activity.data.topic` to a stable name for the action. Use `activity.data.expected_outcome` for what the character predicts will happen and `activity.data.expectation` for anticipated benefit and cost. On the due turn report what happened in `outcome` and supply actual benefit and cost in `experience` when the character can assess them. Schedule another plan when they have a reason to follow up. [Hobbies and follow-ups](scripts/README.md#hobbies-between-conversations)

When an autonomous turn surfaces `recalled_memories` while the character is awake, they can compare an earlier interpretation with recent evidence, current feelings, and priorities. Save a meaningful reinterpretation in `remember` with a fresh ID and cite the source memory ID and new evidence in `reason`. Keep the original account intact and keep dreams identified as dreams. Use `goal_events` or `motivation_events` if the reflection changes either. [Private memory recall](scripts/README.md#revisit-a-memory-during-idle-time)

## Time and calibration

Loop time is timezone-aware elapsed wall-clock time between persisted event timestamps; events earlier than the last processed tick are rejected, and equal timestamps advance with zero elapsed. Standalone ticks accept `elapsed_ms` (omit it for an immediate appraisal with zero elapsed time). Body rates use simulated hours, and one Golem tick applies at most 24 hours (`max_elapsed_hours_per_tick`) of hunger/fatigue/sleep-debt progression to bound restart gaps — while emotion and appraisal decay, pleasure, recovery countdowns, and sleep-cycle tracking use the full uncapped elapsed time, so long absences charge at most a day of physiological wear but fully fade lingering feelings. Defaults: hunger +4/hour awake and +2/hour asleep; fatigue +0.8/hour awake plus +0.04/hour per exertion point, recovery 2/hour resting and 5/hour sleeping; sleep debt +2.5/hour awake, +0.5/hour resting, and recovery 12/hour sleeping. Meals subtract the supplied 0–100 `food_intake` score. A wake stretch that pushes the fatigue load past `exhaustion_onset_load` (default 45) registers as exhaustion, so a full day without sleep already counts. Cards may override these defaults under `physiology_calibration`.

Time is advanced by the loop once per persisted event. Post-decision appraisal and consequences are applied at that same timestamp and do not advance the event clock again. Do not pass explicit elapsed time into a timestamped loop event.

## Rendering an intimate scene

The host sets the scene’s `depiction` ceiling and lists the portrayed character IDs in `scene_characters`. Use the effective `app_render` from the prepared turn. For eligible scenes it carries the guide and the permitted depiction. Ordinary scenes continue through the standard expression rules. Drafting hosts use the same card checks and the [adult expression guide](Framework/Mechanics/erotica.md).

## Reply consistency & voice enforcement

`wake_character` validates acute response, card voice, and the plain-speech contract: `character_consistency_violation(request, reply)` checks the pending tick's snapshot and card voice rules for `reactive_anti_concession`, `reactive_speech_overflow`, `off_page_matrix` (including Golem telemetry and `rules_index.yaml` psychological labels), `formatting_leak` (bracketed somatic tells, standalone `Beat.`, markdown headings/lists/code in speech), `dialogue_banned_marker` (therapy/AI-assistant phrasing and banned tags), `voice_forbidden_opener`, `voice_forbidden_phrase`, `voice_contractions`, and `technical_dialect_bleed` (density-gated clinical/systems/ops jargon on plain/colloquial cards or clinical drift under stress, excluding `voice.allowed_terms` and single user-echoed terms). Prepared turns carry the static `voice_contract` in `static_prefix` and per-turn `voice_guidance` (active verbal mode, target relational shift, register fence, somatic speech load, and rolling `voice_drift` advisories) in `dynamic_turn` (see [scripts/README.md](scripts/README.md#character-replies-and-willingness-to-help)). A rejected reply raises `ValueError` and the event stays pending for a revised draft — deduplicate redelivery by event ID as usual.

## Example host decision

```python
from scripts.golem_loop import wake_character

def decide(request):
    # Run the Simulacra cognitive pipeline here; resource availability must
    # come from the host environment, not from Golem.
    return {"id": request["event"]["id"]}

result = wake_character(db_path, decide)
```

This no-action callback demonstrates transport only. A host must supply the actual cognitive pipeline for autonomous behavior.
