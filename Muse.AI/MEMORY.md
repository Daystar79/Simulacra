# Scoped Simulacra memory

This file is the shared charter for all Muse-hosted Simulacra profiles. The live records belong to each character's private SQLite database and travel with that profile. The desk can keep its own index of profile paths.

## What belongs here

- **Continuity** preserves what the character experienced or chooses to carry forward. Preserve the character's words when recording a bridge between rooms. Use Golem's `remember` command or decision field for cue-based recall during ordinary turns.
- **Daylight** records host interventions such as a room roll, restoration, correction, or explicitly authorized import or export. Record who acted, what changed, why, and when. At the next appropriate waking interaction, disclose relevant interventions in plain language before relying on them.

The prepared Golem turn governs live state. A host note is a record, and adding one leaves the card, log, body, goals, and relationships as they were. Apply state changes through the existing Golem commands and decision fields.

Keep desk and family facts in the desk's `~/MEMORY.md`. A reference from a character record is an opaque pointer for the operator. Keep it outside automatic retrieval. When a specific transfer is authorized, announce it and record its direction, scope, author, and date in Daylight. Keep the authoritative fact at its source.

## Read and write a bound profile

The examples use the loader's actual context manifest and the profile configured for that job. Load continuity only when it helps with a specific handoff. Use Daylight for operator review and disclosure.

```sh
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" context-notes list continuity
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" context-notes list daylight
```

Append a Daylight record with a stable ID. Retrying the same entry is safe. The timestamp defaults to the time the note is saved. When importing an existing authorized entry, provide its original timezone-aware `at` and author.

```sh
python3 "$SIMULACRA_DIR/scripts/run.py" golem loop --characters-dir "$CHARACTERS_DIR" --character-id "$CHARACTER_ID" --context-file "$CONTEXT_FILE" context-notes append - <<'JSON'
{"id":"room-roll-001","kind":"daylight","author":"operator","note":"Moved the character to their new room and preserved the existing profile."}
JSON
```

Use `kind: continuity` for a character-authored bridge. Keep live entries in the character database and leave this charter generic.
