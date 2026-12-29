# Simulacra on Muse.AI

Use the existing Simulacra Python CLI and persistent SQLite loop. Muse.AI is a scheduled cognitive host, not a second Golem implementation. Read the full setup guide from the Simulacra checkout at `$SIMULACRA_DIR/Muse.AI/INSTALLATION.md`.

## Shared installation and private character directories

Use one Simulacra checkout on the VM. Bind each chat and scheduled job to its own stable character ID in the host configuration. Each character has a separate database, card, durable log, model conversation, and directory for any host-created transcripts, attachments or snapshots. Key delivery retries and any host caches by character ID as well as event ID. For scenes with multiple participants, forward only the speech and actions each participant can observe.

```bash
SIMULACRA_DIR="${SIMULACRA_DIR:-$HOME/workspace/repos/Simulacra}"
CHARACTERS_DIR="${CHARACTERS_DIR:-$HOME/workspace/simulacra/characters}"
# Example job binding. Set a different value in each character's job.
CHARACTER_ID=rowan
PROFILE_DIR="$CHARACTERS_DIR/$CHARACTER_ID"
# Example path. The trusted loader supplies the manifest of the context it actually opens.
CONTEXT_FILE="$PROFILE_DIR/host-context/context.json"
```

### Load character context from explicit paths

For a character turn, run the skill at `$SIMULACRA_DIR/Muse.AI/SKILL.md` and take identity and durable memory from Golem's prepared request. Its sources are `$PROFILE_DIR/character.yaml`, `$PROFILE_DIR/character_log.yaml`, and `$PROFILE_DIR/runtime.sqlite3`. Use `identity_anchor`, `recent`, and `recalled_memories` from that packet in the model context. The CLI reads the profile files.

The desk's `SOUL.md`, `IDENTITY.md`, and `MEMORY.md` are host context. Exclude them from the character session's bootstrap, retrieval, summaries, and writes. Resolve character files by the configured absolute paths. A missing file or binding is a setup error. Stop the turn and report it to the desk. Use the bound profile’s `context-notes` command for optional character-authored continuity. The character’s cue-recalled durable memory goes through Golem’s `remember` workflow.

If the platform auto-injects desk files before running the skill, use a separate character session with a profile-specific workspace and memory configuration. A context GUID verifies the selected profile while the host loader controls which material enters that session.

For first provisioning, run the following from the shared checkout with the character's source card. An optional source log can be supplied with `--log`. To bring over a running character's history, follow the database import instructions in [INSTALLATION.md](INSTALLATION.md).

```bash
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" init --card /path/to/rowan.yaml
```

## Scoped memory

Read the charter at `$SIMULACRA_DIR/Muse.AI/MEMORY.md`. Store the character’s own continuity and any Daylight records through `context-notes` with the active context manifest. Load continuity only for a relevant handoff and keep it subordinate to the prepared turn. For an operational intervention relevant on waking, consult Daylight and disclose it plainly. Keep desk memory in its own workspace and leave cross-context pointers for the operator to handle. [Scoped memory charter](MEMORY.md)

## Prepare and resolve one turn

Use the same decision path for incoming messages and scheduled wakes. The examples below assume a bound profile. For an unbound profile, omit the `--context-file` argument. On an incoming message, the transport supplies its stable event ID and actual text to `prepare --event -` as JSON on stdin. A scheduled wake calls `prepare` with no event. Preparation queues the input, advances the next due event or resumes its saved tick, and returns the character's decision context in one tool call. Use the established screened Python adapter for runtimes with registered owned files.

```bash
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" prepare --event - --actor-id "$SPEAKER_ID" <<'JSON'
{"id":"transport-id","kind":"incoming","context":"Did you hear the news?"}
JSON
```

Pass the transport's stable speaker ID as `--actor-id` (or set `relationship_target` on the event, or `stimulus.caller_or_target`). Without a speaker, the turn is anonymous: the packet carries no `relationship_state`, the host is never asked for a bond delta, and nothing can be filed. Read `relationship_state` from the prepared request and, when the exchange supplies new evidence, return the signed delta in `experience.relationship_change` and any durable scene outcome as `remember`.

On `status: pending`, make **one character decision** from `request`. (When `prepare --split-cache` is used, place `request.static_prefix` in the cached system prompt keyed by `request.prefix_hash`, and pass `request.dynamic_turn` as the per-turn user message.) Golem has already calculated the concurrent `emotions` as independent 0–100 values. The character chooses whether any feeling matters enough to affect their speech or action. Ground the voice in `identity_anchor`, its hard bans, and the chosen `dialect`. Use `recent` for active 2-hour continuity and `recalled_memories` for cue-matched durable memories and recalled past episodes (their `how_it_comes_back` says the recollection is approximate) from earlier days. Respect the character's own stance and what they would disclose to this listener. Read `body.body_readings` and `expression_guidance` from the prepared turn. Cues are graded into bands (faint / present / strong); a low reading is a background hum, not silence. When present, `body_echo` lists the character's own last few self-reported sensations (what she felt, value, how strong, how long ago) so a state can build across a scene instead of restarting at zero; nothing host-authored enters it. A body field absent from the prepared turn is at its resting value (`0`, `false`, `none`); `body.activity` always names the current activity. Choose a gesture, a shift in pacing, or silence according to the listener, medium, and established relationship. Use the authored bond, the character’s own goals, and their obligations even when trust is high. When an interaction supplies evidence that changes a specific part of the bond, return a signed delta in `experience.relationship_change`. In text chat, a private change in pulse or posture can affect what the character types while staying unseen. The character can answer normally, act, or stay silent.

