# Scripts — Windows & Unix

Cross-platform launchers for deploy, lint, validate, and Golem. Shared logic lives in Python; OS-specific wrappers only choose the right shell and Python binary.

## AI / agent rule (pick by OS)

| Host OS | Prefer | Alternate |
|:---|:---|:---|
| **Linux, macOS, BSD, WSL** | `python3 scripts/run.py <tool> …` | `scripts/unix/<tool>.sh …` |
| **Windows** | `python scripts/run.py <tool> …` | `scripts/windows/<tool>.ps1 …` (or `.cmd`) |

`scripts/run.py` **auto-detects** the OS and invokes the matching wrapper. Use it when unsure.

Override detection (tests only):

```bash
CM_FORCE_OS=windows python3 scripts/run.py deploy
CM_FORCE_OS=unix    python3 scripts/run.py lint Drafts/
```

## Tools

| Tool | Purpose | Example |
|:---|:---|:---|
| `build-card` | Interview and initialize a private character profile | `… build-card --characters-dir /srv/characters` |
| `deploy` | Push framework scaffolds to a sibling book folder | `… deploy MyNovel` |
| `lint` | Scan drafts for system leaks / banned fillers | `… lint Drafts/` |
| `validate` | Check a psychosomatic JSON snapshot against the schema | `… validate [state.json]` |
| `golem` | Run a deterministic Golem tick | `… golem --card card.yaml --stimulus '{}'` |
| `host-wiring` | Generate lock-safe host helpers for one initialized character | `… host-wiring --root /srv/host --character-id mira_vale --speaker-key Robert` |

## In-place updates

Finish the current wake and pause incoming and scheduled handlers during the update. For a Git-based installation tracking the release branch, run `git pull --ff-only` in that checkout. For a copied installation, run the following commands from a separate checkout or unpacked copy of the new release. Use the absolute path of the existing framework directory.

```bash
python3 scripts/run.py deploy --update /path/to/installed/Simulacra --check
python3 scripts/run.py deploy --update /path/to/installed/Simulacra
```

The preview lists the framework documents and runtime scripts that will be replaced, including local edits at those paths. **The update replaces the entire framework tree** — every shipped document under `Framework/`, all of `scripts/`, and the root specs — so check the preview for local edits you want to preserve. The updater leaves the entire `Characters/` tree, SQLite files, host configuration, and custom scripts in place. You can repeat it after an interruption. Before resuming wakes, run `python3 scripts/run.py validate` in the installed directory and restart any host process that keeps Python modules or framework instructions in memory.

Because a full-framework replacement also replaces the runtime API surface, check [CHANGELOG.md](../CHANGELOG.md) for breaking removals before resuming. The current release removed the `elapsed_minutes` stimulus field, the standalone `golem --history-file` flag, and `wake_character(..., compact=False)` — hosts using any of these must update their calls before the next wake.

To apply the revised risk/reward calculation to an existing character's past outcomes, run this once with that character's existing database path. The calculation uses the stored outcomes and refreshes expectations on any pending request.

```bash
python3 scripts/run.py golem loop --db /path/to/character.sqlite3 recalculate-expectations
```

## Layout

```
scripts/
  run.py                 # OS-aware dispatcher (preferred)
  validate_state.py      # State schema and range validator
  golem.py               # Golem runtime facade and tick orchestrator
  golem_loop.py          # Host loop facade (wake_character, provisioning, boundaries, CLI)
  host_wiring.py         # Generate lock-safe chat helpers and a free heartbeat
  golem_loop_modules/    # Internal modules behind golem_loop.py
    db.py                #   file locks, schema migration, path checks, archive compaction
    activities.py        #   duration-based activity lifecycle
    projection.py        #   compact host packet, repetition patterns, rendering guidance
    cache.py             #   resident character hydration, realm cache, runtime config, setup
    learning.py          #   learned observations and contextual expectations
    lifecycle.py         #   event queue, body_tick, appraisal, advance, resolve
  golem_paths.py         # Canonical paths (repo root, realm data, schema)
  golem_physiology.py    # Physiological constants and helpers (calibration,
                         #   baselines, half-lives, felt pleasure, distress recovery)
  golem_cards.py         # Card loading, defaults, migration, overlay log
  golem_memory.py        # Cue keys, memory recall/intent, conversation intent
  golem_logs.py          # Pressure commits, locked file/log writers
  golem_time.py          # Event-time parsing and coarse event clock
  golem_somatic.py       # Somatic zones, arousal sensations, cue selection
  golem_stages/          # The eight deterministic tick stages
    intake.py            #   1. stimulus intake and appraisal
    maintenance.py       #   2. physiology decay/recovery (halve-and-recover)
    autonomic.py         #   3. autonomic and somatic responses
    staging.py          #   4. tier & somatic lookup staging
    affect.py            #   5. affective impulse
    arbitration.py       #   6. subconscious bias arbitration
    adult.py             #   7. adult eligibility and dual-control arousal
    presentation.py      #   8. durable commit eligibility and presentation
  README.md              # this file
  unix/
    deploy.sh
    lint.sh
    validate.sh
  windows/
    deploy.ps1  deploy.cmd
    lint.ps1    lint.cmd
    validate.ps1 validate.cmd
```

Core implementations (cross-platform Python):

- `deploy_framework.py`
- `Framework/linter.py`
- `scripts/validate_state.py`
- `scripts/golem.py` (facade) + the `golem_*` modules listed above

## Golem module map

`golem.py` remains the single import surface: hosts and the CLI keep using
`scripts.golem` and `run_golem(state, stimulus, realm_data, history)` is
unchanged. Behind the facade, the runtime is split into leaf modules with no
cross-stage imports:

- Constants and pure physiology helpers live in `golem_physiology.py`;
  input parsing and card state in `golem_cards.py` / `golem_time.py` /
  `golem_memory.py` / `golem_logs.py`; somatic rendering tables in
  `golem_somatic.py`.
- Each tick stage is a function `stage_*(t)` in `golem_stages/`, receiving a
  namespace `t` with `state`, `stimulus`, `realm_data`, and `history`. The
  orchestrator in `golem.py` runs the stages in fixed order (intake,
  maintenance, autonomic, staging, affect, arbitration, adult, presentation)
  and then `finalize_tick` builds the snapshot, rules, and `next_history`.
- The stage order, snapshot format, pressure rules, and history contract are
  byte-identical to the previous single-file implementation; the split is a
  mechanical extraction verified against baseline fixtures.

Adding physiology behavior means editing `golem_physiology.py` (constants)
or the relevant `golem_stages/` stage; `golem.py` should only change when the
public surface or stage order changes.


## Resident runtime and database layout

A character is hydrated once per host process and stays resident between
wakes: the parsed card, overlaid durable state, and hydrated identity live in
a process-level cache keyed by the card and log file mtimes, character id,
slug, and pending goal changes. Editing a card or log rehydrates
automatically. The resident instance is shared and read-only; Golem ticks
never write into it. Hosts using `wake_character` get this for free; every
`prepare`/`resolve` CLI call in a long-lived host process reuses the same
instance after the first op.

Persisted layout per character database:

- `runtime` (row 1): small mutable configuration only (paths, history,
  idle timer, goals, relationships, expectations).
- `character_cache` (row 1): the hydrated character snapshot for
  cross-process reuse, rewritten only when the hydration changes.
- `events`, `observations`, `activities`, `request_archive`: the durable
  evidence ledger (unchanged).

Databases created before this layout kept the hydrate embedded in the
`runtime` row; the loop moves it to `character_cache` transparently on first
read and rewrites the `runtime` row once. No host action is required.

Databases run in WAL journal mode with `synchronous=NORMAL`: durable commits,
no rollback-journal fsync on the hot path, and unchanged multi-host file-lock
behavior. `wake_character` uses one connection per heartbeat with a committed
transaction per stage, so the event and body tick are durable before any host
inference work begins.

Reproducible runtime measurements: `benchmarks/bench_runtime.py`; results and
interpretation in [benchmarks/RESULTS.md](../benchmarks/RESULTS.md).

