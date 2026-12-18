# Muse.AI installation and scheduled execution

This configures Muse.AI as a host for the existing Simulacra/Golem runtime. It does not add another runtime, keep a Python daemon alive, or require a remote service.

## 1. Persistent locations

Muse's audited persistent workspace is `~/workspace`. Use this default checkout unless the repository is installed elsewhere:

```bash
export SIMULACRA_DIR="${SIMULACRA_DIR:-$HOME/workspace/repos/Simulacra}"
export SIMULACRA_DATA="$HOME/workspace/simulacra"
export CHARACTER_ID="rowan"
export CHARACTERS_DIR="$SIMULACRA_DATA/characters"
export PROFILE_DIR="$CHARACTERS_DIR/$CHARACTER_ID"
# Set this from the active character context selected by the loader.
export CONTEXT_FILE="$PROFILE_DIR/host-context/context.json"
```

Bind the ID separately in each chat adapter and heartbeat. Give each character its own Muse conversation history and tool working directory under `$CHARACTERS_DIR/$CHARACTER_ID`. Share the checkout and read-only framework instructions across jobs. To enforce the context binding, register each character’s UUID and pass the selected context’s manifest with `--context-file` before the subcommand in the examples below. Pass `context_file` when using the Python host API. [Host context setup](../scripts/README.md#bind-a-persistent-host-context)

Configure Muse to load character instructions from `$SIMULACRA_DIR/Muse.AI/SKILL.md` and use the Golem request as the model's source of identity and recollection. The card, log, and SQLite database are under `$PROFILE_DIR`. Keep automatic loading of the desk’s `SOUL.md`, `IDENTITY.md`, and `MEMORY.md` disabled for character turns. If Muse loads those files globally, configure a separate character session with its own workspace and memory. Keep the context manifest with the intended profile.

## 2. Scoped Simulacra memory

Read the shared charter, bind the character’s context GUID, and use `context-notes` for continuity and Daylight in that profile’s database. The first append creates the initial record. If promoting existing notes, append only that character’s authorized entries, preserving their source and timestamps. Keep desk facts and any profile index in the operator’s workspace. [Scoped memory setup](MEMORY.md)

## 3. Provision or import a character

Install Python 3, PyYAML and the Muse skill. To create a new character runtime from authored files:

```bash
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" init --card /path/to/rowan.yaml --log /path/to/rowan_log.yaml
```

For an existing character, pause its old chat handler and heartbeat. Choose a fresh destination directory under a suitable characters root. Import its existing database in place of running the fresh-card command:

```bash
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" init --from-db /path/to/old.sqlite3
```

The importer copies the SQLite ledger, pending work, current card and durable log. Registered character-owned files are copied too. Place any separate host-maintained transcripts or attachments in the new character directory. Resume the chat handler and heartbeat against the new profile. If the old history already includes material from multiple characters, it requires review before import. [Profile layout and Python API](../README.md#multiple-characters-on-one-machine)

## 4. Configure scheduled agent jobs

Run the readiness check in a local Muse hook or external scheduler before starting a Muse agent. Keep the existing day and night checks in that local scheduler so each character keeps their own cadence and profile. A Muse agent job that runs the check after loading its prompt has already incurred the startup cost.

```bash
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" wake-status
```

When `maintenance_due` is true, the scheduler can run `maintenance` locally and check readiness again. This closes a sleep timer the character already authorized. Golem leaves a pending decision, a due behavior evaluation that comes first, or a fresh dream opportunity for the bound host. Start the bound agent for remaining work when `wake` is true. If `wake` is false, the scheduler may wait until `next_wake_at` or poll at its usual interval. Route `delivery_due` to the trusted delivery worker. New incoming messages use the normal incoming path immediately. If the local check errors, report it to the operator and use the existing heartbeat while investigating.

Schedule the host job at the desired cadence. The commands below assume the profile is bound. Omit `--context-file` on unbound profiles. It prepares one due event and follows the decision and receipt contract in the [Muse host guide](SKILL.md#prepare-and-resolve-one-turn).

```bash
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" prepare
```

Pass `--split-cache` to `prepare` if your host uses LLM KV/prefix caching; it returns `{prefix_hash, static_prefix, dynamic_turn}` so `static_prefix` can stay cached in the system prompt across turns.

If a scheduler tick runs without an active character context, it can use `maintenance` in place of `prepare` and omit `--context-file`. Use the same trusted character route. This only finishes sleep already scheduled by the character. Use the regular bound heartbeat for a new bedtime decision or a dream. [Scheduled sleep maintenance](../scripts/README.md#run-scheduled-sleep-maintenance)

For independent character evaluations during an active conversation, configure the optional behavior timer and keep the bound heartbeat running. Independent messages require a trusted delivery worker connected to the room. [Endogenous behavior and delivery contract](../Framework/Endogenous_Behavior.md)

## 5. Incoming messages

Have the messaging adapter call `prepare --event -` (optionally with `--split-cache`) with the stable transport ID and message as event JSON on stdin. Feed the returned decision context to Simulacra once. Use the same active manifest for preparation and resolution. Resolve its decision with `resolve --receipt -` and deliver the accepted reply, deduplicated by character and event ID. Follow the same guide for retries and earlier pending work. Replace any older per-message job instructions that request a full tick, separate snapshot files, or a written emotional rationale.

For a Python adapter, use `wake_character(db, decide, event=incoming, character_id=character_id)` (or `split_cache=True` for KV-cached hosts). Preserve the host's boundary screening and trusted actor ID. Runtimes with registered owned files require the screened Python adapter for incoming events.

## 6. VM replacement recovery

After replacement, use the same persistent DB and scheduled job. Check runtime state:

```bash
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" status
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" pending
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" timeline --limit 100
```

An unresolved pending request is returned unchanged. Active or due activities and their original timestamps/event IDs are stored in SQLite. Resolve a pending request before asking for another wake. If no request is pending, `run --once` processes the next due plan or idle wake. Activity start/completion/interruption and Golem state changes share a DB transaction; duplicate resolution of the same event ID does not apply consequences again. The runtime migrates older databases non-destructively by creating its `activities` and `memories` tables without replacing existing state; episodic recall over past resolved events works retroactively across existing history.

## 7. Deterministic runtime boundary

Use `python3 "$SIMULACRA_DIR/scripts/run.py" golem ...` for all body updates. The Python CLI wrapper locates files relative to its installation and emits structured JSON. A scheduled LLM may interpret the result and select behavior; it must never substitute prose, arithmetic, or guessed values for Golem. If the checkout, Python, or PyYAML is unavailable, report a runtime capability error and retry after it is restored.

For command details, activity operations, JSON fields, calibration, and limitations, read [../SKILL.md](../SKILL.md).

## Reload after this update

Install the updated runtime and Muse guide together. Reload or reselect `Muse.AI/SKILL.md` and refresh any saved job prompt that copied the older procedure. Restart any long-running Python adapter so it loads the new runtime. Resume using the existing database, card and log paths.