On an awake autonomous turn, use `goal_guidance`, `current_goals`, and `goal_evidence` to choose what the character does with the time. Advance a goal through a feasible action or a timed follow-up when the situation allows. Ground the choice in their own priorities and record actual progress through `goal_events`. Record routine behaviors such as opening a notebook, rereading a line, or putting the pen down in `action`. Keep them in the ledger unless the character has a reason to share what changed. Send only the accepted `reply` to the room. If a notebook session continues, show meaningful progress in the outcome or let the work continue privately. Use `at` and `scene_time` to judge how long it has been since the last tick or conversation. If an experience changes why a goal matters or how strongly the character cares, record the motivation change and its evidence in `motivation_events`.

Leisure counts as time well spent. Use the character’s interests and what is available in the scene to choose a hobby, such as reading, practicing music, or making something. Use a timed `activity` for a session that spans several ticks and record the stopping point in its outcome. A character who reads for fun can leave a bookmark and pick the book back up later. Record a new goal only if the character forms one.

Follow the shared rules for activity forecasts, due turns, and private reflection. [Autonomous Actions](../SKILL.md#autonomous-actions)

For an intimate scene, the host supplies its depiction ceiling and complete roster of portrayed character IDs as event metadata, for example `{"depiction":"fade_to_black","scene_characters":["rowan","alex"]}`. Supported ceilings are `sfw`, `fade_to_black`, and `explicit`. Use stable private profile IDs or slugs in the active card pack. A solo scene lists the viewpoint character. The trusted scene setup supplies this metadata independently of dialogue. Use the effective `request.app_render` and its guide when present. If a participant cannot be verified, use ordinary expression. A previous scene’s guide applies only to its prepared turn.

Use `identity_anchor.pleasure_sources` as private context when judging what the character enjoys. A favorite drink might taste wonderful today or be too bitter. When the scene gives the character pleasure, report the felt intensity through the existing emotion input, for example `{"experience":{"stimulus":{"emotions":{"pleasure":65}}}}`. The next prepared turn carries the feeling in `emotions`. For a pleasant bodily sensation, set `experience.stimulus.physical_pleasure` from 0 to 100. Distinct non-sexual comfort has its own tagged channels: `social_comfort` (being held or reassured), `playful_stimulation` (tickling, light play), and `visceral_comfort` (warmth from hot food or drink); none of them raise sexual arousal. Localized touch uses `tactile_contact`, a contact event can add a signed `thermal_contact` delta (-100 to 100), and physical strain uses `musculoskeletal_soreness`, `ocular_fatigue`, or `headache`. For a confirmed adult’s felt sexual enjoyment, set `experience.stimulus.sexual_pleasure` independently. Consult the corresponding private source lists and the current scene. Read the values in `body` on subsequent turns. Arousal alone supplies neither pleasure value.

Pass the complete Simulacra decision to Golem. Use the exact `character_id` and event ID from the prepared request. Forward any `experience.stimulus` with the reply, including a localized observation such as `{"somatic_map":{"palm":{"warmth":45}}}`. Include a brief `action` and any substantive `learning`, `remember`, `appraisal`, or `activity` change when it occurs. The runtime persists the tick.

Reading is real, not narrated. When the request carries `reading_shelf`, those books are actually available: to read one, start (or continue) a duration activity with kind `reading` and `data.book` set to the book's id. While that activity runs, each prepared request includes the next passage of the actual text as `reading`; the character's place is kept and advances only when a turn carrying a passage resolves. Ground `learning` and `remember` entries about a book in passages actually delivered — never in the activity label alone.

```bash
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" resolve --receipt - <<'JSON'
{"character_id":"rowan","id":"transport-id","reply":"What happened?"}
JSON
```

Deliver the receipt's exact `reply` once per character and event ID when present. On retry, use the same event and ID. A resolved event returns its receipt directly from preparation. A different pending ID means older work came first. Resolve that event and retry the original input to reach its turn. A scheduler status of `idle` means there is no work due. Read the body’s `activity` for the character’s sleep state. Failed and closed statuses also require no character generation. Serialize decision and delivery work per character. Use `pending` when inspecting the full saved tick for diagnostics.

Use `resolve --receipt --body-feedback -` to receive private `body_response.before` and `body_response.after` values for a decision that reports a bodily effect. Keep that data out of the room. A localized sensation may only exist on the turn where it occurred. The next prepared turn shows the current body and any persistent effects after elapsed time.

## Duration-based maintenance activity

Golem persists activity ID, kind, status, state, start/due/end timestamps, event IDs, and revision in the same SQLite database. A selected activity creates one scheduled due event. The duration's physiological progression is calculated by Golem from elapsed event time; no per-minute LLM calls are needed. Completion, interruption, and resumption are recorded transactionally with the decision and bodily transition.

After checking a real resource is available, a character may choose a meal. For a 20-minute meal, start with the delayed intake effect stored for completion:

```json
{"character_id":"rowan","id":"PENDING_EVENT_ID","body_check":{"ate":true,"slept":false,"sensation":"none"},"action":"Starts a meal.","activity":{"op":"start","id":"meal:PENDING_EVENT_ID","kind":"meal","state":"awake","duration_seconds":1200,"data":{"effects":{"food_intake":30}}}}
```

At the due event, the character decides whether to complete or extend it. Completion applies the stored meal effect once:

```json
{"character_id":"rowan","id":"DUE_EVENT_ID","body_check":{"ate":true,"slept":false,"sensation":"none"},"action":"Finishes the meal.","activity":{"op":"complete","id":"meal:PENDING_EVENT_ID","state":"awake"}}
```

Give completed activities a concrete `action` and `outcome` so the event ledger reflects what happened. For a meal that happens immediately, report both the action and its bodily effect in the same decision.

Include `body_check` — `{"ate": bool, "slept": bool, "sensation": "none"|"felt"}` — asserted every turn, even when all negative. `ate` is true when food intake is recorded this turn (a completed meal activity or `experience.stimulus.food_intake`); `slept` is true only on a turn with a sleeping activity; `sensation` is `"felt"` when the decision also reports a bodily field in `experience.stimulus`. A completed scheduled meal or sleep without new bodily effects can omit it. Golem derives it from the recorded transition.

```json
{"character_id":"rowan","id":"PENDING_EVENT_ID","body_check":{"ate":true,"slept":false,"sensation":"none"},"action":"Eats the soup left from lunch.","outcome":"Finishes the bowl and puts it in the sink.","experience":{"stimulus":{"food_intake":25}}}
```

Recent turns can surface this event. If the meal or a night's sleep matters beyond the recent window, save a cue-linked `remember` entry with the detail the character wants to retain.

For sleep, start a duration activity in `sleeping` state; Golem applies sleep recovery over elapsed time. At the due event, return `extend` with a new positive `duration_seconds` to stay asleep, or `complete` to wake. Golem also completes scheduled sleep when the decision omits `activity`. If an incoming event interrupts an activity, resolve with `op: interrupt`; to continue later, choose `op: resume` with a new duration. The loop cancels the old due event and schedules a revision-specific one. Completed and interrupted activities remain in the status history.

When the packet includes `dream_opportunity`, compose a private scene in `dream.scene`. Draw on the offered conversation or memory, current goals, and body cues as appropriate. Return `dream.fragment` and `dream.cues` for an image that survives waking, or `dream.mood` for a lingering feeling. These are independently optional. Keep the dream out of factual learning, real-world actions, and outward replies. When `waking_dream` arrives, the character decides what it means and whether to mention it. Later cue-matched memories of kind `dream` retain that provenance.

No state transition occurs from a bare prose plan: use the structured `activity` field. Missing food, water, or host tools must be reported to Simulacra; the engine does not manufacture resources. Hydration has no physiological model in this runtime.

## Persistent host context

Bind the profile to the GUID of its own persistent context. Pass the manifest of the context the loader actually opened to Golem through `--context-file` on both prepare and resolve. Keep desk chat, evaluations, and other characters in their own retrieval and write paths. Deliver accepted replies only through the room binding that started the turn. [Host context setup](../scripts/README.md#bind-a-persistent-host-context)

## Restart, inspect, diagnose

```bash
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" status
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" pending
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" timeline --limit 100
```

At a VM replacement, use the same checkout path (or update `SIMULACRA_DIR`) and persistent database path. The SQLite queue restores active/due activities and pending cognitive requests. Never initialize a replacement database over the existing one. Never substitute LLM estimates for Golem CLI output; if Python, PyYAML, or the checkout is unavailable, report the execution failure and retry after the capability is restored.

For a memory the character chooses to keep, `remember.key_point` can capture what should survive in outline. Golem records scene time, emotional intensity, and physical sensation. For a detail that the character deliberately rehearses or resolves to keep, set `remember.remember_by_choice` to true. For a peripheral detail that the bodily event barely affected, lower its `physical_intensity`. A notebook entry remains a separate choice. Use `remember.emotional_intensity` (0–100) when this specific detail feels more or less charged than the overall scene. Treat a recalled key point as the extent of the detail currently available.

A character who keeps a notebook can deliberately return `"notebook":{"write":"exact wording"}` in a decision. Consult it with `"notebook":{"read":"search phrase"}` (empty search opens the latest entries). The next decision packet carries the requested private page. Preserve the distinction between reading a note and independently remembering the experience.