## Golem memory and conversation

For each tick, pass the existing `--log` for durable memory. Put it in persistent project storage. The optional stimulus fields can be used together:

```json
{
  "elapsed_ms": 0,
  "caller_or_target": "guest",
  "appraisal": {"interest": 85},
  "memory_cues": ["music"],
  "conversation": {"open_topic": "how the guest found their favorite music"}
}
```

Use `conversation.conflict` with `boundary`, `goal`, or `claim` for character-grounded pushback. Golem returns matching memories and any response suggestion as top-level `recalled_memories` and `conversation_intent` fields for the renderer.

To save a selected memory after approval without advancing the scene clock, run `python3 scripts/run.py golem --log character_log.yaml --remember approved-memory.json`. The memory file contains one object:

```json
{
  "id": "guest-music",
  "kind": "footnote",
  "summary": "The guest mentioned a taste for unusual rhythms.",
  "reason": "It gave her a way to connect with the guest.",
  "cues": ["music", "rhythm"]
}
```

Cue matching ignores case and surrounding whitespace. Repeating the same approved record is safe and reports `memory_saved: false`. Reusing an ID with different contents is an error. Memory is available on subsequent ticks. See [the cognitive pipeline](../Framework/CognitivePipeline.md#memory-pushback-and-curiosity) for renderer guidance.

For an always-on host, use the persistent loop below: it serializes ticks per character in SQLite and computes elapsed time from a timezone-aware `event_at` on each event, for example `"event_at": "2026-11-19T05:49:00Z"` in place of `elapsed_ms`. Golem computes elapsed time from the last successful tick, even across process restarts. The first timestamp establishes a baseline at zero elapsed. Earlier timestamps are rejected, and events with equal timestamps advance the sequence with zero elapsed. Once a timestamped history exists, subsequent events using it require `event_at`.

The host owns event scheduling, ordering events that share a timestamp, and deduplication. It can wait for an incoming turn or schedule an idle tick when a state change should be rendered before the next turn. Elapsed time is applied at the next event.

An always-on host can also schedule a private reflection for an unresolved turn. Keep the pending context in persistent host state and pass the reflection's current appraisal into a timestamped tick. For example, a character realizing that a young person's upbringing may leave them little room to choose can revisit their own responsibility and surface `unease` if that is how they appraise it. Use the full character pipeline to decide whether to let it go, carry it forward, or propose a memory. The host can render an internal beat with no outgoing message. See [delayed reflection](../Framework/CognitivePipeline.md#memory-pushback-and-curiosity).

### Always-on Golem loop

Simulacra or the VM's LLM host calls Golem in-process. Initialize one persistent database per character during provisioning. The host supplies its own decision function, which takes the pending request mapping and returns a decision mapping with the same event ID.

```python
from scripts.golem_loop import initialize_character, wake_character

# During provisioning, once per character
initialize_character(db_path, card_path, log=log_path, idle_seconds=3600)

# In the host's scheduled handler
wake_character(db_path, decide)

# In the host's incoming-message handler
wake_character(db_path, decide, event={
    "id": message_id, "kind": "incoming", "context": message_text,
})
```

On a Linux VM, schedule the **host's** heartbeat handler hourly. For example, a crontab entry for a host installed under `/srv/host` could be `0 * * * * /srv/host/.venv/bin/python /srv/host/heartbeat.py`. The handler imports the host's configured decision function and calls `wake_character` for its character databases. Use absolute paths and make the Simulacra checkout importable by the host interpreter. Incoming messages call the same function immediately. Each wake takes a per-database process lock, resumes a pending request, and drains due events up to `max_events` (default 64). A callback failure leaves the request pending for the next wake. Deduplicate host side effects by character and event ID and configure a timeout on the host's model call. Future plans run on the first wake after their due time.

**Recovering model output.** Return raw text from the host when possible so the loop can detect duplicate keys before a JSON library discards them. Both `wake_character` and CLI `resolve` accept a single fenced JSON object, balanced private `[THINK]` or `<think>` blocks, bare identifier keys, missing commas between named fields and trailing commas. Event input and settings retain their strict readers.

A single `decision`, `response` or `result` envelope can carry the decision. The loop recognizes `event_id`, `bodyCheck` and `dialogue` as aliases for `id`, `body_check` and `reply`. Top-level `does`, `feels` and `says` are **public** presentation fields. Keep private thoughts out of them. The loop can reassemble a flattened body check and convert the strings `"true"` and `"false"` for ate, slept, and peaked. Moving a misplaced food or sensory effect requires the corresponding explicit body report. Normal validation still applies. The parser never supplies a missing sensation or infers an activity from prose.

For hosts that support a correction call, use `wake_character(db_path, decide, regenerate=regenerate, max_retries=1)`. Implement `regenerate(request, correction)` to return one complete replacement decision using the same request and a short validation message. Keep both callbacks free of external actions. Deliver only the committed result. The host may allow zero to two corrections for packet or supported schema errors. Without a callback, or once attempts run out, the exception propagates and the pending turn can resume on the next wake. With the CLI, submit corrected JSON to `resolve` for that pending ID. A mismatched ID or a provider exception bypasses regeneration.

**Running several characters on one always-on AI.** Keep one model conversation thread per character and never mix two profiles' packets in one context. Process each profile's due events as a batch before switching profiles, so the shared KV cache stays warm behind that character's byte-stable `static_prefix` (use `wake_character(..., split_cache=True)` and confirm the `prefix_hash` only changes when the card or log changes). Each profile's database, relationship store, recall index, behavior timer, and drift telemetry are already isolated and keyed by `character_id`; events carrying a foreign `character_id` are rejected at enqueue, and a decision must name the pending `character_id`. To catch residual blending, list the other running instances on each card (`co_residents: [{id: "psyche_tech", name: "Psyche"}]`): a reply containing a co-resident's machine ID is rejected at resolve as `foreign_identity_leak`, and a co-resident's name surfacing in recent speech trips a soft `cross_talk_signal` in the voice-drift telemetry.

The existing developer tools also support manual inspection and running the loop from the repository root:

```bash
python3 scripts/run.py golem loop --db character.sqlite3 init --card character.yaml
python3 scripts/run.py golem loop --db character.sqlite3 run
```

`--log` is optional and legacy: add `--log character_log.yaml` only to import a legacy YAML log once into the database `durable_state` row; it is never read or written again. Use `--import-history old-history.json` to seed the database from a previous CLI session. For an untimestamped import, `--history-at` can supply the known last event time. Otherwise the clock starts at initialization. Keep the database in persistent VM storage. `--idle-seconds` sets the quiet interval at initialization and defaults to 900. `run --once` provides the same processing for a host with its own scheduler.

- **Queue an event.** Run `golem loop --db character.sqlite3 enqueue event.json`. An event contains a stable `id`, a `kind` of `incoming`, `world`, or `plan`, optional textual `context`, and optional Golem `stimulus`. For instance, `{"id":"chat-27","kind":"incoming","context":"The guest comes back from work."}`. Use a timezone-aware `at` for scheduled or explicitly timed events. Plans require it. Due events run in timestamp order, with insertion order breaking ties.
- **Wake the host.** The runner emits an event ID when a new decision is pending. On startup or reconnect the host can also read `golem loop --db character.sqlite3 pending`. The request contains the event, the current Golem tick, goals and motivations, and recent resolved episodes. An idle event supplies no topic or appraisal. The host uses the supplied identity anchor to choose an action, a response, or no action. An idle decision can stay private.
- **Return the decision.** Run `golem loop --db character.sqlite3 resolve decision.json`. Use the pending event's `id` and give the required signed `body_check` (`{"ate": bool, "slept": bool, "sensation": "none"|"felt", "peaked": bool}`, asserted every turn even when all negative), plus optional `action`, `outcome`, `experience`, and `plans`. `ate` must be true when food intake is recorded this turn; `slept` only on a turn with a sleeping activity; `sensation` is `"felt"` only alongside a bodily field in `experience.stimulus`; `peaked` is true only on a turn whose recorded body state shows a peak. A missing or contradictory assertion raises and leaves the event pending. Assertion rates per channel are tracked in `body_check_stats` (also in the `status` output), so a decider that asserts nothing through every scene is visible in the numbers. Put newly observed bodily or scene consequences in `experience.stimulus`; for example, `{"id":"meal","experience":{"stimulus":{"food_intake":30}}}` when the character eats. The loop applies this at the resolved event's timestamp and carries the updated state forward. Each plan includes its own stable `id`, timezone-aware `at`, and optional `context` and `stimulus`. The loop persists the decision and new plans together. A pending decision survives restarts and later events wait for it. Resolve with just the ID for no action. Repeating an identical enqueue or resolution is safe. The host should use that same event ID to deduplicate any tool use or outgoing message.
- **Inspect the experiment.** `status` shows carried state and the pending turn. `timeline --limit 100` shows completed and failed events, including actions initiated during quiet time. The host's recent context includes up to twelve such events. Use the approved-memory command to retain a selected observation beyond that context window.
- **Upgrade and shrink an existing database.** `migrate` applies schema, recall-index, and behavior-default migrations to an existing database eagerly and reports what it did (most of it also applies automatically on first read). This includes backfilling the behavior capability list on runtimes seeded before the default changed (empty `capabilities` with no contacts gets every non-contact activity; configs with contacts or a nonempty list are untouched). `compact-history --apply` losslessly archives completed event requests, and `compress-memories` gists stored memories older than the 14-day window whose strength is below 80 — the same ones recall already serves as key points — archiving the full text in `memory_archive` (zlib), so a large database keeps working inside the context window. Run `VACUUM` after a backup to reclaim file space.

If the character chooses to learn about a topic, the host can schedule a research plan and use its available tools when it comes due. Resolve with a `learning` object such as `{"topic":"piano technique","observation":"Practicing hands separately made this passage easier.","sources":[]}`. Include source references when available and record uncertainty in the observation. Future events can supply the same `topic` to recall matching observations outside the recent-event window. The host can also query them with `learned "piano technique"`.

When deciding whether to pursue a topic again, consider what the character gained, what it cost them, and how their body responds when they revisit it. Interest and unease can coexist. The host can appraise both through the existing Golem stimulus and use the resulting body state in the next decision. The loop records the evidence and decisions. The host interprets their significance, and lasting changes to the character log use the existing approval workflow.

### Character replies and willingness to help

The host can pass `{"conversation":{"willing_to_help":false}}` in a request's stimulus when the character would decline. Golem returns a `decline` intent even at low pressure. Supply this appraisal only for a request the character has considered. Willingness can arise from affection, obligation, generosity, or the mood of the moment.

Return the host-rendered dialogue in the decision's optional `reply` field. Omit it for silence. Before delivery, `wake_character` checks the reply against the active character's descriptive card fields. Eight consecutive matching words, ignoring case and punctuation, flag the source field and leave the event pending for a revised draft. Hosts can call `copied_card_field(card, reply)` during drafting to get the field name and revise just the spoken line. Publish the accepted `reply` from the resolved event. Keep internal actions, memories, and decision notes in their existing fields. For profile-like paraphrases, use the scene-level rendering check in the cognitive pipeline.

The loop validates the reply against the acute response, the card's voice rules, and the rendering contract. Simulacra can choose what to express or keep private when several feelings coexist. `character_consistency_violation(request, reply, card=...)` returns a rule id — or `None` — across the shared checks in `scripts/golem_voice.py`: `reactive_anti_concession` (no calm concession during an acute reactive response), `reactive_speech_overflow` (no polished multi-paragraph speeches in `reactive` or `freeze`), `off_page_matrix` (no framework, Golem telemetry, or `rules_index.yaml` psychological labels), `formatting_leak` (no `[bracketed tells]`, standalone `Beat.`, or markdown lists/headers/code in non-technical speech), `dialogue_banned_marker` (no banned dialogue markers or AI-assistant/therapy phrasing), `voice_forbidden_opener` / `voice_forbidden_phrase` / `voice_contractions` (card-authored deterministic bans), and `technical_dialect_bleed` (no clinical/systems/ops dialect on `plain`/`colloquial` cards, or clinical drift under stress, density-gated for borderline terms and excluding `voice.allowed_terms` and single user-introduced words). Prepared requests include `voice_contract` in `static_prefix` and per-turn `voice_guidance` (plus rolling `voice_drift` advisories for nominalization creep, register creep, question-ending ruts, crutch openers, tic saturation, and length drift) in `dynamic_turn`. A violating reply raises `ValueError`, leaves the event pending for a revised draft, and does not advance the clock; hosts can call `character_consistency_violation(request, reply)` during drafting, the same way as `copied_card_field`.

On incoming turns, put the speaker's words and observable action in `event.context`. Put a private scene association in the optional text field `event.host_notes`. For example, a visitor might say “I used to live near here,” while the host privately recalls that the character's brother left town. In `decide(request)`, use `request["reply_guidance"]` when drafting the response. It asks the host to decide what the character believes and how much they want this listener to know. The brother might come to mind every time the character sees this visitor, even if his name never comes up between them.

### Host boundary handling

Pass a trusted `actor_id` and `screen_abuse` callback for incoming turns. The host supplies the actor and message IDs from its transport. The callback receives the incoming event plus the runtime status and the most recent boundary communicated to that actor. It can also consult the host's conversation history. Use the character's stated limits and the context of the exchange. A quoted insult, a disagreement, or an ordinary refusal can all occur in a healthy interaction.

```python
result = wake_character(db_path, decide, event=incoming,
                        actor_id=authenticated_user_id, screen_abuse=assess_contact)
```

The host callback returns one of three decisions.

- `None` continues normal processing in an active simulation.
- `{"action":"set_boundary","reply":"Leave that subject alone."}` returns a boundary reply for the host to deliver and leaves the simulation active. Use the message ID to deduplicate delivery.
- `{"action":"end_session"}` records a confirmed incident and closes the character runtime. Queued and pending work is cancelled. The closure survives restarts. Later incoming messages can still be screened by the host. Use the same screening path for all incoming turns.

To enable deletion for a privately owned character, pass `owned_files=[card_path, log_path]` when calling `initialize_character`. Include its imported history and any individually owned transcript files that should be removed. Each registered file must be a direct sibling of the database in the character's private directory. Provision shared templates and multi-character packs separately. On a second distinct confirmed end-session incident from the same actor, the runtime removes the registered files and clears stored turns, plans, observations, and character state. It keeps a small deleted-status record so a later heartbeat respects the closure. A retry after interrupted file removal completes the pending deletion. Shared or unregistered files and external backups have their own retention policy.

### Evolving goals

Read `request["current_goals"]` before choosing an action. It merges authored goals, the database durable state's `goal_updates`, and the persistent runtime's latest amendments. Each goal defaults to active. The original card goals and log fields remain available individually. `goal_evidence` includes cumulative counts of pursued, passed, and prevented opportunities per goal and its latest observation. Event IDs link to the timeline for the decision and any bodily assessment. Awake background turns carry `goal_guidance` and compact packets include evidence for current goals. Use these turns to take a concrete step or schedule one when feasible. A character can work in private by returning `action` without `reply`.

A host decision can include `goal_events` keyed by stable goal ID. Each entry gives observable `evidence` plus a choice or changed fields. For example:

```json
{
  "id": "afternoon-17",
  "goal_events": {
    "play_concerts": {"choice": "passed", "evidence": "Turned down an available rehearsal slot."},
    "teach_music": {
      "objective": "Give a first lesson", "motivation": "share_music",
      "commitment": "tentative", "choice": "pursued",
      "evidence": "Invited a neighbor over and penciled in a lesson."
    }
  }
}
```

A new ID requires an `objective`. For existing goals send only the changed fields. Supported amendments are `objective`, `motivation`, `horizon`, `commitment` (short text), `progress`, and `status` (active, blocked, dormant, completed, or abandoned). Reuse the same ID to deepen, resume, or revise the same ambition. A distinct ambition can reference the same underlying motivation. A choice alone records behavior and leaves the goal's status intact.

Resolved changes take effect on the next wake and survive restarts in SQLite. When the pending batch is approved, call `scripts.golem_loop.commit_goal_updates(db_path)`. This merges changed fields into the database durable state's `goal_updates`. The timeline retains the supporting episodes.

### Evolving motivations and tracking scene time

Return `motivation_events` keyed by motivation ID when the character has a reason to revise a motivation. Each change requires `evidence` and can change `reason`, `strength` (0–100), or `status` (`active`, `dormant`, or `abandoned`). New motivations require a reason. The character's SQLite database retains the updates and the latest supporting evidence with its scene timestamp. A changing motivation can lead the character to revise any related goal through `goal_events` on the same turn or later.

Use the packet's `at` as the current scene timestamp. `scene_time.elapsed_seconds` measures time since the prior processed body tick, and `scene_time.seconds_since_someone_last_spoke` measures time since the most recent resolved incoming turn from any speaker. That second field is present once an incoming turn has resolved. On an incoming turn with a stable speaker ID, `scene_time.last_time_with_this_person` gives the scene timestamp, elapsed seconds, and topic when available for that same speaker. The previous event ID stays in the stored request; a ledger key isn't part of remembering someone. This works beyond the recent-memory window. Background work and conversations with other people leave that speaker’s contact time intact. Use the gap to decide how the character would resume, acknowledge the pause, or move on.

Gaps alone do not say what time of day it is: a batch of messages sent minutes apart can describe scenes spanning hours, and each one then reads as "now, and finally." Give the character a home timezone — `timezone: America/Los_Angeles` on the card, or a `timezone` in the runtime config to override it — and `scene_time` also carries the wall clock where she lives: `now_where_you_are`, `weekday`, `date`, `time`, `timezone`, and `part_of_day` (`morning`, `afternoon`, `evening`, or `night`). Reply guidance then states the depicted-time rule explicitly: a message or photo arriving now may depict an earlier moment, and is not the last scene unless the sender says so. An unknown timezone name raises instead of silently dropping the clock. Without a timezone, `scene_time` keeps its gap-only form.

### Hobbies between conversations

An idle turn can start a timed hobby using the existing activity contract. For example, a character can spend half an hour with a book already in their room.

```json
{"id":"IDLE_EVENT_ID","action":"Picks up the library book.","activity":{"op":"start","id":"book:IDLE_EVENT_ID","kind":"reading","state":"resting","duration_seconds":1800,"data":{"book":"the library novel","starting_point":"chapter 3"}}}
```

At the due event, complete, extend, or interrupt the session and record the stopping point in `outcome`. For an activity the character wants to assess, set `activity.data.topic` to a stable name for the action. Use different names for distinct actions on the same subject. Optionally write what the character expects to happen in `activity.data.expected_outcome` and optionally `activity.data.expectation` with `benefit` and `cost` values from 0 to 100. The due turn carries the starting action and the forecast. The timeline assessment pairs the planned action and expected outcome with the observed action, outcome, and the difference between the benefit and cost scores. Report actual benefit and cost in `experience` after the session to update the estimate. A later plan on the same topic sees the learned expectation. If a follow-up plan from an idle or planned turn omits its `context`, Golem carries the preceding outcome or action into that plan. A distinctive passage can be remembered with an existing `remember` decision. Keep routine leisure private by returning no `reply`.

### Revisit a memory during idle time

The first awake idle turn after a recent resolved scene can use that scene’s cues to surface a few older memories. The host can compare what the character thought then with what they learned and how they feel now. If their interpretation changes, use `remember` with a new ID and cite the original memory ID and new evidence in `reason`. Keep the source memory intact. Related changes to goals and motivations use the existing decision fields.

### Reporting a turn's bodily response

The host interprets the character's reaction to message text. Supply a known appraisal in `event.stimulus.appraisal` to include it in the snapshot used to render the turn. If the host forms its appraisal during `decide(request)`, the decision may return `{"id":"turn-18","appraisal":{"interest":70}}`. Golem applies it at the same scene time and returns `body_response.before` and `body_response.after` on the resolved event. The timeline also records these measurements. Use either this field or `experience.appraisal` for one outcome. Cards can specify `intimacy_boundaries` as a list of authored commitments or limits. The host receives them in `identity_anchor` while choosing the character’s response.

Appraisals decay by elapsed scene time. The default half-lives are 24 hours for interest and loss, 3 hours for anticipation, 1 hour for delight and relief, 30 minutes for attraction, frustration, unease and uncertainty, and 5 minutes for disgust. Corresponding host-reported feelings use those rates, with curiosity following interest and grief following loss. Other host-reported feelings and acute alarm use the short 10-second base. These are simulation defaults. Standing interests and relationship values can persist independently of a passing reaction.

For an intimate scene, the host supplies its depiction ceiling and complete roster of portrayed character IDs as event metadata, for example `{"depiction":"fade_to_black","scene_characters":["rowan","alex"]}`. Supported ceilings are `sfw`, `fade_to_black`, and `explicit`. Use stable private profile IDs or slugs in the active card pack. A solo scene lists the viewpoint character. The trusted scene setup supplies this metadata independently of dialogue. Use the effective `request.app_render` and its guide when present. If a participant cannot be verified, use ordinary expression. A previous scene’s guide applies only to its prepared turn.

Read general activation from `autonomic_state.arousal` and the separate adult response from `autonomic_state.sexual_arousal`. An attraction appraisal can raise the latter when the card specifies both `canon_adult: true` and an age of at least 18. Interest alone can raise general activation. The carried history retains fractional levels between integer snapshots. For a perceived cue, the host appraises attraction to this particular person or experience using the character's preferences, history, and scene context. For example, seeing someone may prompt interest alone, or the host could supply `{"interest":60,"attraction":35}` if this character feels drawn to them. Read `sexual_excitation` and `sexual_inhibition` in the same snapshot to see how the response arose. Excitatory and inhibitory inputs summate sub-additively rather than being max-gated: several moderate signals outweigh any single one, and combined signals saturate instead of stacking linearly. An attraction appraisal of 80 can therefore produce a different response in two scenes, with worry in one scene dampening the resulting arousal and residual sympathetic activation in the other (exertion, alarm, or excitement toward someone the character is drawn to) amplifying it. Direct tactile or genital stimulation (`sexual_pleasure`) also raises excitation on its own, at half the reported pleasure by default, unless the host supplies an explicit `sexual_arousal` reading for the same tick. After a cue ends, carried excitation has a default 12-minute half-life, adjusted by the character’s existing recovery scale. Set a positive `physiology_calibration.sexual_arousal_half_life_minutes` to tune it. Threat, physical pain, or disgust clip excitation proportionally (`shock_ceiling_multiplier`, default 1.5), so a moderate threat already dampens the response before an acute one cuts it outright. Ordinary unease can temporarily dampen the felt response. The compact host receives `lingering_arousal` when carryover dominates. The host can supply `event.medium` as `text` or `voice` to ground expression in what the listener can perceive. An adult's sustained sleep can also produce a transient autonomic response. The sleep approximation uses a 90-minute cycle with a rise from minute 55 to a peak of 24/100 at minute 75, scaled by the resting drive (`0.5 + drive/200`). Waking resets sleep duration and the residual excitation recovers. During post-orgasm recovery the excitation half-life shortens by up to `physiology_calibration.resolution_half_life_divisor` (default 4) at full recovery, easing back to normal as recovery completes; `excitation_transfer_gain` (default 0.35) and `tactile_excitation_gain` (default 0.5) tune the transfer and tactile contributions. These timings and weights are simulation defaults. The host interprets the bodily measurements and decides whether the character notices or acts. Relational attraction fields read the recorded bond baseline for the target.

### Experiential risk and reward

An event or scheduled plan can include a `topic` and a forecast such as `"expectation": {"benefit": 65, "cost": 30}`. In its decision the host can record an outcome and an `experience`:

```json
{"id":"practice-4","outcome":"Solved the passage but felt exposed playing it aloud.",
 "experience":{"topic":"playing for an audience","benefit":80,"cost":60,
               "appraisal":{"interest":75,"unease":65}}}
```

Use the same topic across encounters. Benefit and cost are independent integer ratings from 0 to 100. An idle turn can name a newly chosen topic in its decision. The request supplies the character's learned expectations for future choices. The host may combine an experience with a learning observation or a new plan in the same decision.

Choose a topic narrow enough that its prior encounters are relevant. A casual greeting and a difficult disclosure to the same person can teach different expectations. Score what changed for this character: a pleasant but inconsequential exchange may have small benefit, while a shift in trust or progress on a valued goal may warrant a larger one. Cost measures experienced burden on the same scale.

Golem applies the appraisal at the event's scene time. It records baseline and subsequent general arousal, interest, and stress in the event assessment. The host scores the realized benefit and cost on separate 0–100 scales, including felt effort or discomfort when it mattered to this character. A surprising or stressful experience can still have little lasting cost. Each prior estimate moves one quarter of the way toward its reported outcome. The body measurements remain available to interpret what happened. The first observation starts from the event forecast if supplied, otherwise directly from the evidence. These weights are simulation defaults. The timeline preserves the forecast, reported outcome scores, body measurements and resulting expectations for inspection. For an existing database, `python3 scripts/run.py golem loop --db character.sqlite3 recalculate-expectations` replays recorded outcomes into the current estimates and refreshes any pending request. Historical assessments remain available for comparison.

## Humans

**Unix:**

```bash
chmod +x scripts/unix/*.sh scripts/run.py   # once
python3 scripts/run.py lint path/to/Drafts
scripts/unix/deploy.sh BookOS
```

**Windows (PowerShell):**

```powershell
python scripts/run.py lint .\Drafts
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\windows\deploy.ps1 BookOS
```

**Windows (CMD):**

```bat
scripts\windows\lint.cmd Drafts
scripts\windows\deploy.cmd
```

### Character-chosen dialect

On any wake the character may include a free-text dialect preference in its decision, for example `"dialect": "When I'm home I use the Scots words I grew up with."` The loop stores it in that character's SQLite database and supplies the current value as `request["dialect"]` on subsequent wakes. Omit the field to keep it or send `null` to clear it. The character chooses their wording, rhythm, silence and gestures for each situation.


### Compact decision context

For a normal turn call `golem loop --db DB prepare --event -` with event JSON on stdin, or `prepare` alone for a scheduled wake. A pending result contains `request.emotions` with the already computed emotion intensities, plus the event, identity, current cues and decision context. Resolve the returned event ID with `resolve --receipt -` and the full decision JSON on stdin. The receipt contains the accepted reply when present. Add `--body-feedback` to include the private `body_response` when the decision produced one. This also returns the stored response on an identical resolve retry. Serialise host decisions per character and deduplicate delivery by event ID, including on retries. If another event comes first, finish it and retry the original event. Use the screened Python API for incoming messages on deletion-enabled runtimes.

Python callbacks always receive the compact view: the projection a host prompt needs. The SQLite record and diagnostic `pending` command retain the complete tick, including `request["tick"]` for inspection. [Muse host example](../Muse.AI/SKILL.md#prepare-and-resolve-one-turn)

The host receives `current_cues` from the live regional `somatic_map`. For example, `{"somatic_map":{"left_temple":{"pressure":85},"right_fingertip":{"tingling":95}}}` in the stimulus localizes both sensations across realms. A zero clears that sensation at that location for the turn. Character cue exclusions apply to either the sensation name or its full cue, such as `tingling (right fingertip)`. A quiet turn can have an empty cue list.

**Sensation and psychology are separate layers, and there's no expression layer.** Keep it that way.

- **Sensation** is what the body felt. The somatic map and `output_vector.feels` are authoritative, and nothing else in the packet may invent a feeling or contradict them.
- **Psychology** (`snapshot.psychology`, carried into the compact packet) is the Realm as a state and its pressures. The Wanderer's Guide is a state machine for the soul, so the packet gives the state, what it draws attention to, and the pulls it makes available — never an identity and never instructions. Looping lists every shape the loop can take as pulls only (`off_page_available_shape_pulls`, opposite ones included, because one impulse can't hold flooding and arm's-length management at once); catalog shape names deliberately don't reach the packet, because a person doesn't know the Gate she stands before or that she carries a Remnant, and nothing is chosen, inferred, ranked, stored, or edged to a next shape. Body, ledger, and the people who remember carry continuity. The family impulse and two drives a side carry the arbitration pressure, and the leading drive is the strongest pressure, not a chosen action. Relief comes split (`relief_in_the_loop` / `relief_on_passage`), since relief usually pays out inside the loop. `selection_remainder` carries the Wheel-level note that selecting a self leaves a remainder, with no contents named and no quantity tracked. Threshold Fear adds `waiting_note` on active turns only: some doors expire unannounced, which is a possibility and never a timer, and fear stays full price however often it's been faced. Quiet gets a real `dormant` mode — lens, `quiet_state` in quiet's own words, low pressure, available transitions, no impulse and no answering wound or gift — because quiet is a chosen moment rather than idle time, and it proves neither passage nor looping. Don't add an idle or solitude state. `agency_note` states the contract in the packet itself, labels included as off-page machinery, and `possible_signs` are possibilities to check. The catalog holds mechanisms while card, scene, and body set how sharp a moment is, so there are no intensity variants. The card is the person: wound, gift, defense posture, and authored inner text always win where they speak, and `outward` never gets copied into `conscious_rationalization`, since that would dictate what she shows. Rob's stricter reading of ruling 7 goes further in the projection: Realm, mode, and bias state don't reach the model packet as structure either, `decision_context` renames the block to what its contents actually are (`where_attention_goes_first`, `ways_this_pressure_can_come_out`, `this_quiet`, `also_stirred`), and card configuration arrives as substance rather than numbers — no `active_focus`, latent anchors as `other_routes_you_know`. Her own prose is never scrubbed. The snapshot keeps every internal name, because arbitration and telemetry genuinely arbitrate on them. The final sweep took the same rule across the whole packet, not just the psychology: defense and facade codes, the circuit and pressure band, arbitration status, hard-ban codes and tier labels, relational stance and momentum, voice mode and register codes, behavior disciplines, goal and memory statuses, event kind, and the telemetry filed beside residue all arrive as plain sentences about what she feels, does, or must respect, or they don't arrive at all when they're pure machinery. Hard obligations got longer rather than vaguer, because that's the one place where a plain sentence has to carry exactly what the code carried. What still looks like an identifier in the packet is the output contract — IDs, activity kind, need names, decision field names in guidance — plus measured numbers and plain English. `decision_context` is the single projection, `prompt_cache_split` builds from it, and raw operator surfaces like `golem loop pending` stay raw. [Where each identifier lives now](../Framework/LLM_SLM_CONTRACT.md#26-where-the-identifiers-went)
- **No Realm somatic cues ride in the packet.** They existed because originally the body wasn't mapped. Now the body map owns sensation, so a catalog tell beside a real body state would only repeat it, contradict it, or invent something nobody measured. Body and her own accumulated habits own expression, a mask fracture shows measured body cues or nothing, and a latent hit colors the snapshot as `psychology.latent_activated` and reaches the model only as `psychology.also_stirred`, without replacing the turn's own pressures. `realm_data.yaml` stays for Realm names and history; if a small model renders flat, render the actual body state more plainly instead of reviving a second fictional body.

Render from the plain strings, not from the Realm label, and never put Realm, Remnant, or shape labels in her mouth unless her own history gave them to her. A host that still passes `realm_data` won't break, but the tick ignores it on purpose; passing an empty psychology catalog turns that layer off explicitly, and passing nothing loads the framework catalog instead of leaving the tick with generic psychology. The body numbers don't move either way, and a test pins that byte for byte. Rob's eight rulings of 2026-12-21, with their reasoning, live in `Framework/Psychology/realm_psychology_notes.md`.

Structured touch maps to the supplied body region. Legacy `tactile_contact` registers as unlocalized skin contact. `thermal_contact` is a signed -100..100 delta that moves `body_temperature` off its neutral 50. Non-sexual pleasure includes `social_comfort`, `playful_stimulation`, and `visceral_comfort` alongside general `physical_pleasure`. Physical strain has its own channels, `musculoskeletal_soreness`, `ocular_fatigue`, and `headache`. They decay on a body clock and contribute physical load to stress.

The compact context economizes on tokens without losing decision information. Body fields at their resting value (`0`, `false`, `none`, an empty somatic map) are omitted: an absent field means the resting value, and `body.activity` always names the current activity. Golem pre-selects the single strongest body sensation as `body.pressing_body_cue`; the model only decides whether to voice it. `scene_time` ships only Golem's humanized duration readings — raw seconds and the time scale stay in the stored request. `relational_vectors.*.openness_is_estimate` marks whether intimacy is the body's estimate or an explicit score. A single-entry `competing_drives` list is omitted (the leading pull already names it). The constant guidance blocks (hunger, body feedback, voice discipline) live in `static_guidance`, which `prompt_cache_split` places in the cacheable prefix. In the compact projection of recent episodes, the current turn keeps full 320-character text caps while older entries are capped at 120 characters, because verbatim repetition is already flagged separately in `recent_reply_pattern` and `recent_action_pattern`. CLI `prepare` output is serialized with tight JSON separators, so a host forwarding the printed packet passes no padding whitespace to the model. The benchmark tracks the host-facing size as `compact_request_bytes_median`.

Retrying `wake_character` with the identical event can recover its stored reply after a delivery interruption. For an already accepted event the result includes `status: resolved` and `resolved: false`, indicating that the earlier decision is being returned. Use the stable event ID to check whether delivery is still due.

The pending decision request carries a compact projection of recent episodes (event ID, topic, short context, action, outcome, reply, and learned forecast/observation), rather than full historical body snapshots. Full event records and body assessments remain available through the SQLite timeline. The request includes learned expectations for the current topic and recently encountered topics only; the complete expectation map remains persisted in runtime state. The tick omits recalled memories and current goals already provided as top-level request fields.

Older episodes are searched across the profile's resolved history by indexed topic words. Each result gives one relevant key point. Relevance ranks ahead of intensity. Stored memories use an index of cues, summaries, and key points to find partial matches. A partial match returns a key point. Existing profiles build each index once when the runtime first needs it. The ledger and durable memory entries retain their full records.

This is a context-transport optimization, **not** deletion of memories, logs, or physiological history. Hosts should use the request's `identity_anchor` and relevant context rather than re-reading the full card on every turn; load additional character detail only when necessary. Always resolve the exact pending event ID. Existing pending requests created before an update are not rewritten automatically.

Incoming events still use chronological ordering. Priority scheduling needs a separate clock-safe change because processing a newer incoming event before an older due event can violate Golem's monotonic event-time rule.


### Relational, situational and contextual expectations

For a new event, the host can supply a small `expectation_context` mapping with `relationship`, `situation` and `context` keys. These describe the **current** relational state and circumstances, not permanent relationship labels. For example:

```json
{"id":"chat-42","kind":"incoming","topic":"teasing","expectation_context":{"relationship":{"target":"friend-7","trust":"strained"},"situation":"private conversation","context":{"tone":"serious"}}}
```

When resolving an outcome, the host may supply `experience.expectation_context` to record the context actually observed; otherwise the event's context is used. Each observed benefit/cost updates a bounded per-topic contextual evidence record. The older topic-only expectation remains a broad fallback for compatibility. The pending request surfaces `situational_expectations` for matching recent/current topics, without shipping the full evidence collection. Relationship cues must be refreshed by the host as relationships evolve; this patch does **not** invent automatic relationship growth/decay or infer trust from elapsed time.

Old records remain intact. No historical data is deleted or rewritten. Contextual matches are heuristic, not causal conclusions; a separate relationship-state subsystem should own how trust and attachment change over time.



### Character-card migration during release updates

Run `python3 scripts/run.py deploy --update /path/to/installation --check` to preview framework changes **and** missing character-card defaults. Run without `--check` to apply. Deployment migrates named YAML cards under `Characters/` using Golem's neutral defaults, retaining existing values, logs, and SQLite state. Modified cards receive timestamped `.predeploy-*.bak` backups. Repeated updates do not add fields again.

Normal `golem.load_character()` calls are read-only: incoming messages never rewrite character cards. For a VM with private profiles, pass `--characters-dir /path/to/profiles` to the same update or preview command. It also migrates each `<id>/character.yaml`. A legacy card receives `biological_sex: unspecified`, `somatic_baselines: {}`, and `arousal_regions: null` wherever the field is missing. An authored empty region list keeps its shared-sites-only meaning. Standalone cards elsewhere can be migrated with `golem.migrate_character_card(path, slug)`. Stop character wakes during deployment.


### Relationship evolution, event priority and historical request compression

Each character keeps one SQLite relationship record per known speaker in its own runtime database. Supply a stable `relationship_target` on the event or a named `stimulus.caller_or_target`. For a direct incoming message, `wake_character(..., actor_id=...)` uses the host's actor ID when neither scene field identifies a speaker. Anonymous turns have no shared stranger record.

The compact packet carries `relationship_state` with the person, `where_it_started`, `where_it_is_now`, and `what_you_know_about_this_bond`; the stored request keeps `target`, `initial`, `values`, `drift_per_day`, and `updated_at`. A matching `relationships[].other` on the card supplies the character’s description of that bond. The durable state’s `relational_baselines` (in the database; imported from a legacy YAML log on first init) supplies its initial values. An unknown speaker starts at zero standing. An interaction can generate interest while emotional safety and intimacy remain zero. Golem uses emotional safety and friction in its intimacy vector. Simulacra can weigh trust, familiarity, and those bodily cues when deciding whether to help, disclose something, or keep its distance.

For example, after person-7 keeps a difficult confidence, the host could resolve their incoming turn with this decision.

```json
{"id":"message-42","experience":{"relationship_change":{"delta":{"trust":3,"emotional_safety":2},"drift_per_day":{"emotional_safety":0.1}}}}
```

An omitted target uses the incoming speaker. An explicit target on a bound incoming turn must match that speaker. For an off-scene change on a world event, supply the target explicitly. Each delta starts from the current value, the authored baseline, or zero for a new dimension. Values stay between 0 and 100. Optional daily drift moves a dimension back toward its authored baseline, or zero when unspecified. Opening an older database migrates its existing relationship values, baselines, drift rates, and timestamps on first runtime access.

Within **identical due timestamps**, incoming messages now take precedence over background events. Older due events still execute first to maintain monotonic physiological time. This does not guarantee instant incoming replies when a previously due background event is already pending; hosts should limit background decision cost separately.

Preview historical request compaction:

```sh
python3 scripts/run.py golem loop --db /path/to/character.sqlite3 compact-history
```

After stopping the host and backing up the SQLite database, apply:

```sh
python3 scripts/run.py golem loop --db /path/to/character.sqlite3 compact-history --apply
```

This stores complete resolved/failed request JSON in the `request_archive` table as compressed zlib bytes, leaving the `at`, `assessment`, and `body_response` fields in the normal event rows for existing timeline and expectation replay. Pending and queued requests are not changed. Run SQLite `VACUUM` separately (with sufficient free disk space) to reclaim file size. Existing archived requests can be recovered by `zlib.decompress` of `request_archive.compressed`; this operation is reversible and does not delete event evidence.

### Modularizing Golem with Mistral

Give Mistral the Markdown assignment in a cloud workspace with the Simulacra checkout. It identifies the tick stages to extract and the tests that verify host compatibility and relationship isolation. [Mistral cloud assignment](../Framework/Prompts/mistral_modularize_golem.md)

Routine hunger, fatigue, and sleep debt remain in the numeric body state at every level. Golem starts surfacing their inferred narrative cues at 40/100.

### Physiology runs on the clock, not the event count

Every maintenance rate (hunger growth, fatigue, sleep-debt accrual and repayment) is defined per simulated hour and applied proportionally to the actual elapsed time between event timestamps; decay channels use per-minute half-lives over the same interval. Fractional levels are carried between integer snapshots, so a busy hour and a quiet hour with the same start state land on the same body: replaying the same simulated span at any event density converges within rounding.

A single tick integrates at most `max_elapsed_hours_per_tick` simulated hours (default 12), whatever the real gap, so offline time or a paused heartbeat cannot fast-forward her body. Sleep recovery is calibrated against her recorded ledger: an observed overnight sleep cleared debt 46 to 0.4 in 8 hours, i.e. `sleep_debt_sleep_recovery_per_hour: 5.7`. Existing state values are unitless snapshots; the per-hour rates convert one-to-one at the reference cadence of one tick per 5 minutes (the heartbeat interval), so behavior at idle cadence is unchanged and only scene-density distortion is removed.

### Need pressure, not compulsion

Needs keep score honestly, and past a threshold they are *felt*. When sleep debt exceeds 24, or hunger or fatigue exceeds 60, the need is pressing: the decision packet carries a `pressing_needs` list (need, level, what it feels like, and how pressing it is once her body is insisting) with salience escalating at the acute band (sleep owed 48, hunger/fatigue 80). `maintenance_needs.suggested_evaluation` stays in the stored request, since the pressing list already says a need is being felt now. This is pressure, never an action order.

While a need is pressing, an idle decision must either address it (a sleeping or resting activity, a meal activity, or `experience.stimulus.food_intake` for hunger) or carry an explicit `need_deferral` (`{"need": "sleep_debt", "reason": "..."}`), which is recorded in the runtime ledger under `need_deferrals`. She can always choose to stay up; she can no longer stay up by default, without the choice being made. Deferrals and overrides are decisions, never errors.

A need pressing for more than 6 hours raises an operator flag, readable in the `status` output as `operator_flags`. The flag is visible at the desk, never injected into the character's room.

### Graded cues and the body echo

Body states are not a single threshold. Pleasure and arousal cues are graded into bands — faint (1–19), present (20–39), strong (40+) — and `expression_guidance` gives each band its own language. A state at 8 is a background hum, not silence; the cue says what the body could add to the scene without demanding it.

The decision packet also carries a `body_echo`: the last few self-reported sensations from the character's own resolved decisions (what she felt, value, how strong, how long ago, newest first). Sourced only from her decision record; nothing host-authored enters it. A state can build across a scene instead of restarting at zero each turn — and a quiet decision adds nothing to it.

### Five-sense perception

The trusted host can supply `event.stimulus.senses` for a stimulus the character encounters. Simulacra can record a new observation under `experience.stimulus.senses` when its chosen action exposes the character to something. For example, an ordinary sound and a lingering taste can be recorded together.

```json
{"senses":{"hearing":{"intensity":45,"quality":"rumble","sustained":true},"taste":{"intensity":30,"quality":"bitter"}}}
```

| Sense | Optional qualities | Transient half-life |
| --- | --- | --- |
| Sight | `light`, `darkness`, `contrast`, `color`, `motion`, `pattern` | 2 seconds |
| Hearing | `tone`, `voice`, `rhythm`, `rumble`, `sharp`, `muffled` | 4 seconds |
| Smell | `floral`, `earthy`, `smoky`, `pungent`, `sweet`, `sour` | 18 seconds |
| Taste | `sweet`, `sour`, `salty`, `bitter`, `umami` | 35 seconds |
| Touch | `pressure`, `vibration`, `texture`, `warmth`, `cold`, `movement`, `gentle` | 8 seconds |

A touch observation can name a singular body `region`, such as `left_hand`, and set `contact` to `person`, `object`, or `unspecified`. When the region is omitted, Golem records skin contact. For example, `{"touch":{"intensity":6,"quality":"pressure","region":"left_hand","contact":"person"}}` registers pressure in that hand. If the event identifies a trusted person and the body registers low threat, gentle contact, warmth, or light pressure can also produce local settling and a small oxytocin pulse. Sustained contact can raise the oxytocin target. Simulacra still interprets the contact and decides what it means for the relationship.

An instantaneous observation fades on its own. A sustained observation stays in effect until it changes or the host reports intensity zero. Its noticeability eases toward a quarter of its original strength as the character adapts. Repeating an identical sustained observation preserves that adaptation. Sleep reduces or suppresses sensory noticeability. A card can set individual `sensory_sensitivity` gains from 0 to 200, where 100 is the default. These rates and gains model noticeability for simulation.

Noticeable perceptions appear in the existing `current_cues` and in private `golem_meta.senses` diagnostics. Fractional traces persist in `next_history.senses`. Use the existing exposure and pain inputs for physical strain, `somatic_map` for localized bodily reports, and pleasure and appraisal inputs for what the character felt about an experience. Simulacra determines the meaning and response.

Golem records `provenance` on new observations in private diagnostics and carried history. The source is `world_event` for a host stimulus, `character_report` for a resolved sensory report, or `standalone` for a direct tick. Golem adds `event_id` and the scene timestamp `at` when available. Carried and steady observations retain their original provenance. Older traces can lack provenance until a fresh observation is recorded. Flavor can carry separate origins under `provenance.taste` and `provenance.aroma`. [Provenance schema](../Framework/Schemas/sensory_provenance.json)

For food or drink, add an optional `aroma` inside the `taste` observation, using an intensity and a smell quality. For example, `{"taste":{"intensity":40,"quality":"bitter","aroma":{"intensity":80,"quality":"smoky"}}}` describes a mouth sample. Golem combines the two in a flavor cue and exposes the components in private `golem_meta.flavor`. Smell sensitivity affects the aroma contribution. Taste sensitivity affects the basic taste. The separate `smell` input tracks ambient odors. A new taste sample replaces the previous food aroma, which otherwise fades on the smell clock.

An observation or food aroma can carry up to three specific `cues`, each up to 48 characters. For example, `{"smell":{"intensity":55,"cues":["cinnamon","vanilla"]}}` can bring up a private memory before the character takes a bite. A broad quality such as `sweet` describes the sensation. Use cue names for recognizable details that can match established memories or prior episodes. A faint cue suppressed below detection and an identical steady stimulus do not trigger a new search. When Simulacra reports a newly noticed cue during resolution, the next prepared turn can use it once within five scene minutes.

A character can recall a tune in silence or picture a sunset, a familiar face, or a remembered posture in darkness. Simulacra can request a deliberate recall by returning `experience.stimulus.memory_cues`. The request persists until the next prepared turn, even across a long idle interval. Simulacra can picture or internally hear the details it recalls, with room for uncertainty, or choose to act on them by humming or sketching. Remembered images and sounds stay in private memory. Golem reports sight or hearing cues only for physical observations.

### Time since waking

A timestamped transition out of sleep saves `last_wake_at` and `last_wake_event_id` in the character’s history. The host can read both and `hours_since_wake` in `maintenance_needs`. The runtime calculates elapsed scene time from the recorded wake across midnight and restarts. The next actual wake resets the anchor. A scheduled sleep wakes the character when the due event resolves unless the host explicitly extends it. Existing histories get a wake anchor at their next recorded transition out of sleep. If an older runtime resolved a scheduled sleep event without closing the activity, the next background tick queues a recovery wake at the original due time or the latest processed scene timestamp, whichever is later.

### Dreams during sleep

The regular host heartbeat or scheduled activity event can carry one `dream_opportunity` per sleep bout after 20 simulated minutes. Golem tracks sleep for all characters. The stage uses the existing 90-minute cycle approximation, with REM sampled from minute 65 to the end of each cycle. These timings are simulation defaults. An idle scheduler status alone does not mean the character is asleep.

Simulacra composes the scene using the packet’s bodily state, current goals, and available character-local material. For example, the host can resolve a sleeping turn with this decision.

```json
{"id":"night-1","dream":{"scene":"I was waiting for a ferry. When it arrived, it was full of trees.","fragment":"Trees crowding the deck of a ferry.","cues":["ferry","trees"],"mood":{"wonder":28}}}
```

Use the pending event’s ID and any required `character_id`. The scene stays in the private decision ledger. Optional `fragment` and `cues` together create a cue-recallable memory of kind `dream` upon waking. Optional `mood` carries one emotion into the existing affect decay. Sending only `scene` models a forgotten dream. A host that omits `dream` can resolve the turn normally. If a sleep activity completes in the same decision as the dream, the next waking packet carries the recalled portion and its waking timestamp. Dream fields travel in the dynamic portion of split-cache packets.

### Recall over a character’s lifetime

The `recent` packet field covers the last two scene hours of conversation. Beyond that, cue matching uses the indexed episode history. At equal relevance and participant match, episodes from the last 14 scene days take priority and can include a brief resolved outcome. Older episodes remain searchable as key points. Ordinary turns surface up to four episodes.

Cue-matched memories rank by their strongest encoding signal, with newer scene timestamps breaking ties. Golem measures emotional intensity and physical sensation separately. Simulacra can mark a particular detail with `remember_by_choice: true` when the character consciously tries to hold onto it. That supplies a strength floor of 85/100. At 14 simulated days, ordinary memories surface as a key point. Memories with recall strength of at least 80/100 retain their full saved summary. These are simulation defaults. Character databases retain the original record, including the distinction between dreams and waking experiences. A decision may supply a short `remember.key_point` and an `emotional_intensity` or `physical_intensity` override for the particular detail. Without a key point, the runtime uses a bounded excerpt. Legacy memories use the source event’s scene time and recorded intensity when available. Undated authored memories remain undated.

Each character can keep timestamped notebook entries in their private database. A decision can write exact text with `{"notebook":{"write":"Meet at the east gate at six."}}` or search with `{"notebook":{"read":"east gate"}}`. A read returns up to five newest matches in `notebook_page` on the next prepared turn. Notebook entries survive restarts and stay outside ordinary cue recall.


## Build a starter character

Run `python3 scripts/run.py build-card --characters-dir /srv/characters`. The interview records the character’s identity, first goal and motivation, coping assumption, voice, and interests. The Ten Realms menu describes the choices in plain language. Leave optional answers blank to keep Golem’s neutral defaults. An age of at least 18 and explicit canon confirmation are required to enable adult eligibility.

The builder derives the profile ID from the name. Use `--character-id` for a different ID. The confirmation creates the card, a fresh log, and the SQLite runtime together. Use `--preview` to print the YAML without creating a profile. The same character ID can then be used with `golem loop --characters-dir … --character-id … prepare`.

For a deeper design interview, use the existing [character builder prompt](../Framework/Prompts/character_builder_prompt.md).


## Wire host helpers for one character

After a character is initialized, generate the lock-safe host bundle instead of writing shell glue by hand. The command is safe to repeat. `--dry-run` prints the plan and changes nothing. It never runs `init` or `bind-context`, and it never rewrites the card, log, identity, relationship baselines, or reading-shelf books and bookmarks.

```bash
python3 scripts/run.py host-wiring \
  --root /srv/host \
  --character-id mira_vale \
  --speaker-key Robert \
  --adult-partners Robert \
  --library-root /srv/host/library \
  --world-poll /srv/host/mira_vale-chat/world-poll.sh \
  --heartbeat-interval 300
```

The same keys can live in an infrastructure-only YAML file passed with `--wiring-file`. Allowed keys are `character_id`, `root`, `characters_dir`, `speaker_key`, `lock_file`, `library_root`, `adult_partners`, `world_poll`, `heartbeat_interval`, `context_file`, `simulacra_dir`, and `python`.

The command writes:

- `<root>/<id>-chat/common.sh` — paths, Python or venv resolution, and one `flock` around `golem_loop.py`. Override the host root with `SIM_ROOT` and the lock with `LOCK_FILE`.
- `state.sh`, `say.sh`, `resolve.sh`, `status.sh`, `queue.sh`, and `audit.sh`. `say.sh` accepts `--id`, `--medium text|voice`, `--senses`, `--depiction`, `--scene-characters`, `--note-host`, and optional `--world`. It validates those flags before it queues anything.
- `<root>/heartbeat-<id>/{start,stop,status,tick}.sh`. The tick prepares due work, uses `prepare --world` when the world-poll hook returns a valid inventory, and never resolves or calls a model. The default interval is 300 seconds.

`resolve.sh` keeps the real validation error and includes `body_feedback_warnings` on the receipt. `audit.sh` reports decision-channel utilization over recent resolved turns. See [character_wiring_checklist.yaml](../character_wiring_checklist.yaml).

## Bind a persistent host context

Create a distinct UUID for each character context and keep its manifest with that context store. The trusted host loader supplies the manifest file belonging to the context it actually opened. For Mira, a manifest looks like this.

```json
{"character_id":"mira_vale","context_guid":"2c353bbe-6e94-4db5-a566-efc544e4aab5"}
```

Use your own UUID. Finish any pending turn, then register the UUID once on that character’s profile.

```sh
python3 scripts/run.py golem loop --characters-dir ./profiles --character-id mira_vale bind-context 2c353bbe-6e94-4db5-a566-efc544e4aab5
python3 scripts/run.py golem loop --characters-dir ./profiles --character-id mira_vale --context-file /path/to/active-context.json prepare --event -
python3 scripts/run.py golem loop --characters-dir ./profiles --character-id mira_vale --context-file /path/to/active-context.json resolve --receipt -
```

Pass `--context-file` for subsequent access to a bound profile, including background jobs and receipt retries. With the Python host API, pass `context_file` to `wake_character`. Supply a callback returning the loader’s active manifest path if that path can change during generation. The runtime checks again after the decision callback and leaves the event pending if the context changed. An unbound profile retains its existing behavior.

The GUID is an identity check between the trusted loader and the database. Keep the desk and character retrieval and write paths isolated, and keep manifest selection under host control. The host still owns delivery routing and verification before sending a receipt to a room.

For host-only continuity and Daylight notes, use `context-notes` on a private bound profile. These records travel with the profile database. [Muse scoped memory charter](../Muse.AI/MEMORY.md)

### Check for due work before loading a model

Run `golem loop --characters-dir DIR --character-id ID wake-status` from a local scheduler. For a legacy database, use `--db PATH` and supply its character ID if it has one. The check reads the queue and timers without preparing a decision. A trusted bound-profile scheduler can check readiness before loading the context manifest. The normal prepare, resolve, and delivery commands apply their existing access checks.

A ready result returns `wake: true` and the reason. An idle result returns `wake: false` and the next deadline. A pending delivery sets `delivery_due` for the delivery worker independently of whether a model turn is due. Wake on new incoming events through the ordinary host input path.

When `maintenance_due` is true, run `maintenance` on the same route and check readiness again before waking the host. This lets Golem complete an accepted sleep timer locally while preserving earlier decisions and fresh dream opportunities.

### Run scheduled sleep maintenance

A trusted scheduler can close a plain sleep timer that the character has already started. Use `golem loop --characters-dir DIR --character-id ID maintenance` or `maintain_character(db, character_id=ID)`. This call uses the host's fixed profile route and accepts no event or decision payload. It does not need a context manifest or open a model turn. The result contains only a status. A wake is recorded in the body clock and activity history without appearing in the character's conversation timeline.

Use the regular manifest-bound heartbeat when the character needs to choose whether to go to bed, extend sleep, or make a dream decision. Prefer that heartbeat when it is available. Maintenance waits behind earlier due work or a pending turn, and leaves sleep with configured effects or assessments to the regular host path.
